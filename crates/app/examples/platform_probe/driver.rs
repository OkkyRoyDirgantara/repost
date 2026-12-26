//! Scenarios. Each one runs on its own thread, posts events to this process and prints
//! "PASS name | detail" or "FAIL name | detail". `tests/window.rs` reads the lines.

use std::sync::Once;
use std::sync::atomic::Ordering::SeqCst;
use std::thread;
use std::time::{Duration, Instant};

use iced::theme::Mode;

use api_app::commands::{self, CommandId as C, Facts, Handler, KeyName, Mods, Os, Shortcut};
use api_app::grant::Picked;
use api_app::menu::{self, EDIT_TITLE, Entry, SystemItem};
use api_app::platform::testkit::{self as kit, MenuLine, Stroke, cmd, plain};
use api_app::platform::{self, DoubleClickAction};
use api_app::title_bar::TitleBarEvent;
use api_core::app::{APP_ID, APP_NAME};

use crate::app::{Message, Probe, Source, ThemeChoice, is_set, send};

/// A copy, so that no lock is held while a check is being built.
fn probe() -> Probe {
    crate::app::probe().clone()
}

// Key codes of a US keyboard, as AppKit numbers them.
const A: Stroke = plain("a", 0);
const B: Stroke = plain("b", 11);
const X: Stroke = plain("c", 8);
const Z: Stroke = plain("z", 6);
const ENTER: Stroke = plain("\r", 36);
const SAVE: Stroke = cmd("s", 1);
const QUIT: Stroke = cmd("q", 12);
const TEXT: &str = "→ é 漢";

pub fn check(name: &str, ok: bool, detail: impl std::fmt::Display) {
    println!("{} {name} | {detail}", if ok { "PASS" } else { "FAIL" });
}

fn sleep(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

/// Waits until `done` says yes, at most `ms`.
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

pub fn scenario() -> String {
    std::env::var("PROBE_SCENARIO").unwrap_or_default()
}

/// Before the event loop starts.
pub fn prepare() {
    // The clipboard is swapped in every run, also by hand: the probe never needs the real one.
    kit::use_private_pasteboard(&format!("{APP_ID}.probe-{}", std::process::id()));
    if !is_set("PROBE_ACTIVE") {
        kit::do_not_activate();
    }
    // Never leave a test window behind, whatever goes wrong.
    let limit = std::env::var("PROBE_LIMIT")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or(40);
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(limit));
        println!("FAIL time limit | still running after {limit} s");
        kit::release_private_pasteboard();
        std::process::exit(3);
    });
}

/// Once the window is there and the platform parts are set up.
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
            if !name.starts_with("control") {
                let errors = probe().errors;
                check(
                    "the platform parts were set up",
                    errors.is_empty() && probe().native,
                    format!("{errors:?}"),
                );
            }
            match name.as_str() {
                "menu" => menu_bar(),
                "shortcuts" => shortcuts(),
                "edit" => edit(),
                "race" => race(),
                "theme" => theme(),
                "header" => header(),
                "header-click" | "control-header-click" => header_click(),
                "dialog" => file_dialog(),
                "front" => bring_to_front(),
                "fullscreen" => full_screen(),
                "quit" | "control-quit" => return quit(),
                other => println!("FAIL scenario | unknown scenario {other}"),
            }
            println!("DONE {name}");
            kit::release_private_pasteboard();
            send(Message::Command(C::Quit, Source::Driver));
            sleep(3000);
            println!("FAIL exit | the app did not stop, exiting hard");
            std::process::exit(3);
        });
    });
}

fn clear() {
    let mut p = crate::app::probe();
    p.commands.clear();
    p.ran.clear();
    p.header.clear();
    p.modes.clear();
}

fn focus(id: &'static str) {
    send(Message::Focus(id));
    sleep(80);
}

fn snapshot() -> (String, String, String) {
    let p = probe();
    (p.url, p.body, p.find)
}

/// The state the probe window is in while nothing special happens.
fn facts(dialog: bool) -> Facts {
    let mut facts = Facts::TAB | Facts::REQUEST | Facts::TEXT | Facts::SEARCHABLE | Facts::SAVABLE;
    facts.set(Facts::DIALOG, dialog);
    facts
}

fn arrived() -> Vec<C> {
    probe().commands.iter().map(|(id, _)| *id).collect()
}

// ---------------------------------------------------------------- menu

/// The items a person sees. macOS keeps a second "Toggle Full Screen" for the other shortcut
/// (fn F and Ctrl+Cmd+F) and shows one of the two.
fn lines_of<'a>(lines: &'a [MenuLine], menu: &str) -> Vec<&'a MenuLine> {
    lines
        .iter()
        .filter(|line| line.menu == menu && line.shown)
        .collect()
}

