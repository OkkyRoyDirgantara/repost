//! Search over a whole document, for a worker thread.

use std::ops::Range;

use regex::bytes::{Regex, RegexBuilder};

use api_formats::dump::FindOptions;

use super::document::{Document, DumpView};
use super::source::BLOCK;
use super::{Cancel, JobError};

/// Matches kept. The count is shown as "100,000+" beyond this.
pub const MAX_MATCHES: usize = 100_000;

/// A greedy match that reaches the end of a window is retried with a larger
/// one, up to this size.
const MAX_WINDOW: usize = 16 * BLOCK;

/// Regular expression matches up to this length are always found. Longer ones
/// can be missed when their end lies in the next block.
pub const MAX_REGEX_MATCH: usize = 64 * 1024;

/// Largest compiled expression. The engine takes tens of microseconds for a
/// byte when the tables of an expression do not fit in [`MAX_TABLES`], and a
/// single match cannot be cancelled. With these two values the slowest
/// expressions take about half a microsecond, and `\w{1,50}` still works.
const MAX_EXPRESSION: usize = 3_000_000;
const MAX_TABLES: usize = 16_000_000;

/// What to look for. The text can be a secret, so it is not printed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

impl std::fmt::Debug for Query {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Query")
            .field("len", &self.text.len())
            .field("case_sensitive", &self.case_sensitive)
            .field("whole_word", &self.whole_word)
            .field("regex", &self.regex)
            .finish()
    }
}

#[derive(Clone)]
pub struct Matcher {
    regex: Regex,
    /// Bytes read after a block, so matches that cross its end are found.
    overlap: usize,
    query: Query,
}

impl std::fmt::Debug for Matcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Matcher")
            .field("query", &self.query)
            .finish()
    }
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
            .size_limit(MAX_EXPRESSION)
            .dfa_size_limit(MAX_TABLES)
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
        Ok(Self {
            regex,
            overlap,
            query: query.clone(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub matches: usize,
    /// There are more matches than the [`MAX_MATCHES`] that are counted.
    pub capped: bool,
}

/// Calls `found` with each batch of matches, in order. Empty matches are
/// skipped. Some expressions read a whole block again for every match and take
/// minutes, so `cancel` is looked at after each one.
///
/// In a hex or Base64 dump the text of the query is looked up as the dump
/// defines it (also as hex digits in the hex dump), without whole words and
/// regular expressions. See [`Document::found_span`] for the unit of the
/// ranges.
pub fn search(
    document: &Document,
    matcher: &Matcher,
    cancel: &Cancel,
    mut found: impl FnMut(Vec<Range<u64>>),
) -> Result<Summary, JobError> {
    if let Some((body, view)) = document.dump_kind() {
        let options = FindOptions {
            match_case: matcher.query.case_sensitive,
            limit: MAX_MATCHES,
        };
        let text = matcher.query.text.as_str();
        let cancelled = || cancel.is_cancelled();
        let result = match view {
            DumpView::Hex(view) => view.find(body.reader(0), text, &options, &cancelled)?,
            DumpView::Base64(view) => view.find(body.reader(0), text, &options, &cancelled)?,
        };
        // Two ways to read the query can find the same place.
        let mut end = 0;
        let mut ranges = result.ranges;
        ranges.retain(|range| {
            let keep = range.start >= end && range.end > range.start;
            if keep {
                end = range.end;
            }
            keep
        });
        ranges.truncate(MAX_MATCHES);
        let summary = Summary {
            matches: ranges.len(),
            capped: result.is_partial,
        };
        if !ranges.is_empty() {
            found(ranges);
        }
        return Ok(summary);
    }
    let mut scratch = Vec::new();
    let mut total = 0;
    let mut capped = false;
    // Matches start at or after this point.
    let mut at = 0u64;
    let mut extra = matcher.overlap;
    while at < document.len() && !capped {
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
            while !cancel.is_cancelled()
                && let Some(m) = matcher.regex.find_at(bytes, from)
            {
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
                if total + batch.len() == MAX_MATCHES {
                    capped = true;
                    break;
                }
                let stop = base + m.end() as u64;
                batch.push(start..stop);
                from = m.end();
                next = next.max(stop);
            }
        })?;
        if cancel.is_cancelled() {
            return Err(JobError::Cancelled);
        }
        total += batch.len();
        if !batch.is_empty() {
            found(batch);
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
        capped,
    })
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::single_range_in_vec_init
)]
mod tests {
    use super::*;
    use crate::text::Source;

    fn run(text: &str, query: Query) -> Vec<Range<u64>> {
        let source = Source::from_vec(text.as_bytes().to_vec());
        let document = Document::open(source, None, &Cancel::new()).unwrap();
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
    fn an_expression_that_would_be_slow_is_refused_or_fast() {
        // A megabyte took 60 seconds, without a chance to cancel it.
        let text = "ab \"cd\" {e: 12}, ".repeat(30_000);
        for (expression, works) in [
            (".{9}{1,999}\\w\\n\\$", false),
            ("(\\w|.){1,2500}\\w\\n\\$", true),
            ("\\w{1,50}zz", true),
            (".{1,999}zz", true),
        ] {
            let q = Query {
                regex: true,
                ..query(expression)
            };
            let error = Matcher::new(&q).err();
            assert_eq!(error.is_none(), works, "{expression}: {error:?}");
            if works {
                let start = std::time::Instant::now();
                assert_eq!(run(&text, q), []);
                let took = start.elapsed();
                assert!(took.as_secs() < 5, "{expression} took {took:?}");
            } else {
                assert_eq!(error.as_deref(), Some("The expression is too large"));
            }
        }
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
    fn exactly_as_many_matches_as_are_counted_is_not_too_many() {
        for extra in [0, 1, 2] {
            // In the second block, too: a block holds 80,000 of these.
            let text = "needle       ".repeat(MAX_MATCHES + extra);
            let source = Source::from_vec(text.into_bytes());
            let document = Document::open(source, None, &Cancel::new()).unwrap();
            let matcher = Matcher::new(&query("needle")).unwrap();
            let mut last = 0..0;
            let summary = search(&document, &matcher, &Cancel::new(), |batch| {
                last = batch.last().cloned().unwrap();
            })
            .unwrap();
            assert_eq!(summary.matches, MAX_MATCHES);
            assert_eq!(summary.capped, extra > 0, "{extra} more");
            assert_eq!(last.start, (MAX_MATCHES as u64 - 1) * 13);
        }
    }

    #[test]
    fn a_search_stops_soon_after_it_was_cancelled() {
        // Every match reads the rest of the block: minutes for one block.
        let slow = Query {
            regex: true,
            case_sensitive: true,
            ..query(".*[^A-Z]|[A-Z]")
        };
        // No match at all, but an empty one between any two letters.
        let empty = Query {
            regex: true,
            ..query("z*")
        };
        for (query, bytes) in [(slow, BLOCK + 1000), (empty, 64 * BLOCK)] {
            let source = Source::from_vec(vec![b'A'; bytes]);
            let document = Document::open(source, None, &Cancel::new()).unwrap();
            let matcher = Matcher::new(&query).unwrap();
            let cancel = Cancel::new();
            let other = cancel.clone();
            let job = std::thread::spawn(move || search(&document, &matcher, &other, |_| ()));
            std::thread::sleep(std::time::Duration::from_millis(30));
            cancel.cancel();
            let asked = std::time::Instant::now();
            while !job.is_finished() && asked.elapsed().as_secs() < 5 {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(job.is_finished(), "still searching after 5 seconds");
            assert!(matches!(job.join().unwrap(), Err(JobError::Cancelled)));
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
