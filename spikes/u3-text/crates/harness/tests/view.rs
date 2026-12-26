//! Behaviour of the viewer, driven with real iced events and no window.

use std::sync::Arc;

use bigtext::{BigText, BigTextView, Colors, Copied, Event as ViewEvent, Style};
use bigtext_core::json_format::Options;
use bigtext_core::search::{Matcher, Query, search};
use bigtext_core::{Cancel, Document, Source, Syntax};
use harness::headless::{Frame, Headless, load_font};
use iced::advanced::widget::operation;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::{Element, Event, Size, mouse};

const CELL: f32 = 7.2;
const ROW: f32 = 21.0;

struct Rig {
    ui: Headless,
    text: BigText,
    style: Style,
    own_clipboard: bool,
}

impl Rig {
    fn new(content: &str, syntax: Syntax) -> Self {
        let source = Source::from_vec(content.as_bytes().to_vec());
        Self::with(Document::open(source, syntax, &Cancel::new()).unwrap())
    }

    fn pretty(content: &str) -> Self {
        let source = Source::from_vec(content.as_bytes().to_vec());
        let raw = Document::open(source, Syntax::Json, &Cancel::new()).unwrap();
        Self::with(
            raw.format_json(&Options::new(std::env::temp_dir()), &Cancel::new())
                .unwrap(),
        )
    }

    fn with(document: Document) -> Self {
        let font = load_font();
        let ui = Headless::new(Size::new(600.0, 210.0), 1.0, "tiny-skia", font).unwrap();
        let style = Style::new(Colors::LIGHT, font);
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
    let mut rig = Rig::new("first line\nsecond 東京都 line\nthird\n", Syntax::Plain);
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
    let mut rig = Rig::new(raw, Syntax::Plain);
    rig.press(100.0, 10.0);
    rig.release();
    assert!(rig.key(Key::Character("a".into()), Modifiers::COMMAND));
    assert_eq!(rig.copied().as_deref(), Some(raw));
}

#[test]
fn double_and_triple_click() {
    let mut rig = Rig::new("alpha beta_2 gamma\nnext\n", Syntax::Plain);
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
    let mut rig = Rig::new("0123456789", Syntax::Plain);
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
    let mut rig = Rig::new(&numbered(500), Syntax::Plain);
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
    let mut rig = Rig::new(&numbered(500), Syntax::Plain);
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
    let text = Rig::new("abc", Syntax::Plain).text;
    let font = load_font();
    let mut ui = Headless::new(Size::new(300.0, 100.0), 1.0, "tiny-skia", font).unwrap();
    let style = Style::new(Colors::LIGHT, font);
    let view = || -> Element<'_, ()> { BigTextView::new(&text, style).id("view").into() };
    ui.frame(view(), &[]);
    let end = press(Key::Named(key::Named::End), Modifiers::empty());
    assert!(!ui.frame(view(), &[end.clone()]).captured[0]);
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
    let mut rig = Rig::new(&text, Syntax::Plain);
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
    let mut rig = Rig::new(&text, Syntax::Plain);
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
fn dragging_past_the_edge_scrolls() {
    let mut rig = Rig::new(&numbered(500), Syntax::Plain);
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
    let mut rig = Rig::new(&numbered(5000), Syntax::Plain);
    rig.press(594.0, 5.0);
    rig.drag(594.0, 500.0);
    rig.release();
    assert_eq!(rig.text.top_line(), 4991);
}

#[test]
fn the_application_can_take_over_copying() {
    let mut rig = Rig::new("hello", Syntax::Plain);
    rig.own_clipboard = true;
    rig.press(100.0, 10.0);
    rig.release();
    rig.text.select_all();
    let frame = rig.send(&[press(Key::Character("c".into()), Modifiers::COMMAND)]);
    assert_eq!(
        frame.messages,
        [ViewEvent::Copy(Copied::Text("hello".into()))]
    );
    assert_eq!(*rig.ui.clipboard.0.borrow(), None);
}

#[test]
fn position_and_selection_survive_the_full_document() {
    let content = numbered(50_000);
    let source = Source::from_vec(content.into_bytes());
    let preview = Document::preview(source.clone(), Syntax::Plain);
    let mut rig = Rig::with(preview);
    rig.wheel(0.0, -ROW * 100.0);
    rig.text.select(5..50);
    let full = Document::open(source, Syntax::Plain, &Cancel::new()).unwrap();
    rig.text.complete(Arc::new(full));
    rig.send(&[]);
    assert_eq!(rig.text.top_line(), 100);
    assert_eq!(rig.text.selected_range(), Some(5..50));
}

#[test]
fn empty_and_broken_text_do_not_panic() {
    for text in ["", "\n", "\r\n", "{", "\u{202e}\u{200b}"] {
        let mut rig = Rig::new(text, Syntax::Json);
        rig.press(200.0, 100.0);
        rig.drag(0.0, 0.0);
        rig.wheel(5.0, -5.0);
        rig.text.set_wrap(true);
        rig.send(&[]);
        rig.ui.resize(Size::new(1.0, 1.0));
        rig.send(&[]);
    }
    let source = Source::from_vec(vec![0xff, 0xfe, b'"', 0xe6, 0x9d, b'\n', 0x80]);
    let mut rig = Rig::with(Document::open(source, Syntax::Json, &Cancel::new()).unwrap());
    rig.press(200.0, 10.0);
    rig.drag(500.0, 100.0);
    assert!(rig.copied().is_some());
}
