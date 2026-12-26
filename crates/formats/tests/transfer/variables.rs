//! Environments, globals, and what happens to names that exist already.

use api_core::json::{self, Value};
use api_formats::variables::{
    FileScope, Local, Merge, NewVariable, Replacement, StoredVariable, Variable, VariableCounts,
    VariableFile, merge_globals, replace_variables,
};
use proptest::prelude::*;

use crate::{collection, parse, v2_1, variables};

fn row(text: &str) -> Variable {
    Variable::from_value(parse(text)).unwrap()
}

#[test]
fn a_row_tells_what_it_means() {
    for (text, value, enabled, secret) in [
        (r#"{"key":"a","value":"1"}"#, "1", true, false),
        (
            r#"{"key":"a","value":"1","enabled":false}"#,
            "1",
            false,
            false,
        ),
        (
            r#"{"key":"a","value":"1","disabled":true,"type":"secret"}"#,
            "1",
            false,
            true,
        ),
        (
            r#"{"key":"a","value":"1","enabled":null,"disabled":null}"#,
            "1",
            true,
            false,
        ),
        (
            r#"{"key":"a","value":1E5,"type":"number"}"#,
            "1E5",
            true,
            false,
        ),
        (
            r#"{"key":"a","value":"false","type":"boolean"}"#,
            "false",
            true,
            false,
        ),
        (r#"{"key":"a","value":false}"#, "false", true, false),
        (r#"{"key":"a","value":null}"#, "null", true, false),
        (r#"{"key":"a"}"#, "", true, false),
        (
            r#"{"key":"a","value":{"b":[1]}}"#,
            "[object Object]",
            true,
            false,
        ),
    ] {
        let row = row(text);
        assert_eq!(row.key().as_deref(), Some("a"));
        assert_eq!(
            (row.value_text().as_str(), row.is_enabled(), row.is_secret()),
            (value, enabled, secret),
            "{text}"
        );
        assert_eq!(row.to_json(), text);
        assert_eq!(row.into_value(), parse(text));
    }
    assert_eq!(row(r#"{"id":"a","value":"1"}"#).key(), None);
    assert!(Variable::from_value(Value::Null).is_none());
    let described = row(r#"{"key":"a","description":{"content":"why","type":"text/markdown"}}"#);
    assert_eq!(described.description().as_deref(), Some("why"));
}

/// A member that is repeated must not keep a secret in plain text.
#[test]
fn a_secret_is_taken_out_of_every_place() {
    let mut row =
        row(r#"{"value":"S1","key":"a","value":{"x":"S2"},"type":"secret","value":"S3"}"#);
    assert_eq!(row.value_text(), "S3");
    let taken: Vec<Value> = row
        .values_mut()
        .map(|value| std::mem::replace(value, Value::Null))
        .collect();
    assert_eq!(
        row.to_json(),
        r#"{"value":null,"key":"a","value":null,"type":"secret","value":null}"#
    );
    for (place, value) in row.values_mut().zip(taken) {
        *place = value;
    }
    assert_eq!(
        row.to_json(),
        r#"{"value":"S1","key":"a","value":{"x":"S2"},"type":"secret","value":"S3"}"#
    );
    assert_eq!(self::row(r#"{"key":"a"}"#).values_mut().count(), 0);
}

#[test]
fn a_changed_row_keeps_its_form() {
    let changed = |text: &str, change: &dyn Fn(&mut Variable)| {
        let mut row = row(text);
        change(&mut row);
        row.to_json()
    };
    let off = |row: &mut Variable| row.set_enabled(false);
    let on = |row: &mut Variable| row.set_enabled(true);
    for (before, change, after) in [
        (
            r#"{"key":"a","enabled":true,"x":1}"#,
            &off as &dyn Fn(&mut Variable),
            r#"{"key":"a","enabled":false,"x":1}"#,
        ),
        (
            r#"{"key":"a","disabled":false}"#,
            &off,
            r#"{"key":"a","disabled":true}"#,
        ),
        (r#"{"key":"a"}"#, &off, r#"{"key":"a","disabled":true}"#),
        (r#"{"key":"a"}"#, &on, r#"{"key":"a"}"#),
        (
            r#"{"key":"a","enabled":null}"#,
            &on,
            r#"{"key":"a","enabled":null}"#,
        ),
        (
            r#"{"key":"a","enabled":false}"#,
            &on,
            r#"{"key":"a","enabled":true}"#,
        ),
        (
            r#"{"key":"a","enabled":true,"disabled":true}"#,
            &on,
            r#"{"key":"a","enabled":true,"disabled":false}"#,
        ),
        (
            r#"{"key":"a","type":"default","enabled":true}"#,
            &|r| r.set_secret(true),
            r#"{"key":"a","type":"secret","enabled":true}"#,
        ),
        (
            r#"{"key":"a","type":"secret","enabled":true}"#,
            &|r| r.set_secret(false),
            r#"{"key":"a","type":"default","enabled":true}"#,
        ),
        (
            r#"{"key":"a","type":"secret"}"#,
            &|r| r.set_secret(false),
            r#"{"key":"a","type":"string"}"#,
        ),
        (
            r#"{"key":"a","type":"boolean"}"#,
            &|r| r.set_secret(false),
            r#"{"key":"a","type":"boolean"}"#,
        ),
        (
            r#"{"key":"a"}"#,
            &|r| r.set_description(Some("d")),
            r#"{"key":"a","description":"d"}"#,
        ),
        (
            r#"{"key":"a","description":"d"}"#,
            &|r| r.set_description(None),
            r#"{"key":"a"}"#,
        ),
        (
            r#"{"description":{"content":"d","type":"text/plain"}}"#,
            &|r| r.set_description(Some("e")),
            r#"{"description":{"content":"e","type":"text/plain"}}"#,
        ),
        (
            r#"{"key":"a","value":1}"#,
            &|r| {
                r.set_key("b");
                r.set_value(Value::string("2"));
            },
            r#"{"key":"b","value":"2"}"#,
        ),
    ] {
        assert_eq!(changed(before, change), after, "{before}");
    }
}

#[test]
fn new_rows_and_files_have_the_form_of_postman() {
    assert_eq!(
        Variable::in_environment("a", "1").to_json(),
        r#"{"key":"a","value":"1","type":"default","enabled":true}"#
    );
    assert_eq!(
        Variable::in_collection("a", "1").to_json(),
        r#"{"key":"a","value":"1","type":"string"}"#
    );
    let mut file = VariableFile::new(FileScope::Globals, "7", "Work Globals");
    file.rows_mut().push(Variable::in_environment("a", "1"));
    let text = r#"{"id":"7","name":"Work Globals","values":[{"key":"a","value":"1","type":"default","enabled":true}],"_postman_variable_scope":"globals"}"#;
    assert_eq!(json::to_string(&file.clone().into_value()), text);
    assert_eq!(variables(text), file);
}

#[test]
fn an_environment_comes_apart_and_together_without_a_loss() {
    let text = r#"{"id":"1","name":"Dev","x":1E2,"values":[{"key":"a","value":"1","enabled":true},{"key":"b","value":"","type":"secret","disabled":false,"y":[]},{"key":"a","value":"2","enabled":false}],"color":3,"_postman_variable_scope":"environment","_postman_exported_at":"2024","_postman_exported_using":"Postman/11"}"#;
    let file = variables(text);
    assert_eq!(
        file.counts(),
        VariableCounts {
            total: 3,
            secret: 1,
            disabled: 1
        }
    );
    let scope = file.scope();
    let (doc, rows) = file.clone().into_parts();
    // The marker of the store: an empty list where the rows were.
    assert!(
        json::object_to_writer_string(&doc, json::Indent::Compact)
            .contains(r#""values":[],"color""#)
    );
    let rows: Vec<Variable> = rows.iter().map(|row| self::row(&row.to_json())).collect();
    let back = VariableFile::from_parts(scope, doc, rows);
    assert_eq!(back, file);
    assert_eq!(json::to_string(&back.into_value()), text);

    let mut file = file;
    file.set_name("Production");
    assert_eq!(file.name().as_deref(), Some("Production"));
    assert!(
        json::to_string(&file.into_value()).starts_with(r#"{"id":"1","name":"Production","x":1E2"#)
    );
}

fn stored(key: &str, enabled: bool, secret: bool, local: Local) -> StoredVariable {
    StoredVariable {
        key: Some(key.into()),
        enabled,
        secret,
        local,
    }
}

fn new(key: &str, enabled: bool, secret: bool) -> NewVariable {
    NewVariable {
        key: Some(key.into()),
        enabled,
        secret,
    }
}

#[test]
fn local_values_move_to_the_variable_with_the_same_name() {
    let old = [
        stored("token", true, true, Local::Value),
        stored("gone", true, false, Local::Value),
        stored("unset", true, false, Local::Unset),
        stored("unset and gone", true, false, Local::Unset),
        stored("plain", true, false, Local::None),
        StoredVariable {
            key: None,
            enabled: true,
            secret: false,
            local: Local::Value,
        },
    ];
    let new = [
        new("plain", true, false),
        new("unset", true, false),
        new("token", true, false),
    ];
    let expected = Replacement {
        moves: vec![(0, 2), (2, 1)],
        // A removed variable that is not in the file either is no loss.
        lost: vec![1, 5],
        secret: vec![2],
    };
    assert_eq!(replace_variables(&old, &new), expected);
    assert_eq!(replace_variables(&[], &new), Replacement::default());
    assert_eq!(replace_variables(&old, &[]).lost, [0, 1, 5]);
}

#[test]
fn of_equal_names_the_one_that_counts_comes_first() {
    // The last one that is on is the one that Postman uses.
    let old = [
        stored("a", true, false, Local::Value),
        stored("a", true, true, Local::Value),
        stored("a", false, false, Local::Value),
    ];
    let one = [new("a", true, false)];
    let found = replace_variables(&old, &one);
    assert_eq!((found.moves, found.lost), (vec![(1, 0)], vec![0, 2]));
    // One of them was secret, so all of them become secret.
    let two = [new("a", true, false), new("a", false, false)];
    let found = replace_variables(&old, &two);
    assert_eq!((found.moves, found.lost), (vec![(1, 0), (2, 1)], vec![0]));
    assert_eq!(found.secret, [0, 1]);
    // Without any that is on, the last one is taken.
    let off = [
        stored("a", false, false, Local::Value),
        stored("a", false, false, Local::Value),
    ];
    assert_eq!(replace_variables(&off, &one).moves, [(1, 0)]);
}

#[test]
fn globals_are_merged_by_name() {
    let old = [
        stored("a", true, false, Local::Value),
        stored("b", true, true, Local::None),
        stored("only here", true, false, Local::Value),
        StoredVariable {
            key: None,
            enabled: true,
            secret: false,
            local: Local::None,
        },
    ];
    let no_key = NewVariable {
        key: None,
        enabled: true,
        secret: false,
    };
    let new = [
        new("new", true, false),
        new("b", true, false),
        no_key,
        new("a", false, true),
    ];
    let expected = Merge {
        updates: vec![(0, 3), (1, 1)],
        additions: vec![0, 2],
        secret: vec![1],
    };
    assert_eq!(merge_globals(&old, &new), expected);
}

#[test]
fn a_collection_gives_its_variables_and_marks_secrets() {
    let text = v2_1(
        r#""variable":[{"key":"a","value":"1"},{"key":"b","value":"2","type":"string","disabled":true},{"key":"c","type":"secret"}],"#,
        "[]",
    );
    let mut file = collection(&text);
    let found = file.variables();
    assert_eq!(
        found,
        [
            new("a", true, false),
            new("b", false, false),
            new("c", true, true)
        ]
    );
    file.make_secret(&[0, 1, 99]);
    let marked = text.replace(r#""value":"1"}"#, r#""value":"1","type":"secret"}"#);
    let marked = marked.replace(r#""type":"string""#, r#""type":"secret""#);
    assert_eq!(json::to_string(file.doc()), marked);
}

proptest! {
    /// Every row of the file and every local value is somewhere in the result, exactly once.
    #[test]
    fn the_rules_lose_nothing(
        old in proptest::collection::vec((0..4u8, any::<bool>(), any::<bool>(), 0..3u8), 0..12),
        file in proptest::collection::vec((0..4u8, any::<bool>(), any::<bool>()), 0..12),
    ) {
        let key = |n: u8| (n > 0).then(|| format!("k{n}"));
        let old: Vec<StoredVariable> = old.into_iter().map(|(k, enabled, secret, local)| StoredVariable {
            key: key(k), enabled, secret,
            local: [Local::None, Local::Value, Local::Unset][usize::from(local)],
        }).collect();
        let file: Vec<NewVariable> = file.into_iter().map(|(k, enabled, secret)| NewVariable { key: key(k), enabled, secret }).collect();

        let merge = merge_globals(&old, &file);
        let mut used: Vec<usize> = merge.updates.iter().map(|(_, new)| *new).chain(merge.additions.clone()).collect();
        used.sort_unstable();
        prop_assert_eq!(used, (0..file.len()).collect::<Vec<_>>());

        let replacement = replace_variables(&old, &file);
        for (index, variable) in old.iter().enumerate() {
            let moved = replacement.moves.iter().filter(|(old, _)| *old == index).count();
            let lost = replacement.lost.iter().filter(|old| **old == index).count();
            let expected = match variable.local { Local::None => 0, Local::Value => 1, Local::Unset => moved };
            prop_assert_eq!(moved + lost, expected);
        }
        for pairs in [&merge.updates, &replacement.moves] {
            for (from, to) in pairs {
                prop_assert!(old[*from].key.is_some() && old[*from].key == file[*to].key);
            }
            let mut to: Vec<usize> = pairs.iter().map(|(_, to)| *to).collect();
            to.sort_unstable();
            to.dedup();
            prop_assert_eq!(to.len(), pairs.len());
        }
        // A value that was encrypted never becomes plain text.
        for (index, variable) in file.iter().enumerate() {
            let was_secret = variable.key.is_some() && old.iter().any(|old| old.secret && old.key == variable.key);
            for secret in [&merge.secret, &replacement.secret] {
                prop_assert_eq!(secret.contains(&index), was_secret && !variable.secret);
            }
        }
    }
}
