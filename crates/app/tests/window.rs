//! Starts the example `platform_probe` once per scenario and reads what it reports. The probe
//! opens a real window, tests itself from inside its own process and closes within seconds.
//!
//! Nothing here reaches other applications: the probe posts its made-up keys and clicks to its
//! own event queue, swaps the clipboard for a private one, never becomes the active app and
//! writes only to a temporary folder that this file removes again.
//!
//! The probe is built by `cargo test -p api-app` together with the tests. A run that selects
//! only this file (`--test window`) needs `cargo build -p api-app --example platform_probe`
//! first.
//!
//! Set `API_APP_SKIP_WINDOW_TESTS` on a machine without a logged-in desktop, where no window can
//! open. The tests then pass without checking anything and say so.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// One window at a time: the probes would cover each other, and the timings are measured.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Seconds the probe gives itself before it gives up, and a little more before it is killed.
const PROBE_LIMIT: u64 = 45;
const KILL_AFTER: Duration = Duration::from_secs(PROBE_LIMIT + 10);

fn probe_binary() -> PathBuf {
    let test = std::env::current_exe().expect("path of the test binary");
    // Cargo puts examples in `<profile>/examples`, some folders above the test binary.
    test.ancestors()
        .map(|folder| folder.join("examples").join("platform_probe"))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| {
            panic!(
                "the example `platform_probe` is not built; run \
                 `cargo build -p api-app --example platform_probe` (looked above {})",
                test.display()
            )
        })
}

struct Report {
    name: String,
    lines: Vec<String>,
    code: Option<i32>,
    killed: bool,
    /// The draft file as the probe left it.
    draft: Option<String>,
}

impl Report {
    fn passes(&self) -> usize {
        self.count("PASS ")
    }

    fn count(&self, start: &str) -> usize {
        self.lines
            .iter()
            .filter(|line| line.starts_with(start))
            .count()
    }

    fn has(&self, start: &str) -> bool {
        self.count(start) > 0
    }

    fn text(&self) -> String {
        format!(
            "{}: exit code {:?}, killed {}, draft {:?}\n{}",
            self.name,
            self.code,
            self.killed,
            self.draft,
            self.lines.join("\n")
        )
    }

    /// The first line of the draft is the text of the URL field.
    fn saved_url(&self) -> &str {
        self.draft
            .as_deref()
            .and_then(|draft| draft.lines().next())
            .unwrap_or("<no draft file>")
    }

    /// The probe checked itself, found nothing wrong and ended on its own.
    fn assert_clean(&self, least_passes: usize) {
        assert!(!self.killed, "had to be killed\n{}", self.text());
        assert_eq!(self.count("FAIL "), 0, "{}", self.text());
        assert_eq!(self.code, Some(0), "{}", self.text());
        assert!(self.passes() >= least_passes, "{}", self.text());
    }

    /// A scenario that ends by itself after its checks.
    fn assert_done(&self, least_passes: usize) {
        self.assert_clean(least_passes);
        assert!(self.has("DONE "), "{}", self.text());
        // The probe leaves through its own Quit command, and iced's `run` returns.
        assert!(self.has("RUN-RETURNED ok=true"), "{}", self.text());
    }
}

