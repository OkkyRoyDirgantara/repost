//! Runs the key gate and the title bar without a window. iced_test's helpers cannot hold Cmd, but
//! raw keyboard events can, so the real widgets are tested with real modifiers.
//!
//! `ICED_TEST_BACKEND` selects one renderer. Without it, every test runs on `tiny-skia` and then
//! on `wgpu`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use iced::advanced::clipboard::{Clipboard, Kind};
use iced::advanced::renderer::Headless;
use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::widget::{column, float, space, text_editor, text_input};
use iced::{Element, Event, Font, Pixels, Point, Size, Theme, Vector, mouse, window};
use iced_test::futures::futures::executor::block_on;
use iced_test::runtime::user_interface::{Cache, UserInterface};

use api_app::commands::{self, CommandId, Facts, Os};
use api_app::key_gate::{Edit, EditRequest, KeyGate};
use api_app::title_bar::{TitleBar, TitleBarEvent};

#[derive(Debug, Clone, PartialEq)]
enum Message {
    Text(String),
    Editor(text_editor::Action),
    Submit,
    Command(CommandId),
    Header(TitleBarEvent),
    Button,
}

/// The clipboard of the tests. The real one is never touched.
#[derive(Default)]
struct Memory(Option<String>, u32);
impl Clipboard for Memory {
    fn read(&self, _: Kind) -> Option<String> {
        self.0.clone()
    }
    fn write(&mut self, _: Kind, contents: String) {
        self.0 = Some(contents);
        self.1 += 1;
    }
}

/// A user interface that is rebuilt before every step, as iced does after every message.
struct Ui {
    cache: Option<Cache>,
    renderer: iced::Renderer,
    clipboard: Memory,
    cursor: mouse::Cursor,
}

/// Runs `test` once per renderer.
fn on_each_backend(test: impl Fn(&mut dyn FnMut() -> Ui)) {
    let chosen = std::env::var("ICED_TEST_BACKEND").ok();
    let backends: Vec<&str> = match &chosen {
        Some(backend) => vec![backend.as_str()],
        None => vec!["tiny-skia", "wgpu"],
    };
    for backend in backends {
        let mut new_ui = || Ui::new(backend);
        test(&mut new_ui);
    }
}

impl Ui {
    fn new(backend: &str) -> Self {
        let renderer = block_on(<iced::Renderer as Headless>::new(
            Font::default(),
            Pixels(14.0),
            Some(backend),
        ))
        .unwrap_or_else(|| panic!("no renderer without a window for {backend}"));
        Self {
            cache: Some(Cache::default()),
            renderer,
            clipboard: Memory::default(),
            cursor: mouse::Cursor::Unavailable,
        }
    }

    fn step(&mut self, view: Element<'_, Message>, events: &[Event]) -> Vec<Message> {
        let mut messages = Vec::new();
        let cache = self.cache.take().unwrap_or_default();
        let mut ui: UserInterface<'_, Message, Theme, iced::Renderer> =
            UserInterface::build(view, Size::new(400.0, 200.0), cache, &mut self.renderer);
        let _ = ui.update(
            events,
            self.cursor,
            &mut self.renderer,
            &mut self.clipboard,
            &mut messages,
        );
        self.cache = Some(ui.into_cache());
        messages
    }

    fn click(&mut self, view: Element<'_, Message>, at: Point) -> Vec<Message> {
        self.cursor = mouse::Cursor::Available(at);
        self.step(
            view,
            &[
                Event::Mouse(mouse::Event::CursorMoved { position: at }),
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
        )
    }
}

fn press_or_hold(
    key: Key,
    code: Code,
    text: &str,
    modifiers: Modifiers,
    repeat: bool,
) -> Vec<Event> {
    vec![
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: Physical::Code(code),
            location: Location::Standard,
            modifiers,
            // winit reports the letter as text even while Cmd is held.
            text: Some(text.into()),
            repeat,
        }),
    ]
}

fn press(key: Key, code: Code, text: &str, modifiers: Modifiers) -> Vec<Event> {
    press_or_hold(key, code, text, modifiers, false)
}

