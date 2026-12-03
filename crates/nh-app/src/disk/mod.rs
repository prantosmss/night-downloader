//! Disk-space protection.
//!
//! Two rules keep a download from starving a drive:
//! 1. A preflight check before anything is written.
//! 2. A watchdog that pauses work when free space nears the floor.
//!
//! Everything here except [`SystemSpace`] is pure logic so it can be tested
//! with a fake drive.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Component, Path, PathBuf};

/// Space kept free on the Windows drive, in bytes, unless the percentage is
/// larger.
pub const DEFAULT_SYSTEM_FLOOR: u64 = 10 * 1024 * 1024 * 1024;
/// Space kept free on every other drive, in bytes.
pub const DEFAULT_OTHER_FLOOR: u64 = 1024 * 1024 * 1024;
/// Ten percent of the Windows drive.
pub const DEFAULT_SYSTEM_PERCENT: u8 = 10;
/// Two percent of any other drive.
pub const DEFAULT_OTHER_PERCENT: u8 = 2;
/// The largest share of a drive the user may keep free.
pub const MAX_KEEP_FREE_PERCENT: u8 = 50;
/// Room that must come back before a stopped download may resume.
pub const DEFAULT_RESUME_BUFFER: u64 = 2 * 1024 * 1024 * 1024;
/// How many failed drive reads in a row stop that drive's downloads.
pub const READ_FAILURE_LIMIT: u8 = 3;

/// How often drives are checked while work is moving.
pub const ACTIVE_POLL: std::time::Duration = std::time::Duration::from_millis(400);
/// How often drives are checked while everything is idle or stopped.
pub const IDLE_POLL: std::time::Duration = std::time::Duration::from_millis(2000);

/// Free and total bytes on one volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeSpace {
    pub free: u64,
    pub total: u64,
}

/// Where free space comes from. Tests use a fake drive.
pub trait SpaceSource: Send + Sync {
    fn volume_space(&self, path: &Path) -> io::Result<VolumeSpace>;
}

/// The real Windows volumes.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemSpace;

impl SpaceSource for SystemSpace {
    fn volume_space(&self, path: &Path) -> io::Result<VolumeSpace> {
        system_volume_space(path)
    }
}

/// The folder that holds the volume a path lives on: `C:\` or
/// `\\server\share\`.
pub fn drive_root(path: &Path) -> Option<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let mut components = absolute.components();
    match components.next()? {
        Component::Prefix(prefix) => {
            let mut root = PathBuf::from(prefix.as_os_str());
            root.push(std::path::MAIN_SEPARATOR.to_string());
            Some(root)
        }
        Component::RootDir => Some(PathBuf::from(std::path::MAIN_SEPARATOR.to_string())),
        _ => None,
    }
}

/// "C:" or "\\server\share" for a drive root.
pub fn drive_label(root: &Path) -> String {
    let text = root.to_string_lossy();
    text.trim_end_matches(['\\', '/']).to_owned()
}

/// True when the volume is the one Windows itself runs from.
pub fn is_system_drive(root: &Path) -> bool {
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    drive_label(root).eq_ignore_ascii_case(system.trim_end_matches(['\\', '/']))
}

/// The root of the volume Windows runs from, for reading its live space.
pub fn system_drive_root() -> PathBuf {
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    let mut root = PathBuf::from(system.trim_end_matches(['\\', '/']));
    root.push(std::path::MAIN_SEPARATOR.to_string());
    root
}

/// User-chosen minimums. The percentage rule is applied on top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskPolicy {
    pub system_floor: u64,
    pub other_floor: u64,
    pub system_percent: u8,
    pub other_percent: u8,
    pub resume_buffer: u64,
}

impl Default for DiskPolicy {
    fn default() -> Self {
        Self {
            system_floor: DEFAULT_SYSTEM_FLOOR,
            other_floor: DEFAULT_OTHER_FLOOR,
            system_percent: DEFAULT_SYSTEM_PERCENT,
            other_percent: DEFAULT_OTHER_PERCENT,
            resume_buffer: DEFAULT_RESUME_BUFFER,
        }
    }
}

impl DiskPolicy {
    /// The larger of the configured size and the share of the Windows drive.
    pub fn system_floor_for(&self, total: u64) -> u64 {
        self.system_floor
            .max(total.saturating_mul(self.system_percent as u64) / 100)
    }

    /// The larger of the configured size and the share of any other drive.
    pub fn other_floor_for(&self, total: u64) -> u64 {
        self.other_floor
            .max(total.saturating_mul(self.other_percent as u64) / 100)
    }

