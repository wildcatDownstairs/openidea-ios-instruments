//! 不碰宿主的纯逻辑：解析 xctrace / simctl 的输出，拼 `xctrace record` 的参数。

use serde_json::Value;

/// 录制目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    AllProcesses,
    /// 模拟器里已安装 App 的 `.app` 路径（`simctl listapps` 的 `Path`）。
    /// Xcode 27.1 的 xctrace 只认这个：bundle id 会 posix_spawn 失败，
    /// Mac 上构建目录里的 `.app` 会卡在启动阶段。
    Launch(String),
    /// pid 或进程名。
    Attach(String),
}

pub struct Recording<'a> {
    pub template: &'a str,
    pub device: &'a str,
    pub output: &'a str,
    pub time_limit: Option<&'a str>,
    pub target: &'a Target,
}

/// `xcrun` 之后的参数。
pub fn record_args(r: &Recording) -> Vec<String> {
    let mut args: Vec<String> = ["xctrace", "record", "--template", r.template, "--device", r.device, "--output", r.output]
        .map(String::from)
        .into();
    // 终端里没人回答隐私提示，跳过它
    args.push("--no-prompt".into());
    if let Some(limit) = r.time_limit {
        args.extend(["--time-limit".into(), limit.into()]);
    }
    match r.target {
        Target::AllProcesses => args.push("--all-processes".into()),
        Target::Attach(who) => args.extend(["--attach".into(), who.clone()]),
        // `--launch -- <path>` 必须放最后：`--` 之后都是被启动程序的参数
        Target::Launch(path) => args.extend(["--launch".into(), "--".into(), path.clone()]),
    }
    args
}

/// `xctrace list templates` 的输出：去掉 `== … ==` 分组标题和空行。
pub fn parse_templates(out: &str) -> Vec<String> {
    out.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("==")).map(String::from).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Simulator {
    pub udid: String,
    pub name: String,
    /// `iOS 27.0`
    pub runtime: String,
}

/// `simctl list devices booted --json`。
pub fn parse_booted(json: &str) -> Vec<Simulator> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let Some(runtimes) = v["devices"].as_object() else { return Vec::new() };
    let mut sims = Vec::new();
    for (runtime, devices) in runtimes {
        // com.apple.CoreSimulator.SimRuntime.iOS-27-0 → iOS 27.0
        let short = runtime.rsplit('.').next().unwrap_or(runtime);
        let pretty = match short.split_once('-') {
            Some((os, ver)) => format!("{os} {}", ver.replace('-', ".")),
            None => short.to_owned(),
        };
        for d in devices.as_array().into_iter().flatten() {
            if d["state"] != "Booted" {
                continue;
            }
            if let (Some(udid), Some(name)) = (d["udid"].as_str(), d["name"].as_str()) {
                sims.push(Simulator { udid: udid.into(), name: name.into(), runtime: pretty.clone() });
            }
        }
    }
    sims
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub bundle_id: String,
    pub name: String,
    pub path: String,
}

/// `simctl listapps <udid>`（旧式 plist 文本）里用户装的 App，按名字排序。
pub fn parse_user_apps(out: &str) -> Vec<App> {
    let Some(Plist::Dict(apps)) = Parser::new(out).value() else { return Vec::new() };
    let mut list: Vec<App> = apps
        .into_iter()
        .filter_map(|(bundle_id, info)| {
            let Plist::Dict(info) = info else { return None };
            let get = |k: &str| info.iter().find(|(key, _)| key == k).and_then(|(_, v)| v.as_str());
            if get("ApplicationType") != Some("User") {
                return None;
            }
            let name = get("CFBundleDisplayName").or(get("CFBundleName")).unwrap_or(&bundle_id).to_owned();
            Some(App { name, path: get("Path")?.to_owned(), bundle_id })
        })
        .collect();
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list
}

