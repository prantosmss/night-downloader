// Hide the console window in every build. Logs go to a file, so there is
// nothing for users to read in a terminal.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod about;
mod allocation;
mod app;
mod disk;
mod engine;
mod ipc;
mod model;
mod platform;
mod rpc;
mod session;
mod settings;
mod ui_state;
mod update;
mod windows;

#[cfg(debug_assertions)]
mod preview;

slint::include_modules!();

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
#[cfg(debug_assertions)]
use tracing::debug;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

#[cfg(debug_assertions)]
use app::AddRequest;
use app::{Backend, BackendHandle};
use disk::SpaceSource;
use settings::Settings;
use ui_state::SettingsView;

const SAVE_FAILED: &str = "Settings couldn't be saved. Check that the folder is writable.";

/// Browser add-on states shared with the settings card and setup dialog.
pub(crate) const BROWSER_NOT_SET_UP: i32 = 0;
const BROWSER_SETTING_UP: i32 = 1;
pub(crate) const BROWSER_READY: i32 = 2;
const BROWSER_NOT_CONNECTED: i32 = 3;
const BROWSER_FAILED: i32 = 4;

// The automatic setup runs on a worker thread. These flags keep the settings
// card honest without putting a non-Send window state behind a mutex.
static BROWSER_SETUP_RUNNING: AtomicBool = AtomicBool::new(false);
static BROWSER_SETUP_FAILED: AtomicBool = AtomicBool::new(false);

/// A verified setup program waiting for the UI to close before it can run.
type PendingInstallSlot = Arc<Mutex<Option<update::PendingInstall>>>;

/// The update found by the startup check, kept on the UI thread until the
/// user sees the prompt. A hidden window gets one tray notice; the prompt
/// opens when the main window is next shown.
#[derive(Default)]
struct UpdateOffer {
    release: Option<update::Release>,
    handle: Option<BackendHandle>,
    pending: Option<PendingInstallSlot>,
    prompted: bool,
    notified: bool,
    dismissed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdateStep {
    Show,
    Notify,
    None,
}

impl UpdateOffer {
    fn offer(
        &mut self,
        release: update::Release,
        handle: Option<BackendHandle>,
        pending: PendingInstallSlot,
        window_visible: bool,
    ) -> UpdateStep {
        self.release = Some(release);
        self.handle = handle;
        self.pending = Some(pending);
        if self.prompted || self.dismissed {
            return UpdateStep::None;
        }
        if window_visible {
            self.prompted = true;
            UpdateStep::Show
        } else if !self.notified {
            self.notified = true;
            UpdateStep::Notify
        } else {
            UpdateStep::None
        }
    }

    fn take_for_prompt(
        &mut self,
    ) -> Option<(update::Release, Option<BackendHandle>, PendingInstallSlot)> {
        if self.prompted || self.dismissed {
            return None;
        }
        let release = self.release.clone()?;
        let pending = self.pending.clone()?;
        self.prompted = true;
        Some((release, self.handle.clone(), pending))
    }

    fn dismiss(&mut self) {
        self.dismissed = true;
    }
}

thread_local! {
    static UPDATE_OFFER: RefCell<UpdateOffer> = RefCell::new(UpdateOffer::default());
}

fn dismiss_update_offer() {
    UPDATE_OFFER.with(|offer| offer.borrow_mut().dismiss());
}

fn downloads_are_running(handle: Option<&BackendHandle>) -> bool {
    handle.is_some_and(BackendHandle::has_active_downloads)
}

/// Show a short message with the right state colour. Tone: 0 info, 1 warning,
/// 2 danger. The tone only tints the icon and border, never a solid block.
fn show_notice(ui: &AppWindow, message: &str, tone: i32) {
    ui.set_notice_tone(tone);
    ui.set_notice(message.into());
}

thread_local! {
    // "Saved" fades out on its own. Reusing the timer means a fast run of
    // changes does not pile up callbacks.
    static SAVED_TIMER: slint::Timer = slint::Timer::default();
}

/// Briefly show the Saved confirmation after a change is stored. The setting
/// lets people turn that feedback off, and motion is handled by the UI.
fn mark_saved(ui: &AppWindow) {
    ui.set_saved(true);
    let weak = ui.as_weak();
    SAVED_TIMER.with(|timer| {
        timer.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::from_millis(1600),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_saved(false);
                }
            },
        );
    });
}

/// Show the main window. A popup-only start leaves it hidden, so this is also
/// where its saved place is restored before the first frame.
pub(crate) fn show_main_window(ui: &AppWindow) {
    if ui.window().is_visible() {
        let _ = ui.show();
        prompt_deferred_update(ui);
        return;
    }
    let geometry = platform::prepare_main_window(ui.window());
    if let Err(error) = ui.show() {
        warn!(%error, "window could not be shown");
        return;
    }
    platform::finish_main_window(ui.window(), geometry);
    platform::set_window_theme(ui.get_dark());
    prompt_deferred_update(ui);
}

/// Open a pending update prompt once the main window is actually in front of
/// the user. Called from every path that shows the window.
fn prompt_deferred_update(ui: &AppWindow) {
    if !ui.window().is_visible() || ui.window().is_minimized() {
        return;
    }
    let ready = UPDATE_OFFER.with(|offer| offer.borrow_mut().take_for_prompt());
    if let Some((release, handle, pending)) = ready {
        open_update_prompt(ui, release, handle, pending);
    }
}

/// A tray click opens a hidden window and restores a minimized one. Only a
/// normal, on-screen window is hidden by the click.
fn tray_click_opens_main(visible: bool, minimized: bool) -> bool {
    !visible || minimized
}

/// Left-clicking the tray icon toggles the main window. A minimized window is
/// restored rather than hidden, and the compact list closes either way.
fn toggle_main_window(ui: &AppWindow, quick: &QuickWindow, handle: Option<&BackendHandle>) {
    let _ = quick.hide();
    let visible = ui.window().is_visible();
    let minimized = ui.window().is_minimized();
    if tray_click_opens_main(visible, minimized) {
        if minimized {
            ui.window().set_minimized(false);
        }
        show_main_window(ui);
        if let Some(handle) = handle {
            handle.set_visible(true);
        }
        return;
    }
    platform::save_main_window(ui.window());
    let _ = ui.hide();
    if let Some(handle) = handle {
        handle.set_visible(false);
    }
}

/// Show the popup near the notification area unless it is already open.
fn show_quick_window(quick: &QuickWindow) {
    if quick.window().is_visible() {
        // A tray click should bring back a popup that is already on screen
        // but behind another always-on-top window.
        platform::focus_popup_window();
        return;
    }
    if let Err(error) = platform::show_popup(
        quick,
        platform::PopupTarget::CursorMonitor,
        platform::QUICK_WINDOW_SIZE,
        platform::WindowFrame::Frameless,
    ) {
        warn!(%error, "the download popup could not be shown");
        return;
    }
    platform::remember_quick_window(quick.window());
    platform::focus_popup_window();
}

/// Open a blank quick Add form from the tray.
fn open_quick_add(
    ui: &AppWindow,
    quick: &QuickWindow,
    pending_add: &app::PendingAdd,
    handle: Option<&BackendHandle>,
) {
    if let Ok(mut slot) = pending_add.lock() {
        *slot = None;
    }
    quick.set_dark(ui.get_dark());
    quick.set_motion(ui.get_motion());
    quick.set_categories(ui.get_categories());
    quick.set_mode(0);
    quick.set_add_url("".into());
    quick.set_add_error("".into());
    quick.set_selected_category("".into());
    quick.set_from_browser(false);
    quick.set_notice("".into());
    show_quick_window(quick);
    if let Some(handle) = handle {
        handle.set_visible(true);
    }
}

/// Reopen the compact progress view from the tray.
fn open_quick_progress(ui: &AppWindow, quick: &QuickWindow, handle: Option<&BackendHandle>) {
    quick.set_dark(ui.get_dark());
    quick.set_motion(ui.get_motion());
    quick.set_mode(1);
    quick.set_notice("".into());
    show_quick_window(quick);
    if let Some(handle) = handle {
        handle.set_visible(true);
    }
}

fn quick_notice(quick: &QuickWindow, message: &str, tone: i32) {
    quick.set_notice_tone(tone);
    quick.set_notice(message.into());
}

/// Everything the UI callbacks need. All fields stay on the UI thread.
struct AppCore {
    view: SettingsView,
    settings_path: PathBuf,
    rows: Rc<VecModel<SettingRow>>,
    groups: Rc<VecModel<GroupRow>>,
    /// Detected browsers, refreshed whenever the setup dialog opens.
    browsers: Vec<platform::Browser>,
}

impl AppCore {
    fn save(&self) -> Result<()> {
        self.view.settings.save(&self.settings_path)
    }

    /// Push the current filter state and rows into the window. Incremental
    /// updates keep the scroll position while a value is being changed.
    fn sync(&mut self, ui: &AppWindow, full: bool) {
        let groups = self.view.groups();
        self.view.normalize_group(&groups);
        let rows = self.view.rows();
        let full = full || self.view.changed_only;

        if full || self.rows.row_count() != rows.len() {
            self.rows.set_vec(rows);
        } else {
            for (index, row) in rows.into_iter().enumerate() {
                let differs = self
                    .rows
                    .row_data(index)
                    .map(|old| old != row)
                    .unwrap_or(true);
                if differs {
                    self.rows.set_row_data(index, row);
                }
            }
        }
        self.groups.set_vec(groups.clone());

        ui.set_selected_group(self.view.selected_group(&groups));
        ui.set_changed_only(self.view.changed_only);
        ui.set_advanced(self.view.advanced);
        ui.set_restart_needed(self.view.restart_needed());
        ui.set_advanced_view(self.view.advanced_view());
        ui.set_show_browser_card(self.view.browser_card_visible());
        ui.set_show_saved(self.view.settings.show_saved);
        let changed = self.view.changed_count();
        ui.set_changed_count(changed as i32);
        ui.set_categories(ModelRc::new(VecModel::from(self.view.categories())));
    }

    /// Save a value that is still being typed. Invalid partial input is
    /// ignored until the field is committed.
    fn edit(&mut self, ui: &AppWindow, name: &str, value: &str) {
        if name.starts_with(ui_state::FOLDER_PREFIX) {
            return;
        }
        let Some(applied) = self.view.set_value(name, value) else {
            return;
        };
        if applied.changed {
            if let Err(error) = self.save() {
                warn!(%error, "settings could not be saved while editing");
                show_notice(ui, SAVE_FAILED, 2);
            } else if self.view.settings.show_saved {
                mark_saved(ui);
            }
            if applied.theme || applied.motion {
                ui.set_dark(self.view.dark());
                ui.set_motion(self.view.motion());
            }
            if applied.theme {
                platform::set_window_theme(self.view.dark());
            }
        }
        crate::windows::configure(&self.view.settings, self.view.dark(), self.view.motion());
    }

    fn commit(&mut self, ui: &AppWindow, handle: Option<&BackendHandle>, name: &str, value: &str) {
        let applied = match self.view.try_set_value(name, value) {
            Ok(applied) => applied,
            Err(message) => {
                // Keep the message under the row instead of a window-wide
                // toast, then rebuild so the field shows the stored value.
                self.view.report_error(name, message);
                self.sync(ui, true);
                return;
            }
        };
        if applied.changed {
            if let Err(error) = self.save() {
                warn!(%error, "settings could not be saved");
                show_notice(ui, SAVE_FAILED, 2);
            } else if self.view.settings.show_saved {
                mark_saved(ui);
            }
            if applied.theme || applied.motion {
                ui.set_dark(self.view.dark());
                ui.set_motion(self.view.motion());
            }
            if applied.theme {
                platform::set_window_theme(self.view.dark());
            }
            if let Some(handle) = handle {
                handle.apply_settings(self.view.settings.clone());
            }
        }
        self.sync(ui, false);
        crate::windows::configure(&self.view.settings, self.view.dark(), self.view.motion());
    }

    fn reset(&mut self, ui: &AppWindow, handle: Option<&BackendHandle>, name: &str) {
        let Some(applied) = self.view.reset_value(name) else {
            return;
        };
        if applied.changed {
            if let Err(error) = self.save() {
                warn!(%error, "settings could not be saved");
                show_notice(ui, SAVE_FAILED, 2);
            } else if self.view.settings.show_saved {
                mark_saved(ui);
            }
            if applied.theme || applied.motion {
                ui.set_dark(self.view.dark());
                ui.set_motion(self.view.motion());
            }
            if applied.theme {
                platform::set_window_theme(self.view.dark());
            }
            if let Some(handle) = handle {
                handle.apply_settings(self.view.settings.clone());
            }
        }
        self.sync(ui, false);
        crate::windows::configure(&self.view.settings, self.view.dark(), self.view.motion());
    }

