//! View of a key-value table (ui-spec 6.3).
//!
//! One widget places all cells and draws all lines. With rows, columns and
//! containers from iced there would be five times as many widgets.

use std::ops::Range;
use std::rc::Rc;

use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::space;
use iced::{
    Border, Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme, Vector, border,
};

use super::button::{checkbox, icon_button};
use super::field::{Frame, TextField, VarEvent, VarStatus, text_field, var_input};
use super::label::label;
use super::popover::Popup;
use crate::model::kv::{Cell, Column, KvAction, KvTable, Row, RowId};
use crate::theme::tokens;
use crate::tokens::{metric, radius, size};
use crate::{font, icon};

const CHECK: f32 = 40.0;
/// Space for the delete button at the end of a row.
const DELETE: f32 = 30.0;
/// Below this width only the key and the value are shown.
const NARROW: f32 = 420.0;

type OnAction<'a, Message> = Rc<dyn Fn(KvAction) -> Message + 'a>;
type OnContext<'a, Message> = Rc<dyn Fn(Cell, Point) -> Message + 'a>;
type OnVar<'a, Message> = Rc<dyn Fn(Cell, VarEvent) -> Message + 'a>;

pub struct KvView<'a, Message> {
    owner: u64,
    table: &'a KvTable,
    resolve: Rc<dyn Fn(&str) -> VarStatus + 'a>,
    on_action: OnAction<'a, Message>,
    on_var: Option<OnVar<'a, Message>>,
    on_context: Option<OnContext<'a, Message>>,
    popup: Option<(Cell, Range<usize>, Popup<'a, Message>)>,
    files: Option<FileCells<'a, Message>>,
    titles: [&'a str; 3],
    /// What the Key cell of the empty last row says, if that is not its title.
    add: Option<&'a str>,
    description: bool,
    fourth: Option<Fourth<'a, Message>>,
    head_end: Option<Element<'a, Message>>,
    extras: Option<ExtrasOf<'a, Message>>,
    active: Option<RowId>,
}

type CellOf<'a, Message> = Box<dyn Fn(&'a Row) -> Element<'a, Message> + 'a>;
type ExtrasOf<'a, Message> = Box<dyn Fn(&'a Row) -> Extras<'a, Message> + 'a>;
/// A title and what stands below it.
type Fourth<'a, Message> = (&'a str, CellOf<'a, Message>);

/// What a row of a table of variables has beside its texts. The empty last row has none.
pub struct Extras<'a, Message> {
    /// At the end of the Key cell.
    pub key_note: Option<Element<'a, Message>>,
    /// Takes the place of `key_note` while the mouse or the keyboard is in the row.
    pub key_tools: Option<Element<'a, Message>>,
    pub value_note: Option<Element<'a, Message>>,
    pub value_tools: Option<Element<'a, Message>>,
    /// Stands in the Value cell in place of the text.
    pub instead_of_value: Option<Element<'a, Message>>,
    /// The value is shown as dots.
    pub secure: bool,
    /// Shown while the text of the value is empty.
    pub placeholder: &'a str,
}

impl<Message> Default for Extras<'_, Message> {
    fn default() -> Self {
        Self {
            key_note: None,
            key_tools: None,
            value_note: None,
            value_tools: None,
            instead_of_value: None,
            secure: false,
            placeholder: "",
        }
    }
}

/// The parts of a form-data table that no other table has: the choice between Text and File
/// at the end of the Key cell, and what the Value cell of a row with files shows.
struct FileCells<'a, Message> {
    kind: Box<dyn Fn(&'a Row) -> Element<'a, Message> + 'a>,
    value: Box<dyn Fn(&'a Row, &'a [String]) -> Element<'a, Message> + 'a>,
}