fn letter(c: &str, code: Code, modifiers: Modifiers) -> Vec<Event> {
    press(Key::Character(c.into()), code, c, modifiers)
}

/// Cmd+K, S, F, T, W and Cmd+Enter, the shortcuts that typed text in iced 0.14.
const SIX: [CommandId; 6] = [
    CommandId::Search,
    CommandId::Save,
    CommandId::Find,
    CommandId::NewTab,
    CommandId::CloseTab,
    CommandId::Send,
];

fn six(modifiers: Modifiers) -> Vec<Event> {
    let letters = [
        ("k", Code::KeyK),
        ("s", Code::KeyS),
        ("f", Code::KeyF),
        ("t", Code::KeyT),
        ("w", Code::KeyW),
    ];
    let mut events: Vec<Event> = letters
        .into_iter()
        .flat_map(|(c, code)| letter(c, code, modifiers))
        .collect();
    events.extend(press(
        Key::Named(Named::Enter),
        Code::Enter,
        "\r",
        modifiers,
    ));
    events
}

/// A request tab with the focus in a field that Find can search.
const FACTS: Facts = Facts::TAB
    .with(Facts::REQUEST)
    .with(Facts::SAVABLE)
    .with(Facts::TEXT)
    .with(Facts::SEARCHABLE);

/// What the six shortcuts run. Commands of a later milestone are disabled and run nothing.
fn six_that_run(facts: Facts) -> Vec<Message> {
    SIX.into_iter()
        .filter(|id| commands::command(*id).is_enabled(facts))
        .map(Message::Command)
        .collect()
}

fn field(value: &str) -> Element<'_, Message> {
    text_input("", value)
        .on_input(Message::Text)
        .on_submit(Message::Submit)
        .into()
}

/// The same field, drawn as an overlay like a popover or a dialog.
fn floating(value: &str) -> Element<'_, Message> {
    float(field(value))
        .translate(|_, _| Vector::new(0.0, 60.0))
        .into()
}

fn gate_with(
    facts: Facts,
    content: Element<'_, Message>,
    request: Option<EditRequest>,
) -> Element<'_, Message> {
    KeyGate::new(content, move |key, physical, modifiers, repeat| {
        commands::gate(Os::CURRENT, facts, key, physical, modifiers, repeat).map(Message::Command)
    })
    .edit(request)
    .into()
}

fn gate(content: Element<'_, Message>, request: Option<EditRequest>) -> Element<'_, Message> {
    gate_with(FACTS, content, request)
}

type View = for<'a> fn(&'a str) -> Element<'a, Message>;

const IN_FIELD: Point = Point::new(50.0, 12.0);
const IN_FLOAT: Point = Point::new(50.0, 72.0);
const FRAME: fn() -> Event =
    || Event::Window(window::Event::RedrawRequested(std::time::Instant::now()));

#[test]
fn without_the_gate_shortcuts_type_letters() {
    on_each_backend(|new_ui| {
        let mut ui = new_ui();
        ui.click(field(""), IN_FIELD);
        let messages = ui.step(field(""), &six(Modifiers::COMMAND));
        assert!(
            messages.contains(&Message::Text("k".into())),
            "{messages:?}"
        );
        assert!(messages.contains(&Message::Submit));
    });
}

#[test]
fn the_gate_takes_shortcuts_before_a_field_and_an_overlay() {
    on_each_backend(|new_ui| {
        for (view, at) in [(field as View, IN_FIELD), (floating as View, IN_FLOAT)] {
            let mut ui = new_ui();
            ui.click(gate(view("abc"), None), at);
            // The field really has the focus: plain letters arrive.
            let typed = ui.step(
                gate(view("abc"), None),
                &letter("d", Code::KeyD, Modifiers::empty()),
            );
            assert_eq!(typed.len(), 1, "{typed:?}");
            // Nothing is typed, and nothing is submitted: only commands come out.
            let ran = ui.step(gate(view("abc"), None), &six(Modifiers::COMMAND));
            assert_eq!(ran, six_that_run(FACTS));
            assert!(
                ran.contains(&Message::Command(CommandId::Search)),
                "{ran:?}"
            );
        }
    });
}

