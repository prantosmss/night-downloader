//! Keeps the download process inside a Windows job object.
//!
//! The job is created with "kill on close", so the child dies with the app even
//! after a crash or a forced close from Task Manager. On other platforms this
//! is a harmless placeholder.

use anyhow::{bail, Result};

#[cfg(windows)]
pub struct JobObject {
    /// Stored as an integer because a raw handle is not `Send`.
    handle: isize,
}

#[cfg(windows)]
impl JobObject {
    pub fn create() -> Result<Self> {
        use std::mem::size_of;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        // SAFETY: both arguments may be null; the call only creates a handle.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            bail!("the download process group could not be created");
        }
        // SAFETY: the structure is plain data and fully zeroed before use.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is a valid structure of the stated size.
        let ok = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            // SAFETY: the handle was created above and is not used again.
            unsafe { CloseHandle(handle) };
            bail!("the download process group could not be configured");
        }
        Ok(Self {
            handle: handle as isize,
        })
    }

    /// Put a freshly started child in the group. A failure is not fatal: the
    /// app also passes its own process id to the child as a second guard.
    pub fn assign(&self, process: std::os::windows::io::RawHandle) -> bool {
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

        // SAFETY: both handles are valid for the duration of the call.
        unsafe { AssignProcessToJobObject(self.handle as *mut core::ffi::c_void, process) != 0 }
    }
}

#[cfg(windows)]
impl Drop for JobObject {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;

        // SAFETY: the handle is owned by this value and closed exactly once.
        unsafe { CloseHandle(self.handle as *mut core::ffi::c_void) };
    }
}

#[cfg(not(windows))]
pub struct JobObject;

#[cfg(not(windows))]
impl JobObject {
    pub fn create() -> Result<Self> {
        Ok(Self)
    }

    pub fn assign(&self, _process: ()) -> bool {
        true
    }
}
