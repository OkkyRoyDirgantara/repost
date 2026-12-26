//! Keeps the Params table and the URL text in step (FR-REQ-02, data model section 4 rule 2).

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;

use crate::url::{QueryPiece, UrlParts, query_pieces, write_query_piece};

/// A row of the Query Params table. `extra` is opaque to this module: the caller keeps the
/// description and unknown fields of the row there and gets them back with the matching row.
#[derive(Clone, PartialEq, Eq)]
pub struct QueryRow<X> {
    pub enabled: bool,
    pub key: Option<String>,
    pub value: Option<String>,
    pub extra: X,
}

/// A row of the Path Variables table.
#[derive(Clone, PartialEq, Eq)]
pub struct PathRow<X> {
    pub key: String,
    pub value: String,
    pub extra: X,
}

impl<X> fmt::Debug for QueryRow<X> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Neither text is shown: a token pasted without a name is a key.
        f.debug_struct("QueryRow")
            .field("enabled", &self.enabled)
            .field("key", &self.key.is_some())
            .field("value", &self.value.is_some())
            .finish_non_exhaustive()
    }
}

impl<X> fmt::Debug for PathRow<X> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PathRow")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

/// The table for an edited URL.
///
/// The first `a` of the URL gets the row of the first enabled `a` in `old`, the second one the
/// second, and so on. Disabled rows are not in the URL: all of them stay in their place, and rows
/// added or deleted before them move them along. If `old` already writes this URL, it comes back
/// unchanged.
///
/// Pass the rows from before the user began to edit the URL, not those of the last keystroke.
/// Then a key that is deleted and typed again gets its description back.
pub fn query_rows<X: Default>(url: &UrlParts, old: Vec<QueryRow<X>>) -> Vec<QueryRow<X>> {
    let pieces = url.query.as_deref().unwrap_or_default();
    let texts: Vec<String> = pieces.iter().map(QueryPiece::to_string).collect();
    let keys: Vec<&str> = pieces.iter().map(key_text).collect();
    let old_texts = query_texts(url, &old);
    let old_pieces = query_pieces(&old_texts);
    let old_keys: Vec<&str> = old_pieces.iter().map(key_text).collect();

    let mut disabled = VecDeque::new();
    let mut enabled = Vec::with_capacity(old_texts.len());
    for row in old {
        if row.enabled {
            enabled.push(Some(row));
        } else {
            disabled.push_back((enabled.len(), row));
        }
    }
    // The place of a disabled row is the number of enabled rows before it.
    let (start, end) = common_ends(&keys, &old_keys);
    for (place, _) in &mut disabled {
        let after = enabled.len() - *place;
        if *place > start {
            *place = if after <= end {
                keys.len() - after
            } else {
                (*place).min(keys.len() - end)
            };
        }
    }

    let mut by_key: HashMap<&str, VecDeque<usize>> = HashMap::new();
    for (index, key) in old_keys.iter().enumerate() {
        by_key.entry(key).or_default().push_back(index);
    }
    let mut rows = Vec::with_capacity(pieces.len() + disabled.len());
    for (index, piece) in pieces.iter().enumerate() {
        while let Some((_, row)) = disabled.pop_front_if(|(place, _)| *place <= index) {
            rows.push(row);
        }
        let matched = by_key.get_mut(keys[index]).and_then(VecDeque::pop_front);
        let row = matched.and_then(|old_index| Some((old_index, enabled[old_index].take()?)));
        rows.push(match row {
            Some((old_index, row)) if old_texts[old_index] == texts[index] => row,
            Some((_, row)) => with_text_of(piece, row),
            None => QueryRow {
                enabled: true,
                key: piece.key.clone(),
                value: piece.value.clone(),
                extra: X::default(),
            },
        });
    }
    rows.extend(disabled.into_iter().map(|(_, row)| row));

    // A kept key such as `a&b` stands for `a%26b` in the URL. In rare cases with unfinished
    // variables it would now be written in another way, and then the text of the URL wins.
    if query_texts(url, &rows) != texts {
        for (row, piece) in rows.iter_mut().filter(|row| row.enabled).zip(pieces) {
            row.key.clone_from(&piece.key);
            row.value.clone_from(&piece.value);
        }
    }
    rows
}

