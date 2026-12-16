# PROJECT_STATE.md: Night Downloader

The canonical session handoff for this repository. Read it first. It records what is decided and what is proven, never what is hoped. Where it disagrees with another document about current state it wins; for product rules, `AGENTS.md` wins.

**Last updated:** 2026-12-16
**Workspace version:** `0.11.0-alpha` (`Cargo.toml`)
**Last published release:** `0.10.2-alpha` (`docs/latest.json`, tag `v0.10.2-alpha`, 2026-12-06)
**Working tree:** clean except the untracked `crates/nh-app/` stray folder. Last commit is `ff008c0 ci: accept a tag input so a release can be re-run from main`.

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
- No release exists at all: the repository holds thirteen tags and zero releases, so `releases/latest/download/Night-Downloader-Setup.exe` returns 404 and the release-asset feed has never answered a real request. `releases.atom` lists tags rather than releases, so it is not evidence that a release exists.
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
| Re-release `0.11.0-alpha` so its release carries real files | Sadik | Decided 2026-12-16; needs the two pushes and the manual run in Release state |
| Refresh the site's release copy after each release | Sadik | Manual by design; the command is in Release state |
| One manual GUI run of the update path against a published release | Code | Blocked until a release newer than the running build exists |
| Stray untracked `crates/nh-app/` (a `resources` folder only, not a workspace member) | Sadik | Left untouched on purpose; decide whether to delete or adopt |

## Release state (2026-12-16)

The Release workflow had never run: zero runs in the repository's history, and the Actions tab reported "This workflow has no runs yet". That is why there is no release at all, only tags. The only three runs that exist all came from the 2026-12-16 push to `main`, and none of them is Release: `pages-build-deployment` succeeded, `CI` failed after 8m47s, `Pages` failed after 12s. Force-updating the thirteen existing tags fired no tag push event, so nothing started the release job. The other two failures were diagnosed on the same day: CI's Windows check, clippy, tests and site job all passed and only its `links` job failed, on the three 404s for the installer, portable zip and checksums; the Actions Pages workflow failed at `configure-pages` because Pages deploys from the `docs/` branch, so it was removed and the branch deploy keeps the site live.

Chosen path: re-release `0.11.0-alpha` rather than bump the version.

1. `git push origin main`
2. `git push --force origin v0.11.0-alpha`
3. Actions > Release > Run workflow, branch `main`, tag `v0.11.0-alpha`, dry_run unchecked.
4. After the release succeeds, refresh the site's copy with `curl.exe -L -o docs/latest.json https://github.com/prantosmss/night-downloader/releases/latest/download/latest.json` and commit that file.

The `tag` input exists for exactly this case: GitHub's dropdown lists branches, not tags, and the workflow refuses a real release that does not run on a version tag. No release exists yet, so the job creates one from the tag as a draft, uploads the five assets, and then publishes it as the latest normal release.

Done when `releases/latest/download/Night-Downloader-Setup.exe` and `releases/latest/download/latest.json` both return 200, and the release lists the installer, the portable zip, `SHA256SUMS.txt` and `latest.json`.

## Decisions locked

- **2026-12-15 — Eight categories, canonical order.** Documents, Music, Video, Images, Compressed, Programs, Games, Other. Games is automatic only for unambiguous game formats; `.exe`, `.msi`, `.zip`, `.7z`, `.rar`, `.iso`, `.jar`, `.apk` and `.pkg` stay in Programs or Compressed and the user picks Games in the Add window.
- **2026-12-15 — Update check on every startup only.** No periodic daily check. It runs on browser handoff starts and in debug builds; `NIGHT_NO_UPDATE_CHECK=1` is the only opt-out. One retry after a transient failure.
- **2026-12-15 — Feed order.** The release asset first, the Pages copy second, so a new tag is visible immediately. The release workflow now verifies the live feed shows the new version.
- **2026-12-15 — Offer behaviour.** Nothing waits for downloads. A visible window prompts at once; running downloads add "Finish or pause your downloads first." A hidden window gets one tray notice and the prompt waits for the next show. Dismissal lasts for the session only.
- **2026-12-15 — New category folders** use `platform::default_download_dir()` rather than a custom Other folder, so Reset and the Changed filter stay consistent.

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

Run the release steps in Release state, then confirm both URLs answer 200 and that a copy running `0.10.2-alpha` offers `0.11.0-alpha`.

After that the only open engineering item is one manual GUI run of the update prompt paths: a visible window, a hidden window with the tray balloon, and the deferred prompt on the next show. None of the three has been exercised in a running app yet.
