use bigtext_core::json_lex::Kind;
use iced::{Color, Font, color};

/// Colours of the viewer, from the design tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    pub background: Color,
    pub text: Color,
    pub muted: Color,
    pub key: Color,
    pub string: Color,
    pub number: Color,
    pub keyword: Color,
    pub selection: Color,
    pub search_match: Color,
    pub current_match: Color,
    pub scroller: Color,
    pub focus: Color,
}

impl Colors {
    /// UI spec section 12, light theme.
    pub const LIGHT: Self = Self {
        background: color!(0xffffff),
        text: color!(0x17191d),
        muted: color!(0x555b65),
        key: color!(0x1d56b3),
        string: color!(0x1a6b3c),
        number: color!(0x855000),
        keyword: color!(0x6b3fa0),
        selection: color!(0xe3ecfa),
        search_match: color!(0xfaefd9),
        current_match: color!(0x855000),
        scroller: color!(0x7c828c),
        focus: color!(0x1d56b3),
    };

    /// UI spec section 12, dark theme.
    pub const DARK: Self = Self {
        background: color!(0x1a1d22),
        text: color!(0xeceef1),
        muted: color!(0xa9afb9),
        key: color!(0x8ab4f8),
        string: color!(0x74ce95),
        number: color!(0xe3b261),
        keyword: color!(0xc6a2f2),
        selection: color!(0x26354c),
        search_match: color!(0x3a3221),
        current_match: color!(0xe3b261),
        scroller: color!(0x727984),
        focus: color!(0x8ab4f8),
    };

    pub(crate) fn of(&self, kind: Kind) -> Color {
        match kind {
            Kind::Text => self.text,
            Kind::Key => self.key,
            Kind::String => self.string,
            Kind::Number => self.number,
            Kind::Keyword => self.keyword,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub colors: Colors,
    /// Must be monospaced.
    pub font: Font,
    pub size: f32,
    pub line_height: f32,
}

impl Style {
    pub fn new(colors: Colors, font: Font) -> Self {
        Self {
            colors,
            font,
            size: 12.0,
            line_height: 21.0,
        }
    }
}