    fn select_group(&mut self, ui: &AppWindow, index: i32) {
        let groups = self.view.groups();
        self.view.select_group(&groups, index);
        self.sync(ui, true);
    }
}

/// Read the two drives the Storage screen talks about without blocking the UI
/// thread, then hand the numbers back to the window.
fn refresh_storage(ui: &AppWindow, core: &Rc<RefCell<AppCore>>) {
    let system_root = disk::system_drive_root();
    let other_folder = core.borrow().view.settings.folder_for("Other");
    let other_root = disk::drive_root(&other_folder).unwrap_or_else(|| system_root.clone());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let system = read_storage(&system_root);
        let other = read_storage(&other_root);
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_storage_space_ready(storage_snapshot(system), storage_snapshot(other));
            }
        });
    });
}

/// `(drive, total, free, read)`; a failed read keeps the drive name so the
/// settings hint can say which drive could not be checked.
fn read_storage(root: &Path) -> (String, f64, f64, bool) {
    match disk::SystemSpace.volume_space(root) {
        Ok(space) => (
            disk::drive_label(root),
            space.total as f64,
            space.free as f64,
            true,
        ),
        Err(_) => (disk::drive_label(root), 0.0, 0.0, false),
    }
}

fn storage_snapshot((drive, total, free, read): (String, f64, f64, bool)) -> StorageSnapshot {
    StorageSnapshot {
        drive: drive.into(),
        total: total as f32,
        free: free as f32,
        read,
    }
}

/// Debug-only helpers for the screenshot pipeline.
#[cfg(all(feature = "screenshots", debug_assertions))]
mod screenshot {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use slint::{Rgba8Pixel, SharedPixelBuffer};

    /// Parse the logical `WIDTHxHEIGHT` size used by the capture script.
    pub fn parse_size(value: &str) -> Option<(u32, u32)> {
        let (width, height) = value.split_once('x')?;
        Some((width.parse().ok()?, height.parse().ok()?))
    }

    /// Wait for a frame, then write the raw RGBA pixels. The small header lets
    /// the script read the exact physical size without assuming a scale factor.
    pub fn capture<F>(path: PathBuf, snapshot: F)
    where
        F: Fn() -> Result<SharedPixelBuffer<Rgba8Pixel>, String> + 'static,
    {
        // Most shots only need a frame or two. A network shot can ask for a
        // longer wait so an on-demand check has time to answer.
        let delay = std::env::var("NIGHT_PREVIEW_DELAY_MS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(900);
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(delay),
            move || {
                let result = snapshot().and_then(|buffer| {
                    write_raw(&path, &buffer).map_err(|error| format!("{error:?}"))
                });
                if let Err(error) = result {
                    let _ = std::fs::write(path.with_extension("error.txt"), error);
                }
                let _ = slint::quit_event_loop();
            },
        );
        // The timer must outlive this function; the process exits right after
        // the snapshot, so leaking it is harmless.
        std::mem::forget(timer);
    }

    fn write_raw(path: &Path, buffer: &SharedPixelBuffer<Rgba8Pixel>) -> std::io::Result<()> {
        let mut file = std::fs::File::create(path)?;
        // 8-byte magic, then little-endian width and height, then RGBA rows.
        // The fixed 16-byte header lets ffmpeg skip it with one option.
        file.write_all(b"NightRW1")?;
        file.write_all(&buffer.width().to_le_bytes())?;
        file.write_all(&buffer.height().to_le_bytes())?;
        // One buffer and one write. A write per pixel turned a 3x frame into
        // millions of syscalls and could take longer than the capture timeout.
        let pixels = buffer.as_slice();
        let mut data = Vec::with_capacity(pixels.len() * 4);
        for pixel in pixels {
            data.extend_from_slice(&[pixel.r, pixel.g, pixel.b, pixel.a]);
        }
        file.write_all(&data)?;
        file.flush()
    }
}

