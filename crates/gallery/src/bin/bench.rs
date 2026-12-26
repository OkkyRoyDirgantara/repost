//! Time of every phase of a frame, without a window. Run with `--release`.

use std::time::{Duration, Instant};

use api_ui_kit::focus::Move;
use api_ui_kit::model::kv::Column;
use api_ui_kit::testkit::{Harness, Timing};
use gallery::{Gallery, Place, data, place_id};
use iced::Size;
use iced::advanced::renderer::Headless as _;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;

const SIZE: (f32, f32) = (1_440.0, 900.0);

fn percentile(values: &mut [Duration], share: f64) -> f64 {
    values.sort_unstable();
    let at = ((values.len() as f64 * share).ceil() as usize).clamp(1, values.len()) - 1;
    values[at].as_secs_f64() * 1_000.0
}

fn report(name: &str, timings: &[Timing]) {
    let column = |f: fn(&Timing) -> Duration| {
        let mut values: Vec<_> = timings.iter().map(f).collect();
        (
            percentile(&mut values, 0.5),
            percentile(&mut values, 0.95),
            percentile(&mut values, 1.0),
        )
    };
    let total = column(Timing::total);
    println!(
        "{name:<44} n={:<4} total p50 {:.2} p95 {:.2} max {:.2} | p50: events {:.2} app {:.3} view {:.2} layout {:.2} redraw {:.2} draw {:.2}",
        timings.len(),
        total.0,
        total.1,
        total.2,
        column(|t| t.events).0,
        column(|t| t.app).0,
        column(|t| t.view).0,
        column(|t| t.layout).0,
        column(|t| t.redraw).0,
        column(|t| t.draw).0,
    );
}

fn sidebar(rows: usize) -> Harness<Gallery> {
    let mut app = Gallery::with_nodes(data::large_tree(rows));
    app.expanded = app.nodes.iter().map(|n| n.id).collect();
    app.nodes_changed();
    app.open("a", data::product_page());
    assert_eq!(app.rows.len(), rows);
    Harness::new(app, SIZE)
}

fn table(rows: usize) -> Harness<Gallery> {
    let mut app = Gallery::with_nodes(data::large_tree(2_000));
    app.expanded = app.nodes.iter().map(|n| n.id).collect();
    app.nodes_changed();
    let tab = app.open("a", data::large_page(rows));
    let cell = app.cell(tab, rows / 2, Column::Value);
    let mut h = Harness::new(app, SIZE);
    if let Some(cell) = cell {
        h.run(Gallery::focus_to(Move::To(place_id(
            tab,
            Place::Cell(cell),
        ))));
    }
    h
}

fn scroll(name: &str, rows: usize, by: f32) {
    let mut h = sidebar(rows);
    h.move_to((200.0, 500.0));
    let timings: Vec<_> = (0..600)
        .map(|_| {
            h.wheel(-by);
            h.timing
        })
        .collect();
    report(name, &timings);
}

fn typing(name: &str, rows: usize) {
    let mut h = table(rows);
    let timings: Vec<_> = "the quick {{brown}} fox jumps over 你好 the lazy dog "
        .chars()
        .cycle()
        .take(300)
        .map(|c| {
            h.type_text(&c.to_string());
            h.timing
        })
        .collect();
    report(name, &timings);
}

fn main() {
    let first = sidebar(2_000);
    println!(
        "renderer {}, {} x {}, times in ms",
        first.renderer.name(),
        SIZE.0,
        SIZE.1
    );

    // First frame: nothing is shaped yet, apart from the fonts themselves.
    let start = Instant::now();
    let _ = Harness::new(Gallery::mockup(), SIZE);
    println!(
        "first frame of a second window: {:.1} ms",
        start.elapsed().as_secs_f64() * 1_000.0
    );

    scroll("scroll 2,000 rows, 12 px per frame", 2_000, 12.0);
    scroll("scroll 2,000 rows, 120 px per frame", 2_000, 97.0);
    scroll("scroll 2,000 rows, 1,500 px per frame", 2_000, 1_483.0);
    scroll("scroll 50,000 rows, 97 px per frame", 50_000, 97.0);

    let mut h = sidebar(2_000);
    let timings: Vec<_> = (0..300)
        .map(|i| {
            h.move_to((150.0 + (i % 40) as f32, 170.0 + (i * 7 % 600) as f32));
            h.timing
        })
        .collect();
    report("mouse over the rows", &timings);

    let mut h = sidebar(2_000);
    h.run(Gallery::focus_to(Move::To("tree".into())));
    let timings: Vec<_> = (0..300)
        .map(|_| {
            h.key(Named::ArrowDown, Modifiers::empty());
            h.timing
        })
        .collect();
    report("arrow key in 2,000 rows", &timings);

    let mut h = sidebar(2_000);
    h.run(Gallery::focus_to(Move::To("filter".into())));
    let timings: Vec<_> = "daftar pesanan 10"
        .chars()
        .map(|c| {
            h.type_text(&c.to_string());
            h.timing
        })
        .collect();
    report("type in the filter of 2,000 rows", &timings);

    typing("type in a table of 100 rows", 100);
    typing("type in a table of 1,000 rows", 1_000);

    for rows in [100, 1_000] {
        let mut h = table(rows);
        h.move_to((800.0, 420.0));
        let timings: Vec<_> = (0..300)
            .map(|i| {
                h.wheel(if i % 120 < 60 { 40.0 } else { -40.0 });
                h.timing
            })
            .collect();
        report(&format!("scroll a table of {rows} rows"), &timings);
    }

    // Undo and delete replace whole rows.
    let mut h = table(100);
    let timings: Vec<_> = (0..40)
        .map(|_| {
            h.key(Named::Backspace, Modifiers::COMMAND | Modifiers::SHIFT);
            h.timing
        })
        .collect();
    report("delete a row of 100", &timings);

    for kilobytes in [1, 10, 100, 1_000] {
        let mut app = Gallery::with_nodes(vec![]);
        let tab = app.open(
            "a",
            data::empty_page(&format!(
                "https://a.test/{}",
                "abcdefgh/".repeat(kilobytes * 114)
            )),
        );
        let mut h = Harness::new(app, SIZE);
        h.run(Gallery::focus_to(Move::To(place_id(tab, Place::Url))));
        let timings: Vec<_> = (0..12)
            .map(|_| {
                h.type_text("x");
                h.timing
            })
            .collect();
        report(&format!("type in a URL of {kilobytes} KB"), &timings);
    }

    // Drawing all pixels again. The real app only does this in `tiny-skia`
    // when the whole window changed; with `wgpu` this includes a copy back.
    let mut h = Harness::new(Gallery::mockup(), SIZE);
    let mut values: Vec<_> = (0..20)
        .map(|_| {
            h.step(&[]);
            let size = Size::new(2_880, 1_800);
            let start = Instant::now();
            let pixels = h.renderer.screenshot(size, 2.0, iced::Color::WHITE);
            assert!(!pixels.is_empty());
            start.elapsed()
        })
        .collect();
    println!(
        "all pixels of 2880 x 1800: p50 {:.1} p95 {:.1} ms",
        percentile(&mut values, 0.5),
        percentile(&mut values, 0.95)
    );
}
