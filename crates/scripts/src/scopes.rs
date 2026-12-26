//! Variables as scripts see them, and the changes that scripts make (data model section 6.3).

use crate::wire::{push_member, push_text};
use api_core::json::{self, ParseOptions, Value};
use api_core::model::fill_text;
use api_core::vars;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// Deeper values are shown as they are written.
const MAX_DEPTH: usize = 200;

/// The value of a variable: any JSON value, kept as its text. That is the form of the column
/// `variable.local_value`, and it is small. Cheap to clone.
#[derive(Clone, PartialEq, Eq)]
pub struct VariableValue(Arc<str>);

impl VariableValue {
    pub fn string(text: &str) -> Self {
        let mut json = String::with_capacity(text.len() + 2);
        push_text(&mut json, text);
        Self(json.into())
    }

    /// `None` when `text` is not JSON.
    pub fn from_json(text: &str) -> Option<Self> {
        parse(text).map(|_| Self(text.into()))
    }

    /// The caller has written `text` itself from checked parts.
    pub(crate) fn trusted_json(text: String) -> Self {
        Self(text.into())
    }

    pub fn json(&self) -> &str {
        &self.0
    }

    /// What `{{name}}` is replaced with: `String(value)` of JavaScript.
    pub fn text(&self) -> String {
        parse(&self.0).map_or_else(|| self.0.to_string(), |value| fill_text(&value))
    }
}

/// Without the value.
impl fmt::Debug for VariableValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{} bytes>", self.0.len())
    }
}

fn parse(text: &str) -> Option<Value> {
    let options = ParseOptions {
        max_depth: MAX_DEPTH,
        ..ParseOptions::default()
    };
    json::parse_with(text, options).ok()
}

/// Every text and number in a value.
fn texts(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Null | Value::Bool(_) => {}
        Value::Array(items) => items.iter().for_each(|item| texts(item, out)),
        Value::Object(members) => members.iter().for_each(|(_, value)| texts(value, out)),
        Value::String(_) | Value::Number(_) => out.push(fill_text(value)),
    }
}

/// The parts of a secret value that must not be shown in the Console. A list or an object is
/// shown in parts, so each of them counts.
pub(crate) fn secret_texts(json: &str) -> Vec<String> {
    let mut out = Vec::new();
    match parse(json) {
        Some(value) => texts(&value, &mut out),
        None => out.push(json.to_owned()),
    }
    out.retain(|text| !text.is_empty());
    out
}

/// One row of a variable table with its effective value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptVariable {
    pub key: String,
    pub value: VariableValue,
    pub enabled: bool,
    pub secret: bool,
    /// The value is stored but can't be read now. Scripts see it as it is here, and a request
    /// that uses `{{name}}` is not sent. A script can give it a new value.
    pub locked: bool,
}

/// An environment, the variables of a collection, or the globals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VariableTable {
    pub id: String,
    /// `pm.environment.name` in scripts.
    pub name: String,
    pub rows: Vec<ScriptVariable>,
}

/// Every variable that the scripts of one send can use.
#[derive(Clone, Debug, Default)]
pub struct ScriptScopes {
    /// `None`: no environment is selected.
    pub environment: Option<VariableTable>,
    /// `None`: a draft that belongs to no collection.
    pub collection: Option<VariableTable>,
    pub globals: VariableTable,
    /// Values that `pm.variables.set` made. They last for this send only.
    pub(crate) local: Vec<ScriptVariable>,
}

/// Where a script changed a variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VariableScope {
    Environment,
    Collection,
    Globals,
}

/// One change to write to the database, by the rules of data model section 6.3.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariableChange {
    pub scope: VariableScope,
    pub key: Arc<str>,
    pub action: VariableAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VariableAction {
    /// The new local value of the last enabled row with this name. When there is none, a new row
    /// that is marked as made by a script.
    Set {
        value: VariableValue,
        /// `Some(true)`: mark the row as secret and encrypt the value. `Some(false)`: the script
        /// said that it is not secret. `None`: leave the mark alone.
        secret: Option<bool>,
    },
    /// Every enabled row with this name counts as unset on this computer. A row that a script
    /// made and that has no shared value is deleted.
    Unset,
}

/// A change as the sandbox reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mutation {
    pub key: Arc<str>,
    pub action: VariableAction,
}

/// The changes of one script.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mutations {
    pub local: Vec<Mutation>,
    pub environment: Vec<Mutation>,
    pub collection: Vec<Mutation>,
    pub globals: Vec<Mutation>,
}

