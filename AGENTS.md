# AGENTS.md: Night Downloader

Read this file fully before changing anything. It is the source of truth for product rules, architecture, design and workflow. If code and this file disagree, ask the owner or fix whichever is wrong in the same change.

The canonical session handoff is [`PROJECT_STATE.md`](PROJECT_STATE.md) at the repository root. Read it first: it outranks this file on current state — what is verified, what is open, which figures are stale — while section 2 (product rules), section 4 (behaviours) and section 5 (design) stay the product truth.

## 1. What this is

Night Downloader is a fast, very lightweight download manager for Windows (first target), in the spirit of Internet Download Manager but modern and beautiful. It uses aria2 as its download engine, with a native Rust + Slint UI (no browser engine), a disk-space guard that never zero-fills the whole file, and a browser extension that works without setup.

The user-facing name is Night Downloader. The `night-downloader.exe` and `night-host.exe` names, the install and data folders, the native-host registration and the release filenames all use the `night` identifiers. These are internal identifiers, not branding. Builds before 0.7.0-alpha used the former identifiers; 0.7.0-alpha is a clean break and does not carry their data forward.

The owner's priorities, in order:
1. Lightweight like IDM: small installer, small idle memory, fast start.
2. Visually pleasing and calm: monochrome brand with colour only for state (see section 5).
3. Friendly to normal people. The engine is a black box (see section 2).
4. Fully tweakable for power users, without showing them technical jargon by default.

## 2. Product rules (non-negotiable)

**The technical stack is invisible to users.** Everything below applies to every string the user can see: labels, tooltips, errors, notifications, installer text, extension popups, log lines shown in the UI.

- Never show the words "aria2", "engine", "RPC", "sidecar", "native messaging", "falloc", "prealloc", "trunc", "split", "segment", "daemon", "conf", "TLS", "SSL", "protocol" or "piece", or any `--flag-name` in the normal settings path. Advanced mode may show a real option name, but every advanced row carries the "Advanced" marker.
- Use everyday names. Examples: "Connections per download" (not split), "Downloads at once" (not max-concurrent-downloads), "Folder for unfinished files" (not dir or partial), "Resume unfinished files" (not continue).
- The settings screen has six groups: Downloads, Saving, Network, Browser & pop-ups, Appearance and Advanced. Advanced is last, appears only when "Show advanced settings" is on, and opens with "For experts. Changing these can slow down or break downloads."
- Describe what a setting does in one plain sentence. Never print "Default: 5" under a row; the default appears only in the Reset link's tooltip, and Reset appears only after a value changed.
- Searching for a hidden technical term (for example "TLS") shows one "Found in Advanced settings" row with a Show action instead of the hidden option. With advanced on, every engine option is listed and searchable by its real name.
- Combine related engine options into one everyday row (for example amount plus share for free space, or connections plus automatic adjustment). The underlying options stay reachable in Advanced.
- Errors say what happened and what to do ("Connection lost · trying again (3 of 5)"), never raw error codes or exception text. Keep raw details in the log file for support.
- Power features (raw option editor, config import/export) live under an "Advanced" area and may use technical names there only if clearly marked as advanced. The default path never does.
- Settings still expose every engine option, generated from a schema that carries a friendly name and description for each (section 4.3).

When adding any UI text, ask: would my non-technical relative understand this? If not, rewrite it.

## 3. Stack and architecture

