//! The example window. With `--measure` it moves by itself for a few seconds,
//! prints how long the frames took, and closes. It reads no keys then.
//! With `--catalog` it shows the pages of the widget catalog instead; add
//! `--dark` for the dark theme.

use std::time::Duration;

use api_ui_kit::model::kv::{Column, KvAction};
use api_ui_kit::model::text::{Action, Motion};
use api_ui_kit::testkit::App as _;
use api_ui_kit::theme;
use api_ui_kit::widget::button::segmented;
use gallery::catalog::{Catalog, Msg, Page};
use gallery::{Gallery, Message, data};
use iced::event::Status;
use iced::time::Instant;
use iced::{Element, Event, Size, Subscription, Task, Theme, window};

const SIZE: Size = Size::new(1_440.0, 900.0);

#[derive(Debug, Clone)]
enum Outer {
    Inner(Message),
    Frame(Instant),
}

struct App {
    gallery: Gallery,
    measure: Option<Measure>,
}

/// One scene after the other, one change in every frame.
struct Measure {
    scene: usize,
    frame: usize,
    last: Option<Instant>,
    frames: Vec<Duration>,
    /// Time from the end of the last change to its frame.
    changed: Option<Instant>,
}

const SCENES: [&str; 5] = [
    "warm up",
    "scroll 2,000 sidebar rows",
    "type in a table of 100 rows",
    "drag the sidebar edge",
    "resize across 1,196 px (push and overlay)",
];
const FRAMES: usize = 120;

fn new() -> (App, Task<Outer>) {
    let measure = std::env::args().any(|a| a == "--measure");
    let mut gallery = Gallery::mockup();
    if measure {
        gallery = Gallery::with_nodes(data::large_tree(2_000));
        gallery.expanded = gallery.nodes.iter().map(|n| n.id).collect();
        gallery.nodes_changed();
        gallery.open("a", data::large_page(100));
    }
    gallery.size = SIZE;
    let measure = measure.then(|| Measure {
        scene: 0,
        frame: 0,
        last: None,
        frames: Vec::with_capacity(FRAMES),
        changed: None,
    });
    (App { gallery, measure }, Task::none())
}

fn update(app: &mut App, message: Outer) -> Task<Outer> {
    match message {
        Outer::Inner(message) => app.gallery.update(message).map(Outer::Inner),
        Outer::Frame(now) => {
            let Some(measure) = &mut app.measure else {
                return Task::none();
            };
            if let Some(last) = measure.last.replace(now) {
                measure.frames.push(now.saturating_duration_since(last));
            }
            measure.frame += 1;
            if measure.frame > FRAMES {
                print(SCENES[measure.scene], &mut measure.frames);
                measure.frames.clear();
                measure.scene += 1;
                (measure.frame, measure.last) = (0, None);
                if measure.scene == SCENES.len() {
                    return iced::exit();
                }
            }
            measure.changed = Some(Instant::now());
            let (scene, frame) = (measure.scene, measure.frame);
            step(&mut app.gallery, scene, frame).map(Outer::Inner)
        }
    }
}

fn step(gallery: &mut Gallery, scene: usize, frame: usize) -> Task<Message> {
    use api_ui_kit::model::shell::Divider;
    use api_ui_kit::widget::splitter::SplitEvent;
    let Some(tab) = gallery.tabs.active() else {
        return Task::none();
    };
    let message = match scene {
        1 => {
            gallery.list.scroll_to(frame as f32 * 97.0);
            Message::Nothing
        }
        2 => {
            let Some(cell) = gallery.cell(tab, 2, Column::Value) else {
                return Task::none();
            };
            let action = match frame % 40 {
                39 => Action::Delete(Motion::Start),
                n => Action::Insert(["a", "{", "你", "x"][n % 4].into()),
            };
            Message::Params(tab, KvAction::Edit(cell, action))
        }
        3 => {
            let event = match frame {
                0 | 1 => SplitEvent::Start,
                _ => SplitEvent::Drag((frame as f32 / 10.0).sin() * 100.0),
            };
            Message::Split(Divider::Sidebar, event)
        }
        4 => {
            if frame == 0 {
                gallery.sizes.end();
                gallery.sizes.right_open = true;
            }
            // Only the layout size changes, the window itself stays.
            let width = 1_196.0 + if frame % 20 < 10 { 4.0 } else { -4.0 };
            Message::Resized(Size::new(width, SIZE.height))
        }
        _ => Message::Nothing,
    };
    gallery.update(message)
}

