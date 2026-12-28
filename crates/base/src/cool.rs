//! Keeps the computer cooler: agents, checks and everything they start share half of the processor.
use tokio::process::Child;

/// Counts at once, also for programs that already run.
pub fn set(on: bool) {
    #[cfg(windows)]
    shared::set(on);
    #[cfg(not(windows))]
    let _ = on;
}
/// Puts a program just started, and all it will start, under the shared cap. It also runs without it.
pub fn join(child: &Child) {
    #[cfg(windows)]
    if let Some(process) = child.raw_handle() {
        shared::join(process);
    }
    #[cfg(not(windows))]
    let _ = child;
}

#[cfg(windows)]
mod shared {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::sync::LazyLock;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: RawHandle, name: *const u16) -> RawHandle;
        fn AssignProcessToJobObject(job: RawHandle, process: RawHandle) -> i32;
        fn SetInformationJobObject(job: RawHandle, class: i32, value: *const Rate, size: u32) -> i32;
    }
    /// JOBOBJECT_CPU_RATE_CONTROL_INFORMATION
    #[repr(C)]
    struct Rate {
        flags: u32,
        rate: u32,
    }
    const RATE_CONTROL: i32 = 15;
    const ENABLED_AND_HARD_CAP: u32 = 1 | 4;
    /// Hundredths of a percent of the whole processor.
    const HALF: u32 = 5000;
    // SAFETY: a new handle that nothing else owns. Closing it ends no program.
    static JOB: LazyLock<Option<OwnedHandle>> = LazyLock::new(|| unsafe {
        let handle = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
        (!handle.is_null()).then(|| OwnedHandle::from_raw_handle(handle))
    });
    pub fn set(on: bool) {
        let value = if on { Rate { flags: ENABLED_AND_HARD_CAP, rate: HALF } } else { Rate { flags: 0, rate: 0 } };
        if let Some(job) = &*JOB {
            // SAFETY: the handle is open and `value` has the documented layout and size.
            unsafe { SetInformationJobObject(job.as_raw_handle(), RATE_CONTROL, &value, size_of::<Rate>() as u32); }
        }
    }
    pub fn join(process: RawHandle) {
        if let Some(job) = &*JOB {
            // SAFETY: both handles are open during the call.
            unsafe { AssignProcessToJobObject(job.as_raw_handle(), process); }
        }
    }
}
