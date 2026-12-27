//! Measures NFR-01 to NFR-03 of `docs/prd.md` on the finished app, and the memory and the
//! typing that `docs/roadmap.md` names for large texts. It is slow and its numbers
//! depend on the computer, so it only runs when asked, as a release build:
//!
//! ```sh
//! cargo build --release -p api-app --example shell_probe
//! cargo test --release -p api-app --test measure -- --ignored --nocapture --test-threads=1
//! ```
//!
//! The windows are real, but take no keyboard focus and end by themselves.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write as _};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use api_app::startup::DATA_DIR_VAR;
use api_app::testkit::{TestApp, runtime};
use api_app::{page_request, sidebar, tabs};
use api_testkit::recorder::{Recorder, Reply};
use iced::advanced::widget::Id;

const REQUESTS: usize = 2_000;

/// The middle one, the one that 95 of 100 stay below, and the longest, in milliseconds.
fn numbers(times: &mut [Duration]) -> String {
    times.sort();
    let ms = |at: usize| times[at.min(times.len() - 1)].as_secs_f64() * 1_000.0;
    let (middle, most) = (times.len() / 2, times.len() * 95 / 100);
    format!(
        "median {:.2} ms, p95 {:.2} ms, longest {:.2} ms ({} times)",
        ms(middle),
        ms(most),
        ms(times.len() - 1),
        times.len()
    )
}

/// A collection file with this many requests, 20 in a folder.
fn collection() -> String {
    let mut text = String::from(
        r#"{"info":{"name":"Big","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"item":["#,
    );
    for folder in 0..REQUESTS / 20 {
        let comma = if folder > 0 { "," } else { "" };
        write!(text, r#"{comma}{{"name":"Folder {folder}","item":["#).unwrap();
        for request in 0..20 {
            let comma = if request > 0 { "," } else { "" };
            write!(
                text,
                r#"{comma}{{"name":"Request {folder}-{request}","request":{{"method":"GET","url":"https://api.example.test/folders/{folder}/{request}?page=1"}}}}"#
            )
            .unwrap();
        }
        text.push_str("]}");
    }
    text.push_str("]}");
    text
}

/// An app that has the collection, imported the way a person does it.
fn with_collection() -> TestApp {
    let mut app = TestApp::new();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("big.json");
    std::fs::write(&file, collection()).unwrap();
    app.send(api_app::Message::Command(
        api_app::commands::CommandId::Import,
    ));
    app.pick_import(&file);
    app.click_text("Import collection");
    assert!(app.shows("Big"));
    app
}

fn probe() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    test.ancestors()
        .map(|folder| folder.join("examples/shell_probe"))
        .find(|found| found.is_file())
        .expect("the example shell_probe is built")
}

/// From the start of the process to the first frame, and until the page of the last tab is there.
fn start(dir: &Path) -> (Duration, Duration) {
    let begin = Instant::now();
    let mut child = Command::new(probe())
        .env(DATA_DIR_VAR, dir)
        .env("PROBE_QUIT_AFTER_MS", "1200")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (mut drawn, mut ready) = (None, None);
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        assert!(!line.contains("FAIL"), "{line}");
        if line.starts_with("DRAWN") {
            drawn = Some(begin.elapsed());
        } else if line.starts_with("READY") {
            ready = Some(begin.elapsed());
        }
    }
    assert!(child.wait().unwrap().success());
    (drawn.unwrap(), ready.unwrap())
}

fn starts(what: &str, dir: &Path) {
    let first = start(dir);
    println!("{what}: first start {first:.0?}");
    let (mut drawn, mut ready): (Vec<_>, Vec<_>) = (0..15).map(|_| start(dir)).unzip();
    println!("  first frame: {}", numbers(&mut drawn));
    println!("  usable:      {}", numbers(&mut ready));
}

#[test]
#[ignore = "measures"]
fn nfr_01_the_time_until_the_app_can_be_used() {
    starts("empty", tempfile::tempdir().unwrap().path());
    // A request of the collection is on the screen, so its page has to come back.
    let mut app = with_collection();
    app.click_text("Folder 0");
    app.double_click_text("Request 0-0");
    let full = app.quit();
    starts("2,000 requests", full.path());
}

