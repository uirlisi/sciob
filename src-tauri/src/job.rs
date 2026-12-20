//! A Windows job object: a group of processes that can be stopped together.
//!
//! yt-dlp.exe unpacks itself and starts a second process that does the work,
//! which in turn starts FFmpeg and Deno. Killing only the first would leave
//! the rest running. Everything started by a process in a job joins the job.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::process::Child;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

pub struct JobObject(HANDLE);

// A HANDLE is a raw pointer, which Rust won't share between threads by
// default. This one is only a number that Windows looks up, and Windows
// allows using it from any thread.
unsafe impl Send for JobObject {}

impl JobObject {
    /// Put a just-started process in a new job. Windows ends everything in
    /// the job when its handle closes, so nothing outlives Sciob even if
    /// Sciob itself crashes.
    ///
    /// The process runs for a moment before it's in the job; yt-dlp.exe needs
    /// far longer than that to unpack itself and start the second process.
    pub fn containing(child: &Child) -> io::Result<JobObject> {
        // `unsafe`: these are plain Windows calls, and the compiler can't
        // check that their arguments are right.
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = JobObject(handle); // from here on, `drop` closes it
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size_of_val(&limits) as u32,
            );
            if set == 0 || AssignProcessToJobObject(handle, child.as_raw_handle()) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(job)
        }
    }

    /// Stop every process in the job now.
    pub fn terminate(&self) {
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for JobObject {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}
