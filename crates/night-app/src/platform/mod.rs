//! Small OS-specific helpers. Windows is the first target; other platforms
//! fall back to harmless defaults until they are supported properly.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

mod browsers;
pub use browsers::{browsers, extension_dir, open_extensions, Browser, Family};

mod chrome_extension;
pub use chrome_extension::{
    addon_status, auto_install_chrome, open_chrome_extensions, AutoInstallOutcome,
};

mod clipboard;
pub use clipboard::copy_text;

mod filesystem;
pub use filesystem::{copy_verified, drive_facts, hide_folder, mark_sparse};

mod folder;
pub use folder::pick_folder;

mod instance;
pub use instance::{activate_existing, already_running};

mod job;
pub use job::JobObject;

mod notify;
pub use notify::{tray_notice, tray_notice_info};

mod process;
pub(crate) use process::unique_target;
pub use process::{kill_leftover, move_file, write_pid};

mod system;
pub use system::{animations_enabled, set_window_theme, uses_dark_mode};

mod window_position;
pub(crate) use window_position::{
    finish_main_window, focus_popup_window, native_handle, prepare_main_window,
    remember_quick_window, save_main_window, set_main_window_resolver, show_popup, PopupTarget,
    WindowFrame, ADD_WINDOW_SIZE, DONE_WINDOW_SIZE, PROGRESS_WINDOW_SIZE, QUICK_WINDOW_SIZE,
    UPDATE_WINDOW_SIZE,
};

/// Folder for logs, the session file and other app data.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Night Downloader")
}

/// Saved settings, safe to edit by hand but normally owned by the app.
pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// Random per-run token the browser helper must present before it can add a
/// download. Lives in the user's local app data, which other accounts cannot
/// read.
pub fn host_token_path() -> PathBuf {
    data_dir().join("host-token.txt")
}

/// Stable per-user pipe name. The token below authenticates the caller; the
/// name only has to be predictable for both of our binaries.
pub fn host_pipe_name() -> String {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    // FNV-1a: small, deterministic, and good enough for a local name.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in local.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("night-downloader-{hash:016x}")
}

/// Default place for new downloads. Kept separate from the browser's folder
/// so unfinished files are easy to find and clean up.
pub fn default_download_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Downloads").join("Night Downloader")
}

/// Explorer reads forward slashes as a search and falls back to Documents.
/// The download component reports paths with forward slashes, so translate
/// them to the backslashes Explorer expects before opening anything.
#[cfg(windows)]
fn explorer_path(path: &Path) -> std::ffi::OsString {
    std::ffi::OsString::from(path.to_string_lossy().replace('/', "\\"))
}

/// Open a web page in the user's browser. The updater only passes validated
/// release pages here.
pub fn open_url(url: &str) -> Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(url)
            .spawn()
            .with_context(|| format!("opening {url}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .with_context(|| format!("opening {url}"))?;
        Ok(())
    }
}

/// Ask Windows to open a finished file with whatever app owns it.
pub fn open_path(path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(explorer_path(path))
            .spawn()
            .with_context(|| format!("opening {}", path.display()))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .with_context(|| format!("opening {}", path.display()))?;
        Ok(())
    }
}

/// Explorer fails to select a file when `/select,` and a path containing
/// spaces arrive as one quoted argument; it silently falls back to Documents.
/// Keep the switch and the path as separate arguments.
#[cfg(windows)]
fn explorer_select_arguments(path: &Path) -> [std::ffi::OsString; 2] {
    [std::ffi::OsString::from("/select,"), explorer_path(path)]
}

/// Open the containing folder with the file selected.
pub fn show_in_folder(path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .args(explorer_select_arguments(path))
            .spawn()
            .with_context(|| format!("showing {}", path.display()))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let folder = path.parent().unwrap_or(path);
        std::process::Command::new("xdg-open")
            .arg(folder)
            .spawn()
            .with_context(|| format!("showing {}", folder.display()))?;
        Ok(())
    }
}

/// Locate the bundled download component. Never shown to users.
///
/// Search order: explicit development override, next to the executable
/// (installed layout), then the crate's `resources` folder (development).
pub fn engine_binary() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("NIGHT_ENGINE_PATH") {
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
        assert!(data_dir().ends_with("Night Downloader"));
    }

    #[test]
    fn default_downloads_are_inside_the_user_profile() {
        assert!(default_download_dir().ends_with("Night Downloader"));
    }

    #[cfg(windows)]
    #[test]
    fn explorer_paths_use_backslashes() {
        assert_eq!(
            explorer_path(Path::new(
                "C:/Users/You/Downloads/Night Downloader/file.zip"
            )),
            std::ffi::OsString::from("C:\\Users\\You\\Downloads\\Night Downloader\\file.zip")
        );
        assert_eq!(
            explorer_path(Path::new("C:/Users/You/নতুন ফাইল.pdf")),
            std::ffi::OsString::from("C:\\Users\\You\\নতুন ফাইল.pdf")
        );
    }

    #[cfg(windows)]
    #[test]
    fn explorer_select_keeps_the_switch_and_path_apart() {
        let arguments = explorer_select_arguments(Path::new(
            "C:/Users/You/Downloads/Night Downloader/file.zip",
        ));
        assert_eq!(arguments[0], std::ffi::OsString::from("/select,"));
        assert_eq!(
            arguments[1],
            std::ffi::OsString::from("C:\\Users\\You\\Downloads\\Night Downloader\\file.zip")
        );
    }
}