/// Writes the enabled rows into the URL. Rows that came from the URL keep their exact text.
pub fn set_query<X>(url: &mut UrlParts, rows: &[QueryRow<X>]) {
    let texts = query_texts(url, rows);
    url.query = (!texts.is_empty()).then(|| query_pieces(&texts));

    // An unfinished variable in the head must not reach into the hash either.
    let open = has_open_variable(&url.head()) && !texts.iter().any(|text| text.contains(BRACES));
    if open
        && let Some(hash) = &mut url.hash
        && let Some(at) = closing_braces(hash)
    {
        escape_closing(hash, at);
    }
}

/// The Path Variables table for an edited URL: one row for each name, in the order of the path.
///
/// Rows are matched by name. A renamed variable keeps its row: the names between two unchanged
/// names (or before the first, or after the last) take the rows that were there, by position.
/// `old_url` is the URL that belongs to `old`. It tells a renamed variable from a row that never
/// had a place in the URL, which is dropped. When a request is opened, pass the same URL twice.
///
/// As for [`query_rows`], pass the state from before the edit began.
pub fn path_rows<X: Default>(
    url: &UrlParts,
    old_url: &UrlParts,
    old: Vec<PathRow<X>>,
) -> Vec<PathRow<X>> {
    let names = url.path_variables();
    let wanted: HashSet<&str> = names.iter().copied().collect();
    let old_names = old_url.path_variables();
    let known: HashSet<&str> = old_names.iter().copied().collect();

    // Names that are gone, grouped by the unchanged name before them.
    let mut gone: HashMap<Option<&str>, VecDeque<&str>> = HashMap::new();
    let mut group = None;
    for name in old_names {
        if wanted.contains(name) {
            group = Some(name);
        } else {
            gone.entry(group).or_default().push_back(name);
        }
    }

    // If a name has two rows, the SDK uses the last one.
    let mut old: HashMap<String, PathRow<X>> =
        old.into_iter().map(|row| (row.key.clone(), row)).collect();
    let mut group = None;
    names
        .into_iter()
        .map(|name| {
            let old_name = if known.contains(name) {
                group = Some(name);
                Some(name)
            } else if old.contains_key(name) {
                Some(name)
            } else {
                gone.get_mut(&group).and_then(VecDeque::pop_front)
            };
            match old_name.and_then(|old_name| old.remove(old_name)) {
                Some(row) => PathRow {
                    key: name.to_owned(),
                    ..row
                },
                None => PathRow {
                    key: name.to_owned(),
                    value: String::new(),
                    extra: X::default(),
                },
            }
        })
        .collect()
}

/// How many items are equal at the start and, after those, at the end of two lists.
pub(crate) fn common_ends<A: PartialEq<B>, B>(new: &[A], old: &[B]) -> (usize, usize) {
    let equal = |(new, old): &(&A, &B)| *new == *old;
    let start = new.iter().zip(old).take_while(equal).count();
    let (new, old) = (&new[start..], &old[start..]);
    let end = new
        .iter()
        .rev()
        .zip(old.iter().rev())
        .take_while(equal)
        .count();
    (start, end)
}

fn key_text(piece: &QueryPiece) -> &str {
    piece.key.as_deref().unwrap_or_default()
}

/// The old row with the text of `piece`. The key stays as typed if it still means the same text.
fn with_text_of<X>(piece: &QueryPiece, row: QueryRow<X>) -> QueryRow<X> {
    let same_key = row.key.as_deref().is_some_and(|key| {
        !key.is_empty() && Some(write_query_piece(Some(key), None)) == piece.key
    });
    let key = if same_key { row.key } else { piece.key.clone() };
    QueryRow {
        key,
        value: piece.value.clone(),
        ..row
    }
}

/// The text of each enabled row as it stands in the URL.
fn query_texts<X>(url: &UrlParts, rows: &[QueryRow<X>]) -> Vec<String> {
    let mut texts: Vec<String> = rows
        .iter()
        .filter(|row| row.enabled)
        .map(|row| write_query_piece(row.key.as_deref(), row.value.as_deref()))
        .collect();
    separate_variables(&url.head(), &mut texts, url.hash.as_deref());
    texts
}

const BRACES: [char; 2] = ['{', '}'];

