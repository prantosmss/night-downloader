//! Reads Chrome's own record of the add-on and runs the opt-in automatic
//! setup. The automation script is shared with the installer; this module only
//! launches it with the add-on folder and reads its plain result.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use super::Browser;

/// The fixed ID from extension/manifest.json. The native host registration
/// uses the same value, so the add-on keeps its identity across updates.
pub const EXTENSION_ID: &str = "koemigncogohaicglclenpkldhlcbomk";

const INSTALL_SCRIPT: &str = include_str!("../../../../tools/install-extension.ps1");
#[cfg(windows)]
const HIDDEN_CONSOLE: u32 = 0x0800_0000;

/// What Chrome currently has, as written in its own profile files. `installed`
/// only means the add-on is listed; `developer_mode` is also required for the
/// unpacked copy to keep working.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddonStatus {
    pub installed: bool,
    pub developer_mode: bool,
    /// True when Chrome points at a different add-on folder than this app.
    pub stale_path: bool,
    pub profile: String,
}

impl AddonStatus {
    fn missing() -> Self {
        Self {
            installed: false,
            developer_mode: false,
            stale_path: false,
            profile: "Default".to_owned(),
        }
    }
}

/// The result of one automatic setup run. `message` is plain enough to show;
/// `detail` is for the log file.
#[derive(Debug, Clone)]
pub struct AutoInstallOutcome {
    pub success: bool,
    pub message: String,
    pub detail: String,
    pub developer_mode: bool,
}

/// Look at the profile Chrome used last. A failure to read anything is not an
/// error: it just means the setup screen offers the normal first-run state.
pub fn addon_status() -> AddonStatus {
    let Some(user_data_dir) = user_data_dir() else {
        return AddonStatus::missing();
    };
    let profile = profile_from_local_state(&user_data_dir).unwrap_or_else(|| "Default".to_owned());
    let preferences = read_preferences(&user_data_dir, &profile);
    let current_dir = super::extension_dir(false).ok();

    AddonStatus {
        installed: preferences.path.is_some(),
        developer_mode: preferences.developer_mode.unwrap_or(false),
        stale_path: preferences
            .path
            .as_deref()
            .zip(current_dir.as_deref())
            .is_some_and(|(installed, current)| !same_path(installed, current)),
        profile,
    }
}

/// Run the shared PowerShell automation. This is blocking; callers run it off
/// the UI thread. It returns a plain explanation even when setup fails.
pub fn auto_install_chrome(chrome: &Browser, extension_dir: &Path) -> Result<AutoInstallOutcome> {
    let run = run_script(chrome, Some(extension_dir), false)?;

    let Some(status) = run.status else {
        let success = run.exit.is_some_and(|status| status.success());
        return Ok(AutoInstallOutcome {
            success,
            message: if success {
                "The Chrome add-on is ready.".to_owned()
            } else if run.timed_out {
                "Chrome took too long to respond.".to_owned()
            } else {
                "Chrome didn't finish adding the add-on.".to_owned()
            },
            detail: match run.exit {
                Some(status) => format!("automatic setup exited with {status}"),
                None => "automatic setup timed out".to_owned(),
            },
            developer_mode: success,
        });
    };

    Ok(AutoInstallOutcome {
        success: status.state == "installed" || status.state == "already",
        message: status.message,
        detail: status.detail,
        developer_mode: status.developer_mode,
    })
}

/// Open Chrome with the same last-used profile the automatic path uses, then
/// leave the extensions page open for the manual steps. Blocking; callers run
/// it off the UI thread.
pub fn open_chrome_extensions(chrome: &Browser) -> Result<()> {
    let run = run_script(chrome, None, true)?;
    if let Some(status) = run.status {
        if status.state == "opened" || run.exit.is_some_and(|status| status.success()) {
            return Ok(());
        }
        bail!("{}", status.message);
    }
    if run.exit.is_some_and(|status| status.success()) {
        return Ok(());
    }
    if run.timed_out {
        bail!("Chrome took too long to respond");
    }
    bail!("Chrome couldn't be opened");
}