fn main() -> Result<()> {
    let _log_guard = init_logging();
    info!("starting Night Downloader");

    // A restart spawned by the "Restart now" banner waits for the previous
    // copy to release the single-instance lock before taking over.
    let mut owns_instance = false;
    if std::env::var_os("NIGHT_RESTARTING").is_some() {
        for _ in 0..50 {
            if !platform::already_running() {
                owns_instance = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    if !owns_instance && platform::already_running() {
        if platform::activate_existing() {
            info!("another copy is already running; asked it to show its window");
        } else {
            info!("another copy is already running");
        }
        return Ok(());
    }

    let schema = settings::load_embedded().context("the settings list could not be read")?;
    let settings_path = platform::settings_path();
    let settings = Settings::load(&settings_path, &schema);
    let view = SettingsView::new(
        schema,
        settings,
        platform::uses_dark_mode(),
        platform::animations_enabled(),
    );

    let ui = AppWindow::new()?;
    {
        // Slint creates the native window on the event loop. Keep a resolver
        // so popups can centre on the main window the first time one opens.
        let main = ui.as_weak();
        platform::set_main_window_resolver(Rc::new(move || {
            main.upgrade()
                .and_then(|ui| platform::native_handle(ui.window()))
        }));
    }
    ui.set_dark(view.dark());
    ui.set_motion(view.motion());
    ui.set_advanced(view.advanced);
    ui.set_advanced_view(view.advanced_view());
    ui.set_show_browser_card(view.browser_card_visible());
    ui.set_saved(false);
    ui.set_show_saved(view.settings.show_saved);
    ui.set_about(AboutInfo {
        version: about::version().into(),
        author: about::AUTHOR_NAME.into(),
        github: about::AUTHOR_GITHUB.into(),
        website: about::WEBSITE_URL.into(),
        repository: about::REPOSITORY_URL.into(),
        issues: about::ISSUES_URL.into(),
        license: about::LICENSE_URL.into(),
    });
    ui.set_about_update_state(about::UPDATE_IDLE);
    ui.set_about_update_version("".into());
    ui.set_about_release_url("".into());
    ui.set_settings_search("".into());
    ui.set_changed_only(false);
    ui.set_selected_category(-1);
    ui.set_summary("".into());
    ui.set_notice("".into());
    ui.set_notice_tone(0);
    ui.set_add_error("".into());
    ui.set_add_url("".into());
    ui.set_total_downloads(0);
    ui.set_selected_gid("".into());
    ui.set_changed_count(0);
    ui.set_confirm_open(false);
    ui.set_confirm_gid("".into());
    ui.set_confirm_name("".into());
    ui.set_confirm_note("".into());
    ui.set_confirm_can_delete(false);
    ui.set_extension_prompt_open(false);
    ui.set_browser_open(false);
    ui.set_browser_names(ModelRc::new(VecModel::from(
        Vec::<slint::SharedString>::new(),
    )));
    ui.set_browser_selected(0);
    ui.set_browser_step(0);
    ui.set_browser_firefox(false);
    ui.set_browser_connected(false);
    ui.set_browser_chrome_available(false);
    ui.set_browser_chrome_selected(false);
    ui.set_browser_state(BROWSER_NOT_SET_UP);
    ui.set_browser_developer_mode(false);
    ui.set_browser_folder("".into());
    ui.set_browser_error("".into());

    // The browser popup is a second, small window. It is created up front so
    // the background worker can keep it fresh even while it is hidden.
    let quick = QuickWindow::new()?;
    quick.set_dark(view.dark());
    quick.set_motion(view.motion());
    quick.set_mode(0);
    quick.set_add_url("".into());
    quick.set_add_error("".into());
    quick.set_selected_category("".into());
    quick.set_summary("".into());
    quick.set_notice("".into());
    quick.set_notice_tone(0);

    let core = Rc::new(RefCell::new(AppCore {
        view,
        settings_path,
        rows: Rc::new(VecModel::from(Vec::new())),
        groups: Rc::new(VecModel::from(Vec::new())),
        browsers: platform::browsers(),
    }));
    {
        let core = core.borrow();
        ui.set_settings_rows(ModelRc::from(core.rows.clone()));
        ui.set_groups(ModelRc::from(core.groups.clone()));
    }
    core.borrow_mut().sync(&ui, true);
    ui.set_browser_chrome_available(
        core.borrow()
            .browsers
            .iter()
            .any(|browser| browser.family == platform::Family::Chrome),
    );
    refresh_browser_status(&ui);
    quick.set_categories(ui.get_categories());

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("night-core")
        .enable_all()
        .build()?;

    #[cfg(debug_assertions)]
    let preview_spec = std::env::var("NIGHT_PREVIEW").ok();
    #[cfg(not(debug_assertions))]
    let preview_spec: Option<String> = None;
    #[cfg(all(debug_assertions, feature = "screenshots"))]
    let mut preview_add_window = None;

    let pending_add = app::PendingAdd::default();
    let pending_space = app::PendingSpace::default();
    let backend = if preview_spec.is_some() {
        None
    } else {
        match runtime.block_on(app::start(
            ui.as_weak(),
            quick.as_weak(),
            core.borrow().view.settings.clone(),
            core.borrow().view.schema.clone(),
            pending_add.clone(),
            pending_space.clone(),
        )) {
            Ok(backend) => Some(backend),
            Err(error) => {
                error!(error = ?error, "downloads are unavailable");
                show_notice(&ui, app::STARTUP_NOTICE, 1);
                None
            }
        }
    };
    let backend_cell = Rc::new(RefCell::new(backend));
    let handle = backend_cell
        .borrow()
        .as_ref()
        .map(|backend| backend.handle.clone());

    {
        let core = core.clone();
        let ui_weak = ui.as_weak();
        let settings = core.borrow().view.settings.clone();
        crate::windows::init(
            handle.clone(),
            &settings,
            ui.get_dark(),
            ui.get_motion(),
            Rc::new(move |show| {
                let mut core = core.borrow_mut();
                core.view.settings.show_done_window = show;
                if let Err(error) = core.save() {
                    warn!(%error, "the finished-window setting could not be saved");
                }
                if let Some(ui) = ui_weak.upgrade() {
                    core.sync(&ui, false);
                }
            }),
        );
    }

    wire_download_callbacks(&ui, &core, handle.as_ref(), &pending_add, &pending_space);
    let restart_requested = Rc::new(std::cell::Cell::new(false));
    wire_settings_callbacks(&ui, &core, handle.as_ref(), &restart_requested);
    wire_browser_callbacks(&ui, &core);
    wire_extension_prompt_callbacks(&ui, &core);
    wire_quick_callbacks(&ui, &quick, handle.as_ref(), &pending_add);
    let tray = AppTray::new()?;
    wire_tray(&ui, &quick, &tray, handle.as_ref(), &pending_add);
    wire_tray_quit(&ui, &quick, &tray, &core, &backend_cell, &runtime);
    ui.window().on_close_requested({
        let handle = handle.clone();
        let quick = quick.as_weak();
        let ui = ui.as_weak();
        move || {
            // Closing to the tray keeps the last visible place so restoring
            // later needs no centring timer.
            if let Some(ui) = ui.upgrade() {
                platform::save_main_window(ui.window());
            }
            // The popup may still be showing progress; only stop refreshing
            // when nothing of ours is on screen.
            let popup_visible = quick
                .upgrade()
                .map(|quick| quick.window().is_visible())
                .unwrap_or(false);
            if !popup_visible {
                if let Some(handle) = &handle {
                    handle.set_visible(false);
                }
            }
            slint::CloseRequestResponse::HideWindow
        }
    });

    // A browser handoff starts the app without the big window. The popup is
    // shown by the handoff message once the background worker is ready.
    let quick_start = std::env::var("NIGHT_QUICK_START").as_deref() == Ok("1");
    if quick_start {
        info!("started hidden for a browser handoff");
    } else {
        show_main_window(&ui);
        info!("window ready");
        if preview_spec.is_none() {
            maybe_offer_browser_setup(&ui, &core);
        }
    }

    // A quiet version check after the window is up. It runs on every start,
    // including browser handoffs, and never blocks startup; a failed check is
    // silent. Previews stay out of the way so the small popup is the only
    // thing a capture sees.
    let pending_install: PendingInstallSlot = Arc::new(Mutex::new(None));
    let update_check_wanted =
        preview_spec.is_none() && core.borrow().view.settings.check_for_updates;
    if update_check_wanted {
        start_update_check(&ui, handle.clone(), pending_install.clone());
    }

    // Internal test hooks. They are compiled out of release builds so an
    // environment variable can never start a download in a shipped copy.
    #[cfg(debug_assertions)]
    {
        if let Ok(links) = std::env::var("NIGHT_SPIKE_ADD_URL") {
            if let Some(handle) = &handle {
                for link in links
                    .split('|')
                    .map(str::trim)
                    .filter(|link| !link.is_empty())
                {
                    if handle.add(AddRequest {
                        url: link.to_owned(),
                        ..AddRequest::default()
                    }) {
                        debug!("test download queued");
                    }
                }
            }
        }
        if let Ok(link) = std::env::var("NIGHT_SPIKE_BROWSER_ADD") {
            if let Some(handle) = &handle {
                if handle.browser_add(AddRequest {
                    url: link,
                    referrer: Some("https://example.com/page".to_owned()),
                    ..AddRequest::default()
                }) {
                    debug!("test browser handoff queued");
                }
            }
        }
        match std::env::var("NIGHT_SPIKE_SCREEN").as_deref() {
            Ok("settings") => {
                core.borrow_mut().sync(&ui, true);
                ui.set_screen(1);
                refresh_storage(&ui, &core);
            }
            Ok("about") => {
                ui.set_screen(2);
            }
            _ => {}
        }
        // Screenshot-only update states, so every line of the Updates card can
        // be looked at without waiting on the network.
        if let Ok(state) = std::env::var("NIGHT_SPIKE_ABOUT_UPDATE") {
            match state.as_str() {
                "checking" => ui.set_about_update_state(about::UPDATE_CHECKING),
                "uptodate" => {
                    ui.set_about_update_state(about::UPDATE_UP_TO_DATE);
                    ui.set_about_update_version(about::version().into());
                }
                "available" => {
                    ui.set_about_update_state(about::UPDATE_AVAILABLE);
                    ui.set_about_update_version("0.11.0-alpha".into());
                    ui.set_about_release_url(
                        "https://github.com/prantosmss/night-downloader/releases/tag/v0.11.0-alpha"
                            .into(),
                    );
                }
                "failed" => ui.set_about_update_state(about::UPDATE_FAILED),
                _ => {}
            }
        }
        // Drives the real on-demand check for a capture, exactly as the button
        // would, including the worker thread.
        if std::env::var("NIGHT_SPIKE_CHECK_UPDATES").as_deref() == Ok("1") {
            ui.invoke_check_updates();
        }
        if let Ok(query) = std::env::var("NIGHT_SPIKE_SEARCH") {
            if !query.is_empty() {
                core.borrow_mut().view.search = query.clone();
                ui.set_settings_search(query.into());
                core.borrow_mut().sync(&ui, true);
            }
        }
        if std::env::var("NIGHT_SPIKE_ADVANCED").as_deref() == Ok("1") {
            core.borrow_mut().view.advanced = true;
            core.borrow_mut().sync(&ui, true);
        }
        if let Ok(pairs) = std::env::var("NIGHT_SPIKE_SET") {
            let mut core = core.borrow_mut();
            for pair in pairs.split('|') {
                if let Some((name, value)) = pair.split_once('=') {
                    core.view.set_value(name.trim(), value.trim());
                }
            }
            ui.set_dark(core.view.dark());
            ui.set_motion(core.view.motion());
            platform::set_window_theme(core.view.dark());
            core.sync(&ui, true);
        }
        // Screenshot-only theme override. It changes what is drawn without
        // counting as a saved preference.
        if let Ok(theme) = std::env::var("NIGHT_SPIKE_THEME") {
            let dark = theme != "light";
            ui.set_dark(dark);
            platform::set_window_theme(dark);
            core.borrow_mut().view.settings.theme = settings::ThemeChoice::System;
            core.borrow_mut().sync(&ui, true);
            crate::windows::configure(
                &core.borrow().view.settings,
                core.borrow().view.dark(),
                core.borrow().view.motion(),
            );
        }
        if std::env::var("NIGHT_SPIKE_CHANGED").as_deref() == Ok("1") {
            core.borrow_mut().view.changed_only = true;
            core.borrow_mut().sync(&ui, true);
        }
        if let Ok(group) = std::env::var("NIGHT_SPIKE_GROUP") {
            let mut core = core.borrow_mut();
            let groups = core.view.groups();
            if let Some(index) = groups.iter().position(|row| row.name == group) {
                core.view.select_group(&groups, index as i32);
                core.sync(&ui, true);
            }
        }
        if std::env::var("NIGHT_SPIKE_ADD_OPEN").as_deref() == Ok("1") {
            ui.set_add_open(true);
        }
    }
    #[cfg(debug_assertions)]
    if let Ok(kind) = std::env::var("NIGHT_SPIKE_BROWSER") {
        let names: Vec<slint::SharedString> = if kind == "empty" {
            Vec::new()
        } else {
            ["Chrome", "Edge", "Brave", "Firefox"]
                .iter()
                .map(|name| (*name).into())
                .collect()
        };
        let firefox = kind == "firefox";
        let chrome = kind != "empty" && !firefox;
        ui.set_browser_names(ModelRc::new(VecModel::from(names)));
        ui.set_browser_selected(if firefox { 3 } else { 0 });
        ui.set_browser_firefox(firefox);
        ui.set_browser_connected(kind == "connected" || kind == "done");
        ui.set_browser_chrome_available(chrome);
        ui.set_browser_chrome_selected(chrome);
        ui.set_browser_developer_mode(kind == "connected" || kind == "done");
        ui.set_browser_state(if kind == "done" || kind == "connected" {
            2
        } else if kind == "failed" {
            4
        } else if kind == "auto" {
            1
        } else {
            0
        });
        // A representative installed path keeps preview captures readable.
        ui.set_browser_folder(
            if firefox {
                r"C:\Users\You\AppData\Local\Programs\Night Downloader\browser\firefox"
            } else {
                r"C:\Users\You\AppData\Local\Programs\Night Downloader\browser"
            }
            .into(),
        );
        ui.set_browser_step(if kind == "auto" {
            2
        } else if kind == "done" {
            3
        } else if kind == "failed" {
            4
        } else if kind == "step0" || kind == "empty" {
            0
        } else {
            1
        });
        ui.set_browser_error(if kind == "failed" {
            "Chrome didn't finish adding the add-on.".into()
        } else {
            "".into()
        });
        ui.set_browser_open(true);
        if let Ok(action) = std::env::var("NIGHT_SPIKE_BROWSER_ACTION") {
            match action.as_str() {
                "manual" => ui.invoke_browser_proceed(),
                "auto" => ui.invoke_browser_auto_install(),
                _ => {}
            }
        }
    }
    #[cfg(debug_assertions)]
    if let Some(spec) = &preview_spec {
        if let Some(quick_spec) = spec.strip_prefix("quick:") {
            quick.set_dark(ui.get_dark());
            quick.set_motion(ui.get_motion());
            preview::apply_quick(&quick, quick_spec);
            show_quick_window(&quick);
        } else if spec == "add" {
            #[cfg(feature = "screenshots")]
            {
                preview_add_window = crate::windows::preview_add(ui.get_dark(), ui.get_motion());
            }
            #[cfg(not(feature = "screenshots"))]
            if let Some(window) = crate::windows::preview_add(ui.get_dark(), ui.get_motion()) {
                std::mem::forget(window);
            }
        } else if spec == "add-dialog" {
            preview::apply(&ui, "hero");
            ui.set_add_url("https://example.com/files/Quarterly-Report-2026.pdf".into());
            ui.set_add_open(true);
        } else if spec == "progress" {
            crate::windows::preview_progress(ui.get_dark(), ui.get_motion());
        } else if spec == "done" {
            crate::windows::preview_done(ui.get_dark(), ui.get_motion());
        } else {
            preview::apply(&ui, spec);
        }
    }
    #[cfg(debug_assertions)]
    if let Ok(kind) = std::env::var("NIGHT_PREVIEW_UPDATE") {
        crate::windows::preview_update(ui.get_dark(), ui.get_motion(), kind == "notes");
    }
    #[cfg(debug_assertions)]
    if let Ok(kind) = std::env::var("NIGHT_PREVIEW_CONFIRM") {
        let finished = kind == "done";
        let discard = kind == "discard";
        ui.set_confirm_gid("preview-0".into());
        ui.set_confirm_name(
            if finished {
                "Affinity x64.msix"
            } else {
                "সিনেমা-নতুন-ফাইল.mkv"
            }
            .into(),
        );
        ui.set_confirm_note(
            if finished {
                "The file stays on your PC unless you choose to delete it."
            } else if discard {
                "This deletes the unfinished file and frees 612 MB. The link stays in the list so you can start over."
            } else {
                "The unfinished file will be deleted."
            }
            .into(),
        );
        ui.set_confirm_can_delete(finished);
        ui.set_confirm_discard(discard);
        ui.set_confirm_open(true);
    }
    #[cfg(debug_assertions)]
    if std::env::var("NIGHT_PREVIEW_EXTENSION_PROMPT").is_ok() {
        ui.set_extension_prompt_open(true);
    }
    #[cfg(debug_assertions)]
    if std::env::var("NIGHT_PREVIEW_SPACE").is_ok() {
        ui.set_space_text(
            "Not enough space on C: (needs 45 GB, 37 GB free, 10 GB kept free). Free up space or choose another folder."
                .into(),
        );
        ui.set_space_open(true);
    }
    #[cfg(debug_assertions)]
    if let Ok(kind) = std::env::var("NIGHT_PREVIEW_BANNER") {
        if kind == "recovered" {
            ui.set_space_message(
                "Space is available again on C: · stopped downloads can resume.".into(),
            );
            ui.set_space_tone(0);
        } else {
            ui.set_space_message(
                "Not enough space on C: · downloads using it are stopped until space is free."
                    .into(),
            );
            ui.set_space_tone(1);
        }
    }

    // Screenshot runs render the real window at the scale set by
    // SLINT_SCALE_FACTOR, then write one raw RGBA frame. tools/screenshots.ps1
    // turns that frame into lossless PNG and WebP files. The feature is off by
    // default, so normal builds never carry this path.
    #[cfg(all(feature = "screenshots", debug_assertions))]
    if let Ok(path) = std::env::var("NIGHT_PREVIEW_SNAPSHOT") {
        let quick_target = preview_spec
            .as_deref()
            .is_some_and(|spec| spec.starts_with("quick:"));
        let add_target = preview_spec.as_deref() == Some("add");
        let update_target = std::env::var("NIGHT_PREVIEW_UPDATE").is_ok();
        let size = std::env::var("NIGHT_PREVIEW_SIZE")
            .ok()
            .and_then(|value| screenshot::parse_size(&value));
        if let Some((width, height)) = size {
            let size = slint::LogicalSize::new(width as f32, height as f32);
            if quick_target {
                quick.window().set_size(size);
            } else if update_target {
                if let Some(window) = crate::windows::update_weak().and_then(|weak| weak.upgrade())
                {
                    window.window().set_size(size);
                }
            } else {
                ui.window().set_size(size);
            }
        }
        let path = PathBuf::from(path);
        if update_target {
            if let Some(weak) = crate::windows::update_weak() {
                screenshot::capture(path, move || {
                    let window = weak
                        .upgrade()
                        .ok_or_else(|| "the update window closed before the snapshot".to_owned())?;
                    window
                        .window()
                        .take_snapshot()
                        .map_err(|error| format!("{error:?}"))
                });
            }
        } else if quick_target {
            let weak = quick.as_weak();
            screenshot::capture(path, move || {
                let quick = weak
                    .upgrade()
                    .ok_or_else(|| "the popup closed before the snapshot".to_owned())?;
                quick
                    .window()
                    .take_snapshot()
                    .map_err(|error| format!("{error:?}"))
            });
        } else if add_target {
            let add = preview_add_window
                .as_ref()
                .context("the Add window was not created for the snapshot")?;
            let weak = add.as_weak();
            screenshot::capture(path, move || {
                let add = weak
                    .upgrade()
                    .ok_or_else(|| "the Add window closed before the snapshot".to_owned())?;
                add.window()
                    .take_snapshot()
                    .map_err(|error| format!("{error:?}"))
            });
        } else {
            let weak = ui.as_weak();
            screenshot::capture(path, move || {
                let ui = weak
                    .upgrade()
                    .ok_or_else(|| "the window closed before the snapshot".to_owned())?;
                ui.window()
                    .take_snapshot()
                    .map_err(|error| format!("{error:?}"))
            });
        }
    }

    slint::run_event_loop_until_quit()?;
    info!("event loop stopped");

    // The window may never have been shown (popup-only start); saving then is
    // a no-op because no native handle exists yet.
    platform::save_main_window(ui.window());

    if let Ok(core) = core.try_borrow() {
        if let Err(error) = core.save() {
            warn!(%error, "settings could not be saved on exit");
        }
    }
    let backend = backend_cell.borrow_mut().take();
    if let Some(backend) = backend {
        runtime.block_on(backend.shutdown());
    }
    drop(runtime);

    // The user chose Update now and the verified setup program is ready. The
    // engine is stopped and the single-instance lock is released, so setup can
    // replace the files and reopen the app through /AUTOUPDATE=1.
    let install = pending_install.lock().ok().and_then(|mut slot| slot.take());
    if let Some(install) = install {
        let started = update::verify_file(&install.path, install.size, &install.sha256)
            .and_then(|()| update::launch_installer(&install.path));
        match started {
            Ok(()) => {
                info!("the downloaded update is installing");
                return Ok(());
            }
            Err(error) => {
                warn!(%error, "the downloaded update could not start; reopening the app");
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe)
                        .env("NIGHT_RESTARTING", "1")
                        .spawn();
                }
            }
        }
    }

    if restart_requested.get() {
        if let Ok(exe) = std::env::current_exe() {
            match std::process::Command::new(exe)
                .env("NIGHT_RESTARTING", "1")
                .env_remove("NIGHT_QUICK_START")
                .spawn()
            {
                Ok(_) => info!("restarting after a settings change"),
                Err(error) => warn!(%error, "the app could not restart itself"),
            }
        }
    }
    Ok(())
}

/// Start the optional startup check on a worker thread. Debug builds check
/// too; `NIGHT_NO_UPDATE_CHECK=1` opts out entirely for tests and screenshots.
fn start_update_check(ui: &AppWindow, handle: Option<BackendHandle>, pending: PendingInstallSlot) {
    if std::env::var_os("NIGHT_NO_UPDATE_CHECK").is_some() {
        return;
    }

    // The same version the About screen uses, including the debug hook that
    // lets a development copy try the real check after the published version
    // has caught up with the local one.
    let current = about::running_version();

    let weak = ui.as_weak();
    std::thread::spawn(move || {
        // Let the window and restored downloads settle before the check.
        std::thread::sleep(std::time::Duration::from_secs(2));
        let release = match update::check(&current) {
            Ok(Some(release)) => release,
            Ok(None) => {
                tracing::debug!("no newer version is available");
                return;
            }
            Err(error) => {
                tracing::debug!(error = ?error, "the update check did not finish; trying once more");
                std::thread::sleep(std::time::Duration::from_secs(15));
                match update::check(&current) {
                    Ok(Some(release)) => release,
                    Ok(None) => {
                        tracing::debug!("no newer version is available");
                        return;
                    }
                    Err(error) => {
                        tracing::debug!(error = ?error, "the update check did not finish");
                        return;
                    }
                }
            }
        };
        info!(version = %release.version, "a newer version is available");

        let handle_for_ui = handle.clone();
        let pending_for_ui = pending.clone();
        let result = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            let visible = ui.window().is_visible() && !ui.window().is_minimized();
            let step = UPDATE_OFFER.with(|slot| {
                slot.borrow_mut().offer(
                    release.clone(),
                    handle_for_ui.clone(),
                    pending_for_ui.clone(),
                    visible,
                )
            });
            match step {
                UpdateStep::Show => {
                    open_update_prompt(&ui, release, handle_for_ui, pending_for_ui);
                }
                UpdateStep::Notify => {
                    let _ = platform::tray_notice_info(
                        "Update ready",
                        &format!(
                            "Night Downloader {} is ready. Open the app to install it.",
                            release.version
                        ),
                    );
                }
                UpdateStep::None => {}
            }
        });
        if result.is_err() {
            tracing::debug!("the app closed before the update prompt could open");
        }
    });
}

