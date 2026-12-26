//! Root wrapper that sees keys before any text field, and replays edit commands into the
//! focused field.
//!
//! Two problems of iced 0.14 are solved here:
//! 1. `text_input` and `text_editor` type the letter of every key pressed with Cmd held ("k" on
//!    Cmd+K, and as well "j" on Cmd+J, which is no command) and add a line on Cmd+Enter.
//! 2. There is no operation for copy, cut or paste, so an item in a native Edit menu cannot reach
//!    the focused field. The gate replays the matching key press once, without text.

use iced::advanced::widget::{self, Tree, tree};
use iced::advanced::{Clipboard, Layout, Overlay, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::key::{Code, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::{Element, Event, Length, Rectangle, Size, Vector};

use crate::commands::{CommandId, Verdict};

/// An edit command for the focused text widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl Edit {
    /// The edit commands that iced's own text widgets know. Undo and Redo are not among them:
    /// their history lives with the owner of the field.
    pub fn from_command(id: CommandId) -> Option<Self> {
        match id {
            CommandId::Cut => Some(Self::Cut),
            CommandId::Copy => Some(Self::Copy),
            CommandId::Paste => Some(Self::Paste),
            CommandId::SelectAll => Some(Self::SelectAll),
            _ => None,
        }
    }
}

/// `seq` must grow with every request. The gate runs each number once, however often the view
/// is rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditRequest {
    pub seq: u64,
    pub edit: Edit,
}

impl EditRequest {
    /// What the app holds before the first request. Number 0 never runs.
    pub const START: Self = Self {
        seq: 0,
        edit: Edit::Copy,
    };

    /// The request that follows this one.
    #[must_use]
    pub fn next(self, edit: Edit) -> Self {
        Self {
            seq: self.seq.saturating_add(1),
            edit,
        }
    }
}

/// When this process drew its window for the first time. For the tests that measure a start.
#[cfg(feature = "testkit")]
pub static FIRST_DRAW: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// When the page of the tab that came back was built. The next frame shows it, and it can be used.
#[cfg(feature = "testkit")]
pub static PAGE_BUILT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Key without modifiers, physical key, modifiers, and whether the key is being held.
type Resolve<'a, Message> = Box<dyn Fn(&Key, Physical, Modifiers, bool) -> Verdict<Message> + 'a>;

pub struct KeyGate<'a, Message, Theme, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    resolve: Resolve<'a, Message>,
    request: Option<EditRequest>,
}

#[derive(Debug, Default)]
struct State {
    done: u64,
    modifiers: Modifiers,
}

impl<'a, Message, Theme, Renderer> KeyGate<'a, Message, Theme, Renderer> {
    /// `resolve` decides about every key press before the content sees it.
    pub fn new(
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
        resolve: impl Fn(&Key, Physical, Modifiers, bool) -> Verdict<Message> + 'a,
    ) -> Self {
        Self {
            content: content.into(),
            resolve: Box::new(resolve),
            request: None,
        }
    }

    pub fn edit(mut self, request: Option<EditRequest>) -> Self {
        self.request = request;
        self
    }
}

/// The key presses that make an iced text widget run `edit`, with Cmd (or Ctrl) held.
///
/// The release matters: `text_input` keeps the pasted text until V is released and would paste
/// the old text again on the next paste. `text` stays empty, so an unhandled key types nothing.
fn replay(edit: Edit, held: Modifiers) -> [Event; 4] {
    let (letter, code) = match edit {
        Edit::Cut => ("x", Code::KeyX),
        Edit::Copy => ("c", Code::KeyC),
        Edit::Paste => ("v", Code::KeyV),
        Edit::SelectAll => ("a", Code::KeyA),
    };
    let key = Key::Character(letter.into());
    let command = Modifiers::COMMAND;
    [
        Event::Keyboard(keyboard::Event::ModifiersChanged(command)),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key.clone(),
            physical_key: Physical::Code(code),
            location: Location::Standard,
            modifiers: command,
            text: None,
            repeat: false,
        }),
        Event::Keyboard(keyboard::Event::KeyReleased {
            key: key.clone(),
            modified_key: key,
            physical_key: Physical::Code(code),
            location: Location::Standard,
            modifiers: command,
        }),
        Event::Keyboard(keyboard::Event::ModifiersChanged(held)),
    ]
}

