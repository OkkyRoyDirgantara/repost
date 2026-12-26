//! Smallest real app: lock, database, one window with the items of a
//! collection. Reports how long the start took, then closes itself.
//! Usage: window DATA_DIR SPAWNED_AT_US   (the parent notes the time of spawn)
//! Without arguments, as from Finder, it stays open and uses a folder in the
//! temporary directory.
use iced::widget::{column, container, scrollable, text};
use iced::{Element, Length, Point, Size, Subscription, Task, window};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct App {
    rows: Vec<store::collection::TreeRow>,
    spawned_us: u128,
    frames: u32,
    first_frame_ms: f64,
    stay_open: bool,
    _folder: store::lock::DataFolder,
}

#[derive(Debug, Clone)]
enum Message {
    Frame,
    Measure,
}

fn since(spawned_us: u128) -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_micros();
    now.saturating_sub(spawned_us) as f64 / 1e3
}

fn main() -> iced::Result {
    let mut args = std::env::args().skip(1);
    let measured = args.next().zip(args.next().and_then(|s| s.parse().ok()));
    let stay_open = measured.is_none();
    let (dir, spawned) = measured.unwrap_or_else(|| {
        let dir = std::env::temp_dir().join("spike-u5");
        std::fs::create_dir_all(&dir).expect("temporary folder");
        (dir.display().to_string(), 0)
    });
    let main_ms = since(spawned);
    let store::lock::Outcome::First(folder) = store::lock::acquire(dir.as_ref()).expect("lock") else {
        println!("already running");
        return Ok(());
    };
    let conn = store::db::open(folder.path()).expect("database");
    let rows = conn
        .query_row("SELECT id FROM collection LIMIT 1", [], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|id| store::collection::load_tree(&conn, &id).ok())
        .unwrap_or_default();
    println!("main {main_ms:.0} ms, data ready {:.0} ms ({} rows)", since(spawned), rows.len());

    let folder = std::cell::Cell::new(Some((folder, rows)));
    iced::application(
        move || {
            let (folder, rows) = folder.take().expect("started once");
            (App { rows, spawned_us: spawned, frames: 0, first_frame_ms: 0.0, stay_open, _folder: folder }, Task::none())
        },
        update,
        view,
    )
    .subscription(|app| if !app.stay_open && app.frames < 3 { window::frames().map(|_| Message::Frame) } else { Subscription::none() })
    .title("U5")
    .window(window::Settings {
        size: Size::new(480.0, 360.0),
        position: window::Position::SpecificWith(|window, screen| Point::new(screen.width - window.width - 24.0, screen.height - window.height - 90.0)),
        ..Default::default()
    })
    .run()
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Frame => {
            app.frames += 1;
            // The second frame event means that the first frame was shown.
            if app.frames == 2 {
                app.first_frame_ms = since(app.spawned_us);
                return Task::perform(async { std::thread::sleep(Duration::from_millis(400)) }, |()| Message::Measure);
            }
            Task::none()
        }
        Message::Measure => {
            println!("first frame shown {:.0} ms, memory {:.0} MB", app.first_frame_ms, footprint() as f64 / 1e6);
            iced::exit()
        }
    }
}

fn view(app: &App) -> Element<'_, Message> {
    if app.rows.is_empty() {
        return container(text("Spike U5 is running. Close this window to end it.")).padding(16).into();
    }
    let rows = app.rows.iter().take(200).map(|row| text(row.name.as_deref().unwrap_or("Untitled")).size(13).into());
    container(scrollable(column(rows).spacing(4))).padding(16).width(Length::Fill).height(Length::Fill).into()
}

/// The number Activity Monitor shows as "Memory".
fn footprint() -> u64 {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let code = unsafe { libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut info).cast()) };
    if code == 0 { info.ri_phys_footprint } else { 0 }
}
