//! Validation and repair of the saved download list.
//!
//! The saved list is a plain text file owned by the download component.  It is
//! normally fine, but a crash can leave a truncated line and an older build
//! could have written a whole-file allocation mode.  Startup repairs the file
//! instead of asking the user to delete anything by hand.

use std::io;
use std::path::{Path, PathBuf};

use tracing::{info, warn};

/// What repair changed in a saved list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Repair {
    /// Entries dropped because their link was unreadable or unsupported.
    pub dropped: usize,
    /// Whole-file allocation options replaced with the safe default.
    pub allocation_fixed: usize,
    /// True when a copy of the original file was kept beside it.
    pub backed_up: bool,
}

fn is_entry_start(line: &str) -> bool {
    !line.is_empty() && !line.starts_with(char::is_whitespace) && !line.starts_with('#')
}

fn is_supported_link(line: &str) -> bool {
    let link = line.trim().to_ascii_lowercase();
    link.starts_with("http://") || link.starts_with("https://") || link.starts_with("ftp://")
}

/// Rewrite one entry with the safe allocation mode.  Returns the repaired
/// entry and the number of unsafe allocation options it replaced.
fn clean_entry(entry: &[String]) -> (Vec<String>, usize) {
    let mut cleaned = Vec::with_capacity(entry.len() + 1);
    let mut fixed = 0;
    let mut has_safe = false;
    if let Some(first) = entry.first() {
        cleaned.push(first.trim_end().to_owned());
    }
    for line in entry.iter().skip(1) {
        let trimmed = line.trim_start();
        if trimmed.to_ascii_lowercase().starts_with("file-allocation=") {
            if !has_safe && trimmed.eq_ignore_ascii_case("file-allocation=none") {
                has_safe = true;
                cleaned.push(line.trim_end().to_owned());
            } else {
                fixed += 1;
            }
            continue;
        }
        // Keep only option lines; a stray plain line would start a new entry
        // and is dropped rather than trusted.
        if line.starts_with(char::is_whitespace) {
            cleaned.push(line.trim_end().to_owned());
        }
    }
    // Every restored entry states its mode explicitly so it can never fall
    // back to the component's own full-preallocation default.
    if !has_safe {
        cleaned.push(" file-allocation=none".to_owned());
    }
    (cleaned, fixed)
}

/// Split a text file into entries.  Comments and blank lines are ignored.
fn entries(text: &str) -> Vec<Vec<String>> {
    let mut result = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if is_entry_start(line) && !current.is_empty() {
            result.push(std::mem::take(&mut current));
        }
        if !current.is_empty() || !line.starts_with(char::is_whitespace) {
            current.push(line.to_owned());
        }
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("txt.bak")
}

fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("txt.tmp");
    std::fs::write(&temporary, text)?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(temporary, path)?;
    Ok(())
}

/// Repair a saved list in place.
///
/// A corrupt or unreadable file is copied to `<name>.bak` first, then replaced
/// with an empty list.  Individual bad entries are dropped; good entries keep
/// their place.  Any whole-file allocation option is replaced with `none`.
pub fn repair(path: &Path) -> io::Result<Repair> {
    if !path.is_file() {
        return Ok(Repair::default());
    }
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Repair::default()),
        Err(error) => return Err(error),
    };
    if bytes.is_empty() {
        return Ok(Repair::default());
    }
    let mut repair = Repair::default();
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            warn!(path = %path.display(), "the saved download list is not readable text");
            keep_backup(path)?;
            write_atomic(path, "")?;
            repair.backed_up = true;
            repair.dropped = 1;
            return Ok(repair);
        }
    };

    let mut repaired = String::new();
    for entry in entries(&text) {
        let Some(first) = entry.first() else {
            continue;
        };
        if !is_supported_link(first) {
            repair.dropped += 1;
            continue;
        }
        let (cleaned, fixed) = clean_entry(&entry);
        repair.allocation_fixed += fixed;
        for line in cleaned {
            repaired.push_str(&line);
            repaired.push('\n');
        }
    }

    if repair.dropped > 0 || repair.allocation_fixed > 0 || repaired != text {
        keep_backup(path)?;
        repair.backed_up = true;
        write_atomic(path, &repaired)?;
        info!(
            dropped = repair.dropped,
            allocation_fixed = repair.allocation_fixed,
            "saved download list repaired"
        );
    }
    Ok(repair)
}

fn keep_backup(path: &Path) -> io::Result<()> {
    let backup = backup_path(path);
    if path.exists() {
        std::fs::copy(path, &backup)?;
    }
    Ok(())
}

