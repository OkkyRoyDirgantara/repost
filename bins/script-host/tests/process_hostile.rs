//! The process under bad conditions: many starts at the same time, and messages that are cut, too
//! long, of the wrong kind or in the wrong order. It never crashes and never stays behind.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;

use api_script_proto::handshake::EXIT_REFUSED;
use api_script_proto::{Kind, read_frame, write_frame};
use api_scripts::process::{self, Helper};
use lock_common::{HARMLESS, Raw, Target, is_running, open_files, program};
use std::io::{Read, Write};
use std::process::{Command, ExitStatus};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Both tests count what this process has open.
fn alone() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts from several threads, while other threads start programs in the usual way. Every start
/// is locked, and no pipe of one process ends up in another: each sees the end of its input.
#[test]
fn many_starts_at_the_same_time() {
    let _alone = alone();
    drop(process::start(program()).unwrap());
    let before = open_files();
    let init = br#"{"mode":"codegen","memoryLimit":268435456,"stackLimit":1048576}"#;
    let pids = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for i in 0..12 {
                    let mut helper = process::start(program()).unwrap();
                    pids.lock().unwrap().push(helper.id());
                    if i % 2 == 0 {
                        continue;
                    }
                    let (mut input, mut output) =
                        (helper.stdin.take().unwrap(), helper.stdout.take().unwrap());
                    write_frame(&mut input, Kind::Init, init).unwrap();
                    let ready = read_frame(&mut output, |_| 1 << 20).unwrap();
                    assert_eq!(ready.kind, Kind::Ready);
                    drop(input);
                    let start = Instant::now();
                    assert!(helper.wait().unwrap().success());
                    assert!(start.elapsed() < Duration::from_secs(5));
                }
            });
        }
        for _ in 0..2 {
            scope.spawn(|| {
                for _ in 0..40 {
                    assert!(Command::new(HARMLESS).output().unwrap().status.success());
                }
            });
        }
    });
    // Windows itself opens something now and then. One for each start would be 96.
    let more = open_files().saturating_sub(before);
    let is_fine = if cfg!(windows) { more < 9 } else { more == 0 };
    assert!(is_fine, "{more} are left");
    let pids = pids.into_inner().unwrap();
    assert_eq!(pids.len(), 96);
    assert!(!pids.into_iter().any(is_running));
}

/// xorshift: the same numbers in every run, unless `FUZZ_SEED` is set.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }

    fn pick<'a, T: ?Sized>(&mut self, list: &[&'a T]) -> &'a T {
        list[self.below(list.len())]
    }
}

const KINDS: [Kind; 18] = [
    Kind::Init,
    Kind::RawEvent,
    Kind::Execute,
    Kind::BodyChunk,
    Kind::Reply,
    Kind::Tool,
    Kind::Hello,
    Kind::Probe,
    Kind::Ready,
    Kind::Event,
    Kind::Fault,
    Kind::ToolResult,
    Kind::Notice,
    Kind::Console,
    Kind::Locked,
    Kind::Refused,
    Kind::ProbeReport,
    Kind::Secret,
];

const PAYLOADS: [&str; 22] = [
    "",
    "{}",
    "[]",
    "null",
    "0",
    "\"MARKER\"",
    "{\"id\":1,\"name\":\"convert\",\"args\":[\"curl/cURL\",{\"url\":\"http://a/MARKER\"},{}]}",
    "{\"id\":1,\"name\":\"convert\",\"args\":[\"MARKER\",null,null]}",
    "{\"id\":1,\"name\":\"list\",\"args\":[]}",
    "{\"id\":{},\"name\":\"constructor\",\"args\":[\"MARKER\"]}",
    "{\"id\":1,\"name\":\"__proto__\",\"args\":{}}",
    "{\"id\":\"x\",\"event\":{\"listen\":\"test\",\"script\":{\"exec\":[\"throw 'MARKER'\"]}},\"context\":{},\"options\":{},\"timeoutMs\":200}",
    "{\"id\":\"x\",\"timeoutMs\":18446744073709551615}",
    "{\"id\":\"x\",\"event\":{\"listen\":\"test\",\"script\":{\"exec\":[\"while(true){}\"]}},\"context\":{},\"options\":{},\"timeoutMs\":0}",
    "{\"event\":\"execution.response.x\",\"args\":[\"MARKER\"],\"hasBody\":true}",
    "{\"event\":\"\",\"args\":7}",
    "[[\"1\",\"2\"],\"execute\",\"MARKER\"]",
    "[\"execute\",{},{}]",
    "[[\"0\"]]",
    "[[[[[[[[[[[[[[[[[[[[",
    "\u{0}\u{0}MARKER",
    "{\"mode\":\"sandbox\",\"memoryLimit\":\"MARKER\"}",
];

fn payload(random: &mut Random) -> Vec<u8> {
    match random.below(12) {
        0 => (0..random.below(300))
            .map(|_| random.next() as u8)
            .collect(),
        1 => vec![b'['; 100_000],
        2 => vec![b'x'; 300_000],
        3 => {
            // One byte changed.
            let mut bytes = random.pick(&PAYLOADS).as_bytes().to_vec();
            if !bytes.is_empty() {
                let at = random.below(bytes.len());
                bytes[at] = random.next() as u8;
            }
            bytes
        }
        _ => random.pick(&PAYLOADS).as_bytes().to_vec(),
    }
}

