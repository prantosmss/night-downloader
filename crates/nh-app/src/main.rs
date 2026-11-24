mod app;
mod engine;
mod ipc;
mod model;
mod platform;
mod rpc;
mod settings;
mod ui_state;

slint::include_modules!();

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use anyhow::{Context, Result};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use tracing::{debug, error, info, warn};
use tracing_subscriber::EnvFilter;

use app::{AddRequest, Backend, BackendHandle};
use settings::Settings;
use ui_state::SettingsView;

const INVALID_SETTING: &str = "That value isn't valid. Try another one.";
const SAVE_FAILED: &str = "Settings couldn't be saved. Check that the folder is writable.";

/// Everything the UI callbacks need. All fields stay on the UI thread.
struct AppCore {
    view: SettingsView,
    settings_path: PathBuf,
    rows: Rc<VecModel<SettingRow>>,
    groups: Rc<VecModel<GroupRow>>,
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
        let changed = self.view.changed_count();
        ui.set_changed_label(
            if changed == 0 {
                "Changed".to_owned()
            } else {
                format!("Changed · {changed}")
            }
            .into(),
        );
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
                ui.set_notice(SAVE_FAILED.into());
            }
            if applied.theme || applied.motion {
                ui.set_dark(self.view.dark());
                ui.set_motion(self.view.motion());
            }
            if applied.theme {
                platform::set_window_theme(self.view.dark());
            }
        }
    }

    fn commit(&mut self, ui: &AppWindow, handle: Option<&BackendHandle>, name: &str, value: &str) {
        let Some(applied) = self.view.set_value(name, value) else {
            ui.set_notice(INVALID_SETTING.into());
            // Rebuild the row so a rejected value disappears from its field.
            self.sync(ui, true);
            return;
        };
        if applied.changed {
            if let Err(error) = self.save() {
                warn!(%error, "settings could not be saved");
                ui.set_notice(SAVE_FAILED.into());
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
    }

    fn reset(&mut self, ui: &AppWindow, handle: Option<&BackendHandle>, name: &str) {
        let Some(applied) = self.view.reset_value(name) else {
            return;
        };
        if applied.changed {
            if let Err(error) = self.save() {
                warn!(%error, "settings could not be saved");
                ui.set_notice(SAVE_FAILED.into());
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
    }

    fn select_group(&mut self, ui: &AppWindow, index: i32) {
        let groups = self.view.groups();
        self.view.select_group(&groups, index);
        self.sync(ui, true);
    }
}

fn main() -> Result<()> {
    let _log_guard = init_logging();
    info!("starting NH Downloader");

    if platform::already_running() {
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
    ui.set_dark(view.dark());
    ui.set_motion(view.motion());
    ui.set_advanced(view.advanced);
    ui.set_settings_search("".into());
    ui.set_changed_only(false);
    ui.set_selected_category(-1);
    ui.set_summary("".into());
    ui.set_notice("".into());
    ui.set_add_error("".into());
    ui.set_total_downloads(0);
    ui.set_selected_gid("".into());
    ui.set_confirm_open(false);
    ui.set_confirm_gid("".into());
    ui.set_confirm_name("".into());
    ui.set_confirm_note("".into());

    let core = Rc::new(RefCell::new(AppCore {
        view,
        settings_path,
        rows: Rc::new(VecModel::from(Vec::new())),
        groups: Rc::new(VecModel::from(Vec::new())),
    }));
    {
        let core = core.borrow();
        ui.set_settings_rows(ModelRc::from(core.rows.clone()));
        ui.set_groups(ModelRc::from(core.groups.clone()));
    }
    core.borrow_mut().sync(&ui, true);

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("nh-core")
        .enable_all()
        .build()?;

    let backend = match runtime.block_on(app::start(
        ui.as_weak(),
        core.borrow().view.settings.clone(),
        core.borrow().view.schema.clone(),
    )) {
        Ok(backend) => Some(backend),
        Err(error) => {
            error!(error = ?error, "downloads are unavailable");
            ui.set_notice(app::STARTUP_NOTICE.into());
            None
        }
    };
    let backend_cell = Rc::new(RefCell::new(backend));
    let handle = backend_cell
        .borrow()
        .as_ref()
        .map(|backend| backend.handle.clone());

    wire_download_callbacks(&ui, &core, &handle);
    wire_settings_callbacks(&ui, &core, &handle);
    let tray = AppTray::new()?;
    wire_tray(&ui, &tray, &core, &backend_cell, &handle, &runtime);
    ui.window().on_close_requested({
        let handle = handle.clone();
        move || {
            if let Some(handle) = &handle {
                handle.set_visible(false);
            }
            slint::CloseRequestResponse::HideWindow
        }
    });

    ui.show()?;
    // The window receives its final size shortly after it is shown, so wait one
    // frame before placing it in the middle of the usable desktop.
    let center_timer = slint::Timer::default();
    let center_ui = ui.as_weak();
    let center_dark = ui.get_dark();
    center_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_millis(120),
        move || {
            if let Some(ui) = center_ui.upgrade() {
                platform::center_window(ui.window());
                platform::set_window_theme(center_dark);
            }
        },
    );
    info!("window ready");

    // Internal test hooks. They are never shown in the UI.
    if let Ok(links) = std::env::var("NH_SPIKE_ADD_URL") {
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
    if std::env::var("NH_SPIKE_SCREEN").as_deref() == Ok("settings") {
        core.borrow_mut().sync(&ui, true);
        ui.set_screen(1);
    }
    if let Ok(query) = std::env::var("NH_SPIKE_SEARCH") {
        if !query.is_empty() {
            core.borrow_mut().view.search = query.clone();
            ui.set_settings_search(query.into());
            core.borrow_mut().sync(&ui, true);
        }
    }
    if std::env::var("NH_SPIKE_ADVANCED").as_deref() == Ok("1") {
        core.borrow_mut().view.advanced = true;
        core.borrow_mut().sync(&ui, true);
    }
    if let Ok(pairs) = std::env::var("NH_SPIKE_SET") {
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
    if std::env::var("NH_SPIKE_CHANGED").as_deref() == Ok("1") {
        core.borrow_mut().view.changed_only = true;
        core.borrow_mut().sync(&ui, true);
    }
    if let Ok(group) = std::env::var("NH_SPIKE_GROUP") {
        let mut core = core.borrow_mut();
        let groups = core.view.groups();
        if let Some(index) = groups.iter().position(|row| row.name == group) {
            core.view.select_group(&groups, index as i32);
            core.sync(&ui, true);
        }
    }
    if std::env::var("NH_SPIKE_ADD_OPEN").as_deref() == Ok("1") {
        ui.set_add_open(true);
    }

    slint::run_event_loop_until_quit()?;
    info!("event loop stopped");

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
    Ok(())
}

fn wire_download_callbacks(
    ui: &AppWindow,
    core: &Rc<RefCell<AppCore>>,
    handle: &Option<BackendHandle>,
) {
    ui.on_add_clicked({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                ui.set_add_error("".into());
                ui.set_add_open(true);
            }
        }
    });

    ui.on_cancel_add({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                ui.set_add_open(false);
                ui.set_add_error("".into());
            }
        }
    });

    ui.on_submit_add({
        let ui = ui.as_weak();
        let handle = handle.clone();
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
            let Some(handle) = &handle else {
                ui.set_add_error(app::STARTUP_NOTICE.into());
                return;
            };
            let category = if category.is_empty() {
                None
            } else {
                Some(category.to_string())
            };
            if handle.add(AddRequest {
                url: link,
                category,
                ..AddRequest::default()
            }) {
                ui.set_add_open(false);
                ui.set_add_error("".into());
            } else {
                ui.set_add_error(app::STARTUP_NOTICE.into());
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
            ui.set_screen(1);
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
                    ui.set_notice(app::STARTUP_NOTICE.into());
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
                    ui.set_notice(app::STARTUP_NOTICE.into());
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
                    ui.set_notice(app::STARTUP_NOTICE.into());
                }
            }
        }
    });

    ui.on_row_remove({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move |gid: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            if ui.get_selected_gid() == gid {
                ui.set_selected_gid("".into());
            }
            if let Some(handle) = &handle {
                if !handle.row_remove(gid.to_string()) {
                    ui.set_notice(app::STARTUP_NOTICE.into());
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
                    ui.set_notice(app::STARTUP_NOTICE.into());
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
                    ui.set_notice(app::STARTUP_NOTICE.into());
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
                    ui.set_notice(app::STARTUP_NOTICE.into());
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
                    ui.set_notice(app::STARTUP_NOTICE.into());
                }
            }
        }
    });
}

