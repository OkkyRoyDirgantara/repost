//! The real app as a process of its own, in a real window: killed while someone types,
//! ended in every way that macOS knows, started on data that cannot be used, and started on
//! a lot of data.
//!
//! `examples/shell_probe` is the whole app with a driver inside that posts keys to the queue
//! of its own process. It takes no keyboard focus and no key of the person at the computer.
//! Run the whole package (`cargo test -p api-app`) so that cargo builds the example first.
//!
//! - `API_APP_SKIP_WINDOW_TESTS`: for a machine without a logged-in desktop.
//! - `API_APP_KILLS=200`: so many kills instead of the few of a normal run.
//! - `API_APP_PROBE=<file>`: this build of the example, for example one made with `--release`.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use api_app::startup::DATA_DIR_VAR;
use common::big_folder;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner())
}

fn skipped(what: &str) -> bool {
    let skip = std::env::var_os("API_APP_SKIP_WINDOW_TESTS").is_some();
    if skip {
        eprintln!("skipped: API_APP_SKIP_WINDOW_TESTS is set, {what} was not checked");
    }
    skip
}

fn probe_binary() -> PathBuf {
    if let Some(named) = std::env::var_os("API_APP_PROBE") {
        return PathBuf::from(named);
    }
    let test = std::env::current_exe().expect("path of the test binary");
    test.ancestors()
        .map(|folder| folder.join("examples").join("shell_probe"))
        .find(|candidate| candidate.is_file())
        .expect("the example `shell_probe` is not built: run the whole package")
}

/// Microseconds since 1970, as the probe prints them.
fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros()
}

/// A running app and what it prints.
struct Run {
    child: Child,
    lines: Receiver<String>,
    heard: Vec<String>,
    started: Instant,
}

