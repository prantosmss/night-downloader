//! Read the two Windows preferences the UI follows: app colour scheme and
//! whether animations are allowed. Other platforms use calm defaults.

#[cfg(windows)]
pub fn uses_dark_mode() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: both strings are nul-terminated, and `value`/`size` describe a
    // valid writable u32 buffer for the duration of the call.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut value as *mut u32 as *mut core::ffi::c_void,
            &mut size,
        )
    };
    if status == 0 {
        value == 0
    } else {
        true
    }
}

#[cfg(not(windows))]
pub fn uses_dark_mode() -> bool {
    true
}

#[cfg(windows)]
pub fn animations_enabled() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
    };

    let mut enabled: i32 = 1;
    // SAFETY: the action expects a pointer to a BOOL, which `enabled` is.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            &mut enabled as *mut i32 as *mut core::ffi::c_void,
            0,
        )
    };
    if ok != 0 {
        enabled != 0
    } else {
        true
    }
}

#[cfg(not(windows))]
pub fn animations_enabled() -> bool {
    true
}

/// The largest top-level window owned by this process. Helper windows such as
/// tooltips and IME frames are too small to match. A visible window wins; the
/// hidden fallback covers startup, when Slint has created the window but the
/// event loop has not mapped it yet, so centring and the title-bar theme can
/// still be applied on time.
#[cfg(windows)]
fn main_window() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, TRUE};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
    };

    struct Search {
        pid: u32,
        visible: HWND,
        visible_area: i64,
        hidden: HWND,
        hidden_area: i64,
    }

    unsafe extern "system" fn find(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points at the `Search` that lives for the whole
        // EnumWindows call.
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut pid = 0u32;
        // SAFETY: the handle comes from the enumeration and the pid pointer
        // is valid.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != search.pid {
            return TRUE;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `rect` is a valid writable RECT.
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return TRUE;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width < 400 || height < 300 {
            return TRUE;
        }
        let area = (width as i64) * (height as i64);
        // SAFETY: `hwnd` is a window handle supplied by the system.
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            if area > search.visible_area {
                search.visible = hwnd;
                search.visible_area = area;
            }
        } else if area > search.hidden_area {
            search.hidden = hwnd;
            search.hidden_area = area;
        }
        TRUE
    }

    let mut search = Search {
        // SAFETY: no arguments and no side effects.
        pid: unsafe { GetCurrentProcessId() },
        visible: std::ptr::null_mut(),
        visible_area: 0,
        hidden: std::ptr::null_mut(),
        hidden_area: 0,
    };
    // SAFETY: the callback only touches the `Search` behind `lparam`, which
    // outlives this call.
    unsafe {
        EnumWindows(Some(find), &mut search as *mut Search as LPARAM);
    }
    if search.visible.is_null() {
        search.hidden
    } else {
        search.visible
    }
}

/// The small popup is the smallest top-level window this process owns. The
/// main window is much larger, so the two never get mixed up even when both
/// are visible at once.
#[cfg(windows)]
fn popup_window() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, TRUE};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
    };

    struct Search {
        pid: u32,
        smallest: HWND,
        smallest_area: i64,
    }

    unsafe extern "system" fn find(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points at the `Search` that lives for the whole
        // EnumWindows call.
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut pid = 0u32;
        // SAFETY: the handle comes from the enumeration and the pid pointer
        // is valid.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != search.pid {
            return TRUE;
        }
        // SAFETY: `hwnd` is a window handle supplied by the system.
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return TRUE;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `rect` is a valid writable RECT.
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return TRUE;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        // Ignore helper windows and the main window.
        if width < 360 || height < 400 || width > 700 {
            return TRUE;
        }
        let area = (width as i64) * (height as i64);
        if area < search.smallest_area || search.smallest.is_null() {
            search.smallest = hwnd;
            search.smallest_area = area;
        }
        TRUE
    }

    let mut search = Search {
        // SAFETY: no arguments and no side effects.
        pid: unsafe { GetCurrentProcessId() },
        smallest: std::ptr::null_mut(),
        smallest_area: 0,
    };
    // SAFETY: the callback only touches the `Search` behind `lparam`, which
    // outlives this call.
    unsafe {
        EnumWindows(Some(find), &mut search as *mut Search as LPARAM);
    }
    search.smallest
}

/// Place the popup near the notification area, clear of the taskbar. Uses the
/// real outer size so the whole window stays on screen.
#[cfg(windows)]
pub fn place_popup_window() {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SetWindowPos, SystemParametersInfoW, SPI_GETWORKAREA, SWP_NOACTIVATE,
        SWP_NOSIZE, SWP_NOZORDER,
    };

    let hwnd = popup_window();
    if hwnd.is_null() {
        return;
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `hwnd` belongs to this process and `rect` is writable.
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return;
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;

    let mut area = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: the action expects a pointer to a RECT, which `area` is.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut area as *mut RECT as *mut core::ffi::c_void,
            0,
        )
    };
    if ok == 0 {
        return;
    }

    let margin = 24;
    let x = (area.right - width - margin).max(area.left);
    let y = (area.bottom - height - margin).max(area.top);
    // SAFETY: the handle was found by enumeration for this process and the
    // size flags keep its current dimensions.
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn place_popup_window() {}

/// Bring an already visible popup to the front after a tray click. Windows can
/// keep an always-on-top window behind another one, so showing it again is not
/// enough.
#[cfg(windows)]
pub fn focus_popup_window() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let hwnd = popup_window();
    if hwnd.is_null() {
        return;
    }
    // SAFETY: `hwnd` was found by enumeration for this process.
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

#[cfg(not(windows))]
pub fn focus_popup_window() {}

