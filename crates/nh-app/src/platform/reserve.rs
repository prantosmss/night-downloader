//! Fast disk-space reservation without administrator rights.
//!
//! The stock download component's fast mode relies on a Windows privilege that
//! normal users do not hold. We use `FileAllocationInfo` instead: it reserves
//! clusters and sets the final length in one quick metadata operation, with no
//! zero-filling. The component runs with allocation disabled and writes into
//! the reserved file.

use std::io;

/// Reserve `size` bytes for `path`. The file must already exist.
///
/// On Windows this is a metadata-only call. On other platforms it reports
/// "unsupported" until a native path is added.
#[cfg(windows)]
pub fn reserve_file(path: &std::path::Path, size: u64) -> io::Result<()> {
    use std::ffi::c_void;
    use std::fs::OpenOptions;
    use std::mem::size_of;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct FileAllocationInfo {
        allocation_size: i64,
    }

    #[repr(C)]
    struct FileEndOfFileInfo {
        end_of_file: i64,
    }

    // Values from FILE_INFO_BY_HANDLE_CLASS in winbase.h.
    const FILE_ALLOCATION_INFO_CLASS: i32 = 5;
    const FILE_END_OF_FILE_INFO_CLASS: i32 = 6;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileInformationByHandle(
            file: *mut c_void,
            class: i32,
            info: *mut c_void,
            size: u32,
        ) -> i32;
    }

    let target = i64::try_from(size).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the file is too large to reserve",
        )
    })?;
    let file = OpenOptions::new().write(true).open(path)?;
    let current = file.metadata()?.len();
    let target = target.max(current as i64);

    let mut allocation = FileAllocationInfo {
        allocation_size: target,
    };
    // SAFETY: the handle comes from a live `File`; the struct is `repr(C)` and
    // matches FILE_ALLOCATION_INFO; the size is the struct's real size.
    let allocated = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FILE_ALLOCATION_INFO_CLASS,
            (&mut allocation as *mut FileAllocationInfo).cast::<c_void>(),
            size_of::<FileAllocationInfo>() as u32,
        )
    };
    if allocated == 0 {
        return Err(io::Error::last_os_error());
    }

    if current < target as u64 {
        let mut end = FileEndOfFileInfo {
            end_of_file: target,
        };
        // SAFETY: same live handle and a `repr(C)` struct matching
        // FILE_END_OF_FILE_INFO.
        let resized = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FILE_END_OF_FILE_INFO_CLASS,
                (&mut end as *mut FileEndOfFileInfo).cast::<c_void>(),
                size_of::<FileEndOfFileInfo>() as u32,
            )
        };
        if resized == 0 {
            return Err(io::Error::last_os_error());
        }
    }

    Ok(())
}

/// Not implemented outside Windows yet.
#[cfg(not(windows))]
pub fn reserve_file(_path: &std::path::Path, _size: u64) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "fast reservation is not available on this platform",
    ))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn reservation_sets_the_file_length_without_writing_data() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock is after 1970")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("nh-reserve-{}-{stamp}.bin", std::process::id()));
        std::fs::File::create(&path).expect("create the test file");

        let result = reserve_file(&path, 16 * 1024 * 1024);
        let length = std::fs::metadata(&path).map(|meta| meta.len());
        let _ = std::fs::remove_file(&path);

        result.expect("reserve 16 MiB");
        assert_eq!(length.expect("file metadata"), 16 * 1024 * 1024);
    }
}
