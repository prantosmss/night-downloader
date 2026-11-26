//! Starts and supervises the download component as a hidden background process.
//! Nothing in this module is shown to users; see AGENTS.md section 2.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{bail, Context, Result};
use rand::{distributions::Alphanumeric, Rng};
use tracing::{debug, warn};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Options the app owns. A saved option must never be able to change the
/// control channel, the session file or the folders the app reserves in.
const MANAGED: &[&str] = &[
    "enable-rpc",
    "rpc-listen-port",
    "rpc-listen-all",
    "rpc-secret",
    "rpc-user",
    "rpc-passwd",
    "rpc-allow-origin-all",
    "rpc-certificate",
    "rpc-private-key",
    "rpc-secure",
    "rpc-save-upload-metadata",
    "rpc-max-request-size",
    "no-conf",
    "conf-path",
    "dir",
    "out",
    "log",
    "log-level",
    "save-session",
    "save-session-interval",
    "auto-save-interval",
    "input-file",
    "deferred-input",
    "daemon",
    "stop-with-process",
    "stop",
    "gid",
    "force-save",
    "max-download-result",
    "keep-unfinished-download-result",
    "save-not-found",
    "file-allocation",
];

/// Everything needed to launch the component once. The secret and port are
/// chosen per run by the caller.
#[derive(Clone)]
pub struct EngineConfig {
    pub binary: PathBuf,
    pub port: u16,
    pub secret: String,
    pub download_dir: PathBuf,
    pub session_file: PathBuf,
    pub log_file: PathBuf,
    /// Re-open downloads left unfinished by an earlier run.
    pub resume: bool,
    /// How many downloads may run at once. The user sets this in Settings.
    pub max_concurrent: usize,
    /// Start-up options the user changed, already validated against the schema.
    pub extra_args: Vec<(String, String)>,
}

impl std::fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Extra start-up options can carry proxy or server passwords, so only
        // their names are shown here.
        let extra_args: Vec<&str> = self
            .extra_args
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        f.debug_struct("EngineConfig")
            .field("binary", &self.binary)
            .field("port", &self.port)
            .field("secret", &"<redacted>")
            .field("download_dir", &self.download_dir)
            .field("session_file", &self.session_file)
            .field("log_file", &self.log_file)
            .field("resume", &self.resume)
            .field("max_concurrent", &self.max_concurrent)
            .field("extra_args", &extra_args)
            .finish()
    }
}

/// A fresh random secret for each run. Never log or store it.
pub fn generate_secret() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

/// Ask the operating system for a free local port. There is a small race
/// between closing this listener and the component binding it, so startup
/// retries with a new port if binding fails.
pub fn free_local_port() -> Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).context("asking for a free local port")?;
    let port = listener
        .local_addr()
        .context("reading the free local port")?
        .port();
    Ok(port)
}

/// True when an option can be appended to the command line without letting a
/// saved value take over the app's own control channel.
pub fn is_allowed_startup_option(name: &str) -> bool {
    crate::settings::is_safe_option_name(name) && !MANAGED.contains(&name)
}

/// Command line for the component.
///
/// The control port is local only and protected by the per-run secret. The
/// caller's own configuration file is ignored so a global install cannot
/// change the app's behaviour behind its back.
pub fn build_args(cfg: &EngineConfig) -> Vec<String> {
    let mut args = vec![
        "--no-conf=true".to_owned(),
        "--enable-rpc=true".to_owned(),
        "--rpc-listen-all=false".to_owned(),
        format!("--rpc-listen-port={}", cfg.port),
        format!("--rpc-secret={}", cfg.secret),
        format!("--dir={}", cfg.download_dir.display()),
        format!("--save-session={}", cfg.session_file.display()),
        format!("--log={}", cfg.log_file.display()),
        "--log-level=warn".to_owned(),
        "--continue=true".to_owned(),
        // The app reserves space from Rust with a fast NTFS call. The stock
        // build's falloc needs an administrator privilege and would silently
        // zero-fill the whole file, blocking every download. See design/notes.md.
        "--file-allocation=none".to_owned(),
        "--max-connection-per-server=16".to_owned(),
        "--split=16".to_owned(),
        "--min-split-size=1M".to_owned(),
        "--max-tries=5".to_owned(),
        "--retry-wait=2".to_owned(),
        "--connect-timeout=15".to_owned(),
        "--timeout=30".to_owned(),
        "--remote-time=true".to_owned(),
        "--summary-interval=0".to_owned(),
        format!("--max-concurrent-downloads={}", cfg.max_concurrent.max(1)),
        // If the app exits or crashes, the download component stops too. This
        // keeps a forced close from leaving background work behind.
        format!("--stop-with-process={}", std::process::id()),
        "--save-session-interval=30".to_owned(),
        "--auto-save-interval=30".to_owned(),
        "--max-download-result=200".to_owned(),
        "--keep-unfinished-download-result=true".to_owned(),
    ];
    for (name, value) in &cfg.extra_args {
        if is_allowed_startup_option(name) && !value.contains(['\n', '\r', '\0']) {
            args.push(format!("--{name}={value}"));
        } else {
            warn!(
                name,
                "ignoring a start-up option that the app does not allow"
            );
        }
    }
    if cfg.resume && cfg.session_file.is_file() {
        args.push(format!("--input-file={}", cfg.session_file.display()));
    }
    args
}

