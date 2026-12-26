#![allow(clippy::unwrap_used, clippy::panic)]

use base64::engine::general_purpose::{STANDARD, URL_SAFE};
use proptest::prelude::*;

use super::*;

fn masker(secrets: &[&str]) -> Masker {
    Masker::new(secrets)
}

#[test]
fn plain_text() {
    let masker = masker(&["hunter2", "s3cret", "p\u{e4}ss w\u{f6}rt"]);
    for (text, masked) in [
        ("", ""),
        ("nothing here", "nothing here"),
        ("hunter2", "••••"),
        ("a hunter2 b s3cret!", "a •••• b ••••!"),
        ("hunter2s3cret", "••••"),
        ("hunter", "hunter"),
        ("\u{e9}p\u{e4}ss w\u{f6}rt\u{e9}", "\u{e9}••••\u{e9}"),
        ("p\u{e4}ss+w\u{f6}rt", "••••"),
    ] {
        assert_eq!(masker.text(text), masked);
        assert_eq!(masker.bytes(text.as_bytes()), masked.as_bytes());
    }
}

#[test]
fn overlapping_secrets_are_hidden_completely() {
    let masker = masker(&["abcdef", "defghi", "cdef", "bcdefgh"]);
    assert_eq!(masker.text("xabcdefghix"), "x••••x");
    assert_eq!(masker.text("xabcdefx"), "x••••x");
    assert_eq!(masker.text("xcdefx"), "x••••x");
}

