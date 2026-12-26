//! UTF-8 indexing helpers shared across the editor.
//!
//! Rust strings are UTF-8, so a character offset (the "column" the editor works
//! in) is **not** a byte offset. Slicing a `String` with a character offset
//! would panic on a non-`char` boundary (accents, CJK, emoji). These helpers
//! convert character offsets to byte offsets in a single, well-tested place so
//! that every slicing site stays multi-byte safe.

use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

/// Converts a character index to a byte index in a UTF-8 string.
///
/// Character offsets beyond the end of the string clamp to its byte length,
/// yielding an empty trailing slice rather than panicking.
///
/// # Arguments
///
/// * `s` - The string to index into.
/// * `char_index` - The offset, in characters.
///
/// # Returns
///
/// The byte index suitable for slicing `s`.
///
/// # Examples
///
/// ```text
/// assert_eq!(char_to_byte_index("héllo", 2), 3); // 'é' is two bytes
/// assert_eq!(char_to_byte_index("abc", 10), 3); // out of bounds -> len
/// ```
pub(crate) fn char_to_byte_index(s: &str, char_index: usize) -> usize {
    if let Some(at) = indexed(s, char_index) {
        return at;
    }
    // Source code is overwhelmingly ASCII. In that common case character and
    // byte offsets are identical, so avoid walking from the start of a long
    // line for every cursor edit.
    if s.is_ascii() {
        return char_index.min(s.len());
    }

    skip_chars(s, char_index)
}

/// Converts a `[start_char, end_char)` character range into the corresponding
/// `[start_byte, end_byte)` byte range within a UTF-8 string.
///
/// The string is walked a single time, so converting both boundaries costs
/// `O(end_char)` instead of the `O(n)` per boundary incurred by repeated
/// [`char_to_byte_index`] calls. Character offsets beyond the end of the string
/// clamp to its byte length, yielding an empty trailing slice rather than
/// panicking.
///
/// # Arguments
///
/// * `text` - The string to index into.
/// * `start_char` - Inclusive start offset, in characters.
/// * `end_char` - Exclusive end offset, in characters.
///
/// # Returns
///
/// The `(start_byte, end_byte)` byte offsets suitable for slicing `text`.
///
/// # Examples
///
/// ```text
/// let (s, e) = char_range_to_byte_range("héllo", 1, 3); // 'é','l'
/// assert_eq!(&"héllo"[s..e], "él");
/// ```
pub(crate) fn char_range_to_byte_range(
    text: &str,
    start_char: usize,
    end_char: usize,
) -> (usize, usize) {
    if let Some(start) = indexed(text, start_char) {
        let end = indexed(text, end_char.max(start_char));
        return (start, end.unwrap_or(text.len()));
    }
    if text.is_ascii() {
        return (start_char.min(text.len()), end_char.min(text.len()));
    }

    let start = skip_chars(text, start_char);
    let length = end_char.saturating_sub(start_char);
    (start, start + skip_chars(&text[start..], length))
}

/// Byte offset after `count` characters. Counts whole blocks at once, which
/// the compiler vectorizes, so that a line of megabytes stays cheap.
fn skip_chars(s: &str, count: usize) -> usize {
    let mut left = count;
    let mut at = 0;
    for block in s.as_bytes().chunks(BLOCK) {
        let starts = block.iter().filter(|b| (**b as i8) >= -0x40).count();
        if starts > left {
            break;
        }
        left -= starts;
        at += block.len();
    }
    nth_from(s, at, left)
}

/// Byte offset `count` characters after `at`, which may lie inside a
/// character whose start was already counted.
fn nth_from(s: &str, mut at: usize, count: usize) -> usize {
    while !s.is_char_boundary(at) {
        at += 1;
    }
    s[at..].char_indices().nth(count).map_or(s.len(), |(i, _)| at + i)
}

/// Bytes counted at once.
const BLOCK: usize = 1024;

/// Characters before each block of a long line. Drawing asks for the position
/// of every visible row, and counting from the start of the line each time
/// takes 70 ms a frame in the middle of a line of 2 MB.
pub(crate) struct LineIndex {
    address: usize,
    len: usize,
    chars_before: Vec<usize>,
}

impl LineIndex {
    pub(crate) fn new(line: &str) -> Self {
        let mut chars_before = Vec::with_capacity(line.len() / BLOCK + 1);
        let mut count = 0;
        for block in line.as_bytes().chunks(BLOCK) {
            chars_before.push(count);
            count += block.iter().filter(|b| (**b as i8) >= -0x40).count();
        }
        Self { address: line.as_ptr().addr(), len: line.len(), chars_before }
    }

