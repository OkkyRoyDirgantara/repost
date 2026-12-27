//! The real start and the real quit, in a real window that closes itself after a moment.
//!
//! `examples/shell_probe` is the whole app on a temporary data folder. It does not take the
//! keyboard focus, gets no key and no click, and ends through the Quit command. Run the
//! whole package (`cargo test -p api-app`) so that cargo builds the example first.
//!
//! Set `API_APP_SKIP_WINDOW_TESTS` on a machine without a logged-in desktop.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use api_app::startup::DATA_DIR_VAR;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn skipped(what: &str) -> bool {
    let skip = std::env::var_os("API_APP_SKIP_WINDOW_TESTS").is_some();
    if skip {
        eprintln!("skipped: API_APP_SKIP_WINDOW_TESTS is set, {what} was not checked");
    }
    skip
}

fn probe_binary() -> PathBuf {
    let test = std::env::current_exe().expect("path of the test binary");
    test.ancestors()
        .map(|folder| folder.join("examples").join("shell_probe"))
        .map(|program| program.with_extension(std::env::consts::EXE_EXTENSION))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| {
            panic!(
                "the example `shell_probe` is not built; run \
                 `cargo build -p api-app --example shell_probe` (looked above {})",
                test.display()
            )
        })
}

fn start(dir: &Path, quit_after_ms: u64) -> Child {
    Command::new(probe_binary())
        .env(DATA_DIR_VAR, dir)
        .env("PROBE_QUIT_AFTER_MS", quit_after_ms.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the probe starts")
}

/// Waits for the end, at most 40 s. Returns the exit code and what was printed.
fn finish(mut child: Child) -> (Option<i32>, String) {
    let start = Instant::now();
    loop {
        if child.try_wait().expect("the state of the probe").is_some() {
            break;
        }
        if start.elapsed() > Duration::from_secs(40) {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().expect("the output of the probe");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

#[test]
fn the_real_app_starts_in_a_window_and_quits_clean_and_starts_again() {
    if skipped("start and quit in a real window") {
        return;
    }
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    for run in 0..2 {
        let (code, printed) = finish(start(dir.path(), 1_500));
        assert_eq!(code, Some(0), "run {run}\n{printed}");
        assert!(!printed.contains("FAIL"), "run {run}\n{printed}");
        // The window was there, the menu was installed after it, the title bar was taken,
        // the quit hook and the listener for a second copy are in place.
        assert!(
            printed.contains(
                "REPORT window=true native=true menu=true shows=0 saved=true problems=[]"
            ),
            "run {run}\n{printed}"
        );
        assert!(
            printed.contains("RUN-RETURNED ok=true"),
            "run {run}\n{printed}"
        );
        assert!(dir.path().join("data.db").is_file(), "run {run}");
    }
}

#[test]
fn the_real_window_opens_with_the_size_it_had_when_the_app_ended() {
    if skipped("the size of the real window") {
        return;
    }
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    // A run before this one ended with a window that is smaller than the first size.
    {
        let Ok(api_store::Start::First(running)) = api_store::start(dir.path()) else {
            panic!("the store of the test did not start");
        };
        let mut layout = running.startup.settings.ui.layout;
        layout.window.width = 1_040.0;
        layout.window.height = 680.0;
        running.store.set_layout(layout).wait().unwrap();
        running.store.shutdown().unwrap();
    }
    // The size that the report names is the one that the system gave the window. The
    // second run shows that a run does not write another size by itself.
    for run in 0..2 {
        let (code, printed) = finish(start(dir.path(), 1_500));
        assert_eq!(code, Some(0), "run {run}\n{printed}");
        assert!(printed.contains("size=1040x680"), "run {run}\n{printed}");
    }
}

#[test]
fn a_second_copy_asks_the_first_to_show_and_ends() {
    if skipped("the second copy") {
        return;
    }
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), 5_000);
    // Give the first copy time to lock the folder and to listen.
    std::thread::sleep(Duration::from_millis(2_000));
    let (code, printed) = finish(start(dir.path(), 1_000));
    assert_eq!(code, Some(0), "{printed}");
    assert!(printed.contains("SECOND-COPY"), "{printed}");
    assert!(
        !printed.contains("REPORT"),
        "the second copy opened a window\n{printed}"
    );
    let (code, printed) = finish(first);
    assert_eq!(code, Some(0), "{printed}");
    assert!(printed.contains("shows=1"), "{printed}");
    assert!(printed.contains("problems=[]"), "{printed}");
}