/// Common part for the base layer and for overlays.
///
/// Returns `true` when the event is used up.
fn intercept<Message>(
    state: &mut State,
    resolve: &Resolve<'_, Message>,
    request: Option<EditRequest>,
    event: &Event,
    shell: &mut Shell<'_, Message>,
    mut forward: impl FnMut(&Event, &mut Shell<'_, Message>),
) -> bool {
    if let Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) = event {
        state.modifiers = *modifiers;
    }

    if let Some(EditRequest { seq, edit }) = request
        && seq > state.done
    {
        // A separate shell, so that the capture of the replayed key does not leak into `event`.
        let mut messages = Vec::new();
        let mut captured = false;
        for replayed in replay(edit, state.modifiers) {
            let mut inner = Shell::new(&mut messages);
            forward(&replayed, &mut inner);
            captured |= inner.is_event_captured();
            if inner.is_layout_invalid() {
                shell.invalidate_layout();
            }
            if inner.are_widgets_invalid() {
                shell.invalidate_widgets();
            }
            shell.request_redraw_at(inner.redraw_request());
        }
        for message in messages {
            shell.publish(message);
        }
        // An overlay sees the request first. If nothing in it has the focus, the base layer tries.
        if captured {
            state.done = seq;
        }
    }

    if let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        repeat,
        ..
    }) = event
    {
        match resolve(key, *physical_key, *modifiers, *repeat) {
            Verdict::Pass => return false,
            Verdict::Swallow => {}
            Verdict::Run(message) => shell.publish(message),
        }
        shell.capture_event();
        return true;
    }
    false
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for KeyGate<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        // Requests made before this widget existed are old news.
        let done = self.request.map_or(0, |request| request.seq);
        tree::State::new(State {
            done,
            modifiers: Modifiers::default(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let Self {
            content,
            resolve,
            request,
        } = self;
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let child = &mut children[0];
        let mut forward = |event: &Event, shell: &mut Shell<'_, Message>| {
            content.as_widget_mut().update(
                child, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        };

        let used = intercept(state, resolve, *request, event, shell, &mut forward);
        // The base layer is the last one asked. Without a focused field the request is dropped.
        if let Some(request) = request {
            state.done = state.done.max(request.seq);
        }
        if !used {
            forward(event, shell);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        #[cfg(feature = "testkit")]
        let _ = FIRST_DRAW.get_or_init(std::time::Instant::now);
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let Tree {
            state, children, ..
        } = tree;
        let inner = self.content.as_widget_mut().overlay(
            &mut children[0],
            layout,
            renderer,
            viewport,
            translation,
        )?;
        Some(overlay::Element::new(Box::new(GateOverlay {
            inner,
            resolve: &self.resolve,
            request: self.request,
            state: state.downcast_mut::<State>(),
        })))
    }
}

/// Overlays get events before the base layer, so the gate has to stand in front of them too.
struct GateOverlay<'a, 'b, Message, Theme, Renderer> {
    inner: overlay::Element<'b, Message, Theme, Renderer>,
    resolve: &'b Resolve<'a, Message>,
    request: Option<EditRequest>,
    state: &'b mut State,
}

impl<Message, Theme, Renderer> Overlay<Message, Theme, Renderer>
    for GateOverlay<'_, '_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        self.inner.as_overlay_mut().layout(renderer, bounds)
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.inner
            .as_overlay()
            .draw(renderer, theme, style, layout, cursor);
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.inner
            .as_overlay_mut()
            .operate(layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let Self {
            inner,
            resolve,
            request,
            state,
        } = self;
        let mut forward = |event: &Event, shell: &mut Shell<'_, Message>| {
            inner
                .as_overlay_mut()
                .update(event, layout, cursor, renderer, clipboard, shell);
        };
        if !intercept(state, resolve, *request, event, shell, &mut forward) {
            forward(event, shell);
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner
            .as_overlay()
            .mouse_interaction(layout, cursor, renderer)
    }

    fn overlay<'c>(
        &'c mut self,
        layout: Layout<'c>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'c, Message, Theme, Renderer>> {
        // Nested overlays are reached through `Nested`, which asks the innermost one first.
        let inner = self.inner.as_overlay_mut().overlay(layout, renderer)?;
        Some(overlay::Element::new(Box::new(GateOverlay {
            inner,
            resolve: self.resolve,
            request: self.request,
            state: self.state,
        })))
    }

    fn index(&self) -> f32 {
        self.inner.as_overlay().index()
    }
}

impl<'a, Message, Theme, Renderer> From<KeyGate<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    fn from(gate: KeyGate<'a, Message, Theme, Renderer>) -> Self {
        Element::new(gate)
    }
}
