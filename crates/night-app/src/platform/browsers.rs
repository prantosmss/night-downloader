//! Finds installed browsers and opens their extension pages.
//!
//! Chrome, Edge and Brave cannot add a local add-on without the user's help,
//! so the app only opens the right page. The user completes the browser's own
//! "Load unpacked" step. Firefox uses its temporary add-on page instead.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};

/// The browser family decides which extension page and add-on flow to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Chrome,
    Edge,
    Brave,
    Firefox,
}

impl Family {
    pub fn is_firefox(self) -> bool {
        self == Self::Firefox
    }

    /// The local page that loads a local add-on. These never leave the browser.
    pub fn extension_page(self) -> &'static str {
        match self {
            Self::Chrome => "chrome://extensions",
            Self::Edge => "edge://extensions",
            Self::Brave => "brave://extensions",
            Self::Firefox => "about:debugging#/runtime/this-firefox",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    pub name: &'static str,
    pub path: PathBuf,
    pub family: Family,
}

impl Browser {
    pub fn is_firefox(&self) -> bool {
        self.family.is_firefox()
    }

    pub fn extension_page(&self) -> &'static str {
        self.family.extension_page()
    }
}

struct Spec {
    name: &'static str,
    exe: &'static str,
    family: Family,
    fallbacks: &'static [&'static str],
}

const SPECS: [Spec; 4] = [
    Spec {
        name: "Chrome",
        exe: "chrome.exe",
        family: Family::Chrome,
        fallbacks: &[
            r"%ProgramFiles%\Google\Chrome\Application\chrome.exe",
            r"%ProgramFiles(x86)%\Google\Chrome\Application\chrome.exe",
            r"%LOCALAPPDATA%\Google\Chrome\Application\chrome.exe",
        ],
    },
    Spec {
        name: "Edge",
        exe: "msedge.exe",
        family: Family::Edge,
        fallbacks: &[
            r"%ProgramFiles(x86)%\Microsoft\Edge\Application\msedge.exe",
            r"%ProgramFiles%\Microsoft\Edge\Application\msedge.exe",
            r"%LOCALAPPDATA%\Microsoft\Edge\Application\msedge.exe",
        ],
    },
    Spec {
        name: "Brave",
        exe: "brave.exe",
        family: Family::Brave,
        fallbacks: &[
            r"%ProgramFiles%\BraveSoftware\Brave-Browser\Application\brave.exe",
            r"%ProgramFiles(x86)%\BraveSoftware\Brave-Browser\Application\brave.exe",
            r"%LOCALAPPDATA%\BraveSoftware\Brave-Browser\Application\brave.exe",
        ],
    },
    Spec {
        name: "Firefox",
        exe: "firefox.exe",
        family: Family::Firefox,
        fallbacks: &[
            r"%ProgramFiles%\Mozilla Firefox\firefox.exe",
            r"%ProgramFiles(x86)%\Mozilla Firefox\firefox.exe",
            r"%LOCALAPPDATA%\Mozilla Firefox\firefox.exe",
        ],
    },
];

/// Installed browsers in a stable order: Chrome, Edge, Brave, Firefox.
pub fn browsers() -> Vec<Browser> {
    SPECS
        .iter()
        .filter_map(|spec| {
            let path = app_path(spec.exe).or_else(|| {
                spec.fallbacks
                    .iter()
                    .filter_map(|path| expand(path))
                    .find(|path| path.is_file())
            })?;
            Some(Browser {
                name: spec.name,
                path,
                family: spec.family,
            })
        })
        .collect()
}

/// Open the browser's own extension page. If the browser is already running,
/// the page opens in the profile the user is using.
pub fn open_extensions(browser: &Browser) -> Result<()> {
    std::process::Command::new(&browser.path)
        .arg(browser.extension_page())
        .spawn()
        .with_context(|| format!("opening the {} extension page", browser.name))?;
    Ok(())
}

