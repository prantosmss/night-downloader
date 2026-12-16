//! One window per captured link and per download.
//!
//! Slint components belong to the UI thread, so every open window lives in a
//! thread-local map. The worker only sends plain data; this module creates,
//! updates and drops windows inside `invoke_from_event_loop` callbacks.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::app::{AddRequest, BackendHandle, ExistingFile, PreparedAdd};
use crate::model::{self, Download, State};
use crate::settings::Settings;
use crate::update::Release;
use crate::{platform, AddWindow, CategoryRow, DoneWindow, ProgressWindow, UpdateWindow};

/// Never keep more than this many progress windows open. The oldest closes
/// first; the download itself keeps running.
const MAX_PROGRESS_WINDOWS: usize = 8;
const MAX_DONE_WINDOWS: usize = 8;

static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

struct AddState {
    window: AddWindow,
    request: AddRequest,
    prepared: Option<PreparedAdd>,
    category_folders: Vec<(String, PathBuf)>,
    name: String,
    category: String,
    folder: PathBuf,
    /// True once the user picked a folder, so a category change must not
    /// silently move it again.
    folder_touched: bool,
    existing: i32,
    submitting: bool,
}

struct ProgressState {
    window: ProgressWindow,
    when_finished: i32,
    path: Option<String>,
}

struct DoneState {
    window: DoneWindow,
    dont_show: bool,
}

struct UpdateState {
    window: UpdateWindow,
    /// Closing the window stops an in-flight download instead of installing
    /// the file after the user has walked away.
    cancel: Arc<AtomicBool>,
}

struct WindowsState {
    handle: Option<BackendHandle>,
    show_add: bool,
    show_progress: bool,
    show_done: bool,
    dark: bool,
    motion: bool,
    on_show_done: Option<Rc<dyn Fn(bool)>>,
    adds: HashMap<u64, AddState>,
    progress: HashMap<String, ProgressState>,
    progress_order: VecDeque<String>,
    done: HashMap<String, DoneState>,
    update: Option<UpdateState>,
    /// Gids seen on an earlier update. The first update after startup only
    /// fills this set, so restored downloads do not pop windows.
    known: HashSet<String>,
    /// Gids whose Done window has already been offered.
    completed: HashSet<String>,
    initialized: bool,
}

impl Default for WindowsState {
    fn default() -> Self {
        Self {
            handle: None,
            show_add: true,
            show_progress: true,
            show_done: true,
            dark: true,
            motion: true,
            on_show_done: None,
            adds: HashMap::new(),
            progress: HashMap::new(),
            progress_order: VecDeque::new(),
            done: HashMap::new(),
            update: None,
            known: HashSet::new(),
            completed: HashSet::new(),
            initialized: false,
        }
    }
}

thread_local! {
    static STATE: RefCell<WindowsState> = RefCell::new(WindowsState::default());
}

/// Called once after the settings and the worker handle are ready.
pub fn init(
    handle: Option<BackendHandle>,
    settings: &Settings,
    dark: bool,
    motion: bool,
    on_show_done: Rc<dyn Fn(bool)>,
) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.handle = handle;
        state.show_add = settings.show_add_window;
        state.show_progress = settings.show_progress_window;
        state.show_done = settings.show_done_window;
        state.dark = dark;
        state.motion = motion;
        state.on_show_done = Some(on_show_done);
    });
}

/// Follow saved settings changes without restarting the app.
pub fn configure(settings: &Settings, dark: bool, motion: bool) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.show_add = settings.show_add_window;
        state.show_progress = settings.show_progress_window;
        state.show_done = settings.show_done_window;
        state.dark = dark;
        state.motion = motion;
        for add in state.adds.values() {
            add.window.set_dark(dark);
            add.window.set_motion(motion);
        }
        for progress in state.progress.values() {
            progress.window.set_dark(dark);
            progress.window.set_motion(motion);
        }
        for done in state.done.values() {
            done.window.set_dark(dark);
            done.window.set_motion(motion);
        }
        if let Some(update) = &state.update {
            update.window.set_dark(dark);
            update.window.set_motion(motion);
        }
        if !state.show_progress {
            let gids: Vec<String> = state.progress.keys().cloned().collect();
            for gid in gids {
                close_progress(&mut state, &gid);
            }
        }
        if !state.show_done {
            let gids: Vec<String> = state.done.keys().cloned().collect();
            for gid in gids {
                close_done(&mut state, &gid, false);
            }
        }
    });
}

