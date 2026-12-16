# PROJECT_STATE.md: Night Downloader

The canonical session handoff for this repository. Read it first. It records what is decided and what is proven, never what is hoped. Where it disagrees with another document about current state it wins; for product rules, `AGENTS.md` wins.

**Last updated:** 2026-12-16
**Workspace version:** `0.11.0-alpha` (`Cargo.toml`)
**Last published release:** `0.11.0-alpha` (`docs/latest.json`, tag `v0.11.0-alpha`, 2026-12-16, published 09:23:12Z)
**Working tree:** uncommitted release-record refresh and automatic metadata commit (`docs/latest.json`, `PROJECT_STATE.md`, `design/notes.md`, `README.md`, `.github/workflows/ci.yml`, `.github/workflows/release.yml`); untracked `crates/nh-app/` stray folder. Last commit is `89982b4 docs: correct the release record to zero releases and thirteen tags`.

## What this is

Night Downloader is a fast, very lightweight download manager for Windows, in the spirit of Internet Download Manager but modern and calm. aria2 runs as a hidden local child process behind a per-session secret; the UI is native Rust + Slint with no browser engine; a disk-space guard stops a download before a drive runs out and never zero-fills a whole file; a browser add-on hands over signed-in links without any setup. Product rules, banned words and the design tokens are in `AGENTS.md`.

## Read in this order

1. This file.
2. `AGENTS.md` — product rules, behaviours, design system, working agreements. Sections 2 (no technical terms in user-facing text), 4 (behaviours), 5 (design tokens) and 7 (verification commands) are the ones a new session breaks first.
3. `design/notes.md` — measured results, spike findings, known verification gaps.
4. `README.md` — the public description; its wording must still pass section 2 of `AGENTS.md`.

## Authoritative documents

| Question | Authoritative document |
|---|---|
| Product rules, banned words, disk-space policy | `AGENTS.md` sections 2 and 4.1 |
| Colours, type, spacing, control heights | `crates/night-app/ui/tokens.slint`; mirrored in `AGENTS.md` section 5 |
| Engine option schema and friendly labels | `data/aria2-options.json` and `data/option-friendly.json` |
| Categories and file-type detection | `crates/night-app/src/settings/categories.rs` |
| Update feed and install flow | `crates/night-app/src/update.rs`, `crates/night-app/src/main.rs` |
| Measured performance and known gaps | `design/notes.md` |
| Version number | workspace `Cargo.toml`; `docs/latest.json` is the published copy |
| Release and site publishing | `.github/workflows/release.yml` |

## Verified, and by what evidence

All of the following ran on 2026-12-15 with `RUSTUP_HOME` and `CARGO_HOME` pointing at the user profile and toolchain `+stable-x86_64-pc-windows-gnu`. The default nightly MSVC toolchain has no `link.exe` on this machine, so use the GNU one.

- `cargo fmt --all -- --check` — exit 0.
- `cargo clippy --workspace --all-targets -- -D warnings` — exit 0, no warnings.
- `cargo test --workspace -- --test-threads=1` — 222 passed in `night-app`, 7 in `night-host`, 0 failed.
- Eight categories and the extension table are covered by unit tests in `settings/categories.rs` and `settings/mod.rs`, including the five-category migration and the `game.z64` versus `movie.7z.001` ordering.
- The startup offer state machine is covered by three tests in `main.rs` (`update_offer`).
- The feed order is covered by six tests in `update.rs`.
- The release workflow uploads `latest.json` to the release as an asset and then polls the live URL until it reports the new version, failing the job otherwise. Read from `.github/workflows/release.yml`; not executed in this session.

## Not verified

- The tray balloon and the deferred prompt were never exercised in a running window. Only the state machine is tested; no GUI was launched this pass.
- The live release `v0.11.0-alpha` was published on 2026-12-16 at 09:23:12Z and its stable installer, portable zip, `SHA256SUMS.txt` and `latest.json` URLs all return 200 with sizes matching the refreshed `docs/latest.json` (verified by `node tools/check-site.mjs --remote`). The app's update prompt against this release has not been exercised in a running GUI; that manual run remains open.
- The committed screenshots predate the eight categories: `docs/screenshots/02-add-link-*.png` still shows five chips.
- FAT32, exFAT and SMB free-space behaviour, and post-reboot cold start, remain untested (`design/notes.md`).
- Chrome and Edge branded builds no longer load an unpacked add-on from the command line; the store path is unverified.
- No Internet Download Manager is installed on this machine, so the performance budgets have no direct comparison yet.

## Open, and who owns it

| Item | Owner | State |
|---|---|---|
| Slint licence choice (GPLv3, royalty-free desktop, or commercial) before the first public release | Sadik | Open since before 0.11.0; `AGENTS.md` section 9 |
| Simplified 16 px tray mark | Sadik / design | Open; the three-bar mark is too thin at that size |
| Regenerate the public screenshots for eight categories, or defer to the release pass | Sadik | Question asked 2026-12-15, not yet answered |
| Refresh the site's release copy after each release | Code | Automated in the Release workflow: commits `docs/latest.json` to `main` as Sadik Pranto, requests a Pages build and dispatches CI; `0.11.0-alpha` was the last manual refresh, uncommitted |
| One manual GUI run of the update path against a published release | Code | `v0.11.0-alpha` is published; run a `0.10.2-alpha` copy against it and check visible, hidden and deferred prompts |
| Stray untracked `crates/nh-app/` (a `resources` folder only, not a workspace member) | Sadik | Left untouched on purpose; decide whether to delete or adopt |

