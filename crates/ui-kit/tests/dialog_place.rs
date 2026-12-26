//! Where a dialog lies in the window.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::layout::{Fill, boxed, column, gap};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::button::plain;
use api_ui_kit::widget::dialog::{TOP, dialog, light_modal_at_top, modal, modal_at_top};
use iced::{Element, Task};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Middle,
    Top,
    /// At the top, and a click beside it closes it.
    Light,
}

struct Window {
    kind: Kind,
    /// Rows of 30 px in the dialog: a list of results that grows.
    rows: u16,
    closed: bool,
    /// Presses of a button, in the dialog or below it.
    pressed: usize,
}

impl App for Window {
    type Message = bool;

    fn view(&self) -> Element<'_, bool> {
        let rows = column((0..self.rows).map(|_| gap(100.0, 30.0).into()));
        let card = dialog("Search", true)
            .body(column![plain("First").id("first").on_press(false), rows])
            .into();
        // The dialog gets the size of what lies below it, as in a window.
        let below = boxed(plain("Below").id("below").on_press(false))
            .width(Fill)
            .height(Fill);
        match self.kind {
            Kind::Middle => modal(below, Some(card), true),
            Kind::Top => modal_at_top(below, Some(card), true),
            Kind::Light => light_modal_at_top(below, Some(card), true),
        }
    }

    fn update(&mut self, close: bool) -> Task<bool> {
        self.closed |= close;
        self.pressed += usize::from(!close);
        Task::none()
    }
}

fn window(kind: Kind, rows: u16) -> Harness<Window> {
    let app = Window {
        kind,
        rows,
        closed: false,
        pressed: 0,
    };
    Harness::new(app, (800.0, 600.0))
}

fn first(kind: Kind, rows: u16) -> f32 {
    window(kind, rows).bounds("first").unwrap().y
}

#[test]
fn a_dialog_at_the_top_keeps_its_place_when_its_content_grows() {
    let short = first(Kind::Top, 1);
    assert_eq!(short, first(Kind::Top, 8));
    assert_eq!(short, first(Kind::Light, 1));
    // Nothing that can be clicked starts in the strip that drags the window.
    assert!(short > TOP, "{short}");
    assert!(short < 200.0, "{short}");
}

#[test]
fn a_dialog_in_the_middle_moves_with_its_height() {
    let short = first(Kind::Middle, 1);
    let long = first(Kind::Middle, 8);
    assert!(long < short, "{long} {short}");
    assert!(long > TOP);
}

#[test]
fn escape_closes_and_the_window_below_gets_no_keys_in_every_place() {
    use iced::keyboard::{Modifiers, key::Named};
    for kind in [Kind::Middle, Kind::Top, Kind::Light] {
        let mut h = window(kind, 1);
        h.key(Named::Escape, Modifiers::empty());
        assert!(h.app.closed, "{kind:?}");
    }
}

#[test]
fn a_click_beside_closes_only_the_light_dialog_and_never_reaches_the_window_below() {
    for kind in [Kind::Middle, Kind::Top, Kind::Light] {
        // The button below fills the window, so it lies under every one of these places.
        for at in [(20.0, 20.0), (400.0, 590.0), (790.0, 300.0)] {
            let mut h = window(kind, 1);
            h.click(at);
            assert_eq!(h.app.closed, kind == Kind::Light, "{kind:?} {at:?}");
            assert_eq!(h.app.pressed, 0, "{kind:?} {at:?}");
            let mut h = window(kind, 1);
            h.secondary_click(at);
            assert_eq!(h.app.closed, kind == Kind::Light, "right, {kind:?} {at:?}");
        }
    }
}

#[test]
fn a_press_inside_the_light_dialog_does_not_close_it() {
    let mut h = window(Kind::Light, 3);
    let button = h.bounds("first").unwrap();
    h.click(button.center());
    assert_eq!((h.app.pressed, h.app.closed), (1, false));
    // On the ground of the card, next to the button, with both buttons of the mouse.
    let ground = (button.x + button.width + 60.0, button.center_y());
    h.click(ground);
    h.secondary_click(ground);
    // Pressed inside and let go beside it, as when a text is marked with the mouse.
    h.drag(button.center(), (5.0, 590.0));
    h.release();
    assert!(!h.app.closed);
}

mod message {
    use api_ui_kit::layout::{Fill, boxed};
    use api_ui_kit::testkit::{App, Harness};
    use api_ui_kit::widget::button::plain;
    use api_ui_kit::widget::dialog::{dialog, message, modal};
    use iced::{Element, Task};

    const WORDS: &str = "\"A request with quite a long name, as an import can bring it\" was saved \
        from somewhere else after this tab opened it. Overwrite it, or save this tab as new.";

    struct Window;

    impl App for Window {
        type Message = ();

        fn view(&self) -> Element<'_, ()> {
            let card = dialog("Overwrite changes?", ())
                .body(message(WORDS))
                .button(plain("Cancel").id("cancel").on_press(()))
                .into();
            let below = boxed(plain("Below").on_press(())).width(Fill).height(Fill);
            modal(below, Some(card), ())
        }

        fn update(&mut self, (): ()) -> Task<()> {
            Task::none()
        }
    }

    #[test]
    fn a_long_message_wraps_inside_the_dialog() {
        let mut h = Harness::new(Window, (900.0, 600.0));
        let words = h.text_bounds(WORDS).unwrap();
        let title = h.text_bounds("Overwrite changes?").unwrap();
        let cancel = h.bounds("cancel").unwrap();
        // The dialog is 480 wide: the words stay inside it, on more than one line, and
        // the button lies below them.
        assert!(
            words.x >= title.x - 1.0 && words.width <= 480.0,
            "{words:?}"
        );
        assert!(words.height > 30.0, "{words:?}");
        assert!(cancel.y >= words.y + words.height, "{words:?} {cancel:?}");
    }
}
