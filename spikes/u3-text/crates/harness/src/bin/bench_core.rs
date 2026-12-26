//! Index, format, search and read costs of `bigtext-core`, without any UI.

use std::fs::File;
use std::path::Path;
use std::time::Instant;

use bigtext_core::json_format::Options;
use bigtext_core::search::{Matcher, Query, search};
use bigtext_core::{Cancel, Document, Source, Syntax};
use harness::fixtures::{self as fx, Random};
use harness::mem;

type Any = Box<dyn std::error::Error>;

fn time<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    println!(
        "  {label:<46} {:9.2} ms",
        start.elapsed().as_secs_f64() * 1e3
    );
    out
}

fn read_cost(name: &str, source: &Source) -> Result<(), Any> {
    // A screen of 50 rows, 256 bytes each, at random places.
    let mut r = Random::new(3);
    let mut scratch = Vec::new();
    let start = Instant::now();
    let mut sum = 0u64;
    for _ in 0..200 {
        let at = r.below(source.len() - 20_000);
        for row in 0..50 {
            let from = at + row * 256;
            source.with(from..from + 256, &mut scratch, |b| {
                sum += u64::from(b[0]);
            })?;
        }
    }
    println!(
        "  {name:<46} {:9.2} us per 50-row screen (check {sum})",
        start.elapsed().as_secs_f64() * 1e6 / 200.0
    );
    Ok(())
}

fn bench(label: &str, path: &Path, syntax: Syntax, queries: &[Query]) -> Result<(), Any> {
    println!(
        "\n{label}: {}",
        path.display().to_string().rsplit('/').next().unwrap_or("")
    );
    let cancel = Cancel::new();
    let source = Source::from_file(File::open(path)?, None)?;
    let preview = time("preview (first 256 KB, UI thread)", || {
        Document::preview(source.clone(), syntax)
    });
    println!(
        "    preview lines {}, complete {}",
        preview.lines(),
        preview.is_complete()
    );
    let document = time("index, positioned reads", || {
        Document::open(source.clone(), syntax, &cancel)
    })?;
    println!(
        "    {} lines, widest {} columns, index {:.2} MB",
        document.lines(),
        document.index().max_cells(),
        document.heap_bytes() as f64 / 1e6
    );
    let mapped = Source::map(&File::open(path)?)?;
    time("index, mmap", || {
        Document::open(mapped.clone(), syntax, &cancel)
    })?;
    let memory = Source::from_vec(std::fs::read(path)?);
    time("index, memory", || {
        Document::open(memory.clone(), syntax, &cancel)
    })?;
    read_cost("reads: positioned", &source)?;
    read_cost("reads: mmap", &mapped)?;
    read_cost("reads: memory", &memory)?;

    let mut shown = document;
    if syntax == Syntax::Json {
        let options = Options::new(fx::dir());
        let formatted = time("format JSON to file", || {
            shown.format_json(&options, &cancel)
        })?;
        println!(
            "    {} lines, {:.1} MB, index and folds {:.2} MB, {}",
            formatted.lines(),
            formatted.len() as f64 / 1e6,
            formatted.heap_bytes() as f64 / 1e6,
            mem::line("")
        );
        shown = formatted;
    }
    for query in queries {
        let matcher = Matcher::new(query)?;
        let start = Instant::now();
        let mut first = None;
        let summary = search(&shown, &matcher, &cancel, |_| {
            first.get_or_insert_with(|| start.elapsed());
        })?;
        println!(
            "  search {:<30} {:9.2} ms, first batch {:6.2} ms, {} matches{}",
            format!(
                "{:?}{}{}",
                query.text,
                if query.regex { " regex" } else { "" },
                if query.case_sensitive { " case" } else { "" }
            ),
            start.elapsed().as_secs_f64() * 1e3,
            first.map_or(0.0, |d| d.as_secs_f64() * 1e3),
            summary.matches,
            if summary.capped { "+" } else { "" }
        );
    }
    Ok(())
}

fn main() -> Result<(), Any> {
    let plain = |t: &str| Query {
        text: t.to_owned(),
        ..Query::default()
    };
    let queries = [
        Query {
            case_sensitive: true,
            ..plain("no such text")
        },
        plain("no such text"),
        plain("订单完成"),
        plain("\"count\""),
        Query {
            whole_word: true,
            ..plain("harbor")
        },
        Query {
            regex: true,
            ..plain(r#""id": ?\d+7777,"#)
        },
        plain("e"),
    ];
    bench(
        "10 MB JSON, one line",
        &fx::json_10_one_line()?,
        Syntax::Json,
        &queries,
    )?;
    bench(
        "100 MB JSON, formatted",
        &fx::json_100_formatted()?,
        Syntax::Json,
        &queries,
    )?;
    bench(
        "100 MB JSON, one line",
        &fx::json_100_one_line()?,
        Syntax::Json,
        &queries,
    )?;
    let needle = [plain("needle"), plain("no such text")];
    bench(
        "100 MB ASCII, one line",
        &fx::ascii_100_one_line()?,
        Syntax::Plain,
        &needle,
    )?;
    bench(
        "100 MB mixed scripts, one line",
        &fx::wide_100_one_line()?,
        Syntax::Plain,
        &queries,
    )?;
    Ok(())
}