- Language: Rust (stable). UI: Slint (native, one process, no webview).
- Engine: `aria2c` as a child process (bundled binary), controlled over JSON-RPC on WebSocket, bound to `127.0.0.1` only, with a random secret per session. Only the Rust core talks to it. The UI and the browser extension never touch it directly.
- Use aria2's push notifications (download started, paused, completed, error) plus throttled `tellActive` polling. Do not poll when the window is hidden.
- Close to tray destroys the window. When the window is closed only the small core and the engine stay alive.
- Extension: Manifest V3 plus Native Messaging, talking to a tiny `night-host` binary that forwards to the running app (starting it if needed). The setup registers the host for Chrome, Edge, Brave and Firefox so users never copy IDs or set ports. Chrome, Edge and Brave do not let a setup program add a local extension silently. Chrome gets an opt-in automatic setup that drives Chrome's own "Load unpacked" flow through one local script; the same offer is always available in Settings > Browser, and other browsers stay manual. A store listing removes the one-time step.
- Windows first. Keep OS-specific code behind small modules (`platform/`) so macOS/Linux can follow, but do not spend time on them yet.

### 3.1 Workspace layout

```
Cargo.toml                  workspace
crates/night-app/           the application (UI, core, engine supervisor)
  build.rs                  compiles Slint
  ui/                       .slint files (tokens.slint is the design tokens)
  src/main.rs               startup, tray, window lifecycle
  src/engine/               start/stop the engine, build its arguments
  src/rpc/                  JSON-RPC client (requests, notifications)
  src/settings/             option schema, load/save, friendly names
  src/model/                download list model shown by the UI
  src/ui_state.rs           settings screen state (search, groups, reset)
  src/ipc.rs                local pipe used by the browser helper
  src/platform/             Windows helpers (theme, disk checks, instance, browsers)
crates/night-host/          tiny native messaging host for the extension
data/aria2-options.json     option schema (friendly names, scope, defaults)
data/option-friendly.json   reviewed labels and descriptions for everyday options
extension/                  MV3 browser extension (Chrome/Edge/Brave, Firefox)
installer/                  per-user Inno Setup script, portable ZIP installer, release packaging
tools/                      schema generator, Chrome add-on setup script, asset helpers
.github/workflows/          CI checks, site deployment and tag-driven GitHub releases
assets/                     logo files (dark and light)
design/                     design notes and link to the UI mock
dist/                       packaged release output (ignored by git)
AGENT_PROMPT.md             the task prompt for the implementing agent
```

## 4. Key behaviours

### 4.1 Disk-space safety
The space kept free on a drive is one size per drive: one for the Windows drive (default 10 GB) and one for other drives (default 1 GB). Both live under Settings > Storage. Zero turns that rule off. No floor value may be hardcoded outside the `DEFAULT_` constants. Under each size, show the live result for the drive in use: "On C: (476 GB) this keeps 10 GB free · 37 GB free now". If the Windows drive size is below 2 GB, show an amber warning but still allow it. Fail closed: if free space cannot be read, the download is refused with a plain message, in Add, Resume and the watchdog. The resume buffer is a setting, not a constant.

Every download writes to a staging folder and moves to its finished folder only after all bytes arrive. With no separate "Folder for unfinished files", the staging folder is the hidden `.unfinished` folder inside the finished folder, so the final move is a rename on the same drive. A finish on another drive copies, verifies the length and both ends, then deletes the source, with a "Finishing up…" row and progress. The app never splits or merges files, and it guards both the staging drive and the finished drive before an add and again before the copy.

Never zero-fill the whole file. The engine starts with `--file-allocation=none`, every download states its allocation mode explicitly, and tests fail on `prealloc` or an unknown mode. The default is "None (recommended)". Advanced "File allocation" offers "Reserve space (fast)"; it may use `falloc` only when the remaining bytes fit free space minus the floor (after space promised to other downloads on that drive), the staging drive is a local fixed NTFS volume, and a capability probe proves the fast path works without a zero-fill fallback. Otherwise use `none` and keep the row note "Reserved space isn't available here, downloading normally." Full-length `trunc` stays behind Settings > Advanced > "Show unsafe options" and follows the same guard. Never emit a mode the guard did not choose.

Even in `none` mode, create the staging file and mark it sparse (`FSCTL_SET_SPARSE`) before the engine opens it. Multi-connection downloads write the first bytes of every part out of order; on a non-sparse Windows file NTFS allocates and zero-fills the whole range up to the furthest part, which looks like preallocation. The file still grows as bytes arrive; the sparse flag only stops the holes from consuming disk.

