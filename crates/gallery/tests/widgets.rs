//! The widgets of the catalog, used the way a person uses them: with the
//! mouse and with the keyboard, without a window.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use api_ui_kit::focus::{Move, go};
use api_ui_kit::testkit::Harness;
use api_ui_kit::widget::field::is_shortened;
use gallery::catalog::{Catalog, Msg, Page};
use iced::advanced::widget::Id;
use iced::keyboard::{Modifiers, key::Named};
use iced::{Point, Rectangle};

type Window = Harness<Catalog>;

const NONE: Modifiers = Modifiers::empty();

fn open(page: Page) -> Window {
    Harness::new(Catalog::new(page, false), page.size())
}

fn name(id: Option<Id>) -> String {
    // `Id` has no accessor for its text.
    let text = format!("{id:?}");
    text.split('"').nth(1).unwrap_or(&text).to_owned()
}

fn focused(h: &mut Window) -> String {
    name(h.focused())
}

fn focus(h: &mut Window, id: &'static str) {
    h.run(go(Move::To(id.into())).map(|_| Msg::Nothing));
    assert_eq!(focused(h), id);
}

fn middle(bounds: Rectangle) -> Point {
    bounds.center()
}

fn at(h: &mut Window, id: &'static str) -> Point {
    middle(
        h.place(id)
            .unwrap_or_else(|| panic!("{id} is not on the screen")),
    )
}

/// Which of the widgets `{id}-0`, `{id}-1`, … are on the screen.
fn members(h: &mut Window, id: &str, count: usize) -> Vec<usize> {
    (0..count)
        .filter(|i| h.place(Id::from(format!("{id}-{i}"))).is_some())
        .collect()
}

/// How often `text` is on the screen. Some texts are also part of the page.
fn times(h: &mut Window, text: &str) -> usize {
    h.texts().iter().filter(|(shown, _)| shown == text).count()
}

fn text_at(h: &mut Window, text: &str) -> Point {
    middle(
        h.text_bounds(text)
            .unwrap_or_else(|| panic!("\"{text}\" is not shown")),
    )
}

#[test]
fn choices_follow_the_mouse_and_the_keyboard() {
    let mut h = open(Page::Buttons);

    // Checkbox: the box and its text both switch it.
    let second = at(&mut h, "check-1");
    h.click(second);
    assert_eq!(h.app.checks, [true, true]);
    let text = text_at(&mut h, "Verify SSL");
    h.click(text);
    assert_eq!(h.app.checks, [true, false]);
    focus(&mut h, "check-0");
    h.key(Named::Space, NONE);
    assert_eq!(h.app.checks, [false, false]);
    // A disabled one is no Tab stop and ignores a click.
    assert!(h.bounds("check-off").is_none());
    let disabled = text_at(&mut h, "Disabled, on");
    h.click(disabled);
    assert_eq!(h.app.checks, [false, false]);

    // Radio buttons: one Tab stop, arrows move, Space chooses.
    focus(&mut h, "theme-1");
    h.key(Named::ArrowDown, NONE);
    assert_eq!((focused(&mut h).as_str(), h.app.radio), ("theme-2", 1));
    h.key(Named::Space, NONE);
    assert_eq!(h.app.radio, 2);
    h.key(Named::Tab, NONE);
    assert!(!focused(&mut h).starts_with("theme-"));
    h.key(Named::Tab, Modifiers::SHIFT);
    assert_eq!(focused(&mut h), "theme-2");
    let system = text_at(&mut h, "System");
    h.click(system);
    assert_eq!(h.app.radio, 0);

    // Toggle.
    let toggle = at(&mut h, "toggle");
    h.click(toggle);
    assert!(!h.app.toggled);
    focus(&mut h, "toggle");
    h.key(Named::Enter, NONE);
    assert!(h.app.toggled);
    assert!(h.bounds("toggle-off").is_none());

    // Segmented control.
    let raw = at(&mut h, "view-1");
    h.click(raw);
    assert_eq!(h.app.segment, 1);
    focus(&mut h, "view-1");
    h.key(Named::ArrowRight, NONE);
    assert_eq!((focused(&mut h).as_str(), h.app.segment), ("view-2", 1));
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.segment, 2);
    h.key(Named::ArrowLeft, NONE);
    h.key(Named::ArrowLeft, NONE);
    h.key(Named::Space, NONE);
    assert_eq!(h.app.segment, 0);
}

