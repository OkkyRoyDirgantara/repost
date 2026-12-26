//! A popup with a search field above a list: the list of open tabs, the method of a request.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use api_ui_kit::focus::{self, Move};
use api_ui_kit::layout::column;
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::button::plain;
use api_ui_kit::widget::field::search_field;
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::menu::{MenuItem, action, offers, search_results};
use api_ui_kit::widget::popover::{popover, popup};
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use iced::{Element, Task};

const NAMES: [&str; 5] = ["Alpha", "Beta", "Gamma", "Delta", "Beta two"];

#[derive(Debug, Clone)]
enum Message {
    Open,
    Close,
    Query(Action),
    Pick(usize),
    Go,
}

#[derive(Default)]
struct Page {
    open: bool,
    query: Field,
    picked: Vec<usize>,
    went: usize,
}

impl App for Page {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        let needle = self.query.value().to_lowercase();
        let mut items: Vec<MenuItem<Message>> = NAMES
            .iter()
            .enumerate()
            .filter(|(_, name)| name.to_lowercase().contains(&needle))
            .map(|(index, name)| action(*name, "", Message::Pick(index)).checked(index == 2))
            .collect();
        // A heading is an entry that cannot be chosen.
        items.push(MenuItem::Separator);
        items.push(action("Closed", "", Message::Close).disabled(true));
        let list = self.open.then(|| {
            popup(
                column![
                    search_field("query", self.query.edit(), Message::Query).id("query"),
                    search_results(items),
                    plain("Go").id("go").on_press(Message::Go)
                ],
                Message::Close,
            )
        });
        popover(plain("Open").id("open").on_press(Message::Open), list).into()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Open => {
                self.open = true;
                // The field is in a layer above the window; the focus finds it there.
                return focus::go(Move::To(Id::from("query"))).discard();
            }
            Message::Close => self.open = false,
            Message::Go => self.went += 1,
            Message::Query(action) => {
                self.query.perform(&action, Instant::now());
            }
            Message::Pick(index) => {
                self.picked.push(index);
                self.open = false;
            }
        }
        Task::none()
    }
}

fn open() -> Harness<Page> {
    let mut h = Harness::new(Page::default(), (400.0, 400.0));
    let button = h.bounds(Id::from("open")).unwrap();
    h.click(button.center());
    assert!(h.shows("Alpha"));
    h
}

fn key(h: &mut Harness<Page>, named: Named) {
    h.key(named, Modifiers::empty());
}

#[test]
fn letters_go_to_the_field_and_enter_takes_the_first_result() {
    let mut h = open();
    assert_eq!(h.focused(), Some(Id::from("query")));
    h.type_text("bet");
    assert_eq!(h.app.query.value(), "bet");
    assert!(h.shows("Beta") && h.shows("Beta two"));
    assert!(!h.shows("Alpha"));
    key(&mut h, Named::Enter);
    assert_eq!(h.app.picked, [1]);
    assert!(!h.app.open);
}

#[test]
fn the_arrow_keys_move_the_mark_and_skip_what_cannot_be_chosen() {
    let mut h = open();
    key(&mut h, Named::ArrowDown);
    key(&mut h, Named::ArrowDown);
    key(&mut h, Named::Enter);
    assert_eq!(h.app.picked, [2]);

    // Up from the first entry goes to the last one that can be chosen, not to the heading.
    h.send([Message::Open]);
    key(&mut h, Named::ArrowUp);
    key(&mut h, Named::Enter);
    assert_eq!(h.app.picked, [2, 4]);
}

#[test]
fn the_mark_goes_back_to_the_first_result_when_the_results_change() {
    let mut h = open();
    key(&mut h, Named::ArrowDown);
    key(&mut h, Named::ArrowDown);
    // The mark is on the third entry. Typing changes the list to Beta, Delta, Beta two:
    // the third entry is another one now, and the first is the best match.
    h.type_text("e");
    assert!(!h.shows("Alpha") && h.shows("Beta two"));
    key(&mut h, Named::Enter);
    assert_eq!(h.app.picked, [1]);
}

#[test]
fn space_and_tab_are_not_taken_as_a_choice() {
    let mut h = open();
    h.type_text("beta two");
    assert_eq!(h.app.query.value(), "beta two");
    assert!(h.app.picked.is_empty());
    key(&mut h, Named::Tab);
    assert!(h.app.picked.is_empty());
    assert!(h.app.open);
    // Escape empties the field first, then closes the popup.
    key(&mut h, Named::Escape);
    assert_eq!(h.app.query.value(), "");
    assert!(h.app.open);
    key(&mut h, Named::Escape);
    assert!(!h.app.open);
}

#[test]
fn a_click_chooses_an_entry() {
    let mut h = open();
    let delta = h.text_bounds("Delta").unwrap();
    h.click(delta.center());
    assert_eq!(h.app.picked, [3]);
}

#[test]
fn a_button_after_the_list_keeps_its_enter() {
    let mut h = open();
    h.run(focus::go(Move::To(Id::from("go"))).discard());
    assert_eq!(h.focused(), Some(Id::from("go")));
    key(&mut h, Named::Enter);
    assert_eq!(h.app.went, 1);
    assert!(h.app.picked.is_empty(), "the list took nothing");
    // The arrows are not the list's either while the field does not have the focus.
    key(&mut h, Named::ArrowDown);
    key(&mut h, Named::Enter);
    assert_eq!(h.app.went, 2);
    assert!(h.app.picked.is_empty());
    // Back in the field, the list answers again.
    h.run(focus::go(Move::To(Id::from("query"))).discard());
    key(&mut h, Named::Enter);
    assert_eq!(h.app.picked, [0]);
}

/// A field that sends with `Enter`, with offers below it.
#[derive(Default)]
struct Address {
    text: Field,
    picked: Vec<usize>,
    sent: usize,
}

impl App for Address {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        let items = NAMES
            .iter()
            .enumerate()
            .map(|(index, name)| action(*name, "", Message::Pick(index)))
            .collect();
        let list = popup(offers(items), Message::Close).passive();
        text_field("address", self.text.edit())
            .id("address")
            .on_action(Message::Query)
            .on_submit(Message::Go)
            .popup(0..0, list)
            .into()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Query(action) => {
                self.text.perform(&action, Instant::now());
            }
            Message::Pick(index) => self.picked.push(index),
            Message::Go => self.sent += 1,
            Message::Open | Message::Close => {}
        }
        Task::none()
    }
}

#[test]
fn enter_belongs_to_the_field_until_a_key_marks_an_offer() {
    let mut h = Harness::new(Address::default(), (400.0, 400.0));
    let field = h.bounds(Id::from("address")).unwrap();
    h.click(field.center());
    h.type_text("a");
    assert!(h.shows("Alpha"));
    h.key(Named::Enter, Modifiers::empty());
    assert_eq!((h.app.sent, h.app.picked.len()), (1, 0));

    // The mouse only happens to lie over the list.
    let beta = h.texts().into_iter().find(|(text, _)| text == "Beta");
    h.move_to(beta.unwrap().1.center());
    h.key(Named::Enter, Modifiers::empty());
    assert_eq!((h.app.sent, h.app.picked.len()), (2, 0));

    h.key(Named::ArrowDown, Modifiers::empty());
    h.key(Named::Enter, Modifiers::empty());
    assert_eq!((h.app.sent, h.app.picked.as_slice()), (2, &[2][..]));
}
