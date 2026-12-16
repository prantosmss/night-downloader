# Design notes and measurements

## Spike environment (milestone 1)

- Date: 2026-11-24
- Windows 11, x64, NTFS on C:, D:, E:, F:, G:
- Rust 1.100.0, `x86_64-pc-windows-gnu` toolchain
  (no Visual Studio Build Tools installed on this machine; the GNU target is
  self-contained. Production builds should use MSVC once the build machine has
  the MSVC toolchain. Slint 1.19 and all current dependencies build on GNU.)
- Download component: stock aria2 1.37.0, official win-64bit build
  (pinned in `tools/fetch-engine.ps1`).

## Spike result (milestone 1)

- Native Slint window with the dark palette, embedded Inter and JetBrains Mono,
  one primary action per screen, and a centered Add dialog. Screenshots:
  `design/screenshots/downloads-eight-rows.png`,
  `design/screenshots/add-dialog.png`, `design/screenshots/live-download.png`.
- Empty state, rows with a progress bar and one status word, live speed and ETA.
- The download component starts on an OS-assigned 127.0.0.1 port with a fresh
  secret per run and stops with the app. A failed start shows a plain notice.
- A real throttled download ran end to end and the finished file matched its
  source byte for byte.
- Not in this milestone: tray, queue, categories, pause/resume, settings UI,
  extension host registration, installer. They follow in later milestones.

## Disk-space safety (supersedes the reservation spike)

The first spike tried to reserve the whole file up front. That is now rejected:
a full reservation can fill a drive before any data arrives, and the stock
Windows fast path is not safe for a normal user. The measurement below is kept
as a warning.

Test setup: 100 MiB payload served over local HTTP by a throttled test server,
stock aria2 1.37.0. File length, valid-data length and free space were sampled
during the test.

**The first measurement was wrong and is preserved here as a warning.** Running
`--file-allocation=falloc` appeared to reach the full 100 MiB in 163 ms, but the
test killed the process as soon as the logical length changed. The Windows
implementation first sets the end of file and then tries `SetFileValidData`.
That call needs `SeManageVolumePrivilege`, which a normal user does not hold.
aria2 logs the failure and silently falls back to filling the entire file with
zeros, blocking the whole engine. A normal app launch produced:

```
[WARN] Gaining privilege SeManageVolumePrivilege failed.
[WARN] --file-allocation=falloc will not work properly.
[WARN] File allocation (SetFileValidData) failed ... File will be allocated by filling zero,
which blocks whole aria2 execution. Run aria2 as an administrator ...
```

| Method | Time to real reservation | Admin needed | Notes |
|---|---:|---|---|
| stock `falloc` | 2.25 s per 100 MiB (zero-fill fallback) | yes for the fast path | Blocks the engine; grows linearly with file size. Rejected. |
| stock `prealloc` | 2.25 s per 100 MiB | no | Also zero-fills; same blocking cost. Rejected. |
| `SetFileInformationByHandle(FileAllocationInfo)` + set EOF | **8 ms for 512 MiB** | no | Reserves clusters and sets length in one metadata call. Rejected for the product: it still commits the full size before the bytes arrive. |

**Decision (implemented):** the normal path never reserves or zero-fills the
whole file. The engine starts with `--file-allocation=none` and every download
states its mode explicitly; a unit test rejects `prealloc` and any unknown mode.
An opt-in Advanced fast-reservation choice may use `falloc` only after the
guarded checks described below, and `trunc` stays behind the unsafe switch.

A multi-connection download writes the first bytes of every part at once. On an
ordinary Windows file that makes NTFS extend and zero-fill the whole range up
to the furthest part, even with `--file-allocation=none`; the guarded mode alone
does not prevent it. A 5 GB browser test left a 3.1 GB file after 8 MB arrived,
fully allocated. The staging file is now created and marked with
`FSCTL_SET_SPARSE` before the engine opens it. A 1 GiB local test with 16
connections showed a 960 MiB logical file after 1.5 MB arrived, with only the
written clusters allocated; the same test on an ordinary file allocated the
whole 960 MiB. The file still grows as bytes arrive, and a finished file is
fully written, so the flag has no effect on the saved result.

The default policy:

- Before every add, resolve the drive and the folder where bytes will be
  written, read free space off the UI thread, and require the bytes still
  missing plus the drive's floor. Subtract bytes promised to other active
  downloads on the same drive. Unknown sizes are allowed and covered by the
  watchdog. The floor is one size per drive: defaults 10 GB on the Windows
  drive and 1 GB elsewhere. Both sizes and the resume buffer live under
  Settings > Storage. A size of 0 turns that rule off. If free space cannot be
  read, the add, the resume and the watchdog all refuse with a plain message
  rather than guessing.
- The Storage screen shows the live result under each size, for example
  "On C: (476 GB) this keeps 10 GB free · 37 GB free now". A Windows-drive
  size below 2 GB shows an amber warning but still allows the setting
  (`storage-dark.png`, `storage-light.png`).
- The size probe is a dry run: `dry-run=true` reports the real `totalLength`
  (45 GB for a 45 GB header) and creates no file. `pause=true` reports 0, so it
  cannot be used for this. A dry run still queues behind
  `max-concurrent-downloads`, so the probe raises the limit by one and restores
  it afterwards.
- While downloads run, the watchdog polls the involved drives every 400 ms
  (2 s when idle). It stops affected downloads at the floor, confirms the
  pause within 2 s, and hard-kills and restarts an unresponsive process. Rows
  become "Stopped" with the drive and reason; they never retry on their own.
  Resume is offered once free space is above the floor plus the configurable
  resume buffer (default 2 GB).
- The engine process is placed in a Windows Job Object with kill-on-close. The
  process id is stored in `engine.pid`, and a leftover is only stopped after its
  image path is checked against the bundled binary. A graceful shutdown is
  tried first; a hung process is killed and restarted.
- After a hard kill, the app checks the partial file and its `.aria2` resume
  marker. A file without its marker is marked "Start over" instead of pretending
  it can resume. Discarding an unfinished file deletes both and shows the space
  it frees.

**Not yet verified on real hardware:** a 2 GB VHD refusing an oversized
download, filling a real volume until a fitting download stops within about one
second, the Job Object under Task Manager "End task", and the notification-area
balloon while the window is hidden. These need a Windows test pass on NTFS
drives; the unit tests cover the pure policy and argument building.

## Large-download hardening (2026-12)

The alpha failures came from three places: a whole-file reservation could fill
the drive before useful bytes arrived, a slow or silent download component
looked alive while the UI kept polling it, and a cross-drive finish could block
the window or leave the moved file unclear. The policy now:

- Default staging is `<finished>/.unfinished`, hidden, on the same drive, so a
  normal finish is a rename. Settings > Storage > "Folder for unfinished files"
  still overrides it. A cross-drive finish copies to a temporary name, syncs,
  checks the length and both ends, renames into place, then deletes the source.
  The row shows "Finishing up…" and a percentage, and both drives are checked
  before the add and again before the copy. A stale `.nhpart` from a crash is
  replaced on the next attempt.
