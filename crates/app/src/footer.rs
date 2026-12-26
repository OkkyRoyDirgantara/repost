//! The strip at the bottom: what can be shown and hidden (ui-spec section 11).
//!
//! A button that does nothing is not shown.

use api_ui_kit::icon as icons;
use api_ui_kit::layout::{Center, Element, row, spring};
use api_ui_kit::tokens::{metric, radius, size};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::action;
use api_ui_kit::widget::popover::Placement;
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::widget::tooltip::tooltip;

use crate::commands::{self, CommandId, Os};
use crate::effect::{Effect, Step};

pub const TOGGLE_SIDEBAR: &str = "footer-sidebar";
pub const TOGGLE_RIGHT: &str = "footer-right";
/// The button with the name of the Console at the left, and the one between the buttons of
/// the two side panels.
pub const CONSOLE: &str = "footer-console";
pub const GLOBALS: &str = "footer-globals";
pub const TOOLS: &str = "footer-tools";
pub const TOGGLE_CONSOLE: &str = "footer-console-icon";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    ToggleSidebar,
    ToggleRight,
    ToggleConsole,
    Globals,
    Cookies,
    Import,
    Export,
}

pub fn update(msg: Msg) -> Step<Msg> {
    Step::effect(match msg {
        Msg::ToggleSidebar => Effect::Command(CommandId::ToggleSidebar),
        Msg::ToggleRight => Effect::Command(CommandId::ToggleRight),
        Msg::ToggleConsole => Effect::Command(CommandId::ToggleConsole),
        Msg::Globals => Effect::Command(CommandId::Globals),
        Msg::Cookies => Effect::Command(CommandId::Cookies),
        Msg::Import => Effect::Command(CommandId::Import),
        Msg::Export => Effect::Command(CommandId::Export),
    })
}

/// The button of the right panel is always there: a panel that never showed a view opens
/// with the first one of its strip.
pub fn view<'a>(sidebar_open: bool, right_open: bool, console_open: bool) -> Element<'a, Msg> {
    let item = |id: &'static str, code: char, active: bool, message: Msg| {
        pressable(icon(code, 14.0))
            .id(id)
            .width(metric::FOOTER_BUTTON)
            .height(metric::FOOTER_BUTTON)
            .radius(radius::CHIP)
            .on_press(message)
            .look(move |t, s| Look {
                background: if active {
                    Some(t.panel)
                } else {
                    s.hovered.then_some(t.hover_ground)
                },
                edge: None,
                text: Some(if active { t.text } else { t.text_muted }),
            })
    };
    let console = pressable(
        row![
            icon(icons::TERMINAL, 13.0),
            label("Console").size(size::SMALL)
        ]
        .spacing(6)
        .align_y(Center),
    )
    .id(CONSOLE)
    .height(metric::FOOTER_BUTTON)
    .padding([0, 8])
    .radius(radius::CHIP)
    .on_press(Msg::ToggleConsole)
    .look(move |t, s| Look {
        background: if console_open {
            Some(t.panel)
        } else {
            s.hovered.then_some(t.hover_ground)
        },
        edge: None,
        text: Some(if console_open { t.text } else { t.text_muted }),
    });
    let tools = pressable(
        row![
            label("Tools").size(size::SMALL),
            icon(icons::CHEVRON_UP, 12.0)
        ]
        .spacing(6)
        .align_y(Center),
    )
    .id(TOOLS)
    .height(metric::FOOTER_BUTTON)
    .padding([0, 8])
    .radius(radius::CHIP)
    .look(|t, s| Look {
        background: s.hovered.then_some(t.hover_ground),
        edge: None,
        text: Some(t.text_muted),
    });
    let entries = vec![
        action("Cookies…", "", Msg::Cookies),
        action("Import…", "", Msg::Import),
        action("Export…", "", Msg::Export),
    ];
    let tools = dropdown(tools, entries)
        .placement(Placement::AboveEnd)
        .menu_width(160.0);
    let globals = pressable(label("Globals").size(size::SMALL))
        .id(GLOBALS)
        .height(metric::FOOTER_BUTTON)
        .padding([0, 8])
        .radius(radius::CHIP)
        .on_press(Msg::Globals)
        .look(|t, s| Look {
            background: s.hovered.then_some(t.hover_ground),
            edge: None,
            text: Some(t.text_muted),
        });
    row![
        console,
        spring(),
        globals,
        tools,
        tooltip(
            item(
                TOGGLE_SIDEBAR,
                icons::PANEL_LEFT,
                sidebar_open,
                Msg::ToggleSidebar
            ),
            commands::command(CommandId::ToggleSidebar).tooltip(Os::CURRENT),
        ),
        tooltip(
            item(
                TOGGLE_CONSOLE,
                icons::PANEL_BOTTOM,
                console_open,
                Msg::ToggleConsole
            ),
            commands::command(CommandId::ToggleConsole).tooltip(Os::CURRENT),
        ),
        tooltip(
            item(
                TOGGLE_RIGHT,
                icons::PANEL_RIGHT,
                right_open,
                Msg::ToggleRight
            ),
            commands::command(CommandId::ToggleRight).tooltip(Os::CURRENT),
        ),
    ]
    .spacing(4)
    .height(metric::FOOTER)
    .padding([0, 8])
    .align_y(Center)
    .into()
}
