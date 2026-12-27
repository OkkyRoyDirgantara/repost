//! What frames every screen: the header, the start page, the walk through the areas with
//! F6, the focus ring, Settings, the theme and the layout (ui-spec sections 2, 3, 9.1, 11
//! and 13).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::app::WindowMsg;
use api_app::commands::{self, COMMANDS, CommandId, Os};
use api_app::testkit::{SIZES, TestApp};
use api_app::{
    Message, banners, footer, header, home, page_request, platform, right_panel, settings, sidebar,
    tabs, workspaces,
};
use api_core::settings::{ResponsePosition, RightView, SidebarView, Theme};
use api_store::StoreEvent;
use api_ui_kit::model::shell::RightMode;
use api_ui_kit::theme::{dark, light, tokens};
use api_ui_kit::tokens::metric;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

fn id(text: &'static str) -> Option<Id> {
    Some(Id::from(text))
}

fn url(app: &TestApp) -> String {
    app.app().tabs.active_request().unwrap().url().to_owned()
}

/// Where the sign of Back or Forward is drawn. A button that takes no press is not a stop
/// of the keyboard, so it is found by its sign.
fn arrow(app: &mut TestApp, sign: char) -> iced::Rectangle {
    let header = |at: &iced::Rectangle| at.y + at.height <= metric::HEADER;
    let texts = app.h.texts();
    let found = texts
        .iter()
        .find(|(text, at)| *text == sign.to_string() && header(at));
    found.unwrap().1
}

// ---- header ----

#[test]
fn the_header_holds_its_parts_in_their_places_at_every_size() {
    for (width, height) in SIZES {
        let mut app = TestApp::with_size((width, height));
        saved_requests(&mut app, &["Login", "List users"]);
        click_tab(&mut app, "Login");
        let back = arrow(&mut app, api_ui_kit::icon::CHEVRON_LEFT);
        let forward = arrow(&mut app, api_ui_kit::icon::CHEVRON_RIGHT);
        let home = bounds(&mut app, header::HOME);
        let search = bounds(&mut app, header::SEARCH);
        let cog = bounds(&mut app, header::SETTINGS);
        // The window buttons of macOS lie in the first 80 px.
        let inset = platform::header_inset(false);
        assert!(back.x >= inset, "{back:?}");
        assert!(back.x < forward.x && forward.x < home.x && home.x < search.x);
        let workspace = bounds(&mut app, workspaces::BUTTON);
        assert!(home.x + home.width <= workspace.x && workspace.x + workspace.width < search.x);
        // Search: 420 x 32 in the middle of the window, and less in the smallest one, above all
        // where the window buttons take their part of the header.
        let wide = match width < 1_000.0 {
            true if cfg!(target_os = "macos") => 240.0,
            true => 276.0,
            false => header::SEARCH_WIDTH,
        };
        assert_eq!((search.width, search.height), (wide, 32.0));
        assert!((search.center_x() - width / 2.0).abs() < 0.5, "{search:?}");
        // Settings at the right edge.
        assert!((cog.x + cog.width - (width - 12.0)).abs() < 0.5, "{cog:?}");
        // Everything inside the 48 px of the header, in the middle of its height.
        for part in [back, forward, home, workspace, search, cog] {
            assert!(part.y >= 0.0 && part.y + part.height <= metric::HEADER);
            assert!((part.center_y() - metric::HEADER / 2.0).abs() < 0.5);
        }
        assert!(app.shows("Home") && app.shows("Search"));
        let label = commands::command(CommandId::Search)
            .shortcut_label(Os::CURRENT)
            .unwrap();
        assert!(app.shows(&label), "the shortcut stands in the pill");
    }
}

#[test]
fn in_full_screen_the_header_starts_at_the_edge() {
    let mut app = TestApp::new();
    let windowed = bounds(&mut app, header::HOME);
    app.send(Message::Window(WindowMsg::FullScreen(true)));
    let full = bounds(&mut app, header::HOME);
    let moved = platform::header_inset(false) - platform::header_inset(true);
    assert_eq!(windowed.x - full.x, moved);
    // The inset, then Back and Forward with their gaps.
    assert_eq!(
        full.x,
        platform::header_inset(true) + 2.0 * 4.0 + 2.0 * 28.0
    );
    if cfg!(target_os = "macos") {
        assert_eq!(
            (platform::header_inset(false), platform::header_inset(true)),
            (80.0, 12.0)
        );
    }
    // The search stays in the middle.
    assert_eq!(bounds(&mut app, header::SEARCH).center_x(), 640.0);
    app.send(Message::Window(WindowMsg::FullScreen(false)));
    assert_eq!(bounds(&mut app, header::HOME), windowed);
}