- Every add emits `file-allocation` explicitly. `none` is the default. The
  guarded fast choice uses `falloc` only when the remaining bytes fit the
  staging drive after the floor and promises, the volume is local fixed NTFS,
  and a probe of the fast Windows path succeeds. Otherwise the row keeps
  "Reserved space isn't available here, downloading normally." `trunc` is
  hidden behind "Show unsafe options"; `prealloc` is never emitted.
- A 1.5 s heartbeat pings `getVersion` with a 1.5 s timeout. Three misses mark
  rows "Working on it…" and show the plain reconnect note; after a short grace
  the process is killed and restarted. A failed restart is retried after 20 s.
  Rows that were preparing show "Preparing…" until bytes arrive.
- Pause and Remove write `app-state.json` first, keyed by link and folder.
  Then the component gets 3 s to confirm. Silence means kill, restart, and
  reconcile by identifier and resume marker; paused and removed downloads are
  not resubmitted. A remove requested while a cross-drive copy is running is
  persisted immediately, so a crash cannot bring the row back. The disk
  watchdog saves the same app-level pause before asking the process, and a
  failed restart waits 20 s instead of retrying on every tick.
- Startup validates a leftover process id against the bundled binary path,
  picks a fresh port and secret, repairs the saved list with a `.bak` copy when
  needed, and marks a partial file without its `.aria2` marker "Start over". A
  link that took the process down more than twice is capped as Failed; Retry
  clears its crash history. The process is in a kill-on-close Job Object.
- Tests cover allocation defaults, the guarded fallback, the unsafe switch,
  safe-mode emission, staging defaults, session repair, app-state persistence,
  heartbeat timing and restart cooldown, crash capping, and a fake blocking RPC
  server. `cargo fmt --check`, clippy with `-D warnings` and
  `cargo test --workspace` pass: 182 app tests and 7 host tests at this pass.

**Not verified here:** this checkout has no bundled `aria2c.exe`, so a real
6+ GB download, a real forged engine hang, a real crash loop, and a real
cross-drive finish were not run. The unit tests exercise the pure policy and a
fake server; run the manual Windows pass before release. The cross-drive copy
was tested on local files, not across two physical NTFS volumes.

One remaining limitation: changing an unfinished download's folder to another
drive copies the existing bytes inside the add action, so a very large copy can
delay other commands until it finishes. The default staging folder keeps a
normal folder change on the same drive, where the move is a rename.

## Text rendering

Bengali shaping result: **verified**. `বাংলা-নমুনা.pdf` rendered correctly in the
download row and in the saved file name, with no missing glyphs or broken joins
(`design/screenshots/live-download.png`).

Fonts: Inter and JetBrains Mono (both OFL) are embedded in the executable from
`crates/night-app/ui/fonts/` with `import "fonts/*.ttf";` in `app-window.slint`.
Bengali falls back to Nirmala UI. Appearance no longer depends on which fonts
are installed on the machine.

## Memory and start time

Measured as private working set (the "Memory" column in Task Manager), read from
`Win32_PerfFormattedData_PerfProc_Process.WorkingSetPrivate`. Release build,
8 completed rows, 1136x695 window, no download running. Milestone 1 numbers are
kept below for comparison.

| Scenario | Target | Milestone 6 | Milestone 1 | Notes |
|---|---:|---:|---:|---|
| Idle in tray | < 20 MB | **13.8 MB** | not available | Window hidden after closing; the download component is 3.0 MB and counted separately. |
| Window open, 8 rows | < 60 MB | **13.8 MB** | 24.9 MB | Download component: 3.1 MB. 14 threads and 297 handles in the app process. Total working set including shared pages: 34.2 MB. |
| Start to window, first launch | < 1 s | 1.26 s | 1162 ms | First launch after a fresh build and a clean profile. Missed by about 260 ms. |
| Start to window, later launches | < 1 s | **0.56–0.57 s** | 775–777 ms | Two consecutive runs. The tray exists before the window is shown, so start-to-tray is at or below this number. |
| Setup size | as small as possible | **7.82 MB** | not available | ZIP: 8.92 MB. Installed folder: 19.5 MB. |

The first launch is still the slowest because Windows Defender scans the new
executable; warm launches are comfortably inside the one-second budget. Re-run
this table on a clean machine with Defender's real-time scan enabled before
release. Closing to tray hides the window rather than recreating it; private
working set stayed at 13.8 MB, so the 20 MB tray budget is met without a larger
window-lifecycle change.

Private commit (not the Task Manager number) was 39.6 MB with 8 rows in
milestone 1. With no download running, the window used 17 threads and 377
handles.

## Milestones 2 to 6 verification

Core and UI (milestone 2):

- Eight downloads at once, pause/resume, queue, cancel, remove, category filter,
  search, session restore, single-instance activation, tray menu and
  close-to-tray were exercised on the release build. The unfinished-file cancel
  path deleted the partial file and its `.aria2` control file; completed files
  were never touched.
- The window opens centered once, then keeps the position the user moves it to.
- Screenshots: `design/screenshots/milestone2-*.png`.

Settings (milestone 3):

- The generated list has 165 download options plus 11 app rows (176 total). 22
  options have friendly first-class labels; the other 143 are behind Advanced.
- Search, group rail, Changed filter, per-row reset, restart banner, Appearance
  and Folders screens work, with unit tests covering filtering, validation,
  reset and restart detection.
- Theme follows Windows and can be overridden. Reduced motion follows Windows
  and has a manual switch. Light-theme capture:
  `design/screenshots/milestone5-light.png`.

Browser add-on (milestone 4):

- A 100 MB browser download was cancelled in Chrome and completed in the app
  (`milestone4-extension-handover.png`).
- Against a local server that required a signed-in cookie, the app request
  carried `Cookie: night_session=yes`, the page as `Referer`, and the browser's
  user agent.
- The native helper accepted framed `activate` and `add` messages and returned
  only `{"ok":true}`. Chrome, Edge, Brave and Firefox registrations are written
  by the installer.
- A site set to "Never" left the download in the browser and added nothing to
  the app. The popup and options page are shown in
  `milestone4-extension-popup*.png` and `milestone4-extension-options.png`.
- The Chromium build uses a fixed extension ID
  (`koemigncogohaicglclenpkldhlcbomk`); Firefox uses
  `app@night.downloader`. Only the bundled fonts and a tiny shared API layer are
  included.

Installer (milestone 6):

- The per-user setup was installed and launched. App files, Start Menu and
  desktop shortcuts, uninstall entry, native-host registrations and both the
  Chromium and Firefox add-on folders were present.
- The portable ZIP was extracted and installed separately with `-NoLaunch`, and
  the same checks passed.
- The Inno Setup 6 setup was installed and uninstalled silently. App files,
  Start Menu and desktop shortcuts, uninstall entry, native-host registrations
  and both the Chromium and Firefox add-on folders were present. Uninstall
  removed the app, shortcuts, registrations and generated manifests while
  keeping settings and downloads.
