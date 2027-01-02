# Desktop builds

`crates/argus-app` is the Tauri v2 shell around the React UI in `ui/apps/desktop`.
The same crate builds for Linux, macOS and Windows and embeds the host, so the
installed app has no separate daemon to start. `argusd` remains the headless
alternative and uses the same store locks.

## Prerequisites

All platforms need Node 24+, pnpm 12.9, Rust stable (edition 2024) and a Tauri v2
CLI (`cargo install tauri-cli --version '^2'` or `pnpm dlx @tauri-apps/cli@2`).
Install the JavaScript dependencies once:

```sh
cd ui
pnpm install --frozen-lockfile
```

Then build from `crates/argus-app`:

```sh
cargo tauri build
```

The frontend is built by `beforeBuildCommand`; installers land under
`target/release/bundle/`.

| OS | Extra prerequisites | Bundles |
|---|---|---|
| Linux | `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `librsvg2-dev`, `patchelf`, `libayatana-appindicator3-dev`, `build-essential`, `curl`, `wget`, `file`, `libssl-dev` | `.deb`, `.rpm`, `.AppImage` |
| macOS | Xcode Command Line Tools (WKWebView is part of macOS) | `.app`, `.dmg` |
| Windows | WebView2 Runtime (included with Windows 11), Visual Studio Build Tools with the C++ workload and the `x86_64-pc-windows-msvc` Rust target | NSIS `.exe`, WiX `.msi` |

On Windows, run the commands from a Developer PowerShell for VS, or use the
GNU Rust toolchain with a MinGW-w64 `dlltool`/`windres` on `PATH` and
`RUSTFLAGS="-C linker=rust-lld -C link-self-contained=yes"`.

## Icons

`crates/argus-app/icons/icon.svg` is the source mark. The committed platform
icons are generated from it:

```sh
cargo tauri icon crates/argus-app/icons/icon.svg -o crates/argus-app/icons
```

The bundle uses `32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.ico`
(Windows executable, taskbar and installer) and `icon.icns` (macOS Dock and
`.app`). The same drawing is used by the in-app sidebar mark
(`ui/apps/desktop/src/BrandIcon.tsx`) and the browser favicon
(`ui/apps/desktop/public/argus.svg`). Tauri supplies the bundle icon to every
window; no per-window icon path is needed.

## Platform services

The domain and API crates stay std-only and platform-neutral. `argus-host` and
`argus-api::local` hold the OS-specific edges:

- **Local control channel.** Linux and macOS use a Unix socket with mode 0600.
  Windows uses a loopback TCP listener on an ephemeral port and writes its port
  and a fresh 256-bit token to `%LOCALAPPDATA%\argus\argus.endpoint`; local
  clients must echo the token in `Hello`. The endpoint file is replaced on each
  start and removed on clean shutdown.
- **User directories.** XDG variables win when absolute. Native defaults are
  `~/.local/share/argus` and `~/.config/argus` on Linux,
  `~/Library/Application Support/argus` on macOS, and
  `%LOCALAPPDATA%\argus` / `%APPDATA%\argus` on Windows.
- **Processes.** Unix runs get their own process group, are stopped with
  `SIGTERM` then `SIGKILL`, and have a shell watchdog that cleans up if the host
  dies. Windows runs are stopped with `taskkill /T` (then `/T /F` after the
  grace) and a PowerShell watchdog performs the same cleanup on host death.
- **Terminals.** Linux uses util-linux `script -qfec`; macOS uses
  `script -q /dev/null`. Windows currently captures the same process streams
  through pipes; interactive agent screens that require a native ConPTY need
  the WSL2 `argusd` backend or a future ConPTY wrapper.
- **Logs.** Positioned reads use `pread` on Unix and `seek_read` on Windows;
  Windows takes the writer lock in a sidecar `.lock` file so the mandatory
  Windows lock cannot block lock-free readers; renames use std's cross-platform
  implementation and directory syncing is skipped where std cannot open a
  directory.

## Connecting the Windows app to WSL2

The Windows window can use an `argusd` running in WSL2 instead of embedding a
native host. In WSL2, enable the phone listener on a loopback address with a
paired token in `~/.config/argus/config.json` (or `$XDG_CONFIG_HOME`):

```json
{
  "phone": {
    "listen": "127.0.0.1:7420",
    "devices": [{ "device": "windows-desktop", "token": "<at least 32 characters>" }]
  }
}
```

Start `argusd`, then launch the Windows app with both variables set:

```powershell
$env:ARGUS_DESKTOP_URL = "http://127.0.0.1:7420"
$env:ARGUS_DESKTOP_TOKEN = "<the same token>"
.\argus-app.exe
```

The window asks the shell for those values once (`argus_remote`), skips its
embedded host, and connects with the generated WebSocket transport. The client
accepts only loopback, tailnet (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`) over
plain HTTP/WS, or HTTPS/WSS elsewhere. This is the recommended mode when the
agents and their repositories live in WSL2. Leave both variables unset to use
the embedded host as on Linux and macOS.

## CI

`.github/workflows/desktop.yaml` builds and tests the desktop app on Ubuntu,
macOS and Windows and uploads each platform's bundles. The workflow runs the
UI tests and the app crate's tests before packaging.