    /// The larger of the configured size and the share of the volume. A zero
    /// size or a zero share simply leaves the other rule in charge.
    pub fn floor_for(&self, root: &Path, total: u64) -> u64 {
        if is_system_drive(root) {
            self.system_floor_for(total)
        } else {
            self.other_floor_for(total)
        }
    }
}

/// One preflight question: may this download start on this drive?
#[derive(Debug, Clone, Copy)]
pub struct SpaceRequest<'a> {
    pub path: &'a Path,
    pub total: u64,
    pub completed: u64,
    /// Remaining bytes already promised to other downloads on the same drive.
    pub promised: u64,
}

/// The answer, with the numbers the dialog needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceVerdict {
    pub drive: String,
    /// Bytes the file still needs.
    pub remaining: u64,
    pub free: u64,
    pub floor: u64,
    pub promised: u64,
    /// Free space after the promises are taken out.
    pub available: u64,
    /// Remaining bytes plus the floor.
    pub needed: u64,
    pub ok: bool,
}

/// Decide whether a download fits. An unknown size still needs room above the
/// kept-free floor; the watchdog covers the bytes once they start moving.
pub fn preflight(
    source: &dyn SpaceSource,
    policy: &DiskPolicy,
    request: SpaceRequest<'_>,
) -> io::Result<SpaceVerdict> {
    let root = drive_root(request.path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the folder has no drive"))?;
    let space = source.volume_space(&root)?;
    let floor = policy.floor_for(&root, space.total);
    let remaining = request.total.saturating_sub(request.completed);
    let needed = remaining.saturating_add(floor);
    let available = space.free.saturating_sub(request.promised);
    let ok = available > needed;
    Ok(SpaceVerdict {
        drive: drive_label(&root),
        remaining,
        free: space.free,
        floor,
        promised: request.promised,
        available,
        needed,
        ok,
    })
}

/// The sentence shown when a download cannot start.
pub fn space_message(verdict: &SpaceVerdict) -> String {
    let promised = if verdict.promised > 0 {
        format!(
            ", {} promised to other downloads",
            crate::model::human_bytes(verdict.promised)
        )
    } else {
        String::new()
    };
    if verdict.remaining == 0 {
        return format!(
            "Not enough free space on {} ({} free, {} kept free{}). Free up space or choose another folder.",
            verdict.drive,
            crate::model::human_bytes(verdict.free),
            crate::model::human_bytes(verdict.floor),
            promised,
        );
    }
    format!(
        "Not enough space on {} (needs {}, {} free, {} kept free{}). Free up space or choose another folder.",
        verdict.drive,
        crate::model::human_bytes(verdict.remaining),
        crate::model::human_bytes(verdict.free),
        crate::model::human_bytes(verdict.floor),
        promised,
    )
}

/// True when the drive is at its floor.
pub fn low_space(free: u64, floor: u64) -> bool {
    free <= floor
}

/// True when enough space came back to let a stopped download resume.
pub fn resume_allowed(free: u64, floor: u64, buffer: u64) -> bool {
    free > floor.saturating_add(buffer)
}

/// Remembers consecutive failed reads per drive. The third failure in a row
/// asks the caller to stop that drive's downloads; one good read clears it.
#[derive(Debug, Default)]
pub struct DriveReadHealth {
    failures: BTreeMap<String, u8>,
}

impl DriveReadHealth {
    /// Record a failed read. True only on the third failure in a row.
    pub fn failed(&mut self, drive: &str) -> bool {
        let count = self.failures.entry(drive.to_owned()).or_insert(0);
        *count = count.saturating_add(1);
        if *count >= READ_FAILURE_LIMIT {
            *count = 0;
            true
        } else {
            false
        }
    }

    /// Record a good read and forget earlier failures.
    pub fn ok(&mut self, drive: &str) {
        self.failures.remove(drive);
    }

    #[cfg(test)]
    pub fn count(&self, drive: &str) -> u8 {
        self.failures.get(drive).copied().unwrap_or(0)
    }
}

/// Remaining bytes for a download. Unknown sizes count as zero.
pub fn remaining(total: u64, completed: u64) -> u64 {
    total.saturating_sub(completed)
}

/// Read a friendly size such as `10 GB`, `1G` or `512 MB`.
pub fn parse_size(text: &str) -> Option<u64> {
    let compact: String = text
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    if compact.is_empty() {
        return None;
    }
    let upper = compact.to_ascii_uppercase();
    let units = [
        ("TB", 1024u64.pow(4)),
        ("GB", 1024u64.pow(3)),
        ("MB", 1024u64.pow(2)),
        ("KB", 1024),
        ("T", 1024u64.pow(4)),
        ("G", 1024u64.pow(3)),
        ("M", 1024u64.pow(2)),
        ("K", 1024),
        ("B", 1),
    ];
    let (digits, multiplier) = units
        .iter()
        .find_map(|(suffix, multiplier)| {
            upper
                .strip_suffix(suffix)
                .map(|digits| (digits, *multiplier))
        })
        .unwrap_or((upper.as_str(), 1));
    if digits.is_empty() {
        return None;
    }
    let value: f64 = digits.parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let bytes = value * multiplier as f64;
    if bytes > u64::MAX as f64 {
        return None;
    }
    Some(bytes.round() as u64)
}

/// The friendly form used by the settings rows.
pub fn size_text(bytes: u64) -> String {
    crate::model::human_bytes(bytes)
}

/// Remembers which drives have already been warned about so one incident does
/// not produce a message per row, and so a recovery is announced only once.
#[derive(Debug, Default)]
pub struct IncidentLog {
    warned: BTreeSet<String>,
    recovered: BTreeSet<String>,
}

impl IncidentLog {
    /// True the first time a drive runs low in an incident.
    pub fn warn(&mut self, drive: &str) -> bool {
        self.recovered.remove(drive);
        self.warned.insert(drive.to_owned())
    }

    /// True the first time enough space came back after a warning.
    pub fn recover(&mut self, drive: &str) -> bool {
        if self.warned.remove(drive) {
            self.recovered.insert(drive.to_owned())
        } else {
            false
        }
    }

    /// Drop every memory of a drive, for example when the user resumes it.
    pub fn clear(&mut self, drive: &str) {
        self.warned.remove(drive);
        self.recovered.remove(drive);
    }
}

#[cfg(windows)]
fn system_volume_space(path: &Path) -> io::Result<VolumeSpace> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let root = drive_root(path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the folder has no drive"))?;
    let wide: Vec<u16> = root
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    let mut total = 0u64;
    // SAFETY: `wide` is nul-terminated and the two out-pointers are valid
    // writable u64 values for the duration of the call.
    let ok =
        unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(VolumeSpace { free, total })
    }
}

