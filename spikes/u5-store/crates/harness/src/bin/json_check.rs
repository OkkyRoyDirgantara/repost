//! Round trip over official files, JSONTestSuite, and a comparison with Node.
//! Usage: json_check fixtures | suite | make-cases N | compare

use harness::{Rng, json_files, spike_dir};
use json_tree::{Encoding, Indent, Value, decode, from_bytes, parse, to_string, to_writer_string};
use std::{fmt::Write as _, fs};

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("fixtures") => fixtures(),
        Some("suite") => suite(),
        Some("make-cases") => make_cases(std::env::args().nth(2).and_then(|n| n.parse().ok()).unwrap_or(1000)),
        Some("compare") => compare(),
        _ => panic!("fixtures | suite | make-cases N | compare"),
    }
}

/// Every official file: parse, write, parse again, same tree. Also writes our
/// tab layout to out/tab so that Node can compare it with JSON.stringify.
fn fixtures() {
    let root = spike_dir();
    let out = root.join("out/tab");
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).expect("out");
    let (mut ok, mut same_bytes, mut refused) = (0, 0, Vec::new());
    let mut index = String::new();
    for repo in ["newman", "schemas"] {
        for path in json_files(&root.join("corpus").join(repo)) {
            let bytes = fs::read(&path).expect("read");
            let name = path.strip_prefix(root.join("corpus")).expect("prefix").display().to_string();
            let tree = match from_bytes(&bytes) {
                Ok(tree) => tree,
                Err(e) => {
                    refused.push(format!("{name}: {e}"));
                    continue;
                }
            };
            for indent in [Indent::Compact, Indent::Tab, Indent::Spaces(2)] {
                let text = to_writer_string(&tree, indent);
                assert!(parse(&text).expect("our own output") == tree, "{name} changed");
            }
            // Bonus, not required: equal to the byte when the file has a standard layout.
            let text = decode(&bytes).text.into_owned();
            let same = [Indent::Compact, Indent::Tab, Indent::Spaces(2), Indent::Spaces(4)]
                .iter()
                .any(|i| to_writer_string(&tree, *i) == text.trim_end());
            same_bytes += usize::from(same);
            fs::write(out.join(format!("{ok}.json")), to_writer_string(&tree, Indent::Tab)).expect("write");
            writeln!(index, "{ok}\t{}", path.display()).expect("string");
            ok += 1;
        }
    }
    fs::write(out.join("index.tsv"), index).expect("index");
    println!("same tree after round trip: {ok}\nalso equal to the byte: {same_bytes}\nrefused: {}", refused.len());
    refused.iter().for_each(|r| println!("  {r}"));
}

fn suite() {
    let (mut yes, mut no, mut wrong) = (0, 0, 0);
    let mut either = Vec::new();
    for path in json_files(&spike_dir().join("corpus/jsontestsuite/test_parsing")) {
        let name = path.file_name().expect("name").to_string_lossy().into_owned();
        let accepted = from_bytes(&fs::read(&path).expect("read")).is_ok();
        match (&name[..2], accepted) {
            ("y_", true) => yes += 1,
            ("n_", false) => no += 1,
            ("i_", _) => either.push(format!("{} {name}", if accepted { "accept" } else { "refuse" })),
            _ => {
                wrong += 1;
                println!("WRONG {name}: accepted = {accepted}");
            }
        }
    }
    println!("must accept: {yes} ok, must refuse: {no} ok, wrong: {wrong}");
    either.iter().for_each(|e| println!("  {e}"));
}

const TOKENS: &[&[u8]] = &[
    b"{", b"}", b"[", b"]", b",", b":", b"\"", b"\\", b"\\u", b"\\ud800", b"\\udc00", b"\\ud83d\\ude00", b"null",
    b"true", b"0", b"-", b".", b"1E5", b"1e400", b"-0", b"1.0", b"e", b"+", b" ", b"\t", b"\n", b"\r", b"\x00", b"\x1f",
    b"\x7f", b"\xff", b"\xc3", b"\xed\xa0\x80", b"\xe2\x80\xa8", b"\xf0\x9f\x98\x80", b"\xef\xbb\xbf", b"//", b"/*",
    b"'", b"\"a\":1,\"a\":2,", b"\"2\":0,\"1\":0,", b"\"__proto__\":{},", b"12345678901234567890123", b"\\/", b"\xc2\xa0",
];

