//! Wires the window to the download component and keeps the list fresh.
//!
//! All engine and network work happens on the async runtime. The UI is only
//! touched from the event loop through [`UiUpdater`].

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;
use tokio::time::MissedTickBehavior;
use tracing::{debug, info, warn};

use slint::{ComponentHandle, Model};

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
const RESERVE_FAILED: &str =
    "This download can't be saved. Check that the folder has enough free space.";

const POLL_INTERVAL: Duration = Duration::from_millis(500);
const START_ATTEMPTS: usize = 3;
const READY_TIMEOUT: Duration = Duration::from_secs(8);
/// Newest rows kept in the small popup. The main window still shows them all.
const QUICK_ROWS: usize = 8;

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
            .finish()
    }
}

/// A browser handoff waiting for the user to confirm it in the Add dialog.
/// The worker parks the request here and the UI callback picks it up, so the
/// signed-in details survive the round trip through the popup.
pub type PendingAdd = std::sync::Arc<std::sync::Mutex<Option<AddRequest>>>;

/// A running app backend. Dropping it stops the background component.
pub struct Backend {
    pub handle: BackendHandle,
    engine: Engine,
    _client: RpcClient,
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

    pub fn apply_settings(&self, settings: Settings) -> bool {
        self.commands
            .send(Command::ApplySettings(Box::new(settings)))
            .is_ok()
    }

    pub fn row_toggle(&self, gid: String) -> bool {
        self.commands.send(Command::RowToggle(gid)).is_ok()
    }

    pub fn row_retry(&self, gid: String) -> bool {
        self.commands.send(Command::RowRetry(gid)).is_ok()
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

/// Start the engine, connect, and launch the background update worker.
pub async fn start(
    ui: slint::Weak<crate::AppWindow>,
    quick: slint::Weak<crate::QuickWindow>,
    settings: Settings,
    schema: Vec<OptionDef>,
    pending_add: PendingAdd,
) -> Result<Backend> {
    let data_dir = platform::data_dir();
    let download_dir = settings.folder_for("Other");
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("creating {}", data_dir.display()))?;
    std::fs::create_dir_all(&download_dir)
        .with_context(|| format!("creating {}", download_dir.display()))?;

    let binary = platform::engine_binary()?;
    let mut last_error = None;

    for attempt in 1..=START_ATTEMPTS {
        let port = engine::free_local_port()?;
        let secret = engine::generate_secret();
        let max_concurrent = settings::find(&schema, "max-concurrent-downloads")
            .and_then(|def| settings.value(def).parse::<usize>().ok())
            .unwrap_or(5);
        let cfg = EngineConfig {
            binary: binary.clone(),
            port,
            secret: secret.clone(),
            download_dir: download_dir.clone(),
            session_file: data_dir.join("session.txt"),
            log_file: data_dir.join("engine.log"),
            resume: true,
            max_concurrent,
            extra_args: settings.restart_options(&schema),
        };

        let mut engine = Engine::spawn(&cfg)?;
        let (notification_tx, notification_rx) = mpsc::unbounded_channel();
        match wait_until_ready(&mut engine, port, secret, notification_tx).await {
            Ok(client) => {
                info!(port, "download component is ready");
                let downloads = restore_downloads(&client, &settings).await;
                let (command_tx, command_rx) = mpsc::unbounded_channel();
                let updater = UiUpdater::new(ui, quick, pending_add);
                tokio::spawn(run_worker(
                    client.clone(),
                    updater,
                    command_rx,
                    settings,
                    schema,
                    downloads,
                ));
                tokio::spawn(forward_notifications(notification_rx, command_tx.clone()));

                let token = engine::generate_secret();
                if let Err(error) = write_host_token(&token) {
                    warn!(%error, "the browser helper token could not be written");
                }
                crate::ipc::start(command_tx.clone(), token);
                return Ok(Backend {
                    handle: BackendHandle {
                        commands: command_tx,
                    },
                    engine,
                    _client: client,
                });
            }
            Err(error) => {
                warn!(attempt, %error, "download component did not become ready");
                last_error = Some(error);
                engine.stop().await;
            }
        }
    }

    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("the download component did not start")))
}

