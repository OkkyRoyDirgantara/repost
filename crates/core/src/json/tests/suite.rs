//! JSONTestSuite (MIT, see testdata/JSONTestSuite/LICENSE) and a comparison with `JSON.parse`.
//!
//! The answers of Node are recorded in `testdata/node_answers.txt`. To make them again:
//!
//! ```text
//! JSON_CASES_OUT=/tmp/cases.bin cargo test -p api-core --lib json::tests::suite::write_node_cases -- --ignored
//! node crates/core/src/json/testdata/node_answers.mjs /tmp/cases.bin <path to liquid-json 0.3.1>/lib/bomb.js \
//!   > crates/core/src/json/testdata/node_answers.txt
//! ```
//!
//! `JSON_CASES=200000` makes more cases; `JSON_NODE_ANSWERS=<file>` compares with another file.

use std::fmt::Write as _;
use std::fs;

use super::testdata;
use crate::json::{Encoding, Value, decode, from_bytes, parse, to_string};

fn suite_files() -> Vec<(String, Vec<u8>)> {
    let dir = testdata().join("JSONTestSuite/test_parsing");
    let mut files: Vec<(String, Vec<u8>)> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read(&path).unwrap())
        })
        .collect();
    files.sort();
    files
}

#[test]
fn json_test_suite() {
    let (mut yes, mut no) = (0, 0);
    for (name, bytes) in suite_files() {
        let accepted = from_bytes(&bytes).is_ok();
        match &name[..2] {
            "y_" => {
                assert!(accepted, "{name} must be accepted");
                yes += 1;
            }
            "n_" => {
                assert!(!accepted, "{name} must be refused");
                no += 1;
            }
            // "i_": parsers may do either.
            _ => {}
        }
    }
    assert_eq!((yes, no), (95, 188));
}

/// Small deterministic generator, so every run tests the same cases.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 32) as usize) % n
    }
}

const TOKENS: &[&[u8]] = &[
    b"{",
    b"}",
    b"[",
    b"]",
    b",",
    b":",
    b"\"",
    b"\\",
    b"\\u",
    b"\\ud800",
    b"\\udc00",
    b"\\ud83d\\ude00",
    b"null",
    b"true",
    b"0",
    b"-",
    b".",
    b"1E5",
    b"1e400",
    b"-0",
    b"1.0",
    b"e",
    b"+",
    b" ",
    b"\t",
    b"\n",
    b"\r",
    b"\x00",
    b"\x1f",
    b"\x7f",
    b"\xff",
    b"\xc3",
    b"\xed\xa0\x80",
    b"\xe2\x80\xa8",
    b"\xf0\x9f\x98\x80",
    b"\xef\xbb\xbf",
    b"//",
    b"/*",
    b"'",
    b"\"a\":1,\"a\":2,",
    b"\"2\":0,\"1\":0,",
    b"\"__proto__\":{},",
    b"12345678901234567890123",
    b"\\/",
    b"\xc2\xa0",
];

/// Documents in the shape of a collection, so that the damage also hits realistic text.
const SEEDS: &[&str] = &[
    r#"{"info":{"_postman_id":"0f1e","name":"A","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"item":[{"name":"F","item":[{"name":"R","request":{"method":"GET","header":[{"key":"Accept","value":"*/*","disabled":true}],"url":{"raw":"{{base}}/a/:id?x=1","host":["{{base}}"],"path":["a",":id"],"query":[{"key":"x","value":"1"}],"variable":[{"key":"id","value":"7"}]}},"response":[]}]}],"variable":[{"key":"base","value":"https://a.b","type":"string"}]}"#,
    r#"{"item":[{"request":"https://a.b/c","x":1E5,"y":[1.0,-0,1234567890123456789012345],"z":"\ud800"}],"info":{"name":"n"},"a":1,"a":2}"#,
    r#"[{"id":1,"total":12.50,"label":"é😀\u2028","ok":true,"tag":null,"p":[1,2,3],"":{"":[]}}]"#,
    "{\n\t\"event\": [\n\t\t{\n\t\t\t\"listen\": \"test\",\n\t\t\t\"script\": {\n\t\t\t\t\"exec\": [\n\t\t\t\t\t\"pm.test('ok', () => {});\"\n\t\t\t\t]\n\t\t\t}\n\t\t}\n\t]\n}",
];

