//! Opens, shows, searches, copies and drops bodies without a window, to see
//! whether memory goes back: `memory_loop <mode> [rounds] [first size]`.
//!
//! - `pieces`: a JSON body of 3 to 4 MB that arrives in parts and is kept in
//!   pieces of 1 MiB, shown in every format. This is what the viewer does.
//! - `xml`: the same with an XML body, which is formatted from one block.
//! - `block`: the JSON body collected in one growing vector first, as the
//!   spike did. Shows what the pieces are for.
//! - `shared`: the body stays in that one vector and is read in place.
//! - `editor`: texts of 2 to 4 MB set into the code editor.
//! - `large`: the 100 MB files, read from disk.
//!
//! Every round uses another size within one megabyte, as responses do.

#[path = "../tests/support/mod.rs"]
mod support;

use std::fmt::Write as _;
use std::fs::File;
use std::sync::Arc;

use api_editor::code::{Editor, Language as Mode, Look};
use api_editor::text::{
    Body, BodyFormat, Cancel, Matcher, MemoryWriter, Query, Source, ViewOptions, open, search,
};
use api_editor::view::{BigText, Copied};
use api_ui_kit::tokens;
use support::{fixtures as fx, mem};

type Any = Box<dyn std::error::Error>;

/// Everything the response panel does with one body.
fn show(body: &Body, options: &ViewOptions) -> Result<(), Any> {
    let cancel = Cancel::new();
    let matcher = Matcher::new(&Query {
        text: "harbor".into(),
        ..Query::default()
    })?;
    for format in [
        body.format,
        BodyFormat::Raw,
        BodyFormat::Hex,
        BodyFormat::Base64,
    ] {
        let opened = open(body, format, options, &cancel)?;
        let mut text = BigText::new(Arc::new(opened.document));
        let mut matches = Vec::new();
        search(&text.document(), &matcher, &cancel, |batch| {
            matches.extend(batch)
        })?;
        text.add_matches(matches);
        text.go_to_match(true);
        // Everything is copied, but to nowhere.
        text.select_all();
        if let Copied::Text(copied) = text.copy() {
            std::hint::black_box(copied.len());
        }
    }
    Ok(())
}

fn xml_into(out: &mut String, bytes: usize) {
    out.clear();
    out.push_str("<orders>");
    let mut n = 0;
    while out.len() < bytes {
        let _ = write!(
            out,
            "<order id=\"{n}\"><name>harbor {n}</name><note>copper &amp; violet</note></order>"
        );
        n += 1;
    }
    out.push_str("</orders>");
}

/// `text` is the test data of the round. It is one buffer that never grows,
/// so that the loop itself keeps no memory.
fn round(mode: &str, size: usize, options: &ViewOptions, text: &mut String) -> Result<(), Any> {
    match mode {
        "pieces" | "xml" => {
            let kind = if mode == "xml" {
                xml_into(text, size);
                "application/xml"
            } else {
                fx::minified_into(text, size);
                "application/json"
            };
            // Arrives in parts, like a response.
            let mut writer = MemoryWriter::new();
            for part in text.as_bytes().chunks(16 * 1024) {
                writer.push(part);
            }
            show(&Body::new(writer.finish(), Some(kind)), options)?;
        }
        "block" | "shared" => {
            fx::minified_into(text, size);
            let mut body = Vec::new();
            for part in text.as_bytes().chunks(16 * 1024) {
                body.extend_from_slice(part);
            }
            let source = if mode == "shared" {
                Source::from_shared(body)
            } else {
                Source::from_vec(body)
            };
            show(&Body::new(source, Some("application/json")), options)?;
        }
        "editor" => {
            text.clear();
            text.push_str("[\n");
            while text.len() < size {
                let n = text.len();
                let _ = writeln!(text, "  {{\"id\": {n}, \"name\": \"harbor {n}\"}},");
            }
            text.push_str("  null\n]");
            let mut editor = Editor::new(text, Mode::Json, &Look::new(&tokens::LIGHT));
            let _ = editor.insert("x");
            let _ = editor.beautify();
            std::hint::black_box(editor.text().len());
        }
        "large" => {
            for path in [
                fx::json_100_formatted()?,
                fx::json_100_one_line()?,
                fx::json_10_one_line()?,
            ] {
                let source = Source::from_file(File::open(&path)?, None)?;
                let body = Body::new(source, Some("application/json"));
                let format = if path == fx::json_10_one_line()? {
                    BodyFormat::Json
                } else {
                    BodyFormat::Raw
                };
                let opened = open(&body, format, options, &Cancel::new())?;
                std::hint::black_box(opened.document.lines());
            }
        }
        other => return Err(format!("no such mode: {other}").into()),
    }
    Ok(())
}

fn main() -> Result<(), Any> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map_or("pieces", String::as_str);
    let rounds: usize = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(60);
    let base: usize = args
        .get(2)
        .and_then(|n| n.parse().ok())
        .unwrap_or(3_000_000);
    let options = ViewOptions::new(fx::temp_dir());
    println!("{mode}, {rounds} rounds, bodies from {base} bytes");
    println!("{}", mem::line("start"));
    let mut text = String::with_capacity(16 << 20);
    for n in 1..=rounds {
        // Another size every time, in no order, within one megabyte.
        let size = base + (n * 7919 % 1009) * 1000 + n;
        round(mode, size, &options, &mut text)?;
        if [1, 5, 20, 40, 60, 100, 200, 300].contains(&n) || n == rounds {
            println!("{}", mem::line(&format!("round {n}, all closed")));
        }
    }
    std::thread::sleep(std::time::Duration::from_secs(2));
    println!("{}", mem::line("two seconds later"));
    let _ = std::fs::remove_dir_all(fx::temp_dir());
    Ok(())
}
