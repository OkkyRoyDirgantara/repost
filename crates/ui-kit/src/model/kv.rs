//! Key-value table: Params, Headers, form fields and variables (ui-spec 6.3).
//!
//! The whole table has one undo history, so deleting a row can be undone.

use std::sync::Arc;
use std::time::Instant;

use super::history::{Group, History};
use super::text::{Action, Change, TextEdit};

pub type RowId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Column {
    Key,
    Value,
    Description,
}

impl Column {
    pub const ALL: [Self; 3] = [Self::Key, Self::Value, Self::Description];

    pub fn title(self) -> &'static str {
        match self {
            Self::Key => "Key",
            Self::Value => "Value",
            Self::Description => "Description",
        }
    }
}

/// One editable cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cell {
    pub row: RowId,
    pub column: Column,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: RowId,
    pub enabled: bool,
    pub key: TextEdit,
    pub value: TextEdit,
    pub description: TextEdit,
    /// The chosen files of a form-data row of the type File, empty while none is chosen.
    /// `None` for a row with text.
    pub files: Option<Vec<String>>,
}

impl Row {
    fn blank(id: RowId) -> Self {
        let empty = TextEdit::default;
        Self {
            id,
            enabled: true,
            key: empty(),
            value: empty(),
            description: empty(),
            files: None,
        }
    }

    pub fn is_blank(&self) -> bool {
        self.key.is_empty()
            && self.value.is_empty()
            && self.description.is_empty()
            && self.files.is_none()
    }

    pub fn edit(&self, column: Column) -> &TextEdit {
        match column {
            Column::Key => &self.key,
            Column::Value => &self.value,
            Column::Description => &self.description,
        }
    }

    fn edit_mut(&mut self, column: Column) -> &mut TextEdit {
        match column {
            Column::Key => &mut self.key,
            Column::Value => &mut self.value,
            Column::Description => &mut self.description,
        }
    }
}

#[derive(Debug, Clone)]
struct Snapshot {
    rows: Vec<Arc<Row>>,
    cell: Option<Cell>,
}

#[derive(Debug, Clone)]
pub enum KvAction {
    Edit(Cell, Action),
    Toggle(RowId),
    /// From the mouse there is no cell, and the focus stays where it is.
    Delete {
        row: RowId,
        from: Option<Cell>,
    },
    /// `Enter`: the same column in the next row.
    NextRow(Cell),
    /// The keyboard goes to this cell.
    Go(Cell),
    MoveRow {
        from: Cell,
        up: bool,
    },
    /// Makes a row one with files, or with text again. The text stays for the way back.
    SetFiles(RowId, Option<Vec<String>>),
}

/// What the owner has to do after an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Effect {
    /// The data changed, so the tab is dirty and the draft must be saved.
    pub changed: bool,
    /// Move the keyboard focus to this cell.
    pub focus: Option<Cell>,
}

/// Rows are shared, so a snapshot of 100 rows is 100 pointers.
#[derive(Debug, Clone)]
pub struct KvTable {
    rows: Vec<Arc<Row>>,
    next: RowId,
    last_cell: Option<Cell>,
    history: History<Snapshot>,
    /// The rows come from elsewhere, like the path variables of a URL.
    fixed: bool,
}

impl Default for KvTable {
    fn default() -> Self {
        Self::new(std::iter::empty())
    }
}

impl KvTable {
    /// Builds the table from saved rows and adds the empty last row.
    pub fn new(rows: impl IntoIterator<Item = (bool, String, String, String)>) -> Self {
        let mut table = Self {
            rows: Vec::new(),
            next: 0,
            last_cell: None,
            history: History::default(),
            fixed: false,
        };
        for (enabled, key, value, description) in rows {
            let id = table.new_id();
            table.rows.push(Arc::new(Row {
                id,
                enabled,
                key: TextEdit::new(key),
                value: TextEdit::new(value),
                description: TextEdit::new(description),
                files: None,
            }));
        }
        table.ensure_blank_last_row();
        table
    }

    /// A table whose rows cannot be added, removed, moved or switched off.
    pub fn fixed(rows: impl IntoIterator<Item = (bool, String, String, String)>) -> Self {
        let mut table = Self::new(rows);
        table.rows.pop();
        table.fixed = true;
        table
    }

    /// The files of a saved row. Not a change of the user, so nothing to undo.
    pub fn load_files(&mut self, index: usize, files: Vec<String>) {
        if let Some(row) = self.rows.get_mut(index) {
            Arc::make_mut(row).files = Some(files);
        }
    }

    /// Every state of the rows: the one on the screen, and those that undo and redo go to.
    fn all_rows(&mut self) -> impl Iterator<Item = &mut Vec<Arc<Row>>> {
        let states = self.history.states_mut().map(|state| &mut state.rows);
        std::iter::once(&mut self.rows).chain(states)
    }

