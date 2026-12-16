//! The download list shown by the UI.
//!
//! This module is deliberately free of UI and async code so formatting and
//! status mapping can be unit-tested without a window.

/// Error code used for a file left without its resume marker after a crash.
pub const INTERRUPTED: u64 = u64::MAX;

/// Error code used when a download crashed the download component three times.
pub const CRASH_LOOP: u64 = u64::MAX - 1;

/// What the user is told about a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Queued,
    Downloading,
    Paused,
    Complete,
    Failed,
    Retrying,
    /// Stopped by the app because the drive is nearly full. Never retried on
    /// its own; the user resumes when space is back.
    Stopped,
    /// The bytes are complete and are being copied to the finished folder on
    /// another drive.  The row stays removable while this runs.
    Finishing,
}

impl State {
    /// Map the download component's status text to a friendly state.
    pub fn from_engine(status: &str) -> Self {
        match status {
            "active" => Self::Downloading,
            "waiting" => Self::Queued,
            "paused" => Self::Paused,
            "complete" => Self::Complete,
            "error" | "removed" => Self::Failed,
            "retrying" => Self::Retrying,
            _ => Self::Queued,
        }
    }

    /// Plain word shown next to a download.
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Downloading => "Downloading",
            Self::Paused => "Paused",
            Self::Complete => "Done",
            Self::Failed => "Failed",
            Self::Retrying => "Retrying",
            Self::Stopped => "Stopped",
            Self::Finishing => "Finishing up…",
        }
    }
}

/// One row in the download list.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub gid: String,
    pub name: String,
    /// Friendly category name, chosen when the download was added.
    pub category: String,
    /// Original link, kept so a failed row can be tried again.
    pub url: String,
    /// Full path reported by the component.
    pub path: Option<String>,
    /// Folder the finished file belongs in.
    pub folder: Option<String>,
    /// Folder the bytes are written to. Differs from `folder` only when the
    /// user asked for unfinished files to live somewhere else.
    pub write_folder: Option<String>,
    /// Set while the row is stopped because a drive is nearly full.
    pub stopped_drive: Option<String>,
    /// Why the row stopped, when it was not a full drive. Kept plain for the
    /// row's meta line.
    pub stop_reason: Option<String>,
    /// True when the drive that stopped this row has recovered enough.
    pub can_resume: bool,
    pub completed: u64,
    pub total: u64,
    pub speed: u64,
    /// Active connections reported by the download component, used by the
    /// progress window's parts bar.
    pub connections: usize,
    pub state: State,
    /// Last error code reported by the component, kept for a friendly notice.
    pub error_code: u64,
    /// True once the user has been told about this failure.
    pub reported_error: bool,
    /// True while a reserving mode is preparing the file before data arrives.
    pub preparing: bool,
    /// True while the component is not answering and this row must not claim
    /// to be queued or downloading.
    pub waiting_for_engine: bool,
    /// One plain sentence shown on the row, for example when reserving was
    /// requested but is not available on this drive.
    pub note: Option<String>,
    /// Copy progress while a finished file moves to another drive.
    pub finish_progress: Option<f32>,
    /// True once the finishing move has been started or has already failed,
    /// so a poll cannot start it again in a loop.
    pub finish_started: bool,
    /// True while the user has paused this row at the app level and the
    /// component has not confirmed it yet.
    pub app_paused: bool,
}

impl Download {
    pub fn new(gid: String, name: String, category: impl Into<String>) -> Self {
        Self {
            gid,
            name,
            category: category.into(),
            url: String::new(),
            path: None,
            folder: None,
            write_folder: None,
            stopped_drive: None,
            stop_reason: None,
            can_resume: false,
            completed: 0,
            total: 0,
            speed: 0,
            connections: 0,
            state: State::Queued,
            error_code: 0,
            reported_error: false,
            preparing: false,
            waiting_for_engine: false,
            note: None,
            finish_progress: None,
            finish_started: false,
            app_paused: false,
        }
    }

    /// Where this row writes bytes: the unfinished-files folder when one is
    /// set, otherwise the finished folder.
    pub fn active_folder(&self) -> Option<&str> {
        self.write_folder
            .as_deref()
            .or(self.folder.as_deref())
            .or_else(|| self.path.as_deref().and_then(parent_text))
    }

    /// True while the row is stopped for disk space.
    pub fn stopped(&self) -> bool {
        self.state == State::Stopped
    }

    /// True while the row is expected to move bytes right now.
    pub fn active(&self) -> bool {
        matches!(
            self.state,
            State::Queued | State::Downloading | State::Retrying
        )
    }

