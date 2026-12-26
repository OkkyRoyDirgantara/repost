//! Panel sizes, the right panel, focus rings and pictures.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::focus::Move;
use api_ui_kit::model::kv::Column;
use api_ui_kit::model::shell::RightMode;
use api_ui_kit::testkit::Harness;
use api_ui_kit::theme::tokens;
use gallery::{Gallery, Message, Place, data, place_id};
use iced::advanced::mouse::Interaction;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use iced::{Color, Rectangle, Size};

type Window = Harness<Gallery>;

fn window(width: f32, height: f32) -> Window {
    let mut app = Gallery::with_nodes(data::large_tree(400));
    app.expanded = app.nodes.iter().map(|n| n.id).collect();
    app.nodes_changed();
    app.open("a", data::large_page(40));
    app.size = Size::new(width, height);
    Harness::new(app, (width, height))
}

fn resize(h: &mut Window, width: f32, height: f32) {
    let size = Size::new(width, height);
    h.send([Message::Resized(size)]);
    h.resize(size);
}

fn pixel(pixels: &[u8], width: f32, x: f32, y: f32) -> [u8; 3] {
    let at = (y as usize * width as usize + x as usize) * 4;
    [pixels[at], pixels[at + 1], pixels[at + 2]]
}

fn rgb(color: Color) -> [u8; 3] {
    let [r, g, b, _] = color.into_rgba8();
    [r, g, b]
}

#[test]
fn splitters_use_the_8_px_gap_and_stop_at_their_limits() {
    let mut h = window(1_440.0, 900.0);
    // Between sidebar (80 + 264) and work area.
    let gap = 80.0 + 264.0;
    for (x, wanted) in [
        (gap + 0.5, true),
        (gap + 7.5, true),
        (gap - 1.0, false),
        (gap + 9.0, false),
    ] {
        h.move_to((x, 500.0));
        assert_eq!(
            h.interaction == Interaction::ResizingHorizontally,
            wanted,
            "{x}: {:?}",
            h.interaction
        );
    }
    h.move_to((gap + 4.0, 500.0));
    h.press();
    h.move_to((gap + 34.0, 520.0));
    assert_eq!(h.app.sizes.resolve(1_440.0, 900.0).sidebar, Some(294.0));
    h.save(gallery::out("state-splitter-drag"), 2.0).unwrap();
    // Far too far. The mouse shape stays although the pointer left the gap.
    h.move_to((1_300.0, 500.0));
    assert_eq!(h.app.sizes.resolve(1_440.0, 900.0).sidebar, Some(480.0));
    assert_eq!(h.interaction, Interaction::ResizingHorizontally);
    h.move_to((90.0, 500.0));
    assert_eq!(h.app.sizes.resolve(1_440.0, 900.0).sidebar, Some(220.0));
    h.release();
    // Double click: back to the start.
    h.move_to((80.0 + 220.0 + 4.0, 500.0));
    h.press();
    h.release();
    h.press();
    h.release();
    assert_eq!(h.app.sizes.resolve(1_440.0, 900.0).sidebar, Some(264.0));
}

#[test]
fn the_right_panel_changes_its_mode_without_flicker() {
    let mut h = window(1_260.0, 800.0);
    h.app.sizes.right_open = true;
    let tab = h.app.tabs.active().unwrap();
    // State that would be lost if a part moved in the widget tree.
    let cell = h.app.cell(tab, 20, Column::Value).unwrap();
    let cell = place_id(tab, Place::Cell(cell));
    h.run(Gallery::focus_to(Move::To(cell.clone())));
    let mark = h.bounds(cell.clone()).unwrap().y;
    h.app.list.scroll_to(600.0);
    let t = *tokens(&h.app.theme());

    let mut modes = vec![];
    for width in (1_180..=1_212).rev().chain(1_180..=1_212) {
        let width = width as f32;
        resize(&mut h, width, 800.0);
        assert_eq!(h.passes, 1, "one pass is enough at {width}");
        let (w, mode) = h.app.sizes.resolve(width, 800.0).right.unwrap();
        assert_eq!(mode == RightMode::Push, width >= 1_196.0, "{width}");
        modes.push(mode);
        // The panel is in the same place in every frame, in both modes.
        let pixels = h.pixels(1.0).0;
        let x = width - 8.0 - 40.0 - 8.0 - w;
        assert_eq!(pixel(&pixels, width, x + 20.0, 500.0), rgb(t.panel));
        assert_eq!(pixel(&pixels, width, x + w - 20.0, 700.0), rgb(t.panel));
        // Focus, scroll position of the table and of the sidebar are kept.
        assert_eq!(h.focused(), Some(cell.clone()));
        assert_eq!(h.bounds(cell.clone()).unwrap().y, mark);
        assert_eq!(h.app.list.offset(), 600.0);
    }
    assert_eq!(modes.windows(2).filter(|m| m[0] != m[1]).count(), 2);
    resize(&mut h, 1_100.0, 760.0);
    h.save(gallery::out("state-right-overlay"), 2.0).unwrap();
    // The panel on top takes the mouse, not the table below.
    h.click((1_100.0 - 48.0 - 100.0, 300.0));
    assert_eq!(h.focused(), None);
    resize(&mut h, 1_196.0, 760.0);
    h.save(gallery::out("state-right-push"), 2.0).unwrap();
}

