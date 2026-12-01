//! iOS Instruments：从 OpenIDEA 录 Instruments trace，录完在 Instruments 里打开。
//!
//! 录制跑在 IDE 的终端会话里（`open_terminal_session`）：插件实例空闲被回收时
//! 终端照样跑，xctrace 的输出用户也看得到。停止 = 往终端写 Ctrl-C，
//! PTY 把它变成 SIGINT 发给 xctrace，trace 才会正常收尾。
//! `Child::kill` 是对整个进程组发 SIGKILL，trace 会坏掉，所以不用它。

pub mod xctrace;

use openidea_plugin::{
    Error, Event, Invocation, NotificationAction, NotificationLevel, PickItem, Plugin, StatusItem, host,
    register_plugin,
};
use xctrace::{Recording, Target};

const TERMINAL: &str = "record";
const STATUS: &str = "recording";
// storage 键
const LAST_TEMPLATE: &str = "last.template";
const LAST_DEVICE: &str = "last.device";
const LAST_TARGET: &str = "last.target";
const LAST_LIMIT: &str = "last.time-limit";
const CURRENT: &str = "current.trace";

#[derive(Default)]
pub struct Main;

impl Plugin for Main {
    fn run_command(&mut self, id: &str, ctx: &Invocation, arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            // IDE 把 Error::Cancelled 也显示成“失败”通知；用户自己取消的就安静结束
            "record" => match record(ctx) {
                Err(Error::Cancelled) => Ok(None),
                r => r,
            },
            "stop" => stop(),
            "open-trace" => open(&["--", arg.ok_or("no trace given")?]),
            "reveal-trace" => open(&["-R", "--", arg.ok_or("no trace given")?]),
            _ => Err(format!("unknown command {id}").into()),
        }
    }

    fn handle_events(&mut self, events: &[Event], _ctx: &Invocation) {
        for e in events {
            if let Some(done) = e.terminal_exited().filter(|t| t.key == TERMINAL) {
                finished(done.status, done.closed);
            }
        }
    }
}

register_plugin!(Main);

fn xcrun(args: &[&str]) -> Result<String, Error> {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let _task = busy(&format!("xcrun {}", args[..2.min(args.len())].join(" ")));
    let out = host::run_process("xcrun", &args, None).map_err(|e| match e {
        Error::Denied(_) => Error::Failed("allow process:xcrun in Settings › Plugins (needs Xcode on macOS)".into()),
        e => e,
    })?;
    if out.status != Some(0) {
        return Err(format!("xcrun {} failed: {}", args.join(" "), out.stderr.trim()).into());
    }
    Ok(out.stdout)
}

/// 普通调用只有 5 秒。开一个任务并 report 一次，从现在起再给 60 秒：
/// 机器很忙时 simctl / xctrace 每次都要十几秒，加起来会超过一次调用的预算。
fn busy(title: &str) -> host::Task {
    let task = host::begin_task(title, false);
    task.report(0, None, None);
    task
}

fn open(args: &[&str]) -> Result<Option<String>, Error> {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    host::run_process("open", &args, None)?;
    Ok(None)
}

fn last(key: &str) -> Option<String> {
    host::storage::get(key).ok().flatten()
}

/// 上次选的排到最前，描述里标出来。
fn pick_remembered(title: &str, mut items: Vec<PickItem>, remembered: Option<String>, matches: impl Fn(&str, &str) -> bool) -> Result<String, Error> {
    if let Some(r) = remembered {
        if let Some(i) = items.iter().position(|it| matches(&it.key, &r)) {
            let it = items.remove(i);
            let desc = match &it.description {
                Some(d) => format!("{d} · last used"),
                None => "last used".into(),
            };
            items.insert(0, it.description(&desc));
        }
    }
    host::pick(title, &items)?.ok_or(Error::Cancelled)
}