- Setup is an Inno Setup 6 per-user package. It uses the dark wizard images,
  follows the system theme, and is not code-signed yet, so SmartScreen can warn
  (documented in the README).

Redesign pass (after milestone 6, partly superseded by the design-system pass below):

- Scope: the Downloads and Settings screens only, still native Slint with the
  existing monochrome tokens. No webview, CSS, accent colour or semantic colour
  was added. Each screen still has exactly one filled primary button.
- Type scale: body 14 px, file names 16 px, meta and hints 13 px, hero 30 px.
  Nothing is below 12 px. Uppercase mono labels are reserved for 12 px section
  tags; mono is otherwise used only for counts, percentages and speeds.
- Download rows are 76 px high (88 px in the narrow stacked layout) and follow
  `[icon tile] [name + meta] [pieces + percent] [status] [actions]`, centred on
  the cross axis. The tile is a 36 px outlined square with a short category
  label. Active meta is size, speed and time left; completed rows show the
  final size once and never repeat "4.0 KB of 4.0 KB".
- Status is never colour-only. Downloading uses a solid fill and down arrow,
  paused a striped fill and pause mark, queued a hollow outline and clock,
  failed a dashed outline, `!` and a plain reason, and completed a check with no
  bar. Remove opens a confirmation modal and is visually separate from status.
- Rows have hover, a 2 px selection/focus outline, a divider, 32 px icon actions
  with tooltips and accessible labels, and a custom 8 px scrollbar. The header
  summary is the two-part "N downloads · N completed". The category rail shows
  counts, an active surface and a 2 px left bar.
- Settings keeps a 720 px card and a 216 px group rail on wide windows. Defaults
  sit inline with the description, Reset appears only on changed rows, and the
  Changed filter is outlined when off and filled with its count when on. The
  list has an 8 px scrollbar. The toggle is a filled light track in dark mode
  and a dark filled track in light mode, with the knob always contrasting.
- Responsive breakpoint is 900 px. At 700 px the Downloads sidebar becomes a
  chip strip that fits all six categories without clipping, and the progress
  area stacks inside the name column. The Settings toolbar wraps, the group
  rail becomes a horizontally scrollable chip strip with its own 8 px track,
  and the card takes the full width. No text overlaps or clips at 1136/1116 or
  700 px.
- Token contrast was checked with the WCAG relative-luminance formula. The
  lowest text pair is light-theme `text-3` on `surface` at **4.89:1**; all other
  text pairs are higher, so every body, meta and hint token clears 4.5:1 in both
  themes.
- Verified at 0, 4, 5, 6, 9, 150 and 200 rows, in dark and light themes, at
  1136/1116 and 700 px. The 200-row run exercised ListView scrolling and the
  custom thumb. Downloading, paused, queued, failed and completed states were
  captured, as were selection/focus, the remove confirmation, the empty state
  and the Changed filter with Reset rows.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D
  warnings` and `cargo test --workspace` pass (58 app tests and 6 host tests).
- Screenshots: `design/screenshots/redesign-downloads-*.png`,
  `redesign-settings*.png` and `redesign-confirm-remove.png`. Before captures
  remain in the milestone 2/3/5 files.
- The 200-row debug build used about 141 MB of private working set. That is a
  debug-build number with a large row model, not a release budget measurement;
  the release figures in the table above still come from the pre-redesign
  8-row run. Re-measure a release build before treating the redesign as free.

Design-system pass (Parts A to E, after milestone 6):

- Scope: every surface was brought onto one token set: the Slint app (Downloads,
  Settings, Add, remove confirmation, empty state), both extension pages, and the
  installer/uninstaller progress window. Tray menu wording stayed sentence case.
  This pass supersedes the old "no semantic colour", striped/dashed status fills
  and per-screen progress layout notes above.
- Brand and chrome stay monochrome. Semantic colour is limited to state and is
  always paired with an icon and a label: danger for failed, warning for paused,
  retrying and risky settings, success for the done check. Tints are the same
  colour at 12% alpha with a 1px border at 40% alpha; there are no solid coloured
  fills. Retrying is now a real row state (`State::Retrying`, code 5) even though
  the engine does not normally emit it.
- Typography is body 14/500, item titles 15-16/600, page and dialog titles
  20-32/700 and secondary 13/500. Nothing is below 12px. Mono is reserved for
  numbers, counts, percentages and technical values. The app and extension both
  embed Inter and JetBrains Mono; Bengali shaping was rechecked in the app.
- `ui_lint::screens_use_only_design_tokens` fails on hex colours, raw font sizes
  and raw font weights outside `tokens.slint`. `tokens.slint` is the only place
  those values live.
- Progress is one continuous 6px rounded bar with a fixed 40px percentage slot.
  The fill is anchored at `x: 0; y: 0`, spans `parent.height`, clamps progress to
  0..1, keeps a 6px rounded sliver above zero, and animates in 250ms. The old
  off-centre fill and all segmented/striped drawing are gone. Done rows hide both
  the track and the percentage; Queued rows show an empty track.
- `progress_geometry` uses `i-slint-backend-testing` and the exported test-only
  `ProgressProbe` window. It checks 0, 1, 21, 43, 62, 74, 99 and 100% in dark and
  light, asserts the fill's left edge equals the track's left edge, that the
  minimum sliver is 6px, that 0% draws no fill, and that Done draws neither track
  nor fill. Slint debug info is only compiled when `PROFILE=debug`, so the
  release binary does not carry element ids for tests.
- Settings schema: `risk: "caution"` is emitted by `tools/gen-options.ps1` and
  present in `data/aria2-options.json`. Risky rows show a warning triangle and a
  plain warning line; friendly wording was corrected ("Give up after repeated
  missing files", "Minimum speed"). The generated list still has 165 download
  options plus 8 app rows, 23 with friendly first-class labels.
- Extension: `ui.css` now uses the same semantic tokens, 14px body, 12px minimum,
  flat outlined choice pills and a warning banner. The popup keeps one primary
  button ("Open Night Downloader"); Settings stays outlined. A failure status uses
  the danger dot and danger text instead of a black/white dot.
- Installer progress is a 420x148 WinForms window with the dark surface, a 6px
  rounded track and a rounded fill that also keeps a 6px sliver above zero. It
  uses Segoe UI because Inter is embedded in the app binary, not installed
  system-wide; this is the one known typography deviation.
- Fixed during this pass: the title bar now picks up the saved theme before the
  event loop maps the window (visible-window preference with a hidden-window
  fallback), the empty state centres on both axes with
  `cross-axis-alignment: center`, and the installer progress title no longer
  collides with PowerShell's case-insensitive `$Title` parameter.
- Responsive checks: 1116px and ~700px wide, dark and light, with 0, 5 and 200
  rows. The 700px layout stacks row actions and turns the category rail into a
  chip strip; the 200-row run exercises ListView scrolling and the custom
  scrollbar. No overlap or clipping was seen in the captures.
- Contrast was recomputed with the WCAG formula. The lowest pair is still
  light-theme `text-3` on `surface` at **4.89:1**; all body, meta, hint and
  semantic text pairs clear 4.5:1 in both themes.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`
  and `cargo test --workspace` pass (64 app tests and 6 host tests).
