mod app;
mod engine;
mod model;
mod platform;
mod rpc;
#[allow(dead_code)] // The settings screen arrives in milestone 3.
mod settings;

slint::include_modules!();

use tracing::{debug, error, info};
use tracing_subscriber::EnvFilter;

fn main() -> anyhow::Result<()> {
    let _log_guard = init_logging();
    info!("starting NH Downloader");

    let ui = AppWindow::new()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("nh-core")
        .enable_all()
        .build()?;

    let backend = match runtime.block_on(app::start(ui.as_weak())) {
        Ok(backend) => Some(backend),
        Err(error) => {
            error!(error = ?error, "downloads are unavailable");
            ui.set_notice(app::STARTUP_NOTICE.into());
            None
        }
    };
    let handle = backend.as_ref().map(|backend| backend.handle.clone());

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
        move |link: slint::SharedString| {
            let Some(ui) = ui.upgrade() else { return };
            let link = link.trim().to_owned();
            if !model::is_supported_link(&link) {
                ui.set_add_error(
                    "That link doesn't look right. Copy it again and try once more.".into(),
                );
                return;
            }
            let Some(handle) = &handle else {
                ui.set_add_error(app::STARTUP_NOTICE.into());
                return;
            };
            if handle.add_link(link) {
                ui.set_add_open(false);
                ui.set_add_url("".into());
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

    ui.show()?;
    info!("window ready");

    // Test hook for the spike and future command-line handover. Not shown in the UI.
    // Separate several links with `|` to populate the list for a measurement.
    if let Ok(links) = std::env::var("NH_SPIKE_ADD_URL") {
        if let Some(handle) = &handle {
            for link in links
                .split('|')
                .map(str::trim)
                .filter(|link| !link.is_empty())
            {
                if handle.add_link(link.to_owned()) {
                    debug!("spike download queued");
                }
            }
        }
    }

    ui.run()?;
    info!("window closed");
    drop(backend);
    drop(runtime);
    Ok(())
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
