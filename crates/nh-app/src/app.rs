//! Wires the window to the download component and keeps the list fresh.
//!
//! All engine and network work happens on the async runtime. The UI is only
//! touched from the event loop through [`UiUpdater`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use futures_util::future::join_all;
use serde_json::{json, Map, Value};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;
use tokio::time::MissedTickBehavior;
use tracing::{debug, info, warn};

use slint::{ComponentHandle, Model};

use crate::disk::{self, DiskPolicy, SpaceRequest, SpaceSource, SystemSpace};
use crate::engine::{self, Engine, EngineConfig};
use crate::model::{self, Download, State};
use crate::platform;
use crate::rpc::{Notification, RpcClient};
use crate::settings::{self, OptionDef, Settings};

/// Shown when the download component could not be started or found.
pub const STARTUP_NOTICE: &str =
    "Downloads aren't available right now. Close NH Downloader and open it again.";
const ADD_FAILED: &str = "That link couldn't be added. Check it and try again.";
const ACTION_FAILED: &str = "That action didn't work. Try again in a moment.";
const SETTINGS_FAILED: &str = "Some settings couldn't be applied. Try again.";
const RETRY_FAILED: &str = "This download can't be tried again. Add the link again.";
const OPEN_FAILED: &str = "That file couldn't be opened. It may have been moved.";
const FOLDER_FAILED: &str = "That folder couldn't be opened. The file may have been moved.";
const NOT_READY: &str = "This download isn't ready to open yet.";
const LIST_LOST: &str = "The download list stopped updating · reopen NH Downloader to reconnect.";
const HEARTBEAT_NOTICE: &str = "Downloads aren't responding. Trying to reconnect…";
const MOVE_FAILED: &str =
    "The finished file couldn't be moved to its folder. It is still in the unfinished-files folder.";
const PAUSE_FIRST: &str = "Pause this download before changing its folder.";
const SPACE_UNKNOWN: &str =
    "We couldn't check the free space on this drive. Choose another folder or try again.";
const DRIVE_UNAVAILABLE: &str = "Drive not available";

const POLL_INTERVAL: Duration = Duration::from_millis(500);
const START_ATTEMPTS: usize = 3;
const READY_TIMEOUT: Duration = Duration::from_secs(8);
const SHORT_CALL: Duration = Duration::from_secs(2);
const REFRESH_CALL: Duration = Duration::from_millis(1500);
const PROBE_POLL: Duration = Duration::from_millis(150);
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
const PAUSE_TIMEOUT: Duration = Duration::from_secs(2);
/// The inner call gets a longer deadline than the confirmation window, so the
/// outer timeout is what decides "the process did not answer".
const PAUSE_CALL: Duration = Duration::from_secs(5);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(10);
/// Newest rows kept in the small popup. The main window still shows them all.
const QUICK_ROWS: usize = 8;

/// What to do when the chosen file name is already on disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExistingFile {
    /// Keep the existing file and save this one beside it.
    #[default]
    Rename,
    /// Overwrite the existing file.
    Replace,
}

/// A link handed to the app, either by the Add dialog or by the browser helper.
#[derive(Clone, Default)]
pub struct AddRequest {
    pub url: String,
    /// None means pick a folder from the file type.
    pub category: Option<String>,
    pub filename: Option<String>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    /// One Cookie header value, already joined with "; ".
    pub cookies: Option<String>,
    pub headers: Vec<(String, String)>,
    /// Folder the user chose for this download. None uses the category folder.
    pub folder: Option<PathBuf>,
    /// Folder where bytes are written when the user picked it explicitly.
    /// None uses the unfinished-files setting, then the finished folder.
    pub write_folder: Option<PathBuf>,
    /// A size learned from an earlier attempt, so a retry or a folder change
    /// does not probe the website again.
    pub size: Option<u64>,
    /// Bytes already on disk for a retried or moved download.
    pub completed: u64,
    /// Row that this add replaces, so a moved or retried download does not
    /// leave a duplicate behind.
    pub replace_gid: Option<String>,
    /// The Add window waiting for this request, when there is one.
    pub key: Option<u64>,
    /// Add the download but leave it paused.
    pub paused: bool,
    /// What to do when the file name already exists. None keeps the saved
    /// default, which is what retries and folder changes want.
    pub existing: Option<ExistingFile>,
}

// Cookies and signed headers are credentials, so they never appear in a log
// line even if a request is formatted for diagnostics.
impl std::fmt::Debug for AddRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AddRequest")
            .field("url", &self.url)
            .field("category", &self.category)
            .field("filename", &self.filename)
            .field("has_referrer", &self.referrer.is_some())
            .field("has_user_agent", &self.user_agent.is_some())
            .field("has_cookies", &self.cookies.is_some())
            .field("header_count", &self.headers.len())
            .field("folder", &self.folder)
            .field("write_folder", &self.write_folder)
            .field("size", &self.size)
            .field("completed", &self.completed)
            .field("replace_gid", &self.replace_gid)
            .field("key", &self.key)
            .field("paused", &self.paused)
            .field("existing", &self.existing)
            .finish()
    }
}

/// Everything the Add window shows after the link has been checked. The
/// original request is kept so the user's choices can be applied on submit.
#[derive(Clone)]
pub struct PreparedAdd {
    pub key: u64,
    pub request: AddRequest,
    pub name: String,
    pub category: String,
    pub folder: PathBuf,
    /// Friendly category names and their folders, so changing the category
    /// can move the save folder with it.
    pub category_folders: Vec<(String, PathBuf)>,
    pub size: u64,
    /// True when the website reported a size, which is what makes a resume
    /// possible.
    pub resume: bool,
    pub free: u64,
    /// False when the drive could not be read.
    pub free_read: bool,
    /// False when the drive cannot hold the file; the window shows why.
    pub space_ok: bool,
    pub space_message: Option<String>,
    /// True when the chosen name is already on disk.
    pub exists: bool,
}

/// What happened when a link was handed to the worker.
pub enum AddOutcome {
    Added(Box<Download>),
    /// The download was not started because the drive is too full.
    NeedsSpace {
        message: String,
    },
}

/// A browser handoff waiting for the user to confirm it in the Add dialog.
/// The worker parks the request here and the UI callback picks it up, so the
/// signed-in details survive the round trip through the popup.
pub type PendingAdd = std::sync::Arc<std::sync::Mutex<Option<AddRequest>>>;

/// A link whose drive is too full, waiting for the user to choose another
/// folder. The Add dialog is already closed, so the details are parked here
/// until the folder dialog is answered.
pub type PendingSpace = std::sync::Arc<std::sync::Mutex<Option<AddRequest>>>;

/// A running app backend. Dropping it stops the background worker and the
/// download process it owns.
pub struct Backend {
    pub handle: BackendHandle,
}

/// Cheap handle used by UI callbacks.
#[derive(Clone)]
pub struct BackendHandle {
    commands: UnboundedSender<Command>,
}

impl BackendHandle {
    /// Queue a link for download. Returns false when the worker is gone.
    pub fn add(&self, request: AddRequest) -> bool {
        self.commands.send(Command::Add { request }).is_ok()
    }

    /// Check a link for the Add window without starting anything.
    pub fn prepare(&self, key: u64, request: AddRequest) -> bool {
        self.commands
            .send(Command::Prepare { key, request })
            .is_ok()
    }

    /// Hand a link over as if the browser add-on had sent it.
    #[cfg(debug_assertions)]
    pub fn browser_add(&self, request: AddRequest) -> bool {
        self.commands.send(Command::BrowserAdd(request)).is_ok()
    }

    pub fn apply_settings(&self, settings: Settings) -> bool {
        self.commands
            .send(Command::ApplySettings(Box::new(settings)))
            .is_ok()
    }

    pub fn row_toggle(&self, gid: String) -> bool {
        self.commands.send(Command::RowToggle(gid)).is_ok()
    }

    pub fn row_resume(&self, gid: String) -> bool {
        self.commands.send(Command::RowResume(gid)).is_ok()
    }

    pub fn row_retry(&self, gid: String) -> bool {
        self.commands.send(Command::RowRetry(gid)).is_ok()
    }

    pub fn row_move(&self, gid: String, folder: PathBuf) -> bool {
        self.commands.send(Command::RowMove { gid, folder }).is_ok()
    }

    pub fn discard_info(&self, gid: String) -> bool {
        self.commands.send(Command::DiscardInfo(gid)).is_ok()
    }

    pub fn row_discard(&self, gid: String) -> bool {
        self.commands.send(Command::RowDiscard(gid)).is_ok()
    }

    pub fn row_remove(&self, gid: String, delete_file: bool) -> bool {
        self.commands
            .send(Command::RowRemove { gid, delete_file })
            .is_ok()
    }

    pub fn row_open(&self, gid: String) -> bool {
        self.commands.send(Command::RowOpen(gid)).is_ok()
    }

    pub fn row_show_in_folder(&self, gid: String) -> bool {
        self.commands.send(Command::RowShowInFolder(gid)).is_ok()
    }

    /// Change one download's speed limit. Zero means no limit.
    pub fn row_speed_limit(&self, gid: String, bytes_per_second: u64) -> bool {
        self.commands
            .send(Command::RowSpeedLimit {
                gid,
                bytes_per_second,
            })
            .is_ok()
    }

    pub fn pause_all(&self) -> bool {
        self.commands.send(Command::PauseAll).is_ok()
    }

    pub fn resume_all(&self) -> bool {
        self.commands.send(Command::ResumeAll).is_ok()
    }

    pub fn set_visible(&self, visible: bool) -> bool {
        self.commands.send(Command::Visible(visible)).is_ok()
    }

    pub fn filter(&self, category: Option<String>) -> bool {
        self.commands.send(Command::Filter(category)).is_ok()
    }
}

/// One open control channel and the process that serves it.
struct Session {
    engine: Engine,
    client: RpcClient,
}

/// Owns the download process so the worker can restart it without losing the
/// list or the settings. The process is inside a kill-on-close group, so a
/// crash of the app still takes it down.
struct EngineHost {
    binary: PathBuf,
    download_dir: PathBuf,
    session_file: PathBuf,
    log_file: PathBuf,
    pid_file: PathBuf,
    max_concurrent: usize,
    extra_args: Vec<(String, String)>,
    resume: bool,
    commands: UnboundedSender<Command>,
    session: Option<Session>,
}

impl EngineHost {
    fn config(&self) -> Result<EngineConfig> {
        Ok(EngineConfig {
            binary: self.binary.clone(),
            port: engine::free_local_port()?,
            secret: engine::generate_secret(),
            download_dir: self.download_dir.clone(),
            session_file: self.session_file.clone(),
            log_file: self.log_file.clone(),
            pid_file: self.pid_file.clone(),
            resume: self.resume,
            max_concurrent: self.max_concurrent,
            extra_args: self.extra_args.clone(),
        })
    }

    async fn open(&mut self) -> Result<()> {
        let config = self.config()?;
        let session = open_session(config, &self.commands).await?;
        self.session = Some(session);
        Ok(())
    }

    async fn restart(&mut self, hard: bool) -> Result<()> {
        if let Some(session) = self.session.take() {
            if hard {
                session.engine.kill().await;
            } else {
                session.engine.stop().await;
            }
        }
        self.open().await
    }

    async fn stop(&mut self) {
        let Some(session) = self.session.take() else {
            return;
        };
        let _ = session
            .client
            .call_timeout("aria2.saveSession", Vec::new(), SHORT_CALL)
            .await;
        let _ = session
            .client
            .call_timeout("aria2.shutdown", Vec::new(), SHORT_CALL)
            .await;
        session.engine.stop().await;
    }

    fn client(&self) -> Result<&RpcClient> {
        self.session
            .as_ref()
            .map(|session| &session.client)
            .context("downloads are unavailable")
    }

    fn session_dead(&mut self) -> bool {
        match self.session.as_mut() {
            Some(session) => match session.engine.try_wait() {
                Ok(Some(_)) | Err(_) => true,
                Ok(None) => false,
            },
            None => true,
        }
    }
}

/// Start the engine, connect, and launch the background update worker.
pub async fn start(
    ui: slint::Weak<crate::AppWindow>,
    quick: slint::Weak<crate::QuickWindow>,
    settings: Settings,
    schema: Vec<OptionDef>,
    pending_add: PendingAdd,
    pending_space: PendingSpace,
) -> Result<Backend> {
    let data_dir = platform::data_dir();
    let download_dir = settings.folder_for("Other");
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("creating {}", data_dir.display()))?;
    std::fs::create_dir_all(&download_dir)
        .with_context(|| format!("creating {}", download_dir.display()))?;

    let binary = platform::engine_binary()?;
    let (command_tx, command_rx) = mpsc::unbounded_channel();
    let max_concurrent = settings::find(&schema, "max-concurrent-downloads")
        .and_then(|def| settings.value(def).parse::<usize>().ok())
        .unwrap_or(5);
    let mut host = EngineHost {
        binary,
        download_dir,
        session_file: data_dir.join("session.txt"),
        log_file: data_dir.join("engine.log"),
        pid_file: data_dir.join("engine.pid"),
        max_concurrent,
        extra_args: settings.restart_options(&schema),
        resume: true,
        commands: command_tx.clone(),
        session: None,
    };

    let mut last_error = None;
    for attempt in 1..=START_ATTEMPTS {
        match host.open().await {
            Ok(()) => break,
            Err(error) => {
                warn!(attempt, %error, "download component did not become ready");
                last_error = Some(error);
            }
        }
    }
    if host.session.is_none() {
        return Err(
            last_error.unwrap_or_else(|| anyhow::anyhow!("the download component did not start"))
        );
    }

    let mut downloads = match host.client() {
        Ok(client) => restore_downloads(client, &settings).await,
        Err(_) => Vec::new(),
    };
    reconcile_downloads(&mut downloads).await;

    let updater = UiUpdater::new(ui, quick, pending_add, pending_space, command_tx.clone());
    tokio::spawn(run_worker(
        host, updater, command_rx, settings, schema, downloads,
    ));

    let token = engine::generate_secret();
    if let Err(error) = write_host_token(&token) {
        warn!(%error, "the browser helper token could not be written");
    }
    crate::ipc::start(command_tx.clone(), token);
    Ok(Backend {
        handle: BackendHandle {
            commands: command_tx,
        },
    })
}

