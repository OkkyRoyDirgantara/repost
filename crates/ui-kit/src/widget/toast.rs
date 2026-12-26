//! Draws the messages of [`Toasts`] and counts their time.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::time::{Duration, Instant};
use iced::widget::{container, row, stack};
use iced::{
    Bottom, Center, Element, Event, Fill, Length, Padding, Point, Rectangle, Renderer, Size, Theme,
    Vector, window,
};

use super::button::{icon_button, link};
use super::label::{icon, label};
use crate::focus::{List, inspect};
use crate::icon as icons;
use crate::model::toast::{Toast, ToastId, ToastKind, Toasts};
use crate::theme::floating;
use crate::tokens::metric;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastEvent {
    /// The button of the message was pressed, for example "Undo".
    Action(ToastId),
    /// The close button was pressed.
    Dismiss(ToastId),
    /// The time of the message is over.
    Expired(ToastId),
}

/// Puts the messages above `below`, at the bottom in the middle. Always call
/// this, also without messages, so `below` keeps its place in the tree.
/// Answer every event with `Toasts::dismiss`.
pub fn toast_layer<'a, Message: Clone + 'a>(
    below: impl Into<Element<'a, Message>>,
    toasts: &'a Toasts,
    on_event: impl Fn(ToastEvent) -> Message + 'a,
) -> Element<'a, Message> {
    let cards = toasts
        .shown()
        .map(|toast| Card {
            id: toast.id,
            life: toast.life,
            content: card(toast, &on_event),
            on_expire: on_event(ToastEvent::Expired(toast.id)),
        })
        .collect();
    let layer = container(Element::new(Cards { cards }))
        .width(Fill)
        .height(Fill)
        .align_x(Center)
        .align_y(Bottom)
        .padding(Padding {
            bottom: metric::FOOTER + 16.0,
            ..Padding::new(16.0)
        });
    stack![below.into(), layer].into()
}

fn card<'a, Message: Clone + 'a>(
    toast: &'a Toast,
    on_event: &impl Fn(ToastEvent) -> Message,
) -> Element<'a, Message> {
    let mark = match toast.kind {
        ToastKind::Info => icon(icons::INFO, 15.0).color(|t| t.link),
        ToastKind::Success => icon(icons::CIRCLE_CHECK, 15.0).color(|t| t.success),
        ToastKind::Warning => icon(icons::TRIANGLE_ALERT, 15.0).color(|t| t.warning),
        ToastKind::Danger => icon(icons::CIRCLE_ALERT, 15.0).color(|t| t.danger),
    };
    let mut content = row![mark, container(label(toast.text.as_str())).max_width(420)]
        .spacing(10)
        .align_y(Center);
    if let Some(action) = &toast.action {
        content =
            content.push(link(action.as_str()).on_press(on_event(ToastEvent::Action(toast.id))));
    }
    content = content
        .push(icon_button(icons::X, 14.0, false).on_press(on_event(ToastEvent::Dismiss(toast.id))));
    container(content)
        .padding(Padding {
            top: 6.0,
            right: 6.0,
            bottom: 6.0,
            left: 12.0,
        })
        .style(floating)
        .into()
}

struct Card<'a, Message> {
    id: ToastId,
    life: Duration,
    content: Element<'a, Message>,
    on_expire: Message,
}

/// The messages below each other. Counts the time of each one while neither
/// the mouse nor the focus is on it.
struct Cards<'a, Message> {
    cards: Vec<Card<'a, Message>>,
}

const SPACING: f32 = 8.0;

struct Clock {
    id: ToastId,
    left: Duration,
    expired: bool,
    /// Whether the time since the last frame counts. A window that is idle
    /// draws nothing, so the frame after a long rest of the mouse on the
    /// message must not take that rest from its time.
    running: bool,
}

