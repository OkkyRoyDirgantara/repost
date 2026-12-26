//! Drives an application without a window.
//!
//! iced_test's `Simulator` drops what we need to check: the state of the input
//! method, the clipboard, the mouse shape, and state across several messages.
//! This harness follows the same order as iced_winit: events, messages, view,
//! layout, up to three redraw passes, draw.

use std::fmt::Debug;
use std::path::Path;
use std::time::Duration;

use iced::advanced::clipboard::{self, Clipboard};
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::renderer::{self, Headless as _};
use iced::advanced::widget::operation::Outcome;
use iced::advanced::widget::{Id, Operation, operation::Focusable};
use iced::advanced::{mouse, renderer::Style};
use iced::futures::executor::block_on;
use iced::futures::stream::BoxStream;
use iced::futures::{FutureExt as _, StreamExt as _};
use iced::keyboard::{self, Key, Modifiers, key};
use iced::time::Instant;
use iced::{Element, Event, Point, Rectangle, Renderer, Size, Task, Theme, Vector, window};
use iced_runtime::Action;
use iced_runtime::user_interface::{Cache, State, UserInterface};

/// The parts of an iced application that the harness needs.
pub trait App {
    type Message: Clone + Debug + Send + 'static;

    fn view(&self) -> Element<'_, Self::Message>;
    fn update(&mut self, message: Self::Message) -> Task<Self::Message>;

    /// Like `keyboard::listen`: keys that no widget used.
    fn unused_key(&self, _: &keyboard::Event) -> Option<Self::Message> {
        None
    }

    fn theme(&self) -> Theme {
        crate::theme::light()
    }
}

/// What [`Harness::snapshot`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snapshot {
    /// There was no saved picture. The frame was saved.
    Created,
    Same,
    /// More than 0.02 % of the pixels differ.
    Different {
        pixels: usize,
    },
}

/// Clipboard of the tests. The real one is never touched.
#[derive(Debug, Default)]
pub struct Clip(pub Option<String>);

impl Clipboard for Clip {
    fn read(&self, _: clipboard::Kind) -> Option<String> {
        self.0.clone()
    }

    fn write(&mut self, _: clipboard::Kind, contents: String) {
        self.0 = Some(contents);
    }
}

/// Time spent in one step, by phase.
#[derive(Debug, Clone, Copy, Default)]
pub struct Timing {
    /// Events that go through the widgets.
    pub events: Duration,
    /// `update` of the application.
    pub app: Duration,
    /// `view` of the application.
    pub view: Duration,
    /// Comparing the widget tree, and layout.
    pub layout: Duration,
    /// The redraw event, including layout that it causes.
    pub redraw: Duration,
    pub draw: Duration,
}

impl Timing {
    pub fn total(&self) -> Duration {
        self.events + self.app + self.view + self.layout + self.redraw + self.draw
    }
}

pub struct Harness<A: App> {
    pub app: A,
    pub renderer: Renderer,
    pub clipboard: Clip,
    pub cursor: mouse::Cursor,
    pub interaction: mouse::Interaction,
    pub input_method: InputMethod,
    pub timing: Timing,
    /// Redraw passes of the last frame. More than one means work was repeated.
    pub passes: usize,
    pub modifiers: Modifiers,
    /// Areas that [`Self::pixels`] paints over with one colour, for texts that differ in
    /// every run, such as an id or a date.
    pub masks: Vec<Rectangle>,
    /// How long a task may take. `None` waits for its end, however long that takes. With a
    /// limit an unfinished task is put aside, and its answer comes in at a later step, as in
    /// a window. For tests of slow answers.
    pub patience: Option<Duration>,
    unfinished: Vec<BoxStream<'static, Action<A::Message>>>,
    size: Size,
    cache: Option<Cache>,
    /// Added to the clock of every frame, see [`Harness::advance`].
    skew: Duration,
    /// The time of every frame, see [`Harness::freeze`].
    frozen: Option<Instant>,
}

/// Writes RGBA pixels as a PNG file, with its folder.
pub fn write_picture(file: &Path, pixels: &[u8], size: Size<u32>) -> std::io::Result<()> {
    write_png(file, pixels, size, false)
}

