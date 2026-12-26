//! Application side of scripts: process control, limits, and the part of
//! postman-runtime that surrounds the sandbox (order, variables, requests).

pub mod collection;
pub mod cookies;
pub mod gate;
pub mod host;
pub mod http;
pub mod limits;
pub mod probe;
pub mod run;
pub mod scopes;
pub mod send;

/// Random UUID version 4 in text form.
pub fn uuid() -> String {
    let mut b = [0u8; 16];
    // A failing random source would be a broken system; an id of zeros is still unique per run only by luck, so say so.
    if getrandom::fill(&mut b).is_err() {
        eprintln!("no random source");
    }
    b[6] = b[6] & 15 | 64;
    b[8] = b[8] & 63 | 128;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}
