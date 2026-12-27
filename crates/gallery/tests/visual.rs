//! The visual regression suite: every page of the catalog in both themes,
//! compared with saved pictures. `ICED_TEST_BACKEND` selects the renderer;
//! each renderer has its own pictures.
//!
//! After a wanted change of the look, run the tests once with
//! `UPDATE_SNAPSHOTS=1` and look at the new pictures in `tests/snapshots`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::testkit::{Harness, Snapshot};
use api_ui_kit::theme;
use api_ui_kit::tokens::{MethodKind, contrast};
use gallery::catalog::{Catalog, Page};
use iced::Color;

fn snapshots(name: &str) -> String {
    format!("{}/tests/snapshots/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "the pictures show the shortcuts of macOS"
)]
fn every_catalog_page_looks_as_saved_in_both_themes() {
    let mut different = Vec::new();
    for dark in [false, true] {
        let theme = if dark { "dark" } else { "light" };
        for page in Page::ALL {
            let name = format!("catalog-{}-{theme}", page.name());
            let mut h = Harness::new(Catalog::new(page, dark), page.size());
            match h.snapshot(snapshots(&name), 1.0).unwrap() {
                Snapshot::Different { pixels } => {
                    // The new picture goes next to the others, for a look.
                    h.save(gallery::out(&format!("failed-{name}")), 1.0)
                        .unwrap();
                    different.push(format!("{name}: {pixels} pixels"));
                }
                Snapshot::Created => println!("saved a new picture for {name}"),
                Snapshot::Same => {}
            }
        }
    }
    assert!(different.is_empty(), "{different:#?}");
}

#[test]
fn a_changed_page_is_noticed() {
    let page = Page::Buttons;
    let mut h = Harness::new(Catalog::new(page, false), page.size());
    let path = gallery::out("snapshot-check");
    let _ = std::fs::remove_file(h.picture_path(&path));
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        // Then every picture is written and nothing is compared.
        return;
    }
    assert_eq!(h.snapshot(&path, 1.0).unwrap(), Snapshot::Created);
    assert_eq!(h.snapshot(&path, 1.0).unwrap(), Snapshot::Same);
    // One checkbox changes: a few hundred pixels at most, and it is seen.
    h.app.checks = [false, true];
    h.step(&[]);
    assert!(matches!(
        h.snapshot(&path, 1.0).unwrap(),
        Snapshot::Different { .. }
    ));
    // Another size is a difference too.
    h.resize((900.0, 600.0));
    assert!(matches!(
        h.snapshot(&path, 1.0).unwrap(),
        Snapshot::Different { .. }
    ));
}

/// Mixes a colour with alpha onto a ground.
fn over(top: Color, ground: Color) -> Color {
    let mix = |a: f32, b: f32| a * top.a + b * (1.0 - top.a);
    Color::from_rgb(
        mix(top.r, ground.r),
        mix(top.g, ground.g),
        mix(top.b, ground.b),
    )
}

#[test]
fn texts_of_the_new_widgets_have_enough_contrast() {
    for (name, theme) in [("light", theme::light()), ("dark", theme::dark())] {
        let t = theme::tokens(&theme);
        let pairs = [
            ("danger button", t.danger, t.panel),
            (
                "danger button, hover",
                t.danger,
                over(t.danger_soft, t.panel),
            ),
            ("banner, warning", t.text, over(t.warning_soft, t.panel)),
            ("banner, danger", t.text, over(t.danger_soft, t.panel)),
            ("banner, info", t.text, over(t.link_soft, t.panel)),
            ("toast and tooltip", t.text, t.panel),
            ("link in a toast", t.link, t.panel),
            ("disabled menu entry", t.text_muted, t.panel),
            ("segment, active", t.text, t.panel),
            ("segment, idle", t.text_muted, t.surface),
            ("breadcrumb", t.text_muted, t.ground),
            ("rail label", t.text_muted, t.ground),
            ("empty state sentence", t.text_muted, t.panel),
            ("primary button", t.on_primary, t.primary),
        ];
        for (what, text, ground) in pairs {
            let ratio = contrast(text, ground);
            assert!(ratio >= 4.5, "{name}: {what} has {ratio:.2}");
        }
        for kind in MethodKind::ALL {
            let chip = t.chip(kind);
            let ratio = contrast(chip.text, over(chip.soft, t.panel));
            assert!(ratio >= 4.5, "{name}: chip {kind:?} has {ratio:.2}");
        }
    }
}
