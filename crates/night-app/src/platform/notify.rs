//! A notification-area message for warnings the user must not miss while the
//! window is hidden. Uses a small message-only window and a standard balloon.
//! Nothing here is visible when the window is open; the app uses its own
//! banner then.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

static WINDOW: OnceLock<usize> = OnceLock::new();
/// Identifies the newest balloon, so an older cleanup never removes a newer
/// warning.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Show a warning balloon. Returns false when Windows refused it; the app
/// still shows its banner, so this is only a best-effort extra. The extra
/// notification-area icon removes itself after a few seconds.
#[cfg(windows)]
pub fn tray_notice(title: &str, message: &str) -> bool {
    use std::mem::size_of;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
        NIM_MODIFY, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_WARNING};

    let Some(handle) = window() else { return false };
    // SAFETY: the structure is plain data and every string is copied into a
    // fixed buffer with a terminating zero.
    unsafe {
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = handle as *mut core::ffi::c_void;
        data.uID = 1;
        data.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
        data.hIcon = LoadIconW(std::ptr::null_mut(), IDI_WARNING);
        fill(&mut data.szTip, "Night Downloader");
        fill(&mut data.szInfoTitle, title);
        fill(&mut data.szInfo, message);
        data.dwInfoFlags = NIIF_WARNING;
        let shown =
            Shell_NotifyIconW(NIM_MODIFY, &data) != 0 || Shell_NotifyIconW(NIM_ADD, &data) != 0;
        if !shown {
            return false;
        }
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(12));
        if GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        let Some(window) = window() else { return };
        // SAFETY: only the identity fields are used by NIM_DELETE.
        unsafe {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = window as *mut core::ffi::c_void;
            data.uID = 1;
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
    });
    true
}

#[cfg(not(windows))]
pub fn tray_notice(_title: &str, _message: &str) -> bool {
    false
}

#[cfg(windows)]
fn window() -> Option<isize> {
    if let Some(window) = WINDOW.get() {
        return Some(*window as isize);
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE};

    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let title: Vec<u16> = "Night Downloader notifications\0".encode_utf16().collect();
    // SAFETY: a message-only window with a system class; all pointers are
    // valid for the duration of the call.
    let handle = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if handle.is_null() {
        return None;
    }
    let stored = WINDOW.get_or_init(|| handle as usize);
    Some(*stored as isize)
}

#[cfg(windows)]
fn fill(destination: &mut [u16], text: &str) {
    if destination.is_empty() {
        return;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let length = wide.len().min(destination.len() - 1);
    destination[..length].copy_from_slice(&wide[..length]);
    destination[length] = 0;
}
