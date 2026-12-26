//! View of a key-value table (ui-spec 6.3).
//!
//! One widget places all cells and draws all lines. With rows, columns and
//! containers from iced there would be five times as many widgets.

use std::ops::Range;
use std::rc::Rc;

use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::space;
use iced::{Border, Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme, Vector, border};

use super::button::{checkbox, icon_button};
use super::field::{Frame, TextField, VarEvent, VarStatus, text_field, var_input};
use super::label::label;
use super::popover::Popup;
use crate::model::kv::{Cell, Column, KvAction, KvTable, Row};
use crate::theme::tokens;
use crate::tokens::{metric, radius, size};
use crate::{font, icon};

const CHECK: f32 = 40.0;
/// Space for the delete button at the end of a row.
const DELETE: f32 = 30.0;
/// Below this width the description is hidden.
const NARROW: f32 = 420.0;

type OnAction<'a, Message> = Rc<dyn Fn(KvAction) -> Message + 'a>;
type OnVar<'a, Message> = Rc<dyn Fn(Cell, VarEvent) -> Message + 'a>;

pub struct KvView<'a, Message> {
    owner: u64,
    table: &'a KvTable,
    resolve: Rc<dyn Fn(&str) -> VarStatus + 'a>,
    on_action: OnAction<'a, Message>,
    on_var: Option<OnVar<'a, Message>>,
    popup: Option<(Cell, Range<usize>, Popup<'a, Message>)>,
}

/// `owner` is the tab and part this table belongs to.
pub fn kv_table<'a, Message>(
    owner: u64,
    table: &'a KvTable,
    resolve: impl Fn(&str) -> VarStatus + 'a,
    on_action: impl Fn(KvAction) -> Message + 'a,
) -> KvView<'a, Message> {
    KvView { owner, table, resolve: Rc::new(resolve), on_action: Rc::new(on_action), on_var: None, popup: None }
}

/// ID of a cell, to move the focus there after an action.
pub fn cell_id(owner: u64, cell: Cell) -> Id {
    Id::from(format!("kv-{owner}-{}-{:?}", cell.row, cell.column))
}

impl<'a, Message: Clone + 'a> KvView<'a, Message> {
    pub fn on_var(mut self, f: impl Fn(Cell, VarEvent) -> Message + 'a) -> Self {
        self.on_var = Some(Rc::new(f));
        self
    }

    /// Shows a popup at a variable of one cell.
    pub fn popup(mut self, cell: Cell, at: Range<usize>, popup: Popup<'a, Message>) -> Self {
        self.popup = Some((cell, at, popup));
        self
    }

    fn cell(&mut self, row: &'a Row, column: Column, is_last: bool) -> Element<'a, Message> {
        let cell = Cell { row: row.id, column };
        let owner = (self.owner, cell);
        let edit = row.edit(column);
        let field: TextField<'a, Message> = if column == Column::Description {
            text_field(owner, edit).muted(true)
        } else {
            let resolve = self.resolve.clone();
            var_input(owner, edit, move |name| resolve(name)).muted(!row.enabled)
        };
        let (act, keys) = (self.on_action.clone(), self.on_action.clone());
        let mut field = field
            .id(cell_id(self.owner, cell))
            .frame(Frame::Inset(0.into()))
            .height(metric::TABLE_ROW - 1.0)
            .padding([0, 10])
            .placeholder(if is_last { column.title() } else { "" })
            .on_submit((self.on_action)(KvAction::NextRow(cell)))
            .on_key(move |key, modifiers| key_action(cell, key, modifiers).map(|a| keys(a)));
        if column != Column::Key || !self.table.is_fixed() {
            field = field.on_action(move |action| act(KvAction::Edit(cell, action)));
        }
        if let Some(on_var) = self.on_var.clone().filter(|_| column != Column::Description) {
            field = field.on_var(move |event| on_var(cell, event));
        }
        match self.popup.take() {
            Some((at, range, popup)) if at == cell => field.popup(range, popup).into(),
            other => {
                self.popup = other;
                field.into()
            }
        }
    }
}

fn key_action(cell: Cell, key: &Key, modifiers: Modifiers) -> Option<KvAction> {
    let Key::Named(named) = key else { return None };
    match named {
        Named::Backspace if modifiers == Modifiers::COMMAND | Modifiers::SHIFT => Some(KvAction::Delete { row: cell.row, from: Some(cell) }),
        Named::ArrowUp if modifiers == Modifiers::ALT => Some(KvAction::MoveRow { from: cell, up: true }),
        Named::ArrowDown if modifiers == Modifiers::ALT => Some(KvAction::MoveRow { from: cell, up: false }),
        _ => None,
    }
}