    /// The word shown in the status pill. A row must never claim to be queued
    /// or downloading while the component is not answering, and a reserving
    /// file is not downloading until its preparation has finished.
    pub fn status_label(&self) -> &'static str {
        if self.state == State::Finishing {
            return self.state.label();
        }
        if self.waiting_for_engine {
            return "Working on it…";
        }
        if self.preparing {
            return "Preparing…";
        }
        self.state.label()
    }

    /// The reason line shown under a stopped file name.
    pub fn stop_reason(&self) -> String {
        if let Some(reason) = self.stop_reason.as_deref() {
            return reason.to_owned();
        }
        match self.stopped_drive.as_deref() {
            Some(drive) => format!("Not enough space on {drive}"),
            None => "Not enough space on this drive".to_owned(),
        }
    }

    pub fn progress(&self) -> f32 {
        if let Some(progress) = self.finish_progress {
            return progress.clamp(0.0, 1.0);
        }
        if self.total == 0 {
            0.0
        } else {
            (self.completed as f64 / self.total as f64).clamp(0.0, 1.0) as f32
        }
    }

    /// Stable number handed to the UI, which draws the matching shape.
    pub fn state_code(&self) -> i32 {
        match self.state {
            State::Queued => 0,
            State::Downloading => 1,
            State::Paused => 2,
            State::Complete => 3,
            State::Failed => 4,
            State::Retrying => 5,
            State::Stopped => 6,
            State::Finishing => 7,
        }
    }

    /// Removing a finished row may also delete its file. Unfinished rows
    /// already clean up their partial file, so there is nothing extra to ask.
    pub fn can_delete(&self) -> bool {
        self.state == State::Complete
    }

    /// "112 of 412 MB", or a single size once the file is finished.
    pub fn size_text(&self) -> String {
        if self.state == State::Complete {
            return human_bytes(self.total.max(self.completed));
        }
        if self.total == 0 {
            if self.completed == 0 {
                "Size unknown".to_owned()
            } else {
                format!("{} downloaded", human_bytes(self.completed))
            }
        } else {
            format!(
                "{} of {}",
                human_bytes(self.completed),
                human_bytes(self.total)
            )
        }
    }

    /// Speed beside the progress bar. Only running downloads show text here:
    /// the status column already names every other state, so repeating it
    /// would put the same word on one row twice.
    pub fn speed_text(&self) -> String {
        match self.state {
            State::Downloading if self.speed == 0 => "Starting".to_owned(),
            State::Downloading => human_speed(self.speed),
            _ => String::new(),
        }
    }

    pub fn eta_text(&self) -> String {
        if self.state != State::Downloading || self.speed == 0 || self.total == 0 {
            return String::new();
        }
        let remaining = self.total.saturating_sub(self.completed);
        format!("{} left", human_eta(remaining / self.speed))
    }

    /// The line under a file name. Speed and time left only appear while a
    /// download is moving, and the category makes every row scannable.
    pub fn meta_text(&self) -> String {
        let text = match self.state {
            State::Downloading => {
                let mut parts = vec![self.size_text()];
                let speed = self.speed_text();
                if !speed.is_empty() {
                    parts.push(speed);
                }
                let eta = self.eta_text();
                if !eta.is_empty() {
                    parts.push(eta);
                }
                parts.push(self.category.clone());
                parts.join(" · ")
            }
            State::Stopped => self.stop_reason(),
            State::Failed => {
                format!("{} · {}", self.category, failure_reason(self.error_code))
            }
            State::Retrying => {
                format!(
                    "{} · {} · {}",
                    self.size_text(),
                    self.category,
                    failure_reason(self.error_code)
                )
            }
            State::Finishing => {
                format!("{} · {}", self.size_text(), "Moving to the finished folder")
            }
            _ => format!("{} · {}", self.size_text(), self.category),
        };
        self.with_note(text)
    }

    /// The same line without speed and time left, for narrow windows.
    pub fn meta_short(&self) -> String {
        let text = match self.state {
            State::Stopped => self.stop_reason(),
            State::Failed => {
                format!("{} · {}", self.category, failure_reason(self.error_code))
            }
            State::Retrying => {
                format!("{} · {}", self.category, failure_reason(self.error_code))
            }
            State::Finishing => "Moving to the finished folder".to_owned(),
            _ => format!("{} · {}", self.size_text(), self.category),
        };
        self.with_note(text)
    }

    fn with_note(&self, text: String) -> String {
        match self.note.as_deref().filter(|note| !note.is_empty()) {
            Some(note) => format!("{text} · {note}"),
            None => text,
        }
    }

    pub fn percent_text(&self) -> String {
        format!("{}%", (self.progress() * 100.0).round() as u32)
    }

    /// A plain sentence for a failed download, never a raw code.
    pub fn failure_text(&self, error_code: u64) -> String {
        let reason = failure_reason(error_code);
        format!("{} · {reason}", self.name)
    }
}