/// Open one Add window and start checking its link. Nothing is written until
/// the user presses Download or Download later. `target` decides whether the
/// window belongs to the main window or to the cursor's monitor (browser
/// handoff).
pub fn open_add(request: AddRequest, categories: Vec<CategoryRow>, target: platform::PopupTarget) {
    let handle = STATE.with(|state| state.borrow().handle.clone());
    let Some(handle) = handle else { return };
    let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
    let mut request = request;
    request.key = Some(key);

    let window = match AddWindow::new() {
        Ok(window) => window,
        Err(error) => {
            tracing::warn!(%error, "the Add window could not be created");
            return;
        }
    };
    let (dark, motion) = STATE.with(|state| {
        let state = state.borrow();
        (state.dark, state.motion)
    });
    window.set_dark(dark);
    window.set_motion(motion);
    window.set_categories(ModelRc::new(VecModel::from(categories.clone())));
    window.set_link(request.url.clone().into());
    window.set_checking(true);
    window.set_size_text("Checking…".into());
    window.set_resume_text("—".into());
    window.set_free_text("Checking…".into());
    window.set_space_error("".into());
    window.set_error("".into());
    window.set_exists(false);
    window.set_existing(0);

    let category_folders: Vec<(String, PathBuf)> = categories
        .iter()
        .map(|category| {
            (
                category.name.to_string(),
                PathBuf::from(category.folder.as_str()),
            )
        })
        .collect();
    let initial_name = request
        .filename
        .clone()
        .unwrap_or_else(|| model::name_from_url(&request.url));
    let initial_category = request.category.clone().unwrap_or_default();
    let initial_folder = request.folder.clone().unwrap_or_default();
    window.set_name(initial_name.clone().into());
    window.set_category(initial_category.clone().into());
    window.set_folder(initial_folder.display().to_string().into());

    wire_add_callbacks(&window, key);
    if let Err(error) = platform::show_popup(
        &window,
        target,
        platform::ADD_WINDOW_SIZE,
        platform::WindowFrame::Decorated,
    ) {
        tracing::warn!(%error, "the Add window could not be shown");
    }

    STATE.with(|state| {
        state.borrow_mut().adds.insert(
            key,
            AddState {
                window,
                request: request.clone(),
                prepared: None,
                category_folders,
                name: initial_name,
                category: initial_category,
                folder: initial_folder,
                folder_touched: false,
                existing: 0,
                submitting: false,
            },
        );
    });

    if !handle.prepare(key, request) {
        add_failed(key, crate::app::STARTUP_NOTICE);
    }
}

fn wire_add_callbacks(window: &AddWindow, key: u64) {
    window.on_name_edited(move |text| {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let Some(add) = state.adds.get_mut(&key) else {
                return;
            };
            add.name = text.to_string();
            add.request.filename = Some(add.name.clone());
            add.window.set_name(text.clone());
            add.window.set_error("".into());
            let exists = add.folder.join(&add.name).exists();
            add.window.set_exists(exists);
            if !exists {
                add.existing = 0;
                add.window.set_existing(0);
            }
        });
    });

    window.on_category_picked(move |name| {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let Some(add) = state.adds.get_mut(&key) else {
                return;
            };
            add.category = name.to_string();
            add.request.category = Some(add.category.clone());
            add.window.set_category(name.clone());
            if !add.folder_touched {
                if let Some((_, folder)) = add
                    .category_folders
                    .iter()
                    .find(|(category, _)| category == name.as_str())
                {
                    add.folder = folder.clone();
                    add.request.folder = Some(folder.clone());
                    add.request.write_folder = None;
                    add.window.set_folder(folder.display().to_string().into());
                    let exists = add.folder.join(&add.name).exists();
                    add.window.set_exists(exists);
                }
            }
        });
    });

    window.on_choose_folder(move || {
        let folder = platform::pick_folder();
        let Some(folder) = folder else { return };
        let handle = STATE.with(|state| state.borrow().handle.clone());
        let Some(handle) = handle else { return };
        let mut request = None;
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let Some(add) = state.adds.get_mut(&key) else {
                return;
            };
            add.folder = folder.clone();
            add.folder_touched = true;
            add.request.folder = Some(folder.clone());
            add.request.write_folder = Some(folder.clone());
            add.window.set_folder(folder.display().to_string().into());
            add.window.set_space_error("".into());
            add.window.set_error("".into());
            add.window.set_checking(true);
            add.window.set_size_text("Checking…".into());
            add.window.set_free_text("Checking…".into());
            let exists = add.folder.join(&add.name).exists();
            add.window.set_exists(exists);
            request = Some(add.request.clone());
        });
        if let Some(request) = request {
            if !handle.prepare(key, request) {
                add_failed(key, crate::app::STARTUP_NOTICE);
            }
        }
    });

    window.on_existing_picked(move |choice| {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            if let Some(add) = state.adds.get_mut(&key) {
                add.existing = choice;
                add.window.set_existing(choice);
            }
        });
    });

    window.on_download(move || submit_add(key, false));
    window.on_download_later(move || submit_add(key, true));
    window.on_cancel(move || close_add(Some(key)));

    let weak = window.as_weak();
    window.window().on_close_requested(move || {
        let _ = &weak;
        close_add(Some(key));
        slint::CloseRequestResponse::HideWindow
    });
}

