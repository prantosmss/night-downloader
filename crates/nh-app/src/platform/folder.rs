//! The Windows folder picker. Returns `None` when the user closes it or when
//! the platform has no native picker yet.

use std::path::PathBuf;

#[cfg(windows)]
pub fn pick_folder() -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows_sys::Win32::UI::Shell::{
        SHBrowseForFolderW, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS,
        BROWSEINFOW,
    };

    let title: Vec<u16> = "Choose a folder\0".encode_utf16().collect();
    // SAFETY: the COM call is paired with CoUninitialize on every path; the
    // browse structure is zeroed and its pointers stay valid for the call.
    unsafe {
        let initialized = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let mut browse: BROWSEINFOW = std::mem::zeroed();
        browse.hwndOwner = GetActiveWindow();
        browse.lpszTitle = title.as_ptr();
        browse.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let id = SHBrowseForFolderW(&browse);
        if id.is_null() {
            if initialized {
                CoUninitialize();
            }
            return None;
        }
        let mut buffer = [0u16; 32_768];
        let ok = SHGetPathFromIDListW(id, buffer.as_mut_ptr());
        CoTaskMemFree(id as *const core::ffi::c_void);
        if initialized {
            CoUninitialize();
        }
        if ok == 0 {
            return None;
        }
        let length = buffer.iter().position(|unit| *unit == 0).unwrap_or(0);
        if length == 0 {
            return None;
        }
        let text = String::from_utf16_lossy(&buffer[..length]);
        Some(PathBuf::from(text))
    }
}

#[cfg(not(windows))]
pub fn pick_folder() -> Option<PathBuf> {
    None
}