## Release state (2026-12-16)

`v0.11.0-alpha` was published on 2026-12-16 at 09:23:12Z by Release run `49761145562` (tag push on `89982b4`), which completed every job and step successfully. The release is a normal, latest release with the stable setup (`10,039,451` bytes, `9.6 MB`), portable zip (`10,709,317` bytes, `10.2 MB`), `SHA256SUMS.txt`, and `latest.json` (which reports `version: 0.11.0-alpha`). Before this run the repository held thirteen tags and zero releases; force-updating the old tags had fired no tag push event, so nothing had started the release job.

CI run `49759625695` on main commit `89982b4` failed only its `links` job (`Check the live download links`). It was queued at 09:03:36Z but its jobs did not run until 11:34Z, after the 09:23Z release; `node tools/check-site.mjs --remote` therefore saw the new v0.11.0-alpha asset sizes (`10,039,451` / `10,709,317`) while the committed `docs/latest.json` still recorded `0.10.2-alpha` (`9,996,903` / `10,630,378`). The `Check on Windows` and `Check the landing page` jobs passed. This is the documented post-release step 4, not a workflow or asset fault.

Refreshed `docs/latest.json` from `https://github.com/prantosmss/night-downloader/releases/latest/download/latest.json`; `node tools/check-site.mjs --local`, `--built` and `--remote` pass with it. The release body generated only `**Full Changelog**`, so `latest.json.notes` is `[]`; the app hides "What's changed?" when empty.

Automation (uncommitted, added after this failure): `.github/workflows/release.yml` now commits the generated `docs/latest.json` to `main` via the Contents API as Sadik Pranto after its live-link checks pass, requests a legacy Pages build with `POST /repos/prantosmss/night-downloader/pages/builds`, and dispatches `ci.yml` on `main` (the default `GITHUB_TOKEN` commit triggers neither push workflows nor a Pages build). `ci.yml` gained `workflow_dispatch`; release workflow permissions are `actions: write`, `contents: write`, `pages: write`. One-time setup: none; no repository secrets or settings changes are needed. The first real tag after these files are pushed exercises the path.

Steps completed:
1. `git push origin main` (done before the tag push)
2. `git push --force origin v0.11.0-alpha` -> Release run `49761145562` succeeded via tag push (no manual dispatch needed)
3. Release published as latest by the workflow
4. Refresh `docs/latest.json` from the live feed: done in the working tree, needs commit and push to rerun CI green; the Release workflow now does this automatically for later tags

Done when `releases/latest/download/Night-Downloader-Setup.exe`, `releases/latest/download/Night-Downloader.zip` and `releases/latest/download/latest.json` return 200 and match the release; all three verified on 2026-12-16.

## Decisions locked

- **2026-12-15 — Eight categories, canonical order.** Documents, Music, Video, Images, Compressed, Programs, Games, Other. Games is automatic only for unambiguous game formats; `.exe`, `.msi`, `.zip`, `.7z`, `.rar`, `.iso`, `.jar`, `.apk` and `.pkg` stay in Programs or Compressed and the user picks Games in the Add window.
- **2026-12-15 — Update check on every startup only.** No periodic daily check. It runs on browser handoff starts and in debug builds; `NIGHT_NO_UPDATE_CHECK=1` is the only opt-out. One retry after a transient failure.
- **2026-12-15 — Feed order.** The release asset first, the Pages copy second, so a new tag is visible immediately. The release workflow now verifies the live feed shows the new version.
- **2026-12-15 — Offer behaviour.** Nothing waits for downloads. A visible window prompts at once; running downloads add "Finish or pause your downloads first." A hidden window gets one tray notice and the prompt waits for the next show. Dismissal lasts for the session only.
- **2026-12-15 — New category folders** use `platform::default_download_dir()` rather than a custom Other folder, so Reset and the Changed filter stay consistent.
- **2026-12-16 — Release workflow records its own metadata.** The Release workflow commits `docs/latest.json` to `main` as Sadik Pranto, requests a Pages build and dispatches CI after publishing a release. Dry runs skip this. No PAT or repository secret is needed; the workflow uses `GITHUB_TOKEN` with `actions: write`, `contents: write` and `pages: write`.

## Hard constraints a newcomer would otherwise violate

- The technical stack is invisible in the normal path. No "aria2", "engine", "RPC", "sidecar", "split", "segment", "prealloc", any `--flag`, or any raw error code in user-facing text. Advanced mode may show a real name, and only with the Advanced marker.
- `tokens.slint` is the only place a hex colour or a raw font size may appear. A test fails otherwise.
- Never zero-fill the whole file. The engine starts with `--file-allocation=none`, and the guard chooses any other mode. Staging files are marked sparse before the engine opens them.
- Never block the UI thread; engine and network work runs on the runtime and reaches the UI through `invoke_from_event_loop`.
- No `unwrap()` or `expect()` outside tests and startup invariants.
- Do not commit, push, publish or spend money without Sadik's explicit approval. Commits use his GitHub identity.
- The release tag is `v` plus the exact workspace version and must match `Cargo.toml`; every copy bumps in the same commit.
- `crates/nh-app/` is not a workspace member and is not referenced by the build.

## Next action

Commit and push the refreshed `docs/latest.json`, the release workflow automation, and the documentation updates so CI's `links` job reruns green and the next tag uses the automation. Then run one manual GUI update check with a `0.10.2-alpha` build against `v0.11.0-alpha` covering the visible window, hidden window with tray balloon, and deferred prompt paths. None of the three has been exercised in a running app yet.
