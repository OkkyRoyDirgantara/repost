//! Windows and Linux: no native menu, no title bar tricks.

use super::PlatformError;
use crate::commands::CommandId;
use raw_window_handle::HasWindowHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeWindow;

impl NativeWindow {
    pub fn from_handle(_: &(impl HasWindowHandle + ?Sized)) -> Option<Self> {
        Some(Self)
    }
}

pub fn on_main(work: impl FnOnce() + Send + 'static) {
    work();
}
pub fn install_quit_hook(_: impl Fn() + Send + Sync + 'static) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}
pub fn answer_quit(_: bool) {}
pub fn install_menu(_: impl Fn(CommandId) + Send + Sync + 'static) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}
pub fn set_command_enabled(_: CommandId, _: bool) {}
pub fn let_header_own_the_mouse() -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}
pub fn title_bar_double_click(_: NativeWindow) {}
pub fn drag_window(_: NativeWindow) {}
pub fn double_click_interval() -> std::time::Duration {
    std::time::Duration::from_millis(500)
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
