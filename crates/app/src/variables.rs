//! What the app knows about variables: the tables of the globals, of the active environment
//! and of the collections on the screen, and what a `{{name}}` in a field refers to.
//!
//! The store is the truth. A change shows here at once and goes to the store right away;
//! while one is on its way, the next ones wait together, so fast typing costs few writes.
//! [`Book::flush`] sends what waits: before a send, so that it uses the newest values, and at
//! a quit.
//!
//! A secret is never read by itself. Its value is here only after the user asked to see it
//! ([`Book::open`]) or typed it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use api_core::error::AppError;
use api_core::vars::{Resolver, Scope, Scopes, State, Variable};
use api_store::{
    LocalValue, StoreEvent, StoreHandle, VariableEdit, VariableOwner, VariableRow, VariableValue,
};
use api_ui_kit::widget::field::VarStatus;
use iced::Task;

use crate::effect::{Effect, Step};
use crate::jobs::Jobs;
use crate::private::Hidden;
use crate::store::{self, Bridge};

#[derive(Debug, Clone)]
pub enum Msg {
    Read(
        VariableOwner,
        u64,
        Result<Hidden<Vec<VariableRow>>, AppError>,
    ),
    /// The answer to changes, with those changes.
    Changed(
        VariableOwner,
        Vec<VariableEdit>,
        Result<Hidden<Vec<VariableRow>>, AppError>,
    ),
    /// The value of the secret with this id.
    Opened(String, Result<Hidden<String>, AppError>),
}

#[derive(Default)]
struct Table {
    rows: Vec<VariableRow>,
    is_read: bool,
    /// It could not be read: it is not asked for again before something changes.
    failed: bool,
    /// The store has news that are not here yet.
    stale: bool,
    /// Changes that were not sent yet, in their order.
    waiting: Vec<VariableEdit>,
    /// Changes that are on their way to the store.
    sending: usize,
}

impl Table {
    /// The rows on the screen are ahead of the store.
    fn is_ahead(&self) -> bool {
        self.sending > 0 || !self.waiting.is_empty()
    }
}

/// Shows a change before the store has answered.
fn apply(rows: &mut Vec<VariableRow>, edit: &VariableEdit) {
    if let VariableEdit::Add {
        id,
        key,
        value,
        secret,
    } = edit
    {
        rows.push(VariableRow {
            id: id.clone(),
            key: key.clone(),
            enabled: true,
            secret: *secret,
            description: String::new(),
            shared: None,
            local: LocalValue::Value(VariableValue::Text(value.clone())),
            from_script: false,
        });
        return;
    }
    let Some(at) = rows.iter().position(|row| row.id == edit.id()) else {
        // `PutBack` brings the row with the answer.
        return;
    };
    let row = &mut rows[at];
    match edit {
        VariableEdit::Key { key, .. } => row.key.clone_from(key),
        VariableEdit::Enabled { on, .. } => row.enabled = *on,
        VariableEdit::Value { value, .. } => {
            row.local = LocalValue::Value(VariableValue::Text(value.clone()));
        }
        VariableEdit::Reset { .. } => row.local = LocalValue::None,
        VariableEdit::Share { .. } => {
            if let LocalValue::Value(value) = std::mem::replace(&mut row.local, LocalValue::None) {
                row.shared = Some(value);
            }
        }
        VariableEdit::Secret { on, .. } => row.secret = *on,
        VariableEdit::Description { text, .. } => row.description.clone_from(text),
        VariableEdit::Remove { .. } => {
            rows.remove(at);
        }
        VariableEdit::Add { .. } | VariableEdit::PutBack { .. } => {}
    }
}

/// Adds a change to those that wait. Typing gives one change for every letter: only the last
/// one counts, unless something else happened to the row in between.
fn queue(waiting: &mut Vec<VariableEdit>, edit: VariableEdit) {
    let last = waiting
        .iter_mut()
        .rev()
        .find(|waits| waits.id() == edit.id());
    let same_kind = |old: &VariableEdit| {
        matches!(
            (old, &edit),
            (VariableEdit::Key { .. }, VariableEdit::Key { .. })
                | (VariableEdit::Value { .. }, VariableEdit::Value { .. })
                | (VariableEdit::Enabled { .. }, VariableEdit::Enabled { .. })
                | (
                    VariableEdit::Description { .. },
                    VariableEdit::Description { .. }
                )
        )
    };
    match last {
        Some(old) if same_kind(old) => *old = edit,
        _ => waiting.push(edit),
    }
}

