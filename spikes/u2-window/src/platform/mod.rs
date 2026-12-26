//! Everything the UI needs from the operating system, behind safe functions.
//!
//! All `unsafe` of the main program lives in `macos.rs`. On other systems the functions do
//! nothing or report that the feature is missing, so callers need no `cfg`.

use std::fmt;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

#[cfg(not(target_os = "macos"))]
mod other;
#[cfg(not(target_os = "macos"))]
use other as imp;

pub use imp::{
    NativeWindow, answer_quit, bring_to_front, double_click_interval, drag_window, install_menu,
    install_quit_hook, keep_traffic_lights_centered, let_header_own_the_mouse, on_main,
    set_command_enabled, title_bar_double_click, write_clipboard,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformError {
    /// AppKit only works on the main thread.
    NotMainThread,
    /// A winit class or method is missing. Expected after a winit upgrade that renames things.
    WinitChanged(&'static str),
    Menu,
    Unsupported,
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotMainThread => f.write_str("must run on the main thread"),
            Self::WinitChanged(what) => write!(f, "winit no longer has {what}"),
            Self::Menu => f.write_str("the native menu could not be built"),
            Self::Unsupported => f.write_str("not available on this system"),
        }
    }
}

impl std::error::Error for PlatformError {}

/// Where the standard window buttons are, in points from the top left of the window.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TrafficLights {
    pub left: f64,
    pub right: f64,
    pub center_y: f64,
}

/// Doors for the spike's test kit.
#[cfg(target_os = "macos")]
pub(crate) mod testing {
    pub(crate) use super::imp::{traffic_lights, write_text};
}