fn submit_add(key: u64, paused: bool) {
    let handle = STATE.with(|state| state.borrow().handle.clone());
    let Some(handle) = handle else {
        add_failed(key, crate::app::STARTUP_NOTICE);
        return;
    };
    let mut request = None;
    let mut show_existing = None;
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let Some(add) = state.adds.get_mut(&key) else {
            return;
        };
        if add.submitting || add.name.trim().is_empty() {
            return;
        }
        if add.existing == 2 {
            show_existing = Some(add.folder.join(&add.name));
            return;
        }
        let mut built = add.request.clone();
        built.key = Some(key);
        built.filename = Some(add.name.clone());
        built.category = if add.category.is_empty() {
            None
        } else {
            Some(add.category.clone())
        };
        built.folder = Some(add.folder.clone());
        if add.folder_touched {
            built.write_folder = Some(add.folder.clone());
        }
        built.paused = paused;
        built.existing = if add.window.get_exists() {
            Some(match add.existing {
                1 => ExistingFile::Replace,
                _ => ExistingFile::Rename,
            })
        } else {
            None
        };
        add.submitting = true;
        add.window.set_checking(true);
        add.window.set_error("".into());
        request = Some(built);
    });
    if let Some(path) = show_existing {
        let _ = platform::show_in_folder(&path);
        close_add(Some(key));
        return;
    }
    let Some(request) = request else { return };
    if !handle.add(request) {
        add_failed(key, crate::app::STARTUP_NOTICE);
    }
}

/// Fill in the window once the worker has checked the link.
pub fn add_prepared(prepared: PreparedAdd) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let Some(add) = state.adds.get_mut(&prepared.key) else {
            return;
        };
        add.prepared = Some(prepared.clone());
        add.request = prepared.request.clone();
        add.category_folders = prepared.category_folders.clone();
        add.name = prepared.name.clone();
        add.category = prepared.category.clone();
        add.folder = prepared.folder.clone();
        add.folder_touched = false;
        add.submitting = false;
        add.window.set_name(prepared.name.clone().into());
        add.window.set_category(prepared.category.clone().into());
        add.window
            .set_folder(prepared.folder.display().to_string().into());
        add.window.set_size_text(
            if prepared.size == 0 {
                "Unknown".to_owned()
            } else {
                model::human_bytes(prepared.size)
            }
            .into(),
        );
        add.window
            .set_resume_text(if prepared.resume { "Yes" } else { "No" }.into());
        add.window.set_free_text(
            if prepared.free_read {
                format!("{} free", model::human_bytes(prepared.free))
            } else {
                "Couldn't check".to_owned()
            }
            .into(),
        );
        add.window.set_space_error(if prepared.space_ok {
            "".into()
        } else {
            prepared
                .space_message
                .clone()
                .unwrap_or_else(|| "There isn't enough free space for this file.".to_owned())
                .into()
        });
        add.window.set_error("".into());
        add.window.set_exists(prepared.exists);
        add.window.set_checking(false);
        add.window.set_existing(add.existing);
    });
}

/// The link could not be checked. Keep the window open for a correction.
pub fn add_failed(key: u64, message: &str) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let Some(add) = state.adds.get_mut(&key) else {
            return;
        };
        add.submitting = false;
        add.window.set_checking(false);
        add.window.set_error(message.into());
    });
}

/// The preflight refused the download after the user pressed Download.
pub fn add_space_error(key: u64, message: &str) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let Some(add) = state.adds.get_mut(&key) else {
            return;
        };
        add.submitting = false;
        add.window.set_checking(false);
        add.window.set_space_error(message.into());
    });
}

