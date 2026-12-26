//! The muted sentence of a narrow place wraps and keeps all of its words.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::layout::boxed;
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::empty::note;
use iced::{Element, Task};

const SENTENCE: &str = "This request is not saved in a collection yet. Save it to give it a place.";

struct Page {
    width: f32,
}

impl App for Page {
    type Message = ();

    fn view(&self) -> Element<'_, ()> {
        boxed(note(SENTENCE)).width(self.width).into()
    }

    fn update(&mut self, (): ()) -> Task<()> {
        Task::none()
    }
}

#[test]
fn a_sentence_that_does_not_fit_goes_on_in_the_next_line() {
    let mut wide = Harness::new(Page { width: 900.0 }, (1_000.0, 300.0));
    let one_line = wide.text_bounds(SENTENCE).unwrap();
    let mut narrow = Harness::new(Page { width: 220.0 }, (1_000.0, 300.0));
    let wrapped = narrow.text_bounds(SENTENCE).unwrap();
    assert!(wrapped.width <= 220.0, "{wrapped:?}");
    assert!(wrapped.height >= one_line.height * 2.0, "{wrapped:?}");
}
