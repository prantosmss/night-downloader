//! Wires the window to the download component and keeps the list fresh.
//!
//! All engine and network work happens on the async runtime. The UI is only
//! touched from the event loop through [`UiUpdater`].

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::time::MissedTickBehavior;
use tracing::{debug, info, warn};

use crate::engine::{self, Engine, EngineConfig};
use crate::model::{self, Download, State};
use crate::platform;
use crate::rpc::{Notification, RpcClient};

/// Shown when the download component could not be started or found.
pub const STARTUP_NOTICE: &str =
    "Downloads aren't available right now. Close NH Downloader and open it again.";
const ADD_FAILED: &str = "That link couldn't be added. Check it and try again.";
const LIST_LOST: &str = "The download list stopped updating · reopen NH Downloader to reconnect.";
const RESERVE_FAILED: &str =
    "This download can't be saved. Check that the folder has enough free space.";

const POLL_INTERVAL: Duration = Duration::from_millis(500);
const START_ATTEMPTS: usize = 3;
const READY_TIMEOUT: Duration = Duration::from_secs(8);

/// A running app backend. Dropping it stops the background component.
pub struct Backend {
    pub handle: BackendHandle,
    _engine: Engine,
    _client: RpcClient,
}

/// Cheap handle used by UI callbacks.
#[derive(Clone)]
pub struct BackendHandle {
    commands: UnboundedSender<Command>,
}

impl BackendHandle {
    /// Queue a link for download. Returns false when the worker is gone.
    pub fn add_link(&self, link: String) -> bool {
        self.commands.send(Command::Add(link)).is_ok()
    }
}

