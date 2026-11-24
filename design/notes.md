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

## Fast disk-space reservation on NTFS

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
| stock `falloc` | 2.25 s per 100 MiB (zero-fill fallback) | yes for the fast path | Blocks the engine; grows linearly with file size. |
| stock `prealloc` | 2.25 s per 100 MiB | no | Also zero-fills; same blocking cost. |
| `SetFileInformationByHandle(FileAllocationInfo)` + set EOF | **8 ms for 512 MiB** | no | Reserves clusters and sets length in one metadata call. Free space dropped by exactly 512 MiB. |

The Rust-side call was verified with a 512 MiB file: allocation size 512 MiB,
end of file 512 MiB, constant free-space drop 512 MiB, no zero-fill.

**Recommendation (implemented in the spike):** keep stock aria2, run it with
`--file-allocation=none`, and reserve the file from Rust with
`SetFileInformationByHandle(FileAllocationInfo)` once the download's final path
and size are known. This gives instant reservation without administrator rights
and without blocking the engine.

End-to-end verification: a throttled 100 MiB download showed live progress while
the file already had its full logical length, the engine log had no falloc/zero
fill warning, and the finished file's SHA-256 matched the source. The release
build was re-checked with an 8 MiB throttled download: the app logged
`space reserved size=8388608`, the row showed 7.6 of 8.0 MB while the file
already had its full length, and the finished SHA-256 matched the source.

Open risks for milestone 2: the reservation currently happens shortly after the
first status update, not before the first byte; very large files and low-free
space need a dedicated test; FAT32, exFAT and SMB shares have not been tested
(the call may fail or behave differently, so a fallback is still required).
The "Reserve disk space: Smart / Standard" setting must control this app-level
strategy, not expose the engine's raw allocation mode.

## Text rendering

Bengali shaping result: **verified**. `বাংলা-নমুনা.pdf` rendered correctly in the
download row and in the saved file name, with no missing glyphs or broken joins
(`design/screenshots/live-download.png`).

Fonts: Inter and JetBrains Mono (both OFL) are embedded in the executable from
`crates/nh-app/ui/fonts/` with `import "fonts/*.ttf";` in `app-window.slint`.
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

- The generated list has 165 download options plus 7 app rows (172 total). 23
  options have friendly first-class labels; the other 142 are behind Advanced.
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
  carried `Cookie: nh_session=yes`, the page as `Referer`, and the browser's
  user agent.
- The native helper accepted framed `activate` and `add` messages and returned
  only `{"ok":true}`. Chrome, Edge, Brave and Firefox registrations are written
  by the installer.
- A site set to "Never" left the download in the browser and added nothing to
  the app. The popup and options page are shown in
  `milestone4-extension-popup*.png` and `milestone4-extension-options.png`.
- The Chromium build uses a fixed extension ID
  (`koemigncogohaicglclenpkldhlcbomk`); Firefox uses
  `nh-downloader@nh.app`. Only the bundled fonts and a tiny shared API layer are
  included.

Installer (milestone 6):

- The per-user setup was installed and launched. App files, Start Menu and
  desktop shortcuts, uninstall entry, native-host registrations and both the
  Chromium and Firefox add-on folders were present.
- The portable ZIP was extracted and installed separately with `-NoLaunch`, and
  the same checks passed.
- `uninstall.ps1 -Quiet -RemoveSettings` removed the app, data, shortcuts,
  registrations and uninstall entry after both paths. The
  `Downloads\NH Downloader` files survived, as promised.
- Setup is an IExpress package around the same files as the portable ZIP.
  IExpress flattens folders, so the setup carries the add-on as one small
  archive and the installer unpacks it. Setup is not code-signed yet, so
  SmartScreen can warn (documented in the README).

Redesign pass (after milestone 6):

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

## Verification gaps

- Store publishing, Firefox signing, code signing and auto-update hosting need
  external accounts and hosting; none of them are verified here.
- Chrome and Edge 157/158 branded builds no longer accept unpacked extensions
  from `--load-extension`. The browser tests used Chrome for Testing 158 with
  the same Chromium manifest. Final store-install behavior still needs a check.
- FAT32, exFAT and SMB reservation paths, and post-reboot cold start remain
  untested. Internet Download Manager is not installed here, so no direct
  comparison was possible; run both on the same machine before treating the
  numbers as competitive.
- The Slint license choice is still open (AGENTS.md section 9).

## Startup and port handling

- The control port is chosen by the OS (ephemeral, 127.0.0.1 only) and the
  secret is regenerated every run.
- Startup is retried up to three times with a new port. A failed attempt stops
  its child process before retrying. This covers the small race between picking
  a free port and the component binding it, plus a stale process holding a port.
- Startup failure is surfaced as a plain notice in the window; raw details go to
  `%LOCALAPPDATA%\NH Downloader\engine.log` and `nh-downloader.log`.

## Open questions

- Does the app-level reservation behave well on exFAT USB drives and SMB shares?
  Test on real devices.
- Slint license choice (AGENTS.md section 9) still needs an owner decision.
