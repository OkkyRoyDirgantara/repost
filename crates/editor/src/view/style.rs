use api_formats::pretty::TokenKind;
use api_ui_kit::tokens::{Tokens, size};
use api_ui_kit::{font, theme};
use iced::{Color, Font, Theme};

/// Colours of the viewer, from the design tokens (UI spec section 12).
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
    pub fn from_tokens(tokens: &Tokens) -> Self {
        Self {
            background: tokens.panel,
            text: tokens.text,
            muted: tokens.text_muted,
            key: tokens.link,
            string: tokens.success,
            number: tokens.warning,
            keyword: tokens.keyword,
            // The same as selected text in the fields of the UI kit.
            selection: tokens.link_soft,
            search_match: tokens.warning_soft,
            current_match: tokens.warning,
            scroller: tokens.border_control,
            focus: tokens.link,
        }
    }

    pub(crate) fn of(&self, kind: TokenKind) -> Color {
        match kind {
            TokenKind::Key => self.key,
            TokenKind::String => self.string,
            TokenKind::Number => self.number,
            TokenKind::Keyword => self.keyword,
            TokenKind::Comment => self.muted,
            // A body that was received has no variables to point out.
            TokenKind::Punctuation | TokenKind::Variable | TokenKind::Text => self.text,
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
    /// The code font and sizes of the UI kit with the colours of `tokens`.
    pub fn new(tokens: &Tokens) -> Self {
        Self {
            colors: Colors::from_tokens(tokens),
            font: font::CODE,
            size: size::SMALL,
            line_height: size::CODE_LINE,
        }
    }

    pub fn for_theme(theme: &Theme) -> Self {
        Self::new(theme::tokens(theme))
    }
}