/// The native menu bar must show what `menu::bar` describes, and nothing macOS added by itself.
fn menu_bar() {
    let lines = kit::menu_lines();
    for line in &lines {
        println!(
            "INFO menu {:?} | {} | {} | {}{}",
            line.menu,
            line.title,
            line.shortcut,
            if line.enabled { "enabled" } else { "disabled" },
            if line.shown { "" } else { " | not shown" }
        );
    }
    let now = facts(false);
    for spec in menu::bar() {
        let native = lines_of(&lines, &spec.title);
        let mut wrong = Vec::new();
        for (index, entry) in spec.entries.iter().enumerate() {
            let Some(line) = native.get(index) else {
                wrong.push(format!("{entry:?} is missing"));
                continue;
            };
            let ok = match *entry {
                Entry::Separator => line.title == "---",
                Entry::System(SystemItem::Hide) => line.title == format!("Hide {APP_NAME}"),
                Entry::System(_) => line.title != "---" && !line.title.is_empty(),
                Entry::Command(id) => {
                    let command = commands::command(id);
                    line.title == command.title()
                        && line.shortcut == command.shortcut_label(Os::Mac).unwrap_or_default()
                        && line.enabled == command.is_enabled(now)
                }
            };
            if !ok {
                wrong.push(format!("{entry:?} is {line:?}"));
            }
        }
        // macOS lists the open windows at the end of the Window menu. Nothing else may grow.
        if spec.title != "Window" && native.len() != spec.entries.len() {
            wrong.push(format!(
                "{} items instead of {}",
                native.len(),
                spec.entries.len()
            ));
        }
        check(
            &format!("menu {:?} is built from the registry", spec.title.as_ref()),
            wrong.is_empty(),
            format!("{} items, {wrong:?}", native.len()),
        );
    }
    let titles: Vec<&str> = lines.iter().map(|line| line.title.as_str()).collect();
    let uninvited = [
        "Show Tab Bar",
        "Show All Tabs",
        "Start Dictation",
        "Emoji",
        "AutoFill",
        "Writing Tools",
    ];
    let found: Vec<&&str> = titles
        .iter()
        .filter(|title| uninvited.iter().any(|word| title.contains(word)))
        .collect();
    check(
        "macOS added no items of its own",
        found.is_empty(),
        format!("{found:?}"),
    );
    check(
        "the application name comes from the one constant",
        titles.contains(&format!("Quit {APP_NAME}").as_str())
            && titles.contains(&format!("About {APP_NAME}").as_str())
            && lines.first().is_some_and(|line| line.menu == APP_NAME),
        format!("first menu {:?}", lines.first().map(|line| &line.menu)),
    );
    let later: Vec<&str> = commands::COMMANDS
        .iter()
        .filter(|command| !command.is_built())
        .filter(|command| {
            lines
                .iter()
                .any(|line| line.title == command.title() && line.enabled)
        })
        .map(|command| command.name)
        .collect();
    check(
        "commands of later milestones are shown disabled",
        later.is_empty(),
        format!("{later:?}"),
    );

    // The shortcuts of the system items are what the model says, so that the check "no command
    // takes one of them" looks at the truth.
    let mut wrong = Vec::new();
    for spec in menu::bar() {
        let native = lines_of(&lines, &spec.title);
        for (index, entry) in spec.entries.iter().enumerate() {
            let (Entry::System(item), Some(line)) = (entry, native.get(index)) else {
                continue;
            };
            let expected = item
                .shortcut()
                .map(|shortcut| shortcut.label(Os::Mac))
                .unwrap_or_default();
            // macOS shows "fn F" for full screen and keeps Ctrl+Cmd+F on a hidden twin.
            let twin = lines
                .iter()
                .any(|other| other.title == line.title && other.shortcut == expected);
            if line.shortcut != expected && !twin {
                wrong.push(format!(
                    "{item:?} has {:?}, not {expected:?}",
                    line.shortcut
                ));
            }
        }
    }
    check(
        "the system items have the shortcuts the model lists",
        wrong.is_empty(),
        format!("{wrong:?}"),
    );
    let mut keys: Vec<&str> = lines
        .iter()
        .filter(|line| !line.shortcut.is_empty())
        .map(|line| line.shortcut.as_str())
        .collect();
    let all = keys.len();
    keys.sort_unstable();
    keys.dedup();
    check(
        "no shortcut is in the menu bar twice",
        keys.len() == all && all >= 20,
        format!("{all} shortcuts, {} different", keys.len()),
    );

    // Choosing an item with the mouse.
    clear();
    let chosen = kit::choose_menu_item("File", "New Tab");
    wait(1500, || !probe().ran.is_empty());
    sleep(150);
    check(
        "a menu click sends its command once",
        chosen && probe().commands == [(C::NewTab, Source::Menu)] && probe().ran.len() == 1,
        format!("{:?}", probe().commands),
    );

    // Enabling follows the state of the app.
    send(Message::Savable(false));
    let off = wait(1500, || save_item().is_some_and(|line| !line.enabled));
    clear();
    let before = snapshot();
    kit::choose_menu_item("File", "Save");
    kit::post_keys(&[SAVE]);
    sleep(400);
    check(
        "an item is disabled when its command is, and then runs nothing and types nothing",
        off && probe().commands.is_empty() && snapshot() == before,
        format!("item {:?}, commands {:?}", save_item(), probe().commands),
    );
    send(Message::Savable(true));
    let on = wait(1500, || save_item().is_some_and(|line| line.enabled));
    clear();
    kit::post_keys(&[SAVE]);
    wait(1500, || !probe().ran.is_empty());
    check(
        "the item comes back with its command",
        on && probe().commands == [(C::Save, Source::Menu)],
        format!("{:?}", probe().commands),
    );

    // Undo says what it would take back, letter for letter, and then has its own title again.
    // It stays the same item: its shortcut and its command do not change.
    let titled = |title: &str| {
        wait(1500, || {
            kit::menu_lines()
                .iter()
                .any(|line| line.menu == EDIT_TITLE && line.title == title && line.shortcut == "⌘Z")
        })
    };
    let named = "Undo Delete \"Fish & chips && more\"";
    send(Message::UndoTitle(Some(named)));
    let said = titled(named);
    send(Message::UndoTitle(None));
    let plain = titled("Undo");
    check(
        "Undo says what it takes back",
        said && plain,
        format!("named {said}, plain again {plain}"),
    );
    changed_keys();
}

