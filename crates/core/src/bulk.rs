//! Bulk Edit text for key-value tables (UI spec section 6.3).
//!
//! One row is one line, `key:value`. A row without a value (`?a` in a URL) has no colon, and a
//! disabled row starts with `//`. A line break is written as `\n`, a carriage return as `\r` and a
//! backslash as `\\`. In a key, a colon is written as `\:` and a leading `//` as `\//`. A backslash
//! before any other character is just a backslash.

use std::collections::{HashMap, VecDeque};

use crate::params::{QueryRow, common_ends};

/// The text for the editor: one line for each row, in the same order.
pub fn to_text<X>(rows: &[QueryRow<X>]) -> String {
    lines_of(rows).join("\n")
}

/// The table for an edited text. `old` holds the rows that the text was made from.
///
/// A line that did not change gives back its old row as it was, so the text of [`to_text`] gives
/// back `old`. A line with the key of an old row keeps the `extra` of that row, also if it was
/// enabled, disabled or moved. Empty lines are skipped, unless they stand for an empty old row.
pub fn from_text<X: Default>(text: &str, old: Vec<QueryRow<X>>) -> Vec<QueryRow<X>> {
    // The writer escapes `\r`, so one at the end of a line comes from a Windows clipboard.
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let old_lines = lines_of(&old);
    if lines.iter().all(|line| line.trim().is_empty()) && lines != old_lines {
        return Vec::new();
    }

    let matches = match_lines(&lines, &old_lines);
    let mut old: Vec<Option<QueryRow<X>>> = old.into_iter().map(Some).collect();
    lines
        .iter()
        .zip(matches)
        .filter_map(|(line, matched)| {
            let row = matched.and_then(|index| old[index].take().map(|row| (index, row)));
            match row {
                Some((index, row)) if old_lines[index] == *line => Some(row),
                Some((_, row)) => Some(read_line(line).with_extra(row.extra)),
                None if line.trim().is_empty() => None,
                None => Some(read_line(line).with_extra(X::default())),
            }
        })
        .collect()
}

/// For each line the old row it belongs to.
fn match_lines(lines: &[&str], old_lines: &[String]) -> Vec<Option<usize>> {
    let (start, end) = common_ends(lines, old_lines);
    let (new_end, old_end) = (lines.len() - end, old_lines.len() - end);
    let mut matches: Vec<Option<usize>> = (0..lines.len())
        .map(|index| match index {
            _ if index < start => Some(index),
            _ if index >= new_end => Some(index - new_end + old_end),
            _ => None,
        })
        .collect();

    // What is left has changed or moved. Equal lines go first: if one of two rows with the same
    // key is deleted, the other one must not get its description.
    let mut left: Vec<Option<&String>> = old_lines.iter().map(Some).collect();
    let mut by_line: HashMap<&str, VecDeque<usize>> = HashMap::new();
    for (index, line) in old_lines.iter().enumerate().take(old_end).skip(start) {
        by_line.entry(line).or_default().push_back(index);
    }
    let middle = start..new_end;
    for (line, matched) in lines[middle.clone()]
        .iter()
        .zip(&mut matches[middle.clone()])
    {
        *matched = by_line.get_mut(line).and_then(VecDeque::pop_front);
        if let Some(index) = *matched {
            left[index] = None;
        }
    }

    let mut by_key: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (index, line) in left.iter().enumerate().take(old_end).skip(start) {
        if let Some(line) = line {
            by_key
                .entry(read_line(line).key)
                .or_default()
                .push_back(index);
        }
    }
    for (line, matched) in lines[middle.clone()].iter().zip(&mut matches[middle]) {
        if matched.is_none() && !line.trim().is_empty() {
            *matched = by_key
                .get_mut(&read_line(line).key)
                .and_then(VecDeque::pop_front);
        }
    }
    matches
}

fn lines_of<X>(rows: &[QueryRow<X>]) -> Vec<String> {
    rows.iter().map(write_line).collect()
}

fn write_line<X>(row: &QueryRow<X>) -> String {
    let mut line = String::new();
    if !row.enabled {
        line.push_str("//");
    }
    let key = row.key.as_deref().unwrap_or_default();
    if key.starts_with("//") {
        line.push('\\');
    }
    push_escaped(&mut line, key, true);
    if let Some(value) = &row.value {
        line.push(':');
        push_escaped(&mut line, value, false);
    }
    line
}