fn open_update_prompt(
    ui: &AppWindow,
    release: update::Release,
    handle: Option<BackendHandle>,
    pending: PendingInstallSlot,
) {
    let portable = !update::is_installed_copy();
    let Some((weak, cancel)) =
        crate::windows::open_update(&release, ui.get_dark(), ui.get_motion(), portable)
    else {
        return;
    };
    let Some(window) = weak.upgrade() else {
        return;
    };
    if downloads_are_running(handle.as_ref()) {
        window.set_tone(1);
        window.set_status("Finish or pause your downloads first.".into());
    }
    wire_update_callbacks(&window, release, handle, pending, cancel);
}

fn wire_update_callbacks(
    window: &UpdateWindow,
    release: update::Release,
    handle: Option<BackendHandle>,
    pending: PendingInstallSlot,
    cancel: Arc<AtomicBool>,
) {
    window.on_dismissed(dismiss_update_offer);

    window.on_later({
        let pending = pending.clone();
        move || {
            dismiss_update_offer();
            if let Ok(mut slot) = pending.lock() {
                *slot = None;
            }
            crate::windows::close_update();
        }
    });

    window.on_open_page({
        let release = release.clone();
        move || {
            dismiss_update_offer();
            if let Err(error) = platform::open_url(&release.release_url) {
                warn!(%error, "the release page could not be opened");
            }
            crate::windows::close_update();
        }
    });

    window.on_update_now({
        let weak = window.as_weak();
        let release = release.clone();
        let handle = handle.clone();
        let pending = pending.clone();
        let cancel = cancel.clone();
        move || {
            start_update_download(
                weak.clone(),
                release.clone(),
                handle.clone(),
                pending.clone(),
                cancel.clone(),
            );
        }
    });

    window.on_try_again({
        let weak = window.as_weak();
        let release = release.clone();
        let handle = handle.clone();
        let pending = pending.clone();
        let cancel = cancel.clone();
        move || {
            start_update_download(
                weak.clone(),
                release.clone(),
                handle.clone(),
                pending.clone(),
                cancel.clone(),
            );
        }
    });
}

#[cfg(test)]
mod update_offer {
    use super::*;

    fn pending() -> PendingInstallSlot {
        Arc::new(Mutex::new(None))
    }

    fn release() -> update::Release {
        update::Release {
            version: "0.12.0-alpha".to_owned(),
            release_url: "https://github.com/prantosmss/night-downloader/releases/tag/v0.12.0-alpha".to_owned(),
            installer_url: "https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe".to_owned(),
            installer_size: 1,
            installer_sha256: "0".repeat(64),
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_visible_window_prompts_once() {
        let mut offer = UpdateOffer::default();
        assert_eq!(
            offer.offer(release(), None, pending(), true),
            UpdateStep::Show
        );
        assert_eq!(
            offer.offer(release(), None, pending(), true),
            UpdateStep::None
        );
        assert!(offer.take_for_prompt().is_none());
    }

    #[test]
    fn a_hidden_window_notifies_once_and_prompts_when_shown() {
        let mut offer = UpdateOffer::default();
        assert_eq!(
            offer.offer(release(), None, pending(), false),
            UpdateStep::Notify
        );
        assert_eq!(
            offer.offer(release(), None, pending(), false),
            UpdateStep::None
        );
        let ready = offer.take_for_prompt().expect("the prompt should be ready");
        assert_eq!(ready.0.version, "0.12.0-alpha");
        assert!(offer.take_for_prompt().is_none());
    }

    #[test]
    fn a_dismissed_offer_stays_quiet() {
        let mut offer = UpdateOffer::default();
        offer.dismiss();
        assert_eq!(
            offer.offer(release(), None, pending(), true),
            UpdateStep::None
        );
        assert!(offer.take_for_prompt().is_none());
    }
}

fn start_update_download(
    weak: slint::Weak<UpdateWindow>,
    release: update::Release,
    handle: Option<BackendHandle>,
    pending: PendingInstallSlot,
    cancel: Arc<AtomicBool>,
) {
    let Some(window) = weak.upgrade() else {
        return;
    };
    // A quick double click must not start two downloads into the same file.
    if window.get_phase() == 1 {
        return;
    }
    if downloads_are_running(handle.as_ref()) {
        window.set_tone(1);
        window.set_status("Finish or pause your downloads first.".into());
        return;
    }

    window.set_phase(1);
    window.set_tone(0);
    window.set_status("".into());
    window.set_progress(0.0);
    window.set_percent("0%".into());

    let destination = update::installer_path();
    let weak_thread = weak.clone();
    std::thread::spawn(move || {
        let mut last_percent = u32::MAX;
        let weak_progress = weak_thread.clone();
        let result = update::download_installer(
            &release,
            &destination,
            &|| cancel.load(Ordering::Relaxed),
            &mut |done, total| {
                let progress = if total == 0 {
                    0.0
                } else {
                    done as f32 / total as f32
                };
                let percent = (progress * 100.0).floor() as u32;
                if percent == last_percent {
                    return;
                }
                last_percent = percent;
                let weak_ui = weak_progress.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak_ui.upgrade() {
                        window.set_progress(progress);
                        window.set_percent(format!("{percent}%").into());
                    }
                });
            },
        );

        match result {
            Ok(update::DownloadOutcome::Done) => {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok(mut slot) = pending.lock() {
                    *slot = Some(update::PendingInstall {
                        path: destination,
                        size: release.installer_size,
                        sha256: release.installer_sha256.clone(),
                    });
                }
                let weak_ui = weak_thread.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak_ui.upgrade() {
                        window.set_phase(2);
                        window.set_progress(1.0);
                        window.set_percent("100%".into());
                        window.set_status(
                            "Almost done. Night Downloader will reopen by itself.".into(),
                        );
                    }
                    // Let the last frame paint before the event loop stops.
                    std::thread::spawn(|| {
                        std::thread::sleep(std::time::Duration::from_millis(900));
                        let _ = slint::invoke_from_event_loop(|| {
                            let _ = slint::quit_event_loop();
                        });
                    });
                });
            }
            Ok(update::DownloadOutcome::Cancelled) => {}
            Err(error) => {
                warn!(%error, "the update download failed");
                let weak_ui = weak_thread.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak_ui.upgrade() {
                        window.set_phase(3);
                        window.set_tone(2);
                        window.set_status(
                            "The update couldn't be downloaded. Check your connection and try again."
                                .into(),
                        );
                    }
                });
            }
        }
    });
}

