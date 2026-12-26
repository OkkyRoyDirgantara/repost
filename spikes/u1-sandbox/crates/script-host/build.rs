//! Compiles the embedded JavaScript to QuickJS bytecode, which starts several
//! times faster than source. The bytecode is only valid for the exact engine
//! version, so it is built with the same crate and stays inside the program.

use rquickjs::{CatchResultExt, Context, Runtime, qjs};
use std::{env, ffi::CString, fs, path::Path};

const FILES: [(&str, &str); 4] = [
    ("prelude", "src/js/prelude.js"),
    ("bridge", "../../assets/uvm-bridge-client.js"),
    ("sandbox", "../../assets/bootcode.browser.js"),
    ("codegen", "../../assets/codegen.js"),
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=KEEP_SOURCE");
    let out = env::var("OUT_DIR").expect("OUT_DIR");
    for (name, path) in FILES {
        println!("cargo:rerun-if-changed={path}");
        let source = fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let code = compile(name, source);
        fs::write(Path::new(&out).join(format!("{name}.qbc")), code).expect("write bytecode");
    }
}

fn compile(name: &str, source: Vec<u8>) -> Vec<u8> {
    let rt = Runtime::new().expect("runtime");
    rt.set_max_stack_size(0);
    let ctx = Context::full(&rt).expect("context");
    ctx.with(|ctx| {
        let file = CString::new(format!("{name}.js")).expect("name");
        let len = source.len();
        let source = CString::new(source).expect("no NUL in source");
        // Keep line numbers but drop the source text: QuickJS stores a copy for
        // every nested function, which triples the heap.
        let mut write = qjs::JS_WRITE_OBJ_BYTECODE;
        if env::var_os("KEEP_SOURCE").is_none() {
            write |= qjs::JS_WRITE_OBJ_STRIP_SOURCE;
        }
        // SAFETY: plain FFI calls on a live context; every value and buffer is
        // freed below, and `source` outlives the call.
        unsafe {
            let c = ctx.as_raw().as_ptr();
            let flags = qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY;
            let func = qjs::JS_Eval(c, source.as_ptr(), len as _, file.as_ptr(), flags as i32);
            if qjs::JS_IsException(func) {
                let e = Err::<(), _>(rquickjs::Error::Exception).catch(&ctx);
                panic!("{name}: {e:?}");
            }
            let mut size = 0;
            let buf = qjs::JS_WriteObject(c, &mut size, func, write as i32);
            assert!(!buf.is_null(), "{name}: cannot write bytecode");
            let code = std::slice::from_raw_parts(buf, size as usize).to_vec();
            qjs::js_free(c, buf.cast());
            qjs::JS_FreeValue(c, func);
            code
        }
    })
}
