//! Test Results of the response panel: every `pm.test` of a send, and the errors of its scripts
//! (ui-spec section 7).
//!
//! A test that failed and a script that broke are not a request that could not be sent, and
//! they never look like one: they are rows of this list.

use api_scripts::{
    NotRun, OwnerKind, Script, ScriptError, ScriptEvent, ScriptEventKind, TestOutcome,
};
use api_ui_kit::layout::{Element, Fill, Padding, boxed, column, filled, row, scroll, spring};
use api_ui_kit::tokens::{radius, size};
use api_ui_kit::widget::button::{Badge, icon_button, line, link};
use api_ui_kit::widget::label::{Paint, label, paragraph};
use api_ui_kit::widget::overflow::{PillTab, pill_tabs};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};

use crate::private::Hidden;

pub const FILTER: &str = "page-response-tests";
pub const MORE: &str = "page-response-tests-more";

pub const NO_SCRIPTS: &str = "This request has no tests";
const HOW_TO: &str = "Write them with pm.test in Scripts, under Post-response.";
pub const NO_TESTS: &str = "The scripts of this request ran no tests";
pub const OFF: &str = "Tests did not run: scripts are off";
pub const CLOSED: &str = "Tests did not run: you closed the connection";
pub const LATER: &str = "Tests run after the full response is loaded";
pub const NOT_KEPT: &str = "The history keeps no test results";
const WAITING: &str = "Tests run when the response is here";
const UNAVAILABLE: &str = "Tests did not run: scripts can't run on this system";

/// A page of the list. Each row is as high as its message, so the list is not virtual, and a
/// script can make thousands of rows.
const PAGE: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Passed,
    Skipped,
    Failed,
}

const FILTERS: [Filter; 4] = [Filter::All, Filter::Passed, Filter::Skipped, Filter::Failed];

#[derive(Debug, Clone)]
pub enum Msg {
    Filter(usize),
    More,
    /// The name of a test and why it failed.
    Copy(Hidden<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Passed,
    Skipped,
    Failed,
    /// A script broke outside of a test.
    Error,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Self::Passed => "Passed",
            Self::Skipped => "Skipped",
            Self::Failed => "Failed",
            Self::Error => "Error",
        }
    }

    fn fits(self, filter: Filter) -> bool {
        match filter {
            Filter::All => true,
            Filter::Passed => self == Self::Passed,
            Filter::Skipped => self == Self::Skipped,
            Filter::Failed => self.is_bad(),
        }
    }

    fn is_bad(self) -> bool {
        matches!(self, Self::Failed | Self::Error)
    }
}

struct Row {
    kind: Kind,
    name: String,
    /// Why it failed, and in which script.
    detail: String,
}

#[derive(Default)]
pub struct State {
    /// Those that failed first, each kind in the order in which they ran.
    rows: Vec<Row>,
    /// How many of `rows` failed.
    bad: usize,
    passed: usize,
    skipped: usize,
    errors: usize,
    filter: Filter,
    pages: usize,
    /// A script started.
    ran: bool,
    /// There is a Post-response script, and it may run.
    expected: bool,
    not_run: Option<NotRun>,
    unavailable: Option<String>,
    skipped_by: Option<String>,
}

/// Where a script stands: `Post-response`, or `Post-response of Shop API` when it belongs to a
/// folder or a collection.
pub fn place(script: &Script) -> String {
    let phase = script.phase.label();
    match script.owner.kind {
        OwnerKind::Request => phase.to_owned(),
        OwnerKind::Folder | OwnerKind::Collection => format!("{phase} of {}", script.owner.name),
    }
}

/// [`place`] with the line of an error.
pub fn place_of_error(script: &Script, error: &ScriptError) -> String {
    match error.line {
        Some(line) => format!("{}, line {line}", place(script)),
        None => place(script),
    }
}

/// The sandbox says this when a script took longer than the limit.
const TOO_LONG: &str = "sandbox not responding";

/// What went wrong in a script, in words that help.
pub fn error_text(error: &ScriptError) -> String {
    if error.message == TOO_LONG {
        return "The script ran longer than the time limit in Settings and was stopped".to_owned();
    }
    error.to_string()
}

