# OpenIDEA iOS Instruments

[English](https://github.com/wildcatDownstairs/openidea-ios-instruments/blob/main/README.md) · 简体中文

**入口：** _Tools › Instruments: Record Trace…_；录制时点击状态栏里的 _⏺ Recording_ 停止。

在 [OpenIDEA](https://github.com/l0ng-ai/openidea) 里给 iOS 模拟器上的 App 录
[Instruments](https://developer.apple.com/documentation/xcode/instruments) trace，录完在 Instruments 里打开。
分析界面仍然是 Instruments；插件只负责启动和停止 `xcrun xctrace record`。只支持装了 Xcode 的 macOS。

- _Instruments: Record Trace…_（Tools 菜单里也有）依次问：
  1. 模板：来自 `xcrun xctrace list templates`（Time Profiler、Allocations、Leaks、SwiftUI……以及你自己的模板）；
  2. 已启动的模拟器（只有一台时跳过）；
  3. 录什么：**Launch** 启动这台模拟器上装好的 App、**Attach to** 附加到那里正在运行的 App、
     **Attach to a process…** 按名字或 pid 附加，或 **All processes** 全部进程；
  4. 可选的时长上限（`30s`、`2m`、`500ms`、`1h`；只写数字表示秒；留空就一直录到手动停止）。

  每一项都会记住，下次排在最前面。
- 录制跑在名为 _Instruments: &lt;模板&gt;_ 的终端标签页里，xctrace 自己的输出都看得到。
  录制期间状态栏显示 `⏺ Recording: <模板>`，点它就停止。
- _Instruments: Stop Recording_（或状态栏那一项，或在那个终端里按 Ctrl-C）给 xctrace 发 SIGINT，
  它会像在 Instruments 里点停止一样把 trace 收尾保存。
- xctrace 退出后弹出通知，带 **Open in Instruments**（在 Instruments 中打开）和 **Reveal**（在访达中显示）。
- trace 保存为 `<项目>/.instruments/<UTC 日期>_<时间>-<模板>.trace`。

需要带插件 API 1.4 的 OpenIDEA（0.1.40 及以后），项目要设为受信任（终端只在受信任的项目里运行）。

### 权限

| 权限            | 用途                                                                                       |
| --------------- | ------------------------------------------------------------------------------------------ |
| `process:xcrun` | `xctrace list templates`、`xctrace record`、`simctl list / listapps / spawn … launchctl list` |
| `process:open`  | 在 Instruments 中打开 trace（`open <trace>`），在访达中显示（`open -R <trace>`）              |
| `project.read`  | 读项目根目录，`.instruments/` 放在这里                                                     |
| `storage`       | 记住上次的模板、模拟器、目标和时长                                                         |

没有网络权限。

### `.instruments/` 和 Git

trace 动辄几百 MB。要不要放进仓库由你决定；不想提交的话，在项目的 `.gitignore` 里加一行：

```gitignore
.instruments/
```

### xctrace 的注意事项（Xcode 27.1）

- **Launch** 传给 `--launch --` 的是 App 在**模拟器里**的路径（`simctl listapps` 的 `Path`）。
  传 bundle id 会失败（`posix_spawn failure … No such file or directory`），传 Mac 上构建目录里的 `.app`
  会在开始录制前卡住，所以 App 要先装到模拟器上（在 IDE 或 Xcode 里运行一次即可）。
- **Attach to** 一个 App 时传的是它的 pid（从模拟器里的 `launchctl list` 读出）。
- 会带上 `--no-prompt`，免得 xctrace 等一个没人能回答的隐私提示。

## 安装

Settings › Plugins › Available 里搜索 iOS Instruments 安装；或从
[Releases](https://github.com/wildcatDownstairs/openidea-ios-instruments/releases) 下载 `.oiplugin`，
用 _Install Plugin from Package File…_ 安装。

## 目录

```
plugin.toml        清单
icon.svg           插件图标（深色主题用 icon_dark.svg）
src/
  lib.rs           命令、终端会话、状态栏项、通知
  xctrace.rs       解析 xctrace / simctl 的输出，拼 xctrace 命令（含测试）
dist/              构建产物，插件包实际带的就是它（不提交，openidea-plugin build 生成）
```

## 构建

需要带 `wasm32-wasip2` target 的 Rust（缺的话 `openidea-plugin build` 会通过 rustup 安装）和
`openidea-plugin`（随 OpenIDEA 发布，或
`cargo install --locked --git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin`）。

```bash
cargo test                # 测试（命令拼接和解析）
```

```bash
openidea-plugin build     # → dist/plugin.wasm，然后 check
```

## 在 IDE 里调试

1. `openidea-plugin build`
2. 链接：

   ```bash
   openidea-plugin link .
   ```

   `link` 默认写到正式版 IDE 的插件目录；只想链接到 `pnpm dev:app` 启动的开发版，设置
   `OPENIDEA_PLUGINS_DIR=<开发版数据目录>/plugins`。
3. 在 Settings › Plugins 里允许权限，信任项目，启动一台模拟器，运行 _Instruments: Record Trace…_。
4. 改完代码后 `openidea-plugin build`，再在 Settings › Plugins 里点 _Reload_。

## 发布

```bash
RUSTFLAGS="--remap-path-prefix=$HOME=~" openidea-plugin build   # wasm 里不留本机 home 路径
```

```bash
openidea-plugin pack . --key <发布者私钥> --publisher wildcatdownstairs
```

把生成的 `wildcatdownstairs.ios-instruments-<版本>.oiplugin` 附到 GitHub Release，再给
[openidea-plugins](https://github.com/l0ng-ai/openidea-plugins) 提 PR 更新 `[[versions]]`。

## 实现说明

- 录制跑在带 key 的终端会话里（`host::open_terminal_session`），不是插件的子进程：插件实例空闲 5 分钟会被回收，
  它启动的子进程也一起被杀掉；终端会话不受影响，而且即使插件实例已被回收，IDE 也会把退出事件（`terminal-exited`）发给它。
- 停止就是往那个终端写 Ctrl-C（`\x03`），PTY 把它变成发给 xctrace 的 SIGINT。
  `Child::kill` 会给整个进程组发 SIGKILL，trace 就收不了尾。
- 插件命令只有 5 秒；每次调用 `xcrun` 都开一个后台任务并 report 一次，从那时起再给 60 秒
  （机器忙时 `simctl` 每次要好几秒）。
- 同一时间只录一个：开始前插件往自己的终端写一个空字符串，只有录制还在跑时才会成功。

## 联系

问题、bug 和建议：[GitHub Issues](https://github.com/wildcatDownstairs/openidea-ios-instruments/issues)。

## 许可证

[MIT](LICENSE)
