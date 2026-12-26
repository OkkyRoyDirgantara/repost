//! The frame that decides its places inside the layout.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::button::plain;
use api_ui_kit::widget::slots::{Place, Slot, slots};
use iced::{Element, Fill, Point, Rectangle, Size, Task};

/// An application that never hears about the size of its window: it thinks the window is
/// 400 wide for ever.
struct Frame {
    arranged: bool,
}

const KNOWN: Size = Size::new(400.0, 300.0);

/// The first part fills the window. The second is 100 wide at the right edge, and covers
/// the first one in a window below 500.
fn places(size: Size) -> Vec<Place> {
    let rect = |x, width| {
        Some(Rectangle::new(
            Point::new(x, 0.0),
            Size::new(width, size.height),
        ))
    };
    vec![
        Place {
            at: rect(0.0, size.width),
            floating: false,
        },
        Place {
            at: rect(size.width - 100.0, 100.0),
            floating: size.width < 500.0,
        },
        Place {
            at: (size.width >= 700.0).then(|| rect(0.0, 50.0)).flatten(),
            floating: false,
        },
        Place::default(),
    ]
}

impl App for Frame {
    type Message = ();

    fn view(&self) -> Element<'_, ()> {
        let known = places(KNOWN);
        let slot = |index: usize, id: &'static str| Slot {
            at: known[index].at,
            floating: known[index].floating,
            content: plain(id)
                .id(id)
                .width(Fill)
                .height(Fill)
                .on_press(())
                .into(),
        };
        let frame = slots([
            slot(0, "below"),
            slot(1, "side"),
            // Hidden at the size that the application knows, shown in a wide window.
            Slot {
                at: Some(Rectangle::default()),
                ..slot(2, "wide")
            },
            // Given without a place: it stays hidden whatever the layout says.
            Slot {
                at: None,
                ..slot(3, "never")
            },
        ]);
        if self.arranged {
            frame
                .arrange(|size| {
                    let mut all = places(size);
                    all[3].at = Some(Rectangle::with_size(size));
                    all
                })
                .into()
        } else {
            frame.into()
        }
    }

    fn update(&mut self, (): ()) -> Task<()> {
        Task::none()
    }
}

#[test]
fn places_follow_the_real_size_before_the_application_knows_it() {
    let mut h = Harness::new(Frame { arranged: true }, KNOWN);
    assert_eq!(h.bounds("side").unwrap().x, 300.0);
    assert!(h.bounds("wide").is_none());
    assert!(h.bounds("never").is_none());

    // The window grows. The application is not told, the layout is.
    h.resize((800.0, 300.0));
    let side = h.bounds("side").unwrap();
    assert_eq!((side.x, side.width), (700.0, 100.0));
    assert_eq!(h.bounds("below").unwrap().width, 800.0);
    assert_eq!(h.bounds("wide").unwrap().width, 50.0);
    assert!(h.bounds("never").is_none());

    // And back: what was shown in the wide window is hidden again.
    h.resize((450.0, 300.0));
    assert_eq!(h.bounds("side").unwrap().x, 350.0);
    assert!(h.bounds("wide").is_none());
}

#[test]
fn without_it_the_places_are_the_ones_that_were_given() {
    let mut h = Harness::new(Frame { arranged: false }, KNOWN);
    h.resize((800.0, 300.0));
    assert_eq!(h.bounds("side").unwrap().x, 300.0);
}

#[test]
fn a_part_that_covers_another_takes_the_mouse_from_it() {
    // At 400 the side part lies over the first one: a click on it must not reach the part
    // below. The harness counts nothing, so the test looks at who has the focus afterwards.
    let mut h = Harness::new(Frame { arranged: true }, KNOWN);
    h.click((350.0, 10.0));
    assert_eq!(h.focused(), Some("side".into()));
    h.resize((800.0, 300.0));
    h.click((350.0, 10.0));
    assert_eq!(h.focused(), Some("below".into()));
}
