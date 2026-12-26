//! Opens one real window for about 35 seconds, plays a fixed script on the
//! viewer, and prints frame intervals and memory. Closes by itself.

#[path = "../tests/support/mod.rs"]
mod support;

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use api_editor::text::{
    Cancel, Document, Language, Matcher, Query, Source, ViewOptions, format_text, search,
};
use api_editor::view::{BigText, BigTextView, Style};
use api_ui_kit::tokens;
use iced::{Element, Subscription, Task, window};
use support::fixtures as fx;
use support::{mem, stats::Stats};

#[derive(Debug, Clone, Copy)]
enum Step {
    Idle(f32),
    /// Opens in the background and shows the first part at once.
    Open(usize, bool),
    /// Prettifies the open document in the background, scrolling meanwhile.
    Format,
    /// Rows per frame.
    Scroll(f32, f32),
    Jump(f32),
    Search,
    Close,
}

const NAMES: [&str; 3] = [
    "100 MB JSON, many lines",
    "100 MB JSON, one line",
    "10 MB JSON, one line",
];

const SCRIPT: &[Step] = &[
    Step::Idle(1.5),
    Step::Open(0, false),
    Step::Scroll(2.0, 2.0),
    Step::Scroll(1.5, 30.0),
    Step::Jump(1.5),
    Step::Search,
    Step::Close,
    Step::Idle(1.5),
    Step::Open(1, true),
    Step::Scroll(2.0, 2.0),
    Step::Scroll(1.5, 30.0),
    Step::Jump(1.5),
    Step::Search,
    Step::Format,
    Step::Scroll(1.5, 2.0),
    Step::Close,
    Step::Idle(1.5),
    Step::Open(2, true),
    Step::Format,
    Step::Scroll(1.0, 2.0),
    Step::Close,
    Step::Idle(2.0),
];

/// Opens and closes many times, to see whether memory keeps growing.
const MEMORY: &[Step] = &[
    Step::Open(0, false),
    Step::Scroll(0.4, 30.0),
    Step::Close,
    Step::Idle(0.3),
    Step::Open(1, true),
    Step::Scroll(0.4, 30.0),
    Step::Close,
    Step::Idle(0.3),
    Step::Open(2, true),
    Step::Format,
    Step::Close,
    Step::Idle(0.3),
];
const MEMORY_ROUNDS: usize = 12;

enum Done {
    Document(Result<Document, String>),
    Matches(Vec<std::ops::Range<u64>>),
}

struct App {
    script: Vec<Step>,
    text: Option<BigText>,
    style: Style,
    paths: Vec<PathBuf>,
    step: usize,
    since: Instant,
    last: Option<Instant>,
    frames: Stats,
    worker: Option<Receiver<Done>>,
    random: fx::Random,
}

impl App {
    fn new(paths: Vec<PathBuf>) -> Self {
        let script = if std::env::args().nth(1).as_deref() == Some("memory") {
            MEMORY.repeat(MEMORY_ROUNDS)
        } else {
            SCRIPT.to_vec()
        };
        Self {
            script,
            text: None,
            style: Style::new(&tokens::LIGHT),
            paths,
            step: 0,
            since: Instant::now(),
            last: None,
            frames: Stats::default(),
            worker: None,
            random: fx::Random::new(5),
        }
    }

    fn start(&mut self) -> Result<(), String> {
        let Some(step) = self.script.get(self.step).copied() else {
            return Ok(());
        };
        let (send, receive) = channel();
        match step {
            Step::Open(file, wrap) => {
                let path = self.paths.get(file).ok_or("no such file")?;
                let handle = File::open(path).map_err(|e| e.to_string())?;
                let source = Source::from_file(handle, None).map_err(|e| e.to_string())?;
                let preview = Document::preview(source.clone(), Some(Language::Json));
                let mut text = BigText::new(Arc::new(preview));
                text.set_wrap(wrap);
                self.text = Some(text);
                std::thread::spawn(move || {
                    let document = Document::open(source, Some(Language::Json), &Cancel::new());
                    let _ = send.send(Done::Document(document.map_err(|e| e.to_string())));
                });
                self.worker = Some(receive);
            }
            Step::Format => {
                let document = self.text.as_ref().ok_or("nothing open")?.document();
                std::thread::spawn(move || {
                    let options = ViewOptions {
                        indent: 2,
                        ..ViewOptions::new(fx::temp_dir())
                    };
                    let pretty =
                        format_text(document.source(), Language::Json, &options, &Cancel::new());
                    let _ = send.send(Done::Document(pretty.map_err(|e| e.to_string())));
                });
                self.worker = Some(receive);
            }
            Step::Search => {
                let document = self.text.as_ref().ok_or("nothing open")?.document();
                let query = Query {
                    text: "harbor".into(),
                    ..Query::default()
                };
                let matcher = Matcher::new(&query)?;
                std::thread::spawn(move || {
                    let _ = search(&document, &matcher, &Cancel::new(), |batch| {
                        let _ = send.send(Done::Matches(batch));
                    });
                });
                self.worker = Some(receive);
            }
            Step::Close => {
                let document = self.text.take().map(|text| text.document());
                // Freeing a large document can take a few milliseconds.
                std::thread::spawn(move || drop(document));
            }
            Step::Idle(_) | Step::Scroll(..) | Step::Jump(_) => {}
        }
        Ok(())
    }