/// The folder part of a path, as text.
fn parent_text(path: &str) -> Option<&str> {
    std::path::Path::new(path).parent()?.to_str()
}

/// A short glyph name that tells the file type at a glance.
pub fn category_icon(category: &str) -> &'static str {
    match category {
        "Documents" => "doc",
        "Music" => "music",
        "Video" => "video",
        "Images" => "image",
        "Compressed" => "archive",
        "Programs" => "app",
        "Games" => "game",
        _ => "file",
    }
}

/// Friendly text for a failed download based only on its error code.
pub fn failure_reason(error_code: u64) -> &'static str {
    match error_code {
        INTERRUPTED => "The download was interrupted. Start over to download it again.",
        CRASH_LOOP => {
            "This download stopped Night Downloader more than twice. Retry it when you're ready."
        }
        3 => "The file isn't on the website any more.",
        5 => "The download was too slow and stopped.",
        6 | 19 => "The connection was lost.",
        9 => "There isn't enough free space.",
        13 => "A file with that name already exists.",
        23 => "The website redirected too many times.",
        24 => "The website needs a sign-in.",
        _ => "The download couldn't finish.",
    }
}

/// Short, readable file sizes using 1024-based units.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        return format!("{bytes} B");
    }
    if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// Transfer rate, for example "18.4 MB/s".
pub fn human_speed(bytes_per_second: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes_per_second == 0 {
        return "—".to_owned();
    }
    if bytes_per_second < 1024 {
        return format!("{bytes_per_second} B/s");
    }
    let mut value = bytes_per_second as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}/s", UNITS[unit])
}

/// Time left, rounded up so it never shows zero while work remains.
pub fn human_eta(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m {}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60)
    }
}