/// Put the window in the middle of the usable desktop, above the taskbar.
/// Called once at start-up; after that the window remembers where the user
/// moved it. Uses the real outer size, so the title bar and borders are
/// included and no part of the window lands under the taskbar.
/// Place a window of `width` by `height` in the middle of a work area given
/// as `(left, top, right, bottom)`. A window larger than the area stays at the
/// area's top-left, so its title bar and close button remain reachable.
pub(crate) fn centered_origin(area: (i32, i32, i32, i32), width: i32, height: i32) -> (i32, i32) {
    let (left, top, right, bottom) = area;
    let x = left + ((right - left) - width).max(0) / 2;
    let y = top + ((bottom - top) - height).max(0) / 2;
    (x, y)
}

#[cfg(windows)]
pub fn center_window(_window: &slint::Window) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SetWindowPos, SystemParametersInfoW, SPI_GETWORKAREA, SWP_NOACTIVATE,
        SWP_NOSIZE, SWP_NOZORDER,
    };

    let hwnd = main_window();
    if hwnd.is_null() {
        return;
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `hwnd` belongs to this process and `rect` is writable.
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return;
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;

    let mut area = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: the action expects a pointer to a RECT, which `area` is.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut area as *mut RECT as *mut core::ffi::c_void,
            0,
        )
    };
    if ok == 0 {
        return;
    }

    let (x, y) = centered_origin(
        (area.left, area.top, area.right, area.bottom),
        width,
        height,
    );
    // SAFETY: the handle was found by enumeration for this process and the
    // size flags keep its current dimensions.
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn center_window(_window: &slint::Window) {}

/// Center one of the small per-download windows. `center_window` finds the
/// main window by size, which would move the wrong window here, so this
/// matches the window that Slint just created: same client size, and the
/// closest outer position to the one Slint reports. Called a moment after
/// `show()` because the native window does not exist until the event loop has
/// run once.
#[cfg(windows)]
pub fn center_popup_window(window: &slint::Window) {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, TRUE};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClientRect, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
        SetWindowPos, SystemParametersInfoW, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOSIZE,
        SWP_NOZORDER,
    };

    let client = window.size();
    if client.width == 0 || client.height == 0 {
        return;
    }
    let expected = window.position();

    struct Search {
        pid: u32,
        client_width: i32,
        client_height: i32,
        expected_x: i32,
        expected_y: i32,
        best: HWND,
        best_distance: i64,
    }

    unsafe extern "system" fn find(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points at the `Search` that lives for the whole
        // EnumWindows call.
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut pid = 0u32;
        // SAFETY: the handle comes from the enumeration and the pid pointer
        // is valid.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        // SAFETY: `hwnd` is a window handle supplied by the system.
        if pid != search.pid || unsafe { IsWindowVisible(hwnd) } == 0 {
            return TRUE;
        }
        let mut client = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `client` is a valid writable RECT.
        if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
            return TRUE;
        }
        let width = client.right - client.left;
        let height = client.bottom - client.top;
        if (width - search.client_width).abs() > 2 || (height - search.client_height).abs() > 2 {
            return TRUE;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `rect` is a valid writable RECT.
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return TRUE;
        }
        let dx = (rect.left - search.expected_x) as i64;
        let dy = (rect.top - search.expected_y) as i64;
        let distance = dx * dx + dy * dy;
        if search.best.is_null() || distance < search.best_distance {
            search.best = hwnd;
            search.best_distance = distance;
        }
        TRUE
    }

    let mut search = Search {
        // SAFETY: no arguments and no side effects.
        pid: unsafe { GetCurrentProcessId() },
        client_width: client.width as i32,
        client_height: client.height as i32,
        expected_x: expected.x,
        expected_y: expected.y,
        best: std::ptr::null_mut(),
        best_distance: 0,
    };
    // SAFETY: the callback only touches the `Search` behind `lparam`, which
    // outlives this call.
    unsafe {
        EnumWindows(Some(find), &mut search as *mut Search as LPARAM);
    }
    if search.best.is_null() {
        return;
    }

    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: the handle was found for this process and `rect` is writable.
    if unsafe { GetWindowRect(search.best, &mut rect) } == 0 {
        return;
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;

    let mut area = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: the action expects a pointer to a RECT, which `area` is.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut area as *mut RECT as *mut core::ffi::c_void,
            0,
        )
    };
    if ok == 0 {
        return;
    }

    let (x, y) = centered_origin(
        (area.left, area.top, area.right, area.bottom),
        width,
        height,
    );
    // SAFETY: the handle belongs to this process and the size flags keep its
    // current dimensions.
    unsafe {
        SetWindowPos(
            search.best,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn center_popup_window(_window: &slint::Window) {}

/// Ask Windows to draw the title bar in the same theme as the app. Without
/// this the frame stays dark when the user picks the light theme.
#[cfg(windows)]
pub fn set_window_theme(dark: bool) {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};

    let hwnd = main_window();
    if hwnd.is_null() {
        return;
    }
    let value: BOOL = if dark { 1 } else { 0 };
    // SAFETY: `value` is a valid BOOL and the handle belongs to this process.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &value as *const BOOL as *const core::ffi::c_void,
            std::mem::size_of::<BOOL>() as u32,
        );
    }
}

#[cfg(not(windows))]
pub fn set_window_theme(_dark: bool) {}

#[cfg(test)]
mod tests {
    use super::centered_origin;

    #[test]
    fn a_window_is_centred_in_the_work_area() {
        assert_eq!(centered_origin((0, 0, 1920, 1040), 576, 739), (672, 150));
        assert_eq!(centered_origin((100, 50, 1300, 850), 400, 200), (500, 350));
    }

    #[test]
    fn a_window_larger_than_the_work_area_stays_at_the_top_left() {
        assert_eq!(centered_origin((0, 0, 800, 600), 1000, 900), (0, 0));
    }
}