/// Keeps the parts of the URL apart when an unfinished `{{` in one of them is followed by a `}}`
/// in a later one. `?{{a&b}}` is a single variable, so the rows `{{a` and `b}}` must be written
/// as `?{%7Ba&b}}`.
fn separate_variables(head: &str, texts: &mut [String], hash: Option<&str>) {
    enum Open {
        No,
        Head,
        Piece(usize),
    }
    let mut open = if has_open_variable(head) {
        Open::Head
    } else {
        Open::No
    };
    for index in 0..texts.len() {
        if let Some(at) = closing_braces(&texts[index]) {
            match open {
                Open::No => {}
                Open::Head => escape_closing(&mut texts[index], at),
                Open::Piece(start) => escape_opening(&mut texts[start]),
            }
        }
        if has_open_variable(&texts[index]) {
            open = Open::Piece(index);
        } else if texts[index].contains(BRACES) {
            open = Open::No;
        }
    }
    if let Open::Piece(start) = open
        && hash.and_then(closing_braces).is_some()
    {
        escape_opening(&mut texts[start]);
    }
}

/// True if the last brace of the text belongs to a `{{`.
fn has_open_variable(text: &str) -> bool {
    text.rfind(BRACES)
        .is_some_and(|at| text[..=at].ends_with("{{"))
}

/// The position of a `}}` that is not preceded by another brace.
fn closing_braces(text: &str) -> Option<usize> {
    text.find(BRACES).filter(|at| text[*at..].starts_with("}}"))
}

fn escape_closing(text: &mut String, at: usize) {
    let count = text[at..].bytes().take_while(|byte| *byte == b'}').count();
    text.replace_range(at..at + count - 1, &"%7D".repeat(count - 1));
}

