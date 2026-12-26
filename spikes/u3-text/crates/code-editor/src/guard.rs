//! Widget around the editor that decides which keys it may see.

use iced::advanced::widget::{Id, Operation, Tree, operation};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Element, Event, Length, Rectangle, Size, Theme, Vector};
use iced_code_editor::Message as Inner;

use crate::{Editor, Message};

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
    content: Element<'a, Inner>,
}

impl<'a> Guard<'a> {
    pub fn new(editor: &'a Editor) -> Self {
        Self {
            editor,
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
    focused: bool,
    /// What to tell the editor at the next event.
    pending: Option<bool>,
}

impl State {
    fn new(editor: &Editor) -> Self {
        let focused = editor.inner.has_keyboard_focus();
        Self {
            editor: editor.id.clone(),
            restore: true,
            focused,
            pending: None,
        }
    }
}

impl operation::Focusable for State {
    fn is_focused(&self) -> bool {
        self.pending.unwrap_or(self.focused)
    }

    fn focus(&mut self) {
        self.pending = Some(true);
    }

    fn unfocus(&mut self) {
        if self.focused || self.pending == Some(true) {
            self.pending = Some(false);
        }
    }
}

impl Widget<Message, Theme, iced::Renderer> for Guard<'_> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        iced::advanced::widget::tree::Tag::of::<State>()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        iced::advanced::widget::tree::State::new(State::new(self.editor))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.editor != self.editor.id {
            *state = State::new(self.editor);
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
            Some(true) => shell.publish(Message(Inner::CanvasFocusGained)),
            Some(false) => shell.publish(Message(Inner::CanvasFocusLost)),
            None => state.focused = self.editor.inner.has_keyboard_focus(),
        }
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            text,
            ..
        }) = event
        {
            if !state.focused {
                return;
            }
            let latin = key.to_latin(*physical_key).map(|c| c.to_ascii_lowercase());
            match route(key, latin, *modifiers, text.as_deref()) {
                Route::Editor => {}
                Route::Pass => return,
                Route::Send(message) => {
                    shell.publish(Message(message));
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
        shell.merge(inner, Message);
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
            .map(|overlay| overlay.map(&Message))
    }
}

impl<'a> From<Guard<'a>> for Element<'a, Message> {
    fn from(guard: Guard<'a>) -> Self {
        Element::new(guard)
    }
}