/// `simctl spawn <udid> launchctl list` 里正在运行的 App：`(pid, bundle id)`。
/// 行的格式是 `PID\tStatus\tLabel`，App 的 label 是 `UIKitApplication:<bundle>[…]…`。
pub fn parse_running_apps(out: &str) -> Vec<(u32, String)> {
    out.lines()
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let pid = cols.next()?.trim().parse().ok()?;
            let label = cols.nth(1)?.trim().strip_prefix("UIKitApplication:")?;
            let bundle = label.split('[').next()?;
            Some((pid, bundle.to_owned()))
        })
        .collect()
}

/// 用户输入的时长：`30` 当作秒，`500ms`、`30s`、`2m`、`1h` 原样；空 → 不限时。
pub fn parse_time_limit(input: &str) -> Result<Option<String>, String> {
    let s = input.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let digits = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, unit) = s.split_at(digits);
    match (num.parse::<u64>(), unit) {
        (Ok(n), _) if n == 0 => Err("the time limit must be more than 0".into()),
        (Ok(_), "") => Ok(Some(format!("{num}s"))),
        (Ok(_), "ms" | "s" | "m" | "h") => Ok(Some(s.to_owned())),
        _ => Err(format!("not a time limit: {s} (use 30s, 2m, 500ms or 1h)")),
    }
}

/// `2026-11-29_08-15-02-Time-Profiler.trace`（UTC）。
pub fn trace_name(unix_secs: u64, template: &str) -> String {
    let (y, mo, d) = civil_from_days((unix_secs / 86_400) as i64);
    let t = unix_secs % 86_400;
    let slug: String = template
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    format!("{y:04}-{mo:02}-{d:02}_{:02}-{:02}-{:02}-{slug}.trace", t / 3600, t % 3600 / 60, t % 60)
}

/// Howard Hinnant 的 days → (年, 月, 日)。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

// ponytail: 只解析 simctl listapps 用到的旧式 plist（字符串、字典、数组）；<data> 之类遇到就放弃
enum Plist {
    Str(String),
    Dict(Vec<(String, Plist)>),
    Array,
}

impl Plist {
    fn as_str(&self) -> Option<&str> {
        match self {
            Plist::Str(s) => Some(s),
            _ => None,
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn new(s: &'a str) -> Self {
        Self { s: s.as_bytes(), i: 0 }
    }

    fn skip_ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        self.skip_ws();
        (self.s.get(self.i) == Some(&c)).then(|| self.i += 1)
    }

    fn value(&mut self) -> Option<Plist> {
        self.skip_ws();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut entries = Vec::new();
                while self.eat(b'}').is_none() {
                    let Plist::Str(key) = self.value()? else { return None };
                    self.eat(b'=')?;
                    let v = self.value()?;
                    self.eat(b';')?;
                    entries.push((key, v));
                }
                Some(Plist::Dict(entries))
            }
            b'(' => {
                self.i += 1;
                while self.eat(b')').is_none() {
                    self.value()?;
                    let _ = self.eat(b',');
                }
                Some(Plist::Array)
            }
            b'"' => {
                self.i += 1;
                let mut out = Vec::new();
                loop {
                    match *self.s.get(self.i)? {
                        b'"' => break,
                        b'\\' => {
                            self.i += 1;
                            out.push(match *self.s.get(self.i)? {
                                b'n' => b'\n',
                                b't' => b'\t',
                                c => c,
                            });
                        }
                        c => out.push(c),
                    }
                    self.i += 1;
                }
                self.i += 1;
                String::from_utf8(out).ok().map(Plist::Str)
            }
            _ => {
                let start = self.i;
                while self.i < self.s.len() && !b" \t\r\n;,=(){}\"".contains(&self.s[self.i]) {
                    self.i += 1;
                }
                (self.i > start).then(|| Plist::Str(String::from_utf8_lossy(&self.s[start..self.i]).into_owned()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec<'a>(target: &'a Target, limit: Option<&'a str>) -> Vec<String> {
        record_args(&Recording {
            template: "Time Profiler",
            device: "UDID-1",
            output: "/p/.instruments/a.trace",
            time_limit: limit,
            target,
        })
    }

    #[test]
    fn launch_puts_the_app_after_the_double_dash() {
        let args = rec(&Target::Launch("/sim/Busy.app".into()), Some("30s"));
        assert_eq!(
            args.join(" "),
            "xctrace record --template Time Profiler --device UDID-1 --output /p/.instruments/a.trace \
             --no-prompt --time-limit 30s --launch -- /sim/Busy.app"
        );
        // 模板名里的空格是一个参数，不是两个
        assert_eq!(args[3], "Time Profiler");
    }

    #[test]
    fn attach_and_all_processes() {
        assert_eq!(rec(&Target::Attach("4215".into()), None)[9..], ["--attach", "4215"]);
        assert_eq!(rec(&Target::AllProcesses, None)[9..], ["--all-processes"]);
    }

    #[test]
    fn templates_skip_headers() {
        let out = "== Standard Templates ==\nAllocations\nTime Profiler\n\n== Custom Templates ==\nMine\n";
        assert_eq!(parse_templates(out), ["Allocations", "Time Profiler", "Mine"]);
    }

    #[test]
    fn booted_simulators() {
        let json = r#"{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-27-0":[
            {"udid":"A","name":"iPhone 18","state":"Booted"},
            {"udid":"B","name":"iPad","state":"Shutdown"}]}}"#;
        assert_eq!(
            parse_booted(json),
            [Simulator { udid: "A".into(), name: "iPhone 18".into(), runtime: "iOS 27.0".into() }]
        );
        assert!(parse_booted("not json").is_empty());
    }