/// `owner` is the tab and part this table belongs to.
pub fn kv_table<'a, Message>(
    owner: u64,
    table: &'a KvTable,
    resolve: impl Fn(&str) -> VarStatus + 'a,
    on_action: impl Fn(KvAction) -> Message + 'a,
) -> KvView<'a, Message> {
    KvView {
        owner,
        table,
        resolve: Rc::new(resolve),
        on_action: Rc::new(on_action),
        on_var: None,
        on_context: None,
        popup: None,
        files: None,
        titles: Column::ALL.map(Column::title),
        add: None,
        description: true,
        fourth: None,
        head_end: None,
        extras: None,
        active: None,
    }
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

    /// Right click in the Key or the Value cell, see [`TextField::on_context`].
    pub fn on_context(mut self, f: impl Fn(Cell, Point) -> Message + 'a) -> Self {
        self.on_context = Some(Rc::new(f));
        self
    }

    /// Makes it a table for form-data. `kind` stands at the end of every Key cell, `value`
    /// takes the place of the Value cell in a row with files.
    pub fn files(
        mut self,
        kind: impl Fn(&'a Row) -> Element<'a, Message> + 'a,
        value: impl Fn(&'a Row, &'a [String]) -> Element<'a, Message> + 'a,
    ) -> Self {
        self.files = Some(FileCells {
            kind: Box::new(kind),
            value: Box::new(value),
        });
        self
    }

    /// Shows a popup at a variable of one cell.
    pub fn popup(mut self, cell: Cell, at: Range<usize>, popup: Popup<'a, Message>) -> Self {
        self.popup = Some((cell, at, popup));
        self
    }

    /// The words above Key, Value and Description. They also stand in the empty last row.
    pub fn add_hint(mut self, hint: &'a str) -> Self {
        self.add = Some(hint);
        self
    }

    pub fn titles(mut self, titles: [&'a str; 3]) -> Self {
        self.titles = titles;
        self
    }

    /// Whether the description has a column.
    pub fn description(mut self, on: bool) -> Self {
        self.description = on;
        self
    }

    /// One more column behind the others, which is only shown.
    pub fn fourth(
        mut self,
        title: &'a str,
        f: impl Fn(&'a Row) -> Element<'a, Message> + 'a,
    ) -> Self {
        self.fourth = Some((title, Box::new(f)));
        self
    }

    /// Stands at the end of the title above the values, for example a menu.
    pub fn head_end(mut self, element: impl Into<Element<'a, Message>>) -> Self {
        self.head_end = Some(element.into());
        self
    }

    /// Notes and buttons in the cells. `active` is the row that has the keyboard: its
    /// buttons are shown, and `Tab` reaches them.
    pub fn extras(
        mut self,
        active: Option<RowId>,
        f: impl Fn(&'a Row) -> Extras<'a, Message> + 'a,
    ) -> Self {
        self.active = active;
        self.extras = Some(Box::new(f));
        self
    }

    /// `skips`: `Tab` goes to the value and not to the tools of the Key cell, which lie on the
    /// way back with `Shift+Tab`.
    fn cell(
        &mut self,
        row: &'a Row,
        column: Column,
        is_last: bool,
        secure: bool,
        placeholder: &'a str,
        skips: bool,
    ) -> Element<'a, Message> {
        let cell = Cell {
            row: row.id,
            column,
        };
        if let (Column::Value, Some(cells), Some(files)) = (column, &self.files, &row.files) {
            return (cells.value)(row, files);
        }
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
            .placeholder(match (is_last, column, self.add) {
                (true, Column::Key, Some(hint)) => hint,
                (true, ..) => self.titles[column as usize],
                (false, ..) => placeholder,
            })
            .secure(secure)
            .on_submit((self.on_action)(KvAction::NextRow(cell)))
            .on_key(move |key, modifiers| {
                let is_tab = matches!(key, Key::Named(Named::Tab)) && modifiers.is_empty();
                let action = if skips && is_tab {
                    Some(KvAction::Go(Cell {
                        column: Column::Value,
                        ..cell
                    }))
                } else {
                    key_action(cell, key, modifiers)
                };
                action.map(|action| keys(action))
            });
        if column != Column::Key || !self.table.is_fixed() {
            field = field.on_action(move |action| act(KvAction::Edit(cell, action)));
        }
        if let Some(on_var) = self
            .on_var
            .clone()
            .filter(|_| column != Column::Description)
        {
            field = field.on_var(move |event| on_var(cell, event));
        }
        if let Some(on_context) = self
            .on_context
            .clone()
            .filter(|_| column != Column::Description)
        {
            field = field.on_context(move |at| on_context(cell, at));
        }
        let field: Element<'a, Message> = match self.popup.take() {
            Some((at, range, popup)) if at == cell => field.popup(range, popup).into(),
            other => {
                self.popup = other;
                field.into()
            }
        };
        match &self.files {
            Some(cells) if column == Column::Key => iced::widget::row![field, (cells.kind)(row)]
                .align_y(iced::Center)
                .into(),
            _ => field,
        }
    }
}

fn key_action(cell: Cell, key: &Key, modifiers: Modifiers) -> Option<KvAction> {
    let Key::Named(named) = key else { return None };
    match named {
        Named::Backspace if modifiers == Modifiers::COMMAND | Modifiers::SHIFT => {
            Some(KvAction::Delete {
                row: cell.row,
                from: Some(cell),
            })
        }
        Named::ArrowUp if modifiers == Modifiers::ALT => Some(KvAction::MoveRow {
            from: cell,
            up: true,
        }),
        Named::ArrowDown if modifiers == Modifiers::ALT => Some(KvAction::MoveRow {
            from: cell,
            up: false,
        }),
        _ => None,
    }
}

impl<'a, Message: Clone + 'a> From<KvView<'a, Message>> for Element<'a, Message> {
    fn from(mut view: KvView<'a, Message>) -> Self {
        let table = view.table;
        let fourth = view.fourth.take();
        let extras = view.extras.take();
        let title = |text: &'a str| {
            label(text)
                .font(font::UI_SEMIBOLD)
                .size(size::TINY)
                .muted()
                .into()
        };
        let [key, value, description] = view.titles;
        let head = [
            title(key),
            title(value),
            title(description),
            title(fourth.as_ref().map_or("", |(name, _)| name)),
            view.head_end.take().unwrap_or_else(|| space().into()),
        ];
        // Most tables have only plain rows, so they do not pay for the rest.
        let per_row = if fourth.is_some() || extras.is_some() {
            slot::ALL
        } else {
            slot::PLAIN
        };
        let mut cells: Vec<Element<'a, Message>> = Vec::with_capacity(per_row * table.rows().len());
        let mut tools = Vec::new();
        for (index, row) in table.rows().iter().enumerate() {
            let is_last = table.is_blank_last(index);
            let (check, delete) = if is_last || table.is_fixed() {
                (space().into(), space().into())
            } else {
                (
                    checkbox(
                        Id::from(format!("kv-{}-{}-on", view.owner, row.id)),
                        row.enabled,
                        (view.on_action)(KvAction::Toggle(row.id)),
                    ),
                    icon_button(icon::TRASH_2, 13.0, false)
                        .on_press((view.on_action)(KvAction::Delete {
                            row: row.id,
                            from: None,
                        }))
                        // The keyboard has Cmd+Shift+Backspace, so `Tab` can
                        // go straight to the next row.
                        .mouse_only()
                        .into(),
                )
            };
            let mut extra = match &extras {
                Some(extras) if !is_last => extras(row),
                _ => Extras::default(),
            };
            cells.push(check);
            let skips = extra.key_tools.is_some() && extra.instead_of_value.is_none();
            cells.push(view.cell(row, Column::Key, is_last, false, "", skips));
            cells.push(match extra.instead_of_value.take() {
                Some(instead) => instead,
                None => view.cell(
                    row,
                    Column::Value,
                    is_last,
                    extra.secure,
                    extra.placeholder,
                    false,
                ),
            });
            cells.push(view.cell(row, Column::Description, is_last, false, "", false));
            cells.push(delete);
            if per_row == slot::ALL {
                tools.push([extra.key_tools.is_some(), extra.value_tools.is_some()]);
                let or_space =
                    |part: Option<Element<'a, Message>>| part.unwrap_or_else(|| space().into());
                cells.push(match &fourth {
                    Some((_, cell)) if !is_last => cell(row),
                    _ => space().into(),
                });
                cells.push(or_space(extra.key_note));
                cells.push(or_space(extra.key_tools));
                cells.push(or_space(extra.value_note));
                cells.push(or_space(extra.value_tools));
            }
        }
        let active = view.active.and_then(|row| table.index_of(row));
        Element::new(Grid {
            head,
            cells,
            per_row,
            keys: table.rows().iter().map(|r| r.id).collect(),
            shown: Shown {
                description: view.description,
                fourth: fourth.is_some(),
            },
            tools,
            active,
            narrow: false,
        })
    }
}

