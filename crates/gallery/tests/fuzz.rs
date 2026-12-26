//! Random input into the whole window and into every catalog page. Nothing
//! may panic, whatever arrives and in whatever order.
//!
//! A normal test run plays a fixed, short set of seeds. For a longer hunt:
//! `FUZZ_SECONDS=180 cargo test -p gallery --test fuzz -- --nocapture`.
//! A failure prints its seed; `FUZZ_SEED=<seed>` plays that run again.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use api_ui_kit::testkit::{App, Harness};
use gallery::catalog::{Catalog, Page};
use gallery::{Gallery, data};
use iced::advanced::input_method;
use iced::keyboard::{self, Key, Modifiers, key};
use iced::mouse::{self, Button, ScrollDelta};
use iced::{Event, Point, Size, window};

/// xorshift64*: small, and the same on every machine.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }

    fn range(&mut self, from: f32, to: f32) -> f32 {
        from + (self.next() % 100_000) as f32 / 100_000.0 * (to - from)
    }
}

const NAMED: [key::Named; 24] = [
    key::Named::Tab,
    key::Named::Enter,
    key::Named::Escape,
    key::Named::Space,
    key::Named::Backspace,
    key::Named::Delete,
    key::Named::ArrowLeft,
    key::Named::ArrowRight,
    key::Named::ArrowUp,
    key::Named::ArrowDown,
    key::Named::Home,
    key::Named::End,
    key::Named::PageUp,
    key::Named::PageDown,
    key::Named::F2,
    key::Named::F6,
    key::Named::F10,
    key::Named::ContextMenu,
    key::Named::Insert,
    key::Named::Copy,
    key::Named::Paste,
    key::Named::Cut,
    key::Named::Undo,
    key::Named::Redo,
];

/// Letters with shortcuts, and text that is hard to place and to cut.
const TYPED: [&str; 28] = [
    "a",
    "c",
    "v",
    "x",
    "z",
    "y",
    "b",
    "w",
    "t",
    "{",
    "}",
    "{{",
    "}}",
    ":",
    "/",
    "?",
    " ",
    "\n",
    "\r\n",
    "\t",
    "é",
    "e\u{301}",
    "字",
    "👩‍👩‍👧‍👦",
    "🇮🇩",
    "\u{202e}",
    "אבג",
    "\u{0}",
];

const MODIFIERS: [Modifiers; 8] = [
    Modifiers::empty(),
    Modifiers::empty(),
    Modifiers::empty(),
    Modifiers::SHIFT,
    Modifiers::COMMAND,
    Modifiers::ALT,
    Modifiers::CTRL,
    Modifiers::COMMAND.union(Modifiers::SHIFT),
];

const CODES: [key::Code; 8] = [
    key::Code::KeyA,
    key::Code::KeyC,
    key::Code::KeyV,
    key::Code::KeyX,
    key::Code::KeyZ,
    key::Code::KeyB,
    key::Code::KeyW,
    key::Code::Enter,
];

fn key_event(dice: &mut Dice) -> Event {
    let modifiers = dice.pick(&MODIFIERS);
    let (key, text, physical) = if dice.below(2) == 0 {
        let named = dice.pick(&NAMED);
        let text = match named {
            key::Named::Space => Some(" "),
            key::Named::Enter => Some("\r"),
            key::Named::Tab => Some("\t"),
            _ => None,
        };
        (
            Key::Named(named),
            text,
            key::Physical::Unidentified(key::NativeCode::Unidentified),
        )
    } else {
        let text = dice.pick(&TYPED);
        (
            Key::Character(text.into()),
            Some(text),
            key::Physical::Code(dice.pick(&CODES)),
        )
    };
    let pressed = keyboard::Event::KeyPressed {
        modified_key: key.clone(),
        key: key.clone(),
        physical_key: physical,
        location: keyboard::Location::Standard,
        modifiers,
        text: text.map(Into::into),
        repeat: dice.below(8) == 0,
    };
    Event::Keyboard(if dice.below(10) == 0 {
        keyboard::Event::KeyReleased {
            modified_key: key.clone(),
            key,
            physical_key: physical,
            location: keyboard::Location::Standard,
            modifiers,
        }
    } else {
        pressed
    })
}