- Screenshots: `progress-before-dark/light.png` and
  `progress-after-dark/light.png` show the bar fix; `progress-scale-dark/light.png`
  shows the exact stops; `ds-downloads-states-*`, `ds-settings-*`,
  `ds-settings-warning-*`, `ds-add-*`, `ds-confirm-*`, `ds-empty-*`,
  `ds-extension-popup-*`, `ds-extension-options-*` and
  `installer-progress-1/62.png` cover the surfaces at both themes and widths.
- Release-build memory was not re-measured after this pass. The figures in the
  table above are still the pre-redesign release numbers; the 141 MB figure is a
  debug build with 200 rows and is not a budget result.

Browser setup in the app (after milestone 6):

- Chrome 158 shows its profile picker when `chrome://extensions` is launched
  while Chrome is not running. The setup dialog therefore asks the user to open
  a new tab in their browser first. The extension page then opens in the profile
  the user already chose. This also works when the browser uses a custom user
  data folder set by policy or a registry entry: the app launches the browser's
  own executable, so that folder is used, and the new-tab step only selects the
  profile before the page opens.
- Chrome, Edge and Brave block silent local add-on installs. Chrome therefore
  has an opt-in automatic setup. One embedded script
  (`tools/install-extension.ps1`) drives Chrome's own "Load unpacked" flow with
  the installed `browser` folder. It opens Chrome on the last-used profile,
  opens the extensions page, turns on Developer mode, adds the folder, and
  leaves Developer mode on because turning it off disables the add-on. Chrome
  may show a developer-mode notice. No enterprise policy is written, so the
  browser never looks managed. Edge, Brave and Firefox stay manual for now.
- The installer no longer asks about the add-on or ships the setup script. It
  only installs the add-on files and native-host registrations. The app offers
  the add-on once after the first normal launch, when Chrome is found and the
  add-on is not already installed. "Set it up for me" runs the same shared
  script; "I'll do it myself" opens the guided steps. The one-time answer is
  saved, and a browser handoff start or preview never shows the offer.
- Settings > Browser always offers the same automatic setup and still shows the
  manual steps. Manual Chrome setup opens Chrome through the same script, so it
  uses the last-used profile, and opens the add-on folder. The card shows "Not
  set up yet", "Setting up...", "Ready", "Not connected" or "Couldn't set it
  up", plus "Developer mode: On - needed for the Chrome add-on" when ready.
  Turning Developer mode off in Chrome changes the card to "Not connected".
- The add-on sends a `hello` message through the native host after it loads.
  The dialog changes from "Waiting for the extension" to "Connected". The
  message only updates the setup state; the add-on does not start the app on
  browser startup. Settings > Browser also reads Chrome's Local State,
  Preferences and Secure Preferences to detect the installed folder and
  Developer mode, so the card is right before a hello arrives.
- The setup installs the add-on files and native-host registrations, then
  launches the app. The app shows the one-time add-on offer on that first
  normal launch.
- The installed app was opened through Settings > Browser > Set up. It detected
  Chrome, opened `chrome://extensions` and the installed
  `%LOCALAPPDATA%\Programs\Night Downloader\browser` folder, and showed that folder
  in the dialog rather than the repository copy.
- A framed `hello` message through `night-host` returned `{"ok":true}` and changed
  the live dialog to "Connected" (`browser-connected-live.png`). A fresh
  `--load-extension` run with branded Chrome 158 was blocked, so loading the
  unpacked add-on and its own install-time hello still needs a manual browser
  check (see Verification gaps).
- The automatic path was exercised through `NIGHT_SPIKE_BROWSER=step0` with
  `NIGHT_SPIKE_BROWSER_ACTION=auto`: Chrome opened on `Default`, Developer mode was
  turned on, the add-on was added, and the dialog showed "You're all set" and
  "Developer mode: On". The manual path
  (`NIGHT_SPIKE_BROWSER_ACTION=manual`) opened Chrome on the last-used profile at
  `chrome://extensions` and showed the manual steps. The owner checked the
  installer consent page after it was added. The installer failure/retry path
  was not exercised.
- Screenshots: `browser-settings-dark.png`, `browser-step0-dark/light.png`,
  `browser-step1-dark/light.png`, `browser-connected-dark/light.png`,
  `browser-step0-dark-700.png`, `browser-step1-dark-700.png`,
  `browser-firefox-dark.png`, `browser-real-step0/1.png`,
  `browser-installed-step0/1.png`, `browser-connected-live.png` and
  `browser-add-handoff.png`.

First-launch add-on offer and tray toggle (after 0.9.0-alpha):

- The installer no longer asks about the Chrome add-on and no longer ships
  `install-extension.ps1`. It only installs the add-on files and native-host
  registrations. The app embeds the same script and offers the add-on once
  after the first normal launch, only when Chrome is found and the add-on is
  not already installed. The answer is saved as `browser_prompt_seen`; a
  browser handoff start, a preview, or an answered offer never shows it again.
- "Set it up for me" opens the existing Chrome setup dialog and runs the shared
  automation. "I'll do it myself" opens the same guided steps as Settings >
  Browser, including Chrome on the last-used profile. The offer was checked
  with the debug snapshot at 1100 x 760; the installer script compiled with
  Inno Setup 6.7.3.
- The Chrome automation only restores a minimized Chrome window. It no longer
  sends the generic restore command to a maximized or snapped window, which
  used to shrink it back to its old floating size and move it off to the side.
  The focus path was checked with normal, maximized and minimized test windows.
- A left click on the tray icon now toggles the main window. A minimized window
  is restored rather than hidden, and the compact list closes either way. The
  compact list moved from the left click to the right-click menu's "Quick View"
  entry. The popup's own "Open Night Downloader" footer still shows the main
  window.

Browser handoff fixes (after milestone 6):

- The app is now a Windows GUI binary. The release install no longer opens a
  console window beside the main window; logs still go to the support file.
- A browser handoff is no longer added straight away. The app parks the full
  request (link, file name, referrer, user agent, cookie header and extra
  headers) and opens an Add form with the link filled in. The host replies as
  soon as the form is queued, so the browser does not wait. The request
  details are used only when the user presses Add; Cancel discards the
  handoff. This also applies to the right-click "Download with Night Downloader"
  menu item.
  (The form moved out of the main window later; see the popup section below.)
- A live handoff through `night-host` from the tray replied `{"ok":true}` in under
  150 ms, reopened the window, showed the Add dialog with the URL, logged
  "browser download is waiting for confirmation", and logged no "download
  added" until Add was pressed. Pressing Add with a local signed-in test server
  downloaded the file; the server received `Cookie: night_session=yes`,
  `Referer: https://example.com/page`, `User-Agent: Night-Test-Agent` and the
  custom `X-Night-Test: 1` header.