/// The program with nobody between it and the messages.
enum Alone {
    /// Started by hand, so it still waits for the first message.
    Raw(Raw),
    /// On Windows the program refuses to work when the application has not started it.
    Locked(Helper),
}

impl Alone {
    fn try_wait(&mut self) -> Option<ExitStatus> {
        match self {
            Self::Raw(raw) => raw.0.try_wait().unwrap(),
            Self::Locked(helper) => helper.try_wait().unwrap(),
        }
    }

    fn errors(&mut self) -> String {
        match self {
            Self::Raw(raw) => {
                let mut errors = String::new();
                raw.0
                    .stderr
                    .as_mut()
                    .unwrap()
                    .read_to_string(&mut errors)
                    .unwrap();
                errors
            }
            Self::Locked(helper) => helper.stderr.take().unwrap().text(),
        }
    }
}

/// One process: messages up to a random point, then the end of the input. Returns what happened.
fn one_life(random: &mut Random) -> String {
    let target = Target::new();
    let mut story = String::new();
    let mut send = |mut input: &mut dyn Write, kind: Kind, payload: &[u8]| {
        story.push_str(&format!(
            "{kind:?} {:.80?}\n",
            String::from_utf8_lossy(payload)
        ));
        // It may already have ended.
        let _ = write_frame(&mut input, kind, payload);
    };
    let phase = random.below(5);
    let (mut process, mut input, mut output): (_, Box<dyn Write>, Box<dyn Read + Send>);
    if cfg!(windows) && phase > 0 {
        let mut helper = process::start(program()).unwrap();
        input = Box::new(helper.stdin.take().unwrap());
        output = Box::new(helper.stdout.take().unwrap());
        process = Alone::Locked(helper);
    } else {
        let mut raw = Raw::start(Command::new(program()));
        input = Box::new(raw.0.stdin.take().unwrap());
        output = Box::new(raw.0.stdout.take().unwrap());
        process = Alone::Raw(raw);
        if phase > 0 {
            send(&mut input, Kind::Hello, &target.hello());
        }
    }
    if phase > 1 {
        let mode = random.pick(&["sandbox", "codegen"]);
        let init = format!(
            "{{\"mode\":\"{mode}\",\"memoryLimit\":{},\"stackLimit\":1048576,\"initialize\":{{}}}}",
            134_217_728
        );
        send(&mut input, Kind::Init, init.as_bytes());
    }
    let reader = std::thread::spawn(move || {
        while let Ok(frame) = read_frame(&mut output, |_| 64 << 20) {
            drop(frame);
        }
    });
    for _ in 0..random.below(8) {
        let kind = KINDS[random.below(KINDS.len())];
        send(&mut input, kind, &payload(random));
    }
    // The last message is cut, or no message at all.
    let end: Vec<u8> = match random.below(6) {
        0 => vec![9, 0, 0],
        1 => vec![9, 0, 0, 0, 1, b'{'],
        2 => vec![255, 255, 255, 255, 1],
        3 => (0..random.below(40)).map(|_| random.next() as u8).collect(),
        _ => Vec::new(),
    };
    story.push_str(&format!("end {end:?}\n"));
    let _ = input.write_all(&end);
    drop(input);

    let start = Instant::now();
    let status = loop {
        match process.try_wait() {
            Some(status) => break status,
            None if start.elapsed() > Duration::from_secs(5) => panic!("it stays:\n{story}"),
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    };
    reader.join().unwrap();
    let errors = process.errors();
    assert!(!errors.contains("MARKER"), "{errors}\n{story}");
    assert!(!errors.contains("stopped at"), "a panic: {errors}\n{story}");
    // Only codes that the program knows. A crash would be a signal.
    let known = [0, 64, 65, 66, 67, EXIT_REFUSED];
    assert!(
        status.code().is_some_and(|code| known.contains(&code)),
        "{status}\n{errors}\n{story}"
    );
    if phase == 0 {
        assert_eq!(status.code(), Some(EXIT_REFUSED), "{story}");
    }
    format!("phase {phase}: {status}")
}

/// Runs for 3 seconds, or for `FUZZ_SECONDS`.
#[test]
fn wrong_messages_end_the_process() {
    let _alone = alone();
    let number = |name: &str| std::env::var(name).ok().and_then(|text| text.parse().ok());
    let mut random = Random(number("FUZZ_SEED").unwrap_or(0x5eed_1234_9876));
    let limit = Duration::from_secs(number("FUZZ_SECONDS").unwrap_or(3));
    let start = Instant::now();
    let mut ends = std::collections::BTreeMap::new();
    while start.elapsed() < limit {
        *ends.entry(one_life(&mut random)).or_insert(0) += 1;
    }
    println!("{ends:#?}");
    assert!(ends.values().sum::<u32>() > 10);
}