#[test]
fn a_select_opens_takes_letters_and_gives_the_focus_back() {
    let mut h = open(Page::Buttons);
    assert!(!h.shows("XML"));
    focus(&mut h, "format");
    h.key(Named::ArrowDown, NONE);
    for option in gallery::catalog::FORMATS {
        assert!(h.shows(option), "{option}");
    }
    // A letter goes to the option that starts with it, Enter takes it.
    h.type_text("h");
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.select, 2);
    assert!(!h.shows("XML"));
    assert_eq!(focused(&mut h), "format");

    // It opens with the mark on the current choice: the next one is below.
    h.key(Named::Enter, NONE);
    h.key(Named::ArrowDown, NONE);
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.select, 3);

    // Escape closes and changes nothing.
    h.key(Named::Enter, NONE);
    assert!(h.shows("XML"));
    h.key(Named::ArrowDown, NONE);
    h.key(Named::Escape, NONE);
    assert!(!h.shows("XML"));
    assert_eq!((h.app.select, focused(&mut h).as_str()), (3, "format"));

    // With the mouse: open, choose.
    let button = at(&mut h, "format");
    h.click(button);
    let text = text_at(&mut h, "Text");
    h.click(text);
    assert_eq!(h.app.select, 4);
    assert!(!h.shows("XML"));
    // A click outside closes it; a click on the button closes it too.
    h.click(button);
    assert!(h.shows("XML"));
    h.click((900.0, 700.0));
    assert!(!h.shows("XML"));
    h.click(button);
    h.click(button);
    assert!(!h.shows("XML"));
    assert_eq!(h.app.select, 4);
}

#[test]
fn a_menu_has_submenus_skips_disabled_entries_and_takes_typed_words() {
    let mut h = open(Page::Overlays);
    h.app.log.clear();
    let button = at(&mut h, "menu-button");
    h.click(button);
    assert!(h.app.menu_open);

    // "d" goes to Duplicate, not to the disabled Download; "d" again to Delete.
    h.type_text("d");
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.log, ["Duplicate"]);
    assert!(!h.app.menu_open);

    h.click(button);
    h.type_text("dd");
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.log, ["Duplicate", "Delete"]);

    // Letters typed after each other are one word.
    h.click(button);
    h.type_text("mo");
    // The entry has a submenu: the right arrow opens it.
    assert!(!h.shows("Payment Gateway"));
    h.key(Named::ArrowRight, NONE);
    assert!(h.shows("Payment Gateway"));
    // The left arrow closes only the submenu.
    h.key(Named::ArrowLeft, NONE);
    assert!(!h.shows("Payment Gateway"));
    assert!(h.app.menu_open);
    h.key(Named::Enter, NONE);
    h.key(Named::ArrowDown, NONE);
    h.key(Named::ArrowDown, NONE);
    h.key(Named::Enter, NONE);
    assert!(h.shows("Archive"));
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.log.last().unwrap(), "Archive");
    assert!(!h.app.menu_open);

    // The arrows step over the disabled entry and the separators.
    // A menu that the mouse opened has no mark yet.
    h.click(button);
    h.key(Named::ArrowDown, NONE);
    h.key(Named::ArrowDown, NONE);
    h.key(Named::ArrowDown, NONE);
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.log.last().unwrap(), "Wrap lines");

    // With the mouse: a disabled entry does nothing, a submenu opens when
    // the mouse is on its entry.
    h.click(button);
    let before = h.app.log.len();
    let download = text_at(&mut h, "Download");
    h.click(download);
    assert!(h.app.menu_open);
    assert_eq!(h.app.log.len(), before);
    let move_to = text_at(&mut h, "Move to");
    h.move_to(move_to);
    assert!(h.shows("Payment Gateway"));
    let entry = text_at(&mut h, "Payment Gateway");
    h.click(entry);
    assert_eq!(h.app.log.last().unwrap(), "Payment Gateway");
    assert!(!h.app.menu_open);

    // Escape closes the menu and the focus is back on the button.
    focus(&mut h, "menu-button");
    h.key(Named::Enter, NONE);
    assert!(h.app.menu_open);
    h.key(Named::Escape, NONE);
    assert!(!h.app.menu_open);
    assert_eq!(focused(&mut h), "menu-button");
}