/// The menu has the keys that the user chose, and none while the user is choosing.
fn changed_keys() {
    let shifted = |c| Shortcut {
        mods: Mods {
            cmd: true,
            ctrl: false,
            alt: false,
            shift: true,
        },
        key: KeyName::Char(c),
    };
    let search = |keys: &str| {
        wait(1500, || {
            kit::menu_lines().iter().any(|line| {
                line.title == commands::command(C::Search).title() && line.shortcut == keys
            })
        })
    };
    // Another command has none of these keys, and neither has the system.
    let Some(new) = kit::stroke_for(shifted('k')) else {
        return check("the new keys are on this keyboard", false, "");
    };
    let ran = |stroke: Stroke| {
        clear();
        kit::post_keys(&[stroke]);
        wait(700, || !probe().ran.is_empty());
        sleep(150);
        probe().commands
    };
    let typed = snapshot();
    send(Message::Keys(C::Search, Some(shifted('k'))));
    let shown = search("⇧⌘K");
    let (by_new, by_old) = (ran(new), ran(cmd("k", 40)));
    check(
        "a command has the keys that the user gave it, and not the old ones",
        shown && by_new == [(C::Search, Source::Menu)] && by_old.is_empty(),
        format!("shown {shown}, new {by_new:?}, old {by_old:?}"),
    );
    send(Message::Keys(C::Search, None));
    let none = search("");
    let by_none = ran(new);
    check(
        "a command without keys has none in the menu",
        none && by_none.is_empty(),
        format!("shown {none}, ran {by_none:?}"),
    );
    send(Message::Keys(
        C::Search,
        commands::command(C::Search).default_shortcut(Os::Mac),
    ));
    let back = search("⌘K") && ran(cmd("k", 40)) == [(C::Search, Source::Menu)];
    check("the first keys come back", back, "");

    send(Message::Recording(true));
    let own = |line: &MenuLine| {
        let commands = commands::COMMANDS.iter();
        !line.shortcut.is_empty() && commands.clone().any(|one| one.title() == line.title)
    };
    let free = wait(1500, || !kit::menu_lines().iter().any(own));
    // The window gets the keys now. The gate of this probe runs their command.
    let by_gate = ran(SAVE);
    send(Message::Recording(false));
    let again = wait(1500, || {
        save_item().is_some_and(|line| line.shortcut == "⌘S")
    });
    check(
        "while keys are chosen they reach the window and not the menu",
        free && by_gate == [(C::Save, Source::Gate)] && again && snapshot() == typed,
        format!("free {free}, ran {by_gate:?}, again {again}"),
    );
}

fn save_item() -> Option<MenuLine> {
    kit::menu_lines()
        .into_iter()
        .find(|line| line.menu == "File" && line.title == "Save")
}

// ---------------------------------------------------------------- shortcuts

/// Cmd+K, S, F, Enter, T, W: the keys that typed text in iced 0.14.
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
    if is_set("PROBE_NO_MENU") {
        Source::Gate
    } else {
        Source::Menu
    }
}