fn push_escaped(line: &mut String, text: &str, is_key: bool) {
    for c in text.chars() {
        match c {
            '\\' => line.push_str("\\\\"),
            '\n' => line.push_str("\\n"),
            '\r' => line.push_str("\\r"),
            ':' if is_key => line.push_str("\\:"),
            c => line.push(c),
        }
    }
}

/// A line of the text as a row without its extra data.
struct Line {
    enabled: bool,
    key: String,
    value: Option<String>,
}

impl Line {
    fn with_extra<X>(self, extra: X) -> QueryRow<X> {
        QueryRow {
            enabled: self.enabled,
            key: Some(self.key),
            value: self.value,
            extra,
        }
    }
}

fn read_line(line: &str) -> Line {
    let (enabled, rest) = match line.strip_prefix("//") {
        Some(rest) => (false, rest),
        None => (true, line),
    };
    let mut key = String::new();
    let mut value = None;
    let rest = match rest.strip_prefix("\\//") {
        Some(rest) => {
            key.push_str("//");
            rest
        }
        None => rest,
    };
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        let is_key = value.is_none();
        let out = value.as_mut().unwrap_or(&mut key);
        match c {
            ':' if is_key => value = Some(String::new()),
            '\\' => {
                let mut ahead = chars.clone();
                let escaped = match ahead.next() {
                    Some('\\') => '\\',
                    Some('n') => '\n',
                    Some('r') => '\r',
                    Some(':') if is_key => ':',
                    _ => {
                        out.push('\\');
                        continue;
                    }
                };
                out.push(escaped);
                chars = ahead;
            }
            c => out.push(c),
        }
    }
    Line {
        enabled,
        key,
        value,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn row(enabled: bool, key: &str, value: Option<&str>, extra: u32) -> QueryRow<u32> {
        QueryRow {
            enabled,
            key: Some(key.to_owned()),
            value: value.map(str::to_owned),
            extra,
        }
    }

    fn on(key: &str, value: &str, extra: u32) -> QueryRow<u32> {
        row(true, key, Some(value), extra)
    }

    fn off(key: &str, value: &str, extra: u32) -> QueryRow<u32> {
        row(false, key, Some(value), extra)
    }

    fn extras(rows: &[QueryRow<u32>]) -> Vec<u32> {
        rows.iter().map(|row| row.extra).collect()
    }

    #[test]
    fn writes_and_reads_every_escape() {
        for (table_row, line) in [
            (on("a", "b", 0), "a:b"),
            (on("a", "", 0), "a:"),
            (row(true, "a", None, 0), "a"),
            (off("a", "b", 0), "//a:b"),
            (row(false, "", None, 0), "//"),
            (on("", "b", 0), ":b"),
            (on("a:b", "c:d", 0), "a\\:b:c:d"),
            (on("//a", "//b", 0), "\\//a://b"),
            (off("//a", "b", 0), "//\\//a:b"),
            (off("/a", "b", 0), "///a:b"),
            (on("/a", "b", 0), "/a:b"),
            (on("a//b", "c", 0), "a//b:c"),
            (on("\\//a", "b", 0), "\\\\//a:b"),
            (on("a\\", "b\\", 0), "a\\\\:b\\\\"),
            (on("a\nb", "c\nd\r\ne", 0), "a\\nb:c\\nd\\r\\ne"),
            (on("a\\n", "b\\:c", 0), "a\\\\n:b\\\\:c"),
            (on(" a ", " b ", 0), " a : b "),
        ] {
            assert_eq!(to_text(std::slice::from_ref(&table_row)), line);
            assert!(
                from_text(line, Vec::<QueryRow<u32>>::new()) == [table_row],
                "{line}"
            );
        }
    }

    #[test]
    fn a_backslash_before_another_character_is_kept() {
        let read = from_text("a\\b\\/:C:\\temp\\:\\", Vec::<QueryRow<u32>>::new());
        assert!(read == [on("a\\b\\/", "C:\\temp\\:\\", 0)]);
    }

    #[test]
    fn empty_lines_and_windows_line_ends_are_ignored() {
        let read = from_text("\r\na:1\r\n\r\n  \n//b:2\r\n", Vec::<QueryRow<u32>>::new());
        assert!(read == [on("a", "1", 0), off("b", "2", 0)]);
    }

    #[test]
    fn unchanged_text_gives_back_the_same_rows() {
        let none = QueryRow {
            enabled: true,
            key: None,
            value: None,
            extra: 9,
        };
        let table = vec![
            none.clone(),
            off("a:b", "1\n2", 1),
            QueryRow {
                value: Some("v".into()),
                ..none.clone()
            },
            row(true, "", None, 2),
            on("a:b", "", 3),
            row(true, "a:b", None, 4),
            none.clone(),
        ];
        assert!(from_text(&to_text(&table), table.clone()) == table);
        assert!(from_text("", vec![none.clone()]) == [none]);
        assert!(from_text("", Vec::<QueryRow<u32>>::new()).is_empty());
        // Another line has changed.
        let mut expected = table.clone();
        expected.push(on("new", "1", 0));
        assert!(from_text(&(to_text(&table) + "\nnew:1"), table) == expected);
    }

    #[test]
    fn deleting_all_text_deletes_all_rows() {
        let table = vec![row(true, "", None, 1), on("a", "1", 2)];
        assert!(from_text("", table.clone()).is_empty());
        assert!(from_text(" \n", table).is_empty());
    }

    #[test]
    fn rows_with_the_same_key_keep_their_extra_data() {
        let old = || vec![on("a", "1", 1), off("b", "2", 2), on("c:d", "3", 3)];
        let read = from_text("a:9\nb:2\n//c\\:d:3", old());
        assert!(read == [on("a", "9", 1), on("b", "2", 2), off("c:d", "3", 3)]);
        // Moved, renamed, added.
        assert_eq!(
            extras(&from_text("c\\:d:4\na:1\nnew:1\n//x:2", old())),
            [3, 1, 0, 0]
        );
        assert_eq!(extras(&from_text("a:1\nc\\:d:3", old())), [1, 3]);
    }

    #[test]
    fn rows_with_equal_keys_are_not_mixed_up() {
        let old = || vec![on("a", "1", 1), on("a", "2", 2), on("a", "3", 3)];
        assert_eq!(extras(&from_text("a:2\na:3", old())), [2, 3]);
        assert_eq!(extras(&from_text("a:1\na:3", old())), [1, 3]);
        assert_eq!(extras(&from_text("a:3\na:2\na:1", old())), [3, 2, 1]);
        assert_eq!(extras(&from_text("a:2\na:2\na:3", old())), [1, 2, 3]);
        assert_eq!(
            extras(&from_text("a:0\na:1\na:2\na:3", old())),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn long_text_takes_linear_time() {
        let old: Vec<_> = (0..100_000).map(|index| on("a", "1", index)).collect();
        let mut text = to_text(&old).replace("a:1", "a:2");
        text.push_str("\nb:");
        text.push_str(&"\\n\\".repeat(500_000));
        let read = from_text(&text, old);
        assert_eq!((read.len(), read[99_999].extra), (100_001, 99_999));
    }

    fn text() -> impl Strategy<Value = String> {
        let token = prop::sample::select(vec![
            "a", "b", ":", "//", "/", "\\", "\\:", "\\n", "n", "r", "\n", "\r", "\r\n", " ",
            "{{v}}", "é",
        ]);
        prop::collection::vec(token, 0..6).prop_map(|tokens| tokens.concat())
    }

    fn table(rows: std::ops::Range<usize>) -> impl Strategy<Value = Vec<QueryRow<u32>>> {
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
        prop::collection::vec(row, rows)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        #[test]
        fn unchanged_text_changes_nothing(table in table(0..7)) {
            prop_assert!(from_text(&to_text(&table), table.clone()) == table);
        }

        #[test]
        fn text_alone_holds_every_visible_row(table in table(0..7)) {
            let visible: Vec<_> = table.iter()
                .filter(|row| !write_line(row).trim().is_empty())
                .map(|row| QueryRow { key: Some(row.key.clone().unwrap_or_default()), extra: 0, ..row.clone() })
                .collect();
            prop_assert!(from_text(&to_text(&table), Vec::<QueryRow<u32>>::new()) == visible);
        }

        #[test]
        fn any_text_can_be_read(text in "(?s).*", old in table(0..7)) {
            let read = from_text(&text, old);
            prop_assert!(from_text(&to_text(&read), read.clone()) == read);
        }

        #[test]
        fn other_rows_stay_when_one_line_changes(table in table(1..7), at in any::<prop::sample::Index>(), line in "[a-c:/]{1,4}") {
            let at = at.index(table.len());
            let mut lines = lines_of(&table);
            lines[at] = line;
            let read = from_text(&lines.join("\n"), table.clone());
            prop_assert_eq!(read.len(), table.len());
            prop_assert!(read[..at] == table[..at] && read[at + 1..] == table[at + 1..]);
        }
    }
}