/// Close one Add window. Keyless adds (retry, folder change) have no window.
pub fn close_add(key: Option<u64>) {
    let Some(key) = key else { return };
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if let Some(add) = state.adds.remove(&key) {
            let _ = add.window.hide();
        }
    });
}

/// The first list after startup only marks what was already there. Restored
/// downloads must not pop a window, and a restored finished row must not
/// offer its Done window again.
fn seed_seen(downloads: &[Download]) -> (HashSet<String>, HashSet<String>) {
    let known = downloads
        .iter()
        .map(|download| download.gid.clone())
        .collect();
    let completed = downloads
        .iter()
        .filter(|download| download.state == State::Complete)
        .map(|download| download.gid.clone())
        .collect();
    (known, completed)
}

/// Gids whose windows close to make room for one more. The oldest closes
/// first; the download itself keeps running.
fn over_cap(order: &VecDeque<String>) -> Vec<String> {
    let excess = (order.len() + 1).saturating_sub(MAX_PROGRESS_WINDOWS);
    order.iter().take(excess).cloned().collect()
}

/// Mirror the newest download list into the open progress and done windows.
/// New gids open a window only after the first list has been seen, so a
/// restart never floods the screen with old downloads.
pub fn sync(downloads: &[Download], progress: &[f32]) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if !state.initialized {
            state.initialized = true;
            let (known, completed) = seed_seen(downloads);
            state.known = known;
            state.completed = completed;
            return;
        }

        let mut present = HashSet::new();
        for (download, value) in downloads.iter().zip(progress.iter()) {
            present.insert(download.gid.clone());
            let is_new = state.known.insert(download.gid.clone());
            if is_new && state.show_progress && download.state != State::Complete {
                open_progress(&mut state, download, *value);
            }
            if download.state == State::Complete && !state.completed.contains(&download.gid) {
                state.completed.insert(download.gid.clone());
                if let Some(progress) = state.progress.remove(&download.gid) {
                    state.progress_order.retain(|gid| gid != &download.gid);
                    let _ = progress.window.hide();
                    perform_when_finished(&progress, download);
                }
                if state.show_done {
                    open_done(&mut state, download);
                }
            }
            if let Some(open) = state.progress.get_mut(&download.gid) {
                open.path = download.path.clone();
                update_progress(&open.window, download, *value);
            }
        }

        // Drop windows and bookkeeping for rows that no longer exist.
        state.known.retain(|gid| present.contains(gid));
        state.completed.retain(|gid| present.contains(gid));
        let gone: Vec<String> = state
            .progress
            .keys()
            .filter(|gid| !present.contains(*gid))
            .cloned()
            .collect();
        for gid in gone {
            close_progress(&mut state, &gid);
        }
        let gone: Vec<String> = state
            .done
            .keys()
            .filter(|gid| !present.contains(*gid))
            .cloned()
            .collect();
        for gid in gone {
            close_done(&mut state, &gid, false);
        }
    });
}

fn open_progress(state: &mut WindowsState, download: &Download, progress: f32) {
    for gid in over_cap(&state.progress_order) {
        close_progress(state, &gid);
    }

    let window = match ProgressWindow::new() {
        Ok(window) => window,
        Err(error) => {
            tracing::warn!(%error, "the progress window could not be created");
            return;
        }
    };
    window.set_dark(state.dark);
    window.set_motion(state.motion);
    let gid = download.gid.clone();
    wire_progress_callbacks(&window, &gid);
    update_progress(&window, download, progress);
    if let Err(error) = platform::show_popup(
        &window,
        platform::PopupTarget::MainWindow,
        platform::PROGRESS_WINDOW_SIZE,
        platform::WindowFrame::Decorated,
    ) {
        tracing::warn!(%error, "the progress window could not be shown");
    }
    state.progress.insert(
        gid.clone(),
        ProgressState {
            window,
            when_finished: 0,
            path: download.path.clone(),
        },
    );
    state.progress_order.push_back(gid);
}