#[test]
fn an_empty_part_of_the_header_drags_the_window_and_its_buttons_keep_their_clicks() {
    let mut app = TestApp::new();
    app.record_debug_output();
    let asked = |app: &TestApp, what: &str| app.debug_output().matches(what).count();
    // Between the workspace and the search, and between the search and Settings. No real window is
    // there in a test, so nothing is dragged.
    for (count, x) in [(1, 415.0), (2, 1_000.0)] {
        app.h.move_to(point(x, 24.0));
        app.h.press();
        app.h.release();
        app.settle();
        assert_eq!(asked(&app, "TitleBar(Drag)"), count);
    }
    // A second press right after the first is a double click, not one more drag.
    app.h.press();
    app.h.release();
    app.settle();
    assert_eq!(asked(&app, "TitleBar(DoubleClick)"), 1);
    assert_eq!(asked(&app, "TitleBar(Drag)"), 2);

    // The controls keep their clicks.
    app.h.sleep(Duration::from_secs(2));
    app.click(header::SEARCH);
    assert!(app.app().palette.open);
    app.key(Named::Escape);
    app.click(header::SETTINGS);
    assert!(app.app().settings.open);
    app.key(Named::Escape);
    app.click(header::HOME);
    assert_eq!(asked(&app, "TitleBar("), 3);
    // Below the header nothing drags.
    app.h.click(point(700.0, 60.0));
    app.settle();
    assert_eq!(asked(&app, "TitleBar("), 3);
}

#[test]
fn back_and_forward_walk_through_the_tabs_that_were_shown() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["One", "Two", "Three"]);
    click_tab(&mut app, "One");
    click_tab(&mut app, "Three");
    click_tab(&mut app, "Two");
    let active = |app: &TestApp| active_title(app).unwrap();
    app.click(header::BACK);
    assert_eq!(active(&app), "Three");
    app.click(header::BACK);
    assert_eq!(active(&app), "One");
    app.click(header::FORWARD);
    assert_eq!(active(&app), "Three");
    // With the keys.
    focus(&mut app, header::FORWARD);
    app.key(Named::Enter);
    assert_eq!(active(&app), "Two");
    // At the end Forward takes no press: it is dimmed and not a stop of the keyboard.
    let forward = arrow(&mut app, api_ui_kit::icon::CHEVRON_RIGHT);
    app.h.click(forward.center());
    app.settle();
    assert_eq!(active(&app), "Two");
    let stops: Vec<Option<Id>> = app.h.focusables().into_iter().map(|stop| stop.0).collect();
    assert!(stops.contains(&id(header::BACK)));
    assert!(!stops.contains(&id(header::FORWARD)));
    // Back also leaves the start page.
    app.click(header::HOME);
    assert!(app.shows(home::RECENT_TITLE));
    app.click(header::BACK);
    assert!(!app.shows(home::RECENT_TITLE));
    assert_eq!(active(&app), "Three");
}

// ---- the start page ----

/// The names in "Recent", from the top.
fn recent(app: &mut TestApp) -> Vec<String> {
    let mut lines = Vec::new();
    for index in 0..home::RECENT_LINES {
        let Some(line) = app.h.bounds(Id::from(format!("{}-{index}", home::RECENT))) else {
            break;
        };
        // The name is the widest text of the line.
        let texts = app.h.texts();
        let name = texts
            .iter()
            .filter(|(_, at)| line.contains(at.center()))
            .max_by(|a, b| a.1.width.total_cmp(&b.1.width))
            .unwrap();
        lines.push(name.0.clone());
    }
    lines
}

#[test]
fn home_shows_the_start_page_over_the_tabs_and_a_line_brings_its_tab_back() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login", "List users"]);
    type_url(&mut app, "https://example.test/users");
    assert_eq!(
        app.app().title(),
        format!("List users - {}", api_core::app::APP_NAME)
    );

    app.click(header::HOME);
    assert!(app.shows(home::RECENT_TITLE));
    assert!(!app.shows(home::FIRST_TITLE));
    // The tabs are not closed, and what was typed is kept.
    assert_eq!(titles(&app), ["Login", "List users"]);
    assert_eq!(dirty(&app), ["List users"]);
    assert_eq!(app.app().title(), api_core::app::APP_NAME);
    assert!(app.h.bounds(Id::from(page_request::URL)).is_none());
    assert_eq!(recent(&mut app), ["Login", "List users"]);
    // Each line tells where the item lies.
    let line = bounds(&mut app, "home-recent-0");
    let texts = app.h.texts();
    for text in ["GET", "Login", "New Collection"] {
        assert!(
            texts
                .iter()
                .any(|(shown, at)| shown == text && line.contains(at.center())),
            "{text} is not in the first line"
        );
    }
    // The ways to begin are still there.
    assert!(app.shows("New request") && app.shows("New collection") && app.shows("Import"));

    // Home again goes back to the tab as it was.
    app.click(header::HOME);
    assert!(!app.shows(home::RECENT_TITLE));
    assert_eq!(url(&app), "https://example.test/users");

    // With the keys: Home, then the line of the other tab.
    focus(&mut app, header::HOME);
    app.key(Named::Enter);
    assert!(app.shows(home::RECENT_TITLE));
    focus(&mut app, "home-recent-0");
    app.key(Named::Enter);
    assert!(!app.shows(home::RECENT_TITLE));
    assert_eq!(active_title(&app).as_deref(), Some("Login"));
    assert_eq!(titles(&app), ["Login", "List users"]);
    // A click on a tab leaves the start page too.
    app.click(header::HOME);
    click_tab(&mut app, "List users");
    assert_eq!(url(&app), "https://example.test/users");
}

