//! The real app in a real window, for a moment: it starts on the folder named by
//! `API_APP_DATA_DIR`, does not take the keyboard from the person at the computer, and ends by
//! itself. `tests/real_window.rs` and `tests/real_process.rs` run it; by hand:
//! `API_APP_DATA_DIR=/some/empty/folder cargo run -p api-app --example shell_probe`.
//!
//! What it does is named by `PROBE_DO`. Every key goes to the queue of this process only:
//! - nothing: quits through the Quit command after `PROBE_QUIT_AFTER_MS`.
//! - `type`: types letters into the address on the screen until the process is killed.
//! - `quit:<how>`: types a few letters and quits by `<how>` right after the last one. Several
//!   ways at once are named with a plus, for example `quit:keys+dock`.
//! - `stuck`: lets storage hang for ever, types a letter, quits by Cmd+Q, and answers the
//!   question that comes after some seconds with "Quit anyway".
//! - `still`: does nothing until the process is killed.
//!
//! What it prints: `DRAWN <ms>` with the time from the start to the first frame, `READY` once the
//! page of the last session is built, `TAB ..` for every tab and `BACK` once the last session is on the screen, `TYPED <letter> <time>` for
//! every letter, `REPORT ..` at a quit.

use std::process::ExitCode;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
#[cfg(target_os = "macos")]
use std::time::{SystemTime, UNIX_EPOCH};

use api_app::App;
use api_app::app::{Modal, Probe, Restore};
#[cfg(target_os = "macos")]
use api_app::platform::testkit as kit;
use api_app::tabs::Page;

/// What the window shows, as far as the driver needs to know.
#[derive(Clone, Default)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // Only macOS has the driver.
struct Seen {
    back: bool,
    tabs: Vec<String>,
    /// The address of the tab on the screen.
    url: Option<String>,
    trouble: bool,
    dialog: bool,
}

static STORAGE: OnceLock<api_store::StoreHandle> = OnceLock::new();
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn seen() -> MutexGuard<'static, Option<Seen>> {
    SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn look() -> Seen {
    seen().clone().unwrap_or_default()
}

/// Runs after every message of the app.
fn watch(app: &App) {
    let back = app.restore() == Restore::Reported;
    STORAGE.get_or_init(|| api_app::testkit::storage(app));
    let mut found = Seen {
        back,
        url: app.tabs.active_request().map(|page| page.url().to_owned()),
        trouble: app.is_in_trouble(),
        dialog: app.modal() == Some(Modal::Dialog),
        tabs: Vec::new(),
    };
    // All tabs are told once, when the session is back.
    if back && !look().back {
        let active = app.tabs.active();
        for tab in app.tabs.strip().list() {
            let url = match app.tabs.page(tab.id) {
                Some(Page::Request(page)) => page.url(),
                _ => "?",
            };
            let front = active == Some(tab.id);
            found.tabs.push(format!("TAB {front} {} {url}", tab.dirty));
        }
    } else {
        found.tabs = look().tabs;
    }
    *seen() = Some(found);
}

fn wait(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    done()
}

/// Microseconds since 1970: the parent has the same clock.
#[cfg(target_os = "macos")]
fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_micros())
}

#[cfg(target_os = "macos")]
const LETTERS: [kit::Stroke; 20] = [
    kit::plain("a", 0),
    kit::plain("b", 11),
    kit::plain("c", 8),
    kit::plain("d", 2),
    kit::plain("e", 14),
    kit::plain("f", 3),
    kit::plain("g", 5),
    kit::plain("h", 4),
    kit::plain("i", 34),
    kit::plain("j", 38),
    kit::plain("k", 40),
    kit::plain("l", 37),
    kit::plain("m", 46),
    kit::plain("n", 45),
    kit::plain("o", 31),
    kit::plain("p", 35),
    kit::plain("q", 12),
    kit::plain("r", 15),
    kit::plain("s", 1),
    kit::plain("t", 17),
];

/// Types one letter and says so. The time is taken before, so a loss is never measured too
/// short.
#[cfg(target_os = "macos")]
fn type_letter(at: usize) {
    let stroke = LETTERS[at % LETTERS.len()];
    let time = now();
    kit::post_keys(&[stroke]);
    println!("TYPED {} {time}", stroke.chars);
}