impl Backend {
    /// Ask the worker to save the unfinished list first, then stop the engine.
    pub async fn shutdown(self) {
        let (reply, answer) = oneshot::channel();
        if self.handle.commands.send(Command::Shutdown(reply)).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(3), answer).await;
        }
        self.engine.stop().await;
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
            Ok(client) => match client.call("aria2.getVersion", Vec::new()).await {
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
        "files"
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
        match client.call(method, params).await {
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
    /// A link from the browser helper. It opens the Add dialog and waits for
    /// the user to press Add; it never starts a download on its own.
    BrowserAdd(AddRequest),
    ApplySettings(Box<Settings>),
    RowToggle(String),
    RowRetry(String),
    RowRemove {
        gid: String,
        delete_file: bool,
    },
    RowOpen(String),
    RowShowInFolder(String),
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
    client: RpcClient,
    ui: UiUpdater,
    mut commands: UnboundedReceiver<Command>,
    mut settings: Settings,
    schema: Vec<OptionDef>,
    mut downloads: Vec<Download>,
) {
    let mut ticker = tokio::time::interval(POLL_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut list_lost = false;
    let mut visible = true;
    let mut filter: Option<String> = None;
    ui.set_downloads(&downloads, filter.as_deref());

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                if visible {
                    refresh(&client, &mut downloads, &mut list_lost, &ui, settings.reserve_space(&schema)).await;
                }
            }
            command = commands.recv() => {
                match command {
                    Some(Command::Add { request }) => {
                        match add(&client, &settings, &schema, &request).await {
                            Ok(download) => {
                                info!("download added");
                                downloads.push(download);
                                ui.set_downloads(&downloads, filter.as_deref());
                                ui.notify("Download added", 0);
                            }
                            Err(error) => {
                                warn!(%error, "adding a download failed");
                                ui.notify(ADD_FAILED, 2);
                            }
                        }
                    }
                    Some(Command::BrowserAdd(request)) => {
                        visible = true;
                        info!("browser download is waiting for confirmation");
                        ui.browser_add(request);
                    }
                    Some(Command::ApplySettings(next)) => {
                        match apply_instant_options(&client, &settings, &next, &schema).await {
                            Ok(()) => settings = *next,
                            Err(error) => {
                                warn!(%error, "applying settings failed");
                                ui.notify(SETTINGS_FAILED, 2);
                            }
                        }
                    }
                    Some(Command::RowToggle(gid)) => {
                        match toggle(&client, &downloads, &gid).await {
                            Ok(()) => {}
                            Err(error) => {
                                warn!(%error, "pausing or resuming a row failed");
                                ui.notify(ACTION_FAILED, 2);
                            }
                        }
                        refresh(&client, &mut downloads, &mut list_lost, &ui, settings.reserve_space(&schema)).await;
                    }
                    Some(Command::RowRetry(gid)) => {
                        let target = downloads
                            .iter()
                            .find(|download| download.gid == gid)
                            .cloned();
                        match target {
                            Some(target) => match retry(&client, &settings, &schema, &target).await {
                                Ok(download) => {
                                    if let Some(slot) = downloads
                                        .iter_mut()
                                        .find(|existing| existing.gid == gid)
                                    {
                                        *slot = download;
                                    }
                                    ui.set_downloads(&downloads, filter.as_deref());
                                }
                                Err(error) => {
                                    warn!(%error, "retrying a row failed");
                                    ui.notify(RETRY_FAILED, 2);
                                }
                            },
                            None => ui.notify(ACTION_FAILED, 2),
                        }
                        refresh(&client, &mut downloads, &mut list_lost, &ui, settings.reserve_space(&schema)).await;
                    }
                    Some(Command::RowRemove { gid, delete_file }) => {
                        let target = downloads
                            .iter()
                            .find(|download| download.gid == gid)
                            .cloned();
                        match target {
                            Some(target) => match remove_download(&client, &target, delete_file).await {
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
                            None => ui.notify(ACTION_FAILED, 2),
                        }
                        refresh(&client, &mut downloads, &mut list_lost, &ui, settings.reserve_space(&schema)).await;
                    }
                    Some(Command::RowOpen(gid)) => {
                        open_row(&downloads, &gid, false, &ui).await;
                    }
                    Some(Command::RowShowInFolder(gid)) => {
                        open_row(&downloads, &gid, true, &ui).await;
                    }
                    Some(Command::PauseAll) => {
                        if let Err(error) = client.call("aria2.pauseAll", Vec::new()).await {
                            warn!(%error, "pausing all downloads failed");
                            ui.notify(ACTION_FAILED, 2);
                        }
                        refresh(&client, &mut downloads, &mut list_lost, &ui, settings.reserve_space(&schema)).await;
                    }
                    Some(Command::ResumeAll) => {
                        if let Err(error) = client.call("aria2.unpauseAll", Vec::new()).await {
                            warn!(%error, "resuming all downloads failed");
                            ui.notify(ACTION_FAILED, 2);
                        }
                        refresh(&client, &mut downloads, &mut list_lost, &ui, settings.reserve_space(&schema)).await;
                    }
                    Some(Command::Refresh) => {
                        if visible {
                            refresh(&client, &mut downloads, &mut list_lost, &ui, settings.reserve_space(&schema)).await;
                        }
                    }
                    Some(Command::Visible(next)) => {
                        visible = next;
                        if visible {
                            refresh(&client, &mut downloads, &mut list_lost, &ui, settings.reserve_space(&schema)).await;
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
                        if let Err(error) = client.call("aria2.saveSession", Vec::new()).await {
                            warn!(%error, "saving the unfinished list failed");
                        }
                        let _ = reply.send(());
                        break;
                    }
                    None => break,
                }
            }
        }
    }
}

async fn add(
    client: &RpcClient,
    settings: &Settings,
    schema: &[OptionDef],
    request: &AddRequest,
) -> Result<Download> {
    if !model::is_supported_link(&request.url) {
        bail!("unsupported link");
    }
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
    let folder = settings.folder_for(&category);

    let mut options = Map::new();
    options.insert("dir".to_owned(), json!(folder.display().to_string()));
    options.insert("out".to_owned(), json!(filename));
    for (name, value) in settings.each_download_options(schema) {
        if engine::is_allowed_startup_option(&name) {
            options.insert(name, json!(value));
        }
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

    let params = vec![json!([request.url]), Value::Object(options)];
    let gid = client
        .call("aria2.addUri", params)
        .await
        .context("the component refused the link")?;
    let Some(gid) = gid.as_str() else {
        bail!("the component returned no identifier");
    };
    let reserve = settings.reserve_space(schema);
    let mut download = Download::new(gid.to_owned(), filename, category);
    download.url = request.url.clone();
    download.reserved = !reserve;
    Ok(download)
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
        .call("aria2.changeGlobalOption", vec![Value::Object(changed)])
        .await?;
    Ok(())
}

async fn toggle(client: &RpcClient, downloads: &[Download], gid: &str) -> Result<()> {
    let Some(download) = downloads.iter().find(|download| download.gid == gid) else {
        bail!("download is no longer in the list");
    };
    match download.state {
        State::Downloading | State::Queued | State::Retrying => {
            client.call("aria2.pause", vec![json!(gid)]).await?;
        }
        State::Paused => {
            client.call("aria2.unpause", vec![json!(gid)]).await?;
        }
        State::Complete | State::Failed => {}
    }
    Ok(())
}

async fn retry(
    client: &RpcClient,
    settings: &Settings,
    schema: &[OptionDef],
    download: &Download,
) -> Result<Download> {
    if download.url.is_empty() {
        bail!("no source link was saved for this download");
    }
    if let Err(error) = client
        .call("aria2.removeDownloadResult", vec![json!(download.gid)])
        .await
    {
        debug!(%error, "could not clear the failed result before retrying");
    }
    let request = AddRequest {
        url: download.url.clone(),
        category: Some(download.category.clone()),
        filename: Some(download.name.clone()),
        ..AddRequest::default()
    };
    add(client, settings, schema, &request).await
}

async fn remove_download(client: &RpcClient, download: &Download, delete_file: bool) -> Result<()> {
    if matches!(download.state, State::Complete | State::Failed) {
        if delete_file {
            if let Some(path) = download.path.as_deref() {
                match std::fs::remove_file(path) {
                    Ok(()) => info!(%path, "deleted a finished file"),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        warn!(%error, %path, "could not delete a finished file");
                        bail!("the file could not be deleted");
                    }
                }
            }
        }
        client
            .call("aria2.removeDownloadResult", vec![json!(download.gid)])
            .await?;
        // The remove dialog tells the user an unfinished file is deleted.
        // A failed row is unfinished, but its file is only touched when the
        // resume marker is present, so a completed file is never at risk.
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
    client.call("aria2.forceRemove", vec![json!(gid)]).await?;
    if let Err(error) = client
        .call("aria2.removeDownloadResult", vec![json!(gid)])
        .await
    {
        debug!(%error, "control file will be cleaned up by the component");
    }
    Ok(())
}

/// Delete the partial file and its resume marker after a cancel or after a
/// failed row is removed. The component writes the marker only while a file
/// is unfinished, so a finished file is never touched.
async fn remove_unfinished_files(download: &Download) {
    let Some(path) = download.path.as_deref() else {
        return;
    };
    let control = format!("{path}.aria2");
    if !Path::new(&control).exists() {
        return;
    }
    for _ in 0..20 {
        let file_gone = std::fs::remove_file(path).is_ok() || !Path::new(path).exists();
        let control_gone = std::fs::remove_file(&control).is_ok() || !Path::new(&control).exists();
        if file_gone && control_gone {
            info!(%path, "removed unfinished download");
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    warn!(%path, "could not remove every unfinished file");
}

async fn refresh(
    client: &RpcClient,
    downloads: &mut Vec<Download>,
    list_lost: &mut bool,
    ui: &UiUpdater,
    reserve: bool,
) {
    if downloads.is_empty() {
        return;
    }
    let before = downloads.clone();
    let mut failed = false;

    for download in downloads.iter_mut() {
        if matches!(download.state, State::Complete | State::Failed) {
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
                "files"
            ]),
        ];
        match client.call("aria2.tellStatus", params).await {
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
                reserve_space(download, ui, reserve).await;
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
}

/// Reserve disk space once the component has told us the final path and size.
/// Runs on a blocking thread because it is a file-system metadata operation.
async fn reserve_space(download: &mut Download, ui: &UiUpdater, enabled: bool) {
    if download.reserved || download.state == State::Complete || download.total == 0 {
        return;
    }
    if !enabled {
        download.reserved = true;
        return;
    }
    let Some(path) = download.path.clone() else {
        return;
    };
    let size = download.total;
    let task_path = path.clone();
    let result =
        tokio::task::spawn_blocking(move || platform::reserve_file(Path::new(&task_path), size))
            .await;

    match result {
        Ok(Ok(())) => {
            download.reserved = true;
            info!(size, "space reserved");
        }
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            debug!(%path, "waiting for the component to create the file");
        }
        Ok(Err(error)) => {
            download.reserved = true;
            warn!(%error, %path, "could not reserve space");
            ui.notify(RESERVE_FAILED, 1);
        }
        Err(error) => {
            download.reserved = true;
            warn!(%error, "space reservation task failed");
            ui.notify(RESERVE_FAILED, 1);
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
    download.total = number(value.get("totalLength"));
    download.completed = number(value.get("completedLength"));
    download.speed = number(value.get("downloadSpeed"));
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
    for download in downloads {
        total += 1;
        match download.state {
            State::Complete => done += 1,
            State::Downloading => active += 1,
            State::Retrying => retrying += 1,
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
    summary
}

/// State counts for the rows shown in the popup. The note under a short list
/// uses these so it only describes what is on screen.
pub(crate) fn quick_counts(rows: &[crate::DownloadRow]) -> (i32, i32, i32, i32) {
    let mut running = 0;
    let mut queued = 0;
    let mut paused = 0;
    let mut failed = 0;
    for row in rows {
        // State codes are documented in types.slint: 0 queued, 1 downloading,
        // 2 paused, 3 complete, 4 failed, 5 retrying.
        match row.state {
            1 | 5 => running += 1,
            0 => queued += 1,
            2 => paused += 1,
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
    // Progress never moves backwards on normal updates. A retried download
    // gets a new identifier, and a restart starts with an empty map.
    progress: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, f32>>>,
}

impl UiUpdater {
    fn new(
        ui: slint::Weak<crate::AppWindow>,
        quick: slint::Weak<crate::QuickWindow>,
        pending_add: PendingAdd,
    ) -> Self {
        Self {
            ui,
            quick,
            filter: std::sync::Arc::new(std::sync::Mutex::new(None)),
            pending_add,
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
            }
            if let Some(quick) = quick.upgrade() {
                quick.set_downloads(slint::ModelRc::new(slint::VecModel::from(quick_rows)));
                quick.set_summary(summary_all.into());
                quick.set_running_count(quick_running);
                quick.set_queued_count(quick_queued);
                quick.set_paused_count(quick_paused);
                quick.set_failed_count(quick_failed);
            }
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

    /// A browser download is ready to add. Park the signed-in details and open
    /// the small popup with the link filled in; nothing starts until Add. The
    /// main window stays exactly as it is, so a handoff never yanks the user
    /// into the full app.
    fn browser_add(&self, request: AddRequest) {
        let weak = self.ui.clone();
        let quick = self.quick.clone();
        let pending_add = self.pending_add.clone();
        let url = request.url.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Ok(mut slot) = pending_add.lock() {
                *slot = Some(request);
            }
            let Some(ui) = weak.upgrade() else { return };
            // A handoff owns the add flow from here. Close the main dialog so
            // two forms cannot fight over the same pending details.
            ui.set_add_open(false);
            ui.set_add_url("".into());
            ui.set_add_error("".into());
            let Some(quick) = quick.upgrade() else { return };
            quick.set_dark(ui.get_dark());
            quick.set_motion(ui.get_motion());
            quick.set_categories(ui.get_categories());
            quick.set_mode(0);
            quick.set_add_url(url.into());
            quick.set_add_error("".into());
            quick.set_selected_category("".into());
            quick.set_from_browser(true);
            quick.set_notice("".into());
            if !quick.window().is_visible() {
                if let Err(error) = quick.show() {
                    debug!(%error, "the download popup could not be shown");
                }
                crate::platform::place_popup_window();
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not ask the popup to add a browser download");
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
        // One downloading plus one retrying count as running; the queued,
        // paused and failed samples each count once.
        assert_eq!(quick_counts(&rows), (2, 1, 1, 1));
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
}