#[test]
fn a_dropdown_keeps_its_own_open_state() {
    let mut h = open(Page::Overlays);
    h.app.log.clear();
    // The page shows the same menu once as a still picture.
    assert_eq!(times(&mut h, "Duplicate"), 1);
    focus(&mut h, "tools");
    h.key(Named::Space, NONE);
    assert_eq!(times(&mut h, "Duplicate"), 2);
    // The keyboard opened it, so the first entry is marked.
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.log, ["Rename"]);
    assert_eq!(times(&mut h, "Duplicate"), 1);
    assert_eq!(focused(&mut h), "tools");

    // The mouse opens it without a mark; a press outside closes it.
    let button = at(&mut h, "tools");
    h.click(button);
    assert_eq!(times(&mut h, "Duplicate"), 2);
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.log, ["Rename"]);
    h.click((900.0, 600.0));
    assert_eq!(times(&mut h, "Duplicate"), 1);
}

#[test]
fn a_tooltip_waits_for_the_mouse_and_comes_at_once_with_the_keyboard() {
    let mut h = open(Page::Overlays);
    let button = at(&mut h, "settings");
    h.move_to(button);
    assert!(!h.shows("Settings"));
    h.advance(Duration::from_millis(300));
    assert!(!h.shows("Settings"));
    h.advance(Duration::from_millis(400));
    assert!(h.shows("Settings"));
    // It stands below the button and does not cover it.
    let tip = h.text_bounds("Settings").unwrap();
    let anchor = h.bounds("settings").unwrap();
    assert!(tip.y >= anchor.y + anchor.height);
    // Leaving hides it, and coming back starts the wait again.
    h.move_to((900.0, 600.0));
    assert!(!h.shows("Settings"));
    h.move_to(button);
    h.advance(Duration::from_millis(300));
    assert!(!h.shows("Settings"));
    // A press hides it for good.
    h.advance(Duration::from_millis(400));
    assert!(h.shows("Settings"));
    h.press();
    h.release();
    h.advance(Duration::from_secs(2));
    assert!(!h.shows("Settings"));
    h.move_to((900.0, 600.0));

    // Keyboard focus shows it without a wait; Escape hides it.
    focus(&mut h, "tools");
    h.key(Named::Tab, NONE);
    h.key(Named::Tab, NONE);
    assert_eq!(focused(&mut h), "settings");
    assert!(h.shows("Settings"));
    h.key(Named::Escape, NONE);
    assert!(!h.shows("Settings"));
    h.key(Named::Tab, NONE);
    assert!(!h.shows("Settings"));
}

#[test]
fn toasts_leave_on_time_wait_under_the_mouse_and_offer_undo() {
    let mut h = open(Page::Feedback);
    h.app.log.clear();
    assert_eq!(h.app.toasts.list().len(), 3);
    h.advance(Duration::from_secs(4));
    assert_eq!(h.app.toasts.list().len(), 3);
    // Plain messages stay 5 seconds, the one with Undo stays 10.
    h.advance(Duration::from_millis(1_500));
    let left: Vec<_> = h.app.toasts.list().iter().map(|t| t.text.clone()).collect();
    assert_eq!(left, ["Deleted \"Login\""]);
    assert_eq!(h.app.log, ["toast expired", "toast expired"]);

    // The clock stops while the mouse is on the message.
    let text = text_at(&mut h, "Deleted \"Login\"");
    h.move_to(text);
    h.advance(Duration::from_secs(30));
    assert_eq!(h.app.toasts.list().len(), 1);
    h.move_to((40.0, 40.0));
    h.advance(Duration::from_secs(4));
    assert_eq!(h.app.toasts.list().len(), 1);
    h.advance(Duration::from_secs(1));
    assert!(h.app.toasts.is_empty());
    assert_eq!(h.app.log.len(), 3);

    // Undo and the close button.
    h.send([Msg::PushToast, Msg::PushToast]);
    let undo = text_at(&mut h, "Undo");
    h.click(undo);
    assert_eq!(h.app.log.last().unwrap(), "toast action");
    assert_eq!(h.app.toasts.list().len(), 1);
    // The focus stops the clock too.
    h.key(Named::Tab, Modifiers::SHIFT);
    h.key(Named::Tab, Modifiers::SHIFT);
    h.advance(Duration::from_secs(30));
    assert_eq!(h.app.toasts.list().len(), 1);
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.log.last().unwrap(), "toast action");
    assert!(h.app.toasts.is_empty());

    // A fourth message pushes the oldest one out.
    h.send([
        Msg::PushToast,
        Msg::PushToast,
        Msg::PushToast,
        Msg::PushToast,
    ]);
    assert_eq!(h.app.toasts.list().len(), 3);
}

