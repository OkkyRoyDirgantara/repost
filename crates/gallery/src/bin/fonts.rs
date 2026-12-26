//! Which font shows which script, and whether glyphs are missing.
//! Also saves a picture. Run with `--release` and without.

use std::collections::BTreeMap;

use api_ui_kit::font;
use api_ui_kit::model::text::TextEdit;
use api_ui_kit::testkit::{App, Harness, load_fonts};
use api_ui_kit::widget::field::{VarStatus, text_field, var_input};
use api_ui_kit::widget::label::label;
use gallery::data;
use iced::advanced::graphics::text::{cosmic_text, font_system};
use iced::widget::{column, container, row, text};
use iced::{Element, Fill, Task, Theme};

const SAMPLES: [(&str, &str); 14] = [
    ("Latin", "Kopi Gayo 250 g é ñ ß ø ő"),
    ("Chinese", "你好，世界。查询订单 繁體中文"),
    ("Japanese", "日本語 ひらがな カタカナ 注文"),
    ("Korean", "안녕하세요 주문 조회"),
    ("Arabic", "مرحبا بالعالم ١٢٣ طلب"),
    ("Hebrew", "שלום עולם"),
    ("Persian mix", "id=42 سفارش {{baseUrl}} abc"),
    ("Thai, Hindi", "สวัสดี ชาวโลก नमस्ते दुनिया"),
    ("Cyrillic, Greek", "Привет мир Γειά σου"),
    ("Emoji", "😀 🚀 ❤️ ✅ ⚠️ 1️⃣"),
    ("Emoji joined", "👩‍👩‍👧 👍🏽 🇮🇩 🏳️‍🌈"),
    ("Symbols", "→ ← ≠ ≤ ∞ € ₿ ½ … • ␤ ¶"),
    ("Rare", "𠮷野家 𓀀 ꦗꦮ 𝔘𝔫𝔦"),
    (
        "Noise",
        "a\u{0}b\u{202e}c\u{200b}d\u{feff}e\u{fffd}f\u{10ffff}",
    ),
];

/// Shapes text like iced does and counts fonts and missing glyphs.
fn inspect(family: &str, content: &str) -> (BTreeMap<String, usize>, usize) {
    let mut fonts = BTreeMap::new();
    let mut missing = 0;
    let Ok(mut system) = font_system().write() else {
        return (fonts, missing);
    };
    let system = system.raw();
    let mut buffer = cosmic_text::Buffer::new(system, cosmic_text::Metrics::new(13.0, 17.0));
    let attrs = cosmic_text::Attrs::new().family(cosmic_text::Family::Name(family));
    buffer.set_text(
        system,
        content,
        &attrs,
        cosmic_text::Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(system, false);
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            let name = system
                .db()
                .face(glyph.font_id)
                .and_then(|f| f.families.first().map(|(n, _)| n.clone()));
            *fonts.entry(name.unwrap_or_default()).or_default() += 1;
            missing += usize::from(glyph.glyph_id == 0);
        }
    }
    (fonts, missing)
}

struct Page {
    dark: bool,
    edits: Vec<TextEdit>,
}

impl App for Page {
    type Message = ();

    fn view(&self) -> Element<'_, ()> {
        let rows = SAMPLES
            .iter()
            .zip(&self.edits)
            .map(|((name, sample), edit)| {
                row![
                    container(label(*name).muted()).width(110),
                    container(text(*sample).font(font::CODE).size(13)).width(320),
                    container(text(*sample).font(font::UI).size(13)).width(320),
                    container(label(*sample).font(font::UI_SEMIBOLD).fill()).width(200),
                    var_input(name, edit, |_| VarStatus::Found).width(300),
                    text_field(name, edit).width(300),
                ]
                .spacing(12)
                .align_y(iced::Center)
                .into()
            });
        container(column(rows).spacing(8))
            .padding(16)
            .width(Fill)
            .height(Fill)
            .into()
    }

    fn update(&mut self, (): ()) -> Task<()> {
        Task::none()
    }

    fn theme(&self) -> Theme {
        if self.dark {
            api_ui_kit::theme::dark()
        } else {
            api_ui_kit::theme::light()
        }
    }
}

fn main() -> std::io::Result<()> {
    load_fonts();
    let build = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    println!("build: {build}");
    for (name, sample) in SAMPLES {
        for family in ["JetBrains Mono NL", "Inter"] {
            let (fonts, missing) = inspect(family, sample);
            println!("{name:<16} {family:<18} missing {missing}  {fonts:?}");
        }
    }
    let edits = || SAMPLES.iter().map(|(_, s)| TextEdit::new(*s)).collect();
    for dark in [false, true] {
        let mut h = Harness::new(
            Page {
                dark,
                edits: edits(),
            },
            (1_660.0, 620.0),
        );
        h.save(
            gallery::out(&format!(
                "fonts-{build}-{}",
                if dark { "dark" } else { "light" }
            )),
            1.5,
        )?;
        // The cursor walks through every field, which asks for all positions.
        let fields: Vec<_> = h
            .focusables()
            .iter()
            .map(|(_, bounds, _)| *bounds)
            .collect();
        for bounds in fields {
            for step in 0..30 {
                h.click((bounds.x + step as f32 * 10.0, bounds.center_y()));
            }
        }
    }
    let _ = data::RESPONSE;
    println!("no crash");
    Ok(())
}
