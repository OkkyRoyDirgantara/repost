//! Memory of this process, as Activity Monitor counts it.

/// `(footprint, resident)` in bytes.
pub fn now() -> (u64, u64) {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: the buffer has the layout that RUSAGE_INFO_V4 asks for.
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
    // SAFETY: filled by the call above.
    let info = unsafe { info.assume_init() };
    (info.ri_phys_footprint, info.ri_resident_size)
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

/// Asks the macOS allocator to return freed memory to the system.
#[cfg(target_os = "macos")]
pub fn give_back() -> u64 {
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut libc::c_void, goal: usize) -> usize;
    }
    // SAFETY: a null zone means all zones, and a goal of 0 as much as possible.
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) as u64 }
}

#[cfg(not(target_os = "macos"))]
pub fn give_back() -> u64 {
    0
}