    /// Returns whether the step is over.
    fn advance(&mut self, step: Step) -> Result<bool, String> {
        let elapsed = self.since.elapsed();
        let over = |seconds: f32| elapsed >= Duration::from_secs_f32(seconds);
        Ok(match step {
            Step::Idle(seconds) => over(seconds),
            Step::Scroll(seconds, rows) => {
                if let Some(text) = &mut self.text {
                    text.scroll_by(rows);
                }
                over(seconds)
            }
            Step::Jump(seconds) => {
                let ratio = self.random.below(1_000_000) as f64 / 1e6;
                if let Some(text) = &mut self.text {
                    text.scroll_to_ratio(ratio);
                }
                over(seconds)
            }
            Step::Close => over(0.5),
            Step::Open(..) | Step::Format | Step::Search => {
                let (Some(text), Some(worker)) = (&mut self.text, &self.worker) else {
                    return Ok(true);
                };
                text.scroll_by(1.0);
                loop {
                    match worker.try_recv() {
                        Ok(Done::Document(document)) => {
                            let document = Arc::new(document?);
                            if matches!(step, Step::Open(..)) {
                                text.complete(document);
                            } else {
                                text.replace(document);
                            }
                        }
                        Ok(Done::Matches(batch)) => {
                            text.add_matches(batch);
                            if text.search_state().current.is_none() {
                                text.go_to_match(true);
                            }
                        }
                        Err(TryRecvError::Empty) => break false,
                        Err(TryRecvError::Disconnected) => break true,
                    }
                }
            }
        })
    }

    fn frame(&mut self, now: Instant) -> Task<Instant> {
        if let Some(last) = self.last.replace(now) {
            self.frames.push(now - last);
        }
        let Some(step) = self.script.get(self.step).copied() else {
            return iced::exit();
        };
        match self.advance(step) {
            Err(error) => {
                println!("stopped at {step:?}: {error}");
                return iced::exit();
            }
            Ok(false) => return Task::none(),
            Ok(true) => {}
        }
        let name = match step {
            Step::Open(file, _) => NAMES.get(file).copied().unwrap_or(""),
            _ => "",
        };
        println!(
            "{:<18} {:6.0} ms  {}  >16.7: {}  >100: {}  {name}",
            format!("{step:?}"),
            self.since.elapsed().as_secs_f64() * 1e3,
            self.frames,
            self.frames.over(16.7),
            self.frames.over(100.0),
        );
        println!("  {}", mem::line(""));
        self.step += 1;
        self.since = Instant::now();
        self.frames = Stats::default();
        if let Err(error) = self.start() {
            println!("cannot start: {error}");
            return iced::exit();
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Instant> {
        match &self.text {
            Some(text) => BigTextView::new(text, self.style).into(),
            None => iced::widget::space().into(),
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths = vec![
        fx::json_100_formatted()?,
        fx::json_100_one_line()?,
        fx::json_10_one_line()?,
    ];
    iced::application(move || App::new(paths.clone()), App::frame, App::view)
        .title("Viewer measurement")
        .settings(api_ui_kit::font::settings())
        .window(window::Settings {
            size: iced::Size::new(1200.0, 800.0),
            ..window::Settings::default()
        })
        .subscription(|_| -> Subscription<Instant> { window::frames() })
        .run()?;
    let _ = std::fs::remove_dir_all(fx::temp_dir());
    Ok(())
}