fn cases(count: usize) -> Vec<Vec<u8>> {
    // Valid documents several times, so that not almost every case is refused.
    let mut seeds: Vec<Vec<u8>> = Vec::new();
    for (name, bytes) in suite_files() {
        if bytes.is_empty() || bytes.len() >= 3000 {
            continue;
        }
        let copies = if name.starts_with("y_") { 3 } else { 1 };
        seeds.extend(std::iter::repeat_n(bytes, copies));
    }
    for text in SEEDS {
        seeds.extend(std::iter::repeat_n(text.as_bytes().to_vec(), 40));
    }
    let mut rng = Rng(0x5EED_0005);
    (0..count)
        .map(|i| {
            let mut case = seeds[if i < seeds.len() {
                i
            } else {
                rng.below(seeds.len())
            }]
            .clone();
            let edits = if i < seeds.len() { 0 } else { 1 + rng.below(3) };
            for _ in 0..edits {
                let at = rng.below(case.len() + 1);
                let to = (at + rng.below(6)).min(case.len());
                let token = TOKENS[rng.below(TOKENS.len())].iter().copied();
                match rng.below(4) {
                    0 => drop(case.drain(at..to)),
                    1 => drop(case.splice(at..to, token)),
                    _ => drop(case.splice(at..at, token)),
                }
            }
            case
        })
        .collect()
}

/// What JavaScript sees of a value, in the same notation as `node_answers.mjs`.
fn canonical(value: &Value, out: &mut String) {
    let hex = |units: Vec<u16>| units.iter().map(|u| format!("{u:04x}")).collect::<String>();
    match value {
        Value::Null => out.push('n'),
        Value::Bool(b) => out.push(if *b { 't' } else { 'f' }),
        Value::Number(n) => write!(out, "d{:016x}", n.as_f64().to_bits()).unwrap(),
        Value::String(s) => write!(out, "s{};", hex(s.encode_utf16())).unwrap(),
        Value::Array(items) => {
            out.push('[');
            items.iter().for_each(|v| canonical(v, out));
            out.push(']');
        }
        Value::Object(object) => {
            // Later duplicates replace earlier ones.
            let last: std::collections::BTreeMap<_, _> = object
                .iter()
                .map(|(k, v)| (hex(k.encode_utf16()), v))
                .collect();
            out.push('{');
            for (key, value) in last {
                write!(out, "{key}:").unwrap();
                canonical(value, out);
            }
            out.push('}');
        }
    }
}

/// The answers are stored as a hash, because the notation itself is long.
fn fnv(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn count() -> usize {
    std::env::var("JSON_CASES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_000)
}

#[test]
#[ignore = "writes the input for node_answers.mjs; needs JSON_CASES_OUT"]
fn write_node_cases() {
    let out = std::env::var("JSON_CASES_OUT").expect("JSON_CASES_OUT");
    let mut file = Vec::new();
    for case in cases(count()) {
        file.extend((case.len() as u32).to_le_bytes());
        file.extend(case);
    }
    fs::write(out, file).unwrap();
}

#[test]
fn judges_damaged_text_like_node() {
    let answers = match std::env::var("JSON_NODE_ANSWERS") {
        Ok(path) => fs::read_to_string(path).unwrap(),
        Err(_) => fs::read_to_string(testdata().join("node_answers.txt")).unwrap(),
    };
    let answers: Vec<&str> = answers.lines().collect();
    let cases = cases(answers.len());
    let (mut same, mut refused, mut utf16) = (0, 0, 0);
    for (case, answer) in cases.iter().zip(&answers) {
        if decode(case).encoding != Encoding::Utf8 {
            utf16 += 1; // We read UTF-16, Node's 'utf8' does not.
            continue;
        }
        let ours = from_bytes(case).ok().map(|tree| {
            assert!(parse(&to_string(&tree)).unwrap() == tree);
            let mut text = String::new();
            canonical(&tree, &mut text);
            fnv(&text)
        });
        match (ours.as_deref(), *answer) {
            (None, "refused") => refused += 1,
            (Some(ours), node) if ours == node => same += 1,
            (ours, node) => panic!(
                "different: ours accepted = {}, node accepted = {}, input {:?}",
                ours.is_some(),
                node != "refused",
                String::from_utf8_lossy(&case[..case.len().min(300)])
            ),
        }
    }
    println!("same value: {same}, both refuse: {refused}, UTF-16 only ours: {utf16}");
    assert!(answers.len() >= 20_000, "{}", answers.len());
    assert!(same > answers.len() / 10 && refused > answers.len() / 10);
}
