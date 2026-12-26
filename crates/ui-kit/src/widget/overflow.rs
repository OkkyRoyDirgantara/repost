//! A row that hides what does not fit behind a `…` menu: the pills of the
//! request and response panels, and the breadcrumb (ui-spec sections 2, 6).

use iced::advanced::text::{self, Renderer as _};
use iced::advanced::widget::{Id, Operation, Tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::{
    Element, Event, Fill, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector,
    alignment, border,
};

use super::button::{Badge, pill};
use super::dropdown::{Dropdown, dropdown};
use super::label::{icon, label};
use super::menu::{MenuItem, action};
use super::pressable::{Look, pressable};
use crate::focus::group;
use crate::theme::tokens;
use crate::tokens::{metric, radius, size};
use crate::{font, icon as icons};

/// Which parts of a row are shown. Pure, so it can be tested without a
/// renderer.
///
/// `widths` are the natural widths, `hide_order` lists the parts that may be
/// hidden, first to go first. `more` is the width of the `…` button, which
/// is needed as soon as one part is hidden.
pub fn fit(
    widths: &[f32],
    spacing: f32,
    more: f32,
    available: f32,
    hide_order: &[usize],
) -> Vec<bool> {
    let mut shown = vec![true; widths.len()];
    let total = |shown: &[bool]| {
        let parts: Vec<f32> = widths
            .iter()
            .zip(shown)
            .filter(|(_, s)| **s)
            .map(|(w, _)| *w)
            .collect();
        let hidden = shown.iter().any(|s| !*s);
        let count = parts.len() + usize::from(hidden);
        parts.iter().sum::<f32>()
            + if hidden { more } else { 0.0 }
            + spacing * count.saturating_sub(1) as f32
    };
    for index in hide_order {
        if total(&shown) <= available + 0.01 {
            break;
        }
        if let Some(part) = shown.get_mut(*index) {
            *part = false;
        }
    }
    shown
}

/// One pill of [`pill_tabs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PillTab<'a> {
    pub label: &'a str,
    pub badge: Badge,
    /// Goes into the `…` menu before all others (Cookies).
    pub hide_first: bool,
}

impl<'a> PillTab<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            badge: Badge::None,
            hide_first: false,
        }
    }

    pub fn badge(mut self, badge: Badge) -> Self {
        self.badge = badge;
        self
    }

    pub fn hide_first(mut self) -> Self {
        self.hide_first = true;
        self
    }
}

/// The pills of a panel as one `Tab` stop. When the panel is too narrow, the
/// pills move into a `…` menu: first those marked `hide_first`, then from the
/// right. The active pill always stays. `…` gets a dot when a hidden pill has
/// content. Pills get the IDs `{id}-0`, `{id}-1`, …; the menu button `{id}-overflow`.
pub fn pill_tabs<'a, Message: Clone + 'a>(
    id: &str,
    tabs: Vec<PillTab<'a>>,
    active: usize,
    on_select: impl Fn(usize) -> Message,
) -> Element<'a, Message> {
    let mut hide_order: Vec<usize> = (0..tabs.len()).filter(|i| tabs[*i].hide_first).collect();
    hide_order.extend((0..tabs.len()).rev().filter(|i| !tabs[*i].hide_first));
    hide_order.retain(|i| *i != active);
    let marks = tabs.iter().map(|tab| tab.badge != Badge::None).collect();
    let entries = tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let hint = match &tab.badge {
                Badge::Count(count) => count.clone(),
                Badge::Dot => "•".to_owned(),
                Badge::None => String::new(),
            };
            action(tab.label, hint, on_select(index))
        })
        .collect();
    let items = tabs
        .into_iter()
        .enumerate()
        .map(|(index, tab)| {
            pill(tab.label, index == active, tab.badge)
                .id(Id::from(format!("{id}-{index}")))
                .on_press(on_select(index))
                .into()
        })
        .collect();
    let more = pressable(icon(icons::ELLIPSIS, 14.0))
        .id(Id::from(format!("{id}-overflow")))
        .height(metric::PILL)
        .padding([0, 9])
        .radius(radius::PILL)
        .look(|t, s| Look {
            background: s.hovered.then_some(t.surface),
            edge: None,
            text: Some(t.text_muted),
        });
    let row = Overflow {
        items,
        entries,
        more: dropdown(more, Vec::new()).menu_width(200.0),
        more_at: usize::MAX,
        hide_order,
        marks,
        flexible: None,
        separated: false,
        spacing: 2.0,
        shown: Vec::new(),
    };
    // Hidden pills are no members, so the index of the active one changes.
    group(Element::new(row))
        .horizontal()
        .selected_id(Id::from(format!("{id}-{active}")))
        .into()
}

