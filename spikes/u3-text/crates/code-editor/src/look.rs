use iced::{Color, Font, color};
use iced_code_editor::{CodeEditor, Style, TokenColors};

/// Colours and font, from the design tokens (UI spec section 12).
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
    pub font: Font,
    pub size: f32,
    pub line_height: f32,
}

impl Look {
    pub fn light(font: Font) -> Self {
        Self {
            background: color!(0xffffff),
            text: color!(0x17191d),
            muted: color!(0x555b65),
            key: color!(0x1d56b3),
            string: color!(0x1a6b3c),
            number: color!(0x855000),
            keyword: color!(0x6b3fa0),
            selection: color!(0xe3ecfa),
            current_line: color!(0xf3f4f6),
            scroller: color!(0x7c828c),
            font,
            size: 12.0,
            line_height: 21.0,
        }
    }

    pub fn dark(font: Font) -> Self {
        Self {
            background: color!(0x1a1d22),
            text: color!(0xeceef1),
            muted: color!(0xa9afb9),
            key: color!(0x8ab4f8),
            string: color!(0x74ce95),
            number: color!(0xe3b261),
            keyword: color!(0xc6a2f2),
            selection: color!(0x26354c),
            current_line: color!(0x23272d),
            scroller: color!(0x727984),
            font,
            size: 12.0,
            line_height: 21.0,
        }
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
            search_match_color: self.selection,
            search_match_current_color: self.selection,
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
