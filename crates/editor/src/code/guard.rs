//! Widget around the editor that decides which keys it may see.

use std::rc::Rc;

use api_ui_kit::model::vars::Token;
use api_ui_kit::widget::text_focus::TextMark;
use iced::advanced::widget::{Id, Operation, Tree, operation};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Element, Event, Length, Point, Rectangle, Size, Theme, Vector};
use iced_code_editor::Message as Inner;

use super::near::What;
use super::{Editor, Message};

/// Whether a message can change the text.
pub fn may_edit(message: &Inner) -> bool {
    matches!(
        message,
        Inner::CharacterInput(_)
            | Inner::Enter
            | Inner::ImeCommit(_)
            | Inner::Backspace
            | Inner::Delete
            | Inner::DeleteSelection
            | Inner::DeleteWordBack
            | Inner::DeleteWordForward
            | Inner::Tab
            | Inner::Backtab
            | Inner::Cut
            | Inner::Paste(_)
            | Inner::Undo
            | Inner::Redo
            | Inner::ReplaceNext
            | Inner::ReplaceAll
            | Inner::MoveLineUp
            | Inner::MoveLineDown
            | Inner::DuplicateLineUp
            | Inner::DuplicateLineDown
            | Inner::ToggleComment
            | Inner::ImeOpened
            | Inner::ImePreedit(..)
    )
}

/// What to do with a key while the editor has the focus.
enum Route {
    Editor,
    /// Handled here. The editor compares letters, so on a Cyrillic keyboard
    /// it would type a letter instead of undoing.
    Send(Inner),
    /// Left for the application.
    Pass,
}

fn route(key: &Key, latin: Option<char>, modifiers: Modifiers, text: Option<&str>) -> Route {
    let command = modifiers.command() || modifiers.control();
    let printable = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
    // On macOS, Option types characters: "{" is Option+8 on a German keyboard.
    // Elsewhere, winit 0.30.13 reports AltGr with neither Control nor Alt (read
    // in its source, not tried).
    if modifiers.alt() && !command {
        if let Key::Named(_) = key {
            return Route::Editor;
        }
        // The editor drops these. A commit inserts text of any length.
        return printable.map_or(Route::Pass, |t| Route::Send(Inner::ImeCommit(t.to_owned())));
    }
    if command {
        if modifiers.alt() {
            return Route::Pass;
        }
        let message = match (key, latin, modifiers.shift()) {
            (
                Key::Named(
                    Named::ArrowUp
                    | Named::ArrowDown
                    | Named::ArrowLeft
                    | Named::ArrowRight
                    | Named::Home
                    | Named::End
                    | Named::Backspace
                    | Named::Delete,
                ),
                _,
                _,
            ) => return Route::Editor,
            // On macOS, Control+letter belongs to the application or system.
            _ if cfg!(target_os = "macos") && !modifiers.logo() => return Route::Pass,
            (_, Some('a'), false) => Inner::SelectAll,
            (_, Some('c'), false) => Inner::Copy,
            (_, Some('x'), false) => Inner::Cut,
            // An empty text means "ask the clipboard".
            (_, Some('v'), _) => Inner::Paste(String::new()),
            (_, Some('z'), false) => Inner::Undo,
            (_, Some('z'), true) => Inner::Redo,
            (_, Some('y'), false) if !cfg!(target_os = "macos") => Inner::Redo,
            (_, Some('/'), _) => Inner::ToggleComment,
            _ => return Route::Pass,
        };
        return Route::Send(message);
    }
    match printable {
        // A dead key followed by another letter sends both at once.
        Some(text) if text.chars().count() > 1 => Route::Send(Inner::ImeCommit(text.to_owned())),
        Some(_) => Route::Editor,
        None => match key {
            Key::Named(
                Named::Enter
                | Named::Tab
                | Named::Backspace
                | Named::Delete
                | Named::ArrowUp
                | Named::ArrowDown
                | Named::ArrowLeft
                | Named::ArrowRight
                | Named::Home
                | Named::End
                | Named::PageUp
                | Named::PageDown
                | Named::Escape
                | Named::Space,
            )
            | Key::Character(_) => Route::Editor,
            // F6, for example, moves between panels.
            _ => Route::Pass,
        },
    }
}

pub struct Guard<'a> {
    editor: &'a Editor,
    /// The editor was on screen with the focus when this view was made.
    had_focus: bool,
    content: Element<'a, Inner>,
}

impl<'a> Guard<'a> {
    pub fn new(editor: &'a Editor) -> Self {
        Self {
            editor,
            had_focus: editor.is_focused(),
            content: editor.inner.view(),
        }
    }
}

/// Connects iced's focus operations to the editor's own idea of focus.
struct State {
    /// Tabs show different editors at the same place in the view, and iced
    /// would carry the state of one over to the next.
    editor: Id,
    /// The scroll areas still have to move to where this editor was.
    restore: bool,
    focus: Option<Focus>,
    /// What to tell the editor at the next event.
    pending: Option<bool>,
    /// The editor was told, but its message is not handled yet.
    told: bool,
    /// The variable under the mouse.
    hovered: Option<(usize, Token)>,
}

/// Exists while the widget has the keyboard focus, and goes with it.
struct Focus {
    /// Tells the [`Editor`].
    alive: Rc<()>,
    /// Lets the application offer Cut, Copy and Paste.
    _mark: TextMark,
}