#[test]
fn without_tabs_the_work_area_lists_what_was_open_and_opens_it_again_with_its_text() {
    let mut app = TestApp::new();
    // A first start: nothing was opened yet.
    assert!(app.shows(home::FIRST_TITLE));
    assert!(recent(&mut app).is_empty());

    saved_requests(&mut app, &["Login", "List users"]);
    click_tab(&mut app, "Login");
    app.shortcut('w', Code::KeyW);
    app.shortcut('w', Code::KeyW);
    assert!(titles(&app).is_empty());
    // The one that was closed last is at the top.
    assert!(!app.shows(home::FIRST_TITLE));
    assert_eq!(recent(&mut app), ["List users", "Login"]);
    assert!(app.shows("New request") && app.shows("New collection"));

    // A request that is in no collection yet, with text: an open tab comes first.
    app.shortcut('t', Code::KeyT);
    type_url(&mut app, "https://example.test/scratch");
    wait_for_draft(&mut app);
    let scratch = active_title(&app).unwrap();

    // The list is the store's: it is the same after a restart.
    let mut app = app.restart();
    assert!(app.shows("https://example.test/scratch"));
    app.click(header::HOME);
    assert_eq!(recent(&mut app), [scratch.as_str(), "List users", "Login"]);

    // A closed tab opens again from its line.
    app.click("home-recent-2");
    assert_eq!(active_title(&app).as_deref(), Some("Login"));
    assert_eq!(titles(&app).len(), 2);
    assert!(!app.shows(home::RECENT_TITLE));
    // It is an open tab now, and the other closed one moves up.
    app.click(header::HOME);
    assert_eq!(recent(&mut app).len(), 3);
    assert_eq!(recent(&mut app)[2], "List users");
}

#[test]
fn the_cards_of_the_start_page_begin_something_new() {
    let mut app = TestApp::new();
    // The mouse.
    app.click_text("New request");
    assert_eq!(titles(&app).len(), 1);
    assert_eq!(app.focused(), id(page_request::URL));
    app.click(header::HOME);
    // The keys.
    focus(&mut app, "home-2");
    app.key(Named::Enter);
    assert_eq!(app.on_disk().sidebar.len(), 1);
    assert!(app.shows(sidebar::NEW_COLLECTION_NAME));
}

// ---- F6 and the focus ring ----

fn next_area(app: &mut TestApp) -> Option<Id> {
    let keys = commands::command(CommandId::NextArea).shortcut(Os::CURRENT);
    press(app, keys.unwrap());
    app.focused()
}

fn previous_area(app: &mut TestApp) -> Option<Id> {
    let keys = commands::command(CommandId::PreviousArea).shortcut(Os::CURRENT);
    press(app, keys.unwrap());
    app.focused()
}

/// Presses F6 until the focus is back where it started. Returns the stops on the way.
fn round(app: &mut TestApp) -> Vec<Id> {
    let start = app.focused();
    let mut stops = Vec::new();
    for _ in 0..12 {
        let at = next_area(app);
        if at == start {
            return stops;
        }
        stops.push(at.expect("F6 leaves the keyboard somewhere"));
    }
    panic!("F6 does not come back: {stops:?}");
}