fn wire_progress_callbacks(window: &ProgressWindow, gid: &str) {
    let gid_for_toggle = gid.to_owned();
    window.on_toggle(move || {
        let handle = STATE.with(|state| state.borrow().handle.clone());
        if let Some(handle) = handle {
            handle.row_toggle(gid_for_toggle.clone());
        }
    });

    let gid_for_cancel = gid.to_owned();
    window.on_cancel(move || {
        let handle = STATE.with(|state| state.borrow().handle.clone());
        if let Some(handle) = handle {
            handle.row_remove(gid_for_cancel.clone(), true);
        }
        STATE.with(|state| close_progress(&mut state.borrow_mut(), &gid_for_cancel));
    });

    let gid_for_hide = gid.to_owned();
    window.on_hide_window(move || {
        STATE.with(|state| close_progress(&mut state.borrow_mut(), &gid_for_hide));
    });

    let gid_for_limit = gid.to_owned();
    window.on_limit_committed(move |text| {
        let text = text.trim();
        let bytes = if text.is_empty() {
            0
        } else {
            match text.parse::<f64>() {
                Ok(value) if value.is_finite() && value >= 0.0 => {
                    (value * 1024.0 * 1024.0).round() as u64
                }
                _ => return,
            }
        };
        let handle = STATE.with(|state| state.borrow().handle.clone());
        if let Some(handle) = handle {
            handle.row_speed_limit(gid_for_limit.clone(), bytes);
        }
    });

    let gid_for_when = gid.to_owned();
    window.on_when_finished_picked(move |choice| {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            if let Some(open) = state.progress.get_mut(&gid_for_when) {
                open.when_finished = choice;
                open.window.set_when_finished(choice);
            }
        });
    });

    window.window().on_close_requested({
        let gid = gid.to_owned();
        move || {
            STATE.with(|state| close_progress(&mut state.borrow_mut(), &gid));
            slint::CloseRequestResponse::HideWindow
        }
    });
}

fn update_progress(window: &ProgressWindow, download: &Download, progress: f32) {
    window.set_name(download.name.clone().into());
    window.set_link(download.url.clone().into());
    window.set_status(download.state.label().into());
    window.set_state(download.state_code());
    window.set_size_text(
        if download.total == 0 {
            "Unknown".to_owned()
        } else {
            model::human_bytes(download.total)
        }
        .into(),
    );
    window.set_downloaded_text(model::human_bytes(download.completed).into());
    window.set_speed_text(download.speed_text().into());
    window.set_time_text(
        if download.eta_text().is_empty() {
            "—".to_owned()
        } else {
            download.eta_text()
        }
        .into(),
    );
    window.set_progress(progress);
    window.set_percent(download.percent_text().into());
    window.set_parts(ModelRc::new(VecModel::from(parts_for(
        progress,
        download.connections,
    ))));
    window.set_error(
        if matches!(download.state, State::Failed | State::Retrying) {
            model::failure_reason(download.error_code)
        } else {
            ""
        }
        .into(),
    );
    window.set_stop_reason(
        if download.state == State::Stopped {
            download.stop_reason()
        } else {
            String::new()
        }
        .into(),
    );
}

/// Split the overall progress into one bar per active connection. Aria2 does
/// not report per-connection ranges, so the bars show the file's pieces
/// filling in order, which is how a segmented download looks.
fn parts_for(progress: f32, connections: usize) -> Vec<f32> {
    if connections == 0 {
        return Vec::new();
    }
    let count = connections.clamp(1, 16);
    let scaled = progress.clamp(0.0, 1.0) * count as f32;
    (0..count)
        .map(|index| (scaled - index as f32).clamp(0.0, 1.0))
        .collect()
}

fn close_progress(state: &mut WindowsState, gid: &str) {
    if let Some(open) = state.progress.remove(gid) {
        let _ = open.window.hide();
    }
    state.progress_order.retain(|open| open != gid);
}

fn open_done(state: &mut WindowsState, download: &Download) {
    while state.done.len() >= MAX_DONE_WINDOWS {
        if let Some(oldest) = state.done.keys().next().cloned() {
            close_done(state, &oldest, false);
        } else {
            break;
        }
    }
    let window = match DoneWindow::new() {
        Ok(window) => window,
        Err(error) => {
            tracing::warn!(%error, "the finished window could not be created");
            return;
        }
    };
    window.set_dark(state.dark);
    window.set_motion(state.motion);
    window.set_name(download.name.clone().into());
    window.set_size_text(model::human_bytes(download.total.max(download.completed)).into());
    window.set_folder(download.folder.clone().unwrap_or_default().into());

    let gid = download.gid.clone();
    wire_done_callbacks(
        &window,
        &gid,
        download.path.clone(),
        download.folder.clone(),
    );
    if let Err(error) = platform::show_popup(
        &window,
        platform::PopupTarget::MainWindow,
        platform::DONE_WINDOW_SIZE,
        platform::WindowFrame::Decorated,
    ) {
        tracing::warn!(%error, "the finished window could not be shown");
    }
    state.done.insert(
        gid,
        DoneState {
            window,
            dont_show: false,
        },
    );
}

