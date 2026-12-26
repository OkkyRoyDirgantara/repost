//! Editor work on the whole text, which blocks the UI thread, and memory
//! while typing for a long time: `bench_whole [letters]`.

#[path = "../tests/support/mod.rs"]
mod support;

use std::time::{Duration, Instant};

use api_editor::code::{Command, Editor, Language, Look, Message};
use api_editor::text::Query;
use api_ui_kit::tokens;
use iced::{Element, Size, Task};
use support::headless::{App, Headless, load_font};
use support::{fixtures as fx, input, mem};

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

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e3
}

/// The slowest of five runs, and the middle one.
fn timed(label: &str, mut run: impl FnMut()) {
    let mut all: Vec<f64> = (0..5)
        .map(|_| {
            let start = Instant::now();
            run();
            ms(start)
        })
        .collect();
    all.sort_by(f64::total_cmp);
    println!(
        "  {label:<34} middle {:8.2} ms   worst {:8.2} ms",
        all[2], all[4]
    );
}

fn whole(label: &str, text: &str) {
    println!(
        "{label}, {} bytes, {} lines",
        text.len(),
        text.lines().count()
    );
    let look = Look::new(&tokens::LIGHT);
    let mut editor = Editor::new(text, Language::Json, &look);
    timed("set_text", || drop(editor.set_text(text)));
    timed("text", || {
        std::hint::black_box(editor.text().len());
    });
    timed("one letter, undo, new tier", || {
        drop(editor.insert("x"));
        drop(editor.perform(Command::Undo));
    });
    for (name, query) in [
        ("find, no match", "no such word here"),
        ("find, some", "harbor copper"),
        ("find, more than counted", "e"),
    ] {
        let query = Query {
            text: query.into(),
            ..Query::default()
        };
        timed(name, || drop(editor.find(&query)));
        println!("    {} matches", editor.found().matches);
    }
    editor.end_find();
    timed("beautify", || {
        drop(editor.beautify());
        drop(editor.perform(Command::Undo));
    });
    timed("select all, cut, undo", || {
        drop(editor.perform(Command::SelectAll));
        drop(editor.perform(Command::Cut));
        drop(editor.perform(Command::Undo));
    });
}

fn typing(label: &str, text: &str, letters: usize) {
    let font = load_font();
    let Some(mut ui) = Headless::new(Size::new(1000.0, 700.0), 2.0, "tiny-skia", font) else {
        return;
    };
    println!("{label}: {letters} letters. {}", mem::line("before"));
    let editor = Editor::new(text, Language::Json, &Look::new(&tokens::LIGHT));
    let mut page = Page(editor);
    ui.drive(&mut page, &[]);
    let focus = page.0.focus();
    ui.run(&mut page, focus);
    let lines = text.lines().count();
    let cursor = page.0.set_cursor(lines / 2, 4);
    ui.run(&mut page, cursor);
    ui.drive(&mut page, &[]);
    println!("  {}", mem::line("shown"));
    let mut worst = Duration::ZERO;
    let alphabet = ['a', '"', '1', ' ', '{'];
    for i in 1..=letters {
        let start = Instant::now();
        ui.drive(&mut page, &[input::character(alphabet[i % 5])]);
        worst = worst.max(start.elapsed());
        if i.is_multiple_of(40) {
            // A step of its own in the history.
            ui.drive(
                &mut page,
                &[input::named(iced::keyboard::key::Named::ArrowDown)],
            );
        }
        if [100, 500, 1_000, 2_000, 4_000].contains(&i) || i == letters {
            println!(
                "  {}  worst {worst:.1?}",
                mem::line(&format!("{i} letters"))
            );
        }
    }
    drop(page);
    println!("  {}", mem::line("closed"));
}

/// Frames while a search is on: the cursor moves, a letter is typed.
fn searching(label: &str, text: &str, wrap: bool) {
    let font = load_font();
    let Some(mut ui) = Headless::new(Size::new(1000.0, 700.0), 2.0, "tiny-skia", font) else {
        return;
    };
    println!("{label}, {} bytes, wrap {wrap}", text.len());
    for (name, query) in [
        (
            "plain",
            Query {
                text: "e".into(),
                ..Query::default()
            },
        ),
        (
            "whole word",
            Query {
                text: "harbor".into(),
                whole_word: true,
                ..Query::default()
            },
        ),
        (
            "regex",
            Query {
                text: "[a-z]+".into(),
                regex: true,
                ..Query::default()
            },
        ),
    ] {
        let mut editor = Editor::new("", Language::Json, &Look::new(&tokens::LIGHT));
        editor.set_wrap(wrap);
        drop(editor.set_text_unlimited(text));
        let mut page = Page(editor);
        ui.drive(&mut page, &[]);
        let focus = page.0.focus();
        ui.run(&mut page, focus);
        let start = Instant::now();
        let task = page.0.find(&query);
        let find = ms(start);
        ui.run(&mut page, task);
        ui.drive(&mut page, &[]);
        let lines = text.lines().count();
        let column = if lines > 1 { 4 } else { text.len() / 2 };
        let cursor = page.0.set_cursor(lines / 2, column);
        ui.run(&mut page, cursor);
        ui.drive(&mut page, &[]);
        let mut worst = [0.0f64; 2];
        for _ in 0..5 {
            for (i, event) in [
                input::named(iced::keyboard::key::Named::ArrowRight),
                input::character('e'),
            ]
            .into_iter()
            .enumerate()
            {
                let start = Instant::now();
                ui.drive(&mut page, &[event]);
                worst[i] = worst[i].max(ms(start));
            }
        }
        println!(
            "  {name:<12} find {find:8.2} ms, {:6} matches, worst frame: move {:8.2} ms, letter {:8.2} ms",
            page.0.found().matches,
            worst[0],
            worst[1]
        );
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("search") {
        searching("many lines", &fx::formatted(1_900_000), true);
        for wrap in [true, false] {
            searching("one line", &fx::minified(490_000), wrap);
            searching("one line", &fx::minified(1_990_000), wrap);
        }
        searching("many lines", &fx::formatted(9_300_000), true);
        searching("one line", &fx::minified(9_900_000), true);
        return;
    }
    let letters = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(2_000);
    typing("2 MB, many lines", &fx::formatted(1_900_000), letters);
    typing("10 KB, many lines", &fx::formatted(10_000), letters);
    whole("2 MB, many lines", &fx::formatted(1_900_000));
    whole("2 MB, one line", &fx::minified(1_990_000));
    whole("9.5 MB, many lines", &fx::formatted(9_300_000));
    whole("9.9 MB, one line", &fx::minified(9_900_000));
}
