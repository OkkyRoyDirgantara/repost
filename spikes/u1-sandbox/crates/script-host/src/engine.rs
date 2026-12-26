//! QuickJS runtime, boot sequence and event loop.

use crate::{bootcode, memory::EngineMemory, native, timers::Timers};
use rquickjs::{
    CatchResultExt, CaughtError, Context, Ctx, Function, Object, Persistent, Runtime, Value,
};
use script_proto::{Frame, Kind, flatted, frame::write_frame, msg};
use std::{
    cell::{Cell, RefCell},
    io::{BufWriter, Stdout, Write},
    rc::Rc,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

/// Extra time after the script limit before the engine is interrupted.
const INTERRUPT_GRACE: Duration = Duration::from_millis(500);
/// Limit for one code snippet.
const TOOL_LIMIT: Duration = Duration::from_secs(5);
/// Limit for work outside a script: boot, `initialize`, late replies.
const IDLE_LIMIT: Duration = Duration::from_secs(20);

type Out = Rc<RefCell<BufWriter<Stdout>>>;
type Rejections = Rc<RefCell<Vec<(Persistent<Value<'static>>, Persistent<Value<'static>>)>>>;

struct Host {
    out: Out,
    timers: Rc<RefCell<Timers>>,
    rejections: Rejections,
    /// When the running script must be stopped.
    deadline: Rc<Cell<Option<Instant>>>,
    interrupted: Rc<Cell<bool>>,
    /// The engine asked for more memory than it may have.
    refused: Rc<Cell<bool>>,
    /// `deadline` holds the general limit, not one of a script.
    idle: Cell<bool>,
    /// Bytes from `BodyChunk` frames, waiting for the message that uses them.
    body: RefCell<Vec<u8>>,
    execute: Persistent<Function<'static>>,
    reply: Persistent<Function<'static>>,
    dispatch: Persistent<Function<'static>>,
    emit: Persistent<Function<'static>>,
    listens: Persistent<Function<'static>>,
    fire: Persistent<Function<'static>>,
    /// Only in codegen mode.
    tool: Option<Persistent<Function<'static>>>,
}

fn fault(reason: msg::FaultReason, message: impl Into<String>) -> msg::Fault {
    msg::Fault { reason, message: message.into() }
}

fn describe(e: &CaughtError<'_>) -> String {
    match e {
        CaughtError::Exception(x) => format!("{}\n{}", x.message().unwrap_or_default(), x.stack().unwrap_or_default()),
        e => e.to_string(),
    }
}

pub fn run(init: &msg::Init, rx: &Receiver<Frame>) -> Result<(), msg::Fault> {
    let start = Instant::now();
    let host_fault = |e: rquickjs::Error| fault(msg::FaultReason::Host, format!("engine: {e}"));
    let refused: Rc<Cell<bool>> = Rc::default();
    let rt = Runtime::new_with_alloc(EngineMemory::new(init.memory_limit, refused.clone())).map_err(host_fault)?;
    rt.set_max_stack_size(init.stack_limit);

    let deadline: Rc<Cell<Option<Instant>>> = Rc::default();
    let interrupted: Rc<Cell<bool>> = Rc::default();
    let (d, i, r) = (deadline.clone(), interrupted.clone(), refused.clone());
    rt.set_interrupt_handler(Some(Box::new(move || {
        let late = d.get().is_some_and(|t| Instant::now() >= t);
        if late {
            i.set(true);
        }
        late || r.get()
    })));
    rt.set_loader(NoImports, NoImports);
    let rejections: Rejections = Rc::default();
    let r = rejections.clone();
    rt.set_host_promise_rejection_tracker(Some(Box::new(move |ctx, promise, reason, handled| {
        let mut r = r.borrow_mut();
        if handled {
            r.retain(|(p, _)| p.clone().restore(&ctx).map_or(true, |p| p != promise));
        } else {
            r.push((Persistent::save(&ctx, promise), Persistent::save(&ctx, reason)));
        }
    })));

    let context = Context::full(&rt).map_err(host_fault)?;
    let timers: Rc<RefCell<Timers>> = Rc::default();
    let out: Out = Rc::new(RefCell::new(BufWriter::with_capacity(64 << 10, std::io::stdout())));

    context.with(|ctx| {
        deadline.set(Some(Instant::now() + IDLE_LIMIT));
        let host = boot(&ctx, init, &out, &timers, rejections, deadline, interrupted, refused)
            .map_err(|m| fault(msg::FaultReason::Host, format!("boot: {m}")))?;
        let ready = msg::Ready {
            boot_us: start.elapsed().as_micros() as u64,
            heap_bytes: rt_heap(&ctx),
        };
        host.send(Kind::Ready, &serde_json::to_vec(&ready).unwrap_or_default())?;
        if let Some(options) = &init.initialize {
            let text = flatted::stringify(&serde_json::json!(["initialize", options]));
            host.raw_event(&ctx, text)?;
        }
        host.serve(&ctx, rx)
    })
}

/// Refuses `import()` with the message a browser gives.
struct NoImports;

impl rquickjs::loader::Resolver for NoImports {
    fn resolve<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        _base: &str,
        name: &str,
        _attributes: Option<rquickjs::loader::ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        Err(rquickjs::Exception::throw_type(ctx, &format!("Failed to resolve module specifier '{name}'")))
    }
}

