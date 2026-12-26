//! Behaviour of the code editor, driven with real iced events and no window.
//!
//! Focus is one slot per process in the vendored editor, so these tests must
//! not run at the same time. Each one holds `LOCK`.

use std::sync::{Mutex, MutexGuard, PoisonError};

use code_editor::{Command, Editor, Language, Look, Message, PlaceholderStyle};
use harness::headless::{App, Driven, Headless, load_font};
use harness::input;
use iced::advanced::{InputMethod, input_method};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{column, container, text_input};
use iced::{Color, Element, Event, Font, Length, Point, Size, Task, color, mouse};

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone)]
enum Msg {
    Editor(usize, Message),
    Input(String),
}

/// Two editors above each other, and a text field below them.
struct Page {
    /// Shows one editor at a time, like tabs.
    tab: Option<usize>,
    editors: Vec<Editor>,
    input: String,
    changes: usize,
}

impl App for Page {
    type Message = Msg;

    fn update(&mut self, message: Msg) -> Task<Msg> {
        match message {
            Msg::Input(text) => {
                self.input = text;
                Task::none()
            }
            Msg::Editor(i, message) => {
                let (task, changed) = self.editors[i].update(message);
                self.changes += usize::from(changed);
                task.map(move |m| Msg::Editor(i, m))
            }
        }
    }

    fn view(&self) -> Element<'_, Msg> {
        if let Some(i) = self.tab {
            return self.editors[i].view().map(move |m| Msg::Editor(i, m));
        }
        let mut all = column![];
        for (i, editor) in self.editors.iter().enumerate() {
            let view = editor.view().map(move |m| Msg::Editor(i, m));
            all = all.push(container(view).height(Length::Fixed(200.0)));
        }
        all.push(text_input("", &self.input).id("field").on_input(Msg::Input))
            .into()
    }
}

struct Rig {
    ui: Headless,
    page: Page,
    font: Font,
}

impl Rig {
    fn new(texts: &[&str], language: Language) -> Self {
        let font = load_font();
        let ui = Headless::new(Size::new(600.0, 450.0), 1.0, "tiny-skia", font).unwrap();
        let editors = texts
            .iter()
            .map(|t| Editor::new(t, language, &Look::light(font)))
            .collect();
        let page = Page {
            tab: None,
            editors,
            input: String::new(),
            changes: 0,
        };
        let mut rig = Self { ui, page, font };
        rig.send(&[]);
        rig
    }

    fn send(&mut self, events: &[Event]) -> Driven {
        self.ui.drive(&mut self.page, events)
    }