/// Where an item lives: "Toko API / Products / Get product". When the row
/// is too narrow, the middle parts move into a `…` menu, starting next to the
/// first. The last part keeps at least 120 px and is then cut with `…`.
/// The parts get the IDs `{id}-0`, `{id}-1`, …; the menu button
/// `{id}-overflow`.
pub fn breadcrumb<'a, Message: Clone + 'a>(
    id: &str,
    parts: &[&'a str],
    on_select: impl Fn(usize) -> Message,
) -> Element<'a, Message> {
    let last = parts.len().saturating_sub(1);
    let items = parts
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let is_last = index == last;
            pressable(label(*name).font(if is_last { font::UI_SEMIBOLD } else { font::UI }))
                .id(Id::from(format!("{id}-{index}")))
                .height(24)
                .padding([0, 4])
                .radius(radius::CHIP)
                .on_press(on_select(index))
                .look(move |t, s| Look {
                    background: s.hovered.then_some(t.hover_ground),
                    edge: None,
                    text: Some(if is_last || s.hovered {
                        t.text
                    } else {
                        t.text_muted
                    }),
                })
                .into()
        })
        .collect();
    let entries = parts
        .iter()
        .enumerate()
        .map(|(index, name)| action(*name, "", on_select(index)))
        .collect();
    let more = pressable(icon(icons::ELLIPSIS, 14.0))
        .id(Id::from(format!("{id}-overflow")))
        .height(24)
        .padding([0, 4])
        .radius(radius::CHIP)
        .look(|t, s| Look {
            background: s.hovered.then_some(t.hover_ground),
            edge: None,
            text: Some(t.text_muted),
        });
    let row = Overflow {
        items,
        entries,
        more: dropdown(more, Vec::new()).menu_width(220.0),
        more_at: 1,
        hide_order: (1..last).collect(),
        marks: vec![false; parts.len()],
        flexible: Some((last, 120.0)),
        separated: true,
        spacing: PART_GAP,
        shown: Vec::new(),
    };
    group(Element::new(row))
        .horizontal()
        .selected_id(Id::from(format!("{id}-{last}")))
        .into()
}

/// The parts of a [`breadcrumb`] before the last one, as plain words at the same places: for
/// a page whose name is open for typing. Put the field right behind it; it starts where the
/// last part has its left edge.
pub fn breadcrumb_before<'a, Message: 'a>(parts: &[&'a str]) -> Element<'a, Message> {
    let parts = parts.iter().map(|name| {
        let slash = iced::widget::container(label("/").muted()).center_x(PART_GAP);
        let name = iced::widget::container(label(*name).muted()).padding([0, 4]);
        iced::widget::row![name, slash].into()
    });
    iced::widget::row(parts).align_y(iced::Center).into()
}

/// The room for the `/` between two parts. Each part has 4 px of its own at both sides.
const PART_GAP: f32 = 12.0;

struct Overflow<'a, Message> {
    items: Vec<Element<'a, Message>>,
    /// The menu entry of each item, used while it is hidden.
    entries: Vec<MenuItem<Message>>,
    more: Dropdown<'a, Message>,
    /// `…` stands before the item with this index, or at the end.
    more_at: usize,
    hide_order: Vec<usize>,
    /// Items that put a dot on `…` while they are hidden.
    marks: Vec<bool>,
    /// An item that is cut when the row is still too wide, and its least width.
    flexible: Option<(usize, f32)>,
    /// Draws a `/` between the parts.
    separated: bool,
    spacing: f32,
    /// Result of the last layout.
    shown: Vec<bool>,
}

impl<'a, Message: Clone + 'a> Overflow<'a, Message> {
    fn more_widget(&self) -> &(dyn Widget<Message, Theme, Renderer> + 'a) {
        &self.more
    }

    fn has_hidden(&self) -> bool {
        self.shown.iter().any(|s| !*s)
    }

    /// Indices of the children that take part, in the order of the tree:
    /// items first, `…` last.
    fn live(&self) -> impl Iterator<Item = usize> + '_ {
        let more = self.has_hidden().then_some(self.items.len());
        (0..self.items.len())
            .filter(|i| self.shown.get(*i).copied().unwrap_or(true))
            .chain(more)
    }
}

