//! Random hostile texts and random use of both widgets, checked against
//! simple models. A run takes a few seconds; `FUZZ_SECONDS=120` makes each
//! test search longer, and `FUZZ_SEED=n` starts at another place. A failure
//! names its seed, which repeats it alone.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod support;

use api_editor::code::{Command, Editor, Language as Mode, Look, Message};
use api_editor::text::rows::{RowCache, RowLayout, column_at_offset, offset_at_column};
use api_editor::text::{
    Body, BodyFormat, Cancel, Document, JobError, Matcher, MemoryWriter, Query, Source,
    ViewOptions, open, search,
};
use api_editor::view::{BigText, BigTextView, Copied, Event as ViewEvent, Style};
use api_ui_kit::tokens;
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::{Element, Event, Point, Size, Task, mouse};
use support::fixtures::Random;
use support::headless::{App, Headless, load_font};
use support::input;

/// Runs `check` with one seed after the other until the time is over.
fn for_seeds(mut check: impl FnMut(&mut Random)) {
    let number = |name| {
        std::env::var(name)
            .ok()
            .and_then(|v: String| v.parse().ok())
    };
    let limit = Duration::from_secs(number("FUZZ_SECONDS").unwrap_or(1));
    let first = number("FUZZ_SEED").unwrap_or(1);
    struct Report(u64);
    impl Drop for Report {
        fn drop(&mut self) {
            if std::thread::panicking() {
                eprintln!("FUZZ_SEED={}", self.0);
            }
        }
    }
    let start = Instant::now();
    let mut report = Report(first);
    loop {
        check(&mut Random::new(report.0));
        if start.elapsed() > limit {
            println!("{} seeds from {first}", report.0 - first + 1);
            return;
        }
        report.0 += 1;
    }
}

fn pick<'a, T: ?Sized>(r: &mut Random, all: &[&'a T]) -> &'a T {
    all[r.below(all.len() as u64) as usize]
}

/// Parts that are hard for text code: widths, joins, controls, invalid UTF-8.
const PARTS: &[&[u8]] = &[
    b"a",
    b"word ",
    b" ",
    b"\t",
    b"\n",
    b"\n\n",
    b"\r\n",
    b"\r",
    b"\"",
    b"\\",
    b"\\\"",
    b"{",
    b"}",
    b"[",
    b"]",
    b",",
    b":",
    b"<a>",
    b"</a>",
    b"<!--",
    b"-->",
    b"&amp;",
    b"{{v}}",
    b"0",
    b"\0",
    b"\x1b[31m",
    b"\x7f",
    b"\xff",
    b"\xc3",
    b"\xe2\x82",
    b"\xf0\x9f\x98",
    b"\x80",
    "é".as_bytes(),
    "e\u{301}".as_bytes(),
    "東京".as_bytes(),
    "🙂".as_bytes(),
    "👨‍👩‍👧".as_bytes(),
    "🇮🇩".as_bytes(),
    "\u{200b}".as_bytes(),
    "\u{202e}abc".as_bytes(),
    "שלום".as_bytes(),
    "مرحبا".as_bytes(),
    "\u{feff}".as_bytes(),
    "\u{2028}".as_bytes(),
    "\u{300}".as_bytes(),
    "ก็็็".as_bytes(),
    "\u{fffd}".as_bytes(),
    "\u{10ffff}".as_bytes(),
];

fn hostile(r: &mut Random) -> Vec<u8> {
    let mut out = Vec::new();
    // Mostly short; some longer than the chunks of long lines and the blocks
    // of the index.
    let size = match r.below(12) {
        0 => 0,
        1 => 60_000,
        2 => 300_000,
        3..=5 => 9_000,
        _ => 1 + r.below(400) as usize,
    };
    while out.len() < size {
        let part = pick(r, PARTS);
        let times = if r.below(40) == 0 {
            r.below(5_000)
        } else {
            r.below(4)
        };
        for _ in 0..times {
            out.extend_from_slice(part);
        }
    }
    out
}