/// Runs one scenario. `None` when the window tests are switched off.
fn probe(scenario: &str, switches: &[(&str, &str)]) -> Option<Report> {
    if std::env::var_os("API_APP_SKIP_WINDOW_TESTS").is_some() {
        eprintln!("skipped: API_APP_SKIP_WINDOW_TESTS is set, {scenario} was not checked");
        return None;
    }
    let _guard: MutexGuard<'_, ()> = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    static NEXT: AtomicU32 = AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!(
        "{}-window-test-{}-{}",
        api_core::app::APP_ID,
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&folder).expect("temporary folder");

    let mut command = Command::new(probe_binary());
    command
        .env("PROBE_SCENARIO", scenario)
        .env("PROBE_DIR", &folder)
        .env("PROBE_LIMIT", PROBE_LIMIT.to_string())
        // A switch left in the environment must not change what a test checks.
        .env_remove("PROBE_ACTIVE")
        .env_remove("PROBE_NO_HOOK")
        .env_remove("PROBE_NO_MENU")
        .env_remove("PROBE_NO_HEADER_FIX")
        .env_remove("PROBE_QUIT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (name, value) in switches {
        command.env(name, value);
    }
    let mut child = command.spawn().expect("start the probe");
    let mut stdout = child.stdout.take().expect("output of the probe");
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });

    let started = Instant::now();
    let mut killed = false;
    let status = loop {
        if let Some(status) = child.try_wait().expect("state of the probe") {
            break status;
        }
        if started.elapsed() > KILL_AFTER {
            killed = true;
            let _ = child.kill();
            break child.wait().expect("end of the probe");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let text = reader.join().expect("reader thread");
    let draft = std::fs::read_to_string(folder.join("draft.txt")).ok();
    let _ = std::fs::remove_dir_all(&folder);

    let mut name = scenario.to_owned();
    for (switch, value) in switches {
        name.push_str(&format!(" {switch}={value}"));
    }
    Some(Report {
        name,
        lines: text.lines().map(str::to_owned).collect(),
        code: status.code(),
        killed,
        draft,
    })
}

// ---------------------------------------------------------------- menu and commands

#[test]
fn the_native_menu_is_the_registry() {
    let Some(report) = probe("menu", &[]) else {
        return;
    };
    // Set-up, five menus, no system extras, the app name, later milestones, the shortcuts of
    // the system items, no shortcut twice, a click, enabling, the title of Undo, and four for
    // the keys that the user chose.
    report.assert_done(19);
    assert!(report.has("PASS the system items have the shortcuts the model lists"));
    assert!(report.has("PASS no shortcut is in the menu bar twice"));
    assert!(report.has("PASS Undo says what it takes back"));
    assert!(report.has("PASS while keys are chosen they reach the window and not the menu"));
}

#[test]
fn shortcuts_run_commands_once_and_type_nothing() {
    let Some(report) = probe("shortcuts", &[]) else {
        return;
    };
    report.assert_done(16);
    assert!(report.has("PASS each enabled shortcut runs once, url"));
    assert_the_whole_table_was_pressed(&report);
}

/// The whole shortcut table of ui-spec section 11 as key presses, in three states of the app,
/// and Cmd with keys that are no command.
fn assert_the_whole_table_was_pressed(report: &Report) {
    for state in ["as the window is", "with everything on", "behind a dialog"] {
        let line = format!(
            "PASS every shortcut runs its command once or not at all and types nothing, {state}"
        );
        assert!(report.has(&line), "{}", report.text());
    }
    for field in ["url", "body"] {
        let line = format!("PASS a Cmd key that is no command types nothing, {field}");
        assert!(report.has(&line), "{}", report.text());
    }
    assert!(report.has("PASS plain typing still works after them"));
}

#[test]
fn without_the_menu_the_key_gate_does_the_same() {
    let Some(report) = probe("shortcuts", &[("PROBE_NO_MENU", "1")]) else {
        return;
    };
    report.assert_done(16);
    assert!(
        report.lines.iter().any(|line| line.contains("via Gate")),
        "{}",
        report.text()
    );
    assert_the_whole_table_was_pressed(&report);
}

#[test]
fn edit_commands_reach_the_focused_field_once_by_key_and_by_menu() {
    let Some(report) = probe("edit", &[]) else {
        return;
    };
    // Seven checks for each of two fields, by keys and by menu click.
    report.assert_done(1 + 28);
}

#[test]
fn edit_commands_work_through_the_key_gate_alone() {
    let Some(report) = probe("edit", &[("PROBE_NO_MENU", "1")]) else {
        return;
    };
    report.assert_done(1 + 14);
}

#[test]
fn a_command_right_after_typing_sees_every_letter() {
    let Some(report) = probe("race", &[]) else {
        return;
    };
    report.assert_done(2);
}

// ---------------------------------------------------------------- theme, header, dialog, front

#[test]
fn the_theme_follows_the_system_until_one_is_chosen() {
    let Some(report) = probe("theme", &[]) else {
        return;
    };
    report.assert_done(13);
    // AppKit lays the title bar out again when the look changes. The buttons must not jump up.
    for when in [
        "after the system went light",
        "after the system went dark",
        "after the user chose dark",
        "after back to system",
    ] {
        let line = format!("PASS window buttons centred {when}");
        assert!(report.has(&line), "{}", report.text());
    }
    assert!(report.has("PASS the window buttons are left alone while nothing happens"));
}

#[test]
fn the_header_is_the_title_bar() {
    let Some(report) = probe("header", &[]) else {
        return;
    };
    // Buttons centred, inset, full screen notices, drag, tap, resize, button click, three
    // double clicks.
    report.assert_done(12);
    // Only the notices of full screen are sent here; the Space is not switched.
    assert!(
        report.has(
            "PASS the header content moves to 12 px for full screen and back to 80 px after it"
        )
    );
    assert!(report.has("PASS window buttons centred after the full screen notices"));
}

#[test]
fn a_header_button_gets_its_click_in_an_inactive_window() {
    let Some(report) = probe("header-click", &[]) else {
        return;
    };
    report.assert_done(2);
}

#[test]
fn without_the_header_fix_the_top_strip_swallows_clicks() {
    // Shows what `let_header_own_the_mouse` is for. If this fails after an update of macOS
    // or winit, the fix may no longer be needed.
    let Some(report) = probe("control-header-click", &[("PROBE_NO_HEADER_FIX", "1")]) else {
        return;
    };
    report.assert_done(1);
}

#[test]
fn a_file_dialog_does_not_block_the_app() {
    let Some(report) = probe("dialog", &[]) else {
        return;
    };
    report.assert_done(5);
}

#[test]
fn the_window_comes_back_from_the_dock_when_asked() {
    let Some(report) = probe("front", &[]) else {
        return;
    };
    report.assert_done(4);
    assert!(report.has("PASS window buttons centred after the Dock"));
}

// ---------------------------------------------------------------- quit

/// The probe types "ab", waits until that is on disk, types one more letter and quits at once.
fn quit_by(how: &str) -> Option<Report> {
    probe("quit", &[("PROBE_QUIT", how)])
}

#[test]
fn every_way_to_quit_saves_the_last_letter() {
    for how in ["menu", "close", "terminate", "dock", "logout"] {
        let Some(report) = quit_by(how) else {
            return;
        };
        report.assert_clean(1);
        assert_eq!(report.saved_url(), "abc", "{}", report.text());
    }
}

#[test]
fn a_quit_while_keys_are_still_queued_saves_what_was_typed() {
    let Some(report) = quit_by("queued") else {
        return;
    };
    report.assert_clean(1);
    // "z" was still in the system's queue when the quit was asked. It may arrive before the
    // draft is written or not; "c" was typed and must be there.
    let url = report.saved_url();
    assert!(url == "abc" || url == "abcz", "{}", report.text());
}

#[test]
fn a_second_quit_during_the_first_changes_nothing() {
    let Some(report) = quit_by("twice") else {
        return;
    };
    report.assert_clean(1);
    assert!(report.saved_url().starts_with("abc"), "{}", report.text());
}

#[test]
fn a_second_quit_waits_for_the_flush_of_the_first() {
    let Some(report) = quit_by("again") else {
        return;
    };
    report.assert_clean(3);
    assert!(report.has("PASS a second quit does not end the app before the flush"));
    assert_eq!(report.saved_url(), "abc", "{}", report.text());
}

#[test]
fn a_quit_of_macos_that_crosses_our_own_quit_does_not_hang() {
    // Cmd+Q is waiting for its flush when macOS asks to quit as well. The app ends on the
    // answer of the store, and macOS must get its yes too, or it waits for ever.
    let Some(report) = quit_by("exit-race") else {
        return;
    };
    report.assert_clean(2);
    assert!(report.has("PASS the flush of our own quit reached the disk"));
    assert_eq!(report.saved_url(), "abc", "{}", report.text());
}

#[test]
fn a_quit_is_refused_while_the_draft_cannot_be_written() {
    let Some(report) = quit_by("refuse") else {
        return;
    };
    // Set-up, the refusal, and typing afterwards.
    report.assert_clean(3);
    assert!(report.has("PASS quit refused when the draft cannot be written"));
    // "z" after the refusal and "b" before the second quit, which then goes through.
    assert_eq!(report.saved_url(), "abczb", "{}", report.text());
}

#[test]
fn a_quit_under_an_open_file_dialog_ends_the_app_without_a_crash() {
    let Some(report) = quit_by("panel") else {
        return;
    };
    // Nothing can be typed into our fields under the dialog, so there is no new letter to
    // lose here. What counts is a clean end: no hang, no crash, the draft untouched.
    report.assert_clean(1);
    assert_eq!(report.saved_url(), "ab", "{}", report.text());
}

#[test]
fn without_the_hook_the_last_letter_is_lost() {
    // Shows what the hook is for: the same steps with iced and winit alone.
    for how in ["close", "terminate", "dock"] {
        let Some(report) = probe(
            "control-quit",
            &[("PROBE_QUIT", how), ("PROBE_NO_HOOK", "1")],
        ) else {
            return;
        };
        assert!(!report.killed, "{}", report.text());
        assert_eq!(report.count("FAIL "), 0, "{}", report.text());
        assert_eq!(report.saved_url(), "ab", "{}", report.text());
    }
}