fn print(name: &str, frames: &mut [Duration]) {
    frames.sort_unstable();
    let ms = |share: f64| {
        let at = ((frames.len() as f64 * share).ceil() as usize).clamp(1, frames.len()) - 1;
        frames[at].as_secs_f64() * 1_000.0
    };
    let slow = frames
        .iter()
        .filter(|f| f.as_secs_f64() > 1.0 / 60.0 + 0.001)
        .count();
    println!(
        "{name:<44} n={} frame interval p50 {:.1} p95 {:.1} p99 {:.1} max {:.1} ms, over 17.7 ms: {slow}",
        frames.len(),
        ms(0.5),
        ms(0.95),
        ms(0.99),
        ms(1.0),
    );
}

fn view(app: &App) -> Element<'_, Outer> {
    app.gallery.view().map(Outer::Inner)
}

fn subscription(app: &App) -> Subscription<Outer> {
    if app.measure.is_some() {
        return window::frames().map(Outer::Frame);
    }
    iced::event::listen_with(|event, status, _| match event {
        Event::Window(window::Event::Resized(size)) => Some(Outer::Inner(Message::Resized(size))),
        Event::Keyboard(event) if status == Status::Ignored => {
            Gallery::unused_key(&event).map(Outer::Inner)
        }
        _ => None,
    })
}

fn title() -> String {
    format!("{} widget gallery", api_core::app::APP_NAME)
}

#[derive(Debug, Clone)]
enum Browse {
    Inner(Msg),
    Page(usize),
}

fn browse(catalog: &mut Catalog, message: Browse) -> Task<Browse> {
    match message {
        Browse::Inner(message) => catalog.update(message).map(Browse::Inner),
        Browse::Page(index) => {
            *catalog = Catalog::new(Page::ALL[index], catalog.dark);
            Task::none()
        }
    }
}

fn pages(catalog: &Catalog) -> Element<'_, Browse> {
    const NAMES: [&str; 6] = [
        "Buttons",
        "Fields",
        "Overlays",
        "Feedback",
        "Navigation",
        "Tokens",
    ];
    let at = Page::ALL
        .iter()
        .position(|p| *p == catalog.page)
        .unwrap_or(0);
    let bar = iced::widget::container(segmented("page", &NAMES, at, Browse::Page)).padding([8, 16]);
    iced::widget::column![bar, catalog.view().map(Browse::Inner)].into()
}

/// The catalog in a window, with a row of buttons to change the page.
fn catalog(dark: bool) -> iced::Result {
    iced::application(move || Catalog::new(Page::Buttons, dark), browse, pages)
        .title(|_: &Catalog| title())
        .settings(api_ui_kit::font::settings())
        .theme(|catalog: &Catalog| catalog.theme())
        .style(|_, theme| theme::base(theme))
        .subscription(|_| {
            iced::event::listen_with(|event, status, _| match event {
                Event::Keyboard(event) if status == Status::Ignored => {
                    api_ui_kit::focus::move_for_key(&event).map(|to| Browse::Inner(Msg::Focus(to)))
                }
                _ => None,
            })
        })
        .window(window::Settings {
            size: Size::new(1_080.0, 960.0),
            ..window::Settings::default()
        })
        .run()
}

fn main() -> iced::Result {
    if std::env::args().any(|a| a == "--catalog") {
        return catalog(std::env::args().any(|a| a == "--dark"));
    }
    iced::application(new, update, view)
        .title(|_: &App| title())
        .settings(api_ui_kit::font::settings())
        .theme(|app: &App| -> Option<Theme> { app.measure.is_none().then(|| app.gallery.theme()) })
        .style(|_, theme| theme::base(theme))
        .subscription(subscription)
        .window(window::Settings {
            size: SIZE,
            min_size: Some(Size::new(960.0, 600.0)),
            ..window::Settings::default()
        })
        .run()
}