    fn click(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
        let position = Point::new(x, y);
        self.send(&[Event::Mouse(mouse::Event::CursorMoved { position })]);
        self.send(&[Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))]);
        self.send(&[Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        ))]);
    }

    fn focus(&mut self, i: usize) {
        self.click(300.0, 200.0 * i as f32 + 150.0);
        let _ = self.page.editors[i].set_cursor(0, 0);
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            assert_eq!(self.send(&[input::character(c)]).captured, [true], "{c:?}");
        }
    }

    fn captured(&mut self, key: Key, modifiers: Modifiers) -> bool {
        self.send(&[input::key(key, modifiers)]).captured[0]
    }

    fn text(&self, i: usize) -> String {
        self.page.editors[i].text()
    }

    fn pixels(&mut self) -> Vec<([u8; 3], usize)> {
        // Row by row, so that a moved text looks different.
        (0..45)
            .flat_map(|y| self.ui.colors(0.0, y as f32 * 10.0, 600.0, 10.0))
            .collect()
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
fn two_editors_keep_text_cursor_and_undo_apart() {
    let _guard = lock();
    let mut rig = Rig::new(&["one", "two"], Language::Plain);
    rig.focus(0);
    rig.type_text("A");
    rig.focus(1);
    rig.type_text("BB");
    assert_eq!((rig.text(0), rig.text(1)), ("Aone".into(), "BBtwo".into()));
    assert_eq!(rig.page.editors[0].cursor(), (0, 1));
    assert_eq!(rig.page.editors[1].cursor(), (0, 2));
    // Undo in the second leaves the first alone, and the other way round.
    rig.send(&[input::command('z')]);
    assert_eq!((rig.text(0), rig.text(1)), ("Aone".into(), "two".into()));
    rig.focus(0);
    rig.send(&[input::command('z')]);
    rig.send(&[input::command('z')]);
    assert_eq!((rig.text(0), rig.text(1)), ("one".into(), "two".into()));
    assert!(rig.page.editors[1].can_redo());
}

#[test]
fn switching_tabs_keeps_every_scroll_position_and_focus_apart() {
    let _guard = lock();
    let text = |name: &str| {
        let line = |i: usize| format!("{name} {i} {}\n", "wide ".repeat(40));
        (0..400).map(line).collect::<String>()
    };
    for wrap in [true, false] {
        let mut rig = Rig::new(&[&text("a"), &text("b")], Language::Plain);
        rig.page.editors.iter_mut().for_each(|e| e.set_wrap(wrap));
        rig.page.tab = Some(0);
        rig.click(300.0, 50.0);
        let top = rig.pixels();
        let delta = mouse::ScrollDelta::Pixels {
            x: -90.0,
            y: -2000.0,
        };
        rig.send(&[Event::Mouse(mouse::Event::WheelScrolled { delta })]);
        rig.send(&[]);
        let first = rig.pixels();
        assert!(first != top, "the wheel does nothing");
        rig.page.tab = Some(1);
        rig.send(&[]);
        let second = rig.pixels();
        assert_ne!(first, second);
        // The other tab starts at its own top.
        rig.page.tab = None;
        rig.page.editors.swap(0, 1);
        rig.send(&[]);
        rig.page.editors.swap(0, 1);
        rig.page.tab = Some(1);
        rig.send(&[]);
        assert_eq!(rig.pixels(), second);
        // A key goes nowhere, because this editor was never focused.
        assert_eq!(rig.send(&[input::character('x')]).captured, [false]);
        rig.page.tab = Some(0);
        rig.send(&[]);
        rig.send(&[]);
        assert!(rig.pixels() == first, "wrap {wrap}: the first tab moved");
    }
}

#[test]
fn only_one_widget_receives_keys() {
    let _guard = lock();
    let mut rig = Rig::new(&["", ""], Language::Plain);
    rig.focus(0);
    rig.type_text("a");
    // Clicking the field takes the keyboard away.
    rig.click(100.0, 415.0);
    rig.send(&[input::character('b')]);
    assert_eq!((rig.text(0).as_str(), rig.page.input.as_str()), ("a", "b"));
    // So does moving the focus from code, in both directions.
    let task = rig.page.editors[1].focus().map(|m| Msg::Editor(1, m));
    rig.ui.run(&mut rig.page, task);
    rig.send(&[]);
    rig.send(&[input::character('c')]);
    assert_eq!((rig.text(1).as_str(), rig.page.input.as_str()), ("c", "b"));
    rig.ui
        .run(&mut rig.page, iced::widget::operation::focus("field"));
    rig.send(&[]);
    rig.send(&[input::character('d')]);
    assert_eq!(rig.text(1), "c");
    assert_eq!(rig.page.input.len(), 2);
}

#[test]
fn replacing_everything_is_one_undo_step() {
    let _guard = lock();
    let before = r#"{"a":1,"b":[true,null]}"#;
    let after = "{\n  \"a\": 1,\n  \"b\": [\n    true,\n    null\n  ]\n}";
    let mut rig = Rig::new(&[before], Language::Json);
    rig.focus(0);
    rig.type_text(" ");
    let typed = rig.text(0);
    let _ = rig.page.editors[0].replace_all(after);
    assert_eq!(rig.text(0), after);
    rig.send(&[input::command('z')]);
    assert_eq!(rig.text(0), typed);
    rig.send(&[input::command('z')]);
    assert_eq!(rig.text(0), before);
    let redo = Modifiers::COMMAND | Modifiers::SHIFT;
    assert!(rig.captured(letter("z"), redo));
    assert!(rig.captured(letter("z"), redo));
    assert_eq!(rig.text(0), after);
    // An empty text is a replacement too.
    let _ = rig.page.editors[0].replace_all("");
    assert_eq!(rig.text(0), "");
    rig.send(&[input::command('z')]);
    assert_eq!(rig.text(0), after);
}

#[test]
fn pasting_over_a_selection_is_one_undo_step() {
    let _guard = lock();
    let mut rig = Rig::new(&["hello world"], Language::Plain);
    rig.focus(0);
    *rig.ui.clipboard.0.borrow_mut() = Some("bye".into());
    rig.send(&[input::command('a')]);
    rig.send(&[input::command('v')]);
    assert_eq!(rig.text(0), "bye");
    rig.send(&[input::command('z')]);
    assert_eq!(rig.text(0), "hello world");
}

#[test]
fn setting_the_text_starts_a_new_history() {
    let _guard = lock();
    let mut rig = Rig::new(&["a"], Language::Json);
    rig.focus(0);
    rig.type_text("x");
    let _ = rig.page.editors[0].set_text("fresh");
    rig.send(&[]);
    assert!(!rig.page.editors[0].can_undo());
    rig.send(&[input::command('z')]);
    assert_eq!(rig.text(0), "fresh");
    rig.type_text("1");
    assert_eq!(rig.text(0), "1fresh");
}

#[test]
fn application_shortcuts_pass_through_and_type_nothing() {
    let _guard = lock();
    let mut rig = Rig::new(&["text"], Language::JavaScript);
    rig.focus(0);
    for c in [
        "s", "f", "h", "g", "d", "k", "j", "p", "w", "t", "n", "l", ".", "b", "e",
    ] {
        assert!(!rig.captured(letter(c), Modifiers::COMMAND), "command {c}");
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        assert!(!rig.captured(letter(c), shift), "command shift {c}");
        if cfg!(target_os = "macos") {
            assert!(!rig.captured(letter(c), Modifiers::CTRL), "control {c}");
        }
    }
    let vim = Modifiers::COMMAND | Modifiers::ALT;
    assert!(!rig.captured(letter("v"), vim));
    for key in [Named::Enter, Named::Tab, Named::PageUp, Named::PageDown] {
        assert!(
            !rig.captured(Key::Named(key), Modifiers::COMMAND),
            "{key:?}"
        );
    }
    assert!(!rig.captured(Key::Named(Named::F6), Modifiers::empty()));
    assert_eq!(rig.text(0), "text");
    assert_eq!(rig.page.changes, 0);
}

#[test]
fn the_editors_own_keys_work() {
    let _guard = lock();
    let mut rig = Rig::new(&["one two"], Language::JavaScript);
    rig.focus(0);
    assert!(rig.captured(letter("a"), Modifiers::COMMAND));
    assert!(rig.captured(letter("c"), Modifiers::COMMAND));
    assert_eq!(rig.ui.clipboard.0.borrow().as_deref(), Some("one two"));
    assert!(rig.captured(letter("x"), Modifiers::COMMAND));
    assert_eq!(rig.text(0), "");
    rig.send(&[input::command('v')]);
    rig.send(&[input::command('v')]);
    assert_eq!(rig.text(0), "one twoone two");
    assert!(rig.captured(letter("/"), Modifiers::COMMAND));
    assert_eq!(rig.text(0), "// one twoone two");
    assert!(rig.captured(Key::Named(Named::Enter), Modifiers::empty()));
    assert!(rig.captured(Key::Named(Named::Tab), Modifiers::empty()));
    assert!(rig.text(0).contains('\n'));
}

#[test]
fn command_letters_work_on_a_cyrillic_keyboard() {
    let _guard = lock();
    let mut rig = Rig::new(&["a"], Language::Plain);
    rig.focus(0);
    rig.type_text("b");
    // The key labelled Z on a Latin keyboard.
    let undo = Event::Keyboard(iced::keyboard::Event::KeyPressed {
        key: letter("я"),
        modified_key: letter("я"),
        physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyZ),
        location: iced::keyboard::Location::Standard,
        modifiers: Modifiers::COMMAND,
        text: Some("я".into()),
        repeat: false,
    });
    assert_eq!(rig.send(&[undo]).captured, [true]);
    assert_eq!(rig.text(0), "a");
}

