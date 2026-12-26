//! Environments, globals and single variables, as they are written in a file.
//!
//! [`VariableFile`] is a whole file, [`Variable`] one row of it or of a collection. Both keep
//! every member they do not know. [`replace_variables`] and [`merge_globals`] are the rules for a
//! name that exists already (data model section 7); they only compare rows and change nothing.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use api_core::json::{Object, Value};
pub use api_core::model::VariableDoc as Variable;

use crate::doc::{object, text};

/// What a file with variables is for. The name is the one in `_postman_variable_scope`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileScope {
    Environment,
    Globals,
}

impl FileScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Environment => "environment",
            Self::Globals => "globals",
        }
    }
}

/// The content of an environment or of the globals. In the document, `values` is an empty list
/// that marks the place of the rows, as in the tables of the store.
#[derive(Clone, PartialEq, Eq)]
pub struct VariableFile {
    scope: FileScope,
    doc: Object,
    rows: Vec<Variable>,
}

/// How many variables a file has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VariableCounts {
    pub total: usize,
    pub secret: usize,
    pub disabled: usize,
}

impl VariableFile {
    /// A new file without variables, as Postman writes it.
    pub fn new(scope: FileScope, id: &str, name: &str) -> Self {
        let doc = object([
            ("id", Value::string(id)),
            ("name", Value::string(name)),
            ("values", Value::Array(Vec::new())),
            ("_postman_variable_scope", Value::string(scope.as_str())),
        ]);
        let doc = match doc {
            Value::Object(doc) => doc,
            _ => Object::new(),
        };
        Self {
            scope,
            doc,
            rows: Vec::new(),
        }
    }

    /// Takes a document apart. An error is the path of the value that has the wrong form.
    pub(crate) fn read(scope: FileScope, mut doc: Object) -> Result<Self, String> {
        let Some(Value::Array(values)) = doc.get_mut("values") else {
            return Err("values".to_owned());
        };
        let mut rows = Vec::with_capacity(values.len());
        for (index, value) in std::mem::take(values).into_iter().enumerate() {
            rows.push(Variable::from_value(value).ok_or_else(|| format!("values[{index}]"))?);
        }
        Ok(Self { scope, doc, rows })
    }

    /// The opposite of [`Self::into_parts`]: puts the rows where the empty `values` marks the
    /// place.
    pub fn from_parts(scope: FileScope, doc: Object, rows: Vec<Variable>) -> Self {
        Self { scope, doc, rows }
    }

    /// The document with an empty `values`, and the rows.
    pub fn into_parts(self) -> (Object, Vec<Variable>) {
        (self.doc, self.rows)
    }

    /// The whole document again.
    pub fn into_value(self) -> Value {
        let mut doc = self.doc;
        let rows = self.rows.into_iter().map(Variable::into_value);
        doc.set("values", Value::Array(rows.collect()));
        Value::Object(doc)
    }

    pub fn scope(&self) -> FileScope {
        self.scope
    }

    /// The members around the rows: `id`, `name`, and the ones that are not known.
    pub fn doc(&self) -> &Object {
        &self.doc
    }

    /// Old files may have no name.
    pub fn name(&self) -> Option<Cow<'_, str>> {
        text(self.doc.get("name"))
    }

    pub fn set_name(&mut self, name: &str) {
        self.doc.set("name", Value::string(name));
    }

    pub fn rows(&self) -> &[Variable] {
        &self.rows
    }

    pub fn rows_mut(&mut self) -> &mut Vec<Variable> {
        &mut self.rows
    }

    pub fn counts(&self) -> VariableCounts {
        let count = |test: fn(&Variable) -> bool| self.rows.iter().filter(|row| test(row)).count();
        VariableCounts {
            total: self.rows.len(),
            secret: count(Variable::is_secret),
            disabled: count(|row| !row.is_enabled()),
        }
    }
}

impl fmt::Debug for VariableFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VariableFile")
            .field("scope", &self.scope)
            .field("name", &self.name())
            .field("rows", &self.rows.len())
            .finish_non_exhaustive()
    }
}

/// Whether a stored variable has something that only exists on this computer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Local {
    #[default]
    None,
    Value,
    /// A script removed the variable here.
    Unset,
}

/// A variable that is already in the application, as far as the rules need it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredVariable {
    pub key: Option<String>,
    pub enabled: bool,
    pub secret: bool,
    pub local: Local,
}

