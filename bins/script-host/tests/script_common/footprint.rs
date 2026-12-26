//! Memory of a process as the Activity Monitor of macOS counts it.
#![allow(unsafe_code)] // The standard library has no function for this.

/// Bytes now, and the most there ever were. 0 for a process that is gone.
pub fn footprint(pid: i32) -> (u64, u64) {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: the system fills a structure of exactly this version, which is valid with zeros too.
    let info = unsafe {
        libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, info.as_mut_ptr().cast());
        info.assume_init()
    };
    (info.ri_phys_footprint, info.ri_lifetime_max_phys_footprint)
}

pub fn mb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1 << 20)
}
