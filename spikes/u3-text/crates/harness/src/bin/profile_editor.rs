//! Repeats one slow case for a profiler: `profile_editor catchup|line|middle`.
//! `middle` inserts as the window test does, and counts the GPU work too.

use std::time::Instant;

use code_editor::{Command, Editor, Language, Look, Message};
use harness::fixtures as fx;
use harness::headless::{App, Headless, load_font};
use harness::{input, stats::Stats};
use iced::{Element, Event, Size, Task, mouse};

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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let font = load_font();
    let mut ui = Headless::new(Size::new(900.0, 600.0), 2.0, "wgpu", font).ok_or("no renderer")?;
    let mode = std::env::args().nth(1).unwrap_or_default();
    let middle = mode == "middle";
    let line = middle || mode == "line";
    let text = if line {
        fx::minified(1_990_000)
    } else {
        fx::formatted(1_930_000)
    };
    let mut page = Page(Editor::new(&text, Language::Json, &Look::light(font)));
    ui.drive(&mut page, &[]);
    ui.point(300.0, 100.0);
    ui.drive(
        &mut page,
        &[Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))],
    );
    let start = Instant::now();
    let mut stats = Stats::default();
    let mut slowest = (0.0, 0.0, 0.0);
    while start.elapsed().as_secs() < 8 {
        if !line {
            let _ = page.0.set_cursor(80_000, 4);
        }
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
        if middle {
            if stats.len() == 0 {
                let _ = page.0.set_cursor(0, 1_000_000);
                ui.drive(&mut page, &[]);
                ui.present();
                println!("empty present {:.2} ms", ms(ui.present().1));
            }
            let start = Instant::now();
            let (task, _) = page.0.insert("a");
            let insert = start.elapsed();
            let start = Instant::now();
            ui.run(&mut page, task);
            let tasks = start.elapsed();
            let run = ui.drive(&mut page, &[]);
            let (_, gpu) = ui.present();
            if stats.len() % 50 == 0 {
                println!(
                    "insert {:.2} tasks {:.2} update {:.2} layout {:.2} draw {:.2} present {:.2}",
                    ms(insert),
                    ms(tasks),
                    ms(run.update),
                    ms(run.layout),
                    ms(run.draw),
                    ms(gpu)
                );
            }
            stats.push(insert + tasks + run.total() + gpu);
            continue;
        }
        let run = ui.drive(&mut page, &[input::character('"')]);
        slowest.0 += ms(run.update);
        slowest.1 += ms(run.layout);
        slowest.2 += ms(run.draw);
        stats.push(run.total());
        if !line {
            let _ = page.0.perform(Command::Undo);
        }
    }
    let n = stats.len() as f64;
    println!(
        "{stats}\nmean update {:.2} layout {:.2} draw {:.2}",
        slowest.0 / n,
        slowest.1 / n,
        slowest.2 / n
    );
    Ok(())
}
