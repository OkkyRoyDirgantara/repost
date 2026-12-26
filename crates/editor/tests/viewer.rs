//! The body of a response in its formats, with find, driven with real iced
//! events and no window. The worker jobs run on their own threads.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::path::PathBuf;

use api_editor::filter::FilterMessage;
use api_editor::find::FindMessage;
use api_editor::limits::MAX_COPY;
use api_editor::text::{Body, BodyFormat, Source, ViewOptions};
use api_editor::viewer::{Viewer, ViewerEvent, ViewerMessage};
use api_ui_kit::model::text::Action;
use api_ui_kit::{theme, tokens};
use iced::futures::StreamExt;
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::{Element, Event, Size, Task, Theme, mouse};
use support::headless::{App, Headless, load_font};
use support::input;

struct Page {
    /// Shown one at a time, like tabs.
    viewers: Vec<Viewer>,
    tab: usize,
    theme: Theme,
    events: Vec<ViewerEvent>,
}

impl App for Page {
    type Message = (usize, ViewerMessage);

    fn update(&mut self, (tab, message): Self::Message) -> Task<Self::Message> {
        let (task, event) = self.viewers[tab].update(message);
        if event != ViewerEvent::Nothing {
            self.events.push(event);
        }
        task.map(move |m| (tab, m))
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let tab = self.tab;
        self.viewers[tab].view(&self.theme).map(move |m| (tab, m))
    }
}

struct Rig {
    ui: Headless,
    page: Page,
    dir: PathBuf,
}

impl Rig {
    fn new(bodies: &[(&[u8], Option<&str>)]) -> Self {
        Self::with_limit(bodies, 5 << 20)
    }

    fn with_limit(bodies: &[(&[u8], Option<&str>)], memory_limit: usize) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("editor-viewer-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let font = load_font();
        let ui = Headless::new(Size::new(700.0, 252.0), 1.0, "tiny-skia", font).unwrap();
        let mut rig = Self {
            ui,
            page: Page {
                viewers: Vec::new(),
                tab: 0,
                theme: theme::light(),
                events: Vec::new(),
            },
            dir,
        };
        for (i, (bytes, content_type)) in bodies.iter().enumerate() {
            let options = ViewOptions {
                indent: 2,
                memory_limit,
                ..ViewOptions::new(rig.dir.clone())
            };
            let body = Body::new(Source::from_bytes(bytes), *content_type);
            let (viewer, task) = Viewer::new(body, options);
            rig.page.viewers.push(viewer);
            rig.ui.wait(&mut rig.page, task.map(move |m| (i, m)));
        }
        if !rig.page.viewers.is_empty() {
            rig.frame();
        }
        rig
    }

    /// A viewer whose text is still being read. The task ends that.
    fn loading(bytes: &[u8], content_type: Option<&str>) -> (Self, Task<(usize, ViewerMessage)>) {
        let mut rig = Self::new(&[]);
        let options = ViewOptions {
            indent: 2,
            ..ViewOptions::new(rig.dir.clone())
        };
        let body = Body::new(Source::from_bytes(bytes), content_type);
        let (viewer, task) = Viewer::new(body, options);
        rig.page.viewers.push(viewer);
        rig.frame();
        (rig, task.map(|m| (0, m)))
    }

    fn viewer(&mut self) -> &mut Viewer {
        &mut self.page.viewers[self.page.tab]
    }

    fn board(&self) -> Option<String> {
        self.ui.clipboard.0.borrow().clone()
    }

    /// Bytes on the clipboard, for texts that are too long to print.
    fn board_len(&self) -> Option<usize> {
        self.ui.clipboard.0.borrow().as_ref().map(String::len)
    }

    /// Whether the text, and not the find field, reacts to keys.
    fn text_has_keys(&mut self) -> bool {
        let before = self.viewer().text().top_line();
        self.ui
            .drive(&mut self.page, &[input::named(Named::PageDown)]);
        self.viewer().text().top_line() > before
    }

    fn frame(&mut self) {
        self.ui.drive(&mut self.page, &[]);
    }

    fn run(&mut self, task: Task<ViewerMessage>) {
        let tab = self.page.tab;
        self.ui.wait(&mut self.page, task.map(move |m| (tab, m)));
        self.frame();
    }

    fn show(&mut self, format: BodyFormat) {
        let task = self.viewer().set_format(format);
        self.run(task);
    }

    fn find(&mut self, message: FindMessage) {
        let tab = self.page.tab;
        let task = self.page.update((tab, ViewerMessage::Find(message)));
        self.ui.wait(&mut self.page, task);
        self.frame();
    }

    /// Replaces the query, as typing over the selected text does.
    fn query(&mut self, text: &str) {
        self.find(FindMessage::Edit(Action::SelectAll));
        self.find(FindMessage::Edit(Action::Insert(text.to_owned())));
    }