fn wire_done_callbacks(
    window: &DoneWindow,
    gid: &str,
    path: Option<String>,
    folder: Option<String>,
) {
    let open_path = path.clone();
    let gid_for_open = gid.to_owned();
    window.on_open(move || {
        if let Some(path) = open_path.as_deref() {
            let _ = platform::open_path(std::path::Path::new(path));
        }
        close_done_saved(&gid_for_open);
    });

    let show_path = path.clone();
    let gid_for_folder = gid.to_owned();
    window.on_open_folder(move || {
        if let Some(path) = show_path.as_deref() {
            let _ = platform::show_in_folder(std::path::Path::new(path));
        } else if let Some(folder) = folder.as_deref() {
            let _ = platform::open_path(std::path::Path::new(folder));
        }
        close_done_saved(&gid_for_folder);
    });

    let gid_for_close = gid.to_owned();
    window.on_close_window(move || {
        close_done_saved(&gid_for_close);
    });

    let gid_for_toggle = gid.to_owned();
    window.on_dont_show_changed(move |value| {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            if let Some(done) = state.done.get_mut(&gid_for_toggle) {
                done.dont_show = value;
            }
        });
    });

    window.window().on_close_requested({
        let gid = gid.to_owned();
        move || {
            close_done_saved(&gid);
            slint::CloseRequestResponse::HideWindow
        }
    });
}

/// Close a Done window using the checkbox state the user last saw.
fn close_done_saved(gid: &str) {
    let dont_show = STATE.with(|state| {
        state
            .borrow()
            .done
            .get(gid)
            .map(|done| done.dont_show)
            .unwrap_or(false)
    });
    STATE.with(|state| close_done(&mut state.borrow_mut(), gid, dont_show));
}

fn close_done(state: &mut WindowsState, gid: &str, dont_show: bool) {
    let Some(done) = state.done.remove(gid) else {
        return;
    };
    let _ = done.window.hide();
    if dont_show {
        if let Some(callback) = state.on_show_done.clone() {
            callback(false);
        }
    }
}

/// Open the single update prompt. Returns the window and the flag that stops
/// a download if the user closes it. `portable` keeps the prompt from offering
/// an install over a copy that runs from its own folder.
pub fn open_update(
    release: &Release,
    dark: bool,
    motion: bool,
    portable: bool,
) -> Option<(slint::Weak<UpdateWindow>, Arc<AtomicBool>)> {
    close_update();
    let window = match UpdateWindow::new() {
        Ok(window) => window,
        Err(error) => {
            tracing::warn!(%error, "the update window could not be created");
            return None;
        }
    };
    window.set_dark(dark);
    window.set_motion(motion);
    window.set_current_version(env!("CARGO_PKG_VERSION").into());
    window.set_new_version(release.version.clone().into());
    window.set_notes(ModelRc::new(VecModel::from(
        release
            .notes
            .iter()
            .map(|note| slint::SharedString::from(note.as_str()))
            .collect::<Vec<_>>(),
    )));
    window.set_portable(portable);
    window.set_phase(0);
    window.set_progress(0.0);
    window.set_percent("0%".into());
    window.set_status("".into());
    window.set_tone(0);
    window.set_notes_pinned(false);

    let weak_close = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(window) = weak_close.upgrade() {
            window.invoke_dismissed();
        }
        close_update();
        slint::CloseRequestResponse::HideWindow
    });

    if let Err(error) = platform::show_popup(
        &window,
        platform::PopupTarget::MainWindow,
        platform::UPDATE_WINDOW_SIZE,
        platform::WindowFrame::Decorated,
    ) {
        tracing::warn!(%error, "the update window could not be shown");
        return None;
    }

    let cancel = Arc::new(AtomicBool::new(false));
    let weak = window.as_weak();
    STATE.with(|state| {
        state.borrow_mut().update = Some(UpdateState {
            window,
            cancel: cancel.clone(),
        });
    });
    Some((weak, cancel))
}

/// Close the prompt. Any in-flight download sees the flag and removes its
/// partial file instead of quitting the app later.
pub fn close_update() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if let Some(update) = state.update.take() {
            update.cancel.store(true, Ordering::Relaxed);
            let _ = update.window.hide();
        }
    });
}