impl State {
    /// For the next send. The filter stays.
    pub fn next(&self, expected: bool) -> Self {
        Self {
            filter: self.filter,
            expected,
            ..Self::default()
        }
    }

    pub fn on_event(&mut self, event: &ScriptEvent) {
        let script = &event.script;
        match &event.kind {
            ScriptEventKind::Started => self.ran = true,
            ScriptEventKind::Test(test) => {
                let (kind, detail) = match &test.outcome {
                    TestOutcome::Passed => (Kind::Passed, String::new()),
                    TestOutcome::Skipped => (Kind::Skipped, String::new()),
                    TestOutcome::Failed { error, message } => {
                        let why = match (error.as_str(), message.as_str()) {
                            ("", message) => message.to_owned(),
                            (error, "") => error.to_owned(),
                            (error, message) => format!("{error}: {message}"),
                        };
                        (Kind::Failed, format!("{why} ({})", place(script)))
                    }
                };
                self.push(kind, test.name.clone(), detail);
            }
            ScriptEventKind::Error(error) => {
                let place = place_of_error(script, error);
                self.push(Kind::Error, error_text(error), place);
            }
            ScriptEventKind::Skipped => self.skipped_by = Some(place(script)),
            ScriptEventKind::TestsNotRun(why) => self.not_run = Some(*why),
            ScriptEventKind::Unavailable(error) => self.unavailable = Some(error.message.clone()),
            _ => {}
        }
    }

    fn push(&mut self, kind: Kind, name: String, detail: String) {
        let new = Row { kind, name, detail };
        match kind {
            Kind::Passed => self.passed += 1,
            Kind::Skipped => self.skipped += 1,
            Kind::Failed => {}
            Kind::Error => self.errors += 1,
        }
        if kind.is_bad() {
            self.rows.insert(self.bad, new);
            self.bad += 1;
        } else {
            self.rows.push(new);
        }
    }

    /// Which script stopped the request, for example "Pre-request of Shop API".
    pub fn skipped_by(&self) -> Option<&str> {
        self.skipped_by.as_deref()
    }

    /// Why no script can run on this system.
    pub fn unavailable(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }

    /// Beside the name of the tab: passed and all that ran, for example "2/3".
    pub fn badge(&self) -> Badge {
        let ran = self.passed + self.bad - self.errors;
        match (ran, self.errors) {
            (0, 0) => Badge::None,
            (0, 1) => Badge::Count("1 error".to_owned()),
            (0, errors) => Badge::Count(format!("{errors} errors")),
            (ran, 0) => Badge::Count(format!("{}/{ran}", self.passed)),
            (ran, 1) => Badge::Count(format!("{}/{ran}, 1 error", self.passed)),
            (ran, errors) => Badge::Count(format!("{}/{ran}, {errors} errors", self.passed)),
        }
    }

    /// The rows on the screen: kind, name and why.
    pub fn rows(&self) -> Vec<(Kind, &str, &str)> {
        let fits = self.rows.iter().filter(|row| row.kind.fits(self.filter));
        fits.map(|row| (row.kind, row.name.as_str(), row.detail.as_str()))
            .collect()
    }

    fn count(&self, filter: Filter) -> usize {
        match filter {
            Filter::All => self.rows.len(),
            Filter::Passed => self.passed,
            Filter::Skipped => self.skipped,
            Filter::Failed => self.bad,
        }
    }
}

/// Returns a text for the clipboard.
pub fn update(state: &mut State, msg: Msg) -> Option<Hidden<String>> {
    match msg {
        Msg::Filter(index) => {
            state.filter = FILTERS.get(index).copied().unwrap_or_default();
            state.pages = 0;
        }
        Msg::More => state.pages += 1,
        Msg::Copy(text) => return Some(text),
    }
    None
}

/// What else decides about the words in an empty list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Around {
    /// The response is not here yet.
    pub is_sending: bool,
    /// Only a part is here, and the rest can be loaded.
    pub is_paused: bool,
    /// The scripts of this request may not run.
    pub off: bool,
    pub from_history: bool,
    /// The user closed a stream of messages before the server did.
    pub closed_by_you: bool,
}