- The same handoff with the window already closed to the tray reopened the
  window and the same dialog (`browser-add-handoff.png`).
- In Chromium browsers the add-on now decides and cancels in
  `downloads.onDeterminingFilename`, while Chrome is still waiting for the
  filename suggestion. The save-location prompt cannot appear before that
  suggestion, so a handed-over download never shows it. `onDeterminingFilename`
  is not available in Firefox; `onCreated` remains the fallback there, with
  per-download guards so the two events never cancel or hand over twice.
- Chrome for Testing 158 with "Ask where to save each file" on and a fresh
  profile loaded the add-on, sent its install-time hello, and then downloaded a
  2 MB attachment. The app logged "browser download is waiting for
  confirmation", logged no "download added", showed no Save As window, and the
  browser's download folder stayed empty. The test needs `--no-sandbox` because
  this environment's Chrome sandbox blocks loopback requests to the local test
  server; that flag is test-only and is not part of the app. A first attempt
  requested the file before the add-on had finished loading and showed the
  browser's save prompt; a real browser already has the add-on loaded before a
  click.

Standalone download popup (after milestone 6):

- A browser handoff no longer opens the main window. The app shows a small
  460 x 600 always-on-top window in the bottom-right corner, above the
  taskbar, with its own frameless title strip. It starts as the Add form
  (link, save category, Add) and switches in place to a compact list of the
  newest 8 downloads after Add, so a browser download can be followed,
  paused, retried, opened or shown in its folder without the full app.
- `night-host` now starts a cold app with `NIGHT_QUICK_START=1` for `add` messages
  only, so only the popup appears. A message to a running copy leaves its
  windows as they are. Tray menus gained "Add a download" (blank popup form)
  and "Quick View" (reopen the progress list); closing the popup while
  the main window is hidden leaves the app running in the tray.
- Verified end to end through `night-host` with an isolated profile: the host
  started the app, the log said "started hidden for a browser handoff", the
  window list showed only the popup, Add downloaded a 1.4 MB file with the
  handed-over headers, and closing the popup left the app running for the
  tray. A throttled 10 MB download showed speed and time left, paused into the
  warning colour with a play button, and resumed from the bytes it had already
  saved. A second handoff while the app was already running replaced the link
  in the open form, and the popup's "Open Night Downloader" hid it and showed the
  main window. The popup reuses the shared progress, chip, banner and toast
  components.
- Screenshots: `quick-popup-add.png`, `quick-popup-progress.png`,
  `quick-popup-paused.png`, `quick-popup-done.png`.

Popup status pass (0.2.0-alpha):

- A left click on the notification-area icon toggles the main window: a hidden
  window opens, a visible window hides, and a minimized window is restored
  rather than hidden. The compact list closes either way. The right-click
  menu's "Quick View" entry opens the status view and brings an already visible
  popup back to the front, which matters because the popup is always-on-top and
  can sit behind another topmost window.
- Status rows now carry the category tile and a compact state pill, with the
  pill on the size line so long file names keep the full title width. Moving
  rows use the full size/speed/time line and let the progress bar carry the
  moving state; every other row keeps its short meta line beside the pill.
  Rows gain a hover tint and an inset divider.
- A short list no longer stretches one large empty card. The card hugs its
  rows and a calm note fills the rest: "All caught up" (success check),
  "Downloads keep running", "Downloads are queued", "Downloads are paused"
  (warning) or "Some downloads need help" (danger). Lists of five or more
  rows use the full height and scroll, with the note hidden.
- Verified with the debug preview data: a two-row list measured a 154 px
  card, a 274 px note and the footer at 540 px; a six-row list measured the
  full 440 px card with no note. Both cases are locked by geometry tests, and
  the left-click path was verified by posting the tray callback message to
  the Slint tray window in an isolated profile. 74 app tests pass.
- Both themes were checked with the saved theme override; the light popup
  keeps the surface card, hairline dividers and state pills readable.
- Screenshots: `quick-popup-progress.png` (all states), `quick-popup-done.png`,
  `quick-popup-paused.png` and `quick-popup-light.png`.

## Per-download windows (phase 4)

- Manual adds, tray quick-adds and browser handoffs now open an Add window per
  link. Pressing Download opens a Progress window keyed by the download id;
  completion replaces it with a Done window when the matching settings are on.
  The tray's "Quick View" list is unchanged.
- Each window is its own Slint component instance on the UI thread, kept in
  `windows.rs`: `HashMap<u64, AddState>`, `HashMap<gid, ProgressState>` and
  `HashMap<gid, DoneState>`. At most 8 Progress and 8 Done windows stay open;
  opening one more closes the oldest and the download keeps running. Covered
  by `opening_a_ninth_progress_window_closes_the_oldest`.
- Centering: `platform::center_popup_window` finds the native window created
  for the component (same client size and nearest reported position), then
  centers it in the monitor work area through `centered_origin`. Measured on a
  1920x1032 work area: Add 576x739 at 672,146; Progress 536x659 at 692,186;
  Done 436x479 at 742,276.
- The Progress window's per-connection bars fill from the left edge (`x: 0`),
  matching the main `ProgressBar`; `parts_for` fills one bar at a time and
  clamps to 16 bars.
- Add window: checks the link before enabling Download and shows size, resume
  support, free space and an inline red space message. An unknown size shows
  "Unknown" and "No" for resume (`edge-unknown-size.png`). A file that already
  exists offers Rename / Replace / Show existing (`edge-existing.png`);
  `existing_file_choices_override_the_saved_defaults` locks the option mapping.
  Download later adds the file paused and the Progress window opens at 0% with
  the size the Add window learned (`edge-download-later.png`).
- Progress window: Hide and the title-bar close only hide it; the download keeps
  growing and the Done window still appears (live: 3 MB to 8 MB after Hide,
  3 MB to 7 MB after close). Cancel removes the row and its partial file, and
  no Done window appears. Pause/Resume, per-download speed limit and "When
  finished" act on the running download. A download stopped for space shows an
  amber banner with the same plain reason as the row.
- Done window: Open, Open folder, Close and "Don't show this again". The
  checkbox saves `show_done_window = false` immediately; verified by reading
  `settings.json` after the click.
- Settings > Windows: `show_add_window`, `show_progress_window`,
  `show_done_window`. With Add off a browser handoff is added directly; with
  Progress off the download completes with only the Done window.
- Restart: the first list after startup only marks rows as seen
  (`seed_seen`), so restored unfinished or finished downloads do not pop
  windows. Covered by `the_first_list_only_marks_restored_rows_as_seen`.
- Screenshots: `add-window-dark/light.png`, `progress-window-dark/light.png`,
  `done-window-dark/light.png`, `flow-1-add.png`, `flow-2-progress.png`,
  `flow-2-parts-zoom.png`, `flow-3-done.png`, `edge-unknown-size.png`,
  `edge-existing.png`, `edge-download-later.png`, `edge-progress-off-done.png`,
  `edge-done-before/toggled.png`, `edge-hidden-done.png`.
