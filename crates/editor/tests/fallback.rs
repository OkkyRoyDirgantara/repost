//! Behaviour of the simple editor, driven with real iced events.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use api_editor::code::Look;
use api_editor::code::fallback::{Message, SimpleEditor};
use api_ui_kit::tokens;
use iced::advanced::{InputMethod, input_method};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::{Element, Event, Point, Size, Task, mouse};
use support::headless::{App, Driven, Headless, load_font};
use support::input;

struct Page(SimpleEditor, usize);

impl App for Page {
    type Message = Message;
    fn update(&mut self, message: Message) -> Task<Message> {
        self.1 += usize::from(self.0.update(message));
        Task::none()
    }
    fn view(&self) -> Element<'_, Message> {
        self.0.view()
    }
}

struct Rig {
    ui: Headless,
    page: Page,
}

impl Rig {
    fn new(text: &str) -> Self {
        let font = load_font();
        let ui = Headless::new(Size::new(600.0, 200.0), 1.0, "tiny-skia", font).unwrap();
        let page = Page(SimpleEditor::new(text, true, &Look::new(&tokens::LIGHT)), 0);
        let mut rig = Self { ui, page };
        rig.send(&[]);
        rig.send(&[]);
        rig
    }

    fn send(&mut self, events: &[Event]) -> Driven {
        self.ui.drive(&mut self.page, events)
    }

    fn click(&mut self, x: f32, y: f32, times: usize) {
        self.ui.point(x, y);
        let position = Point::new(x, y);
        self.send(&[Event::Mouse(mouse::Event::CursorMoved { position })]);
        for _ in 0..times {
            self.send(&[Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left,
            ))]);
            self.send(&[Event::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Left,
            ))]);
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        self.send(&[input::key(key, modifiers)]).captured[0]
    }

    fn colors(&mut self) -> Vec<[u8; 3]> {
        self.ui
            .colors(0.0, 0.0, 600.0, 200.0)
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    }
}

fn letter(c: &str) -> Key {
    Key::Character(c.into())
}

#[test]
fn text_appears_after_the_first_frame_with_colours() {
    let mut rig = Rig::new("{\"\u{2588}\u{2588}\": 1}");
    let look = Look::new(&tokens::LIGHT);
    let [r, g, b, _] = look.key.into_rgba8();
    let near = |c: &[u8; 3]| c.iter().zip([r, g, b]).all(|(a, b)| a.abs_diff(b) <= 6);
    assert!(rig.colors().iter().any(near));
}

#[test]
fn typing_undo_and_clipboard() {
    let mut rig = Rig::new("one two");
    rig.click(300.0, 10.0, 1);
    for c in "ab".chars() {
        assert_eq!(rig.send(&[input::character(c)]).captured, [true]);
    }
    assert_eq!(rig.page.0.text(), "one twoab");
    assert!(rig.key(letter("z"), Modifiers::COMMAND));
    assert_eq!(rig.page.0.text(), "one two");
    assert!(rig.key(letter("z"), Modifiers::COMMAND | Modifiers::SHIFT));
    assert_eq!(rig.page.0.text(), "one twoab");
    rig.key(letter("a"), Modifiers::COMMAND);
    rig.key(letter("x"), Modifiers::COMMAND);
    assert_eq!(rig.page.0.text(), "");
    assert_eq!(rig.ui.clipboard.0.borrow().as_deref(), Some("one twoab"));
    rig.key(letter("v"), Modifiers::COMMAND);
    assert_eq!(rig.page.0.text(), "one twoab");
}

#[test]
fn a_double_clicked_word_is_replaced_and_comes_back() {
    let mut rig = Rig::new("one two three");
    // cosmic-text selects the word before as well at the first letter.
    rig.click(45.0, 10.0, 2);
    rig.send(&[input::character('X')]);
    assert_eq!(rig.page.0.text(), "one X three");
    rig.key(letter("z"), Modifiers::COMMAND);
    assert_eq!(rig.page.0.text(), "one two three");
}

#[test]
fn application_shortcuts_pass_through_and_type_nothing() {
    let mut rig = Rig::new("text");
    rig.click(300.0, 10.0, 1);
    for c in ["s", "f", "g", "d", "k", "j", "p", "w", "t", "n", "l", "e"] {
        assert!(!rig.key(letter(c), Modifiers::COMMAND), "command {c}");
        assert!(
            !rig.key(letter(c), Modifiers::COMMAND | Modifiers::SHIFT),
            "{c}"
        );
    }
    assert!(!rig.key(Key::Named(Named::Enter), Modifiers::COMMAND));
    assert!(!rig.key(Key::Named(Named::F6), Modifiers::empty()));
    assert_eq!((rig.page.0.text().as_str(), rig.page.1), ("text", 0));
}

#[test]
fn input_methods_commit_as_one_step() {
    let mut rig = Rig::new("ab");
    rig.click(300.0, 10.0, 1);
    assert!(matches!(
        rig.send(&[]).input_method,
        InputMethod::Enabled { .. }
    ));
    rig.send(&[input::ime(input_method::Event::Opened)]);
    rig.send(&[input::ime(input_method::Event::Preedit(
        "ni".into(),
        Some(2..2),
    ))]);
    assert_eq!(rig.page.0.text(), "ab");
    rig.send(&[input::ime(input_method::Event::Commit("你好".into()))]);
    assert_eq!(rig.page.0.text(), "ab你好");
    rig.key(letter("z"), Modifiers::COMMAND);
    assert_eq!(rig.page.0.text(), "ab");
}

#[test]
fn every_document_in_the_same_place_loads_by_itself() {
    let mut rig = Rig::new("first");
    rig.click(300.0, 10.0, 1);
    for text in ["second \u{2588}", "third \u{2588}\u{2588}"] {
        let before = rig.colors();
        rig.page.0 = SimpleEditor::new(text, true, &Look::new(&tokens::LIGHT));
        rig.send(&[]);
        assert!(rig.page.0.is_loaded(), "{text}");
        rig.send(&[]);
        assert_ne!(rig.colors(), before, "{text} is not on screen");
    }
}