#[test]
fn a_form_dialog_traps_the_focus_and_stays_below_the_top() {
    let mut h = open(Page::Overlays);
    focus(&mut h, "open-dialog");
    h.key(Named::Enter, NONE);
    assert!(h.app.dialog);
    let inside = [
        "dialog-name",
        "dialog-save-to",
        "dialog-check",
        "dialog-cancel",
        "dialog-ok",
    ];
    let mut seen = Vec::new();
    for _ in 0..inside.len() * 2 {
        h.key(Named::Tab, NONE);
        seen.push(focused(&mut h));
    }
    assert_eq!(seen[..inside.len()], seen[inside.len()..]);
    for id in inside {
        assert!(seen.iter().any(|s| s == id), "{id} in {seen:?}");
    }
    assert!(
        seen.iter().all(|s| inside.contains(&s.as_str())),
        "{seen:?}"
    );

    // Labels are in one column, the fields start at the same place.
    let name = h.bounds("dialog-name").unwrap();
    let save_to = h.bounds("dialog-save-to").unwrap();
    assert_eq!(name.x, save_to.x);
    let label = h.text_bounds("Name").unwrap();
    assert_eq!(name.x - label.x, 140.0 + 12.0);

    // In a low window the dialog keeps 48 px to the top.
    h.resize((1_080.0, 300.0));
    let title = h.text_bounds("Save request").unwrap();
    assert!(title.y >= 48.0, "{title:?}");

    h.key(Named::Escape, NONE);
    assert!(!h.app.dialog);
    assert_eq!(focused(&mut h), "open-dialog");
}

#[test]
fn pills_that_do_not_fit_move_into_a_menu() {
    let mut h = open(Page::Navigation);
    // Wide: every pill is there and there is no menu button.
    assert_eq!(members(&mut h, "wide", 7), [0, 1, 2, 3, 4, 5, 6]);
    assert!(h.place("wide-overflow").is_none());

    // 300 px: two pills and the menu button.
    let shown = |h: &mut Window| members(h, "narrow", 7);
    assert_eq!(shown(&mut h), [0, 1]);
    let more = at(&mut h, "narrow-overflow");
    h.click(more);
    for hidden in ["Headers", "Body", "Scripts", "Settings", "Cookies"] {
        let menu = h.text_bounds(hidden).unwrap();
        assert!(menu.y > more.y, "{hidden} is in the menu");
    }
    let body = text_at(&mut h, "Body");
    h.click(body);
    assert_eq!(h.app.pill, 3);
    // The active pill is always visible.
    assert_eq!(shown(&mut h), [0, 1, 3]);
    h.send([Msg::Pill(5)]);
    assert_eq!(shown(&mut h), [0, 1, 5]);
    h.send([Msg::Pill(3)]);
    // Tab enters the row at the active pill, not at the menu button.
    h.run(go(Move::Clear).map(|_| Msg::Nothing));
    assert!(h.bounds("narrow-3").is_some());
    assert!(h.bounds("narrow-overflow").is_none());

    // With more room the pills come back from the left; "Cookies" is the
    // first to go and the last to come back.
    h.app.narrow = 440.0;
    h.step(&[]);
    let now = shown(&mut h);
    assert!(now.len() > 3 && !now.contains(&6), "{now:?}");
    assert_eq!(now[..3], [0, 1, 2]);

    // Keyboard: the row is one Tab stop, the arrows reach the menu button.
    focus(&mut h, "narrow-3");
    h.key(Named::End, NONE);
    assert_eq!(focused(&mut h), "narrow-overflow");
    let before = times(&mut h, "Cookies");
    h.key(Named::Enter, NONE);
    assert_eq!(times(&mut h, "Cookies"), before + 1);
    h.type_text("c");
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.pill, 6);
    assert!(shown(&mut h).contains(&6));
}