    #[test]
    fn user_apps_from_listapps() {
        let out = r#"{
    "com.apple.Bridge" =     {
        ApplicationType = System;
        CFBundleDisplayName = Watch;
        Path = "/Runtime/Bridge.app";
        SBAppTags =         (
            "watch-companion"
        );
    };
    "dev.example.busy" =     {
        ApplicationType = User;
        CFBundleDisplayName = "Busy \"Box\"";
        GroupContainers =         {
        };
        IsAppClip = 0;
        Path = "/Users/me/Devices/X/data/Containers/Bundle/Application/Y/Busy.app";
    };
    "dev.example.alpha" =     {
        ApplicationType = User;
        CFBundleName = Alpha;
        Path = "/a/Alpha.app";
    };
}"#;
        let apps = parse_user_apps(out);
        assert_eq!(apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Alpha", "Busy \"Box\""]);
        assert_eq!(apps[1].bundle_id, "dev.example.busy");
        assert!(apps[1].path.ends_with("/Y/Busy.app"));
    }

    #[test]
    fn running_apps_from_launchctl() {
        let out = "PID\tStatus\tLabel\n123\t0\tUIKitApplication:dev.example.busy[2c4e][rb-legacy]\n\
                   -\t0\tUIKitApplication:dev.example.idle[aa]\n77\t0\tcom.apple.backboardd\n";
        assert_eq!(parse_running_apps(out), [(123, "dev.example.busy".to_owned())]);
    }

    #[test]
    fn time_limits() {
        assert_eq!(parse_time_limit(" "), Ok(None));
        assert_eq!(parse_time_limit("30"), Ok(Some("30s".into())));
        assert_eq!(parse_time_limit("2m"), Ok(Some("2m".into())));
        assert_eq!(parse_time_limit("500ms"), Ok(Some("500ms".into())));
        assert!(parse_time_limit("0s").is_err());
        assert!(parse_time_limit("1.5s").is_err());
        assert!(parse_time_limit("10 minutes").is_err());
    }

    #[test]
    fn trace_names() {
        // 2026-11-29T08:15:02Z
        assert_eq!(trace_name(1_795_940_102, "Time Profiler"), "2026-11-29_08-15-02-Time-Profiler.trace");
        assert_eq!(trace_name(0, "Swift Concurrency / mine"), "1970-01-01_00-00-00-Swift-Concurrency-mine.trace");
    }
}
