//! Behaviour of the viewer, driven with real iced events and no window.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

mod support;

use api_editor::text::{
    Body, BodyFormat, Cancel, Document, Language, Matcher, Query, Source, ViewOptions, open, search,
};
use api_editor::view::{BigText, BigTextView, Copied, Event as ViewEvent, Style};
use api_ui_kit::tokens;
use iced::advanced::widget::operation;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::{Element, Event, Size, mouse};
use support::headless::{Frame, Headless, load_font};

const CELL: f32 = 7.2;
const ROW: f32 = 21.0;

struct Rig {
    ui: Headless,
    text: BigText,
    style: Style,
    own_clipboard: bool,
}

impl Rig {
    fn new(content: &str, syntax: Option<Language>) -> Self {
        let source = Source::from_vec(content.as_bytes().to_vec());
        Self::with(Document::open(source, syntax, &Cancel::new()).unwrap())
    }

    fn pretty(content: &str) -> Self {
        Self::shown(content.as_bytes(), None, BodyFormat::Json)
    }

    /// The view of a body in one of the formats of the response panel.
    fn shown(content: &[u8], content_type: Option<&str>, format: BodyFormat) -> Self {
        let body = Body::new(Source::from_bytes(content), content_type);
        let options = ViewOptions {
            indent: 2,
            ..ViewOptions::new(std::env::temp_dir())
        };
        Self::with(
            open(&body, format, &options, &Cancel::new())
                .unwrap()
                .document,
        )
    }

    fn with(document: Document) -> Self {
        let font = load_font();
        let ui = Headless::new(Size::new(600.0, 210.0), 1.0, "tiny-skia", font).unwrap();
        let style = Style::new(&tokens::LIGHT);
        let mut rig = Self {
            ui,
            text: BigText::new(Arc::new(document)),
            style,
            own_clipboard: false,
        };
        rig.send(&[]);
        rig
    }

    fn send(&mut self, events: &[Event]) -> Frame<ViewEvent> {
        let mut view = BigTextView::new(&self.text, self.style).id("view");
        if self.own_clipboard {
            view = view.on_event(|e| e);
        }
        let element: Element<'_, ViewEvent> = view.into();
        self.ui.frame(element, events)
    }

    /// Left edge of a column, given three or fewer digits of line numbers.
    fn x(column: f32) -> f32 {
        (3.0 * CELL).ceil() + 30.0 + column * CELL
    }

    fn press(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
        self.send(&[Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))]);
    }

    fn drag(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
        let position = iced::Point::new(x, y);
        self.send(&[Event::Mouse(mouse::Event::CursorMoved { position })]);
    }

    fn release(&mut self) {
        self.send(&[Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        ))]);
    }

    fn wheel(&mut self, x: f32, y: f32) {
        self.ui.point(200.0, 50.0);
        let delta = mouse::ScrollDelta::Pixels { x, y };
        self.send(&[Event::Mouse(mouse::Event::WheelScrolled { delta })]);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        self.send(&[press(key, modifiers)]).captured[0]
    }

    fn copied(&mut self) -> Option<String> {
        *self.ui.clipboard.0.borrow_mut() = None;
        assert!(self.key(Key::Character("c".into()), Modifiers::COMMAND));
        self.ui.clipboard.0.borrow().clone()
    }
}

fn press(key: Key, modifiers: Modifiers) -> Event {
    let code = match key.as_ref() {
        Key::Character("a") => key::Code::KeyA,
        Key::Character("c") => key::Code::KeyC,
        _ => key::Code::F20,
    };
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: key::Physical::Code(code),
        location: Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    })
}

fn numbered(lines: usize) -> String {
    (1..=lines).map(|n| format!("line {n} of text\n")).collect()
}

#[test]
fn dragging_selects_and_copies_exact_text() {
    let mut rig = Rig::new("first line\nsecond 東京都 line\nthird\n", None);
    rig.press(Rig::x(6.0), 10.0);
    rig.drag(Rig::x(13.2), ROW + 10.0);
    rig.release();
    assert_eq!(rig.copied().as_deref(), Some("line\nsecond 東京都"));
    // Clicking elsewhere clears it.
    rig.press(Rig::x(1.0), 10.0);
    rig.release();
    assert_eq!(rig.text.selected_range(), None);
}

