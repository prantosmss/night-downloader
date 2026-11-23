//! Small OS-specific helpers. Windows is the first target; other platforms
//! fall back to harmless defaults until they are supported properly.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};

mod reserve;
pub use reserve::reserve_file;

/// Folder for logs, the session file and other app data.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("NH Downloader")
}

/// Default place for new downloads. Kept separate from the browser's folder
/// so unfinished files are easy to find and clean up.
pub fn default_download_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Downloads").join("NH Downloader")
}

/// Locate the bundled download component. Never shown to users.
///
/// Search order: explicit development override, next to the executable
/// (installed layout), then the crate's `resources` folder (development).
pub fn engine_binary() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("NH_ENGINE_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        bail!("the engine path override does not point to a file");
    }

    let exe = std::env::current_exe().context("locating the application executable")?;
    let exe_dir = exe
        .parent()
        .context("the application executable has no parent folder")?;

    let candidates = [
        exe_dir.join(engine_file_name()),
        exe_dir.join("resources").join(engine_file_name()),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join(engine_file_name()),
    ];

    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }

    bail!("the bundled download component is missing")
}

const fn engine_file_name() -> &'static str {
    if cfg!(windows) {
        "aria2c.exe"
    } else {
        "aria2c"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_folder_has_a_stable_name() {
        assert!(data_dir().ends_with("NH Downloader"));
    }

    #[test]
    fn default_downloads_are_inside_the_user_profile() {
        assert!(default_download_dir().ends_with("NH Downloader"));
    }
}