Before every add, resolve the destination drive and the folder where bytes will be written, read free space off the UI thread, and require the bytes still missing plus any cross-drive copy plus the floor. Subtract the space promised to other active downloads on the same drive. Unknown sizes are allowed and covered by the watchdog. If the check fails, nothing is written. Show "Not enough space on C: (needs 45 GB, 37 GB free, 10 GB kept free). Free up space or choose another folder." with Choose folder / Cancel.

While downloads run, poll the drives they use every 250–500 ms, slower when idle. Use the bytes still missing, not the whole file, when judging the floor. Stop the affected downloads when free space reaches the floor or is within the write rate times two seconds. Save the app-level pause first, then ask the local control channel with a 2 s confirmation; if the process does not answer, stop it and restart it, restoring downloads on other drives and never resubmitting paused or removed work. Mark the rows "Stopped" with the drive and reason and never retry them automatically. Warn once per incident, use a notification-area balloon when the window is hidden, and only offer Resume once the drive is above the floor plus the configured resume buffer. Record findings in `design/notes.md`.

A heartbeat pings the control channel every 1.5 s with a 1.5 s timeout. After three misses, active rows show "Working on it…" with a plain note; a short grace lets a user action lead, then the app restarts the process. Pause and Remove are app-level first: persist to `app-state.json` keyed by link and folder, update the row, then ask the process with a 3 s timeout. A silent process is killed and restarted, then reconciled by identifier and resume marker; paused and removed downloads stay that way, and a failed restart is tried again after a short pause. A reserving row shows "Preparing…" until bytes move.

Startup checks a leftover process id against the bundled binary path, uses a fresh port and secret, repairs a damaged saved list with a backup, and marks a partial file without its resume marker "Start over". A link that crashed the process more than twice is not submitted again automatically; Retry clears that history.

### 4.2 Downloads
Multi-connection downloads, pause/resume, queue, categories with save folders, per-file speed limit and a global limit. Download rows show a continuous progress bar with a percentage and a flat status pill (icon + label). Finished rows replace the bar with a success check and a Done pill. Color marks failed (danger), paused/retrying (warning) and done (success). Connection count, when shown, is plain text in the meta line.

### 4.3 Settings schema
`data/aria2-options.json` lists every engine option plus the app's composite rows. Each entry carries: `name` (internal), `label` (friendly), `description` (one plain sentence), `type` (`bool`, `int`, `enum`, `size`, `path`, `list`, `url`, `text`, `choice_map`, `shared_int`, `zero_toggle`), `default`, `category` (one of the six groups), `scope` (`instant` = changeable while running, `each_download` = set per download, `after_restart` = needs restart), `mode` (`general` or `advanced`), and optional `technical` (the real name shown in Advanced), `unit`, `min`, `max`, `step`, `zero_label`, `adjust`/`adjust_label`, `options`, `choices`, `risk`/`warning`.

A general entry never carries a technical caption, and its label, description, choices and warning pass the whole-word check against `data/banned-terms.json`. An advanced entry must carry `technical`; the row shows it as a mono caption with a copy button. Composite rows (`choice_map`, `shared_int`, `zero_toggle`) write their underlying options and leave those options listed in Advanced, so no engine option disappears.

The settings UI is generated from this file: six-group nav, search (technical names included when Advanced is on), "Changed" filter, per-row Reset with the default in its tooltip, a "Needs restart" tag and the restart banner. Defaults are not printed as a permanent line under a row. Generate the full file from the aria2 manual with `tools/gen-options.ps1`, then review labels by hand. Never hand-build one screen per option.

