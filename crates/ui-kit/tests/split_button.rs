//! A split button whose action is not always there: Save while nothing has changed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::focus::{self, Move};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::button::split_maybe;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use iced::{Element, Point, Task};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Message {
    Act,
    Menu,
}

#[derive(Default)]
struct Page {
    can_act: bool,
    seen: Vec<Message>,
}

impl App for Page {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        split_maybe(
            "save",
            "Save",
            false,
            self.can_act.then_some(Message::Act),
            Message::Menu,
        )
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        self.seen.push(message);
        Task::none()
    }
}

fn page(can_act: bool) -> Harness<Page> {
    Harness::new(
        Page {
            can_act,
            seen: Vec::new(),
        },
        (300.0, 100.0),
    )
}

fn focus_it(h: &mut Harness<Page>) {
    let task = focus::go(Move::To(Id::from("save"))).discard();
    h.run(task);
    assert_eq!(h.focused(), Some(Id::from("save")));
}

#[test]
fn with_an_action_the_text_acts_and_the_arrow_opens_the_menu() {
    let mut h = page(true);
    let bounds = h.bounds("save").unwrap();
    h.click(Point::new(bounds.x + 12.0, bounds.center_y()));
    h.click(Point::new(bounds.x + bounds.width - 8.0, bounds.center_y()));
    assert_eq!(h.app.seen, [Message::Act, Message::Menu]);

    h.app.seen.clear();
    focus_it(&mut h);
    h.key(Named::Enter, Modifiers::empty());
    h.key(Named::ArrowDown, Modifiers::empty());
    assert_eq!(h.app.seen, [Message::Act, Message::Menu]);
}

#[test]
fn without_an_action_only_the_menu_is_left_and_the_keyboard_still_reaches_it() {
    let mut h = page(false);
    let bounds = h.bounds("save").unwrap();
    h.click(Point::new(bounds.x + 12.0, bounds.center_y()));
    assert!(h.app.seen.is_empty(), "the dimmed text does nothing");
    h.click(Point::new(bounds.x + bounds.width - 8.0, bounds.center_y()));
    assert_eq!(h.app.seen, [Message::Menu]);

    h.app.seen.clear();
    focus_it(&mut h);
    h.key(Named::Enter, Modifiers::empty());
    h.key(Named::ArrowDown, Modifiers::empty());
    assert_eq!(h.app.seen, [Message::Menu, Message::Menu]);
}
