//! Anything that can be clicked and focused: buttons, tabs, rail items,
//! checkboxes. This replaces iced's `button`, which has no keyboard focus.

use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{
    Border, Color, Element, Event, Length, Padding, Rectangle, Renderer, Size, Theme, Vector,
    alignment, border, touch, window,
};

use crate::focus::FocusState;
use crate::theme::tokens;
use crate::tokens::{Tokens, metric};

/// Where the focus ring is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ring {
    /// Inside the edge. For rows and buttons that touch each other.
    #[default]
    Inside,
    /// Outside with a gap of 2 px. For the primary button and checkboxes,
    /// where blue on black is hard to see. Needs 4 px of free space.
    Outside,
    None,
}

/// What the look may depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    pub hovered: bool,
    pub pressed: bool,
    /// Focused with a visible ring.
    pub focused: bool,
    pub disabled: bool,
}

/// Colours of the box. Missing parts are not drawn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Look {
    pub background: Option<Color>,
    pub edge: Option<Color>,
    pub text: Option<Color>,
}

type LookFn<'a> = Box<dyn Fn(&Tokens, Status) -> Look + 'a>;
/// Turns a key into a message, or leaves it to others.
pub(super) type KeyFn<'a, Message> = Box<dyn Fn(&Key, Modifiers) -> Option<Message> + 'a>;

pub struct Pressable<'a, Message> {
    id: Option<Id>,
    content: Element<'a, Message>,
    on_press: Option<Message>,
    on_double: Option<Message>,
    on_context: Option<Message>,
    on_middle: Option<Message>,
    on_key: Option<KeyFn<'a, Message>>,
    look: LookFn<'a>,
    radius: border::Radius,
    ring: Ring,
    focusable: bool,
    width: Length,
    height: Length,
    padding: Padding,
    align: alignment::Horizontal,
    preview: Option<Status>,
}

pub fn pressable<'a, Message>(content: impl Into<Element<'a, Message>>) -> Pressable<'a, Message> {
    Pressable {
        id: None,
        content: content.into(),
        on_press: None,
        on_double: None,
        on_context: None,
        on_middle: None,
        on_key: None,
        look: Box::new(|_, _| Look::default()),
        radius: crate::tokens::radius::CONTROL.into(),
        ring: Ring::default(),
        focusable: true,
        width: Length::Shrink,
        height: Length::Shrink,
        padding: Padding::ZERO,
        align: alignment::Horizontal::Center,
        preview: None,
    }
}

impl<'a, Message> Pressable<'a, Message> {
    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Click, `Enter` or `Space`. Without it the widget is disabled.
    pub fn on_press(mut self, message: Message) -> Self {
        self.on_press = Some(message);
        self
    }

    /// Second click. The first click has already sent `on_press`.
    pub fn on_double(mut self, message: Message) -> Self {
        self.on_double = Some(message);
        self
    }

    /// Right click, or `Shift+F10`.
    pub fn on_context(mut self, message: Message) -> Self {
        self.on_context = Some(message);
        self
    }

    pub fn on_middle(mut self, message: Message) -> Self {
        self.on_middle = Some(message);
        self
    }

    /// Other keys while focused, for example the down arrow that opens a menu.
    pub fn on_key(mut self, f: impl Fn(&Key, Modifiers) -> Option<Message> + 'a) -> Self {
        self.on_key = Some(Box::new(f));
        self
    }

    pub fn look(mut self, f: impl Fn(&Tokens, Status) -> Look + 'a) -> Self {
        self.look = Box::new(f);
        self
    }

    pub fn radius(mut self, radius: impl Into<border::Radius>) -> Self {
        self.radius = radius.into();
        self
    }

    pub fn ring(mut self, ring: Ring) -> Self {
        self.ring = ring;
        self
    }

    /// Only for the mouse, when the keyboard has another way to do it.
    pub fn mouse_only(mut self) -> Self {
        self.focusable = false;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }

    pub fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.padding = padding.into();
        self
    }

    pub fn align_left(mut self) -> Self {
        self.align = alignment::Horizontal::Left;
        self
    }

    /// Draws this state whatever the mouse and the focus do. Only for the
    /// gallery, which shows all states next to each other.
    pub fn preview(mut self, status: Status) -> Self {
        self.preview = Some(status);
        self
    }

    pub fn align_right(mut self) -> Self {
        self.align = alignment::Horizontal::Right;
        self
    }

    /// Like `on_press`, but `None` leaves the widget disabled.
    pub fn on_press_maybe(mut self, message: Option<Message>) -> Self {
        self.on_press = message;
        self
    }
}

#[derive(Default)]
struct State {
    focus: FocusState,
    pressed: bool,
    hovered: bool,
    last_click: Option<mouse::Click>,
}

impl<Message: Clone> Pressable<'_, Message> {
    fn publish(message: &Option<Message>, shell: &mut Shell<'_, Message>) -> bool {
        if let Some(message) = message {
            shell.publish(message.clone());
            shell.capture_event();
        }
        message.is_some()
    }
}