/// The children of one row, in this order.
mod slot {
    pub const CHECK: usize = 0;
    pub const KEY: usize = 1;
    pub const VALUE: usize = 2;
    pub const DESCRIPTION: usize = 3;
    pub const DELETE: usize = 4;
    /// How many a plain table has.
    pub const PLAIN: usize = 5;
    pub const FOURTH: usize = 5;
    pub const KEY_NOTE: usize = 6;
    pub const KEY_TOOLS: usize = 7;
    pub const VALUE_NOTE: usize = 8;
    pub const VALUE_TOOLS: usize = 9;
    pub const ALL: usize = 10;

    /// The way of `Tab` through a row, from left to right.
    pub const ORDER: [usize; 10] = [
        CHECK,
        KEY,
        KEY_NOTE,
        KEY_TOOLS,
        VALUE,
        VALUE_NOTE,
        VALUE_TOOLS,
        DESCRIPTION,
        FOURTH,
        DELETE,
    ];
}

/// Four titles, and what stands at the end of the second one.
const HEAD: usize = 5;
const HEAD_END: usize = 4;

/// Which columns there are beside Key and Value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    description: bool,
    fourth: bool,
}

struct Grid<'a, Message> {
    head: [Element<'a, Message>; HEAD],
    cells: Vec<Element<'a, Message>>,
    per_row: usize,
    keys: Vec<u64>,
    shown: Shown,
    /// Which rows have buttons in the Key cell and in the Value cell.
    tools: Vec<[bool; 2]>,
    /// The row with the keyboard, by its index.
    active: Option<usize>,
    /// Set by `layout`.
    narrow: bool,
}

