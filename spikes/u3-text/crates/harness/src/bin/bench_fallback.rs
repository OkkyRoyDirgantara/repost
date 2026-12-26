//! The same measurements as `bench_editor`, for the editor on iced's own
//! `text_editor`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use code_editor::fallback::{Message, SimpleEditor};
use code_editor::{Command, Look};
use harness::fixtures as fx;
use harness::headless::{App, Headless, load_font};
use harness::{input, stats::Stats};
use iced::keyboard::key::Named;
use iced::widget::text_editor::{Action, Content, Edit};
use iced::{Element, Event, Point, Size, Task, mouse};

type Any = Box<dyn std::error::Error>;

struct Page(SimpleEditor);

impl App for Page {
    type Message = Message;
    fn update(&mut self, message: Message) -> Task<Message> {
        self.0.update(message);
        Task::none()
    }
    fn view(&self) -> Element<'_, Message> {
        self.0.view()
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn repeat(ui: &mut Headless, page: &mut Page, n: usize, event: impl Fn(usize) -> Event) -> Stats {
    let mut stats = Stats::default();
    ui.present();
    let start = Instant::now();
    for i in 0..n {
        let cpu = ui.drive(page, &[event(i)]).total();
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

fn bench(ui: &mut Headless, look: &Look, text: &str) -> Result<(), Any> {
    let start = Instant::now();
    let mut editor = SimpleEditor::new(text, true, look);
    let new = start.elapsed();
    let color = look.key;
    editor.set_variables(move |_| Some(color));
    let mut page = Page(editor);
    let first = ui.drive(&mut page, &[]);
    // The sensor answers the first frame with `Ready`, which loads the text.
    let second = ui.drive(&mut page, &[]);
    let lines = text.lines().count();
    println!(
        "\n{:.2} MB, {lines} lines: new {:.0} ms, first frame {:.0} ms, second {:.0} ms",
        text.len() as f64 / 1e6,
        ms(new),
        ms(first.total()),
        ms(second.total())
    );
    let at = Point::new(300.0, 100.0);
    ui.point(at.x, at.y);
    ui.drive(
        &mut page,
        &[
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ],
    );
    let length = text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
    for (place, part) in [("start", 0.01), ("middle", 0.5), ("end", 0.99)] {
        if lines > 1 {
            page.0.set_cursor((lines as f64 * part) as usize, 4);
        } else {
            page.0.set_cursor(0, (length as f64 * part) as usize);
        }
        let jump = ui.drive(&mut page, &[]);
        println!("  {place}: jump there   {:.1} ms", ms(jump.total()));
        let before = page.0.text().len();
        let letters = ['a', 'b', '"', ' ', '1'];
        let typed = repeat(ui, &mut page, 100, |i| input::character(letters[i % 5]));
        if page.0.text().len() < before + typed.len() {
            return Err(format!("typing at the {place} did not arrive").into());
        }
        show(&format!("{place}: letters"), &typed);
        let enters = repeat(ui, &mut page, 10, |_| input::named(Named::Enter));
        show(&format!("{place}: Enter"), &enters);
        let undone = repeat(ui, &mut page, 8, |_| input::command('z'));
        show(&format!("{place}: undo"), &undone);
        let moved = repeat(ui, &mut page, 40, |_| input::named(Named::ArrowDown));
        show(&format!("{place}: arrow down"), &moved);
    }
    let delta = mouse::ScrollDelta::Pixels { x: 0.0, y: 60.0 };
    let wheel = repeat(ui, &mut page, 200, |_| {
        Event::Mouse(mouse::Event::WheelScrolled { delta })
    });
    show("wheel", &wheel);
    let before = page.0.text();
    let start = Instant::now();
    page.0.replace_all(text);
    let replace = start.elapsed();
    let drawn = ui.drive(&mut page, &[]);
    if page.0.text() != text {
        return Err("replace_all is wrong".into());
    }
    let start = Instant::now();
    page.0
        .perform(Command::Undo)
        .1
        .then_some(())
        .ok_or("no undo")?;
    let undo = start.elapsed();
    let undo_frame = ui.drive(&mut page, &[]);
    if page.0.text() != before {
        return Err("undo of replace_all needs more than one step".into());
    }
    println!(
        "  replace_all {:.1} + frame {:.1}  undo it {:.1} + frame {:.1} ms",
        ms(replace),
        ms(drawn.total()),
        ms(undo),
        ms(undo_frame.total())
    );
    Ok(())
}

fn main() -> Result<(), Any> {
    let font = load_font();
    let look = Look::light(font);
    let mut ui = Headless::new(Size::new(900.0, 600.0), 2.0, "wgpu", font).ok_or("no renderer")?;
    println!("iced alone: paste over a selection of everything");
    for size in [50_000, 100_000, 200_000, 400_000] {
        let text = fx::formatted(size);
        let mut content: Content = Content::with_text(&text);
        content.perform(Action::SelectAll);
        let start = Instant::now();
        content.perform(Action::Edit(Edit::Paste(Arc::new(text.clone()))));
        println!(
            "  {} lines  {:.0} ms",
            text.lines().count(),
            ms(start.elapsed())
        );
    }
    for size in [100_000, 500_000, 1_000_000, 1_990_000, 5_000_000] {
        bench(&mut ui, &look, &fx::formatted(size * 97 / 100))?;
    }
    for size in [4_000, 20_000, 100_000, 500_000] {
        bench(&mut ui, &look, &fx::minified(size))?;
    }
    Ok(())
}
