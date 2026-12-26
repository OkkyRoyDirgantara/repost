//! Design tokens from ui-spec section 12. Plain data, no widgets.
//!
//! Every colour used by the app comes from here. The contrast rules of the
//! spec are checked by the unit tests at the bottom.

use iced::Color;

/// Colours of one theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub is_dark: bool,
    pub ground: Color,
    pub panel: Color,
    pub surface: Color,
    pub selection: Color,
    pub hover_ground: Color,
    pub line: Color,
    pub border_control: Color,
    pub text: Color,
    pub text_muted: Color,
    pub primary: Color,
    pub on_primary: Color,
    pub link: Color,
    pub link_soft: Color,
    pub success: Color,
    pub success_soft: Color,
    pub warning: Color,
    pub warning_soft: Color,
    pub danger: Color,
    pub danger_soft: Color,
    /// Keywords in code.
    pub keyword: Color,
    /// Shadow of floating layers.
    pub shadow: Color,
    /// Dimmed background behind a dialog.
    pub scrim: Color,
    chips: [Chip; 8],
}

/// Text and background of a method chip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chip {
    pub text: Color,
    pub soft: Color,
}

/// Colour group of an HTTP method. Unknown names use `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MethodKind {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
    Other,
}

impl MethodKind {
    pub const ALL: [Self; 8] = [
        Self::Get,
        Self::Post,
        Self::Put,
        Self::Patch,
        Self::Delete,
        Self::Head,
        Self::Options,
        Self::Other,
    ];

    pub fn of(method: &str) -> Self {
        match method {
            "GET" => Self::Get,
            "POST" => Self::Post,
            "PUT" => Self::Put,
            "PATCH" => Self::Patch,
            "DELETE" => Self::Delete,
            "HEAD" => Self::Head,
            "OPTIONS" => Self::Options,
            _ => Self::Other,
        }
    }
}

/// Short method name for the 52 px sidebar chip (ui-spec section 4).
/// Everything else in the app keeps the full name.
pub fn method_label(method: &str) -> &str {
    match method {
        "DELETE" => "DEL",
        "OPTIONS" => "OPT",
        _ => match method.char_indices().nth(5) {
            Some((end, _)) => &method[..end],
            None => method,
        },
    }
}

impl Tokens {
    pub fn chip(&self, kind: MethodKind) -> Chip {
        self.chips[kind as usize]
    }
}