/// The variables of the workspace, as far as something on the screen needs them.
#[derive(Default)]
pub struct Book {
    tables: HashMap<VariableOwner, Table>,
    reads: Jobs<VariableOwner>,
    /// Secrets whose value was asked for or typed, by the id of the secret.
    opened: HashMap<String, Hidden<String>>,
    /// Secrets that could not be read, with the reason.
    closed: HashMap<String, String>,
    /// Counts the changes, so that others can tell whether they are up to date.
    version: u64,
    resolvers: RefCell<HashMap<Reach, Arc<Resolver>>>,
}

/// Which tables a page can use beside the globals.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Reach {
    pub environment: Option<String>,
    pub collection: Option<String>,
    pub globals: String,
}

impl Reach {
    pub fn owner(&self, scope: Scope) -> Option<VariableOwner> {
        match scope {
            Scope::Environment => self.environment.clone().map(VariableOwner::Environment),
            Scope::Collection => self.collection.clone().map(VariableOwner::Collection),
            Scope::Globals => Some(VariableOwner::Environment(self.globals.clone())),
            Scope::Local | Scope::Data | Scope::Dynamic => None,
        }
    }

    fn owners(&self) -> impl Iterator<Item = VariableOwner> + '_ {
        [Scope::Environment, Scope::Collection, Scope::Globals]
            .into_iter()
            .filter_map(|scope| self.owner(scope))
    }
}

/// What a field shows for a variable.
pub fn status(state: &State) -> VarStatus {
    match state {
        State::Found { .. } | State::Dynamic => VarStatus::Found,
        State::Missing => VarStatus::Missing,
        State::Circular { .. } => VarStatus::Cycle,
    }
}

/// How the text of a field finds the look of its variables.
pub fn judge(resolver: &Arc<Resolver>) -> impl Fn(&str) -> VarStatus + Clone + use<> {
    let resolver = resolver.clone();
    move |name| status(&resolver.state_of(name))
}

impl Book {
    /// Grows with every change of what is here.
    pub fn version(&self) -> u64 {
        self.version
    }

    fn changed(&mut self) {
        self.version += 1;
        self.resolvers.borrow_mut().clear();
    }

    /// The rows of a table. `None` until they were read.
    pub fn rows(&self, owner: &VariableOwner) -> Option<&[VariableRow]> {
        let table = self.tables.get(owner).filter(|table| table.is_read)?;
        Some(&table.rows)
    }

    pub fn row(&self, owner: &VariableOwner, id: &str) -> Option<&VariableRow> {
        self.rows(owner)?.iter().find(|row| row.id == id)
    }

    /// The text of a value. `None` for a secret that was not opened.
    pub fn text<'a>(&'a self, value: &'a VariableValue) -> Option<&'a str> {
        match value {
            VariableValue::Text(text) => Some(text),
            VariableValue::Secret(id) => self.opened.get(id).map(|text| text.as_str()),
        }
    }

    /// Why this secret cannot be shown.
    pub fn why_closed(&self, value: &VariableValue) -> Option<&str> {
        match value {
            VariableValue::Secret(id) => self.closed.get(id).map(String::as_str),
            VariableValue::Text(_) => None,
        }
    }

    /// Finds variables for a page. The tables that are not read yet count as empty, see
    /// [`Self::is_ready`].
    pub fn resolver(&self, reach: &Reach) -> Arc<Resolver> {
        if let Some(resolver) = self.resolvers.borrow().get(reach) {
            return resolver.clone();
        }
        let table = |scope| -> Arc<[Variable]> {
            let Some(rows) = reach.owner(scope).and_then(|owner| {
                let table = self.tables.get(&owner)?;
                Some(&table.rows)
            }) else {
                return Arc::default();
            };
            rows.iter().map(|row| self.variable(row)).collect()
        };
        let resolver = Arc::new(Resolver::new(Scopes {
            environment: table(Scope::Environment),
            collection: table(Scope::Collection),
            globals: table(Scope::Globals),
            ..Scopes::default()
        }));
        self.resolvers
            .borrow_mut()
            .insert(reach.clone(), resolver.clone());
        resolver
    }

    /// A row as a send would use it. The place in the table stays the same, so a row without
    /// a value is there, but switched off.
    fn variable(&self, row: &VariableRow) -> Variable {
        let value = row.value();
        Variable {
            key: row.key.clone(),
            enabled: row.enabled && value.is_some() && !row.key.is_empty(),
            secret: row.secret,
            locked: value.is_some_and(|value| self.why_closed(value).is_some()),
            value: value
                .and_then(|value| self.text(value))
                .unwrap_or_default()
                .to_owned(),
        }
    }