/// One request on a new connection, as short as it can be.
fn plain(address: &str) -> Duration {
    let begin = Instant::now();
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_nodelay(true).unwrap();
    write!(
        stream,
        "GET /plain HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = [0; 4096];
    assert!(stream.read(&mut answer).unwrap() > 0);
    begin.elapsed()
}

#[test]
#[ignore = "measures"]
fn nfr_02_what_the_app_adds_to_a_request() {
    let server = runtime().block_on(Recorder::start());
    let reply = || {
        Reply::new(
            200,
            &[("Content-Type", "application/json")],
            br#"{"id":42,"name":"Kopi Gayo"}"#,
        )
    };
    let url = server.server.url("/items/42");
    let address = url
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap()
        .to_owned();
    server.script.replies((0..400).map(|_| reply()));
    let mut alone: Vec<_> = (0..100).map(|_| plain(&address)).collect();
    println!("the server alone: {}", numbers(&mut alone));

    let mut app = TestApp::new();
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text(&url);
    // From the click to the frame with the response, with storage and history.
    let mut sent: Vec<_> = (0..200)
        .map(|_| {
            let begin = Instant::now();
            app.click(page_request::SEND);
            begin.elapsed()
        })
        .collect();
    let shown = app.h.texts();
    assert!(
        shown.iter().any(|(text, _)| text.contains("200")),
        "{shown:?}"
    );
    // The 100 from above are in it.
    assert_eq!(server.script.count(), 300);
    println!("the first request: {:.2?}", sent[0]);
    println!("click to response: {}", numbers(&mut sent[1..]));
}

#[test]
#[ignore = "measures"]
fn nfr_03_a_collection_of_2000_requests() {
    let begin = Instant::now();
    let mut app = with_collection();
    println!("import with its dialog: {:.0?}", begin.elapsed());

    // Everything open, so the list has all of its rows.
    // Two clicks without a rest are a double click, which folds nothing.
    let rest = |app: &mut TestApp| app.wait(Duration::from_millis(600));
    if app.shows("Folder 0") {
        rest(&mut app);
        common::click_row(&mut app, "Big");
    }
    assert!(!app.shows("Folder 0"));
    rest(&mut app);
    let begin = Instant::now();
    common::click_row(&mut app, "Big");
    println!("open the collection: {:.2?}", begin.elapsed());
    assert!(app.shows("Folder 0"));
    let mut open = Vec::new();
    for _ in 0..12 {
        rest(&mut app);
        let begin = Instant::now();
        common::click_row(&mut app, "Folder 1");
        open.push(begin.elapsed());
        assert!(app.shows("Request 1-0"));
        rest(&mut app);
        common::click_row(&mut app, "Folder 1");
    }
    println!("open a folder: {}", numbers(&mut open));

    // A filter that every request fits shows them all at once.
    let begin = Instant::now();
    app.click(sidebar::FILTER);
    app.type_text("Request");
    println!("filter by 7 letters: {:.0?}", begin.elapsed());
    let tree = app.h.bounds(Id::from(sidebar::TREE)).unwrap();
    app.h.move_to(tree.center());
    let rows = |app: &mut TestApp| -> Vec<String> {
        let texts = app.h.texts().into_iter();
        let inside =
            texts.filter(|(text, at)| text.starts_with("Request ") && tree.contains(at.center()));
        inside.map(|(text, _)| text).collect()
    };
    let (mut work, mut whole) = (Vec::new(), Vec::new());
    let mut before = rows(&mut app);
    for _ in 0..300 {
        let begin = Instant::now();
        app.h.wheel(-90.0);
        work.push(begin.elapsed());
        // Reading the picture back is part of this, which a window does not do.
        let _ = app.h.pixels(2.0);
        whole.push(begin.elapsed());
        let now = rows(&mut app);
        assert_ne!(now, before, "the list did not move");
        before = now;
    }
    println!(
        "scroll the list, layout and drawing: {}",
        numbers(&mut work)
    );
    println!(
        "the same up to the finished picture: {}",
        numbers(&mut whole)
    );
}

/// Memory of this process in MB: now, and the most ever.
#[cfg(target_os = "macos")]
fn memory() -> (f64, f64) {
    memory_of(std::process::id())
}

/// Memory of a process as the Activity Monitor counts it.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)] // The standard library has no function for this.
fn memory_of(process: u32) -> (f64, f64) {
    let me = i32::try_from(process).unwrap();
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: the system fills a structure of exactly this version, which is valid with zeros too.
    let info = unsafe {
        libc::proc_pid_rusage(me, libc::RUSAGE_INFO_V4, info.as_mut_ptr().cast());
        info.assume_init()
    };
    let mb = |bytes: u64| bytes as f64 / f64::from(1 << 20);
    (
        mb(info.ri_phys_footprint),
        mb(info.ri_lifetime_max_phys_footprint),
    )
}

/// JSON of about this many bytes, with a line break behind each entry or none at all.
#[cfg(target_os = "macos")]
fn json_of(bytes: usize, lines: bool) -> String {
    let end = if lines { "\n" } else { "" };
    let mut text = String::from("[");
    for number in 0.. {
        if text.len() >= bytes {
            break;
        }
        let comma = if number > 0 { "," } else { "" };
        write!(
            text,
            r#"{comma}{{"id":{number},"name":"Kopi Gayo {number}","price":{}}}{end}"#,
            number * 7 % 1000
        )
        .unwrap();
    }
    text.push(']');
    text
}

/// Sixty times a large response, and its tab is closed: the memory comes back.
#[test]
#[ignore = "measures"]
#[cfg(target_os = "macos")]
fn memory_after_sixty_large_responses() {
    for (what, bytes) in [("900 KB", 900_000), ("20 MB", 20_000_000)] {
        let server = runtime().block_on(Recorder::start());
        let body = json_of(bytes, true).into_bytes();
        let kind = [("Content-Type", "application/json")];
        let mut app = TestApp::new();
        let url = server.server.url("/large");
        println!("{what}: {:.0} MB before the first", memory().0);
        let rounds = std::env::var("ROUNDS").map_or(60, |rounds| rounds.parse().unwrap());
        for round in 1..=rounds {
            // One at a time, so that the server of the test does not hold them all.
            server.script.replies([Reply::new(200, &kind, &body)]);
            app.click(tabs::NEW);
            app.click(page_request::URL);
            app.type_text(&url);
            app.click(page_request::SEND);
            let tab = app.app().tabs.active().unwrap();
            let response = app.app().sending.response(tab).unwrap();
            assert_eq!(response.head().unwrap().status, 200);
            // No picture is read back here: each one stays in the memory of the test's renderer.
            let open = memory().0;
            app.send(api_app::Message::Command(
                api_app::commands::CommandId::CloseTab,
            ));
            if app.app().modal().is_some() {
                app.click_text("Don't save");
            }
            app.settle();
            if round <= 2 || round % (rounds / 6) == 0 {
                println!(
                    "{what}, round {round}: {open:.0} MB open, {:.0} MB closed",
                    memory().0
                );
            }
        }
        println!("{what}: {:.0} MB at most", memory().1);
    }
}

/// Typing in the longest line that the editor takes, and in a body of 2 MB with many lines.
#[test]
#[ignore = "measures"]
#[cfg(target_os = "macos")]
fn typing_in_large_bodies() {
    use api_app::request_parts::Slot;
    use iced::keyboard::key::Code;
    for (what, bytes, lines) in [
        ("one line of 490 KB", 490_000, false),
        ("2 MB in many lines", 1_900_000, true),
    ] {
        let mut app = TestApp::with_size((1440.0, 900.0));
        app.click(tabs::NEW);
        app.click_text("Body");
        app.click_text("raw");
        let parts = |app: &TestApp| {
            let page = app.app().tabs.active_request().unwrap();
            let editor = page.parts().editor(Slot::Raw).unwrap();
            (editor.id(), editor.text().len())
        };
        let id = parts(&app).0;
        app.click_id(id);
        app.h.clipboard.0 = Some(json_of(bytes, lines));
        let begin = Instant::now();
        app.shortcut('v', Code::KeyV);
        println!("{what}: pasted in {:.0?}", begin.elapsed());
        let full = parts(&app).1;
        assert!(full >= bytes, "{full}");
        let before = memory().0;
        let (mut work, mut whole) = (Vec::new(), Vec::new());
        for _ in 0..300 {
            let begin = Instant::now();
            app.type_text("x");
            work.push(begin.elapsed());
        }
        let after = memory().0;
        // Each picture that is read back stays in the memory of the test's renderer.
        for _ in 0..100 {
            let begin = Instant::now();
            app.type_text("x");
            let _ = app.h.pixels(2.0);
            whole.push(begin.elapsed());
        }
        assert_eq!(parts(&app).1, full + 400);
        println!(
            "{what}, a letter with layout and drawing: {}",
            numbers(&mut work)
        );
        println!(
            "{what}, up to the finished picture: {}",
            numbers(&mut whole)
        );
        println!("{what}: {before:.0} MB before, {after:.0} MB after 300 letters");
    }
}

/// The app in a real window that does nothing: on an empty folder, and with 2,000 requests.
#[test]
#[ignore = "measures"]
#[cfg(target_os = "macos")]
fn memory_of_the_window() {
    let empty = tempfile::tempdir().unwrap();
    let full = with_collection().quit();
    for (what, folder) in [("an empty folder", &empty), ("2,000 requests", &full)] {
        let mut window = Command::new(probe())
            .env(DATA_DIR_VAR, folder.path())
            .env("PROBE_DO", "still")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut seen = Vec::new();
        for _ in 0..3 {
            std::thread::sleep(Duration::from_secs(2));
            assert!(window.try_wait().unwrap().is_none(), "the window is there");
            seen.push(memory_of(window.id()).0);
        }
        window.kill().unwrap();
        window.wait().unwrap();
        println!("a window with {what}: {seen:.0?} MB after 2, 4 and 6 seconds");
    }
}