- Manual-check notes: the cap was checked with a unit test rather than nine
  simultaneous live downloads; app quit with windows open was not exercised
  because quitting needs the tray menu; multi-monitor centering uses the
  work-area math (unit-tested) but was only observed on the primary monitor.

## Publishing and the landing page

- The site in `docs/` is plain HTML, CSS and JavaScript. It loads no external
  scripts, fonts, or images. `docs/latest.json` is the one source for the
  version, installer size and date, release-notes link, checksum, and both
  download links. Without JavaScript, or if that file cannot be read, the
  buttons keep the stable GitHub URLs and the page shows a link to the release
  page instead of stale details.
- Stable links are
  `https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe`
  and `.../Night-Downloader.zip`. They only work when the newest release is a
  normal release, not a pre-release, and carries those two stable names.
  Alpha builds are therefore published as normal releases. The release
  workflow passes `--latest` explicitly and also uploads versioned copies plus
  `SHA256SUMS.txt`.
- `0.4.0-alpha` was published on 2026-12-04 as a normal, latest release. The
  stable setup and ZIP links return HTTP 200, and `SHA256SUMS.txt` lists all
  four assets. Earlier alpha releases were pre-releases with versioned asset
  names, so `releases/latest` used to return 404 before this release.
- `0.5.0-alpha` was published on 2026-12-04 as the latest release with
  the stable setup (9,875,701 bytes) and ZIP (10,458,975 bytes).
  `docs/latest.json` matches those assets, and the live stable links return
  HTTP 200.
- `0.6.0-alpha` was published on 2026-12-04 as the latest release with the
  stable setup (9,860,572 bytes) and ZIP (10,428,058 bytes). It is the first
  release with the sparse staging fix, so
  a multi-connection download no longer allocates the whole range up to the
  furthest part. The tag-triggered workflow completed successfully, and
  `docs/latest.json` matches the published assets.
- `0.7.0-alpha` was published on 2026-12-05 as the latest release with the
  stable setup (9,910,311 bytes) and ZIP (10,502,619 bytes). It is the first
  release with the `night` identifiers; settings and downloads from earlier
  builds are not migrated. The tag-triggered workflow completed successfully,
  `docs/latest.json` matches the published assets, and the live stable links
  return HTTP 200. The main-push CI run started before the release existed, so
  its live-links job failed; the metadata commit that follows runs CI again
  against the published release.
- `0.8.0-alpha` was published on 2026-12-05 as the latest release with the
  stable setup (9,911,494 bytes) and ZIP (10,507,883 bytes). It pauses Chrome's
  own copy before the app answers, removes a copy that finished during the
  handover, registers the older helper name for upgrades, compares the add-on
  folder during Chrome setup, and makes the settings list scroll and take the
  arrow keys. The tag-triggered workflow completed successfully,
  `docs/latest.json` matches the published assets, and the live stable links
  return HTTP 200.
- `0.9.0-alpha` was published on 2026-12-05 as the latest release with the
  stable setup (9,998,020 bytes) and ZIP (10,619,266 bytes). It checks for a
  newer version after startup, shows the plain release notes in a bounded
  bubble, verifies the setup program's size and SHA-256, installs silently
  only after the user chooses Update now, and reopens the app through
  `/AUTOUPDATE=1`. The check can be turned off under Browser & pop-ups. The
  tag-triggered workflow completed successfully, and `docs/latest.json`
  matches the published assets.
- `0.10.0-alpha` was first withdrawn after the relink change caused regressions.
  `main` was reset to the `0.9.0-alpha` release commit, and the 0.9.0 release
  was marked latest again. The old tag and release were then removed, and the
  version was reused. It was published on 2026-12-06 as the latest release with
  the stable setup (9,996,780 bytes) and ZIP (10,629,551 bytes). It offers the
  browser add-on once after the first normal launch, removes the add-on question
  from the installer, and makes a left click on the tray icon toggle the main
  window, with the compact list under "Quick View". The tag-triggered workflow
  completed successfully, and `docs/latest.json` matches the published assets.
- `0.10.1-alpha` was published on 2026-12-06 as a patch release at the owner's
  request, with the stable setup (9,998,188 bytes) and ZIP (10,630,192 bytes).
  It keeps an open Chrome window at its current size and position during add-on
  setup; only a minimized Chrome window is restored. The tag-triggered workflow
  completed successfully, and `docs/latest.json` matches the published assets.
- `0.10.2-alpha` was published on 2026-12-06 as a patch release at the owner's
  request, with the stable setup (9,996,903 bytes) and ZIP (10,630,378 bytes).
  The add-on popup keeps the site name and the Auto, Always and Never choices
  inside the card: the name sits on one line, long names shorten with an
  ellipsis, and the choices sit beneath. The tag-triggered workflow completed
  successfully, and `docs/latest.json` matches the published assets.
- `0.11.0-alpha` was published on 2026-12-16 at 09:23:12Z by the tag-triggered Release run `49761145562` as a normal, latest release, with stable setup (10,039,451 bytes) and ZIP (10,709,317 bytes); its `latest.json` asset and `SHA256SUMS.txt` match the assets. The release body contained only `**Full Changelog**` because there was no earlier release to diff against, so the app's `notes` list is empty. CI run `49759625695` on the main commit `89982b4` was queued before the release but ran its jobs at 11:34Z; the `links` job failed because the committed `docs/latest.json` still held the `0.10.2-alpha` sizes, and passes once `docs/latest.json` is refreshed. The refresh commit reruns CI.
- The release workflow stopped after publishing at the site-check step. The
  Windows checkout had converted `docs/assets/tokens.css` to CRLF, and the
  token check compared the file and generated output byte for byte. The fix
  normalizes line endings on both sides. A clean checkout of the tag with CRLF
  reproduced the failure, and the same checkout passed every site check after
  the fix.
- The release run for `v0.5.0-alpha` failed only at Deploy Pages: the
  `github-pages` environment allows `main`, not `v*` tags. Pages deployment
  moved out of the tag workflow. `.github/workflows/pages.yml` now builds and
  deploys `_site/` on every push to `main` (and on manual dispatch), so tag
  runs no longer touch the Pages environment. The release workflow still
  checks the built site and the live links.
- `tools/make-latest-json.mjs` reads `dist/` and writes `docs/latest.json`.
  `tools/build-site.mjs` copies `docs/` to `_site/` and injects the version
  into the structured data and the sitemap date. The release workflow runs
  both after packaging, and the Pages workflow runs the same checks before
  deploying.
- `tools/check-site.mjs --local` checks the source page (headings, landmarks,
  links, image dimensions, alt text, banned claims, stable URLs, and the
  metadata file). `--built` checks the injected artifact. `--remote` checks
  that the stable installer and ZIP return HTTP 200 and that `latest.json`
  is live. CI runs the first two on every push and the remote check in a
  separate `links` job. The push that created the release failed that job
  before the assets existed; it passes once the release is live.
