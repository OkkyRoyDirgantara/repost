//! Search over a whole document, for a worker thread.

use std::ops::Range;

use regex::bytes::{Regex, RegexBuilder};

use crate::document::Document;
use crate::source::BLOCK;
use crate::{Cancel, JobError};

/// Matches kept. The count is shown as "100,000+" beyond this.
pub const MAX_MATCHES: usize = 100_000;

/// A greedy match that reaches the end of a window is retried with a larger
/// one, up to this size.
const MAX_WINDOW: usize = 16 * BLOCK;

/// Regular expression matches up to this length are always found. Longer ones
/// can be missed when their end lies in the next block.
pub const MAX_REGEX_MATCH: usize = 64 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Debug, Clone)]
pub struct Matcher {
    regex: Regex,
    /// Bytes read after a block, so matches that cross its end are found.
    overlap: usize,
}

impl Matcher {
    /// Fails with a readable message when the expression is wrong.
    pub fn new(query: &Query) -> Result<Self, String> {
        let mut pattern = if query.regex {
            query.text.clone()
        } else {
            regex::escape(&query.text)
        };
        if query.whole_word {
            let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            // `\b` next to a symbol would require a letter on its other side.
            let edge = |word: bool| if word || query.regex { r"\b" } else { "" };
            let before = edge(is_word(query.text.chars().next()));
            let after = edge(is_word(query.text.chars().last()));
            pattern = format!("{before}(?:{pattern}){after}");
        }
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!query.case_sensitive)
            .multi_line(true)
            .build()
            .map_err(|error| match error {
                regex::Error::CompiledTooBig(_) => "The expression is too large".to_owned(),
                // The last line of the message holds the reason.
                other => other
                    .to_string()
                    .lines()
                    .last()
                    .unwrap_or_default()
                    .to_owned(),
            })?;
        let overlap = if query.regex {
            MAX_REGEX_MATCH
        } else {
            // Upper and lower case can differ in length, by at most three times.
            query.text.len() * 3 + 8
        };
        Ok(Self { regex, overlap })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub matches: usize,
    /// Stopped at [`MAX_MATCHES`].
    pub capped: bool,
}

/// Calls `found` with each batch of matches, in order. Empty matches are
/// skipped.
pub fn search(
    document: &Document,
    matcher: &Matcher,
    cancel: &Cancel,
    mut found: impl FnMut(Vec<Range<u64>>),
) -> Result<Summary, JobError> {
    let mut scratch = Vec::new();
    let mut total = 0;
    // Matches start at or after this point.
    let mut at = 0u64;
    let mut extra = matcher.overlap;
    while at < document.len() {
        if cancel.is_cancelled() {
            return Err(JobError::Cancelled);
        }
        // One character before the block lets `\b` and `^` see their context.
        let context = at.min(4);
        let base = at - context;
        let block_end = (at + BLOCK as u64).min(document.len());
        let end = (block_end + extra as u64).min(document.len());
        let mut batch = Vec::new();
        let mut cut = None;
        let mut next = block_end;
        document.source().with(base..end, &mut scratch, |bytes| {
            let mut from = context as usize;
            while let Some(m) = matcher.regex.find_at(bytes, from) {
                let start = base + m.start() as u64;
                if start >= block_end {
                    break;
                }
                if m.end() == bytes.len() && end < document.len() && extra < MAX_WINDOW {
                    // It may continue past the window: read more and retry.
                    cut = Some(start);
                    break;
                }
                if m.is_empty() {
                    from = m.end() + 1;
                    if from > bytes.len() {
                        break;
                    }
                    continue;
                }
                let stop = base + m.end() as u64;
                batch.push(start..stop);
                from = m.end();
                next = next.max(stop);
                if total + batch.len() >= MAX_MATCHES {
                    break;
                }
            }
        })?;
        total += batch.len();
        if !batch.is_empty() {
            found(batch);
        }
        if total >= MAX_MATCHES {
            return Ok(Summary {
                matches: total,
                capped: true,
            });
        }
        match cut {
            Some(start) => {
                at = start;
                extra = (extra * 4).min(MAX_WINDOW);
            }
            None => {
                at = next;
                extra = matcher.overlap;
            }
        }
    }
    Ok(Summary {
        matches: total,
        capped: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Source, Syntax};

    fn run(text: &str, query: Query) -> Vec<Range<u64>> {
        let source = Source::from_vec(text.as_bytes().to_vec());
        let document = Document::open(source, Syntax::Plain, &Cancel::new()).unwrap();
        let mut all = Vec::new();
        let matcher = Matcher::new(&query).unwrap();
        let summary = search(&document, &matcher, &Cancel::new(), |b| all.extend(b)).unwrap();
        assert_eq!(summary.matches, all.len());
        all
    }

    fn query(text: &str) -> Query {
        Query {
            text: text.to_owned(),
            ..Query::default()
        }
    }

    #[test]
    fn options() {
        let text = "Cat cat concat a.c ab É é";
        assert_eq!(run(text, query("cat")).len(), 3);
        let q = Query {
            whole_word: true,
            ..query("cat")
        };
        assert_eq!(run(text, q.clone()), [0..3, 4..7]);
        assert_eq!(
            run(
                text,
                Query {
                    case_sensitive: true,
                    ..q
                }
            ),
            [4..7]
        );
        assert_eq!(run(text, query("a.c")).len(), 1);
        assert_eq!(run(text, query("é")).len(), 2);
        assert_eq!(
            run(
                text,
                Query {
                    regex: true,
                    ..query("a.")
                }
            )
            .len(),
            5
        );
        assert_eq!(
            run(
                "aXbXX",
                Query {
                    regex: true,
                    ..query("X*")
                }
            ),
            [1..2, 3..5]
        );
        assert!(
            Matcher::new(&Query {
                regex: true,
                ..query("(")
            })
            .is_err()
        );
        assert_eq!(
            run(
                "a (x) b",
                Query {
                    whole_word: true,
                    ..query("(x)")
                }
            )
            .len(),
            1
        );
    }

    #[test]
    fn block_borders_match_a_single_pass() {
        let mut text = "abc needle 中 ".repeat(BLOCK / 5);
        let border = (BLOCK - 6..).find(|i| text.is_char_boundary(*i)).unwrap();
        text.insert_str(border, "needle");
        for (q, pattern) in [
            (query("needle"), "(?i)needle"),
            (
                Query {
                    regex: true,
                    ..query("[a-c]+ needle")
                },
                "(?i)[a-c]+ needle",
            ),
            (
                Query {
                    whole_word: true,
                    ..query("abc")
                },
                r"(?i)\babc\b",
            ),
        ] {
            let expected: Vec<_> = Regex::new(pattern)
                .unwrap()
                .find_iter(text.as_bytes())
                .take(MAX_MATCHES)
                .map(|m| m.start() as u64..m.end() as u64)
                .collect();
            assert_eq!(run(&text, q), expected);
        }
    }

    #[test]
    fn very_long_matches() {
        let text = format!("<{}>", "x".repeat(3 * BLOCK));
        let q = Query {
            regex: true,
            ..query("<x+")
        };
        assert_eq!(run(&text, q), [0..text.len() as u64 - 1]);

        let start = BLOCK - 10;
        let text = format!("{}<{}>", " ".repeat(start), "x".repeat(MAX_REGEX_MATCH - 2));
        let q = Query {
            regex: true,
            ..query("<x+>")
        };
        assert_eq!(run(&text, q), [start as u64..text.len() as u64]);
    }
}
