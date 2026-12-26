//! What waits for a slow answer shows only when the answer is slow; and the harness can hold
//! an answer back, as a slow disk does.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use api_ui_kit::layout::boxed;
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::button::plain;
use api_ui_kit::widget::later::{DELAY, later};
use api_ui_kit::widget::owner::owned;
use iced::{Element, Fill, Point, Task};

/// A place that waits for the owner `0`, until the answer is there.
struct Page {
    owner: u64,
    answer: Option<&'static str>,
    pressed: usize,
}

#[derive(Debug, Clone)]
enum Msg {
    Owner(u64),
    Answer(&'static str),
    Press,
}

impl App for Page {
    type Message = Msg;

    fn view(&self) -> Element<'_, Msg> {
        let button = |text| {
            boxed(plain(text).on_press(Msg::Press))
                .width(Fill)
                .height(Fill)
        };
        match self.answer {
            Some(answer) => button(answer).into(),
            None => owned(self.owner, later(button("Loading"))).into(),
        }
    }

    fn update(&mut self, message: Msg) -> Task<Msg> {
        match message {
            Msg::Owner(owner) => self.owner = owner,
            Msg::Answer(answer) => self.answer = Some(answer),
            Msg::Press => self.pressed += 1,
        }
        Task::none()
    }
}

fn page() -> Harness<Page> {
    let page = Page {
        owner: 0,
        answer: None,
        pressed: 0,
    };
    let mut h = Harness::new(page, (300.0, 100.0));
    h.freeze();
    h
}

fn shows(h: &mut Harness<Page>, text: &str) -> bool {
    h.texts().iter().any(|(found, _)| found == text)
}

fn blank() -> Vec<u8> {
    struct Nothing;
    impl App for Nothing {
        type Message = Msg;
        fn view(&self) -> Element<'_, Msg> {
            iced::widget::space().into()
        }
        fn update(&mut self, _: Msg) -> Task<Msg> {
            Task::none()
        }
    }
    Harness::new(Nothing, (300.0, 100.0)).pixels(1.0).0
}

#[test]
fn nothing_shows_and_nothing_can_be_pressed_until_the_delay_is_over() {
    let mut h = page();
    h.advance(DELAY - Duration::from_millis(50));
    assert!(!shows(&mut h, "Loading"));
    h.click(Point::new(20.0, 15.0));
    assert_eq!(h.app.pressed, 0);
    h.cursor = iced::mouse::Cursor::Unavailable;
    assert!(h.pixels(1.0).0 == blank(), "something is drawn");

    h.advance(Duration::from_millis(100));
    assert!(shows(&mut h, "Loading"));
    assert!(h.pixels(1.0).0 != blank());
    h.click(Point::new(20.0, 15.0));
    assert_eq!(h.app.pressed, 1);
}

#[test]
fn the_wait_of_the_next_owner_starts_from_nothing() {
    let mut h = page();
    h.advance(DELAY * 2);
    assert!(shows(&mut h, "Loading"));
    h.send([Msg::Owner(1)]);
    assert!(!shows(&mut h, "Loading"));
    h.advance(DELAY * 2);
    assert!(shows(&mut h, "Loading"));
    h.send([Msg::Answer("Here")]);
    assert!(shows(&mut h, "Here") && !shows(&mut h, "Loading"));
}

#[test]
fn an_answer_that_takes_long_comes_at_a_later_step_and_blocks_nothing() {
    let mut h = page();
    h.patience = Some(Duration::from_millis(5));
    let (answer, waits) = iced::futures::channel::oneshot::channel();
    h.run(Task::perform(waits, |answer| Msg::Answer(answer.unwrap())));
    assert_eq!(h.waiting(), 1);
    // The app goes on meanwhile.
    h.advance(DELAY * 2);
    assert!(shows(&mut h, "Loading"));
    assert_eq!(h.waiting(), 1);
    // One that is there at once is not held back.
    h.run(Task::done(Msg::Press));
    assert_eq!((h.app.pressed, h.waiting()), (1, 1));

    answer.send("Here").unwrap();
    h.step(&[]);
    assert_eq!(h.waiting(), 0);
    assert!(shows(&mut h, "Here"));
}
