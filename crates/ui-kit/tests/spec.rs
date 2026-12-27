//! The tokens in the code against the tables of `docs/ui-spec.md` section 12.
//! The document is read as it is, so a change on either side shows up here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::tokens::{DARK, LIGHT, MethodKind, Tokens, metric, radius, size};
use iced::Color;

fn section_12() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/ui-spec.md");
    let spec = std::fs::read_to_string(path).expect("docs/ui-spec.md");
    let start = spec.find("\n## 12.").expect("section 12");
    let end = spec[start + 1..]
        .find("\n## ")
        .map_or(spec.len(), |e| start + 1 + e);
    spec[start..end].to_owned()
}

/// Every `#RRGGBB` in a table cell, in order.
fn colors(cell: &str) -> Vec<Color> {
    cell.split('`')
        .filter_map(|part| part.strip_prefix('#'))
        .map(|hex| {
            let rgb = u32::from_str_radix(hex, 16).unwrap_or_else(|_| panic!("{hex}"));
            Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
        })
        .collect()
}

fn cells(line: &str) -> Vec<&str> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .collect()
}

fn same(a: Color, b: Color) -> bool {
    a.into_rgba8() == b.into_rgba8()
}

fn token(t: &Tokens, name: &str) -> Color {
    match name {
        "ground" => t.ground,
        "panel" => t.panel,
        "surface" => t.surface,
        "selection" => t.selection,
        "hover-ground" => t.hover_ground,
        "line" => t.line,
        "border-control" => t.border_control,
        "text" => t.text,
        "text-muted" => t.text_muted,
        "primary" => t.primary,
        "on-primary" => t.on_primary,
        "link" => t.link,
        "link-soft" => t.link_soft,
        "success" => t.success,
        "success-soft" => t.success_soft,
        "warning" => t.warning,
        "warning-soft" => t.warning_soft,
        "danger" => t.danger,
        "danger-soft" => t.danger_soft,
        other => panic!("the spec has a token the code does not know: {other}"),
    }
}

#[test]
fn every_colour_of_the_token_table_is_the_one_in_the_code() {
    let section = section_12();
    let mut checked = 0;
    for line in section.lines().filter(|l| l.starts_with("| `")) {
        let cells = cells(line);
        // "`success`, `success-soft`" names two tokens with two colours each.
        let names: Vec<&str> = cells[0]
            .split('`')
            .filter(|p| p.chars().any(char::is_alphabetic))
            .collect();
        let (light, dark) = (colors(cells[1]), colors(cells[2]));
        assert_eq!(names.len(), light.len(), "{line}");
        assert_eq!(names.len(), dark.len(), "{line}");
        for (at, name) in names.iter().enumerate() {
            assert!(
                same(token(&LIGHT, name), light[at]),
                "{name}, light: {:?}",
                token(&LIGHT, name).into_rgba8()
            );
            assert!(
                same(token(&DARK, name), dark[at]),
                "{name}, dark: {:?}",
                token(&DARK, name).into_rgba8()
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 19, "the table has 19 tokens");
    let dark = [LIGHT, DARK].map(|t| t.is_dark);
    assert_eq!(dark, [false, true]);
}

#[test]
fn every_method_chip_is_the_one_of_the_chip_table() {
    let section = section_12();
    let kinds = [
        ("GET", MethodKind::Get),
        ("POST", MethodKind::Post),
        ("PUT", MethodKind::Put),
        ("PATCH", MethodKind::Patch),
        ("DELETE", MethodKind::Delete),
        ("HEAD", MethodKind::Head),
        ("OPTIONS", MethodKind::Options),
        ("Other", MethodKind::Other),
    ];
    for (name, kind) in kinds {
        let line = section
            .lines()
            .find(|l| l.starts_with(&format!("| {name} |")))
            .unwrap_or_else(|| panic!("no row for {name}"));
        let cells = cells(line);
        for (theme, cell) in [(&LIGHT, cells[1]), (&DARK, cells[2])] {
            let wanted = colors(cell);
            let chip = theme.chip(kind);
            assert!(
                same(chip.text, wanted[0]) && same(chip.soft, wanted[1]),
                "{name}, dark {}: {chip:?}",
                theme.is_dark
            );
        }
        if kind != MethodKind::Other {
            assert_eq!(MethodKind::of(name), kind);
        }
    }
    assert_eq!(MethodKind::of("PROPFIND"), MethodKind::Other);
    // The keyword colour of code is written in the text below the tables.
    let line = section
        .lines()
        .find(|l| l.contains("Code colours"))
        .unwrap();
    let keyword = colors(line);
    assert!(same(LIGHT.keyword, keyword[0]) && same(DARK.keyword, keyword[1]));
}

/// The number in front of " px" that follows `name` in a line of the list.
fn px(line: &str, name: &str) -> f32 {
    let rest = &line[line
        .find(name)
        .unwrap_or_else(|| panic!("{name} in {line}"))
        + name.len()..];
    let end = rest
        .find(" px")
        .unwrap_or_else(|| panic!("px after {name}"));
    let digits: String = rest[..end]
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect();
    digits
        .chars()
        .rev()
        .collect::<String>()
        .parse()
        .unwrap_or_else(|_| panic!("a number after {name}"))
}

#[test]
fn heights_radii_and_text_sizes_are_those_of_the_spec() {
    let section = section_12();
    let line = |start: &str| {
        section
            .lines()
            .find(|l| l.starts_with(start))
            .unwrap_or_else(|| panic!("no line {start}"))
    };
    let heights = line("- **Heights:**");
    assert_eq!(px(heights, "sidebar row"), metric::SIDEBAR_ROW);
    assert_eq!(px(heights, "table row"), metric::TABLE_ROW);
    assert_eq!(px(heights, "its head"), metric::TABLE_HEAD);
    assert_eq!(px(heights, "controls"), metric::CONTROL);
    assert_eq!(px(heights, "URL box and Send"), metric::URL);
    assert_eq!(px(heights, ", tab "), metric::TAB);
    assert_eq!(px(heights, "pill"), metric::PILL);
    assert_eq!(px(heights, "icon button"), metric::ICON_BUTTON);
    assert_eq!(px(heights, "Buttons in the footer"), metric::FOOTER_BUTTON);
    assert_eq!(px(heights, "footer itself"), metric::FOOTER);

    let radii = line("- **Radius:**");
    assert_eq!(px(radii, "dialog"), radius::DIALOG);
    assert_eq!(px(radii, "app-level banners"), radius::PANEL);
    assert_eq!(px(radii, "and toasts"), radius::CONTROL);
    assert_eq!(px(radii, "; pills"), radius::PILL);
    assert_eq!(px(radii, "; chips"), radius::CHIP);

    let sizes = line("- **Text sizes:**");
    assert_eq!(px(sizes, "**Text sizes:**"), size::BODY);
    assert_eq!(px(sizes, "controls,"), size::SMALL);
    assert_eq!(px(sizes, "code line height"), size::CODE_LINE);
    assert_eq!(px(sizes, "21 px),"), size::TITLE);
    assert_eq!(px(sizes, "page titles."), size::TINY);
    let inset = line("- **Distance to the corners of a panel.**");
    assert_eq!(px(inset, "at least"), metric::PANEL_INSET);
}