#[test]
fn the_gate_takes_shortcuts_before_the_editor() {
    on_each_backend(|new_ui| {
        let content = text_editor::Content::with_text("abc");
        let view = || {
            gate(
                text_editor(&content)
                    .on_action(Message::Editor)
                    .height(50)
                    .into(),
                None,
            )
        };
        let mut ui = new_ui();
        ui.click(view(), IN_FIELD);
        let typed = ui.step(view(), &letter("d", Code::KeyD, Modifiers::empty()));
        assert!(matches!(typed[..], [Message::Editor(_)]), "{typed:?}");
        // Cmd+Enter adds no line.
        assert_eq!(
            ui.step(view(), &six(Modifiers::COMMAND)),
            six_that_run(FACTS)
        );
    });
}

#[test]
fn a_disabled_command_runs_nothing_and_types_nothing() {
    on_each_backend(|new_ui| {
        // Nothing to save, and a dialog on top: only Quit and text editing are left.
        let facts = Facts::TEXT | Facts::DIALOG;
        let mut ui = new_ui();
        ui.click(gate_with(facts, field("abc"), None), IN_FIELD);
        let typed = ui.step(
            gate_with(facts, field("abc"), None),
            &letter("d", Code::KeyD, Modifiers::empty()),
        );
        assert_eq!(typed, [Message::Text("abcd".into())]);
        assert_eq!(
            ui.step(
                gate_with(facts, field("abc"), None),
                &six(Modifiers::COMMAND)
            ),
            []
        );
        assert_eq!(
            ui.step(
                gate_with(facts, field("abc"), None),
                &letter("q", Code::KeyQ, Modifiers::COMMAND)
            ),
            [Message::Command(CommandId::Quit)]
        );
    });
}

#[test]
fn a_held_key_runs_a_command_once_and_never_types() {
    on_each_backend(|new_ui| {
        let mut ui = new_ui();
        ui.click(gate(field("abc"), None), IN_FIELD);
        let save = |repeat| {
            press_or_hold(
                Key::Character("s".into()),
                Code::KeyS,
                "s",
                Modifiers::COMMAND,
                repeat,
            )
        };
        let mut held = save(false);
        for _ in 0..5 {
            held.extend(save(true));
        }
        assert_eq!(
            ui.step(gate(field("abc"), None), &held),
            [Message::Command(CommandId::Save)]
        );
        // Undo is one of the three that repeat.
        let undo = |repeat| {
            press_or_hold(
                Key::Character("z".into()),
                Code::KeyZ,
                "z",
                Modifiers::COMMAND,
                repeat,
            )
        };
        let mut held = undo(false);
        held.extend(undo(true));
        held.extend(undo(true));
        assert_eq!(
            ui.step(gate(field("abc"), None), &held),
            vec![Message::Command(CommandId::Undo); 3]
        );
    });
}

#[test]
fn an_edit_request_runs_exactly_once_in_a_field_and_in_an_overlay() {
    on_each_backend(|new_ui| {
        for (view, at) in [(field as View, IN_FIELD), (floating as View, IN_FLOAT)] {
            let mut ui = new_ui();
            ui.click(gate(view("abc"), None), at);

            let all = Some(EditRequest {
                seq: 1,
                edit: Edit::SelectAll,
            });
            assert_eq!(ui.step(gate(view("abc"), all), &[FRAME()]), []);

            // The view is rebuilt three times with the same request.
            let cut = all.map(|request| request.next(Edit::Cut));
            let first = ui.step(gate(view("abc"), cut), &[FRAME()]);
            assert_eq!(first, [Message::Text(String::new())]);
            assert_eq!(ui.clipboard.0.as_deref(), Some("abc"));
            assert_eq!(ui.step(gate(view(""), cut), &[FRAME(), FRAME()]), []);
            assert_eq!(ui.clipboard.1, 1);

            let paste = |seq| {
                Some(EditRequest {
                    seq,
                    edit: Edit::Paste,
                })
            };
            assert_eq!(
                ui.step(gate(view(""), paste(3)), &[FRAME()]),
                [Message::Text("abc".into())]
            );
            // New clipboard text must win over the text `text_input` remembers while V is held.
            ui.clipboard.0 = Some("→ é 漢".into());
            assert_eq!(
                ui.step(gate(view("abc"), paste(4)), &[FRAME()]),
                [Message::Text("abc→ é 漢".into())]
            );
            assert_eq!(ui.step(gate(view("abc→ é 漢"), paste(4)), &[FRAME()]), []);
        }
    });
}