/// Takes over changes in their order. One pass over the rows, because both can be ten thousand.
fn apply(rows: &mut Vec<ScriptVariable>, changes: &[Mutation]) {
    if changes.is_empty() {
        return;
    }
    // Where the enabled rows of each name are.
    let mut places: HashMap<Arc<str>, Vec<usize>> = HashMap::new();
    for (i, row) in rows.iter().enumerate().filter(|(_, row)| row.enabled) {
        places.entry(row.key.as_str().into()).or_default().push(i);
    }
    let mut unset = vec![false; rows.len()];
    for change in changes {
        let found = places.get(&change.key).and_then(|places| places.last());
        match (&change.action, found) {
            (VariableAction::Set { value, secret }, Some(last)) => {
                let row = &mut rows[*last];
                row.value = value.clone();
                row.secret = secret.unwrap_or(row.secret);
                row.locked = false;
            }
            (VariableAction::Set { value, secret }, None) => {
                places.insert(change.key.clone(), vec![rows.len()]);
                unset.push(false);
                rows.push(ScriptVariable {
                    key: change.key.to_string(),
                    value: value.clone(),
                    enabled: true,
                    secret: secret.unwrap_or(false),
                    locked: false,
                });
            }
            (VariableAction::Unset, _) => {
                for i in places.remove(&change.key).unwrap_or_default() {
                    unset[i] = true;
                }
            }
        }
    }
    let mut unset = unset.into_iter();
    rows.retain(|_| !unset.next().unwrap_or(false));
}