    pub(crate) fn is_for(&self, line: &str) -> bool {
        self.address == line.as_ptr().addr() && self.len == line.len()
    }

    fn byte_of(&self, line: &str, column: usize) -> usize {
        let block = self
            .chars_before
            .partition_point(|before| *before <= column)
            .saturating_sub(1);
        let before = self.chars_before.get(block).copied().unwrap_or(0);
        nth_from(line, (block * BLOCK).min(line.len()), column - before)
    }
}

thread_local! {
    static INDEXES: RefCell<Vec<Rc<LineIndex>>> =
        const { RefCell::new(Vec::new()) };
}

/// Makes indexes available to the functions above while it lives. It borrows
/// the owner of the lines, so none of them can change meanwhile, and address
/// and length identify a line.
pub(crate) struct UseIndexes<'a>(PhantomData<&'a ()>);

impl<'a> UseIndexes<'a> {
    pub(crate) fn new<T>(_owner: &'a T, indexes: Vec<Rc<LineIndex>>) -> Self {
        INDEXES.with_borrow_mut(|current| *current = indexes);
        Self(PhantomData)
    }
}

impl Drop for UseIndexes<'_> {
    fn drop(&mut self) {
        INDEXES.with_borrow_mut(Vec::clear);
    }
}

fn indexed(line: &str, column: usize) -> Option<usize> {
    if line.len() < BLOCK {
        return None;
    }
    INDEXES.with_borrow(|indexes| {
        let index = indexes.iter().find(|index| index.is_for(line))?;
        Some(index.byte_of(line, column))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_char_to_byte_index_ascii() {
        assert_eq!(char_to_byte_index("Hello", 0), 0);
        assert_eq!(char_to_byte_index("Hello", 3), 3);
        assert_eq!(char_to_byte_index("Hello", 5), 5);
    }

    #[test]
    fn test_char_to_byte_index_multibyte() {
        // 'é' is two bytes, '汉' is three bytes.
        assert_eq!(char_to_byte_index("héllo", 0), 0);
        assert_eq!(char_to_byte_index("héllo", 1), 1);
        assert_eq!(char_to_byte_index("héllo", 2), 3);
        assert_eq!(char_to_byte_index("汉字", 1), 3);
    }

    #[test]
    fn test_char_to_byte_index_out_of_bounds() {
        assert_eq!(char_to_byte_index("abc", 10), 3);
        assert_eq!(char_to_byte_index("", 0), 0);
    }

    #[test]
    fn test_char_range_to_byte_range_ascii() {
        assert_eq!(char_range_to_byte_range("Hello", 0, 5), (0, 5));
        assert_eq!(char_range_to_byte_range("Hello", 1, 3), (1, 3));
    }

    #[test]
    fn test_char_range_to_byte_range_multibyte() {
        let text = "héllo";
        let (start, end) = char_range_to_byte_range(text, 1, 3);
        assert_eq!(&text[start..end], "él");
    }

    #[test]
    fn test_char_range_to_byte_range_out_of_bounds() {
        let text = "héllo";
        let (start, end) = char_range_to_byte_range(text, 1, 10);
        assert_eq!(&text[start..end], "éllo");
    }

    #[test]
    fn test_char_range_to_byte_range_empty() {
        assert_eq!(char_range_to_byte_range("", 0, 0), (0, 0));
    }

    #[test]
    fn an_index_gives_the_same_positions_as_counting() {
        let line = "a\u{4eac}\u{1f642}\u{e9}bc".repeat(700);
        let count = line.chars().count();
        let columns: Vec<_> = (0..count + 5).step_by(7).collect();
        let plain: Vec<_> = columns
            .iter()
            .map(|c| char_range_to_byte_range(&line, *c, c + 3))
            .collect();
        let owner = ();
        let index = Rc::new(LineIndex::new(&line));
        let in_use = UseIndexes::new(&owner, vec![index]);
        assert!(indexed(&line, 1).is_some());
        assert!(indexed(&line.clone(), 1).is_none());
        for (column, expected) in columns.iter().zip(&plain) {
            let range = char_range_to_byte_range(&line, *column, column + 3);
            assert_eq!(range, *expected);
            assert_eq!(char_to_byte_index(&line, *column), expected.0);
        }
        drop(in_use);
        assert!(indexed(&line, 1).is_none());
    }
}