#[test]
fn a_request_without_a_focused_field_is_dropped() {
    on_each_backend(|new_ui| {
        let mut ui = new_ui();
        ui.clipboard.0 = Some("late".into());
        let paste = Some(EditRequest {
            seq: 1,
            edit: Edit::Paste,
        });
        ui.step(gate(field(""), None), &[FRAME()]);
        assert_eq!(ui.step(gate(field(""), paste), &[FRAME()]), []);
        ui.click(gate(field(""), paste), IN_FIELD);
        assert_eq!(ui.step(gate(field(""), paste), &[FRAME()]), []);
    });
}

/// A text editor inside the gate, the widget that swallows most keys.
fn editor(content: &text_editor::Content) -> Element<'_, Message> {
    gate(
        text_editor(content)
            .on_action(Message::Editor)
            .height(50)
            .into(),
        None,
    )
}

#[test]
fn a_command_key_that_is_no_command_types_nothing() {
    // iced 0.14 types "j" on Cmd+J, "n" on Cmd+N and "1" on Cmd+1, like it does for Cmd+K.
    // No command has these keys, and they must still not end up in the text.
    let strays = [
        ("j", Code::KeyJ, Modifiers::LOGO),
        ("n", Code::KeyN, Modifiers::LOGO),
        ("o", Code::KeyO, Modifiers::LOGO),
        ("1", Code::Digit1, Modifiers::LOGO),
        ("r", Code::KeyR, Modifiers::LOGO.union(Modifiers::SHIFT)),
        // Option+V is "√" on a US keyboard; with Cmd held it is no paste and no text.
        ("v", Code::KeyV, Modifiers::LOGO.union(Modifiers::ALT)),
    ];
    on_each_backend(|new_ui| {
        // Control: without the gate the letter is typed.
        let mut ui = new_ui();
        ui.click(field("abc"), IN_FIELD);
        assert_eq!(
            ui.step(field("abc"), &letter("j", Code::KeyJ, Modifiers::LOGO)),
            [Message::Text("abcj".into())]
        );

        for (view, at) in [(field as View, IN_FIELD), (floating as View, IN_FLOAT)] {
            let mut ui = new_ui();
            ui.click(gate(view("abc"), None), at);
            for (c, code, modifiers) in strays {
                assert_eq!(
                    ui.step(gate(view("abc"), None), &letter(c, code, modifiers)),
                    [],
                    "{c} with {modifiers:?}"
                );
            }
            // The space bar is a named key and types all the same.
            let space = press(Key::Named(Named::Space), Code::Space, " ", Modifiers::LOGO);
            assert_eq!(ui.step(gate(view("abc"), None), &space), [], "Cmd+Space");
            // The field still works: a plain letter arrives.
            let typed = ui.step(
                gate(view("abc"), None),
                &letter("d", Code::KeyD, Modifiers::empty()),
            );
            assert_eq!(typed.len(), 1, "{typed:?}");
        }

        let content = text_editor::Content::with_text("abc");
        let mut ui = new_ui();
        ui.click(editor(&content), IN_FIELD);
        for (c, code, modifiers) in strays {
            assert_eq!(
                ui.step(editor(&content), &letter(c, code, modifiers)),
                [],
                "{c} with {modifiers:?} in the editor"
            );
        }
    });
}

const ALL_FACTS: [Facts; 10] = [
    Facts::TAB,
    Facts::REQUEST,
    Facts::SAVABLE,
    Facts::CLOSED_TAB,
    Facts::TEXT,
    Facts::SEARCHABLE,
    Facts::EDITOR,
    Facts::RESPONSE,
    Facts::DELETED,
    Facts::DIALOG,
];

/// A small random number source, so that a failing run can be repeated with its seed.
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
}

