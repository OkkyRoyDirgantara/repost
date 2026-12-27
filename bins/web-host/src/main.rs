//! `web-host`: one window that shows HTML of a stranger, a preview of a response or what a
//! script made with `pm.visualizer`. It has no code for files or the network, and it locks
//! itself before it reads anything (architecture section 12).

#[cfg(target_os = "macos")]
mod lock;
#[cfg(target_os = "macos")]
mod menu;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // Its tests run on every system.
mod page;
#[cfg(all(target_os = "macos", feature = "probes"))]
#[allow(unsafe_code)] // Calls of WebKit.
mod probe;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)] // Calls of AppKit and WebKit.
mod window;

#[cfg(all(feature = "probes", not(debug_assertions)))]
compile_error!("the feature `probes` tells what is in the window and must never be in a release");

#[cfg(target_os = "macos")]
fn main() {
    use std::io::Write;
    // The message of a panic can hold a part of the page, so only the place is written.
    std::panic::set_hook(Box::new(|panic| {
        if let Some(place) = panic.location() {
            let _ = writeln!(std::io::stderr(), "web-host: stopped at {place}");
        }
        // A panic must not go through the code of AppKit.
        std::process::exit(70);
    }));
    window::run();
}

/// Foreign HTML is not shown on a system before its lock is proven.
#[cfg(not(target_os = "macos"))]
fn main() {
    std::process::exit(api_script_proto::handshake::EXIT_REFUSED);
}