/// With the menu, macOS runs the commands. With `PROBE_NO_MENU`, the key gate does.
fn shortcuts() {
    kit::post_keys(&[A, B, X]);
    check(
        "typing works",
        wait(1500, || probe().url == "abc"),
        format!("{:?}", probe().url),
    );

    for (field, dialog) in [("url", false), ("body", false), ("find", true)] {
        if dialog {
            send(Message::ShowDialog(true));
            sleep(150);
        }
        focus(field);
        kit::post_keys(&[Z]);
        sleep(150);
        clear();
        let before = snapshot();
        // Commands of later milestones and commands behind a dialog are disabled.
        let expected: Vec<C> = SIX_IDS
            .into_iter()
            .filter(|id| commands::command(*id).is_enabled(facts(dialog)))
            .collect();
        kit::post_keys(SIX);
        wait(1500, || probe().ran.len() >= expected.len());
        sleep(250);
        let sources = probe().commands.iter().all(|(_, s)| *s == expect_source());
        check(
            &format!("each enabled shortcut runs once, {field}"),
            arrived() == expected && sources && (dialog || !expected.is_empty()),
            format!("{:?} via {:?}", arrived(), expect_source()),
        );
        check(
            &format!("the six shortcuts type nothing, {field}"),
            snapshot() == before,
            format!("{before:?} -> {:?}", snapshot()),
        );
    }
    send(Message::ShowDialog(false));
    sleep(150);

    focus("url");
    clear();
    let before = snapshot();
    kit::hold_key(SAVE, 5);
    sleep(400);
    check(
        "a held Cmd+S saves once and types nothing",
        arrived() == [C::Save] && snapshot() == before,
        format!("{:?}", probe().commands),
    );
    clear();
    kit::hold_key(cmd("\r", 36), 5);
    sleep(300);
    check(
        "a held Cmd+Enter never adds a line",
        snapshot() == before,
        format!("{:?}", snapshot()),
    );

    every_shortcut("as the window is", Facts::NONE);
    // Send, Find, Beautify, Console and Reopen are off in the probe window by itself.
    let all_on = Facts::CLOSED_TAB | Facts::EDITOR | Facts::RESPONSE | Facts::DELETED;
    every_shortcut("with everything on", all_on);
    // An open dialog holds every command back, and still no key may type.
    every_shortcut("behind a dialog", all_on | Facts::DIALOG);
    stray_command_keys();
}

/// Every shortcut of the table as a real key press: its command arrives exactly once if it is
/// enabled and not at all if it is disabled, and no key leaves a letter behind.
fn every_shortcut(state: &str, more: Facts) {
    send(Message::MoreFacts(more));
    sleep(200);
    focus("url");
    let now = facts(false) | more;
    let mut wrong = Vec::new();
    let mut ran = 0;
    let mut tried = 0;
    for command in &commands::COMMANDS {
        let Some(shortcut) = command.shortcut(Os::Mac) else {
            continue;
        };
        // Quit ends the probe and has its own scenario; the clipboard keys belong to the text
        // widget and to the scenario "edit".
        if command.id == C::Quit || command.handler == Handler::TextWidget {
            continue;
        }
        let Some(stroke) = kit::stroke_for(shortcut) else {
            wrong.push(format!("{}: no key for {shortcut:?}", command.name));
            continue;
        };
        tried += 1;
        clear();
        let before = snapshot();
        let enabled = command.is_enabled(now);
        kit::post_keys(&[stroke]);
        if enabled {
            wait(1500, || !probe().ran.is_empty());
        }
        sleep(200);
        let got = probe().commands;
        let expected = if enabled {
            vec![command.id]
        } else {
            Vec::new()
        };
        ran += usize::from(enabled);
        // With a menu bar macOS runs the command, and the key never reaches the window.
        let by_the_right_one =
            !kit::layout_has(stroke) || got.iter().all(|(_, by)| *by == expect_source());
        // Undo takes text back; every other key leaves the text alone.
        let text_kept = command.id == C::Undo || snapshot() == before;
        if arrived() != expected || !text_kept || !by_the_right_one {
            wrong.push(format!(
                "{} {}: arrived {got:?}, text {before:?} -> {:?}",
                command.name,
                shortcut.label(Os::Mac),
                snapshot()
            ));
        }
        println!(
            "INFO {} {} | enabled {enabled} | {got:?}",
            shortcut.label(Os::Mac),
            command.name
        );
    }
    check(
        &format!("every shortcut runs its command once or not at all and types nothing, {state}"),
        wrong.is_empty() && tried >= 20,
        format!("{tried} shortcuts, {ran} enabled, {wrong:?}"),
    );
    send(Message::MoreFacts(Facts::NONE));
    sleep(200);
}