- One-time owner actions still needed:
  1. Set **Settings > Pages > Build and deployment > Source** to
     **GitHub Actions**. The repository still serves the `docs/` branch, so
     the built `_site` artifact is not the live page until this changes.
  2. Set the repository description to "A download manager that cares about
     you."
  3. Run **Actions > Release > Run workflow** with `dry_run` on, then inspect
     the `night-release-dry-run` artifact.
- Branding: the user-facing name is "Night Downloader". Every label, window
  title, tray text, installer page, browser add-on screen and website heading
  uses the new name. Only the version carries the alpha marker (`0.7.0-alpha`),
  and the site, installer and app do not add an "Alpha" tag to the name.
- The executable names, install and data folders, native-host registration,
  crate names and release asset filenames use the `night` identifiers.
  0.7.0-alpha is a clean break: settings and downloads from earlier builds are
  not migrated or removed. The setup keeps the same `AppId`, so Apps & Features
  updates the existing entry.
- Release checklist:
  1. Bump the workspace version in `Cargo.toml` (and `Cargo.lock`). Alpha
     versions step one minor at a time (`0.6.0-alpha`, `0.7.0-alpha`) and
     never add `.1`.
  2. Run `cargo fmt --all -- --check`, `cargo clippy --workspace
     --all-targets -- -D warnings`, `cargo test --workspace`,
     `node tools/check-site.mjs --local`, and
     `node tools/gen-site-tokens.mjs --check`.
  3. Commit, push `main`, then tag `v$version` and push the tag. The release
     workflow builds and tests, packages the installer and ZIP with stable
     copies and checksums, publishes the release as latest, regenerates
     `latest.json`, checks the live links, commits `docs/latest.json` to
     `main` as Sadik Pranto, requests the Pages build, and dispatches CI.
     The branch-backed Pages deploy serves the refreshed `docs/` copy.
  4. Verify the release is not marked pre-release, both stable asset names
     exist, `SHA256SUMS.txt` matches, `latest.json` shows the new version,
     the trigger commit appears on `main`, and CI plus the Pages build pass.
     The stable installer URL downloads a file.
- Measured before this pass, Lighthouse 13.7.0 on Chrome for Testing 158 at
  mobile defaults: performance 88, accessibility 100, best practices 100,
  SEO 100; FCP 1.3 s, LCP 2.6 s, TBT 220 ms, CLS 0, speed index 5.8 s; initial
  transfer 437,126 bytes.
- After the redesign, same tools and profiles (final run): mobile performance
  99, accessibility 100, best practices 100, SEO 100; FCP 1.2 s, LCP 1.9 s,
  TBT 50 ms, CLS 0, speed index 1.2 s; 352,703 bytes over 14 requests
  (344 KiB). Desktop preset: all four categories 100; FCP 0.3 s, LCP 0.3 s,
  TBT 0 ms, CLS 0, speed index 0.3 s; 383,277 bytes (374 KiB). The mobile
  transfer is 19.3% smaller than before. Mobile performance moved between 98
  and 99 across runs; the page weight and other scores stayed stable.
- Checked at 360, 768, 1280 and 1920 wide in both themes. Also checked: system
  theme followed with no stored choice; manual choice survives reload;
  JavaScript off (static installer link, expanded no-JS navigation, no
  theme or menu buttons); `latest.json` blocked (fallback text, hidden
  details, stable link); mobile menu closes on Escape and restores focus;
  and the 404 page returns HTTP 404 with matching chrome and a home link.
  The DOM has one `h1`, labeled header/nav/main/footer landmarks, alt text on
  every content image, visible labels on every control, and a skip link that
  moves focus to `main` (which is `tabindex="-1"`).
- Local release packaging rehearsal: with the pinned download component fetched,
  `installer/build.ps1` ran the full checks (182 app tests and 7 host tests
  passed, rustfmt and clippy clean), built the release profile, and produced
  the stable setup (9,975,717 bytes), the stable ZIP (10,679,803 bytes), the
  versioned copies, and `SHA256SUMS.txt`. Each stable copy is byte-identical to its versioned copy,
  and the checksums match. `tools/make-latest-json.mjs --dist dist` produced a
  complete, schema-valid file from those assets. Its hashes differ from
  GitHub's build because a fresh build is not byte-for-byte reproducible.
  GitHub's published assets are authoritative and are recorded in
  `docs/latest.json`.
- Verified: the tag build, tests, packaging, release publication as latest,
  and the live stable URLs. The new Pages workflow ran green on its first
  `main` push, but the live page still comes from the branch-based deployment
  until the Pages source changes. Not verified: the workflow dry run and the
  repository description. The local installer build is checked separately.

**Pages deploys from the branch, not from Actions.** The live site is published
by GitHub's own "pages build and deployment" workflow, which serves `docs/`
directly on every push to `main`. The Actions-based Pages workflow answered
"Get Pages site failed" at `actions/configure-pages`, because the repository's
Pages source is a branch and not GitHub Actions, so that workflow could never
succeed and was removed. The checks it ran still run in `ci.yml`'s `site` job,
and the release workflow builds and checks the site before it publishes.

**The Release workflow records its own metadata.** `docs/latest.json` is
generated inside the release run, attached to the release, checked by
`--local`, `--built` and `--remote`, and then committed to `main` through the
GitHub Contents API. The commit is authored and committed as Sadik Pranto
(`pranto.smss.dev@gmail.com`) with the message `docs: record the <version>
release`; a re-run that finds the same blob on `main` skips the commit. Because
a commit made with `GITHUB_TOKEN` does not trigger push workflows or a GitHub
Pages build, the same step requests a Pages build
(`POST /repos/.../pages/builds`) and dispatches `ci.yml` on `main` via
`workflow_dispatch`. The workflow permissions are `actions: write`,
`contents: write` and `pages: write`, and dry runs skip the commit and triggers.
The metadata refresh for `0.11.0-alpha` was the last manual one; after the
workflow change is pushed, the next tag does this automatically.

## Categories and the startup update check (0.11.0-alpha)

**Categories.** The built-in list is now eight, in this order: Documents, Music,
Video, Images, Compressed, Programs, Games, Other. It lives as data in
`crates/night-app/src/settings/categories.rs` (one row per category, plus the
category order), so the Add window, the settings screen and detection read the
same table and a new file type is one line.

Detection runs in this order, on the lowercased whole filename:

1. Compound archive tails (`.tar.gz`, `.tar.bz2`, `.tar.xz`, `.tar.zst`,
   `.tar.lz`, `.tar.lzma`, `.tar.z`) go to Compressed.
2. An exact known extension from the table wins. Doing this before the split
   rules is what keeps `game.z64` a Games ROM instead of reading it as a `.z64`
   volume.
3. A three-digit tail after `.7z`, `.zip` or `.rar` (`movie.7z.001`) is
   Compressed. A bare `notes.001` is not, because nothing names its container.
4. `.r00`-style and `.z01`-style volume tails are Compressed.
5. Everything else is Other.

`.bin`, `.dat`, `.sav` and `.torrent` stay Other on purpose: they name no
category a normal person would recognise.