impl rquickjs::loader::Loader for NoImports {
    fn load<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<rquickjs::loader::ImportAttributes<'js>>,
    ) -> rquickjs::Result<rquickjs::Module<'js, rquickjs::module::Declared>> {
        Err(rquickjs::Error::new_loading(name))
    }
}

fn rt_heap(ctx: &Ctx<'_>) -> u64 {
    let mut usage = std::mem::MaybeUninit::uninit();
    unsafe {
        let rt = rquickjs::qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
        rquickjs::qjs::JS_ComputeMemoryUsage(rt, usage.as_mut_ptr());
        usage.assume_init().malloc_size.max(0) as u64
    }
}

#[allow(clippy::too_many_arguments)]
fn boot<'js>(
    ctx: &Ctx<'js>,
    init: &msg::Init,
    out: &Out,
    timers: &Rc<RefCell<Timers>>,
    rejections: Rejections,
    deadline: Rc<Cell<Option<Instant>>>,
    interrupted: Rc<Cell<bool>>,
    refused: Rc<Cell<bool>>,
) -> Result<Host, String> {
    let step = |name: &'static str| move |e: CaughtError<'_>| format!("{name}: {}", describe(&e));
    let globals = ctx.globals();

    let o = out.clone();
    let muted = Rc::new(Cell::new(true));
    let is_console = Rc::new(Cell::new(false));
    let (m, c) = (muted.clone(), is_console.clone());
    let emit = Function::new(ctx.clone(), move |ctx: Ctx<'js>, text: rquickjs::String<'js>| {
        if m.get() {
            return Ok(());
        }
        // Flatted text is well-formed: JSON.stringify escapes lone surrogates.
        let text = text.to_string()?;
        let kind = if c.get() { Kind::Console } else { Kind::Event };
        write_frame(&mut *o.borrow_mut(), kind, text.as_bytes())
            .map_err(|_| rquickjs::Exception::throw_message(&ctx, "script-host: pipe closed"))
    })
    .catch(ctx)
    .map_err(step("emit"))?;
    globals.set("__uvm_emit", emit).catch(ctx).map_err(step("emit"))?;

    bootcode::BRIDGE.run::<Value>(ctx).catch(ctx).map_err(step("bridge"))?;
    let prelude: Function = bootcode::PRELUDE
        .run(ctx)
        .catch(ctx)
        .map_err(step("prelude"))?;
    let natives = native::install(ctx, timers, init.native).catch(ctx).map_err(step("natives"))?;
    let set_kind = Function::new(ctx.clone(), move |on: bool| is_console.set(on)).catch(ctx).map_err(step("natives"))?;
    natives.set("console", set_kind).catch(ctx).map_err(step("natives"))?;
    let o = out.clone();
    let notice = Function::new(ctx.clone(), move |text: String| {
        // A closed pipe is noticed at the next event.
        let _ = write_frame(&mut *o.borrow_mut(), Kind::Notice, text.as_bytes());
    });
    natives.set("notice", notice).catch(ctx).map_err(step("natives"))?;
    // Called before the result of a script is sent. After a memory failure the
    // result is worthless, because the script may have died without an error.
    let (d, r) = (deadline.clone(), refused.clone());
    let finished = Function::new(ctx.clone(), move || {
        if !r.get() {
            d.set(None);
        }
        !r.get()
    }).catch(ctx).map_err(step("natives"))?;
    natives.set("finished", finished).catch(ctx).map_err(step("natives"))?;
    let api: Object = prelude.call((natives, globals.clone())).catch(ctx).map_err(step("prelude"))?;
    for name in ["__uvm_dispatch", "__uvm_emit"] {
        globals.remove(name).catch(ctx).map_err(step("cleanup"))?;
    }
    let codegen = init.mode == msg::Mode::Codegen;
    let program = if codegen { bootcode::CODEGEN } else { bootcode::SANDBOX };
    program.run::<Value>(ctx).catch(ctx).map_err(step("program"))?;

    let get = |name: &'static str| -> Result<Persistent<Function<'static>>, String> {
        let f: Function = api.get(name).catch(ctx).map_err(step(name))?;
        Ok(Persistent::save(ctx, f))
    };
    let host = Host {
        idle: Cell::new(true),
        body: RefCell::default(),
        execute: get("execute")?,
        reply: get("reply")?,
        out: out.clone(),
        timers: timers.clone(),
        rejections,
        deadline,
        interrupted,
        refused,
        dispatch: get("dispatch")?,
        emit: get("emit")?,
        listens: get("listens")?,
        fire: get("fire")?,
        tool: if codegen { Some(get("tool")?) } else { None },
    };
    if codegen {
        host.turn(ctx).map_err(|f| f.message)?;
        muted.set(false);
        return Ok(host);
    }
    // Run our own short script to reach the sandbox's `Buffer`.
    let call = |name: &'static str| -> Result<Function<'js>, String> { api.get(name).catch(ctx).map_err(step(name)) };
    call("collect")?.call::<_, ()>(()).catch(ctx).map_err(step("collect"))?;
    host.turn(ctx).map_err(|f| f.message)?;
    if !call("collected")?.call::<_, bool>(()).catch(ctx).map_err(step("collected"))? {
        return Err("the sandbox did not hand out its Buffer".into());
    }
    muted.set(false);
    Ok(host)
}

