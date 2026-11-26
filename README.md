# NH Downloader

A fast, lightweight, good-looking download manager for Windows. Native Rust + Slint UI, no browser engine.

Start with `AGENTS.md` (rules and architecture). Milestone 1 results and
measurements are in `design/notes.md`.

## Build

```
cargo run -p nh-app                 # opens the spike window
cargo build --release -p nh-app     # optimized build
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

You also need the bundled download component in `crates/nh-app/resources/` (not committed). Fetch the pinned build once:

```
powershell -ExecutionPolicy Bypass -File tools/fetch-engine.ps1
```

The app looks for `resources/aria2c.exe` next to the executable, in a `resources/`
folder beside it, or in the crate's `resources/` folder during development. Set
`NH_ENGINE_PATH` to override the location for local testing.

For automated testing only, debug builds accept `NH_SPIKE_ADD_URL` with one
or more links separated by `|` and add them when the window opens. The hook is
compiled out of release builds.

The first spike was verified with Rust 1.100.0 on Windows 11 using the GNU
Windows target; this machine has no Visual Studio Build Tools. Production builds
should use the MSVC target.

## Continuous integration

Every push to `main`, and every pull request, runs `.github/workflows/ci.yml` on
a Windows runner: formatting, lints and the full test suite.

## Releases

`.github/workflows/release.yml` publishes a GitHub release when a tag named
`v<version>` is pushed. The tag must match the workspace version in
`Cargo.toml`; the workflow fails before building if they differ.

To release a new version:

1. Bump `version` in `Cargo.toml`.
2. Commit the change.
3. Tag that commit, for example `git tag v0.1.0-alpha.2`.
4. Push the tag: `git push origin v0.1.0-alpha.2`.

The workflow fetches the pinned download component, installs Inno Setup, runs
the same checks as CI, and builds the setup program and portable ZIP. It then
publishes `NH-Downloader-<version>-Setup.exe`, `NH-Downloader-<version>.zip`
and `SHA256SUMS.txt`. Versions containing a hyphen are marked as pre-releases;
the current alpha is `0.1.0-alpha.1`.

Release builds are not code-signed yet, so Windows SmartScreen may ask for
confirmation before running the setup.
