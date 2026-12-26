//! Finds `{{variables}}` and `:path` variables in a value.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// `{{name}}`
    Variable,
    /// `:name` in the path of a URL.
    Path,
}

/// One variable. `range` covers the whole token, `name` only the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub range: Range<usize>,
    pub name: Range<usize>,
}

/// Finds all variables. `url` also looks for path variables.
pub fn scan(value: &str, url: bool) -> Vec<Token> {
    let mut tokens = braces(value);
    if url {
        path(value, &mut tokens);
        tokens.sort_by_key(|t| t.range.start);
    }
    tokens
}

fn braces(value: &str) -> Vec<Token> {
    let bytes = value.as_bytes();
    let mut tokens = Vec::new();
    let mut open = None;
    let mut i = 0;
    while i + 1 < bytes.len() {
        match (bytes[i], bytes[i + 1]) {
            // `{{{x}}}` belongs to the innermost pair, like in Postman.
            (b'{', b'{') => {
                open = Some(i);
                i += if bytes.get(i + 2) == Some(&b'{') {
                    1
                } else {
                    2
                };
            }
            (b'}', b'}') => {
                if let Some(start) = open.take()
                    && i > start + 2
                {
                    tokens.push(Token {
                        kind: TokenKind::Variable,
                        range: start..i + 2,
                        name: start + 2..i,
                    });
                }
                i += 2;
            }
            // A single brace ends the search for the current name.
            (b'{' | b'}', _) => {
                open = None;
                i += 1;
            }
            _ => i += 1,
        }
    }
    tokens
}

fn path(value: &str, tokens: &mut Vec<Token>) {
    let end = value.find(['?', '#']).unwrap_or(value.len());
    let mut from = 0;
    while let Some(found) = value[from..end].find("/:") {
        let start = from + found + 1;
        let stop = value[start..end].find('/').map_or(end, |n| start + n);
        if stop > start + 1
            && !tokens
                .iter()
                .any(|t| t.range.start < stop && start < t.range.end)
        {
            tokens.push(Token {
                kind: TokenKind::Path,
                range: start..stop,
                name: start + 1..stop,
            });
        }
        from = stop;
    }
}

/// The unfinished `{{name` that ends at the cursor, for autocomplete.
/// Returns the range of the text typed after the braces.
pub fn completion(value: &str, cursor: usize) -> Option<Range<usize>> {
    let before = value.get(..cursor)?;
    let open = before.rfind("{{")?;
    let query = open + 2..cursor;
    (!before[query.clone()].contains(['{', '}'])).then_some(query)
}

/// The variable that contains the cursor, both edges included.
pub fn token_at(tokens: &[Token], cursor: usize) -> Option<&Token> {
    tokens
        .iter()
        .find(|t| t.range.start <= cursor && cursor <= t.range.end)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn names(value: &str, url: bool) -> Vec<&str> {
        scan(value, url)
            .into_iter()
            .map(|t| &value[t.name])
            .collect()
    }

    #[test]
    fn finds_variables() {
        assert_eq!(names("{{baseUrl}}/a/{{id}}", true), ["baseUrl", "id"]);
        assert_eq!(names("{{ $guid }}", false), [" $guid "]);
        assert_eq!(names("{{変数}}x{{名}}", false), ["変数", "名"]);
        assert!(names("{{}} {{a} }} {b}} {{", false).is_empty());
        assert_eq!(names("{{{x}}}", false), ["x"]);
        assert_eq!(names("{{a{{b}}", false), ["b"]);
    }

    #[test]
    fn finds_path_variables_only_in_the_path() {
        assert_eq!(
            names("{{baseUrl}}/products/:id?x=/:no#/:no", true),
            ["baseUrl", "id"]
        );
        assert_eq!(names("http://h:8080/:a/b/:cé", true), ["a", "cé"]);
        assert!(names("/a/:/b", true).is_empty());
        assert!(names("/:id", false).is_empty());
        assert_eq!(names("/:{{x}}", true), ["x"]);
    }

    #[test]
    fn finds_what_to_complete() {
        assert_eq!(completion("a/{{ba", 6), Some(4..6));
        assert_eq!(completion("a/{{", 4), Some(4..4));
        assert_eq!(completion("a/{{b}}", 7), None);
        assert_eq!(completion("{{a}} b", 7), None);
        assert_eq!(completion("é{{日", 7), Some(4..7));
        // An offset inside a character is not a crash.
        assert_eq!(completion("é", 1), None);
    }
}