fn ids(names: &[&'static str]) -> Vec<Id> {
    names.iter().map(|name| Id::from(*name)).collect()
}

#[test]
fn f6_walks_through_the_areas_in_the_order_of_the_spec_and_skips_what_is_closed() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    app.click(page_request::URL);
    // Request, response, strip, footer, header, rail, sidebar, tab bar.
    let all = [
        page_request::RESPONSE_MENU,
        "strip-0",
        footer::CONSOLE,
        header::HOME,
        "rail-0",
        sidebar::FILTER,
        tabs::STRIP,
    ];
    assert_eq!(round(&mut app), ids(&all));
    // Backwards it is the same way in the other direction.
    let mut back = Vec::new();
    for _ in 0..all.len() {
        back.push(previous_area(&mut app).unwrap());
    }
    back.reverse();
    assert_eq!(back, ids(&all));
    assert_eq!(previous_area(&mut app), id(page_request::URL));

    // F6 in a text field types nothing.
    app.type_text("abc");
    next_area(&mut app);
    previous_area(&mut app);
    assert_eq!(url(&app), "abc");

    // A strip above the tabs is an area of its own, between the header and the rail.
    let tab_id = app.on_disk().tabs[0].id.clone();
    app.send(Message::Store(api_app::store::Event(
        StoreEvent::DraftFailed {
            tab_id: tab_id.clone(),
            error: api_store::StoreError::Stopped.into(),
        },
    )));
    let stops = round(&mut app);
    let at = stops
        .iter()
        .position(|stop| *stop == Id::from(banners::RETRY));
    assert_eq!(at, Some(4), "{stops:?}");
    assert_eq!(stops[3], Id::from(header::HOME));
    assert_eq!(stops[5], Id::from("rail-0"));
    app.send(Message::Store(api_app::store::Event(
        StoreEvent::DraftSaved { tab_id },
    )));

    // The closed sidebar is skipped.
    app.send(Message::Command(CommandId::ToggleSidebar));
    let stops = round(&mut app);
    assert!(!stops.contains(&Id::from(sidebar::FILTER)), "{stops:?}");
    assert_eq!(stops.len(), all.len() - 1);
    app.send(Message::Command(CommandId::ToggleSidebar));

    // The open right panel is the area of the strip.
    click_info(&mut app);
    app.click(page_request::URL);
    let stops = round(&mut app);
    assert_eq!(stops.len(), all.len(), "{stops:?}");
    app.click(right_panel::CLOSE);

    // The start page takes the place of the request; it has no response.
    app.click(header::HOME);
    focus(&mut app, "home-recent-0");
    let stops = round(&mut app);
    assert!(!stops.contains(&Id::from(page_request::RESPONSE_MENU)));
    assert_eq!(stops.len(), all.len() - 1, "{stops:?}");
}

#[test]
fn f6_comes_back_to_the_element_that_was_used_last_in_an_area() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    focus(&mut app, sidebar::MORE);
    assert_eq!(next_area(&mut app), id(tabs::STRIP));
    assert_eq!(next_area(&mut app), id(page_request::URL));
    assert_eq!(previous_area(&mut app), id(tabs::STRIP));
    assert_eq!(previous_area(&mut app), id(sidebar::MORE));
    // In the header too.
    focus(&mut app, header::SETTINGS);
    next_area(&mut app);
    assert_eq!(previous_area(&mut app), id(header::SETTINGS));
    // In a dialog F6 stays inside it.
    app.key(Named::Enter);
    assert!(app.app().settings.open);
    let inside = app.focused();
    assert_eq!(next_area(&mut app), inside);
}

