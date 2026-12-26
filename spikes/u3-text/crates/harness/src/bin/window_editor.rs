//! Opens one real window for about 30 seconds, types into the editors by
//! message (never by system keystrokes), and prints frame intervals.

use std::time::Instant;

use code_editor::fallback::{self, SimpleEditor};
use code_editor::{Command, Editor, Language, Look, Message, PlaceholderStyle};
use harness::headless::load_font;
use harness::{fixtures as fx, mem, stats::Stats};
use iced::{Element, Subscription, Task, window};

/// Frames between two letters. At 120 Hz this is 20 letters a second.
const PAUSE: usize = 6;

#[derive(Debug, Clone)]
enum Msg {
    Frame(Instant),
    Editor(Message),
    Simple(fallback::Message),
}

#[derive(Debug, Clone, Copy)]
enum Step {
    /// Puts text number `n` into the editor.
    Open(usize),
    Focus,
    Wait,
    /// Types this many letters at a share of the text.
    Type(usize, f32),
    ReplaceAll,
    Undo,
    Simple(usize),
    TypeSimple(usize, f32),
}

const SCRIPT: &[Step] = &[
    Step::Open(0),
    Step::Focus,
    Step::Wait,
    Step::Type(60, 0.0),
    Step::Type(60, 0.5),
    Step::Type(60, 0.99),
    Step::ReplaceAll,
    Step::Wait,
    Step::Undo,
    Step::Wait,
    Step::Open(1),
    Step::Wait,
    Step::Type(60, 0.01),
    Step::Type(60, 0.5),
    Step::Type(60, 0.99),
    Step::Simple(0),
    Step::Wait,
    Step::TypeSimple(60, 0.5),
    Step::Simple(2),
    Step::Wait,
    Step::TypeSimple(40, 0.01),
];

struct App {
    texts: [String; 3],
    look: Look,
    editor: Editor,
    simple: Option<SimpleEditor>,
    step: usize,
    frame: usize,
    typed: usize,
    last: Option<Instant>,
    /// Intervals right after a letter, and the others.
    letters: Stats,
    others: Stats,
    was_letter: bool,
}

impl App {
    fn new() -> Self {
        let look = Look::light(load_font());
        let texts = [
            fx::formatted(1_990_000 * 97 / 100),
            fx::minified(1_990_000),
            fx::minified(100_000),
        ];
        println!(
            "texts: 0 = {:.2} MB, {} lines; 1 = {:.2} MB, one line; 2 = {:.2} MB, one line",
            texts[0].len() as f64 / 1e6,
            texts[0].lines().count(),
            texts[1].len() as f64 / 1e6,
            texts[2].len() as f64 / 1e6,
        );
        let mut editor = Editor::new("", Language::Json, &look);
        let (color, background) = (look.key, look.selection);
        editor.set_variables(move |_| Some(PlaceholderStyle { color, background }));
        Self {
            texts,
            look,
            editor,
            simple: None,
            step: 0,
            frame: 0,
            typed: 0,
            last: None,
            letters: Stats::default(),
            others: Stats::default(),
            was_letter: false,
        }
    }

    fn update(&mut self, message: Msg) -> Task<Msg> {
        match message {
            Msg::Editor(message) => self.editor.update(message).0.map(Msg::Editor),
            Msg::Simple(message) => {
                if let Some(simple) = &mut self.simple {
                    simple.update(message);
                }
                Task::none()
            }
            Msg::Frame(now) => self.on_frame(now),
        }
    }

    fn place(text: &str, share: f32) -> (usize, usize) {
        let lines = text.lines().count();
        if lines > 1 {
            ((lines as f32 * share) as usize, 4)
        } else {
            (0, (text.len() as f32 * share) as usize)
        }
    }

    fn on_frame(&mut self, now: Instant) -> Task<Msg> {
        if let Some(last) = self.last.replace(now) {
            let stats = if self.was_letter {
                &mut self.letters
            } else {
                &mut self.others
            };
            stats.push(now - last);
        }
        self.was_letter = false;
        let Some(step) = SCRIPT.get(self.step).copied() else {
            return iced::exit();
        };
        self.frame += 1;
        let first = self.frame == 1;
        let letter = |i: usize| ["a", "\"", "1", " ", "{"][i % 5];
        let mut task = Task::none();
        let done = match step {
            Step::Open(n) => {
                if first {
                    self.simple = None;
                    let text = self.texts[n].clone();
                    task = self.editor.set_text(&text).map(Msg::Editor);
                }
                self.frame > 30
            }
            Step::Focus => {
                task = self.editor.focus().map(Msg::Editor);
                true
            }
            Step::Wait => self.frame > 60,
            Step::ReplaceAll => {
                if first {
                    // Something different, so that every line changes.
                    let text = self.texts[0].replace("  ", "    ");
                    let start = Instant::now();
                    task = self.editor.replace_all(&text).map(Msg::Editor);
                    println!(
                        "  replace_all took {:.1} ms",
                        start.elapsed().as_secs_f64() * 1e3
                    );
                    self.was_letter = true;
                }
                self.frame > 30
            }
            Step::Undo => {
                if first {
                    let start = Instant::now();
                    task = self.editor.perform(Command::Undo).0.map(Msg::Editor);
                    println!("  undo took {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
                    self.was_letter = true;
                }
                self.frame > 30
            }
            Step::Type(count, share) => {
                if first {
                    let text = self.editor.text();
                    let (line, column) = Self::place(&text, share);
                    task = self.editor.set_cursor(line, column).map(Msg::Editor);
                    self.typed = 0;
                } else if self.frame % PAUSE == 0 {
                    let (next, changed) = self.editor.insert(letter(self.typed));
                    if !changed {
                        println!("  a letter did not arrive");
                    }
                    task = next.map(Msg::Editor);
                    self.was_letter = true;
                    self.typed += 1;
                }
                self.typed > count
            }
            Step::Simple(n) => {
                if first {
                    self.simple = Some(SimpleEditor::new(&self.texts[n], true, &self.look));
                }
                self.frame > 30
            }
            Step::TypeSimple(count, share) => {
                if let Some(simple) = &mut self.simple {
                    if first {
                        let (line, column) = Self::place(&simple.text(), share);
                        simple.set_cursor(line, column);
                        self.typed = 0;
                    } else if self.frame % PAUSE == 0 {
                        simple.update(fallback::Message::Insert(letter(self.typed).into()));
                        self.was_letter = true;
                        self.typed += 1;
                    }
                }
                self.typed > count
            }
        };
        if done {
            for (name, stats) in [("after a change", &self.letters), ("others", &self.others)] {
                println!(
                    "{:<22} {name:<15} {stats}  >16.7: {}  >50: {}",
                    format!("{step:?}"),
                    stats.over(16.7),
                    stats.over(50.0)
                );
            }
            println!("  {}", mem::line(""));
            self.step += 1;
            self.frame = 0;
            self.letters = Stats::default();
            self.others = Stats::default();
        }
        task
    }

    fn view(&self) -> Element<'_, Msg> {
        match &self.simple {
            Some(simple) => simple.view().map(Msg::Simple),
            None => self.editor.view().map(Msg::Editor),
        }
    }
}

fn main() -> iced::Result {
    iced::application(App::new, App::update, App::view)
        .title("U3 test window")
        .window(window::Settings {
            size: iced::Size::new(1000.0, 700.0),
            ..window::Settings::default()
        })
        .subscription(|_| -> Subscription<Msg> { window::frames().map(Msg::Frame) })
        .run()
}
