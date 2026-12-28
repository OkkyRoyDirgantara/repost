//! The main window: its settings, and the header as title bar on macOS (ui-spec section 2).

use iced::window::{self, Settings};
use iced::{Size, Task};

use super::{NativeWindow, PlatformError};

/// Where the header content starts on macOS, right of the window buttons.
pub const HEADER_INSET: f32 = 80.0;
/// The same in full screen, and on systems that keep their own title bar.
pub const HEADER_INSET_FULL_SCREEN: f32 = 12.0;
/// Left edge of the close button. The zoom button then ends at 72.
pub const TRAFFIC_LIGHTS_LEFT: f64 = 12.0;

pub const WINDOW_SIZE: Size = Size::new(1280.0, 800.0);
pub const WINDOW_MIN_SIZE: Size = Size::new(960.0, 600.0);

/// Empty space to leave at the left of the header.
pub fn header_inset(full_screen: bool) -> f32 {
    if cfg!(target_os = "macos") && !full_screen {
        HEADER_INSET
    } else {
        HEADER_INSET_FULL_SCREEN
    }
}

/// Settings of the main window.
pub fn window_settings() -> Settings {
    Settings {
        size: WINDOW_SIZE,
        min_size: Some(WINDOW_MIN_SIZE),
        // The red button is a quit request (`QuitBy::CloseButton`). Left on, iced would end the
        // app at once and drop the last key presses.
        exit_on_close_request: false,
        platform_specific: platform_specific(),
        ..Settings::default()
    }
}

/// The header takes the place of the title bar.
#[cfg(target_os = "macos")]
fn platform_specific() -> window::settings::PlatformSpecific {
    window::settings::PlatformSpecific {
        title_hidden: true,
        titlebar_transparent: true,
        fullsize_content_view: true,
    }
}

#[cfg(target_os = "linux")]
fn platform_specific() -> window::settings::PlatformSpecific {
    window::settings::PlatformSpecific {
        application_id: api_core::app::APP_ID.to_owned(),
        ..window::settings::PlatformSpecific::default()
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform_specific() -> window::settings::PlatformSpecific {
    window::settings::PlatformSpecific::default()
}

/// Looks up the native window behind an iced window. Run it once the window has opened. On
/// Windows the window gets its icon here.
pub fn native_window(id: window::Id) -> Task<Option<NativeWindow>> {
    window::run(id, |handle| {
        #[cfg(windows)]
        super::windows::show_icon(handle);
        NativeWindow::from_handle(handle)
    })
}

/// Makes a header of `header_height` the title bar of the window: mouse events in the top strip
/// go to iced, and the window buttons sit centred in the header and stay there.
///
/// `on_full_screen` runs on the main thread when full screen starts (`true`) or ends (`false`);
/// pass the value on to [`header_inset`]. Call once per window. On other systems this reports
/// `Unsupported`, and the system title bar stays above the header.
pub fn claim_title_bar(
    window: NativeWindow,
    header_height: f32,
    on_full_screen: impl Fn(bool) + 'static,
) -> Result<(), PlatformError> {
    let mouse = super::let_header_own_the_mouse();
    let buttons = super::keep_traffic_lights_centered(
        window,
        f64::from(header_height),
        TRAFFIC_LIGHTS_LEFT,
        on_full_screen,
    );
    mouse.and(buttons)
}

/// Brings the main window to the front, for the first copy when a second one was started.
/// macOS needs its own way to come back from the Dock or from being hidden; `native` is the
/// answer of [`native_window`]. Without it, and on other systems, iced's own calls are used.
pub fn bring_window_to_front<Message>(id: window::Id, native: Option<NativeWindow>) -> Task<Message>
where
    Message: Send + 'static,
{
    match native {
        Some(native) if cfg!(target_os = "macos") => {
            super::bring_to_front(native);
            Task::none()
        }
        _ => Task::batch([window::minimize(id, false), window::gain_focus(id)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_follows_the_ui_spec() {
        let settings = window_settings();
        assert_eq!(settings.size, Size::new(1280.0, 800.0));
        assert_eq!(settings.min_size, Some(Size::new(960.0, 600.0)));
        assert!(
            !settings.exit_on_close_request,
            "the red button must pass through the quit flow"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn on_macos_the_header_replaces_the_title_bar() {
        let specific = window_settings().platform_specific;
        assert!(specific.title_hidden);
        assert!(specific.titlebar_transparent);
        assert!(specific.fullsize_content_view);
        assert_eq!(header_inset(false), 80.0);
        assert_eq!(header_inset(true), 12.0);
        // The buttons end at 72, eight points before the content.
        assert!(TRAFFIC_LIGHTS_LEFT + 60.0 + 8.0 <= f64::from(HEADER_INSET));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn elsewhere_the_system_title_bar_stays() {
        assert_eq!(header_inset(false), 12.0);
        assert_eq!(header_inset(true), 12.0);
        assert_eq!(
            claim_title_bar(NativeWindow, 48.0, |_| {}),
            Err(PlatformError::Unsupported)
        );
    }
}
