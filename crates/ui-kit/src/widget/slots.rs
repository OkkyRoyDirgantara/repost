//! Places children at given rectangles, later ones on top.
//!
//! The window frame uses this instead of rows and columns. Every part keeps
//! its place in the widget tree whether it is open, closed, pushing or
//! covering, so scroll positions and focus survive and nothing flickers.

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::{Element, Event, Fill, Length, Rectangle, Renderer, Size, Theme, Vector};

const SHADOW: f32 = 36.0;

/// One part of the window.
pub struct Slot<'a, Message> {
    /// `None` hides the part. Its state is dropped.
    pub at: Option<Rectangle>,
    /// Lies above the earlier parts, so it needs a drawing layer of its own.
    pub floating: bool,
    pub content: Element<'a, Message>,
}

/// Where a part lies for one size of the window.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Place {
    /// `None` hides the part for this size. Its state is kept.
    pub at: Option<Rectangle>,
    pub floating: bool,
}

type Arrange<'a> = Box<dyn Fn(Size) -> Vec<Place> + 'a>;

pub struct Slots<'a, Message> {
    slots: Vec<Slot<'a, Message>>,
    /// The slots that came with a place. The others have no content.
    given: Vec<bool>,
    arrange: Option<Arrange<'a>>,
}

pub fn slots<'a, Message: 'a>(
    slots: impl IntoIterator<Item = Slot<'a, Message>>,
) -> Slots<'a, Message> {
    let hide = |slot: Slot<'a, Message>| match slot.at {
        Some(_) => slot,
        None => Slot {
            content: iced::widget::space().into(),
            ..slot
        },
    };
    let slots: Vec<_> = slots.into_iter().map(hide).collect();
    Slots {
        given: slots.iter().map(|slot| slot.at.is_some()).collect(),
        slots,
        arrange: None,
    }
}

impl<'a, Message> Slots<'a, Message> {
    /// Decides the places inside the layout, from the size the window really
    /// has. `places` answers with one place for every slot, in their order.
    ///
    /// A window that changes its size is laid out again before the
    /// application hears about it. Places that were worked out from the last
    /// known size would be wrong for that one frame: a right panel that should
    /// cover the work area would still push it (ui-spec section 2).
    ///
    /// A slot that was given without a place stays hidden.
    pub fn arrange(mut self, places: impl Fn(Size) -> Vec<Place> + 'a) -> Self {
        self.arrange = Some(Box::new(places));
        self
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Slots<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        self.slots.iter().map(|s| Tree::new(&s.content)).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children_custom(
            &self.slots,
            |tree, slot| tree.diff(slot.content.as_widget()),
            |slot| Tree::new(slot.content.as_widget()),
        );
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        if let Some(arrange) = &self.arrange {
            let places = arrange(limits.max());
            for ((slot, given), place) in self.slots.iter_mut().zip(&self.given).zip(places) {
                // A part that was hidden from the start has no content to show.
                if *given {
                    slot.at = place.at;
                    slot.floating = place.floating;
                }
            }
        }
        let place = |(slot, tree): (&mut Slot<'_, Message>, &mut Tree)| {
            let at = slot.at.unwrap_or_default();
            let limits = layout::Limits::new(Size::ZERO, at.size());
            let node = slot.content.as_widget_mut().layout(tree, renderer, &limits);
            // The slot itself has the given size, whatever the content needs.
            layout::Node::with_children(at.size(), vec![node]).move_to(at.position())
        };
        let nodes = self
            .slots
            .iter_mut()
            .zip(&mut tree.children)
            .map(place)
            .collect();
        layout::Node::with_children(limits.max(), nodes)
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
            for ((slot, tree), layout) in self
                .slots
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                if let (Some(_), Some(content)) = (slot.at, layout.children().next()) {
                    slot.content
                        .as_widget_mut()
                        .operate(tree, content, renderer, operation);
                }
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        mut cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let slots = self
            .slots
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .rev();
        for ((slot, tree), layout) in slots {
            let (Some(_), Some(content)) = (slot.at, layout.children().next()) else {
                continue;
            };
            slot.content.as_widget_mut().update(
                tree, event, content, cursor, renderer, clipboard, shell, viewport,
            );
            // What lies below a floating part must not react to the mouse.
            if slot.floating && cursor.is_over(layout.bounds()) {
                cursor = cursor.levitate();
            }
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
        use mouse::Interaction as Shape;
        let slots = self
            .slots
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .rev();
        let mut result = Shape::None;
        for ((slot, tree), layout) in slots {
            let (Some(_), Some(content)) = (slot.at, layout.children().next()) else {
                continue;
            };
            let over = cursor.is_over(layout.bounds());
            let found = slot
                .content
                .as_widget()
                .mouse_interaction(tree, content, cursor, viewport, renderer);
            // A splitter that is dragged keeps its shape, wherever the mouse is.
            if !over
                && matches!(
                    found,
                    Shape::ResizingHorizontally | Shape::ResizingVertically
                )
            {
                return found;
            }
            if result == Shape::None {
                result = if found == Shape::None && slot.floating && over {
                    Shape::Idle
                } else {
                    found
                };
            }
        }
        result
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
        let covered = |index: usize| {
            self.slots[index + 1..]
                .iter()
                .any(|s| s.floating && s.at.is_some_and(|at| cursor.is_over(at)))
        };
        for (index, ((slot, tree), layout)) in self
            .slots
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .enumerate()
        {
            let (Some(_), Some(content)) = (slot.at, layout.children().next()) else {
                continue;
            };
            let cursor = if covered(index) {
                mouse::Cursor::Unavailable
            } else {
                cursor
            };
            if slot.floating {
                // Larger than the part itself, or its shadow would be cut off.
                let area = layout
                    .bounds()
                    .expand(SHADOW)
                    .intersection(viewport)
                    .unwrap_or_default();
                renderer.with_layer(area, |renderer| {
                    slot.content
                        .as_widget()
                        .draw(tree, renderer, theme, style, content, cursor, viewport);
                });
            } else {
                slot.content
                    .as_widget()
                    .draw(tree, renderer, theme, style, content, cursor, viewport);
            }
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
        let found: Vec<_> = self
            .slots
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .filter(|((slot, _), _)| slot.at.is_some())
            .filter_map(|((slot, tree), layout)| {
                let content = layout.children().next()?;
                slot.content
                    .as_widget_mut()
                    .overlay(tree, content, renderer, viewport, translation)
            })
            .collect();
        (!found.is_empty()).then(|| overlay::Group::with_children(found).overlay())
    }
}

impl<'a, Message: 'a> From<Slots<'a, Message>> for Element<'a, Message> {
    fn from(slots: Slots<'a, Message>) -> Self {
        Element::new(slots)
    }
}
