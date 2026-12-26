//! A small window that uses `api_app::platform`, `menu`, `commands`, `key_gate`, `title_bar` and
//! `grant` the way the application shell should, then tests itself and closes.
//!
//! `tests/window.rs` starts it once per scenario. Made-up keys and clicks are posted to this
//! process's own event queue only, the clipboard is a private one, and the app is never made
//! the active one, so nothing reaches other applications or the person at the computer.
//!
//! Environment:
//! - `PROBE_SCENARIO`: what to check, see `driver.rs`. Without it the window stays open for a
//!   look by hand, until `PROBE_LIMIT` seconds are over.
//! - `PROBE_DIR`: folder for the draft file. Never the real data folder; without it, a new
//!   folder in the temporary folder.
//! - `PROBE_QUIT`: how the `quit` scenario ends the app.
//! - `PROBE_NO_HOOK`, `PROBE_NO_MENU`, `PROBE_NO_HEADER_FIX`: switch one part off, to show
//!   what it is for.
//! - `PROBE_ACTIVE`: let the window become active (takes the keyboard; only by hand).

#[cfg(all(target_os = "macos", feature = "testkit"))]
mod app;
#[cfg(all(target_os = "macos", feature = "testkit"))]
mod draft;
#[cfg(all(target_os = "macos", feature = "testkit"))]
mod driver;

#[cfg(all(target_os = "macos", feature = "testkit"))]
fn main() -> std::process::ExitCode {
    app::run()
}

#[cfg(not(all(target_os = "macos", feature = "testkit")))]
fn main() -> std::process::ExitCode {
    eprintln!("platform_probe needs macOS and the `testkit` feature of api-app");
    std::process::ExitCode::from(2)
}