### 4.4 Extension
Intercept browser downloads, cancel the browser's own, and hand over URL, referrer, cookies, user agent and headers so signed and logged-in links work. Right-click "Download with Night Downloader". Rules by file type, minimum size, and site allow/ignore lists. If the app is not running, start it through the host. If that fails, let the browser download normally. A handover opens the Add dialog with the link filled in; nothing starts until the user presses Add. Cancel the browser's own copy in its filename phase so its save-location prompt never appears for a handed-over download; where the browser has no such phase, cancel as soon as the download is created.

The setup only installs the add-on files and registers the native host; it never offers or runs the Chrome setup. The app offers the add-on once after the first normal launch, and only when Chrome is found and the add-on is not already installed. The offer asks “Set it up for me” or “I’ll do it myself”; a browser handoff start, a preview, or an answer already given never shows it again. Settings > Browser > Set up always offers the same automatic setup for Chrome, and the manual flow for every browser. Automatic setup opens Chrome with the last-used profile, opens its extensions page, turns on Developer mode, adds the installed `browser` folder through Chrome's own "Load unpacked" step, and leaves Developer mode on because turning it off disables the add-on. Chrome may show a developer-mode notice; everything stays local, and no enterprise policy is written.

The card shows "Not set up yet", "Setting up…", "Ready", "Not connected" or "Couldn't set it up", plus "Developer mode: On — needed for the Chrome add-on." "Ready" means Chrome has the add-on and Developer mode is on; turning Developer mode off later makes it "Not connected". A failure is non-fatal: the dialog offers "Try again" and the manual steps, and the rest of the setup finishes normally. For manual setup, open the browser on the last-used Chrome profile through the same script, show the add-on folder, and let the user complete Chrome's own step. When the add-on loads, it sends a small "hello" through the host; Settings > Browser also reads Chrome's profile files so the status is right even before a hello arrives. The one-time step goes away when the add-on is in each store.

### 4.5 Download windows
One window per download, NOT a shared list and NOT a mini copy of the main window. Three windows keyed by download id (gid):
- **Add window** (one per captured link): probes the link first, then shows editable file name, size, "Resume supported: Yes/No", category, save folder, free space on that drive, and the inline red space-check message before the user presses anything. Option for when the file already exists (rename / replace / show existing).
  Buttons: Download, Download later, Cancel.
- **Progress window** (opens on Download): name, link, status, size, downloaded, speed, time left, per-connection parts bar.
  Buttons: Pause/Resume, Cancel, Hide. Closing or hiding never stops the download. Optional speed limit and "When finished" action.
- **Done window** (replaces Progress on completion): Open, Open folder, Close, "Don't show this again".

Settings: "Show Add window for browser downloads", "Show progress window", "Show window when finished".

Implementation: each window is its own Slint component instance in a `HashMap<gid, ProgressWindow>` on the UI thread. Update only open windows, drop on close, cap at 8 open windows. The existing quick list stays as the tray's right-click "Quick View" entry; a left click on the tray icon toggles the main window.

### 4.6 Categories and file types
Eight built-in categories, in this order: Documents, Music, Video, Images, Compressed, Programs, Games, Other. Each gets its own folder; the new rows default to `<Downloads>\<Category>` from `platform::default_download_dir()`, the same source as the older rows, so Reset and the Changed filter keep working. Saved settings from the five-category list gain the new rows and are reordered; a folder the user chose is never replaced.

The list is data in `crates/night-app/src/settings/categories.rs`, one row per category plus the order. Never hand-build a category list, a chip row or a settings group per category in the UI. Detection order is compound archive tails first, then an exact known extension, then a three-digit tail after `.7z`/`.zip`/`.rar`, then `.r00`/`.z01` volume tails, then Other. The exact extension winning before the split rules is what keeps `game.z64` a Games ROM. `.bin`, `.dat`, `.sav` and `.torrent` stay Other on purpose.