#[test]
fn option_and_dead_keys_type_their_characters() {
    let _guard = lock();
    let mut rig = Rig::new(&[""], Language::Json);
    rig.focus(0);
    // "{" is Option+8 on a German Mac keyboard.
    let option = Event::Keyboard(iced::keyboard::Event::KeyPressed {
        key: letter("8"),
        modified_key: letter("{"),
        physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::Digit8),
        location: iced::keyboard::Location::Standard,
        modifiers: Modifiers::ALT,
        text: Some("{".into()),
        repeat: false,
    });
    assert_eq!(rig.send(&[option]).captured, [true]);
    // A dead acute accent followed by "x" arrives as two characters.
    let dead = Event::Keyboard(iced::keyboard::Event::KeyPressed {
        key: letter("x"),
        modified_key: letter("x"),
        physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyX),
        location: iced::keyboard::Location::Standard,
        modifiers: Modifiers::empty(),
        text: Some("\u{b4}x".into()),
        repeat: false,
    });
    assert_eq!(rig.send(&[dead]).captured, [true]);
    assert_eq!(rig.text(0), "{\u{b4}x");
}

#[test]
fn input_methods_compose_and_commit() {
    let _guard = lock();
    let mut rig = Rig::new(&["ab", "zz"], Language::Plain);
    let idle = rig.send(&[]);
    assert!(matches!(idle.input_method, InputMethod::Disabled));
    rig.focus(0);
    let _ = rig.page.editors[0].set_cursor(0, 1);
    let ready = rig.send(&[]);
    let InputMethod::Enabled { cursor, .. } = ready.input_method else {
        panic!("the input method is off while the editor has the focus");
    };
    assert!(cursor.y < 30.0 && cursor.x > 30.0, "{cursor:?}");

    rig.send(&[input::ime(input_method::Event::Opened)]);
    rig.send(&[input::ime(input_method::Event::Preedit(
        "ni".into(),
        Some(2..2),
    ))]);
    // Not part of the text until it is committed, and not an undo step.
    assert_eq!(rig.text(0), "ab");
    // Keys that belong to the composition do not edit the text.
    rig.send(&[input::named(Named::Backspace)]);
    assert_eq!(rig.text(0), "ab");
    rig.send(&[input::ime(input_method::Event::Preedit(
        String::new(),
        None,
    ))]);
    rig.send(&[input::ime(input_method::Event::Commit("你好".into()))]);
    rig.send(&[input::ime(input_method::Event::Closed)]);
    assert_eq!((rig.text(0), rig.text(1)), ("a你好b".into(), "zz".into()));
    assert_eq!(rig.page.editors[0].cursor(), (0, 3));
    rig.send(&[input::command('z')]);
    assert_eq!(rig.text(0), "ab");
}

