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

Measured as private working set (the "Memory" column in Task Manager), read with
the `Working Set - Private` performance counter. Release build unless noted,
8 completed rows, 1136x759 window.

| Scenario | Target | Measured | Notes |
|---|---:|---:|---|
| Idle in tray | < 20 MB | not available yet | Tray and close-to-tray are milestone 2. |
| Window open, 8 rows | < 60 MB | 24.9 MB | Empty window: 24.4 MB. Total working set 81.8 MB (includes shared pages). Debug build: 40.3 MB private commit. |
| Cold start to window | < 1 s | 775–1162 ms | Warm runs 775 and 777 ms; first launch after the build 1162 ms. Includes starting the download component. Debug build: 802–2512 ms. |
| Installer size | as small as possible | not available yet | App exe 10.9 MB release, bundled download component 5.4 MB. Installer is milestone 6. |

Private commit (not the Task Manager number) was 39.6 MB with 8 rows. With no
download running, the window used 17 threads and 377 handles.

The start budget is met on warm launches only; the first launch after a build
missed it by 162 ms on this machine. An antivirus scan of the new executable is
the likely cause. Re-measure on a clean machine before release.

IDM comparison: IDM is not installed on this machine, so no direct comparison
was possible. The owner should run the same measurements on a machine with IDM
before the numbers are treated as competitive.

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