#[test]
fn a_storm_of_keys_never_types_with_command_held_and_runs_only_what_is_enabled() {
    let keys: Vec<(Key, Code, &str)> = vec![
        (Key::Character("a".into()), Code::KeyA, "a"),
        (Key::Character("c".into()), Code::KeyC, "c"),
        (Key::Character("j".into()), Code::KeyJ, "j"),
        (Key::Character("k".into()), Code::KeyK, "k"),
        (Key::Character("s".into()), Code::KeyS, "s"),
        (Key::Character("S".into()), Code::KeyS, "S"),
        (Key::Character("z".into()), Code::KeyZ, "z"),
        (Key::Character("1".into()), Code::Digit1, "1"),
        (Key::Character("\\".into()), Code::Backslash, "\\"),
        (Key::Character("é".into()), Code::KeyE, "é"),
        (Key::Character("😀".into()), Code::KeyG, "😀"),
        (Key::Character("".into()), Code::KeyQ, ""),
        (Key::Named(Named::Enter), Code::Enter, "\r"),
        (Key::Named(Named::Tab), Code::Tab, "\t"),
        (Key::Named(Named::Escape), Code::Escape, "\u{1b}"),
        (Key::Named(Named::Backspace), Code::Backspace, "\u{8}"),
        (Key::Named(Named::Delete), Code::Delete, "\u{7f}"),
        (Key::Named(Named::ArrowLeft), Code::ArrowLeft, ""),
        (Key::Named(Named::Home), Code::Home, ""),
        (Key::Named(Named::F6), Code::F6, ""),
        (Key::Named(Named::Space), Code::Space, " "),
        (Key::Unidentified, Code::Fn, ""),
    ];
    let rounds: usize = std::env::var("API_APP_FUZZ_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(4_000);
    on_each_backend(|new_ui| {
        for seed in [0x9E37_79B9_7F4A_7C15_u64, 0xD1B5_4A32_D192_ED03] {
            let mut dice = Dice(seed);
            let mut ui = new_ui();
            let mut value = String::from("abc");
            let (mut typed, mut ran) = (0, 0);
            for round in 0..rounds {
                // Escape and Tab take the focus away; a click brings it back.
                if round == 0 || dice.chance(4) {
                    ui.click(gate(field(&value), None), IN_FIELD);
                }
                let (key, code, text) = keys[dice.below(keys.len())].clone();
                let mut modifiers = Modifiers::empty();
                for (one_in, modifier) in [
                    (3, Modifiers::LOGO),
                    (5, Modifiers::CTRL),
                    (5, Modifiers::ALT),
                    (4, Modifiers::SHIFT),
                ] {
                    if dice.chance(one_in) {
                        modifiers |= modifier;
                    }
                }
                let repeat = dice.chance(4);
                let mut facts = Facts::NONE;
                for fact in ALL_FACTS {
                    if dice.chance(2) {
                        facts = facts.with(fact);
                    }
                }
                let mut events = press_or_hold(key.clone(), code, text, modifiers, repeat);
                if dice.chance(6) {
                    events.push(Event::Keyboard(keyboard::Event::KeyReleased {
                        key: key.clone(),
                        modified_key: key.clone(),
                        physical_key: Physical::Code(code),
                        location: Location::Standard,
                        modifiers,
                    }));
                }
                if dice.chance(20) {
                    events.push(Event::Window(window::Event::Unfocused));
                    events.push(Event::Window(window::Event::Focused));
                }
                let before = value.clone();
                let messages = ui.step(gate_with(facts, field(&value), None), &events);
                let what = || {
                    format!(
                        "seed {seed:#x} round {round}: {key:?} {modifiers:?} repeat {repeat} {facts:?} -> {messages:?}"
                    )
                };

                let commands: Vec<CommandId> = messages
                    .iter()
                    .filter_map(|message| match message {
                        Message::Command(id) => Some(*id),
                        _ => None,
                    })
                    .collect();
                assert!(commands.len() <= 1, "{}", what());
                for id in &commands {
                    let command = commands::command(*id);
                    assert!(command.is_enabled(facts), "{}", what());
                    assert!(!repeat || command.repeats, "{}", what());
                }
                for message in &messages {
                    if let Message::Text(new) = message {
                        value.clone_from(new);
                    }
                }
                // With Cmd held a key may delete (Cmd+Backspace) but never adds a letter. Cut
                // and paste are not among the keys, and the clipboard of the test is empty.
                if modifiers.logo() {
                    assert!(
                        value.chars().count() <= before.chars().count(),
                        "{before:?} became {value:?}, {}",
                        what()
                    );
                }
                // A command is never typed as well.
                if !commands.is_empty() {
                    assert_eq!(value, before, "{}", what());
                }
                typed += usize::from(value != before);
                ran += commands.len();
                if value.len() > 64 {
                    value.truncate(value.char_indices().nth(8).map_or(0, |(at, _)| at));
                }
            }
            // The storm really typed and really ran commands, or it has shown nothing.
            assert!(
                typed > rounds / 20,
                "only {typed} of {rounds} keys changed the text"
            );
            assert!(
                ran > rounds / 100,
                "only {ran} of {rounds} keys ran a command"
            );
        }
    });
}

#[test]
fn text_typed_with_option_or_shift_still_arrives() {
    // The gate must not take more than command keys: Option+E is an accent on macOS, AltGr
    // (Ctrl+Alt) types on Windows and Linux, Shift types capitals.
    on_each_backend(|new_ui| {
        let mut ui = new_ui();
        ui.click(gate(field(""), None), IN_FIELD);
        for (key, text, code, modifiers) in [
            ("e", "é", Code::KeyE, Modifiers::ALT),
            ("q", "@", Code::KeyQ, Modifiers::CTRL.union(Modifiers::ALT)),
            ("s", "S", Code::KeyS, Modifiers::SHIFT),
            ("f", "Ï", Code::KeyF, Modifiers::SHIFT.union(Modifiers::ALT)),
        ] {
            let events = press(Key::Character(key.into()), code, text, modifiers);
            let typed = ui.step(gate(field(""), None), &events);
            // Shift+Alt+F is Beautify on Windows and Linux, and text on macOS.
            if text == "Ï" && Os::CURRENT == Os::Other {
                assert_eq!(typed, [], "a disabled command types nothing");
            } else {
                assert_eq!(typed, [Message::Text(text.into())], "{modifiers:?}");
            }
        }
    });
}

#[test]
fn f6_and_control_tab_work_from_inside_a_field_and_an_editor() {
    // ui-spec section 11: F6 also works from inside the editor, so that nobody is trapped.
    let leave = || {
        let mut events = press(Key::Named(Named::F6), Code::F6, "", Modifiers::empty());
        events.extend(press(Key::Named(Named::F6), Code::F6, "", Modifiers::SHIFT));
        events.extend(press(
            Key::Named(Named::Tab),
            Code::Tab,
            "\t",
            Modifiers::CTRL,
        ));
        events.extend(press(
            Key::Named(Named::Tab),
            Code::Tab,
            "\t",
            Modifiers::CTRL.union(Modifiers::SHIFT),
        ));
        events
    };
    let expected = [
        Message::Command(CommandId::NextArea),
        Message::Command(CommandId::PreviousArea),
        Message::Command(CommandId::NextTab),
        Message::Command(CommandId::PreviousTab),
    ];
    on_each_backend(|new_ui| {
        let content = text_editor::Content::with_text("abc");
        let mut ui = new_ui();
        ui.click(editor(&content), IN_FIELD);
        assert_eq!(ui.step(editor(&content), &leave()), expected);

        for (view, at) in [(field as View, IN_FIELD), (floating as View, IN_FLOAT)] {
            let mut ui = new_ui();
            ui.click(gate(view("abc"), None), at);
            assert_eq!(ui.step(gate(view("abc"), None), &leave()), expected);
        }

        // Behind a dialog the same keys do nothing: the focus stays inside the dialog.
        let facts = FACTS | Facts::DIALOG;
        let mut ui = new_ui();
        ui.click(gate_with(facts, field("abc"), None), IN_FIELD);
        assert_eq!(ui.step(gate_with(facts, field("abc"), None), &leave()), []);
    });
}

#[test]
fn a_plain_tab_and_escape_are_left_to_the_widgets() {
    // The focus system of the ui kit handles them; the gate must let them through.
    on_each_backend(|new_ui| {
        let seen = std::cell::Cell::new(0);
        let view = || -> Element<'_, Message> {
            KeyGate::new(field("abc"), |key, physical, modifiers, repeat| {
                let verdict = commands::gate(Os::CURRENT, FACTS, key, physical, modifiers, repeat);
                if verdict == commands::Verdict::Pass {
                    seen.set(seen.get() + 1);
                }
                verdict.map(Message::Command)
            })
            .into()
        };
        let mut ui = new_ui();
        ui.click(view(), IN_FIELD);
        let mut events = press(Key::Named(Named::Tab), Code::Tab, "\t", Modifiers::empty());
        events.extend(press(
            Key::Named(Named::Tab),
            Code::Tab,
            "\t",
            Modifiers::SHIFT,
        ));
        // Enter comes before Escape, which takes the focus away.
        events.extend(press(
            Key::Named(Named::Enter),
            Code::Enter,
            "\r",
            Modifiers::empty(),
        ));
        events.extend(press(
            Key::Named(Named::Escape),
            Code::Escape,
            "",
            Modifiers::empty(),
        ));
        let messages = ui.step(view(), &events);
        assert_eq!(seen.get(), 4);
        // Enter still submits the field.
        assert!(messages.contains(&Message::Submit), "{messages:?}");
    });
}

