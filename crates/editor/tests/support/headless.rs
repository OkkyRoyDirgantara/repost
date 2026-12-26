//! Drives a widget tree like iced's own event loop, but without a window.
//!
//! `frame` runs layout, events and drawing on the CPU and times each part.
//! `present` renders on the GPU into a texture and reads it back.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use iced::advanced::clipboard::{self, Clipboard};
use iced::advanced::mouse;
use iced::advanced::renderer::{Headless as _, Style};
use iced::advanced::widget::operation::Outcome;
use iced::advanced::{InputMethod, renderer};
use iced::futures::{FutureExt, StreamExt};
use iced::{Color, Element, Event, Font, Pixels, Point, Size, Task, Theme, window};
use iced_runtime::user_interface::{Cache, State, UserInterface};

/// A clipboard of our own. The real one is never touched.
#[derive(Debug, Default, Clone)]
pub struct Board(pub Rc<RefCell<Option<String>>>);

impl Clipboard for Board {
    fn read(&self, _kind: clipboard::Kind) -> Option<String> {
        self.0.borrow().clone()
    }

    fn write(&mut self, _kind: clipboard::Kind, contents: String) {
        *self.0.borrow_mut() = Some(contents);
    }
}

pub struct Headless {
    pub renderer: iced::Renderer,
    pub cursor: mouse::Cursor,
    pub clipboard: Board,
    pub theme: Theme,
    pub background: Color,
    cache: Option<Cache>,
    size: Size,
    scale: f32,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Times {
    /// `view` diff and layout.
    pub layout: Duration,
    pub events: Duration,
    pub draw: Duration,
}

impl Times {
    pub fn total(&self) -> Duration {
        self.layout + self.events + self.draw
    }
}

pub struct Frame<M> {
    pub messages: Vec<M>,
    pub captured: Vec<bool>,
    pub input_method: InputMethod,
    pub times: Times,
}

/// A small iced program.
pub trait App {
    type Message;
    fn update(&mut self, message: Self::Message) -> Task<Self::Message>;
    fn view(&self) -> Element<'_, Self::Message>;
}

/// Result of [`Headless::drive`]. All of it blocks the UI thread.
pub struct Driven {
    pub captured: Vec<bool>,
    pub input_method: InputMethod,
    pub events: Duration,
    pub update: Duration,
    pub layout: Duration,
    pub draw: Duration,
}

impl Driven {
    pub fn total(&self) -> Duration {
        self.events + self.update + self.layout + self.draw
    }
}

impl Headless {
    pub fn new(size: Size, scale: f32, backend: &str, font: Font) -> Option<Self> {
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            font,
            Pixels(13.0),
            Some(backend),
        ))?;
        Some(Self {
            renderer,
            cursor: mouse::Cursor::Unavailable,
            clipboard: Board::default(),
            theme: Theme::Light,
            background: Color::WHITE,
            cache: Some(Cache::default()),
            size,
            scale,
        })
    }

    pub fn point(&mut self, x: f32, y: f32) {
        self.cursor = mouse::Cursor::Available(Point::new(x, y));
    }

    pub fn resize(&mut self, size: Size) {
        self.size = size;
    }

    /// Lays out, sends `events`, then a redraw request, and draws.
    pub fn frame<M>(&mut self, view: Element<'_, M>, events: &[Event]) -> Frame<M> {
        let mut times = Times::default();
        let mut messages = Vec::new();
        let start = Instant::now();
        let mut ui = UserInterface::build(
            view,
            self.size,
            self.cache.take().unwrap_or_default(),
            &mut self.renderer,
        );
        times.layout = start.elapsed();

        let start = Instant::now();
        let mut captured = Vec::new();
        if !events.is_empty() {
            let (_, statuses) = ui.update(
                events,
                self.cursor,
                &mut self.renderer,
                &mut self.clipboard,
                &mut messages,
            );
            captured = statuses
                .into_iter()
                .map(|s| s == iced::event::Status::Captured)
                .collect();
        }
        let redraw = Event::Window(window::Event::RedrawRequested(Instant::now()));
        let (state, _) = ui.update(
            &[redraw],
            self.cursor,
            &mut self.renderer,
            &mut self.clipboard,
            &mut messages,
        );
        let input_method = match state {
            State::Updated { input_method, .. } => input_method,
            State::Outdated => InputMethod::Disabled,
        };
        times.events = start.elapsed();

        let start = Instant::now();
        ui.draw(
            &mut self.renderer,
            &self.theme,
            &Style {
                text_color: Color::BLACK,
            },
            self.cursor,
        );
        times.draw = start.elapsed();
        self.cache = Some(ui.into_cache());
        Frame {
            messages,
            captured,
            input_method,
            times,
        }
    }

    /// Handles input the way a window does: events, `update`, a new view, and
    /// one drawn frame. Tasks run as far as they can without waiting.
    pub fn drive<A: App>(&mut self, app: &mut A, events: &[Event]) -> Driven {
        let start = Instant::now();
        let mut queue = VecDeque::new();
        let mut captured = Vec::new();
        if !events.is_empty() {
            let cache = self.cache.take().unwrap_or_default();
            let mut ui = UserInterface::build(app.view(), self.size, cache, &mut self.renderer);
            let mut messages = Vec::new();
            let (_, statuses) = ui.update(
                events,
                self.cursor,
                &mut self.renderer,
                &mut self.clipboard,
                &mut messages,
            );
            self.cache = Some(ui.into_cache());
            queue.extend(messages);
            captured.extend(statuses.iter().map(|s| *s == iced::event::Status::Captured));
        }
        let events_took = start.elapsed();

        let start = Instant::now();
        self.settle(app, queue);
        let update = start.elapsed();

        let frame = self.frame(app.view(), &[]);
        let start = Instant::now();
        self.settle(app, frame.messages.into());
        Driven {
            captured,
            input_method: frame.input_method,
            events: events_took,
            update: update + start.elapsed(),
            layout: frame.times.layout + frame.times.events,
            draw: frame.times.draw,
        }
    }

    /// Runs a task that did not come from an event.
    pub fn run<A: App>(&mut self, app: &mut A, task: Task<A::Message>) {
        self.settle_task(app, task, VecDeque::new());
    }

    fn settle<A: App>(&mut self, app: &mut A, mut queue: VecDeque<A::Message>) {
        if let Some(message) = queue.pop_front() {
            let task = app.update(message);
            self.settle_task(app, task, queue);
        }
    }

    fn settle_task<A: App>(
        &mut self,
        app: &mut A,
        task: Task<A::Message>,
        mut queue: VecDeque<A::Message>,
    ) {
        let mut next_task = Some(task);
        // Tasks may answer with more messages. The limit stops endless loops.
        for _ in 0..1000 {
            let task = match (next_task.take(), queue.pop_front()) {
                (Some(task), message) => {
                    queue.extend(message);
                    queue.rotate_right(usize::from(!queue.is_empty()));
                    task
                }
                (None, Some(message)) => app.update(message),
                (None, None) => return,
            };
            let Some(mut stream) = iced_runtime::task::into_stream(task) else {
                continue;
            };
            // A stream can be pending once although it has more to give.
            let mut patience = 5;
            loop {
                let action = match stream.next().now_or_never() {
                    Some(Some(action)) => action,
                    Some(None) => break,
                    None if patience == 0 => break,
                    None => {
                        patience -= 1;
                        continue;
                    }
                };
                match action {
                    iced_runtime::Action::Output(message) => queue.push_back(message),
                    iced_runtime::Action::Widget(operation) => {
                        let mut next = Some(operation);
                        while let Some(mut operation) = next.take() {
                            self.operate(app.view(), operation.as_mut());
                            if let Outcome::Chain(chained) = operation.finish() {
                                next = Some(chained);
                            }
                        }
                    }
                    iced_runtime::Action::Clipboard(action) => match action {
                        iced_runtime::clipboard::Action::Read { channel, .. } => {
                            let _ = channel.send(self.clipboard.0.borrow().clone());
                        }
                        iced_runtime::clipboard::Action::Write { contents, .. } => {
                            *self.clipboard.0.borrow_mut() = Some(contents);
                        }
                    },
                    _ => {}
                }
            }
        }
    }

    /// Runs a task to its end and waits for work on other threads. Messages
    /// go to `update`, and the tasks that come back are run the same way.
    pub fn wait<A: App>(&mut self, app: &mut A, task: Task<A::Message>) {
        let mut tasks = vec![task];
        while let Some(task) = tasks.pop() {
            let Some(mut stream) = iced_runtime::task::into_stream(task) else {
                continue;
            };
            while let Some(action) = iced::futures::executor::block_on(stream.next()) {
                match action {
                    iced_runtime::Action::Output(message) => tasks.push(app.update(message)),
                    iced_runtime::Action::Widget(operation) => {
                        let mut next = Some(operation);
                        while let Some(mut operation) = next.take() {
                            self.operate(app.view(), operation.as_mut());
                            if let Outcome::Chain(chained) = operation.finish() {
                                next = Some(chained);
                            }
                        }
                    }
                    iced_runtime::Action::Clipboard(action) => match action {
                        iced_runtime::clipboard::Action::Read { channel, .. } => {
                            let _ = channel.send(self.clipboard.0.borrow().clone());
                        }
                        iced_runtime::clipboard::Action::Write { contents, .. } => {
                            *self.clipboard.0.borrow_mut() = Some(contents);
                        }
                    },
                    _ => {}
                }
            }
        }
    }

    /// Runs a widget operation, such as moving the focus.
    pub fn operate<M>(
        &mut self,
        view: Element<'_, M>,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        let cache = self.cache.take().unwrap_or_default();
        let mut ui = UserInterface::build(view, self.size, cache, &mut self.renderer);
        ui.operate(&self.renderer, operation);
        self.cache = Some(ui.into_cache());
    }

    fn physical(&self) -> Size<u32> {
        Size::new(
            (self.size.width * self.scale) as u32,
            (self.size.height * self.scale) as u32,
        )
    }

    /// Renders the last frame. Includes copying the pixels back.
    pub fn present(&mut self) -> (Vec<u8>, Duration) {
        let start = Instant::now();
        let size = self.physical();
        let pixels =
            renderer::Headless::screenshot(&mut self.renderer, size, self.scale, self.background);
        (pixels, start.elapsed())
    }

    pub fn save(&mut self, path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
        let size = self.physical();
        let (pixels, _) = self.present();
        let file = std::io::BufWriter::new(std::fs::File::create(path)?);
        let mut encoder = png::Encoder::new(file, size.width, size.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
        Ok(())
    }

    /// Colours that appear in a rectangle, most frequent first.
    pub fn colors(&mut self, x: f32, y: f32, w: f32, h: f32) -> Vec<([u8; 3], usize)> {
        let width = self.physical().width as usize;
        let (pixels, _) = self.present();
        let mut counts = std::collections::HashMap::new();
        let to = |v: f32| (v * self.scale) as usize;
        for row in to(y)..to(y + h) {
            for column in to(x)..to(x + w) {
                let at = (row * width + column) * 4;
                if let Some([r, g, b]) = pixels.get(at..at + 3) {
                    *counts.entry([*r, *g, *b]).or_insert(0) += 1;
                }
            }
        }
        let mut counts: Vec<_> = counts.into_iter().collect();
        counts.sort_by_key(|(color, n)| (std::cmp::Reverse(*n), *color));
        counts
    }
}

/// Loads the fonts of the UI kit into iced's font system and returns the
/// code font.
pub fn load_font() -> Font {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| {
        let mut fonts = iced::advanced::graphics::text::font_system()
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for file in api_ui_kit::font::files() {
            fonts.load_font(file);
        }
    });
    api_ui_kit::font::CODE
}