/// JSON that is valid, with hostile strings and deep places.
fn json(r: &mut Random, depth: u32, out: &mut String) {
    let string = |r: &mut Random, out: &mut String| {
        let text: String = (0..r.below(6))
            .map(|_| {
                *pick(
                    r,
                    &[&'a', &'"', &'\\', &'\n', &'é', &'🙂', &'{', &'\u{1}', &'/'],
                )
            })
            .collect();
        out.push_str(
            &format!("{text:?}")
                .replace("\\u{1}", "\\u0001")
                .replace('\u{1}', ""),
        );
    };
    match r.below(if depth > 6 { 4 } else { 7 }) {
        0 => out.push_str("null"),
        1 => out.push_str("-12.50e+3"),
        2 => out.push_str("12345678901234567890123"),
        3 => string(r, out),
        4 | 5 => {
            out.push('[');
            for i in 0..r.below(5) {
                if i > 0 {
                    out.push_str(pick(r, &[",", " ,\n"]));
                }
                json(r, depth + 1, out);
            }
            out.push(']');
        }
        _ => {
            out.push('{');
            for i in 0..r.below(5) {
                if i > 0 {
                    out.push(',');
                }
                string(r, out);
                out.push_str(pick(r, &[":", " : "]));
                json(r, depth + 1, out);
            }
            out.push('}');
        }
    }
}

fn source(r: &mut Random, bytes: &[u8]) -> Source {
    if r.below(2) == 0 {
        return Source::from_bytes(bytes);
    }
    let mut writer = MemoryWriter::new();
    let part = 1 + r.below(70_000) as usize;
    bytes.chunks(part).for_each(|part| writer.push(part));
    writer.finish()
}

fn body(r: &mut Random) -> (Vec<u8>, Document) {
    let bytes = if r.below(3) == 0 {
        let mut text = String::new();
        json(r, 0, &mut text);
        text.into_bytes()
    } else {
        hostile(r)
    };
    let kind = pick(
        r,
        &[
            "application/json",
            "text/html",
            "application/xml",
            "text/plain",
            "",
            "text/javascript",
        ],
    );
    let body = Body::new(source(r, &bytes), Some(kind));
    let mut options = ViewOptions::new(std::env::temp_dir());
    options.indent = r.below(5) as _;
    let format = *pick(
        r,
        &[
            &BodyFormat::Raw,
            &BodyFormat::Json,
            &BodyFormat::Html,
            &BodyFormat::Xml,
            &BodyFormat::JavaScript,
            &BodyFormat::Hex,
            &BodyFormat::Base64,
        ],
    );
    let opened = open(&body, format, &options, &Cancel::new()).unwrap();
    (bytes, opened.document)
}

#[test]
fn lines_rows_and_columns_agree_with_a_simple_reading() {
    for_seeds(|r| {
        let bytes = hostile(r);
        let document = Document::open(source(r, &bytes), None, &Cancel::new()).unwrap();
        // The naive view of the same bytes.
        let mut lines: Vec<Range<u64>> = Vec::new();
        let mut start = 0;
        for (i, b) in bytes.iter().enumerate() {
            if *b == b'\n' {
                let cr = i > start && bytes[i - 1] == b'\r';
                lines.push(start as u64..(i - usize::from(cr)) as u64);
                start = i + 1;
            }
        }
        // A last line ends before its "\r" too.
        let cr = bytes.len() > start && bytes.ends_with(b"\r");
        lines.push(start as u64..(bytes.len() - usize::from(cr)) as u64);
        assert_eq!(document.lines(), lines.len() as u64);
        assert_eq!(document.len(), bytes.len() as u64);
        for _ in 0..20 {
            let line = r.below(lines.len() as u64);
            let range = lines[line as usize].clone();
            assert_eq!(document.line_range(line), range, "line {line}");
            let offset = range.start + r.below(range.end - range.start + 1);
            assert_eq!(document.line_at(offset), line, "offset {offset}");
            let word = document.word_at(offset);
            assert!(
                word.start <= word.end && word.end <= document.len(),
                "{word:?}"
            );
            let column = column_at_offset(&document, line, offset);
            let (back, _) = offset_at_column(&document, line, column);
            assert!(
                range.start <= back && back <= range.end,
                "{back} in {range:?}"
            );
        }

        // Rows cover every line without a gap, and are the same backwards.
        let folds = Default::default();
        let wrap = (r.below(4) > 0).then(|| 1 + r.below(200) as u32);
        let mut cache = RowCache::default();
        let mut layout = RowLayout {
            document: &document,
            folds: &folds,
            wrap,
            cache: &mut cache,
        };
        let mut rows = vec![layout.at_offset(r.below(document.len() + 1))];
        while rows.len() < 300
            && let Some(next) = layout.next(rows.last().unwrap())
        {
            let row = rows.last().unwrap();
            if next.line == row.line {
                assert_eq!(next.start, row.end);
                assert!(!row.last && !next.first && next.end > next.start);
            } else {
                assert_eq!(next.line, row.line + 1);
                assert!(row.last && next.first);
                assert_eq!(row.end, lines[row.line as usize].end);
                assert_eq!(next.start, lines[next.line as usize].start);
            }
            rows.push(next);
        }
        for pair in rows.windows(2).rev() {
            assert_eq!(layout.previous(&pair[1]).unwrap(), pair[0], "wrap {wrap:?}");
        }
    });
}

