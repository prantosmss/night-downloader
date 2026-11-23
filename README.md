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

For automated testing only, `NH_SPIKE_ADD_URL` accepts one or more links
separated by `|` and adds them when the window opens. This temporary hook must
not ship in a release build.

The first spike was verified with Rust 1.100.0 on Windows 11 using the GNU
Windows target; this machine has no Visual Studio Build Tools. Production builds
should use the MSVC target.
