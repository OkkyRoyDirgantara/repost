//! The body of a response on screen: one of its views in a `BigTextView`,
//! the filter and find bars, and the jobs that build the view and search it.
//!
//! The application keeps one [`Viewer`] for each tab, sends its messages back
//! to [`Viewer::update`] and runs the tasks it returns.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use api_ui_kit::theme;
use api_ui_kit::tokens::size;
use api_ui_kit::widget::field::EditCommand;
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::owner::owned;
use iced::advanced::widget::{Id, operate, operation};
use iced::widget::{column, container, space, stack};
use iced::{Alignment, Element, Length, Task, Theme};

use crate::filter::{FilterBar, FilterEvent, FilterMessage};
use crate::find::{FindBar, FindEvent, FindMessage, FindStatus};
use crate::job;
use crate::text::{
    Body, BodyFormat, Cancel, Document, Matcher, ViewOptions, filter, open, preview, search,
};
use crate::view::{BigText, BigTextView, Copied, Event, Style};

/// A filter waits so long for the next key.
const TYPING: Duration = Duration::from_millis(250);

pub struct Viewer {
    body: Body,
    format: BodyFormat,
    options: ViewOptions,
    text: BigText,
    find: FindBar,
    status: FindStatus,
    filter: FilterBar,
    /// The text on the screen is what the filter found.
    filtered: bool,
    /// Counts the jobs that build a view, and those that search it, so that
    /// the result of an older one is dropped.
    opened: u64,
    searched: u64,
    opening: Option<Cancel>,
    searching: Option<Cancel>,
    note: Option<String>,
    id: Id,
    later: Later,
}

/// What was asked for while only the start of the text was there.
#[derive(Default)]
struct Later {
    copy: bool,
    line: Option<u64>,
}

/// The complete view of a body, from the worker.
#[derive(Debug, Clone)]
pub struct Loaded {
    document: Arc<Document>,
    note: Option<String>,
    /// So many values were found, if this is what a filter found.
    found: Option<usize>,
}

/// All matches of one search, from the worker.
#[derive(Debug, Clone)]
pub struct Results {
    matches: Arc<Vec<Range<u64>>>,
    capped: bool,
}

/// Why a search has no result.
#[derive(Debug, Clone)]
pub enum SearchError {
    /// The regular expression is wrong.
    NotValid(String),
    /// The text could not be read.
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum ViewerMessage {
    Opened(u64, Result<Loaded, String>),
    Found(u64, Result<Results, SearchError>),
    Find(FindMessage),
    Filter(FilterMessage),
    View(Event),
}

/// What only the application can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewerEvent {
    Nothing,
    /// The selection has this many bytes, which is too much for the
    /// clipboard. Offer to save the body to a file instead.
    CopyTooLarge(u64),
}

type Step = (Task<ViewerMessage>, ViewerEvent);

impl Viewer {
    /// Shows the format that the body asks for. The start of the text is
    /// there at once; run the task to get all of it.
    pub fn new(body: Body, options: ViewOptions) -> (Self, Task<ViewerMessage>) {
        let format = body.format;
        let text = BigText::new(Arc::new(preview(&body, format)));
        let mut viewer = Self {
            body,
            format,
            options,
            text,
            find: FindBar::new(),
            status: FindStatus::default(),
            filter: FilterBar::default(),
            filtered: false,
            opened: 0,
            searched: 0,
            opening: None,
            searching: None,
            note: None,
            id: Id::unique(),
            later: Later::default(),
        };
        let task = viewer.load(Duration::ZERO);
        (viewer, task)
    }

    pub fn body(&self) -> &Body {
        &self.body
    }

    /// Shows a body that has grown, after "Load more". The format, wrapping,
    /// the find bar and the place in the text stay, but the text starts at
    /// the top when it can be formatted only now.
    pub fn set_body(&mut self, body: Body) -> Task<ViewerMessage> {
        self.body = body;
        self.load(Duration::ZERO)
    }

    pub fn format(&self) -> BodyFormat {
        self.format
    }

    /// Shows the same body in another format, from its beginning.
    pub fn set_format(&mut self, format: BodyFormat) -> Task<ViewerMessage> {
        if format == self.format {
            return Task::none();
        }
        self.format = format;
        self.show_start();
        self.load(Duration::ZERO)
    }

    /// Shows the start of the body, until all of it is there.
    fn show_start(&mut self) {
        self.later = Later::default();
        self.filtered = false;
        self.text.clear_selection();
        self.text
            .replace(Arc::new(preview(&self.body, self.format)));
    }