/// One sentence, and a second one that helps.
fn why_empty(state: &State, around: Around) -> (String, Option<&'static str>) {
    let plain = |text: &str| (text.to_owned(), None);
    if around.from_history {
        return plain(NOT_KEPT);
    }
    if around.off {
        return plain(OFF);
    }
    if state.unavailable.is_some() {
        return plain(UNAVAILABLE);
    }
    if let Some(why) = state.not_run {
        return (why.to_string(), None);
    }
    if around.closed_by_you && state.expected {
        return plain(CLOSED);
    }
    if around.is_paused && state.expected {
        return plain(LATER);
    }
    if around.is_sending && state.expected {
        return plain(WAITING);
    }
    if state.ran {
        return plain(NO_TESTS);
    }
    (NO_SCRIPTS.to_owned(), Some(HOW_TO))
}

fn sign<'a>(kind: Kind) -> Element<'a, Msg> {
    let (ink, ground): (Paint, Paint) = match kind {
        Kind::Passed => (|t| t.success, |t| t.success_soft),
        Kind::Skipped => (|t| t.text_muted, |t| t.surface),
        Kind::Failed | Kind::Error => (|t| t.danger, |t| t.danger_soft),
    };
    let word = label(kind.word())
        .font(font::UI_SEMIBOLD)
        .size(size::SMALL)
        .color(ink);
    let word = boxed(word).center_x(Fill).padding([2, 0]);
    boxed(filled(word, ground, radius::CHIP)).width(60).into()
}

fn row_view(entry: &Row) -> Element<'_, Msg> {
    let mut words = column![paragraph(&entry.name, |t| t.text)].spacing(2);
    if !entry.detail.is_empty() {
        let paint: Paint = match entry.kind {
            Kind::Error => |t| t.text_muted,
            _ => |t| t.danger,
        };
        words = words.push(
            paragraph(&entry.detail, paint)
                .font(font::CODE)
                .size(size::SMALL),
        );
    }
    let mut line = row![sign(entry.kind), boxed(words).width(Fill)].spacing(12);
    if entry.kind.is_bad() {
        let text = format!("{}\n{}", entry.name, entry.detail);
        let copy = icon_button(icons::COPY, 13.0, false).on_press(Msg::Copy(Hidden(text)));
        line = line.push(tooltip(copy, "Copy"));
    }
    boxed(line).padding([8, 0]).into()
}

