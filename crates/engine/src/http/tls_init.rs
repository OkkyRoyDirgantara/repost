//! The one place with `unsafe` in this crate.

/// Stops OpenSSL from reading `openssl.cnf`.
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        const NO_LOAD_CONFIG: u64 = 0x80;
        // SAFETY: `OPENSSL_init_ssl` takes a flag word and an optional settings pointer. Null
        // is allowed for the pointer and means "no settings", so nothing of ours is read or
        // kept. The function is made to be the first OpenSSL call of a process and may be
        // called from any thread; `Once` also keeps two of our calls from running together.
        #[allow(unsafe_code)]
        unsafe {
            openssl_sys::OPENSSL_init_ssl(NO_LOAD_CONFIG, std::ptr::null());
        }
    });
}
