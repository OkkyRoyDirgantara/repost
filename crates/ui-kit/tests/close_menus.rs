//! What starts from a shortcut while a menu is open gets the keyboard: the menu closes.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::focus::{self, Move};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::button::secondary;
use api_ui_kit::widget::dropdown;
use iced::advanced::widget::Id;
use iced::{Element, Task};

struct Page;

impl App for Page {
    type Message = ();

    fn view(&self) -> Element<'_, ()> {
        iced::widget::column![
            dropdown::select("choice", &["One", "Two"], Some(0), |_| ()),
            secondary("Go").on_press(()).id("go"),
        ]
        .into()
    }

    fn update(&mut self, (): ()) -> Task<()> {
        Task::none()
    }
}

#[test]
fn a_menu_that_is_closed_from_outside_lets_the_keyboard_go() {
    let mut h = Harness::new(Page, (300.0, 300.0));
    let choice = h.bounds("choice").unwrap();
    h.click(choice.center());
    assert!(h.shows("Two"), "the menu is open");
    assert_eq!(h.top_layer().0, 1);
    // An open menu keeps the keyboard, whoever asks for it.
    h.run(focus::go(Move::To(Id::from("go"))).discard());
    assert_eq!(h.focused(), Some(Id::from("choice")));

    let go = focus::go(Move::To(Id::from("go"))).discard();
    h.run(dropdown::close_all().chain(go));
    assert!(!h.shows("Two"), "the menu is closed");
    assert_eq!(h.top_layer(), (0, vec![Some(Id::from("go"))]));
    // With no menu open it does nothing.
    h.run(dropdown::close_all());
    assert_eq!(h.focused(), Some(Id::from("go")));
}