    /// Every table that the page can use was read. Before that, a variable must not look
    /// missing.
    pub fn is_ready(&self, reach: &Reach) -> bool {
        reach
            .owners()
            .all(|owner| self.tables.get(&owner).is_some_and(|table| table.is_read))
    }

    // ---- reading ----

    /// Something on the screen needs these tables.
    pub fn want(
        &mut self,
        owners: impl IntoIterator<Item = VariableOwner>,
        store: &Bridge,
    ) -> Task<Msg> {
        let mut tasks = Vec::new();
        for owner in owners {
            let table = self.tables.entry(owner.clone()).or_default();
            if !table.is_read && !table.failed && !self.reads.is_running(&owner) {
                tasks.push(self.read(owner, store));
            }
        }
        Task::batch(tasks)
    }

    pub fn want_reach(&mut self, reach: &Reach, store: &Bridge) -> Task<Msg> {
        self.want(reach.owners().collect::<Vec<_>>(), store)
    }

    fn read(&mut self, owner: VariableOwner, store: &Bridge) -> Task<Msg> {
        if let Some(table) = self.tables.get_mut(&owner) {
            table.stale = false;
            table.failed = false;
        }
        let number = self.reads.start(owner.clone());
        store::ask(store.handle().variables(owner.clone()), move |answer| {
            Msg::Read(owner, number, answer.map(Hidden))
        })
    }

    pub fn on_event(&mut self, event: &StoreEvent, store: &Bridge) -> Task<Msg> {
        match event {
            StoreEvent::VariablesChanged { owner } => self.is_behind(owner, store),
            // What was open can be unreadable now, and what was closed can be read.
            StoreEvent::SecretsChanged(_) => {
                self.opened.clear();
                self.closed.clear();
                self.changed();
                Task::none()
            }
            // A table that was gone may be back.
            StoreEvent::Restored { .. } | StoreEvent::EnvironmentsChanged { .. } => {
                self.try_again();
                Task::none()
            }
            // An answer that was on its way may never come.
            StoreEvent::Restarted => {
                let owners: Vec<_> = self.tables.keys().cloned().collect();
                for table in self.tables.values_mut() {
                    table.sending = 0;
                }
                let reads = owners
                    .into_iter()
                    .map(|owner| self.is_behind(&owner, store));
                Task::batch(reads.collect::<Vec<_>>())
            }
            _ => Task::none(),
        }
    }

    /// Tables that could not be read are asked for again when something needs them.
    pub fn try_again(&mut self) {
        for table in self.tables.values_mut() {
            table.failed = false;
        }
    }

    /// The store has this table as it is here, and nothing newer.
    pub fn is_settled(&self, owner: &VariableOwner) -> bool {
        let table = self.tables.get(owner);
        table.is_some_and(|table| table.is_read && !table.stale && !table.is_ahead())
            && !self.reads.is_running(owner)
    }

    /// Changes wait here that the store did not get or did not take.
    pub fn has_waiting(&self) -> bool {
        self.tables.values().any(|table| !table.waiting.is_empty())
    }

    /// The table in the store is another one than here. It is read once the changes from
    /// here are through.
    fn is_behind(&mut self, owner: &VariableOwner, store: &Bridge) -> Task<Msg> {
        let Some(table) = self.tables.get_mut(owner) else {
            return Task::none();
        };
        if table.is_ahead() {
            table.stale = true;
            return Task::none();
        }
        self.read(owner.clone(), store)
    }

    // ---- changing ----

    /// Changes rows: here at once, then in the store.
    pub fn change(
        &mut self,
        owner: &VariableOwner,
        edits: Vec<VariableEdit>,
        store: &Bridge,
    ) -> Task<Msg> {
        if edits.is_empty() {
            return Task::none();
        }
        let table = self.tables.entry(owner.clone()).or_default();
        for edit in edits {
            apply(&mut table.rows, &edit);
            queue(&mut table.waiting, edit);
        }
        self.changed();
        self.send(owner, store.handle(), false)
    }