fn record(ctx: &Invocation) -> Result<Option<String>, Error> {
    let project = ctx.project().ok_or("open a project first: traces are saved in its .instruments folder")?;
    // 写空串探一下：终端还活着就说明正在录
    if host::write_terminal(TERMINAL, "").is_ok() {
        return Err("a recording is already running: stop it first (Instruments: Stop Recording)".into());
    }

    let templates = xctrace::parse_templates(&xcrun(&["xctrace", "list", "templates"])?);
    let items = templates.iter().map(|t| PickItem::new(t, t)).collect();
    let template = pick_remembered("Instruments template", items, last(LAST_TEMPLATE), |k, r| k == r)?;
    // 每选一项就记下：后面的步骤失败了，下次也不用从头选
    host::storage::set(LAST_TEMPLATE, &template)?;

    let sims = xctrace::parse_booted(&xcrun(&["simctl", "list", "devices", "booted", "--json"])?);
    if sims.is_empty() {
        return Err("no simulator is booted: boot one, then record again".into());
    }
    let items = sims.iter().map(|s| PickItem::new(&s.udid, &s.name).description(&s.runtime)).collect();
    let device = match sims.as_slice() {
        [only] => only.udid.clone(),
        _ => pick_remembered("Simulator", items, last(LAST_DEVICE), |k, r| k == r)?,
    };

    host::storage::set(LAST_DEVICE, &device)?;
    let (target, target_key) = pick_target(&device)?;
    host::storage::set(LAST_TARGET, &target_key)?;

    let limit_text = host::input("Time limit (empty: until you stop it; 30s, 2m, 500ms)", last(LAST_LIMIT).as_deref())?
        .ok_or(Error::Cancelled)?;
    let time_limit = xctrace::parse_time_limit(&limit_text)?;
    host::storage::set(LAST_LIMIT, &limit_text)?;

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let dir = format!("{}/.instruments", project.root()?.trim_end_matches('/'));
    // xctrace 不建上级目录（"File does not exist at path"）。xcrun 找不到开发工具时会按 PATH 跑 /bin/mkdir，
    // 这样不用为一个 mkdir 再要一个 process: 权限
    xcrun(&["mkdir", "-p", &dir])?;
    let output = format!("{dir}/{}", xctrace::trace_name(now, &template));
    let args = xctrace::record_args(&Recording {
        template: &template,
        device: &device,
        output: &output,
        time_limit: time_limit.as_deref(),
        target: &target,
    });

    let _task = busy("Opening the terminal");
    host::open_terminal_session(TERMINAL, &format!("Instruments: {template}"), &host::Command::new("xcrun").args(&args))?;

    host::storage::set(CURRENT, &output)?;
    let _ = host::set_window_status_item(
        STATUS,
        &StatusItem {
            text: format!("⏺ Recording: {template}"),
            tooltip: Some(format!("Recording to {output} — click to stop")),
            command: Some("stop".into()),
        },
    );
    Ok(None)
}

/// 返回目标和记忆用的键（不含 pid：下次 pid 会变）。
fn pick_target(udid: &str) -> Result<(Target, String), Error> {
    let apps = xctrace::parse_user_apps(&xcrun(&["simctl", "listapps", udid])?);
    // 列不出运行中的 App 不是大事：还能按名字 attach
    let running = xcrun(&["simctl", "spawn", udid, "launchctl", "list"]).map(|o| xctrace::parse_running_apps(&o)).unwrap_or_default();

    let mut items = Vec::new();
    for a in &apps {
        items.push(PickItem::new(&format!("launch:{}", a.bundle_id), &format!("Launch {}", a.name)).description(&a.bundle_id));
    }
    // 只列用户装的 App：系统的 Spotlight、WidgetRenderer 之类也是 UIKitApplication
    for (pid, bundle) in &running {
        if let Some(a) = apps.iter().find(|a| &a.bundle_id == bundle) {
            items.push(PickItem::new(&format!("attach:{bundle}:{pid}"), &format!("Attach to {}", a.name)).description(&format!("pid {pid}")));
        }
    }
    items.push(PickItem::new("attach-other", "Attach to a process…").description("by name or pid"));
    items.push(PickItem::new("all", "All processes"));

    let key = pick_remembered("Record", items, last(LAST_TARGET), |k, r| k == r || k.rsplit_once(':').is_some_and(|(head, _)| head == r))?;
    match key.as_str() {
        "all" => Ok((Target::AllProcesses, key)),
        "attach-other" => {
            let who = host::input("Process name or pid", None)?.ok_or(Error::Cancelled)?;
            let who = who.trim();
            if who.is_empty() {
                return Err(Error::Cancelled);
            }
            Ok((Target::Attach(who.to_owned()), key))
        }
        k if k.starts_with("launch:") => {
            let bundle = &k["launch:".len()..];
            let app = apps.iter().find(|a| a.bundle_id == bundle).ok_or("the app is gone")?;
            Ok((Target::Launch(app.path.clone()), key.clone()))
        }
        k => {
            // attach:<bundle>:<pid>
            let (head, pid) = k.rsplit_once(':').ok_or("unknown target")?;
            Ok((Target::Attach(pid.to_owned()), head.to_owned()))
        }
    }
}

fn stop() -> Result<Option<String>, Error> {
    host::write_terminal(TERMINAL, "\u{3}").map_err(|_| Error::Failed("no recording is running".into()))?;
    Ok(Some("Stopping: xctrace is saving the trace…".into()))
}

fn finished(status: Option<i32>, closed: bool) {
    let _ = host::remove_window_status_item(STATUS);
    let Some(trace) = last(CURRENT) else { return };
    let _ = host::storage::delete(CURRENT);
    let name = trace.rsplit('/').next().unwrap_or(&trace).to_owned();
    if closed {
        host::notify(NotificationLevel::Warning, "Instruments", &format!("The terminal was closed before xctrace finished: {name} may be incomplete or missing."));
        return;
    }
    // xctrace 出错时也会保存文件（"Recording failed with errors. Saving output file..."），所以照样给按钮
    let (level, title) = match status {
        Some(0) => (NotificationLevel::Info, "Trace recorded"),
        _ => (NotificationLevel::Warning, "xctrace ended with an error — see its terminal"),
    };
    let actions = [
        NotificationAction::new("Open in Instruments", "open-trace").argument(&trace),
        NotificationAction::new("Reveal", "reveal-trace").argument(&trace),
    ];
    let _ = host::notify_with_actions(level, title, &name, &actions);
}
