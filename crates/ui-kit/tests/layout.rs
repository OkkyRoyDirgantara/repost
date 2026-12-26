//! The layout pieces that the screens of the app use.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::focus::{self, Move};
use api_ui_kit::layout::{
    Fill, boxed, column, filled, gap, outlined, row, scroll, scroll_offset, scroll_to, spring,
};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::theme::{dark, light, tokens};
use api_ui_kit::widget::button::plain;
use api_ui_kit::widget::label::label;
use iced::advanced::widget::Id;
use iced::{Element, Task, Theme};

#[derive(Debug, Clone)]
enum Message {
    Scrolled(f32),
    Restore(f32),
    Ask,
    Focused(Option<Id>),
    Pressed,
}

#[derive(Default)]
struct Page {
    dark: bool,
    offset: f32,
    /// One entry for every answer to `Ask`.
    answers: Vec<Option<Id>>,
}

impl App for Page {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        let lines = column((0..100).map(|i| {
            row![label(format!("line {i}")), spring(), label("end")]
                .height(20)
                .into()
        }));
        let list = scroll("list", lines)
            .on_scroll(|viewport| Message::Scrolled(scroll_offset(viewport)))
            .height(Fill);
        column![
            filled(gap(100.0, 40.0), |t| t.selection, 0.0),
            plain("Press").id("press").on_press(Message::Pressed),
            outlined(gap(98.0, 18.0), 0.0),
            boxed(list).height(Fill)
        ]
        .into()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Scrolled(offset) => {
                self.offset = offset;
                Task::none()
            }
            Message::Restore(offset) => scroll_to("list", offset),
            Message::Ask => focus::current().map(Message::Focused),
            Message::Focused(id) => {
                self.answers.push(id);
                Task::none()
            }
            Message::Pressed => Task::none(),
        }
    }

    fn theme(&self) -> Theme {
        if self.dark { dark() } else { light() }
    }
}

fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * width + x) * 4) as usize;
    [pixels[at], pixels[at + 1], pixels[at + 2]]
}

#[test]
fn a_filled_box_takes_its_colour_from_the_tokens_of_the_theme() {
    for is_dark in [false, true] {
        let mut h = Harness::new(
            Page {
                dark: is_dark,
                ..Page::default()
            },
            (300.0, 200.0),
        );
        let theme = if is_dark { dark() } else { light() };
        let [r, g, b, _] = tokens(&theme).selection.into_rgba8();
        let (pixels, size) = h.pixels(1.0);
        assert_eq!(pixel(&pixels, size.width, 50, 20), [r, g, b]);
        // Right of the box, which is 100 wide, the window shows.
        let [r, g, b, _] = tokens(&theme).ground.into_rgba8();
        assert_eq!(pixel(&pixels, size.width, 200, 20), [r, g, b]);
    }
}

#[test]
fn a_scroll_area_reports_its_position_and_can_be_put_back() {
    let mut h = Harness::new(Page::default(), (300.0, 200.0));
    assert!(h.shows("line 0"));
    h.move_to((150.0, 120.0));
    h.wheel(-300.0);
    assert_eq!(h.app.offset, 300.0);
    // Another owner took the place and the position was lost: the app puts
    // it back from what it remembered.
    h.send([Message::Restore(0.0)]);
    assert_eq!(h.app.offset, 0.0);
    h.send([Message::Restore(460.0)]);
    assert_eq!(h.app.offset, 460.0);
    // A spring pushes what follows to the right edge of its row.
    let end = h.text_bounds("end").unwrap();
    assert!(end.x + end.width > 280.0, "{end:?}");
}

#[test]
fn the_focused_widget_can_be_asked_for_and_the_answer_always_comes() {
    let mut h = Harness::new(Page::default(), (300.0, 200.0));
    h.send([Message::Ask]);
    assert_eq!(h.app.answers, [None], "nothing has the focus yet");
    let task = focus::go(Move::To(Id::from("press"))).discard();
    h.run(task);
    h.send([Message::Ask]);
    assert_eq!(h.app.answers, [None, Some(Id::from("press"))]);
}

#[test]
fn an_outlined_box_has_the_border_of_a_control_around_a_panel() {
    for is_dark in [false, true] {
        let mut h = Harness::new(
            Page {
                dark: is_dark,
                ..Page::default()
            },
            (300.0, 200.0),
        );
        let theme = if is_dark { dark() } else { light() };
        let t = tokens(&theme);
        let (pixels, size) = h.pixels(1.0);
        // The box lies below the filled one (40 high) and the button (32 high).
        let [r, g, b, _] = t.border_control.into_rgba8();
        assert_eq!(pixel(&pixels, size.width, 0, 80), [r, g, b]);
        let [r, g, b, _] = t.panel.into_rgba8();
        assert_eq!(pixel(&pixels, size.width, 50, 80), [r, g, b]);
    }
}
