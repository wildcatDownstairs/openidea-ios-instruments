# OpenIDEA iOS Instruments

English · [简体中文](https://github.com/wildcatDownstairs/openidea-ios-instruments/blob/main/README.zh-CN.md)

**Where to find it:** _Tools › Instruments: Record Trace…_; while recording, click _⏺ Recording_ in the status bar
to stop.

Record [Instruments](https://developer.apple.com/documentation/xcode/instruments) traces of iOS Simulator apps
from [OpenIDEA](https://github.com/l0ng-ai/openidea), then open them in Instruments. The analysis stays in
Instruments; the plugin only starts and stops `xcrun xctrace record`. macOS with Xcode only.

- _Instruments: Record Trace…_ (also under Tools) asks, in order:
  1. a template from `xcrun xctrace list templates` (Time Profiler, Allocations, Leaks, SwiftUI, …, and your own),
  2. a booted simulator (skipped when only one is booted),
  3. what to record: **Launch** an app installed on that simulator, **Attach to** an app that is running there,
     **Attach to a process…** by name or pid, or **All processes**,
  4. an optional time limit (`30s`, `2m`, `500ms`, `1h`; a bare number is seconds; empty records until you stop).

  Each choice is remembered and offered first next time.
- The recording runs in a Terminal tab named _Instruments: &lt;template&gt;_, so xctrace's own output stays visible.
  While it runs, the status bar shows `⏺ Recording: <template>`; click it to stop.
- _Instruments: Stop Recording_ (or the status bar item, or Ctrl-C in that terminal) sends xctrace SIGINT, so it
  finalizes the trace as when you stop it in Instruments.
- When xctrace exits, a notification offers **Open in Instruments** and **Reveal** (in Finder).
- Traces are saved as `<project>/.instruments/<UTC date>_<time>-<template>.trace`.

It needs an OpenIDEA with plugin API 1.4 (0.1.40 or later) and a trusted project (terminals only run there).

### Capabilities

| Capability      | Why                                                                                       |
| --------------- | ----------------------------------------------------------------------------------------- |
| `process:xcrun` | `xctrace list templates`, `xctrace record`, `simctl list / listapps / spawn … launchctl list` |
| `process:open`  | Open the trace in Instruments (`open <trace>`) and reveal it in Finder (`open -R <trace>`)  |
| `project.read`  | The project root, where `.instruments/` goes                                              |
| `storage`       | The last template, simulator, target and time limit                                       |

It has no network access.

### `.instruments/` and Git

Traces can be hundreds of megabytes. Whether they belong in your repository is your call; to keep them out, add
this line to the project's `.gitignore`:

```gitignore
.instruments/
```

### Notes on xctrace (Xcode 27.1)

- **Launch** passes the app's path _inside the simulator_ (`Path` from `simctl listapps`) to
  `--launch --`. A bundle id fails (`posix_spawn failure … No such file or directory`), and the `.app` from the
  build folder on the Mac hangs before recording starts, so the app must be installed on the simulator first
  (run it once from the IDE or Xcode).
- **Attach to** an app passes its pid (read from `launchctl list` in the simulator).
- `--no-prompt` is passed so xctrace doesn't wait for a privacy prompt nobody can answer.

## Install

Search for iOS Instruments in Settings › Plugins › Available; or download the `.oiplugin` from
[Releases](https://github.com/wildcatDownstairs/openidea-ios-instruments/releases) and install it with
_Install Plugin from Package File…_.

## Layout

```
plugin.toml        manifest
icon.svg           plugin icon (icon_dark.svg for dark themes)
src/
  lib.rs           commands, terminal session, status bar item, notification
  xctrace.rs       parsing xctrace / simctl output, building the xctrace command (with its tests)
dist/              build output, what the package ships (not committed; openidea-plugin build)
```

## Build

Needs Rust with the `wasm32-wasip2` target (`openidea-plugin build` adds it through rustup if missing) and
`openidea-plugin` (shipped with OpenIDEA releases, or
`cargo install --locked --git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin`).

```bash
cargo test                # tests (command construction and parsing)
```

```bash
openidea-plugin build     # → dist/plugin.wasm, then check
```

## Debugging in the IDE

1. `openidea-plugin build`
2. Link it:

   ```bash
   openidea-plugin link .
   ```

   `link` writes to the plugin directory of the released IDE by default; to link to the development build
   started by `pnpm dev:app` only, set `OPENIDEA_PLUGINS_DIR=<dev data directory>/plugins`.
3. Allow the capabilities in Settings › Plugins, trust the project, boot a simulator and run
   _Instruments: Record Trace…_.
4. After changing the code, `openidea-plugin build`, then _Reload_ in Settings › Plugins.

## Release

```bash
RUSTFLAGS="--remap-path-prefix=$HOME=~" openidea-plugin build   # keeps home paths out of the wasm
```

```bash
openidea-plugin pack . --key <publisher private key> --publisher wildcatdownstairs
```

Attach the resulting `wildcatdownstairs.ios-instruments-<version>.oiplugin` to a GitHub Release, then open a PR
to [openidea-plugins](https://github.com/l0ng-ai/openidea-plugins) that updates `[[versions]]`.

## Implementation notes

- The recording runs in a keyed terminal session (`host::open_terminal_session`), not a child process of the
  plugin: an idle plugin instance is reclaimed after 5 minutes and its child processes are killed with it, while a
  terminal keeps running, and the IDE reports its exit (`terminal-exited`) even to a reclaimed plugin.
- Stopping writes Ctrl-C (`\x03`) to that terminal; the PTY turns it into SIGINT for xctrace.
  `Child::kill` would send SIGKILL to the process group and leave an unfinished trace.
- A plugin command gets 5 s of wall clock; each `xcrun` call opens a background task and reports on it,
  which gives the call 60 s from that point (on a busy machine `simctl` can take seconds per call).
- Only one recording at a time: before starting, the plugin writes an empty string to its terminal, which
  succeeds only while a recording is running.

## Contact

Questions, bugs and suggestions: [GitHub Issues](https://github.com/wildcatDownstairs/openidea-ios-instruments/issues).

## License

[MIT](LICENSE)