    /// A cell got this text somewhere else. Not a change of the user: undo does not take it
    /// back, and neither does it bring the old text back.
    pub fn load_text(&mut self, row: RowId, column: Column, text: &str) {
        let Some(old) = self.edit(Cell { row, column }) else {
            return;
        };
        if old.value() == text {
            return;
        }
        let old = old.value().to_owned();
        for rows in self.all_rows() {
            let found = rows.iter_mut().find(|r| r.id == row);
            if let Some(row) = found.filter(|r| r.edit(column).value() == old) {
                *Arc::make_mut(row).edit_mut(column) = TextEdit::new(text);
            }
        }
        self.ensure_blank_last_row();
    }

    /// A row was switched on or off somewhere else.
    pub fn load_enabled(&mut self, row: RowId, on: bool) {
        for rows in self.all_rows() {
            if let Some(row) = rows.iter_mut().find(|r| r.id == row && r.enabled != on) {
                Arc::make_mut(row).enabled = on;
            }
        }
    }

    /// A row that was made somewhere else. It stands above the empty last row.
    pub fn load_row(&mut self, enabled: bool, key: &str, value: &str, description: &str) -> RowId {
        let id = self.new_id();
        let row = Arc::new(Row {
            id,
            enabled,
            key: TextEdit::new(key),
            value: TextEdit::new(value),
            description: TextEdit::new(description),
            files: None,
        });
        for rows in self.all_rows() {
            let end = rows
                .last()
                .map_or(0, |last| rows.len() - usize::from(last.is_blank()));
            rows.insert(end, row.clone());
        }
        self.ensure_blank_last_row();
        id
    }

    /// A row that was taken away somewhere else. Undo does not bring it back.
    pub fn unload_row(&mut self, row: RowId) {
        for rows in self.all_rows() {
            rows.retain(|r| r.id != row);
        }
        self.last_cell = self.last_cell.filter(|cell| cell.row != row);
        self.ensure_blank_last_row();
    }

    pub fn is_fixed(&self) -> bool {
        self.fixed
    }

    /// All rows, including the empty last one.
    pub fn rows(&self) -> &[Arc<Row>] {
        &self.rows
    }

    /// Rows with content, for saving and sending.
    pub fn filled(&self) -> impl Iterator<Item = &Row> {
        self.rows
            .iter()
            .map(AsRef::as_ref)
            .filter(|r| !r.is_blank())
    }

    pub fn index_of(&self, row: RowId) -> Option<usize> {
        self.rows.iter().position(|r| r.id == row)
    }

    pub fn edit(&self, cell: Cell) -> Option<&TextEdit> {
        self.index_of(cell.row)
            .map(|i| self.rows[i].edit(cell.column))
    }

    /// The empty last row has no checkbox and cannot be deleted.
    pub fn is_blank_last(&self, index: usize) -> bool {
        !self.fixed && index + 1 == self.rows.len()
    }

    pub fn perform(&mut self, action: KvAction, now: Instant) -> Effect {
        match action {
            KvAction::Edit(_, Action::Undo) => self.restore(History::undo),
            KvAction::Edit(_, Action::Redo) => self.restore(History::redo),
            KvAction::Edit(cell, action) => self.edit_cell(cell, &action, now),
            KvAction::Toggle(id) => self.change(id, now, |table, at| {
                let row = Arc::make_mut(&mut table.rows[at]);
                row.enabled = !row.enabled;
                None
            }),
            KvAction::Delete { row, from } => {
                // Undo brings the focus back to this cell.
                self.last_cell = from.or(self.last_cell);
                self.change(row, now, |table, at| {
                    table.rows.remove(at);
                    let next = table.rows.get(at).map(|r| r.id);
                    from.zip(next).map(|(from, row)| Cell { row, ..from })
                })
            }
            KvAction::MoveRow { from, up } => {
                let Some(at) = self.index_of(from.row) else {
                    return Effect::default();
                };
                self.last_cell = Some(from);
                let to = if up { at.checked_sub(1) } else { Some(at + 1) };
                match to.filter(|to| *to + 1 < self.rows.len()) {
                    Some(to) => self.change(from.row, now, |table, at| {
                        table.rows.swap(at, to);
                        Some(from)
                    }),
                    None => Effect::default(),
                }
            }
            // Also in the empty last row, which becomes a row with content by this.
            KvAction::SetFiles(id, files) => {
                let Some(at) = self.index_of(id) else {
                    return Effect::default();
                };
                if self.fixed || self.rows[at].files == files {
                    return Effect::default();
                }
                let before = self.snapshot();
                self.history.record(before, None, now);
                Arc::make_mut(&mut self.rows[at]).files = files;
                self.ensure_blank_last_row();
                Effect {
                    changed: true,
                    focus: None,
                }
            }
            KvAction::Go(cell) => {
                self.history.seal();
                Effect {
                    changed: false,
                    focus: Some(cell),
                }
            }
            KvAction::NextRow(cell) => {
                self.history.seal();
                let next = self.index_of(cell.row).and_then(|at| self.rows.get(at + 1));
                let focus = next.map(|row| Cell {
                    row: row.id,
                    column: cell.column,
                });
                Effect {
                    changed: false,
                    focus,
                }
            }
        }
    }