/// `small` takes much longer. A test that saves a picture while the clock runs must not wait
/// for that.
fn write_png(file: &Path, pixels: &[u8], size: Size<u32>, small: bool) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut encoder = png::Encoder::new(std::fs::File::create(file)?, size.width, size.height);
    encoder.set_color(png::ColorType::Rgba);
    if small {
        // Flat colours get smaller without a filter.
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(png::Filter::NoFilter);
    }
    encoder
        .write_header()?
        .write_image_data(pixels)
        .map_err(std::io::Error::other)
}

/// Compares RGBA pixels with the saved picture `file`. A picture that is missing is
/// written, and so is every picture while the variable `UPDATE_SNAPSHOTS` is set. Look at
/// new pictures before they are trusted.
pub fn compare_picture(file: &Path, pixels: &[u8], size: Size<u32>) -> std::io::Result<Snapshot> {
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() || !file.exists() {
        // These pictures are kept with the source.
        write_png(file, pixels, size, true)?;
        return Ok(Snapshot::Created);
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(file)?));
    let mut reader = decoder.read_info().map_err(std::io::Error::other)?;
    let length = reader
        .output_buffer_size()
        .ok_or_else(|| std::io::Error::other("the saved picture is too large"))?;
    let mut saved = vec![0; length];
    let info = reader
        .next_frame(&mut saved)
        .map_err(std::io::Error::other)?;
    if (info.width, info.height) != (size.width, size.height) || info.buffer_size() != pixels.len()
    {
        return Ok(Snapshot::Different {
            pixels: pixels.len() / 4,
        });
    }
    // Text edges differ a little between graphics cards, so single channels may be off by
    // a few steps.
    let differing = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(saved.as_chunks::<4>().0)
        .filter(|(new, old)| new.iter().zip(*old).any(|(a, b)| a.abs_diff(*b) > 24))
        .count();
    if differing * 5_000 > pixels.len() / 4 {
        Ok(Snapshot::Different { pixels: differing })
    } else {
        Ok(Snapshot::Same)
    }
}

/// Loads our fonts into iced's global font system.
pub fn load_fonts() {
    if let Ok(mut system) = iced::advanced::graphics::text::font_system().write() {
        for file in crate::font::files() {
            system.load_font(file);
        }
    }
}

/// Renderer without a window. `ICED_TEST_BACKEND` selects `wgpu` or `tiny-skia`.
pub fn headless() -> Option<Renderer> {
    load_fonts();
    let backend = std::env::var("ICED_TEST_BACKEND").ok();
    block_on(Renderer::new(
        crate::font::UI,
        crate::tokens::size::BODY.into(),
        backend.as_deref(),
    ))
}

impl<A: App> Harness<A> {
    pub fn new(app: A, size: impl Into<Size>) -> Self {
        #[allow(clippy::expect_used)] // Test code: nothing can go on without it.
        let renderer = headless().expect("a renderer without a window");
        let mut harness = Self {
            app,
            renderer,
            clipboard: Clip::default(),
            cursor: mouse::Cursor::Unavailable,
            interaction: mouse::Interaction::None,
            input_method: InputMethod::Disabled,
            timing: Timing::default(),
            passes: 0,
            modifiers: Modifiers::empty(),
            masks: Vec::new(),
            patience: None,
            unfinished: Vec::new(),
            size: size.into(),
            cache: Some(Cache::new()),
            skew: Duration::ZERO,
            frozen: None,
        };
        harness.step(&[]);
        harness
    }

    pub fn resize(&mut self, size: impl Into<Size>) {
        self.size = size.into();
        self.step(&[Event::Window(window::Event::Resized(self.size))]);
    }

    /// One turn of the event loop, followed by one frame.
    pub fn step(&mut self, events: &[Event]) {
        let mut timing = Timing::default();
        let mut messages = self.take_answers();
        if !events.is_empty() {
            let mut ui = UserInterface::build(
                self.app.view(),
                self.size,
                self.cache.take().unwrap_or_default(),
                &mut self.renderer,
            );
            let start = Instant::now();
            let (state, statuses) = ui.update(
                events,
                self.cursor,
                &mut self.renderer,
                &mut self.clipboard,
                &mut messages,
            );
            timing.events = start.elapsed();
            if let State::Updated {
                mouse_interaction, ..
            } = state
            {
                self.interaction = mouse_interaction;
            }
            self.cache = Some(ui.into_cache());
            for (event, status) in events.iter().zip(statuses) {
                if let (Event::Keyboard(event), iced::event::Status::Ignored) = (event, status) {
                    messages.extend(self.app.unused_key(event));
                }
            }
        }
        self.process(messages, &mut timing);
        self.frame(&mut timing);
        self.timing = timing;
    }

