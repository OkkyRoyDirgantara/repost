//! Runs the key gate and the title bar without a window. iced_test's helpers cannot hold Cmd, but
//! raw keyboard events can, so the real widgets are tested with real modifiers.

use iced::advanced::clipboard::{Clipboard, Kind};
use iced::advanced::renderer::Headless;
use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::widget::{column, float, space, text_editor, text_input};
use iced::{Element, Event, Font, Pixels, Point, Size, Theme, Vector, mouse, window};
use iced_test::futures::futures::executor::block_on;
use iced_test::runtime::user_interface::{Cache, UserInterface};

use u2_window::commands::{self, CommandId, Os, Verdict};
use u2_window::key_gate::{Edit, EditRequest, KeyGate};
use u2_window::title_bar::{TitleBar, TitleBarEvent};

#[derive(Debug, Clone, PartialEq)]
enum Message {
    Text(String),
    Editor(text_editor::Action),
    Submit,
    Command(CommandId),
    Header(TitleBarEvent),
    Button,
}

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

impl Ui {
    fn new() -> Self {
        let renderer = block_on(<iced::Renderer as Headless>::new(
            Font::default(),
            Pixels(14.0),
            Some("tiny-skia"),
        ))
        .expect("software renderer");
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

fn press(key: Key, code: Code, text: &str, modifiers: Modifiers) -> Vec<Event> {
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
            repeat: false,
        }),
    ]
}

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
        .flat_map(|(c, code)| press(Key::Character(c.into()), code, c, modifiers))
        .collect();
    events.extend(press(
        Key::Named(Named::Enter),
        Code::Enter,
        "\r",
        modifiers,
    ));
    events
}

const SIX: [Message; 6] = [
    Message::Command(CommandId::Search),
    Message::Command(CommandId::Save),
    Message::Command(CommandId::Find),
    Message::Command(CommandId::NewTab),
    Message::Command(CommandId::CloseTab),
    Message::Command(CommandId::Send),
];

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

fn gate(content: Element<'_, Message>, request: Option<EditRequest>) -> Element<'_, Message> {
    KeyGate::new(
        content,
        |key, physical, modifiers, repeat| match commands::gate(
            Os::CURRENT,
            key,
            physical,
            modifiers,
            repeat,
        ) {
            Verdict::Run(id) => Verdict::Run(Message::Command(id)),
            Verdict::Swallow => Verdict::Swallow,
            Verdict::Pass => Verdict::Pass,
        },
    )
    .edit(request)
    .into()
}

type View = for<'a> fn(&'a str) -> Element<'a, Message>;

const IN_FIELD: Point = Point::new(50.0, 12.0);
const IN_FLOAT: Point = Point::new(50.0, 72.0);
const FRAME: fn() -> Event =
    || Event::Window(window::Event::RedrawRequested(std::time::Instant::now()));

#[test]
fn without_the_gate_shortcuts_type_letters() {
    let mut ui = Ui::new();
    ui.click(field(""), IN_FIELD);
    let messages = ui.step(field(""), &six(Modifiers::COMMAND));
    assert!(
        messages.contains(&Message::Text("k".into())),
        "{messages:?}"
    );
    assert!(messages.contains(&Message::Submit));
}

#[test]
fn the_gate_takes_shortcuts_before_a_field_and_an_overlay() {
    for (view, at) in [(field as View, IN_FIELD), (floating as View, IN_FLOAT)] {
        let mut ui = Ui::new();
        ui.click(gate(view("abc"), None), at);
        // The field really has the focus: plain letters arrive.
        let typed = ui.step(
            gate(view("abc"), None),
            &press(
                Key::Character("d".into()),
                Code::KeyD,
                "d",
                Modifiers::empty(),
            ),
        );
        assert_eq!(typed.len(), 1, "{typed:?}");
        assert_eq!(
            ui.step(gate(view("abc"), None), &six(Modifiers::COMMAND)),
            SIX
        );
    }
}

#[test]
fn the_gate_takes_shortcuts_before_the_editor() {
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
    let mut ui = Ui::new();
    ui.click(view(), IN_FIELD);
    let typed = ui.step(
        view(),
        &press(
            Key::Character("d".into()),
            Code::KeyD,
            "d",
            Modifiers::empty(),
        ),
    );
    assert!(matches!(typed[..], [Message::Editor(_)]), "{typed:?}");
    assert_eq!(ui.step(view(), &six(Modifiers::COMMAND)), SIX);
}

#[test]
fn an_edit_request_runs_exactly_once_in_a_field_and_in_an_overlay() {
    for (view, at) in [(field as View, IN_FIELD), (floating as View, IN_FLOAT)] {
        let mut ui = Ui::new();
        ui.click(gate(view("abc"), None), at);

        let all = Some(EditRequest {
            seq: 1,
            edit: Edit::SelectAll,
        });
        assert_eq!(ui.step(gate(view("abc"), all), &[FRAME()]), []);

        // The view is rebuilt three times with the same request.
        let cut = Some(EditRequest {
            seq: 2,
            edit: Edit::Cut,
        });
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
}

#[test]
fn a_request_without_a_focused_field_is_dropped() {
    let mut ui = Ui::new();
    ui.clipboard.0 = Some("late".into());
    let paste = Some(EditRequest {
        seq: 1,
        edit: Edit::Paste,
    });
    ui.step(gate(field(""), None), &[FRAME()]);
    assert_eq!(ui.step(gate(field(""), paste), &[FRAME()]), []);
    ui.click(gate(field(""), paste), IN_FIELD);
    assert_eq!(ui.step(gate(field(""), paste), &[FRAME()]), []);
}

#[test]
fn title_bar_reports_a_double_click_without_a_second_drag() {
    let view = || {
        Element::from(TitleBar::new(
            column![
                iced::widget::button(space().width(80).height(20)).on_press(Message::Button),
                space().width(400).height(60),
            ],
            Message::Header,
        ))
    };
    let empty = Point::new(300.0, 60.0);
    let mut ui = Ui::new();
    let drag = [Message::Header(TitleBarEvent::Drag)];
    let double = [Message::Header(TitleBarEvent::DoubleClick)];
    assert_eq!(ui.click(view(), empty), drag);
    assert_eq!(ui.click(view(), empty), double);
    // A third click starts over instead of zooming back.
    assert_eq!(ui.click(view(), empty), drag);
    // Two clicks far apart are two drags.
    assert_eq!(ui.click(view(), Point::new(200.0, 60.0)), drag);
    assert_eq!(ui.click(view(), Point::new(20.0, 15.0)), [Message::Button]);
}