#[cfg(debug_assertions)]
pub fn preview_update(
    dark: bool,
    motion: bool,
    pinned_notes: bool,
) -> Option<slint::Weak<UpdateWindow>> {
    let release = Release {
        version: "0.9.0-alpha".into(),
        release_url: "https://github.com/prantosmss/night-downloader/releases".into(),
        installer_url: "https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe".into(),
        installer_size: 9911494,
        installer_sha256: "0".repeat(64),
        notes: vec![
            "Chrome now hands its downloads to Night Downloader without leaving an extra copy behind."
                .into(),
            "The settings list scrolls with the wheel, the scrollbar and the arrow keys."
                .into(),
            "A stopped download explains why it stopped and only offers Resume when the drive has room again."
                .into(),
            "The Add window shows the free space on the chosen drive before anything is written."
                .into(),
            "The tray menu remembers the last window place when the app reopens."
                .into(),
            "Small fixes to the installer, the browser add-on and the update check."
                .into(),
        ],
    };
    let (weak, _) = open_update(&release, dark, motion, false)?;
    if let Some(window) = weak.upgrade() {
        window.set_notes_pinned(pinned_notes);
    }
    Some(weak)
}

/// Debug-only handle for the screenshot pipeline. The update prompt is its own
/// window, so the capture hook needs a way to reach it.
#[cfg(all(debug_assertions, feature = "screenshots"))]
pub fn update_weak() -> Option<slint::Weak<UpdateWindow>> {
    STATE.with(|state| {
        state
            .borrow()
            .update
            .as_ref()
            .map(|update| update.window.as_weak())
    })
}

