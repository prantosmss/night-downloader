//! Shared placement for the main window and every popup.
//!
//! The old code showed a window at the position the OS chose and moved it a
//! moment later, which produced a visible jump. Here the target area is
//! resolved first, the position is written before `show()` where the backend
//! supports it, and the native window is corrected once in the same
//! event-loop turn. No timer runs between the first frame and the final
//! position.
//!
//! Placement is in physical pixels. A logical size from a Slint file is
//! converted with the scale factor of the monitor the window will land on, so
//! mixed-DPI desktops stay correct.

use anyhow::Result;
use slint::ComponentHandle;
#[cfg(windows)]
use slint::{PhysicalPosition, PhysicalSize};
use std::rc::Rc;

/// Resolves the main window's native handle on demand.
type MainHandleResolver = Rc<dyn Fn() -> Option<isize>>;

/// Logical sizes of the windows. They must match the size each `.slint` file
/// settles at: Slint derives the native window's creation size from the content
/// layout, so a smaller content preference overrides an explicit size on the
/// first show. (A too-small `min-width` is the usual cause.)
pub(crate) const MAIN_WINDOW_SIZE: WindowSize = WindowSize::new(1120, 656);
pub(crate) const QUICK_WINDOW_SIZE: WindowSize = WindowSize::new(460, 600);
pub(crate) const ADD_WINDOW_SIZE: WindowSize = WindowSize::new(560, 700);
pub(crate) const PROGRESS_WINDOW_SIZE: WindowSize = WindowSize::new(520, 620);
pub(crate) const DONE_WINDOW_SIZE: WindowSize = WindowSize::new(460, 440);
pub(crate) const UPDATE_WINDOW_SIZE: WindowSize = WindowSize::new(520, 560);

/// Where a popup should be anchored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PopupTarget {
    /// Centre on the main window when it is visible and not minimized.
    /// Otherwise the monitor under the mouse cursor wins.
    MainWindow,
    /// Centre on the work area of the monitor under the mouse cursor. Used by
    /// popups that come from the tray or the browser extension.
    CursorMonitor,
}

/// Whether Slint draws a title bar for this window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowFrame {
    /// A normal window with a title bar and resize border. Sizes in the
    /// `.slint` files are client sizes, so the outer size adds the frame.
    Decorated,
    /// A borderless window whose client size is its outer size.
    Frameless,
}

/// A logical or physical window size, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowSize {
    pub width: i32,
    pub height: i32,
}

impl WindowSize {
    pub(crate) const fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }
}

/// A point in physical screen coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub(crate) const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// A rectangle in physical screen coordinates. The right and bottom edges are
/// exclusive, matching the Win32 monitor and window rectangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub(crate) const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub(crate) fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub(crate) fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub(crate) fn center(self) -> Point {
        Point::new(self.left + self.width() / 2, self.top + self.height() / 2)
    }
}

/// Keep one axis inside `[start, end]`. A window larger than the area sits at
/// the area's left or top edge so its title bar stays reachable.
fn clamp_axis(value: i32, length: i32, start: i32, end: i32) -> i32 {
    if length >= end - start {
        start
    } else {
        value.clamp(start, end - length)
    }
}

/// Move a window only as far as needed so all of it fits inside `work`.
pub(crate) fn clamp_to_work(work: Rect, position: Point, window: WindowSize) -> Point {
    Point::new(
        clamp_axis(position.x, window.width, work.left, work.right),
        clamp_axis(position.y, window.height, work.top, work.bottom),
    )
}

fn centered_at(anchor: Point, work: Rect, window: WindowSize) -> Point {
    clamp_to_work(
        work,
        Point::new(anchor.x - window.width / 2, anchor.y - window.height / 2),
        window,
    )
}

/// Centre a window in a monitor's work area, excluding the taskbar.
pub(crate) fn centered_on_work_area(work: Rect, window: WindowSize) -> Point {
    centered_at(work.center(), work, window)
}

