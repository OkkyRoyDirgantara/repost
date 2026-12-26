use api_ui_kit::tokens::{Tokens, size};
use api_ui_kit::{font, theme};
use iced::{Color, Font, Theme};
use iced_code_editor::{CodeEditor, Style, TokenColors};

/// Colours and font of the editor, from the design tokens (UI spec section 12).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub background: Color,
    pub text: Color,
    pub muted: Color,
    pub key: Color,
    pub string: Color,
    pub number: Color,
    pub keyword: Color,
    pub selection: Color,
    pub current_line: Color,
    pub scroller: Color,
    pub search_match: Color,
    pub current_match: Color,
    /// `{{name}}` before variables are looked up.
    pub variable_text: Color,
    pub variable_background: Color,
    pub font: Font,
    pub size: f32,
    pub line_height: f32,
}

impl Look {
    /// The code font and sizes of the UI kit with the colours of `tokens`.
    pub fn new(tokens: &Tokens) -> Self {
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
            current_line: tokens.surface,
            scroller: tokens.border_control,
            search_match: tokens.warning_soft,
            current_match: tokens.warning,
            variable_text: tokens.text,
            variable_background: tokens.selection,
            font: font::CODE,
            size: size::SMALL,
            line_height: size::CODE_LINE,
        }
    }

    pub fn for_theme(theme: &Theme) -> Self {
        Self::new(theme::tokens(theme))
    }

    pub(crate) fn apply(&self, editor: &mut CodeEditor) {
        editor.set_theme(Style {
            background: self.background,
            text_color: self.text,
            gutter_background: self.background,
            gutter_border: self.background,
            line_number_color: self.muted,
            scrollbar_background: Color::TRANSPARENT,
            scroller_color: self.scroller,
            current_line_highlight: self.current_line,
            whitespace_color: self.muted,
            indent_guide_color: self.current_line,
            search_match_color: self.search_match,
            search_match_current_color: self.current_match.scale_alpha(0.35),
            selection_color: self.selection,
            bracket_match_color: self.selection,
            ime_preedit_background_color: self.current_line,
            syntax_theme_name: None,
            token_colors: TokenColors {
                key: Some(self.key),
                string: Some(self.string),
                number: Some(self.number),
                literal: Some(self.keyword),
                comment: Some(self.muted),
                punctuation: Some(self.text),
                keyword: Some(self.keyword),
                other: Some(self.text),
            },
            diagnostic_error_color: self.number,
            diagnostic_warning_color: self.number,
            diagnostic_information_color: self.key,
            diagnostic_hint_color: self.muted,
        });
        editor.set_font(self.font);
        editor.set_font_size(self.size, false);
        editor.set_line_height(self.line_height);
    }
}
