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
use iced::futures::StreamExt as _;
use iced::futures::executor::block_on;
use iced::keyboard::{self, Key, Modifiers, key};
use iced::time::Instant;
use iced::{Element, Event, Point, Rectangle, Renderer, Size, Task, Theme, window};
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
    size: Size,
    cache: Option<Cache>,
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
    block_on(Renderer::new(crate::font::UI, crate::tokens::size::BODY.into(), backend.as_deref()))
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
            size: size.into(),
            cache: Some(Cache::new()),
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
        let mut messages = Vec::new();
        if !events.is_empty() {
            let mut ui = UserInterface::build(
                self.app.view(), self.size, self.cache.take().unwrap_or_default(), &mut self.renderer,
            );
            let start = Instant::now();
            let (state, statuses) =
                ui.update(events, self.cursor, &mut self.renderer, &mut self.clipboard, &mut messages);
            timing.events = start.elapsed();
            if let State::Updated { mouse_interaction, .. } = state {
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

    /// Runs a task to its end. Only for tasks that do not wait for anything.
    fn perform(&mut self, task: Task<A::Message>) -> Vec<A::Message> {
        let mut messages = Vec::new();
        let Some(mut stream) = iced_runtime::task::into_stream(task) else { return messages };
        while let Some(action) = block_on(stream.next()) {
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
            self.app.view(), self.size, self.cache.take().unwrap_or_default(), &mut self.renderer,
        );
        // Overlays need a pass before their contents can be found.
        ui.update(&[], self.cursor, &mut self.renderer, &mut self.clipboard, &mut Vec::new());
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
            let mut ui =
                UserInterface::build(view, self.size, self.cache.take().unwrap_or_default(), &mut self.renderer);
            timing.layout += start.elapsed();

            // iced repeats the redraw while it causes messages or new layouts.
            let redraw = [Event::Window(window::Event::RedrawRequested(Instant::now()))];
            let mut ended = false;
            while !ended {
                self.passes += 1;
                let start = Instant::now();
                let (state, _) =
                    ui.update(&redraw, self.cursor, &mut self.renderer, &mut self.clipboard, &mut messages);
                timing.redraw += start.elapsed();
                ended = !state.has_layout_changed() || self.passes >= 3 || !messages.is_empty();
                if let State::Updated { mouse_interaction, input_method, .. } = state {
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
                    &Style { text_color: crate::theme::tokens(&theme).text },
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
        let size = Size::new((self.size.width * scale).round() as u32, (self.size.height * scale).round() as u32);
        let ground = crate::theme::tokens(&self.app.theme()).ground;
        (renderer::Headless::screenshot(&mut self.renderer, size, scale, ground), size)
    }

    /// Saves the last frame. The renderer's name becomes part of the file name.
    pub fn save(&mut self, path: impl AsRef<Path>, scale: f32) -> std::io::Result<()> {
        let (pixels, size) = self.pixels(scale);
        let path = path.as_ref();
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let path = path.with_file_name(format!("{stem}-{}.png", self.renderer.name()));
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut encoder = png::Encoder::new(std::fs::File::create(path)?, size.width, size.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header()?.write_image_data(&pixels).map_err(std::io::Error::other)
    }

    // Input

    pub fn move_to(&mut self, position: impl Into<Point>) {
        let position = position.into();
        self.cursor = mouse::Cursor::Available(position);
        self.step(&[Event::Mouse(mouse::Event::CursorMoved { position })]);
    }

    pub fn press(&mut self) {
        self.step(&[Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))]);
    }

    pub fn release(&mut self) {
        self.step(&[Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))]);
    }

    pub fn click(&mut self, position: impl Into<Point>) {
        self.move_to(position);
        self.press();
        self.release();
    }

    pub fn wheel(&mut self, y: f32) {
        self.step(&[Event::Mouse(mouse::Event::WheelScrolled { delta: mouse::ScrollDelta::Pixels { x: 0.0, y } })]);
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
        self.press_key(Key::Character(text.as_str().into()), key::Physical::Code(code), Some(&text), modifiers);
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            let physical = key::Physical::Unidentified(key::NativeCode::Unidentified);
            self.press_key(Key::Character(c.as_str().into()), physical, Some(&c), Modifiers::empty());
        }
    }

    fn press_key(&mut self, key: Key, physical_key: key::Physical, text: Option<&str>, modifiers: Modifiers) {
        if modifiers != self.modifiers {
            self.modifiers = modifiers;
            self.step(&[Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers))]);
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
        self.step(&[Event::InputMethod(input_method::Event::Preedit(text.to_owned(), selection))]);
    }

    /// Accepts text. winit clears the unfinished text first.
    pub fn commit(&mut self, text: &str) {
        self.preedit("", None);
        self.step(&[Event::InputMethod(input_method::Event::Commit(text.to_owned()))]);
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

    /// The focused widget.
    pub fn focused(&mut self) -> Option<Id> {
        self.focusables().into_iter().find(|(_, _, focused)| *focused).and_then(|(id, _, _)| id)
    }

    pub fn bounds(&mut self, id: impl Into<Id>) -> Option<Rectangle> {
        let id = id.into();
        self.focusables().into_iter().find(|(i, _, _)| i.as_ref() == Some(&id)).map(|(_, bounds, _)| bounds)
    }
}