#[test]
fn read_only_allows_copying_but_no_edits() {
    let _guard = lock();
    let mut rig = Rig::new(&["keep"], Language::Plain);
    rig.page.editors[0].set_read_only(true);
    rig.focus(0);
    *rig.ui.clipboard.0.borrow_mut() = Some("no".into());
    rig.send(&[input::character('x')]);
    rig.send(&[input::command('v')]);
    rig.send(&[input::named(Named::Enter)]);
    rig.send(&[input::named(Named::Backspace)]);
    rig.send(&[input::ime(input_method::Event::Commit("你".into()))]);
    rig.send(&[input::command('/')]);
    rig.send(&[input::key(
        Key::Named(Named::ArrowDown),
        Modifiers::ALT | Modifiers::SHIFT,
    )]);
    assert_eq!(rig.text(0), "keep");
    rig.send(&[input::command('a')]);
    // Cutting copies.
    rig.send(&[input::command('x')]);
    assert_eq!(rig.text(0), "keep");
    assert_eq!(rig.ui.clipboard.0.borrow().as_deref(), Some("keep"));
    assert_eq!(rig.page.changes, 0);
}

#[test]
fn menus_reach_the_editor_and_changes_are_reported() {
    let _guard = lock();
    let mut rig = Rig::new(&["abc"], Language::Plain);
    rig.focus(0);
    rig.type_text("x");
    assert_eq!(rig.page.changes, 1);
    rig.send(&[input::named(Named::ArrowRight)]);
    assert_eq!(rig.page.changes, 1);
    let editor = &mut rig.page.editors[0];
    assert!(!editor.perform(Command::SelectAll).1);
    assert!(editor.perform(Command::Cut).1);
    assert!(editor.perform(Command::Undo).1);
    assert_eq!(editor.text(), "xabc");
}

