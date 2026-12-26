//! QuickJS runtime, boot sequence and event loop.

use crate::deadline::Deadline;
use crate::memory::{self, EngineLimit, EngineMemory};
use crate::output::{self, Output, Work};
use crate::{bootcode, native, raw, timers::Timers};
use api_script_proto::{Frame, Kind, flatted, msg};
use rquickjs::{
    CatchResultExt, CaughtError, Context, Ctx, Function, Object, Persistent, Runtime, Value,
};
use std::{
    cell::{Cell, RefCell},
    mem::ManuallyDrop,
    rc::Rc,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

/// Extra time after the script limit before the engine is interrupted.
const INTERRUPT_GRACE: Duration = Duration::from_millis(500);
/// Limit for one answer of a tool.
const TOOL_LIMIT: Duration = Duration::from_secs(5);
/// Limit for work outside a script: boot, `initialize`, late replies.
const IDLE_LIMIT: Duration = Duration::from_secs(20);

type Rejections = Rc<RefCell<Vec<(Persistent<Value<'static>>, Persistent<Value<'static>>)>>>;

struct Host {
    out: Output,
    timers: Rc<RefCell<Timers>>,
    rejections: Rejections,
    work: Work,
    /// The engine was stopped at the deadline.
    interrupted: Rc<Cell<bool>>,
    memory: EngineLimit,
    /// Bytes from `BodyChunk` frames, waiting for the message that uses them.
    body: RefCell<Vec<u8>>,
    execute: Persistent<Function<'static>>,
    reply: Persistent<Function<'static>>,
    dispatch: Persistent<Function<'static>>,
    uncaught: Persistent<Function<'static>>,
    fire: Persistent<Function<'static>>,
    /// Not for the sandbox.
    tool: Option<Persistent<Function<'static>>>,
}

fn fault(reason: msg::FaultReason, message: impl Into<String>) -> msg::Fault {
    msg::Fault {
        reason,
        message: message.into(),
    }
}

fn describe(e: &CaughtError<'_>) -> String {
    match e {
        CaughtError::Exception(x) => format!(
            "{}\n{}",
            x.message().unwrap_or_default(),
            x.stack().unwrap_or_default()
        ),
        e => e.to_string(),
    }
}

/// Works until the application closes the pipe. A fault is the end of the process: the caller
/// reports it.
pub fn run(init: &msg::Init, rx: &Receiver<Frame>) -> Result<(), msg::Fault> {
    let start = Instant::now();
    let host_fault = |e: String| fault(msg::FaultReason::Host, e);
    let engine_fault = |e: rquickjs::Error| host_fault(format!("engine: {e}"));
    let deadline = Deadline::new(|| memory::exit(msg::EXIT_LATE));
    let work = Work {
        deadline: Rc::new(deadline.map_err(|e| host_fault(format!("thread: {e}")))?),
        is_running: Rc::default(),
        refused: Rc::default(),
    };
    let memory = EngineLimit::new(init.memory_limit);
    let rt = Runtime::new_with_alloc(EngineMemory::new(memory.clone(), work.refused.clone()))
        .map_err(engine_fault)?;
    // The process ends right after this function, so nothing is freed. It would take long after a
    // script that used much memory, and QuickJS ends the process when it was refused memory and
    // then finds objects that are left: the application would never learn the reason.
    let rt = ManuallyDrop::new(rt);
    rt.set_max_stack_size(init.stack_limit);

    let interrupted: Rc<Cell<bool>> = Rc::default();
    let (deadline, i, refused) = (
        work.deadline.handle(),
        interrupted.clone(),
        work.refused.clone(),
    );
    rt.set_interrupt_handler(Some(Box::new(move || {
        let late = deadline.is_over();
        if late {
            i.set(true);
        }
        late || refused.get()
    })));
    rt.set_loader(NoImports, NoImports);
    let rejections: Rejections = Rc::default();
    let r = rejections.clone();
    rt.set_host_promise_rejection_tracker(Some(Box::new(move |ctx, promise, reason, handled| {
        let mut r = r.borrow_mut();
        if handled {
            r.retain(|(p, _)| p.clone().restore(&ctx).map_or(true, |p| p != promise));
        } else {
            r.push((
                Persistent::save(&ctx, promise),
                Persistent::save(&ctx, reason),
            ));
        }
    })));

    let context = ManuallyDrop::new(Context::full(&rt).map_err(engine_fault)?);
    context.with(|ctx| {
        work.deadline.start(IDLE_LIMIT);
        let timers: Rc<RefCell<Timers>> = Rc::default();
        let parts = Parts {
            out: Output::new(work.deadline.clone(), timers.clone()),
            timers,
            work,
            interrupted,
            memory,
            rejections,
        };
        let host = boot(&ctx, init, parts).map_err(|m| host_fault(format!("boot: {m}")))?;
        let host = ManuallyDrop::new(host);
        let ready = msg::Ready {
            boot_us: start.elapsed().as_micros() as u64,
            heap_bytes: raw::heap_size(&ctx),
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
        Err(rquickjs::Exception::throw_type(
            ctx,
            &format!("Failed to resolve module specifier '{name}'"),
        ))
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

/// What the engine is made with and the host goes on with.
struct Parts {
    out: Output,
    timers: Rc<RefCell<Timers>>,
    work: Work,
    interrupted: Rc<Cell<bool>>,
    memory: EngineLimit,
    rejections: Rejections,
}

fn boot<'js>(ctx: &Ctx<'js>, init: &msg::Init, parts: Parts) -> Result<Host, String> {
    let step = |name: &'static str| move |e: CaughtError<'_>| format!("{name}: {}", describe(&e));
    let globals = ctx.globals();
    let timers = parts.timers;
    let is_muted = Rc::new(Cell::new(true));

    let natives = native::install(ctx, &timers, init.native).catch(ctx);
    let natives = natives.map_err(step("natives"))?;
    output::install(ctx, &natives, &parts.out, &is_muted, &parts.work)
        .catch(ctx)
        .map_err(step("output"))?;
    let bridge = bootcode::BRIDGE.run::<Value>(ctx).catch(ctx);
    bridge.map_err(step("bridge"))?;
    let prelude = || -> rquickjs::Result<Object<'js>> {
        let prelude: Function = bootcode::PRELUDE.run(ctx)?;
        let runner: Function = bootcode::RUNNER.run(ctx)?;
        let web: Object = prelude.call((natives.clone(), globals.clone()))?;
        let api = runner.call((natives, globals.clone(), web))?;
        for name in ["__uvm_dispatch", "__uvm_emit"] {
            globals.remove(name)?;
        }
        Ok(api)
    };
    let api = prelude().catch(ctx).map_err(step("prelude"))?;
    let is_tool = init.mode != msg::Mode::Sandbox;
    let program = match init.mode {
        msg::Mode::Sandbox => bootcode::SANDBOX,
        msg::Mode::Codegen => bootcode::CODEGEN,
        msg::Mode::Pac => bootcode::PAC,
    };
    program
        .run::<Value>(ctx)
        .catch(ctx)
        .map_err(step("program"))?;

    let get = |name: &'static str| -> Result<Persistent<Function<'static>>, String> {
        let f: Function = api.get(name).catch(ctx).map_err(step(name))?;
        Ok(Persistent::save(ctx, f))
    };
    let host = Host {
        out: parts.out,
        timers,
        rejections: parts.rejections,
        work: parts.work,
        interrupted: parts.interrupted,
        memory: parts.memory,
        body: RefCell::default(),
        execute: get("execute")?,
        reply: get("reply")?,
        dispatch: get("dispatch")?,
        uncaught: get("uncaught")?,
        fire: get("fire")?,
        tool: if is_tool { Some(get("tool")?) } else { None },
    };
    if is_tool {
        host.turn(ctx).map_err(|f| f.message)?;
        is_muted.set(false);
        return Ok(host);
    }
    // Run our own short script to reach the inside of the sandbox.
    let call = |name: &'static str| -> Result<Function<'js>, String> {
        api.get(name).catch(ctx).map_err(step(name))
    };
    call("collect")?
        .call::<_, ()>(())
        .catch(ctx)
        .map_err(step("collect"))?;
    host.turn(ctx).map_err(|f| f.message)?;
    if !call("collected")?
        .call::<_, bool>(())
        .catch(ctx)
        .map_err(step("collected"))?
    {
        return Err("the sandbox did not hand out its parts".into());
    }
    is_muted.set(false);
    Ok(host)
}

impl Host {
    fn send(&self, kind: Kind, payload: &[u8]) -> Result<(), msg::Fault> {
        self.out
            .frame(kind, payload)
            .map_err(|e| fault(msg::FaultReason::Host, format!("pipe: {e}")))
    }

    /// Turns the result of a call into the engine into "go on" or a fault.
    fn settle<'js, T>(
        &self,
        ctx: &Ctx<'js>,
        r: rquickjs::Result<T>,
    ) -> Result<Option<T>, msg::Fault> {
        let e = match r.catch(ctx) {
            Ok(v) => return Ok(Some(v)),
            Err(e) => e,
        };
        self.stopped()?;
        // An error outside any handler, for example a throw in a raw timer.
        let value = match e {
            CaughtError::Exception(x) => x.into_object().into_value(),
            CaughtError::Value(v) => v,
            CaughtError::Error(e) => {
                return Err(fault(msg::FaultReason::Host, format!("engine: {e}")));
            }
        };
        self.uncaught(ctx, value)?;
        Ok(None)
    }

    fn stopped(&self) -> Result<(), msg::Fault> {
        if self.work.refused.get() {
            return Err(fault(
                msg::FaultReason::OutOfMemory,
                "the script used too much memory",
            ));
        }
        if self.interrupted.get() {
            return Err(fault(
                msg::FaultReason::Interrupted,
                "sandbox not responding",
            ));
        }
        Ok(())
    }

    fn uncaught<'js>(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<(), msg::Fault> {
        // QuickJS' internal errors, such as "string too long", pass every `catch`
        // and `finally`. The script is dead then but would never report an end.
        if raw::is_uncatchable(&value) {
            let text = value
                .as_exception()
                .and_then(|e| e.message())
                .unwrap_or_default();
            return Err(fault(msg::FaultReason::Engine, text));
        }
        let told = self
            .uncaught
            .clone()
            .restore(ctx)
            .and_then(|f| f.call::<_, bool>((value.clone(),)));
        match told.catch(ctx) {
            Ok(true) => {}
            Err(_) => self.stopped()?,
            // Only while no script runs, for example during `initialize`.
            Ok(false) => {
                let text = value.as_exception().and_then(|e| e.message());
                let text = text.unwrap_or_else(|| "unknown error".into());
                let error =
                    serde_json::json!({ "type": "Error", "name": "Error", "message": text });
                let text = flatted::stringify(&serde_json::json!(["error", error]));
                self.send(Kind::Event, text.as_bytes())?;
            }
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
        let r = self
            .dispatch
            .clone()
            .restore(ctx)
            .and_then(|f| f.call::<_, ()>((text,)));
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
        let r = self
            .fire
            .clone()
            .restore(ctx)
            .and_then(|f| f.call::<_, ()>((id,)));
        self.settle(ctx, r)?;
        self.jobs(ctx)?;
        Ok(true)
    }

    /// Outside a script there is no script limit, so set a general one.
    fn limit_idle_work(&self) {
        if !self.work.is_running.get() {
            self.work.deadline.start(IDLE_LIMIT);
        }
    }

    fn serve(&self, ctx: &Ctx<'_>, rx: &Receiver<Frame>) -> Result<(), msg::Fault> {
        loop {
            self.fire_next(ctx)?;
            // Waiting for a script counts, because it may have broken what it waits for.
            if !self.work.is_running.get() {
                self.work.deadline.clear();
            }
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
                let m: msg::Execute = serde_json::from_slice(&frame.payload).map_err(bad)?;
                self.memory.for_script(m.memory_limit);
                self.work.is_running.set(true);
                let limit = Duration::from_millis(m.timeout_ms).saturating_add(INTERRUPT_GRACE);
                self.work.deadline.start(limit);
                self.structured(ctx, &self.execute, frame.payload, m.has_body)?;
            }
            Kind::Reply => {
                let m: msg::Reply = serde_json::from_slice(&frame.payload).map_err(bad)?;
                self.limit_idle_work();
                self.structured(ctx, &self.reply, frame.payload, m.has_body)?;
            }
            Kind::Tool => {
                let Some(f) = &self.tool else {
                    return Err(fault(msg::FaultReason::Host, "not in tool mode"));
                };
                self.work.deadline.start(TOOL_LIMIT);
                let r = f
                    .clone()
                    .restore(ctx)
                    .and_then(|f| f.call::<_, rquickjs::String>((ctx.json_parse(frame.payload)?,)))
                    .and_then(|s| s.to_string());
                if let Some(text) = self.settle(ctx, r)? {
                    self.send(Kind::ToolResult, text.as_bytes())?;
                }
            }
            k => {
                return Err(fault(
                    msg::FaultReason::Host,
                    format!("unexpected {k:?} frame"),
                ));
            }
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