struct ScriptRun {
    exit: Option<std::process::ExitStatus>,
    timed_out: bool,
    status: Option<ScriptStatus>,
}

fn run_script(
    chrome: &Browser,
    extension_dir: Option<&Path>,
    open_only: bool,
) -> Result<ScriptRun> {
    if !cfg!(windows) {
        bail!("opening Chrome this way is only available on Windows");
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or_default();
    let base = std::env::temp_dir().join(format!(
        "night-install-extension-{}-{stamp}",
        std::process::id()
    ));
    let script_path = base.with_extension("ps1");
    let status_path = base.with_extension("json");

    std::fs::write(&script_path, INSTALL_SCRIPT)
        .with_context(|| format!("writing {}", script_path.display()))?;

    let mut command = Command::new("powershell.exe");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(HIDDEN_CONSOLE);
    }
    command
        .arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-ExecutionPolicy")
        .arg("Bypass")
        .arg("-File")
        .arg(&script_path);
    if let Some(extension_dir) = extension_dir {
        command.arg("-ExtensionDir").arg(extension_dir);
    }
    if open_only {
        command.arg("-OpenExtensionsOnly");
    }
    command
        .arg("-ChromePath")
        .arg(&chrome.path)
        .arg("-StatusFile")
        .arg(&status_path)
        .arg("-TimeoutSeconds")
        .arg("60")
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let mut child = command.spawn().context("starting Chrome automation")?;

    let deadline = Instant::now() + Duration::from_secs(75);
    let mut timed_out = false;
    let exit = loop {
        match child.try_wait().context("waiting for Chrome automation")? {
            Some(status) => break Some(status),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                timed_out = true;
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };

    let status = std::fs::read_to_string(&status_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<ScriptStatus>(&raw).ok());

    let _ = std::fs::remove_file(&script_path);
    let _ = std::fs::remove_file(&status_path);

    Ok(ScriptRun {
        exit,
        timed_out,
        status,
    })
}

#[derive(Debug, serde::Deserialize)]
struct ScriptStatus {
    state: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    developer_mode: bool,
}

#[derive(Debug, Default)]
struct ChromePreferences {
    path: Option<PathBuf>,
    developer_mode: Option<bool>,
}

fn user_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(dir) = policy_user_data_dir() {
        return Some(dir);
    }

    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(local)
            .join("Google")
            .join("Chrome")
            .join("User Data"),
    )
}

#[cfg(windows)]
fn policy_user_data_dir() -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };

    let subkey: Vec<u16> = "Software\\Policies\\Google\\Chrome\0"
        .encode_utf16()
        .collect();
    let value_name: Vec<u16> = "UserDataDir\0".encode_utf16().collect();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buffer = [0u16; 1024];
        let mut size = (buffer.len() * std::mem::size_of::<u16>()) as u32;
        // SAFETY: both strings are nul-terminated, and the buffer and its byte
        // length describe a valid writable region for the call.
        let status = unsafe {
            RegGetValueW(
                root,
                subkey.as_ptr(),
                value_name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr() as *mut core::ffi::c_void,
                &mut size,
            )
        };
        if status != 0 {
            continue;
        }
        let length = (size as usize / std::mem::size_of::<u16>()).saturating_sub(1);
        let value = String::from_utf16_lossy(&buffer[..length]);
        if let Some(path) = expand_policy_path(&value) {
            return Some(path);
        }
    }
    None
}

/// Chrome policies allow a few placeholder spellings that normal environment
/// expansion does not understand.
#[cfg(windows)]
fn expand_policy_path(value: &str) -> Option<PathBuf> {
    let value = value
        .replace("${local_app_data}", &std::env::var("LOCALAPPDATA").ok()?)
        .replace("${roaming_app_data}", &std::env::var("APPDATA").ok()?)
        .replace("${user_name}", &std::env::var("USERNAME").ok()?);
    let expanded = expand_environment(&value)?;
    Some(PathBuf::from(expanded))
}