#[test]
fn a_search_finds_what_a_simple_search_finds() {
    for_seeds(|r| {
        let bytes = hostile(r);
        let document = Arc::new(Document::open(source(r, &bytes), None, &Cancel::new()).unwrap());
        // Something from the text itself, or something that is likely not in it.
        let text = String::from_utf8_lossy(&bytes);
        let mut query: String = text
            .chars()
            .skip(r.below(text.chars().count() as u64 + 1) as usize)
            .take(1 + r.below(8) as usize)
            .filter(|c| *c != '\n' && *c != '\r' && *c != '\u{fffd}')
            .collect();
        if query.is_empty() {
            query = "zz".into();
        }
        let matcher = Matcher::new(&Query {
            text: query.clone(),
            case_sensitive: true,
            ..Query::default()
        })
        .unwrap();
        let mut found = Vec::new();
        let summary = search(&document, &matcher, &Cancel::new(), |batch| {
            found.extend(batch)
        });
        summary.unwrap();
        let needle = query.as_bytes();
        let mut expected = Vec::new();
        let mut at = 0;
        while at + needle.len() <= bytes.len() {
            if bytes[at..].starts_with(needle) {
                expected.push(at as u64..(at + needle.len()) as u64);
                at += needle.len();
            } else {
                at += 1;
            }
        }
        expected.truncate(found.len().max(100_000));
        assert_eq!(found.len(), expected.len(), "{query:?}");
        assert_eq!(found, expected, "{query:?}");
    });
}

#[test]
fn hostile_expressions_do_not_hang_or_panic() {
    const TOKENS: &[&str] = &[
        "a",
        "(",
        ")",
        "[",
        "]",
        "*",
        "+",
        "?",
        "|",
        "{9}",
        "{1,999}",
        "\\",
        "\\b",
        "\\w",
        "\\s",
        "^",
        "$",
        ".",
        "(?s:.)",
        "(?i)",
        "é",
        "\\p{L}",
        "[^a]",
        "(?:",
        "\\n",
        "-",
        "\\x{0}",
        "(?-u:\\xff)",
    ];
    for_seeds(|r| {
        let bytes = hostile(r);
        let document = Arc::new(Document::open(source(r, &bytes), None, &Cancel::new()).unwrap());
        for _ in 0..4 {
            let text: String = (0..=r.below(9)).map(|_| pick(r, TOKENS)).collect();
            let Ok(matcher) = Matcher::new(&Query {
                text: text.clone(),
                regex: true,
                whole_word: r.below(3) == 0,
                ..Query::default()
            }) else {
                continue;
            };
            // Some expressions take minutes, and a new query ends them.
            let cancel = Cancel::new();
            let (done, waits) = std::sync::mpsc::channel::<()>();
            let stop = cancel.clone();
            let watch = std::thread::spawn(move || {
                let _ = waits.recv_timeout(Duration::from_millis(700));
                stop.cancel();
                Instant::now()
            });
            let mut last = 0;
            let summary = search(&document, &matcher, &cancel, |batch| {
                for found in batch {
                    assert!(found.start >= last && found.end >= found.start, "{text:?}");
                    assert!(found.end <= document.len(), "{text:?}");
                    last = found.start;
                }
            });
            let ended = Instant::now();
            drop(done);
            let late = ended.saturating_duration_since(watch.join().unwrap());
            assert!(late < Duration::from_secs(3), "{text:?} took {late:?}");
            match summary {
                Ok(_) | Err(JobError::Cancelled) => {}
                Err(error) => panic!("{text:?}: {error}"),
            }
        }
    });
}

