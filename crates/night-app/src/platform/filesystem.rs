//! Disk capabilities used by the guarded allocation option, plus a verified
//! copy for finishing a file on another drive.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::allocation::DriveFacts;
pub fn drive_facts(path: &Path) -> DriveFacts {
    #[cfg(windows)]
    {
        DriveFacts {
            ntfs: is_ntfs(path),
            fixed: is_local_fixed(path),
            fast_reservation: fast_reservation_available(path),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        DriveFacts::default()
    }
}

#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn volume_root(path: &Path) -> Option<PathBuf> {
    crate::disk::drive_root(path)
}

/// True when the volume uses NTFS.  FAT32 and exFAT report different names;
/// a network share usually reports NTFS but is rejected by [`is_local_fixed`].
#[cfg(windows)]
pub fn is_ntfs(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;

    let Some(root) = volume_root(path) else {
        return false;
    };
    let root = wide(&root);
    let mut name = [0u16; 32];
    // SAFETY: all pointers refer to valid buffers for the duration of the call.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if ok == 0 {
        return false;
    }
    let end = name
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end]).eq_ignore_ascii_case("NTFS")
}

#[cfg(not(windows))]
pub fn is_ntfs(_path: &Path) -> bool {
    false
}

/// True for a local fixed disk.  DRIVE_FIXED is 3 in the Windows API.
#[cfg(windows)]
pub fn is_local_fixed(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

    let Some(root) = volume_root(path) else {
        return false;
    };
    let root = wide(&root);
    // SAFETY: the string is nul-terminated.
    unsafe { GetDriveTypeW(root.as_ptr()) == 3 }
}

#[cfg(not(windows))]
pub fn is_local_fixed(_path: &Path) -> bool {
    false
}

/// Try the exact fast path the download component uses.  It reserves clusters
/// and marks the data valid; when the required privilege is missing the call
/// fails, and the caller treats reserving as unsupported instead of letting a
/// slower zero-fill fallback run.
#[cfg(windows)]
pub fn fast_reservation_available(path: &Path) -> bool {
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, SetEndOfFile, SetFileInformationByHandle, SetFilePointerEx, SetFileValidData,
        FILE_ALLOCATION_INFO, FILE_ATTRIBUTE_TEMPORARY, FILE_BEGIN, FILE_SHARE_READ,
        FILE_SHARE_WRITE,
    };
    use windows_sys::Win32::Storage::FileSystem::{CREATE_ALWAYS, FILE_INFO_BY_HANDLE_CLASS};

    if !is_ntfs(path) || !is_local_fixed(path) {
        return false;
    }
    let probe = path.join(format!(
        ".night-reserve-test-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    let name = wide(&probe);
    // SAFETY: the path is nul-terminated, and the handle is checked and closed
    // on every path below.
    unsafe {
        let handle = CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_TEMPORARY,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return false;
        }
        const SIZE: i64 = 1024 * 1024;
        let allocation = FILE_ALLOCATION_INFO {
            AllocationSize: SIZE,
        };
        let allocated = SetFileInformationByHandle(
            handle,
            5 as FILE_INFO_BY_HANDLE_CLASS,
            &allocation as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<FILE_ALLOCATION_INFO>() as u32,
        );
        let mut position = 0i64;
        let moved = SetFilePointerEx(handle, SIZE, &mut position, FILE_BEGIN);
        let ended = SetEndOfFile(handle);
        let valid = SetFileValidData(handle, SIZE);
        CloseHandle(handle);
        let _ = std::fs::remove_file(&probe);
        allocated != 0 && moved != 0 && ended != 0 && valid != 0
    }
}

#[cfg(not(windows))]
pub fn fast_reservation_available(_path: &Path) -> bool {
    false
}

/// Mark the default unfinished folder as hidden, as its name promises.  The
/// attribute is only cosmetic; every path still uses the folder normally.
#[cfg(windows)]
pub fn hide_folder(path: &Path) {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN,
    };

    let name = wide(path);
    // SAFETY: the path is nul-terminated and the second call only writes
    // attributes on the same valid path.
    unsafe {
        let current = GetFileAttributesW(name.as_ptr());
        if current != u32::MAX {
            let _ = SetFileAttributesW(name.as_ptr(), current | FILE_ATTRIBUTE_HIDDEN);
        }
    }
}

#[cfg(not(windows))]
pub fn hide_folder(_path: &Path) {}

/// Create the file when needed and ask Windows to treat unwritten ranges as
/// holes.  A multi-connection download writes the first bytes of every part of
/// the file in a different order; without the sparse flag NTFS allocates and
/// zero-fills every byte up to the furthest part, which can consume gigabytes
/// before the data arrives.  The flag is harmless when the filesystem does not
/// support it: the caller keeps downloading normally.
#[cfg(windows)]
pub fn mark_sparse(path: &Path) -> Result<()> {
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_ALWAYS,
    };
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
    use windows_sys::Win32::System::IO::DeviceIoControl;

    let name = wide(path);
    // SAFETY: the path is nul-terminated, the handle is checked, and it is
    // closed on every path below. The ioctl only reads its (empty) input.
    unsafe {
        let handle = CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("opening {} as a sparse file", path.display()));
        }
        let mut returned = 0u32;
        let marked = DeviceIoControl(
            handle,
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        );
        let error = (marked == 0).then(std::io::Error::last_os_error);
        CloseHandle(handle);
        match error {
            Some(error) => {
                Err(error).with_context(|| format!("marking {} as sparse", path.display()))
            }
            None => Ok(()),
        }
    }
}

#[cfg(not(windows))]
pub fn mark_sparse(_path: &Path) -> Result<()> {
    Ok(())
}