impl Backend {
    /// Ask the worker to save the unfinished list first, then stop the engine.
    pub async fn shutdown(self) {
        let (reply, answer) = oneshot::channel();
        if self.handle.commands.send(Command::Shutdown(reply)).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(6), answer).await;
        }
        let _ = std::fs::remove_file(platform::host_token_path());
    }
}

fn write_host_token(token: &str) -> Result<()> {
    let path = platform::host_token_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, token)?;
    Ok(())
}

async fn open_session(
    config: EngineConfig,
    commands: &UnboundedSender<Command>,
) -> Result<Session> {
    let mut engine = Engine::spawn(&config)?;
    let (notification_tx, notification_rx) = mpsc::unbounded_channel();
    let client = match wait_until_ready(
        &mut engine,
        config.port,
        config.secret.clone(),
        notification_tx,
    )
    .await
    {
        Ok(client) => client,
        Err(error) => {
            engine.stop().await;
            return Err(error);
        }
    };
    tokio::spawn(forward_notifications(notification_rx, commands.clone()));
    Ok(Session { engine, client })
}

async fn wait_until_ready(
    engine: &mut Engine,
    port: u16,
    secret: String,
    notifications: UnboundedSender<Notification>,
) -> Result<RpcClient> {
    let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
    loop {
        if let Some(status) = engine
            .try_wait()
            .context("checking the download component")?
        {
            bail!("the download component stopped during startup ({status})");
        }
        match RpcClient::connect(port, secret.clone(), notifications.clone()).await {
            Ok(client) => match client
                .call_timeout("aria2.getVersion", Vec::new(), SHORT_CALL)
                .await
            {
                Ok(_) => return Ok(client),
                Err(error) => debug!(%error, "control channel is not ready yet"),
            },
            Err(error) => debug!(%error, "control channel is not open yet"),
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("the control channel did not become ready in time");
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// Read downloads saved by an earlier run.
async fn restore_downloads(client: &RpcClient, settings: &Settings) -> Vec<Download> {
    let keys = json!([
        "gid",
        "status",
        "totalLength",
        "completedLength",
        "downloadSpeed",
        "errorCode",
        "dir",
        "files",
        "connections"
    ]);
    let calls = [
        ("aria2.tellActive", vec![keys.clone()]),
        (
            "aria2.tellWaiting",
            vec![json!(0), json!(1000), keys.clone()],
        ),
        ("aria2.tellStopped", vec![json!(0), json!(1000), keys]),
    ];
    let mut downloads = Vec::new();
    let mut seen = Vec::new();
    for (method, params) in calls {
        match client.call_timeout(method, params, SHORT_CALL).await {
            Ok(value) => {
                let Some(entries) = value.as_array() else {
                    continue;
                };
                for entry in entries {
                    let Some(gid) = entry.get("gid").and_then(Value::as_str) else {
                        continue;
                    };
                    if seen.iter().any(|seen| seen == gid) {
                        continue;
                    }
                    if entry.get("status").and_then(Value::as_str) == Some("removed") {
                        continue;
                    }
                    seen.push(gid.to_owned());
                    let name = status_name(entry).unwrap_or_else(|| "download".to_owned());
                    let category = category_for_path(settings, entry);
                    let mut download = Download::new(gid.to_owned(), name, category);
                    let dir = entry.get("dir").and_then(Value::as_str);
                    let (finished, write) = restored_folders(settings, &download.category, dir);
                    download.folder = Some(finished.display().to_string());
                    download.write_folder = write.map(|path| path.display().to_string());
                    apply_status(&mut download, entry);
                    downloads.push(download);
                }
            }
            Err(error) => debug!(%error, method, "could not read the saved list"),
        }
    }
    if !downloads.is_empty() {
        info!(count = downloads.len(), "downloads restored");
    }
    downloads
}

/// Where a restored row finishes and where it is writing. The engine only
/// remembers the folder it writes to, so a file in an explicit folder keeps
/// that folder; only bytes in the separate unfinished-files folder move back
/// to their category folder when they finish.
fn restored_folders(
    settings: &Settings,
    category: &str,
    dir: Option<&str>,
) -> (PathBuf, Option<PathBuf>) {
    let category_folder = settings.folder_for(category);
    let write = dir.filter(|dir| !dir.is_empty()).map(PathBuf::from);
    let finished = match &write {
        Some(dir) if settings.partial_folder == *dir => category_folder,
        Some(dir) => dir.clone(),
        None => category_folder,
    };
    let write = write.filter(|dir| *dir != finished);
    (finished, write)
}

/// A file left without its resume marker cannot continue; the row must offer
/// "Start over" instead of pretending it can resume.
fn needs_start_over(has_partial: bool, has_control: bool) -> bool {
    has_partial && !has_control
}

async fn reconcile_downloads(downloads: &mut [Download]) {
    for download in downloads.iter_mut() {
        if matches!(
            download.state,
            State::Complete | State::Failed | State::Stopped
        ) {
            continue;
        }
        let Some(path) = download.path.clone() else {
            continue;
        };
        let partial = PathBuf::from(&path);
        let control = PathBuf::from(format!("{path}.aria2"));
        let exists =
            tokio::task::spawn_blocking(move || (partial.exists(), control.exists())).await;
        let (has_partial, has_control) = match exists {
            Ok(found) => found,
            Err(error) => {
                warn!(%error, "could not check an unfinished file");
                continue;
            }
        };
        if needs_start_over(has_partial, has_control) {
            download.state = State::Failed;
            download.error_code = model::INTERRUPTED;
            download.reported_error = true;
        }
    }
}

async fn forward_notifications(
    mut notifications: UnboundedReceiver<Notification>,
    commands: UnboundedSender<Command>,
) {
    while let Some(notification) = notifications.recv().await {
        let gid = notification
            .params
            .get(0)
            .and_then(|entry| entry.get("gid"))
            .and_then(Value::as_str)
            .unwrap_or("-");
        debug!(method = %notification.method, gid, "download event");
        if commands.send(Command::Refresh).is_err() {
            break;
        }
    }
}

#[derive(Debug)]
pub(crate) enum Command {
    Add {
        request: AddRequest,
    },
    /// Check a link and fill in the Add window. Nothing is written and no
    /// download starts until the user presses Download.
    Prepare {
        key: u64,
        request: AddRequest,
    },
    /// A link from the browser helper. It opens the Add window and waits for
    /// the user to press Download; it never starts a download on its own.
    BrowserAdd(AddRequest),
    ApplySettings(Box<Settings>),
    RowToggle(String),
    RowResume(String),
    RowRetry(String),
    RowMove {
        gid: String,
        folder: PathBuf,
    },
    DiscardInfo(String),
    RowDiscard(String),
    RowRemove {
        gid: String,
        delete_file: bool,
    },
    RowOpen(String),
    RowShowInFolder(String),
    RowSpeedLimit {
        gid: String,
        bytes_per_second: u64,
    },
    PauseAll,
    ResumeAll,
    Refresh,
    Visible(bool),
    Activate,
    BrowserHello,
    Filter(Option<String>),
    Shutdown(oneshot::Sender<()>),
}

async fn run_worker(
    mut host: EngineHost,
    ui: UiUpdater,
    mut commands: UnboundedReceiver<Command>,
    mut settings: Settings,
    schema: Vec<OptionDef>,
    mut downloads: Vec<Download>,
) {
    let mut ticker = tokio::time::interval(POLL_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut watchdog = tokio::time::interval(disk::IDLE_POLL);
    watchdog.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut list_lost = false;
    let mut visible = true;
    let mut filter: Option<String> = None;
    let mut incidents = disk::IncidentLog::default();
    let mut read_health = disk::DriveReadHealth::default();
    let mut last_ok = Instant::now();
    let mut heartbeat_tried = false;
    let mut restart_blocked = false;
    ui.set_downloads(&downloads, filter.as_deref());

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                if visible {
                    let healthy = match host.client() {
                        Ok(client) => {
                            refresh(client, &mut downloads, &mut list_lost, &ui).await
                        }
                        Err(_) => false,
                    };
                    if healthy {
                        last_ok = Instant::now();
                        heartbeat_tried = false;
                        restart_blocked = false;
                    }
                }
            }
            _ = watchdog.tick() => {
                let active = downloads.iter().any(|download| {
                    matches!(download.state, State::Downloading | State::Queued | State::Retrying)
                });
                watchdog.reset_after(if active { disk::ACTIVE_POLL } else { disk::IDLE_POLL });
                let mut restarted = false;
                if host.session_dead() && !restart_blocked {
                    warn!("the download component stopped unexpectedly");
                    if restart_host(&mut host, &mut downloads, "", &ui).await {
                        last_ok = Instant::now();
                        restarted = true;
                    } else {
                        restart_blocked = true;
                        ui.notify(STARTUP_NOTICE, 2);
                    }
                }
                // The window is hidden, so the normal poll is off. A cheap
                // liveness call every ten seconds keeps the heartbeat clock
                // honest, so showing the window never looks like a hang.
                if !visible && !restarted && !restart_blocked {
                    if let Ok(client) = host.client() {
                        if last_ok.elapsed() >= HEARTBEAT_TIMEOUT
                            && client
                                .call_timeout("aria2.getVersion", Vec::new(), SHORT_CALL)
                                .await
                                .is_ok()
                        {
                            last_ok = Instant::now();
                        }
                    }
                }
                if watch_disks(
                    &mut host,
                    &mut downloads,
                    &settings,
                    &ui,
                    &mut incidents,
                    &mut read_health,
                )
                .await
                {
                    last_ok = Instant::now();
                    restarted = true;
                }
                if !restarted
                    && !restart_blocked
                    && !heartbeat_tried
                    && last_ok.elapsed() >= HEARTBEAT_TIMEOUT
                {
                    heartbeat_tried = true;
                    ui.notify(HEARTBEAT_NOTICE, 1);
                    if restart_host(&mut host, &mut downloads, "", &ui).await {
                        last_ok = Instant::now();
                    } else {
                        restart_blocked = true;
                        ui.notify(STARTUP_NOTICE, 2);
                    }
                }
            }
            command = commands.recv() => {
                match command {
                    Some(Command::Add { mut request }) => {
                        match add(&mut host, &settings, &schema, &mut request, &downloads).await {
                            Ok(AddOutcome::Added(download)) => {
                                info!("download added");
                                insert_added(&mut downloads, &request, *download);
                                ui.add_done_for(request.key);
                                ui.set_downloads(&downloads, filter.as_deref());
                                ui.notify("Download added", 0);
                            }
                            Ok(AddOutcome::NeedsSpace { message }) => match request.key {
                                Some(key) => ui.add_space_error(key, &message),
                                None => ui.space_needed(&message, request),
                            },
                            Err(error) => {
                                warn!(%error, "adding a download failed");
                                match request.key {
                                    Some(key) => ui.add_failed_for(key, ADD_FAILED),
                                    None => ui.add_done(),
                                }
                                ui.notify(ADD_FAILED, 2);
                            }
                        }
                    }
                    Some(Command::Prepare {
                        key,
                        request,
                    }) => {
                        match prepare(&mut host, &settings, &schema, key, request, &downloads).await {
                            Ok(prepared) => ui.add_prepared(prepared),
                            Err(error) => {
                                warn!(%error, "checking a link for the Add window failed");
                                ui.add_failed_for(key, ADD_FAILED);
                            }
                        }
                    }
                    Some(Command::BrowserAdd(request)) => {
                        visible = true;
                        if settings.show_add_window {
                            info!("browser download is waiting for confirmation");
                            ui.browser_add(request);
                        } else {
                            // The user asked not to be interrupted. Start the
                            // browser download straight away.
                            info!("adding a browser download without the Add window");
                            let mut request = request;
                            match add(&mut host, &settings, &schema, &mut request, &downloads).await {
                                Ok(AddOutcome::Added(download)) => {
                                    insert_added(&mut downloads, &request, *download);
                                    ui.set_downloads(&downloads, filter.as_deref());
                                    ui.notify("Download added", 0);
                                }
                                Ok(AddOutcome::NeedsSpace { message }) => {
                                    ui.space_needed(&message, request);
                                }
                                Err(error) => {
                                    warn!(%error, "adding a browser download failed");
                                    ui.notify(ADD_FAILED, 2);
                                }
                            }
                        }
                    }
                    Some(Command::ApplySettings(next)) => {
                        let result = match host.client() {
                            Ok(client) => {
                                apply_instant_options(client, &settings, &next, &schema).await
                            }
                            Err(error) => Err(error),
                        };
                        match result {
                            Ok(()) => {
                                settings = *next;
                                host.max_concurrent =
                                    settings::find(&schema, "max-concurrent-downloads")
                                        .and_then(|def| settings.value(def).parse::<usize>().ok())
                                        .unwrap_or(5);
                            }
                            Err(error) => {
                                warn!(%error, "applying settings failed");
                                ui.notify(SETTINGS_FAILED, 2);
                            }
                        }
                    }
                    Some(Command::RowToggle(gid)) => {
                        let stopped = downloads
                            .iter()
                            .any(|download| download.gid == gid && download.state == State::Stopped);
                        let result = if stopped {
                            resume_row(&mut host, &mut downloads, &settings, &gid, &mut incidents, &ui).await
                        } else {
                            match host.client() {
                                Ok(client) => toggle(client, &downloads, &gid).await,
                                Err(error) => Err(error),
                            }
                        };
                        if let Err(error) = result {
                            warn!(%error, "pausing or resuming a row failed");
                            ui.notify(ACTION_FAILED, 2);
                        }
                        refresh_quiet(&mut host, &mut downloads, &mut list_lost, &ui).await;
                    }
                    Some(Command::RowResume(gid)) => {
                        if let Err(error) =
                            resume_row(&mut host, &mut downloads, &settings, &gid, &mut incidents, &ui).await
                        {
                            warn!(%error, "resuming a stopped row failed");
                            ui.notify(ACTION_FAILED, 2);
                        }
                        refresh_quiet(&mut host, &mut downloads, &mut list_lost, &ui).await;
                    }
                    Some(Command::RowRetry(gid)) => {
                        let target = downloads
                            .iter()
                            .find(|download| download.gid == gid)
                            .cloned();
                        match target {
                            Some(target) => {
                                let mut request = request_for_retry(&target);
                                match add(&mut host, &settings, &schema, &mut request, &downloads).await {
                                    Ok(AddOutcome::Added(download)) => {
                                        insert_added(&mut downloads, &request, *download);
                                        ui.add_done();
                                        ui.set_downloads(&downloads, filter.as_deref());
                                    }
                                    Ok(AddOutcome::NeedsSpace { message }) => {
                                        ui.space_needed(&message, request);
                                    }
                                    Err(error) => {
                                        warn!(%error, "retrying a row failed");
                                        ui.add_done();
                                        ui.notify(RETRY_FAILED, 2);
                                    }
                                }
                            }
                            None => ui.notify(ACTION_FAILED, 2),
                        }
                        refresh_quiet(&mut host, &mut downloads, &mut list_lost, &ui).await;
                    }
                    Some(Command::RowMove { gid, folder }) => {
                        let target = downloads
                            .iter()
                            .find(|download| download.gid == gid)
                            .cloned();
                        match target {
                            Some(target) if target.state == State::Complete => {
                                move_finished_now(&mut downloads, &gid, folder, &ui).await;
                                ui.set_downloads(&downloads, filter.as_deref());
                            }
                            Some(target)
                                if matches!(
                                    target.state,
                                    State::Downloading | State::Queued | State::Retrying
                                ) =>
                            {
                                ui.notify(PAUSE_FIRST, 1);
                            }
                            Some(_) => {
                                let request = request_for_move(&gid, &folder, &downloads);
                                match request {
                                    Some(mut request) => {
                                        match add(&mut host, &settings, &schema, &mut request, &downloads).await {
                                            Ok(AddOutcome::Added(download)) => {
                                                insert_added(&mut downloads, &request, *download);
                                                ui.add_done();
                                                ui.set_downloads(&downloads, filter.as_deref());
                                                ui.notify("Folder changed", 0);
                                            }
                                            Ok(AddOutcome::NeedsSpace { message }) => {
                                                ui.space_needed(&message, request);
                                            }
                                            Err(error) => {
                                                warn!(%error, "changing a download folder failed");
                                                ui.add_done();
                                                ui.notify(ACTION_FAILED, 2);
                                            }
                                        }
                                    }
                                    None => ui.notify(ACTION_FAILED, 2),
                                }
                            }
                            None => ui.notify(ACTION_FAILED, 2),
                        }
                        refresh_quiet(&mut host, &mut downloads, &mut list_lost, &ui).await;
                    }
                    Some(Command::DiscardInfo(gid)) => {
                        discard_info(&downloads, &gid, &ui).await;
                    }
                    Some(Command::RowDiscard(gid)) => {
                        discard_row(&mut host, &mut downloads, &gid, &ui).await;
                        ui.set_downloads(&downloads, filter.as_deref());
                    }
                    Some(Command::RowRemove { gid, delete_file }) => {
                        let target = downloads
                            .iter()
                            .find(|download| download.gid == gid)
                            .cloned();
                        match target {
                            Some(target) => match host.client() {
                                Ok(client) => match remove_download(client, &target, delete_file).await {
                                    Ok(()) => {
                                        downloads.retain(|download| download.gid != gid);
                                        ui.set_downloads(&downloads, filter.as_deref());
                                        ui.notify("Download removed", 0);
                                    }
                                    Err(error) => {
                                        warn!(%error, "removing a row failed");
                                        ui.notify(ACTION_FAILED, 2);
                                    }
                                },
                                Err(error) => {
                                    warn!(%error, "removing a row failed");
                                    ui.notify(ACTION_FAILED, 2);
                                }
                            },
                            None => ui.notify(ACTION_FAILED, 2),
                        }
                        refresh_quiet(&mut host, &mut downloads, &mut list_lost, &ui).await;
                    }
                    Some(Command::RowOpen(gid)) => {
                        open_row(&downloads, &gid, false, &ui).await;
                    }
                    Some(Command::RowShowInFolder(gid)) => {
                        open_row(&downloads, &gid, true, &ui).await;
                    }
                    Some(Command::RowSpeedLimit { gid, bytes_per_second }) => {
                        if let Ok(client) = host.client() {
                            let mut options = Map::new();
                            options.insert(
                                "max-download-limit".to_owned(),
                                json!(bytes_per_second.to_string()),
                            );
                            if let Err(error) = client
                                .call_timeout(
                                    "aria2.changeOption",
                                    vec![json!(gid), Value::Object(options)],
                                    SHORT_CALL,
                                )
                                .await
                            {
                                warn!(%error, "changing a download speed limit failed");
                                ui.notify(ACTION_FAILED, 2);
                            }
                        }
                    }
                    Some(Command::PauseAll) => {
                        if let Ok(client) = host.client() {
                            if let Err(error) = client.call_timeout("aria2.pauseAll", Vec::new(), SHORT_CALL).await {
                                warn!(%error, "pausing all downloads failed");
                                ui.notify(ACTION_FAILED, 2);
                            }
                        }
                        refresh_quiet(&mut host, &mut downloads, &mut list_lost, &ui).await;
                    }
                    Some(Command::ResumeAll) => {
                        if let Err(error) =
                            resume_all(&mut host, &mut downloads, &settings, &mut incidents, &ui).await
                        {
                            warn!(%error, "resuming all downloads failed");
                            ui.notify(ACTION_FAILED, 2);
                        }
                        refresh_quiet(&mut host, &mut downloads, &mut list_lost, &ui).await;
                    }
                    Some(Command::Refresh) => {
                        if visible {
                            refresh_quiet(&mut host, &mut downloads, &mut list_lost, &ui).await;
                        }
                    }
                    Some(Command::Visible(next)) => {
                        visible = next;
                        if visible {
                            refresh_quiet(&mut host, &mut downloads, &mut list_lost, &ui).await;
                            last_ok = Instant::now();
                        }
                    }
                    Some(Command::Activate) => {
                        visible = true;
                        ui.activate();
                    }
                    Some(Command::BrowserHello) => {
                        info!("browser extension connected");
                        ui.browser_hello();
                    }
                    Some(Command::Filter(next)) => {
                        filter = next;
                        ui.set_downloads(&downloads, filter.as_deref());
                    }
                    Some(Command::Shutdown(reply)) => {
                        if let Ok(client) = host.client() {
                            if let Err(error) = client
                                .call_timeout("aria2.saveSession", Vec::new(), SHORT_CALL)
                                .await
                            {
                                warn!(%error, "saving the unfinished list failed");
                            }
                        }
                        let _ = reply.send(());
                        break;
                    }
                    None => break,
                }
            }
        }
    }
    host.stop().await;
}

/// Where a request will finish and where its bytes will be written.
struct Target {
    filename: String,
    category: String,
    finished_folder: PathBuf,
    write_folder: PathBuf,
}

fn resolve_target(settings: &Settings, request: &AddRequest) -> Target {
    let filename = request
        .filename
        .as_deref()
        .and_then(clean_filename)
        .unwrap_or_else(|| model::name_from_url(&request.url));
    let category = request
        .category
        .as_deref()
        .filter(|name| settings.category(name).is_some())
        .unwrap_or_else(|| settings.category_for_filename(&filename))
        .to_owned();
    let finished_folder = request
        .folder
        .clone()
        .unwrap_or_else(|| settings.folder_for(&category));
    let write_folder = request.write_folder.clone().unwrap_or_else(|| {
        if settings.partial_folder.as_os_str().is_empty() {
            finished_folder.clone()
        } else {
            settings.partial_folder.clone()
        }
    });
    Target {
        filename,
        category,
        finished_folder,
        write_folder,
    }
}

/// Add a download, after checking that its drive can hold it. Nothing is
/// written before the check passes.
async fn add(
    host: &mut EngineHost,
    settings: &Settings,
    schema: &[OptionDef],
    request: &mut AddRequest,
    downloads: &[Download],
) -> Result<AddOutcome> {
    if !model::is_supported_link(&request.url) {
        bail!("unsupported link");
    }
    let Target {
        filename,
        category,
        finished_folder,
        write_folder,
    } = resolve_target(settings, request);
    std::fs::create_dir_all(&finished_folder)
        .with_context(|| format!("creating {}", finished_folder.display()))?;
    std::fs::create_dir_all(&write_folder)
        .with_context(|| format!("creating {}", write_folder.display()))?;

    let client = host.client()?;
    let total = match request.size {
        Some(size) => size,
        None => {
            let probed = probe_size(client, settings, schema, request, &filename, &write_folder)
                .await
                .unwrap_or(0);
            // Keep the size with the request so choosing another folder after
            // a failed check does not have to ask the website again.
            if probed > 0 {
                request.size = Some(probed);
            }
            probed
        }
    };
    let exclude = request.replace_gid.as_deref().unwrap_or("");
    let promised = promised_bytes(downloads, &write_folder, exclude);
    // Changing the folder of an unfinished download copies its bytes to the
    // new drive before the rest is fetched. A move inside one drive is a
    // rename and needs no room.
    let moving = request
        .replace_gid
        .as_deref()
        .map(|gid| moving_bytes(downloads, gid, &write_folder))
        .unwrap_or(0);
    let verdict = preflight_folder(
        &write_folder,
        total.saturating_add(moving),
        request.completed,
        promised,
        &settings.disk_policy(),
    )
    .await;
    if let Some(message) = space_refusal(verdict.as_ref()) {
        return Ok(AddOutcome::NeedsSpace { message });
    }

    if let Some(old_gid) = request.replace_gid.as_deref() {
        if let Some(old) = downloads.iter().find(|download| download.gid == old_gid) {
            // The old row is paused or stopped, so its file is not being
            // written. A row marked "start over" has no usable resume data,
            // so its stale bytes are deleted rather than carried forward.
            if old.error_code == model::INTERRUPTED {
                remove_unfinished_files(old).await;
            } else {
                move_partial(old, &write_folder).await?;
            }
            let _ = client
                .call_timeout("aria2.forceRemove", vec![json!(old_gid)], SHORT_CALL)
                .await;
            let _ = client
                .call_timeout(
                    "aria2.removeDownloadResult",
                    vec![json!(old_gid)],
                    SHORT_CALL,
                )
                .await;
        }
    }

    let options = download_options(settings, schema, request, &write_folder, &filename, false);
    let gid = client
        .call_timeout(
            "aria2.addUri",
            vec![json!([request.url]), Value::Object(options)],
            SHORT_CALL,
        )
        .await
        .context("the component refused the link")?;
    let Some(gid) = gid.as_str() else {
        bail!("the component returned no identifier");
    };
    if request.paused {
        // A download added with "Download later" should not move until the
        // user resumes it. The pause lands immediately after the add.
        let _ = client
            .call_timeout("aria2.pause", vec![json!(gid)], SHORT_CALL)
            .await;
    }
    let mut download = Download::new(gid.to_owned(), filename, category);
    download.url = request.url.clone();
    download.folder = Some(finished_folder.display().to_string());
    if write_folder != finished_folder {
        download.write_folder = Some(write_folder.display().to_string());
    }
    download.total = total;
    download.completed = request.completed.min(total);
    Ok(AddOutcome::Added(Box::new(download)))
}

/// Check a link for the Add window: suggested name, size, resume support,
/// free space and whether the file is already there. Nothing is written.
async fn prepare(
    host: &mut EngineHost,
    settings: &Settings,
    schema: &[OptionDef],
    key: u64,
    mut request: AddRequest,
    downloads: &[Download],
) -> Result<PreparedAdd> {
    if !model::is_supported_link(&request.url) {
        bail!("unsupported link");
    }
    let Target {
        filename,
        category,
        finished_folder,
        write_folder,
    } = resolve_target(settings, &request);
    let client = host.client()?;
    let total = match request.size {
        Some(size) => size,
        None => {
            let probed = probe_size(client, settings, schema, &request, &filename, &write_folder)
                .await
                .unwrap_or(0);
            if probed > 0 {
                request.size = Some(probed);
            }
            probed
        }
    };
    let promised = promised_bytes(downloads, &write_folder, "");
    let verdict = preflight_folder(
        &write_folder,
        total,
        request.completed,
        promised,
        &settings.disk_policy(),
    )
    .await;
    let (free, free_read, space_ok, space_message) = match verdict.as_ref() {
        Some(verdict) => (
            verdict.free,
            true,
            verdict.ok,
            if verdict.ok {
                None
            } else {
                Some(disk::space_message(verdict))
            },
        ),
        None => (0, false, false, Some(SPACE_UNKNOWN.to_owned())),
    };
    let check_path = finished_folder.join(&filename);
    let exists = tokio::task::spawn_blocking(move || check_path.exists())
        .await
        .unwrap_or(false);
    let category_folders = settings
        .categories
        .iter()
        .map(|entry| (entry.name.clone(), entry.folder.clone()))
        .collect();
    Ok(PreparedAdd {
        key,
        request,
        name: filename,
        category,
        folder: finished_folder,
        category_folders,
        size: total,
        resume: total > 0,
        free,
        free_read,
        space_ok,
        space_message,
        exists,
    })
}

/// Ask the website for the file size without writing a byte. A dry run
/// reports the real length but creates no file. It borrows one download slot
/// while it runs, so the limit is raised for that moment and restored after.
async fn probe_size(
    client: &RpcClient,
    settings: &Settings,
    schema: &[OptionDef],
    request: &AddRequest,
    filename: &str,
    write_folder: &Path,
) -> Option<u64> {
    let limit = settings::find(schema, "max-concurrent-downloads")
        .and_then(|def| settings.value(def).parse::<usize>().ok())
        .unwrap_or(5);
    let options = download_options(settings, schema, request, write_folder, filename, true);
    let mut raised = Map::new();
    raised.insert(
        "max-concurrent-downloads".to_owned(),
        json!((limit + 1).to_string()),
    );
    let _ = client
        .call_timeout(
            "aria2.changeGlobalOption",
            vec![Value::Object(raised)],
            SHORT_CALL,
        )
        .await;

    let mut size = 0;
    let gid = match client
        .call_timeout(
            "aria2.addUri",
            vec![json!([request.url]), Value::Object(options)],
            SHORT_CALL,
        )
        .await
    {
        Ok(value) => value.as_str().map(str::to_owned),
        Err(error) => {
            debug!(%error, "the size check could not start");
            None
        }
    };
    if let Some(gid) = gid {
        let deadline = Instant::now() + PROBE_TIMEOUT;
        loop {
            tokio::time::sleep(PROBE_POLL).await;
            match client
                .call_timeout(
                    "aria2.tellStatus",
                    vec![json!(gid), json!(["status", "totalLength", "errorCode"])],
                    SHORT_CALL,
                )
                .await
            {
                Ok(value) => {
                    size = number(value.get("totalLength"));
                    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
                    if matches!(status, "complete" | "error" | "removed") {
                        break;
                    }
                }
                Err(error) => {
                    debug!(%error, "the size check stopped answering");
                    break;
                }
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        let _ = client
            .call_timeout("aria2.forceRemove", vec![json!(gid)], SHORT_CALL)
            .await;
        let _ = client
            .call_timeout("aria2.removeDownloadResult", vec![json!(gid)], SHORT_CALL)
            .await;
    }

    let mut restored = Map::new();
    restored.insert(
        "max-concurrent-downloads".to_owned(),
        json!(limit.to_string()),
    );
    let _ = client
        .call_timeout(
            "aria2.changeGlobalOption",
            vec![Value::Object(restored)],
            SHORT_CALL,
        )
        .await;
    if size > 0 {
        Some(size)
    } else {
        None
    }
}

/// A missing answer from the drive is a refusal, never a pass. `None` means
/// the free-space read failed, which must stop the add just like a full drive.
fn space_refusal(verdict: Option<&disk::SpaceVerdict>) -> Option<String> {
    match verdict {
        Some(verdict) if verdict.ok => None,
        Some(verdict) => Some(disk::space_message(verdict)),
        None => Some(SPACE_UNKNOWN.to_owned()),
    }
}

/// A stopped download may only resume when the full preflight passes and the
/// configured resume buffer has come back. A failed read is a refusal.
fn resume_space_check(
    verdict: Option<&disk::SpaceVerdict>,
    buffer: u64,
) -> std::result::Result<(), String> {
    match verdict {
        None => Err(SPACE_UNKNOWN.to_owned()),
        Some(verdict) if !verdict.ok => Err(format!(
            "There still isn't enough free space on {}.",
            verdict.drive
        )),
        Some(verdict) if !disk::resume_allowed(verdict.free, verdict.floor, buffer) => Err(
            format!("There still isn't enough free space on {}.", verdict.drive),
        ),
        Some(_) => Ok(()),
    }
}

/// Check a folder without blocking the async runtime.
async fn preflight_folder(
    folder: &Path,
    total: u64,
    completed: u64,
    promised: u64,
    policy: &DiskPolicy,
) -> Option<disk::SpaceVerdict> {
    let path = folder.to_path_buf();
    let policy = *policy;
    let result = tokio::task::spawn_blocking(move || {
        disk::preflight(
            &SystemSpace,
            &policy,
            SpaceRequest {
                path: &path,
                total,
                completed,
                promised,
            },
        )
    })
    .await;
    match result {
        Ok(Ok(verdict)) => Some(verdict),
        Ok(Err(error)) => {
            warn!(%error, folder = %folder.display(), "free space could not be read");
            None
        }
        Err(error) => {
            warn!(%error, folder = %folder.display(), "free space check failed");
            None
        }
    }
}

async fn volume_space(root: PathBuf) -> Option<disk::VolumeSpace> {
    match tokio::task::spawn_blocking(move || SystemSpace.volume_space(&root)).await {
        Ok(Ok(space)) => Some(space),
        Ok(Err(error)) => {
            debug!(%error, "free space could not be read");
            None
        }
        Err(error) => {
            debug!(%error, "free space check failed");
            None
        }
    }
}

/// Bytes still promised to other downloads that write to the same drive.
fn promised_bytes(downloads: &[Download], folder: &Path, exclude: &str) -> u64 {
    let Some(root) = disk::drive_root(folder) else {
        return 0;
    };
    downloads
        .iter()
        .filter(|download| download.gid != exclude)
        .filter(|download| {
            matches!(
                download.state,
                State::Queued | State::Downloading | State::Paused | State::Retrying
            )
        })
        .filter(|download| {
            download
                .active_folder()
                .and_then(|folder| disk::drive_root(Path::new(folder)))
                .as_deref()
                == Some(root.as_path())
        })
        .map(|download| disk::remaining(download.total, download.completed))
        .sum()
}

/// Bytes a folder change copies to the destination drive. A move inside one
/// drive is a rename, so only a cross-drive move needs room for the bytes
/// that already exist.
fn moving_bytes(downloads: &[Download], gid: &str, write_folder: &Path) -> u64 {
    let Some(old) = downloads.iter().find(|download| download.gid == gid) else {
        return 0;
    };
    let Some(old_folder) = old.active_folder() else {
        return 0;
    };
    let Some(old_root) = disk::drive_root(Path::new(old_folder)) else {
        return 0;
    };
    let Some(new_root) = disk::drive_root(write_folder) else {
        return 0;
    };
    if old_root == new_root {
        0
    } else {
        old.completed
    }
}

fn request_for_retry(download: &Download) -> AddRequest {
    // Without a resume marker there are no usable bytes on disk, so a retry
    // must start from zero even if the old row still shows a percentage.
    let completed = if download.error_code == model::INTERRUPTED {
        0
    } else {
        download.completed
    };
    AddRequest {
        url: download.url.clone(),
        category: Some(download.category.clone()),
        filename: Some(download.name.clone()),
        folder: download.folder.clone().map(PathBuf::from),
        size: Some(download.total).filter(|size| *size > 0),
        completed,
        replace_gid: Some(download.gid.clone()),
        ..AddRequest::default()
    }
}

fn request_for_move(gid: &str, folder: &Path, downloads: &[Download]) -> Option<AddRequest> {
    let download = downloads.iter().find(|download| download.gid == gid)?;
    if download.url.is_empty() {
        return None;
    }
    Some(AddRequest {
        url: download.url.clone(),
        category: Some(download.category.clone()),
        filename: Some(download.name.clone()),
        folder: Some(folder.to_path_buf()),
        // A folder change also changes where bytes are written, so the
        // unfinished file leaves the full drive even when a separate
        // unfinished-files folder is configured.
        write_folder: Some(folder.to_path_buf()),
        size: Some(download.total).filter(|size| *size > 0),
        completed: if download.error_code == model::INTERRUPTED {
            0
        } else {
            download.completed
        },
        replace_gid: Some(gid.to_owned()),
        ..AddRequest::default()
    })
}

fn insert_added(downloads: &mut Vec<Download>, request: &AddRequest, download: Download) {
    if let Some(old) = request.replace_gid.as_deref() {
        downloads.retain(|existing| existing.gid != old);
    }
    downloads.push(download);
}

/// Move an unfinished file (and its resume marker) into the folder the new
/// attempt will write to.
async fn move_partial(download: &Download, write_folder: &Path) -> Result<()> {
    let Some(old_folder) = download.active_folder().map(PathBuf::from) else {
        return Ok(());
    };
    let old_path = download
        .path
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| old_folder.join(&download.name));
    let new_path = write_folder.join(&download.name);
    if old_path == new_path || !old_path.exists() {
        return Ok(());
    }
    if new_path.exists() {
        bail!("that folder already has a file with this name");
    }
    let old_control = PathBuf::from(format!("{}.aria2", old_path.display()));
    let new_control = PathBuf::from(format!("{}.aria2", new_path.display()));
    tokio::task::spawn_blocking(move || -> Result<()> {
        platform::move_file(&old_path, &new_path)?;
        if old_control.exists() {
            platform::move_file(&old_control, &new_control)?;
        }
        Ok(())
    })
    .await
    .context("moving the unfinished file")??;
    Ok(())
}

async fn resume_row(
    host: &mut EngineHost,
    downloads: &mut [Download],
    settings: &Settings,
    gid: &str,
    incidents: &mut disk::IncidentLog,
    ui: &UiUpdater,
) -> Result<()> {
    let index = downloads
        .iter()
        .position(|download| download.gid == gid)
        .context("download is no longer in the list")?;
    if downloads[index].state != State::Stopped {
        return Ok(());
    }
    let folder = downloads[index]
        .active_folder()
        .map(PathBuf::from)
        .context("the download has no folder")?;
    let policy = settings.disk_policy();
    let total = downloads[index].total;
    let completed = downloads[index].completed;
    let promised = promised_bytes(downloads, &folder, gid);
    let verdict = preflight_folder(&folder, total, completed, promised, &policy).await;
    if let Err(message) = resume_space_check(verdict.as_ref(), policy.resume_buffer) {
        ui.notify(&message, 1);
        return Ok(());
    }
    let client = host.client()?;
    client
        .call_timeout("aria2.unpause", vec![json!(gid)], PAUSE_TIMEOUT)
        .await?;
    let drive = downloads[index].stopped_drive.clone().unwrap_or_default();
    downloads[index].state = State::Queued;
    downloads[index].stopped_drive = None;
    downloads[index].stop_reason = None;
    downloads[index].can_resume = false;
    incidents.clear(&drive);
    Ok(())
}

async fn resume_all(
    host: &mut EngineHost,
    downloads: &mut [Download],
    settings: &Settings,
    incidents: &mut disk::IncidentLog,
    ui: &UiUpdater,
) -> Result<()> {
    let targets: Vec<(String, bool)> = downloads
        .iter()
        .filter_map(|download| match download.state {
            State::Paused => Some((download.gid.clone(), false)),
            State::Stopped => Some((download.gid.clone(), true)),
            _ => None,
        })
        .collect();
    for (gid, stopped) in targets {
        if stopped {
            if let Err(error) = resume_row(host, downloads, settings, &gid, incidents, ui).await {
                debug!(%error, %gid, "could not resume a stopped download");
            }
        } else if let Ok(client) = host.client() {
            if let Err(error) = client
                .call_timeout("aria2.unpause", vec![json!(gid)], SHORT_CALL)
                .await
            {
                debug!(%error, %gid, "could not resume a paused download");
            }
        }
    }
    Ok(())
}

async fn move_finished_now(downloads: &mut [Download], gid: &str, folder: PathBuf, ui: &UiUpdater) {
    let Some(index) = downloads.iter().position(|download| download.gid == gid) else {
        return;
    };
    let Some(path) = downloads[index].path.clone() else {
        ui.notify(NOT_READY, 1);
        return;
    };
    let name = downloads[index].name.clone();
    let target = folder.join(&name);
    match tokio::task::spawn_blocking(move || platform::move_file(Path::new(&path), &target)).await
    {
        Ok(Ok(moved)) => {
            downloads[index].path = Some(moved.display().to_string());
            downloads[index].folder = Some(folder.display().to_string());
            downloads[index].write_folder = None;
        }
        Ok(Err(error)) => {
            warn!(%error, "moving a finished file failed");
            ui.notify(ACTION_FAILED, 2);
        }
        Err(error) => {
            warn!(%error, "moving a finished file failed");
            ui.notify(ACTION_FAILED, 2);
        }
    }
}

async fn discard_info(downloads: &[Download], gid: &str, ui: &UiUpdater) {
    let Some(download) = downloads.iter().find(|download| download.gid == gid) else {
        ui.notify(ACTION_FAILED, 2);
        return;
    };
    let path = download.path.clone().or_else(|| {
        download
            .active_folder()
            .map(|folder| Path::new(folder).join(&download.name).display().to_string())
    });
    let Some(path) = path else {
        ui.discard_ready(gid, &download.name, 0);
        return;
    };
    let bytes = tokio::task::spawn_blocking(move || partial_size(Path::new(&path)))
        .await
        .unwrap_or(0);
    ui.discard_ready(gid, &download.name, bytes);
}

async fn discard_row(host: &mut EngineHost, downloads: &mut [Download], gid: &str, ui: &UiUpdater) {
    let Some(index) = downloads.iter().position(|download| download.gid == gid) else {
        ui.notify(ACTION_FAILED, 2);
        return;
    };
    let download = downloads[index].clone();
    if let Ok(client) = host.client() {
        let _ = client
            .call_timeout("aria2.forceRemove", vec![json!(gid)], SHORT_CALL)
            .await;
        let _ = client
            .call_timeout("aria2.removeDownloadResult", vec![json!(gid)], SHORT_CALL)
            .await;
    }
    if let Some(path) = download.path.clone().or_else(|| {
        download
            .active_folder()
            .map(|folder| Path::new(folder).join(&download.name).display().to_string())
    }) {
        let _ =
            tokio::task::spawn_blocking(move || remove_partial_files(Path::new(&path), true)).await;
    }
    // The row stays so the link is not lost. It becomes a "start over" row:
    // there is no resume data left, so the next attempt begins from zero.
    let row = &mut downloads[index];
    row.state = State::Failed;
    row.error_code = model::INTERRUPTED;
    row.completed = 0;
    row.speed = 0;
    row.path = None;
    row.write_folder = None;
    row.stopped_drive = None;
    row.can_resume = false;
    row.reported_error = true;
    ui.notify("Unfinished file discarded", 0);
}

fn partial_size(path: &Path) -> u64 {
    let control = PathBuf::from(format!("{}.aria2", path.display()));
    [path.to_path_buf(), control]
        .iter()
        .filter_map(|file| std::fs::metadata(file).ok())
        .map(|metadata| metadata.len())
        .sum()
}

/// Delete a partial file and its resume marker. A data file with no marker
/// could be a finished file or a user's own file with the same name, so it is
/// only removed when the caller is certain (`force`), such as after the user
/// confirmed a discard.
fn remove_partial_files(path: &Path, force: bool) {
    let control = PathBuf::from(format!("{}.aria2", path.display()));
    if !force && !control.exists() {
        debug!(path = %path.display(), "no unfinished data to remove");
        return;
    }
    for _ in 0..20 {
        let file_gone = std::fs::remove_file(path).is_ok() || !path.exists();
        let control_gone = std::fs::remove_file(&control).is_ok() || !control.exists();
        if file_gone && control_gone {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    warn!(path = %path.display(), "could not remove every unfinished file");
}

/// Watch every drive with moving or stopped downloads. Returns true when the
/// component had to be restarted.
async fn watch_disks(
    host: &mut EngineHost,
    downloads: &mut [Download],
    settings: &Settings,
    ui: &UiUpdater,
    incidents: &mut disk::IncidentLog,
    read_health: &mut disk::DriveReadHealth,
) -> bool {
    let policy = settings.disk_policy();
    let mut drives: BTreeMap<PathBuf, (String, Vec<String>)> = BTreeMap::new();
    for download in downloads.iter() {
        let writing = matches!(
            download.state,
            State::Downloading | State::Queued | State::Retrying
        );
        if !writing && download.state != State::Stopped {
            continue;
        }
        let Some(folder) = download.active_folder() else {
            continue;
        };
        let Some(root) = disk::drive_root(Path::new(folder)) else {
            continue;
        };
        let entry = drives
            .entry(root.clone())
            .or_insert_with(|| (disk::drive_label(&root), Vec::new()));
        if writing {
            entry.1.push(download.gid.clone());
        }
    }

    let mut restarted = false;
    for (root, (label, affected)) in drives {
        let Some(space) = volume_space(root.clone()).await else {
            // One failed read is often a temporary lock. Three in a row means
            // the drive is gone, so stop its downloads and say why.
            if read_health.failed(&label) {
                if stop_drive(
                    host,
                    downloads,
                    &label,
                    &affected,
                    Some(DRIVE_UNAVAILABLE),
                    ui,
                    incidents,
                    false,
                )
                .await
                {
                    restarted = true;
                }
                for download in downloads.iter_mut() {
                    if download.state == State::Stopped
                        && download.stopped_drive.as_deref() == Some(label.as_str())
                    {
                        download.can_resume = false;
                    }
                }
                ui.set_downloads(downloads, ui.filter().as_deref());
            }
            continue;
        };
        read_health.ok(&label);
        let floor = policy.floor_for(&root, space.total);

        if !affected.is_empty()
            && disk::low_space(space.free, floor)
            && stop_drive(
                host, downloads, &label, &affected, None, ui, incidents, true,
            )
            .await
        {
            restarted = true;
        }

        let stopped: Vec<usize> = downloads
            .iter()
            .enumerate()
            .filter(|(_, download)| {
                download.state == State::Stopped
                    && download.stopped_drive.as_deref() == Some(label.as_str())
            })
            .map(|(index, _)| index)
            .collect();
        if !stopped.is_empty() {
            let allowed = disk::resume_allowed(space.free, floor, policy.resume_buffer);
            for index in stopped {
                downloads[index].can_resume = allowed;
            }
            if allowed && incidents.recover(&label) {
                ui.space_recovered(&label);
            }
            ui.set_downloads(downloads, ui.filter().as_deref());
        }
    }
    restarted
}

/// Pause a drive's downloads and mark their rows stopped. The reason is plain
/// text for the row; `None` means the drive is full and the row names it.
#[allow(clippy::too_many_arguments)]
async fn stop_drive(
    host: &mut EngineHost,
    downloads: &mut [Download],
    label: &str,
    gids: &[String],
    reason: Option<&str>,
    ui: &UiUpdater,
    incidents: &mut disk::IncidentLog,
    low_space: bool,
) -> bool {
    let mut restarted = false;
    if !gids.is_empty() {
        let answered = match host.client() {
            Ok(client) => {
                let _ = client
                    .call_timeout("aria2.saveSession", Vec::new(), SHORT_CALL)
                    .await;
                pause_with(
                    gids,
                    |gid| {
                        let call = client.call_timeout("aria2.pause", vec![json!(gid)], PAUSE_CALL);
                        async move { call.await.map(|_| ()) }
                    },
                    PAUSE_TIMEOUT,
                )
                .await
            }
            Err(_) => false,
        };
        // A closed channel or a dead child is not an answer, even though the
        // call itself returned an error.
        let responsive = answered && !host.session_dead();
        if !responsive {
            warn!(%label, "downloads stopped answering; restarting");
            if restart_host(host, downloads, label, ui).await {
                restarted = true;
            } else {
                ui.notify(STARTUP_NOTICE, 2);
            }
        }
    }
    for download in downloads.iter_mut() {
        if gids.iter().any(|gid| gid == &download.gid) {
            download.state = State::Stopped;
            download.stopped_drive = Some(label.to_owned());
            download.stop_reason = reason.map(str::to_owned);
            download.can_resume = false;
            download.speed = 0;
        }
    }
    if incidents.warn(label) {
        if low_space {
            ui.space_alert(label);
        } else {
            ui.drive_unavailable(label);
        }
    }
    ui.set_downloads(downloads, ui.filter().as_deref());
    restarted
}

/// Pause several downloads at once. A refusal is an answer: the row may have
/// finished in the meantime. Only a missing answer means the process is stuck.
async fn pause_with<F, Fut>(gids: &[String], pause: F, limit: Duration) -> bool
where
    F: Fn(&str) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let calls = gids
        .iter()
        .map(|gid| tokio::time::timeout(limit, pause(gid)));
    join_all(calls)
        .await
        .into_iter()
        .all(|result| match result {
            Ok(Ok(())) => true,
            Ok(Err(_)) => true,
            Err(_) => false,
        })
}

async fn restart_host(
    host: &mut EngineHost,
    downloads: &mut [Download],
    stopped_drive: &str,
    ui: &UiUpdater,
) -> bool {
    match host.restart(true).await {
        Ok(()) => {
            restore_after_restart(host, downloads, stopped_drive).await;
            true
        }
        Err(error) => {
            warn!(%error, "the download component could not be restarted");
            ui.notify(STARTUP_NOTICE, 2);
            false
        }
    }
}

/// After a restart the saved session comes back paused. Put the downloads on
/// other drives back into the state they had before. A row the restarted
/// process does not know about cannot resume; it becomes a "Start over" row so
/// the list never sits on a dead identifier.
async fn restore_after_restart(host: &EngineHost, downloads: &mut [Download], stopped_drive: &str) {
    let Ok(client) = host.client() else {
        return;
    };
    let _ = client
        .call_timeout("aria2.pauseAll", Vec::new(), SHORT_CALL)
        .await;
    for download in downloads.iter_mut() {
        if matches!(
            download.state,
            State::Complete | State::Failed | State::Stopped
        ) {
            continue;
        }
        let gid = download.gid.clone();
        let status = client
            .call_timeout(
                "aria2.tellStatus",
                vec![json!(gid), json!(["status"])],
                SHORT_CALL,
            )
            .await;
        match status {
            Ok(value) => {
                let status = value.get("status").and_then(Value::as_str).unwrap_or("");
                if status == "paused" && should_restore(download, stopped_drive) {
                    if let Err(error) = client
                        .call_timeout("aria2.unpause", vec![json!(gid)], SHORT_CALL)
                        .await
                    {
                        debug!(%error, %gid, "could not restore a download after a restart");
                    }
                }
            }
            Err(error) => {
                debug!(%error, %gid, "a download was not restored after a restart");
                // The new process does not know this download. If its resume
                // marker is still there, Retry can continue from the bytes on
                // disk; without the marker it must start over.
                let resumable = match download.path.clone() {
                    Some(path) => tokio::task::spawn_blocking(move || {
                        Path::new(&format!("{path}.aria2")).exists()
                    })
                    .await
                    .unwrap_or(false),
                    None => false,
                };
                download.state = State::Failed;
                download.error_code = if resumable { 0 } else { model::INTERRUPTED };
                download.reported_error = true;
                download.speed = 0;
            }
        }
    }
    reconcile_downloads(downloads).await;
}

fn should_restore(download: &Download, stopped_drive: &str) -> bool {
    if stopped_drive.is_empty() {
        return true;
    }
    download
        .active_folder()
        .and_then(|folder| disk::drive_root(Path::new(folder)))
        .map(|root| disk::drive_label(&root) != stopped_drive)
        .unwrap_or(true)
}

#[cfg(test)]
fn restore_gids(downloads: &[Download], stopped_drive: &str) -> Vec<String> {
    downloads
        .iter()
        .filter(|download| {
            matches!(
                download.state,
                State::Downloading | State::Queued | State::Retrying
            )
        })
        .filter(|download| should_restore(download, stopped_drive))
        .map(|download| download.gid.clone())
        .collect()
}

async fn refresh_quiet(
    host: &mut EngineHost,
    downloads: &mut Vec<Download>,
    list_lost: &mut bool,
    ui: &UiUpdater,
) {
    if let Ok(client) = host.client() {
        refresh(client, downloads, list_lost, ui).await;
    }
}

fn clean_filename(name: &str) -> Option<String> {
    let name = Path::new(name).file_name()?.to_str()?.trim();
    if name.is_empty() || name == "." || name == ".." {
        None
    } else {
        Some(name.to_owned())
    }
}

fn is_safe_header(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && !value.contains(['\r', '\n', '\0'])
}

/// Build the per-download options. A dry run reports the file size without
/// writing a byte; a real add uses the same options without that flag.
fn download_options(
    settings: &Settings,
    schema: &[OptionDef],
    request: &AddRequest,
    write_folder: &Path,
    filename: &str,
    dry_run: bool,
) -> Map<String, Value> {
    let mut options = Map::new();
    options.insert("dir".to_owned(), json!(write_folder.display().to_string()));
    options.insert("out".to_owned(), json!(filename));
    for (name, value) in settings.each_download_options(schema) {
        if engine::is_allowed_startup_option(&name) {
            options.insert(name, json!(value));
        }
    }
    // The Add window's answer about an existing file wins over the saved
    // default. Rename keeps both files; Replace overwrites the old one.
    match request.existing {
        Some(ExistingFile::Rename) => {
            options.insert("allow-overwrite".to_owned(), json!("false"));
            options.insert("auto-file-renaming".to_owned(), json!("true"));
        }
        Some(ExistingFile::Replace) => {
            options.insert("allow-overwrite".to_owned(), json!("true"));
            options.insert("auto-file-renaming".to_owned(), json!("false"));
        }
        None => {}
    }
    if let Some(referrer) = request.referrer.as_deref().filter(|text| !text.is_empty()) {
        options.insert("referer".to_owned(), json!(referrer));
    }
    if let Some(agent) = request
        .user_agent
        .as_deref()
        .filter(|text| !text.is_empty())
    {
        options.insert("user-agent".to_owned(), json!(agent));
    }
    let mut headers = Vec::new();
    if let Some(cookies) = request.cookies.as_deref().filter(|text| !text.is_empty()) {
        headers.push(format!("Cookie: {cookies}"));
    }
    for (name, value) in &request.headers {
        if is_safe_header(name, value) {
            headers.push(format!("{name}: {value}"));
        }
    }
    if !headers.is_empty() {
        options.insert("header".to_owned(), json!(headers));
    }
    if dry_run {
        // The component reports the real length but creates no file and
        // writes no bytes. This is how the space check learns the size.
        options.insert("dry-run".to_owned(), json!("true"));
    }
    options
}

async fn apply_instant_options(
    client: &RpcClient,
    current: &Settings,
    next: &Settings,
    schema: &[OptionDef],
) -> Result<()> {
    let mut changed = Map::new();
    for (name, value) in next.instant_options(schema) {
        let old = settings::find(schema, &name)
            .map(|def| current.value(def))
            .unwrap_or_default();
        if old != value {
            changed.insert(name, json!(value));
        }
    }
    if changed.is_empty() {
        return Ok(());
    }
    client
        .call_timeout(
            "aria2.changeGlobalOption",
            vec![Value::Object(changed)],
            SHORT_CALL,
        )
        .await?;
    Ok(())
}

async fn toggle(client: &RpcClient, downloads: &[Download], gid: &str) -> Result<()> {
    let Some(download) = downloads.iter().find(|download| download.gid == gid) else {
        bail!("download is no longer in the list");
    };
    match download.state {
        State::Downloading | State::Queued | State::Retrying => {
            client
                .call_timeout("aria2.pause", vec![json!(gid)], SHORT_CALL)
                .await?;
        }
        State::Paused => {
            client
                .call_timeout("aria2.unpause", vec![json!(gid)], SHORT_CALL)
                .await?;
        }
        State::Stopped => bail!("this download is stopped until there is more space"),
        State::Complete | State::Failed => {}
    }
    Ok(())
}

async fn remove_download(client: &RpcClient, download: &Download, delete_file: bool) -> Result<()> {
    if matches!(download.state, State::Complete | State::Failed) {
        if delete_file {
            if let Some(path) = download.path.as_deref() {
                let path = PathBuf::from(path);
                let task = path.clone();
                let removed = tokio::task::spawn_blocking(move || std::fs::remove_file(task)).await;
                match removed {
                    Ok(Ok(())) => info!(path = %path.display(), "deleted a finished file"),
                    Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Ok(Err(error)) => {
                        warn!(%error, path = %path.display(), "could not delete a finished file");
                        bail!("the file could not be deleted");
                    }
                    Err(error) => {
                        warn!(%error, path = %path.display(), "could not delete a finished file");
                        bail!("the file could not be deleted");
                    }
                }
            }
        }
        client
            .call_timeout(
                "aria2.removeDownloadResult",
                vec![json!(download.gid)],
                SHORT_CALL,
            )
            .await?;
        if download.state == State::Failed {
            remove_unfinished_files(download).await;
        }
    } else {
        cancel(client, &download.gid).await?;
        remove_unfinished_files(download).await;
    }
    Ok(())
}

async fn open_row(downloads: &[Download], gid: &str, show_folder: bool, ui: &UiUpdater) {
    let Some(path) = downloads
        .iter()
        .find(|download| download.gid == gid)
        .and_then(|download| download.path.clone())
    else {
        ui.notify(NOT_READY, 1);
        return;
    };
    let task_path = path.clone();
    let result = tokio::task::spawn_blocking(move || {
        if show_folder {
            platform::show_in_folder(Path::new(&task_path))
        } else {
            platform::open_path(Path::new(&task_path))
        }
    })
    .await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            warn!(%error, %path, "opening a finished file failed");
            ui.notify(
                if show_folder {
                    FOLDER_FAILED
                } else {
                    OPEN_FAILED
                },
                2,
            );
        }
        Err(error) => {
            warn!(%error, %path, "opening task failed");
            ui.notify(
                if show_folder {
                    FOLDER_FAILED
                } else {
                    OPEN_FAILED
                },
                2,
            );
        }
    }
}

async fn cancel(client: &RpcClient, gid: &str) -> Result<()> {
    client
        .call_timeout("aria2.forceRemove", vec![json!(gid)], SHORT_CALL)
        .await?;
    if let Err(error) = client
        .call_timeout("aria2.removeDownloadResult", vec![json!(gid)], SHORT_CALL)
        .await
    {
        debug!(%error, "control file will be cleaned up by the component");
    }
    Ok(())
}

/// Delete the partial file and its resume marker after a cancel, a discard, or
/// when a failed row is removed. The component writes the marker only while a
/// file is unfinished, so a finished file is never touched here.
async fn remove_unfinished_files(download: &Download) {
    let Some(path) = download.path.clone().or_else(|| {
        download
            .active_folder()
            .map(|folder| Path::new(folder).join(&download.name).display().to_string())
    }) else {
        return;
    };
    let task =
        tokio::task::spawn_blocking(move || remove_partial_files(Path::new(&path), false)).await;
    if let Err(error) = task {
        warn!(%error, "removing unfinished files failed");
    }
}

/// Ask the component for the newest state of every row and move finished
/// files out of the unfinished-files folder. Returns false when the component
/// did not answer, which feeds the heartbeat check.
async fn refresh(
    client: &RpcClient,
    downloads: &mut Vec<Download>,
    list_lost: &mut bool,
    ui: &UiUpdater,
) -> bool {
    if downloads.is_empty() {
        // Even with no rows, a short answer proves the component is alive.
        return client
            .call_timeout("aria2.getVersion", Vec::new(), SHORT_CALL)
            .await
            .is_ok();
    }

    let before = downloads.clone();
    let mut failed = false;

    for download in downloads.iter_mut() {
        // A stopped row is deliberately frozen: the component has paused it
        // and its state must not be overwritten by a poll.
        if matches!(
            download.state,
            State::Complete | State::Failed | State::Stopped
        ) {
            continue;
        }
        let params = vec![
            json!(download.gid),
            json!([
                "status",
                "totalLength",
                "completedLength",
                "downloadSpeed",
                "errorCode",
                "files",
                "connections"
            ]),
        ];
        match client
            .call_timeout("aria2.tellStatus", params, REFRESH_CALL)
            .await
        {
            Ok(value) => {
                let was = download.state;
                apply_status(download, &value);
                if download.state == State::Failed
                    && was != State::Failed
                    && !download.reported_error
                {
                    download.reported_error = true;
                    ui.notify(&download.failure_text(download.error_code), 2);
                }
                if download.state == State::Complete {
                    finish_move(download, ui).await;
                }
            }
            Err(error) => {
                failed = true;
                debug!(%error, "refreshing a download failed");
            }
        }
    }

    if failed && !*list_lost {
        *list_lost = true;
        ui.notify(LIST_LOST, 2);
    } else if !failed {
        *list_lost = false;
    }

    if downloads != &before {
        let filter = ui.filter();
        ui.set_downloads(downloads, filter.as_deref());
    }
    !failed
}

/// Put a finished file in the folder its category expects. Bytes written to a
/// separate unfinished-files folder end up beside the finished file, as the
/// user expects. A failure is reported once and leaves the file where it is.
async fn finish_move(download: &mut Download, ui: &UiUpdater) {
    let Some(write_folder) = download.write_folder.clone() else {
        return;
    };
    let Some(folder) = download.folder.clone() else {
        return;
    };
    if write_folder == folder {
        download.write_folder = None;
        return;
    }
    let Some(path) = download.path.clone() else {
        return;
    };
    let target = Path::new(&folder).join(&download.name);
    if Path::new(&path) == target {
        download.write_folder = None;
        return;
    }
    let source = PathBuf::from(&path);
    let destination = target.clone();
    let result =
        tokio::task::spawn_blocking(move || platform::move_file(&source, &destination)).await;
    match result {
        Ok(Ok(moved)) => {
            info!(path = %moved.display(), "finished file moved to its folder");
            download.path = Some(moved.display().to_string());
            download.write_folder = None;
        }
        Ok(Err(error)) => {
            warn!(%error, %path, "moving a finished file failed");
            ui.notify(MOVE_FAILED, 1);
            // Keep the row usable; the file is still in the unfinished folder.
            download.write_folder = None;
        }
        Err(error) => {
            warn!(%error, %path, "moving a finished file failed");
            ui.notify(MOVE_FAILED, 1);
            download.write_folder = None;
        }
    }
}

fn apply_status(download: &mut Download, value: &Value) {
    if let Some(status) = value.get("status").and_then(Value::as_str) {
        let state = State::from_engine(status);
        if state != State::Failed {
            download.reported_error = false;
        }
        download.state = state;
    }
    let total = number(value.get("totalLength"));
    // A download added with "Download later" is paused before the component
    // reports a length. Keep the size the Add window already learned instead
    // of replacing it with zero.
    if total > 0 || download.total == 0 {
        download.total = total;
    }
    download.completed = number(value.get("completedLength"));
    download.speed = number(value.get("downloadSpeed"));
    download.connections = number(value.get("connections")) as usize;
    download.error_code = number(value.get("errorCode"));

    if download.state == State::Complete {
        download.speed = 0;
        if download.total > 0 {
            download.completed = download.total;
        }
    }
    if download.state != State::Downloading {
        download.speed = 0;
    }

    if let Some(path) = value
        .get("files")
        .and_then(Value::as_array)
        .and_then(|files| files.first())
        .and_then(|file| file.get("path"))
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
    {
        if let Some(name) = Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
        {
            download.name = name.to_owned();
        }
        download.path = Some(path.to_owned());
    }

    if download.url.is_empty() {
        if let Some(url) = value
            .get("files")
            .and_then(Value::as_array)
            .and_then(|files| files.first())
            .and_then(|file| file.get("uris"))
            .and_then(Value::as_array)
            .and_then(|uris| uris.first())
            .and_then(|uri| uri.get("uri"))
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
        {
            download.url = url.to_owned();
        }
    }
}

fn status_name(value: &Value) -> Option<String> {
    value
        .get("files")
        .and_then(Value::as_array)
        .and_then(|files| files.first())
        .and_then(|file| file.get("path"))
        .and_then(Value::as_str)
        .and_then(|path| Path::new(path).file_name())
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            value
                .get("bittorrent")
                .and_then(|torrent| torrent.get("info"))
                .and_then(|info| info.get("name"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
}

fn category_for_path(settings: &Settings, value: &Value) -> String {
    let path = value
        .get("files")
        .and_then(Value::as_array)
        .and_then(|files| files.first())
        .and_then(|file| file.get("path"))
        .and_then(Value::as_str)
        .or_else(|| value.get("dir").and_then(Value::as_str));
    let Some(path) = path else {
        return "Other".to_owned();
    };
    let path = Path::new(path);
    settings
        .categories
        .iter()
        .filter(|category| path.starts_with(&category.folder))
        .max_by_key(|category| category.folder.components().count())
        .map(|category| category.name.clone())
        .unwrap_or_else(|| "Other".to_owned())
}

fn number(value: Option<&Value>) -> u64 {
    let Some(value) = value else { return 0 };
    value
        .as_str()
        .and_then(|text| text.parse().ok())
        .or_else(|| value.as_u64())
        .unwrap_or(0)
}

/// One plain sentence above the list, shared by the main window and the popup.
fn list_summary<'a>(downloads: impl IntoIterator<Item = &'a Download>) -> String {
    let mut total = 0;
    let mut done = 0;
    let mut active = 0;
    let mut retrying = 0;
    let mut stopped = 0;
    for download in downloads {
        total += 1;
        match download.state {
            State::Complete => done += 1,
            State::Downloading => active += 1,
            State::Retrying => retrying += 1,
            State::Stopped => stopped += 1,
            _ => {}
        }
    }
    let mut summary = format!(
        "{total} {} · {done} completed",
        if total == 1 { "download" } else { "downloads" }
    );
    if active > 0 {
        summary.push_str(&format!(" · {active} downloading"));
    }
    if retrying > 0 {
        summary.push_str(&format!(" · {retrying} retrying"));
    }
    if stopped > 0 {
        summary.push_str(&format!(" · {stopped} stopped"));
    }
    summary
}

/// State counts for the rows shown in the popup. The note under a short list
/// uses these so it only describes what is on screen. A stopped row counts as
/// paused because it is not moving and the user can resume it.
pub(crate) fn quick_counts(rows: &[crate::DownloadRow]) -> (i32, i32, i32, i32) {
    let mut running = 0;
    let mut queued = 0;
    let mut paused = 0;
    let mut failed = 0;
    for row in rows {
        // State codes are documented in types.slint: 0 queued, 1 downloading,
        // 2 paused, 3 complete, 4 failed, 5 retrying, 6 stopped.
        match row.state {
            1 | 5 => running += 1,
            0 => queued += 1,
            2 | 6 => paused += 1,
            4 => failed += 1,
            _ => {}
        }
    }
    (running, queued, paused, failed)
}

/// Map a download to the plain data both windows draw.
fn download_row(download: &Download, progress: f32) -> crate::DownloadRow {
    crate::DownloadRow {
        gid: download.gid.clone().into(),
        name: download.name.clone().into(),
        meta: download.meta_text().into(),
        meta_short: download.meta_short().into(),
        category: download.category.clone().into(),
        icon: model::category_icon(&download.category).into(),
        progress,
        percent: download.percent_text().into(),
        status: download.state.label().into(),
        state: download.state_code(),
        failure: if matches!(download.state, State::Failed | State::Retrying) {
            model::failure_reason(download.error_code).into()
        } else {
            "".into()
        },
        can_delete: download.can_delete(),
        stop_reason: if download.state == State::Stopped {
            download.stop_reason().into()
        } else {
            "".into()
        },
        can_resume: download.state == State::Stopped && download.can_resume,
        start_over: download.state == State::Failed && download.error_code == model::INTERRUPTED,
    }
}

/// The only place the worker touches the UI. All updates run on the UI thread.
#[derive(Clone)]
struct UiUpdater {
    ui: slint::Weak<crate::AppWindow>,
    /// The browser popup. It mirrors the newest rows so a handoff can be
    /// followed without opening the main window.
    quick: slint::Weak<crate::QuickWindow>,
    filter: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    pending_add: PendingAdd,
    pending_space: PendingSpace,
    commands: UnboundedSender<Command>,
    // Progress never moves backwards on normal updates. A retried download
    // gets a new identifier, and a restart starts with an empty map.
    progress: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, f32>>>,
}

impl UiUpdater {
    fn new(
        ui: slint::Weak<crate::AppWindow>,
        quick: slint::Weak<crate::QuickWindow>,
        pending_add: PendingAdd,
        pending_space: PendingSpace,
        commands: UnboundedSender<Command>,
    ) -> Self {
        Self {
            ui,
            quick,
            filter: std::sync::Arc::new(std::sync::Mutex::new(None)),
            pending_add,
            pending_space,
            commands,
            progress: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }

    fn set_downloads(&self, downloads: &[Download], filter: Option<&str>) {
        if let Ok(mut stored) = self.filter.lock() {
            *stored = filter.map(str::to_owned);
        }
        let visible = downloads
            .iter()
            .filter(|download| filter.is_none_or(|name| download.category == name));
        let summary = list_summary(visible.clone());
        let summary_all = list_summary(downloads.iter());
        let any_stopped = downloads.iter().any(Download::stopped);

        let mut progress_values = Vec::with_capacity(downloads.len());
        if let Ok(mut progress) = self.progress.lock() {
            for download in downloads {
                let raw = download.progress();
                let stored = progress.entry(download.gid.clone()).or_insert(raw);
                if raw > *stored {
                    *stored = raw;
                }
                progress_values.push(*stored);
            }
            progress.retain(|gid, _| downloads.iter().any(|download| &download.gid == gid));
        } else {
            progress_values = downloads.iter().map(Download::progress).collect();
        }

        let rows: Vec<crate::DownloadRow> = downloads
            .iter()
            .zip(progress_values.iter())
            .filter(|(download, _)| filter.is_none_or(|name| download.category == name))
            .map(|(download, progress)| download_row(download, *progress))
            .collect();
        let quick_rows: Vec<crate::DownloadRow> = downloads
            .iter()
            .zip(progress_values.iter())
            .rev()
            .take(QUICK_ROWS)
            .map(|(download, progress)| download_row(download, *progress))
            .collect();

        let category_counts: Vec<(String, i32)> = {
            let mut names = Vec::new();
            for download in downloads {
                if !names.iter().any(|name| name == &download.category) {
                    names.push(download.category.clone());
                }
            }
            names
                .into_iter()
                .map(|name| {
                    let count = downloads
                        .iter()
                        .filter(|download| download.category == name)
                        .count();
                    (name, count as i32)
                })
                .collect()
        };
        let total_downloads = downloads.len() as i32;
        let (quick_running, quick_queued, quick_paused, quick_failed) = quick_counts(&quick_rows);
        let window_downloads = downloads.to_vec();
        let window_progress = progress_values.clone();

        let weak = self.ui.clone();
        let quick = self.quick.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                let categories: Vec<crate::CategoryRow> = ui
                    .get_categories()
                    .iter()
                    .map(|mut category| {
                        category.count = category_counts
                            .iter()
                            .find(|(name, _)| name == category.name.as_str())
                            .map(|(_, count)| *count)
                            .unwrap_or(0);
                        category
                    })
                    .collect();
                ui.set_categories(slint::ModelRc::new(slint::VecModel::from(categories)));
                ui.set_total_downloads(total_downloads);
                ui.set_downloads(slint::ModelRc::new(slint::VecModel::from(rows)));
                ui.set_summary(summary.into());
                if !any_stopped {
                    // No row is waiting for space, so an old banner would be
                    // stale. A fresh incident sets it again.
                    ui.set_space_message("".into());
                    ui.set_space_tone(0);
                }
            }
            if let Some(quick) = quick.upgrade() {
                quick.set_downloads(slint::ModelRc::new(slint::VecModel::from(quick_rows)));
                quick.set_summary(summary_all.into());
                quick.set_running_count(quick_running);
                quick.set_queued_count(quick_queued);
                quick.set_paused_count(quick_paused);
                quick.set_failed_count(quick_failed);
            }
            crate::windows::sync(&window_downloads, &window_progress);
        });
        if let Err(error) = result {
            debug!(%error, "could not send a download update to the window");
        }
    }

    /// Show a short message. Tone: 0 info, 1 warning, 2 danger.
    fn notify(&self, notice: &str, tone: i32) {
        let notice = notice.to_owned();
        let weak = self.ui.clone();
        let quick = self.quick.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_notice_tone(tone);
                ui.set_notice(notice.clone().into());
            }
            if let Some(quick) = quick.upgrade() {
                quick.set_notice_tone(tone);
                quick.set_notice(notice.into());
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not send a notice to the window");
        }
    }

    /// The add dialog has done its job. Close it and forget any parked
    /// browser details so they cannot follow a later, unrelated add.
    fn add_done(&self) {
        self.add_done_for(None);
    }

    /// Close the Add window that asked for this request, if there is one.
    fn add_done_for(&self, key: Option<u64>) {
        let weak = self.ui.clone();
        let quick = self.quick.clone();
        let pending_add = self.pending_add.clone();
        let result = slint::invoke_from_event_loop(move || {
            crate::windows::close_add(key);
            if let Ok(mut slot) = pending_add.lock() {
                *slot = None;
            }
            if let Some(ui) = weak.upgrade() {
                ui.set_add_open(false);
                ui.set_add_url("".into());
                ui.set_add_error("".into());
            }
            if let Some(quick) = quick.upgrade() {
                quick.set_add_error("".into());
                quick.set_mode(1);
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not close the add dialog");
        }
    }

    /// The checked details for the Add window are ready.
    fn add_prepared(&self, prepared: PreparedAdd) {
        let result = slint::invoke_from_event_loop(move || {
            crate::windows::add_prepared(prepared);
        });
        if let Err(error) = result {
            debug!(%error, "could not fill in the Add window");
        }
    }

    /// The link could not be checked. Keep the Add window open so the user
    /// can correct the link or cancel.
    fn add_failed_for(&self, key: u64, message: &str) {
        let message = message.to_owned();
        let result = slint::invoke_from_event_loop(move || {
            crate::windows::add_failed(key, &message);
        });
        if let Err(error) = result {
            debug!(%error, "could not report the Add window failure");
        }
    }

    /// The drive is too full. Show the reason inside the Add window instead
    /// of opening a second dialog.
    fn add_space_error(&self, key: u64, message: &str) {
        let message = message.to_owned();
        let result = slint::invoke_from_event_loop(move || {
            crate::windows::add_space_error(key, &message);
        });
        if let Err(error) = result {
            debug!(%error, "could not report the space check");
        }
    }

    /// A drive is too full for a new download. Park the request and open the
    /// folder choice; nothing is written until the user answers.
    fn space_needed(&self, message: &str, request: AddRequest) {
        let message = message.to_owned();
        let weak = self.ui.clone();
        let quick = self.quick.clone();
        let pending_space = self.pending_space.clone();
        let commands = self.commands.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Ok(mut slot) = pending_space.lock() {
                *slot = Some(request);
            }
            let Some(ui) = weak.upgrade() else { return };
            ui.set_add_open(false);
            ui.set_add_url("".into());
            ui.set_add_error("".into());
            // Only the dialog carries this message. Cancelling it must leave
            // no warning behind in the list.
            ui.set_space_text(message.clone().into());
            ui.set_space_open(true);
            crate::show_main_window(&ui);
            let _ = commands.send(Command::Visible(true));
            if let Some(quick) = quick.upgrade() {
                quick.set_notice_tone(1);
                quick.set_notice(message.into());
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not open the space dialog");
        }
    }

    /// A drive crossed its floor and the affected rows were stopped. Warn
    /// once; use a notification-area balloon when the window is hidden.
    fn space_alert(&self, drive: &str) {
        let message = format!(
            "Not enough space on {drive} · downloads using it are stopped until space is free."
        );
        let tray = message.clone();
        let weak = self.ui.clone();
        let quick = self.quick.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_space_message(message.clone().into());
                ui.set_space_tone(1);
                if !ui.window().is_visible() {
                    platform::tray_notice("Not enough space", &tray);
                }
            }
            if let Some(quick) = quick.upgrade() {
                quick.set_notice_tone(1);
                quick.set_notice(message.into());
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not show the disk warning");
        }
    }

    /// A drive could not be read three times in a row. The affected rows are
    /// already stopped; this says why and warns once.
    fn drive_unavailable(&self, drive: &str) {
        let message = format!("{DRIVE_UNAVAILABLE} · downloads on {drive} are stopped.");
        let tray = message.clone();
        let weak = self.ui.clone();
        let quick = self.quick.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_space_message(message.clone().into());
                ui.set_space_tone(2);
                if !ui.window().is_visible() {
                    platform::tray_notice(DRIVE_UNAVAILABLE, &tray);
                }
            }
            if let Some(quick) = quick.upgrade() {
                quick.set_notice_tone(2);
                quick.set_notice(message.into());
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not show the drive warning");
        }
    }

    /// Enough space came back for the stopped rows. They stay stopped until
    /// the user chooses Resume; this only says the drive is ready.
    fn space_recovered(&self, drive: &str) {
        let message =
            format!("Space is available again on {drive} · stopped downloads can resume.");
        let weak = self.ui.clone();
        let quick = self.quick.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_space_message(message.clone().into());
                ui.set_space_tone(0);
            }
            if let Some(quick) = quick.upgrade() {
                quick.set_notice_tone(0);
                quick.set_notice(message.into());
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not show the recovered-space message");
        }
    }

    /// Confirm discarding an unfinished file, with the space it will free.
    fn discard_ready(&self, gid: &str, name: &str, bytes: u64) {
        let gid = gid.to_owned();
        let name = name.to_owned();
        let note = if bytes == 0 {
            "No unfinished data was found. The link stays in the list so you can start over."
                .to_owned()
        } else {
            format!(
                "This deletes the unfinished file and frees {}. The link stays in the list so you can start over.",
                model::human_bytes(bytes)
            )
        };
        let weak = self.ui.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_confirm_gid(gid.into());
                ui.set_confirm_name(name.into());
                ui.set_confirm_note(note.into());
                ui.set_confirm_can_delete(false);
                ui.set_confirm_discard(true);
                ui.set_confirm_open(true);
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not open the discard dialog");
        }
    }

    /// The add-on just told us it is loaded. Mark the setup dialog as done.
    fn browser_hello(&self) {
        let weak = self.ui.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_browser_connected(true);
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not send the browser connection state to the window");
        }
    }

    /// A browser download is ready to add. Hand it to the Add window with the
    /// signed-in details; nothing starts until the user presses Download.
    fn browser_add(&self, request: AddRequest) {
        let weak = self.ui.clone();
        let result = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            // A handoff owns the add flow from here. Close the main dialog so
            // two forms cannot fight over the same link.
            ui.set_add_open(false);
            ui.set_add_url("".into());
            ui.set_add_error("".into());
            let categories = ui.get_categories().iter().collect();
            crate::windows::open_add(
                request,
                categories,
                crate::platform::PopupTarget::CursorMonitor,
            );
        });
        if let Err(error) = result {
            debug!(%error, "could not ask the Add window to show a browser download");
        }
    }

    /// Bring the window back when another copy of the app asks for it.
    fn activate(&self) {
        let weak = self.ui.clone();
        let quick = self.quick.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(quick) = quick.upgrade() {
                let _ = quick.hide();
            }
            if let Some(ui) = weak.upgrade() {
                crate::show_main_window(&ui);
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not send a show request to the window");
        }
    }

    fn filter(&self) -> Option<String> {
        self.filter.lock().ok().and_then(|filter| filter.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_numbers_accept_strings_and_numbers() {
        assert_eq!(number(Some(&json!("1234"))), 1234);
        assert_eq!(number(Some(&json!(5678))), 5678);
        assert_eq!(number(Some(&json!(null))), 0);
        assert_eq!(number(None), 0);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_popup_note_counts_the_visible_states() {
        let (rows, _, _, _) = crate::preview::data("states");
        // One downloading plus one retrying count as running; the queued row,
        // the paused row and the stopped row each count once.
        assert_eq!(quick_counts(&rows), (2, 1, 2, 1));
    }

    #[test]
    fn a_completed_download_is_full() {
        let mut download = Download::new("1".into(), "file.bin".into(), "Other");
        download.total = 100;
        download.completed = 40;
        apply_status(
            &mut download,
            &json!({
                "status": "complete",
                "totalLength": "100",
                "completedLength": "100",
                "downloadSpeed": "0"
            }),
        );
        assert_eq!(download.state, State::Complete);
        assert_eq!(download.progress(), 1.0);
    }

    #[test]
    fn a_paused_download_keeps_the_size_the_add_window_learned() {
        let mut download = Download::new("1".into(), "file.bin".into(), "Other");
        download.total = 20 * 1024 * 1024;
        apply_status(
            &mut download,
            &json!({
                "status": "paused",
                "totalLength": "0",
                "completedLength": "0",
                "downloadSpeed": "0"
            }),
        );
        assert_eq!(download.state, State::Paused);
        assert_eq!(download.total, 20 * 1024 * 1024);
    }

    #[test]
    fn a_running_download_takes_its_name_from_the_saved_path() {
        let mut download = Download::new("1".into(), "old.bin".into(), "Other");
        apply_status(
            &mut download,
            &json!({
                "status": "active",
                "totalLength": "100",
                "completedLength": "10",
                "downloadSpeed": "2048",
                "errorCode": "0",
                "files": [{ "path": "C:\\Downloads\\নতুন-ফাইল.pdf" }]
            }),
        );
        assert_eq!(download.name, "নতুন-ফাইল.pdf");
        assert_eq!(download.path.as_deref(), Some("C:\\Downloads\\নতুন-ফাইল.pdf"));
    }

    #[test]
    fn failed_downloads_carry_a_plain_reason() {
        let mut download = Download::new("1".into(), "file.bin".into(), "Other");
        apply_status(
            &mut download,
            &json!({ "status": "error", "errorCode": "9" }),
        );
        assert_eq!(download.state, State::Failed);
        assert!(download.failure_text(9).contains("free space"));
    }

    #[test]
    fn category_follows_the_longest_matching_folder() {
        let mut settings = Settings::default();
        settings.set_category_folder(
            "Documents",
            "C:\\Downloads\\NH Downloader\\Documents".into(),
        );
        let value =
            json!({ "files": [{ "path": "C:\\Downloads\\NH Downloader\\Documents\\a.pdf" }] });
        assert_eq!(category_for_path(&settings, &value), "Documents");
        let value = json!({ "files": [{ "path": "C:\\Downloads\\NH Downloader\\Other\\a.pdf" }] });
        assert_eq!(category_for_path(&settings, &value), "Other");
    }

    #[test]
    fn restored_rows_keep_the_folder_they_actually_use() {
        let mut settings = Settings::default();
        let category = settings.folder_for("Other");
        // A normal category download keeps its category folder.
        let (finished, write) = restored_folders(&settings, "Other", category.to_str());
        assert_eq!(finished, category);
        assert_eq!(write, None);
        // A download the user put in an explicit folder stays there.
        let explicit = std::env::temp_dir().join("nh-explicit-folder");
        let (finished, write) = restored_folders(&settings, "Other", explicit.to_str());
        assert_eq!(finished, explicit);
        assert_eq!(write, None);
        // Bytes in the unfinished-files folder still finish in the category.
        let partial = std::env::temp_dir().join("nh-partial-folder");
        settings.partial_folder = partial.clone();
        let (finished, write) = restored_folders(&settings, "Other", partial.to_str());
        assert_eq!(finished, category);
        assert_eq!(write, Some(partial));
        // No folder from the engine falls back to the category.
        let (finished, write) = restored_folders(&settings, "Other", None);
        assert_eq!(finished, category);
        assert_eq!(write, None);
    }

    #[test]
    fn filenames_from_the_browser_are_stripped_to_a_name() {
        assert_eq!(
            clean_filename("C:\\Users\\me\\Downloads\\photo.jpg"),
            Some("photo.jpg".to_owned())
        );
        assert_eq!(clean_filename(".."), None);
        assert_eq!(clean_filename(""), None);
    }

    #[test]
    fn unsafe_headers_are_rejected() {
        assert!(is_safe_header("Authorization", "Bearer x"));
        assert!(!is_safe_header("Bad Header", "x"));
        assert!(!is_safe_header("Cookie", "a=b\r\nX: y"));
    }

    #[test]
    fn debug_output_drops_signed_browser_details() {
        let request = AddRequest {
            url: "https://example.com/file".to_owned(),
            cookies: Some("session=secret".to_owned()),
            headers: vec![("Authorization".to_owned(), "Bearer secret".to_owned())],
            ..AddRequest::default()
        };
        let text = format!("{request:?}");
        assert!(!text.contains("session=secret"));
        assert!(!text.contains("Bearer secret"));
        assert!(text.contains("header_count: 1"));
    }

    #[tokio::test]
    async fn removing_an_unfinished_download_deletes_the_file_and_marker() {
        let dir = std::env::temp_dir()
            .join("nh-downloader-tests")
            .join(format!("remove-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test folder");
        let file = dir.join("part.bin");
        let marker = dir.join("part.bin.aria2");
        std::fs::write(&file, b"partial").expect("partial file");
        std::fs::write(&marker, b"resume").expect("resume marker");

        let mut download = Download::new("1".into(), "part.bin".into(), "Other");
        download.path = Some(file.display().to_string());
        remove_unfinished_files(&download).await;

        assert!(!file.exists());
        assert!(!marker.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn removing_a_row_keeps_a_same_named_file_without_its_marker() {
        let dir = std::env::temp_dir()
            .join("nh-downloader-tests")
            .join(format!("keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test folder");
        let file = dir.join("mine.bin");
        std::fs::write(&file, b"the user's own file").expect("user file");

        let mut download = Download::new("1".into(), "mine.bin".into(), "Other");
        download.path = Some(file.display().to_string());
        remove_unfinished_files(&download).await;
        assert!(file.exists());

        // A discard is an explicit request for this row's data, so it may
        // remove the file even when the marker is already gone.
        remove_partial_files(&file, true);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stopped_row_names_its_drive_and_waits_for_space() {
        let mut download = Download::new("1".into(), "film.mkv".into(), "Video");
        download.state = State::Stopped;
        download.stopped_drive = Some("C:".to_owned());
        download.can_resume = true;
        let row = download_row(&download, 0.4);
        assert_eq!(row.status, "Stopped");
        assert_eq!(row.state, 6);
        assert_eq!(row.stop_reason, "Not enough space on C:");
        assert!(row.can_resume);
        assert!(!row.can_delete);
        assert!(download.meta_text().contains("Not enough space on C:"));
    }

    #[test]
    fn an_unreadable_drive_refuses_the_add() {
        assert_eq!(space_refusal(None), Some(SPACE_UNKNOWN.to_owned()));

        let bad = disk::SpaceVerdict {
            drive: "C:".into(),
            remaining: 45 * 1024 * 1024 * 1024,
            free: 37 * 1024 * 1024 * 1024,
            floor: 10 * 1024 * 1024 * 1024,
            promised: 0,
            available: 37 * 1024 * 1024 * 1024,
            needed: 55 * 1024 * 1024 * 1024,
            ok: false,
        };
        assert!(space_refusal(Some(&bad))
            .expect("refused")
            .contains("Not enough space"));

        let good = disk::SpaceVerdict { ok: true, ..bad };
        assert_eq!(space_refusal(Some(&good)), None);
    }

    #[test]
    fn resume_refuses_a_failed_read_a_full_drive_and_a_thin_buffer() {
        let floor = 10 * 1024 * 1024 * 1024;
        let buffer = 2 * 1024 * 1024 * 1024;
        assert_eq!(
            resume_space_check(None, buffer),
            Err(SPACE_UNKNOWN.to_owned())
        );

        let full = disk::SpaceVerdict {
            drive: "C:".into(),
            remaining: 5,
            free: floor,
            floor,
            promised: 0,
            available: floor,
            needed: floor + 5,
            ok: false,
        };
        assert!(resume_space_check(Some(&full), buffer).is_err());

        let thin = disk::SpaceVerdict { ok: true, ..full };
        assert!(resume_space_check(Some(&thin), buffer).is_err());

        let ready = disk::SpaceVerdict {
            free: floor + buffer + 1,
            available: floor + buffer + 1,
            ..thin
        };
        assert_eq!(resume_space_check(Some(&ready), buffer), Ok(()));
    }

    #[test]
    fn a_drive_that_is_not_available_has_its_own_reason() {
        let mut download = Download::new("1".into(), "film.mkv".into(), "Video");
        download.state = State::Stopped;
        download.stopped_drive = Some("C:".to_owned());
        download.stop_reason = Some(DRIVE_UNAVAILABLE.to_owned());
        let row = download_row(&download, 0.4);
        assert_eq!(row.stop_reason, DRIVE_UNAVAILABLE);
        assert_eq!(download.meta_text(), DRIVE_UNAVAILABLE);
    }

    #[test]
    fn a_missing_resume_marker_offers_start_over() {
        assert!(needs_start_over(true, false));
        assert!(!needs_start_over(true, true));
        assert!(!needs_start_over(false, false));
        let mut download = Download::new("1".into(), "film.mkv".into(), "Video");
        download.state = State::Failed;
        download.error_code = model::INTERRUPTED;
        let row = download_row(&download, 0.4);
        assert!(row.start_over);
        assert!(row.failure.contains("interrupted"));
    }

    #[test]
    fn a_retry_after_an_interruption_starts_from_zero() {
        let mut download = Download::new("1".into(), "film.mkv".into(), "Video");
        download.url = "https://example.com/film.mkv".to_owned();
        download.state = State::Failed;
        download.error_code = model::INTERRUPTED;
        download.completed = 500;
        download.total = 1000;
        let request = request_for_retry(&download);
        assert_eq!(request.completed, 0);
        assert_eq!(request.size, Some(1000));
        assert_eq!(request.replace_gid.as_deref(), Some("1"));

        download.error_code = 6;
        let request = request_for_retry(&download);
        assert_eq!(request.completed, 500);
    }

    #[test]
    fn promised_bytes_only_counts_downloads_on_the_same_drive() {
        let folder = std::env::temp_dir().join("nh-promised");
        let mut first = Download::new("a".into(), "a.bin".into(), "Other");
        first.folder = Some(folder.display().to_string());
        first.total = 100;
        first.completed = 40;
        first.state = State::Downloading;
        let mut second = Download::new("b".into(), "b.bin".into(), "Other");
        second.folder = Some(folder.display().to_string());
        second.total = 50;
        second.completed = 10;
        second.state = State::Queued;
        let mut done = Download::new("c".into(), "c.bin".into(), "Other");
        done.folder = Some(folder.display().to_string());
        done.total = 500;
        done.completed = 500;
        done.state = State::Complete;
        let mut other = Download::new("d".into(), "d.bin".into(), "Other");
        // A rooted path stays on the same Windows drive, so pick a path with
        // another drive prefix there. The check only compares roots.
        other.folder = Some(
            if cfg!(windows) {
                "D:\\nh-promised-other"
            } else {
                "/definitely/another/volume"
            }
            .to_owned(),
        );
        other.total = 900;
        other.state = State::Downloading;

        let promised = promised_bytes(&[first, second, done, other], &folder, "a");
        assert_eq!(promised, 40);
    }

    #[cfg(windows)]
    #[test]
    fn a_cross_drive_move_counts_the_bytes_it_copies() {
        let mut download = Download::new("a".into(), "a.bin".into(), "Other");
        download.folder = Some("C:\\Downloads".to_owned());
        download.completed = 700;
        let rows = [download];
        assert_eq!(moving_bytes(&rows, "a", Path::new("C:\\Other")), 0);
        assert_eq!(moving_bytes(&rows, "a", Path::new("D:\\Downloads")), 700);
        assert_eq!(
            moving_bytes(&rows, "missing", Path::new("D:\\Downloads")),
            0
        );
    }

    #[tokio::test]
    async fn pause_timeouts_are_reported_as_a_stuck_component() {
        let gids = vec!["a".to_owned(), "b".to_owned()];
        let ok = pause_with(&gids, |_| async { Ok(()) }, Duration::from_millis(50)).await;
        assert!(ok);

        // A refusal is still an answer, so it must not restart the process.
        let refused = pause_with(
            &gids,
            |_| async { Err(anyhow::anyhow!("already finished")) },
            Duration::from_millis(50),
        )
        .await;
        assert!(refused);

        let stuck = pause_with(
            &gids,
            |_| async {
                std::future::pending::<()>().await;
                Ok(())
            },
            Duration::from_millis(10),
        )
        .await;
        assert!(!stuck);
    }

    #[cfg(windows)]
    #[test]
    fn a_restart_keeps_downloads_on_other_drives_moving() {
        let mut here = Download::new("a".into(), "a.bin".into(), "Other");
        here.folder = Some("C:\\Downloads".to_owned());
        here.state = State::Downloading;
        let mut elsewhere = Download::new("b".into(), "b.bin".into(), "Other");
        elsewhere.folder = Some("D:\\Downloads".to_owned());
        elsewhere.state = State::Queued;
        let mut stopped = Download::new("c".into(), "c.bin".into(), "Other");
        stopped.folder = Some("C:\\Downloads".to_owned());
        stopped.state = State::Stopped;
        // A stopped row on a healthy drive still waits for the user.
        let mut stopped_elsewhere = Download::new("d".into(), "d.bin".into(), "Other");
        stopped_elsewhere.folder = Some("D:\\Downloads".to_owned());
        stopped_elsewhere.state = State::Stopped;

        let gids = restore_gids(&[here, elsewhere, stopped, stopped_elsewhere], "C:");
        assert_eq!(gids, vec!["b".to_owned()]);
        let gids = restore_gids(&[], "");
        assert!(gids.is_empty());
    }

    #[tokio::test]
    async fn an_orphan_partial_file_is_marked_for_start_over() {
        let dir = std::env::temp_dir()
            .join("nh-downloader-tests")
            .join(format!("orphan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test folder");
        let orphan = dir.join("orphan.bin");
        let healthy = dir.join("healthy.bin");
        std::fs::write(&orphan, b"partial").expect("orphan");
        std::fs::write(&healthy, b"partial").expect("healthy");
        std::fs::write(dir.join("healthy.bin.aria2"), b"resume").expect("marker");

        let mut downloads = vec![
            Download::new("a".into(), "orphan.bin".into(), "Other"),
            Download::new("b".into(), "healthy.bin".into(), "Other"),
        ];
        downloads[0].path = Some(orphan.display().to_string());
        downloads[1].path = Some(healthy.display().to_string());
        reconcile_downloads(&mut downloads).await;

        assert_eq!(downloads[0].state, State::Failed);
        assert_eq!(downloads[0].error_code, model::INTERRUPTED);
        assert_eq!(downloads[1].state, State::Queued);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_summary_names_stopped_downloads() {
        let mut stopped = Download::new("a".into(), "a.bin".into(), "Other");
        stopped.state = State::Stopped;
        let mut done = Download::new("b".into(), "b.bin".into(), "Other");
        done.state = State::Complete;
        let summary = list_summary([&stopped, &done]);
        assert!(summary.contains("1 stopped"));
        assert!(summary.contains("1 completed"));
    }

    #[test]
    fn a_target_uses_the_category_folder_unless_one_was_chosen() {
        let settings = Settings::default();
        let request = AddRequest {
            url: "https://example.com/clip.mp4".to_owned(),
            category: Some("Video".to_owned()),
            filename: Some("clip.mp4".to_owned()),
            ..AddRequest::default()
        };
        let target = resolve_target(&settings, &request);
        assert_eq!(target.filename, "clip.mp4");
        assert_eq!(target.category, "Video");
        assert_eq!(target.finished_folder, settings.folder_for("Video"));
        assert_eq!(target.write_folder, target.finished_folder);

        let chosen = std::env::temp_dir()
            .join("nh-downloader-tests")
            .join("chosen");
        let request = AddRequest {
            folder: Some(chosen.clone()),
            write_folder: Some(chosen.clone()),
            ..request
        };
        let target = resolve_target(&settings, &request);
        assert_eq!(target.finished_folder, chosen);
        assert_eq!(target.write_folder, chosen);
    }

    #[test]
    fn existing_file_choices_override_the_saved_defaults() {
        let schema = settings::load_embedded().expect("schema");
        let settings = Settings::default();
        let folder = std::env::temp_dir();

        let request = AddRequest {
            existing: Some(ExistingFile::Rename),
            ..AddRequest::default()
        };
        let options = download_options(&settings, &schema, &request, &folder, "file.bin", false);
        assert_eq!(
            options.get("allow-overwrite").and_then(Value::as_str),
            Some("false")
        );
        assert_eq!(
            options.get("auto-file-renaming").and_then(Value::as_str),
            Some("true")
        );

        let request = AddRequest {
            existing: Some(ExistingFile::Replace),
            ..request
        };
        let options = download_options(&settings, &schema, &request, &folder, "file.bin", false);
        assert_eq!(
            options.get("allow-overwrite").and_then(Value::as_str),
            Some("true")
        );
        assert_eq!(
            options.get("auto-file-renaming").and_then(Value::as_str),
            Some("false")
        );

        // Retries and folder changes keep the saved default.
        let request = AddRequest {
            existing: None,
            ..request
        };
        let options = download_options(&settings, &schema, &request, &folder, "file.bin", false);
        let saved_overwrite =
            settings::find(&schema, "allow-overwrite").map(|def| settings.value(def));
        assert_eq!(
            options.get("allow-overwrite").and_then(Value::as_str),
            saved_overwrite
        );
    }
}
