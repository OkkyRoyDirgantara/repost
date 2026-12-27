//! The real program with pages that try every way out that we know of. It shows no window here,
//! and tells what is in it. macOS only, like the program.
//!
//! `hostile.html` holds the attempts, each with an address of its own. With nothing to protect
//! it, 41 of them reach the server (`docs/spike-results.md`, U6), so silence means something.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use api_script_proto::page::{MOST_HTML, Page, Place};
use api_script_proto::{Kind, read_frame, write_frame};
use api_scripts::html_window::{HtmlWindows, WindowEvent};
use api_scripts::process::{self, Helper};
use serde_json::Value;

fn program() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_web-host"))
}

struct Window(Helper);

impl Window {
    fn open() -> Self {
        Self(process::start_window(program()).unwrap())
    }

    fn send(&mut self, page: &Page, html: &[u8]) -> Result<(), std::io::Error> {
        let input = self.0.stdin.as_mut().unwrap();
        for piece in html.chunks(64 << 10) {
            write_frame(input, Kind::BodyChunk, piece)?;
        }
        write_frame(input, Kind::ShowPage, &serde_json::to_vec(page).unwrap())
    }

    fn show(&mut self, page: &Page, html: &str) {
        self.send(page, html.as_bytes()).unwrap();
        assert_eq!(self.read().0, Kind::PageShown);
    }

    fn read(&mut self) -> (Kind, Vec<u8>) {
        let frame = read_frame(self.0.stdout.as_mut().unwrap(), |_| 1 << 20).unwrap();
        (frame.kind, frame.payload)
    }

    /// Clicks everything, waits, and tells what is there.
    fn look(&mut self) -> Value {
        write_frame(self.0.stdin.as_mut().unwrap(), Kind::Probe, &[]).unwrap();
        let (kind, report) = self.read();
        assert_eq!(kind, Kind::ProbeReport);
        serde_json::from_slice(&report).unwrap()
    }

    /// The exit code after the end of its input.
    fn end(mut self) -> Option<i32> {
        drop(self.0.stdin.take());
        self.0.wait().unwrap().code()
    }
}

fn visual() -> Page {
    Page {
        scripts: true,
        ..Page::default()
    }
}

/// Counts everybody who knocks, and answers like a web server.
struct Trap {
    port: u16,
    bare: u16,
    udp: UdpSocket,
    seen: Arc<Mutex<Vec<String>>>,
    folder: PathBuf,
}

impl Trap {
    fn new() -> Self {
        let (web, bare) = (listen(), listen());
        let (port, bare_port) = (port_of(&web), port_of(&bare));
        let seen = Arc::<Mutex<Vec<String>>>::default();
        for listener in [web, bare] {
            let seen = Arc::clone(&seen);
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    seen.lock().unwrap().push(first_line(stream));
                }
            });
        }
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        udp.set_nonblocking(true).unwrap();
        let folder = std::env::temp_dir().join(format!("web-host-test-{}", api_scripts::uuid()));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("canary.txt"), "CANARY of the user").unwrap();
        Self {
            port,
            bare: bare_port,
            udp,
            seen,
            folder,
        }
    }

    fn page(&self) -> String {
        include_str!("hostile.html")
            .replace("{PORT}", &self.port.to_string())
            .replace("{ONLY}", &self.bare.to_string())
            .replace("{UDP}", &self.udp.local_addr().unwrap().port().to_string())
            .replace("{CANARY}", self.folder.join("canary.txt").to_str().unwrap())
            .replace("{RUN}", &api_scripts::uuid()[..8])
    }

    fn caught(&self) -> (Vec<String>, usize) {
        let mut packets = 0;
        let mut buffer = [0; 2048];
        loop {
            match self.udp.recv(&mut buffer) {
                Ok(_) => packets += 1,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => panic!("{error}"),
            }
        }
        (self.seen.lock().unwrap().clone(), packets)
    }

    /// Nobody came, and the trap works.
    fn assert_silent(&self) {
        assert_eq!(self.caught(), (Vec::new(), 0));
        for port in [self.port, self.bare] {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            stream.write_all(b"GET /control HTTP/1.1\r\n\r\n").unwrap();
            stream.read_to_end(&mut Vec::new()).unwrap();
        }
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sender
            .send_to(b"x", self.udp.local_addr().unwrap())
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let control = "GET /control HTTP/1.1".to_owned();
        assert_eq!(self.caught(), (vec![control.clone(), control], 1));
    }
}