impl<'a, Message: Clone + 'a> From<KvView<'a, Message>> for Element<'a, Message> {
    fn from(mut view: KvView<'a, Message>) -> Self {
        let table = view.table;
        let head = Column::ALL.map(|column| label(column.title()).font(font::UI_SEMIBOLD).size(size::TINY).muted().into());
        let mut cells: Vec<Element<'a, Message>> = Vec::with_capacity(PER_ROW * table.rows().len());
        for (index, row) in table.rows().iter().enumerate() {
            let is_last = table.is_blank_last(index);
            let (check, delete) = if is_last || table.is_fixed() {
                (space().into(), space().into())
            } else {
                (
                    checkbox(Id::from(format!("kv-{}-{}-on", view.owner, row.id)), row.enabled, (view.on_action)(KvAction::Toggle(row.id))),
                    icon_button(icon::TRASH_2, 13.0, false)
                        .on_press((view.on_action)(KvAction::Delete { row: row.id, from: None }))
                        // The keyboard has Cmd+Shift+Backspace, so `Tab` can
                        // go straight to the next row.
                        .mouse_only()
                        .into(),
                )
            };
            cells.push(check);
            for column in Column::ALL {
                cells.push(view.cell(row, column, is_last));
            }
            cells.push(delete);
        }
        Element::new(Grid { head, cells, keys: table.rows().iter().map(|r| r.id).collect(), narrow: false })
    }
}

/// Checkbox, three cells, delete button.
const PER_ROW: usize = 5;
const HEAD: usize = Column::ALL.len();

struct Grid<'a, Message> {
    head: [Element<'a, Message>; HEAD],
    cells: Vec<Element<'a, Message>>,
    keys: Vec<u64>,
    /// Set by `layout`.
    narrow: bool,
}

#[derive(Default)]
struct State {
    keys: Vec<u64>,
    hovered: Option<usize>,
}

/// Left edge of the lines before Key, Value and Description, and the end.
fn columns(width: f32) -> [f32; 4] {
    let key = CHECK;
    let share = |part: f32| (width * part).round();
    if width < NARROW {
        let value = key + share(0.42);
        return [key, value, width - DELETE, width - DELETE];
    }
    let value = key + share(0.26);
    [key, value, value + share(0.30), width - DELETE]
}

const TOP: f32 = 1.0 + metric::TABLE_HEAD;

