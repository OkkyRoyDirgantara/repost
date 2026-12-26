//! Pictures of the viewer in both themes, to check it by eye.

use std::path::Path;
use std::sync::Arc;

use bigtext::{BigText, BigTextView, Colors, Style};
use bigtext_core::json_format::Options;
use bigtext_core::{Cancel, Document, Source, Syntax};
use harness::{fixtures, headless};
use iced::{Element, Size};

type Any = Box<dyn std::error::Error>;

fn main() -> Result<(), Any> {
    let shots = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shots");
    let font = headless::load_font();
    let mut ui =
        headless::Headless::new(Size::new(900.0, 460.0), 2.0, "wgpu", font).ok_or("no renderer")?;
    let json = Source::from_vec(fixtures::minified(40_000).into_bytes());
    let raw = Document::open(json, Syntax::Json, &Cancel::new())?;
    let pretty = raw.format_json(&Options::new(fixtures::dir()), &Cancel::new())?;
    let raw = Arc::new(raw);
    let pretty = Arc::new(pretty);

    for (name, colors) in [("light", Colors::LIGHT), ("dark", Colors::DARK)] {
        let style = Style::new(colors, font);
        let view = |ui: &mut headless::Headless, text: &BigText| {
            let element: Element<'_, ()> = BigTextView::new(text, style).into();
            ui.frame(element, &[]);
        };
        let mut text = BigText::new(Arc::clone(&pretty));
        view(&mut ui, &text);
        let found = pretty.text(0..pretty.len());
        let at = found.find("harbor").unwrap_or(0) as u64;
        text.add_matches(
            found
                .match_indices("harbor")
                .map(|(i, m)| i as u64..(i + m.len()) as u64)
                .collect(),
        );
        text.reveal(0);
        text.go_to_match(true);
        text.toggle_fold(8);
        text.select(at + 40..at + 230);
        view(&mut ui, &text);
        ui.save(&shots.join(format!("view-pretty-{name}.png")))?;

        let mut text = BigText::new(Arc::clone(&raw));
        text.set_wrap(true);
        view(&mut ui, &text);
        let source = raw.text(0..raw.len());
        let at = source.find("订单").or(source.find("東京")).unwrap_or(0) as u64;
        text.reveal(at);
        text.select(at - 20..at + 60);
        view(&mut ui, &text);
        ui.save(&shots.join(format!("view-wrap-{name}.png")))?;
        text.set_wrap(false);
        view(&mut ui, &text);
        text.reveal(at);
        view(&mut ui, &text);
        ui.save(&shots.join(format!("view-long-{name}.png")))?;
    }
    let samples = "[\"\u{1f642} ok\", \"\u{6771}\u{4eac}\u{90fd}|\", \"\u{645}\u{631}\u{62d}\u{628}\u{627}|\", \"\u{e44}\u{e17}\u{e22}|\", \"\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}|\"]\nplain \t tab \u{0} nul \u{202e}bidi\n";
    let mixed = Document::open(
        Source::from_vec(samples.as_bytes().to_vec()),
        Syntax::Json,
        &Cancel::new(),
    )?;
    let mut text = BigText::new(Arc::new(mixed));
    text.select(1..60);
    let element: Element<'_, ()> = BigTextView::new(&text, Style::new(Colors::LIGHT, font)).into();
    ui.resize(Size::new(500.0, 80.0));
    ui.frame(element, &[]);
    ui.save(&shots.join("view-scripts.png"))?;
    Ok(())
}