/// One random step. Positions may lie outside the window, ranges of the
/// input method may cut a character or lie behind the end.
fn play<A: App>(h: &mut Harness<A>, dice: &mut Dice, size: &mut Size) {
    match dice.below(100) {
        0..=29 => {
            let position = Point::new(
                dice.range(-20.0, size.width + 20.0),
                dice.range(-20.0, size.height + 20.0),
            );
            h.move_to(position);
        }
        30..=41 => {
            let button = dice.pick(&[Button::Left, Button::Left, Button::Right, Button::Middle]);
            h.step(&[Event::Mouse(mouse::Event::ButtonPressed(button))]);
            if dice.below(3) > 0 {
                h.step(&[Event::Mouse(mouse::Event::ButtonReleased(button))]);
            }
        }
        42..=45 => h.release(),
        46..=53 => {
            let (x, y) = (dice.range(-300.0, 300.0), dice.range(-900.0, 900.0));
            let delta = if dice.below(2) == 0 {
                ScrollDelta::Pixels { x, y }
            } else {
                ScrollDelta::Lines {
                    x: x / 100.0,
                    y: y / 100.0,
                }
            };
            h.step(&[Event::Mouse(mouse::Event::WheelScrolled { delta })]);
        }
        54..=83 => {
            let event = key_event(dice);
            if let Event::Keyboard(keyboard::Event::KeyPressed { modifiers, .. }) = &event {
                h.step(&[Event::Keyboard(keyboard::Event::ModifiersChanged(
                    *modifiers,
                ))]);
            }
            h.step(&[event]);
        }
        84..=87 => {
            let text = dice.pick(&TYPED).repeat(dice.below(4));
            let range = (dice.below(3) > 0).then(|| {
                let start = dice.below(text.len() + 3);
                start..start + dice.below(5)
            });
            h.step(&[Event::InputMethod(input_method::Event::Preedit(
                text, range,
            ))]);
        }
        88..=89 => {
            let event = match dice.below(4) {
                0 => input_method::Event::Opened,
                1 => input_method::Event::Closed,
                _ => input_method::Event::Commit(dice.pick(&TYPED).to_owned()),
            };
            h.step(&[Event::InputMethod(event)]);
        }
        90..=92 => {
            *size = match dice.below(6) {
                0 => Size::new(1.0, 1.0),
                1 => Size::new(dice.range(1.0, 200.0), dice.range(1.0, 200.0)),
                2 => Size::new(960.0, 600.0),
                _ => Size::new(dice.range(200.0, 2_000.0), dice.range(100.0, 1_400.0)),
            };
            h.resize(*size);
        }
        93..=94 => {
            let event = match dice.below(3) {
                0 => window::Event::Unfocused,
                1 => window::Event::Focused,
                _ => window::Event::Unfocused,
            };
            h.step(&[Event::Window(event)]);
        }
        95 => {
            h.cursor = mouse::Cursor::Unavailable;
            h.step(&[Event::Mouse(mouse::Event::CursorLeft)]);
        }
        96..=97 => h.advance(Duration::from_millis(dice.below(12_000) as u64)),
        _ => h.sleep(Duration::from_millis(dice.below(60_000) as u64)),
    }
}

fn run<A: App>(app: A, size: (f32, f32), seed: u64, steps: usize) {
    let mut dice = Dice(seed | 1);
    let mut size = Size::new(size.0, size.1);
    let mut h = Harness::new(app, size);
    for _ in 0..steps {
        play(&mut h, &mut dice, &mut size);
    }
    // The window still draws after all that.
    h.resize((640.0, 480.0));
    h.pixels(1.0);
}

fn window(seed: u64) -> Gallery {
    let mut app = match seed % 3 {
        0 => Gallery::mockup(),
        1 => Gallery::with_nodes(data::large_tree(300)),
        _ => Gallery::with_nodes(vec![]),
    };
    if !seed.is_multiple_of(3) {
        let first = app.open("a", data::large_page(12));
        app.open("b", data::empty_page("{{baseUrl}}/:id?x={{nope}}"));
        app.tabs.activate(first);
    }
    app.sizes.right_open = seed.is_multiple_of(2);
    app.sizes.console_open = seed.is_multiple_of(5);
    app.dark = seed.is_multiple_of(4);
    // No waiting for real time.
    app.grace = 0;
    app
}

fn one(seed: u64, steps: usize) {
    // Shown only when the run fails.
    println!("FUZZ_SEED={seed}");
    match seed % 4 {
        0 | 1 => run(window(seed / 4), (1_280.0, 800.0), seed, steps),
        _ => {
            let page = Page::ALL[(seed / 4) as usize % Page::ALL.len()];
            run(Catalog::new(page, seed % 8 > 3), page.size(), seed, steps);
        }
    }
}

#[test]
fn random_input_never_panics() {
    if let Some(seed) = std::env::var("FUZZ_SEED").ok().and_then(|s| s.parse().ok()) {
        one(seed, 4_000);
        return;
    }
    let seconds: Option<u64> = std::env::var("FUZZ_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok());
    match seconds {
        None => (0..24).for_each(|seed| one(seed, 250)),
        Some(seconds) => {
            let start = Instant::now();
            // Another start every time, and the seed is printed.
            let mut seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_secs());
            let mut runs = 0;
            while start.elapsed() < Duration::from_secs(seconds) {
                seed = seed.wrapping_add(1);
                one(seed, 1_500);
                runs += 1;
            }
            eprintln!("{runs} runs without a panic");
        }
    }
}
