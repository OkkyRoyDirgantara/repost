//! Windows that show HTML of a stranger: the preview of a response, and what a script made with
//! `pm.visualizer`. Each window is a process of its own, `web-host`, which is locked like the
//! one for scripts and has no network (architecture section 12).

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use api_core::error::{AppError, ErrorCode};
use api_script_proto::page::{MOST_ANSWER, MOST_DATA};
use api_script_proto::{FrameError, Kind};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::process::{Helper, Patience, Program};

pub use api_script_proto::page::{MOST_HTML, Page};

/// The window could not open.
pub const NOT_OPENED: ErrorCode = ErrorCode::new("html_window.not_opened");
/// The window was there and stopped by itself.
pub const STOPPED: ErrorCode = ErrorCode::new("html_window.stopped");

/// Pieces in which the HTML goes over the pipe.
const PIECE: usize = 256 << 10;

/// Nothing that is healthy needs this long to take a page.
const TAKES_AT_MOST: Duration = Duration::from_secs(20);

/// How often the thread of a window looks whether there is something new to show.
const SLICE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone)]
pub enum WindowEvent {
    /// The page is in the window.
    Shown,
    /// The user closed the window. Nothing comes after this.
    Closed,
    /// There is no window, or not any more. Nothing comes after this.
    Failed(AppError),
}

/// Whether a window takes this much.
pub fn fits(page: &Page, html: &[u8]) -> bool {
    html.len() <= MOST_HTML
        && page
            .data
            .as_ref()
            .is_none_or(|data| data.len() <= MOST_DATA)
}

enum Order {
    Show(Page, Vec<u8>),
    ToFront,
}

/// Dropping it closes the window.
pub struct HtmlWindow {
    orders: mpsc::Sender<Order>,
}

impl fmt::Debug for HtmlWindow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HtmlWindow")
    }
}

impl HtmlWindow {
    /// Shows another page in the same window, which stays where it is.
    ///
    /// [`fits`] tells what is too large.
    pub fn show(&self, page: Page, html: Vec<u8>) {
        // A window that is gone has said so already.
        let _ = self.orders.send(Order::Show(page, html));
    }

    pub fn to_front(&self) {
        let _ = self.orders.send(Order::ToFront);
    }
}

/// Opens windows. Cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct HtmlWindows {
    /// `None`: next to the application.
    program: Option<PathBuf>,
}

impl HtmlWindows {
    /// Whether there is a program for these windows on this system. Where there is none, the
    /// application does not offer them.
    pub const AVAILABLE: bool = cfg!(target_os = "macos");

    /// Takes another program. For tests: the application only starts its own.
    pub fn with_program(program: PathBuf) -> Self {
        Self {
            program: Some(program),
        }
    }

    /// Opens a window with this page. Returns at once; what happens comes as events.
    pub fn open(&self, page: Page, html: Vec<u8>) -> (HtmlWindow, UnboundedReceiver<WindowEvent>) {
        let (orders, work) = mpsc::channel();
        let (send, events) = unbounded();
        let _ = orders.send(Order::Show(page, html));
        let program = self.program.clone();
        let failed = send.clone();
        let thread = std::thread::Builder::new()
            .name("html window".into())
            .spawn(move || {
                let last = match serve(program, &work, &send) {
                    Ok(Some(last)) => last,
                    // The application closed it, so nobody asks.
                    Ok(None) => return,
                    Err(error) => WindowEvent::Failed(error),
                };
                let _ = send.unbounded_send(last);
            });
        if let Err(error) = thread {
            let _ = failed.unbounded_send(WindowEvent::Failed(could_not_open(error)));
        }
        (HtmlWindow { orders }, events)
    }
}

fn could_not_open(reason: impl fmt::Display) -> AppError {
    AppError::new(NOT_OPENED, "The preview window could not open").with_detail(reason.to_string())
}

fn stopped(reason: impl fmt::Display) -> AppError {
    AppError::new(STOPPED, "The preview window stopped").with_detail(reason.to_string())
}

fn start(program: Option<&PathBuf>) -> Result<Helper, AppError> {
    let kind = Program::WebHost;
    program
        .map_or_else(|| kind.find(), |path| Ok(path.clone()))
        .and_then(|path| kind.start(&path))
        .map_err(could_not_open)
}

/// Runs one window until it closes, or until nobody holds it any more (`None`).
fn serve(
    program: Option<PathBuf>,
    work: &mpsc::Receiver<Order>,
    events: &UnboundedSender<WindowEvent>,
) -> Result<Option<WindowEvent>, AppError> {
    let mut window = start(program.as_ref())?;
    // What the window has not confirmed yet.
    let mut waiting: Option<(Page, Vec<u8>)> = None;
    let mut deadline = None;
    loop {
        // Only the newest page is worth showing.
        let mut next = None;
        let mut to_front = false;
        loop {
            match work.try_recv() {
                Ok(Order::Show(page, html)) => next = Some((page, html)),
                Ok(Order::ToFront) => to_front = true,
                Err(mpsc::TryRecvError::Empty) => break,
                // Dropping `window` ends the process.
                Err(mpsc::TryRecvError::Disconnected) => return Ok(None),
            }
        }
        let patience = Patience::until(Instant::now() + TAKES_AT_MOST);
        if let Some((page, html)) = next {
            give(&mut window, &page, &html, patience)?;
            waiting = Some((page, html));
            deadline = Some(Instant::now() + TAKES_AT_MOST);
        }
        if to_front {
            let _ = window.write_frame_before(patience, Kind::ShowWindow, &[]);
        }
        if deadline.is_some_and(|deadline| Instant::now() > deadline) {
            return Err(stopped("it does not answer"));
        }
        if !window.has_output(SLICE).map_err(stopped)? {
            continue;
        }
        let frame = match window.read_frame_before(patience, MOST_ANSWER) {
            Ok(frame) => frame,
            Err(FrameError::Eof) => return Err(stopped("it ended")),
            Err(error) => return Err(stopped(error)),
        };
        match frame.kind {
            Kind::PageShown => {
                (waiting, deadline) = (None, None);
                let _ = events.unbounded_send(WindowEvent::Shown);
            }
            Kind::WindowClosed => return Ok(Some(WindowEvent::Closed)),
            // The page before never ends, and only the end of its process stops it.
            Kind::PageStuck => {
                let Some((mut page, html)) = waiting.take() else {
                    return Err(stopped("it is stuck without a page"));
                };
                page.place = serde_json::from_slice(&frame.payload).ok();
                window = start(program.as_ref())?;
                give(&mut window, &page, &html, patience)?;
                waiting = Some((page, html));
            }
            other => return Err(stopped(format_args!("it sent {other:?}"))),
        }
    }
}

/// Sends a page. A window that was just closed takes nothing, and its last word is still to be
/// read, so that is no error.
fn give(window: &mut Helper, page: &Page, html: &[u8], patience: Patience) -> Result<(), AppError> {
    let page = serde_json::to_vec(page).map_err(stopped)?;
    let sent = html
        .chunks(PIECE)
        .try_for_each(|piece| window.write_frame_before(patience, Kind::BodyChunk, piece))
        .and_then(|()| window.write_frame_before(patience, Kind::ShowPage, &page));
    match sent {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(stopped(error)),
        _ => Ok(()),
    }
}
