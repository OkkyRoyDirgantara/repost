//! A name that was cut because its place was narrow is whole again as soon as there is room.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::model::tabs::{TabId, Tabs};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::tabs::tab_strip;
use iced::{Element, Task};

struct Page(Tabs);

#[derive(Debug, Clone)]
struct Close(TabId);

impl App for Page {
    type Message = Close;

    fn view(&self) -> Element<'_, Close> {
        tab_strip(
            &self.0,
            |_| api_ui_kit::icon::FILE,
            |_| Close(TabId(u64::MAX)),
        )
        .into()
    }

    fn update(&mut self, message: Close) -> Task<Close> {
        self.0.close(message.0);
        Task::none()
    }
}

/// Tabs with names that fit when the strip is wide. The first is the active one.
fn page(names: &[&str]) -> (Page, Vec<TabId>) {
    let mut tabs = Tabs::default();
    let ids: Vec<TabId> = names
        .iter()
        .map(|name| tabs.open(name, name, Some("GET"), false))
        .collect();
    tabs.activate(ids[0]);
    (Page(tabs), ids)
}

const NAMES: [&str; 3] = ["Create a product", "Get a product", "List all products"];

#[test]
fn the_names_of_the_tabs_are_whole_again_in_a_wider_window() {
    let wide = (900.0, 40.0);
    let first = Harness::new(page(&NAMES).0, wide).pixels(1.0).0;
    let mut h = Harness::new(page(&NAMES).0, wide);
    h.resize((420.0, 40.0));
    let _ = h.pixels(1.0);
    h.resize(wide);
    assert!(h.pixels(1.0).0 == first, "a name is still cut");
}

#[test]
fn the_name_of_a_tab_is_whole_again_when_others_are_closed() {
    let size = (420.0, 40.0);
    let first = Harness::new(page(&NAMES[..1]).0, size).pixels(1.0).0;
    let (page, ids) = page(&NAMES);
    let mut h = Harness::new(page, size);
    assert!(h.pixels(1.0).0 != first);
    h.send([Close(ids[1]), Close(ids[2])]);
    assert!(h.pixels(1.0).0 == first, "the name is still cut");
}