Games is automatic and manual. Only unambiguous game formats belong in its table: cartridge and ROM dumps, game content packages, Minecraft worlds and add-ons, Sims and Roblox files, and `.unitypackage`. Anything a normal program or archive can also be — `.exe`, `.msi`, `.zip`, `.7z`, `.rar`, `.iso`, `.jar`, `.apk`, `.pkg` — stays in Programs or Compressed, and the user chooses Games in the Add window. Never move an ambiguous format into Games.

### 4.7 Update check
The app checks once on every start, including a browser handoff start, and debug builds check too. `NIGHT_NO_UPDATE_CHECK=1` is the only opt-out and exists for tests and screenshots. The feed is the release asset first — `https://github.com/prantosmss/night-downloader/releases/latest/download/latest.json`, written by the release workflow — and the Pages copy second, so a new tag is visible the moment it publishes. A transient failure is retried once, then the check stays quiet.

Nothing waits for downloads. A visible, unminimized window gets the prompt as soon as the answer arrives; running downloads add the plain line "Finish or pause your downloads first." and the Update now guard still refuses to start the setup. A hidden or minimized window gets one information balloon and the prompt opens the next time the window is shown. Choosing Later, opening the download page, or closing the prompt dismisses that offer for the session only; the next start offers again. The About screen's manual check is separate.

## 5. Design system

The UI mock lives in the design canvas linked in `design/README.md`. Match it. Tokens (also in `crates/night-app/ui/tokens.slint`):

| Token | Dark | Light |
|---|---|---|
| bg (app, inputs) | #080808 | #ffffff |
| surface (cards, dialogs) | #141414 | #f5f5f5 |
| border (1px hairlines) | #303030 | #e5e5e5 |
| text | #ffffff | #080808 |
| text-2 (body, labels) | #a3a3a3 | #666666 |
| text-3 (hints) | #8a8a8a | #6b6b6b |
| primary button bg / fg | #ffffff / #080808 | #080808 / #ffffff |
| danger (failed, errors, destructive) | #ff6b6b | #c62828 |
| warning (paused, retrying, risky, restart) | #f5b942 | #8a5a00 |
| success (done check only) | #4ade80 | #1b7a3a |

Semantic text must reach 4.5:1 on its surface. Tints behind pills and banners are the same color at 10-12% alpha with a 1px border of the same color at about 40% alpha. There are no solid colored fills.

Rules:
- Brand and chrome are monochrome. Color is reserved for state (danger, warning, success), always paired with an icon and label. No accent colors, gradients, glow or patterns.
- Exactly one white (primary) button per screen or dialog. Everything else is outlined or ghost. Filled states appear only on hover or press.
- Inputs are cut into their card: input background is `bg`, card background is `surface`.
- Type scale: body 14px/500, item titles 15-16px/600, page and dialog titles 20-32px/700, secondary 13px/500. Nothing is below 12px. Uppercase mono micro-labels are only for small section tags, 12px/500 with about 0.04em spacing. Buttons, links, toggles and menu items are sentence case 13-14px/500-600. Mono is only for numbers and technical values.
- Inter plus JetBrains Mono. Bengali text must render correctly (check shaping and font fallback).
- Corners: 8-12px on cards and dialogs, 6px on buttons and inputs, fully rounded on pills and progress bars. Spacing is on a 4px grid.
- Controls are 40px high (32px compact) and every clickable thing has a 32x32 hit area, hover, focus ring, pressed and disabled states, a tooltip or accessible label, and a pointer cursor.
- Progress is one continuous 6px bar with fully rounded ends: border token track, text token fill. The fill starts at the track's left edge, never centred, and keeps a minimum rounded sliver once progress is above zero. Never segmented or striped. The percentage sits in a fixed 40px slot beside the bar. Done rows hide the track and the percentage; queued rows show an empty track.
- Motion is 150-300ms ease-out and is disabled under reduced motion.
- Follow the system theme by default with a manual dark/light override. Text contrast must meet 4.5:1 in both themes.
- `tokens.slint` is the only place colors, type sizes, weights, radii, spacing and control heights are defined. A test fails on hex colors or raw font sizes outside it.