#[test]
fn variables_and_code_use_the_design_colours_in_both_themes() {
    let _guard = lock();
    let text = "{\"key\": \"{{known}} {{gone}}\", \"n\": 12.5, \"t\": true}";
    let mut rig = Rig::new(&[text], Language::Json);
    let font = rig.font;
    for (look, soft, danger, danger_soft) in [
        (
            Look::light(font),
            color!(0xe3ecfa),
            color!(0xb3261e),
            color!(0xfbe9e7),
        ),
        (
            Look::dark(font),
            color!(0x26354c),
            color!(0xf39189),
            color!(0x3d2422),
        ),
    ] {
        let editor = &mut rig.page.editors[0];
        editor.set_look(&look);
        editor.set_variables(move |name| {
            Some(if name == "known" {
                PlaceholderStyle {
                    color: look.key,
                    background: soft,
                }
            } else {
                PlaceholderStyle {
                    color: danger,
                    background: danger_soft,
                }
            })
        });
        rig.send(&[]);
        let seen = rig.colors();
        let near = |wanted: Color| {
            let [r, g, b, _] = wanted.into_rgba8();
            seen.iter()
                .any(|c| c.iter().zip([r, g, b]).all(|(a, b)| a.abs_diff(b) <= 6))
        };
        for (name, wanted) in [
            ("background", look.background),
            ("key", look.key),
            ("string", look.string),
            ("number", look.number),
            ("keyword", look.keyword),
            ("text", look.text),
            ("variable", soft),
            ("missing", danger),
            ("missing background", danger_soft),
        ] {
            assert!(near(wanted), "{name} is not on screen");
        }
    }
}

#[test]
fn text_above_the_limit_loses_its_colours_and_gets_them_back() {
    let _guard = lock();
    let mut rig = Rig::new(&["{\"a\": 1}"], Language::Json);
    // Antialiasing rarely leaves the pure colour, so use a full block.
    let wide = "{\"\u{2588}\u{2588}\": 1}";
    let _ = rig.page.editors[0].set_text(wide);
    rig.send(&[]);
    let colored = rig.colors();
    let filler = "\n[],".repeat(code_editor::MAX_COLORED / 4 + 10);
    let _ = rig.page.editors[0].set_text(&format!("{wide}{filler}"));
    rig.send(&[]);
    let plain = rig.colors();
    let _ = rig.page.editors[0].set_text(wide);
    rig.send(&[]);
    assert_ne!(colored, plain);
    assert_eq!(rig.colors().first(), colored.first());
}