/// Cmd with a key that no command uses. iced 0.14 would type the letter.
fn stray_command_keys() {
    let cmd_only = Mods {
        cmd: true,
        ..Mods::default()
    };
    let strays = [
        (cmd_only, 'j'),
        (cmd_only, 'n'),
        (cmd_only, 'o'),
        (cmd_only, '1'),
        (
            Mods {
                shift: true,
                ..cmd_only
            },
            'r',
        ),
        (
            Mods {
                alt: true,
                ..cmd_only
            },
            'v',
        ),
    ];
    let strokes: Vec<Stroke> = strays
        .into_iter()
        .filter_map(|(mods, key)| {
            kit::stroke_for(Shortcut {
                mods,
                key: KeyName::Char(key),
            })
        })
        .collect();
    for field in ["url", "body"] {
        focus(field);
        clear();
        let before = snapshot();
        kit::post_keys(&strokes);
        sleep(400);
        check(
            &format!("a Cmd key that is no command types nothing, {field}"),
            strokes.len() == strays.len() && snapshot() == before && probe().commands.is_empty(),
            format!(
                "{before:?} -> {:?}, commands {:?}",
                snapshot(),
                probe().commands
            ),
        );
    }
    // And the fields are not dead afterwards.
    focus("url");
    let before = probe().url;
    kit::post_keys(&[B]);
    check(
        "plain typing still works after them",
        wait(1500, || probe().url == format!("{before}b")),
        format!("{:?}", probe().url),
    );
}

// ---------------------------------------------------------------- edit

/// Cut, copy, paste, select all and undo reach the focused field exactly once, by key and by
/// menu click. Uses the private pasteboard only.
fn edit() {
    if !kit::private_pasteboard_active() {
        check("private pasteboard", false, "not active, nothing was tried");
        return;
    }
    for field in ["url", "body"] {
        let value = || {
            if field == "url" {
                probe().url
            } else {
                probe().body
            }
        };
        let trimmed = || value().trim_end_matches('\n').to_owned();
        for by_mouse in [false, true] {
            // Without our own menu there is nothing to click.
            if by_mouse && is_set("PROBE_NO_MENU") {
                continue;
            }
            let how = format!("{field}, {}", if by_mouse { "menu click" } else { "keys" });
            let act = |key: Stroke, item: &str| {
                if by_mouse {
                    if !kit::choose_menu_item(EDIT_TITLE, item) {
                        check(&format!("item {item} exists, {how}"), false, "");
                    }
                } else {
                    kit::post_keys(&[key]);
                }
                sleep(200);
            };
            focus(field);
            act(cmd("a", 0), "Select All");
            kit::post_keys(&[A, B, X]);
            check(
                &format!("select all replaced the text, {how}"),
                wait(1500, || trimmed() == "abc"),
                format!("{:?}", value()),
            );

            let c0 = kit::private_change_count();
            act(cmd("a", 0), "Select All");
            act(cmd("c", 8), "Copy");
            let c1 = kit::private_change_count();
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
            let c2 = kit::private_change_count();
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
            write_private(TEXT);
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

            // iced's own copy path with non-ASCII text.
            write_private(TEXT);
            act(cmd("a", 0), "Select All");
            act(cmd("v", 9), "Paste");
            write_private("other");
            act(cmd("a", 0), "Select All");
            act(cmd("c", 8), "Copy");
            check(
                &format!("non-ASCII survives copy, {how}"),
                kit::private_text().as_deref() == Some(TEXT),
                format!("{:?}", kit::private_text()),
            );
        }
    }
}

/// `platform::write_clipboard` against the private pasteboard that stands in for the general one.
fn write_private(text: &'static str) {
    kit::on_main_wait(move |_| platform::write_clipboard(text));
}

/// `clearContents` and the write that follows each raise the counter, or only one of them does.
fn writes(before: isize, after: isize) -> isize {
    (after - before + 1) / 2
}

// ---------------------------------------------------------------- run one step later

/// Letters and Cmd+S in one burst: the command must see the letters.
fn race() {
    let mut lost = 0;
    let rounds = 25;
    for _ in 0..rounds {
        clear();
        let start = probe().url;
        kit::post_keys(&[A, B, SAVE]);
        wait(1500, || !probe().ran.is_empty());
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
        "a command after fast typing sees all letters",
        lost == 0,
        format!("{lost} of {rounds} missed a letter"),
    );
}

// ---------------------------------------------------------------- theme