#[test]
fn a_breadcrumb_hides_the_middle_and_cuts_the_last_part() {
    let mut h = open(Page::Navigation);
    h.app.log.clear();
    assert_eq!(members(&mut h, "crumb", 5), [0, 1, 2, 3, 4]);
    assert!(h.place("crumb-overflow").is_none());

    // Narrow: first, menu, last.
    assert_eq!(members(&mut h, "short", 5), [0, 4]);
    let first = h.place("short-0").unwrap();
    let more = h.place("short-overflow").unwrap();
    let last = h.place("short-4").unwrap();
    assert!(first.x < more.x && more.x < last.x);
    h.click(middle(more));
    let stock = text_at(&mut h, "Stock");
    h.click(stock);
    assert_eq!(h.app.log, ["crumb 3"]);
    h.click(middle(first));
    assert_eq!(h.app.log, ["crumb 3", "crumb 0"]);

    // Narrower: the last part is cut, but keeps 120 px.
    let full = last.width;
    h.app.narrow = 232.0;
    h.step(&[]);
    // The text is cut at a letter, so it can be a little below 120.
    let cut = h.place("short-4").unwrap().width;
    assert!(cut > 100.0 && cut <= 120.0 && cut < full, "{cut}");
    h.app.narrow = 150.0;
    h.step(&[]);
    assert_eq!(h.place("short-4").unwrap().width, cut);
}

#[test]
fn a_long_value_is_shortened_on_screen_and_still_edited() {
    let mut h = open(Page::Fields);
    let before = h.app.fields[5].value().to_owned();
    assert!(before.len() > 16 * 1024 && is_shortened(&before));
    focus(&mut h, "field-5");
    h.key(Named::End, NONE);
    h.type_text("Z");
    h.key(Named::Home, NONE);
    h.type_text("A");
    let after = h.app.fields[5].value();
    assert_eq!(after.len(), before.len() + 2);
    assert!(after.starts_with("AeyJ") && after.ends_with("QUJDZ"));
    // Drawing it takes the time of a short text, not of 20 KB.
    h.step(&[]);
    assert!(
        h.timing.total() < Duration::from_millis(50),
        "{:?}",
        h.timing
    );
}

#[test]
fn the_search_field_clears_with_escape() {
    let mut h = open(Page::Fields);
    focus(&mut h, "search");
    h.key(Named::End, NONE);
    h.type_text("uct");
    assert_eq!(h.app.search.value(), "product");
    h.key(Named::Escape, NONE);
    assert_eq!(h.app.search.value(), "");
    assert_eq!(focused(&mut h), "search");
}

#[test]
fn rail_and_strip_are_one_stop_each_and_name_their_buttons() {
    let mut h = open(Page::Navigation);
    focus(&mut h, "rail-0");
    // Focus by keyboard shows the name of the button.
    h.key(Named::ArrowDown, NONE);
    assert_eq!(focused(&mut h), "rail-1");
    assert!(h.shows("Environments"));
    h.key(Named::ArrowDown, NONE);
    h.key(Named::ArrowDown, NONE);
    assert_eq!(focused(&mut h), "rail-0");
    h.key(Named::Tab, NONE);
    assert!(!focused(&mut h).starts_with("rail-"));
    focus(&mut h, "strip-2");
    h.key(Named::ArrowUp, NONE);
    assert_eq!(focused(&mut h), "strip-1");
    assert!(h.shows("Variables"));
}