/// Copy a finished file to another drive, reporting progress as bytes are
/// written.  The destination is checked for its full length before the source
/// is removed.  Returns the path actually written.
pub fn copy_verified<F>(from: &Path, to: &Path, mut progress: F) -> Result<PathBuf>
where
    F: FnMut(u64),
{
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let target = super::process::unique_target(to);
    // Write beside the final name, then rename into place only after the copy
    // is complete and checked.  A crash mid-copy leaves a temporary file that
    // the next attempt replaces, never a half-written file under the real name.
    let partial = PathBuf::from(format!("{}.nhpart", target.display()));
    let _ = std::fs::remove_file(&partial);
    let mut source = File::open(from).with_context(|| format!("opening {}", from.display()))?;
    let total = source.metadata().map(|meta| meta.len()).unwrap_or(0);
    let mut destination =
        File::create(&partial).with_context(|| format!("creating {}", partial.display()))?;
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut copied = 0u64;
    loop {
        let read = source
            .read(&mut buffer)
            .with_context(|| format!("reading {}", from.display()))?;
        if read == 0 {
            break;
        }
        destination
            .write_all(&buffer[..read])
            .with_context(|| format!("writing {}", partial.display()))?;
        copied += read as u64;
        progress(copied);
    }
    destination.sync_all().context("saving the copied file")?;
    drop(destination);
    drop(source);

    let copied_size = std::fs::metadata(&partial)
        .with_context(|| format!("checking {}", partial.display()))?
        .len();
    if copied_size != total {
        let _ = std::fs::remove_file(&partial);
        bail!("the copied file did not keep its size");
    }
    // Compare the ends as a cheap integrity check.  The full length was
    // already checked, and every byte was just written by the copy above.
    if total > 0 {
        if let Err(error) = verify_ends(from, &partial, total) {
            let _ = std::fs::remove_file(&partial);
            return Err(error);
        }
    }
    // Another copy may have taken the name while this one ran.
    let target = if target.exists() {
        super::process::unique_target(to)
    } else {
        target
    };
    if let Err(error) = std::fs::rename(&partial, &target) {
        let _ = std::fs::remove_file(&partial);
        return Err(error).with_context(|| format!("naming {}", target.display()));
    }
    std::fs::remove_file(from).with_context(|| format!("removing {}", from.display()))?;
    Ok(target)
}

fn verify_ends(from: &Path, to: &Path, total: u64) -> Result<()> {
    use std::io::{Seek, SeekFrom};
    const SAMPLE: u64 = 64 * 1024;
    let mut source = File::open(from)?;
    let mut destination = File::open(to)?;
    let mut left_source = vec![0u8; SAMPLE as usize];
    let mut left_destination = vec![0u8; SAMPLE as usize];
    let first = source.read(&mut left_source)?;
    let first_copy = destination.read(&mut left_destination)?;
    if first != first_copy || left_source[..first] != left_destination[..first_copy] {
        bail!("the copied file does not match its source");
    }
    if total > SAMPLE {
        let start = total - SAMPLE;
        source.seek(SeekFrom::Start(start))?;
        destination.seek(SeekFrom::Start(start))?;
        let last = source.read(&mut left_source)?;
        let last_copy = destination.read(&mut left_destination)?;
        if last != last_copy || left_source[..last] != left_destination[..last_copy] {
            bail!("the copied file does not match its source");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_reports_progress_and_removes_the_source() {
        let dir = std::env::temp_dir()
            .join("night-downloader-tests")
            .join(format!("copy-verified-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        let source = dir.join("source.bin");
        let target = dir.join("target.bin");
        let data = vec![7u8; 3 * 1024 * 1024 + 11];
        std::fs::write(&source, &data).expect("source");
        let mut last = 0;
        let moved = copy_verified(&source, &target, |copied| last = copied).expect("copy");
        assert_eq!(moved, target);
        assert_eq!(std::fs::read(&target).expect("target"), data);
        assert_eq!(last, data.len() as u64);
        assert!(!source.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copy_never_overwrites_an_existing_file() {
        let dir = std::env::temp_dir()
            .join("night-downloader-tests")
            .join(format!("copy-unique-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        let source = dir.join("source.bin");
        let target = dir.join("target.bin");
        std::fs::write(&source, b"new").expect("source");
        std::fs::write(&target, b"old").expect("target");
        let moved = copy_verified(&source, &target, |_| {}).expect("copy");
        assert_eq!(moved, dir.join("target (1).bin"));
        assert_eq!(std::fs::read(&target).expect("old"), b"old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_partial_copy_is_replaced_by_the_finished_file() {
        let dir = std::env::temp_dir()
            .join("night-downloader-tests")
            .join(format!("copy-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        let source = dir.join("source.bin");
        let target = dir.join("target.bin");
        std::fs::write(&source, b"new contents").expect("source");
        std::fs::write(dir.join("target.bin.nhpart"), b"half").expect("stale copy");
        let moved = copy_verified(&source, &target, |_| {}).expect("copy");
        assert_eq!(moved, target);
        assert_eq!(std::fs::read(&target).expect("target"), b"new contents");
        assert!(!dir.join("target.bin.nhpart").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn marking_a_staging_file_sparse_creates_it_and_sets_the_flag() {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_SPARSE_FILE;

        let dir = std::env::temp_dir()
            .join("night-downloader-tests")
            .join(format!("sparse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        if !is_ntfs(&dir) {
            return;
        }
        let path = dir.join("download.bin");
        mark_sparse(&path).expect("mark sparse");
        assert!(path.is_file());
        let attributes = std::fs::metadata(&path)
            .expect("metadata")
            .file_attributes();
        assert_ne!(attributes & FILE_ATTRIBUTE_SPARSE_FILE, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