fn wire_settings_callbacks(
    ui: &AppWindow,
    core: &Rc<RefCell<AppCore>>,
    handle: &Option<BackendHandle>,
) {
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
                ui.set_notice(SAVE_FAILED.into());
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
            core.borrow_mut()
                .commit(&ui, handle.as_ref(), name.as_str(), value.as_str());
        }
    });

    ui.on_setting_reset({
        let ui = ui.as_weak();
        let core = core.clone();
        let handle = handle.clone();
        move |name: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            core.borrow_mut().reset(&ui, handle.as_ref(), name.as_str());
        }
    });
}

fn wire_tray(
    ui: &AppWindow,
    tray: &AppTray,
    core: &Rc<RefCell<AppCore>>,
    backend_cell: &Rc<RefCell<Option<Backend>>>,
    handle: &Option<BackendHandle>,
    runtime: &tokio::runtime::Runtime,
) {
    tray.on_open_app({
        let ui = ui.as_weak();
        let handle = handle.clone();
        move || {
            if let Some(ui) = ui.upgrade() {
                if let Err(error) = ui.show() {
                    warn!(%error, "window could not be shown from the tray");
                }
                if let Some(handle) = &handle {
                    handle.set_visible(true);
                }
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

    tray.on_quit_app({
        let ui = ui.as_weak();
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
            if let Some(ui) = ui.upgrade() {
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
    let file = tracing_appender::rolling::never(dir, "nh-downloader.log");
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
