//! The filter bar of the viewer: a field for a JSONPath, and what it found (UI spec section 7).

use std::sync::Arc;
use std::time::Instant;

use api_formats::jsonpath::{JsonPath, PathError};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::{metric, size};
use api_ui_kit::widget::button::icon_button;
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon};
use iced::advanced::widget::{Id, operate, operation};
use iced::keyboard::{Key, key::Named};
use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill, Task};

use crate::find::grouped;

/// What the user typed, and what became of it. One for each viewer.
pub struct FilterBar {
    field: Field,
    open: bool,
    id: Id,
    /// `None` while the field is empty or has a mistake.
    path: Option<Arc<JsonPath>>,
    mistake: Option<PathError>,
    /// How many values were found, or why that is not known. `None` while it is looked up.
    answer: Option<Result<usize, String>>,
}

#[derive(Clone)]
pub enum FilterMessage {
    Edit(Action),
    Submit,
    Close,
}

// Without the typed text, like `Query`.
impl std::fmt::Debug for FilterMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Edit(_) => "Edit",
            Self::Submit => "Submit",
            Self::Close => "Close",
        })
    }
}

/// What the owner of the bar has to do after a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterEvent {
    Nothing,
    /// Show the text for [`FilterBar::path`]. While the person types (`true`), a moment later.
    Changed(bool),
    Closed,
}

impl Default for FilterBar {
    fn default() -> Self {
        Self {
            field: Field::new(""),
            open: false,
            id: Id::unique(),
            path: None,
            mistake: None,
            answer: None,
        }
    }
}

impl FilterBar {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The field, for the focus.
    pub fn id(&self) -> Id {
        self.id.clone()
    }

    pub fn text(&self) -> &str {
        self.field.value()
    }

    /// The path to show, if the bar is open and holds one without a mistake.
    pub fn path(&self) -> Option<Arc<JsonPath>> {
        self.path.clone().filter(|_| self.open)
    }

    /// Opens the bar with this text in its field.
    pub fn open(&mut self, text: Option<&str>) {
        self.open = true;
        if let Some(text) = text {
            self.field.set_value(text, Instant::now());
        }
        self.read();
    }

    pub fn focus<Message: Send + 'static>(&mut self) -> Task<Message> {
        self.field.perform(&Action::SelectAll, Instant::now());
        operate(operation::focusable::focus(self.id.clone()))
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// The result of the path that is in the field.
    pub fn answer(&mut self, answer: Option<Result<usize, String>>) {
        self.answer = answer;
    }

    /// Reads the text of the field. Spaces around a path mean nothing.
    fn read(&mut self) {
        let text = self.field.value();
        let trimmed = text.trim();
        self.answer = None;
        (self.path, self.mistake) = match JsonPath::parse(trimmed) {
            _ if trimmed.is_empty() => (None, None),
            Ok(path) => (Some(Arc::new(path)), None),
            Err(mut error) => {
                let before = text.len() - text.trim_start().len();
                if error.at.is_empty() {
                    // Something is missing at the end: point at the last character.
                    let last = trimmed.chars().next_back().map_or(0, char::len_utf8);
                    error.at.start -= last.min(error.at.start);
                }
                error.at = error.at.start + before..error.at.end + before;
                (None, Some(error))
            }
        };
    }

    pub fn update(&mut self, message: FilterMessage) -> FilterEvent {
        match message {
            FilterMessage::Edit(action) => {
                let before = self.field.value().to_owned();
                self.field.perform(&action, Instant::now());
                if self.field.value() == before {
                    return FilterEvent::Nothing;
                }
                self.read();
                // With a mistake, the text of the last good path stays on the screen.
                match self.mistake {
                    Some(_) => FilterEvent::Nothing,
                    None => FilterEvent::Changed(true),
                }
            }
            FilterMessage::Submit if self.mistake.is_some() => FilterEvent::Nothing,
            FilterMessage::Submit => FilterEvent::Changed(false),
            FilterMessage::Close => {
                self.open = false;
                FilterEvent::Closed
            }
        }
    }

