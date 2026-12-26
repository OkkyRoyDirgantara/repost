//! Coloured content must never cover the round corners of a panel.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::theme::{dark, light, scroll_direction, scrollbar, tokens};
use api_ui_kit::widget::panel::panel;
use iced::widget::{column, container, scrollable, space};
use iced::{Color, Element, Fill, Task, Theme};

/// A panel full of strongly coloured rows, from edge to edge.
struct Rows {
    dark: bool,
    count: usize,
}

impl App for Rows {
    type Message = ();

    fn view(&self) -> Element<'_, ()> {
        let row = |i: usize| {
            container(space())
                .width(Fill)
                .height(31)
                .style(move |_: &Theme| container::Style {
                    background: Some(
                        if i.is_multiple_of(2) {
                            Color::from_rgb8(255, 0, 0)
                        } else {
                            Color::from_rgb8(0, 160, 0)
                        }
                        .into(),
                    ),
                    ..container::Style::default()
                })
        };
        let rows = column((0..self.count).map(|i| row(i).into()));
        panel(
            scrollable(rows)
                .direction(scroll_direction())
                .style(scrollbar)
                .width(Fill)
                .height(Fill),
        )
        .into()
    }

    fn update(&mut self, (): ()) -> Task<()> {
        Task::none()
    }

    fn theme(&self) -> Theme {
        if self.dark { dark() } else { light() }
    }
}

#[test]
fn scrolled_content_leaves_the_corners_alone() {
    const SCALE: usize = 2;
    const SIDE: usize = 200 * SCALE;
    for is_dark in [false, true] {
        let mut empty = Harness::new(
            Rows {
                dark: is_dark,
                count: 0,
            },
            (200.0, 200.0),
        );
        let expected = empty.pixels(SCALE as f32).0;
        let mut h = Harness::new(
            Rows {
                dark: is_dark,
                count: 40,
            },
            (200.0, 200.0),
        );
        h.move_to((100.0, 100.0));
        let mut checked = 0;
        for step in 0..60 {
            h.wheel(-7.3);
            let pixels = h.pixels(SCALE as f32).0;
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let edge = 4 * SCALE;
                    let inside =
                        (edge..SIDE - edge).contains(&x) && (edge..SIDE - edge).contains(&y);
                    let at = (y * SIDE + x) * 4;
                    if !inside {
                        assert_eq!(
                            pixels[at..at + 4],
                            expected[at..at + 4],
                            "step {step}, pixel {x},{y}"
                        );
                        checked += 1;
                    }
                }
            }
            // The rows really are there, right up to the 4 px edge.
            let at = ((SIDE / 2) * SIDE + 4 * SCALE) * 4;
            assert_ne!(pixels[at..at + 3], expected[at..at + 3]);
        }
        println!(
            "{checked} edge pixels unchanged, dark: {is_dark}, renderer: {}",
            {
                use iced::advanced::renderer::Headless;
                h.renderer.name()
            }
        );
    }
}

#[test]
fn the_inset_lies_inside_the_corner() {
    use api_ui_kit::tokens::{metric::PANEL_INSET, radius::PANEL};
    // Distance of the inner square's corner to the centre of the arc.
    let distance = (PANEL - PANEL_INSET) * std::f32::consts::SQRT_2;
    assert!(distance < PANEL, "{distance}");
    let _ = tokens(&light());
}