/// Changes the appearance of this app only. System Settings is not touched.
fn theme() {
    // Pin a known start: the user may run either appearance.
    kit::set_app_appearance(Some("NSAppearanceNameAqua"));
    // On a computer with the dark look this is a change too. The window can look light before
    // its event is here, and an event that is late would be counted in the next step.
    wait(2500, || {
        probe().dark == Some(false) && probe().modes.last() != Some(&Mode::Dark)
    });
    sleep(400);
    check(
        "the system choice sets no appearance of its own",
        !kit::window_info().own_appearance,
        "",
    );
    lights_centred("after the system went light");
    clear();
    kit::set_app_appearance(Some("NSAppearanceNameDarkAqua"));
    let ok = wait(2500, || {
        probe().dark == Some(true) && probe().modes == [Mode::Dark]
    });
    check(
        "follows to dark, one event",
        ok,
        format!("dark={:?} {:?}", probe().dark, probe().modes),
    );
    lights_centred("after the system went dark");
    clear();
    kit::set_app_appearance(Some("NSAppearanceNameAqua"));
    let ok = wait(2500, || {
        probe().dark == Some(false) && probe().modes == [Mode::Light]
    });
    check(
        "follows to light, one event",
        ok,
        format!("dark={:?} {:?}", probe().dark, probe().modes),
    );

    // Fixed dark: a system change must not reach the look.
    send(Message::Theme(ThemeChoice::Dark));
    check("fixed dark", wait(2000, || probe().dark == Some(true)), "");
    sleep(200);
    lights_centred("after the user chose dark");
    clear();
    kit::set_app_appearance(Some("NSAppearanceNameDarkAqua"));
    sleep(250);
    kit::set_app_appearance(Some("NSAppearanceNameAqua"));
    sleep(450);
    check(
        "fixed dark stays while the system changes",
        probe().dark == Some(true),
        format!("events while fixed: {:?}", probe().modes),
    );

    // Back to system while the system is light: the look must be light again.
    send(Message::Theme(ThemeChoice::System));
    let ok = wait(2500, || probe().dark == Some(false));
    check(
        "back to system takes the system's look",
        ok,
        format!("dark={:?}", probe().dark),
    );

    // A fixed choice that equals the system: no event comes, the look must still fit later.
    send(Message::Theme(ThemeChoice::Light));
    sleep(250);
    kit::set_app_appearance(Some("NSAppearanceNameDarkAqua"));
    sleep(250);
    send(Message::Theme(ThemeChoice::System));
    let ok = wait(2500, || probe().dark == Some(true));
    check(
        "back to system after a change in between",
        ok,
        format!("dark={:?}", probe().dark),
    );
    lights_centred("after back to system");
    // Placing the buttons answers a layout of AppKit. It must not start the next one.
    sleep(300);
    let placed = kit::LIGHT_PLACEMENTS.load(SeqCst);
    sleep(1000);
    check(
        "the window buttons are left alone while nothing happens",
        kit::LIGHT_PLACEMENTS.load(SeqCst) == placed,
        format!("{placed} -> {}", kit::LIGHT_PLACEMENTS.load(SeqCst)),
    );
    kit::set_app_appearance(None);
    sleep(300);
}

/// The window buttons are where ui-spec section 2 wants them: 12 px from the left, centred in
/// the 48 px header.
fn lights_centred(when: &str) {
    let lights = kit::window_info().lights;
    check(
        &format!("window buttons centred {when}"),
        lights.is_some_and(|l| {
            (l.center_y - 24.0).abs() <= 0.5
                && (l.left - platform::TRAFFIC_LIGHTS_LEFT).abs() <= 0.5
                && (l.right - (platform::TRAFFIC_LIGHTS_LEFT + 60.0)).abs() <= 0.5
        }),
        format!("{lights:?}"),
    );
}

// ---------------------------------------------------------------- header

fn header() {
    let info = kit::window_info();
    println!("INFO start {info:?}");
    match info.lights {
        Some(l) => {
            check(
                "window buttons centred in 48 px",
                (l.center_y - 24.0).abs() <= 0.5,
                format!("{l:?}"),
            );
            check(
                "header content starts after the buttons",
                (l.left - platform::TRAFFIC_LIGHTS_LEFT).abs() <= 0.5
                    && l.right + 8.0 <= f64::from(platform::HEADER_INSET)
                    && probe().inset == platform::HEADER_INSET,
                format!("right edge {} of {}", l.right, probe().inset),
            );
        }
        None => check("window buttons found", false, ""),
    }

    // Real full screen switches the Space. Here only the notices AppKit sends around it, so
    // this shows our reaction to them and nothing about full screen itself.
    kit::post_full_screen_notice(true);
    let entered = wait(1500, || probe().inset == platform::HEADER_INSET_FULL_SCREEN);
    let inset_in = probe().inset;
    kit::post_full_screen_notice(false);
    let left = wait(1500, || probe().inset == platform::HEADER_INSET);
    check(
        "the header content moves to 12 px for full screen and back to 80 px after it",
        entered && left,
        format!("{inset_in} then {}", probe().inset),
    );
    lights_centred("after the full screen notices");

    kit::post_click(400.0, 24.0, 1);
    let ok = wait(1500, || kit::DRAGS.load(SeqCst) == 1);
    sleep(200);
    check(
        "a press on the empty header starts one drag",
        ok && probe().header == [TitleBarEvent::Drag] && kit::DRAGS.load(SeqCst) == 1,
        format!(
            "{:?}, performWindowDrag {} with event type {} (1 = left mouse down)",
            probe().header,
            kit::DRAGS.load(SeqCst),
            kit::LAST_DRAG_EVENT.load(SeqCst)
        ),
    );

    clear();
    kit::DRAGS.store(0, SeqCst);
    // Longer than any double click, so the tap counts as a first click.
    sleep(double_click_pause());
    kit::post_tap(400.0, 24.0);
    wait(1500, || !probe().header.is_empty());
    sleep(200);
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
        "window buttons stay centred during a resize",
        worst <= 0.5,
        format!("largest offset {worst} px"),
    );

    clear();
    kit::post_click(110.0, 24.0, 1);
    wait(1500, || !probe().commands.is_empty());
    check(
        "a button in the header keeps its click",
        probe().header.is_empty() && arrived() == [C::Search],
        format!("{:?} {:?}", probe().header, probe().commands),
    );

    // Both strips: AppKit's own title bar zone (top) and the part of the header below it.
    let action = platform::double_click_action();
    println!("INFO a double click on a title bar is set to {action:?}");
    for y in [8.0, 24.0, 44.0] {
        clear();
        sleep(double_click_pause());
        let before = kit::window_info();
        kit::ZOOMS.store(0, SeqCst);
        kit::post_click(400.0, y, 2);
        let zooms = u32::from(action == DoubleClickAction::Zoom);
        wait(2000, || {
            kit::ZOOMS.load(SeqCst) == zooms && probe().header.len() == 2
        });
        sleep(700);
        let after = kit::window_info();
        check(
            &format!("a double click at y={y} follows the system setting once"),
            probe().header == [TitleBarEvent::Drag, TitleBarEvent::DoubleClick]
                && kit::ZOOMS.load(SeqCst) == zooms
                && (before.zoomed != after.zoomed) == (zooms == 1),
            format!(
                "zoom calls {}, zoomed {} -> {}, size {:?} -> {:?}, header events {:?}",
                kit::ZOOMS.load(SeqCst),
                before.zoomed,
                after.zoomed,
                before.size,
                after.size,
                probe().header
            ),
        );
        match after.lights {
            Some(l) if !after.minimised => check(
                "window buttons still centred after the double click",
                (l.center_y - 24.0).abs() <= 0.5,
                format!("{l:?}"),
            ),
            _ => {}
        }
    }
    if kit::window_info().zoomed {
        sleep(double_click_pause());
        kit::post_click(400.0, 24.0, 2);
        sleep(900);
    }
}