/// The scope as the SDK of Postman reads it.
fn push_scope(
    out: &mut String,
    name: &str,
    table: Option<&VariableTable>,
    rows: &[ScriptVariable],
) {
    push_member(out, name);
    out.push('{');
    if let Some(table) = table {
        push_member(out, "id");
        push_text(out, &table.id);
        push_member(out, "name");
        push_text(out, &table.name);
    }
    push_member(out, "values");
    out.push('[');
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('{');
        push_member(out, "key");
        push_text(out, &row.key);
        push_member(out, "value");
        out.push_str(row.value.json());
        if row.secret {
            out.push_str(r#","secret":true"#);
        }
        if !row.enabled {
            out.push_str(r#","disabled":true"#);
        }
        out.push('}');
    }
    out.push_str("]}");
}

impl ScriptScopes {
    /// `environment` is `None` when none is selected, `collection` for a draft without one.
    pub fn new(
        environment: Option<VariableTable>,
        collection: Option<VariableTable>,
        globals: VariableTable,
    ) -> Self {
        Self {
            environment,
            collection,
            globals,
            local: Vec::new(),
        }
    }

    /// Every value is a text here, as it is in `api_core`.
    pub fn from_texts(scopes: &vars::Scopes) -> Self {
        let rows = |rows: &[vars::Variable]| -> Vec<ScriptVariable> {
            let row = |v: &vars::Variable| ScriptVariable {
                key: v.key.clone(),
                value: VariableValue::string(&v.value),
                enabled: v.enabled,
                secret: v.secret,
                locked: v.locked,
            };
            rows.iter().map(row).collect()
        };
        let table = |values: &[vars::Variable]| VariableTable {
            rows: rows(values),
            ..VariableTable::default()
        };
        Self {
            environment: Some(table(&scopes.environment)),
            collection: Some(table(&scopes.collection)),
            globals: table(&scopes.globals),
            local: rows(&scopes.local),
        }
    }

    /// The variables for `{{name}}` in the request.
    pub fn to_vars(&self) -> vars::Scopes {
        let rows = |rows: &[ScriptVariable]| -> Arc<[vars::Variable]> {
            let row = |v: &ScriptVariable| vars::Variable {
                key: v.key.clone(),
                value: v.value.text(),
                enabled: v.enabled,
                secret: v.secret,
                locked: v.locked,
            };
            rows.iter().map(row).collect()
        };
        let table = |table: &Option<VariableTable>| rows(table.as_ref().map_or(&[], |t| &t.rows));
        vars::Scopes {
            local: rows(&self.local),
            data: Arc::default(),
            environment: table(&self.environment),
            collection: table(&self.collection),
            globals: rows(&self.globals.rows),
        }
    }

    fn all_rows(&self) -> impl Iterator<Item = &ScriptVariable> {
        let environment = self.environment.iter().flat_map(|t| &t.rows);
        let collection = self.collection.iter().flat_map(|t| &t.rows);
        let own = self.local.iter().chain(&self.globals.rows);
        own.chain(environment).chain(collection)
    }

    /// The texts that must not be shown in the Console.
    pub(crate) fn secrets(&self) -> Vec<String> {
        let rows = self.all_rows().filter(|row| row.secret);
        rows.flat_map(|row| secret_texts(&row.value.0)).collect()
    }

    pub(crate) fn push_json(&self, out: &mut String) {
        let mut push = |name: &str, table: Option<&VariableTable>| {
            let rows = table.map_or(&[][..], |table| &table.rows);
            push_scope(out, name, table, rows);
        };
        push("environment", self.environment.as_ref());
        push("collectionVariables", self.collection.as_ref());
        push("globals", Some(&self.globals));
        push_scope(out, "_variables", None, &self.local);
        out.push_str(r#","data":{}"#);
    }

    /// Takes over what a script changed, for the rest of this send. Returns the changes that also
    /// belong into the database: those of tables that exist.
    pub(crate) fn apply(&mut self, changes: Mutations) -> Vec<VariableChange> {
        apply(&mut self.local, &changes.local);
        let mut stored = Vec::new();
        let mut table =
            |table: &mut VariableTable, scope: Option<VariableScope>, list: Vec<Mutation>| {
                apply(&mut table.rows, &list);
                if let Some(scope) = scope {
                    stored.extend(list.into_iter().map(|change| VariableChange {
                        scope,
                        key: change.key,
                        action: change.action,
                    }));
                }
            };
        for (own, scope, list) in [
            (
                &mut self.environment,
                VariableScope::Environment,
                changes.environment,
            ),
            (
                &mut self.collection,
                VariableScope::Collection,
                changes.collection,
            ),
        ] {
            if !list.is_empty() {
                let scope = own.is_some().then_some(scope);
                table(own.get_or_insert_default(), scope, list);
            }
        }
        table(
            &mut self.globals,
            Some(VariableScope::Globals),
            changes.globals,
        );
        stored
    }
}

/// The changes of a whole send: for each variable only the last one, because it replaces all
/// that came before.
#[derive(Default)]
pub(crate) struct ChangeList {
    list: Vec<VariableChange>,
    places: HashMap<(VariableScope, Arc<str>), usize>,
}

impl ChangeList {
    pub fn add(&mut self, change: VariableChange) {
        let place = (change.scope, change.key.clone());
        match self.places.get(&place) {
            Some(at) => {
                // `set` with `secret: true` and later without it: the mark stays.
                let old = std::mem::replace(&mut self.list[*at], change);
                if let VariableAction::Set {
                    secret: Some(old), ..
                } = old.action
                    && let VariableAction::Set { secret, .. } = &mut self.list[*at].action
                {
                    secret.get_or_insert(old);
                }
            }
            None => {
                self.places.insert(place, self.list.len());
                self.list.push(change);
            }
        }
    }

    pub fn into_list(self) -> Vec<VariableChange> {
        self.list
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn row(key: &str, json: &str, enabled: bool) -> ScriptVariable {
        ScriptVariable {
            key: key.into(),
            value: VariableValue::from_json(json).unwrap(),
            enabled,
            secret: false,
            locked: false,
        }
    }

    fn set(key: &str, json: &str) -> Mutation {
        Mutation {
            key: key.into(),
            action: VariableAction::Set {
                value: VariableValue::from_json(json).unwrap(),
                secret: None,
            },
        }
    }

    fn unset(key: &str) -> Mutation {
        Mutation {
            key: key.into(),
            action: VariableAction::Unset,
        }
    }

    #[test]
    fn values_become_text_as_in_javascript() {
        // Each result comes from `new VariableScope(..).replaceIn('{{x}}')` of the SDK.
        for (json, text) in [
            ("null", "null"),
            ("true", "true"),
            (r#"{"a":1}"#, "[object Object]"),
            (r#"[1,[2,null],"x"]"#, "1,2,,x"),
            ("1e+21", "1e+21"),
            (r#""a\"\u00e9""#, "a\"\u{e9}"),
            ("\"\"", ""),
        ] {
            assert_eq!(VariableValue::from_json(json).unwrap().text(), text);
        }
        assert_eq!(VariableValue::from_json("{"), None);
        assert_eq!(VariableValue::string("a\"b\n").json(), r#""a\"b\n""#);
        assert_eq!(format!("{:?}", VariableValue::string("token")), "<7 bytes>");
    }

    #[test]
    fn rules_of_set_and_unset() {
        let mut rows = vec![
            row("a", "1", true),
            row("a", "2", true),
            row("a", "3", false),
            row("off", "1", false),
        ];
        apply(&mut rows, &[set("a", "9"), set("off", "8")]);
        let list: Vec<_> = rows.iter().map(|r| (r.value.json(), r.enabled)).collect();
        assert_eq!(
            list,
            [
                ("1", true),
                ("9", true),
                ("3", false),
                ("1", false),
                ("8", true)
            ]
        );
        // All enabled rows go away, so the older value does not come back.
        apply(&mut rows, &[unset("a"), unset("none")]);
        let list = |rows: &[ScriptVariable]| -> Vec<String> {
            rows.iter().map(|r| r.value.json().to_owned()).collect()
        };
        assert_eq!(list(&rows), ["3", "1", "8"]);
        // In one list, too.
        let changes = [
            set("a", "4"),
            unset("a"),
            set("new", "5"),
            unset("off"),
            set("a", "6"),
        ];
        apply(&mut rows, &changes);
        assert_eq!(list(&rows), ["3", "1", "5", "6"]);
    }

    #[test]
    fn changes_without_a_table_last_for_the_send() {
        let mut scopes = ScriptScopes::default();
        let changes = |value: &str| Mutations {
            local: vec![set("x", "\"local\"")],
            environment: vec![set("e", value)],
            collection: vec![set("c", "2")],
            globals: vec![set("g", "[1,2]"), unset("none")],
        };
        let stored = scopes.apply(changes("1"));
        let stored: Vec<_> = stored.iter().map(|c| (c.scope, &*c.key)).collect();
        assert_eq!(
            stored,
            [
                (VariableScope::Globals, "g"),
                (VariableScope::Globals, "none")
            ]
        );
        let vars = scopes.to_vars();
        assert_eq!(vars.environment[0].value, "1");
        assert_eq!(vars.local[0].value, "local");
        assert_eq!(vars.globals[0].value, "1,2");
        let mut scopes = ScriptScopes {
            environment: Some(VariableTable::default()),
            ..ScriptScopes::default()
        };
        assert_eq!(
            scopes.apply(changes("1"))[0].scope,
            VariableScope::Environment
        );
    }

    #[test]
    fn one_change_for_each_variable() {
        let mut list = ChangeList::default();
        let change = |scope, m: Mutation| VariableChange {
            scope,
            key: m.key,
            action: m.action,
        };
        let secret = Mutation {
            key: "a".into(),
            action: VariableAction::Set {
                value: VariableValue::string("s"),
                secret: Some(true),
            },
        };
        list.add(change(VariableScope::Environment, secret));
        list.add(change(VariableScope::Globals, set("a", "5")));
        list.add(change(VariableScope::Environment, set("a", "6")));
        list.add(change(VariableScope::Globals, unset("a")));
        let list = list.into_list();
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[0].action,
            VariableAction::Set {
                value: VariableValue::from_json("6").unwrap(),
                secret: Some(true)
            }
        );
        assert_eq!(list[1].action, VariableAction::Unset);
    }

    #[test]
    fn the_sandbox_gets_every_row() {
        let scopes = ScriptScopes {
            environment: Some(VariableTable {
                id: "e1".into(),
                name: "Dev \"1\"".into(),
                rows: vec![
                    ScriptVariable {
                        secret: true,
                        ..row("k", "5", true)
                    },
                    row("off", "null", false),
                ],
            }),
            ..ScriptScopes::default()
        };
        let mut out = String::from("{");
        scopes.push_json(&mut out);
        out.push('}');
        let json: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            json["environment"],
            serde_json::json!({
                "id": "e1", "name": "Dev \"1\"",
                "values": [{"key": "k", "value": 5, "secret": true}, {"key": "off", "value": null, "disabled": true}]
            })
        );
        assert_eq!(json["_variables"], serde_json::json!({"values": []}));
        assert_eq!(scopes.secrets(), ["5"]);
    }

    /// The keychain is closed: what needs the value must not be sent, until a script gives it
    /// another one.
    #[test]
    fn a_value_that_cannot_be_read_stays_marked() {
        let locked = |key: &str| vars::Variable {
            key: key.into(),
            value: String::new(),
            enabled: true,
            secret: true,
            locked: true,
        };
        let mut scopes = ScriptScopes::from_texts(&vars::Scopes {
            environment: Arc::from([locked("a"), locked("b")]),
            ..vars::Scopes::default()
        });
        let changes = Mutations {
            environment: vec![set("b", "\"new\"")],
            ..Mutations::default()
        };
        scopes.apply(changes);
        let rows = scopes.to_vars().environment;
        let rows: Vec<_> = rows.iter().map(|v| (v.locked, v.value.as_str())).collect();
        assert_eq!(rows, [(true, ""), (false, "new")]);
        assert_eq!(scopes.secrets(), ["new"]);
    }

    /// The Console shows the parts of an object, not `[object Object]`.
    #[test]
    fn every_part_of_a_secret_counts() {
        let value = r#"{"user":"anna","keys":["one",{"deep":"two"},null,true],"pin":1234}"#;
        let scopes = ScriptScopes {
            local: vec![
                ScriptVariable {
                    secret: true,
                    ..row("k", value, true)
                },
                row("open", "\"shown\"", true),
            ],
            ..ScriptScopes::default()
        };
        assert_eq!(scopes.secrets(), ["anna", "one", "two", "1234"]);
    }
}