    /// Replaces the query, but leaves the search it starts to the caller, so
    /// that a test can choose the order in which results arrive.
    fn start_query(&mut self, text: &str) -> Task<(usize, ViewerMessage)> {
        let tab = self.page.tab;
        let all = FindMessage::Edit(Action::SelectAll);
        drop(self.page.update((tab, ViewerMessage::Find(all))));
        let insert = Action::Insert(text.to_owned());
        self.page
            .update((tab, ViewerMessage::Find(FindMessage::Edit(insert))))
    }

    fn all_text(&mut self) -> String {
        let document = self.viewer().text().document();
        document.text(0..document.len())
    }

    fn count(&mut self) -> (usize, Option<usize>) {
        let status = self.viewer().find_status();
        (status.matches, status.current)
    }

    fn click(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
        for event in [
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ] {
            self.ui.drive(&mut self.page, &[Event::Mouse(event)]);
        }
    }

    fn has_color(&mut self, color: iced::Color) -> bool {
        let [r, g, b, _] = color.into_rgba8();
        self.ui
            .colors(0.0, 0.0, 700.0, 252.0)
            .iter()
            .any(|(c, _)| *c == [r, g, b])
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.page.viewers.clear();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const JSON: &[u8] = br#"{"items":[{"id":1,"name":"Cat"},{"id":2,"name":"cat concat"}],"n":2}"#;

#[test]
fn one_body_is_shown_in_every_format() {
    let mut rig = Rig::new(&[(JSON, Some("application/json"))]);
    assert_eq!(rig.viewer().format(), BodyFormat::Json);
    assert!(!rig.viewer().is_loading());
    let pretty = rig.all_text();
    assert!(
        pretty.starts_with("{\n  \"items\": [\n    {\n      \"id\": 1,"),
        "{pretty}"
    );
    assert!(rig.viewer().text().has_folds());
    assert_eq!(rig.viewer().note(), None);

    rig.show(BodyFormat::Raw);
    assert_eq!(rig.all_text().as_bytes(), JSON);
    assert!(!rig.viewer().text().has_folds());

    rig.show(BodyFormat::Hex);
    let hex = rig.all_text();
    assert!(
        hex.starts_with(
            "00000000  7b 22 69 74 65 6d 73 22  3a 5b 7b 22 69 64 22 3a  |{\"items\":[{\"id\":|\n"
        ),
        "{hex}"
    );
    assert_eq!(hex.lines().count(), JSON.len().div_ceil(16));

    rig.show(BodyFormat::Base64);
    let base64 = rig.all_text();
    assert!(base64.starts_with("eyJpdGVtcyI6W3siaWQiOjEs"), "{base64}");
    assert_eq!(base64.lines().next().map(str::len), Some(76));

    // A format that does not fit shows the text as received and says why.
    rig.show(BodyFormat::Xml);
    assert_eq!(rig.all_text().as_bytes(), JSON);
    assert!(
        rig.viewer()
            .note()
            .is_some_and(|n| n.starts_with("Shown as received"))
    );
    rig.show(BodyFormat::JavaScript);
    assert_eq!(rig.all_text().as_bytes(), JSON);
    assert_eq!(rig.viewer().note(), None);
    // Back to the first format: the body was never changed.
    rig.show(BodyFormat::Json);
    assert_eq!(rig.all_text(), pretty);
    assert_eq!(rig.viewer().body().len(), JSON.len() as u64);
}

#[test]
fn find_counts_steps_around_and_has_three_options() {
    let mut rig = Rig::new(&[(JSON, Some("application/json"))]);
    let task = rig.viewer().open_find();
    rig.run(task);
    assert!(rig.viewer().is_find_open());
    rig.query("cat");
    assert_eq!(rig.count(), (3, Some(0)));
    assert!(
        rig.has_color(tokens::LIGHT.warning_soft),
        "matches are marked"
    );
    rig.find(FindMessage::Next);
    assert_eq!(rig.count(), (3, Some(1)));
    rig.find(FindMessage::Next);
    rig.find(FindMessage::Next);
    assert_eq!(rig.count(), (3, Some(0)), "after the last comes the first");
    rig.find(FindMessage::Previous);
    assert_eq!(rig.count(), (3, Some(2)), "before the first comes the last");

    rig.find(FindMessage::ToggleCase);
    assert_eq!(rig.count(), (2, Some(0)));
    rig.find(FindMessage::ToggleWord);
    assert_eq!(rig.count(), (1, Some(0)));
    rig.find(FindMessage::ToggleCase);
    assert_eq!(rig.count(), (2, Some(0)));
    rig.find(FindMessage::ToggleWord);
    rig.find(FindMessage::ToggleRegex);
    rig.query("\"id\": \\d");
    assert_eq!(rig.count(), (2, Some(0)));
    rig.query("(");
    assert_eq!(rig.count(), (0, None));
    assert!(rig.viewer().find_status().error.is_some());
    assert_eq!(rig.viewer().find_status().label(true), "Not valid");
    rig.find(FindMessage::ToggleRegex);
    assert_eq!(
        rig.count(),
        (0, None),
        "a bracket alone is not in the text... as text it is"
    );
    rig.query("nothing like this");
    assert_eq!(rig.viewer().find_status().label(true), "No results");

    // Another format is another text: the search runs again.
    rig.query("cat");
    rig.show(BodyFormat::Raw);
    assert_eq!(rig.count(), (3, Some(0)));
    rig.find(FindMessage::Close);
    assert!(!rig.viewer().is_find_open());
    assert_eq!(rig.count(), (0, None));
    assert!(!rig.has_color(tokens::LIGHT.warning_soft));
}

#[test]
fn keys_in_the_find_field_step_and_close() {
    let mut rig = Rig::new(&[(JSON, None)]);
    let task = rig.viewer().open_find();
    rig.run(task);
    // The field has the focus, so typing goes there.
    for c in "cat".chars() {
        let driven = rig.ui.drive(&mut rig.page, &[input::character(c)]);
        assert_eq!(driven.captured, [true], "{c}");
    }
    // The search started by the last letter runs on a worker.
    let again = rig.viewer().open_find();
    rig.run(again);
    assert_eq!(rig.count(), (3, Some(0)));
    rig.ui.drive(&mut rig.page, &[input::named(Named::Enter)]);
    assert_eq!(rig.count(), (3, Some(1)));
    rig.ui.drive(
        &mut rig.page,
        &[input::key(Key::Named(Named::Enter), Modifiers::SHIFT)],
    );
    assert_eq!(rig.count(), (3, Some(0)));
    rig.ui.drive(&mut rig.page, &[input::named(Named::Escape)]);
    assert!(!rig.viewer().is_find_open());
}

#[test]
fn find_in_the_dumps_marks_the_bytes() {
    let mut rig = Rig::new(&[(JSON, None)]);
    rig.show(BodyFormat::Hex);
    let task = rig.viewer().open_find();
    rig.run(task);
    // As text, and as the bytes of `"id"`.
    rig.query("items");
    assert_eq!(rig.count(), (1, Some(0)));
    assert!(rig.has_color(tokens::LIGHT.warning_soft));
    rig.query("22 69 64 22");
    assert_eq!(rig.count(), (2, Some(0)));
    rig.find(FindMessage::Next);
    assert_eq!(rig.count(), (2, Some(1)));
    rig.show(BodyFormat::Base64);
    rig.query("eyJpdGVtcyI6");
    assert_eq!(rig.count(), (1, Some(0)));
    assert!(rig.has_color(tokens::LIGHT.warning_soft));

    // An expression that is not valid in the text view is plain text here.
    rig.show(BodyFormat::Raw);
    rig.find(FindMessage::ToggleRegex);
    rig.query("[{");
    assert!(rig.viewer().find_status().error.is_some());
    rig.show(BodyFormat::Hex);
    assert_eq!(rig.viewer().find_status().error, None);
    assert_eq!(rig.count(), (1, Some(0)));
}

#[test]
fn text_in_another_charset_is_decoded_and_the_bytes_stay() {
    // "café" in ISO-8859-1, then in UTF-16 with a byte order mark.
    let latin: &[u8] = b"{\"name\":\"caf\xe9\"}";
    let wide: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain("caf\u{e9}".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let mut rig = Rig::new(&[
        (latin, Some("application/json; charset=ISO-8859-1")),
        (&wide, Some("text/plain")),
    ]);
    assert!(rig.all_text().contains("\"name\": \"caf\u{e9}\""));
    rig.show(BodyFormat::Raw);
    assert_eq!(rig.all_text(), "{\"name\":\"caf\u{e9}\"}");
    rig.show(BodyFormat::Hex);
    assert!(
        rig.all_text().contains("63 61 66 e9 22 7d"),
        "the bytes as received"
    );
    rig.page.tab = 1;
    rig.show(BodyFormat::Raw);
    assert_eq!(rig.all_text(), "caf\u{e9}");
}

#[test]
fn xml_is_formatted_and_folds() {
    let xml =
        b"<list><item id=\"1\"><name>a</name></item><item id=\"2\"><name>b</name></item></list>";
    let mut rig = Rig::new(&[(xml, Some("application/xml"))]);
    assert_eq!(rig.viewer().format(), BodyFormat::Xml);
    let text = rig.all_text();
    assert!(
        text.starts_with("<list>\n  <item id=\"1\">\n    <name>a</name>\n  </item>\n"),
        "{text}"
    );
    let document = rig.viewer().text().document();
    assert!(document.is_fold_header(1));
    assert_eq!(document.fold_end(1), Some(3));
    assert!(!document.is_fold_header(2));
    // The arrow in the gutter folds the first item.
    rig.click(34.0, 21.0 + 10.0);
    assert!(rig.viewer().text().is_folded(1));
    // Tag names have the keyword colour.
    assert!(rig.has_color(tokens::LIGHT.keyword));
}

#[test]
fn a_large_view_goes_to_a_file_that_nobody_finds() {
    let item = r#"{"id":1,"name":"abc"},"#;
    let body = format!("[{}{{}}]", item.repeat(400));
    let mut rig = Rig::with_limit(&[(body.as_bytes(), None)], 2_000);
    let document = rig.viewer().text().document();
    assert!(
        document.source().is_file(),
        "the formatted text is larger than the limit"
    );
    assert!(document.lines() > 1_000);
    let dir = rig.dir.clone();
    let files = || std::fs::read_dir(&dir).unwrap().count();
    // On Unix the file has no name, so a killed process leaves nothing.
    let named = usize::from(!cfg!(unix));
    assert_eq!(files(), named);
    drop(document);
    rig.show(BodyFormat::Raw);
    assert_eq!(files(), 0);
    rig.show(BodyFormat::Json);
    assert_eq!(files(), named);
    rig.page.viewers.clear();
    assert_eq!(files(), 0);
}

#[test]
fn jump_to_line_and_copy_with_its_limit() {
    let lines: String = (1..=3000).map(|n| format!("line {n}\n")).collect();
    let mut rig = Rig::new(&[(lines.as_bytes(), Some("text/plain"))]);
    assert_eq!(rig.viewer().format(), BodyFormat::Raw);
    rig.viewer().go_to_line(1500);
    rig.frame();
    assert_eq!(rig.viewer().text().top_line(), 1499);
    rig.viewer().go_to_line(u64::MAX);
    rig.frame();
    let position = rig.viewer().text().position();
    assert_eq!(position.lines, 3001);
    assert!(position.top_line > 2980 && position.top_line < 3001);
    rig.viewer().go_to_line(0);
    assert_eq!(rig.viewer().text().top_line(), 0);

    // Nothing selected: the button copies everything, into our own board.
    let (task, event) = rig.viewer().copy();
    assert_eq!(event, ViewerEvent::Nothing);
    rig.run(task);
    assert_eq!(rig.ui.clipboard.0.borrow().as_deref(), Some(lines.as_str()));
    rig.viewer().text_mut().select(5..11);
    let (task, _) = rig.viewer().copy();
    rig.run(task);
    assert_eq!(rig.ui.clipboard.0.borrow().as_deref(), Some("1\nline"));

    // More than the limit is not copied.
    let large = vec![b'x'; MAX_COPY as usize + 10];
    let mut rig = Rig::new(&[(&large, Some("text/plain"))]);
    *rig.ui.clipboard.0.borrow_mut() = None;
    let (task, event) = rig.viewer().copy();
    rig.run(task);
    assert_eq!(event, ViewerEvent::CopyTooLarge(MAX_COPY + 10));
    assert_eq!(*rig.ui.clipboard.0.borrow(), None);
}

#[test]
fn nothing_moves_from_one_tab_to_the_next() {
    let first: String = (1..=500).map(|n| format!("first {n}\n")).collect();
    let second: String = (1..=500).map(|n| format!("second {n}\n")).collect();
    let mut rig = Rig::new(&[
        (first.as_bytes(), Some("text/plain")),
        (second.as_bytes(), Some("text/plain")),
    ]);
    let page_down = || input::named(Named::PageDown);
    // Focus and scroll the first tab, and search in it.
    rig.click(300.0, 100.0);
    assert_eq!(rig.ui.drive(&mut rig.page, &[page_down()]).captured, [true]);
    let top = rig.viewer().text().top_line();
    assert!(top > 0);
    let task = rig.viewer().open_find();
    rig.run(task);
    rig.query("first 2");
    assert_eq!(rig.count().0, 111);

    rig.page.tab = 1;
    rig.frame();
    // The second tab has no focus, no find bar, no matches and its own place.
    assert_eq!(
        rig.ui.drive(&mut rig.page, &[page_down()]).captured,
        [false]
    );
    assert_eq!(rig.viewer().text().top_line(), 0);
    assert!(!rig.viewer().is_find_open());
    assert_eq!(rig.count(), (0, None));
    assert!(!rig.has_color(tokens::LIGHT.warning_soft));
    // Typing does not reach the find field of the first tab.
    rig.ui.drive(&mut rig.page, &[input::character('z')]);
    rig.page.tab = 0;
    rig.frame();
    assert_eq!(rig.count().0, 111);
    assert!(rig.viewer().is_find_open());
}

#[test]
fn both_themes_use_the_token_colours() {
    let mut rig = Rig::new(&[(JSON, Some("application/json"))]);
    for (theme, tokens) in [
        (theme::light(), &tokens::LIGHT),
        (theme::dark(), &tokens::DARK),
    ] {
        rig.page.theme = theme;
        rig.ui.background = tokens.panel;
        rig.frame();
        let near = |rig: &mut Rig, wanted: iced::Color| {
            let [r, g, b, _] = wanted.into_rgba8();
            rig.ui
                .colors(0.0, 0.0, 700.0, 252.0)
                .iter()
                .any(|(c, _)| c.iter().zip([r, g, b]).all(|(a, b)| a.abs_diff(b) <= 8))
        };
        for (name, wanted) in [
            ("background", tokens.panel),
            ("key", tokens.link),
            ("string", tokens.success),
            ("number", tokens.warning),
            ("line numbers", tokens.text_muted),
        ] {
            assert!(near(&mut rig, wanted), "{name} is not on screen");
        }
    }
}

#[test]
fn a_view_that_arrives_late_is_dropped() {
    let mut rig = Rig::new(&[(JSON, Some("application/json"))]);
    let first = rig.viewer().set_format(BodyFormat::Hex);
    let second = rig.viewer().set_format(BodyFormat::Raw);
    assert!(rig.viewer().is_loading());
    rig.run(second);
    assert!(!rig.viewer().is_loading());
    rig.run(first);
    assert_eq!(rig.viewer().format(), BodyFormat::Raw);
    assert_eq!(rig.all_text().as_bytes(), JSON);
}

#[test]
fn messages_and_state_do_not_print_the_body() {
    use api_editor::view::Copied;
    let mut rig = Rig::new(&[(b"{\"token\":\"hunter2\"}", Some("application/json"))]);
    let task = rig.viewer().open_find();
    rig.run(task);
    rig.query("hunter2");
    assert_eq!(rig.count(), (1, Some(0)));
    rig.viewer().text_mut().select_all();
    let copied = rig.viewer().text().copy();
    assert!(matches!(&copied, Copied::Text(text) if text.contains("hunter2")));
    let shown = [
        format!("{copied:?}"),
        format!(
            "{:?}",
            ViewerMessage::Find(FindMessage::Edit(Action::Insert("hunter2".into())))
        ),
        format!("{:?}", rig.viewer().text()),
        format!("{:?}", rig.viewer().text().document()),
        format!("{:?}", rig.viewer().body()),
        format!("{:?}", rig.viewer().text().document().slice(0, 0..40)),
    ];
    for text in shown {
        assert!(
            !text.contains("hunter2") && !text.contains("token"),
            "{text}"
        );
    }
}

// Defects found by the breaker.

#[test]
fn a_search_that_was_overtaken_by_a_newer_one_changes_nothing() {
    for old_first in [true, false] {
        let mut rig = Rig::new(&[(JSON, Some("application/json"))]);
        let task = rig.viewer().open_find();
        rig.run(task);
        // Three times "cat", twice "id". Typed faster than the search runs.
        let old = rig.start_query("cat");
        let new = rig.start_query("id");
        let (first, second) = if old_first { (old, new) } else { (new, old) };
        rig.ui.wait(&mut rig.page, first);
        if old_first {
            let status = rig.viewer().find_status().clone();
            assert!(status.searching, "the newer search is not done");
            assert_eq!((status.matches, status.error), (0, None));
        }
        rig.ui.wait(&mut rig.page, second);
        rig.frame();
        assert_eq!(rig.count(), (2, Some(0)), "old first: {old_first}");
        assert_eq!(rig.viewer().find_status().error, None);
        assert_eq!(rig.viewer().find_status().label(true), "1 of 2");
    }
}

/// More than the first part that a viewer shows at once.
fn long_text() -> String {
    (1..=60_000).map(|n| format!("line number {n}\n")).collect()
}

#[test]
fn copying_while_the_text_is_read_waits_for_all_of_it() {
    let text = long_text();
    // The copy button.
    let (mut rig, loading) = Rig::loading(text.as_bytes(), Some("text/plain"));
    assert!(rig.viewer().is_loading());
    let (task, event) = rig.viewer().copy();
    assert_eq!(event, ViewerEvent::Nothing);
    rig.run(task);
    assert_eq!(rig.board_len(), None, "only the start is there");
    rig.ui.wait(&mut rig.page, loading);
    assert!(rig.board() == Some(text.clone()), "the text is cut");

    // The keys: everything is selected before the rest arrives.
    let (mut rig, loading) = Rig::loading(text.as_bytes(), Some("text/plain"));
    rig.click(300.0, 100.0);
    rig.ui.drive(&mut rig.page, &[input::command('a')]);
    rig.ui.drive(&mut rig.page, &[input::command('c')]);
    assert_eq!(rig.board_len(), None, "only the start is there");
    rig.ui.wait(&mut rig.page, loading);
    assert!(rig.board() == Some(text.clone()), "the text is cut");
    *rig.ui.clipboard.0.borrow_mut() = None;
    rig.ui.drive(&mut rig.page, &[input::command('c')]);
    assert!(rig.board() == Some(text.clone()), "the selection is cut");

    // A part that is there is copied at once.
    let (mut rig, _loading) = Rig::loading(text.as_bytes(), Some("text/plain"));
    rig.viewer().text_mut().select(0..11);
    let (task, _) = rig.viewer().copy();
    rig.run(task);
    assert_eq!(rig.board().as_deref(), Some("line number"));
}

#[test]
fn a_copy_that_waits_belongs_to_the_format_it_was_asked_for() {
    let text = long_text();
    let (mut rig, loading) = Rig::loading(text.as_bytes(), Some("text/plain"));
    drop(rig.viewer().copy());
    rig.show(BodyFormat::Hex);
    rig.ui.wait(&mut rig.page, loading);
    assert_eq!(rig.board_len(), None);
}

#[test]
fn a_line_asked_for_while_the_text_is_read_is_shown_when_it_is_there() {
    let text = long_text();
    let (mut rig, loading) = Rig::loading(text.as_bytes(), Some("text/plain"));
    rig.viewer().go_to_line(50_000);
    rig.frame();
    rig.ui.wait(&mut rig.page, loading);
    rig.frame();
    assert_eq!(rig.viewer().text().top_line(), 49_999);

    // The same for a text that is formatted: the number means the new text.
    let json = format!("[{}0]", "1,".repeat(300_000));
    let (mut rig, loading) = Rig::loading(json.as_bytes(), Some("application/json"));
    rig.viewer().go_to_line(200_000);
    rig.frame();
    rig.ui.wait(&mut rig.page, loading);
    rig.frame();
    assert_eq!(rig.viewer().text().top_line(), 199_999);
}

#[test]
fn the_find_bar_does_not_answer_before_the_text_is_there() {
    let text = format!("{}needle", long_text());
    let (mut rig, loading) = Rig::loading(text.as_bytes(), Some("text/plain"));
    let task = rig.viewer().open_find();
    rig.run(task);
    rig.query("needle");
    assert_eq!(rig.viewer().find_status().label(true), "Searching");
    rig.ui.wait(&mut rig.page, loading);
    assert_eq!(rig.viewer().find_status().label(true), "1 of 1");
    // The same when another format is chosen while the bar is open.
    let task = rig.viewer().set_format(BodyFormat::JavaScript);
    assert_eq!(rig.viewer().find_status().label(true), "Searching");
    rig.run(task);
    assert_eq!(rig.viewer().find_status().label(true), "1 of 1");
}

#[test]
fn a_click_on_the_find_bar_stays_there() {
    let text = "word ".repeat(400);
    let mut rig = Rig::new(&[(text.as_bytes(), Some("text/plain"))]);
    let task = rig.viewer().open_find();
    rig.run(task);
    rig.query("word");
    rig.viewer().text_mut().select(0..4);
    rig.frame();
    // Every place of the bar, also between its buttons and on the count. It
    // is at the top right, 8 px from the top and 20 px from the right.
    let mut y = 10.0;
    while y < 42.0 {
        let mut x = 676.0;
        while x > 450.0 {
            rig.click(x, y);
            assert_eq!(
                rig.viewer().text().selected_range(),
                Some(0..4),
                "a click at {x}, {y} went through the bar"
            );
            if !rig.viewer().is_find_open() {
                let task = rig.viewer().open_find();
                rig.run(task);
                rig.viewer().text_mut().select(0..4);
                rig.query("word");
            }
            x -= 6.0;
        }
        y += 7.0;
    }
}

#[test]
fn closing_the_find_bar_gives_the_keyboard_back_to_the_text() {
    let text = long_text();
    let mut rig = Rig::new(&[(text.as_bytes(), Some("text/plain"))]);
    assert!(!rig.text_has_keys());
    let task = rig.viewer().open_find();
    rig.run(task);
    assert!(!rig.text_has_keys(), "the field has the keyboard");
    rig.ui.drive(&mut rig.page, &[input::named(Named::Escape)]);
    assert!(!rig.viewer().is_find_open());
    assert!(rig.text_has_keys());
}

#[test]
fn the_first_format_comes_from_the_header_and_then_from_the_content() {
    let json: &[u8] = b" {\"a\": [1]}";
    let html: &[u8] = b"<!DOCTYPE html><html><body>x</body></html>";
    let xml: &[u8] = b"<?xml version=\"1.0\"?><a><b>1</b></a>";
    for (bytes, content_type, expected) in [
        (
            json,
            Some("application/json; charset=utf-8"),
            BodyFormat::Json,
        ),
        (json, Some("application/problem+json"), BodyFormat::Json),
        (xml, Some("application/xml"), BodyFormat::Xml),
        (html, Some("text/html"), BodyFormat::Html),
        (
            b"let a = 1",
            Some("text/javascript"),
            BodyFormat::JavaScript,
        ),
        // The header wins over the content.
        (json, Some("text/html"), BodyFormat::Html),
        (html, Some("application/json"), BodyFormat::Json),
        // No header, or one that says nothing.
        (json, None, BodyFormat::Json),
        (xml, None, BodyFormat::Xml),
        (html, None, BodyFormat::Html),
        (json, Some("application/octet-stream"), BodyFormat::Json),
        (b"just words", None, BodyFormat::Raw),
        (b"\x00\x01\x02\xff", None, BodyFormat::Hex),
        (b"", None, BodyFormat::Raw),
    ] {
        let mut rig = Rig::new(&[(bytes, content_type)]);
        assert_eq!(rig.viewer().format(), expected, "{content_type:?}");
        assert!(!rig.viewer().is_loading());
    }
}

#[test]
fn without_a_place_for_the_formatted_text_all_of_it_is_shown_as_received() {
    let mut rig = Rig::with_limit(&[], 1_000);
    let options = ViewOptions {
        memory_limit: 1_000,
        ..ViewOptions::new(rig.dir.join("not there"))
    };
    let json = format!("[{}0]", "1,".repeat(300_000));
    let body = Body::new(Source::from_bytes(json.as_bytes()), None);
    let (viewer, task) = Viewer::new(body, options);
    rig.page.viewers.push(viewer);
    rig.run(task);
    assert_eq!(rig.viewer().format(), BodyFormat::Json);
    assert!(rig.all_text() == json, "more than the start of the text");
    let note = rig.viewer().note().unwrap_or_default().to_owned();
    assert!(note.starts_with("Shown as received: Could not"), "{note}");
    assert!(!note.contains("not there"), "{note}");
}

/// FR-RES-04, on the thread that draws the window.
#[test]
fn searching_ten_megabytes_does_not_hold_up_the_window() {
    let mut json = String::from("[");
    while json.len() < 10_000_000 {
        json.push_str("{\"id\":12345,\"name\":\"harbor and copper\",\"tags\":[\"x\",\"y\"]},");
    }
    json.push_str("0]");
    let mut rig = Rig::new(&[(json.as_bytes(), Some("application/json"))]);
    let task = rig.viewer().open_find();
    rig.run(task);
    let mut worst = std::time::Duration::ZERO;
    for query in ["h", "ha", "harbor", "\"", "nothing at all", "12345"] {
        let start = std::time::Instant::now();
        let task = rig.start_query(query);
        rig.frame();
        worst = worst.max(start.elapsed());
        assert!(rig.viewer().find_status().searching);
        // The job runs on its own thread, and only its end is handled here.
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        while let Some(action) = iced::futures::executor::block_on(stream.next()) {
            let iced_runtime::Action::Output(message) = action else {
                continue;
            };
            let start = std::time::Instant::now();
            drop(rig.page.update(message));
            rig.frame();
            worst = worst.max(start.elapsed());
        }
        assert!(!rig.viewer().find_status().searching, "{query}");
        for step in [
            FindMessage::Next,
            FindMessage::Previous,
            FindMessage::Previous,
        ] {
            let start = std::time::Instant::now();
            rig.find(step);
            worst = worst.max(start.elapsed());
        }
    }
    assert_eq!(rig.count().0, 100_000);
    println!("worst step on the UI thread: {worst:?}");
    // A few milliseconds in practice. The machine can be busy.
    assert!(worst.as_millis() < 250, "{worst:?}");
}

/// A body that tells when nobody holds it any more.
struct Watched(Vec<u8>, std::sync::mpsc::Sender<()>);

impl AsRef<[u8]> for Watched {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        let _ = self.1.send(());
    }
}

#[test]
fn closing_a_tab_or_changing_the_query_ends_the_search_that_runs() {
    let (dropped, waits) = std::sync::mpsc::channel();
    let wait = std::time::Duration::from_secs(5);
    let mut rig = Rig::new(&[]);
    let source = Source::from_shared(Watched(vec![b'a'; 900_000], dropped));
    let options = ViewOptions::new(rig.dir.clone());
    let (viewer, task) = Viewer::new(Body::new(source, None), options);
    rig.page.viewers.push(viewer);
    rig.run(task);
    let task = rig.viewer().open_find();
    rig.run(task);
    rig.find(FindMessage::ToggleRegex);
    // Reads the whole text for every one of the 900,000 letters: hours.
    let mut slow = rig.start_query("(?s:.)*z|a");
    assert!(rig.viewer().find_status().searching);
    // The next query does not wait for it, and ends it.
    for _ in 0..2 {
        let start = std::time::Instant::now();
        rig.query("nothing");
        assert_eq!(rig.count(), (0, None));
        rig.ui.wait(&mut rig.page, slow);
        assert!(start.elapsed() < wait);
        slow = rig.start_query("(?s:.)*z|a");
    }
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(waits.try_recv().is_err(), "the search still reads the body");
    rig.page.viewers.clear();
    waits.recv_timeout(wait).unwrap();
    drop(slow);
}

fn filter(rig: &mut Rig, message: FilterMessage) {
    let tab = rig.page.tab;
    let task = rig.page.update((tab, ViewerMessage::Filter(message)));
    rig.ui.wait(&mut rig.page, task);
    rig.frame();
}

fn type_filter(rig: &mut Rig, text: &str) {
    filter(rig, FilterMessage::Edit(Action::SelectAll));
    filter(rig, FilterMessage::Edit(Action::Insert(text.to_owned())));
}

#[test]
fn a_filter_shows_a_part_of_the_body_until_it_is_closed() {
    let body = br#"{"items": [{"id": 1, "name": "cat"}, {"id": 2, "name": "dog"}]}"#;
    let mut rig = Rig::new(&[(body, Some("application/json"))]);
    let whole = rig.all_text();
    let task = rig.viewer().open_filter();
    rig.run(task);
    assert!(rig.viewer().is_filter_open() && !rig.viewer().is_filtered());
    // The field has the focus.
    let driven = rig.ui.drive(&mut rig.page, &[input::character('$')]);
    assert_eq!(driven.captured, [true]);
    assert_eq!(rig.viewer().filter_text(), Some("$"));

    type_filter(&mut rig, "$.items[*].name");
    assert_eq!(rig.all_text(), "[\n  \"cat\",\n  \"dog\"\n]");
    assert!(rig.viewer().is_filtered());
    // Find looks at what is shown.
    let task = rig.viewer().open_find();
    rig.run(task);
    rig.query("id");
    assert_eq!(rig.count(), (0, None));
    rig.query("dog");
    assert_eq!(rig.count(), (1, Some(0)));
    // The text on the screen is copied, and not the body.
    let _ = rig.viewer().close_find();
    let (task, _) = rig.viewer().copy();
    rig.run(task);
    assert_eq!(rig.board().as_deref(), Some("[\n  \"cat\",\n  \"dog\"\n]"));

    // A mistake is marked, and the last result stays.
    let danger = theme::tokens(&rig.page.theme).danger;
    assert!(!rig.has_color(danger));
    type_filter(&mut rig, "$.items[");
    assert!(rig.has_color(danger));
    assert_eq!(rig.all_text(), "[\n  \"cat\",\n  \"dog\"\n]");

    // An empty field filters nothing.
    type_filter(&mut rig, " ");
    assert_eq!(rig.all_text(), whole);
    assert!(rig.viewer().is_filter_open() && !rig.viewer().is_filtered());

    type_filter(&mut rig, "$.nothing");
    assert_eq!(rig.all_text(), "[]");
    rig.ui.drive(&mut rig.page, &[input::named(Named::Escape)]);
    let task = rig.viewer().close_filter();
    rig.run(task);
    assert!(!rig.viewer().is_filter_open());
    assert_eq!(rig.all_text(), whole);
}

#[test]
fn a_filter_belongs_to_the_json_view() {
    let mut rig = Rig::new(&[(b"{\"a\": [1, 2]}", Some("application/json"))]);
    let task = rig.viewer().set_filter("$.a[1]");
    rig.run(task);
    assert_eq!(rig.all_text(), "[\n  2\n]");
    rig.show(BodyFormat::Raw);
    assert!(!rig.viewer().can_filter() && !rig.viewer().is_filter_open());
    assert_eq!(rig.all_text(), "{\"a\": [1, 2]}");
    rig.show(BodyFormat::Json);
    assert_eq!(rig.all_text(), "[\n  2\n]");
    // More of the body has arrived.
    let more = Body::new(
        Source::from_bytes(b"{\"a\": [1, 3]}"),
        Some("application/json"),
    );
    let task = rig.viewer().set_body(more);
    rig.run(task);
    assert_eq!(rig.all_text(), "[\n  3\n]");
    // What is not JSON says so, next to the text of before.
    let broken = Body::new(Source::from_bytes(b"{\"a\": "), Some("application/json"));
    let task = rig.viewer().set_body(broken);
    rig.run(task);
    let danger = theme::tokens(&rig.page.theme).danger;
    assert!(rig.has_color(danger));
}

#[test]
fn only_the_last_filter_counts() {
    let mut rig = Rig::new(&[(b"{\"a\": 1, \"b\": 2}", Some("application/json"))]);
    let first = rig.viewer().set_filter("$.a");
    let second = rig.viewer().set_filter("$.b");
    rig.run(second);
    rig.run(first);
    assert_eq!(rig.all_text(), "[\n  2\n]");
}