/// Draws a focus ring around or inside `bounds`.
pub fn draw_ring(
    renderer: &mut Renderer,
    bounds: Rectangle,
    radius: border::Radius,
    ring: Ring,
    color: Color,
) {
    let grow = match ring {
        Ring::Inside => 0.0,
        Ring::Outside => metric::RING_GAP + metric::RING,
        Ring::None => return,
    };
    let corner = |r: f32| if r > 0.0 { r + grow } else { grow };
    let radius = border::Radius {
        top_left: corner(radius.top_left),
        top_right: corner(radius.top_right),
        bottom_right: corner(radius.bottom_right),
        bottom_left: corner(radius.bottom_left),
    };
    renderer.fill_quad(
        renderer::Quad {
            bounds: bounds.expand(grow),
            border: Border {
                color,
                width: metric::RING,
                radius,
            },
            ..renderer::Quad::default()
        },
        Color::TRANSPARENT,
    );
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Pressable<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
        if self.on_press.is_none() {
            // A disabled button cannot keep the focus or a half finished click.
            let state = tree.state.downcast_mut::<State>();
            state.pressed = false;
            state.focus.clear();
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let content = &mut self.content;
        layout::positioned(
            limits,
            self.width,
            self.height,
            self.padding,
            |limits| {
                content
                    .as_widget_mut()
                    .layout(&mut tree.children[0], renderer, &limits.loose())
            },
            |node, size| node.align(self.align.into(), alignment::Vertical::Center.into(), size),
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let bounds = layout.bounds();
        if self.focusable && self.on_press.is_some() {
            let state = tree.state.downcast_mut::<State>();
            operation.focusable(self.id.as_ref(), bounds, &mut state.focus);
        }
        operation.container(self.id.as_ref(), bounds);
        operation.traverse(&mut |operation| {
            let Some(content) = layout.children().next() else {
                return;
            };
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                content,
                renderer,
                operation,
            );
        });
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
        if let Some(content) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                content,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        let state = tree.state.downcast_mut::<State>();
        let captured = shell.is_event_captured();
        let over = cursor.is_over(layout.bounds());

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                if !over {
                    state.focus.clear();
                    return;
                }
                if captured {
                    // Half of a split button: the whole button has the focus.
                    if self.focusable && self.on_press.is_some() && *button == mouse::Button::Left {
                        state.focus.click();
                    }
                    return;
                }
                match button {
                    mouse::Button::Left if self.on_press.is_some() => {
                        state.pressed = true;
                        if self.focusable {
                            state.focus.click();
                        }
                        shell.capture_event();
                        shell.request_redraw();
                    }
                    mouse::Button::Right => {
                        Self::publish(&self.on_context, shell);
                    }
                    mouse::Button::Middle => {
                        Self::publish(&self.on_middle, shell);
                    }
                    _ => {}
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. }) => {
                if std::mem::take(&mut state.pressed) {
                    shell.request_redraw();
                    if let Some(position) = cursor.position().filter(|_| over) {
                        let click =
                            mouse::Click::new(position, mouse::Button::Left, state.last_click);
                        state.last_click = Some(click);
                        if click.kind() != mouse::click::Kind::Double
                            || !Self::publish(&self.on_double, shell)
                        {
                            Self::publish(&self.on_press, shell);
                        }
                    }
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat,
                ..
            }) if state.focus.is_focused() && !captured => {
                state.focus.show_ring();
                match key {
                    Key::Named(Named::Enter | Named::Space) if modifiers.is_empty() => {
                        if *repeat {
                            shell.capture_event();
                        } else {
                            Self::publish(&self.on_press, shell);
                        }
                    }
                    Key::Named(Named::F10) if modifiers.shift() => {
                        Self::publish(&self.on_context, shell);
                    }
                    _ => {
                        if let Some(message) = self.on_key.as_ref().and_then(|f| f(key, *modifiers))
                        {
                            shell.publish(message);
                            shell.capture_event();
                        }
                    }
                }
                shell.request_redraw();
            }
            Event::Window(window::Event::Unfocused) => state.pressed = false,
            _ => {}
        }

        if state.hovered != over {
            state.hovered = over;
            shell.request_redraw();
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
        let own = if cursor.is_over(layout.bounds()) && self.on_press.is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        };
        layout.children().next().map_or(own, |content| {
            self.content
                .as_widget()
                .mouse_interaction(&tree.children[0], content, cursor, viewport, renderer)
                .max(own)
        })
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
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let t = tokens(theme);
        let state = tree.state.downcast_ref::<State>();
        let disabled = self.on_press.is_none();
        let hovered = !disabled && cursor.is_over(bounds);
        let status = self.preview.unwrap_or(Status {
            hovered,
            pressed: state.pressed && hovered,
            focused: state.focus.shows_ring(),
            disabled,
        });
        let look = (self.look)(t, status);
        if look.background.is_some() || look.edge.is_some() {
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    border: Border {
                        color: look.edge.unwrap_or(Color::TRANSPARENT),
                        width: if look.edge.is_some() { 1.0 } else { 0.0 },
                        radius: self.radius,
                    },
                    ..renderer::Quad::default()
                },
                look.background.unwrap_or(Color::TRANSPARENT),
            );
        }
        let style = renderer::Style {
            text_color: look.text.unwrap_or(style.text_color),
        };
        if let Some(content) = layout.children().next() {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                &style,
                content,
                cursor,
                viewport,
            );
        }
        if status.focused {
            draw_ring(renderer, bounds, self.radius, self.ring, t.link);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let content = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            content,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: Clone + 'a> From<Pressable<'a, Message>> for Element<'a, Message> {
    fn from(pressable: Pressable<'a, Message>) -> Self {
        Element::new(pressable)
    }
}
