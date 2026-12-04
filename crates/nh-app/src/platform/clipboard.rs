//! Copying short text to the system clipboard. Used by the Advanced settings
//! rows, where the technical option name is the one thing worth copying.

use anyhow::Result;

#[cfg(windows)]
pub fn copy_text(text: &str) -> Result<()> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();

    // SAFETY: every path closes the clipboard it opened, and the global memory
    // block is handed to the system exactly once on success. On failure the
    // block is freed before returning.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            anyhow::bail!("the clipboard is in use");
        }
        if EmptyClipboard() == 0 {
            CloseClipboard();
            anyhow::bail!("the clipboard could not be cleared");
        }
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if handle.is_null() {
            CloseClipboard();
            anyhow::bail!("clipboard memory could not be reserved");
        }
        let pointer = GlobalLock(handle) as *mut u16;
        if pointer.is_null() {
            GlobalFree(handle);
            CloseClipboard();
            anyhow::bail!("clipboard memory could not be locked");
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), pointer, wide.len());
        GlobalUnlock(handle);
        if SetClipboardData(CF_UNICODETEXT as u32, handle).is_null() {
            GlobalFree(handle);
            CloseClipboard();
            anyhow::bail!("the clipboard rejected the text");
        }
        CloseClipboard();
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn copy_text(_text: &str) -> Result<()> {
    anyhow::bail!("copying is not available on this platform yet")
}
