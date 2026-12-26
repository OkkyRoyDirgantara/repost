//! Scenarios. Each one runs on its own thread, posts events to this process and prints
//! "PASS name | detail" or "FAIL name | detail".

use std::sync::Once;
use std::thread;
use std::time::{Duration, Instant};

use iced::theme::Mode;
use u2_window::commands::CommandId as C;
use u2_window::testkit::{self as kit, Stroke, cmd, plain};
use u2_window::title_bar::TitleBarEvent;

use crate::{Message, Probe, Source, ThemeChoice, send};

/// A copy, so that no lock is held while a check is being built.
fn probe() -> Probe {
    crate::probe().clone()
}

const A: Stroke = plain("a", 0);
const B: Stroke = plain("b", 11);
const X: Stroke = plain("c", 8);
const Z: Stroke = plain("z", 6);
const SAVE: Stroke = cmd("s", 1);
const QUIT: Stroke = cmd("q", 12);
const ENTER: Stroke = plain("\r", 36);
const TEXT: &str = "→ é 漢";

pub fn check(name: &str, ok: bool, detail: impl std::fmt::Display) {
    println!("{} {name} | {detail}", if ok { "PASS" } else { "FAIL" });
}

fn sleep(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

fn wait(ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        if done() {
            return true;
        }
        sleep(10);
    }
    done()
}

fn scenario() -> String {
    std::env::var("U2_SCENARIO").unwrap_or_default()
}

/// Before the event loop starts.
pub fn prepare() {
    if scenario().is_empty() {
        return;
    }
    kit::use_private_pasteboard(&format!("u2-window-{}", std::process::id()));
    if std::env::var_os("U2_ACTIVE").is_none() {
        kit::do_not_activate();
    }
}

pub fn start() {
    static ONCE: Once = Once::new();
    let name = scenario();
    if name.is_empty() {
        return;
    }
    ONCE.call_once(move || {
        kit::count_window_calls();
        thread::spawn(move || {
            sleep(600);
            match name.as_str() {
                "info" => info(),
                "shortcuts" => shortcuts(),
                "baseline" => baseline(),
                "edit" => edit(),
                "race" => race(),
                "theme" => theme(),
                "header" => header(),
                "header-click" => header_click(),
                "active" => {
                    println!("INFO {:?}", kit::window_info());
                    shortcuts();
                    header();
                    full_screen();
                }
                "toolbar" => toolbar(),
                "fullscreen" => full_screen(),
                "dialog" => file_dialog(),
                "quit" => return quit(),
                "instance" => wait_for_second_copy(),
                "idle" => return hold(),
                other => println!("unknown scenario {other}"),
            }
            println!("DONE {name}");
            send(Message::Command(C::Quit, Source::Gate));
            // Never leave a test window behind.
            sleep(3000);
            println!("FAIL exit | the app did not stop, exiting hard");
            std::process::exit(3);
        });
    });
}

/// Goes to the Dock and waits for a second copy to call it back.
fn wait_for_second_copy() {
    kit::allow_activation();
    kit::minimise();
    sleep(1200);
    let info = kit::window_info();
    println!(
        "INFO before: minimised={} active={} key={}",
        info.minimised, info.app_active, info.key
    );
    println!("READY");
    let asked = wait(8000, || probe().shows > 0);
    let start = Instant::now();
    let front = wait(3000, || {
        let info = kit::window_info();
        !info.minimised && info.app_active && info.key
    });
    let info = kit::window_info();
    check(
        "second copy brings the first one to the front",
        asked && front,
        format!(
            "shows={} minimised={} active={} key={} after {} ms",
            probe().shows,
            info.minimised,
            info.app_active,
            info.key,
            start.elapsed().as_millis()
        ),
    );
}