#[cfg(not(windows))]
fn system_volume_space(_path: &Path) -> io::Result<VolumeSpace> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "disk space is only read on Windows for now",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A fake drive: every root reports the same numbers unless overridden.
    struct FakeSpace {
        volumes: HashMap<String, VolumeSpace>,
        fallback: VolumeSpace,
    }

    impl FakeSpace {
        fn new(free: u64, total: u64) -> Self {
            Self {
                volumes: HashMap::new(),
                fallback: VolumeSpace { free, total },
            }
        }
    }

    impl SpaceSource for FakeSpace {
        fn volume_space(&self, path: &Path) -> io::Result<VolumeSpace> {
            let root = drive_root(path)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no drive"))?;
            Ok(self
                .volumes
                .get(&drive_label(&root))
                .copied()
                .unwrap_or(self.fallback))
        }
    }

    fn request(total: u64, completed: u64, promised: u64) -> SpaceRequest<'static> {
        SpaceRequest {
            path: Path::new("C:/Users/You/Downloads/file.bin"),
            total,
            completed,
            promised,
        }
    }

    #[test]
    fn a_download_that_does_not_fit_is_refused() {
        let source = FakeSpace::new(37 * 1024 * 1024 * 1024, 100 * 1024 * 1024 * 1024);
        let verdict = preflight(
            &source,
            &DiskPolicy::default(),
            request(45 * 1024 * 1024 * 1024, 0, 0),
        )
        .expect("space");
        assert!(!verdict.ok);
        assert_eq!(verdict.drive, "C:");
        assert_eq!(verdict.remaining, 45 * 1024 * 1024 * 1024);
        assert_eq!(verdict.floor, DEFAULT_SYSTEM_FLOOR);
        let message = space_message(&verdict);
        assert!(message.starts_with("Not enough space on C:"));
        assert!(message.contains("45 GB"));
        assert!(message.contains("37 GB free"));
        assert!(message.contains("10 GB kept free"));
        assert!(message.ends_with("Free up space or choose another folder."));
    }

    #[test]
    fn a_download_that_fits_passes() {
        let source = FakeSpace::new(200 * 1024 * 1024 * 1024, 500 * 1024 * 1024 * 1024);
        let verdict = preflight(
            &source,
            &DiskPolicy::default(),
            request(45 * 1024 * 1024 * 1024, 0, 0),
        )
        .expect("space");
        assert!(verdict.ok);
    }

    #[test]
    fn only_the_bytes_still_missing_have_to_fit() {
        // 40 GB of a 45 GB file are already on disk; 16 GB free is enough
        // for the last 5 GB plus the 10 GB floor.
        let source = FakeSpace::new(16 * 1024 * 1024 * 1024, 100 * 1024 * 1024 * 1024);
        let verdict = preflight(
            &source,
            &DiskPolicy::default(),
            request(45 * 1024 * 1024 * 1024, 40 * 1024 * 1024 * 1024, 0),
        )
        .expect("space");
        assert_eq!(verdict.remaining, 5 * 1024 * 1024 * 1024);
        assert!(verdict.ok);
    }

    #[test]
    fn space_promised_to_other_downloads_is_taken_out() {
        let source = FakeSpace::new(50 * 1024 * 1024 * 1024, 500 * 1024 * 1024 * 1024);
        let verdict = preflight(
            &source,
            &DiskPolicy::default(),
            request(30 * 1024 * 1024 * 1024, 0, 40 * 1024 * 1024 * 1024),
        )
        .expect("space");
        assert_eq!(verdict.available, 10 * 1024 * 1024 * 1024);
        assert!(!verdict.ok);
        let message = space_message(&verdict);
        assert!(message.contains("30 GB"));
        assert!(message.contains("40 GB promised to other downloads"));
        assert!(message.ends_with("Free up space or choose another folder."));
    }

    #[test]
    fn the_floor_is_the_larger_of_size_and_percent() {
        let policy = DiskPolicy::default();
        let system = Path::new("C:/");
        let other = Path::new("D:/");
        // Large drives: the percentage wins over the configured size.
        assert_eq!(
            policy.floor_for(system, 500 * 1024 * 1024 * 1024),
            50 * 1024 * 1024 * 1024
        );
        assert_eq!(
            policy.floor_for(other, 500 * 1024 * 1024 * 1024),
            10 * 1024 * 1024 * 1024
        );
        // Smaller drives: the configured size wins.
        assert_eq!(
            policy.floor_for(system, 50 * 1024 * 1024 * 1024),
            DEFAULT_SYSTEM_FLOOR
        );
        assert_eq!(
            policy.floor_for(other, 10 * 1024 * 1024 * 1024),
            DEFAULT_OTHER_FLOOR
        );
        assert_eq!(
            policy.floor_for(other, 100 * 1024 * 1024 * 1024),
            2 * 1024 * 1024 * 1024
        );
    }

    #[test]
    fn a_zero_percent_uses_only_the_size() {
        let policy = DiskPolicy {
            system_floor: 3 * 1024 * 1024 * 1024,
            other_floor: 512 * 1024 * 1024,
            system_percent: 0,
            other_percent: 0,
            ..DiskPolicy::default()
        };
        assert_eq!(
            policy.floor_for(Path::new("C:/"), 500 * 1024 * 1024 * 1024),
            3 * 1024 * 1024 * 1024
        );
        assert_eq!(
            policy.floor_for(Path::new("D:/"), 500 * 1024 * 1024 * 1024),
            512 * 1024 * 1024
        );
    }

    #[test]
    fn a_zero_size_uses_only_the_percent() {
        let policy = DiskPolicy {
            system_floor: 0,
            other_floor: 0,
            system_percent: 10,
            other_percent: 2,
            ..DiskPolicy::default()
        };
        assert_eq!(
            policy.floor_for(Path::new("C:/"), 500 * 1024 * 1024 * 1024),
            50 * 1024 * 1024 * 1024
        );
        assert_eq!(
            policy.floor_for(Path::new("D:/"), 500 * 1024 * 1024 * 1024),
            10 * 1024 * 1024 * 1024
        );
    }

    #[test]
    fn the_larger_rule_wins_in_both_directions() {
        let size_wins = DiskPolicy {
            system_floor: 10 * 1024 * 1024 * 1024,
            system_percent: 10,
            ..DiskPolicy::default()
        };
        assert_eq!(
            size_wins.floor_for(Path::new("C:/"), 50 * 1024 * 1024 * 1024),
            10 * 1024 * 1024 * 1024
        );
        let percent_wins = DiskPolicy {
            system_floor: 1024 * 1024 * 1024,
            system_percent: 10,
            ..DiskPolicy::default()
        };
        assert_eq!(
            percent_wins.floor_for(Path::new("C:/"), 50 * 1024 * 1024 * 1024),
            5 * 1024 * 1024 * 1024
        );
    }

    #[test]
    fn an_unknown_size_needs_space_above_the_floor() {
        let floor = DEFAULT_SYSTEM_FLOOR;
        let source = FakeSpace::new(floor, 100 * 1024 * 1024 * 1024);
        let verdict = preflight(&source, &DiskPolicy::default(), request(0, 0, 0)).expect("space");
        assert!(!verdict.ok);
        assert_eq!(verdict.remaining, 0);

        let source = FakeSpace::new(floor + 1, 100 * 1024 * 1024 * 1024);
        let verdict = preflight(&source, &DiskPolicy::default(), request(0, 0, 0)).expect("space");
        assert!(verdict.ok);
    }

    #[test]
    fn the_watchdog_triggers_at_the_floor() {
        let floor = 10 * 1024 * 1024 * 1024;
        assert!(low_space(floor, floor));
        assert!(low_space(floor - 1, floor));
        assert!(!low_space(floor + 1024, floor));
    }

    #[test]
    fn resuming_uses_the_configured_buffer() {
        let floor = 10 * 1024 * 1024 * 1024;
        let buffer = 2 * 1024 * 1024 * 1024;
        assert!(!resume_allowed(floor, floor, buffer));
        assert!(!resume_allowed(floor + buffer, floor, buffer));
        assert!(resume_allowed(floor + buffer + 1, floor, buffer));
        assert!(resume_allowed(floor + 1, floor, 0));
    }

    #[test]
    fn three_failed_reads_stop_a_drive_and_one_good_read_clears_it() {
        let mut health = DriveReadHealth::default();
        assert!(!health.failed("C:"));
        assert_eq!(health.count("C:"), 1);
        assert!(!health.failed("C:"));
        assert_eq!(health.count("C:"), 2);
        assert!(health.failed("C:"));
        assert_eq!(health.count("C:"), 0);
        // A good read in the middle starts the count over.
        assert!(!health.failed("C:"));
        assert!(!health.failed("C:"));
        health.ok("C:");
        assert_eq!(health.count("C:"), 0);
        assert!(!health.failed("C:"));
    }

    #[test]
    fn remaining_bytes_never_go_below_zero() {
        assert_eq!(remaining(100, 40), 60);
        assert_eq!(remaining(100, 100), 0);
        assert_eq!(remaining(100, 120), 0);
        assert_eq!(remaining(0, 0), 0);
    }

    #[test]
    fn friendly_sizes_round_trip() {
        assert_eq!(parse_size("10 GB"), Some(10 * 1024 * 1024 * 1024));
        assert_eq!(parse_size("1G"), Some(1024 * 1024 * 1024));
        assert_eq!(parse_size("512 MB"), Some(512 * 1024 * 1024));
        assert_eq!(parse_size("2048"), Some(2048));
        assert_eq!(parse_size("1.5 GB"), Some(1536 * 1024 * 1024));
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("lots"), None);
        assert_eq!(parse_size("GB"), None);
        assert_eq!(size_text(10 * 1024 * 1024 * 1024), "10 GB");
        assert_eq!(size_text(1024 * 1024 * 1024), "1.0 GB");
    }

    #[test]
    fn one_incident_produces_one_warning_and_one_recovery() {
        let mut log = IncidentLog::default();
        assert!(log.warn("C:"));
        assert!(!log.warn("C:"));
        assert!(log.recover("C:"));
        assert!(!log.recover("C:"));
        // A later incident may warn again.
        assert!(log.warn("C:"));
        log.clear("C:");
        assert!(log.warn("C:"));
    }

    #[test]
    fn drive_roots_and_labels_are_readable() {
        assert_eq!(
            drive_root(Path::new("C:/Users/You/file.bin")),
            Some(PathBuf::from("C:\\"))
        );
        assert_eq!(drive_label(Path::new("C:\\")), "C:");
        assert_eq!(
            drive_label(Path::new("\\\\server\\share\\")),
            "\\\\server\\share"
        );
    }

    #[test]
    fn the_windows_drive_is_recognised() {
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
        assert!(is_system_drive(Path::new(&format!("{system}\\"))));
        let other = if system.eq_ignore_ascii_case("D:") {
            "E:"
        } else {
            "D:"
        };
        assert!(!is_system_drive(Path::new(&format!("{other}\\"))));
    }

    #[test]
    fn a_missing_volume_is_reported() {
        struct Missing;
        impl SpaceSource for Missing {
            fn volume_space(&self, _path: &Path) -> io::Result<VolumeSpace> {
                Err(io::Error::new(io::ErrorKind::NotFound, "no such drive"))
            }
        }
        let result = preflight(&Missing, &DiskPolicy::default(), request(10, 0, 0));
        assert!(result.is_err());
    }
}