    fn edit_cell(&mut self, cell: Cell, action: &Action, now: Instant) -> Effect {
        let Some(at) = self.index_of(cell.row) else {
            return Effect::default();
        };
        let before = self.snapshot();
        if self.last_cell != Some(cell) {
            self.history.seal();
            self.last_cell = Some(cell);
        }
        let row = Arc::make_mut(&mut self.rows[at]);
        match row.edit_mut(cell.column).apply(action) {
            Change::None => Effect::default(),
            Change::Selection => {
                self.history.seal();
                Effect::default()
            }
            Change::Text(kind) => {
                let part = cell.row * 3 + cell.column as u64;
                self.history.record(
                    Snapshot {
                        cell: Some(cell),
                        ..before
                    },
                    Group::of(part, kind),
                    now,
                );
                self.ensure_blank_last_row();
                Effect {
                    changed: true,
                    focus: None,
                }
            }
        }
    }

    /// Runs a change to a row as one undo step. The empty last row is protected.
    fn change(
        &mut self,
        row: RowId,
        now: Instant,
        run: impl FnOnce(&mut Self, usize) -> Option<Cell>,
    ) -> Effect {
        match self.index_of(row) {
            Some(at) if !self.fixed && !self.is_blank_last(at) => {
                let before = self.snapshot();
                self.history.record(before, None, now);
                let focus = run(self, at);
                self.ensure_blank_last_row();
                Effect {
                    changed: true,
                    focus,
                }
            }
            _ => Effect::default(),
        }
    }

    fn restore(
        &mut self,
        step: fn(&mut History<Snapshot>, Snapshot) -> Option<Snapshot>,
    ) -> Effect {
        let current = self.snapshot();
        let Some(Snapshot { rows, cell }) = step(&mut self.history, current) else {
            return Effect::default();
        };
        self.rows = rows;
        self.ensure_blank_last_row();
        self.last_cell = cell.filter(|c| self.index_of(c.row).is_some());
        Effect {
            changed: true,
            focus: self.last_cell,
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            rows: self.rows.clone(),
            cell: self.last_cell,
        }
    }

    fn new_id(&mut self) -> RowId {
        self.next += 1;
        self.next
    }