fn hold() {
    let seconds = std::env::var("U2_HOLD")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    for _ in 0..seconds {
        sleep(1000);
    }
    let info = kit::window_info();
    let p = probe();
    println!(
        "INFO shows={} minimised={} active={} key={}",
        p.shows, info.minimised, info.app_active, info.key
    );
    send(Message::Command(C::Quit, Source::Gate));
    sleep(3000);
    std::process::exit(3);
}

fn info() {
    let info = kit::window_info();
    println!("INFO {info:?}");
    for y in [5.0, 15.0, 27.0, 31.0, 36.0, 40.0, 46.0, 60.0] {
        println!("INFO hit x=500 y={y}: {}", kit::view_at(500.0, y));
    }
    println!(
        "INFO hit close button: {}",
        kit::view_at(20.0, info.lights.map_or(16.0, |l| l.center_y))
    );
    for line in kit::menu_lines() {
        println!("MENU {line}");
    }
}

fn toolbar() {
    for compact in [false, true] {
        kit::attach_toolbar(compact);
        sleep(400);
        let info = kit::window_info();
        println!(
            "INFO toolbar compact={compact}: height {} lights {:?}",
            info.title_bar_height, info.lights
        );
        for y in [8.0, 24.0, 38.0, 46.0, 50.0, 56.0] {
            clear();
            kit::post_click(400.0, y, 1);
            sleep(350);
            println!(
                "INFO   hit y={y}: {}, iced got {:?}",
                kit::view_at(400.0, y),
                probe().header
            );
        }
    }
}

fn clear() {
    let mut p = crate::probe();
    p.commands.clear();
    p.ran.clear();
    p.keys.clear();
    p.header.clear();
    p.modes.clear();
    p.inputs = 0;
}

fn focus(id: &'static str) {
    send(Message::Focus(id));
    sleep(80);
}

const SIX: &[Stroke] = &[
    cmd("k", 40),
    cmd("s", 1),
    cmd("f", 3),
    cmd("\r", 36),
    cmd("t", 17),
    cmd("w", 13),
];
const SIX_IDS: [C; 6] = [C::Search, C::Save, C::Find, C::Send, C::NewTab, C::CloseTab];

fn expect_source() -> Source {
    if std::env::var_os("U2_NO_MENU").is_some() {
        Source::Gate
    } else {
        Source::Menu
    }
}

fn shortcuts() {
    kit::post_keys(&[A, B, X]);
    check(
        "typing works",
        wait(1000, || probe().url == "abc"),
        format!("{:?}", probe().url),
    );

    for (field, open) in [("url", false), ("body", false), ("find", true)] {
        if open {
            send(Message::ShowDialog(true));
            sleep(100);
        }
        focus(field);
        kit::post_keys(&[Z]);
        sleep(100);
        clear();
        let before = snapshot();
        kit::post_keys(SIX);
        wait(1500, || probe().commands.len() >= SIX.len());
        sleep(200);
        let got: Vec<C> = probe().commands.iter().map(|(id, _)| *id).collect();
        let sources = probe().commands.iter().all(|(_, s)| *s == expect_source());
        check(
            &format!("six shortcuts once each, {field}"),
            got == SIX_IDS && sources,
            format!("{got:?} via {:?}", expect_source()),
        );
        check(
            &format!("six shortcuts type nothing, {field}"),
            snapshot() == before,
            format!("{before:?} -> {:?}", snapshot()),
        );
    }
    send(Message::ShowDialog(false));
    sleep(100);

    focus("url");
    clear();
    let before = snapshot();
    kit::hold_key(cmd("\r", 36), 5);
    sleep(300);
    check(
        "held Cmd+Enter sends once and types nothing",
        probe().commands.len() == 1 && snapshot() == before,
        format!("{:?}", probe().commands),
    );

    // An item that is switched off must not run, and must not type either.
    if expect_source() == Source::Menu {
        kit::on_main_wait(|_| u2_window::platform::set_command_enabled(C::Save, false));
        focus("url");
        clear();
        let before = snapshot();
        kit::post_keys(&[SAVE]);
        sleep(300);
        let got = probe().commands.clone();
        println!("INFO disabled menu item + Cmd+S gives {got:?}");
        check(
            "disabled item types nothing",
            snapshot() == before,
            format!("{:?}", snapshot()),
        );
    }
}

