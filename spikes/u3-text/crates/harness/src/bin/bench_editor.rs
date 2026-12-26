//! Cost per key of the editor as Repost would use it: patched, optional
//! features off, variables on. All of it blocks the UI thread.

use std::time::{Duration, Instant};

use code_editor::{Command, Editor, Language, Look, Message, PlaceholderStyle};
use harness::fixtures as fx;
use harness::headless::{App, Driven, Headless, load_font};
use harness::{input, stats::Stats};
use iced::keyboard::key::Named;
use iced::{Element, Event, Point, Size, Task, mouse};

type Any = Box<dyn std::error::Error>;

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

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// Repeats an event, but not longer than ten seconds.
fn repeat(ui: &mut Headless, page: &mut Page, n: usize, event: impl Fn(usize) -> Event) -> Stats {
    let mut stats = Stats::default();
    let start = Instant::now();
    ui.present();
    for i in 0..n {
        let cpu = ui.drive(page, &[event(i)]).total();
        // Shapes and uploads the text. Reading the picture back is in here as
        // well, about 4 ms that a window does not need.
        stats.push(cpu + ui.present().1);
        if start.elapsed().as_secs() >= 10 {
            break;
        }
    }
    stats
}

fn show(label: &str, stats: &Stats) {
    println!(
        "  {label:<18} {stats}  >16.7: {}  >50: {}",
        stats.over(16.7),
        stats.over(50.0)
    );
}

/// Sends a command as a menu would, then draws.
fn perform(ui: &mut Headless, page: &mut Page, command: Command) -> Driven {
    let start = Instant::now();
    let _ = page.0.perform(command);
    let update = start.elapsed();
    let mut driven = ui.drive(page, &[]);
    driven.update += update;
    driven
}

fn bench(ui: &mut Headless, look: &Look, text: &str, wrap: bool) -> Result<(), Any> {
    let start = Instant::now();
    let mut editor = Editor::new(text, Language::Json, look);
    let new = start.elapsed();
    editor.set_wrap(wrap);
    let (color, background) = (look.key, look.selection);
    editor.set_variables(move |_| Some(PlaceholderStyle { color, background }));
    let mut page = Page(editor);
    let first = ui.drive(&mut page, &[]);
    println!(
        "\n{:.2} MB, {} lines, wrap {wrap}: new {:.0} ms, first frame {:.0} ms",
        text.len() as f64 / 1e6,
        text.lines().count(),
        ms(new),
        ms(first.total())
    );
    ui.point(300.0, 100.0);
    let at = Point::new(300.0, 100.0);
    ui.drive(
        &mut page,
        &[
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ],
    );
    let lines = text.lines().count();
    let length = text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
    for place in ["start", "middle", "end"] {
        let part = match place {
            "start" => 0.01,
            "middle" => 0.5,
            _ => 0.99,
        };
        let task = if lines > 1 {
            page.0.set_cursor((lines as f64 * part) as usize, 4)
        } else {
            page.0.set_cursor(0, (length as f64 * part) as usize)
        };
        // Without the scrolling in this task, the text at the cursor would not
        // be on screen.
        ui.run(&mut page, task);
        ui.drive(&mut page, &[]);
        ui.drive(&mut page, &[]);
        let before = page.0.text().len();
        let letters = ['a', 'b', '"', ' ', '1'];
        let typed = repeat(ui, &mut page, 100, |i| input::character(letters[i % 5]));
        if page.0.text().len() < before + typed.len() {
            return Err(format!("typing at the {place} did not arrive").into());
        }
        show(&format!("{place}: letters"), &typed);
        let before = page.0.text().len();
        let removed = repeat(ui, &mut page, 30, |_| input::named(Named::Backspace));
        if page.0.text().len() >= before {
            return Err("Backspace did nothing".into());
        }
        show(&format!("{place}: Backspace"), &removed);
        let enters = repeat(ui, &mut page, 10, |_| input::named(Named::Enter));
        show(&format!("{place}: Enter"), &enters);
        let before = page.0.text();
        let undone = repeat(ui, &mut page, 8, |_| input::command('z'));
        if page.0.text() == before {
            return Err("undo did nothing".into());
        }
        show(&format!("{place}: undo"), &undone);
        let moved = repeat(ui, &mut page, 40, |_| input::named(Named::ArrowDown));
        show(&format!("{place}: arrow down"), &moved);
    }
    let before = ui.present().0;
    let delta = mouse::ScrollDelta::Pixels { x: 0.0, y: 60.0 };
    let wheel = repeat(ui, &mut page, 200, |_| {
        Event::Mouse(mouse::Event::WheelScrolled { delta })
    });
    if text.len() > 20_000 && (wrap || lines > 1) && ui.present().0 == before {
        return Err("the wheel does nothing".into());
    }
    show("wheel", &wheel);

    let all = perform(ui, &mut page, Command::SelectAll);
    let text_before = page.0.text();
    let start = Instant::now();
    let read = page.0.text().len();
    let read_took = start.elapsed();
    let start = Instant::now();
    let _ = page.0.replace_all(text);
    let replace = start.elapsed();
    let drawn = ui.drive(&mut page, &[]);
    if page.0.text() != text {
        return Err("replace_all is wrong".into());
    }
    let undo = perform(ui, &mut page, Command::Undo);
    if page.0.text() != text_before {
        return Err("undo of replace_all needs more than one step".into());
    }
    let redo = perform(ui, &mut page, Command::Redo);
    let start = Instant::now();
    let _ = page.0.set_text(text);
    let set = start.elapsed();
    let _ = read;
    println!(
        "  select all {:.1}  text() {:.1}  replace_all {:.1} + frame {:.1}  undo it {:.1}  redo it {:.1}  set_text {:.1} ms",
        ms(all.total()),
        ms(read_took),
        ms(replace),
        ms(drawn.total()),
        ms(undo.total()),
        ms(redo.total()),
        ms(set)
    );
    Ok(())
}

fn main() -> Result<(), Any> {
    let font = load_font();
    let look = Look::light(font);
    let mut ui = Headless::new(Size::new(900.0, 600.0), 2.0, "wgpu", font).ok_or("no renderer")?;
    let only = std::env::args().nth(1).unwrap_or_default();
    if only != "line" {
        for size in [500_000, 1_990_000, 5_000_000, 10_000_000] {
            // The generator lands a little above the size asked for.
            let mut text = fx::formatted(size * 97 / 100);
            text.truncate(text.len());
            for wrap in [true, false] {
                bench(&mut ui, &look, &text, wrap)?;
            }
        }
    }
    if only != "many" {
        for size in [4_000, 20_000, 100_000, 500_000, 1_990_000] {
            for wrap in [true, false] {
                bench(&mut ui, &look, &fx::minified(size), wrap)?;
            }
        }
    }
    Ok(())
}