/// Start the engine, connect, and launch the background update worker.
pub async fn start(ui: slint::Weak<crate::AppWindow>) -> Result<Backend> {
    let data_dir = platform::data_dir();
    let download_dir = platform::default_download_dir();
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("creating {}", data_dir.display()))?;
    std::fs::create_dir_all(&download_dir)
        .with_context(|| format!("creating {}", download_dir.display()))?;

    let binary = platform::engine_binary()?;
    let mut last_error = None;

    for attempt in 1..=START_ATTEMPTS {
        let port = engine::free_local_port()?;
        let secret = engine::generate_secret();
        let cfg = EngineConfig {
            binary: binary.clone(),
            port,
            secret: secret.clone(),
            download_dir: download_dir.clone(),
            session_file: data_dir.join("session.txt"),
            log_file: data_dir.join("engine.log"),
            resume: true,
        };

        let mut engine = Engine::spawn(&cfg)?;
        let (notification_tx, notification_rx) = mpsc::unbounded_channel();
        match wait_until_ready(&mut engine, port, secret, notification_tx).await {
            Ok(client) => {
                info!(port, "download component is ready");
                let (command_tx, command_rx) = mpsc::unbounded_channel();
                let updater = UiUpdater::new(ui);
                tokio::spawn(run_worker(client.clone(), updater, command_rx));
                tokio::spawn(forward_notifications(notification_rx, command_tx.clone()));
                return Ok(Backend {
                    handle: BackendHandle {
                        commands: command_tx,
                    },
                    _engine: engine,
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

#[derive(Debug)]
enum Command {
    Add(String),
    Refresh,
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

async fn run_worker(client: RpcClient, ui: UiUpdater, mut commands: UnboundedReceiver<Command>) {
    let mut downloads: Vec<Download> = Vec::new();
    let mut ticker = tokio::time::interval(POLL_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut list_lost = false;

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                refresh(&client, &mut downloads, &mut list_lost, &ui).await;
            }
            command = commands.recv() => {
                match command {
                    Some(Command::Add(link)) => add(&client, &mut downloads, &link, &ui).await,
                    Some(Command::Refresh) => {
                        refresh(&client, &mut downloads, &mut list_lost, &ui).await;
                    }
                    None => break,
                }
            }
        }
    }
}

async fn add(client: &RpcClient, downloads: &mut Vec<Download>, link: &str, ui: &UiUpdater) {
    if !model::is_supported_link(link) {
        ui.set_notice(ADD_FAILED.to_owned());
        return;
    }
    let params = vec![json!([link])];
    match client.call("aria2.addUri", params).await {
        Ok(gid) => {
            let Some(gid) = gid.as_str() else {
                warn!("the download component did not return an identifier");
                ui.set_notice(ADD_FAILED.to_owned());
                return;
            };
            downloads.push(Download::new(gid.to_owned(), model::name_from_url(link)));
            info!("download added");
            ui.set_downloads(downloads);
        }
        Err(error) => {
            warn!(%error, "adding a download failed");
            ui.set_notice(ADD_FAILED.to_owned());
        }
    }
}

async fn refresh(
    client: &RpcClient,
    downloads: &mut Vec<Download>,
    list_lost: &mut bool,
    ui: &UiUpdater,
) {
    if downloads.is_empty() {
        return;
    }
    let before = downloads.clone();
    let mut failed = false;

    for download in downloads.iter_mut() {
        let params = vec![
            json!(download.gid),
            json!([
                "status",
                "totalLength",
                "completedLength",
                "downloadSpeed",
                "files"
            ]),
        ];
        match client.call("aria2.tellStatus", params).await {
            Ok(value) => {
                apply_status(download, &value);
                reserve_space(download, ui).await;
            }
            Err(error) => {
                failed = true;
                debug!(%error, "refreshing a download failed");
            }
        }
    }

    if failed && !*list_lost {
        *list_lost = true;
        ui.set_notice(LIST_LOST.to_owned());
    } else if !failed {
        *list_lost = false;
    }

    if downloads != &before {
        ui.set_downloads(downloads);
    }
}

/// Reserve disk space once the component has told us the final path and size.
/// Runs on a blocking thread because it is a file-system metadata operation.
async fn reserve_space(download: &mut Download, ui: &UiUpdater) {
    if download.reserved || download.state == State::Complete || download.total == 0 {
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
            ui.set_notice(RESERVE_FAILED.to_owned());
        }
        Err(error) => {
            download.reserved = true;
            warn!(%error, "space reservation task failed");
            ui.set_notice(RESERVE_FAILED.to_owned());
        }
    }
}

fn apply_status(download: &mut Download, value: &Value) {
    if let Some(status) = value.get("status").and_then(Value::as_str) {
        download.state = State::from_engine(status);
    }
    download.total = number(value.get("totalLength"));
    download.completed = number(value.get("completedLength"));
    download.speed = number(value.get("downloadSpeed"));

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
}

fn number(value: Option<&Value>) -> u64 {
    let Some(value) = value else { return 0 };
    value
        .as_str()
        .and_then(|text| text.parse().ok())
        .or_else(|| value.as_u64())
        .unwrap_or(0)
}

/// The only place the worker touches the UI. All updates run on the UI thread.
#[derive(Clone)]
struct UiUpdater {
    ui: slint::Weak<crate::AppWindow>,
}

impl UiUpdater {
    fn new(ui: slint::Weak<crate::AppWindow>) -> Self {
        Self { ui }
    }

    fn set_downloads(&self, downloads: &[Download]) {
        let rows: Vec<crate::DownloadRow> = downloads
            .iter()
            .map(|download| crate::DownloadRow {
                name: download.name.clone().into(),
                meta: download.size_text().into(),
                progress: download.progress(),
                speed: download.speed_text().into(),
                eta: if download.state == State::Downloading {
                    download.eta_text().into()
                } else {
                    "".into()
                },
                status: download.state.label().into(),
            })
            .collect();
        let weak = self.ui.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_downloads(slint::ModelRc::new(slint::VecModel::from(rows)));
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not send a download update to the window");
        }
    }

    fn set_notice(&self, notice: String) {
        let weak = self.ui.clone();
        let result = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_notice(notice.into());
            }
        });
        if let Err(error) = result {
            debug!(%error, "could not send a notice to the window");
        }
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

    #[test]
    fn a_completed_download_is_full() {
        let mut download = Download::new("1".into(), "file.bin".into());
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
        let mut download = Download::new("1".into(), "old.bin".into());
        apply_status(
            &mut download,
            &json!({
                "status": "active",
                "totalLength": "100",
                "completedLength": "10",
                "downloadSpeed": "2048",
                "files": [{ "path": "C:\\Downloads\\নতুন-ফাইল.pdf" }]
            }),
        );
        assert_eq!(download.name, "নতুন-ফাইল.pdf");
        assert_eq!(download.path.as_deref(), Some("C:\\Downloads\\নতুন-ফাইল.pdf"));
    }
}