#[cfg(target_os = "macos")]
fn drive(what: &str) {
    let from = std::env::var("PROBE_FROM")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0usize);
    if std::env::var_os("PROBE_NEW_TAB").is_some() {
        let before = look().url;
        kit::post_keys(&[kit::cmd("t", 17)]);
        let empty = || look().url.as_deref() == Some("");
        if !wait(Duration::from_secs(3), || empty() && before != look().url) && !empty() {
            println!("FAIL no new tab");
            return;
        }
        println!("NEW");
    }
    if look().url.is_none() {
        println!("FAIL no request is on the screen");
        return;
    }
    if what == "type" {
        // Times between the keys as a person has them, with a rest now and then.
        let mut dice = now() as u64 | 1;
        let mut at = from;
        loop {
            type_letter(at);
            at += 1;
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            let pause = if dice.is_multiple_of(23) {
                400 + dice % 500
            } else {
                4 + dice % 120
            };
            std::thread::sleep(Duration::from_millis(pause));
        }
    }
    if what == "stuck" {
        let hang = |_: &mut api_store::Store| -> api_store::Result<()> {
            loop {
                std::thread::park();
            }
        };
        if !STORAGE
            .get()
            .is_some_and(|store| store.run(hang, |_| {}).is_ok())
        {
            println!("FAIL storage does not hang");
        }
        type_letter(from);
        let asked = Instant::now();
        kit::post_keys(&[kit::cmd("q", 12)]);
        if !wait(Duration::from_secs(12), || look().dialog) {
            println!("FAIL no question");
            return;
        }
        println!("ASKED {}", asked.elapsed().as_millis());
        // From Cancel to "Quit anyway", once the dialog has the keyboard.
        for key in [kit::plain("\t", 48), kit::plain(" ", 49)] {
            std::thread::sleep(Duration::from_millis(300));
            kit::post_keys(&[key]);
        }
        println!("QUIT stuck {}", now());
        return;
    }
    let Some(how) = what.strip_prefix("quit:") else {
        println!("FAIL nothing is known by the name {what}");
        return;
    };
    for at in from..from + 6 {
        type_letter(at);
        std::thread::sleep(Duration::from_millis(15));
    }
    // The last letter goes around the queue in some of the ways, so the others must be through.
    let before = LETTERS[(from + 5) % LETTERS.len()].chars;
    wait(Duration::from_secs(3), || {
        look().url.is_some_and(|url| url.ends_with(before))
    });
    let last = [LETTERS[(from + 6) % LETTERS.len()]];
    println!("TYPED {} {}", last[0].chars, now());
    println!("QUIT {how} {}", now());
    // Several ways at once, for example `keys+dock`: the first one comes right after the
    // letter, the others without a pause behind it.
    for (at, how) in how.split('+').enumerate() {
        quit_by(how, if at == 0 { &last } else { &[] });
    }
}

#[cfg(target_os = "macos")]
fn quit_by(how: &str, last: &[kit::Stroke]) {
    match how {
        "keys" => {
            let mut strokes = last.to_vec();
            strokes.push(kit::cmd("q", 12));
            kit::post_keys(&strokes);
        }
        "close" => kit::type_then_close(last),
        "dock" => kit::type_then_quit_event(last, false),
        "logout" => kit::type_then_quit_event(last, true),
        "terminate" => kit::type_then_terminate(last, &[]),
        "menu" => {
            kit::post_keys(last);
            let title = format!("Quit {}", api_core::app::APP_NAME);
            if !kit::choose_menu_item(api_core::app::APP_NAME, &title) {
                println!("FAIL no menu item {title}");
            }
        }
        other => println!("FAIL unknown way to quit {other}"),
    }
}

/// Reports the start, then does what `PROBE_DO` names.
fn driver(started: Instant, what: Option<String>) {
    if !wait(Duration::from_secs(20), || {
        api_app::key_gate::FIRST_DRAW.get().is_some()
    }) {
        println!("FAIL nothing was drawn");
        return;
    }
    if let Some(at) = api_app::key_gate::FIRST_DRAW.get() {
        println!("DRAWN {}", at.duration_since(started).as_millis());
    }
    if wait(Duration::from_secs(20), || {
        api_app::key_gate::PAGE_BUILT.get().is_some()
    }) {
        println!("READY");
    }
    if !wait(Duration::from_secs(20), || look().back) {
        println!("FAIL the last session did not come back");
        return;
    }
    let shown = look();
    for tab in &shown.tabs {
        println!("{tab}");
    }
    println!("BACK {} trouble={}", shown.tabs.len(), shown.trouble);
    #[cfg(target_os = "macos")]
    if let Some(what) = what.filter(|what| what != "still") {
        drive(&what);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = what;
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

fn main() -> ExitCode {
    let started = Instant::now();
    if std::env::var_os(api_app::startup::DATA_DIR_VAR).is_none() {
        eprintln!(
            "set {} to an empty folder; the probe never uses the real data",
            api_app::startup::DATA_DIR_VAR
        );
        return ExitCode::from(2);
    }
    let what = std::env::var("PROBE_DO").ok();
    let after = number("PROBE_QUIT_AFTER_MS").unwrap_or(1_500);
    #[cfg(target_os = "macos")]
    {
        let name = format!(
            "{}.shell-probe-{}",
            api_core::app::APP_ID,
            std::process::id()
        );
        kit::use_private_pasteboard(&name);
        kit::do_not_activate();
    }
    // Never leave a window behind, whatever goes wrong.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(after) + Duration::from_secs(20));
        println!("FAIL time limit");
        #[cfg(target_os = "macos")]
        kit::release_private_pasteboard();
        std::process::exit(3);
    });
    let quit_after = what.is_none().then(|| Duration::from_millis(after));
    std::thread::spawn(move || driver(started, what));
    let result = api_app::app::run_probe(Probe { quit_after, watch });
    #[cfg(target_os = "macos")]
    kit::release_private_pasteboard();
    match result {
        Ok(()) => {
            println!("RUN-RETURNED ok=true");
            ExitCode::SUCCESS
        }
        Err(error) => {
            println!("FAIL run | {error:?}");
            ExitCode::FAILURE
        }
    }
}
