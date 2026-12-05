//! Only one copy of the app may run per user session, otherwise two download
//! components would share one session file.

use std::path::PathBuf;
use std::time::Duration;

/// Name of the single-instance lock. Debug builds accept an override so an
/// isolated test copy can run beside the installed app. Release builds always
/// use the fixed name.
#[cfg(all(windows, debug_assertions))]
fn instance_name() -> Vec<u16> {
    let name = std::env::var("NIGHT_INSTANCE")
        .unwrap_or_else(|_| "Local\\Night Downloader instance".to_owned());
    format!("{name}\0").encode_utf16().collect()
}

#[cfg(all(windows, not(debug_assertions)))]
fn instance_name() -> Vec<u16> {
    "Local\\Night Downloader instance\0"
        .encode_utf16()
        .collect()
}

#[cfg(windows)]
pub fn already_running() -> bool {
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    static GUARD: OnceLock<usize> = OnceLock::new();
    let name = instance_name();
    // SAFETY: the name is nul-terminated and the attributes pointer is null,
    // which asks for the default security attributes.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return false;
    }
    // SAFETY: reading the thread's last-error value is always safe.
    let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if exists {
        // SAFETY: this handle was just created by us and is not used again.
        unsafe { CloseHandle(handle) };
        true
    } else {
        // Keep the handle open for the life of the process. The operating
        // system releases it when the app exits.
        let _ = GUARD.set(handle as usize);
        false
    }
}

#[cfg(not(windows))]
pub fn already_running() -> bool {
    false
}

/// Ask the copy that is already running to show its window. Best effort: a
/// second copy still exits even when the first one is too busy to answer.
#[cfg(windows)]
pub fn activate_existing() -> bool {
    use std::io::{BufRead, BufReader, Write};

    let token = match std::fs::read_to_string(host_token_path()) {
        Ok(token) => token.trim().to_owned(),
        Err(_) => return false,
    };
    if token.is_empty() {
        return false;
    }
    let pipe = format!(r"\\.\pipe\{}", crate::platform::host_pipe_name());
    let body = format!(r#"{{"token":"{token}","type":"activate"}}"#);
    for _ in 0..30 {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&pipe)
        {
            if file.write_all(body.as_bytes()).is_ok() && file.write_all(b"\n").is_ok() {
                let mut reply = String::new();
                let _ = BufReader::new(file).read_line(&mut reply);
                return reply.contains("\"ok\":true");
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[cfg(not(windows))]
pub fn activate_existing() -> bool {
    false
}

fn host_token_path() -> PathBuf {
    crate::platform::host_token_path()
}