    /// Whether the body can be filtered as it is shown now.
    pub fn can_filter(&self) -> bool {
        self.format == BodyFormat::Json
    }

    /// The filter bar is there.
    pub fn is_filter_open(&self) -> bool {
        self.can_filter() && self.filter.is_open()
    }

    /// The text on the screen is what a filter found, and not all of the body.
    pub fn is_filtered(&self) -> bool {
        self.filtered
    }

    /// The text in the open filter bar, for the viewer of the next response.
    pub fn filter_text(&self) -> Option<&str> {
        self.filter.is_open().then(|| self.filter.text())
    }

    /// Opens the filter bar with this text, and leaves the keyboard focus where it is.
    pub fn set_filter(&mut self, text: &str) -> Task<ViewerMessage> {
        self.filter.open(Some(text));
        self.load(Duration::ZERO)
    }

    /// Opens the filter bar with the keyboard focus in its field. A text from before is used
    /// again.
    pub fn open_filter(&mut self) -> Task<ViewerMessage> {
        self.filter.open(None);
        let focus = self.filter.focus();
        if self.filter.path().is_none() {
            return focus;
        }
        Task::batch([focus, self.load(Duration::ZERO)])
    }

    /// Closes the filter bar and shows the whole body again.
    pub fn close_filter(&mut self) -> Task<ViewerMessage> {
        self.filter.close();
        Task::batch([self.unfilter(), self.focus()])
    }

    fn unfilter(&mut self) -> Task<ViewerMessage> {
        if !self.filtered && !self.is_loading() {
            return Task::none();
        }
        if self.filtered {
            self.show_start();
        }
        self.load(Duration::ZERO)
    }

    /// Starts the job that builds the complete view, or what the filter finds in it. `pause`
    /// is how long a filter waits, in case another key is pressed.
    fn load(&mut self, pause: Duration) -> Task<ViewerMessage> {
        self.stop();
        self.opened += 1;
        self.note = None;
        let cancel = Cancel::new();
        self.opening = Some(cancel.clone());
        // Says "Searching" until the text is there.
        let search = self.search();
        let (body, format, options) = (self.body.clone(), self.format, self.options.clone());
        let number = self.opened;
        let path = self.filter.path().filter(|_| self.can_filter());
        self.filter.answer(None);
        let work = job::spawn(move || {
            if let Some(path) = path {
                std::thread::sleep(pause);
                return filter(&body, &path, &options, &cancel)
                    .map(|filtered| Loaded {
                        document: Arc::new(filtered.document),
                        note: None,
                        found: Some(filtered.found),
                    })
                    .map_err(|error| error.to_string());
            }
            open(&body, format, &options, &cancel)
                .map(|opened| Loaded {
                    found: None,
                    document: Arc::new(opened.document),
                    note: opened
                        .not_formatted
                        .map(|error| format!("Shown as received: {error}")),
                })
                .map_err(|error| error.to_string())
        });
        let open = Task::perform(work, move |result| {
            let result = result.unwrap_or_else(|| Err("The text could not be read".to_owned()));
            ViewerMessage::Opened(number, result)
        });
        Task::batch([search, open])
    }

    fn stop(&mut self) {
        for cancel in [self.opening.take(), self.searching.take()]
            .into_iter()
            .flatten()
        {
            cancel.cancel();
        }
    }

    /// Whether the complete view is still being built.
    pub fn is_loading(&self) -> bool {
        self.opening.is_some()
    }

    /// A line for above the text: why it is not formatted, or that reading
    /// failed.
    pub fn note(&self) -> Option<&str> {
        if self.text.document().has_failed() {
            return Some("A part of this text could not be read");
        }
        self.note.as_deref()
    }

    pub fn text(&self) -> &BigText {
        &self.text
    }

    pub fn text_mut(&mut self) -> &mut BigText {
        &mut self.text
    }

    pub fn is_wrapped(&self) -> bool {
        self.text.is_wrapped()
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        self.text.set_wrap(wrap);
    }

    /// Shows a line, counted from one. While the text is still being read,
    /// the line is shown as soon as it is there.
    pub fn go_to_line(&mut self, number: u64) {
        self.later.line = self.is_loading().then_some(number);
        self.text.go_to_line(number);
    }

    /// The text, for the focus. The find field has its own.
    pub fn id(&self) -> Id {
        self.id.clone()
    }

    /// Moves the keyboard focus to the text, and away from every other widget.
    pub fn focus(&self) -> Task<ViewerMessage> {
        operate(operation::focusable::focus(self.id.clone()))
    }