/// How many pixels inside `area` (and up to 4 px around it) have this colour.
fn painted(app: &mut TestApp, area: iced::Rectangle, color: iced::Color) -> usize {
    let (pixels, size) = app.h.pixels(1.0);
    let [r, g, b, _] = color.into_rgba8();
    let mut count = 0;
    let (left, top) = (
        (area.x - 4.0).max(0.0) as u32,
        (area.y - 4.0).max(0.0) as u32,
    );
    let right = ((area.x + area.width + 4.0) as u32).min(size.width);
    let bottom = ((area.y + area.height + 4.0) as u32).min(size.height);
    for y in top..bottom {
        for x in left..right {
            let at = ((y * size.width + x) * 4) as usize;
            if pixels[at..at + 3] == [r, g, b] {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn the_focus_ring_shows_where_the_keyboard_is_in_both_themes() {
    for (choice, theme) in [(Theme::Light, light()), (Theme::Dark, dark())] {
        let mut app = TestApp::new();
        app.choose_theme(choice);
        saved_requests(&mut app, &["Login"]);
        app.click(page_request::URL);
        let link = tokens(&theme).link;
        let mut places = Vec::new();
        for _ in 0..8 {
            let stop = next_area(&mut app).unwrap();
            let area = app.h.bounds(stop.clone()).unwrap();
            // Two pixels wide, all the way round: at least as many pixels as one long and
            // one short side are long.
            let ring = painted(&mut app, area, link);
            assert!(
                ring as f32 >= area.width + area.height,
                "{stop:?}: {ring} pixels of the ring around {area:?}"
            );
            places.push((stop, area));
        }
        // The ring is at one place only: where the keyboard left, it is gone.
        let (now, _) = places.pop().unwrap();
        assert_eq!(now, Id::from(page_request::URL));
        for (stop, area) in places {
            assert_eq!(painted(&mut app, area, link), 0, "{stop:?} keeps a ring");
        }
    }
}

// ---- Settings ----

#[test]
fn settings_opens_from_the_header_the_keys_and_the_palette_and_gives_the_focus_back() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    app.click(page_request::URL);
    app.type_text("https://example.test");

    // The shortcut, from a text field.
    app.shortcut(',', Code::Comma);
    assert!(app.shows("Settings"));
    for page in settings::Page::ALL {
        assert!(app.shows(page.title()), "{page:?}");
    }
    // The keyboard is inside the dialog and stays there.
    assert_eq!(app.focused(), id("settings-page-0"));
    app.click_text("Themes");
    let mut stops = Vec::new();
    let pages = settings::Page::ALL.len();
    for _ in 0..pages + 8 {
        app.key(Named::Tab);
        stops.push(app.focused().unwrap());
    }
    let mut inside: Vec<Id> = (0..pages)
        .map(|page| Id::from(format!("settings-page-{page}")))
        .collect();
    inside.extend([Id::from("settings-theme-0"), Id::from(settings::DONE)]);
    for stop in &stops {
        let known = inside.contains(stop);
        assert!(known || format!("{stop:?}").contains("dialog"), "{stop:?}");
    }
    assert!(stops.contains(&Id::from(settings::DONE)));
    assert!(!stops.contains(&Id::from(page_request::URL)));
    // Escape closes, and the keyboard is back in the field, with nothing typed into it.
    app.key(Named::Escape);
    assert!(!app.app().settings.open);
    assert_eq!(app.focused(), id(page_request::URL));
    assert_eq!(url(&app), "https://example.test");

    // The button of the header; Done closes.
    app.click(header::SETTINGS);
    assert!(app.app().settings.open);
    app.click(settings::DONE);
    assert!(!app.app().settings.open);

    // The palette.
    shift_shortcut(&mut app, 'p', Code::KeyP);
    app.type_text("settings");
    app.key(Named::Enter);
    assert!(app.app().settings.open && !app.app().palette.open);
    assert_eq!(app.focused(), id("settings-page-0"));
    // The cross closes too: it is the stop before the list of pages.
    key_with(&mut app, Named::Tab, Modifiers::SHIFT);
    assert_ne!(app.focused(), id("settings-page-0"));
    app.key(Named::Enter);
    assert!(!app.app().settings.open);
}

#[test]
fn the_theme_is_chosen_with_the_keys_and_nothing_is_lost_when_it_changes() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login", "List users"]);
    app.click(page_request::URL);
    app.type_text("https://example.test/unsaved");
    let ground = |app: &mut TestApp| {
        let (pixels, _) = app.h.pixels(1.0);
        [pixels[0], pixels[1], pixels[2]]
    };
    let rgb = |color: iced::Color| {
        let [r, g, b, _] = color.into_rgba8();
        [r, g, b]
    };
    assert_eq!(ground(&mut app), rgb(tokens(&light()).ground));

    app.shortcut(',', Code::Comma);
    app.click_text("Themes");
    // Tab to the choices; the arrows move, Space takes.
    focus(&mut app, "settings-page-6");
    app.key(Named::Tab);
    assert_eq!(app.focused(), id("settings-theme-0"));
    app.key(Named::ArrowDown);
    app.key(Named::ArrowDown);
    assert_eq!(app.focused(), id("settings-theme-2"));
    // Moving alone changes nothing.
    assert_eq!(app.app().theme.choice, Theme::System);
    app.key(Named::Space);
    assert_eq!(app.app().theme.choice, Theme::Dark);
    // At once, with the dialog still open and the keyboard where it was.
    assert!(app.app().settings.open);
    assert_eq!(app.focused(), id("settings-theme-2"));
    // The dialog itself is dark now; the window behind it lies under the dimming.
    let dialog = |app: &mut TestApp| {
        let (pixels, size) = app.h.pixels(1.0);
        let at = ((400 * size.width + 640) * 4) as usize;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    };
    assert_eq!(dialog(&mut app), rgb(tokens(&dark()).panel));
    assert_eq!(app.on_disk().settings.ui.theme, Theme::Dark);

    app.key(Named::ArrowUp);
    app.key(Named::Enter);
    assert_eq!(app.app().theme.choice, Theme::Light);
    assert_eq!(dialog(&mut app), rgb(tokens(&light()).panel));
    app.key(Named::ArrowUp);
    app.key(Named::Space);
    assert_eq!(app.app().theme.choice, Theme::System);
    app.key(Named::ArrowDown);
    app.key(Named::ArrowDown);
    app.key(Named::Space);
    app.key(Named::Escape);
    assert_eq!(ground(&mut app), rgb(tokens(&dark()).ground));

    // Nothing was lost on the way: the tabs, the unsaved text, the place of the keyboard,
    // and the history of the field.
    assert_eq!(titles(&app), ["Login", "List users"]);
    assert_eq!(dirty(&app), ["List users"]);
    assert_eq!(url(&app), "https://example.test/unsaved");
    assert_eq!(app.focused(), id(page_request::URL));
    app.type_text("!");
    assert_eq!(url(&app), "https://example.test/unsaved!");
    app.shortcut('z', Code::KeyZ);
    assert_ne!(url(&app), "https://example.test/unsaved!");
    assert!(app.app().theme.is_dark());
    app.type_text("https://example.test/kept");

    // The choice is there after a restart, and so is the text.
    let mut app = app.restart();
    assert_eq!(app.app().theme.choice, Theme::Dark);
    assert_eq!(ground(&mut app), rgb(tokens(&dark()).ground));
    assert_eq!(dirty(&app), ["List users"]);
}

#[test]
fn the_shortcuts_page_lists_every_command_with_its_keys() {
    let mut app = TestApp::new();
    app.shortcut(',', Code::Comma);
    app.click_text("Shortcuts");
    assert_eq!(app.app().settings.page, settings::Page::Shortcuts);
    let filter = bounds(&mut app, settings::SHORTCUT_FILTER);
    let texts = app.h.texts();
    // The list lies below the field and is as wide.
    let in_list = |text: &str| {
        texts
            .iter()
            .find(|(shown, at)| {
                shown == text && at.y > filter.y + filter.height && at.x >= filter.x - 1.0
            })
            .map(|(_, at)| *at)
    };
    for command in COMMANDS.iter() {
        let title = command.title();
        let title = title.trim_end_matches('…');
        if !command.is_built() {
            assert!(in_list(title).is_none(), "{title} comes later");
            continue;
        }
        let row = in_list(title).unwrap_or_else(|| panic!("{title} is not listed"));
        if let Some(keys) = command.shortcut_label(Os::CURRENT) {
            let same_row = texts
                .iter()
                .any(|(shown, at)| *shown == keys && (at.center_y() - row.center_y()).abs() < 2.0);
            assert!(same_row, "{title} is listed without {keys}");
        }
    }

    // The field narrows the list, by the name and by the keys.
    app.click(settings::SHORTCUT_FILTER);
    app.type_text("save");
    assert!(app.shows("Save") && app.shows("Save As") && app.shows("Save as Example"));
    assert!(!app.shows("Close Tab"));
    assert_eq!(app.app().settings.shortcuts(Os::CURRENT).len(), 3);
    app.shortcut('a', Code::KeyA);
    app.type_text("F6");
    let found = app.app().settings.shortcuts(Os::CURRENT);
    let ids: Vec<CommandId> = found.iter().map(|found| found.0.id).collect();
    assert_eq!(ids, [CommandId::NextArea, CommandId::PreviousArea]);
    app.shortcut('a', Code::KeyA);
    app.type_text("zebra");
    assert!(app.shows("No command matches \"zebra\""));
    app.click(settings::CLEAR_FILTER);
    assert!(app.shows("Close Tab"));
    assert_eq!(app.focused(), Some(Id::from(settings::SHORTCUT_FILTER)));
    app.type_text("zebra");
    assert!(!app.shows("Close Tab"));
    app.shortcut('a', Code::KeyA);
    app.key(Named::Backspace);

    // All the lines are one stop of the keyboard.
    let list = bounds(&mut app, settings::SHORTCUT_FILTER);
    let stops = app.h.focusables();
    let in_list = stops.iter().filter(|(_, at, _)| {
        at.y > list.y + list.height && at.x >= list.x - 1.0 && at.width > 300.0
    });
    assert_eq!(in_list.count(), 1);

    // The dialog opens again on the page it showed, with an empty field.
    app.click(settings::SHORTCUT_FILTER);
    app.type_text("quit");
    app.click(settings::DONE);
    app.click(header::SETTINGS);
    assert_eq!(app.app().settings.page, settings::Page::Shortcuts);
    assert!(app.shows("Close Tab"));
    // The dialog has one size on both pages, so nothing jumps.
    let done = bounds(&mut app, settings::DONE);
    app.click_text("Themes");
    assert_eq!(bounds(&mut app, settings::DONE), done);
}

#[test]
fn settings_changed_from_another_place_show_at_once() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    let (store, _) = app.other_hand();
    store
        .update_settings(|settings| {
            settings.ui.theme = Theme::Dark;
            settings.ui.response_position = ResponsePosition::Right;
            settings.ui.layout.sidebar.open = false;
            settings.ui.layout.right.view = Some(RightView::Info);
            settings.ui.layout.right.open = true;
        })
        .wait()
        .unwrap();
    app.settle();
    assert_eq!(app.app().theme.choice, Theme::Dark);
    assert_eq!(app.app().shell.position(), ResponsePosition::Right);
    assert!(!app.app().shell.sizes.sidebar_open);
    assert!(!app.shows("Collections"));
    assert!(app.app().shell.sizes.right_open);
    // The size of the window is the system's: it is not taken from the settings.
    assert_eq!(app.app().shell.window, iced::Size::new(1_280.0, 800.0));

    // What this window does afterwards still counts, and is what the store keeps.
    app.send(Message::Command(CommandId::ToggleSidebar));
    assert!(app.app().shell.sizes.sidebar_open);
    app.choose_theme(Theme::Light);
    assert_eq!(app.app().theme.choice, Theme::Light);
    let disk = app.on_disk().settings.ui;
    assert_eq!(disk.theme, Theme::Light);
    assert!(disk.layout.sidebar.open);
    assert_eq!(disk.layout.sidebar.view, SidebarView::Items);
}

// ---- layout ----

/// The middle of the gap between the sidebar and the work area.
fn sidebar_gap(app: &mut TestApp) -> iced::Point {
    let tree = bounds(app, sidebar::TREE);
    point(tree.x + tree.width + metric::GAP / 2.0, 400.0)
}

#[test]
fn the_width_of_the_sidebar_is_dragged_within_its_limits_kept_and_reset() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    let width = |app: &TestApp| app.app().shell.sizes.sidebar;
    let stored = |app: &TestApp| app.on_disk().settings.ui.layout.sidebar.width;
    assert_eq!((width(&app), stored(&app)), (264.0, 264.0));

    let from = sidebar_gap(&mut app);
    app.h.drag(from, point(from.x + 100.0, 400.0));
    // Written when the mouse lets go, not for every step.
    assert_eq!(width(&app), 364.0);
    assert_eq!(stored(&app), 264.0);
    app.h.release();
    app.settle();
    assert_eq!(stored(&app), 364.0);
    assert_eq!(bounds(&mut app, sidebar::TREE).width, 364.0);

    // 220 to 480.
    let from = sidebar_gap(&mut app);
    drag(&mut app, from, point(from.x + 600.0, 400.0));
    assert_eq!(width(&app), 480.0);
    let from = sidebar_gap(&mut app);
    drag(&mut app, from, point(from.x - 600.0, 400.0));
    assert_eq!((width(&app), stored(&app)), (220.0, 220.0));

    let mut app = app.restart();
    assert_eq!(width(&app), 220.0);
    assert_eq!(bounds(&mut app, sidebar::TREE).width, 220.0);

    // A double click on the gap gives the first width back.
    let at = sidebar_gap(&mut app);
    app.h.click(at);
    app.h.click(at);
    app.settle();
    assert_eq!((width(&app), stored(&app)), (264.0, 264.0));
}