const fn hex(rgb: u32) -> Color {
    Color {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

const fn black(alpha: f32) -> Color {
    Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: alpha,
    }
}

const fn chip(text: u32, soft: u32) -> Chip {
    Chip {
        text: hex(text),
        soft: hex(soft),
    }
}

pub const LIGHT: Tokens = Tokens {
    is_dark: false,
    ground: hex(0xE7E9EC),
    panel: hex(0xFFFFFF),
    surface: hex(0xF3F4F6),
    selection: hex(0xE9EBEE),
    hover_ground: hex(0xDADDE2),
    line: hex(0xE2E5E9),
    border_control: hex(0x7C828C),
    text: hex(0x17191D),
    text_muted: hex(0x555B65),
    primary: hex(0x17191D),
    on_primary: hex(0xFFFFFF),
    link: hex(0x1D56B3),
    link_soft: hex(0xE3ECFA),
    success: hex(0x1A6B3C),
    success_soft: hex(0xE2F1E7),
    warning: hex(0x855000),
    warning_soft: hex(0xFAEFD9),
    danger: hex(0xB3261E),
    danger_soft: hex(0xFAE6E4),
    keyword: hex(0x6B3FA0),
    shadow: black(0.20),
    scrim: black(0.45),
    chips: [
        chip(0x1A6B3C, 0xE2F1E7),
        chip(0x855000, 0xFAEFD9),
        chip(0x1D56B3, 0xE3ECFA),
        chip(0x6B3FA0, 0xEFE8F9),
        chip(0xB3261E, 0xFAE6E4),
        chip(0x0B6E6E, 0xDDEEEE),
        chip(0xA02C6D, 0xF9E6F0),
        chip(0x555B65, 0xE9EBEE),
    ],
};

pub const DARK: Tokens = Tokens {
    is_dark: true,
    ground: hex(0x0D0F12),
    panel: hex(0x1A1D22),
    surface: hex(0x23272D),
    selection: hex(0x2D3239),
    hover_ground: hex(0x181B20),
    line: hex(0x2F343B),
    border_control: hex(0x727984),
    text: hex(0xECEEF1),
    text_muted: hex(0xA9AFB9),
    primary: hex(0xECEEF1),
    on_primary: hex(0x14171C),
    link: hex(0x8AB4F8),
    link_soft: hex(0x26354C),
    success: hex(0x74CE95),
    success_soft: hex(0x1F3728),
    warning: hex(0xE3B261),
    warning_soft: hex(0x3A3221),
    danger: hex(0xF39189),
    danger_soft: hex(0x402827),
    keyword: hex(0xC6A2F2),
    shadow: black(0.55),
    scrim: black(0.60),
    chips: [
        chip(0x74CE95, 0x1F3728),
        chip(0xE3B261, 0x3A3221),
        chip(0x8AB4F8, 0x26354C),
        chip(0xC6A2F2, 0x33283F),
        chip(0xF39189, 0x402827),
        chip(0x4FC3BD, 0x1E3839),
        chip(0xF08DBB, 0x402637),
        chip(0xA9AFB9, 0x2D3239),
    ],
};

/// Text sizes in px.
pub mod size {
    /// Rail labels, chips, badges, table heads, counts.
    pub const TINY: f32 = 11.0;
    /// Small text and code.
    pub const SMALL: f32 = 12.0;
    /// Body text and controls.
    pub const BODY: f32 = 13.0;
    /// Page titles.
    pub const TITLE: f32 = 16.0;
    /// Line height of code.
    pub const CODE_LINE: f32 = 21.0;
}

/// Heights and distances in px.
pub mod metric {
    pub const HEADER: f32 = 48.0;
    pub const TAB: f32 = 34.0;
    pub const SIDEBAR_ROW: f32 = 30.0;
    pub const INDENT: f32 = 16.0;
    pub const TABLE_ROW: f32 = 34.0;
    pub const TABLE_HEAD: f32 = 32.0;
    pub const CONTROL: f32 = 32.0;
    pub const URL: f32 = 40.0;
    pub const PILL: f32 = 28.0;
    pub const ICON_BUTTON: f32 = 28.0;
    pub const FOOTER: f32 = 30.0;
    pub const FOOTER_BUTTON: f32 = 22.0;
    pub const RAIL: f32 = 64.0;
    pub const RAIL_BUTTON: f32 = 52.0;
    pub const STRIP: f32 = 40.0;
    /// Gap between panels, which is also the drag area of a splitter.
    pub const GAP: f32 = 8.0;
    /// Coloured content keeps this distance to a panel edge.
    pub const PANEL_INSET: f32 = 4.0;
    /// Width of the focus ring.
    pub const RING: f32 = 2.0;
    /// Space between a control and an outside focus ring.
    pub const RING_GAP: f32 = 2.0;
    pub const CHIP: f32 = 52.0;
}

/// Corner radii in px.
pub mod radius {
    pub const DIALOG: f32 = 12.0;
    pub const PANEL: f32 = 10.0;
    pub const CONTROL: f32 = 8.0;
    pub const PILL: f32 = 14.0;
    pub const CHIP: f32 = 4.0;
}

/// WCAG contrast ratio of two opaque colours.
pub fn contrast(a: Color, b: Color) -> f32 {
    fn luminance(c: Color) -> f32 {
        fn linear(v: f32) -> f32 {
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    const THEMES: [(&str, Tokens); 2] = [("light", LIGHT), ("dark", DARK)];

    /// Every text colour on every background it is used on (ui-spec 12).
    fn text_pairs(t: &Tokens) -> Vec<(String, Color, Color)> {
        let grounds = [
            ("ground", t.ground),
            ("panel", t.panel),
            ("surface", t.surface),
            ("selection", t.selection),
            ("hover-ground", t.hover_ground),
        ];
        let mut pairs = Vec::new();
        for (fg_name, fg) in [("text", t.text), ("text-muted", t.text_muted)] {
            for (bg_name, bg) in grounds {
                pairs.push((format!("{fg_name} on {bg_name}"), fg, bg));
            }
        }
        // Coloured text: panels, blocks, selected rows and its own soft colour.
        for (name, fg, soft) in [
            ("link", t.link, t.link_soft),
            ("success", t.success, t.success_soft),
            ("warning", t.warning, t.warning_soft),
            ("danger", t.danger, t.danger_soft),
        ] {
            for (bg_name, bg) in [
                ("panel", t.panel),
                ("surface", t.surface),
                ("selection", t.selection),
                ("ground", t.ground),
                ("own soft", soft),
            ] {
                pairs.push((format!("{name} on {bg_name}"), fg, bg));
            }
        }
        for (bg_name, bg) in [("panel", t.panel), ("surface", t.surface)] {
            pairs.push((format!("keyword on {bg_name}"), t.keyword, bg));
        }
        // Text and links inside bands.
        for (bg_name, bg) in [
            ("warning-soft", t.warning_soft),
            ("danger-soft", t.danger_soft),
        ] {
            pairs.push((format!("text on {bg_name}"), t.text, bg));
            pairs.push((format!("link on {bg_name}"), t.link, bg));
        }
        // Selected text, and a variable that is part of the selection.
        pairs.push(("text on link-soft".into(), t.text, t.link_soft));
        pairs.push(("panel on link".into(), t.panel, t.link));
        pairs.push(("on-primary on primary".into(), t.on_primary, t.primary));
        for kind in MethodKind::ALL {
            let chip = t.chip(kind);
            pairs.push((format!("chip {kind:?} on soft"), chip.text, chip.soft));
            pairs.push((format!("chip {kind:?} on panel"), chip.text, t.panel));
        }
        pairs
    }

    #[test]
    fn text_contrast_is_at_least_4_5() {
        let mut lowest = (f32::MAX, String::new());
        let mut failures = Vec::new();
        for (theme, t) in THEMES {
            for (name, fg, bg) in text_pairs(&t) {
                let ratio = contrast(fg, bg);
                if ratio < 4.5 {
                    failures.push(format!("{theme}: {name} = {ratio:.2}"));
                }
                if ratio < lowest.0 {
                    lowest = (ratio, format!("{theme}: {name}"));
                }
            }
        }
        println!("lowest text contrast: {:.2} ({})", lowest.0, lowest.1);
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn control_edges_are_at_least_3() {
        for (theme, t) in THEMES {
            for (name, bg) in [
                ("ground", t.ground),
                ("panel", t.panel),
                ("surface", t.surface),
            ] {
                let ratio = contrast(t.border_control, bg);
                assert!(
                    ratio >= 3.0,
                    "{theme}: border-control on {name} = {ratio:.2}"
                );
            }
        }
    }

    #[test]
    fn focus_ring_is_at_least_3_where_it_is_drawn() {
        for (theme, t) in THEMES {
            // Inside rings touch the element, outside rings touch what is around it.
            for (name, bg) in [
                ("ground", t.ground),
                ("panel", t.panel),
                ("surface", t.surface),
                ("selection", t.selection),
                ("hover-ground", t.hover_ground),
            ] {
                let ratio = contrast(t.link, bg);
                assert!(ratio >= 3.0, "{theme}: ring on {name} = {ratio:.2}");
            }
        }
        // Why the primary button needs an outside ring: blue on black fails.
        assert!(contrast(LIGHT.link, LIGHT.primary) < 3.0);
        assert!(contrast(DARK.link, DARK.primary) < 3.0);
    }

    #[test]
    fn contrast_matches_known_values() {
        assert!((contrast(hex(0x000000), hex(0xFFFFFF)) - 21.0).abs() < 0.01);
        assert!((contrast(hex(0x777777), hex(0xFFFFFF)) - 4.48).abs() < 0.01);
    }

    #[test]
    fn method_labels() {
        assert_eq!(method_label("DELETE"), "DEL");
        assert_eq!(method_label("OPTIONS"), "OPT");
        assert_eq!(method_label("PATCH"), "PATCH");
        assert_eq!(method_label("PROPFIND"), "PROPF");
        assert_eq!(method_label("GÉTÉÉÉ"), "GÉTÉÉ");
        assert_eq!(MethodKind::of("PROPFIND"), MethodKind::Other);
    }
}