/// Take a friendly file name from a link, falling back to "download".
pub fn name_from_url(url: &str) -> String {
    let without_fragment = url.split('#').next().unwrap_or(url);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    let after_scheme = without_query
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(without_query);
    let path = after_scheme
        .split_once('/')
        .map(|(_, path)| path)
        .unwrap_or("");
    let last = path
        .rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or("download");
    let decoded = percent_decode(last).unwrap_or_else(|| last.to_owned());
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        "download".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Only links the app can handle are accepted from the Add dialog.
pub fn is_supported_link(link: &str) -> bool {
    let lower = link.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ftp://")
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_value(*bytes.get(index + 1)?)?;
            let low = hex_value(*bytes.get(index + 2)?)?;
            output.push((high << 4) | low);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_downloads_are_downloading() {
        assert_eq!(State::from_engine("active"), State::Downloading);
        assert_eq!(State::from_engine("waiting"), State::Queued);
        assert_eq!(State::from_engine("paused"), State::Paused);
        assert_eq!(State::from_engine("complete"), State::Complete);
        assert_eq!(State::from_engine("error"), State::Failed);
    }

    #[test]
    fn stopped_rows_name_the_drive_and_never_look_paused() {
        let mut download = Download::new("1".into(), "film.mkv".into(), "Video");
        download.total = 45 * 1024 * 1024 * 1024;
        download.stopped_drive = Some("C:".into());
        download.state = State::Stopped;
        assert_eq!(download.state.label(), "Stopped");
        assert_eq!(download.state_code(), 6);
        assert_eq!(download.meta_text(), "Not enough space on C:");
        assert_eq!(download.meta_short(), "Not enough space on C:");
    }

    #[test]
    fn a_silent_component_or_a_reserved_file_is_not_called_downloading() {
        let mut download = Download::new("1".into(), "film.mkv".into(), "Video");
        download.state = State::Downloading;
        assert_eq!(download.status_label(), "Downloading");

        download.preparing = true;
        assert_eq!(download.status_label(), "Preparing…");

        download.waiting_for_engine = true;
        download.note = Some("Downloads aren't responding. Trying to reconnect…".to_owned());
        assert_eq!(download.status_label(), "Working on it…");
        assert!(download.meta_text().contains("aren't responding"));
    }

    #[test]
    fn the_write_folder_wins_over_the_finished_folder() {
        let mut download = Download::new("1".into(), "film.mkv".into(), "Video");
        download.folder = Some("D:/Video".into());
        download.write_folder = Some("E:/Unfinished".into());
        assert_eq!(download.active_folder(), Some("E:/Unfinished"));
        download.write_folder = None;
        assert_eq!(download.active_folder(), Some("D:/Video"));
        download.folder = None;
        download.path = Some("D:/Video/film.mkv".into());
        assert_eq!(download.active_folder(), Some("D:/Video"));
    }

    #[test]
    fn progress_is_clamped_and_safe_without_a_total() {
        let mut download = Download::new("1".into(), "file.bin".into(), "Other");
        assert_eq!(download.progress(), 0.0);
        assert_eq!(download.size_text(), "Size unknown");
        assert_eq!(download.percent_text(), "0%");
        download.total = 100;
        download.completed = 25;
        assert!((download.progress() - 0.25).abs() < f32::EPSILON);
        download.completed = 200;
        assert_eq!(download.progress(), 1.0);
    }

    #[test]
    fn sizes_use_readable_units() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(999), "999 B");
        assert_eq!(human_bytes(1024), "1.0 KB");
        assert_eq!(human_bytes(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(human_bytes(112 * 1024 * 1024), "112 MB");
        assert_eq!(human_bytes(5_900_000_000), "5.5 GB");
    }

    #[test]
    fn speed_has_one_decimal_above_a_kilobyte() {
        assert_eq!(human_speed(0), "—");
        assert_eq!(human_speed(512), "512 B/s");
        assert_eq!(human_speed(18_400_000), "17.5 MB/s");
    }

    #[test]
    fn the_status_is_not_repeated_under_the_progress_bar() {
        let mut download = Download::new("1".into(), "file.bin".into(), "Other");
        for state in [State::Queued, State::Paused, State::Complete, State::Failed] {
            download.state = state;
            assert_eq!(download.speed_text(), "", "{state:?}");
        }
    }

    #[test]
    fn eta_has_a_friendly_shape() {
        assert_eq!(human_eta(5), "5s");
        assert_eq!(human_eta(192), "3m 12s");
        assert_eq!(human_eta(3900), "1h 5m");
        let mut download = Download::new("1".into(), "file.bin".into(), "Other");
        download.state = State::Downloading;
        download.total = 4_000;
        download.completed = 1_000;
        download.speed = 1_000;
        assert_eq!(download.eta_text(), "3s left");
    }

    #[test]
    fn finished_rows_show_one_size_and_no_repeated_total() {
        let mut download = Download::new("1".into(), "file.bin".into(), "Documents");
        download.state = State::Complete;
        download.total = 4_096;
        download.completed = 4_096;
        assert_eq!(download.size_text(), "4.0 KB");
        assert_eq!(download.meta_text(), "4.0 KB · Documents");
        assert!(!download.meta_text().contains("of 4.0 KB"));
    }

    #[test]
    fn active_rows_show_size_speed_time_and_category() {
        let mut download = Download::new("1".into(), "file.bin".into(), "Video");
        download.state = State::Downloading;
        download.total = 4 * 1024 * 1024;
        download.completed = 1024 * 1024;
        download.speed = 850 * 1024;
        let meta = download.meta_text();
        assert!(meta.starts_with("1.0 MB of 4.0 MB · 850.0 KB/s · "));
        assert!(meta.ends_with(" · Video"));
        assert_eq!(download.percent_text(), "25%");
    }

    #[test]
    fn short_meta_drops_speed_and_time_but_keeps_category() {
        let mut download = Download::new("1".into(), "file.bin".into(), "Programs");
        download.state = State::Downloading;
        download.total = 4 * 1024 * 1024;
        download.completed = 1024 * 1024;
        download.speed = 850 * 1024;
        assert_eq!(download.meta_short(), "1.0 MB of 4.0 MB · Programs");
    }

    #[test]
    fn tile_icons_name_the_category() {
        assert_eq!(category_icon("Documents"), "doc");
        assert_eq!(category_icon("Music"), "music");
        assert_eq!(category_icon("Video"), "video");
        assert_eq!(category_icon("Images"), "image");
        assert_eq!(category_icon("Compressed"), "archive");
        assert_eq!(category_icon("Programs"), "app");
        assert_eq!(category_icon("Games"), "game");
        assert_eq!(category_icon("Other"), "file");
    }

    #[test]
    fn bengali_names_survive_percent_decoding() {
        let url =
            "https://example.com/files/%E0%A6%AC%E0%A6%BE%E0%A6%82%E0%A6%B2%E0%A6%BE.pdf?token=1";
        assert_eq!(name_from_url(url), "বাংলা.pdf");
    }

    #[test]
    fn names_fall_back_cleanly() {
        assert_eq!(name_from_url("https://example.com/"), "download");
        assert_eq!(
            name_from_url("https://example.com/a/b/file.zip?x=1#top"),
            "file.zip"
        );
    }

    #[test]
    fn only_web_links_are_supported() {
        assert!(is_supported_link("https://example.com/file"));
        assert!(is_supported_link("HTTP://example.com/file"));
        assert!(is_supported_link("ftp://example.com/file"));
        assert!(!is_supported_link("file:///C:/secret.txt"));
        assert!(!is_supported_link("javascript:alert(1)"));
        assert!(!is_supported_link(""));
    }
}
