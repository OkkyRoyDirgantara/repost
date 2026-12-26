//! The find bar of the viewer and the editor: a field, three options, the
//! count, and buttons for the next and previous match (UI spec section 7).

use std::time::Instant;

use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::{metric, radius, size};
use api_ui_kit::widget::button::icon_button;
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon, theme};
use iced::advanced::widget::{Id, operate, operation};
use iced::keyboard::{Key, key::Named};
use iced::widget::{container, opaque, row};
use iced::{Alignment, Element, Task};

use crate::text::Query;

/// What the user typed and chose. One for each tab that can be searched.
pub struct FindBar {
    field: Field,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
    open: bool,
    id: Id,
}

#[derive(Clone)]
pub enum FindMessage {
    Edit(Action),
    ToggleCase,
    ToggleWord,
    ToggleRegex,
    Next,
    Previous,
    Close,
}

// Without the typed text, like `Query`.
impl std::fmt::Debug for FindMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Edit(_) => "Edit",
            Self::ToggleCase => "ToggleCase",
            Self::ToggleWord => "ToggleWord",
            Self::ToggleRegex => "ToggleRegex",
            Self::Next => "Next",
            Self::Previous => "Previous",
            Self::Close => "Close",
        })
    }
}

/// What the owner of the bar has to do after a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindEvent {
    Nothing,
    /// The text or an option changed: search again with [`FindBar::query`].
    Search,
    /// Go to the next (`true`) or previous match.
    Step(bool),
    /// The bar was closed: drop the results.
    Closed,
}

/// The numbers next to the field.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindStatus {
    pub matches: usize,
    /// Zero-based position of the current match.
    pub current: Option<usize>,
    /// There are more matches than were counted.
    pub capped: bool,
    /// Why there is no result: the regular expression is not valid, or, with
    /// `failed`, the text could not be read.
    pub error: Option<String>,
    pub failed: bool,
    pub searching: bool,
}

impl FindStatus {
    /// "3 of 12", "100,000+", "No results", or nothing while the field is
    /// empty.
    pub fn label(&self, has_query: bool) -> String {
        if !has_query {
            return String::new();
        }
        if self.error.is_some() {
            let reason = if self.failed { "Failed" } else { "Not valid" };
            return reason.to_owned();
        }
        if self.searching {
            return "Searching".to_owned();
        }
        if self.matches == 0 {
            return "No results".to_owned();
        }
        let total = format!(
            "{}{}",
            grouped(self.matches),
            if self.capped { "+" } else { "" }
        );
        match self.current {
            Some(current) => format!("{} of {total}", grouped(current + 1)),
            None => total,
        }
    }
}

/// `1234567` as `1,234,567`.
pub(crate) fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl Default for FindBar {
    fn default() -> Self {
        Self::new()
    }
}