fn snapshot() -> (String, String, String) {
    let p = probe();
    (p.url.clone(), p.body.clone(), p.find.clone())
}

/// No menu item and no gate: shows that the test really can see typed letters.
fn baseline() {
    focus("url");
    kit::post_keys(&[A]);
    sleep(150);
    clear();
    kit::post_keys(SIX);
    sleep(400);
    println!(
        "INFO url without gate: {:?}, ran {:?}",
        probe().url,
        probe().ran
    );
    focus("body");
    kit::post_keys(SIX);
    sleep(400);
    println!("INFO body without gate: {:?}", probe().body);
    for key in &probe().keys {
        println!("INFO key {key}");
    }
}

fn edit() {
    let (real_before, _) = kit::change_counts();
    for field in ["url", "body"] {
        let value = || {
            if field == "url" {
                probe().url.clone()
            } else {
                probe().body.clone()
            }
        };
        let trimmed = || value().trim_end_matches('\n').to_owned();
        for by_mouse in [false, true] {
            // Without our own menu there is nothing to click.
            if by_mouse && crate::is_set("U2_NO_MENU") {
                continue;
            }
            let how = format!("{field}, {}", if by_mouse { "menu click" } else { "keys" });
            let act = |key: Stroke, item: &'static str| {
                if by_mouse {
                    check(
                        &format!("item {item} exists, {how}"),
                        kit::choose_menu_item("Edit\u{200b}", item),
                        "",
                    );
                } else {
                    let key: &'static [Stroke] = Box::leak(Box::new([key]));
                    kit::post_keys(key);
                }
                sleep(180);
            };
            focus(field);
            act(cmd("a", 0), "Select All");
            kit::post_keys(&[A, B, X]);
            sleep(180);
            check(
                &format!("select all replaced the text, {how}"),
                trimmed() == "abc",
                format!("{:?}", value()),
            );

            clear();
            let (_, c0) = kit::change_counts();
            act(cmd("a", 0), "Select All");
            act(cmd("c", 8), "Copy");
            let (_, c1) = kit::change_counts();
            check(
                &format!("copy once, {how}"),
                kit::private_text().as_deref() == Some("abc")
                    && trimmed() == "abc"
                    && writes(c0, c1) == 1,
                format!(
                    "clipboard {:?}, writes {}",
                    kit::private_text(),
                    writes(c0, c1)
                ),
            );

            act(cmd("x", 7), "Cut");
            let (_, c2) = kit::change_counts();
            check(
                &format!("cut once, {how}"),
                trimmed().is_empty() && writes(c1, c2) == 1,
                format!("{:?}, writes {}", value(), writes(c1, c2)),
            );

            act(cmd("v", 9), "Paste");
            check(
                &format!("paste once, {how}"),
                trimmed() == "abc",
                format!("{:?}", value()),
            );
            // A second paste with new clipboard text must not repeat the old text.
            kit::on_main_wait(|_| u2_window::platform::write_clipboard(TEXT));
            act(cmd("v", 9), "Paste");
            check(
                &format!("second paste takes the new text, {how}"),
                trimmed() == format!("abc{TEXT}"),
                format!("{:?}", value()),
            );

            act(cmd("z", 6), "Undo");
            check(
                &format!("undo once, {how}"),
                trimmed() == "abc",
                format!("{:?}", value()),
            );
            println!("INFO commands {how}: {:?}", probe().commands);

            // iced's own copy path with non-ASCII text.
            kit::on_main_wait(|_| u2_window::platform::write_clipboard(TEXT));
            act(cmd("a", 0), "Select All");
            act(cmd("v", 9), "Paste");
            kit::on_main_wait(|_| u2_window::platform::write_clipboard("other"));
            act(cmd("a", 0), "Select All");
            act(cmd("c", 8), "Copy");
            check(
                &format!("non-ASCII survives copy, {how}"),
                kit::private_text().as_deref() == Some(TEXT),
                format!("{:?}", kit::private_text()),
            );
        }
    }
    let (real_after, _) = kit::change_counts();
    println!("INFO real clipboard change count {real_before} -> {real_after}");

    focus("url");
    let before = snapshot();
    kit::insert_text("é");
    sleep(200);
    println!(
        "INFO text inserted without a key (dictation, emoji panel) arrived: {}",
        snapshot() != before
    );
}