/// A running component. Dropping it stops the process.
pub struct Engine {
    child: tokio::process::Child,
}

impl Engine {
    /// Start the bundled component without a console window.
    pub fn spawn(cfg: &EngineConfig) -> Result<Self> {
        if !cfg.binary.is_file() {
            bail!("the download component binary is missing");
        }
        for dir in [
            cfg.download_dir.as_path(),
            cfg.session_file.parent().unwrap_or(Path::new(".")),
        ] {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }

        let mut command = tokio::process::Command::new(&cfg.binary);
        command
            .args(build_args(cfg))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.as_std_mut().creation_flags(CREATE_NO_WINDOW);
        }

        let child = command.spawn().context("starting the download component")?;
        debug!(port = cfg.port, "download component started");
        Ok(Self { child })
    }

    /// Non-blocking check used during startup and health checks.
    pub fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.child.try_wait()
    }

    /// Stop the component and wait for it to exit.
    pub async fn stop(mut self) {
        if let Err(error) = self.child.start_kill() {
            warn!(%error, "could not signal the download component to stop");
        }
        if let Err(error) = self.child.wait().await {
            warn!(%error, "could not wait for the download component to stop");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(resume: bool) -> EngineConfig {
        EngineConfig {
            binary: PathBuf::from("aria2c.exe"),
            port: 6800,
            secret: "s3cret".to_owned(),
            download_dir: PathBuf::from("D:/Downloads/NH Downloader"),
            session_file: PathBuf::from("session.txt"),
            log_file: PathBuf::from("engine.log"),
            resume,
            max_concurrent: 5,
            extra_args: Vec::new(),
        }
    }

    #[test]
    fn control_port_is_local_only_and_protected() {
        let args = build_args(&cfg(false));
        assert!(args.contains(&"--rpc-listen-all=false".to_owned()));
        assert!(args.contains(&"--rpc-secret=s3cret".to_owned()));
        assert!(args.contains(&"--rpc-listen-port=6800".to_owned()));
        assert!(!args.iter().any(|arg| arg == "--rpc-listen-all=true"));
    }

    #[test]
    fn secrets_are_random_and_long_enough() {
        let a = generate_secret();
        let b = generate_secret();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }

    #[test]
    fn debug_output_hides_the_control_secret() {
        let mut config = cfg(false);
        config.extra_args = vec![("http-passwd".to_owned(), "hunter2".to_owned())];
        let text = format!("{config:?}");
        assert!(text.contains("<redacted>"));
        assert!(!text.contains("s3cret"));
        assert!(text.contains("http-passwd"));
        assert!(!text.contains("hunter2"));
    }

    #[test]
    fn user_configuration_cannot_override_the_app() {
        let args = build_args(&cfg(false));
        assert!(args.contains(&"--no-conf=true".to_owned()));
    }

    #[test]
    fn resume_is_only_requested_when_a_session_exists() {
        // The path in this test does not exist, so no input file is added.
        let args = build_args(&cfg(true));
        assert!(!args.iter().any(|arg| arg.starts_with("--input-file=")));
    }

    #[test]
    fn the_engine_waits_for_the_app_to_reserve_space() {
        let args = build_args(&cfg(false));
        assert!(args.contains(&"--file-allocation=none".to_owned()));
        assert!(!args.contains(&"--file-allocation=falloc".to_owned()));
    }

    #[test]
    fn concurrency_comes_from_the_user_setting() {
        let mut config = cfg(false);
        config.max_concurrent = 9;
        assert!(build_args(&config).contains(&"--max-concurrent-downloads=9".to_owned()));
    }

    #[test]
    fn changed_startup_options_are_applied_but_managed_ones_are_not() {
        let mut config = cfg(false);
        config.extra_args = vec![
            ("min-tls-version".to_owned(), "TLSv1.3".to_owned()),
            ("rpc-listen-port".to_owned(), "1".to_owned()),
            ("bad name".to_owned(), "x".to_owned()),
        ];
        let args = build_args(&config);
        assert!(args.contains(&"--min-tls-version=TLSv1.3".to_owned()));
        assert!(!args.iter().any(|arg| arg.contains("rpc-listen-port=1")));
        assert!(!args.iter().any(|arg| arg.contains("bad name")));
    }

    #[test]
    fn values_with_line_breaks_are_rejected() {
        assert!(!is_allowed_startup_option("min-tls-version\n--rpc-secret"));
        let mut config = cfg(false);
        config.extra_args = vec![("timeout".to_owned(), "5\n--rpc-listen-all=true".to_owned())];
        assert!(!build_args(&config)
            .iter()
            .any(|arg| arg.contains("rpc-listen-all=true")));
    }
}