pub fn view(state: &State, around: Around) -> Element<'_, Msg> {
    if state.rows.is_empty() {
        let (sentence, more) = why_empty(state, around);
        let more = more.map(|more| label(more).size(size::SMALL).muted());
        let words = column![label(sentence).muted()]
            .push(more)
            .spacing(6)
            .align_x(iced::Center);
        return boxed(words).center(Fill).into();
    }
    let count = |filter| Badge::Count(state.count(filter).to_string());
    let tabs = vec![
        PillTab::new("All").badge(count(Filter::All)),
        PillTab::new("Passed").badge(count(Filter::Passed)),
        PillTab::new("Skipped").badge(count(Filter::Skipped)),
        PillTab::new("Failed").badge(count(Filter::Failed)),
    ];
    let active = FILTERS.iter().position(|f| *f == state.filter).unwrap_or(0);
    let tabs = pill_tabs(FILTER, tabs, active, Msg::Filter);

    let all = state.count(state.filter);
    let shown = (state.pages + 1) * PAGE;
    let fits = state.rows.iter().filter(|row| row.kind.fits(state.filter));
    let mut list = column![];
    for (index, entry) in fits.take(shown).enumerate() {
        if index > 0 {
            list = list.push(line(false));
        }
        list = list.push(row_view(entry));
    }
    // Tests that wait for the rest of the response, or that never ran.
    let missing = match state.not_run {
        Some(why) => Some(why.to_string()),
        None if around.is_paused && state.expected => Some(LATER.to_owned()),
        None => None,
    };
    if let Some(why) = missing {
        list = list.push(boxed(label(why).muted()).padding([8, 0]));
    }
    if all == 0 {
        let none = match state.filter {
            Filter::Passed => "No test passed",
            Filter::Skipped => "No test was skipped",
            Filter::All | Filter::Failed => "No test failed",
        };
        list = list.push(boxed(label(none).muted()).padding([8, 0]));
    }
    if all > shown {
        let text = format!("Showing {shown} of {all}");
        let more = row![
            label(text).size(size::SMALL).muted(),
            link("Show more").id(MORE).on_press(Msg::More),
            spring()
        ]
        .spacing(12)
        .align_y(iced::Center);
        list = list.push(boxed(more).padding([8, 0]));
    }
    column![
        boxed(tabs).padding(Padding::ZERO.left(10).right(12)),
        scroll(
            "response-tests",
            boxed(list).padding(Padding::new(16.0).top(4))
        )
        .height(Fill)
    ]
    .into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use api_core::json;
    use api_scripts::{PathElement, TestResult, Trust, scripts_of};

    fn script(kind: OwnerKind) -> Script {
        let doc = r#"{"event":[{"listen":"test","script":{"exec":["x"]}}]}"#;
        let doc = json::parse(doc).unwrap();
        scripts_of(&PathElement {
            kind,
            id: "1",
            name: "Shop API",
            doc: &doc,
            trust: Trust::Trusted,
        })
        .remove(0)
    }

    fn test(name: &str, outcome: TestOutcome) -> ScriptEvent {
        ScriptEvent {
            script: script(OwnerKind::Request),
            kind: ScriptEventKind::Test(TestResult {
                name: name.into(),
                outcome,
            }),
        }
    }

    fn failed(name: &str) -> ScriptEvent {
        let outcome = TestOutcome::Failed {
            error: "AssertionError".into(),
            message: "expected 5 to equal 0".into(),
        };
        test(name, outcome)
    }

    #[test]
    fn those_that_failed_stand_first_and_skipped_ones_do_not_count() {
        let mut state = State::default();
        state.on_event(&test("a", TestOutcome::Passed));
        state.on_event(&failed("b"));
        state.on_event(&test("c", TestOutcome::Skipped));
        state.on_event(&failed("d"));
        let names: Vec<_> = state.rows().iter().map(|row| row.1).collect();
        assert_eq!(names, ["b", "d", "a", "c"]);
        assert_eq!(state.badge(), Badge::Count("1/3".into()));
        assert_eq!(
            state.rows()[0].2,
            "AssertionError: expected 5 to equal 0 (Post-response)"
        );
        update(&mut state, Msg::Filter(2));
        assert_eq!(state.rows(), [(Kind::Skipped, "c", "")]);
        assert_eq!(state.next(true).filter, Filter::Skipped);
    }

    #[test]
    fn an_error_is_told_beside_the_tab_when_there_was_no_test() {
        let mut state = State::default();
        assert_eq!(state.badge(), Badge::None);
        let error = ScriptEvent {
            script: script(OwnerKind::Collection),
            kind: ScriptEventKind::Error(ScriptError {
                kind: api_scripts::ErrorKind::Script,
                name: "TypeError".into(),
                message: "x is not a function".into(),
                line: Some(4),
                column: None,
            }),
        };
        state.on_event(&error);
        assert_eq!(state.badge(), Badge::Count("1 error".into()));
        assert_eq!(
            state.rows(),
            [(
                Kind::Error,
                "TypeError: x is not a function",
                "Post-response of Shop API, line 4"
            )]
        );
        state.on_event(&test("a", TestOutcome::Passed));
        assert_eq!(state.badge(), Badge::Count("1/1, 1 error".into()));
    }

    #[test]
    fn an_empty_list_says_why() {
        let around = Around {
            is_sending: false,
            is_paused: false,
            off: false,
            from_history: false,
            closed_by_you: false,
        };
        let words = |state: &State, around| why_empty(state, around).0;
        let mut state = State::default();
        assert_eq!(words(&state, around), NO_SCRIPTS);
        assert_eq!(
            words(
                &state,
                Around {
                    off: true,
                    ..around
                }
            ),
            OFF
        );
        state.expected = true;
        let paused = Around {
            is_paused: true,
            ..around
        };
        assert_eq!(words(&state, paused), LATER);
        let closed = Around {
            closed_by_you: true,
            ..around
        };
        assert_eq!(words(&state, closed), CLOSED);
        state.not_run = Some(NotRun::Incomplete);
        assert_eq!(
            words(&state, paused),
            "Tests did not run: the response is incomplete"
        );
    }
}