    /// Sends what waits, unless something is on its way. `now` does not wait for that.
    fn send(&mut self, owner: &VariableOwner, store: &StoreHandle, now: bool) -> Task<Msg> {
        let Some(table) = self.tables.get_mut(owner) else {
            return Task::none();
        };
        if table.waiting.is_empty() || (table.sending > 0 && !now) {
            return Task::none();
        }
        table.sending += 1;
        let edits = std::mem::take(&mut table.waiting);
        let owner = owner.clone();
        store::ask(
            store.change_variables(owner.clone(), edits.clone()),
            move |answer| Msg::Changed(owner, edits, answer.map(Hidden)),
        )
    }

    /// Hands everything that waits to the store now. The store works in the order of its
    /// calls, so whatever is asked after this finds the changes there.
    pub fn flush(&mut self, store: &Bridge) -> Task<Msg> {
        let owners: Vec<_> = self.tables.keys().cloned().collect();
        let sent = owners
            .into_iter()
            .map(|owner| self.send(&owner, store.handle(), true));
        Task::batch(sent.collect::<Vec<_>>())
    }

    /// Asks for the value of a secret, to show it.
    pub fn open(&mut self, value: &VariableValue, store: &Bridge) -> Task<Msg> {
        let VariableValue::Secret(id) = value else {
            return Task::none();
        };
        if self.opened.contains_key(id) {
            return Task::none();
        }
        let secret = id.clone();
        let opened = store.handle().open_secret(id.clone());
        store::ask(opened, move |answer| {
            Msg::Opened(secret, answer.map(|text| Hidden(text.as_str().to_owned())))
        })
    }

    /// Takes the rows that the store has now. What was typed or opened stays readable under
    /// the new ids of the secrets.
    fn take(&mut self, owner: &VariableOwner, answered: Vec<VariableRow>) {
        let Some(table) = self.tables.get_mut(owner) else {
            return;
        };
        for new in answered {
            // Something newer waits for this row: it stays as the user sees it.
            if table.waiting.iter().any(|edit| edit.id() == new.id) {
                continue;
            }
            let Some(old) = table.rows.iter_mut().find(|row| row.id == new.id) else {
                // The row of a `PutBack` comes to its place with the next reading.
                table.stale = true;
                continue;
            };
            let local = |row: &VariableRow| match &row.local {
                LocalValue::Value(value) => Some(value.clone()),
                _ => None,
            };
            for (old, new) in [
                (old.shared.clone(), new.shared.clone()),
                (local(old), local(&new)),
            ] {
                if let (Some(VariableValue::Text(text)), Some(VariableValue::Secret(id))) =
                    (old, new)
                {
                    self.opened.insert(id, Hidden(text));
                }
            }
            *old = new;
        }
        self.changed();
    }
}