/// Shrink a window to the work area and centre it. The main window uses this
/// on first launch, where its preferred size can exceed a small screen.
pub(crate) fn centered_and_fitted(work: Rect, window: WindowSize) -> (Point, WindowSize) {
    let window = WindowSize::new(
        window.width.min(work.width()).max(0),
        window.height.min(work.height()).max(0),
    );
    (centered_on_work_area(work, window), window)
}

/// Centre a popup on the main window, then keep the whole popup inside the
/// main window's monitor work area.
pub(crate) fn centered_on_main(main: Rect, work: Rect, window: WindowSize) -> Point {
    centered_at(main.center(), work, window)
}

/// Convert a logical size using the scale factor of the target monitor.
pub(crate) fn to_physical(size: WindowSize, scale: f32) -> WindowSize {
    WindowSize::new(
        ((size.width as f32) * scale).round() as i32,
        ((size.height as f32) * scale).round() as i32,
    )
}

/// Add the non-client frame to a client size for the target monitor. Slint's
/// window may not exist yet, so the predicted frame is used for the first
/// placement instead of waiting for the native window to appear.
fn with_frame(client: WindowSize, scale: f32, frame: WindowFrame) -> WindowSize {
    match frame {
        WindowFrame::Frameless => client,
        WindowFrame::Decorated => {
            #[cfg(windows)]
            {
                platform::decorated_size(client, scale)
            }
            #[cfg(not(windows))]
            {
                let _ = scale;
                client
            }
        }
    }
}

/// Turn an outer size back into the client size Slint expects.
pub(crate) fn client_for_outer(
    outer: WindowSize,
    original_client: WindowSize,
    original_outer: WindowSize,
) -> WindowSize {
    WindowSize::new(
        (outer.width - (original_outer.width - original_client.width)).max(0),
        (outer.height - (original_outer.height - original_client.height)).max(0),
    )
}

/// Shrink a restored window to the current work area when the monitor it was
/// saved on is gone or smaller, then keep it fully on screen.
pub(crate) fn fit_to_work(work: Rect, position: Point, size: WindowSize) -> (Point, WindowSize) {
    let size = WindowSize::new(
        size.width.min(work.width()).max(0),
        size.height.min(work.height()).max(0),
    );
    (clamp_to_work(work, position, size), size)
}

/// Whether a popup should anchor on the main window. A hidden or minimized
/// main window falls back to the monitor under the cursor.
pub(crate) fn use_main_window(
    target: PopupTarget,
    main_visible: bool,
    main_minimized: bool,
) -> bool {
    target == PopupTarget::MainWindow && main_visible && !main_minimized
}

/// Which placement the main window received before it was shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainPlacement {
    Restored,
    Centered,
}

/// The size and placement the main window should have. Slint re-runs its
/// layout during `show()` and can replace an explicit size with the layout's
/// preferred size, so the intended client size is carried past `show()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MainGeometry {
    pub(crate) placement: MainPlacement,
    pub(crate) client: WindowSize,
}

/// Show a popup. The position and size are set before `show()` so the native
/// window is created at its final geometry. Slint can replace that size with
/// the content layout's preferred size while it shows the window, so the size
/// is applied again in the same event-loop turn. No timer runs between the
/// first frame and the final placement.
///
/// `logical_size` must match the size the window's layout settles at. On the
/// first show Slint creates the native window from the layout, and a smaller
/// content preference wins over the explicit size set here.
pub(crate) fn show_popup<T: ComponentHandle + 'static>(
    window: &T,
    target: PopupTarget,
    logical_size: WindowSize,
    frame: WindowFrame,
) -> Result<()> {
    let native = window.window();
    #[cfg(windows)]
    let client = platform::target_info(target).map(|info| {
        let physical = to_physical(logical_size, info.scale);
        let size = with_frame(physical, info.scale, frame);
        let position = platform::anchor(&info, size);
        native.set_size(PhysicalSize::new(
            physical.width as u32,
            physical.height as u32,
        ));
        native.set_position(PhysicalPosition::new(position.x, position.y));
        physical
    });
    window.show()?;
    #[cfg(windows)]
    {
        if let Some(client) = client {
            native.set_size(PhysicalSize::new(client.width as u32, client.height as u32));
        }
        platform::place(native, target);
    }
    Ok(())
}