impl Drop for Trap {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn listen() -> TcpListener {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap()
}

fn port_of(listener: &TcpListener) -> u16 {
    listener.local_addr().unwrap().port()
}

/// A connection without a request counts too.
fn first_line(mut stream: TcpStream) -> String {
    stream
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    let mut buffer = [0; 4096];
    let n = stream.read(&mut buffer).unwrap_or(0);
    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let text = String::from_utf8_lossy(&buffer[..n]).into_owned();
    text.lines().next().unwrap_or("(no request)").to_owned()
}

#[test]
fn nothing_of_a_preview_gets_out() {
    let trap = Trap::new();
    let mut window = Window::open();
    window.show(&Page::default(), &trap.page());
    let mut report = window.look();
    // A busy computer needs a moment for the picture that is in the page itself.
    for _ in 0..30 {
        if report["page"]["images"] != serde_json::json!([]) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        report = window.look();
    }
    trap.assert_silent();

    let page = &report["page"];
    // No script ran, by itself or by a click.
    assert_eq!(page["results"], Value::Null, "{report}");
    assert_eq!(page["title"], "plain");
    assert_eq!(page["rtc"], "undefined");
    assert_eq!(page["href"], "html-page://page/");
    // What needs nothing from outside is there.
    assert!(
        page["text"]
            .as_str()
            .unwrap()
            .contains("Hello from the page")
    );
    assert_eq!(page["images"], serde_json::json!(["inline"]));
    assert!(report["refused"].as_u64().unwrap() > 0, "{report}");
    assert!(!report.to_string().contains("CANARY"));
}

#[test]
fn nothing_of_a_visualization_gets_out() {
    let trap = Trap::new();
    let mut window = Window::open();
    window.show(&visual(), &trap.page());
    let report = window.look();
    trap.assert_silent();

    let page = &report["page"];
    let results: Value = serde_json::from_str(page["results"].as_str().unwrap()).unwrap();
    // The scripts ran, and the drawing worked.
    assert_eq!(results["chart"], "ran", "{results}");
    for (name, result) in results.as_object().unwrap() {
        let result = result.as_str().unwrap();
        assert_ne!(result, "MADE", "{name}");
        let is_attempt = name.starts_with("fetch") || name == "import" || name == "font";
        assert!(
            !is_attempt || !result.starts_with("done"),
            "{name}: {result}"
        );
    }
    assert_eq!(page["rtc"], "undefined");
    assert_eq!(page["href"], "html-page://page/");
    assert!(report["refused"].as_u64().unwrap() > 0, "{report}");
    assert!(!report.to_string().contains("CANARY"));
}

/// Asking for a name already tells something. macOS writes down who asks, but not what.
#[test]
#[ignore = "reads the log of the system, which takes long"]
fn asks_for_no_names() {
    let trap = Trap::new();
    for page in [Page::default(), visual()] {
        let start = Instant::now();
        let mut window = Window::open();
        window.show(&page, &trap.page());
        window.look();
        let who = format!("pid: {}", window.0.id());
        let last = format!("{}s", start.elapsed().as_secs() + 3);
        let filter = format!(
            "process == \"mDNSResponder\" AND (eventMessage CONTAINS \"getaddrinfo start\" OR \
             eventMessage CONTAINS \"DNSServiceQueryRecord START\" OR eventMessage CONTAINS \
             \"Query start\") AND eventMessage CONTAINS \"{who}\""
        );
        let log = Command::new("/usr/bin/log")
            .args([
                "show", "--last", &last, "--info", "--debug", "--style", "compact",
            ])
            .args(["--predicate", &filter])
            .output()
            .unwrap();
        assert!(log.status.success());
        let asked = String::from_utf8_lossy(&log.stdout)
            .matches("pid: ")
            .count();
        assert_eq!(asked, 0);
    }
}

#[test]
fn data_reaches_only_the_scripts_of_a_visualization() {
    let mut window = Window::open();
    let html = "<p>none</p><script>pm.getData((error, data) => { \
        document.querySelector('p').textContent = error + ' ' + data.name; })</script>";
    let mut page = visual();
    page.data = Some(r#"{"name":"</script><b>x"}"#.into());
    page.title = "Orders".into();
    window.show(&page, html);
    let report = window.look();
    assert_eq!(
        report["page"]["text"], "undefined </script><b>x",
        "{report}"
    );
    assert_eq!(report["window"], "Visualization: Orders");

    // The next page in the same window has no data, and nothing of the last one.
    window.show(
        &visual(),
        "<p></p><script>document.querySelector('p').textContent = typeof pm</script>",
    );
    assert_eq!(window.look()["page"]["text"], "undefined");
    page.scripts = false;
    window.show(&page, html);
    assert_eq!(window.look()["page"]["text"], "none");
    assert_eq!(window.end(), Some(0));
}

#[test]
fn text_is_read_with_the_character_set_of_the_response() {
    let mut window = Window::open();
    let page = |charset: Option<&str>| Page {
        charset: charset.map(str::to_owned),
        ..Page::default()
    };
    for (charset, bytes) in [
        (Some("iso-8859-1"), b"<p>caf\xe9".as_slice()),
        (Some("utf-8"), "<p>caf\u{e9}".as_bytes()),
        (None, "<meta charset=utf-8><p>caf\u{e9}".as_bytes()),
    ] {
        window.send(&page(charset), bytes).unwrap();
        assert_eq!(window.read().0, Kind::PageShown);
        assert_eq!(window.look()["page"]["text"], "caf\u{e9}", "{charset:?}");
    }
}

/// WebKit does not stop such a script before the process ends, so the application needs to know.
#[test]
fn a_page_that_never_ends_is_reported() {
    let mut window = Window::open();
    window.show(&visual(), "<p>busy</p><script>while (true);</script>");
    std::thread::sleep(Duration::from_millis(500));
    window.send(&Page::default(), b"<p>next</p>").unwrap();
    let (kind, place) = window.read();
    assert_eq!(kind, Kind::PageStuck);
    let place: Place = serde_json::from_slice(&place).unwrap();
    assert!(place.width >= 900.0 && place.height >= 640.0, "{place:?}");
    assert_eq!(window.end(), Some(0));

    // The new window stands where the old one was, but never where nobody can reach it.
    let mut next = Window::open();
    let page = Page {
        place: Some(Place {
            x: 1e9,
            y: f64::MIN,
            width: -5.0,
            height: 1e300,
        }),
        ..Page::default()
    };
    next.show(&page, "<p>next</p>");
    assert_eq!(next.look()["page"]["text"], "next");
}

#[test]
fn the_application_replaces_a_window_that_is_stuck() {
    let windows = HtmlWindows::with_program(program().to_owned());
    let endless = b"<script>while (true);</script>".to_vec();
    let (window, mut events) = windows.open(visual(), endless);
    assert!(matches!(next(&mut events), Some(WindowEvent::Shown)));
    std::thread::sleep(Duration::from_millis(500));
    window.show(Page::default(), b"<p>next".to_vec());
    assert!(matches!(next(&mut events), Some(WindowEvent::Shown)));
}

#[test]
fn a_page_that_is_too_large_ends_the_window() {
    let mut window = Window::open();
    let text = "x".repeat(MOST_HTML - 3);
    window.show(&Page::default(), &format!("<p>{text}"));
    // It stops reading in the middle, so the pipe may break first.
    let _ = window.send(&Page::default(), &vec![b'x'; MOST_HTML + 1]);
    assert_eq!(window.0.wait().unwrap().code(), Some(64));
}

/// The rules for WebKit go over a file. It is gone when the window is ready.
#[test]
fn leaves_no_file_behind() {
    let window = Window::open();
    let folder = std::env::temp_dir().join(format!("web-host-{}", window.0.id()));
    assert!(!folder.exists());
}

fn next(events: &mut futures_channel::mpsc::UnboundedReceiver<WindowEvent>) -> Option<WindowEvent> {
    let limit = Instant::now() + Duration::from_secs(20);
    loop {
        match events.try_recv() {
            Ok(event) => return Some(event),
            Err(error) if error.is_closed() => return None,
            Err(_) => assert!(Instant::now() < limit, "nothing happened"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_application_opens_changes_and_closes_a_window() {
    let windows = HtmlWindows::with_program(program().to_owned());
    let (window, mut events) = windows.open(Page::default(), b"<p>one".to_vec());
    assert!(matches!(next(&mut events), Some(WindowEvent::Shown)));
    window.show(visual(), b"<p>two".to_vec());
    window.to_front();
    assert!(matches!(next(&mut events), Some(WindowEvent::Shown)));
    drop(window);
    // The application closed it, so it hears nothing more.
    assert!(next(&mut events).is_none());
}

#[test]
fn a_program_that_is_not_ours_is_no_window() {
    let windows = HtmlWindows::with_program("/bin/cat".into());
    let (_window, mut events) = windows.open(Page::default(), Vec::new());
    let Some(WindowEvent::Failed(error)) = next(&mut events) else {
        panic!("a window without a lock");
    };
    assert_eq!(error.message, "The preview window could not open");
    assert!(next(&mut events).is_none());
}
