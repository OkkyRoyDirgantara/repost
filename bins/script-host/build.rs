//! Compiles the embedded JavaScript to QuickJS bytecode, which starts several
//! times faster than source. The bytecode is only valid for the exact engine
//! version, so it is built with the same crate and stays inside the program.

use rquickjs::{CatchResultExt, Context, Runtime, qjs};
use sha2::{Digest, Sha256};
use std::{env, error::Error, ffi::CString, fs, path::Path};

/// Libraries of others. They are what `tools/script-assets` makes, byte for byte, or the build
/// stops.
const LIBRARIES: [(&str, &str); 3] = [
    ("bridge", "uvm-bridge-client.js"),
    ("sandbox", "bootcode.browser.js"),
    ("codegen", "codegen.js"),
];
const HASHES: &str = "assets/SHA256SUMS";
/// `dist/handlebars.js` of the npm package handlebars 4.7.10, unchanged, with its hash.
const HANDLEBARS: (&str, &str) = (
    "src/js/handlebars.js",
    "5e25e8190da08af70e4ef544849e51c37a95125cacc86d4dbfca46cde9979af4",
);
const OWN: [(&str, &str); 3] = [
    ("prelude", "src/js/prelude.js"),
    ("runner", "src/js/runner.js"),
    ("pac", "src/js/pac.js"),
];

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=KEEP_SOURCE");
    println!("cargo:rerun-if-changed={HASHES}");
    let out = env::var("OUT_DIR")?;
    let write = |name: &str, source: Vec<u8>| -> Result<(), Box<dyn Error>> {
        let code = compile(name, source)?;
        Ok(fs::write(
            Path::new(&out).join(format!("{name}.qbc")),
            code,
        )?)
    };

    for (name, file) in OWN {
        println!("cargo:rerun-if-changed={file}");
        write(name, fs::read(file)?)?;
    }
    let (file, hash) = HANDLEBARS;
    println!("cargo:rerun-if-changed={file}");
    let source = fs::read_to_string(file)?;
    if sha256(source.as_bytes()) != hash {
        return Err(format!("{file} is not the file of the package").into());
    }
    // As a module of Node, so that it needs no global names: a script can have used them.
    let source = format!(
        "(function (module, exports) {{{source}\nreturn module.exports; }})({{ exports: {{}} }}, {{}})"
    );
    write("handlebars", source.into_bytes())?;

    let hashes = fs::read_to_string(HASHES)?;
    for (name, file) in LIBRARIES {
        let path = format!("assets/{file}");
        println!("cargo:rerun-if-changed={path}");
        let source = fs::read(&path)?;
        let hash = sha256(&source);
        if !hashes.lines().any(|line| line == format!("{hash}  {file}")) {
            return Err(format!("{path} is not the file of {HASHES}: its hash is {hash}").into());
        }
        write(name, source)?;
    }
    Ok(())
}

fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[allow(unsafe_code)] // rquickjs has no function that writes bytecode without the source text.
fn compile(name: &str, source: Vec<u8>) -> Result<Vec<u8>, Box<dyn Error>> {
    let rt = Runtime::new()?;
    rt.set_max_stack_size(0);
    let ctx = Context::full(&rt)?;
    ctx.with(|ctx| {
        let file = CString::new(format!("{name}.js"))?;
        let len = source.len();
        let source = CString::new(source)?;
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
                let error = Err::<(), _>(rquickjs::Error::Exception).catch(&ctx);
                return Err(format!("{name}: {error:?}").into());
            }
            let mut size = 0;
            let buf = qjs::JS_WriteObject(c, &mut size, func, write as i32);
            qjs::JS_FreeValue(c, func);
            if buf.is_null() {
                return Err(format!("{name}: cannot write bytecode").into());
            }
            let code = std::slice::from_raw_parts(buf, size as usize).to_vec();
            qjs::js_free(c, buf.cast());
            Ok(code)
        }
    })
}