/// `clearContents` and the write that follows each raise the counter, or only one of them does.
fn writes(before: isize, after: isize) -> isize {
    (after - before + 1) / 2
}

/// Letters and Cmd+S in one burst: the command must see the letters.
fn race() {
    let mut lost = 0;
    let rounds = 60;
    for _ in 0..rounds {
        clear();
        let start = probe().url.clone();
        kit::post_keys(&[A, B, SAVE]);
        wait(800, || !probe().ran.is_empty());
        let seen = probe()
            .ran
            .first()
            .map(|(_, url)| url.clone())
            .unwrap_or_default();
        if seen != format!("{start}ab") {
            lost += 1;
        }
    }
    check(
        "command after fast typing sees all letters",
        lost == 0,
        format!("{lost} of {rounds} missed a letter"),
    );
}

fn theme() {
    // Pin a known start: the user may run either appearance.
    kit::set_app_appearance(Some("NSAppearanceNameAqua"));
    sleep(300);
    let state = |label: &str| {
        let info = kit::window_info();
        let p = probe();
        println!(
            "INFO {label}: dark={:?} events={:?} window has own appearance={}",
            p.dark, p.modes, info.own_appearance
        );
    };
    state("system, light");
    check(
        "system choice sets no own appearance",
        !kit::window_info().own_appearance,
        "",
    );
    clear();
    kit::set_app_appearance(Some("NSAppearanceNameDarkAqua"));
    let ok = wait(1500, || {
        probe().dark == Some(true) && probe().modes == [Mode::Dark]
    });
    state("system, now dark");
    check(
        "follows to dark, one event",
        ok,
        format!("{:?}", probe().modes),
    );
    clear();
    kit::set_app_appearance(Some("NSAppearanceNameAqua"));
    let ok = wait(1500, || {
        probe().dark == Some(false) && probe().modes == [Mode::Light]
    });
    check(
        "follows to light, one event",
        ok,
        format!("{:?}", probe().modes),
    );

    // Fixed dark: a system change must not reach the look.
    send(Message::Theme(ThemeChoice::Dark));
    check("fixed dark", wait(1000, || probe().dark == Some(true)), "");
    sleep(200);
    clear();
    kit::set_app_appearance(Some("NSAppearanceNameDarkAqua"));
    sleep(200);
    kit::set_app_appearance(Some("NSAppearanceNameAqua"));
    sleep(400);
    state("fixed dark, system went dark and light");
    check("fixed dark stays", probe().dark == Some(true), "");
    println!(
        "INFO events while fixed: {:?} (iced hears nothing, as expected)",
        probe().modes
    );

    // Back to system while the system is light: the look must be light again, not the last fixed one.
    send(Message::Theme(ThemeChoice::System));
    let ok = wait(1500, || probe().dark == Some(false));
    state("back to system, which is light");
    check(
        "back to system takes the system's look",
        ok,
        format!("dark={:?}", probe().dark),
    );

    // The same with a fixed choice that equals the system: no event comes, the look must still fit.
    send(Message::Theme(ThemeChoice::Light));
    sleep(200);
    kit::set_app_appearance(Some("NSAppearanceNameDarkAqua"));
    sleep(200);
    send(Message::Theme(ThemeChoice::System));
    let ok = wait(1500, || probe().dark == Some(true));
    state("fixed light, system went dark, back to system");
    check(
        "back to system after a change in between",
        ok,
        format!("dark={:?}", probe().dark),
    );
    kit::set_app_appearance(None);
    sleep(300);
}