#[test]
fn the_edit_commands_of_the_menu_map_to_edit_requests() {
    let first = EditRequest::START.next(Edit::Paste);
    assert_eq!((first.seq, first.edit), (1, Edit::Paste));
    assert_eq!(first.next(Edit::Cut).seq, 2);
    assert_eq!(Edit::from_command(CommandId::Cut), Some(Edit::Cut));
    assert_eq!(Edit::from_command(CommandId::Copy), Some(Edit::Copy));
    assert_eq!(Edit::from_command(CommandId::Paste), Some(Edit::Paste));
    assert_eq!(
        Edit::from_command(CommandId::SelectAll),
        Some(Edit::SelectAll)
    );
    // Undo belongs to the owner of the field, not to the widget.
    assert_eq!(Edit::from_command(CommandId::Undo), None);
    assert_eq!(Edit::from_command(CommandId::Save), None);
}

fn header(interval: Option<Duration>) -> Element<'static, Message> {
    let bar = TitleBar::new(
        column![
            iced::widget::button(space().width(80).height(20)).on_press(Message::Button),
            space().width(400).height(60),
        ],
        Message::Header,
    );
    match interval {
        Some(interval) => bar.double_click_within(interval).into(),
        None => bar.into(),
    }
}

#[test]
fn title_bar_reports_a_double_click_without_a_second_drag() {
    on_each_backend(|new_ui| {
        let view = || header(None);
        let empty = Point::new(300.0, 60.0);
        let mut ui = new_ui();
        let drag = [Message::Header(TitleBarEvent::Drag)];
        let double = [Message::Header(TitleBarEvent::DoubleClick)];
        assert_eq!(ui.click(view(), empty), drag);
        assert_eq!(ui.click(view(), empty), double);
        // A third click starts over instead of zooming back.
        assert_eq!(ui.click(view(), empty), drag);
        // Two clicks far apart are two drags.
        assert_eq!(ui.click(view(), Point::new(200.0, 60.0)), drag);
        // A button in the header keeps its click.
        assert_eq!(ui.click(view(), Point::new(20.0, 15.0)), [Message::Button]);
    });
}

#[test]
fn two_slow_clicks_on_the_title_bar_are_two_drags() {
    on_each_backend(|new_ui| {
        let view = || header(Some(Duration::from_millis(20)));
        let empty = Point::new(300.0, 60.0);
        let mut ui = new_ui();
        let drag = [Message::Header(TitleBarEvent::Drag)];
        assert_eq!(ui.click(view(), empty), drag);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(ui.click(view(), empty), drag);
    });
}
