//! The JavaScript embedded in the program, as bytecode made by `build.rs`.
//! The sandbox source file itself is unmodified.

use rquickjs::{Ctx, FromJs, Result, Value, qjs};

pub struct Program(&'static [u8]);

pub const PRELUDE: Program = Program(include_bytes!(concat!(env!("OUT_DIR"), "/prelude.qbc")));
pub const BRIDGE: Program = Program(include_bytes!(concat!(env!("OUT_DIR"), "/bridge.qbc")));
pub const SANDBOX: Program = Program(include_bytes!(concat!(env!("OUT_DIR"), "/sandbox.qbc")));
/// Runs scripts in the sandbox and says what they did.
pub const RUNNER: Program = Program(include_bytes!(concat!(env!("OUT_DIR"), "/runner.qbc")));
/// Gives the object of Handlebars, for `pm.visualizer`.
pub const HANDLEBARS: Program =
    Program(include_bytes!(concat!(env!("OUT_DIR"), "/handlebars.qbc")));
/// `postman-code-generators`, bundled by `tools/script-assets`.
pub const CODEGEN: Program = Program(include_bytes!(concat!(env!("OUT_DIR"), "/codegen.qbc")));

/// Our tool for files that find the proxy of an address.
pub const PAC: Program = Program(include_bytes!(concat!(env!("OUT_DIR"), "/pac.qbc")));

impl Program {
    /// Loads and runs the program as a sloppy global script.
    pub fn run<'js, V: FromJs<'js>>(&self, ctx: &Ctx<'js>) -> Result<V> {
        // SAFETY: the bytes come from our own build and are part of the signed
        // program, so `JS_ReadObject` never sees foreign data. `JS_EvalFunction`
        // takes ownership of `func`. Both run while the engine lock is held.
        let value = unsafe {
            let c = ctx.as_raw().as_ptr();
            let func = qjs::JS_ReadObject(
                c,
                self.0.as_ptr(),
                self.0.len() as _,
                qjs::JS_READ_OBJ_BYTECODE as i32,
            );
            if qjs::JS_IsException(func) {
                return Err(rquickjs::Error::Exception);
            }
            let result = qjs::JS_EvalFunction(c, func);
            if qjs::JS_IsException(result) {
                return Err(rquickjs::Error::Exception);
            }
            Value::from_raw(ctx.clone(), result)
        };
        V::from_js(ctx, value)
    }
}