    /// The mistake in the path, or why it could not be used.
    pub fn problem(&self) -> Option<&str> {
        match (&self.mistake, &self.answer) {
            (Some(mistake), _) => Some(&mistake.message),
            (None, Some(Err(reason))) => Some(reason),
            _ => None,
        }
    }

    /// "12 results", or nothing while the field is empty or has a mistake.
    pub fn count(&self) -> String {
        match (&self.path, &self.answer) {
            (None, _) | (_, Some(Err(_))) => String::new(),
            (_, None) => "Filtering".to_owned(),
            (_, Some(Ok(0))) => "No results".to_owned(),
            (_, Some(Ok(1))) => "1 result".to_owned(),
            (_, Some(Ok(found))) => format!("{} results", grouped(*found)),
        }
    }

    /// The bar, for above the text.
    pub fn view(&self) -> Element<'_, FilterMessage> {
        let mistake = self.mistake.as_ref().map(|mistake| mistake.at.clone());
        let field = text_field(("filter", self.id.clone()), self.field.edit())
            .id(self.id.clone())
            .icon(icon::FUNNEL)
            .font(font::CODE, size::SMALL)
            .placeholder("$.items[*].name")
            .height(metric::ICON_BUTTON)
            .wrong(mistake)
            .on_action(FilterMessage::Edit)
            .on_submit(FilterMessage::Submit)
            .on_key(|key, _| match key {
                Key::Named(Named::Escape) => Some(FilterMessage::Close),
                _ => None,
            });
        let close = icon_button(icon::X, 14.0, false).on_press(FilterMessage::Close);
        let bar = row![
            field,
            label(self.count()).size(size::SMALL).muted(),
            tooltip(close, "Remove filter")
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let problem = self
            .problem()
            .map(|problem| label(problem).size(size::SMALL).color(|t| t.danger));
        container(column![bar].push(problem).spacing(4))
            .padding([4, 12])
            .width(Fill)
            .into()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn typed(bar: &mut FilterBar, text: &str) -> FilterEvent {
        let all = 0..bar.text().len();
        bar.update(FilterMessage::Edit(Action::Replace(all, text.to_owned())))
    }

    #[test]
    fn a_mistake_is_marked_and_the_last_text_stays() {
        let mut bar = FilterBar::default();
        bar.open(None);
        assert!(bar.path().is_none() && bar.problem().is_none());
        assert_eq!(bar.count(), "");
        assert_eq!(typed(&mut bar, "$.a"), FilterEvent::Changed(true));
        assert!(bar.path().is_some());
        assert_eq!(bar.count(), "Filtering");
        bar.answer(Some(Ok(1_234)));
        assert_eq!(bar.count(), "1,234 results");

        // The place counts from the start of the field, with its spaces.
        assert_eq!(typed(&mut bar, "  $.é. "), FilterEvent::Nothing);
        assert_eq!(bar.mistake.as_ref().unwrap().at, 6..7);
        assert_eq!(
            bar.problem(),
            Some("Expected a name or * after the dot at the end")
        );
        assert_eq!(bar.count(), "");
        assert_eq!(bar.update(FilterMessage::Submit), FilterEvent::Nothing);

        assert_eq!(typed(&mut bar, " "), FilterEvent::Changed(true));
        assert!(bar.path().is_none() && bar.problem().is_none());
    }

    #[test]
    fn a_closed_bar_filters_nothing_and_keeps_its_text() {
        let mut bar = FilterBar::default();
        bar.open(Some("$.a"));
        assert!(bar.path().is_some());
        assert_eq!(bar.update(FilterMessage::Close), FilterEvent::Closed);
        assert!(bar.path().is_none());
        bar.open(None);
        assert_eq!(bar.text(), "$.a");
        assert!(bar.path().is_some());
        bar.answer(Some(Err(
            "Only responses up to 20 MB can be filtered".into()
        )));
        assert_eq!(bar.count(), "");
        assert!(bar.problem().is_some());
    }
}
