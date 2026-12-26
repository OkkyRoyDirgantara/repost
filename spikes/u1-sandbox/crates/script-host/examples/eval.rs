//! Runs a script in a bare QuickJS, to tell engine behaviour from ours.
use rquickjs::{CatchResultExt, Context, Function, Runtime};

fn main() {
    let code = std::env::args().nth(1).unwrap_or_default();
    let rt = Runtime::new().expect("runtime");
    rt.set_memory_limit(512 << 20);
    let cx = Context::full(&rt).expect("context");
    cx.with(|ctx| {
        let print = Function::new(ctx.clone(), |s: String| println!("{s}")).expect("print");
        ctx.globals().set("print", print).expect("set");
        match ctx.eval::<rquickjs::Value, _>(code).catch(&ctx) {
            Ok(v) => println!("ok {:?}", v.type_of()),
            Err(e) => println!("uncaught {e}"),
        }
    });
}