/// The add-on folder that the setup installed, or the checkout's copy while
/// developing. Firefox has its own copy because its manifest is different.
pub fn extension_dir(firefox: bool) -> Result<PathBuf> {
    let exe = std::env::current_exe().context("locating the application executable")?;
    let exe_dir = exe
        .parent()
        .context("the application executable has no parent folder")?;
    let installed = exe_dir.join("browser");
    let base = if installed.join("manifest.json").is_file() {
        installed
    } else {
        let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("extension");
        if dev.join("manifest.json").is_file() {
            dev
        } else {
            bail!("the browser add-on files are missing");
        }
    };

    if firefox {
        let prepared = base.join("firefox");
        if prepared.join("manifest.json").is_file() {
            return Ok(prepared);
        }
        bail!("the Firefox add-on files are missing");
    }
    Ok(base)
}

#[cfg(windows)]
fn app_path(exe: &str) -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };

    let subkey: Vec<u16> =
        format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{exe}\0")
            .encode_utf16()
            .collect();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buffer = [0u16; 1024];
        let mut size = (buffer.len() * std::mem::size_of::<u16>()) as u32;
        // SAFETY: the subkey is nul-terminated, and the buffer and its byte
        // length describe a valid writable region for the call.
        let status = unsafe {
            RegGetValueW(
                root,
                subkey.as_ptr(),
                std::ptr::null(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr() as *mut core::ffi::c_void,
                &mut size,
            )
        };
        if status == 0 {
            let length = (size as usize / std::mem::size_of::<u16>()).saturating_sub(1);
            let value = String::from_utf16_lossy(&buffer[..length]);
            if let Some(path) = clean_path(&value) {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn app_path(_exe: &str) -> Option<PathBuf> {
    None
}

/// App Paths values are usually a plain path, sometimes quoted, and sometimes
/// followed by arguments. Keep only the executable.
fn clean_path(value: &str) -> Option<PathBuf> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let direct = PathBuf::from(value);
    if direct.is_file() {
        return Some(direct);
    }
    if let Some(rest) = value.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            let quoted = PathBuf::from(&rest[..end]);
            if quoted.is_file() {
                return Some(quoted);
            }
        }
    }
    let first = value.split_whitespace().next()?;
    let path = PathBuf::from(first);
    path.is_file().then_some(path)
}

/// Expand `%VAR%` segments in a fallback path. Returns None when a variable is
/// missing, so a half-built path never matches a real file by accident.
fn expand(path: &str) -> Option<PathBuf> {
    let mut out = String::new();
    let mut rest = path;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('%')?;
        let name = &after[..end];
        out.push_str(&std::env::var(name).ok()?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(PathBuf::from(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_browser_uses_its_own_local_page() {
        assert_eq!(Family::Chrome.extension_page(), "chrome://extensions");
        assert_eq!(Family::Edge.extension_page(), "edge://extensions");
        assert_eq!(Family::Brave.extension_page(), "brave://extensions");
        assert_eq!(
            Family::Firefox.extension_page(),
            "about:debugging#/runtime/this-firefox"
        );
    }

    #[test]
    fn only_firefox_uses_the_temporary_add_on_flow() {
        assert!(!Family::Chrome.is_firefox());
        assert!(Family::Firefox.is_firefox());
    }

    #[test]
    fn quoted_and_bare_app_paths_are_cleaned() {
        let exe = std::env::current_exe().expect("test executable");
        let value = format!("\"{}\" --flag", exe.display());
        assert_eq!(clean_path(&value), Some(exe.clone()));
        assert_eq!(clean_path(&exe.display().to_string()), Some(exe));
        assert_eq!(clean_path(""), None);
    }

    #[test]
    fn missing_environment_variables_do_not_build_a_path() {
        assert!(expand(r"%NIGHT_MISSING_VARIABLE%\browser.exe").is_none());
    }
}
