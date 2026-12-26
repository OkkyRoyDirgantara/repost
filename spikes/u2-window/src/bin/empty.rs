//! Empty window for start-up time, idle CPU and memory. U2_T0 is the start time in nanoseconds.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iced::widget::{space, text, text_input};
use iced::{Element, Event, Subscription, Task, window};

static SEEN: AtomicBool = AtomicBool::new(false);
static FRAMES: AtomicU32 = AtomicU32::new(0);

fn since_start() -> f64 {
    let t0: u128 = std::env::var("U2_T0")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    (now.saturating_sub(t0)) as f64 / 1e6
}

fn view(_: &()) -> Element<'_, ()> {
    if std::env::var_os("U2_FIELD").is_some() {
        text_input("", "text").id("f").on_input(|_| ()).into()
    } else if std::env::var_os("U2_TEXT").is_some() {
        text("Header text").into()
    } else {
        space().into()
    }
}

fn main() -> iced::Result {
    println!("MAIN {:.1} ms", since_start());
    if std::env::var_os("U2_ACTIVE").is_none() {
        #[cfg(target_os = "macos")]
        u2_window::testkit::do_not_activate();
    }
    let hold = std::env::var("U2_HOLD")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(hold));
        println!("FRAMES {}", FRAMES.load(SeqCst));
        std::process::exit(0);
    });
    let field = std::env::var_os("U2_FIELD").is_some();
    iced::application(
        move || {
            (
                (),
                if field {
                    iced::widget::operation::focus("f")
                } else {
                    Task::none()
                },
            )
        },
        |_: &mut (), (): ()| Task::none(),
        view,
    )
    .subscription(|_: &()| {
        Subscription::batch([iced::event::listen_raw(|event, _, _| {
            if let Event::Window(event) = event {
                match event {
                    window::Event::Opened { .. } => println!("OPENED {:.1} ms", since_start()),
                    window::Event::RedrawRequested(_) => {
                        FRAMES.fetch_add(1, SeqCst);
                        if !SEEN.swap(true, SeqCst) {
                            println!("FIRST-FRAME {:.1} ms", since_start());
                        }
                    }
                    _ => {}
                }
            }
            None
        })])
    })
    .window(window::Settings {
        size: iced::Size::new(960.0, 600.0),
        #[cfg(target_os = "macos")]
        platform_specific: window::settings::PlatformSpecific {
            title_hidden: true,
            titlebar_transparent: true,
            fullsize_content_view: std::env::var_os("U2_FULL").is_some(),
        },
        ..window::Settings::default()
    })
    .run()
}