#[test]
fn encoded_forms() {
    let secret = "a/b+c \"d\"\\\n\u{e9}\u{1f511}%&";
    let masker = masker(&[secret]);
    for (text, masked) in [
        // encodeURIComponent, form encoding, lower case, and everything encoded.
        (
            "k=a%2Fb%2Bc%20%22d%22%5C%0A%C3%A9%F0%9F%94%91%25%26&z",
            "k=••••&z",
        ),
        (
            "k=a%2fb%2bc+%22d%22%5c%0a%c3%a9%f0%9f%94%91%25%26&z",
            "k=••••&z",
        ),
        (
            "k=a/b+c%20%22d%22%5C%0A%C3%A9%F0%9F%94%91%25&&z",
            "k=••••&z",
        ),
        // JSON, with and without escapes that are not needed.
        (r#"{"k":"a/b+c \"d\"\\\né🔑%&"}"#, r#"{"k":"••••"}"#),
        (
            r#"{"k":"a\/b\u002bc \u0022d\u0022\u005C\u000a\u00e9\ud83d\udd11\u0025&"}"#,
            r#"{"k":"••••"}"#,
        ),
        // Percent-encoded inside of JSON.
        (
            r#""a\/b%2Bc%20%22d%22%5C%0A%C3%A9%F0%9F%94%91%25%26""#,
            r#""••••""#,
        ),
        // Escapes that stand for something else, or for nothing.
        (r"\u00e \ud83d \x %zz % \", r"\u00e \ud83d \x %zz % \"),
    ] {
        assert_eq!(masker.text(text), masked);
    }
}

/// A secret in base64 has a `+` now and then.
#[test]
fn a_plus_that_was_read_as_a_space() {
    let masker = masker(&["tok/en+va+lue="]);
    for text in [
        "t=tok/en+va+lue=",
        "t=tok%2Fen%20va%20lue%3D",
        "tok/en va lue=",
    ] {
        let start = if text.starts_with("t=") { "t=" } else { "" };
        assert_eq!(masker.text(text), format!("{start}••••"), "{text}");
    }
}

#[test]
fn base64_in_every_position() {
    for secret in ["abcd", "hunter2", "\u{fffd}\u{ffff}???>>>", "0123456789"] {
        let masker = masker(&[secret]);
        for before in 0..5 {
            for after in 0..5 {
                let data = ["u".repeat(before), secret.to_owned(), "v".repeat(after)].concat();
                for text in [STANDARD.encode(&data), URL_SAFE.encode(&data)] {
                    let masked = masker.text(&format!("Basic {text} end"));
                    assert!(masked.starts_with("Basic ") && masked.ends_with(" end"));
                    // What is left must not contain any bit of the secret.
                    let kept = masked
                        .replace("Basic ", "")
                        .replace(" end", "")
                        .replace('=', "");
                    let kept_chars = kept.replace(MASK, "").len();
                    assert!(kept.contains(MASK), "{secret} {before} {after}: {masked}");
                    assert!(
                        kept_chars <= before * 8 / 6 + (after * 8).div_ceil(6),
                        "{masked}"
                    );
                    let escaped = text
                        .replace('+', "%2B")
                        .replace('/', "%2F")
                        .replace('=', "%3D");
                    assert!(masker.text(&escaped).contains(MASK), "{escaped}");
                }
            }
        }
    }
}

/// The first and last character of a base64 form are only hidden when they are base64 as well.
#[test]
fn neighbours_of_a_base64_form_stay() {
    let masker = masker(&["hunter2"]);
    for before in ["\"", " ", "\u{e9}", "\u{1f511}", "=", ""] {
        for after in ["\"", " ", "\u{e9}", "\u{1f511}", "=", ""] {
            for (form, _, _) in base64_forms(b"hunter2") {
                assert_eq!(
                    masker.text(&format!("{before}{form}{after}")),
                    format!("{before}{MASK}{after}")
                );
                assert_eq!(
                    masker
                        .text(&format!("{before}A{form}{after}"))
                        .matches(MASK)
                        .count(),
                    1
                );
            }
        }
    }
}

#[test]
fn a_shorter_secret_inside_of_a_longer_one_hides_its_last_character() {
    // The end of the first secret is what base64 makes of the second one.
    let form = base64_forms(b"cdefg")
        .into_iter()
        .find(|(_, before, after)| !before && *after);
    let (form, _, _) = form.unwrap();
    let masker = Masker::new([format!("zz{form}"), "cdefg".to_owned()]);
    assert_eq!(masker.text(&format!("zz{form}c.")), "••••.");
}

#[test]
fn short_secrets_only_at_known_positions() {
    let one = |range: Range<usize>| Vec::from_iter(std::iter::once(range));
    let masker = masker(&["abc", "", "\u{1f511}\u{1f511}\u{1f511}", "long secret"]);
    assert_eq!(
        masker.text("abc \u{1f511}\u{1f511}\u{1f511}"),
        "abc \u{1f511}\u{1f511}\u{1f511}"
    );
    assert_eq!(
        masker.text_with_known("id=abc&x=abc", &one(3..6)),
        "id=••••&x=abc"
    );
    let known = [0..1, 4..8, 6..9, 20..30, 5..5, Range { start: 9, end: 2 }];
    assert_eq!(masker.text_with_known("0123456789", &known), "••••123••••9");
    assert_eq!(
        masker.text_with_known("a long secret b", &one(0..3)),
        "•••• b"
    );
    // A position inside of a character hides the whole character.
    assert_eq!(
        masker.text_with_known("\u{e9}\u{e9}", &one(1..2)),
        "••••\u{e9}"
    );
}

#[test]
fn headers() {
    let masker = masker(&["hunter2"]);
    for name in ["Cookie", "set-cookie", "Proxy-Authorization"] {
        assert_eq!(masker.header(name, "a=b", false), MASK);
    }
    assert_eq!(masker.header("Authorization", "Basic dTpw", true), MASK);
    assert_eq!(masker.header("X-Key", "v", true), MASK);
    assert_eq!(masker.header("X-Other", "a hunter2", false), "a ••••");
}

#[test]
fn query_values_from_auth() {
    let masker = masker(&["hunter2"]);
    let keys = ["api key", "X-Amz-Signature"];
    for (url, masked) in [
        (
            "https://x.dev/a?b=1&api%20key=v&api+key=w#f",
            "https://x.dev/a?b=1&api%20key=••••&api+key=••••#f",
        ),
        (
            "/a?X-Amz-Signature=0f&c=hunter2",
            "/a?X-Amz-Signature=••••&c=••••",
        ),
        ("/api key=v?x", "/api key=v?x"),
        ("/a?api key", "/a?api key"),
        ("/a?api key=", "/a?api key="),
        ("/#?api key=v", "/#?api key=v"),
    ] {
        assert_eq!(masker.url(url, &keys), masked);
    }
    assert_eq!(
        masker.form("oauth_token=t&a=b", &["oauth_token"]),
        "oauth_token=••••&a=b"
    );
    assert_eq!(masker.url::<&str>("/a?b=c", &[]), "/a?b=c");
}

#[test]
fn stream_releases_data_early() {
    let mut stream = masker(&["hunter2"]).stream();
    let mut out = stream.push(&b"x".repeat(1000));
    assert!(out.len() > 950, "{}", out.len());
    out.extend(stream.push(b"hun"));
    out.extend(stream.push(b"ter"));
    out.extend(stream.push(b"2yy"));
    out.extend(stream.finish());
    assert_eq!(String::from_utf8(out).unwrap(), "x".repeat(1000) + "••••yy");

    let mut stream = Masker::new([""; 0]).stream();
    assert_eq!(stream.push(b"abc"), b"abc");
    assert_eq!(stream.finish(), b"");
}

#[test]
fn hides_everything_without_a_search() {
    let masker = Masker {
        search: Arc::new(Search::HideAll),
    };
    assert_eq!(masker.text("abc"), MASK);
    assert_eq!(masker.text(""), "");
    let mut stream = masker.stream();
    let out = [stream.push(b"a"), stream.push(b"b"), stream.finish()].concat();
    assert_eq!(out, MASK.as_bytes());
}

#[test]
fn many_secrets_and_long_text_take_linear_time() {
    let start = std::time::Instant::now();
    let mut secrets: Vec<String> = (0..2000).map(|n| format!("secret-number-{n}")).collect();
    secrets.extend((4..500).map(|n| "a".repeat(n)));
    let masker = Masker::new(&secrets);
    let text = "a".repeat(1_000_000);
    assert_eq!(masker.text(&text), MASK);
    assert_eq!(
        masker.text(&"secret-number-7 ".repeat(50_000)),
        "•••• ".repeat(50_000)
    );
    let mut stream = masker.stream();
    let written: usize = "%41\\u"
        .repeat(20_000)
        .bytes()
        .map(|b| stream.push(&[b]).len())
        .sum();
    assert!(written > 90_000);

    // One long secret keeps much data back, which must not be read again for every piece.
    let masker = Masker::new(["x".repeat(100_000)]);
    let mut stream = masker.stream();
    let written: usize = (0..300_000).map(|_| stream.push(b"y").len()).sum();
    assert!(written > 150_000);
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

#[test]
fn debug_output_has_no_secrets() {
    let masker = masker(&["hunter2"]);
    assert!(!format!("{masker:?} {:?}", masker.stream()).contains("hunter2"));
}

/// Marks every byte of every occurrence, without any cleverness.
fn naive(text: &str, secrets: &[String]) -> String {
    let mut hidden = vec![false; text.len()];
    for secret in secrets
        .iter()
        .filter(|secret| secret.chars().count() >= MIN_CHARS)
    {
        for at in 0..text.len() {
            if text.as_bytes()[at..].starts_with(secret.as_bytes()) {
                hidden[at..at + secret.len()].fill(true);
            }
        }
    }
    let mut out = String::new();
    for (at, c) in text.char_indices() {
        if !hidden[at] {
            out.push(c);
        } else if at == 0 || !hidden[at - 1] {
            out.push_str(MASK);
        }
    }
    out
}

proptest! {
    #[test]
    fn same_as_the_naive_search(
        secrets in prop::collection::vec("[ab\\u{e9}]{0,7}", 0..6),
        text in "[ab\\u{e9}]{0,60}",
    ) {
        prop_assert_eq!(Masker::new(&secrets).text(&text), naive(&text, &secrets));
    }

    #[test]
    fn pieces_give_the_same_as_the_whole(
        secrets in prop::collection::vec("[ab%\\\\n\\u{e9}]{4,8}", 0..4),
        text in "([ab%\\\\nu0-9]|%61|%C3|\\\\u0061|\\\\u00e9|\\\\ud83d\\\\udd11|YWFh|\\u{e9}){0,40}",
        sizes in prop::collection::vec(1usize..9, 1..40),
    ) {
        let masker = Masker::new(&secrets);
        let mut stream = masker.stream();
        let (mut out, mut rest) = (Vec::new(), text.as_bytes());
        for size in sizes.into_iter().cycle() {
            if rest.is_empty() {
                break;
            }
            let (piece, tail) = rest.split_at(size.min(rest.len()));
            out.extend(stream.push(piece));
            rest = tail;
        }
        out.extend(stream.finish());
        prop_assert_eq!(String::from_utf8(out).unwrap(), masker.text(&text));
    }

    #[test]
    fn any_encoding_is_found(
        secret in "[ -~\\u{e9}\\u{20ac}\\u{1f511}\\n]{4,12}",
        choices in prop::collection::vec(0u8..4, 48),
        before in "[xyz]{0,5}",
        after in "[xyz]{0,5}",
    ) {
        let masker = Masker::new([&secret]);
        // Percent-encodes some bytes and leaves the others.
        let mut choice = choices.iter().cycle();
        let mut percent = String::new();
        for c in secret.chars() {
            if *choice.next().unwrap() == 0 && !"% ".contains(c) {
                percent.push(c);
            } else {
                c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| percent += &format!("%{b:02x}"));
            }
        }
        // Writes some characters as \uXXXX and leaves the others to the JSON writer.
        let mut json = String::new();
        for c in secret.chars() {
            if *choice.next().unwrap() == 0 {
                c.encode_utf16(&mut [0; 2]).iter().for_each(|u| json += &format!("\\u{u:04X}"));
            } else {
                let quoted = serde_json::to_string(&c).unwrap();
                json += &quoted[1..quoted.len() - 1];
            }
        }
        for text in [secret.clone(), percent, json] {
            let masked = masker.text(&format!("{before}{text}{after}"));
            prop_assert_eq!(masked, format!("{before}{MASK}{after}"), "{}", text);
        }
    }
}