pub fn update(book: &mut Book, msg: Msg, store: &Bridge) -> Step<Msg> {
    match msg {
        Msg::Read(owner, number, answer) => {
            if !book.reads.finish(&owner, number) {
                return Step::none();
            }
            let Some(table) = book.tables.get_mut(&owner) else {
                return Step::none();
            };
            match answer {
                // The answer is older than what the user did since.
                Ok(_) if table.is_ahead() && table.is_read => {
                    table.stale = true;
                    Step::none()
                }
                Ok(rows) => {
                    let mut rows = rows.into_inner();
                    for edit in &table.waiting {
                        apply(&mut rows, edit);
                    }
                    let same = table.is_read && table.rows == rows;
                    table.rows = rows;
                    table.is_read = true;
                    if !same {
                        book.changed();
                    }
                    Step::none()
                }
                // The collection or environment is gone, and its page goes as well.
                Err(error) => {
                    let is_gone = error.code.as_str() == "store.not_found";
                    if is_gone {
                        *table = Table::default();
                    }
                    table.failed = true;
                    if is_gone {
                        book.changed();
                        return Step::none();
                    }
                    Step::effect(Effect::Failed(error))
                }
            }
        }
        Msg::Changed(owner, edits, answer) => {
            let Some(table) = book.tables.get_mut(&owner) else {
                return Step::none();
            };
            table.sending = table.sending.saturating_sub(1);
            let mut step = Step::none();
            match answer {
                Ok(rows) => {
                    book.take(&owner, rows.into_inner());
                    step = step.and(book.send(&owner, store.handle(), false));
                }
                Err(error) => {
                    // Storage is in trouble: what was typed is kept for the next try, which
                    // the user starts, see `flush`. Any other refusal is final.
                    if store::is_storage(&error) {
                        let newer = std::mem::replace(&mut table.waiting, edits);
                        for edit in newer {
                            queue(&mut table.waiting, edit);
                        }
                    } else {
                        table.waiting.clear();
                        table.stale = true;
                    }
                    step = step.with(Effect::Failed(error));
                }
            }
            let behind = book.tables.get(&owner);
            if behind.is_some_and(|table| table.stale && !table.is_ahead()) {
                step = step.and(book.read(owner, store));
            }
            step
        }
        Msg::Opened(id, answer) => {
            match answer {
                Ok(text) => {
                    book.closed.remove(&id);
                    book.opened.insert(id, text);
                }
                Err(error) => {
                    book.closed.insert(id, error.message);
                }
            }
            book.changed();
            Step::none()
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn value(id: &str, value: &str) -> VariableEdit {
        VariableEdit::Value {
            id: id.to_owned(),
            value: value.to_owned(),
        }
    }

    #[test]
    fn typing_waits_as_one_change() {
        let mut waiting = Vec::new();
        for text in ["h", "ht", "htt"] {
            queue(&mut waiting, value("a", text));
        }
        queue(&mut waiting, value("b", "x"));
        queue(&mut waiting, value("a", "http"));
        assert_eq!(waiting, [value("a", "http"), value("b", "x")]);
        // Something else happened to the row in between: the order counts.
        let share = VariableEdit::Share { id: "a".to_owned() };
        queue(&mut waiting, share.clone());
        queue(&mut waiting, value("a", "new"));
        assert_eq!(
            waiting,
            [
                value("a", "http"),
                value("b", "x"),
                share,
                value("a", "new")
            ]
        );
    }

    #[test]
    fn a_change_shows_before_the_store_has_answered() {
        let mut rows = Vec::new();
        let add = VariableEdit::Add {
            id: "a".to_owned(),
            key: "base".to_owned(),
            value: "one".to_owned(),
            secret: false,
        };
        apply(&mut rows, &add);
        apply(&mut rows, &value("a", "two"));
        apply(&mut rows, &VariableEdit::Share { id: "a".to_owned() });
        assert!(rows[0].is_shared());
        assert_eq!(rows[0].shared, Some(VariableValue::Text("two".to_owned())));
        apply(&mut rows, &value("a", "mine"));
        assert!(!rows[0].is_shared());
        apply(&mut rows, &VariableEdit::Reset { id: "a".to_owned() });
        assert_eq!(rows[0].value(), rows[0].shared.as_ref());
        // Nobody knows this row any more.
        apply(&mut rows, &value("gone", "x"));
        apply(&mut rows, &VariableEdit::Remove { id: "a".to_owned() });
        assert!(rows.is_empty());
    }

    fn row(key: &str, text: &str) -> VariableRow {
        VariableRow {
            id: format!("id-{key}"),
            key: key.to_owned(),
            enabled: true,
            secret: false,
            description: String::new(),
            shared: Some(VariableValue::Text(text.to_owned())),
            local: LocalValue::None,
            from_script: false,
        }
    }

    #[test]
    fn the_nearest_table_wins_and_a_row_without_a_value_does_not_count() {
        let mut book = Book::default();
        let reach = Reach {
            environment: Some("e".to_owned()),
            collection: Some("c".to_owned()),
            globals: "g".to_owned(),
        };
        assert!(!book.is_ready(&reach));
        let mut put = |scope, rows: Vec<VariableRow>| {
            let table = Table {
                rows,
                is_read: true,
                ..Table::default()
            };
            book.tables.insert(reach.owner(scope).unwrap(), table);
        };
        put(Scope::Globals, vec![row("a", "g"), row("b", "g")]);
        put(
            Scope::Collection,
            vec![row("a", "{{loop}}"), row("loop", "{{a}}")],
        );
        let mut unset = row("a", "e");
        unset.local = LocalValue::Unset;
        put(Scope::Environment, vec![unset, row("e", "e")]);
        assert!(book.is_ready(&reach));
        let resolver = book.resolver(&reach);
        let judge = judge(&resolver);
        assert_eq!(judge("a"), VarStatus::Cycle);
        assert_eq!(judge("b"), VarStatus::Found);
        assert_eq!(judge("$guid"), VarStatus::Found);
        assert_eq!(judge("none"), VarStatus::Missing);
        // The place in the table is the place of the row.
        assert!(matches!(
            resolver.state_of("e"),
            State::Found {
                scope: Scope::Environment,
                row: 1,
                ..
            }
        ));
        // The same page gets the same one, until something changes.
        assert!(Arc::ptr_eq(&resolver, &book.resolver(&reach)));
        book.changed();
        assert!(!Arc::ptr_eq(&resolver, &book.resolver(&reach)));
    }
}
