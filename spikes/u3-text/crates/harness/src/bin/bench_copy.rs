//! Copies from the 100 MB files. The text goes nowhere near a clipboard.

use std::fs::File;
use std::sync::Arc;
use std::time::Instant;

use bigtext::{BigText, Copied};
use bigtext_core::{Cancel, Document, Source, Syntax};
use harness::fixtures as fx;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for path in [fx::json_100_formatted()?, fx::json_100_one_line()?] {
        println!("{}", path.file_name().unwrap_or_default().to_string_lossy());
        let bytes = std::fs::read(&path)?;
        let source = Source::from_file(File::open(&path)?, None)?;
        let document = Document::open(source, Syntax::Json, &Cancel::new())?;
        let mut text = BigText::new(Arc::new(document));
        for size in [100_000u64, 5_000_000, 30_000_000] {
            // Starts and ends at a line feed or comma, so never inside a character.
            let near = |at: u64| {
                let from = at as usize;
                bytes
                    .iter()
                    .skip(from)
                    .position(|b| matches!(b, b','))
                    .unwrap_or(0) as u64
                    + at
            };
            let (start, end) = (near(40_000_000), near(40_000_000 + size));
            text.select(start..end);
            let clock = Instant::now();
            let copied = text.copy();
            let took = clock.elapsed().as_secs_f64() * 1e3;
            let same = matches!(&copied, Copied::Text(t)
                if t.as_bytes() == &bytes[start as usize..end as usize]);
            println!(
                "  {:>5.1} MB  {took:6.2} ms  same bytes: {same}",
                (end - start) as f64 / 1e6
            );
        }
        text.select_all();
        println!(
            "  everything: too large: {}",
            matches!(text.copy(), Copied::TooLarge(_))
        );
    }
    Ok(())
}