/// A variable of the file that is imported, as far as the rules need it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewVariable {
    pub key: Option<String>,
    pub enabled: bool,
    pub secret: bool,
}

impl From<&Variable> for NewVariable {
    fn from(row: &Variable) -> Self {
        Self {
            key: row.key().map(Cow::into_owned),
            enabled: row.is_enabled(),
            secret: row.is_secret(),
        }
    }
}

/// The result of [`replace_variables`]. All numbers are positions in the two lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Replacement {
    /// `(stored, new)`: what is local moves to the new variable.
    pub moves: Vec<(usize, usize)>,
    /// Stored variables with a local value and no new variable to take it. The summary names
    /// them.
    pub lost: Vec<usize>,
    /// New variables that have to become secret, because a stored one with this key is. Without
    /// this a value that was encrypted would end up as plain text.
    pub secret: Vec<usize>,
}

/// "Replace existing" for a collection or an environment, and "Replace" for the globals.
///
/// Rows with the same key are paired: first the ones that count (the last one that is on), then
/// the others from the end.
pub fn replace_variables(stored: &[StoredVariable], new: &[NewVariable]) -> Replacement {
    let pairs = Pairs::new(stored, new);
    let mut partner = vec![None; stored.len()];
    for &(old, new) in &pairs.list {
        partner[old] = Some(new);
    }
    let mut out = Replacement {
        secret: pairs.secret,
        ..Replacement::default()
    };
    for (index, variable) in stored.iter().enumerate() {
        match (variable.local, partner[index]) {
            (Local::Value | Local::Unset, Some(new)) => out.moves.push((index, new)),
            (Local::Value, None) => out.lost.push(index),
            _ => {}
        }
    }
    out
}

/// The result of [`merge_globals`]. All numbers are positions in the two lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Merge {
    /// `(stored, new)`: the stored row gets the content of the new one and keeps its local value
    /// and its position.
    pub updates: Vec<(usize, usize)>,
    /// Rows of the file that are added at the end.
    pub additions: Vec<usize>,
    /// Rows of the file that have to become secret, because a stored one with this key is.
    pub secret: Vec<usize>,
}

/// "Merge" for the globals: by key. Stored variables that are not in the file stay as they are.
pub fn merge_globals(stored: &[StoredVariable], new: &[NewVariable]) -> Merge {
    let pairs = Pairs::new(stored, new);
    let mut taken = vec![false; new.len()];
    for &(_, new) in &pairs.list {
        taken[new] = true;
    }
    let mut updates = pairs.list;
    updates.sort_unstable();
    Merge {
        updates,
        additions: (0..new.len()).filter(|&index| !taken[index]).collect(),
        secret: pairs.secret,
    }
}

struct Pairs {
    /// `(stored, new)`
    list: Vec<(usize, usize)>,
    secret: Vec<usize>,
}

impl Pairs {
    fn new(stored: &[StoredVariable], new: &[NewVariable]) -> Self {
        let old_rows = by_key(stored.iter().map(|row| (row.key.as_deref(), row.enabled)));
        let new_rows = by_key(new.iter().map(|row| (row.key.as_deref(), row.enabled)));
        let mut list = Vec::new();
        let mut secret = Vec::new();
        for (key, new_rows) in &new_rows {
            let Some(old_rows) = old_rows.get(key) else {
                continue;
            };
            list.extend(old_rows.iter().copied().zip(new_rows.iter().copied()));
            if old_rows.iter().any(|&index| stored[index].secret) {
                secret.extend(new_rows.iter().filter(|&&index| !new[index].secret));
            }
        }
        secret.sort_unstable();
        Self { list, secret }
    }
}

/// The rows of each key: first the one that counts, then the others from the end. Rows without a
/// key have nothing to compare.
fn by_key<'a>(rows: impl Iterator<Item = (Option<&'a str>, bool)>) -> HashMap<&'a str, Vec<usize>> {
    let mut lists: HashMap<&str, (Option<usize>, Vec<usize>)> = HashMap::new();
    for (index, (key, enabled)) in rows.enumerate() {
        let Some(key) = key else { continue };
        let (winner, all) = lists.entry(key).or_default();
        all.push(index);
        if enabled {
            *winner = Some(index);
        }
    }
    let order = |(winner, all): (Option<usize>, Vec<usize>)| {
        let others = all.into_iter().rev().filter(|&index| Some(index) != winner);
        winner.into_iter().chain(others).collect()
    };
    lists
        .into_iter()
        .map(|(key, rows)| (key, order(rows)))
        .collect()
}