impl<'a, Message: Clone + 'a> Widget<Message, Theme, Renderer> for Overflow<'a, Message> {
    fn children(&self) -> Vec<Tree> {
        let mut children: Vec<Tree> = self.items.iter().map(Tree::new).collect();
        children.push(Tree::new(self.more_widget()));
        children
    }

    fn diff(&self, tree: &mut Tree) {
        let count = self.items.len();
        if tree.children.len() != count + 1 {
            tree.children = self.children();
            return;
        }
        for (child, item) in tree.children.iter_mut().zip(&self.items) {
            child.diff(item);
        }
        tree.children[count].diff(self.more_widget());
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let count = self.items.len();
        let max = limits.max().width;
        let free = layout::Limits::new(Size::ZERO, Size::new(f32::INFINITY, limits.max().height));
        let mut nodes: Vec<layout::Node> = self
            .items
            .iter_mut()
            .zip(&mut tree.children)
            .map(|(item, tree)| item.as_widget_mut().layout(tree, renderer, &free))
            .collect();
        let more = self.more.layout(&mut tree.children[count], renderer, &free);
        let widths: Vec<f32> = nodes.iter().map(|n| n.size().width).collect();
        self.shown = fit(
            &widths,
            self.spacing,
            more.size().width,
            max,
            &self.hide_order,
        );
        let hidden = self.has_hidden();
        self.more.set_items(
            (0..count)
                .filter(|i| !self.shown[*i])
                .map(|i| self.entries[i].clone())
                .collect(),
        );

        // What is still too wide is cut, the flexible item first.
        let visible = self.shown.iter().filter(|s| **s).count() + usize::from(hidden);
        let gaps = self.spacing * visible.saturating_sub(1) as f32;
        let fixed = if hidden { more.size().width } else { 0.0 } + gaps;
        let natural: f32 = (0..count)
            .filter(|i| self.shown[*i])
            .map(|i| widths[i])
            .sum();
        let mut over = (natural + fixed - max).max(0.0);
        let mut cut = |index: usize, least: f32, over: &mut f32, nodes: &mut Vec<layout::Node>| {
            let width = (widths[index] - *over).max(least.min(widths[index]));
            if width < widths[index] {
                *over -= widths[index] - width;
                let limits = layout::Limits::new(Size::ZERO, Size::new(width, limits.max().height));
                nodes[index] = self.items[index].as_widget_mut().layout(
                    &mut tree.children[index],
                    renderer,
                    &limits,
                );
            }
        };
        if let Some((index, least)) = self
            .flexible
            .filter(|(i, _)| self.shown.get(*i) == Some(&true))
        {
            cut(index, least, &mut over, &mut nodes);
        }
        // Then the others, from the right. The flexible item keeps its least
        // width: in a row that is narrower than that, it sticks out.
        let flexible = self.flexible.map(|(index, _)| index);
        for index in (0..count).rev() {
            if over > 0.01 && self.shown[index] && Some(index) != flexible {
                cut(index, 24.0, &mut over, &mut nodes);
            }
        }

        let height = nodes
            .iter()
            .map(|n| n.size().height)
            .fold(more.size().height, f32::max);
        let mut x = 0.0;
        let mut more = Some(more);
        let place = |node: layout::Node, x: &mut f32| {
            let y = ((height - node.size().height) / 2.0).round();
            let at = *x;
            *x += node.size().width + self.spacing;
            node.move_to(Point::new(at, y))
        };
        let mut placed = Vec::with_capacity(count + 1);
        let mut more_node = None;
        for (index, node) in nodes.into_iter().enumerate() {
            if hidden && index == self.more_at.min(count) {
                more_node = more.take().map(|m| place(m, &mut x));
            }
            if self.shown[index] {
                placed.push(place(node, &mut x));
            } else {
                placed.push(layout::Node::new(Size::ZERO));
            }
        }
        let more_node = more_node
            .or_else(|| more.take().filter(|_| hidden).map(|m| place(m, &mut x)))
            .unwrap_or_else(|| layout::Node::new(Size::ZERO));
        placed.push(more_node);
        layout::Node::with_children(
            limits.resolve(Fill, Length::Shrink, Size::new(0.0, height)),
            placed,
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let live: Vec<usize> = self.live().collect();
        let count = self.items.len();
        // `…` is reached by the arrow keys where it stands.
        let mut order: Vec<usize> = live.iter().copied().filter(|i| *i < count).collect();
        if live.contains(&count) {
            let at = order
                .iter()
                .position(|i| *i >= self.more_at)
                .unwrap_or(order.len());
            order.insert(at, count);
        }
        operation.traverse(&mut |operation| {
            for index in &order {
                let (tree, layout) = (&mut tree.children[*index], layout.child(*index));
                if *index == count {
                    self.more.operate(tree, layout, renderer, operation);
                } else {
                    self.items[*index]
                        .as_widget_mut()
                        .operate(tree, layout, renderer, operation);
                }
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
        let count = self.items.len();
        for index in self.live().collect::<Vec<_>>() {
            let (tree, layout) = (&mut tree.children[index], layout.child(index));
            if index == count {
                self.more.update(
                    tree, event, layout, cursor, renderer, clipboard, shell, viewport,
                );
            } else {
                self.items[index].as_widget_mut().update(
                    tree, event, layout, cursor, renderer, clipboard, shell, viewport,
                );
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
        let count = self.items.len();
        self.live()
            .map(|index| {
                let (tree, layout) = (&tree.children[index], layout.child(index));
                if index == count {
                    self.more
                        .mouse_interaction(tree, layout, cursor, viewport, renderer)
                } else {
                    self.items[index]
                        .as_widget()
                        .mouse_interaction(tree, layout, cursor, viewport, renderer)
                }
            })
            .max()
            .unwrap_or_default()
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
        let t = tokens(theme);
        let count = self.items.len();
        let mut lefts = Vec::new();
        for index in self.live() {
            let (tree, child) = (&tree.children[index], layout.child(index));
            lefts.push(child.bounds().x);
            if index == count {
                self.more
                    .draw(tree, renderer, theme, style, child, cursor, viewport);
                if self
                    .shown
                    .iter()
                    .zip(&self.marks)
                    .any(|(shown, mark)| !*shown && *mark)
                {
                    let bounds = child.bounds();
                    let dot = Rectangle::new(
                        Point::new(bounds.x + bounds.width - 9.0, bounds.y + 5.0),
                        Size::new(6.0, 6.0),
                    );
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: dot,
                            border: border::rounded(3.0),
                            ..renderer::Quad::default()
                        },
                        t.text,
                    );
                }
            } else {
                self.items[index]
                    .as_widget()
                    .draw(tree, renderer, theme, style, child, cursor, viewport);
            }
        }
        if self.separated {
            let bounds = layout.bounds();
            let first = lefts.iter().copied().fold(f32::INFINITY, f32::min);
            for left in lefts.into_iter().filter(|x| *x > first) {
                let mark = text::Text {
                    content: "/".to_owned(),
                    bounds: Size::new(self.spacing, bounds.height),
                    size: Pixels(size::BODY),
                    line_height: text::LineHeight::default(),
                    font: font::UI,
                    align_x: text::Alignment::Center,
                    align_y: alignment::Vertical::Center,
                    shaping: text::Shaping::Basic,
                    wrapping: text::Wrapping::None,
                };
                let at = Point::new(left - self.spacing / 2.0, bounds.center_y());
                renderer.fill_text(mark, at, t.text_muted, bounds);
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
        let count = self.items.len();
        let live: Vec<usize> = self.live().collect();
        let Self { items, more, .. } = self;
        let mut found = Vec::new();
        let (trees, more_tree) = tree.children.split_at_mut(count);
        for ((index, item), tree) in items.iter_mut().enumerate().zip(trees.iter_mut()) {
            if live.contains(&index) {
                found.extend(item.as_widget_mut().overlay(
                    tree,
                    layout.child(index),
                    renderer,
                    viewport,
                    translation,
                ));
            }
        }
        if live.contains(&count)
            && let Some(tree) = more_tree.first_mut()
        {
            found.extend(more.overlay(tree, layout.child(count), renderer, viewport, translation));
        }
        (!found.is_empty()).then(|| overlay::Group::with_children(found).overlay())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn cookies_go_first_then_the_right_end_and_the_active_pill_stays() {
        // Params, Authorization, Headers, Body, Scripts, Settings, Cookies.
        let widths = [60.0, 100.0, 70.0, 50.0, 60.0, 70.0, 70.0];
        let order = |active: usize| {
            let mut order = vec![6];
            order.extend((0..6).rev());
            order.retain(|i| *i != active);
            order
        };
        let fit =
            |available: f32, active: usize| fit(&widths, 2.0, 30.0, available, &order(active));
        assert_eq!(fit(600.0, 0), vec![true; 7]);
        // 492 px are needed for all seven.
        assert_eq!(fit(480.0, 0), [true, true, true, true, true, true, false]);
        assert_eq!(
            fit(300.0, 0),
            [true, true, true, false, false, false, false]
        );
        // The active pill is never hidden, even when it is the widest.
        assert_eq!(
            fit(300.0, 5),
            [true, true, false, false, false, true, false]
        );
        assert_eq!(
            fit(10.0, 6),
            [false, false, false, false, false, false, true]
        );
    }

    #[test]
    fn a_breadcrumb_hides_the_folders_next_to_the_collection_first() {
        let widths = [80.0, 90.0, 60.0, 70.0, 120.0];
        let fit = |available: f32| fit(&widths, 14.0, 22.0, available, &[1, 2, 3]);
        assert_eq!(fit(500.0), vec![true; 5]);
        assert_eq!(fit(430.0), [true, false, true, true, true]);
        assert_eq!(fit(300.0), [true, false, false, false, true]);
        // First and last are never hidden; they are cut by the layout.
        assert_eq!(fit(100.0), [true, false, false, false, true]);
    }
}