fn make_cases(count: usize) {
    let root = spike_dir();
    let mut seeds: Vec<Vec<u8>> = ["newman", "schemas"]
        .iter()
        .flat_map(|r| json_files(&root.join("corpus").join(r)))
        .map(|p| fs::read(p).expect("read"))
        .filter(|b| b.len() < 3000)
        .collect();
    seeds.extend(json_files(&root.join("corpus/jsontestsuite/test_parsing")).iter().map(|p| fs::read(p).expect("read")).filter(|b| b.len() < 3000));
    let mut rng = Rng(0x5EED_0005);
    let mut file = Vec::new();
    for i in 0..count {
        let mut case = seeds[if i < seeds.len() { i } else { rng.below(seeds.len()) }].clone();
        let edits = if i < seeds.len() { 0 } else { 1 + rng.below(3) };
        for _ in 0..edits {
            let at = rng.below(case.len() + 1);
            let to = (at + rng.below(6)).min(case.len());
            match rng.below(4) {
                0 => drop(case.drain(at..to)),
                1 => drop(case.splice(at..to, TOKENS[rng.below(TOKENS.len())].iter().copied())),
                _ => drop(case.splice(at..at, TOKENS[rng.below(TOKENS.len())].iter().copied())),
            }
        }
        file.extend((case.len() as u32).to_le_bytes());
        file.extend(case);
    }
    fs::write(root.join("out/cases.bin"), file).expect("write");
    println!("{count} cases from {} seeds", seeds.len());
}

/// Same notation as scripts/json_node.mjs: what JavaScript sees of a value.
fn canonical(value: &Value, out: &mut String) {
    let hex = |units: Vec<u16>| units.iter().map(|u| format!("{u:04x}")).collect::<String>();
    match value {
        Value::Null => out.push('n'),
        Value::Bool(b) => out.push(if *b { 't' } else { 'f' }),
        Value::Number(n) => write!(out, "d{:016x}", n.as_f64().to_bits()).expect("string"),
        Value::String(s) => write!(out, "s{};", hex(s.encode_utf16())).expect("string"),
        Value::Array(items) => {
            out.push('[');
            items.iter().for_each(|v| canonical(v, out));
            out.push(']');
        }
        Value::Object(object) => {
            // Later duplicates replace earlier ones.
            let last: std::collections::BTreeMap<_, _> = object.iter().map(|(k, v)| (hex(k.encode_utf16()), v)).collect();
            out.push('{');
            for (key, value) in last {
                write!(out, "{key}:").expect("string");
                canonical(value, out);
            }
            out.push('}');
        }
    }
}

fn compare() {
    let root = spike_dir();
    let cases = fs::read(root.join("out/cases.bin")).expect("cases");
    let answers = fs::read_to_string(root.join("out/answers.txt")).expect("answers");
    let (mut at, mut both_ok, mut both_no, mut utf16, mut different) = (0, 0, 0, 0, 0);
    for answer in answers.lines() {
        let len = u32::from_le_bytes(cases[at..at + 4].try_into().expect("4")) as usize;
        let case = &cases[at + 4..at + 4 + len];
        at += 4 + len;
        if decode(case).encoding != Encoding::Utf8 {
            utf16 += 1; // We read UTF-16, Node's 'utf8' does not.
            continue;
        }
        let ours = from_bytes(case).ok().map(|tree| {
            assert!(parse(&to_string(&tree)).expect("own output") == tree);
            let mut text = String::new();
            canonical(&tree, &mut text);
            text
        });
        match (ours, answer) {
            (None, "refused") => both_no += 1,
            (Some(a), b) if a == b => both_ok += 1,
            (ours, _) => {
                different += 1;
                if different <= 10 {
                    println!("DIFFERENT ours={} node={} {:?}", ours.is_some(), answer != "refused", String::from_utf8_lossy(&case[..len.min(300)]));
                }
            }
        }
    }
    println!("same value: {both_ok}, both refuse: {both_no}, UTF-16 only ours: {utf16}, different: {different}");
}
