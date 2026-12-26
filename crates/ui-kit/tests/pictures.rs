//! The two tools of the harness that make a picture the same in every run: the clock of the
//! frames can stand still, and parts with random content can be painted over.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use api_ui_kit::layout::{column, gap};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::model::toast::{ToastKind, Toasts};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::toast::{ToastEvent, toast_layer};
use iced::{Element, Rectangle, Size, Task};

#[derive(Debug, Clone)]
enum Message {
    Typed(Action),
    Toast(ToastEvent),
}

struct Page {
    name: Field,
    toasts: Toasts,
    id: String,
}

impl App for Page {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        let page = column![
            text_field("name", self.name.edit())
                .id("name")
                .on_action(Message::Typed),
            label(self.id.as_str()),
            gap(1.0, 1.0)
        ];
        toast_layer(page, &self.toasts, Message::Toast)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Typed(action) => {
                self.name.perform(&action, std::time::Instant::now());
            }
            Message::Toast(ToastEvent::Expired(id)) => {
                self.toasts.dismiss(id);
            }
            Message::Toast(_) => {}
        }
        Task::none()
    }
}

const SIZE: (f32, f32) = (400.0, 300.0);

fn page(id: &str) -> Page {
    Page {
        name: Field::default(),
        toasts: Toasts::default(),
        id: id.to_owned(),
    }
}

#[test]
fn a_frozen_clock_keeps_the_cursor_and_the_toast_in_the_picture() {
    let mut h = Harness::new(page("a"), SIZE);
    h.freeze();
    h.click((200.0, 16.0));
    h.app.toasts.push(ToastKind::Info, "Saved");
    h.step(&[]);
    let (first, _) = h.pixels(1.0);
    // Half a second later a cursor would be gone in a real frame.
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(h.pixels(1.0).0, first);
    assert_eq!(h.app.toasts.list().len(), 1);
    // The clock can still be moved by hand: half a second hides the cursor, more ends the
    // toast.
    h.advance(Duration::from_millis(1_600));
    assert_ne!(h.pixels(1.0).0, first);
    h.advance(Duration::from_secs(5));
    assert!(h.app.toasts.is_empty());
}

#[test]
fn a_mask_hides_only_what_lies_under_it() {
    let shot = |id: &str, mask: Option<Rectangle>| {
        let mut h = Harness::new(page(id), SIZE);
        h.masks.extend(mask);
        h.pixels(2.0)
    };
    let (one, size) = shot("0197-aaaa", None);
    let (two, _) = shot("8c1f-zzzz", None);
    assert_ne!(one, two);
    let area = Rectangle::new((0.0, 32.0).into(), Size::new(400.0, 20.0));
    let (one_masked, _) = shot("0197-aaaa", Some(area));
    let (two_masked, _) = shot("8c1f-zzzz", Some(area));
    assert_eq!(one_masked, two_masked);
    // Everything around it is as before.
    let line = size.width as usize * 4;
    assert_eq!(one_masked[..64 * line], one[..64 * line]);
    assert_eq!(one_masked[104 * line..], one[104 * line..]);
    // A mask that is larger than the window is cut.
    let all = Rectangle::new((-10.0, -10.0).into(), Size::new(5_000.0, 5_000.0));
    let (covered, _) = shot("0197-aaaa", Some(all));
    assert!(
        covered
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [128, 128, 128, 255])
    );
}
