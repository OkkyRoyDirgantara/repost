//! Opens, indexes, reads and drops documents without a window, to see whether
//! memory goes back: `memory_loop large|small [relief]`. `large` uses the big
//! files, `small` a body of 4 MB that stays in memory, as a response would.

use std::fs::File;

use bigtext_core::json_format::Options;
use bigtext_core::{Cancel, Document, Source, Syntax};
use harness::{fixtures as fx, mem};

fn large() -> Result<(), Box<dyn std::error::Error>> {
    for path in [
        fx::json_100_formatted()?,
        fx::json_100_one_line()?,
        fx::json_10_one_line()?,
    ] {
        let format = path == fx::json_10_one_line()?;
        let source = Source::from_file(File::open(path)?, None)?;
        let document = Document::open(source, Syntax::Json, &Cancel::new())?;
        if format {
            document.format_json(&Options::new(fx::dir()), &Cancel::new())?;
        }
    }
    Ok(())
}

fn small(round: usize) -> Result<(), Box<dyn std::error::Error>> {
    // Arrives in pieces, like a response, and every one has another size.
    let text = fx::minified(3_000_000 + round * 17_000);
    let mut body = Vec::new();
    for piece in text.as_bytes().chunks(16 * 1024) {
        body.extend_from_slice(piece);
    }
    let document = Document::open(Source::from_vec(body), Syntax::Json, &Cancel::new())?;
    document.format_json(&Options::new(fx::dir()), &Cancel::new())?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let relief = args.iter().any(|a| a == "relief");
    println!("{}", mem::line("start"));
    for round in 1..=60 {
        if args.first().map(String::as_str) == Some("small") {
            small(round)?
        } else {
            large()?
        }
        let start = std::time::Instant::now();
        let freed = if relief { mem::give_back() } else { 0 };
        if [1, 5, 20, 40, 60].contains(&round) {
            let label = format!("round {round}, all closed");
            let took = start.elapsed().as_secs_f64() * 1e3;
            println!(
                "{}   gave back {:.1} MB in {took:.2} ms",
                mem::line(&label),
                mem::mb(freed)
            );
        }
    }
    Ok(())
}