/// Rows that touch each other, and the primary button, in both themes.
#[test]
fn focus_rings_can_be_seen() {
    for dark in [false, true] {
        let mut app = Gallery::mockup();
        app.dark = dark;
        let mut h = Harness::new(app, (1_440.0, 900.0));
        let t = *tokens(&h.app.theme());
        let ring = |h: &mut Window, id: &'static str, bounds: Rectangle, distance: f32| {
            let pixels = h.pixels(1.0).0;
            let link = rgb(t.link);
            for (x, y) in [
                (bounds.center_x(), bounds.y - distance),
                (bounds.center_x(), bounds.y + bounds.height + distance - 1.0),
                (bounds.x - distance, bounds.center_y()),
            ] {
                assert_eq!(
                    pixel(&pixels, 1_440.0, x, y),
                    link,
                    "{id} at {x},{y}, dark: {dark}"
                );
            }
        };
        // Outside: 2 px of space, then 2 px of blue.
        h.run(Gallery::focus_to(Move::To("send".into())));
        let send = h.bounds("send").unwrap();
        ring(&mut h, "send", send, 3.0);
        let pixels = h.pixels(1.0).0;
        assert_eq!(
            pixel(&pixels, 1_440.0, send.center_x(), send.y - 1.0),
            rgb(t.panel)
        );
        h.save(gallery::out(&format!("state-ring-send-{dark}")), 2.0)
            .unwrap();
        // Inside, on the selected row of the tree.
        h.run(Gallery::focus_to(Move::To("tree".into())));
        let index = h
            .app
            .rows
            .iter()
            .position(|r| Some(r.id) == h.app.selected)
            .unwrap();
        let tree = h.bounds("tree").unwrap();
        let row = Rectangle {
            x: tree.x + 6.0,
            y: tree.y + 30.0 * index as f32,
            width: tree.width - 12.0,
            height: 30.0,
        };
        ring(&mut h, "tree", row, -1.0);
        h.save(gallery::out(&format!("state-ring-row-{dark}")), 2.0)
            .unwrap();
        for id in ["save", "search", "tabs", "rail-0"] {
            h.run(Gallery::focus_to(Move::To(id.into())));
            let mut bounds = h.bounds(id).unwrap();
            if id == "tabs" {
                bounds.width = 160.0;
            }
            ring(&mut h, id, bounds, -1.0);
        }
        // A click focuses without a ring, the next key shows it.
        h.click(send.center());
        h.move_to((5.0, 5.0));
        let pixels = h.pixels(1.0).0;
        assert_ne!(
            pixel(&pixels, 1_440.0, send.center_x(), send.y - 3.0),
            rgb(t.link)
        );
        assert_eq!(h.focused(), Some("send".into()));
        h.key(Named::Shift, Modifiers::empty());
        ring(&mut h, "send", send, 3.0);
    }
}

#[test]
fn the_window_works_in_small_sizes() {
    for (width, height) in [
        (960.0, 600.0),
        (1_280.0, 720.0),
        (1_440.0, 900.0),
        (2_560.0, 1_440.0),
    ] {
        let mut h = window(width, height);
        h.app.sizes.console_open = true;
        resize(&mut h, width, height);
        if width == 960.0 {
            h.save(gallery::out("state-small"), 2.0).unwrap();
        }
        assert_eq!(h.passes, 1);
    }
}

/// The same window through iced's own test tool, compared with a saved
/// picture. Set `ICED_TEST_BACKEND` to choose the renderer.
#[test]
fn snapshot_with_iced_test() {
    let app = Gallery::mockup();
    api_ui_kit::testkit::load_fonts();
    let mut ui = iced_test::Simulator::with_size(
        api_ui_kit::font::settings(),
        Size::new(1_440.0, 900.0),
        app.view(),
    );
    let picture = ui.snapshot(&app.theme()).unwrap();
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/snapshots/window");
    assert!(picture.matches_image(folder).unwrap());
    ui.click("Save as example")
        .expect("text can be found and clicked");
}