/// Remove entries whose link is in `links`; used before a restart so a
/// download that repeatedly crashed the component is not submitted again.
pub fn remove_links(path: &Path, links: &[String]) -> io::Result<usize> {
    if links.is_empty() || !path.is_file() {
        return Ok(0);
    }
    let text = std::fs::read_to_string(path)?;
    let mut removed = 0;
    let mut kept = String::new();
    for entry in entries(&text) {
        let Some(first) = entry.first() else {
            continue;
        };
        if links.iter().any(|link| link == first.trim()) {
            removed += 1;
            continue;
        }
        for line in entry {
            kept.push_str(&line);
            kept.push('\n');
        }
    }
    if removed > 0 {
        keep_backup(path)?;
        write_atomic(path, &kept)?;
        info!(removed, "crashed downloads removed from the saved list");
    }
    Ok(removed)
}

/// Read every link in a saved list.  Used by the tests.
#[cfg(test)]
pub fn links(path: &Path) -> io::Result<Vec<String>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    Ok(entries(&text)
        .into_iter()
        .filter_map(|entry| entry.first().map(|line| line.trim().to_owned()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("night-downloader-tests")
            .join(format!("session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        dir
    }

    #[test]
    fn a_healthy_list_keeps_its_entries_and_gains_the_safe_mode() {
        let dir = test_dir("healthy");
        let path = dir.join("session.txt");
        std::fs::write(
            &path,
            "https://example.com/a.bin\n gid=abc\n dir=C:\\Downloads\n",
        )
        .expect("write");
        let repair = repair(&path).expect("repair");
        assert_eq!(repair.dropped, 0);
        assert!(repair.allocation_fixed == 0);
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("https://example.com/a.bin"));
        assert!(text.contains(" gid=abc"));
        assert!(text.contains(" file-allocation=none"));
        assert!(!std::fs::read_to_string(dir.join("session.txt.bak"))
            .unwrap_or_default()
            .contains("file-allocation=none"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_list_that_already_states_the_safe_mode_is_left_alone() {
        let dir = test_dir("already-safe");
        let path = dir.join("session.txt");
        let original = "https://example.com/a.bin\n gid=abc\n file-allocation=none\n";
        std::fs::write(&path, original).expect("write");
        let repair = repair(&path).expect("repair");
        assert!(!repair.backed_up);
        assert_eq!(repair.allocation_fixed, 0);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), original);
        assert!(!dir.join("session.txt.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unsafe_allocation_option_is_replaced_and_backed_up() {
        let dir = test_dir("unsafe");
        let path = dir.join("session.txt");
        std::fs::write(
            &path,
            "https://example.com/a.bin\n gid=abc\n file-allocation=falloc\n",
        )
        .expect("write");
        let repair = repair(&path).expect("repair");
        assert_eq!(repair.allocation_fixed, 1);
        assert!(repair.backed_up);
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains(" file-allocation=none"));
        assert!(!text.contains("falloc"));
        assert!(dir.join("session.txt.bak").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_entry_is_dropped_without_losing_the_good_ones() {
        let dir = test_dir("bad-entry");
        let path = dir.join("session.txt");
        std::fs::write(
            &path,
            "ftp://example.com/good.bin\n gid=one\nnot a link\n gid=two\nhttps://example.com/also.bin\n",
        )
        .expect("write");
        let repair = repair(&path).expect("repair");
        assert_eq!(repair.dropped, 1);
        let links = links(&path).expect("links");
        assert_eq!(
            links,
            vec![
                "ftp://example.com/good.bin".to_owned(),
                "https://example.com/also.bin".to_owned()
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_file_is_backed_up_and_replaced() {
        let dir = test_dir("corrupt");
        let path = dir.join("session.txt");
        std::fs::write(&path, [0xff, 0xfe, 0x00, 0x80]).expect("write");
        let repair = repair(&path).expect("repair");
        assert!(repair.backed_up);
        assert_eq!(repair.dropped, 1);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
        assert!(dir.join("session.txt.bak").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removing_links_keeps_every_other_entry() {
        let dir = test_dir("remove");
        let path = dir.join("session.txt");
        std::fs::write(
            &path,
            "https://example.com/a.bin\n gid=a\nhttps://example.com/b.bin\n gid=b\n",
        )
        .expect("write");
        let removed =
            remove_links(&path, &["https://example.com/a.bin".to_owned()]).expect("remove");
        assert_eq!(removed, 1);
        assert_eq!(
            links(&path).expect("links"),
            vec!["https://example.com/b.bin".to_owned()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
