//! The rail at the left: one button for every view of the sidebar.
//!
//! Owner: the rail author. A view appears here when its milestone builds it (roadmap
//! section 3).

use api_core::settings::SidebarView;
use api_ui_kit::icon as icons;
use api_ui_kit::layout::Element;
use api_ui_kit::widget::nav::{NavItem, rail};

use crate::effect::{Effect, Step};

pub const ID: &str = "rail";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    Show(SidebarView),
}

/// The views that are built, in the order of the rail.
pub fn views() -> &'static [SidebarView] {
    &[
        SidebarView::Items,
        SidebarView::Environments,
        SidebarView::History,
    ]
}

pub fn update(msg: Msg) -> Step<Msg> {
    let Msg::Show(view) = msg;
    Step::effect(Effect::Rail(view))
}

/// `shown` is the view of the open sidebar, `None` while the sidebar is closed.
pub fn view<'a>(shown: Option<SidebarView>) -> Element<'a, Msg> {
    let items = views().iter().map(|view| {
        let (icon, name, tip) = match view {
            SidebarView::Items => (icons::TEXT_ALIGN_START, "Items", "Items"),
            SidebarView::Environments => (icons::LAYERS, "Env", "Environments"),
            SidebarView::History => (icons::CLOCK, "History", "History"),
        };
        NavItem {
            icon,
            name,
            tip,
            message: Msg::Show(*view),
            mark: false,
        }
    });
    let active = shown.and_then(|shown| views().iter().position(|view| *view == shown));
    rail(ID, items, active)
}
