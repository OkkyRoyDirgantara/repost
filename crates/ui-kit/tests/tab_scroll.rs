//! The active tab stays in sight when its name grows after it was opened.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::model::tabs::{TabId, Tabs};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::button::plain;
use api_ui_kit::widget::tabs::tab_strip;
use iced::{Element, Task};

struct Page {
    tabs: Tabs,
    last: TabId,
}

#[derive(Debug, Clone)]
enum Message {
    Strip,
    Rename,
    Plus,
}

impl App for Page {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        tab_strip(&self.tabs, |_| api_ui_kit::icon::FILE, |_| Message::Strip)
            .id("strip")
            .after(plain("plus").id("plus").on_press(Message::Plus))
            .into()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        if matches!(message, Message::Rename) {
            self.tabs
                .retitle(self.last, "A name that is a good deal longer", Some("GET"));
        }
        Task::none()
    }
}

#[test]
fn a_tab_whose_name_grows_is_not_pushed_under_the_buttons() {
    let mut tabs = Tabs::default();
    let mut last = None;
    for n in 0..12 {
        last = Some(tabs.open(&format!("item-{n}"), "Short", Some("GET"), false));
    }
    let last = last.unwrap();
    let mut h = Harness::new(Page { tabs, last }, (700.0, 60.0));
    let plus = h.bounds("plus").unwrap();
    h.send([Message::Rename]);
    let name = h.text_bounds("A name that is a good deal longer").unwrap();
    // Name, close button and padding end before the buttons after the tabs.
    assert!(name.x + name.width + 20.0 <= plus.x, "{name:?} {plus:?}");
    assert_eq!(h.bounds("plus").unwrap(), plus);
}

#[test]
fn a_tab_that_scrolls_under_a_resting_pointer_makes_room_for_its_close_button() {
    let mut tabs = Tabs::default();
    let mut last = None;
    for n in 0..12 {
        let name = format!("Request number {n}");
        last = Some(tabs.open(&format!("item-{n}"), &name, Some("GET"), false));
    }
    let last = last.unwrap();
    let mut h = Harness::new(Page { tabs, last }, (700.0, 60.0));
    let title =
        |h: &mut Harness<Page>, n: usize| h.text_bounds(&format!("Request number {n}")).unwrap();
    // The last tab is active, so the strip shows its end. The pointer rests on tab 9.
    let at = title(&mut h, 9).center();
    h.move_to(at);
    let (hovered, other) = (title(&mut h, 9), title(&mut h, 8));
    assert!(hovered.width < other.width, "{hovered:?} {other:?}");

    // The wheel brings tab 8 under the pointer, which did not move.
    let pitch = hovered.x - other.x;
    h.wheel(pitch);
    let (now_under, left) = (title(&mut h, 8), title(&mut h, 9));
    assert!(now_under.contains(at), "{now_under:?} {at:?}");
    assert!(now_under.width < left.width, "{now_under:?} {left:?}");
    assert_eq!(now_under.width, hovered.width);
}