## 6. Performance budgets (measure, do not guess)

Track these in `design/notes.md` at every milestone, measured as private working set in Windows Task Manager:
- Idle in tray (no window): target under 20 MB for the app (the download engine counted separately).
- Window open, 8 rows: target under 60 MB.
- Cold start to tray: under 1 second.
- Installer: as small as possible; record the size per milestone.
Compare against IDM on the same machine. If a budget is missed, say so plainly and propose a fix; do not quietly relax the budget.

## 7. Working agreements

- Windows is the primary platform. Test on real NTFS drives.
- Keep dependencies few. Justify each new crate in the PR/commit message. Prefer the standard library and small crates.
- No `unwrap()` or `expect()` outside tests and startup invariants. Use `anyhow` in the app and `thiserror` for library-style modules.
- Never block the UI thread. All engine and network work runs on the async runtime and updates the UI through Slint's `invoke_from_event_loop` or weak handles.
- Log with `tracing` to a file. Log lines are for support, not for users.
- Secrets (engine session token) are generated per run, never logged, never stored.
- Keep functions small and testable. Unit-test pure logic: argument building, schema parsing, status mapping, rule matching.
- Formatting and lints must pass: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`.
- Run `cargo test --workspace` before saying a task is done. If something could not be run (no network, no Windows), say exactly what was not verified.
- Commits: small, imperative subject line, one logical change each. Do not bundle formatting changes with logic.
- Do not add telemetry or any network calls other than downloads, the optional update check, and local engine control.

## 8. Do not

- Do not use Electron, Tauri, a webview, or any browser engine in the app.
- Do not use color for decoration or branding. Use only the danger/warning/success tokens, and only for state, always with an icon and label.
- Do not show technical terms to users (section 2).
- Do not hand-write per-option settings screens.
- Do not expose the engine's control port beyond localhost or without the secret.
- Do not change the logo geometry. Use the files in `assets/`.

## 9. Open decisions (ask the owner, do not assume)

1. Windows-only first release, or cross-platform from day one? Default assumption: Windows first.
2. Torrents and magnet links in the first release? Default assumption: HTTP/HTTPS/FTP first, torrents next.
3. Slint license: confirm which option (GPLv3, royalty-free desktop license, or commercial) fits how the owner will distribute, before the first public release.
4. Tray icon at 16 px needs a simplified mark (the three bars get too thin). Design it before shipping.

## 10. Milestones

1. Spike: Slint window with the dark tokens and a Bengali filename row; start the engine; add one download and watch it progress; verify the disk-space preflight on NTFS; measure memory.
2. Core: download list, Add dialog, queue, categories, tray and close-to-tray, pause/resume.
3. Settings: schema generator, generated settings screens, Reset, Changed filter, restart banner.
4. Extension: host binary, per-browser registration in the setup, opt-in automatic Chrome add-on setup with a manual fallback, Chrome and Edge first, then Firefox.
5. Polish: light theme, motion, reduced motion, performance pass against the budgets.
6. Release: installer, auto-update, store submissions.

## 11. Versioning and releases

- Alpha releases are named `0.1.0-alpha`, `0.2.0-alpha`, `0.3.0-alpha` and so on.
- A significant new feature, or a significant change to an existing one, bumps the minor number: `0.10.0-alpha` becomes `0.11.0-alpha`.
- A bug fix or a small refactor bumps only the last digit: `0.10.0-alpha` becomes `0.10.1-alpha`.
- The release tag is `v` plus the exact workspace version (`v0.10.1-alpha`), and it must match `Cargo.toml`.
- Bump every copy in the same commit: `Cargo.toml` (and `Cargo.lock`), the installer scripts, `README.md`, and the landing page.
- Browser add-on versions are plain integers because the browser stores require it. They version separately from the app.