impl Run {
    fn start(dir: &Path, settings: &[(&str, &str)]) -> Self {
        let mut child = Command::new(probe_binary())
            .env(DATA_DIR_VAR, dir)
            .envs(settings.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the probe starts");
        let started = Instant::now();
        let out = child.stdout.take().unwrap();
        let (say, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if say.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            lines,
            heard: Vec::new(),
            started,
        }
    }

    /// Waits for a line that starts like this. `None` when the process ended without it.
    fn hear(&mut self, start: &str) -> Option<String> {
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            match self
                .lines
                .recv_timeout(limit.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    self.heard.push(line.clone());
                    if line.starts_with("FAIL") {
                        panic!("{line}\n{:#?}", self.heard);
                    }
                    if line.starts_with(start) {
                        return Some(line);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => {
                    let _ = self.child.kill();
                    panic!("{start} never came: {:#?}", self.heard);
                }
            }
        }
    }

    /// The tabs of the last run, once they are on the screen: in front, changed, address.
    fn back(&mut self) -> Vec<(bool, bool, String)> {
        assert!(self.hear("BACK ").is_some(), "{:#?}", self.heard);
        let tabs = self.heard.iter().filter_map(|line| {
            let mut parts = line.strip_prefix("TAB ")?.splitn(3, ' ');
            let front = parts.next()? == "true";
            let dirty = parts.next()? == "true";
            Some((front, dirty, parts.next()?.to_owned()))
        });
        tabs.collect()
    }

    /// SIGKILL: the process gets no chance to write anything. Returns when that was.
    fn kill(&mut self) -> u128 {
        let at = now();
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        at
    }

    /// Waits for the end, at most 20 s. Returns the exit code.
    fn end(&mut self) -> Option<i32> {
        let limit = Instant::now() + Duration::from_secs(20);
        while Instant::now() < limit {
            if let Some(status) = self.child.try_wait().unwrap() {
                while let Ok(line) = self.lines.recv_timeout(Duration::from_millis(200)) {
                    self.heard.push(line);
                }
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = self.child.kill();
        panic!("the app did not end: {:#?}", self.heard);
    }

    /// The letters that were typed and when, in the order of the keys.
    fn typed(&mut self) -> Vec<(char, u128)> {
        while let Ok(line) = self.lines.recv_timeout(Duration::from_millis(200)) {
            self.heard.push(line);
        }
        let typed = self.heard.iter().filter_map(|line| {
            let (letter, at) = line.strip_prefix("TYPED ")?.split_once(' ')?;
            Some((letter.chars().next()?, at.parse().ok()?))
        });
        typed.collect()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Numbers that look random (xorshift).
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides.max(1)
    }
}

/// A request that is saved in a collection, open in the only tab.
fn with_a_saved_request(dir: &Path) {
    let Ok(api_store::Start::First(running)) = api_store::start(dir) else {
        panic!("the store of the test did not start");
    };
    let workspace = running.startup.workspace_id.clone();
    let store = &running.store;
    let shop = store.create_collection(&workspace, "Shop").wait().unwrap();
    let place = api_store::Place::in_collection(shop.id);
    let orders = store.create_request(place, "Orders").wait().unwrap();
    let mut tab = api_store::NewTab::new(&workspace, api_store::TabKind::Request);
    tab.target_id = Some(orders.id);
    store.open_tab(tab).wait().unwrap();
    running.store.shutdown().unwrap();
}

#[test]
fn a_kill_at_any_moment_costs_at_most_two_seconds_of_typing() {
    if skipped("the kill of the real app") {
        return;
    }
    let _guard = alone();
    let kills: u64 = std::env::var("API_APP_KILLS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(4);
    let seed = std::env::var("API_APP_SEED")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(now() as u64 | 1);
    let mut dice = Dice(seed);
    let dir = tempfile::tempdir().unwrap();
    with_a_saved_request(dir.path());
    // The address of every tab, as far as it must be there. The first tab is the saved request.
    let mut known: Vec<String> = vec![String::new()];
    let mut front = 0;
    // The letters of the last round: which tab, how long its text was before, and when.
    let mut last: (usize, usize, Vec<u128>, u128) = (0, 0, Vec::new(), now());
    let mut losses: Vec<f64> = Vec::new();
    let mut letters = 0;
    let mut starts: Vec<u64> = Vec::new();
    let mut early = false;
    let mut early_kills = 0;
    for round in 0..=kills {
        // One time in ten the app dies during its start. Never twice in a row: after two such
        // starts the tabs are held back on purpose.
        early = !early && round > 0 && round < kills && dice.roll(10) == 0;
        if early {
            let mut run = Run::start(dir.path(), &[("PROBE_DO", "still")]);
            std::thread::sleep(Duration::from_millis(dice.roll(150)));
            run.kill();
            early_kills += 1;
        }
        let new_tab = round < kills && dice.roll(6) == 0;
        let mut settings = vec![("PROBE_DO", if round < kills { "type" } else { "still" })];
        if new_tab {
            settings.push(("PROBE_NEW_TAB", "1"));
        }
        let mut run = Run::start(dir.path(), &settings);
        let shown = run.back();
        let drawn = run.heard.iter().find_map(|l| l.strip_prefix("DRAWN "));
        starts.push(drawn.unwrap().parse().unwrap());

        // What came back after the last kill.
        let (tab, before, times, killed) = &last;
        if shown.len() + 1 == known.len() && *tab == shown.len() {
            // The new tab of the last round was not on the disk yet.
            known.pop();
            front = known.len() - 1;
            if let Some(first) = times.first() {
                losses.push((killed - first) as f64 / 1e6);
            }
        } else {
            assert_eq!(shown.len(), known.len(), "round {round}, seed {seed}");
            for (at, (is_front, dirty, url)) in shown.iter().enumerate() {
                assert_eq!(
                    *is_front,
                    at == front,
                    "round {round}, tab {at}, seed {seed}"
                );
                // A page that is not on the screen is not loaded yet.
                if url == "?" {
                    continue;
                }
                assert!(
                    known[at].starts_with(url.as_str()),
                    "round {round}, tab {at}, seed {seed}: {url:?} is not the start of {:?}",
                    known[at]
                );
                assert_eq!(*dirty, !url.is_empty(), "round {round}, tab {at}");
                if at != *tab {
                    assert_eq!(url, &known[at], "round {round}: tab {at} was not touched");
                    continue;
                }
                assert!(url.len() >= *before, "round {round}: {url:?} lost old text");
                if let Some(first_lost) = times.get(url.len() - before) {
                    losses.push((killed - first_lost) as f64 / 1e6);
                } else {
                    losses.push(0.0);
                }
                known[at].truncate(url.len());
            }
        }
        let worst = losses.iter().copied().fold(0.0, f64::max);
        assert!(
            worst <= 2.0,
            "round {round}, seed {seed}: {worst} s are lost"
        );
        if round == kills {
            run.kill();
            break;
        }

        if new_tab {
            run.hear("NEW");
            known.push(String::new());
            front = known.len() - 1;
        }
        run.hear("TYPED ");
        std::thread::sleep(Duration::from_millis(dice.roll(3_500)));
        let killed = run.kill();
        let before = known[front].len();
        let mut times = Vec::new();
        for (letter, at) in run.typed() {
            known[front].push(letter);
            times.push(at);
        }
        letters += times.len();
        last = (front, before, times, killed);
    }
    losses.sort_by(f64::total_cmp);
    starts.sort_unstable();
    println!(
        "KILLS {kills} and {early_kills} during the start, {letters} letters, {} tabs: the \
         oldest lost letter was {:.0} ms old at the median, {:.0} ms at 95 %, {:.0} ms at \
         worst. First frame after {} ms at the median, {} ms at worst. Seed {seed}",
        known.len(),
        losses[losses.len() / 2] * 1e3,
        losses[losses.len() * 95 / 100] * 1e3,
        losses.last().unwrap() * 1e3,
        starts[starts.len() / 2],
        starts.last().unwrap(),
    );
}

#[test]
fn every_way_to_quit_keeps_the_last_letter() {
    if skipped("the ways to quit") {
        return;
    }
    let _guard = alone();
    let dir = tempfile::tempdir().unwrap();
    with_a_saved_request(dir.path());
    let mut text = String::new();
    for how in [
        "keys",
        "menu",
        "close",
        "dock",
        "logout",
        "terminate",
        "terminate+logout",
        "logout+terminate",
    ] {
        let what = format!("quit:{how}");
        let mut run = Run::start(dir.path(), &[("PROBE_DO", &what)]);
        assert_eq!(
            run.back(),
            [(true, !text.is_empty(), text.clone())],
            "{how}"
        );
        run.hear("QUIT ").unwrap();
        let asked = Instant::now();
        let code = run.end();
        let took = asked.elapsed();
        assert_eq!(code, Some(0), "{how}: {:#?}", run.heard);
        assert!(took < Duration::from_secs(2), "{how} took {took:?}");
        println!(
            "quit by {how}: the process was gone after {} ms",
            took.as_millis()
        );
        text.extend(run.typed().into_iter().map(|(letter, _)| letter));
    }
    let mut run = Run::start(dir.path(), &[("PROBE_DO", "still")]);
    assert_eq!(run.back(), [(true, true, text)]);
}

#[test]
fn a_quit_with_storage_that_never_answers_asks_and_then_ends() {
    if skipped("the quit with storage that hangs") {
        return;
    }
    let _guard = alone();
    let dir = tempfile::tempdir().unwrap();
    with_a_saved_request(dir.path());
    let mut run = Run::start(dir.path(), &[("PROBE_DO", "stuck")]);
    let asked = run.hear("ASKED ").unwrap();
    let waited: u64 = asked["ASKED ".len()..].parse().unwrap();
    assert!((4_900..7_000).contains(&waited), "asked after {waited} ms");
    run.hear("QUIT ").unwrap();
    let start = Instant::now();
    assert_eq!(run.end(), Some(0), "{:#?}", run.heard);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
    println!(
        "storage hangs: asked after {waited} ms, gone {} ms after the answer",
        took.as_millis()
    );
}

#[test]
fn a_second_copy_leaves_at_once_and_the_first_goes_on() {
    if skipped("the second copy") {
        return;
    }
    let _guard = alone();
    let dir = tempfile::tempdir().unwrap();
    with_a_saved_request(dir.path());
    let mut first = Run::start(dir.path(), &[("PROBE_DO", "still")]);
    first.back();
    let mut worst = Duration::ZERO;
    for _ in 0..5 {
        let start = Instant::now();
        let output = Command::new(probe_binary())
            .env(DATA_DIR_VAR, dir.path())
            .output()
            .unwrap();
        worst = worst.max(start.elapsed());
        let printed = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(0), "{printed}");
        assert!(!printed.contains("DRAWN"), "a window opened: {printed}");
    }
    println!(
        "a second copy was gone after {} ms at worst",
        worst.as_millis()
    );
    assert!(worst < Duration::from_secs(1), "{worst:?}");
    assert!(
        first.child.try_wait().unwrap().is_none(),
        "the first copy ended"
    );
}

/// Everything in the folder, to show that a start changed nothing.
fn contents(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().unwrap().is_file() && name != "app.lock" {
            let mut bytes = Vec::new();
            std::fs::File::open(entry.path())
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            found.push((name, bytes));
        }
    }
    found.sort();
    found
}

/// Starts on a folder whose data cannot be used. The app ends with the reason, before any
/// window, and leaves every file as it was.
fn refuses(dir: &Path, reason: &str) {
    let before = contents(dir);
    let output = Command::new(probe_binary())
        .env(DATA_DIR_VAR, dir)
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(output.status.code(), Some(1), "{printed}");
    assert!(printed.contains(reason), "{reason:?} is not in {printed}");
    assert!(!printed.contains("DRAWN"), "a window opened: {printed}");
    assert!(
        !printed.contains(&*dir.to_string_lossy()),
        "the path is told: {printed}"
    );
    assert!(before == contents(dir), "the files changed: {reason}");
}

#[test]
fn data_that_cannot_be_used_ends_the_start_with_a_reason_and_is_left_alone() {
    if skipped("the start on data that cannot be used") {
        return;
    }
    let _guard = alone();
    let folder = |sql: &str| {
        let dir = tempfile::tempdir().unwrap();
        with_a_saved_request(dir.path());
        let conn = api_store::db::open(dir.path()).unwrap();
        conn.execute_batch(sql).unwrap();
        drop(conn);
        dir
    };
    // Written by a version that is newer than this one.
    let newer = folder("PRAGMA user_version = 99; PRAGMA wal_checkpoint(TRUNCATE)");
    refuses(newer.path(), "The data was written by a newer version");

    // No database at all.
    let garbage = tempfile::tempdir().unwrap();
    std::fs::write(
        garbage.path().join("data.db"),
        b"not a database ".repeat(500),
    )
    .unwrap();
    refuses(garbage.path(), "The data file is damaged");

    // A database with its first page overwritten.
    let broken = folder("PRAGMA wal_checkpoint(TRUNCATE)");
    let file = broken.path().join("data.db");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[100..4_096].fill(0xA5);
    std::fs::write(&file, &bytes).unwrap();
    refuses(broken.path(), "The data file is damaged");

    // The database of another program.
    let foreign = tempfile::tempdir().unwrap();
    {
        let conn = api_store::db::open_with(foreign.path(), &[]).unwrap();
        conn.execute_batch("PRAGMA journal_mode = DELETE; CREATE TABLE notes(text)")
            .unwrap();
    }
    refuses(foreign.path(), "belongs to another program");
}

/// The processor time that the process has used, in seconds, and its memory in megabytes.
fn cost(run: &Run) -> (f64, f64) {
    let output = Command::new("ps")
        .args(["-o", "time=,rss=", "-p", &run.child.id().to_string()])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut parts = text.split_whitespace();
    // minutes:seconds.hundredths
    let time = parts.next().expect("the time of the process");
    let seconds = time
        .split(':')
        .fold(0.0, |sum, part| sum * 60.0 + part.parse::<f64>().unwrap());
    let kilobytes: f64 = parts.next().unwrap().parse().unwrap();
    (seconds, kilobytes / 1024.0)
}

#[test]
fn a_start_with_two_thousand_requests_and_five_hundred_tabs_is_quick_and_then_quiet() {
    if skipped("the start with a lot of data") {
        return;
    }
    let _guard = alone();
    let dir = big_folder(2_000, 500);
    let mut first = Vec::new();
    for run in 0..3 {
        let mut run_ = Run::start(dir.path(), &[("PROBE_DO", "still")]);
        let tabs = run_.back();
        assert_eq!(tabs.len(), 500);
        let drawn = run_.heard.iter().find_map(|l| l.strip_prefix("DRAWN "));
        let drawn: u64 = drawn.unwrap().parse().unwrap();
        first.push(drawn);
        if run == 2 {
            // The start is over: from here on nothing should happen by itself.
            std::thread::sleep(Duration::from_secs(1));
            let (before, _) = cost(&run_);
            let from = Instant::now();
            std::thread::sleep(Duration::from_secs(4));
            let (after, memory) = cost(&run_);
            let share = (after - before) / from.elapsed().as_secs_f64() * 100.0;
            println!(
                "BIG START first frame after {first:?} ms, {memory:.0} MB, {share:.1} % of one \
                 processor while idle, tabs back after {} ms",
                run_.started.elapsed().as_millis() - 5_000
            );
            assert!(share < 5.0, "{share} % while nothing happens");
            assert!(memory < 700.0, "{memory} MB");
        }
        run_.kill();
    }
    // Far above what a quiet machine needs, so that a busy one passes as well.
    assert!(first.iter().all(|ms| *ms < 3_000), "{first:?}");
}