#[test]
fn copied_text_is_the_original_and_not_what_is_drawn() {
    let raw = "a\tb\u{0}c\u{1f642}d";
    let mut rig = Rig::new(raw, None);
    rig.press(100.0, 10.0);
    rig.release();
    assert!(rig.key(Key::Character("a".into()), Modifiers::COMMAND));
    assert_eq!(rig.copied().as_deref(), Some(raw));
}

#[test]
fn double_and_triple_click() {
    let mut rig = Rig::new("alpha beta_2 gamma\nnext\n", None);
    let at = Rig::x(7.0);
    rig.press(at, 10.0);
    rig.release();
    rig.press(at, 10.0);
    rig.release();
    assert_eq!(rig.copied().as_deref(), Some("beta_2"));
    rig.press(at, 10.0);
    rig.release();
    assert_eq!(rig.copied().as_deref(), Some("alpha beta_2 gamma\n"));
}

#[test]
fn shift_click_extends() {
    let mut rig = Rig::new("0123456789", None);
    rig.press(Rig::x(2.0), 10.0);
    rig.release();
    rig.send(&[Event::Keyboard(keyboard::Event::ModifiersChanged(
        Modifiers::SHIFT,
    ))]);
    rig.press(Rig::x(6.0), 10.0);
    rig.release();
    assert_eq!(rig.copied().as_deref(), Some("2345"));
}

#[test]
fn the_wheel_scrolls_and_stops_at_both_ends() {
    let mut rig = Rig::new(&numbered(500), None);
    rig.wheel(0.0, -ROW * 30.0);
    assert_eq!(rig.text.top_line(), 30);
    rig.wheel(0.0, 1e6);
    assert_eq!(rig.text.top_line(), 0);
    rig.wheel(0.0, -1e9);
    // 501 lines, counting the empty last one; ten fit.
    assert_eq!(rig.text.top_line(), 491);
}

#[test]
fn keys_scroll_only_with_focus_and_shortcuts_pass_through() {
    let mut rig = Rig::new(&numbered(500), None);
    let down = Key::Named(key::Named::PageDown);
    assert!(!rig.key(down.clone(), Modifiers::empty()));
    rig.press(200.0, 50.0);
    rig.release();
    assert!(rig.key(down, Modifiers::empty()));
    assert_eq!(rig.text.top_line(), 9);
    assert!(rig.key(Key::Named(key::Named::End), Modifiers::empty()));
    assert_eq!(rig.text.top_line(), 491);
    for letter in ["f", "k", "s", "w", "z", "v"] {
        assert!(
            !rig.key(Key::Character(letter.into()), Modifiers::COMMAND),
            "{letter}"
        );
    }
    assert!(!rig.key(Key::Named(key::Named::Enter), Modifiers::COMMAND));
    assert!(!rig.key(Key::Named(key::Named::F6), Modifiers::empty()));
    assert!(!rig.key(Key::Named(key::Named::Tab), Modifiers::empty()));
}

#[test]
fn focus_moves_with_iced_operations() {
    let text = Rig::new("abc", None).text;
    let font = load_font();
    let mut ui = Headless::new(Size::new(300.0, 100.0), 1.0, "tiny-skia", font).unwrap();
    let style = Style::new(&tokens::LIGHT);
    let view = || -> Element<'_, ()> { BigTextView::new(&text, style).id("view").into() };
    ui.frame(view(), &[]);
    let end = press(Key::Named(key::Named::End), Modifiers::empty());
    assert!(!ui.frame(view(), std::slice::from_ref(&end)).captured[0]);
    ui.operate(
        view(),
        &mut operation::focusable::focus::<()>("view".into()),
    );
    assert!(ui.frame(view(), &[end]).captured[0]);
}