impl FindBar {
    pub fn new() -> Self {
        Self {
            field: Field::new(""),
            case_sensitive: false,
            whole_word: false,
            regex: false,
            open: false,
            id: Id::unique(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The field, for the focus.
    pub fn id(&self) -> Id {
        self.id.clone()
    }

    /// Shows the bar and puts the keyboard focus into its field. With
    /// `selected`, the text selected in the document becomes the query.
    pub fn open<Message: Send + 'static>(&mut self, selected: Option<&str>) -> Task<Message> {
        self.open = true;
        if let Some(text) = selected.filter(|t| !t.is_empty() && !t.contains('\n')) {
            self.field.set_value(text, Instant::now());
        }
        let all = Action::SelectAll;
        self.field.perform(&all, Instant::now());
        operate(operation::focusable::focus(self.id.clone()))
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// What to search for. The text is empty while nothing was typed.
    pub fn query(&self) -> Query {
        Query {
            text: self.field.value().to_owned(),
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.regex,
        }
    }

    pub fn update(&mut self, message: FindMessage) -> FindEvent {
        match message {
            FindMessage::Edit(action) => {
                let before = self.field.value().len();
                let changed = self.field.perform(&action, Instant::now());
                if changed || self.field.value().len() != before {
                    FindEvent::Search
                } else {
                    FindEvent::Nothing
                }
            }
            FindMessage::ToggleCase => {
                self.case_sensitive = !self.case_sensitive;
                FindEvent::Search
            }
            FindMessage::ToggleWord => {
                self.whole_word = !self.whole_word;
                FindEvent::Search
            }
            FindMessage::ToggleRegex => {
                self.regex = !self.regex;
                FindEvent::Search
            }
            FindMessage::Next => FindEvent::Step(true),
            FindMessage::Previous => FindEvent::Step(false),
            FindMessage::Close => {
                self.open = false;
                FindEvent::Closed
            }
        }
    }

    /// The bar. Put it at the top right of the text. `plain_only` hides the
    /// whole word and regex options, which a hex or Base64 dump cannot use.
    pub fn view<'a>(&'a self, status: &FindStatus, plain_only: bool) -> Element<'a, FindMessage> {
        let field = text_field(("find", self.id.clone()), self.field.edit())
            .id(self.id.clone())
            .icon(icon::SEARCH)
            .placeholder("Find")
            .width(200)
            .height(metric::ICON_BUTTON)
            .on_action(FindMessage::Edit)
            .on_submit(FindMessage::Next)
            .on_key(|key, modifiers| match key {
                Key::Named(Named::Enter) if modifiers.shift() => Some(FindMessage::Previous),
                Key::Named(Named::Escape) => Some(FindMessage::Close),
                Key::Named(Named::ArrowDown) => Some(FindMessage::Next),
                Key::Named(Named::ArrowUp) => Some(FindMessage::Previous),
                _ => None,
            });
        let option = |text: &'static str, on: bool, message: FindMessage, tip: &'static str| {
            let button = pressable(label(text).font(font::CODE).size(size::SMALL))
                .on_press(message)
                .width(metric::ICON_BUTTON)
                .height(metric::ICON_BUTTON)
                .radius(radius::CHIP)
                .look(move |t, s| Look {
                    background: if on {
                        Some(t.link_soft)
                    } else {
                        s.hovered.then_some(t.surface)
                    },
                    edge: None,
                    text: Some(if on { t.link } else { t.text_muted }),
                });
            Element::from(tooltip(button, tip))
        };
        let has_query = !self.field.value().is_empty();
        let failed = status.error.is_some();
        let count = label(status.label(has_query)).size(size::SMALL);
        let count = if failed {
            count.color(|t| t.danger)
        } else {
            count.muted()
        };
        let step = |code: char, message: FindMessage, tip: &'static str| {
            let enabled = status.matches > 0;
            let button = icon_button(code, 14.0, false).on_press_maybe(enabled.then_some(message));
            Element::from(tooltip(button, tip))
        };
        let mut bar = row![field].spacing(2).align_y(Alignment::Center);
        bar = bar.push(option(
            "Aa",
            self.case_sensitive,
            FindMessage::ToggleCase,
            "Match case",
        ));
        if !plain_only {
            bar = bar
                .push(option(
                    "ab",
                    self.whole_word,
                    FindMessage::ToggleWord,
                    "Whole word",
                ))
                .push(option(
                    ".*",
                    self.regex,
                    FindMessage::ToggleRegex,
                    "Regular expression",
                ));
        }
        let close = icon_button(icon::X, 14.0, false).on_press(FindMessage::Close);
        bar = bar
            .push(container(count).padding([0, 6]))
            .push(step(
                icon::ARROW_UP,
                FindMessage::Previous,
                "Previous match",
            ))
            .push(step(icon::ARROW_DOWN, FindMessage::Next, "Next match"))
            .push(Element::from(tooltip(close, "Close")));
        let hint = status.error.clone().unwrap_or_default();
        // The bar lies on the text, and a click between two buttons must not
        // reach what is below.
        opaque(tooltip(
            container(bar).padding(4).style(theme::floating),
            hint,
        ))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_count_reads_like_a_sentence() {
        let mut status = FindStatus::default();
        assert_eq!(status.label(false), "");
        assert_eq!(status.label(true), "No results");
        status.matches = 1234;
        assert_eq!(status.label(true), "1,234");
        status.current = Some(2);
        assert_eq!(status.label(true), "3 of 1,234");
        status.matches = 100_000;
        status.capped = true;
        assert_eq!(status.label(true), "3 of 100,000+");
        status.searching = true;
        assert_eq!(status.label(true), "Searching");
        status.error = Some("unclosed group".into());
        assert_eq!(status.label(true), "Not valid");
        status.failed = true;
        assert_eq!(status.label(true), "Failed");
    }

    #[test]
    fn typing_and_options_ask_for_a_new_search() {
        let mut bar = FindBar::new();
        assert!(!bar.is_open());
        let _: Task<()> = bar.open(Some("picked"));
        assert!(bar.is_open());
        assert_eq!(bar.query().text, "picked");
        // The old text is selected, so typing replaces it.
        let event = bar.update(FindMessage::Edit(Action::Insert("id".into())));
        assert_eq!(event, FindEvent::Search);
        assert_eq!(bar.query().text, "id");
        assert_eq!(bar.update(FindMessage::ToggleRegex), FindEvent::Search);
        assert_eq!(bar.update(FindMessage::ToggleCase), FindEvent::Search);
        let query = bar.query();
        assert!(query.regex && query.case_sensitive && !query.whole_word);
        assert_eq!(bar.update(FindMessage::Next), FindEvent::Step(true));
        assert_eq!(bar.update(FindMessage::Previous), FindEvent::Step(false));
        assert_eq!(bar.update(FindMessage::Close), FindEvent::Closed);
        assert!(!bar.is_open());
        // A selection of several lines is not a query.
        let _: Task<()> = bar.open(Some("two\nlines"));
        assert_eq!(bar.query().text, "id");
    }
}