    /// Whether the text has the keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.text.is_focused()
    }

    /// Runs a command of the Edit menu while [`Viewer::is_focused`]. The text
    /// cannot be changed, so only Copy and Select All do something.
    pub fn perform(&mut self, command: EditCommand) -> Step {
        match command {
            EditCommand::Copy => return self.copy_selected(),
            EditCommand::SelectAll => self.text.select_all(),
            EditCommand::Undo | EditCommand::Redo | EditCommand::Cut | EditCommand::Paste => {}
        }
        (Task::none(), ViewerEvent::Nothing)
    }

    pub fn find_status(&self) -> &FindStatus {
        &self.status
    }

    pub fn is_find_open(&self) -> bool {
        self.find.is_open()
    }

    /// Opens the find bar with the keyboard focus in its field.
    pub fn open_find(&mut self) -> Task<ViewerMessage> {
        let selected = self
            .text
            .selected_range()
            .filter(|range| range.end - range.start <= 200)
            .map(|range| self.text.document().text(range));
        let focus = self.find.open(selected.as_deref());
        Task::batch([focus, self.search()])
    }

    /// Closes the find bar. The task gives the keyboard focus to the text.
    pub fn close_find(&mut self) -> Task<ViewerMessage> {
        self.find.close();
        self.end_search();
        self.focus()
    }

    /// The selection, or everything when nothing is selected, as the copy
    /// button of the panel wants it. Text that is still being read is copied
    /// when all of it is there.
    pub fn copy(&mut self) -> Step {
        if self.text.selected_range().is_some() {
            self.copy_selected()
        } else {
            self.copy_all()
        }
    }

    fn copy_all(&mut self) -> Step {
        let selected = self.text.selected_range();
        self.text.select_all();
        let step = self.copy_selected();
        match selected {
            Some(range) => self.text.select(range),
            None => self.text.clear_selection(),
        }
        step
    }

    fn copy_selected(&mut self) -> Step {
        match self.text.copy() {
            Copied::Text(text) => (iced::clipboard::write(text), ViewerEvent::Nothing),
            Copied::TooLarge(bytes) => (Task::none(), ViewerEvent::CopyTooLarge(bytes)),
            Copied::Incomplete => {
                self.later.copy = self.is_loading();
                (Task::none(), ViewerEvent::Nothing)
            }
            Copied::Nothing => (Task::none(), ViewerEvent::Nothing),
        }
    }

    /// Forgets the search, also one that is still running.
    fn end_search(&mut self) {
        if let Some(cancel) = self.searching.take() {
            cancel.cancel();
        }
        self.searched += 1;
        self.text.clear_search();
        self.status = FindStatus::default();
    }

    /// Searches the text on screen for what the find bar holds.
    fn search(&mut self) -> Task<ViewerMessage> {
        self.end_search();
        let mut query = self.find.query();
        if query.text.is_empty() || !self.find.is_open() {
            return Task::none();
        }
        self.status.searching = true;
        if self.is_loading() {
            // Only the start of the text is here. The search runs when all of
            // it is.
            return Task::none();
        }
        if self.text.document().is_dump() {
            // A dump is searched for the plain text only, and its find bar
            // does not show the other two options.
            query.regex = false;
            query.whole_word = false;
        }
        let cancel = Cancel::new();
        self.searching = Some(cancel.clone());
        let document = self.text.document();
        let number = self.searched;
        let work = job::spawn(move || {
            // Compiling a large expression takes longer than a frame.
            let matcher = Matcher::new(&query).map_err(SearchError::NotValid)?;
            let mut matches = Vec::new();
            search(&document, &matcher, &cancel, |batch| matches.extend(batch))
                .map(|summary| Results {
                    matches: Arc::new(matches),
                    capped: summary.capped,
                })
                .map_err(|error| SearchError::Failed(error.to_string()))
        });
        Task::perform(work, move |result| {
            let failed = || SearchError::Failed("The search could not run".to_owned());
            ViewerMessage::Found(number, result.unwrap_or_else(|| Err(failed())))
        })
    }

    pub fn update(&mut self, message: ViewerMessage) -> Step {
        let task = match message {
            ViewerMessage::Opened(number, _) if number != self.opened => Task::none(),
            ViewerMessage::Opened(_, result) => return self.show(result),
            ViewerMessage::Found(number, _) if number != self.searched => Task::none(),
            ViewerMessage::Found(_, result) => {
                self.show_found(result);
                Task::none()
            }
            ViewerMessage::Find(message) => match self.find.update(message) {
                FindEvent::Nothing => Task::none(),
                FindEvent::Search => self.search(),
                FindEvent::Step(forward) => {
                    self.text.go_to_match(forward);
                    self.sync_status();
                    Task::none()
                }
                FindEvent::Closed => self.close_find(),
            },
            ViewerMessage::Filter(message) => match self.filter.update(message) {
                FilterEvent::Nothing => Task::none(),
                FilterEvent::Closed => self.close_filter(),
                FilterEvent::Changed(_) if self.filter.path().is_none() => self.unfilter(),
                FilterEvent::Changed(typing) => {
                    self.load(if typing { TYPING } else { Duration::ZERO })
                }
            },
            ViewerMessage::View(Event::Copy) => return self.copy_selected(),
        };
        (task, ViewerEvent::Nothing)
    }

    /// Puts the complete view in the place of what is shown, and does what
    /// waited for it.
    fn show(&mut self, result: Result<Loaded, String>) -> Step {
        self.opening = None;
        let later = std::mem::take(&mut self.later);
        let (mut copy, mut event) = (Task::none(), ViewerEvent::Nothing);
        match result {
            Ok(loaded) => {
                self.note = loaded.note;
                self.filtered = loaded.found.is_some();
                self.filter.answer(loaded.found.map(Ok));
                if same_text(&self.text.document(), &loaded.document) {
                    // The same bytes, now all of them: stay in place.
                    self.text.complete(loaded.document);
                } else {
                    self.text.replace(loaded.document);
                }
                if let Some(number) = later.line {
                    self.text.go_to_line(number);
                }
                if later.copy {
                    (copy, event) = self.copy_all();
                }
            }
            // The text of before stays, next to the reason.
            Err(error) if self.is_filter_open() && self.filter.path().is_some() => {
                self.filter.answer(Some(Err(error)));
            }
            Err(error) => self.note = Some(error),
        }
        (Task::batch([copy, self.search()]), event)
    }

    fn show_found(&mut self, result: Result<Results, SearchError>) {
        self.searching = None;
        self.status.searching = false;
        match result {
            Ok(results) => {
                self.text.clear_search();
                // The worker is done, so this is the only owner.
                let matches = Arc::try_unwrap(results.matches)
                    .unwrap_or_else(|shared| shared.as_ref().clone());
                self.text.add_matches(matches);
                self.status.capped = results.capped;
                self.text.go_to_match(true);
            }
            Err(error) => {
                self.status.failed = matches!(error, SearchError::Failed(_));
                let (SearchError::NotValid(reason) | SearchError::Failed(reason)) = error;
                self.status.error = Some(reason);
            }
        }
        self.sync_status();
    }

    fn sync_status(&mut self) {
        let state = self.text.search_state();
        self.status.matches = state.matches;
        self.status.current = state.current;
    }

    /// The text with the find bar at its top right, and the filter bar and the note above it.
    pub fn view(&self, theme: &Theme) -> Element<'_, ViewerMessage> {
        let text: Element<'_, ViewerMessage> =
            BigTextView::new(&self.text, Style::for_theme(theme))
                .id(self.id.clone())
                .on_event(ViewerMessage::View)
                .into();
        let mut layers = stack![text];
        if self.find.is_open() {
            let plain_only = self.text.document().is_dump();
            let bar = self
                .find
                .view(&self.status, plain_only)
                .map(ViewerMessage::Find);
            layers = layers.push(
                container(bar)
                    .width(Length::Fill)
                    .align_x(Alignment::End)
                    .padding([8, 20]),
            );
        }
        // Both have a place of their own, also when they are not there: the text and its find
        // bar would lose the keyboard focus if they moved.
        let nothing = || Element::from(space());
        let bar = self
            .is_filter_open()
            .then(|| self.filter.view().map(ViewerMessage::Filter));
        let note = self.note().map(|note| {
            container(label(note.to_owned()).size(size::SMALL).muted())
                .padding([4, 12])
                .width(Length::Fill)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme::tokens(theme).surface.into()),
                    ..container::Style::default()
                })
                .into()
        });
        let all = column![
            bar.unwrap_or_else(nothing),
            note.unwrap_or_else(nothing),
            layers
        ];
        owned(self.text.key(), all).into()
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Whether `full` is the text that `shown` shows the beginning of.
fn same_text(shown: &Document, full: &Document) -> bool {
    if shown.is_dump() || full.is_dump() || shown.len() > full.len() {
        return false;
    }
    // Formatting makes another text; its first bytes differ from the raw
    // text at the first line break at the latest.
    let head = shown.len().min(4096);
    !full.has_folds() && shown.bytes(0..head) == full.bytes(0..head)
}