    /// Lets time pass for widgets that take the time from their frames:
    /// tooltips, toasts and the drag that opens a folder.
    pub fn advance(&mut self, by: Duration) {
        self.skew += by;
        self.step(&[]);
    }

    /// Lets time pass while the window is idle: no event arrives and no frame
    /// is drawn. A real window draws only when something asks for it, so a
    /// widget must not rely on a frame at the end of every wait.
    pub fn sleep(&mut self, by: Duration) {
        self.skew += by;
    }

    /// Stops the clock of the frames, for pictures that must not depend on how fast the
    /// test runs: a cursor stays visible, a toast stays on the screen and no tooltip opens
    /// by itself. [`Self::advance`] still moves the clock.
    pub fn freeze(&mut self) {
        self.frozen = Some(Instant::now());
    }

    /// Sends messages as if a widget had published them.
    pub fn send(&mut self, messages: impl IntoIterator<Item = A::Message>) {
        let mut timing = Timing::default();
        self.process(messages.into_iter().collect(), &mut timing);
        self.frame(&mut timing);
        self.timing = timing;
    }

    /// Runs a focus move or another task of the application.
    pub fn run(&mut self, task: Task<A::Message>) {
        let mut timing = Timing::default();
        let messages = self.perform(task);
        self.process(messages, &mut timing);
        self.frame(&mut timing);
    }

    fn process(&mut self, mut messages: Vec<A::Message>, timing: &mut Timing) {
        while !messages.is_empty() {
            let mut next = Vec::new();
            for message in messages {
                let start = Instant::now();
                let task = self.app.update(message);
                timing.app += start.elapsed();
                next.extend(self.perform(task));
            }
            messages = next;
        }
    }

    /// Runs a task to its end, or for as long as [`Self::patience`] allows. Without a limit
    /// only for tasks that do not wait for anything.
    fn perform(&mut self, task: Task<A::Message>) -> Vec<A::Message> {
        match iced_runtime::task::into_stream(task) {
            Some(stream) => self.follow(stream),
            None => Vec::new(),
        }
    }

    /// Tasks that were put aside and have not ended.
    pub fn waiting(&self) -> usize {
        self.unfinished.len()
    }

    /// What the tasks that were put aside have brought since.
    fn take_answers(&mut self) -> Vec<A::Message> {
        let waiting = std::mem::take(&mut self.unfinished);
        let answers = waiting.into_iter().map(|stream| self.follow(stream));
        answers.collect::<Vec<_>>().concat()
    }

    fn follow(&mut self, mut stream: BoxStream<'static, Action<A::Message>>) -> Vec<A::Message> {
        let mut messages = Vec::new();
        let start = Instant::now();
        loop {
            let next = match self.patience {
                None => block_on(stream.next()),
                Some(limit) => match stream.next().now_or_never() {
                    Some(next) => next,
                    None if start.elapsed() < limit => {
                        std::thread::sleep(Duration::from_micros(200));
                        continue;
                    }
                    None => {
                        self.unfinished.push(stream);
                        break;
                    }
                },
            };
            let Some(action) = next else {
                break;
            };
            match action {
                Action::Output(message) => messages.push(message),
                Action::Widget(operation) => self.operate(operation),
                Action::Clipboard(iced_runtime::clipboard::Action::Write { contents, .. }) => {
                    self.clipboard.0 = Some(contents);
                }
                Action::Clipboard(iced_runtime::clipboard::Action::Read { channel, .. }) => {
                    let _ = channel.send(self.clipboard.0.clone());
                }
                _ => {}
            }
        }
        messages
    }

    pub fn operate(&mut self, operation: Box<dyn Operation>) {
        let mut ui = UserInterface::build(
            self.app.view(),
            self.size,
            self.cache.take().unwrap_or_default(),
            &mut self.renderer,
        );
        // Overlays need a pass before their contents can be found.
        ui.update(
            &[],
            self.cursor,
            &mut self.renderer,
            &mut self.clipboard,
            &mut Vec::new(),
        );
        let mut current = Some(operation);
        while let Some(mut operation) = current.take() {
            ui.operate(&self.renderer, operation.as_mut());
            if let Outcome::Chain(next) = operation.finish() {
                current = Some(next);
            }
        }
        self.cache = Some(ui.into_cache());
    }