#[test]
fn the_width_of_the_right_panel_is_dragged_within_its_limits_kept_and_reset() {
    let mut app = TestApp::with_size((1_440.0, 900.0));
    saved_requests(&mut app, &["Login"]);
    // Without the sidebar there is room for the widest panel beside the work area.
    app.send(Message::Command(CommandId::ToggleSidebar));
    click_info(&mut app);
    let width = |app: &TestApp| app.app().shell.sizes.right;
    let stored = |app: &TestApp| app.on_disk().settings.ui.layout.right.width;
    // The middle of the gap left of the panel. Its cross lies 12 px from its right edge.
    let gap = |app: &mut TestApp| {
        let cross = bounds(app, right_panel::CLOSE);
        let left = cross.x + cross.width + 12.0 - app.app().shell.sizes.right;
        point(left - metric::GAP / 2.0, 450.0)
    };
    assert_eq!((width(&app), stored(&app)), (300.0, 300.0));

    let from = gap(&mut app);
    app.h.drag(from, point(from.x - 100.0, 450.0));
    assert_eq!((width(&app), stored(&app)), (400.0, 300.0));
    app.h.release();
    app.settle();
    assert_eq!(stored(&app), 400.0);
    // The page gave the room: it ends where the panel begins.
    let page = bounds(&mut app, page_request::URL);
    assert!(page.x + page.width < gap(&mut app).x);

    // 280 to 560.
    let from = gap(&mut app);
    drag(&mut app, from, point(from.x - 900.0, 450.0));
    assert_eq!(width(&app), 560.0);
    let from = gap(&mut app);
    drag(&mut app, from, point(from.x + 900.0, 450.0));
    assert_eq!((width(&app), stored(&app)), (280.0, 280.0));

    let mut app = app.restart();
    assert!(app.app().shell.sizes.right_open);
    assert_eq!(width(&app), 280.0);

    let at = gap(&mut app);
    app.h.click(at);
    app.h.click(at);
    app.settle();
    assert_eq!((width(&app), stored(&app)), (300.0, 300.0));
}