impl Host {
    fn send(&self, kind: Kind, payload: &[u8]) -> Result<(), msg::Fault> {
        write_frame(&mut *self.out.borrow_mut(), kind, payload)
            .map_err(|e| fault(msg::FaultReason::Host, format!("pipe: {e}")))
    }

    /// Turns the result of a call into the engine into "go on" or a fault.
    fn settle<'js, T>(&self, ctx: &Ctx<'js>, r: rquickjs::Result<T>) -> Result<Option<T>, msg::Fault> {
        let e = match r.catch(ctx) {
            Ok(v) => return Ok(Some(v)),
            Err(e) => e,
        };
        self.stopped()?;
        // An error outside any handler, for example a throw in a raw timer.
        let value = match e {
            CaughtError::Exception(x) => x.into_object().into_value(),
            CaughtError::Value(v) => v,
            CaughtError::Error(e) => return Err(fault(msg::FaultReason::Host, format!("engine: {e}"))),
        };
        self.uncaught(ctx, value)?;
        Ok(None)
    }

    fn stopped(&self) -> Result<(), msg::Fault> {
        if self.refused.get() {
            return Err(fault(msg::FaultReason::OutOfMemory, "the script used too much memory"));
        }
        if self.interrupted.get() {
            return Err(fault(msg::FaultReason::Interrupted, "sandbox not responding"));
        }
        Ok(())
    }

    fn uncaught<'js>(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<(), msg::Fault> {
        // QuickJS' internal errors, such as "string too long", pass every `catch`
        // and `finally`. The script is dead then but would never report an end.
        // SAFETY: only reads a flag of a live value.
        if unsafe { rquickjs::qjs::JS_IsUncatchableError(value.as_raw()) } {
            let text = value.as_exception().and_then(|e| e.message()).unwrap_or_default();
            return Err(fault(msg::FaultReason::Engine, text));
        }
        let name = "uncaughtException";
        let listening = self.listens.clone().restore(ctx).and_then(|f| f.call::<_, bool>((name,)));
        if listening.unwrap_or(false) {
            let r = self.emit.clone().restore(ctx).and_then(|f| f.call::<_, ()>((vec![name.into_value(ctx)?, value],)));
            if r.catch(ctx).is_err() {
                self.stopped()?;
            }
        } else {
            let text = value.as_exception().and_then(|e| e.message()).unwrap_or_else(|| "unknown error".into());
            let text = flatted::stringify(&serde_json::json!(["error", {"type": "Error", "name": "Error", "message": text}]));
            self.send(Kind::Event, text.as_bytes())?;
        }
        Ok(())
    }

    /// Runs promise jobs until none is left, then reports unhandled rejections.
    fn jobs(&self, ctx: &Ctx<'_>) -> Result<(), msg::Fault> {
        loop {
            // The engine polls the interrupt handler itself while bytecode runs;
            // `drain_jobs` returns at the first job that fails.
            while let Err(e) = ctx.drain_jobs() {
                self.stopped()?;
                if let Ok(v) = e.into_value(ctx) {
                    self.uncaught(ctx, v)?;
                }
            }
            self.stopped()?;
            let lost = std::mem::take(&mut *self.rejections.borrow_mut());
            if lost.is_empty() {
                return Ok(());
            }
            for (_, reason) in lost {
                if let Ok(v) = reason.restore(ctx) {
                    self.uncaught(ctx, v)?;
                }
            }
        }
    }

    fn raw_event(&self, ctx: &Ctx<'_>, text: String) -> Result<(), msg::Fault> {
        let r = self.dispatch.clone().restore(ctx).and_then(|f| f.call::<_, ()>((text,)));
        self.settle(ctx, r)?;
        self.jobs(ctx)
    }

    /// Runs promise jobs and every timer that is due now.
    fn turn(&self, ctx: &Ctx<'_>) -> Result<(), msg::Fault> {
        self.jobs(ctx)?;
        while self.fire_next(ctx)? {}
        Ok(())
    }

    fn fire_next(&self, ctx: &Ctx<'_>) -> Result<bool, msg::Fault> {
        let id = self.timers.borrow_mut().pop(Instant::now());
        let Some(id) = id else { return Ok(false) };
        self.limit_idle_work();
        let r = self.fire.clone().restore(ctx).and_then(|f| f.call::<_, ()>((id,)));
        self.settle(ctx, r)?;
        self.jobs(ctx)?;
        Ok(true)
    }

    /// Outside a script there is no script limit, so set a general one.
    fn limit_idle_work(&self) {
        if self.deadline.get().is_none() {
            self.deadline.set(Some(Instant::now() + IDLE_LIMIT));
            self.idle.set(true);
        }
    }

    fn serve(&self, ctx: &Ctx<'_>, rx: &Receiver<Frame>) -> Result<(), msg::Fault> {
        loop {
            self.fire_next(ctx)?;
            if self.idle.replace(false) {
                self.deadline.set(None);
            }
            self.out.borrow_mut().flush().map_err(|e| fault(msg::FaultReason::Host, format!("pipe: {e}")))?;
            let due = self.timers.borrow_mut().next_due();
            let frame = match due {
                Some(t) => match rx.recv_timeout(t.saturating_duration_since(Instant::now())) {
                    Ok(f) => f,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                },
                None => match rx.recv() {
                    Ok(f) => f,
                    Err(_) => return Ok(()),
                },
            };
            self.handle(ctx, frame)?;
        }
    }

    fn handle(&self, ctx: &Ctx<'_>, frame: Frame) -> Result<(), msg::Fault> {
        let bad = |e: serde_json::Error| fault(msg::FaultReason::Host, format!("bad frame: {e}"));
        match frame.kind {
            Kind::BodyChunk => {
                let mut body = self.body.borrow_mut();
                if body.is_empty() {
                    *body = frame.payload;
                } else {
                    body.extend_from_slice(&frame.payload);
                }
                return Ok(());
            }
            Kind::RawEvent => {
                self.limit_idle_work();
                let text = String::from_utf8(frame.payload)
                    .map_err(|_| fault(msg::FaultReason::Host, "event is not UTF-8"))?;
                self.raw_event(ctx, text)?;
            }
            Kind::Execute => {
                let m: msg::ExecuteHead = serde_json::from_slice(&frame.payload).map_err(bad)?;
                self.idle.set(false);
                self.deadline.set(Some(Instant::now() + Duration::from_millis(m.timeout_ms) + INTERRUPT_GRACE));
                self.structured(ctx, &self.execute, frame.payload, m.has_body)?;
            }
            Kind::Reply => {
                let m: msg::ReplyHead = serde_json::from_slice(&frame.payload).map_err(bad)?;
                self.limit_idle_work();
                self.structured(ctx, &self.reply, frame.payload, m.has_body)?;
            }
            Kind::Tool => {
                let Some(f) = &self.tool else { return Err(fault(msg::FaultReason::Host, "not in tool mode")) };
                self.idle.set(true);
                self.deadline.set(Some(Instant::now() + TOOL_LIMIT));
                let r = f.clone().restore(ctx).and_then(|f| f.call::<_, rquickjs::String>((ctx.json_parse(frame.payload)?,))).and_then(|s| s.to_string());
                if let Some(text) = self.settle(ctx, r)? {
                    self.send(Kind::ToolResult, text.as_bytes())?;
                }
            }
            k => return Err(fault(msg::FaultReason::Host, format!("unexpected {k:?} frame"))),
        }
        Ok(())
    }

    fn structured<'js>(
        &self,
        ctx: &Ctx<'js>,
        f: &Persistent<Function<'static>>,
        json: Vec<u8>,
        has_body: bool,
    ) -> Result<(), msg::Fault> {
        let call = || {
            let message = ctx.json_parse(json)?;
            let body = if has_body {
                let bytes = std::mem::take(&mut *self.body.borrow_mut());
                Some(rquickjs::TypedArray::new(ctx.clone(), bytes)?)
            } else {
                None
            };
            f.clone().restore(ctx)?.call::<_, ()>((message, body))
        };
        self.settle(ctx, call())?;
        self.jobs(ctx)
    }
}

trait IntoJs<'js> {
    fn into_value(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>>;
}

impl<'js> IntoJs<'js> for &str {
    fn into_value(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
        Ok(rquickjs::String::from_str(ctx.clone(), self)?.into_value())
    }
}
