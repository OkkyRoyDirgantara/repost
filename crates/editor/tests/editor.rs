//! Behaviour of the code editor, driven with real iced events and no window.
//!
//! Focus is one slot per process in the vendored editor, so these tests must
//! not run at the same time. Each one holds `LOCK`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Mutex, MutexGuard, PoisonError};

mod support;

use api_editor::code::{Command, Editor, Language, Look, Message, PlaceholderStyle};
use api_ui_kit::tokens;
use iced::advanced::{InputMethod, input_method};
use iced::futures::StreamExt;
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{column, container, text_input};
use iced::{Color, Element, Event, Length, Point, Size, Task, mouse};
use support::headless::{App, Driven, Headless, load_font};
use support::input;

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
}

impl Rig {
    fn new(texts: &[&str], language: Language) -> Self {
        let font = load_font();
        let ui = Headless::new(Size::new(600.0, 450.0), 1.0, "tiny-skia", font).unwrap();
        let editors = texts
            .iter()
            .map(|t| Editor::new(t, language, &Look::new(&tokens::LIGHT)))
            .collect();
        let page = Page {
            tab: None,
            editors,
            input: String::new(),
            changes: 0,
        };
        let mut rig = Self { ui, page };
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
    for tokens in [&tokens::LIGHT, &tokens::DARK] {
        let look = Look::new(tokens);
        let (soft, danger, danger_soft) = (tokens.link_soft, tokens.danger, tokens.danger_soft);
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
    let filler = "\n[],".repeat(api_editor::limits::MAX_COLORED / 4 + 10);
    let _ = rig.page.editors[0].set_text(&format!("{wide}{filler}"));
    rig.send(&[]);
    let plain = rig.colors();
    let _ = rig.page.editors[0].set_text(wide);
    rig.send(&[]);
    assert_ne!(colored, plain);
    assert_eq!(rig.colors().first(), colored.first());
}

// What M2 adds to the spike.

use api_editor::limits::{MAX_EDIT_LINE, Tier};
use api_editor::text::Query;

fn query(text: &str) -> Query {
    Query {
        text: text.to_owned(),
        ..Query::default()
    }
}

#[test]
fn every_variable_has_the_neutral_look_until_names_are_looked_up() {
    let _guard = lock();
    // Full blocks, so that the pure colours are on screen.
    let text = "{\"k\": \"{{\u{2588}\u{2588}\u{2588}}}\"}";
    let mut rig = Rig::new(&[text], Language::Json);
    for tokens in [&tokens::LIGHT, &tokens::DARK] {
        rig.page.editors[0].set_look(&Look::new(tokens));
        rig.send(&[]);
        let seen = rig.colors();
        let has = |wanted: Color| {
            let [r, g, b, _] = wanted.into_rgba8();
            seen.iter()
                .any(|c| c.iter().zip([r, g, b]).all(|(a, b)| a.abs_diff(b) <= 6))
        };
        assert!(has(tokens.selection), "background of the variable");
        assert!(has(tokens.text), "text of the variable");
        assert!(!has(tokens.danger_soft), "no variable is missing yet");
    }
}

#[test]
fn find_counts_steps_around_and_follows_edits() {
    let _guard = lock();
    let text = "Cat cat\nconcat\ncat.\n";
    let mut rig = Rig::new(&[text], Language::Plain);
    rig.focus(0);
    let editor = &mut rig.page.editors[0];
    let _ = editor.find(&query("cat"));
    assert_eq!(editor.found().matches, 4);
    assert_eq!(editor.found().current, Some(0));
    let _ = editor.find_step(true);
    assert_eq!(editor.found().current, Some(1));
    assert_eq!(editor.cursor(), (0, 4));
    let _ = editor.find_step(false);
    let _ = editor.find_step(false);
    assert_eq!(editor.found().current, Some(3), "goes around the start");
    assert_eq!(editor.cursor(), (2, 0));
    let _ = editor.find_step(true);
    assert_eq!(editor.found().current, Some(0), "goes around the end");

    let _ = editor.find(&Query {
        case_sensitive: true,
        ..query("cat")
    });
    assert_eq!(editor.found().matches, 3);
    let _ = editor.find(&Query {
        whole_word: true,
        ..query("cat")
    });
    assert_eq!(editor.found().matches, 3);
    let _ = editor.find(&Query {
        regex: true,
        ..query("c.t\\.")
    });
    assert_eq!(editor.found().matches, 1);
    let _ = editor.find(&Query {
        regex: true,
        ..query("(")
    });
    assert_eq!(editor.found().matches, 0);
    assert!(editor.found().error.is_some());

    // Typing while the search is on keeps the count right.
    let _ = editor.find(&query("cat"));
    let _ = rig.page.editors[0].set_cursor(1, 0);
    rig.send(&[]);
    rig.type_text("cat ");
    assert_eq!(rig.text(0), "Cat cat\ncat concat\ncat.\n");
    assert_eq!(rig.page.editors[0].found().matches, 5);
    // The matches are drawn.
    let [r, g, b, _] = tokens::LIGHT.warning_soft.into_rgba8();
    assert!(rig.colors().contains(&[r, g, b]));
    rig.page.editors[0].end_find();
    rig.send(&[]);
    assert_eq!(rig.page.editors[0].found().matches, 0);
    assert!(!rig.colors().contains(&[r, g, b]));
}

#[test]
fn find_stops_counting_at_its_limit() {
    let _guard = lock();
    for unit in ["ab\n", "ab "] {
        let text = unit.repeat(api_editor::code::MAX_MATCHES + 50);
        let mut rig = Rig::new(&[&text], Language::Plain);
        let editor = &mut rig.page.editors[0];
        let _ = editor.find(&query("ab"));
        let found = editor.found();
        assert_eq!(found.matches, api_editor::code::MAX_MATCHES);
        assert!(found.capped);
    }
}

#[test]
fn a_slow_expression_does_not_hold_up_the_window() {
    let _guard = lock();
    // Every match reads all of the line again: minutes for 10,000 of them.
    let mut rig = Rig::new(&[&"ab, ".repeat(100_000)], Language::Plain);
    let start = std::time::Instant::now();
    let editor = &mut rig.page.editors[0];
    let _ = editor.find(&Query {
        regex: true,
        ..query(".*z|a")
    });
    let took = start.elapsed();
    let found = editor.found();
    assert!(found.capped && found.matches > 0, "{found:?}");
    assert!(took.as_secs() < 2, "{took:?}");
    let _ = editor.find(&query("ab,"));
    assert!(editor.found().capped, "10,000 of 100,000");
    let _ = editor.find(&query("nothing"));
    assert!(!editor.found().capped);
}

#[test]
fn beautify_is_one_undo_step_and_keeps_text_that_is_not_valid() {
    let _guard = lock();
    let mut rig = Rig::new(&["{\"a\":[1,{{n}}],\"b\":\"{{x}}\"}"], Language::Json);
    rig.focus(0);
    rig.type_text(" ");
    let task = rig.page.editors[0].beautify().unwrap();
    rig.ui.run(&mut rig.page, task.map(|m| Msg::Editor(0, m)));
    let pretty = rig.text(0);
    assert!(
        pretty.contains("\n    \"a\": [\n        1,\n        {{n}}\n    ]"),
        "{pretty}"
    );
    let (task, _) = rig.page.editors[0].perform(Command::Undo);
    rig.ui.run(&mut rig.page, task.map(|m| Msg::Editor(0, m)));
    assert_eq!(rig.text(0), " {\"a\":[1,{{n}}],\"b\":\"{{x}}\"}");

    let broken = "{\"a\": [1, }";
    let _ = rig.page.editors[0].set_text(broken);
    let error = rig.page.editors[0].beautify().err().map(|e| e.to_string());
    assert!(error.is_some_and(|e| e.contains("line 1")));
    assert_eq!(rig.text(0), broken);

    // XML and HTML are formatted too; plain text and JavaScript stay.
    for (language, text, changes) in [
        (Language::Xml, "<a><b>1</b></a>", true),
        (Language::Html, "<div><p>x</p></div>", true),
        (Language::JavaScript, "let a={b:1}", false),
        (Language::Plain, "{\"a\":1}", false),
    ] {
        let editor = &mut rig.page.editors[0];
        editor.set_language(language);
        let _ = editor.set_text(text);
        let _ = editor.beautify().unwrap();
        assert_eq!(editor.text() != text, changes, "{language:?}");
    }
}

#[test]
fn every_language_mode_has_its_colours() {
    let _guard = lock();
    let mut rig = Rig::new(&[""], Language::Plain);
    let block = "\u{2588}\u{2588}\u{2588}";
    let t = &tokens::LIGHT;
    for (language, text, wanted) in [
        (Language::Json, format!("{{\"{block}\": 1}}"), Some(t.link)),
        (
            Language::JavaScript,
            format!("let a = \"{block}\";"),
            Some(t.success),
        ),
        (
            Language::Xml,
            format!("<a b=\"{block}\">x</a>"),
            Some(t.success),
        ),
        (
            Language::Html,
            format!("<p id=\"{block}\">x</p>"),
            Some(t.success),
        ),
        (Language::Plain, format!("\"{block}\": 1"), None),
    ] {
        let editor = &mut rig.page.editors[0];
        editor.set_language(language);
        let _ = editor.set_text(&text);
        rig.send(&[]);
        let seen = rig.colors();
        let has = |wanted: Color| {
            let [r, g, b, _] = wanted.into_rgba8();
            seen.iter()
                .any(|c| c.iter().zip([r, g, b]).all(|(a, b)| a.abs_diff(b) <= 6))
        };
        match wanted {
            Some(color) => assert!(has(color), "{language:?}"),
            None => {
                for color in [t.link, t.success, t.warning, t.keyword] {
                    assert!(!has(color), "plain text has no colours");
                }
            }
        }
    }
}

#[test]
fn a_line_that_is_too_long_takes_no_typing_until_it_is_formatted() {
    let _guard = lock();
    let item = "{\"id\":1,\"name\":\"abc\"},";
    let long = format!("[{}{{}}]", item.repeat(MAX_EDIT_LINE / item.len() + 1));
    let mut rig = Rig::new(&[&long], Language::Json);
    assert_eq!(rig.page.editors[0].tier(), Tier::LongLine);
    assert!(rig.page.editors[0].tier().notice().is_some());
    rig.focus(0);
    assert_eq!(rig.send(&[input::character('x')]).captured, [true]);
    assert_eq!(rig.text(0).len(), long.len(), "nothing was typed");
    assert_eq!(rig.page.changes, 0);
    // Copying still works.
    let (task, _) = rig.page.editors[0].perform(Command::SelectAll);
    rig.ui.run(&mut rig.page, task.map(|m| Msg::Editor(0, m)));
    let (task, _) = rig.page.editors[0].perform(Command::Copy);
    rig.ui.run(&mut rig.page, task.map(|m| Msg::Editor(0, m)));
    assert_eq!(
        rig.ui.clipboard.0.borrow().as_ref().map(String::len),
        Some(long.len())
    );

    let task = rig.page.editors[0].beautify().unwrap();
    rig.ui.run(&mut rig.page, task.map(|m| Msg::Editor(0, m)));
    assert_eq!(rig.page.editors[0].tier(), Tier::Full);
    let before = rig.text(0).len();
    let _ = rig.page.editors[0].set_cursor(0, 0);
    rig.send(&[]);
    rig.type_text("x");
    assert_eq!(rig.text(0).len(), before + 1);

    // Pasting such a line into a short text also stops typing.
    let _ = rig.page.editors[0].set_text("short");
    assert_eq!(rig.page.editors[0].tier(), Tier::Full);
    *rig.ui.clipboard.0.borrow_mut() = Some(long.clone());
    let (task, _) = rig.page.editors[0].perform(Command::Paste);
    rig.ui.run(&mut rig.page, task.map(|m| Msg::Editor(0, m)));
    assert!(rig.text(0).len() > long.len());
    assert_eq!(rig.page.editors[0].tier(), Tier::LongLine);
}

#[test]
fn messages_do_not_print_what_was_typed_or_pasted() {
    let _guard = lock();
    let mut rig = Rig::new(&[""], Language::Json);
    rig.focus(0);
    *rig.ui.clipboard.0.borrow_mut() = Some("hunter2".to_owned());
    let (task, _) = rig.page.editors[0].perform(Command::Paste);
    // The message that carries the pasted text.
    let mut seen = Vec::new();
    if let Some(mut stream) = iced_runtime::task::into_stream(task) {
        use iced::futures::StreamExt;
        while let Some(action) = iced::futures::executor::block_on(stream.next()) {
            match action {
                iced_runtime::Action::Output(message) => seen.push(message),
                iced_runtime::Action::Clipboard(iced_runtime::clipboard::Action::Read {
                    channel,
                    ..
                }) => {
                    let _ = channel.send(Some("hunter2".to_owned()));
                }
                _ => {}
            }
        }
    }
    assert!(!seen.is_empty(), "the paste arrives as a message");
    for message in seen {
        let shown = format!("{message:?}");
        assert!(
            shown.starts_with("Message(") && !shown.contains("hunter2"),
            "{shown}"
        );
        let _ = rig.page.editors[0].update(message);
    }
    assert_eq!(rig.text(0), "hunter2");
}

// Defects found by the breaker.

impl Rig {
    fn do_task(&mut self, i: usize, task: Task<Message>) {
        self.ui
            .run(&mut self.page, task.map(move |m| Msg::Editor(i, m)));
    }

    fn command(&mut self, i: usize, command: Command) {
        let (task, _) = self.page.editors[i].perform(command);
        self.do_task(i, task);
    }

    fn paste(&mut self, i: usize, text: &str) {
        *self.ui.clipboard.0.borrow_mut() = Some(text.to_owned());
        self.command(i, Command::Paste);
    }
}

#[test]
fn a_body_is_kept_byte_for_byte() {
    let _guard = lock();
    for text in [
        "",
        "\n",
        "\n\n",
        "\r\n",
        "a\n",
        "a\n\n",
        "a\r\nb\r\n",
        "a\r\nb\nc\r\n",
        "a\nb\r\nc",
        "a\rb",
        "a\r",
        "a\r\n\r",
        "\r\r\n",
        "\u{feff}{}\n",
        "a\u{0}\u{b}\u{c}\u{85}\u{2028}\u{2029}b\n",
    ] {
        let mut editor = Editor::new(text, Language::Plain, &Look::new(&tokens::LIGHT));
        assert_eq!(editor.text(), text, "new");
        let _ = editor.set_text("other");
        let _ = editor.set_text(text);
        assert_eq!(editor.text(), text, "set");
        // An edit changes only what was edited.
        let _ = editor.insert("x");
        assert_eq!(editor.text(), format!("x{text}"), "{text:?} edited");
        let _ = editor.perform(Command::Undo);
        assert_eq!(editor.text(), text, "undone");
    }
}

#[test]
fn a_line_break_at_the_end_can_be_seen_and_deleted() {
    let _guard = lock();
    let mut rig = Rig::new(&["{}\n"], Language::Json);
    rig.focus(0);
    let _ = rig.page.editors[0].set_cursor(usize::MAX, usize::MAX);
    assert_eq!(rig.page.editors[0].cursor(), (1, 0), "the empty last line");
    rig.send(&[]);
    rig.send(&[input::named(Named::Backspace)]);
    assert_eq!(rig.text(0), "{}");
    // Everything deleted is an empty body, not a line break.
    let _ = rig.page.editors[0].set_text("{}\n");
    rig.command(0, Command::SelectAll);
    rig.send(&[input::named(Named::Backspace)]);
    assert_eq!(rig.text(0), "");
}

#[test]
fn replacing_everything_gives_exactly_the_new_text() {
    let _guard = lock();
    for old in ["", "old", "old\n", "a\nb\n\n", "a\r\nb\r\n"] {
        for new in ["", "new", "new\n", "x\ny", "x\n\ny\n\n"] {
            let mut rig = Rig::new(&[old], Language::Plain);
            let task = rig.page.editors[0].replace_all(new);
            rig.do_task(0, task);
            // The text keeps its kind of line break.
            let expected = if old.contains('\r') {
                new.replace('\n', "\r\n")
            } else {
                new.to_owned()
            };
            assert_eq!(rig.text(0), expected, "{old:?} by {new:?}");
            rig.command(0, Command::Undo);
            assert_eq!(rig.text(0), old, "{old:?} by {new:?}, undone");
            rig.command(0, Command::Redo);
            assert_eq!(rig.text(0), expected, "{old:?} by {new:?}, redone");
        }
    }
}

#[test]
fn pasted_line_breaks_become_those_of_the_text() {
    let _guard = lock();
    for (text, pasted, expected) in [
        ("z", "a\r\nb\r\n", "a\nb\nz"),
        ("z\r\ny", "a\r\nb\n", "a\r\nb\r\nz\r\ny"),
        ("z\ny", "a\rb", "a\nbz\ny"),
    ] {
        let mut rig = Rig::new(&[text], Language::Plain);
        rig.focus(0);
        rig.paste(0, pasted);
        assert_eq!(rig.text(0), expected, "{pasted:?} into {text:?}");
        rig.command(0, Command::Undo);
        assert_eq!(rig.text(0), text);
    }
}

#[test]
fn a_text_that_is_too_large_to_type_in_can_be_taken_out_again() {
    let _guard = lock();
    let long = "x".repeat(MAX_EDIT_LINE + 10);
    let huge = "0123456789\n".repeat(api_editor::limits::MAX_EDITABLE / 11 + 10);
    for (pasted, tier) in [(&long, Tier::LongLine), (&huge, Tier::ViewOnly)] {
        // Undo.
        let mut rig = Rig::new(&["short"], Language::Json);
        rig.focus(0);
        rig.paste(0, pasted);
        assert_eq!(rig.page.editors[0].tier(), tier);
        assert!(rig.page.editors[0].can_undo());
        rig.command(0, Command::Undo);
        assert_eq!(rig.text(0), "short", "{tier:?}: undo is locked");
        assert_eq!(rig.page.editors[0].tier(), Tier::Full);
        rig.command(0, Command::Redo);
        assert_eq!(rig.page.editors[0].tier(), tier);
        // Letters are not typed into it.
        let len = rig.text(0).len();
        rig.send(&[input::character('y')]);
        rig.send(&[input::named(Named::Backspace)]);
        rig.send(&[input::named(Named::Enter)]);
        rig.paste(0, "pasted");
        assert_eq!(rig.text(0).len(), len, "{tier:?}");
        // Select everything and delete it, cut it, or put another text there.
        for key in [Some(Named::Backspace), Some(Named::Delete), None] {
            rig.command(0, Command::SelectAll);
            match key {
                Some(key) => rig.send(&[input::named(key)]),
                None => rig.send(&[input::command('x')]),
            };
            assert!(rig.text(0).is_empty(), "{tier:?} {key:?}");
            assert_eq!(rig.page.editors[0].tier(), Tier::Full);
            rig.command(0, Command::Undo);
            assert_eq!(rig.page.editors[0].tier(), tier);
        }
        rig.command(0, Command::SelectAll);
        rig.paste(0, "{}");
        assert_eq!(rig.text(0), "{}");
        rig.type_text("[");
    }
}

#[test]
fn a_text_that_grows_piece_by_piece_reaches_its_limits() {
    let _guard = lock();
    // Each piece alone is below the limit for one line.
    let piece = "y".repeat(MAX_EDIT_LINE / 2 - 10);
    let mut rig = Rig::new(&["{}"], Language::Json);
    rig.focus(0);
    for expected in [Tier::Full, Tier::Full, Tier::LongLine] {
        rig.paste(0, &piece);
        assert_eq!(rig.page.editors[0].tier(), expected);
    }
    // Lines of a good length, but many of them.
    let lines = "0123456789\n".repeat(45_000);
    let _ = rig.page.editors[0].set_text("");
    for n in 1..=5 {
        rig.paste(0, &lines);
        let expected = Tier::of((lines.len() * n) as u64);
        assert_eq!(rig.page.editors[0].tier(), expected, "after {n} pieces");
    }
    // Two lines that become one.
    let half = "z".repeat(MAX_EDIT_LINE - 10);
    let _ = rig.page.editors[0].set_text(&format!("{half}\n{half}"));
    assert_eq!(rig.page.editors[0].tier(), Tier::Full);
    let _ = rig.page.editors[0].set_cursor(1, 0);
    rig.send(&[]);
    rig.send(&[input::named(Named::Backspace)]);
    assert_eq!(rig.page.editors[0].tier(), Tier::LongLine);
}

#[test]
fn the_edit_menu_knows_that_the_editor_has_the_keyboard() {
    use api_ui_kit::widget::field::EditCommand;
    use api_ui_kit::widget::text_focus::text_has_focus;
    let _guard = lock();
    let mut rig = Rig::new(&["one", "two"], Language::Plain);
    assert!(!text_has_focus());
    rig.focus(0);
    assert!(text_has_focus());
    assert!(rig.page.editors[0].is_focused() && !rig.page.editors[1].is_focused());
    let command = Command::from(EditCommand::SelectAll);
    rig.command(0, command);
    rig.command(0, EditCommand::Cut.into());
    assert_eq!(rig.text(0), "");
    // To the second editor, by code, then to the field of iced.
    let task = rig.page.editors[1].focus();
    rig.do_task(1, task);
    assert!(text_has_focus(), "known before the next frame");
    rig.send(&[]);
    assert!(!rig.page.editors[0].is_focused() && rig.page.editors[1].is_focused());
    rig.click(100.0, 415.0);
    rig.send(&[]);
    assert!(!text_has_focus());
    assert!(!rig.page.editors[1].is_focused());
}

#[test]
fn an_editor_that_was_away_does_not_share_the_keyboard() {
    use api_ui_kit::widget::text_focus::text_has_focus;
    let _guard = lock();
    let mut rig = Rig::new(&["one", "two"], Language::Plain);
    // Typing in the first tab, then the second tab is shown.
    rig.page.tab = Some(0);
    rig.send(&[]);
    rig.click(300.0, 50.0);
    rig.type_text("A");
    rig.page.tab = Some(1);
    rig.send(&[]);
    assert!(!rig.page.editors[0].is_focused());
    assert!(!text_has_focus());
    // Meanwhile something else got the keyboard. Back in the first tab, a
    // letter must not go to both.
    rig.page.tab = Some(0);
    rig.send(&[]);
    assert_eq!(rig.send(&[input::character('B')]).captured, [false]);
    assert!(rig.text(0).contains('A') && !rig.text(0).contains('B'));
    // The application gives the focus back, and the cursor is where it was.
    let task = rig.page.editors[0].focus();
    rig.do_task(0, task);
    rig.type_text("C");
    assert!(rig.text(0).contains("AC"), "{}", rig.text(0));
}

#[test]
fn matches_in_a_long_line_are_drawn_in_place_and_in_time() {
    let _guard = lock();
    let words = "needle and thréad, ";
    let rgb = |c: Color| {
        let [r, g, b, _] = c.into_rgba8();
        [r, g, b]
    };
    let soft = rgb(tokens::LIGHT.warning_soft);
    // Highlighted pixels in vertical strips of the first row.
    let strips = |rig: &mut Rig| -> Vec<usize> {
        (6..58)
            .map(|x| {
                let colors = rig.ui.colors(x as f32 * 10.0, 0.0, 10.0, 20.0);
                let highlight = colors.iter().find(|(c, _)| *c == soft);
                highlight.map_or(0, |(_, n)| *n)
            })
            .collect()
    };
    for query in [
        query("needle"),
        Query {
            whole_word: true,
            ..query("needle")
        },
        Query {
            regex: true,
            ..query("ne{2}dle")
        },
    ] {
        for wrap in [true, false] {
            let mut drawn = Vec::new();
            // The first has nothing outside the screen. The second has 400 KB
            // on one line.
            for repeat in [6, 21_000] {
                let mut rig = Rig::new(&["", ""], Language::Plain);
                rig.page.editors[0].set_wrap(wrap);
                let task = rig.page.editors[0].set_text(&words.repeat(repeat));
                rig.do_task(0, task);
                let task = rig.page.editors[0].find(&query);
                let start = std::time::Instant::now();
                rig.do_task(0, task);
                rig.send(&[]);
                let took = start.elapsed();
                // It was 1 to 8 seconds. The machine can be busy.
                assert!(took.as_millis() < 700, "{query:?}, {wrap}: {took:?}");
                let expected = repeat.min(api_editor::code::MAX_MATCHES);
                assert_eq!(rig.page.editors[0].found().matches, expected);
                drawn.push(strips(&mut rig));

                // The last match is drawn too, wherever it is in the line.
                let task = rig.page.editors[0].find_step(false);
                rig.do_task(0, task);
                // The first frame tells the editor where it was scrolled to.
                rig.send(&[]);
                rig.send(&[]);
                let current = rig.page.editors[0].found().current;
                assert_eq!(current, Some(expected - 1));
                let colors = rig.colors();
                let cursor = rig.page.editors[0].cursor();
                assert!(colors.contains(&soft), "{query:?}, {wrap}, {cursor:?}");
            }
            assert!(drawn[0].iter().sum::<usize>() > 500, "{query:?}, {wrap}");
            assert_eq!(drawn[0], drawn[1], "{query:?}, wrap {wrap}");
        }
    }
}

#[test]
fn beautify_on_a_worker_is_for_the_text_it_was_asked_for() {
    let _guard = lock();
    let raw = "{\"a\":[1,{{n}}]}";
    let mut rig = Rig::new(&[raw, raw], Language::Json);
    let wait = |rig: &Rig, i: usize| {
        let task = rig.page.editors[i].beautify_task();
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        let action = iced::futures::executor::block_on(stream.next());
        match action {
            Some(iced_runtime::Action::Output(formatted)) => formatted,
            _ => panic!("no result"),
        }
    };
    let formatted = wait(&rig, 0);
    assert!(!format!("{formatted:?}").contains("{{n}}"));

    // Neither the other tab nor a text that changed in the meantime takes it.
    let late = formatted.clone();
    let (_, changed) = rig.page.editors[1]
        .finish_beautify(formatted.clone())
        .unwrap();
    assert!(!changed && rig.text(1) == raw);
    let (task, changed) = rig.page.editors[0].finish_beautify(formatted).unwrap();
    rig.do_task(0, task);
    assert!(changed);
    assert!(rig.text(0).contains("\n        {{n}}\n"));
    rig.command(0, Command::Undo);
    assert_eq!(rig.text(0), raw, "one step");
    let (_, changed) = rig.page.editors[0].finish_beautify(late).unwrap();
    assert!(!changed && rig.text(0) == raw);

    let late = wait(&rig, 0);
    let _ = rig.page.editors[0].set_text("{\"other\":1}");
    let (_, changed) = rig.page.editors[0].finish_beautify(late).unwrap();
    assert!(!changed && rig.text(0) == "{\"other\":1}");

    let _ = rig.page.editors[0].set_text("{\"a\": [1, }");
    let broken = wait(&rig, 0);
    let error = rig.page.editors[0].finish_beautify(broken).err().unwrap();
    assert!(error.to_string().contains("line 1"));
    assert_eq!(rig.text(0), "{\"a\": [1, }");
}