fn header() {
    use std::sync::atomic::Ordering::SeqCst;
    let info = kit::window_info();
    println!("INFO start {info:?}");
    if let Some(l) = info.lights {
        check(
            "buttons centred in 48 px",
            (l.center_y - 24.0).abs() <= 0.5,
            format!("{l:?}"),
        );
        check(
            "header content starts after the buttons",
            l.right + 8.0 <= 80.0,
            format!("right edge {} of 80", l.right),
        );
    }

    kit::post_click(400.0, 24.0, 1);
    sleep(500);
    check(
        "press on empty header starts one drag",
        probe().header == [TitleBarEvent::Drag] && kit::DRAGS.load(SeqCst) == 1,
        format!(
            "{:?}, performWindowDrag {} with event type {} (1 = left mouse down)",
            probe().header,
            kit::DRAGS.load(SeqCst),
            kit::LAST_DRAG_EVENT.load(SeqCst)
        ),
    );

    clear();
    kit::DRAGS.store(0, SeqCst);
    sleep(600);
    kit::post_tap(400.0, 24.0);
    sleep(300);
    check(
        "a quick tap does not start a drag with the release event",
        probe().header == [TitleBarEvent::Drag] && kit::DRAGS.load(SeqCst) == 0,
        format!(
            "{:?}, performWindowDrag {}",
            probe().header,
            kit::DRAGS.load(SeqCst)
        ),
    );
    let worst = kit::worst_offset_while_resizing(24.0);
    check(
        "buttons stay centred during a resize",
        worst <= 0.5,
        format!("largest offset {worst} px"),
    );

    clear();
    kit::post_click(110.0, 24.0, 1);
    sleep(300);
    check(
        "a button in the header keeps its click",
        probe().header.is_empty() && probe().commands.len() == 1,
        format!("{:?} {:?}", probe().header, probe().commands),
    );

    // Both strips: AppKit's own title bar zone (top) and the part of the header below it.
    for y in [8.0, 24.0, 44.0] {
        clear();
        sleep(600);
        let before = kit::window_info();
        kit::ZOOMS.store(0, SeqCst);
        kit::post_click(400.0, y, 2);
        sleep(900);
        let after = kit::window_info();
        check(
            &format!("double click at y={y} zooms once"),
            kit::ZOOMS.load(SeqCst) == 1 && before.zoomed != after.zoomed,
            format!(
                "zoom: calls {}, zoomed {} -> {}, size {:?} -> {:?}, header events {:?}",
                kit::ZOOMS.load(SeqCst),
                before.zoomed,
                after.zoomed,
                before.size,
                after.size,
                probe().header
            ),
        );
        if let Some(l) = after.lights {
            check(
                "buttons still centred after zoom",
                (l.center_y - 24.0).abs() <= 0.5,
                format!("{l:?}"),
            );
        }
    }
    if kit::window_info().zoomed {
        kit::post_click(400.0, 24.0, 2);
        sleep(900);
    }
}

/// Does a button inside the title bar zone get its click?
fn header_click() {
    println!(
        "INFO active={} key={}",
        kit::window_info().app_active,
        kit::window_info().key
    );
    for y in [18.0, 24.0, 30.0] {
        clear();
        kit::post_click(110.0, y, 1);
        sleep(200);
        println!(
            "INFO click on the Search button at y={y}: commands {:?}, drags by AppKit unknown",
            probe().commands
        );
    }
}