    fn frame(&mut self, timing: &mut Timing) {
        let mut messages = Vec::new();
        self.passes = 0;
        loop {
            let start = Instant::now();
            let view = self.app.view();
            timing.view += start.elapsed();
            let start = Instant::now();
            let mut ui = UserInterface::build(
                view,
                self.size,
                self.cache.take().unwrap_or_default(),
                &mut self.renderer,
            );
            timing.layout += start.elapsed();

            // iced repeats the redraw while it causes messages or new layouts.
            let redraw = [Event::Window(window::Event::RedrawRequested(
                self.frozen.unwrap_or_else(Instant::now) + self.skew,
            ))];
            let mut ended = false;
            while !ended {
                self.passes += 1;
                let start = Instant::now();
                let (state, _) = ui.update(
                    &redraw,
                    self.cursor,
                    &mut self.renderer,
                    &mut self.clipboard,
                    &mut messages,
                );
                timing.redraw += start.elapsed();
                ended = !state.has_layout_changed() || self.passes >= 3 || !messages.is_empty();
                if let State::Updated {
                    mouse_interaction,
                    input_method,
                    ..
                } = state
                {
                    self.interaction = mouse_interaction;
                    self.input_method = input_method;
                }
            }
            if messages.is_empty() || self.passes >= 3 {
                let theme = self.app.theme();
                let start = Instant::now();
                ui.draw(
                    &mut self.renderer,
                    &theme,
                    &Style {
                        text_color: crate::theme::tokens(&theme).text,
                    },
                    self.cursor,
                );
                timing.draw += start.elapsed();
                self.cache = Some(ui.into_cache());
                return;
            }
            self.cache = Some(ui.into_cache());
            self.process(std::mem::take(&mut messages), timing);
        }
    }

    /// Pixels of the last frame in RGBA, with the size in pixels.
    pub fn pixels(&mut self, scale: f32) -> (Vec<u8>, Size<u32>) {
        self.step(&[]);
        let size = Size::new(
            (self.size.width * scale).round() as u32,
            (self.size.height * scale).round() as u32,
        );
        let ground = crate::theme::tokens(&self.app.theme()).ground;
        let mut pixels = renderer::Headless::screenshot(&mut self.renderer, size, scale, ground);
        for mask in &self.masks {
            let across = |v: f32| (v * scale).round().clamp(0.0, size.width as f32) as usize;
            let down = |v: f32| (v * scale).round().clamp(0.0, size.height as f32) as usize;
            let (left, right) = (across(mask.x), across(mask.x + mask.width));
            for y in down(mask.y)..down(mask.y + mask.height) {
                let line = y * size.width as usize;
                if let Some(part) = pixels.get_mut((line + left) * 4..(line + right) * 4) {
                    for pixel in part.as_chunks_mut::<4>().0 {
                        *pixel = [128, 128, 128, 255];
                    }
                }
            }
        }
        (pixels, size)
    }

    /// The file that [`Self::save`] and [`Self::snapshot`] use for `path`:
    /// `{path}-{renderer}.png`.
    pub fn picture_path(&self, path: impl AsRef<Path>) -> std::path::PathBuf {
        let path = path.as_ref();
        let stem = path.file_name().unwrap_or_default().to_string_lossy();
        path.with_file_name(format!("{stem}-{}.png", self.renderer.name()))
    }

    /// Saves the last frame. The renderer's name becomes part of the file name.
    pub fn save(&mut self, path: impl AsRef<Path>, scale: f32) -> std::io::Result<()> {
        let (pixels, size) = self.pixels(scale);
        write_picture(&self.picture_path(path), &pixels, size)
    }

    /// Compares the frame with the saved picture `{path}-{renderer}.png`, see
    /// [`compare_picture`].
    pub fn snapshot(&mut self, path: impl AsRef<Path>, scale: f32) -> std::io::Result<Snapshot> {
        let (pixels, size) = self.pixels(scale);
        compare_picture(&self.picture_path(path), &pixels, size)
    }

    // Input

    pub fn move_to(&mut self, position: impl Into<Point>) {
        let position = position.into();
        self.cursor = mouse::Cursor::Available(position);
        self.step(&[Event::Mouse(mouse::Event::CursorMoved { position })]);
    }

