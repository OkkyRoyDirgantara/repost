//! Everything the UI needs from the operating system, behind safe functions.
//!
//! All `unsafe` of the main program lives in `macos.rs` and `windows.rs`. On other systems the
//! functions do nothing or report that the feature is missing, so callers need no `cfg`.
//!
//! # What the shell calls, and when
//!
//! 1. Pass [`window_settings`] to `.window()` of `iced::application`.
//! 2. In `boot` (the event loop exists now): make an [`Inbox`], call [`install_quit_hook`] with
//!    a closure that sends a message through it, and return
//!    `iced::window::allow_automatic_tabbing(false)`. Return the inbox's subscription from
//!    `subscription`, next to `iced::window::events()`.
//! 3. On `window::Event::Opened` of the main window: [`crate::menu::install`], then run
//!    [`native_window`].
//! 4. When the [`NativeWindow`] arrives: [`claim_title_bar`].
//! 5. Quit: every request goes to [`QuitFlow::ask`], which asks for a flush of the drafts one
//!    step later. The result of the flush goes to [`QuitFlow::flushed`].
//! 6. Theme: return `None` from `.theme()` while the user's choice is "System" and a theme only
//!    for a fixed light or dark choice. With a theme always set, iced stops hearing about
//!    changes of the system. `iced::system::theme_changes()` tells what the system shows.
//! 7. When the store reports that a second copy was started: [`bring_window_to_front`].
//!
//! Calls from outside iced (the quit hook, the menu, a full screen change) arrive inside
//! AppKit's own event handling. They only send a message through the [`Inbox`]; the work is
//! done in `update`.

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

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

mod inbox;
mod quit;
mod window;

pub use imp::{
    NativeWindow, answer_quit, bring_to_front, current_event_is_key_repeat, double_click_action,
    double_click_interval, drag_window, exit_started, install_quit_hook, is_main_thread,
    keep_traffic_lights_centered, let_header_own_the_mouse, on_main, title_bar_double_click,
    write_clipboard,
};
pub use inbox::{Inbox, Sender};
#[cfg(target_os = "macos")]
pub(crate) use macos::clear_menu_shortcut;
pub use quit::{QuitAction, QuitBy, QuitFlow};
pub use window::{
    HEADER_INSET, HEADER_INSET_FULL_SCREEN, TRAFFIC_LIGHTS_LEFT, WINDOW_MIN_SIZE, WINDOW_SIZE,
    bring_window_to_front, claim_title_bar, header_inset, native_window, window_settings,
};

/// Drives a real window from inside its own process. For the tests and the example only.
#[cfg(all(target_os = "macos", feature = "testkit"))]
pub use macos::testkit;

/// On Windows, the installer and the uninstaller see from now on that the application is open and
/// ask the user to close it first, so nothing that was typed is lost.
pub fn tell_installer() {
    #[cfg(windows)]
    windows::tell_installer();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformError {
    /// AppKit only works on the main thread.
    NotMainThread,
    /// A winit class or method is missing. Expected after a winit upgrade that renames things.
    WinitChanged(&'static str),
    /// The hook is there already, with another handler.
    AlreadyInstalled,
    /// The window was closed in the meantime.
    WindowGone,
    /// The native menu could not be built.
    Menu,
    /// This system has no such feature. Callers can ignore it.
    Unsupported,
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotMainThread => f.write_str("must run on the main thread"),
            Self::WinitChanged(what) => write!(f, "winit no longer has {what}"),
            Self::AlreadyInstalled => f.write_str("installed already"),
            Self::WindowGone => f.write_str("the window is gone"),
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

/// What a double click on a title bar does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoubleClickAction {
    Zoom,
    Minimize,
    Nothing,
}

impl DoubleClickAction {
    /// Reads the value of the macOS setting `AppleActionOnDoubleClick`.
    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("None") => Self::Nothing,
            Some("Minimize") => Self::Minimize,
            // "Maximize" is "Zoom" in System Settings, and the default. "Fill" has no public
            // call; zoom is the closest.
            _ => Self::Zoom,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn double_click_follows_the_system_setting() {
        use DoubleClickAction::{Minimize, Nothing, Zoom};
        assert_eq!(DoubleClickAction::from_setting(None), Zoom);
        assert_eq!(DoubleClickAction::from_setting(Some("Maximize")), Zoom);
        assert_eq!(DoubleClickAction::from_setting(Some("Fill")), Zoom);
        assert_eq!(DoubleClickAction::from_setting(Some("Minimize")), Minimize);
        assert_eq!(DoubleClickAction::from_setting(Some("None")), Nothing);
    }

    #[test]
    fn errors_read_as_sentences_without_the_name_of_a_type() {
        for error in [
            PlatformError::NotMainThread,
            PlatformError::WinitChanged("WinitView"),
            PlatformError::AlreadyInstalled,
            PlatformError::WindowGone,
            PlatformError::Menu,
            PlatformError::Unsupported,
        ] {
            let text = error.to_string();
            assert!(
                !text.is_empty() && !text.contains("PlatformError"),
                "{text}"
            );
        }
        assert_eq!(
            PlatformError::WinitChanged("WinitView").to_string(),
            "winit no longer has WinitView"
        );
    }

    /// AppKit refuses to work off the main thread, and test threads are never the main thread.
    /// Nothing may panic or touch a window from here.
    #[test]
    fn off_the_main_thread_nothing_happens() {
        let on_another_thread = std::thread::spawn(|| {
            let hook = install_quit_hook(|| {});
            let header = let_header_own_the_mouse();
            let repeat = current_event_is_key_repeat();
            (is_main_thread(), hook, header, repeat)
        })
        .join();
        let Ok((main, hook, header, repeat)) = on_another_thread else {
            panic!("a platform call panicked off the main thread");
        };
        assert_eq!(main, !cfg!(target_os = "macos"));
        assert!(!repeat);
        let expected = if cfg!(target_os = "macos") {
            PlatformError::NotMainThread
        } else {
            PlatformError::Unsupported
        };
        assert_eq!(hook, Err(expected));
        assert_eq!(header, Err(expected));
        assert!(double_click_interval() >= std::time::Duration::from_millis(100));
    }
}