#[test]
fn folding_hides_lines_and_copy_keeps_them() {
    let mut rig = Rig::pretty(r#"{"a":[1,2,3],"b":{"c":true},"d":0}"#);
    // Line 2 is `"a": [`. Its arrow is in the gutter.
    rig.press(Rig::x(-1.8), ROW + 10.0);
    rig.release();
    assert!(rig.text.is_folded(1));
    rig.press(Rig::x(0.0), ROW + 10.0);
    rig.drag(500.0, ROW * 2.0 + 10.0);
    rig.release();
    let expected = "  \"a\": [\n    1,\n    2,\n    3\n  ],\n  \"b\": {";
    assert_eq!(rig.copied().as_deref(), Some(expected));
    rig.press(Rig::x(-1.8), ROW + 10.0);
    rig.release();
    assert!(!rig.text.is_folded(1));
}

#[test]
fn a_match_inside_a_fold_is_opened_and_shown() {
    let items: Vec<String> = (0..300).map(|n| format!("{{\"id\":{n}}}")).collect();
    let mut rig = Rig::pretty(&format!("{{\"items\":[{}],\"end\":1}}", items.join(",")));
    rig.text.toggle_fold(1);
    rig.send(&[]);
    let query = Query {
        text: "\"id\": 250".into(),
        ..Query::default()
    };
    let matcher = Matcher::new(&query).unwrap();
    let mut found = Vec::new();
    search(&rig.text.document(), &matcher, &Cancel::new(), |batch| {
        found.extend(batch)
    })
    .unwrap();
    assert_eq!(found.len(), 1);
    rig.text.add_matches(found.clone());
    rig.text.go_to_match(true);
    assert!(!rig.text.is_folded(1));
    let document = rig.text.document();
    let line = document.line_at(found[0].start);
    let top = rig.text.top_line();
    assert!((top..top + 9).contains(&line), "{line} from {top}");
    rig.send(&[]);
    // The match colour is on screen.
    let colors = rig.ui.colors(0.0, 0.0, 600.0, 200.0);
    assert!(
        colors.iter().any(|(c, _)| *c == [0xfa, 0xef, 0xd9]),
        "{colors:?}"
    );
}

#[test]
fn wrapping_cuts_long_lines_and_selects_across_rows() {
    let text: String = ('a'..='z').cycle().take(1000).collect();
    let mut rig = Rig::new(&text, None);
    rig.text.set_wrap(true);
    rig.send(&[]);
    // 600 - 52 gutter - 8 padding - 12 bar = 528 px, or 73 columns.
    rig.press(Rig::x(3.0), 10.0);
    rig.drag(Rig::x(5.0), ROW + 10.0);
    rig.release();
    assert_eq!(rig.text.selected_range(), Some(3..73 + 5));
}

#[test]
fn a_long_line_scrolls_sideways_without_wrapping() {
    let text: String = (0..100_000).map(|n| format!("{n:09} ")).collect();
    let mut rig = Rig::new(&text, None);
    rig.text.scroll_to_column(500_000);
    rig.send(&[]);
    rig.press(Rig::x(0.0), 10.0);
    rig.drag(Rig::x(9.0), 10.0);
    rig.release();
    assert_eq!(rig.copied().as_deref(), Some("000050000"));
    rig.wheel(-CELL * 10.0, 0.0);
    let left = rig.text.scroll_left();
    let expected = 500_010.0 * f64::from(CELL);
    assert!((left - expected).abs() < 1.0, "{left} {expected}");
}

#[test]
fn a_line_scrolled_sideways_does_not_show_under_the_line_numbers() {
    // Full blocks: where one is drawn, every pixel has the text colour.
    let text = "\u{2588}".repeat(5_000);
    let mut rig = Rig::new(&text, None);
    rig.text.scroll_to_column(2_000);
    rig.send(&[]);
    let ink = tokens::LIGHT.text.into_rgba8();
    let has_ink = |rig: &mut Rig, x: f32, width: f32| {
        rig.ui
            .colors(x, 0.0, width, 21.0)
            .iter()
            .any(|(c, _)| *c == [ink[0], ink[1], ink[2]])
    };
    assert!(
        has_ink(&mut rig, Rig::x(1.0), 100.0),
        "the text is on screen"
    );
    // Left of the line number, which is right-aligned in the gutter.
    assert!(!has_ink(&mut rig, 0.0, 12.0), "text under the gutter");
}

#[test]
fn dragging_past_the_edge_scrolls() {
    let mut rig = Rig::new(&numbered(500), None);
    rig.press(100.0, 50.0);
    rig.drag(100.0, 400.0);
    for _ in 0..20 {
        rig.send(&[]);
    }
    assert!(rig.text.top_line() > 10);
    rig.release();
    let top = rig.text.top_line();
    rig.send(&[]);
    assert_eq!(rig.text.top_line(), top);
}

#[test]
fn the_scroll_bar_reaches_the_end() {
    let mut rig = Rig::new(&numbered(5000), None);
    rig.press(594.0, 5.0);
    rig.drag(594.0, 500.0);
    rig.release();
    assert_eq!(rig.text.top_line(), 4991);
}

#[test]
fn the_application_can_take_over_copying() {
    let mut rig = Rig::new("hello", None);
    rig.own_clipboard = true;
    rig.press(100.0, 10.0);
    rig.release();
    rig.text.select_all();
    let frame = rig.send(&[press(Key::Character("c".into()), Modifiers::COMMAND)]);
    // The message does not carry the text.
    assert_eq!(frame.messages, [ViewEvent::Copy]);
    assert_eq!(rig.text.copy(), Copied::Text("hello".into()));
    assert_eq!(*rig.ui.clipboard.0.borrow(), None);
}

#[test]
fn position_and_selection_survive_the_full_document() {
    let content = numbered(50_000);
    let source = Source::from_vec(content.into_bytes());
    let preview = Document::preview(source.clone(), None);
    let mut rig = Rig::with(preview);
    rig.wheel(0.0, -ROW * 100.0);
    rig.text.select(5..50);
    let full = Document::open(source, None, &Cancel::new()).unwrap();
    rig.text.complete(Arc::new(full));
    rig.send(&[]);
    assert_eq!(rig.text.top_line(), 100);
    assert_eq!(rig.text.selected_range(), Some(5..50));
}

#[test]
fn empty_and_broken_text_do_not_panic() {
    for text in ["", "\n", "\r\n", "{", "\u{202e}\u{200b}"] {
        let mut rig = Rig::new(text, Some(Language::Json));
        rig.press(200.0, 100.0);
        rig.drag(0.0, 0.0);
        rig.wheel(5.0, -5.0);
        rig.text.set_wrap(true);
        rig.send(&[]);
        rig.ui.resize(Size::new(1.0, 1.0));
        rig.send(&[]);
    }
    let source = Source::from_vec(vec![0xff, 0xfe, b'"', 0xe6, 0x9d, b'\n', 0x80]);
    let mut rig = Rig::with(Document::open(source, Some(Language::Json), &Cancel::new()).unwrap());
    rig.press(200.0, 10.0);
    rig.drag(500.0, 100.0);
    assert!(rig.copied().is_some());
}

// Defects found by the breaker.

#[test]
fn characters_without_width_do_not_make_a_row_endless() {
    // One line of 4 MB that fits into one column.
    let marks = format!("a{}b", "\u{301}".repeat(2_000_000));
    let spaces = "\u{200b}".repeat(1_400_000);
    for text in [&marks, &spaces] {
        for wrap in [false, true] {
            let mut rig = Rig::new(text, None);
            rig.text.set_wrap(wrap);
            rig.send(&[]);
            rig.press(300.0, 10.0);
            rig.release();
            rig.wheel(-500.0, -500.0);
            let bytes = rig.text.cached_bytes();
            assert!(bytes < 200_000, "wrap {wrap}: {bytes} bytes were shaped");
        }
    }
    // Many of them behind each letter, as in Thai or Hindi, are still drawn
    // up to the edge of the window.
    let text = "\u{e01}\u{e31}\u{e49}".repeat(2_000);
    let rig = Rig::new(&text, None);
    let seen = rig.text.cached_bytes();
    // 73 columns of 9 bytes are visible.
    assert!(seen >= 73 * 8, "{seen}");
}

#[test]
fn a_folded_line_shows_only_the_start_of_a_long_closing_line() {
    let name = "n".repeat(3_000_000);
    let xml = format!("<r><{name}><b>1</b></{name}><c/></r>");
    let mut rig = Rig::shown(xml.as_bytes(), Some("application/xml"), BodyFormat::Xml);
    assert!(rig.text.document().is_fold_header(1));
    rig.text.toggle_fold(1);
    rig.send(&[]);
    assert!(rig.text.is_folded(1));
    let bytes = rig.text.cached_bytes();
    assert!(bytes < 20_000, "{bytes} bytes were shaped");

    // The bracket is found behind a long indentation.
    let deep = format!("{}{{\"a\":1}}{}", "[".repeat(3_000), "]".repeat(3_000));
    let mut rig = Rig::pretty(&deep);
    let header = 3_000;
    assert!(rig.text.document().is_fold_header(header));
    rig.text.go_to_line(header + 1);
    rig.text.scroll_to_column(6_000);
    rig.send(&[]);
    let open = rig.text.cached_bytes();
    rig.text.toggle_fold(header);
    rig.send(&[]);
    assert!(rig.text.is_folded(header));
    assert!(open < 100_000 && rig.text.cached_bytes() < 100_000);
}

#[test]
fn swapping_two_folds_of_one_size_moves_the_end_of_the_text() {
    // Both arrays have the same number of lines, but the lines of the second
    // one take many rows when they are wrapped. The top of the text is far
    // away from them.
    let long = format!("\"{}\"", "wide ".repeat(200));
    let fill = "0,".repeat(30_000);
    let json = format!("{{\"fill\":[{fill}0],\"a\":[1,2,3],\"b\":[{long},{long},{long}],\"c\":0}}");
    let shown = |rig: &mut Rig| {
        rig.text.scroll_to_ratio(1.0);
        rig.send(&[]);
        rig.text.top_line()
    };
    let mut rig = Rig::pretty(&json);
    let document = rig.text.document();
    let headers: Vec<u64> = (2..document.lines())
        .filter(|line| document.is_fold_header(*line))
        .collect();
    let [first, second] = headers[..] else {
        panic!("{headers:?}");
    };
    rig.text.set_wrap(true);
    rig.text.toggle_fold(second);
    rig.send(&[]);
    let expected = shown(&mut rig);

    let mut rig = Rig::pretty(&json);
    rig.text.set_wrap(true);
    rig.text.toggle_fold(first);
    rig.send(&[]);
    assert_ne!(shown(&mut rig), expected);
    rig.text.scroll_to_ratio(0.0);
    // Now the first array is shown and the second one is not.
    rig.text.toggle_fold(first);
    rig.text.toggle_fold(second);
    assert_eq!(shown(&mut rig), expected);
}

#[test]
fn the_focus_is_known_outside_and_its_ring_is_for_the_keyboard() {
    use api_ui_kit::widget::text_focus::text_has_focus;
    let mut rig = Rig::new(&numbered(50), None);
    let ring = tokens::LIGHT.link.into_rgba8();
    let has_ring = |rig: &mut Rig| {
        rig.ui
            .colors(0.0, 60.0, 2.0, 60.0)
            .iter()
            .any(|(c, _)| *c == [ring[0], ring[1], ring[2]])
    };
    assert!(!rig.text.is_focused() && !text_has_focus());
    rig.press(300.0, 50.0);
    rig.release();
    // Copy in the Edit menu needs to know this.
    assert!(rig.text.is_focused() && text_has_focus());
    assert!(!has_ring(&mut rig), "a mouse click shows no ring");
    rig.key(Key::Named(key::Named::ArrowDown), Modifiers::empty());
    assert!(has_ring(&mut rig), "the keyboard does");

    // Another text in the same place, as when the tab changes.
    let source = Source::from_bytes(b"other");
    let other = Document::open(source, None, &Cancel::new()).unwrap();
    let first = std::mem::replace(&mut rig.text, BigText::new(Arc::new(other)));
    rig.send(&[]);
    assert!(!first.is_focused() && !rig.text.is_focused() && !text_has_focus());

    let view: Element<'_, ViewEvent> = BigTextView::new(&rig.text, rig.style).id("view").into();
    rig.ui
        .operate(view, &mut operation::focusable::focus::<()>("view".into()));
    rig.send(&[]);
    assert!(rig.text.is_focused() && text_has_focus());
    assert!(
        has_ring(&mut rig),
        "focus from code comes from the keyboard"
    );
    // A click outside takes it away.
    rig.ui.point(700.0, 500.0);
    rig.send(&[Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Left,
    ))]);
    assert!(!rig.text.is_focused() && !text_has_focus());
}