#[derive(Default)]
struct State {
    keys: Vec<u64>,
    hovered: Option<usize>,
}

/// Left edge of the lines before Key, Value, Description and the fourth column, and the end.
/// A column that is not shown has no width.
fn columns(width: f32, shown: Shown) -> [f32; 5] {
    let key = CHECK;
    let end = width - DELETE;
    let share = |part: f32| (width * part).round();
    if width < NARROW {
        let value = key + share(0.42);
        return [key, value, end, end, end];
    }
    match (shown.description, shown.fourth) {
        (true, false) => {
            let value = key + share(0.26);
            [key, value, value + share(0.30), end, end]
        }
        (false, true) => {
            let value = key + share(0.26);
            let fourth = value + share(0.34);
            [key, value, fourth, fourth, end]
        }
        (true, true) => {
            let value = key + share(0.22);
            let description = value + share(0.27);
            [key, value, description, description + share(0.21), end]
        }
        (false, false) => {
            let value = key + share(0.34);
            [key, value, end, end, end]
        }
    }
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

    fn head_is_hidden(&self, at: usize) -> bool {
        match at {
            2 => self.narrow || !self.shown.description,
            3 => self.narrow || !self.shown.fourth,
            _ => false,
        }
    }

    /// Whether a child is not shown: its column is not there, or its row has neither the
    /// mouse nor the keyboard.
    fn hidden(&self, child: usize, hovered: Option<usize>) -> bool {
        let row = child / self.per_row;
        let is_busy = || hovered == Some(row) || self.active == Some(row);
        let has = |tools: usize| self.tools.get(row).is_some_and(|has| has[tools]);
        match child % self.per_row {
            slot::DESCRIPTION => self.narrow || !self.shown.description,
            slot::DELETE => hovered != Some(row),
            slot::FOURTH => self.narrow || !self.shown.fourth,
            slot::KEY_TOOLS | slot::VALUE_TOOLS => !is_busy(),
            // The buttons take the place of the note.
            slot::KEY_NOTE => is_busy() && has(0),
            slot::VALUE_NOTE => is_busy() && has(1),
            _ => false,
        }
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Grid<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            keys: self.keys.clone(),
            hovered: None,
        })
    }

    fn children(&self) -> Vec<Tree> {
        self.head.iter().chain(&self.cells).map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let mut cells = children.split_off(HEAD.min(children.len()));
        let per_row = self.per_row;
        if cells.len() != state.keys.len() * per_row {
            // A table of another kind stood here: its rows have other children.
            cells.clear();
            state.keys.clear();
        }
        super::reuse_rows(&mut cells, &mut state.keys, self.keys.clone(), |row| {
            self.cells[row * per_row..(row + 1) * per_row]
                .iter()
                .map(Tree::new)
                .collect()
        });
        children.append(&mut cells);
        for (tree, element) in children.iter_mut().zip(self.head.iter().chain(&self.cells)) {
            tree.diff(element);
        }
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
        let width = limits.max().width;
        self.narrow = width < NARROW;
        let starts = columns(width, self.shown);
        let (head_trees, trees) = tree.children.split_at_mut(HEAD);
        let mut nodes = Vec::with_capacity(HEAD + self.cells.len());

        let loose = |width: f32, height: f32| {
            layout::Limits::new(Size::ZERO, Size::new(width.max(0.0), height))
        };
        for (at, (element, tree)) in self.head.iter_mut().zip(head_trees).enumerate() {
            // The end of the second title stands at the right of its cell.
            let column = if at == HEAD_END { 1 } else { at };
            let space = starts[column + 1] - starts[column] - 21.0;
            let node =
                element
                    .as_widget_mut()
                    .layout(tree, renderer, &loose(space, metric::TABLE_HEAD));
            let y = 1.0 + (metric::TABLE_HEAD - 1.0 - node.size().height) / 2.0;
            let x = if at == HEAD_END {
                starts[column + 1] - node.size().width - 4.0
            } else {
                starts[column] + 11.0
            };
            nodes.push(node.move_to(Point::new(x, y)));
        }
        let height = metric::TABLE_ROW - 1.0;
        let rows = self
            .cells
            .chunks_mut(self.per_row)
            .zip(trees.chunks_mut(self.per_row));
        for (row, (cells, trees)) in rows.enumerate() {
            let top = TOP + row as f32 * metric::TABLE_ROW;
            let mut placed = vec![layout::Node::default(); cells.len()];
            let mut place = |slot: usize, space: f32| {
                cells[slot].as_widget_mut().layout(
                    &mut trees[slot],
                    renderer,
                    &loose(space, height),
                )
            };
            let middle = |node: &layout::Node| top + ((height - node.size().height) / 2.0).round();
            for (slot, x, space) in [
                (slot::CHECK, 1.0, CHECK - 1.0),
                (slot::DELETE, starts[4], DELETE - 1.0),
            ] {
                let node = place(slot, space);
                let y = middle(&node);
                let x = x + ((space - node.size().width) / 2.0).round();
                placed[slot] = node.move_to(Point::new(x, y));
            }
            for (slot, column, ends) in [
                (slot::KEY, 0, [slot::KEY_NOTE, slot::KEY_TOOLS]),
                (slot::VALUE, 1, [slot::VALUE_NOTE, slot::VALUE_TOOLS]),
                (slot::DESCRIPTION, 2, [slot::PLAIN; 2]),
                (slot::FOURTH, 3, [slot::PLAIN; 2]),
            ] {
                if slot >= placed.len() {
                    continue;
                }
                let (from, to) = (starts[column] + 1.0, starts[column + 1]);
                let mut end = to;
                // The note and the buttons share one place, which the text leaves free.
                if ends[0] != slot::PLAIN && ends[0] < placed.len() {
                    for part in ends {
                        let node = place(part, (to - from) * 0.7);
                        let (x, y) = (to - node.size().width, middle(&node));
                        end = end.min(x);
                        placed[part] = node.move_to(Point::new(x, y));
                    }
                }
                placed[slot] = place(slot, end - from).move_to(Point::new(from, top));
            }
            nodes.append(&mut placed);
        }
        let height = TOP + self.keys.len() as f32 * metric::TABLE_ROW;
        layout::Node::with_children(Size::new(width, height), nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        let hovered = tree.state.downcast_ref::<State>().hovered;
        operation.traverse(&mut |operation| {
            let mut visit = |element: &mut Element<'_, Message>, at: usize| {
                element.as_widget_mut().operate(
                    &mut tree.children[at],
                    layout.child(at),
                    renderer,
                    operation,
                );
            };
            for at in 0..HEAD {
                if !self.head_is_hidden(at) {
                    visit(&mut self.head[at], at);
                }
            }
            for row in 0..self.keys.len() {
                for slot in slot::ORDER.into_iter().filter(|slot| *slot < self.per_row) {
                    let at = row * self.per_row + slot;
                    if slot == slot::DELETE || !self.hidden(at, hovered) {
                        visit(&mut self.cells[at], HEAD + at);
                    }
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
        let hovered = tree.state.downcast_ref::<State>().hovered;
        for at in 0..self.cells.len() {
            // What is not shown is not there for the mouse.
            if matches!(event, Event::Mouse(_)) && self.hidden(at, hovered) {
                continue;
            }
            let (element, tree) = (&mut self.cells[at], &mut tree.children[HEAD + at]);
            let layout = layout.child(HEAD + at);
            element.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
        self.head[HEAD_END].as_widget_mut().update(
            &mut tree.children[HEAD_END],
            event,
            layout.child(HEAD_END),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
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
        let look = |element: &Element<'_, Message>, at: usize| {
            element.as_widget().mouse_interaction(
                &tree.children[at],
                layout.child(at),
                cursor,
                viewport,
                renderer,
            )
        };
        let Some(row) = cursor
            .position()
            .and_then(|p| self.row_at(layout.bounds(), p))
        else {
            return look(&self.head[HEAD_END], HEAD_END);
        };
        (row * self.per_row..(row + 1) * self.per_row)
            .filter(|at| !self.hidden(*at, Some(row)))
            .map(|at| look(&self.cells[at], HEAD + at))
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
                renderer.fill_quad(
                    renderer::Quad {
                        bounds,
                        border,
                        ..renderer::Quad::default()
                    },
                    color,
                );
            }
        };
        // The outline first, then everything one pixel inside of it.
        let outline = Border {
            color: t.line,
            width: 1.0,
            radius: radius::CONTROL.into(),
        };
        fill(bounds, outline, t.panel);
        let inner = radius::CONTROL - 1.0;
        fill(
            Rectangle {
                x: bounds.x + 1.0,
                y: bounds.y + 1.0,
                width: bounds.width - 2.0,
                height: metric::TABLE_HEAD - 1.0,
            },
            border::rounded(border::top(inner)),
            t.surface,
        );
        let rows = self.visible(bounds, viewport);
        for row in rows.clone() {
            let y = bounds.y + TOP - 1.0 + row as f32 * metric::TABLE_ROW;
            let line = Rectangle {
                x: bounds.x + 1.0,
                y,
                width: bounds.width - 2.0,
                height: 1.0,
            };
            fill(line, Border::default(), t.line);
        }
        let starts = columns(bounds.width, self.shown);
        let mut last = 0.0;
        for x in starts.iter().take(4).copied() {
            // A column without a width has no line, and the last column has none behind it.
            if x == last || x == starts[4] {
                continue;
            }
            last = x;
            let line = Rectangle {
                x: bounds.x + x,
                y: bounds.y + 1.0,
                width: 1.0,
                height: bounds.height - 2.0,
            };
            fill(line, Border::default(), t.line);
        }
        for at in (0..HEAD).filter(|at| !self.head_is_hidden(*at)) {
            self.head[at].as_widget().draw(
                &tree.children[at],
                renderer,
                theme,
                style,
                layout.child(at),
                cursor,
                viewport,
            );
        }
        for at in rows.start * self.per_row..rows.end * self.per_row {
            if self.hidden(at, state.hovered) {
                continue;
            }
            self.cells[at].as_widget().draw(
                &tree.children[HEAD + at],
                renderer,
                theme,
                style,
                layout.child(HEAD + at),
                cursor,
                viewport,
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
        // At most one of them has a popup.
        self.head[HEAD_END..]
            .iter_mut()
            .chain(&mut self.cells)
            .zip(&mut tree.children[HEAD_END..])
            .zip(layout.children().skip(HEAD_END))
            .find_map(|((element, tree), layout)| {
                element
                    .as_widget_mut()
                    .overlay(tree, layout, renderer, viewport, translation)
            })
    }
}
