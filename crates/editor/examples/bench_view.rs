//! Cost per frame of the viewer, and memory while a file is open and after.
//!
//! "cpu" is layout, events and draw. "gpu" adds uploading, rendering at 2x and
//! copying the pixels back, which a real window does not do. `NO_GPU=1`
//! leaves that out.

#[path = "../tests/support/mod.rs"]
mod support;

use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use api_editor::text::{
    Cancel, Document, Language, Matcher, MemoryWriter, Query, Source, ViewOptions, format_text,
    search,
};
use api_editor::view::{BigText, BigTextView, Style};
use api_ui_kit::tokens;
use iced::{Element, Event, Size, mouse};
use support::fixtures::{self as fx, Random};
use support::headless::{Headless, load_font};
use support::{mem, stats::Stats};

type Any = Box<dyn std::error::Error>;

const FRAMES: usize = 400;
const JSON: Option<Language> = Some(Language::Json);

struct Bench {
    ui: Headless,
    style: Style,
}

impl Bench {
    /// Runs `step` before each frame and prints the statistics.
    fn run(
        &mut self,
        label: &str,
        text: &mut BigText,
        mut step: impl FnMut(&mut BigText, usize) -> Option<Event>,
    ) {
        let (mut cpu, mut gpu) = (Stats::default(), Stats::default());
        for i in 0..FRAMES {
            let start = Instant::now();
            let event = step(text, i);
            let setup = start.elapsed();
            let element: Element<'_, ()> = BigTextView::new(text, self.style).into();
            let frame = self.ui.frame(element, event.as_slice());
            cpu.push(setup + frame.times.total());
            // Each copy of the pixels stays allocated for a while, about 1 GB
            // in all. NO_GPU=1 shows the memory of the viewer alone.
            if i % 8 == 0 && std::env::var_os("NO_GPU").is_none() {
                let (_, present) = self.ui.present();
                gpu.push(present);
            }
        }
        println!("  {label:<34} cpu {cpu}");
        println!("  {:<34} gpu {gpu}", "");
    }

    fn scroll_all(&mut self, text: &mut BigText) {
        self.ui.point(600.0, 400.0);
        let wheel = |x: f32, y: f32| {
            let delta = mouse::ScrollDelta::Pixels { x, y };
            Some(Event::Mouse(mouse::Event::WheelScrolled { delta }))
        };
        self.run("no change", text, |_, _| None);
        self.run("wheel 40 px per frame", text, |_, _| wheel(0.0, -40.0));
        self.run("wheel one page per frame", text, |_, _| wheel(0.0, -780.0));
        let mut random = Random::new(7);
        self.run("scrollbar to a random place", text, |text, _| {
            text.scroll_to_ratio(random.below(1_000_000) as f64 / 1e6);
            None
        });
        text.scroll_to_ratio(1.0);
        self.run("wheel up from the end", text, |_, _| wheel(0.0, 200.0));
        if !text.is_wrapped() && text.document().max_cells() > 1000 {
            let widest = text.document().max_cells();
            self.run("sideways 100 px per frame", text, |_, _| wheel(-100.0, 0.0));
            self.run("random column", text, |text, _| {
                text.scroll_to_column(random.below(widest));
                None
            });
        }
    }
}

fn open(path: &Path, syntax: Option<Language>, in_memory: bool) -> Result<Document, Any> {
    let source = if in_memory {
        let mut writer = MemoryWriter::new();
        std::io::copy(&mut File::open(path)?, &mut writer)?;
        writer.finish()
    } else {
        Source::from_file(File::open(path)?, None)?
    };
    Ok(Document::open(source, syntax, &Cancel::new())?)
}

fn measure(bench: &mut Bench, label: &str, document: Document, wraps: &[bool]) -> Result<(), Any> {
    println!(
        "\n{label}: {} lines, {:.1} MB",
        document.lines(),
        document.len() as f64 / 1e6
    );
    println!("  {}", mem::line("open"));
    let mut text = BigText::new(Arc::new(document));
    for wrap in wraps {
        println!(" wrap {wrap}");
        text.set_wrap(*wrap);
        text.scroll_to_ratio(0.0);
        bench.scroll_all(&mut text);
        println!("  shaped rows kept: {}", text.cached_rows());
    }
    println!("  {}", mem::line("after scrolling"));
    let matcher = Matcher::new(&Query {
        text: "a".into(),
        ..Query::default()
    })?;
    let start = Instant::now();
    search(&text.document(), &matcher, &Cancel::new(), |batch| {
        text.add_matches(batch)
    })?;
    println!(
        "  search \"a\": {} matches in {:.0} ms",
        text.search_state().matches,
        start.elapsed().as_secs_f64() * 1e3
    );
    bench.run("next match, all marked", &mut text, |text, _| {
        text.go_to_match(true);
        None
    });
    text.select_all();
    bench.run("page down, all selected", &mut text, |text, _| {
        text.scroll_by(30.0);
        None
    });
    println!("  {}", mem::line("after search"));
    drop(text);
    std::thread::sleep(Duration::from_millis(300));
    println!("  {}", mem::line("closed"));
    Ok(())
}

fn main() -> Result<(), Any> {
    let only = std::env::args().nth(1);
    let wanted = |name: &str| only.as_deref().is_none_or(|o| name.contains(o));
    let font = load_font();
    println!("{}", mem::line("start"));
    let ui = Headless::new(Size::new(1200.0, 800.0), 2.0, "wgpu", font).ok_or("no renderer")?;
    let mut bench = Bench {
        ui,
        style: Style::new(&tokens::LIGHT),
    };
    // Creates the GPU pipelines and buffers, so that they are not blamed on a file.
    let warm = Document::open(
        Source::from_vec(fx::minified(100_000).into_bytes()),
        JSON,
        &Cancel::new(),
    )?;
    measure(&mut bench, "warm up, ignore", warm, &[true])?;

    if wanted("formatted") {
        let document = open(&fx::json_100_formatted()?, JSON, false)?;
        measure(
            &mut bench,
            "100 MB JSON, many lines, file",
            document,
            &[false, true],
        )?;
    }
    if wanted("oneline") {
        let document = open(&fx::json_100_one_line()?, JSON, false)?;
        measure(
            &mut bench,
            "100 MB JSON in one line, file",
            document,
            &[false, true],
        )?;
        let document = open(&fx::json_100_one_line()?, JSON, true)?;
        measure(
            &mut bench,
            "100 MB JSON in one line, memory",
            document,
            &[true],
        )?;
    }
    if wanted("pretty") {
        let raw = open(&fx::json_100_one_line()?, JSON, false)?;
        let options = ViewOptions {
            indent: 2,
            ..ViewOptions::new(fx::temp_dir())
        };
        let document = format_text(raw.source(), Language::Json, &options, &Cancel::new())?;
        drop(raw);
        measure(
            &mut bench,
            "that line prettified, temp file",
            document,
            &[false],
        )?;
    }
    if wanted("hex") {
        let source = Source::from_file(File::open(fx::json_100_one_line()?)?, None)?;
        measure(
            &mut bench,
            "100 MB as a hex dump",
            Document::hex(source.clone()),
            &[false],
        )?;
        measure(
            &mut bench,
            "100 MB as Base64",
            Document::base64(source),
            &[false],
        )?;
    }
    if wanted("wide") {
        let document = open(&fx::wide_100_one_line()?, None, false)?;
        measure(
            &mut bench,
            "100 MB mixed scripts in one line",
            document,
            &[false, true],
        )?;
    }
    Ok(())
}
