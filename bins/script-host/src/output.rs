//! What goes to the application.

use crate::deadline::Deadline;
use crate::timers::Timers;
use api_script_proto::{Kind, flatted, frame::write_frame};
use rquickjs::{Ctx, Exception, Function, Object, Result};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::io::{self, BufWriter, Stdout, Write as _};
use std::rc::Rc;
use std::time::Duration;

/// After its end a script has at least this long to make its result, even at the end of its time.
const RESULT_TIME: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub struct Output {
    out: Rc<RefCell<BufWriter<Stdout>>>,
    deadline: Rc<Deadline>,
    /// The sandbox has a timer of its own for the time limit, so they move with the deadline.
    timers: Rc<RefCell<Timers>>,
}

impl Output {
    pub fn new(deadline: Rc<Deadline>, timers: Rc<RefCell<Timers>>) -> Self {
        // The buffer puts the head of a frame and its text into one call of the system.
        let out = BufWriter::with_capacity(64 << 10, io::stdout());
        Self {
            out: Rc::new(RefCell::new(out)),
            deadline,
            timers,
        }
    }

    /// Sends the frame at once: the application shows what a script does while it runs, also
    /// when the script never comes to an end. An application that is busy lets the script wait,
    /// which is not the fault of the script.
    pub fn frame(&self, kind: Kind, payload: &[u8]) -> io::Result<()> {
        let mut out = self.out.borrow_mut();
        let (sent, waited) = self.deadline.waiting(|| {
            write_frame(&mut *out, kind, payload)?;
            out.flush()
        });
        self.timers.borrow_mut().delay(waited);
        sent
    }
}

/// What the running script is allowed to do now.
#[derive(Clone)]
pub struct Work {
    pub deadline: Rc<Deadline>,
    /// A script runs: the deadline is its limit.
    pub is_running: Rc<Cell<bool>>,
    /// The engine asked for more memory than it may have. The script is dead then, but it does
    /// not know why, so nothing that it says from now on counts.
    pub refused: Rc<Cell<bool>>,
}

/// The function that the bridge of the sandbox sends its events with, and helpers for the runner.
pub fn install<'js>(
    ctx: &Ctx<'js>,
    host: &Object<'js>,
    out: &Output,
    is_muted: &Rc<Cell<bool>>,
    work: &Work,
) -> Result<()> {
    let is_log = Rc::new(Cell::new(false));
    let (o, muted, log) = (out.clone(), is_muted.clone(), is_log.clone());
    let emit = move |ctx: Ctx<'js>, text: rquickjs::String<'js>| {
        if muted.get() {
            return Ok(());
        }
        // Flatted text is well-formed: JSON.stringify escapes lone surrogates.
        let text = text.to_string()?;
        let kind = if log.get() {
            Kind::Console
        } else {
            Kind::Event
        };
        let sent = o.frame(kind, text.as_bytes());
        sent.map_err(|_| Exception::throw_message(&ctx, "script-host: pipe closed"))
    };
    ctx.globals()
        .set("__uvm_emit", Function::new(ctx.clone(), emit)?)?;

    // The next event is a log entry, or not.
    host.set(
        "log",
        Function::new(ctx.clone(), move |on: bool| is_log.set(on))?,
    )?;

    // A closed pipe is noticed at the next event, so no error is reported below.
    let o = out.clone();
    let notice = move |text: String| {
        let _ = o.frame(Kind::Notice, text.as_bytes());
    };
    host.set("notice", Function::new(ctx.clone(), notice)?)?;

    let o = out.clone();
    let secret = move |value: String| {
        let _ = o.frame(Kind::Secret, value.as_bytes());
    };
    host.set("secret", Function::new(ctx.clone(), secret)?)?;

    // Errors do not go through the bridge: it uses built-in objects, and the script may have
    // replaced them.
    let (o, refused) = (out.clone(), work.refused.clone());
    let error = move |id: String, name: String, message: String, line: u32, column: u32| {
        if !refused.get() {
            let place = if line > 0 {
                json!({ "line": line, "column": column })
            } else {
                json!(null)
            };
            let error = json!({ "name": name, "message": message });
            let event = json!([format!("execution.error.{id}"), null, error, place]);
            let _ = o.frame(Kind::Event, flatted::stringify(&event).as_bytes());
        }
    };
    host.set("error", Function::new(ctx.clone(), error)?)?;

    // The end of a script whose result cannot be sent.
    let (o, refused) = (out.clone(), work.refused.clone());
    let failed = move |id: String, name: String, message: String| {
        if !refused.get() {
            let error = json!({ "name": name, "message": message });
            let event = json!([format!("execution.result.{id}"), error, null]);
            let _ = o.frame(Kind::Event, flatted::stringify(&event).as_bytes());
        }
    };
    host.set("failed", Function::new(ctx.clone(), failed)?)?;

    let w = work.clone();
    let finishing = move || {
        w.deadline.at_least(RESULT_TIME);
        !w.refused.get()
    };
    host.set("finishing", Function::new(ctx.clone(), finishing)?)?;
    let is_running = work.is_running.clone();
    host.set(
        "finished",
        Function::new(ctx.clone(), move || is_running.set(false))?,
    )
}