fn wire_download_callbacks(
    ui: &AppWindow,
    core: &Rc<RefCell<AppCore>>,
    handle: Option<&BackendHandle>,
    pending_add: &app::PendingAdd,
    pending_space: &app::PendingSpace,
) {
    let handle = handle.cloned();
    ui.on_add_clicked({
        let ui = ui.as_weak();
        let pending_add = pending_add.clone();
        move || {
            if let Some(ui) = ui.upgrade() {
                // Opening the dialog by hand starts a new link, not the one a
                // browser handed over earlier.
                if let Ok(mut slot) = pending_add.lock() {
                    *slot = None;
                }
                ui.set_add_url("".into());
                ui.set_add_error("".into());
                ui.set_add_open(true);
            }
        }
    });

    ui.on_cancel_add({
        let ui = ui.as_weak();
        let pending_add = pending_add.clone();
        move || {
            if let Some(ui) = ui.upgrade() {
                if let Ok(mut slot) = pending_add.lock() {
                    *slot = None;
                }
                ui.set_add_url("".into());
                ui.set_add_open(false);
                ui.set_add_error("".into());
            }
        }
    });

    ui.on_submit_add({
        let ui = ui.as_weak();
        let handle = handle.clone();
        let pending_add = pending_add.clone();
        move |link: slint::SharedString, category: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            let link = link.trim().to_owned();
            if link.is_empty() {
                ui.set_add_error("Paste a link to download.".into());
                return;
            }
            if !model::is_supported_link(&link) {
                ui.set_add_error("Use a link that starts with http://, https:// or ftp://.".into());
                return;
            }
            if handle.is_none() {
                ui.set_add_error(app::STARTUP_NOTICE.into());
                return;
            }
            // A browser handoff keeps its cookies, referrer and user agent.
            // A link typed by hand starts from an empty request.
            let browser_request = pending_add.lock().ok().and_then(|mut slot| slot.take());
            let mut request = browser_request.clone().unwrap_or_default();
            request.url = link;
            request.category = if category.is_empty() {
                None
            } else {
                Some(category.to_string())
            };
            // The Add window checks the link and shows the details before
            // anything starts. A handoff keeps its signed-in details.
            ui.set_add_url("".into());
            ui.set_add_open(false);
            ui.set_add_error("".into());
            let categories = ui.get_categories().iter().collect();
            crate::windows::open_add(request, categories, platform::PopupTarget::MainWindow);
        }
    });

    ui.on_space_cancel({
        let ui = ui.as_weak();
        let pending_space = pending_space.clone();
        move || {
            if let Ok(mut slot) = pending_space.lock() {
                *slot = None;
            }
            if let Some(ui) = ui.upgrade() {
                ui.set_space_open(false);
                ui.set_space_text("".into());
            }
        }
    });

    ui.on_space_choose({
        let ui = ui.as_weak();
        let core = core.clone();
        let handle = handle.clone();
        let pending_space = pending_space.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let Some(folder) = platform::pick_folder() else {
                return;
            };
            let Some(handle) = &handle else {
                show_notice(&ui, app::STARTUP_NOTICE, 1);
                return;
            };
            let request = pending_space.lock().ok().and_then(|mut slot| slot.take());
            let Some(mut request) = request else {
                ui.set_space_open(false);
                return;
            };
            // The chosen folder is where the file finishes. Bytes go to its
            // own unfinished folder, so this dialog leaves the full drive
            // entirely instead of using a separate unfinished folder that may
            // still be on it.
            request.write_folder = Some(core.borrow().view.settings.staging_folder(&folder));
            request.folder = Some(folder);
            if handle.add(request.clone()) {
                ui.set_space_open(false);
                ui.set_space_text("".into());
            } else {
                if let Ok(mut slot) = pending_space.lock() {
                    *slot = Some(request);
                }
                show_notice(&ui, app::STARTUP_NOTICE, 1);
            }
        }
    });

    ui.on_dismiss_notice({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                ui.set_notice("".into());
            }
        }
    });

    ui.on_settings_clicked({
        let ui = ui.as_weak();
        let core = core.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            core.borrow_mut().sync(&ui, true);
            refresh_browser_status(&ui);
            ui.set_screen(1);
            refresh_storage(&ui, &core);
        }
    });

    ui.on_back_clicked({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                ui.set_screen(0);
            }
        }
    });

    ui.on_about_clicked({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                ui.set_screen(2);
            }
        }
    });

    // Every About link leaves the app. The screen passes its stored URL, so a
    // typo cannot send the browser somewhere else.
    ui.on_open_link({
        move |url: slint::SharedString| {
            if let Err(error) = platform::open_url(url.as_str()) {
                warn!(%error, "a link from the About screen could not be opened");
            }
        }
    });

    // The manual check reuses the quiet startup checker on its own worker
    // thread. The button is disabled until it answers, and a second click
    // cannot start another one.
    ui.on_check_updates({
        let ui = ui.as_weak();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            if ui.get_about_update_state() == about::UPDATE_CHECKING {
                return;
            }
            ui.set_about_update_state(about::UPDATE_CHECKING);
            ui.set_about_update_version("".into());
            ui.set_about_release_url("".into());
            let weak = ui.as_weak();
            let current = about::running_version();
            std::thread::spawn(move || {
                let outcome = about::check_now(&current);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_about_update_state(outcome.state);
                        ui.set_about_update_version(outcome.version.into());
                        ui.set_about_release_url(outcome.release_url.into());
                    }
                });
            });
        }
    });

    ui.on_category_clicked({
        let ui = ui.as_weak();
        let core = core.clone();
        let handle = handle.clone();
        move |index: i32| {
            let Some(ui) = ui.upgrade() else { return };
            let name = {
                let core = core.borrow();
                if index < 0 {
                    None
                } else {
                    core.view
                        .settings
                        .categories
                        .get(index as usize)
                        .map(|category| category.name.clone())
                }
            };
            let selected = if name.is_some() { index } else { -1 };
            ui.set_selected_category(selected);
            if let Some(handle) = &handle {
                if !handle.filter(name) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_row_selected({
        let ui = ui.as_weak();
        move |gid: slint::SharedString| {
            if let Some(ui) = ui.upgrade() {
                ui.set_selected_gid(gid);
            }
        }
    });

    ui.on_row_toggle({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            if let Some(handle) = &handle {
                if !handle.row_toggle(gid.to_string()) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_row_retry({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            if let Some(handle) = &handle {
                if !handle.row_retry(gid.to_string()) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_row_resume({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            if let Some(handle) = &handle {
                if !handle.row_resume(gid.to_string()) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_row_change_folder({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            let Some(folder) = platform::pick_folder() else {
                return;
            };
            if let Some(handle) = &handle {
                if !handle.row_move(gid.to_string(), folder) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_row_discard({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            if let Some(handle) = &handle {
                if !handle.discard_info(gid.to_string()) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_row_discard_now({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            if let Some(handle) = &handle {
                if !handle.row_discard(gid.to_string()) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_row_remove({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString, delete_file: bool| {
            let Some(ui) = ui.upgrade() else { return };
            if ui.get_selected_gid() == gid {
                ui.set_selected_gid("".into());
            }
            if let Some(handle) = &handle {
                if !handle.row_remove(gid.to_string(), delete_file) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_row_open({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            if let Some(handle) = &handle {
                if !handle.row_open(gid.to_string()) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_row_show({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            if let Some(handle) = &handle {
                if !handle.row_show_in_folder(gid.to_string()) {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_pause_all({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            if let Some(handle) = &handle {
                if !handle.pause_all() {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    ui.on_resume_all({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            if let Some(handle) = &handle {
                if !handle.resume_all() {
                    show_notice(&ui, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });
}

fn wire_settings_callbacks(
    ui: &AppWindow,
    core: &Rc<RefCell<AppCore>>,
    handle: Option<&BackendHandle>,
    restart_requested: &Rc<std::cell::Cell<bool>>,
) {
    let handle = handle.cloned();
    ui.on_storage_space_ready({
        let ui = ui.as_weak();
        let core = core.clone();
        move |system: StorageSnapshot, other: StorageSnapshot| {
            let Some(ui) = ui.upgrade() else { return };
            let mut core = core.borrow_mut();
            core.view.set_storage(system, other);
            core.sync(&ui, false);
        }
    });

    ui.on_group_clicked({
        let ui = ui.as_weak();
        let core = core.clone();
        move |index: i32| {
            let Some(ui) = ui.upgrade() else { return };
            core.borrow_mut().select_group(&ui, index);
        }
    });

    ui.on_search_edited({
        let ui = ui.as_weak();
        let core = core.clone();
        move |query: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            ui.set_settings_search(query.clone());
            let mut core = core.borrow_mut();
            core.view.search = query.to_string();
            core.sync(&ui, true);
        }
    });

    ui.on_changed_toggled({
        let ui = ui.as_weak();
        let core = core.clone();
        move |value: bool| {
            let Some(ui) = ui.upgrade() else { return };
            let mut core = core.borrow_mut();
            core.view.changed_only = value;
            core.sync(&ui, true);
        }
    });

    ui.on_advanced_toggled({
        let ui = ui.as_weak();
        let core = core.clone();
        move |value: bool| {
            let Some(ui) = ui.upgrade() else { return };
            let mut core = core.borrow_mut();
            core.view.advanced = value;
            core.view.settings.show_advanced = value;
            if let Err(error) = core.save() {
                warn!(%error, "settings could not be saved");
                show_notice(&ui, SAVE_FAILED, 2);
            } else if core.view.settings.show_saved {
                mark_saved(&ui);
            }
            core.sync(&ui, true);
        }
    });

    ui.on_setting_changed({
        let ui = ui.as_weak();
        let core = core.clone();
        move |name: slint::SharedString, value: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            core.borrow_mut().edit(&ui, name.as_str(), value.as_str());
        }
    });

    ui.on_setting_committed({
        let ui = ui.as_weak();
        let core = core.clone();
        let handle = handle.clone();
        move |name: slint::SharedString, value: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            let other_folder = name.as_str().strip_prefix(ui_state::FOLDER_PREFIX) == Some("Other");
            core.borrow_mut()
                .commit(&ui, handle.as_ref(), name.as_str(), value.as_str());
            if other_folder {
                refresh_storage(&ui, &core);
            }
        }
    });

    ui.on_setting_reset({
        let ui = ui.as_weak();
        let core = core.clone();
        let handle = handle.clone();
        move |name: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            let other_folder = name.as_str().strip_prefix(ui_state::FOLDER_PREFIX) == Some("Other");
            core.borrow_mut().reset(&ui, handle.as_ref(), name.as_str());
            if other_folder {
                refresh_storage(&ui, &core);
            }
        }
    });

    ui.on_setting_action({
        let ui = ui.as_weak();
        let core = core.clone();
        move |name: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            if name.as_str() == ui_state::SHOW_ADVANCED_OPTION {
                let mut core = core.borrow_mut();
                core.view.advanced = true;
                core.view.settings.show_advanced = true;
                core.view.group = ui_state::ADVANCED.to_owned();
                if let Err(error) = core.save() {
                    warn!(%error, "settings could not be saved");
                    show_notice(&ui, SAVE_FAILED, 2);
                }
                core.sync(&ui, true);
            } else if name.as_str() == ui_state::BROWSER_OPTION {
                open_browser_dialog(&ui, &core);
            }
        }
    });

    ui.on_setting_browse({
        let ui = ui.as_weak();
        let core = core.clone();
        let handle = handle.clone();
        move |name: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            let Some(folder) = platform::pick_folder() else {
                return;
            };
            let other_folder = name.as_str().strip_prefix(ui_state::FOLDER_PREFIX) == Some("Other");
            core.borrow_mut().commit(
                &ui,
                handle.as_ref(),
                name.as_str(),
                &folder.display().to_string(),
            );
            if other_folder {
                refresh_storage(&ui, &core);
            }
        }
    });

    ui.on_setting_copy({
        let ui = ui.as_weak();
        move |text: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            match platform::copy_text(text.as_str()) {
                Ok(()) => show_notice(&ui, "Copied to the clipboard.", 0),
                Err(error) => {
                    warn!(%error, "the option name could not be copied");
                    show_notice(&ui, "Couldn't copy to the clipboard.", 2);
                }
            }
        }
    });

    ui.on_clear_filters({
        let ui = ui.as_weak();
        let core = core.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let mut core = core.borrow_mut();
            core.view.clear_filters();
            ui.set_settings_search("".into());
            core.sync(&ui, true);
        }
    });

    ui.on_restart_now({
        let ui = ui.as_weak();
        let core = core.clone();
        let restart_requested = restart_requested.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            if let Err(error) = core.borrow().save() {
                warn!(%error, "settings could not be saved before a restart");
                show_notice(&ui, SAVE_FAILED, 2);
                return;
            }
            restart_requested.set(true);
            let _ = slint::quit_event_loop();
        }
    });
}

/// Offer the browser add-on once, and only when it can actually help: Chrome
/// is present and the add-on is not already in its profile.
fn should_offer_browser_setup(seen: bool, chrome_available: bool, addon_installed: bool) -> bool {
    !seen && chrome_available && !addon_installed
}

fn maybe_offer_browser_setup(ui: &AppWindow, core: &Rc<RefCell<AppCore>>) {
    let seen = core.borrow().view.settings.browser_prompt_seen;
    if seen {
        return;
    }
    let addon_installed = platform::addon_status().installed;
    if should_offer_browser_setup(seen, ui.get_browser_chrome_available(), addon_installed) {
        ui.set_extension_prompt_open(true);
    }
}

fn mark_browser_prompt_seen(ui: &AppWindow, core: &Rc<RefCell<AppCore>>) {
    let mut core = core.borrow_mut();
    core.view.settings.browser_prompt_seen = true;
    if let Err(error) = core.save() {
        warn!(%error, "the browser prompt state could not be saved");
        drop(core);
        show_notice(ui, SAVE_FAILED, 2);
    }
}

fn open_browser_dialog(ui: &AppWindow, core: &Rc<RefCell<AppCore>>) {
    let browsers = platform::browsers();
    let names: Vec<slint::SharedString> =
        browsers.iter().map(|browser| browser.name.into()).collect();
    let chrome_index = browsers
        .iter()
        .position(|browser| browser.family == platform::Family::Chrome);
    let selected = chrome_index.unwrap_or(0);
    let firefox = browsers
        .get(selected)
        .is_some_and(|browser| browser.is_firefox());
    core.borrow_mut().browsers = browsers;
    ui.set_browser_names(ModelRc::new(VecModel::from(names)));
    ui.set_browser_selected(selected as i32);
    ui.set_browser_chrome_available(chrome_index.is_some());
    ui.set_browser_chrome_selected(chrome_index.is_some());
    ui.set_browser_firefox(firefox);
    set_browser_folder(ui, firefox);
    refresh_browser_status(ui);
    ui.set_browser_step(if BROWSER_SETUP_RUNNING.load(Ordering::SeqCst) {
        2
    } else {
        0
    });
    ui.set_browser_error("".into());
    ui.set_browser_open(true);
}

/// Read Chrome's own record so the settings card shows the same state the
/// browser is actually in, not just whether the add-on said hello once.
fn refresh_browser_status(ui: &AppWindow) {
    if BROWSER_SETUP_RUNNING.load(Ordering::SeqCst) {
        ui.set_browser_state(BROWSER_SETTING_UP);
        return;
    }

    let status = platform::addon_status();
    if status.installed && status.stale_path {
        warn!(
            profile = %status.profile,
            "Chrome points at an older add-on folder"
        );
    }
    let connected = ui.get_browser_connected();
    let state = if status.installed {
        if status.stale_path {
            BROWSER_FAILED
        } else if status.developer_mode {
            BROWSER_READY
        } else {
            BROWSER_NOT_CONNECTED
        }
    } else if connected {
        BROWSER_READY
    } else if BROWSER_SETUP_FAILED.load(Ordering::SeqCst) {
        BROWSER_FAILED
    } else {
        BROWSER_NOT_SET_UP
    };

    let developer_mode = if status.installed {
        status.developer_mode
    } else {
        ui.get_browser_developer_mode()
    };
    ui.set_browser_developer_mode(developer_mode);
    ui.set_browser_state(state);
}

/// Start the shared automation on a worker thread. Consent already happened in
/// the dialog, so this never runs during install or startup.
fn start_auto_install(ui: &AppWindow, core: &Rc<RefCell<AppCore>>) {
    if BROWSER_SETUP_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        if ui.get_browser_open() {
            ui.set_browser_step(2);
        }
        return;
    }

    let chrome = core
        .borrow()
        .browsers
        .iter()
        .find(|browser| browser.family == platform::Family::Chrome)
        .cloned();
    let Some(chrome) = chrome else {
        BROWSER_SETUP_RUNNING.store(false, Ordering::SeqCst);
        ui.set_browser_state(BROWSER_NOT_SET_UP);
        ui.set_browser_error(
            "Chrome wasn't found on this PC. You can still add the add-on another way.".into(),
        );
        return;
    };

    let extension_dir = match platform::extension_dir(false) {
        Ok(path) => path,
        Err(error) => {
            warn!(%error, "the browser add-on folder could not be found");
            BROWSER_SETUP_RUNNING.store(false, Ordering::SeqCst);
            BROWSER_SETUP_FAILED.store(true, Ordering::SeqCst);
            ui.set_browser_state(BROWSER_FAILED);
            ui.set_browser_error("The add-on files are missing. Run the installer again.".into());
            return;
        }
    };

    BROWSER_SETUP_FAILED.store(false, Ordering::SeqCst);
    ui.set_browser_state(BROWSER_SETTING_UP);
    ui.set_browser_error("".into());
    if ui.get_browser_open() {
        ui.set_browser_step(2);
    }

    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let outcome = match platform::auto_install_chrome(&chrome, &extension_dir) {
            Ok(outcome) => outcome,
            Err(error) => platform::AutoInstallOutcome {
                success: false,
                message: "The automatic setup couldn't start. Try adding it yourself.".into(),
                detail: format!("{error:#}"),
                developer_mode: false,
            },
        };
        let success = outcome.success;
        let message = outcome.message;
        let detail = outcome.detail;
        let developer_mode = outcome.developer_mode;

        let result = slint::invoke_from_event_loop(move || {
            BROWSER_SETUP_RUNNING.store(false, Ordering::SeqCst);
            BROWSER_SETUP_FAILED.store(!success, Ordering::SeqCst);

            let Some(ui) = weak.upgrade() else { return };
            if success {
                ui.set_browser_state(BROWSER_READY);
                ui.set_browser_developer_mode(developer_mode);
                ui.set_browser_error("".into());
                if ui.get_browser_open() {
                    ui.set_browser_step(3);
                }
                info!("the browser add-on setup finished");
            } else {
                ui.set_browser_state(BROWSER_FAILED);
                ui.set_browser_error(message.into());
                if ui.get_browser_open() {
                    ui.set_browser_step(4);
                }
                warn!(detail = %detail, "the browser add-on setup failed");
            }
        });
        if let Err(error) = result {
            warn!(%error, "the browser add-on result could not reach the window");
        }
    });
}

fn set_browser_folder(ui: &AppWindow, firefox: bool) {
    match platform::extension_dir(firefox) {
        Ok(path) => {
            ui.set_browser_folder(path.display().to_string().into());
            ui.set_browser_error("".into());
        }
        Err(error) => {
            warn!(%error, "the browser add-on folder could not be found");
            ui.set_browser_folder("".into());
            ui.set_browser_error("The add-on files are missing. Run the installer again.".into());
        }
    }
}

fn open_browser_folder(ui: &AppWindow) {
    let folder = ui.get_browser_folder();
    if folder.is_empty() {
        return;
    }
    if let Err(error) = platform::open_path(std::path::Path::new(folder.as_str())) {
        warn!(%error, "the browser add-on folder could not be opened");
    }
}

/// Show the guided steps and open the browser on the same last-used Chrome
/// profile the automatic path uses.
fn start_browser_manual(ui: &AppWindow, core: &Rc<RefCell<AppCore>>) {
    if BROWSER_SETUP_RUNNING.load(Ordering::SeqCst) {
        return;
    }
    let index = ui.get_browser_selected().max(0) as usize;
    let browser = core.borrow().browsers.get(index).cloned();
    let Some(browser) = browser else {
        ui.set_browser_error(
            "No supported browser was found. You can still add the extension from the folder."
                .into(),
        );
        return;
    };
    if browser.family == platform::Family::Chrome {
        // Manual setup still uses the last-used Chrome profile. The same
        // automation that powers the automatic path resolves the profile and
        // opens the extensions page in a new tab.
        ui.set_browser_step(1);
        set_browser_folder(ui, false);
        open_browser_folder(ui);
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            if let Err(error) = platform::open_chrome_extensions(&browser) {
                warn!(%error, "Chrome could not be opened with the last profile");
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_browser_error(
                            "Chrome couldn't be opened. Open Chrome yourself and try the steps below."
                                .into(),
                        );
                    }
                });
            }
        });
        return;
    }

    match platform::open_extensions(&browser) {
        Ok(()) => {
            ui.set_browser_step(1);
            set_browser_folder(ui, browser.is_firefox());
            open_browser_folder(ui);
        }
        Err(error) => {
            warn!(%error, "the browser extension page could not be opened");
            ui.set_browser_error(
                "The browser page couldn't be opened. Open your browser and try again.".into(),
            );
        }
    }
}

fn wire_browser_callbacks(ui: &AppWindow, core: &Rc<RefCell<AppCore>>) {
    ui.on_browser_cancel({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                ui.set_browser_open(false);
                ui.set_browser_step(0);
                ui.set_browser_error("".into());
            }
        }
    });

    ui.on_browser_done({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                ui.set_browser_open(false);
                ui.set_browser_step(0);
                ui.set_browser_error("".into());
            }
        }
    });

    ui.on_browser_choose({
        let ui = ui.as_weak();
        let core = core.clone();
        move |index: i32| {
            let Some(ui) = ui.upgrade() else { return };
            let index = index.max(0) as usize;
            let browser = core.borrow().browsers.get(index).cloned();
            let Some(browser) = browser else { return };
            ui.set_browser_selected(index as i32);
            ui.set_browser_firefox(browser.is_firefox());
            ui.set_browser_chrome_selected(browser.family == platform::Family::Chrome);
            ui.set_browser_step(0);
            ui.set_browser_error("".into());
            set_browser_folder(&ui, browser.is_firefox());
        }
    });

    ui.on_browser_proceed({
        let ui = ui.as_weak();
        let core = core.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            start_browser_manual(&ui, &core);
        }
    });

    ui.on_browser_show_folder({
        let ui = ui.as_weak();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let folder = ui.get_browser_folder();
            if folder.is_empty() {
                ui.set_browser_error(
                    "The add-on folder could not be found. Run the installer again.".into(),
                );
                return;
            }
            if let Err(error) = platform::open_path(std::path::Path::new(folder.as_str())) {
                warn!(%error, "the browser add-on folder could not be opened");
                ui.set_browser_error("The add-on folder couldn't be opened. Try again.".into());
            }
        }
    });

    ui.on_browser_open_page({
        let ui = ui.as_weak();
        let core = core.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let index = ui.get_browser_selected().max(0) as usize;
            let browser = core.borrow().browsers.get(index).cloned();
            let Some(browser) = browser else { return };
            if let Err(error) = platform::open_extensions(&browser) {
                warn!(%error, "the browser extension page could not be opened");
                ui.set_browser_error(
                    "The browser page couldn't be opened. Open your browser and try again.".into(),
                );
            }
        }
    });

    ui.on_browser_auto_install({
        let ui = ui.as_weak();
        let core = core.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            start_auto_install(&ui, &core);
        }
    });
}

fn wire_extension_prompt_callbacks(ui: &AppWindow, core: &Rc<RefCell<AppCore>>) {
    ui.on_extension_prompt_setup({
        let ui = ui.as_weak();
        let core = core.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            ui.set_extension_prompt_open(false);
            mark_browser_prompt_seen(&ui, &core);
            open_browser_dialog(&ui, &core);
            start_auto_install(&ui, &core);
        }
    });

    ui.on_extension_prompt_manual({
        let ui = ui.as_weak();
        let core = core.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            ui.set_extension_prompt_open(false);
            mark_browser_prompt_seen(&ui, &core);
            open_browser_dialog(&ui, &core);
            start_browser_manual(&ui, &core);
        }
    });

    ui.on_extension_prompt_dismiss({
        let ui = ui.as_weak();
        let core = core.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            ui.set_extension_prompt_open(false);
            mark_browser_prompt_seen(&ui, &core);
        }
    });
}

fn wire_quick_callbacks(
    ui: &AppWindow,
    quick: &QuickWindow,
    handle: Option<&BackendHandle>,
    pending_add: &app::PendingAdd,
) {
    let handle = handle.cloned();
    quick.on_dismiss({
        let quick = quick.as_weak();
        let ui = ui.as_weak();
        let handle = handle.clone();
        let pending_add = pending_add.clone();
        move || {
            // Closing a handoff form is the same as cancelling it: the parked
            // cookies must not follow a later, unrelated add.
            let add_mode = quick
                .upgrade()
                .map(|quick| quick.get_mode() == 0)
                .unwrap_or(false);
            if add_mode {
                if let Ok(mut slot) = pending_add.lock() {
                    *slot = None;
                }
            }
            if let Some(quick) = quick.upgrade() {
                let _ = quick.hide();
            }
            let main_visible = ui
                .upgrade()
                .map(|ui| ui.window().is_visible())
                .unwrap_or(false);
            if !main_visible {
                if let Some(handle) = &handle {
                    handle.set_visible(false);
                }
            }
        }
    });

    quick.on_submit({
        let quick = quick.as_weak();
        let ui = ui.as_weak();
        let handle = handle.clone();
        let pending_add = pending_add.clone();
        move |link: slint::SharedString, category: slint::SharedString| {
            let Some(quick) = quick.upgrade() else { return };
            let link = link.trim().to_owned();
            if link.is_empty() {
                quick.set_add_error("Paste a link to download.".into());
                return;
            }
            if !model::is_supported_link(&link) {
                quick.set_add_error(
                    "Use a link that starts with http://, https:// or ftp://.".into(),
                );
                return;
            }
            if handle.is_none() {
                quick.set_add_error(app::STARTUP_NOTICE.into());
                return;
            }
            // Keep the signed-in details from the browser handoff. A link
            // typed by hand starts from an empty request.
            let browser_request = pending_add.lock().ok().and_then(|mut slot| slot.take());
            let mut request = browser_request.clone().unwrap_or_default();
            request.url = link;
            request.category = if category.is_empty() {
                None
            } else {
                Some(category.to_string())
            };
            let categories = ui
                .upgrade()
                .map(|ui| ui.get_categories().iter().collect())
                .unwrap_or_default();
            let _ = quick.hide();
            quick.set_add_url("".into());
            quick.set_add_error("".into());
            quick.set_selected_category("".into());
            quick.set_mode(1);
            crate::windows::open_add(request, categories, platform::PopupTarget::CursorMonitor);
        }
    });

    quick.on_open_app({
        let quick = quick.as_weak();
        let ui = ui.as_weak();
        let handle = handle.clone();
        move || {
            if let Some(ui) = ui.upgrade() {
                show_main_window(&ui);
                if let Some(handle) = &handle {
                    handle.set_visible(true);
                }
            }
            if let Some(quick) = quick.upgrade() {
                let _ = quick.hide();
            }
        }
    });

    quick.on_row_toggle({
        let quick = quick.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(handle) = &handle else { return };
            if !handle.row_toggle(gid.to_string()) {
                if let Some(quick) = quick.upgrade() {
                    quick_notice(&quick, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    quick.on_row_retry({
        let quick = quick.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(handle) = &handle else { return };
            if !handle.row_retry(gid.to_string()) {
                if let Some(quick) = quick.upgrade() {
                    quick_notice(&quick, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    quick.on_row_open({
        let quick = quick.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(handle) = &handle else { return };
            if !handle.row_open(gid.to_string()) {
                if let Some(quick) = quick.upgrade() {
                    quick_notice(&quick, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    quick.on_row_show({
        let quick = quick.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(handle) = &handle else { return };
            if !handle.row_show_in_folder(gid.to_string()) {
                if let Some(quick) = quick.upgrade() {
                    quick_notice(&quick, app::STARTUP_NOTICE, 1);
                }
            }
        }
    });

    quick.on_dismiss_notice({
        let quick = quick.as_weak();
        move || {
            if let Some(quick) = quick.upgrade() {
                quick.set_notice("".into());
            }
        }
    });
}

fn wire_tray(
    ui: &AppWindow,
    quick: &QuickWindow,
    tray: &AppTray,
    handle: Option<&BackendHandle>,
    pending_add: &app::PendingAdd,
) {
    let handle = handle.cloned();
    tray.on_toggle_app({
        let ui = ui.as_weak();
        let quick = quick.as_weak();
        let handle = handle.clone();
        move || {
            if let (Some(ui), Some(quick)) = (ui.upgrade(), quick.upgrade()) {
                toggle_main_window(&ui, &quick, handle.as_ref());
            }
        }
    });

    tray.on_open_app({
        let ui = ui.as_weak();
        let quick = quick.as_weak();
        let handle = handle.clone();
        move || {
            if let Some(quick) = quick.upgrade() {
                let _ = quick.hide();
            }
            if let Some(ui) = ui.upgrade() {
                show_main_window(&ui);
                if let Some(handle) = &handle {
                    handle.set_visible(true);
                }
            }
        }
    });

    tray.on_quick_add({
        let ui = ui.as_weak();
        let quick = quick.as_weak();
        let handle = handle.clone();
        let pending_add = pending_add.clone();
        move || {
            if let (Some(ui), Some(quick)) = (ui.upgrade(), quick.upgrade()) {
                open_quick_add(&ui, &quick, &pending_add, handle.as_ref());
            }
        }
    });

    tray.on_quick_view({
        let ui = ui.as_weak();
        let quick = quick.as_weak();
        let handle = handle.clone();
        move || {
            if let (Some(ui), Some(quick)) = (ui.upgrade(), quick.upgrade()) {
                open_quick_progress(&ui, &quick, handle.as_ref());
            }
        }
    });

    tray.on_pause_all({
        let handle = handle.clone();
        move || {
            if let Some(handle) = &handle {
                handle.pause_all();
            }
        }
    });

    tray.on_resume_all({
        let handle = handle.clone();
        move || {
            if let Some(handle) = &handle {
                handle.resume_all();
            }
        }
    });
}

fn wire_tray_quit(
    ui: &AppWindow,
    quick: &QuickWindow,
    tray: &AppTray,
    core: &Rc<RefCell<AppCore>>,
    backend_cell: &Rc<RefCell<Option<Backend>>>,
    runtime: &tokio::runtime::Runtime,
) {
    tray.on_quit_app({
        let ui = ui.as_weak();
        let quick = quick.as_weak();
        let tray = tray.as_weak();
        let core = core.clone();
        let backend_cell = backend_cell.clone();
        let runtime = runtime.handle().clone();
        move || {
            if let Ok(core) = core.try_borrow() {
                if let Err(error) = core.save() {
                    warn!(%error, "settings could not be saved on exit");
                }
            }
            if let Some(quick) = quick.upgrade() {
                let _ = quick.hide();
            }
            if let Some(ui) = ui.upgrade() {
                platform::save_main_window(ui.window());
                let _ = ui.hide();
            }
            if let Some(tray) = tray.upgrade() {
                let _ = tray.hide();
            }
            let backend = backend_cell.borrow_mut().take();
            let Some(backend) = backend else {
                let _ = slint::quit_event_loop();
                return;
            };
            runtime.spawn(async move {
                backend.shutdown().await;
                let _ = slint::invoke_from_event_loop(|| {
                    let _ = slint::quit_event_loop();
                });
            });
        }
    });
}

fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let dir = platform::data_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return fallback_logging();
    }
    let file = tracing_appender::rolling::never(dir, "night-downloader.log");
    let (writer, guard) = tracing_appender::non_blocking(file);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .with_target(false);
    subscriber.try_init().ok()?;
    Some(guard)
}

fn fallback_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .try_init()
        .ok()?;
    None
}

#[cfg(test)]
mod tray_toggle {
    use super::tray_click_opens_main;

    #[test]
    fn a_tray_click_opens_or_restores_but_only_hides_a_normal_window() {
        assert!(tray_click_opens_main(false, false));
        assert!(tray_click_opens_main(true, true));
        assert!(!tray_click_opens_main(true, false));
    }
}

#[cfg(test)]
mod browser_prompt {
    use super::should_offer_browser_setup;

    #[test]
    fn offers_only_once_when_chrome_can_use_it() {
        assert!(should_offer_browser_setup(false, true, false));
        assert!(!should_offer_browser_setup(true, true, false));
        assert!(!should_offer_browser_setup(false, false, false));
        assert!(!should_offer_browser_setup(false, true, true));
    }
}

#[cfg(test)]
mod ui_lint {
    //! Guards the design system: screens may only use tokens.slint for colour,
    //! type size and weight. A new screen cannot quietly drift back to raw CSS
    //! style values.

    use std::path::Path;

    fn slint_files() -> Vec<std::path::PathBuf> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&dir).expect("ui folder") {
            let path = entry.expect("ui entry").path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("slint")
                && path.file_name().and_then(|name| name.to_str()) != Some("tokens.slint")
            {
                files.push(path);
            }
        }
        files
    }

    #[test]
    fn screens_use_only_design_tokens() {
        let mut problems = Vec::new();
        for path in slint_files() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let text = std::fs::read_to_string(&path).expect("slint file");
            for (index, line) in text.lines().enumerate() {
                let number = index + 1;
                if let Some(hash) = line.find('#') {
                    let rest = &line[hash + 1..];
                    let digits = rest.chars().take_while(|c| c.is_ascii_hexdigit()).count();
                    if matches!(digits, 3 | 6 | 8) {
                        problems.push(format!("{name}:{number}: hex colour literal"));
                    }
                }
                if let Some(rest) = line.split("font-size:").nth(1) {
                    let value = rest.trim();
                    if !value.starts_with("Theme.") {
                        problems.push(format!("{name}:{number}: raw font size"));
                    }
                }
                if let Some(rest) = line.split("font-weight:").nth(1) {
                    if !rest.trim().starts_with("Theme.") {
                        problems.push(format!("{name}:{number}: raw font weight"));
                    }
                }
            }
        }
        assert!(
            problems.is_empty(),
            "design token violations:\n{}",
            problems.join("\n")
        );
    }
}

#[cfg(test)]
mod toast_geometry {
    //! The dismiss button belongs at the toast's right edge. A layout that
    //! only takes its preferred width leaves it beside the message instead.

    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;

    #[test]
    fn dismiss_button_sits_at_the_right_edge() {
        i_slint_backend_testing::init_no_event_loop();

        let probe = crate::ToastProbe::new().expect("create the toast probe");
        probe.show().expect("show the toast probe");

        let layout = ElementHandle::find_by_element_id(&probe, "Toast::toast_layout")
            .next()
            .expect("toast layout is missing");
        let close = ElementHandle::find_by_element_id(&probe, "Toast::toast_close")
            .next()
            .expect("toast close button is missing");
        let layout_position = layout.absolute_position();
        let layout_size = layout.size();
        let close_position = close.absolute_position();
        let close_size = close.size();
        let layout_right = layout_position.x + layout_size.width;
        let close_right = close_position.x + close_size.width;
        let right_gap = layout_right - close_right;

        assert!(
            (0.0..=8.0).contains(&right_gap),
            "dismiss button right gap is {right_gap}, layout right {layout_right}, close right {close_right}"
        );
    }

    #[test]
    fn the_main_window_toast_keeps_the_dismiss_button_at_the_right_edge() {
        i_slint_backend_testing::init_no_event_loop();

        let window = crate::AppWindow::new().expect("create the main window");
        window.set_notice("Download added".into());
        window.show().expect("show the main window");

        let layout = ElementHandle::find_by_element_id(&window, "Toast::toast_layout")
            .next()
            .expect("toast layout is missing");
        let close = ElementHandle::find_by_element_id(&window, "Toast::toast_close")
            .next()
            .expect("toast close button is missing");
        let layout_position = layout.absolute_position();
        let layout_size = layout.size();
        let close_position = close.absolute_position();
        let close_size = close.size();
        let layout_right = layout_position.x + layout_size.width;
        let close_right = close_position.x + close_size.width;
        let right_gap = layout_right - close_right;

        println!(
            "main toast layout={}x{} at {} close={}x{} right gap={right_gap}",
            layout_size.width,
            layout_size.height,
            layout_position.x,
            close_size.width,
            close_size.height
        );
        assert!(
            (0.0..=8.0).contains(&right_gap),
            "dismiss button right gap is {right_gap}, layout right {layout_right}, close right {close_right}"
        );
    }
}

#[cfg(test)]
mod quick_geometry {
    //! The popup's header and footer must span the fixed popup width. A layout
    //! that only takes its preferred width leaves the close and Add buttons
    //! floating in the middle of the bar.

    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;

    fn element(window: &crate::QuickWindow, id: &str) -> ElementHandle {
        ElementHandle::find_by_element_id(window, id)
            .next()
            .unwrap_or_else(|| panic!("{id} is missing"))
    }

    #[test]
    fn bars_span_the_popup_width() {
        i_slint_backend_testing::init_no_event_loop();
        let window = crate::QuickWindow::new().expect("create the popup");
        window.show().expect("show the popup");

        let header = element(&window, "QuickWindow::header_layout");
        let close = element(&window, "QuickWindow::close_button");
        let footer = element(&window, "QuickWindow::footer_layout");
        let add = element(&window, "QuickWindow::add_button");

        let header_size = header.size();
        let footer_size = footer.size();
        let close_position = close.absolute_position();
        let close_size = close.size();
        let add_position = add.absolute_position();
        let add_size = add.size();
        let popup_width = window.window().size().width as f32 / window.window().scale_factor();

        println!(
            "popup={popup_width} header={}x{} footer={}x{} close_right={} add_right={}",
            header_size.width,
            header_size.height,
            footer_size.width,
            footer_size.height,
            close_position.x + close_size.width,
            add_position.x + add_size.width
        );

        assert!(
            (header_size.width - popup_width).abs() < 1.0,
            "header is {} wide in a {} popup",
            header_size.width,
            popup_width
        );
        assert!(
            (footer_size.width - popup_width).abs() < 1.0,
            "footer is {} wide in a {} popup",
            footer_size.width,
            popup_width
        );
        assert!(
            close_position.x + close_size.width > popup_width - 16.0,
            "close button ends at {}, popup is {} wide",
            close_position.x + close_size.width,
            popup_width
        );
        assert!(
            add_position.x + add_size.width > popup_width - 20.0,
            "Add button ends at {}, popup is {} wide",
            add_position.x + add_size.width,
            popup_width
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_short_status_list_hugs_its_rows_and_leaves_a_note() {
        i_slint_backend_testing::init_no_event_loop();
        let window = crate::QuickWindow::new().expect("create the popup");
        let (rows, _, summary, _) = crate::preview::data("rows:2");
        let (running, queued, paused, failed) = crate::app::quick_counts(&rows);
        window.set_downloads(slint::ModelRc::new(slint::VecModel::from(rows)));
        window.set_summary(summary.into());
        window.set_running_count(running);
        window.set_queued_count(queued);
        window.set_paused_count(paused);
        window.set_failed_count(failed);
        window.set_mode(1);
        window.show().expect("show the popup");

        let card = element(&window, "QuickWindow::status_card");
        let note = element(&window, "QuickWindow::status_note");
        let footer = element(&window, "QuickWindow::footer_layout");
        let card_position = card.absolute_position();
        let card_size = card.size();
        let note_position = note.absolute_position();
        let note_size = note.size();
        let footer_position = footer.absolute_position();

        println!(
            "short card={}x{} at y={} note={}x{} at y={} footer at y={}",
            card_size.width,
            card_size.height,
            card_position.y,
            note_size.width,
            note_size.height,
            note_position.y,
            footer_position.y
        );

        // Two 76 px rows and a 1 px border on each side.
        assert!(
            (card_size.height - 154.0).abs() < 1.0,
            "two rows made a {} px card",
            card_size.height
        );
        assert!(
            note_position.y >= card_position.y + card_size.height + 11.0,
            "the note starts at {} under a card ending at {}",
            note_position.y,
            card_position.y + card_size.height
        );
        assert!(
            footer_position.y >= note_position.y + note_size.height,
            "the note ends at {} under a footer starting at {}",
            note_position.y + note_size.height,
            footer_position.y
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_full_status_list_uses_the_space_and_hides_the_note() {
        i_slint_backend_testing::init_no_event_loop();
        let window = crate::QuickWindow::new().expect("create the popup");
        let (rows, _, summary, _) = crate::preview::data("states");
        let (running, queued, paused, failed) = crate::app::quick_counts(&rows);
        window.set_downloads(slint::ModelRc::new(slint::VecModel::from(rows)));
        window.set_summary(summary.into());
        window.set_running_count(running);
        window.set_queued_count(queued);
        window.set_paused_count(paused);
        window.set_failed_count(failed);
        window.set_mode(1);
        window.show().expect("show the popup");

        let card = element(&window, "QuickWindow::status_card");
        let footer = element(&window, "QuickWindow::footer_layout");
        let card_position = card.absolute_position();
        let card_size = card.size();
        let footer_position = footer.absolute_position();
        let note = ElementHandle::find_by_element_id(&window, "QuickWindow::status_note").next();

        println!(
            "full card={}x{} at y={} footer at y={} note={}",
            card_size.width,
            card_size.height,
            card_position.y,
            footer_position.y,
            note.is_some()
        );

        assert!(
            (card_size.height - 440.0).abs() < 1.0,
            "the long list made a {} px card",
            card_size.height
        );
        assert!(
            card_position.y + card_size.height + 15.0 < footer_position.y,
            "the card ends at {} under a footer starting at {}",
            card_position.y + card_size.height,
            footer_position.y
        );
        assert!(note.is_none(), "a full list should not show the note");
    }

    #[test]
    fn the_link_field_sits_under_its_label() {
        i_slint_backend_testing::init_no_event_loop();
        let window = crate::QuickWindow::new().expect("create the popup");
        window.show().expect("show the popup");

        let label = element(&window, "QuickWindow::link_label");
        let field = element(&window, "QuickWindow::link_field");
        let label_position = label.absolute_position();
        let label_size = label.size();
        let field_position = field.absolute_position();
        let field_size = field.size();
        let gap = field_position.y - (label_position.y + label_size.height);

        println!(
            "label={}x{} at y={} field={}x{} at y={} gap={gap}",
            label_size.width,
            label_size.height,
            label_position.y,
            field_size.width,
            field_size.height,
            field_position.y
        );

        // The spare height belongs to the filler at the end of the form.
        assert!(
            (0.0..=8.0).contains(&gap),
            "the link field starts {gap} px below its label"
        );
        assert!(
            (field_size.height - 40.0).abs() < 1.0,
            "the link field is {} px tall",
            field_size.height
        );
    }

    #[test]
    fn the_popup_toast_keeps_the_dismiss_button_at_the_right_edge() {
        i_slint_backend_testing::init_no_event_loop();
        let window = crate::QuickWindow::new().expect("create the popup");
        window.set_notice("Download added".into());
        window.show().expect("show the popup");

        let layout = element(&window, "Toast::toast_layout");
        let close = element(&window, "Toast::toast_close");
        let layout_position = layout.absolute_position();
        let layout_size = layout.size();
        let close_position = close.absolute_position();
        let close_size = close.size();
        let right_gap =
            layout_position.x + layout_size.width - (close_position.x + close_size.width);
        let popup_width = window.window().size().width as f32 / window.window().scale_factor();

        println!(
            "popup={popup_width} toast={}x{} at {} close={}x{} right gap={right_gap}",
            layout_size.width,
            layout_size.height,
            layout_position.x,
            close_size.width,
            close_size.height
        );
        assert!(
            (0.0..=8.0).contains(&right_gap),
            "dismiss button right gap is {right_gap}, toast width {}, popup {popup_width}",
            layout_size.width
        );
    }
}

#[cfg(test)]
mod progress_geometry {
    //! The progress fill must grow from the track's left edge, never from the
    //! centre. This renders the real ProgressBar through the test-only
    //! ProgressProbe and checks the fill and track edges in both themes.

    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;

    const BAR_WIDTH: f32 = 240.0;
    const BAR_HEIGHT: f32 = 6.0;
    const EPSILON: f32 = 0.01;

    fn probe(dark: bool, progress: f32, status: &str) -> crate::ProgressProbe {
        let probe = crate::ProgressProbe::new().expect("create the progress probe");
        probe.set_dark(dark);
        probe.set_progress(progress);
        probe.set_status(status.into());
        probe.show().expect("show the progress probe");
        // Let the width animation settle before measuring.
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(400));
        probe
    }

    fn geometry(probe: &crate::ProgressProbe, id: &str) -> (f32, f32) {
        let element = ElementHandle::find_by_element_id(probe, id)
            .next()
            .unwrap_or_else(|| panic!("{id} is missing"));
        let position = element.absolute_position();
        let size = element.size();
        (position.x, size.width)
    }

    fn has_element(probe: &crate::ProgressProbe, id: &str) -> bool {
        ElementHandle::find_by_element_id(probe, id)
            .next()
            .is_some()
    }

    #[test]
    fn fill_is_anchored_to_the_track_in_both_themes() {
        i_slint_backend_testing::init_no_event_loop();

        for dark in [true, false] {
            for progress in [0.0_f32, 0.01, 0.21, 0.43, 0.62, 0.74, 0.99, 1.0] {
                let probe = probe(dark, progress, "Downloading");
                let (track_x, track_width) = geometry(&probe, "ProgressBar::track");
                assert!(
                    (track_width - BAR_WIDTH).abs() < EPSILON,
                    "track width {track_width} at {progress:.0}% (dark={dark})"
                );

                if progress == 0.0 {
                    assert!(
                        !has_element(&probe, "ProgressBar::fill"),
                        "0% must draw no fill (dark={dark})"
                    );
                    continue;
                }

                let (fill_x, fill_width) = geometry(&probe, "ProgressBar::fill");
                assert!(
                    (fill_x - track_x).abs() < EPSILON,
                    "fill starts at x={fill_x} but the track starts at x={track_x} \
                     at {progress:.0}% (dark={dark})"
                );

                let expected = (track_width * progress).max(BAR_HEIGHT).min(track_width);
                assert!(
                    (fill_width - expected).abs() < 0.05,
                    "fill width {fill_width} instead of {expected} at {progress:.0}% (dark={dark})"
                );
                assert!(
                    fill_width >= BAR_HEIGHT - EPSILON,
                    "fill {fill_width} is thinner than the rounded end at {progress:.0}% (dark={dark})"
                );
            }
        }

        // Queued keeps the empty track so the row still shows where progress
        // will appear. Done drops both the track and the percentage.
        let queued = probe(true, 0.0, "Queued");
        let (_, track_width) = geometry(&queued, "ProgressBar::track");
        assert!(
            (track_width - BAR_WIDTH).abs() < EPSILON,
            "Queued should show the full empty track"
        );
        assert!(
            !has_element(&queued, "ProgressBar::fill"),
            "Queued should not draw a fill"
        );

        let done = probe(true, 1.0, "Done");
        assert!(
            !has_element(&done, "ProgressBar::track"),
            "Done should hide the track"
        );
        assert!(
            !has_element(&done, "ProgressBar::fill"),
            "Done should hide the fill"
        );
    }
}

#[cfg(all(test, debug_assertions))]
mod settings_scroll {
    //! The settings list used to ignore the scrollbar and the keyboard. This
    //! drives the real card through the testing backend: arrow keys, a track
    //! click and a thumb drag must all move the list.

    use i_slint_backend_testing::ElementHandle;
    use slint::{ComponentHandle, LogicalPosition, ModelRc, VecModel};

    fn press(probe: &crate::SettingsScrollProbe, key: char) {
        let text = slint::SharedString::from(key.to_string());
        probe
            .window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
        probe
            .window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
    }

    #[test]
    fn settings_list_responds_to_the_scrollbar_and_arrow_keys() {
        i_slint_backend_testing::init_no_event_loop();

        let mut view = crate::ui_state::SettingsView::new(
            crate::settings::load_embedded().expect("schema"),
            crate::settings::Settings::default(),
            true,
            false,
        );
        view.advanced = true;
        view.group = crate::ui_state::ADVANCED.to_owned();
        let rows = view.rows();
        assert!(
            rows.len() > 20,
            "the advanced group should be long enough to scroll"
        );

        let probe = crate::SettingsScrollProbe::new().expect("create the settings probe");
        probe.set_rows(ModelRc::new(VecModel::from(rows)));
        probe.show().expect("show the settings probe");
        probe.invoke_focus_list();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));

        let initial = probe.get_scroll_position();
        assert_eq!(initial, 0.0, "the list starts at the top");

        press(&probe, '\u{F701}');
        let after_down = probe.get_scroll_position();
        assert!(
            after_down < initial,
            "Down arrow left the list at {after_down}"
        );

        press(&probe, '\u{F729}');
        assert_eq!(
            probe.get_scroll_position(),
            0.0,
            "Home should return to the top"
        );

        let track = ElementHandle::find_by_element_id(&probe, "Scrollbar::touch")
            .next()
            .expect("the scrollbar track is missing");
        track.mock_single_click(slint::platform::PointerEventButton::Left);
        let after_click = probe.get_scroll_position();
        assert!(
            after_click < -100.0,
            "a track click should jump down, got {after_click}"
        );

        let before_drag = probe.get_scroll_position();
        let thumb = ElementHandle::find_by_element_id(&probe, "Scrollbar::thumb")
            .next()
            .expect("the scrollbar thumb is missing");
        let thumb_position = thumb.absolute_position();
        let thumb_size = thumb.size();
        thumb.mock_drag(
            LogicalPosition::new(
                thumb_position.x + thumb_size.width / 2.0,
                thumb_position.y + thumb_size.height / 2.0 + 80.0,
            ),
            slint::platform::PointerEventButton::Left,
        );
        let after_drag = probe.get_scroll_position();
        assert!(
            after_drag < before_drag,
            "dragging the thumb should scroll down, got {after_drag}"
        );
    }
}

#[cfg(all(test, debug_assertions))]
mod about_screen {
    //! The info button in the category rail and the About page, wired the way
    //! the app wires them: a click opens the page and Escape goes back.

    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;

    fn info() -> crate::AboutInfo {
        crate::AboutInfo {
            version: crate::about::version().into(),
            author: crate::about::AUTHOR_NAME.into(),
            github: crate::about::AUTHOR_GITHUB.into(),
            website: crate::about::WEBSITE_URL.into(),
            repository: crate::about::REPOSITORY_URL.into(),
            issues: crate::about::ISSUES_URL.into(),
            license: crate::about::LICENSE_URL.into(),
        }
    }

    fn press_escape(window: &crate::AppWindow) {
        let key = slint::SharedString::from("\u{1b}");
        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.clone() });
        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key });
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
    }

    #[test]
    fn the_info_button_opens_about_and_escape_returns() {
        i_slint_backend_testing::init_no_event_loop();

        let window = crate::AppWindow::new().expect("create the main window");
        window.set_about(info());
        window
            .window()
            .set_size(slint::LogicalSize::new(1120.0, 700.0));
        window.show().expect("show the main window");

        window.on_about_clicked({
            let weak = window.as_weak();
            move || {
                if let Some(window) = weak.upgrade() {
                    window.set_screen(2);
                }
            }
        });
        window.on_back_clicked({
            let weak = window.as_weak();
            move || {
                if let Some(window) = weak.upgrade() {
                    window.set_screen(0);
                }
            }
        });

        let button = ElementHandle::find_by_element_id(&window, "DownloadsScreen::about-button")
            .next()
            .expect("the info button is missing");
        button.mock_single_click(slint::platform::PointerEventButton::Left);
        assert_eq!(window.get_screen(), 2, "the info button should open About");

        let page = ElementHandle::find_by_element_id(&window, "AboutScreen::page")
            .next()
            .expect("the About page is missing");
        assert!(
            page.size().width <= 1120.0,
            "the About page is wider than the window"
        );

        // The smallest allowed window must still hold the page.
        window
            .window()
            .set_size(slint::LogicalSize::new(640.0, 520.0));
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        let page = ElementHandle::find_by_element_id(&window, "AboutScreen::page")
            .next()
            .expect("the About page is missing after resizing");
        assert!(
            page.size().width <= 640.0 && page.absolute_position().x >= 0.0,
            "the About page does not fit the minimum window: {:?} at {:?}",
            page.size(),
            page.absolute_position()
        );

        press_escape(&window);
        assert_eq!(
            window.get_screen(),
            0,
            "Escape should go back to the downloads screen"
        );
    }
}