/// Restore the main window's last position and size, or centre it on the
/// primary monitor the first time. Always called before `show()`.
pub(crate) fn prepare_main_window(window: &slint::Window) -> MainGeometry {
    #[cfg(windows)]
    {
        platform::prepare_main(window)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        MainGeometry {
            placement: MainPlacement::Centered,
            client: MAIN_WINDOW_SIZE,
        }
    }
}

/// Re-apply the intended client size after `show()` and place the main window
/// once the native handle exists. Both happen in the same event-loop turn, so
/// the first painted frame is already at the final geometry.
pub(crate) fn finish_main_window(window: &slint::Window, geometry: MainGeometry) {
    #[cfg(windows)]
    {
        window.set_size(PhysicalSize::new(
            geometry.client.width as u32,
            geometry.client.height as u32,
        ));
        platform::finish_main(window, geometry);
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        let _ = geometry;
    }
}

/// Remember how to resolve the main window's native handle. Slint may not
/// create the native window until the event loop runs, so the handle is
/// looked up on first use instead of being captured at startup.
pub(crate) fn set_main_window_resolver(resolver: MainHandleResolver) {
    #[cfg(windows)]
    platform::set_main_resolver(resolver);
    #[cfg(not(windows))]
    let _ = resolver;
}

/// The native handle for a Slint window, for the main-window resolver.
pub(crate) fn native_handle(window: &slint::Window) -> Option<isize> {
    #[cfg(windows)]
    {
        platform::window_handle(window).map(|hwnd| hwnd as isize)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

/// Remember the main window handle so popups can centre on it later.
pub(crate) fn remember_quick_window(window: &slint::Window) {
    #[cfg(windows)]
    platform::remember_quick_window(window);
    #[cfg(not(windows))]
    let _ = window;
}

/// Bring the quick popup back after a tray click.
pub(crate) fn focus_popup_window() {
    #[cfg(windows)]
    platform::focus_popup();
}

/// Save the main window's outer position and logical client size. Called when
/// the window is hidden or the app quits, never while the user is dragging.
pub(crate) fn save_main_window(window: &slint::Window) {
    #[cfg(windows)]
    platform::save_main(window);
    #[cfg(not(windows))]
    let _ = window;
}

#[cfg(windows)]
mod platform {
    use std::cell::{Cell, RefCell};

    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetCursorPos, GetWindowRect, IsIconic, IsWindow, IsWindowVisible,
        SetForegroundWindow, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        SW_RESTORE,
    };

    use super::*;

    thread_local! {
        static MAIN_HANDLE: Cell<isize> = const { Cell::new(0) };
        static QUICK_HANDLE: Cell<isize> = const { Cell::new(0) };
        static MAIN_RESOLVER: RefCell<Option<MainHandleResolver>> = const { RefCell::new(None) };
    }

    pub(super) struct TargetInfo {
        work: Rect,
        main: Option<Rect>,
        pub(super) scale: f32,
    }

    struct SavedWindow {
        position: Point,
        logical_size: WindowSize,
    }

    fn rect(rect: RECT) -> Rect {
        Rect::new(rect.left, rect.top, rect.right, rect.bottom)
    }

    pub(super) fn window_handle(window: &slint::Window) -> Option<HWND> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let handle = window.window_handle();
        let handle = handle.window_handle().ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as HWND),
            _ => None,
        }
    }

    fn window_rect(hwnd: HWND) -> Option<Rect> {
        let mut outer = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `hwnd` is a window handle for this process and `outer` is a
        // valid writable rectangle.
        if unsafe { GetWindowRect(hwnd, &mut outer) } == 0 {
            None
        } else {
            Some(rect(outer))
        }
    }

    fn client_rect(hwnd: HWND) -> Option<Rect> {
        let mut client = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `hwnd` is a window handle for this process and `client` is a
        // valid writable rectangle.
        if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
            None
        } else {
            Some(rect(client))
        }
    }

    fn set_position(hwnd: HWND, position: Point) {
        // SAFETY: `hwnd` belongs to this process. The size flags keep its
        // current dimensions, and NOZORDER/NOACTIVATE leave focus alone.
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                position.x,
                position.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn set_bounds(hwnd: HWND, position: Point, size: WindowSize) {
        // SAFETY: `hwnd` belongs to this process. The position and size are
        // physical pixels, and NOZORDER/NOACTIVATE leave focus alone.
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                position.x,
                position.y,
                size.width,
                size.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn monitor_info(monitor: *mut core::ffi::c_void) -> Option<(Rect, Rect)> {
        if monitor.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dwFlags: 0,
        };
        // SAFETY: the monitor handle comes from Win32 and `info` is a valid
        // writable MONITORINFO with its size filled in.
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            None
        } else {
            Some((rect(info.rcMonitor), rect(info.rcWork)))
        }
    }

    fn monitor_scale(monitor: *mut core::ffi::c_void) -> f32 {
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        // SAFETY: the monitor handle comes from Win32 and both dpi pointers
        // are valid writable u32 values.
        let result =
            unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        if result == 0 && dpi_x > 0 {
            dpi_x as f32 / 96.0
        } else {
            1.0
        }
    }

    /// Add the title bar and resize border a decorated window will get. The
    /// native window may not exist yet, so its exact outer size cannot be
    /// measured; this predicted size is what makes the first frame land at the
    /// final position instead of jumping when the frame appears.
    pub(super) fn decorated_size(client: WindowSize, scale: f32) -> WindowSize {
        use windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
        use windows_sys::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW;

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: client.width,
            bottom: client.height,
        };
        let dpi = (96.0 * scale).round().clamp(96.0, 480.0) as u32;
        // SAFETY: `rect` is a valid writable rectangle. The style matches the
        // decorated, resizable window Slint creates.
        let ok = unsafe { AdjustWindowRectExForDpi(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0, dpi) };
        if ok == 0 {
            return client;
        }
        WindowSize::new(rect.right - rect.left, rect.bottom - rect.top)
    }

    fn cursor_target() -> Option<TargetInfo> {
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: `point` is a valid writable POINT. If the cursor cannot be
        // read, fall back to the primary monitor instead of failing.
        let monitor = unsafe {
            if GetCursorPos(&mut point) != 0 {
                MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            }
        };
        let (_, work) = monitor_info(monitor)?;
        Some(TargetInfo {
            work,
            main: None,
            scale: monitor_scale(monitor),
        })
    }

    fn main_target() -> Option<TargetInfo> {
        let hwnd = main_handle()?;
        // SAFETY: `hwnd` was checked by `main_handle`.
        let visible = unsafe { IsWindowVisible(hwnd) } != 0;
        // SAFETY: same handle as above.
        let minimized = unsafe { IsIconic(hwnd) } != 0;
        if !use_main_window(PopupTarget::MainWindow, visible, minimized) {
            return None;
        }
        let main = window_rect(hwnd)?;
        // SAFETY: `hwnd` belongs to this process.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let (_, work) = monitor_info(monitor)?;
        Some(TargetInfo {
            work,
            main: Some(main),
            scale: monitor_scale(monitor),
        })
    }

    pub(super) fn target_info(target: PopupTarget) -> Option<TargetInfo> {
        match target {
            PopupTarget::MainWindow => main_target().or_else(cursor_target),
            PopupTarget::CursorMonitor => cursor_target(),
        }
    }

    pub(super) fn anchor(info: &TargetInfo, size: WindowSize) -> Point {
        match info.main {
            Some(main) => centered_on_main(main, info.work, size),
            None => centered_on_work_area(info.work, size),
        }
    }

    pub(super) fn place(window: &slint::Window, target: PopupTarget) {
        let Some(hwnd) = window_handle(window) else {
            return;
        };
        let Some(info) = target_info(target) else {
            return;
        };
        let Some(outer) = window_rect(hwnd) else {
            return;
        };
        let size = WindowSize::new(outer.width(), outer.height());
        set_position(hwnd, anchor(&info, size));
    }

    pub(super) fn set_main_resolver(resolver: MainHandleResolver) {
        MAIN_RESOLVER.with(|slot| *slot.borrow_mut() = Some(resolver));
    }

    fn main_handle() -> Option<HWND> {
        let cached = MAIN_HANDLE.with(|slot| {
            let raw = slot.get();
            if raw == 0 {
                return None;
            }
            let hwnd = raw as HWND;
            // SAFETY: `hwnd` came from a live Slint window; `IsWindow`
            // tolerates a handle that has since been destroyed.
            if unsafe { IsWindow(hwnd) } == 0 {
                slot.set(0);
                None
            } else {
                Some(hwnd)
            }
        });
        if cached.is_some() {
            return cached;
        }
        // The native window may not have existed when the main window was
        // shown. Resolve its handle now, on first use.
        let raw =
            MAIN_RESOLVER.with(|slot| slot.borrow().as_ref().and_then(|resolve| resolve()))?;
        if raw == 0 {
            return None;
        }
        let hwnd = raw as HWND;
        // SAFETY: the handle came from the resolver for this process.
        if unsafe { IsWindow(hwnd) } == 0 {
            return None;
        }
        MAIN_HANDLE.with(|slot| slot.set(raw));
        Some(hwnd)
    }

    fn remember_main(window: &slint::Window) {
        if let Some(hwnd) = window_handle(window) {
            MAIN_HANDLE.with(|slot| slot.set(hwnd as isize));
        }
    }

    pub(super) fn remember_quick_window(window: &slint::Window) {
        if let Some(hwnd) = window_handle(window) {
            QUICK_HANDLE.with(|slot| slot.set(hwnd as isize));
        }
    }

    fn quick_handle() -> Option<HWND> {
        QUICK_HANDLE.with(|slot| {
            let raw = slot.get();
            if raw == 0 {
                return None;
            }
            let hwnd = raw as HWND;
            // SAFETY: the handle came from a live Slint window.
            if unsafe { IsWindow(hwnd) } == 0 {
                slot.set(0);
                None
            } else {
                Some(hwnd)
            }
        })
    }

    pub(super) fn focus_popup() {
        let Some(hwnd) = quick_handle() else {
            return;
        };
        // SAFETY: the handle came from a live Slint window.
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return;
        }
        // SAFETY: `hwnd` belongs to this process.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
    }

    fn load_state() -> Option<SavedWindow> {
        let path = crate::platform::data_dir().join("window-state.txt");
        let text = std::fs::read_to_string(path).ok()?;
        let mut parts = text.split_whitespace();
        let x = parts.next()?.parse::<i32>().ok()?;
        let y = parts.next()?.parse::<i32>().ok()?;
        let width = parts.next()?.parse::<i32>().ok()?;
        let height = parts.next()?.parse::<i32>().ok()?;
        if parts.next().is_some() || width <= 0 || height <= 0 {
            return None;
        }
        Some(SavedWindow {
            position: Point::new(x, y),
            logical_size: WindowSize::new(width, height),
        })
    }

    pub(super) fn prepare_main(window: &slint::Window) -> MainGeometry {
        remember_main(window);
        if let Some(saved) = load_state() {
            // SAFETY: `MonitorFromPoint` only reads the point value.
            let monitor = unsafe {
                MonitorFromPoint(
                    POINT {
                        x: saved.position.x,
                        y: saved.position.y,
                    },
                    MONITOR_DEFAULTTONEAREST,
                )
            };
            if let Some((_, work)) = monitor_info(monitor) {
                let scale = monitor_scale(monitor);
                let client = to_physical(saved.logical_size, scale);
                let outer = decorated_size(client, scale);
                let (position, fitted_outer) = fit_to_work(work, saved.position, outer);
                let fitted_client = client_for_outer(fitted_outer, client, outer);
                if fitted_client.width > 0 && fitted_client.height > 0 {
                    set_window_size(window, fitted_client);
                    window.set_position(PhysicalPosition::new(position.x, position.y));
                    return MainGeometry {
                        placement: MainPlacement::Restored,
                        client: fitted_client,
                    };
                }
            }
        }

        // SAFETY: `MonitorFromPoint` only reads the point value.
        let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        if let Some((_, work)) = monitor_info(monitor) {
            let scale = monitor_scale(monitor);
            let client = to_physical(MAIN_WINDOW_SIZE, scale);
            let outer = decorated_size(client, scale);
            let (position, fitted_outer) = centered_and_fitted(work, outer);
            let fitted_client = client_for_outer(fitted_outer, client, outer);
            if fitted_client.width > 0 && fitted_client.height > 0 {
                set_window_size(window, fitted_client);
                window.set_position(PhysicalPosition::new(position.x, position.y));
                return MainGeometry {
                    placement: MainPlacement::Centered,
                    client: fitted_client,
                };
            }
        }
        MainGeometry {
            placement: MainPlacement::Centered,
            client: to_physical(MAIN_WINDOW_SIZE, 1.0),
        }
    }

    fn set_window_size(window: &slint::Window, client: WindowSize) {
        window.set_size(PhysicalSize::new(client.width as u32, client.height as u32));
    }

    pub(super) fn finish_main(window: &slint::Window, geometry: MainGeometry) {
        remember_main(window);
        let Some(hwnd) = window_handle(window) else {
            return;
        };
        let Some(outer) = window_rect(hwnd) else {
            return;
        };
        // SAFETY: `hwnd` belongs to this process.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let Some((_, work)) = monitor_info(monitor) else {
            return;
        };
        // Use the intended client size plus the predicted frame. The native
        // window may still carry the layout's preferred size at this point.
        let size = decorated_size(geometry.client, monitor_scale(monitor));
        let (position, size) = match geometry.placement {
            MainPlacement::Centered => centered_and_fitted(work, size),
            MainPlacement::Restored => fit_to_work(work, Point::new(outer.left, outer.top), size),
        };
        if size.width > 0 && size.height > 0 {
            // This runs before the first frame is presented, so a window
            // restored onto a smaller monitor never appears cut off.
            set_bounds(hwnd, position, size);
        }
    }

    pub(super) fn save_main(window: &slint::Window) {
        let Some(hwnd) = window_handle(window).or_else(main_handle) else {
            return;
        };
        // SAFETY: the handle belongs to this process. A minimized window has a
        // meaningless position, so leave the last saved state alone.
        if unsafe { IsIconic(hwnd) } != 0 {
            return;
        }
        let Some(outer) = window_rect(hwnd) else {
            return;
        };
        let Some(client) = client_rect(hwnd) else {
            return;
        };
        // SAFETY: the handle belongs to this process.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let scale = monitor_scale(monitor);
        let logical = WindowSize::new(
            ((client.width() as f32) / scale).round() as i32,
            ((client.height() as f32) / scale).round() as i32,
        );
        if logical.width <= 0 || logical.height <= 0 {
            return;
        }
        let state = format!(
            "{} {} {} {}\n",
            outer.left, outer.top, logical.width, logical.height
        );
        let path = crate::platform::data_dir().join("window-state.txt");
        if let Err(error) = std::fs::write(&path, state) {
            tracing::debug!(%error, path = %path.display(), "the window state could not be saved");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_monitor_at_100_percent_centres_the_window() {
        let work = Rect::new(0, 0, 1920, 1040);
        let size = to_physical(ADD_WINDOW_SIZE, 1.0);
        assert_eq!(centered_on_work_area(work, size), Point::new(680, 170));
    }

    #[test]
    fn one_monitor_at_150_percent_uses_the_target_scale() {
        let work = Rect::new(0, 0, 2560, 1440);
        let size = to_physical(ADD_WINDOW_SIZE, 1.5);
        assert_eq!(size, WindowSize::new(840, 1050));
        assert_eq!(centered_on_work_area(work, size), Point::new(860, 195));
    }

    #[test]
    fn two_monitors_keep_the_popup_on_the_cursor_monitor() {
        let second = Rect::new(1920, 0, 4480, 1400);
        let size = to_physical(PROGRESS_WINDOW_SIZE, 1.5);
        assert_eq!(size, WindowSize::new(780, 930));
        assert_eq!(centered_on_work_area(second, size), Point::new(2810, 235));
    }

    #[test]
    fn a_taskbar_on_top_moves_the_centre_down() {
        let work = Rect::new(0, 48, 1920, 1040);
        let position = centered_on_work_area(work, ADD_WINDOW_SIZE);
        assert_eq!(position, Point::new(680, 194));
        assert!(position.y >= work.top);
    }

    #[test]
    fn a_taskbar_on_the_side_narrows_the_centre() {
        let work = Rect::new(0, 0, 1848, 1080);
        let position = centered_on_work_area(work, ADD_WINDOW_SIZE);
        assert_eq!(position, Point::new(644, 190));
        assert!(position.x + ADD_WINDOW_SIZE.width <= work.right);
    }

    #[test]
    fn a_hidden_or_minimized_main_window_falls_back_to_the_cursor() {
        assert!(use_main_window(PopupTarget::MainWindow, true, false));
        assert!(!use_main_window(PopupTarget::MainWindow, false, false));
        assert!(!use_main_window(PopupTarget::MainWindow, true, true));
        assert!(!use_main_window(PopupTarget::CursorMonitor, true, false));
    }

    #[test]
    fn a_tiny_screen_pins_an_oversized_popup_to_the_top_left() {
        let work = Rect::new(0, 0, 800, 600);
        let position = centered_on_work_area(work, ADD_WINDOW_SIZE);
        assert_eq!(position, Point::new(120, 0));
    }

    #[test]
    fn a_tiny_screen_shrinks_the_main_window_to_fit() {
        let work = Rect::new(0, 0, 800, 600);
        let (position, size) = centered_and_fitted(work, MAIN_WINDOW_SIZE);
        assert_eq!(size, WindowSize::new(800, 600));
        assert_eq!(position, Point::new(0, 0));
    }

    #[test]
    fn a_main_window_near_the_edge_clamps_the_popup_inside_the_screen() {
        let main = Rect::new(1500, 800, 1900, 1000);
        let work = Rect::new(0, 0, 1920, 1040);
        let position = centered_on_main(main, work, DONE_WINDOW_SIZE);
        assert_eq!(position, Point::new(1460, 600));
        assert!(position.x + DONE_WINDOW_SIZE.width <= work.right);
        assert!(position.y + DONE_WINDOW_SIZE.height <= work.bottom);
    }

    #[test]
    fn a_restored_window_on_a_second_monitor_keeps_its_place() {
        let work = Rect::new(1920, 0, 4480, 1400);
        let (position, size) = fit_to_work(work, Point::new(2000, 100), WindowSize::new(900, 700));
        assert_eq!(position, Point::new(2000, 100));
        assert_eq!(size, WindowSize::new(900, 700));
    }

    #[test]
    fn a_restored_window_off_every_monitor_is_brought_back() {
        let work = Rect::new(0, 0, 1920, 1040);
        let (position, size) = fit_to_work(work, Point::new(5000, 5000), WindowSize::new(900, 700));
        assert_eq!(position, Point::new(1020, 340));
        assert_eq!(size, WindowSize::new(900, 700));
    }

    #[test]
    fn a_restored_window_larger_than_the_screen_shrinks_to_fit() {
        let work = Rect::new(0, 0, 1920, 1040);
        let (position, size) = fit_to_work(work, Point::new(100, 100), WindowSize::new(2400, 1600));
        assert_eq!(size, WindowSize::new(1920, 1040));
        assert_eq!(position, Point::new(0, 0));
    }

    #[test]
    fn a_shrunk_outer_size_leaves_room_for_the_frame() {
        let client = WindowSize::new(900, 700);
        let outer = WindowSize::new(916, 739);
        assert_eq!(
            client_for_outer(WindowSize::new(800, 600), client, outer),
            WindowSize::new(784, 561)
        );
        assert_eq!(
            client_for_outer(outer, client, outer),
            WindowSize::new(900, 700)
        );
    }

    #[test]
    fn clamp_never_moves_a_window_fully_inside_the_area() {
        let work = Rect::new(100, 50, 1300, 850);
        let position = clamp_to_work(work, Point::new(500, 350), WindowSize::new(400, 200));
        assert_eq!(position, Point::new(500, 350));
    }
}