fn escape_opening(text: &mut String) {
    let Some(last) = text.rfind(BRACES) else {
        return;
    };
    let count = text[..=last]
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'{')
        .count();
    let end = last + 1;
    text.replace_range(end - count + 1..end, &"%7B".repeat(count - 1));
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;

    type Row = QueryRow<String>;

    /// Rows in short form: `-` starts a disabled row, and the text after `|` is the description.
    fn rows(list: &[&str]) -> Vec<Row> {
        list.iter()
            .map(|text| {
                let (enabled, text) = match text.strip_prefix('-') {
                    Some(rest) => (false, rest),
                    None => (true, *text),
                };
                let (text, extra) = text.split_once('|').unwrap_or((text, ""));
                let (key, value) = match text.split_once('=') {
                    Some((key, value)) => (key, Some(value.to_owned())),
                    None => (text, None),
                };
                QueryRow {
                    enabled,
                    key: Some(key.to_owned()),
                    value,
                    extra: extra.to_owned(),
                }
            })
            .collect()
    }

    fn short(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| {
                let mut text = String::from(if row.enabled { "" } else { "-" });
                text.push_str(row.key.as_deref().unwrap_or("<none>"));
                if let Some(value) = &row.value {
                    text.push('=');
                    text.push_str(value);
                }
                if !row.extra.is_empty() {
                    text.push('|');
                    text.push_str(&row.extra);
                }
                text
            })
            .collect()
    }

    fn table_for(url: &str, old: &[&str]) -> Vec<String> {
        short(&query_rows(&UrlParts::parse(url), rows(old)))
    }

    fn url_for(url: &str, table: &[&str]) -> String {
        let mut parts = UrlParts::parse(url);
        set_query(&mut parts, &rows(table));
        parts.to_string()
    }

    #[test]
    fn matching_rows_keep_their_description() {
        assert_eq!(table_for("h?a=1&b=2", &[]), ["a=1", "b=2"]);
        assert_eq!(
            table_for("h?a=3&b=2", &["a=1|A", "b=2|B"]),
            ["a=3|A", "b=2|B"]
        );
        assert_eq!(
            table_for("h?b=2&a=1", &["a=1|A", "b=2|B"]),
            ["b=2|B", "a=1|A"]
        );
        assert_eq!(
            table_for("h?c=1&b=2", &["a=1|A", "b=2|B"]),
            ["c=1", "b=2|B"]
        );
        assert_eq!(table_for("h", &["a=1|A"]), [""; 0]);
    }

    #[test]
    fn equal_keys_match_in_order() {
        let old = ["a=1|A1", "b|B", "a=2|A2", "a=3|A3"];
        assert_eq!(
            table_for("h?a=9&a=8&b&a=7", &old),
            ["a=9|A1", "a=8|A2", "b|B", "a=7|A3"]
        );
        assert_eq!(
            table_for("h?a=1&a=2&a=3&a=4&b", &old),
            ["a=1|A1", "a=2|A2", "a=3|A3", "a=4", "b|B"]
        );
    }

    #[test]
    fn a_disabled_row_does_not_match_the_url() {
        assert_eq!(
            table_for("h?a=1", &["-a=1|off", "a=2|on"]),
            ["-a=1|off", "a=1|on"]
        );
        assert_eq!(table_for("h?a=1", &["-a=1|off"]), ["-a=1|off", "a=1"]);
    }

    #[test]
    fn disabled_rows_keep_their_place() {
        let old = ["-x", "a", "-y", "b", "c", "-z", "-w"];
        assert_eq!(
            table_for("h?a=1&b&c", &old),
            ["-x", "a=1", "-y", "b", "c", "-z", "-w"]
        );
        // A key is renamed.
        assert_eq!(
            table_for("h?a&n&c", &old),
            ["-x", "a", "-y", "n", "c", "-z", "-w"]
        );
        assert_eq!(
            table_for("h?a&b&n", &old),
            ["-x", "a", "-y", "b", "n", "-z", "-w"]
        );
        // Rows are added or deleted.
        assert_eq!(
            table_for("h?a&b&c&n", &old),
            ["-x", "a", "-y", "b", "c", "-z", "-w", "n"]
        );
        assert_eq!(table_for("h?a&c", &old), ["-x", "a", "-y", "c", "-z", "-w"]);
        assert_eq!(
            table_for("h?n&a&b&c", &old),
            ["-x", "n", "a", "-y", "b", "c", "-z", "-w"]
        );
        assert_eq!(table_for("h?b", &old), ["-x", "b", "-y", "-z", "-w"]);
        // Rows are moved.
        assert_eq!(
            table_for("h?c&b&a", &old),
            ["-x", "c", "-y", "b", "a", "-z", "-w"]
        );
        assert_eq!(table_for("h", &old), ["-x", "-y", "-z", "-w"]);
    }

    #[test]
    fn the_table_writes_only_the_query() {
        let url = " http:\\\\h//a?x=%20 +&&y=%zz#f";
        assert_eq!(url_for(url, &["x=%20 +", "", "y=%zz"]), url);
        assert_eq!(
            url_for(url, &["x=%20 +", "-", "y=1"]),
            " http:\\\\h//a?x=%20 +&y=1#f"
        );
        assert_eq!(url_for(url, &["-x"]), " http:\\\\h//a#f");
        assert_eq!(url_for("h", &[""]), "h?");
        assert_eq!(url_for("h", &["a="]), "h?a=");
    }

    #[test]
    fn text_typed_in_the_table_stays_in_its_row() {
        assert_eq!(
            url_for("h", &["a&b=c#d&e=f", "g={{x&y}}"]),
            "h?a%26b=c%23d%26e=f&g={{x&y}}"
        );
        let old = ["a&b=c#d", "-off", "g|G"];
        assert_eq!(
            table_for("h?a%26b=c%23d&g", &old),
            ["a&b=c#d", "-off", "g|G"]
        );
        // Only the value changed, so the key stays as typed.
        assert_eq!(table_for("h?a%26b=1&g", &old), ["a&b=1", "-off", "g|G"]);
    }

    #[test]
    fn an_unfinished_variable_does_not_join_rows() {
        assert_eq!(url_for("h", &["{{a", "b=c}}", "d"]), "h?{%7Ba&b=c}}&d");
        assert_eq!(url_for("h", &["{{a", "b={{c}}"]), "h?{{a&b={{c}}");
        assert_eq!(url_for("h{{", &["a}}"]), "h{{?a%7D}");
        assert_eq!(url_for("h#}}", &["{{a"]), "h?{%7Ba#}}");
        assert_eq!(url_for("h{{?{#}}", &["a"]), "h{{?a#%7D}");
    }

    fn path(list: &[(&str, &str)]) -> Vec<PathRow<&'static str>> {
        list.iter()
            .map(|(key, value)| PathRow {
                key: (*key).into(),
                value: (*value).into(),
                extra: "x",
            })
            .collect()
    }

    fn path_table(url: &str, old_url: &str, old: &[(&str, &str)]) -> Vec<(String, String)> {
        path_rows(&UrlParts::parse(url), &UrlParts::parse(old_url), path(old))
            .into_iter()
            .map(|row| (row.key, row.value))
            .collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_renamed_path_variable_keeps_its_value() {
        let old = [("a", "1"), ("b", "2")];
        for (url, expected) in [
            ("h/:a/:b", vec![("a", "1"), ("b", "2")]),
            ("h/:x/:b", vec![("x", "1"), ("b", "2")]),
            ("h/:a/:x", vec![("a", "1"), ("x", "2")]),
            ("h/:x/:y", vec![("x", "1"), ("y", "2")]),
            ("h/:b/:a", vec![("b", "2"), ("a", "1")]),
            ("h/:b", vec![("b", "2")]),
            ("h/:n/:a/:b", vec![("n", ""), ("a", "1"), ("b", "2")]),
            ("h/:a/:n/:b", vec![("a", "1"), ("n", ""), ("b", "2")]),
            // `a` is deleted and `n` is added in another place.
            ("h/:b/:n", vec![("b", "2"), ("n", "")]),
            ("h/x", vec![]),
        ] {
            assert_eq!(path_table(url, "h/:a/:b", &old), pairs(&expected), "{url}");
        }
    }

    #[test]
    fn a_path_row_without_a_place_in_the_url_is_not_a_rename() {
        assert_eq!(
            path_table("h/:id", "h/:id", &[("other", "1")]),
            pairs(&[("id", "")])
        );
        assert_eq!(
            path_table("h/:id/:n", "h/:id", &[("id", "1"), ("n", "2")]),
            pairs(&[("id", "1"), ("n", "2")])
        );
        assert_eq!(
            path_table("h/:id", "h/:id", &[("id", "1"), ("id", "2")]),
            pairs(&[("id", "2")])
        );
    }

    #[test]
    fn a_renamed_path_row_keeps_its_extra_data() {
        let table = path_rows(
            &UrlParts::parse("h/:n/:m"),
            &UrlParts::parse("h/:a"),
            vec![PathRow {
                key: "a".into(),
                value: "1".into(),
                extra: "text".to_owned(),
            }],
        );
        assert_eq!(
            table
                .iter()
                .map(|row| row.extra.as_str())
                .collect::<Vec<_>>(),
            ["text", ""]
        );
    }

    #[test]
    fn debug_output_has_no_values() {
        let query = rows(&["SECRET=SECRET|SECRET"]);
        let path = PathRow {
            key: "id".into(),
            value: "SECRET".into(),
            extra: "SECRET",
        };
        let output = format!("{query:?} {path:?}");
        assert!(!output.contains("SECRET"), "{output}");
    }

    #[test]
    fn long_tables_take_linear_time() {
        // 100,000 rows and the empty one after the last `&`. Half of them are disabled below.
        let url = format!("h?{}", "a=1&".repeat(100_000));
        let parts = UrlParts::parse(&url);
        let mut table = query_rows::<String>(&parts, Vec::new());
        for row in table.iter_mut().step_by(2) {
            row.enabled = false;
        }
        let mut edited = parts.clone();
        set_query(&mut edited, &table);
        assert!(query_rows(&edited, table.clone()) == table);
        assert_eq!(query_rows(&parts, table).len(), 150_002);
    }

    fn text() -> impl Strategy<Value = String> {
        let token = prop::sample::select(vec![
            "a", "b", "&", "=", "#", "?", "{", "}", "{{", "}}", "{{v}}", "{{a&b}}", "%26", ":",
            "/", " ",
        ]);
        prop::collection::vec(token, 0..5).prop_map(|tokens| tokens.concat())
    }

    fn table() -> impl Strategy<Value = Vec<QueryRow<u32>>> {
        let row = (
            any::<bool>(),
            prop::option::of(text()),
            prop::option::of(text()),
            any::<u32>(),
        )
            .prop_map(|(enabled, key, value, extra)| QueryRow {
                enabled,
                key,
                value,
                extra,
            });
        prop::collection::vec(row, 0..7)
    }

    /// Text without unfinished variables, because those can change the pieces around them.
    fn plain_text() -> impl Strategy<Value = String> {
        let token = prop::sample::select(vec![
            "a", "b", "&", "=", "#", "?", "%26", "%zz", "+", " ", "é", "/", "\\", "{{v}}",
            "{{a&b}}",
        ]);
        prop::collection::vec(token, 0..4).prop_map(|tokens| tokens.concat())
    }

    fn plain_table() -> impl Strategy<Value = Vec<QueryRow<usize>>> {
        let row = (any::<bool>(), plain_text(), prop::option::of(plain_text()));
        prop::collection::vec(row, 1..8).prop_map(|rows| {
            let rows = rows.into_iter().enumerate();
            rows.map(|(extra, (enabled, key, value))| QueryRow {
                enabled,
                key: Some(key),
                value,
                extra,
            })
            .collect()
        })
    }

    fn url() -> impl Strategy<Value = String> {
        (text(), prop::option::of(text()), prop::option::of(text())).prop_map(
            |(head, query, hash)| {
                let query = query.map(|text| format!("?{text}")).unwrap_or_default();
                head + &query + &hash.map(|text| format!("#{text}")).unwrap_or_default()
            },
        )
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        #[test]
        fn url_to_table_to_url_changes_nothing(url in url(), old in table()) {
            let mut parts = UrlParts::parse(&url);
            let table = query_rows(&parts, old.clone());
            let disabled = |rows: &[QueryRow<u32>]| {
                rows.iter().filter(|row| !row.enabled).cloned().collect::<Vec<_>>()
            };
            prop_assert_eq!(disabled(&table), disabled(&old));
            set_query(&mut parts, &table);
            prop_assert_eq!(parts.to_string(), url);
        }

        #[test]
        fn table_to_url_to_table_changes_nothing(url in url(), table in table()) {
            let before = UrlParts::parse(&url);
            let mut parts = before.clone();
            set_query(&mut parts, &table);
            let read = UrlParts::parse(&parts.to_string());
            prop_assert!(read == parts, "{url} became {parts}");
            prop_assert_eq!(&read.host, &before.host);
            prop_assert_eq!(&read.path, &before.path);
            prop_assert!(query_rows(&read, table.clone()) == table, "{parts}");
        }

        #[test]
        fn one_edit_leaves_the_other_rows_alone(
            table in plain_table(), at in any::<prop::sample::Index>(), value in plain_text(),
            hash in prop::option::of(plain_text()),
        ) {
            let at = at.index(table.len());
            let place = table[..at].iter().filter(|row| row.enabled).count();
            let mut url = UrlParts { hash, ..UrlParts::parse(" http:\\\\h//:id") };
            set_query(&mut url, &table);
            let mut edited = table.clone();
            edited[at].value = Some(value);

            // In the table: only this piece of the URL changes.
            let mut expected = url.clone();
            if table[at].enabled {
                let texts = [write_query_piece(edited[at].key.as_deref(), edited[at].value.as_deref())];
                expected.query.as_mut().unwrap()[place] = query_pieces(&texts).remove(0);
            }
            let mut written = url.clone();
            set_query(&mut written, &edited);
            prop_assert_eq!(written.to_string(), expected.to_string());

            // In the URL: only this row changes, and it keeps its extra data.
            let read = query_rows(&UrlParts::parse(&written.to_string()), table.clone());
            prop_assert_eq!(read.len(), table.len());
            for (index, (row, old)) in read.iter().zip(&table).enumerate() {
                prop_assert!(index == at || row == old);
                prop_assert_eq!((row.enabled, row.extra), (old.enabled, old.extra));
            }
        }

        #[test]
        fn path_table_is_stable(url in url(), old_url in url(), values in prop::collection::vec("[a-z]*", 0..4)) {
            let (url, old_url) = (UrlParts::parse(&url), UrlParts::parse(&old_url));
            let old = old_url.path_variables().into_iter().zip(values)
                .map(|(key, value)| PathRow { key: key.to_owned(), value, extra: 0 })
                .collect();
            let table = path_rows(&url, &old_url, old);
            prop_assert_eq!(table.iter().map(|row| row.key.as_str()).collect::<Vec<_>>(), url.path_variables());
            prop_assert!(path_rows(&url, &url, table.clone()) == table);
        }
    }
}