fn full_screen() {
    println!(
        "INFO before {:?} inset {}",
        kit::window_info(),
        probe().inset
    );
    kit::toggle_full_screen();
    wait(4000, || kit::window_info().full_screen);
    // The style changes at the start of the animation; AppKit ignores a toggle until its end.
    sleep(2500);
    let info = kit::window_info();
    println!("INFO full screen {info:?}");
    check("full screen reached", info.full_screen, "");
    check(
        "inset 12 in full screen",
        probe().inset == 12.0,
        probe().inset,
    );
    kit::toggle_full_screen();
    wait(4000, || !kit::window_info().full_screen);
    sleep(2000);
    let info = kit::window_info();
    println!("INFO after {info:?}");
    check(
        "inset 80 after full screen",
        probe().inset == 80.0,
        probe().inset,
    );
    if let Some(l) = info.lights {
        check(
            "buttons centred after full screen",
            (l.center_y - 24.0).abs() <= 0.5,
            format!("{l:?}"),
        );
    }
}

fn file_dialog() {
    send(Message::PickFile);
    let open = wait(5000, || !kit::panels().is_empty());
    check("file panel opened", open, format!("{:?}", kit::panels()));
    let t0 = probe().ticks;
    let start = Instant::now();
    sleep(1500);
    let ticks = probe().ticks - t0;
    check(
        "app keeps running under the panel",
        ticks > 40,
        format!(
            "{ticks} ticks of 20 ms in {} ms",
            start.elapsed().as_millis()
        ),
    );
    check("no answer yet", probe().picked.is_none(), "");
    kit::cancel_panels();
    let ok = wait(3000, || probe().picked.is_some());
    check("cancel is reported", ok, format!("{:?}", probe().picked));
}

/// U2_QUIT: menu, close, terminate, queued, dock, logout, refuse, twice.
fn quit() {
    let how = std::env::var("U2_QUIT").unwrap_or_default();
    focus("url");
    kit::post_keys(&[A, B]);
    wait(1000, || probe().url == "ab");
    // Let the normal timer write "ab" first, so that only the last letter is at risk.
    sleep(700);
    println!("INFO quitting by {how}");
    match how.as_str() {
        "menu" => kit::post_keys(&[X, QUIT]),
        "terminate" => kit::type_then_terminate(&[X], &[]),
        "queued" => kit::type_then_terminate(&[X], &[Z]),
        "dock" => kit::type_then_quit_event(&[X], false),
        "logout" => kit::type_then_quit_event(&[X], true),
        "close" => {
            kit::post_keys(&[X]);
            kit::close_window();
        }
        // Quit from the Dock while the file dialog is open.
        "panel" => {
            send(Message::PickFile);
            wait(4000, || !kit::panels().is_empty());
            sleep(500);
            kit::type_then_quit_event(&[], false);
            sleep(1500);
            println!(
                "INFO still running 1.5 s after quit with an open file panel: panels {:?}",
                kit::panels()
            );
            kit::cancel_panels();
            sleep(500);
            println!("INFO picked {:?}, quitting again", probe().picked);
            kit::type_then_quit_event(&[X], false);
        }
        "refuse" => {
            send(Message::FailFlush(true));
            sleep(100);
            kit::type_then_quit_event(&[X], true);
            let ok = wait(3000, || probe().quit_refusals == 1);
            sleep(300);
            check(
                "quit refused when the draft cannot be written",
                ok,
                probe().quit_refusals,
            );
            kit::post_keys(&[Z]);
            check(
                "still usable after refusing",
                wait(1500, || probe().url.ends_with('z')),
                format!("{:?}", probe().url),
            );
            send(Message::FailFlush(false));
            sleep(100);
            kit::type_then_terminate(&[ENTER, B], &[]);
        }
        "twice" => {
            kit::type_then_terminate(&[X], &[]);
            kit::type_then_terminate(&[Z], &[]);
        }
        other => println!("unknown quit {other}"),
    }
    sleep(6000);
    println!("FAIL quit | still running after 6 s");
    std::process::exit(3);
}