#[cfg(windows)]
fn expand_environment(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('%')?;
        let name = &after[..end];
        out.push_str(&std::env::var(name).ok()?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

fn profile_from_local_state(user_data_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(user_data_dir.join("Local State")).ok()?;
    profile_from_local_state_json(&raw)
}

fn profile_from_local_state_json(raw: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    value
        .get("profile")?
        .get("last_used")?
        .as_str()
        .map(str::to_owned)
}

fn read_preferences(user_data_dir: &Path, profile: &str) -> ChromePreferences {
    let mut result = ChromePreferences::default();
    for name in ["Secure Preferences", "Preferences"] {
        let path = user_data_dir.join(profile).join(name);
        let Ok(raw) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        merge_preferences(&mut result, &value);
    }
    result
}

fn merge_preferences(result: &mut ChromePreferences, value: &serde_json::Value) {
    if result.path.is_none() {
        if let Some(path) = value
            .get("extensions")
            .and_then(|extensions| extensions.get("settings"))
            .and_then(|settings| settings.get(EXTENSION_ID))
            .and_then(|entry| entry.get("path"))
            .and_then(|path| path.as_str())
            .filter(|path| !path.is_empty())
        {
            result.path = Some(PathBuf::from(path));
        }
    }
    if result.developer_mode.is_none() {
        if let Some(enabled) = value
            .get("extensions")
            .and_then(|extensions| extensions.get("ui"))
            .and_then(|ui| ui.get("developer_mode"))
            .and_then(|enabled| enabled.as_bool())
        {
            result.developer_mode = Some(enabled);
        }
    }
}

/// Windows paths are case-insensitive and Chrome sometimes stores forward
/// slashes. Compare them the way the file system does.
fn same_path(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        path.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    normalize(left) == normalize(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_comes_from_the_last_used_value() {
        let raw = r#"{"profile":{"last_used":"Profile 2"}}"#;
        assert_eq!(
            profile_from_local_state_json(raw).as_deref(),
            Some("Profile 2")
        );
        assert_eq!(profile_from_local_state_json("not json"), None);
    }

    #[test]
    fn extension_path_and_developer_mode_are_read() {
        let value: serde_json::Value = serde_json::from_str(&format!(
            r#"{{
                "extensions": {{
                    "settings": {{ "{EXTENSION_ID}": {{ "path": "C:/Program Files/Night/browser" }} }},
                    "ui": {{ "developer_mode": true }}
                }}
            }}"#
        ))
        .expect("valid json");
        let mut status = ChromePreferences::default();
        merge_preferences(&mut status, &value);
        assert_eq!(
            status.path.as_deref(),
            Some(Path::new("C:/Program Files/Night/browser"))
        );
        assert_eq!(status.developer_mode, Some(true));
    }

    #[test]
    fn missing_extension_is_not_reported_as_installed() {
        let value: serde_json::Value =
            serde_json::from_str(r#"{"extensions":{"settings":{},"ui":{"developer_mode":false}}}"#)
                .expect("valid json");
        let mut status = ChromePreferences::default();
        merge_preferences(&mut status, &value);
        assert!(status.path.is_none());
        assert_eq!(status.developer_mode, Some(false));
    }

    #[test]
    fn path_comparison_ignores_slashes_and_case() {
        assert!(same_path(
            Path::new(r"C:\Program Files\Night Downloader\browser"),
            Path::new("c:/program files/night downloader/browser/")
        ));
        assert!(!same_path(
            Path::new(r"C:\Program Files\Night Downloader\browser"),
            Path::new(r"C:\Users\You\browser")
        ));
    }
}