fn perform_when_finished(progress: &ProgressState, download: &Download) {
    let path = download.path.as_deref().or(progress.path.as_deref());
    match progress.when_finished {
        1 => {
            if let Some(path) = path {
                let _ = platform::open_path(std::path::Path::new(path));
            }
        }
        2 => {
            if let Some(path) = path {
                let _ = platform::show_in_folder(std::path::Path::new(path));
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Screenshot-only sample windows. Compiled in debug builds only.

#[cfg(debug_assertions)]
pub fn preview_add(dark: bool, motion: bool) -> Option<AddWindow> {
    let window = AddWindow::new().ok()?;
    window.set_dark(dark);
    window.set_motion(motion);
    window.set_link("https://example.com/video/সিনেমা-নতুন-ফাইল.mkv".into());
    window.set_name("সিনেমা-নতুন-ফাইল.mkv".into());
    window.set_category("Video".into());
    window.set_categories(ModelRc::new(VecModel::from(vec![
        CategoryRow {
            name: "Documents".into(),
            folder: "C:\\Users\\You\\Downloads\\Night Downloader\\Documents".into(),
            count: 0,
        },
        CategoryRow {
            name: "Music".into(),
            folder: "C:\\Users\\You\\Downloads\\Night Downloader\\Music".into(),
            count: 0,
        },
        CategoryRow {
            name: "Video".into(),
            folder: "C:\\Users\\You\\Downloads\\Night Downloader\\Video".into(),
            count: 0,
        },
        CategoryRow {
            name: "Images".into(),
            folder: "C:\\Users\\You\\Downloads\\Night Downloader\\Images".into(),
            count: 0,
        },
        CategoryRow {
            name: "Compressed".into(),
            folder: "C:\\Users\\You\\Downloads\\Night Downloader\\Compressed".into(),
            count: 0,
        },
        CategoryRow {
            name: "Programs".into(),
            folder: "C:\\Users\\You\\Downloads\\Night Downloader\\Programs".into(),
            count: 0,
        },
        CategoryRow {
            name: "Games".into(),
            folder: "C:\\Users\\You\\Downloads\\Night Downloader\\Games".into(),
            count: 0,
        },
        CategoryRow {
            name: "Other".into(),
            folder: "C:\\Users\\You\\Downloads\\Night Downloader".into(),
            count: 0,
        },
    ])));
    window.set_folder("C:\\Users\\You\\Downloads\\Night Downloader\\Video".into());
    window.set_size_text("1.4 GB".into());
    window.set_resume_text("Yes".into());
    window.set_free_text("37 GB free".into());
    window.set_space_error("".into());
    window.set_error("".into());
    window.set_checking(false);
    window.set_exists(false);
    window.set_existing(0);
    platform::show_popup(
        &window,
        platform::PopupTarget::MainWindow,
        platform::ADD_WINDOW_SIZE,
        platform::WindowFrame::Decorated,
    )
    .ok()?;
    Some(window)
}

#[cfg(debug_assertions)]
pub fn preview_progress(dark: bool, motion: bool) {
    let Some(window) = ProgressWindow::new().ok() else {
        return;
    };
    window.set_dark(dark);
    window.set_motion(motion);
    window.set_name("সিনেমা-নতুন-ফাইল.mkv".into());
    window.set_link("https://example.com/video/সিনেমা-নতুন-ফাইল.mkv".into());
    window.set_status("Downloading".into());
    window.set_state(1);
    window.set_size_text("1.4 GB".into());
    window.set_downloaded_text("612 MB".into());
    window.set_speed_text("18.4 MB/s".into());
    window.set_time_text("44 s left".into());
    window.set_progress(0.43);
    window.set_percent("43%".into());
    window.set_parts(ModelRc::new(VecModel::from(vec![
        1.0, 1.0, 0.7, 0.4, 0.2, 0.0,
    ])));
    window.set_error("".into());
    window.set_limit("".into());
    window.set_when_finished(0);
    let _ = platform::show_popup(
        &window,
        platform::PopupTarget::MainWindow,
        platform::PROGRESS_WINDOW_SIZE,
        platform::WindowFrame::Decorated,
    );
    std::mem::forget(window);
}

#[cfg(debug_assertions)]
pub fn preview_done(dark: bool, motion: bool) {
    let Some(window) = DoneWindow::new().ok() else {
        return;
    };
    window.set_dark(dark);
    window.set_motion(motion);
    window.set_name("সিনেমা-নতুন-ফাইল.mkv".into());
    window.set_size_text("1.4 GB".into());
    window.set_folder("C:\\Users\\You\\Downloads\\Night Downloader\\Video".into());
    window.set_dont_show(false);
    let _ = platform::show_popup(
        &window,
        platform::PopupTarget::MainWindow,
        platform::DONE_WINDOW_SIZE,
        platform::WindowFrame::Decorated,
    );
    std::mem::forget(window);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_fill_from_the_start_and_never_pass_one() {
        assert_eq!(parts_for(0.0, 0), Vec::<f32>::new());
        assert_eq!(parts_for(0.0, 4), vec![0.0, 0.0, 0.0, 0.0]);
        assert_eq!(parts_for(0.25, 4), vec![1.0, 0.0, 0.0, 0.0]);
        assert_eq!(parts_for(0.5, 4), vec![1.0, 1.0, 0.0, 0.0]);
        assert_eq!(parts_for(0.75, 4), vec![1.0, 1.0, 1.0, 0.0]);
        assert_eq!(parts_for(1.0, 4), vec![1.0, 1.0, 1.0, 1.0]);
        assert!(parts_for(2.0, 3).iter().all(|part| *part == 1.0));
    }

    #[test]
    fn parts_are_capped_so_a_busy_download_stays_readable() {
        assert_eq!(parts_for(0.5, 1).len(), 1);
        assert_eq!(parts_for(0.5, 16).len(), 16);
        assert_eq!(parts_for(0.5, 99).len(), 16);
    }

    #[test]
    fn the_first_list_only_marks_restored_rows_as_seen() {
        let mut active = Download::new("a".into(), "a.bin".into(), "Other");
        active.state = State::Downloading;
        let mut finished = Download::new("b".into(), "b.bin".into(), "Other");
        finished.state = State::Complete;

        let (known, completed) = seed_seen(&[active, finished]);
        assert_eq!(known.len(), 2);
        assert!(known.contains("a"));
        assert!(known.contains("b"));
        assert_eq!(completed.len(), 1);
        assert!(completed.contains("b"));
    }

    #[test]
    fn opening_a_ninth_progress_window_closes_the_oldest() {
        let seven: VecDeque<String> = (0..7).map(|index| format!("g{index}")).collect();
        assert!(over_cap(&seven).is_empty());

        let eight: VecDeque<String> = (0..8).map(|index| format!("g{index}")).collect();
        assert_eq!(over_cap(&eight), vec!["g0"]);

        let ten: VecDeque<String> = (0..10).map(|index| format!("g{index}")).collect();
        assert_eq!(over_cap(&ten), vec!["g0", "g1", "g2"]);
    }
}