    pub fn press(&mut self) {
        self.step(&[Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))]);
    }

    pub fn release(&mut self) {
        self.step(&[Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        ))]);
    }

    pub fn click(&mut self, position: impl Into<Point>) {
        self.move_to(position);
        self.press();
        self.release();
    }

    /// A click with the right mouse button.
    pub fn secondary_click(&mut self, position: impl Into<Point>) {
        self.move_to(position);
        for event in [
            mouse::Event::ButtonPressed(mouse::Button::Right),
            mouse::Event::ButtonReleased(mouse::Button::Right),
        ] {
            self.step(&[Event::Mouse(event)]);
        }
    }

    /// Moves the mouse with the left button held: presses at `from`, goes to
    /// `to` in a few steps and stays there. Call [`Self::release`] to drop.
    pub fn drag(&mut self, from: impl Into<Point>, to: impl Into<Point>) {
        let (from, to) = (from.into(), to.into());
        self.move_to(from);
        self.press();
        for step in 1..=4 {
            let part = step as f32 / 4.0;
            self.move_to(Point::new(
                from.x + (to.x - from.x) * part,
                from.y + (to.y - from.y) * part,
            ));
        }
    }

    pub fn wheel(&mut self, y: f32) {
        self.step(&[Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y },
        })]);
    }

    /// Presses a named key.
    pub fn key(&mut self, named: key::Named, modifiers: Modifiers) {
        let text = match named {
            key::Named::Space => Some(" "),
            key::Named::Enter => Some("\r"),
            key::Named::Tab => Some("\t"),
            key::Named::Backspace => Some("\u{8}"),
            _ => None,
        };
        let physical = key::Physical::Unidentified(key::NativeCode::Unidentified);
        self.press_key(Key::Named(named), physical, text, modifiers);
    }

    /// Presses a letter key together with modifiers, for example `Cmd+Z`.
    pub fn chord(&mut self, letter: char, code: key::Code, modifiers: Modifiers) {
        let text = letter.to_string();
        self.press_key(
            Key::Character(text.as_str().into()),
            key::Physical::Code(code),
            Some(&text),
            modifiers,
        );
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            let physical = key::Physical::Unidentified(key::NativeCode::Unidentified);
            // The space bar is a named key that also types a character.
            let key = if c == " " {
                Key::Named(key::Named::Space)
            } else {
                Key::Character(c.as_str().into())
            };
            self.press_key(key, physical, Some(&c), Modifiers::empty());
        }
    }

    fn press_key(
        &mut self,
        key: Key,
        physical_key: key::Physical,
        text: Option<&str>,
        modifiers: Modifiers,
    ) {
        if modifiers != self.modifiers {
            self.modifiers = modifiers;
            self.step(&[Event::Keyboard(keyboard::Event::ModifiersChanged(
                modifiers,
            ))]);
        }
        self.step(&[Event::Keyboard(keyboard::Event::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key,
            location: keyboard::Location::Standard,
            modifiers,
            text: text.map(Into::into),
            repeat: false,
        })]);
    }

    /// Unfinished text of an input method.
    pub fn preedit(&mut self, text: &str, selection: Option<std::ops::Range<usize>>) {
        self.step(&[Event::InputMethod(input_method::Event::Preedit(
            text.to_owned(),
            selection,
        ))]);
    }

    /// Accepts text. winit clears the unfinished text first.
    pub fn commit(&mut self, text: &str) {
        self.preedit("", None);
        self.step(&[Event::InputMethod(input_method::Event::Commit(
            text.to_owned(),
        ))]);
    }

    // Inspection

    /// Focusable widgets in tree order: ID, bounds and whether focused.
    pub fn focusables(&mut self) -> Vec<(Option<Id>, Rectangle, bool)> {
        struct Collect(std::sync::mpsc::Sender<(Option<Id>, Rectangle, bool)>);
        impl Operation for Collect {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
                let _ = self.0.send((id.cloned(), bounds, state.is_focused()));
            }
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.operate(Box::new(Collect(sender)));
        receiver.try_iter().collect()
    }

    /// The number of dialogs and menus that are open, and what has the focus in the topmost
    /// of them, or in the window if there is none.
    pub fn top_layer(&mut self) -> (usize, Vec<Option<Id>>) {
        struct Share(
            crate::focus::Layers,
            std::sync::mpsc::Sender<(usize, Vec<Option<Id>>)>,
        );
        impl Operation for Share {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
                self.0.focusable(id, bounds, state);
            }
            fn custom(
                &mut self,
                id: Option<&Id>,
                bounds: Rectangle,
                state: &mut dyn std::any::Any,
            ) {
                self.0.custom(id, bounds, state);
            }
            fn finish(&self) -> Outcome<()> {
                let on_top = |(layer, _): &&(usize, Option<Id>)| *layer == self.0.count;
                let focused = self.0.focused.iter().filter(on_top);
                let ids = focused.map(|(_, id)| id.clone()).collect();
                let _ = self.1.send((self.0.count, ids));
                Outcome::None
            }
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.operate(Box::new(Share(crate::focus::Layers::default(), sender)));
        receiver.try_iter().next().unwrap_or_default()
    }

    /// Whether all of the widget with this ID lies inside every scroll area around it.
    /// `None` if there is no such widget. The places that the other helpers tell do not know
    /// how far a scroll area was scrolled.
    pub fn in_sight(&mut self, id: impl Into<Id>) -> Option<bool> {
        struct Look {
            id: Id,
            /// The scroll area whose content comes next.
            next: Option<(Rectangle, Vector)>,
            around: Vec<(Rectangle, Vector)>,
            found: std::sync::mpsc::Sender<bool>,
        }
        impl Look {
            fn at(&self, id: Option<&Id>, mut bounds: Rectangle) {
                if id != Some(&self.id) {
                    return;
                }
                let inside = self.around.iter().rev().all(|(view, scrolled)| {
                    bounds = bounds - *scrolled;
                    bounds.is_within(view)
                });
                let _ = self.found.send(inside);
            }
        }
        impl Operation for Look {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                let area = self.next.take();
                self.around.extend(area);
                operate(self);
                if area.is_some() {
                    self.around.pop();
                }
            }
            fn scrollable(
                &mut self,
                _: Option<&Id>,
                bounds: Rectangle,
                _: Rectangle,
                translation: Vector,
                _: &mut dyn iced::advanced::widget::operation::Scrollable,
            ) {
                self.next = Some((bounds, translation));
            }
            fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
                self.at(id, bounds);
            }
            fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, _: &mut dyn Focusable) {
                self.at(id, bounds);
            }
        }
        let (found, answer) = std::sync::mpsc::channel();
        self.operate(Box::new(Look {
            id: id.into(),
            next: None,
            around: Vec::new(),
            found,
        }));
        answer.try_iter().next()
    }

    /// Where the widget with this ID is, whether it is a `Tab` stop or not.
    /// [`Self::bounds`] sees only one member of a group; this sees them all.
    pub fn place(&mut self, id: impl Into<Id>) -> Option<Rectangle> {
        struct Find(Id, std::sync::mpsc::Sender<Rectangle>);
        impl Operation for Find {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
                if id == Some(&self.0) {
                    let _ = self.1.send(bounds);
                }
            }
            fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, _: &mut dyn Focusable) {
                if id == Some(&self.0) {
                    let _ = self.1.send(bounds);
                }
            }
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.operate(Box::new(Find(id.into(), sender)));
        receiver.try_iter().next()
    }

    /// Every text that the widgets on the screen report, with its place.
    /// Open menus, tooltips and other layers come after the window below.
    pub fn texts(&mut self) -> Vec<(String, Rectangle)> {
        struct Collect(std::sync::mpsc::Sender<(String, Rectangle)>);
        impl Operation for Collect {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
                let _ = self.0.send((text.to_owned(), bounds));
            }
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.operate(Box::new(Collect(sender)));
        receiver.try_iter().collect()
    }

    /// Where `text` is shown. The topmost one, if it is there more than once.
    pub fn text_bounds(&mut self, text: &str) -> Option<Rectangle> {
        self.texts()
            .into_iter()
            .rev()
            .find(|(shown, _)| shown == text)
            .map(|(_, bounds)| bounds)
    }

    pub fn shows(&mut self, text: &str) -> bool {
        self.text_bounds(text).is_some()
    }

    /// The focused widget.
    pub fn focused(&mut self) -> Option<Id> {
        self.focusables()
            .into_iter()
            .find(|(_, _, focused)| *focused)
            .and_then(|(id, _, _)| id)
    }

    pub fn bounds(&mut self, id: impl Into<Id>) -> Option<Rectangle> {
        let id = id.into();
        self.focusables()
            .into_iter()
            .find(|(i, _, _)| i.as_ref() == Some(&id))
            .map(|(_, bounds, _)| bounds)
    }
}