#[test]
fn the_work_area_has_the_widths_of_the_spec_and_never_less_than_480() {
    for ((width, height), work) in SIZES.into_iter().zip([872.0, 552.0, 1_032.0]) {
        let mut app = TestApp::with_size((width, height));
        saved_requests(&mut app, &["Login"]);
        assert_eq!(app.app().shell.frame(0.0).work, work, "window {width}");
        // On the screen: the tab bar starts where the work area does, the strip of the
        // right panel ends it.
        let bar = bounds(&mut app, tabs::STRIP);
        let strip = bounds(&mut app, "strip-0");
        assert_eq!(bar.x, 72.0 + 8.0 + 264.0 + 8.0);
        assert!(strip.x > bar.x + work, "{strip:?}");
        // Closing the sidebar adds its width and one gap.
        app.send(Message::Command(CommandId::ToggleSidebar));
        assert_eq!(app.app().shell.frame(0.0).work, work + 272.0);
        assert_eq!(bounds(&mut app, tabs::STRIP).x, 72.0 + 8.0);
    }

    // A sidebar of 480 in the smallest window: it gets narrower on the screen so that 480
    // stay for the work area. The width that is kept does not change.
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    let from = sidebar_gap(&mut app);
    drag(&mut app, from, point(from.x + 600.0, 400.0));
    assert_eq!(bounds(&mut app, sidebar::TREE).width, 480.0);
    app.resize((960.0, 600.0));
    let frame = app.app().shell.frame(0.0);
    assert_eq!(frame.work, 480.0);
    let shown = bounds(&mut app, sidebar::TREE).width;
    assert_eq!(shown, 264.0 + 552.0 - 480.0);
    assert_eq!(app.app().shell.sizes.sidebar, 480.0);
    app.wait(Duration::from_millis(1_100));
    assert_eq!(app.on_disk().settings.ui.layout.sidebar.width, 480.0);
    app.resize((1_440.0, 900.0));
    assert_eq!(bounds(&mut app, sidebar::TREE).width, 480.0);
}