#[test]
fn the_viewer_survives_random_use_and_copies_exact_text() {
    let font = load_font();
    let style = Style::new(&tokens::LIGHT);
    for_seeds(|r| {
        let (_, document) = body(r);
        let document = Arc::new(document);
        let mut text = BigText::new(Arc::clone(&document));
        let size = Size::new(40.0 + r.below(700) as f32, 20.0 + r.below(300) as f32);
        let mut ui = Headless::new(size, 1.0, "tiny-skia", font).unwrap();
        for _ in 0..12 {
            let point = Point::new(
                r.below(size.width as u64) as f32,
                r.below(size.height as u64) as f32,
            );
            let offset = r.below(document.len() + 3);
            let mut events = Vec::new();
            match r.below(16) {
                0 => text.set_wrap(!text.is_wrapped()),
                1 => text.go_to_line(r.below(document.lines() + 3)),
                2 => text.reveal(offset),
                3 => text.select_all(),
                4 => text.select(offset..offset + r.below(5_000)),
                5 => text.toggle_fold(r.below(document.lines() + 2)),
                6 => text.unfold_all(),
                7 => text.scroll_to_ratio(r.below(1_001) as f64 / 1_000.0),
                8 => text.scroll_to_column(r.below(document.max_cells() + 9)),
                9 => {
                    let matcher = Matcher::new(&Query {
                        text: pick(r, &["a", "\"", "00", "é"]).into(),
                        ..Query::default()
                    });
                    let mut all = Vec::new();
                    let cancel = Cancel::new();
                    search(&document, &matcher.unwrap(), &cancel, |b| all.extend(b)).unwrap();
                    text.clear_search();
                    text.add_matches(all);
                    text.go_to_match(r.below(2) == 0);
                }
                10 | 11 => {
                    ui.point(point.x, point.y);
                    events.push(Event::Mouse(mouse::Event::ButtonPressed(
                        mouse::Button::Left,
                    )));
                }
                12 => {
                    let position = point;
                    ui.point(point.x, point.y);
                    events.push(Event::Mouse(mouse::Event::CursorMoved { position }));
                    events.push(Event::Mouse(mouse::Event::ButtonReleased(
                        mouse::Button::Left,
                    )));
                }
                13 => {
                    let delta = mouse::ScrollDelta::Lines {
                        x: r.below(9) as f32 - 4.0,
                        y: r.below(90) as f32 - 45.0,
                    };
                    events.push(Event::Mouse(mouse::Event::WheelScrolled { delta }));
                }
                _ => {
                    let key = *pick(
                        r,
                        &[
                            &Named::ArrowDown,
                            &Named::ArrowUp,
                            &Named::ArrowLeft,
                            &Named::ArrowRight,
                            &Named::PageDown,
                            &Named::PageUp,
                            &Named::Home,
                            &Named::End,
                        ],
                    );
                    let modifiers = *pick(
                        r,
                        &[&Modifiers::empty(), &Modifiers::SHIFT, &Modifiers::COMMAND],
                    );
                    events.push(input::key(Key::Named(key), modifiers));
                }
            }
            for events in [events.as_slice(), &[]] {
                let view = BigTextView::new(&text, style).id("view").on_event(|e| e);
                let view: Element<'_, ViewEvent> = view.into();
                ui.frame(view, events);
            }
            if let Some(range) = text.selected_range() {
                assert!(range.end <= document.len(), "{range:?}");
                if let Copied::Text(copied) = text.copy() {
                    assert!(copied == document.text(range.clone()), "{range:?}");
                }
            }
            assert!(!document.has_failed());
        }
    });
}

/// The code editor and what its text should be.
struct Page(Editor);

impl App for Page {
    type Message = Message;

    fn update(&mut self, message: Message) -> Task<Message> {
        self.0.update(message).0
    }

    fn view(&self) -> Element<'_, Message> {
        self.0.view()
    }
}

struct Model {
    lines: Vec<Vec<char>>,
    eol: &'static str,
}

impl Model {
    fn new(text: &str) -> Self {
        let breaks = text.matches('\n').count();
        let eol = if breaks > 0 && text.matches("\r\n").count() == breaks {
            "\r\n"
        } else {
            "\n"
        };
        let lines = text.split(eol).map(|line| line.chars().collect()).collect();
        Self { lines, eol }
    }

    fn text(&self) -> String {
        let lines: Vec<String> = self
            .lines
            .iter()
            .map(|line| line.iter().collect())
            .collect();
        lines.join(self.eol)
    }

    /// Puts `text` in place of `range`, and returns the end of it.
    fn replace(&mut self, range: Range<(usize, usize)>, text: &str) -> (usize, usize) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut new: Vec<Vec<char>> = text.split('\n').map(|l| l.chars().collect()).collect();
        let head = self.lines[range.start.0][..range.start.1].to_vec();
        let tail = self.lines[range.end.0][range.end.1..].to_vec();
        new[0].splice(0..0, head);
        let last = new.len() - 1;
        let end = (range.start.0 + last, new[last].len());
        new[last].extend(tail);
        self.lines.splice(range.start.0..=range.end.0, new);
        end
    }
}

fn text(r: &mut Random) -> String {
    let bytes = hostile(r);
    let mut text = String::from_utf8_lossy(&bytes[..bytes.len().min(20_000)]).into_owned();
    match r.below(3) {
        0 => text = text.replace('\r', "").replace('\n', "\r\n"),
        1 => text = text.replace('\r', ""),
        _ => {}
    }
    text
}