fn double_click_pause() -> u64 {
    let interval = platform::double_click_interval().as_millis();
    u64::try_from(interval).unwrap_or(500) + 150
}

/// Does a button in the top strip of an inactive window get its click? Without the header fix
/// (`control-header-click`) AppKit keeps those clicks for dragging.
fn header_click() {
    let info = kit::window_info();
    println!("INFO active={} key={}", info.app_active, info.key);
    let mut got = 0;
    for y in [18.0, 24.0, 30.0] {
        clear();
        kit::post_click(110.0, y, 1);
        if wait(600, || !probe().commands.is_empty()) {
            got += 1;
        }
    }
    if is_set("PROBE_NO_HEADER_FIX") {
        println!("INFO without the fix, {got} of 3 clicks reached the button");
        check(
            "without the header fix an inactive window loses clicks in the top strip",
            got < 3,
            got,
        );
    } else {
        check(
            "a button in the top strip gets every click, also in an inactive window",
            got == 3 && !info.app_active,
            format!("{got} of 3, app active: {}", info.app_active),
        );
    }
}

/// Switches the Space, so it is not part of the automatic tests.
fn full_screen() {
    kit::toggle_full_screen();
    wait(4000, || kit::window_info().full_screen);
    // The style changes at the start of the animation; AppKit ignores a toggle until its end.
    sleep(2500);
    check("full screen reached", kit::window_info().full_screen, "");
    check(
        "inset 12 in full screen",
        probe().inset == platform::HEADER_INSET_FULL_SCREEN,
        probe().inset,
    );
    kit::toggle_full_screen();
    wait(4000, || !kit::window_info().full_screen);
    sleep(2000);
    check(
        "inset 80 after full screen",
        probe().inset == platform::HEADER_INSET,
        probe().inset,
    );
    if let Some(l) = kit::window_info().lights {
        check(
            "window buttons centred after full screen",
            (l.center_y - 24.0).abs() <= 0.5,
            format!("{l:?}"),
        );
    }
}

// ---------------------------------------------------------------- file dialog

fn file_dialog() {
    send(Message::PickFile);
    let open = wait(6000, || !kit::panels().is_empty());
    check(
        "the file panel opened",
        open,
        format!("{:?}", kit::panels()),
    );
    let t0 = probe().ticks;
    let start = Instant::now();
    sleep(1200);
    let ticks = probe().ticks - t0;
    check(
        "the app keeps running under the panel",
        ticks > 30,
        format!(
            "{ticks} ticks of 20 ms in {} ms",
            start.elapsed().as_millis()
        ),
    );
    check("no answer yet", probe().picked.is_none(), "");
    kit::cancel_panels();
    let ok = wait(4000, || probe().picked.is_some());
    check(
        "closing the panel is reported as cancelled",
        ok && probe().picked == Some(Picked::Cancelled),
        format!("{:?}", probe().picked),
    );
}

