<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/nh-downloader-mark-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/nh-downloader-mark-light.svg">
  <img src="assets/nh-downloader-mark-dark.svg" width="88" height="88" alt="NH Downloader logo">
</picture>

# NH Downloader

**A quieter way to download on Windows.**

A native download manager built with Rust and Slint. Multi-connection downloads, resume, categories, browser handover, and 176 plain-English settings — with no browser engine, no account, and no telemetry.

[![Version](https://img.shields.io/badge/version-0.2.0--alpha-303030?style=flat-square)](https://github.com/prantosmss/NH-Downloader/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2011%20x64-303030?style=flat-square)](#requirements)
[![License](https://img.shields.io/badge/license-Apache--2.0-303030?style=flat-square)](LICENSE)
[![Status](https://img.shields.io/badge/status-alpha-f5b942?style=flat-square)](https://github.com/prantosmss/NH-Downloader/releases)

[Live site](https://prantosmss.github.io/NH-Downloader/) · [Docs](AGENTS.md) · [Download](https://github.com/prantosmss/NH-Downloader/releases/latest) · [Report a bug](https://github.com/prantosmss/NH-Downloader/issues/new)

<a href="docs/screenshots/01-downloads-dark.png"><img src="docs/screenshots/01-downloads-dark.png" alt="NH Downloader's downloads screen, showing six files in different states, including a Bengali file name." width="100%"></a>

</div>

## Why NH Downloader

- **Native, not a web page in a frame.** The UI is Rust and Slint, with no Electron, WebView, or bundled browser.
- **Built for real downloads.** Multi-connection transfers, pause and resume, a queue, five categories, and global or per-file speed limits.
- **Plain language, every option.** 176 settings are searchable; everyday choices get friendly names, and technical names stay under Advanced.
- **Browser handover that keeps you signed in.** The add-on passes the link, cookies, referrer, user agent, and headers so gated downloads arrive intact.
- **Quiet by default.** No account, no telemetry, and no cloud dependency. The download engine listens on localhost only, with a fresh secret each run.
- **Small where it counts.** 13.8 MB idle in the tray in the last release measurement, with the download engine counted separately.

## Features

| Feature | What it does |
| --- | --- |
| **Downloads that continue** | Pause, resume, queue, or restart the app. Unfinished files pick up where they stopped instead of starting over. |
| **Disk-space guard** | Checks free space before a download starts, keeps unfinished bytes in a hidden folder beside the final file, and stops work before a drive runs out. Finishing shows its own progress, and the whole file is never blocked out unless you ask for it in Advanced. |
| **Five folders, one queue** | Documents, Music, Video, Programs, and Other. Files are sorted by type, and every category has its own save folder. |
| **Tray and compact popup** | Close the window and downloads keep going. Left-click the tray icon for a compact status list, or right-click for the menu. |
| **Browser add-on** | Chrome, Edge, Brave, and Firefox. Hands over signed-in downloads with cookies, referrer, user agent, and headers; nothing starts until you press Add. |
| **Calm in either theme** | Follows Windows or switches by hand, with reduced motion and correct Bengali shaping. Colour appears only where it carries state. |

## Screenshots

<table>
  <tr>
    <td width="50%"><a href="docs/screenshots/01-downloads-dark.png"><img src="docs/screenshots/01-downloads-dark.png" alt="Downloads screen with downloading, paused, queued, failed, retrying, and done rows." width="100%"></a></td>
    <td width="50%"><a href="docs/screenshots/02-settings-dark.png"><img src="docs/screenshots/02-settings-dark.png" alt="Settings screen with search, groups, a Changed filter, and plain-English labels." width="100%"></a></td>
  </tr>
  <tr>
    <td width="50%"><a href="docs/screenshots/04-add-dialog-dark.png"><img src="docs/screenshots/04-add-dialog-dark.png" alt="Add a download dialog with a link field, five category choices, and an Automatic folder option." width="100%"></a></td>
    <td width="50%"><a href="docs/screenshots/03-quick-popup-dark.png"><img src="docs/screenshots/03-quick-popup-dark.png" alt="Compact tray popup listing downloads with status pills and progress bars." width="100%"></a></td>
  </tr>
  <tr>
    <td width="50%"><a href="docs/screenshots/05-downloads-light.png"><img src="docs/screenshots/05-downloads-light.png" alt="The downloads screen in the light theme." width="100%"></a></td>
    <td width="50%"><a href="docs/screenshots/06-browser-setup-dark.png"><img src="docs/screenshots/06-browser-setup-dark.png" alt="Browser setup dialog with the add-on folder path, three steps, and a Connected confirmation." width="100%"></a></td>
  </tr>
</table>

<p align="center"><a href="https://prantosmss.github.io/NH-Downloader/#screenshots">See the full tour on the website</a></p>

## Website

The landing page lives in [`docs/`](docs/) and is published at **[prantosmss.github.io/NH-Downloader](https://prantosmss.github.io/NH-Downloader/)**. It is plain HTML, CSS, and a little JavaScript, with no build step.

[![The NH Downloader landing page](docs/screenshots/07-landing-desktop.png)](https://prantosmss.github.io/NH-Downloader/)

Also captured at phone width: [landing page on mobile](docs/screenshots/08-landing-mobile.png).

To preview it locally, serve the folder and open the printed address. Any static file server works; this checkout includes a dependency-free one:

```powershell
node tools/serve-docs.mjs
```

## Installation

### Requirements

Windows 11 x64. Windows 10 x64 has not been tested yet. macOS and Linux are not supported yet.

### Download the alpha

1. Open [Releases](https://github.com/prantosmss/NH-Downloader/releases/latest).
2. Download `NH-Downloader-0.2.0-alpha-Setup.exe` for a per-user install (no administrator prompt), or `NH-Downloader-0.2.0-alpha.zip` for the portable build.
3. Run the setup, or extract the ZIP and run `Install.cmd`.

The build is not code-signed yet, so Windows SmartScreen may ask for confirmation. Choose **More info** > **Run anyway** only when the file came from the official release. SHA-256 checksums are published as `SHA256SUMS.txt`.

### Build from source

You need Windows 11 x64, Rust stable, and PowerShell. The download component is not committed; fetch the pinned build once.

```powershell
powershell -ExecutionPolicy Bypass -File tools/fetch-engine.ps1
cargo run -p nh-app
```

For an optimized build:

```powershell
cargo build --release -p nh-app
```

The release binary is `target\release\nh-downloader.exe`. Put `aria2c.exe` beside it, or leave it in `crates\nh-app\resources\` during development. Set `NH_ENGINE_PATH` to override the location.

To build the installer and portable ZIP:

```powershell
powershell -ExecutionPolicy Bypass -File installer/build.ps1
```

The checks that CI runs:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Verified with Rust 1.100.0 on Windows 11. This checkout uses the `x86_64-pc-windows-gnu` target because Visual Studio Build Tools are not installed here; CI and release builds use the MSVC target.

## Usage

1. **Add a link.** Press **Add link**, paste a URL, choose a category, and press **Add**. Nothing starts until you confirm.
2. **Let it run.** Pause, resume, retry, or remove rows from the list. Close the window and the app keeps running in the tray.
3. **Check progress from the tray.** Left-click the tray icon for the compact status popup, or right-click for the menu.
4. **Hand over browser downloads (optional).** Open **Settings > Browser > Set up**, open a new tab in your browser, then load the add-on folder once. Chrome, Edge, and Brave use **Load unpacked**; Firefox uses **Load Temporary Add-on**. The dialog shows **Connected** when the add-on is ready.

The add-on is not in the browser stores yet. The one-time **Load unpacked** step is the browser's own security requirement, not a missing installer feature.

## Project structure

```text
crates/nh-app/        Native app: UI, download model, engine supervisor, settings
crates/nh-host/       Native messaging host used by the browser add-on
data/                 Generated option schema and reviewed friendly labels
docs/                 Static landing page and screenshots
extension/            Manifest V3 add-on for Chrome, Edge, Brave, and Firefox
installer/            Per-user Inno Setup package and portable ZIP build
tools/                Schema generator, pinned engine fetch script, docs preview server
design/               Design notes, measurements, and reference screenshots
assets/               Logo files
```

## Tech stack

| Layer | Choice |
| --- | --- |
| App | Rust + Slint. One native UI process, no browser engine. |
| Downloads | aria2 1.37.0, bundled and controlled over localhost JSON-RPC with a per-run secret. |
| Browser add-on | Manifest V3 and native messaging through `nh-host`. |
| Installer | Inno Setup 6, per-user, no administrator prompt. |
| Fonts | Inter and JetBrains Mono, embedded under the SIL Open Font License. |

## Roadmap

- [x] Native Slint shell, engine supervision, and a real download
- [x] Download list, queue, categories, tray, close-to-tray, pause and resume
- [x] Generated settings (176 options), search, Changed filter, reset, and restart banner
- [x] Browser handover, native host, and guided add-on setup for Chrome, Edge, Brave, and Firefox
- [x] Per-user installer and portable ZIP
- [x] Light theme, reduced motion, and the compact tray popup
- [ ] Auto-update and code signing
- [ ] Store listings for the browser add-on
- [ ] Torrent and magnet support
- [ ] Windows 10 verification and a clean-machine performance pass

## Contributing

Contributions are welcome. Keep the product rules in [AGENTS.md](AGENTS.md) intact: the technical stack stays invisible in the UI, colour is reserved for state, and the app stays native.

1. Open an issue before a large change.
2. Keep commits small and imperative.
3. Run the checks above.
4. Test on real NTFS drives when the change touches downloads, disk-space safety, or the installer.

The UI text rules, design tokens, and architecture notes are in [`AGENTS.md`](AGENTS.md) and [`design/notes.md`](design/notes.md).

## License

The source code in this repository is released under the [Apache License 2.0](LICENSE).

Bundled and third-party components keep their own licenses:

- **aria2** is licensed under GPLv2. Its license ships as `aria2-COPYING.txt` in the installer and lives at [`crates/nh-app/resources/COPYING`](crates/nh-app/resources/COPYING).
- **Slint** is used under its own license. Slint's license choice for the first stable release is still being confirmed; see the [Slint pricing and license options](https://slint.dev/pricing).
- **Inter** and **JetBrains Mono** are used under the SIL Open Font License. The license texts are in [`crates/nh-app/ui/fonts/`](crates/nh-app/ui/fonts/).

NH Downloader is not affiliated with aria2, Slint, or the browser vendors.

## Acknowledgements

- [aria2](https://aria2.github.io/) for the download engine.
- [Slint](https://slint.dev/) for the native UI toolkit.
- [Inter](https://rsms.me/inter/) and [JetBrains Mono](https://www.jetbrains.com/lp/mono/) for the type.
- [Inno Setup](https://jrsoftware.org/isinfo.php) for the installer.
- Everyone who reports a bug or tries an alpha build.