#[derive(Default)]
struct State {
    /// The messages that the children of the tree belong to, in order.
    keys: Vec<ToastId>,
    clocks: Vec<Clock>,
    last: Option<Instant>,
    hovered: Option<ToastId>,
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Cards<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            keys: self.cards.iter().map(|card| card.id).collect(),
            ..State::default()
        })
    }

    fn children(&self) -> Vec<Tree> {
        self.cards
            .iter()
            .map(|card| Tree::new(&card.content))
            .collect()
    }

    fn diff(&self, tree: &mut Tree) {
        // Every message keeps its own state, whichever others come or go.
        // iced's keyed column mixes them up when two that are not next to
        // each other leave in the same frame.
        let state = tree.state.downcast_mut::<State>();
        let mut old: Vec<(ToastId, Tree)> =
            state.keys.drain(..).zip(tree.children.drain(..)).collect();
        for card in &self.cards {
            let mut child = match old.iter().position(|(id, _)| *id == card.id) {
                Some(at) => old.swap_remove(at).1,
                None => Tree::new(&card.content),
            };
            child.diff(&card.content);
            tree.children.push(child);
            state.keys.push(card.id);
        }
        state.clocks.retain(|clock| state.keys.contains(&clock.id));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let limits = limits.loose();
        let mut nodes: Vec<layout::Node> = self
            .cards
            .iter_mut()
            .zip(&mut tree.children)
            .map(|(card, tree)| card.content.as_widget_mut().layout(tree, renderer, &limits))
            .collect();
        let width = nodes.iter().map(|n| n.size().width).fold(0.0, f32::max);
        let mut y = 0.0;
        for node in &mut nodes {
            let size = node.size();
            node.move_to_mut(Point::new(((width - size.width) / 2.0).round(), y));
            y += size.height + SPACING;
        }
        layout::Node::with_children(Size::new(width, (y - SPACING).max(0.0)), nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((card, tree), layout) in self
                .cards
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                card.content
                    .as_widget_mut()
                    .operate(tree, layout, renderer, operation);
            }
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
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let mut hovered = None;
        for ((card, tree), layout) in self
            .cards
            .iter_mut()
            .zip(children.iter_mut())
            .zip(layout.children())
        {
            card.content.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
            if cursor.is_over(layout.bounds()) {
                hovered = Some(card.id);
            }
        }
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                let passed = state
                    .last
                    .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
                state.last = Some(*now);
                let mut next: Option<Duration> = None;
                for ((card, tree), layout) in self
                    .cards
                    .iter_mut()
                    .zip(children.iter_mut())
                    .zip(layout.children())
                {
                    let focused = inspect(List::default(), |operation| {
                        card.content
                            .as_widget_mut()
                            .operate(tree, layout, renderer, operation);
                    })
                    .focused
                    .is_some();
                    let paused = focused || hovered == Some(card.id);
                    let at = match state.clocks.iter().position(|clock| clock.id == card.id) {
                        Some(at) => at,
                        None => {
                            // New: its time starts with this frame.
                            state.clocks.push(Clock {
                                id: card.id,
                                left: card.life,
                                expired: false,
                                running: false,
                            });
                            state.clocks.len() - 1
                        }
                    };
                    let clock = &mut state.clocks[at];
                    if clock.running {
                        clock.left = clock.left.saturating_sub(passed);
                    }
                    clock.running = !paused;
                    if clock.left.is_zero() {
                        if !std::mem::replace(&mut clock.expired, true) {
                            shell.publish(card.on_expire.clone());
                        }
                    } else if !paused {
                        next = Some(next.map_or(clock.left, |n| n.min(clock.left)));
                    }
                }
                if let Some(next) = next {
                    shell.request_redraw_at(*now + next);
                }
            }
            // A click on a message must not reach what is below it.
            Event::Mouse(mouse::Event::ButtonPressed(_)) if hovered.is_some() => {
                shell.capture_event()
            }
            _ => {}
        }
        if hovered != state.hovered {
            state.hovered = hovered;
            // The clock starts again when the mouse leaves.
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
        for ((card, tree), layout) in self.cards.iter().zip(&tree.children).zip(layout.children()) {
            if cursor.is_over(layout.bounds()) {
                let inner = card
                    .content
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer);
                return if inner == mouse::Interaction::None {
                    mouse::Interaction::Idle
                } else {
                    inner
                };
            }
        }
        mouse::Interaction::None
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
        for ((card, tree), layout) in self.cards.iter().zip(&tree.children).zip(layout.children()) {
            card.content
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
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
        let children: Vec<_> = self
            .cards
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .filter_map(|((card, tree), layout)| {
                card.content
                    .as_widget_mut()
                    .overlay(tree, layout, renderer, viewport, translation)
            })
            .collect();
        (!children.is_empty()).then(|| overlay::Group::with_children(children).overlay())
    }
}
