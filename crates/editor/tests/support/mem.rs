//! Memory of this process, as Activity Monitor counts it. Only the measuring
//! examples use it.
#![allow(unsafe_code)]

/// `(footprint, resident)` in bytes. Zero when the system does not tell.
#[cfg(target_os = "macos")]
pub fn now() -> (u64, u64) {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `proc_pid_rusage` with RUSAGE_INFO_V4 writes one `rusage_info_v4`
    // to the pointer. The buffer is exactly that type, lives until the call
    // returns, and was zeroed, so every bit pattern in it is a valid value.
    let ok = unsafe {
        libc::proc_pid_rusage(
            std::process::id() as i32,
            libc::RUSAGE_INFO_V4,
            info.as_mut_ptr().cast(),
        )
    };
    if ok != 0 {
        return (0, 0);
    }
    // SAFETY: zeroed above and filled by the call; all fields are integers.
    let info = unsafe { info.assume_init() };
    (info.ri_phys_footprint, info.ri_resident_size)
}

#[cfg(not(target_os = "macos"))]
pub fn now() -> (u64, u64) {
    (0, 0)
}

pub fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1e6
}

pub fn line(label: &str) -> String {
    let (footprint, resident) = now();
    format!(
        "mem {label:<34} footprint {:7.1} MB   resident {:7.1} MB",
        mb(footprint),
        mb(resident)
    )
}