    fn ensure_blank_last_row(&mut self) {
        if !self.fixed && self.rows.last().is_none_or(|row| !row.is_blank()) {
            let id = self.new_id();
            self.rows.push(Arc::new(Row::blank(id)));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::model::text::Motion;

    fn table(n: usize) -> KvTable {
        KvTable::new((0..n).map(|i| (true, format!("k{i}"), format!("v{i}"), String::new())))
    }

    fn cell(t: &KvTable, row: usize, column: Column) -> Cell {
        Cell {
            row: t.rows()[row].id,
            column,
        }
    }

    fn type_in(t: &mut KvTable, cell: Cell, text: &str) {
        for c in text.chars() {
            t.perform(
                KvAction::Edit(cell, Action::Insert(c.into())),
                Instant::now(),
            );
        }
    }

    #[test]
    fn typing_in_the_last_row_adds_a_new_one_and_keeps_the_row_id() {
        let mut t = table(1);
        let last = cell(&t, 1, Column::Key);
        type_in(&mut t, last, "page");
        assert_eq!(t.rows().len(), 3);
        assert_eq!(t.edit(last).unwrap().value(), "page");
        assert!(t.rows()[2].is_blank());
        assert_eq!(t.filled().count(), 2);
    }

    #[test]
    fn one_history_for_the_whole_table() {
        let mut t = table(3);
        let now = Instant::now();
        let a = cell(&t, 0, Column::Value);
        let b = cell(&t, 1, Column::Key);
        type_in(&mut t, a, "!!");
        type_in(&mut t, b, "??");
        t.perform(
            KvAction::Delete {
                row: a.row,
                from: Some(a),
            },
            now,
        );
        assert_eq!(t.rows().len(), 3);
        // Undo in reverse order, from any cell. Focus goes back to the change.
        let undo = |t: &mut KvTable| t.perform(KvAction::Edit(b, Action::Undo), now);
        assert_eq!(undo(&mut t).focus, Some(a));
        assert_eq!(t.edit(a).unwrap().value(), "v0!!");
        assert_eq!(undo(&mut t).focus, Some(b));
        assert_eq!(t.edit(b).unwrap().value(), "k1");
        assert_eq!(undo(&mut t).focus, Some(a));
        assert_eq!(t.edit(a).unwrap().value(), "v0");
        assert_eq!(undo(&mut t), Effect::default());
        for _ in 0..3 {
            assert!(t.perform(KvAction::Edit(b, Action::Redo), now).changed);
        }
        assert_eq!((t.rows().len(), t.rows()[0].key.value()), (3, "k1??"));
    }

    #[test]
    fn deleting_moves_focus_to_the_next_row_and_protects_the_last() {
        let mut t = table(2);
        let now = Instant::now();
        let first = cell(&t, 0, Column::Value);
        let second = cell(&t, 1, Column::Value);
        let delete = |cell: Cell| KvAction::Delete {
            row: cell.row,
            from: Some(cell),
        };
        assert_eq!(t.perform(delete(first), now).focus, Some(second));
        let last = cell(&t, 1, Column::Key);
        assert_eq!(t.perform(delete(last), now), Effect::default());
        assert_eq!(
            t.perform(KvAction::Toggle(last.row), now),
            Effect::default()
        );
        // With the mouse the focus does not move.
        let by_mouse = KvAction::Delete {
            row: second.row,
            from: None,
        };
        assert_eq!(
            t.perform(by_mouse, now),
            Effect {
                changed: true,
                focus: None
            }
        );
    }

    #[test]
    fn enter_goes_down_and_rows_move() {
        let mut t = table(3);
        let now = Instant::now();
        let a = cell(&t, 0, Column::Value);
        let b = cell(&t, 1, Column::Value);
        assert_eq!(t.perform(KvAction::NextRow(a), now).focus, Some(b));
        let last = cell(&t, 3, Column::Key);
        assert_eq!(t.perform(KvAction::NextRow(last), now).focus, None);
        assert!(
            t.perform(KvAction::MoveRow { from: a, up: false }, now)
                .changed
        );
        assert_eq!(t.index_of(a.row), Some(1));
        assert!(
            !t.perform(KvAction::MoveRow { from: b, up: true }, now)
                .changed
        );
        let third = cell(&t, 2, Column::Key);
        assert!(
            !t.perform(
                KvAction::MoveRow {
                    from: third,
                    up: false
                },
                now
            )
            .changed
        );
    }

    #[test]
    fn cursor_moves_are_not_undo_steps() {
        let mut t = table(1);
        let now = Instant::now();
        let a = cell(&t, 0, Column::Key);
        t.perform(KvAction::Edit(a, Action::Move(Motion::Start)), now);
        assert!(!t.perform(KvAction::Edit(a, Action::Undo), now).changed);
    }

    #[test]
    fn what_comes_from_elsewhere_is_not_undone() {
        let mut t = table(2);
        let now = Instant::now();
        let (first, second) = (t.rows()[0].id, t.rows()[1].id);
        let value = |row| Cell {
            row,
            column: Column::Value,
        };
        let key = |row| Cell {
            row,
            column: Column::Key,
        };
        type_in(&mut t, key(first), "!");
        t.load_text(second, Column::Value, "loaded");
        t.load_enabled(second, false);
        let made = t.load_row(true, "made", "there", "");
        t.perform(KvAction::Edit(key(first), Action::Undo), now);
        assert_eq!(t.edit(key(first)).unwrap().value(), "k0");
        assert_eq!(t.edit(value(second)).unwrap().value(), "loaded");
        assert!(!t.rows()[1].enabled);
        assert_eq!(t.rows()[2].id, made);
        assert!(t.rows()[3].is_blank());
        // Redo goes to the state after the typing, with the same news in it.
        t.perform(KvAction::Edit(key(first), Action::Redo), now);
        assert_eq!(t.edit(key(first)).unwrap().value(), "k0!");
        assert_eq!(t.edit(value(second)).unwrap().value(), "loaded");
        t.unload_row(second);
        t.perform(KvAction::Edit(key(first), Action::Undo), now);
        let left: Vec<_> = t.filled().map(|row| row.key.value().to_owned()).collect();
        assert_eq!(left, ["k0", "made"]);
    }

    #[test]
    fn a_text_that_the_user_changed_since_stays_in_the_undo_history() {
        let mut t = table(1);
        let now = Instant::now();
        let cell = cell(&t, 0, Column::Value);
        type_in(&mut t, cell, "x");
        // The text on the screen is replaced; the older one was another text.
        t.load_text(cell.row, Column::Value, "loaded");
        t.perform(KvAction::Edit(cell, Action::Undo), now);
        assert_eq!(t.edit(cell).unwrap().value(), "v0");
    }
}