#[test]
fn the_right_panel_pushes_from_1196_on_and_covers_below_decided_from_the_real_width() {
    let mut app = TestApp::with_size((1_196.0, 800.0));
    saved_requests(&mut app, &["Login"]);
    click_info(&mut app);
    let mode = |app: &TestApp| app.app().shell.frame(0.0).right.map(|right| right.1);
    assert_eq!(mode(&app), Some(RightMode::Push));
    assert_eq!(app.app().shell.frame(0.0).work, 480.0);
    let pushed = bounds(&mut app, page_request::URL);

    app.resize((1_195.0, 800.0));
    assert_eq!(mode(&app), Some(RightMode::Overlay));
    let covered = bounds(&mut app, page_request::URL);
    assert!(
        covered.width > pushed.width + 200.0,
        "{pushed:?} {covered:?}"
    );

    // The window grows before the app is told: the very next frame already pushes.
    app.h.resize((1_300.0, 800.0));
    assert_eq!(
        app.app().shell.window.width,
        1_195.0,
        "the app was not told yet"
    );
    let url = bounds(&mut app, page_request::SEND);
    let close = bounds(&mut app, right_panel::CLOSE);
    assert!(url.x + url.width < close.x - 250.0, "{url:?} {close:?}");
    // And the other way round.
    app.resize((1_300.0, 800.0));
    app.h.resize((1_000.0, 800.0));
    let url = bounds(&mut app, page_request::SEND);
    let close = bounds(&mut app, right_panel::CLOSE);
    assert!(url.x + url.width > close.x, "{url:?} {close:?}");

    // While the panel pushes, the sidebar cannot be dragged so far that less than 480
    // stay for the work area.
    app.resize((1_280.0, 800.0));
    assert_eq!(mode(&app), Some(RightMode::Push));
    let from = sidebar_gap(&mut app);
    drag(&mut app, from, point(from.x + 400.0, 400.0));
    assert_eq!(app.app().shell.frame(0.0).work, 480.0);
    assert_eq!(app.app().shell.sizes.sidebar, 264.0 + 872.0 - 308.0 - 480.0);
    // The panels open and close without the mouse.
    focus(&mut app, footer::TOGGLE_RIGHT);
    app.key(Named::Enter);
    assert!(!app.app().shell.sizes.right_open);
    key_with(&mut app, Named::Enter, Modifiers::empty());
    assert!(app.app().shell.sizes.right_open);
}

#[test]
fn pictures_of_the_start_page_and_settings() {
    let Some(dir) = shots() else {
        return;
    };
    let mut app = TestApp::new();
    app.render_all(&dir, "home-first");
    saved_requests(&mut app, &["Login", "List users", "Delete user"]);
    app.click(header::HOME);
    app.render_all(&dir, "home-recent");
    app.click(header::HOME);
    app.shortcut(',', Code::Comma);
    app.key(Named::Tab);
    app.key(Named::Tab);
    app.render_all(&dir, "settings-themes");
    app.click_text("Shortcuts");
    app.render_all(&dir, "settings-shortcuts");
    app.click(settings::SHORTCUT_FILTER);
    app.type_text("tab");
    app.render_all(&dir, "settings-shortcuts-filter");
}
