//! The few calls into QuickJS that rquickjs does not offer as safe functions.
//!
//! All of them take values that rquickjs keeps alive, and a [`Ctx`] exists only while the lock of
//! the engine is held.

use rquickjs::{Ctx, TypedArray, Value, qjs};
use std::mem::MaybeUninit;

/// Bytes of a typed array, or nothing when its buffer is detached. No JavaScript may run while
/// the bytes are borrowed.
pub fn slice<'a>(array: &'a TypedArray<'_, u8>) -> &'a [u8] {
    // SAFETY: the callers copy or read the bytes before they go back to the engine, so the buffer
    // cannot be resized or detached before the end of the borrow.
    unsafe { array.as_bytes() }.unwrap_or(&[])
}

/// Makes an object that is false and has the type "undefined", like `document.all`.
pub fn hide<'js>(ctx: &Ctx<'js>, object: &Value<'js>) {
    // SAFETY: only sets a flag of a live object, and does nothing for another value.
    unsafe { qjs::JS_SetIsHTMLDDA(ctx.as_raw().as_ptr(), object.as_raw()) };
}

/// An error of the engine itself, such as "string too long", which passes every `catch`.
pub fn is_uncatchable(value: &Value<'_>) -> bool {
    // SAFETY: only reads a flag of a live value.
    unsafe { qjs::JS_IsUncatchableError(value.as_raw()) }
}

/// The bytes that the engine has in use.
pub fn heap_size(ctx: &Ctx<'_>) -> u64 {
    let mut usage = MaybeUninit::<qjs::JSMemoryUsage>::zeroed();
    // SAFETY: the runtime of a live context is alive, too. The structure has only numbers, so
    // zeros are a valid value for whatever the call does not write.
    let usage = unsafe {
        let runtime = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
        qjs::JS_ComputeMemoryUsage(runtime, usage.as_mut_ptr());
        usage.assume_init()
    };
    usage.malloc_size.max(0) as u64
}