impl<Message> Grid<'_, Message> {
    fn row_at(&self, bounds: Rectangle, position: Point) -> Option<usize> {
        let row = ((position.y - bounds.y - TOP) / metric::TABLE_ROW).floor();
        let inside = bounds.contains(position) && row >= 0.0 && (row as usize) < self.keys.len();
        inside.then_some(row as usize)
    }

    /// Rows that can be seen.
    fn visible(&self, bounds: Rectangle, viewport: &Rectangle) -> Range<usize> {
        let row = |y: f32| ((y - bounds.y - TOP) / metric::TABLE_ROW).max(0.0);
        let from = row(viewport.y).floor() as usize;
        let to = row(viewport.y + viewport.height).ceil() as usize;
        from.min(self.keys.len())..to.min(self.keys.len())
    }

    /// Whether a child is not shown at this width.
    fn hidden(&self, child: usize) -> bool {
        self.narrow && child % PER_ROW == 3
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Grid<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State { keys: self.keys.clone(), hovered: None })
    }

    fn children(&self) -> Vec<Tree> {
        self.head.iter().chain(&self.cells).map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let Tree { state, children, .. } = tree;
        let state = state.downcast_mut::<State>();
        let mut cells = children.split_off(HEAD.min(children.len()));
        super::reuse_rows(&mut cells, &mut state.keys, self.keys.clone(), |row| {
            self.cells[row * PER_ROW..(row + 1) * PER_ROW].iter().map(Tree::new).collect()
        });
        children.append(&mut cells);
        for (tree, element) in children.iter_mut().zip(self.head.iter().chain(&self.cells)) {
            tree.diff(element);
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let width = limits.max().width;
        self.narrow = width < NARROW;
        let [key, value, description, end] = columns(width);
        let starts = [key, value, description, end];
        let (head_trees, trees) = tree.children.split_at_mut(HEAD);
        let mut nodes = Vec::with_capacity(HEAD + self.cells.len());

        let loose = |width: f32, height: f32| layout::Limits::new(Size::ZERO, Size::new(width.max(0.0), height));
        for (at, (element, tree)) in self.head.iter_mut().zip(head_trees).enumerate() {
            let space = starts[at + 1] - starts[at] - 21.0;
            let node = element.as_widget_mut().layout(tree, renderer, &loose(space, metric::TABLE_HEAD));
            let y = 1.0 + (metric::TABLE_HEAD - 1.0 - node.size().height) / 2.0;
            nodes.push(node.move_to(Point::new(starts[at] + 11.0, y)));
        }
        for (at, (element, tree)) in self.cells.iter_mut().zip(trees).enumerate() {
            let top = TOP + (at / PER_ROW) as f32 * metric::TABLE_ROW;
            let height = metric::TABLE_ROW - 1.0;
            let node = match at % PER_ROW {
                column @ (0 | 4) => {
                    let (x, space) = if column == 0 { (1.0, CHECK - 1.0) } else { (end, DELETE - 1.0) };
                    let node = element.as_widget_mut().layout(tree, renderer, &loose(space, height));
                    let size = node.size();
                    node.move_to(Point::new(x + ((space - size.width) / 2.0).round(), top + ((height - size.height) / 2.0).round()))
                }
                column => {
                    let (from, to) = (starts[column - 1] + 1.0, starts[column]);
                    // The last column has no line behind it.
                    element
                        .as_widget_mut()
                        .layout(tree, renderer, &loose(to - from, height))
                        .move_to(Point::new(from, top))
                }
            };
            nodes.push(node);
        }
        let height = TOP + self.keys.len() as f32 * metric::TABLE_ROW;
        layout::Node::with_children(Size::new(width, height), nodes)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            let narrow = self.narrow;
            let cells = self.cells.iter_mut().zip(&mut tree.children[HEAD..]).zip(layout.children().skip(HEAD));
            for (at, ((element, tree), layout)) in cells.enumerate() {
                if !(narrow && at % PER_ROW == 3) {
                    element.as_widget_mut().operate(tree, layout, renderer, operation);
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
        let bounds = layout.bounds();
        let cells = self.cells.iter_mut().zip(&mut tree.children[HEAD..]).zip(layout.children().skip(HEAD));
        for ((element, tree), layout) in cells {
            element.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
        if let Event::Mouse(_) = event {
            let state = tree.state.downcast_mut::<State>();
            let hovered = cursor.position().and_then(|p| self.row_at(bounds, p));
            if state.hovered != hovered {
                state.hovered = hovered;
                shell.request_redraw();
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
        let Some(row) = cursor.position().and_then(|p| self.row_at(layout.bounds(), p)) else {
            return mouse::Interaction::None;
        };
        (row * PER_ROW..(row + 1) * PER_ROW)
            .filter(|at| !self.hidden(*at))
            .map(|at| {
                self.cells[at].as_widget().mouse_interaction(
                    &tree.children[HEAD + at], layout.child(HEAD + at), cursor, viewport, renderer,
                )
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
        let bounds = layout.bounds();
        let t = tokens(theme);
        let state = tree.state.downcast_ref::<State>();
        let mut fill = |bounds: Rectangle, border: Border, color| {
            if bounds.intersects(viewport) {
                renderer.fill_quad(renderer::Quad { bounds, border, ..renderer::Quad::default() }, color);
            }
        };
        // The outline first, then everything one pixel inside of it.
        let outline = Border { color: t.line, width: 1.0, radius: radius::CONTROL.into() };
        fill(bounds, outline, t.panel);
        let inner = radius::CONTROL - 1.0;
        fill(
            Rectangle { x: bounds.x + 1.0, y: bounds.y + 1.0, width: bounds.width - 2.0, height: metric::TABLE_HEAD - 1.0 },
            border::rounded(border::top(inner)),
            t.surface,
        );
        let rows = self.visible(bounds, viewport);
        for row in rows.clone() {
            let y = bounds.y + TOP - 1.0 + row as f32 * metric::TABLE_ROW;
            let line = Rectangle { x: bounds.x + 1.0, y, width: bounds.width - 2.0, height: 1.0 };
            fill(line, Border::default(), t.line);
        }
        let lines = columns(bounds.width);
        for x in lines.iter().take(if self.narrow { 2 } else { 3 }) {
            let line = Rectangle { x: bounds.x + x, y: bounds.y + 1.0, width: 1.0, height: bounds.height - 2.0 };
            fill(line, Border::default(), t.line);
        }
        for at in 0..if self.narrow { HEAD - 1 } else { HEAD } {
            self.head[at]
                .as_widget()
                .draw(&tree.children[at], renderer, theme, style, layout.child(at), cursor, viewport);
        }
        for at in rows.start * PER_ROW..rows.end * PER_ROW {
            let is_delete = at % PER_ROW == PER_ROW - 1;
            if self.hidden(at) || (is_delete && state.hovered != Some(at / PER_ROW)) {
                continue;
            }
            self.cells[at].as_widget().draw(
                &tree.children[HEAD + at], renderer, theme, style, layout.child(HEAD + at), cursor, viewport,
            );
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
        // At most one cell has a popup.
        self.cells
            .iter_mut()
            .zip(&mut tree.children[HEAD..])
            .zip(layout.children().skip(HEAD))
            .find_map(|((element, tree), layout)| {
                element.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)
            })
    }
}