// ---------------------------------------------------------------- second copy

/// What the first copy does when a second one is started. The window goes to the Dock first.
/// Becoming the active app is counted, not done, so the keyboard stays where it is.
fn bring_to_front() {
    kit::minimise();
    let gone = wait(4000, || kit::window_info().minimised);
    check("the window went to the Dock", gone, "");
    sleep(600);
    let asked_before = kit::ACTIVATIONS.load(SeqCst);
    let start = Instant::now();
    send(Message::Show);
    let back = wait(4000, || {
        let info = kit::window_info();
        !info.minimised && info.visible
    });
    let asked = kit::ACTIVATIONS.load(SeqCst) - asked_before;
    let info = kit::window_info();
    check(
        "the window comes back and the app asks to be in front",
        back && asked == 1 && probe().shows == 1,
        format!(
            "minimised={} visible={} activation requests={asked} after {} ms",
            info.minimised,
            info.visible,
            start.elapsed().as_millis()
        ),
    );
    sleep(400);
    lights_centred("after the Dock");
}

// ---------------------------------------------------------------- quit

/// `PROBE_QUIT`: menu, close, terminate, queued, dock, logout, refuse, twice, exit-race, panel.
/// The last letter is typed right before the quit. It must be in the draft file afterwards.
fn quit() {
    let how = std::env::var("PROBE_QUIT").unwrap_or_default();
    focus("url");
    kit::post_keys(&[A, B]);
    wait(2000, || probe().url == "ab");
    // Let the normal timer write "ab" first, so that only the last letter is at risk.
    sleep(900);
    println!("INFO quitting by {how}");
    kit::release_private_pasteboard();
    match how.as_str() {
        "menu" => kit::post_keys(&[X, QUIT]),
        "terminate" => kit::type_then_terminate(&[X], &[]),
        "queued" => kit::type_then_terminate(&[X], &[Z]),
        "dock" => kit::type_then_quit_event(&[X], false),
        "logout" => kit::type_then_quit_event(&[X], true),
        "close" => kit::type_then_close(&[X]),
        // Quit from the Dock while the file dialog is open.
        "panel" => {
            send(Message::PickFile);
            wait(6000, || !kit::panels().is_empty());
            sleep(500);
            kit::type_then_quit_event(&[], false);
            sleep(1500);
            println!(
                "INFO still running 1.5 s after a quit with an open file panel: panels {:?}",
                kit::panels()
            );
            kit::cancel_panels();
            sleep(500);
            println!("INFO picked {:?}, quitting again", probe().picked);
            kit::type_then_quit_event(&[X], false);
        }
        "refuse" => {
            send(Message::FailFlush(true));
            sleep(150);
            kit::type_then_quit_event(&[X], true);
            let ok = wait(4000, || probe().quit_refusals == 1);
            sleep(300);
            check(
                "quit refused when the draft cannot be written",
                ok,
                probe().quit_refusals,
            );
            kit::post_keys(&[Z]);
            check(
                "still usable after refusing",
                wait(2000, || probe().url.ends_with('z')),
                format!("{:?}", probe().url),
            );
            send(Message::FailFlush(false));
            sleep(150);
            kit::type_then_terminate(&[ENTER, B], &[]);
        }
        "twice" => {
            kit::type_then_terminate(&[X], &[]);
            kit::type_then_terminate(&[Z], &[]);
        }
        // A slow disk: the first quit still waits for its flush when the user, or a logout,
        // asks again. AppKit alone ends the process at that moment.
        "again" => {
            send(Message::HoldFlush(true));
            sleep(150);
            kit::type_then_terminate(&[X], &[]);
            let held = wait(3000, || probe().held_flush.is_some());
            check("the first quit waits for its flush", held, probe().flushes);
            kit::type_then_quit_event(&[], false);
            sleep(200);
            kit::type_then_terminate(&[], &[]);
            sleep(400);
            // Only an app that still runs gets here.
            check(
                "a second quit does not end the app before the flush",
                probe().flushes == 1,
                format!("{} flushes", probe().flushes),
            );
            send(Message::Flushed(true));
        }
        // Cmd+Q, and while its flush is under way macOS asks to quit as well (Dock, logout).
        // The answer of the store is handled first, the question of macOS right after it.
        "exit-race" => {
            send(Message::HoldFlush(true));
            sleep(150);
            kit::post_keys(&[X, QUIT]);
            let held = wait(3000, || probe().held_flush.is_some());
            check(
                "the flush of our own quit reached the disk",
                held && probe().held_flush == Some(true) && probe().flushes == 1,
                format!("{:?}, {} flushes", probe().held_flush, probe().flushes),
            );
            kit::terminate_after(|| send(Message::Flushed(true)));
        }
        other => println!("FAIL quit | unknown way to quit {other}"),
    }
    sleep(8000);
    println!("FAIL quit | still running after 8 s");
    std::process::exit(3);
}
