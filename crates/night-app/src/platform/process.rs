//! Process housekeeping for the download component: a stored process id, a
//! safe cleanup of a process left by an earlier run, and file moves.
//!
//! The stored id alone is not trusted. Before stopping anything, the image
//! path of the process is compared with the bundled binary, so a recycled id
//! can never kill an unrelated program.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tracing::{info, warn};

pub fn write_pid(path: &Path, pid: u32) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, pid.to_string()).context("writing the download process id")
}

/// Read a stored id. Kept separate from the file system so it can be tested.
pub fn read_pid(path: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(path).ok()?;
    text.trim().parse::<u32>().ok().filter(|pid| *pid > 0)
}

/// Stop a component left behind by an earlier run, if the stored id really
/// belongs to it. Returns the id that was stopped.
#[cfg(windows)]
pub fn kill_leftover(binary: &Path, path: &Path) -> Option<u32> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    let pid = read_pid(path)?;
    let image = match image_path(pid) {
        Some(image) => image,
        None => {
            let _ = std::fs::remove_file(path);
            return None;
        }
    };
    if !same_file(&image, binary) {
        warn!(
            pid,
            "stored process id does not belong to the download component"
        );
        let _ = std::fs::remove_file(path);
        return None;
    }

    // SAFETY: the process id came from our own file and the image path was
    // checked above. The handle is closed on every path.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            let _ = std::fs::remove_file(path);
            return None;
        }
        let stopped = TerminateProcess(handle, 1) != 0;
        if stopped {
            WaitForSingleObject(handle, 3000);
        }
        CloseHandle(handle);
        let _ = std::fs::remove_file(path);
        if stopped {
            info!(pid, "stopped a download component left by an earlier run");
            Some(pid)
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
pub fn kill_leftover(_binary: &Path, path: &Path) -> Option<u32> {
    let pid = read_pid(path)?;
    let _ = std::fs::remove_file(path);
    Some(pid)
}

#[cfg(windows)]
fn image_path(pid: u32) -> Option<PathBuf> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    // SAFETY: the handle is checked and closed; the buffer is valid and its
    // length is passed separately.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buffer = vec![0u16; 32_768];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &buffer[..size as usize],
        )))
    }
}

fn same_file(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase()
    };
    normalize(left) == normalize(right)
}

/// Move a file, falling back to a copy when the two paths are on different
/// volumes. Returns the path actually written, which gains a number when the
/// target already exists.
pub fn move_file(from: &Path, to: &Path) -> Result<PathBuf> {
    if same_file(from, to) {
        return Ok(to.to_path_buf());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let target = unique_target(to);
    if std::fs::rename(from, &target).is_err() {
        std::fs::copy(from, &target)
            .with_context(|| format!("copying {} to {}", from.display(), target.display()))?;
        std::fs::remove_file(from).with_context(|| format!("removing {}", from.display()))?;
    }
    Ok(target)
}

pub(crate) fn unique_target(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("file");
    let extension = path.extension().and_then(|extension| extension.to_str());
    for index in 1..10_000 {
        let name = match extension {
            Some(extension) => format!("{stem} ({index}).{extension}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_process_ids_are_read_strictly() {
        let folder = std::env::temp_dir()
            .join("night-downloader-tests")
            .join("pid");
        std::fs::create_dir_all(&folder).expect("folder");
        let path = folder.join("engine.pid");
        std::fs::write(&path, " 4242\n").expect("write");
        assert_eq!(read_pid(&path), Some(4242));
        std::fs::write(&path, "not a number").expect("write");
        assert_eq!(read_pid(&path), None);
        std::fs::write(&path, "0").expect("write");
        assert_eq!(read_pid(&path), None);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn moving_a_file_never_overwrites_an_existing_one() {
        let folder = std::env::temp_dir()
            .join("night-downloader-tests")
            .join("move-file");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("folder");
        let source = folder.join("part.bin");
        let target = folder.join("done.bin");
        std::fs::write(&source, b"new").expect("source");
        std::fs::write(&target, b"old").expect("target");

        let moved = move_file(&source, &target).expect("move");
        assert_eq!(moved, folder.join("done (1).bin"));
        assert_eq!(std::fs::read(&moved).expect("read"), b"new");
        assert_eq!(std::fs::read(&target).expect("read"), b"old");
        assert!(!source.exists());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_move_to_the_same_path_changes_nothing() {
        let folder = std::env::temp_dir()
            .join("night-downloader-tests")
            .join("move-same");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("folder");
        let file = folder.join("part.bin");
        std::fs::write(&file, b"keep").expect("file");
        assert_eq!(move_file(&file, &file).expect("move"), file);
        assert_eq!(std::fs::read(&file).expect("read"), b"keep");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_normal_move_keeps_the_name() {
        let folder = std::env::temp_dir()
            .join("night-downloader-tests")
            .join("move-plain");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("folder");
        let source = folder.join("part.bin");
        let target = folder.join("done.bin");
        std::fs::write(&source, b"new").expect("source");
        assert_eq!(move_file(&source, &target).expect("move"), target);
        assert_eq!(std::fs::read(&target).expect("read"), b"new");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
