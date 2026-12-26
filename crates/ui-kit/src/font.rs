//! Bundled fonts: Inter 4.1, JetBrains Mono NL 2.304 (both OFL) and icons.

use std::borrow::Cow;

use iced::font::{Family, Style, Weight};
use iced::{Font, Settings};

use crate::tokens::size;

pub const UI: Font = Font::with_name("Inter");
pub const UI_MEDIUM: Font = Font {
    weight: Weight::Medium,
    ..UI
};
pub const UI_SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..UI
};
/// Titles of preview tabs.
pub const UI_ITALIC: Font = Font {
    style: Style::Italic,
    ..UI
};
/// The build without ligatures. iced cannot turn ligatures off.
pub const CODE: Font = Font::with_name("JetBrains Mono NL");
pub const ICONS: Font = Font {
    family: Family::Name("lucide"),
    ..Font::DEFAULT
};

/// Font files for `Settings::fonts`.
pub fn files() -> Vec<Cow<'static, [u8]>> {
    [
        include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice(),
        include_bytes!("../assets/fonts/Inter-Medium.ttf"),
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
        include_bytes!("../assets/fonts/Inter-Italic.ttf"),
        include_bytes!("../assets/fonts/JetBrainsMonoNL-Regular.ttf"),
        include_bytes!("../assets/fonts/lucide-subset.ttf"),
    ]
    .into_iter()
    .map(Cow::Borrowed)
    .collect()
}

/// iced settings with our fonts and text size.
pub fn settings() -> Settings {
    Settings {
        default_font: UI,
        default_text_size: size::BODY.into(),
        fonts: files(),
        antialiasing: false,
        ..Settings::default()
    }
}
