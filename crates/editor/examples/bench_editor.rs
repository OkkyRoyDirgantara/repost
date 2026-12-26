//! Time on the UI thread for one typed letter, without a window: events,
//! `update`, layout and drawing on the CPU. `bench_editor [bytes...]` types
//! into JSON on one line of each size; without sizes it uses 0.2, 0.5, 1 and
//! 2 MB, and formatted JSON of 2 MB for comparison.

#[path = "../tests/support/mod.rs"]
mod support;

use std::time::Duration;

use api_editor::code::{Editor, Language, Look, Message};
use api_ui_kit::tokens;
use iced::{Element, Size, Task};
use support::headless::{App, Headless, load_font};
use support::{fixtures as fx, input, stats::Stats};

struct Page(Editor);

impl App for Page {
    type Message = Message;

    fn update(&mut self, message: Message) -> Task<Message> {
        self.0.update(message).0
    }

    fn view(&self) -> Element<'_, Message> {
        self.0.view()
    }
}

fn run(label: &str, text: &str, wrap: bool) -> Option<()> {
    let font = load_font();
    let mut ui = Headless::new(Size::new(1000.0, 700.0), 2.0, "tiny-skia", font)?;
    // Short enough to be edited, then replaced: a text with a line above the
    // limit takes no typing, and this measures why.
    let mut editor = Editor::new("", Language::Json, &Look::new(&tokens::LIGHT));
    editor.set_wrap(wrap);
    let _ = editor.set_text_unlimited(text);
    let lines = text.lines().count();
    let place = if lines > 1 {
        (lines / 2, 4)
    } else {
        (0, text.len() / 2)
    };
    let mut page = Page(editor);
    ui.drive(&mut page, &[]);
    let focus = page.0.focus();
    ui.run(&mut page, focus);
    let cursor = page.0.set_cursor(place.0, place.1);
    ui.run(&mut page, cursor);
    ui.drive(&mut page, &[]);
    let mut total = Stats::default();
    let mut parts = [Duration::ZERO; 4];
    let letters = ['a', '"', '1', ' ', '{'];
    for i in 0..40 {
        let driven = ui.drive(&mut page, &[input::character(letters[i % 5])]);
        total.push(driven.total());
        for (sum, part) in
            parts
                .iter_mut()
                .zip([driven.events, driven.update, driven.layout, driven.draw])
        {
            *sum += part;
        }
    }
    let mean = |d: Duration| d.as_secs_f64() * 1e3 / 40.0;
    // Shows that the letters arrived.
    let typed = page.0.text().len().saturating_sub(text.len());
    println!(
        "{label:<28} {total}   events {:.2} update {:.2} layout {:.2} draw {:.2}   colours {}, {typed} bytes typed",
        mean(parts[0]),
        mean(parts[1]),
        mean(parts[2]),
        mean(parts[3]),
        if page.0.tier() == api_editor::limits::Tier::Full {
            "on"
        } else {
            "off"
        },
    );
    Some(())
}

fn main() {
    let sizes: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![200_000, 500_000, 1_000_000, 1_990_000]
    } else {
        sizes
    };
    for bytes in sizes {
        let text = fx::minified(bytes);
        for wrap in [true, false] {
            let label = format!("one line {bytes} wrap {wrap}");
            if run(&label, &text, wrap).is_none() {
                println!("no renderer");
                return;
            }
        }
    }
    let text = fx::formatted(1_990_000 * 97 / 100);
    let _ = run("formatted 2 MB wrap true", &text, true);
}
