//! Facts shown on the About screen, and the on-demand update check.
//!
//! The author details and every link live here so they can be changed in one
//! place. The screen never hardcodes them.

use anyhow::Result;

use crate::update::{self, Release};

pub const AUTHOR_NAME: &str = "Sadik Pranto";
pub const AUTHOR_GITHUB: &str = "prantosmss";

pub const WEBSITE_URL: &str = "https://prantosmss.github.io/night-downloader/";
pub const REPOSITORY_URL: &str = "https://github.com/prantosmss/night-downloader";
pub const ISSUES_URL: &str = "https://github.com/prantosmss/night-downloader/issues";
pub const LICENSE_URL: &str = "https://github.com/prantosmss/night-downloader/blob/main/LICENSE";

/// The Updates card state. Only one is shown at a time.
pub const UPDATE_IDLE: i32 = 0;
pub const UPDATE_CHECKING: i32 = 1;
pub const UPDATE_UP_TO_DATE: i32 = 2;
pub const UPDATE_AVAILABLE: i32 = 3;
pub const UPDATE_FAILED: i32 = 4;

/// The version the app reports about itself, straight from Cargo.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The version the update check compares against. A debug build can pretend
/// to be older so the "newer version" path can be tried without a release.
pub fn running_version() -> String {
    #[cfg(debug_assertions)]
    {
        std::env::var("NIGHT_SPIKE_UPDATE_FROM")
            .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned())
    }
    #[cfg(not(debug_assertions))]
    {
        env!("CARGO_PKG_VERSION").to_owned()
    }
}

/// What the screen should say once a check finishes. `version` is the running
/// version when there is nothing new, and the newer version when there is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutcome {
    pub state: i32,
    pub version: String,
    pub release_url: String,
}

/// Runs the existing checker and turns its answer into something the screen
/// can show. The error stays off the screen and in the log, so a user who is
/// offline only sees a plain sentence.
pub fn check_now(current: &str) -> CheckOutcome {
    let result = update::check(current);
    if let Err(error) = &result {
        tracing::debug!(error = ?error, "the on-demand update check did not finish");
    }
    outcome(result, current)
}

fn outcome(result: Result<Option<Release>>, current: &str) -> CheckOutcome {
    match result {
        Ok(Some(release)) => CheckOutcome {
            state: UPDATE_AVAILABLE,
            version: release.version,
            release_url: release.release_url,
        },
        Ok(None) => CheckOutcome {
            state: UPDATE_UP_TO_DATE,
            version: current.to_owned(),
            release_url: String::new(),
        },
        Err(_) => CheckOutcome {
            state: UPDATE_FAILED,
            version: String::new(),
            release_url: String::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> Release {
        Release {
            version: version.to_owned(),
            release_url: format!(
                "https://github.com/prantosmss/night-downloader/releases/tag/v{version}"
            ),
            installer_url: "https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe".to_owned(),
            installer_size: 1,
            installer_sha256: "0".repeat(64),
            notes: Vec::new(),
        }
    }

    #[test]
    fn up_to_date_names_the_running_version() {
        let result = outcome(Ok(None), "0.10.2-alpha");
        assert_eq!(result.state, UPDATE_UP_TO_DATE);
        assert_eq!(result.version, "0.10.2-alpha");
        assert_eq!(result.release_url, "");
    }

    #[test]
    fn a_newer_release_keeps_its_version_and_page() {
        let result = outcome(Ok(Some(release("0.11.0-alpha"))), "0.10.2-alpha");
        assert_eq!(result.state, UPDATE_AVAILABLE);
        assert_eq!(result.version, "0.11.0-alpha");
        assert_eq!(
            result.release_url,
            "https://github.com/prantosmss/night-downloader/releases/tag/v0.11.0-alpha"
        );
    }

    #[test]
    fn a_failed_check_has_no_version_to_show() {
        let result = outcome(Err(anyhow::anyhow!("offline")), "0.10.2-alpha");
        assert_eq!(result.state, UPDATE_FAILED);
        assert_eq!(result.version, "");
        assert_eq!(result.release_url, "");
    }

    #[test]
    fn the_author_and_every_link_are_ready_to_open() {
        assert_eq!(AUTHOR_NAME, "Sadik Pranto");
        assert_eq!(AUTHOR_GITHUB, "prantosmss");
        for url in [WEBSITE_URL, REPOSITORY_URL, ISSUES_URL, LICENSE_URL] {
            assert!(url.starts_with("https://"), "{url} must use https");
        }
        assert!(LICENSE_URL.ends_with("/LICENSE"));
        assert!(ISSUES_URL.ends_with("/issues"));
    }

    #[test]
    fn the_reported_version_comes_from_cargo() {
        assert_eq!(version(), env!("CARGO_PKG_VERSION"));
    }
}