**Games is automatic and manual.** Its table holds only unambiguous game
formats: cartridge and ROM dumps (`.nes`, `.sfc`, `.smc`, `.gb`, `.gbc`, `.gba`,
`.nds`, `.dsi`, `.3ds`, `.cia`, `.cci`, `.cxi`, `.n64`, `.z64`, `.v64`, `.gcm`,
`.rvz`, `.wbfs`, `.wad`, `.nsp`, `.xci`, `.smd`, `.gen`, `.32x`, `.gg`, `.pbp`,
`.cso`, `.chd`, `.gdi`, `.cdi`, `.xbe`, `.xex`, `.rom`), game content packages
(`.pak`, `.pk3`, `.pk4`, `.vpk`, `.bsp`, `.esp`, `.esm`, `.esl`, `.bsa`, `.ba2`,
`.obb`), Minecraft worlds and add-ons (`.mcworld`, `.mcpack`, `.mcaddon`,
`.mctemplate`, `.mcstructure`, `.schematic`, `.litematic`, `.nbt`), Sims and
Roblox files (`.ts4script`, `.sims3pack`, `.rbxl`, `.rbxlx`, `.rbxm`) and
`.unitypackage`. Formats that a normal program or archive can also be — `.exe`,
`.msi`, `.zip`, `.7z`, `.rar`, `.iso`, `.jar`, `.apk`, `.pkg` — deliberately stay
in Programs or Compressed, and the user picks Games in the Add window. `.cbz`
stays Documents because it is a comic.

**Migration.** Saved settings from the old five-category list gain Images,
Compressed and Games and are reordered to the canonical order. The three new
rows take `<Downloads>\<Category>` from `platform::default_download_dir()`, the
same source as the existing rows, so Reset and the Changed filter keep working.
A folder the user picked is never replaced.

**Update check.** The check now runs once on every start, including a browser
handoff start, and in debug builds too; `NIGHT_NO_UPDATE_CHECK=1` is the only
opt-out and exists for tests and screenshots. The feed is the release asset first
(`https://github.com/prantosmss/night-downloader/releases/latest/download/latest.json`)
and the Pages copy second, because the asset is written by the release workflow
itself and is therefore visible the moment a tag publishes. A transient failure
is retried once after 15 seconds, then stays quiet.

Nothing waits for downloads any more. The old path slept for up to 24 hours for
the queue to drain, which is why a new release could be missed for a day. Now a
visible window gets the prompt as soon as the answer arrives, with a plain
"Finish or pause your downloads first." line when downloads are running, and the
existing Update now guard still refuses to start the setup while they run. A
hidden or minimized window gets one information balloon ("Update ready") and the
prompt opens the next time the window is shown. Choosing Later, opening the
download page, or closing the prompt dismisses it for that session; the next
start offers again.

**Not verified here.** The category table and the offer state machine are covered
by unit tests, and the workspace compiles, formats and lints clean on the GNU
toolchain. Neither the tray balloon nor the deferred prompt was exercised in a
running window this pass. `v0.11.0-alpha` is now published as the latest release
and the new feed URL answers with it, but the prompt still needs one manual run
in a window against that release.

**The first published release is `v0.11.0-alpha` (2026-12-16).** Before it, the
Release workflow had never run, so no installer, portable zip, checksum file or
`latest.json` existed: the repository held thirteen tags and zero releases, and
`releases/latest/download/Night-Downloader-Setup.exe` answered 404. The
`releases.atom` feed lists tags, so it was not evidence of a release. The
thirteen tags had been force-updated for the author rewrite, which fires no tag
push event, so nothing started the release job. The tag input was added to the
workflow, and the `v0.11.0-alpha` tag push then ran Release run `49761145562`,
which created the release, uploaded the assets and published it as latest.

## Verification gaps

- Store publishing, Firefox signing, code signing and auto-update hosting need
  external accounts and hosting; none of them are verified here.
- Chrome and Edge 157/158 branded builds no longer accept unpacked extensions
  from `--load-extension`. The browser tests used Chrome for Testing 158 with
  the same Chromium manifest. Final store-install behavior still needs a check.
- The add-on's install-time `hello` was observed with Chrome for Testing 158.
  Branded Chrome cannot load an unpacked add-on from the command line here, so
  the opt-in automatic path and the app's manual path were checked by opening
  Chrome normally. Edge, Brave and Firefox still need the same manual check.
  The app's handling was verified with a framed `hello` through `night-host`.
- FAT32, exFAT and SMB disk-space checks, and post-reboot cold start remain
  untested. Internet Download Manager is not installed here, so no direct
  comparison was possible; run both on the same machine before treating the
  numbers as competitive.
- The packaged alpha setup was installed over the previous alpha and the
  popup was exercised from that installed copy. Tray menu items were not
  clicked through the real notification-area menu; the left-click path was
  verified by posting the same callback message the shell sends to the tray
  window, and the popup appeared with the new status view.
- The Slint license choice is still open (AGENTS.md section 9).

## Startup and port handling

- The control port is chosen by the OS (ephemeral, 127.0.0.1 only) and the
  secret is regenerated every run.
- Startup is retried up to three times with a new port. A failed attempt stops
  its child process before retrying. This covers the small race between picking
  a free port and the component binding it, plus a stale process holding a port.
- Startup failure is surfaced as a plain notice in the window; raw details go to
  `%LOCALAPPDATA%\Night Downloader\engine.log` and `night-downloader.log`.

## Open questions

- Does the free-space check behave well on exFAT USB drives and SMB shares?
  The default path never reserves the file, so only the free-space reading and
  the watchdog need checking. The guarded fast choice is disabled on those
  volumes. Test on real devices.
- Slint license choice (AGENTS.md section 9) still needs an owner decision.

## Public screenshots

- `tools/screenshots.ps1` regenerates the README and landing-page images from
  the real app. It builds with the `screenshots` feature, renders each shot at
  2x (3x for the hero), writes one raw RGBA frame, and encodes lossless PNG and
  WebP with ffmpeg. `-Only 01,03` limits a run; `-SkipBuild` reuses a build.
- Shots: 01 downloads, 02 Add window, 03 disk space, 04 browser setup, 05 tray
  popup, 06 settings, 07 dark/light pair. 02 captures the real per-link Add
  window with the file name, folder, category and checked details. 03 and 04
  crop exactly to their cards and mask the corners; 07 is composed from 01 at
  1x with a 16 px transparent gap.
- Demo data is fixed in `preview.rs`: six rows, two downloading, one paused,
  one queued, two done, with a Bengali name. No real paths or accounts.
- Sizes at 0.3.0-alpha: 01 352 KB PNG / 176 KB WebP (3360x2100); 02 107 KB /
  59 KB (1040x1240); 06 226 KB / 108 KB (2240x1400); 03 63 KB / 44 KB
  (1120x660); 04 88 KB / 54 KB (1120x920); 05 117 KB / 67 KB (920x1200);
  07 236 KB / 107 KB (2256x700). The light variants are within 1 KB of the
  dark ones.
