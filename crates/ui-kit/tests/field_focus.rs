//! Whether a text field has the focus, for the Edit menu.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use api_ui_kit::focus::{self, Move};
use api_ui_kit::layout::column;
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::button::plain;
use api_ui_kit::widget::field::{search_field, text_field};
use api_ui_kit::widget::popover::{popover, popup};
use api_ui_kit::widget::text_focus::{text_has_focus, watch};
use iced::advanced::widget::Id;
use iced::{Element, Task};

#[derive(Debug, Clone)]
enum Message {
    Typed(Action),
    Pressed,
    /// What the watcher reports.
    Text(bool),
    Popup(bool),
    Hide,
}

#[derive(Default)]
struct Form {
    name: Field,
    /// What the application knows.
    text_focus: bool,
    /// How often the watcher reported.
    reports: usize,
    popup: bool,
    hidden: bool,
}

impl App for Form {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        let list = self.popup.then(|| {
            popup(
                search_field("query", self.name.edit(), Message::Typed).id("query"),
                Message::Popup(false),
            )
        });
        let fields: Element<'_, Message> = if self.hidden {
            plain("Gone").into()
        } else {
            column![
                text_field("name", self.name.edit())
                    .id("name")
                    .on_action(Message::Typed),
                // Read only: a click gives it the focus and sends nothing.
                text_field("fixed", self.name.edit()).id("fixed"),
            ]
            .spacing(8)
            .into()
        };
        let page = column![
            fields,
            plain("Go").id("go").on_press(Message::Pressed),
            popover(
                plain("Open").id("open").on_press(Message::Popup(true)),
                list
            ),
        ]
        .spacing(8);
        watch(page, self.text_focus, Message::Text)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Typed(action) => {
                self.name.perform(&action, Instant::now());
            }
            Message::Text(found) => {
                self.text_focus = found;
                self.reports += 1;
            }
            Message::Popup(true) => {
                self.popup = true;
                return focus::go(Move::To(Id::from("query"))).discard();
            }
            Message::Popup(false) => self.popup = false,
            Message::Hide => self.hidden = true,
            Message::Pressed => {}
        }
        Task::none()
    }
}

fn open() -> Harness<Form> {
    Harness::new(Form::default(), (300.0, 300.0))
}

fn click(h: &mut Harness<Form>, id: &'static str) {
    let at = h.bounds(id).unwrap().center();
    h.click(at);
}

#[test]
fn the_application_hears_when_the_focus_enters_or_leaves_a_field() {
    let mut h = open();
    assert_eq!((h.app.text_focus, h.app.reports), (false, 0));

    click(&mut h, "name");
    assert_eq!((h.app.text_focus, h.app.reports), (true, 1));
    h.type_text("abc");
    assert_eq!(h.app.name.value(), "abc");
    assert_eq!(h.app.reports, 1, "typing reports nothing new");

    click(&mut h, "go");
    assert_eq!((h.app.text_focus, h.app.reports), (false, 2));
    assert!(!text_has_focus());
}

#[test]
fn a_move_of_the_focus_without_any_event_is_seen_with_the_next_frame() {
    let mut h = open();
    h.run(focus::go(Move::To("name".into())).discard());
    assert_eq!((h.app.text_focus, h.app.reports), (true, 1));
    h.run(focus::go(Move::To("go".into())).discard());
    assert_eq!((h.app.text_focus, h.app.reports), (false, 2));
}

#[test]
fn a_field_that_sends_nothing_counts_as_well() {
    let mut h = open();
    click(&mut h, "fixed");
    assert_eq!((h.app.text_focus, h.app.reports), (true, 1));
}

#[test]
fn a_field_in_a_popup_counts_as_well() {
    let mut h = open();
    click(&mut h, "open");
    h.step(&[]);
    assert_eq!(h.focused(), Some("query".into()));
    assert!(h.app.text_focus);
    // The popup closes with the field in it.
    h.send([Message::Popup(false)]);
    h.step(&[]);
    assert!(!h.app.text_focus);
}

#[test]
fn a_field_that_goes_away_with_the_focus_gives_it_up() {
    let mut h = open();
    click(&mut h, "name");
    assert!(h.app.text_focus);
    h.send([Message::Hide]);
    h.step(&[]);
    assert!(!text_has_focus());
    assert!(!h.app.text_focus);
}
