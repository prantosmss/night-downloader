<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/night-downloader-mark-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/night-downloader-mark-light.svg">
  <img src="assets/night-downloader-mark-dark.svg" width="88" height="88" alt="Night Downloader logo">
</picture>

# Night Downloader

**A download manager that cares about you**

A lightweight Windows download manager with pause and resume, tidy folders, browser handover, and plain-English settings. No account, no telemetry, and nothing to configure before your first file.

[![Version](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fprantosmss.github.io%2Fnight-downloader%2Flatest.json&query=%24.version&label=version&style=flat-square&color=303030)](https://github.com/prantosmss/night-downloader/releases)
[![Installer](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fprantosmss.github.io%2Fnight-downloader%2Flatest.json&query=%24.installer.sizeLabel&label=installer&style=flat-square&color=303030)](https://github.com/prantosmss/night-downloader/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Windows%2011%20x64-303030?style=flat-square)](#requirements)
[![License](https://img.shields.io/badge/license-Apache--2.0-303030?style=flat-square)](LICENSE)

[![Download for Windows](https://img.shields.io/badge/Download-Windows%2011%20setup-303030?style=flat-square&labelColor=080808)](https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe)

[Live site](https://prantosmss.github.io/night-downloader/) · [Download](https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe) · [Release notes](https://github.com/prantosmss/night-downloader/releases) · [Report a bug](https://github.com/prantosmss/night-downloader/issues/new)

<a href="docs/screenshots/01-downloads-dark.png"><img src="docs/screenshots/01-downloads-dark.png" alt="Night Downloader's downloads screen, showing six files in different states, including a Bengali file name." width="100%"></a>

</div>

## Why Night Downloader

- **See what is happening at a glance.** Every download shows one clear status, a live progress bar, speed, and time left — in the window or from the tray.
- **Files land where they belong.** Documents, Music, Video, Images, Compressed files, Programs, Games, and Other each get their own folder, and the queue keeps everything moving in order.
- **Your drive never fills up by surprise.** Free space is checked before a download starts, unfinished bytes stay out of sight, and work stops safely before a drive runs out.
- **Signed-in downloads still work.** The optional browser add-on hands over the sign-in details the page needs, so files behind a login arrive intact — and nothing starts until you press Add.
- **Close the window, keep downloading.** The app steps back to the tray and keeps going. Left-click the tray icon to open or close the main window; right-click and choose **Quick View** for the compact status list.

## Screenshots

<p align="center">
  <a href="docs/screenshots/03-disk-space-dark.png"><img src="docs/screenshots/03-disk-space-dark.png" alt="A message explaining that a download needs more space than the drive has free, with Choose folder and Cancel actions." width="720"></a><br>
  <sub>Space is checked before anything is written.</sub>
</p>

<p align="center">
  <a href="docs/screenshots/05-tray-dark.png"><img src="docs/screenshots/05-tray-dark.png" alt="The compact tray list showing four downloads with progress bars and a note that downloads keep running." width="360"></a><br>
  <sub>Progress stays one click away in the tray.</sub>
</p>

<p align="center"><a href="https://prantosmss.github.io/night-downloader/#screenshots">See the screens, dark and light, on the website</a></p>

## Website

The landing page lives in [`docs/`](docs/) and is published at **[prantosmss.github.io/night-downloader](https://prantosmss.github.io/night-downloader/)**. It is plain HTML, CSS, and a small amount of JavaScript, with no framework and no runtime build.

The current version, installer size, release date, checksum, and release-notes link come from [`docs/latest.json`](docs/latest.json). On a tag push the release workflow regenerates that file, commits it to `main`, requests a Pages build and starts CI; the branch-backed Pages deploy serves `docs/` from `main`. Edit the file through the generator rather than by hand:

```powershell
node tools/make-latest-json.mjs --dist dist --published-at "2026-12-04T08:52:12Z"
```

The site's colours, shape, spacing, control heights, type, motion, and fonts are generated from the app's design tokens:

```powershell
node tools/gen-site-tokens.mjs
node tools/check-site.mjs --local
node tools/build-site.mjs --out _site
```

To preview locally, serve the folder and open the printed address. Any static file server works; this checkout includes a dependency-free one:

```powershell
node tools/serve-docs.mjs
```

The 404 page is available at `/night-downloader/404.html`, which mirrors the path GitHub Pages uses for the project site.

## Installation

### Requirements

Windows 11 x64. Windows 10 x64 has not been tested yet. macOS and Linux are not supported yet.

### Download for Windows

1. Open the [latest release](https://github.com/prantosmss/night-downloader/releases/latest).
2. Download `Night-Downloader-Setup.exe` for a per-user install (no administrator prompt), or `Night-Downloader.zip` for the portable build.
3. Run the setup, or extract the ZIP and run `Install.cmd`.

The build is not code-signed yet, so Windows SmartScreen may ask for confirmation. Choose **More info** > **Run anyway** only when the file came from the official release. `SHA256SUMS.txt` covers every asset, and the website shows the current installer checksum.

### Build from source

You need Windows 11 x64, Rust stable, and PowerShell. The download component is not committed; fetch the pinned build once.

```powershell
powershell -ExecutionPolicy Bypass -File tools/fetch-engine.ps1
cargo run -p night-app
```

For an optimized build:

```powershell
cargo build --release -p night-app
```

The release binary is `target\release\night-downloader.exe`. Put `aria2c.exe` beside it, or leave it in `crates\night-app\resources\` during development. Set `NIGHT_ENGINE_PATH` to override the location.

To build the installer and portable ZIP:

```powershell
powershell -ExecutionPolicy Bypass -File installer/build.ps1
```

The checks that CI runs:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node tools/gen-site-tokens.mjs --check
node tools/check-site.mjs --local
```

Verified with Rust 1.100.0 on Windows 11. This checkout uses the `x86_64-pc-windows-gnu` target because Visual Studio Build Tools are not installed here; CI and release builds use the MSVC target.

## Usage

1. **Add a link.** Press **Add link**, paste a URL, choose a category, and press **Add**. Nothing starts until you confirm.
2. **Let it run.** Pause, resume, retry, or remove rows from the list. Close the window and the app keeps running in the tray.
3. **Check progress from the tray.** Left-click the tray icon to open or close the main window. Right-click and choose **Quick View** for the compact status popup.
4. **Hand over browser downloads (optional).** The first time the app opens, choose **Set it up for me** on Chrome, or open **Settings > Browser > Set up** later. The app opens Chrome, turns on Developer mode, and adds the add-on for you. Edge, Brave, and Firefox keep the few manual steps: the app opens the browser's add-on page and folder; use **Load unpacked** on Edge or Brave, and **Load Temporary Add-on** on Firefox. The dialog shows **Ready** or **Connected** when the add-on is working.

The add-on is not in the browser stores yet. Chrome can add it for you; other browsers still need their own one-time step. That step is a browser security requirement, not a missing installer feature.

## Project structure

```text
crates/night-app/        Native app: UI, download model, engine supervisor, settings
crates/night-host/       Native messaging host used by the browser add-on
data/                 Generated option schema and reviewed friendly labels
docs/                 Static landing page, release metadata, and screenshots
extension/            Manifest V3 add-on for Chrome, Edge, Brave, and Firefox
installer/            Per-user Inno Setup package and portable ZIP build
tools/                Schema generator, engine fetch, screenshot and site scripts
design/               Design notes, measurements, and reference screenshots
assets/               Logo files
```

## Built with

| Layer | Choice |
| --- | --- |
| App | Rust + Slint. One native UI process, no browser engine. |
| Downloads | aria2 1.37.0, bundled and controlled over localhost JSON-RPC with a per-run secret. |
| Browser add-on | Manifest V3 and native messaging through `night-host`. |
| Installer | Inno Setup 6, per-user, no administrator prompt. |
| Fonts | Inter and JetBrains Mono, embedded under the SIL Open Font License. |
| Website | Plain HTML, CSS, and JavaScript; release metadata generated into `docs/latest.json`. |

## Roadmap

- [x] Native Slint shell, engine supervision, and a real download
- [x] Download list, queue, categories, tray, close-to-tray, pause and resume
- [x] Generated settings for every engine option, with search, Changed filter, reset, and restart banner
- [x] Browser handover, native host, opt-in automatic Chrome add-on setup, and guided setup for Edge, Brave, and Firefox
- [x] Per-user installer and portable ZIP
- [x] Light theme, reduced motion, and the compact tray popup
- [x] Plain-HTML landing page with generated release metadata and stable download links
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

- **aria2** is licensed under GPLv2. Its license ships as `aria2-COPYING.txt` in the installer and lives at [`crates/night-app/resources/COPYING`](crates/night-app/resources/COPYING).
- **Slint** is used under its own license. Slint's license choice for the first stable release is still being confirmed; see the [Slint pricing and license options](https://slint.dev/pricing).
- **Inter** and **JetBrains Mono** are used under the SIL Open Font License. The license texts are in [`crates/night-app/ui/fonts/`](crates/night-app/ui/fonts/).

Night Downloader is not affiliated with aria2, Slint, or the browser vendors.

## Acknowledgements

- [aria2](https://aria2.github.io/) for the download engine.
- [Slint](https://slint.dev/) for the native UI toolkit.
- [Inter](https://rsms.me/inter/) and [JetBrains Mono](https://www.jetbrains.com/lp/mono/) for the type.
- [Inno Setup](https://jrsoftware.org/isinfo.php) for the installer.
- Everyone who reports a bug or tries an early build.