impl State {
    fn new(guard: &Guard<'_>) -> Self {
        let mut state = Self {
            editor: guard.editor.id.clone(),
            restore: true,
            focus: None,
            pending: None,
            told: false,
            hovered: None,
        };
        // The editor remembers its focus while it is not on screen, and
        // somebody else can have it now. It keeps the focus only when it was
        // on screen all the time and moved to another place of the view.
        if guard.had_focus {
            state.set_focus(true);
        } else if guard.editor.inner.has_keyboard_focus() {
            state.pending = Some(false);
        }
        state.tell(guard.editor);
        state
    }

    fn set_focus(&mut self, focused: bool) {
        if focused != self.focus.is_some() {
            self.focus = focused.then(|| Focus {
                alive: Rc::new(()),
                _mark: TextMark::new(),
            });
        }
    }

    /// Lets the editor know whether its widget has the focus.
    fn tell(&self, editor: &Editor) {
        let alive = self.focus.as_ref().map(|focus| Rc::downgrade(&focus.alive));
        *editor.focus.borrow_mut() = alive.unwrap_or_default();
    }
}

impl operation::Focusable for State {
    fn is_focused(&self) -> bool {
        self.focus.is_some()
    }

    fn focus(&mut self) {
        self.set_focus(true);
        self.pending = Some(true);
    }

    fn unfocus(&mut self) {
        if self.focus.is_some() {
            self.set_focus(false);
            self.pending = Some(false);
        }
    }
}

/// What a key does in an editor that has just got the focus and does not know
/// it yet. Its own handling would drop the key.
fn first_key(key: &Key, text: Option<&str>) -> Option<Inner> {
    let printable = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
    match (printable, key) {
        (Some(text), _) => Some(Inner::ImeCommit(text.to_owned())),
        (_, Key::Named(Named::Enter)) => Some(Inner::Enter),
        (_, Key::Named(Named::Tab)) => Some(Inner::Tab),
        (_, Key::Named(Named::Backspace)) => Some(Inner::Backspace),
        (_, Key::Named(Named::Delete)) => Some(Inner::Delete),
        _ => None,
    }
}

impl Widget<Message, Theme, iced::Renderer> for Guard<'_> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        iced::advanced::widget::tree::Tag::of::<State>()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        iced::advanced::widget::tree::State::new(State::new(self))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        // A new view is made after all messages were handled.
        state.told = false;
        if state.editor != self.editor.id {
            *state = State::new(self);
            tree.children = self.children();
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let content = self.content.as_widget_mut();
        let node = content.layout(&mut tree.children[0], renderer, limits);
        let state = tree.state.downcast_mut::<State>();
        if std::mem::take(&mut state.restore) {
            for (id, offset) in self.editor.inner.scroll_positions() {
                let mut scroll = operation::scrollable::scroll_to(id, offset);
                let layout = Layout::new(&node);
                content.operate(&mut tree.children[0], layout, renderer, &mut scroll);
            }
        }
        node
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        operation.focusable(Some(&self.editor.id), layout.bounds(), state);
        state.tell(self.editor);
        // Scrolling is an operation on the content.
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
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        match state.pending.take() {
            Some(focused) => {
                state.told = true;
                shell.publish(Message::Edit(if focused {
                    Inner::CanvasFocusGained
                } else {
                    Inner::CanvasFocusLost
                }));
            }
            None if state.told => {}
            None => {
                state.set_focus(self.editor.inner.has_keyboard_focus());
                state.tell(self.editor);
            }
        }
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            text,
            ..
        }) = event
        {
            if state.focus.is_none() {
                return;
            }
            if *key == Key::Named(Named::Enter)
                && *modifiers == Modifiers::ALT
                && let Some((line, token)) = self.editor.variable_at_cursor()
            {
                shell.publish(Message::Variable(What::Open(line, token)));
                shell.capture_event();
                return;
            }
            let latin = key.to_latin(*physical_key).map(|c| c.to_ascii_lowercase());
            match route(key, latin, *modifiers, text.as_deref()) {
                Route::Editor if state.told => {
                    if let Some(message) = first_key(key, text.as_deref()) {
                        shell.publish(Message::Edit(message));
                        shell.capture_event();
                    }
                    return;
                }
                Route::Editor => {}
                Route::Pass => return,
                Route::Send(message) => {
                    shell.publish(Message::Edit(message));
                    shell.capture_event();
                    return;
                }
            }
        }
        let mut messages = Vec::new();
        let mut inner = Shell::new(&mut messages);
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            &mut inner,
            viewport,
        );
        shell.merge(inner, Message::Edit);
        let Event::Mouse(event) = event else {
            return;
        };
        let bounds = layout.bounds();
        match event {
            // The editor takes the event, and with it the cursor goes to the mouse.
            mouse::Event::ButtonPressed(mouse::Button::Right) => {
                if let Some(at) = cursor.position_over(bounds) {
                    shell.publish(Message::Menu(at));
                    shell.capture_event();
                }
            }
            // While text is selected with the mouse, the editor takes this one too.
            mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft
                if !shell.is_event_captured() =>
            {
                let found = cursor.position_over(bounds).and_then(|at| {
                    self.editor
                        .variable_under(at - (bounds.position() - Point::ORIGIN))
                });
                if found != state.hovered {
                    state.hovered.clone_from(&found);
                    shell.publish(Message::Variable(What::Hover(found)));
                }
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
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

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(
                &mut tree.children[0],
                layout,
                renderer,
                viewport,
                translation,
            )
            .map(|overlay| overlay.map(&Message::Edit))
    }
}

impl<'a> From<Guard<'a>> for Element<'a, Message> {
    fn from(guard: Guard<'a>) -> Self {
        Element::new(guard)
    }
}