#[test]
fn the_editor_keeps_every_character_through_edits_undo_and_redo() {
    let font = load_font();
    for_seeds(|r| {
        let start = text(r);
        let mode = *pick(
            r,
            &[
                &Mode::Json,
                &Mode::Plain,
                &Mode::Xml,
                &Mode::Html,
                &Mode::JavaScript,
            ],
        );
        let mut page = Page(Editor::new(&start, mode, &Look::new(&tokens::DARK)));
        let mut model = Model::new(&start);
        assert_eq!(page.0.text(), start);
        page.0.set_wrap(r.below(2) == 0);
        let mut ui = Headless::new(Size::new(300.0, 120.0), 1.0, "tiny-skia", font).unwrap();
        ui.drive(&mut page, &[]);
        let focus = page.0.focus();
        ui.run(&mut page, focus);
        if r.below(3) == 0 {
            let task = page.0.find(&Query {
                text: pick(r, &["a", "é", "word", "\""]).into(),
                whole_word: r.below(2) == 0,
                ..Query::default()
            });
            ui.run(&mut page, task);
        }
        for step in 0..12 {
            let line = r.below(model.lines.len() as u64) as usize;
            let column = r.below(model.lines[line].len() as u64 + 1) as usize;
            let at = (line, column);
            let task = page.0.set_cursor(line, column);
            ui.run(&mut page, task);
            ui.drive(&mut page, &[]);
            assert_eq!(page.0.cursor(), at);
            let what = r.below(8);
            let mut cursor = None;
            match what {
                0 | 1 => {
                    let c = *pick(r, &[&'x', &'"', &'{', &'é', &'東', &' ']);
                    ui.drive(&mut page, &[input::character(c)]);
                    cursor = Some(model.replace(at..at, &c.to_string()));
                }
                2 => {
                    let pasted = text(r);
                    let pasted: String = pasted.chars().take(300).collect();
                    let pasted = pasted.trim_start_matches('\u{fffd}');
                    if !pasted.is_empty() {
                        *ui.clipboard.0.borrow_mut() = Some(pasted.to_owned());
                        ui.drive(&mut page, &[input::command('v')]);
                        cursor = Some(model.replace(at..at, pasted));
                    }
                }
                3 => {
                    ui.drive(&mut page, &[input::named(Named::Backspace)]);
                    let from = match at {
                        (0, 0) => at,
                        (line, 0) => (line - 1, model.lines[line - 1].len()),
                        (line, column) => (line, column - 1),
                    };
                    cursor = Some(model.replace(from..at, ""));
                }
                4 => {
                    ui.drive(&mut page, &[input::named(Named::Delete)]);
                    let to = if column < model.lines[line].len() {
                        (line, column + 1)
                    } else if line + 1 < model.lines.len() {
                        (line + 1, 0)
                    } else {
                        at
                    };
                    cursor = Some(model.replace(at..to, ""));
                }
                5 => {
                    let new = text(r);
                    let task = page.0.replace_all(&new);
                    ui.run(&mut page, task);
                    let last = model.lines.len() - 1;
                    let end = (last, model.lines[last].len());
                    model.replace((0, 0)..end, &new);
                }
                6 => {
                    // Indentation is the editor's own affair.
                    ui.drive(&mut page, &[input::named(Named::Enter)]);
                    let eol = model.eol;
                    model = Model::new(&page.0.text());
                    model.eol = eol;
                }
                _ => {
                    let selection = [input::key(Key::Named(Named::ArrowRight), Modifiers::SHIFT)];
                    ui.drive(&mut page, &selection);
                    let task = page.0.perform(Command::Cut).0;
                    ui.run(&mut page, task);
                    let to = if column < model.lines[line].len() {
                        (line, column + 1)
                    } else if line + 1 < model.lines.len() {
                        (line + 1, 0)
                    } else {
                        at
                    };
                    model.replace(at..to, "");
                }
            }
            let now = page.0.text();
            assert!(now == model.text(), "step {step}, action {what} at {at:?}");
            if let Some(cursor) = cursor {
                assert_eq!(
                    page.0.cursor(),
                    cursor,
                    "step {step}, action {what} at {at:?}"
                );
            }
        }
        let end = page.0.text();
        for (command, expected) in [
            (Command::Undo, &start),
            (Command::Redo, &end),
            (Command::Undo, &start),
        ] {
            for _ in 0..60 {
                let task = page.0.perform(command).0;
                ui.run(&mut page, task);
            }
            ui.drive(&mut page, &[]);
            assert!(page.0.text() == *expected, "after {command:?}");
        }
    });
}
