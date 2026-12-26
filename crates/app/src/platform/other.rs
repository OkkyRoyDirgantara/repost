//! Windows and Linux: the system title bar stays, and there is no native menu. Every command is
//! reached through its shortcut and the palette.

use std::time::Duration;

use raw_window_handle::HasWindowHandle;

use super::{DoubleClickAction, PlatformError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NativeWindow;

impl NativeWindow {
    pub fn from_handle(_: &(impl HasWindowHandle + ?Sized)) -> Option<Self> {
        Some(Self)
    }
}

/// Nothing here is bound to one thread.
pub fn is_main_thread() -> bool {
    true
}

pub fn on_main(work: impl FnOnce() + Send + 'static) {
    work();
}

/// These systems end an app by closing its window, which iced reports as a close request.
pub fn install_quit_hook(_: impl Fn() + Send + Sync + 'static) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}

pub fn answer_quit(_: bool) {}

pub fn exit_started() {}

pub fn current_event_is_key_repeat() -> bool {
    false
}

pub fn let_header_own_the_mouse() -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}

pub fn double_click_action() -> DoubleClickAction {
    DoubleClickAction::Nothing
}

pub fn title_bar_double_click(_: NativeWindow) {}

pub fn drag_window(_: NativeWindow) {}

pub fn double_click_interval() -> Duration {
    Duration::from_millis(500)
}

pub fn keep_traffic_lights_centered(
    _: NativeWindow,
    _: f64,
    _: f64,
    _: impl Fn(bool) + 'static,
) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}

pub fn bring_to_front(_: NativeWindow) {}

pub fn write_clipboard(_: &str) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}
