//! Deterministic test data. Nothing here is copied from a real API.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures-big")
}

pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const WORDS: &[&str] = &[
    "order", "invoice", "gateway", "pending", "customer", "shipment", "alpha", "retry", "webhook",
    "ledger", "north", "harbor", "copper", "violet", "signal", "matrix",
];
const WIDE: &[&str] = &[
    "café",
    "naïve",
    "订单完成",
    "東京都",
    "🙂 ok",
    "Überprüfung",
];

/// Minified JSON of at least `bytes` bytes: `{"items":[...],"count":n}`.
pub fn minified(bytes: usize) -> String {
    let mut r = Random::new(7);
    let mut out = String::with_capacity(bytes + 1024);
    out.push_str("{\"items\":[");
    let mut n = 0u64;
    while out.len() < bytes {
        if n > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"id\":{},\"uuid\":\"{:016x}{:016x}\",\"active\":{},\"score\":{}.{:03},\"name\":\"{} {}\",\"note\":",
            n,
            r.next(),
            r.next(),
            r.below(2) == 0,
            r.below(1000),
            r.below(1000),
            WORDS[r.below(16) as usize],
            WORDS[r.below(16) as usize],
        );
        match r.below(10) {
            0 => out.push_str("null"),
            1 => {
                let _ = write!(out, "\"{}\"", WIDE[r.below(6) as usize]);
            }
            _ => {
                out.push('"');
                for i in 0..r.below(12) + 1 {
                    if i > 0 {
                        out.push(' ');
                    }
                    out.push_str(WORDS[r.below(16) as usize]);
                }
                out.push('"');
            }
        }
        out.push_str(",\"tags\":[");
        for i in 0..r.below(5) {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"{}\"", WORDS[r.below(16) as usize]);
        }
        let _ = write!(
            out,
            "],\"pos\":{{\"lat\":-{}.{:06},\"lon\":{}.{:06}}}}}",
            r.below(90),
            r.below(1_000_000),
            r.below(180),
            r.below(1_000_000)
        );
        n += 1;
    }
    let _ = write!(out, "],\"count\":{n}}}");
    out
}

/// Formatted JSON of about `bytes` bytes.
pub fn formatted(bytes: usize) -> String {
    let min = minified(bytes / 100 * 66);
    bigtext_core::json_format::format_str(&min, 2, false).unwrap_or(min)
}

/// One line without any structure: printable ASCII only.
pub fn ascii_line(bytes: usize) -> String {
    let mut r = Random::new(11);
    let mut out = String::with_capacity(bytes + 32);
    while out.len() < bytes {
        let _ = write!(out, "{:016x}", r.next());
        out.push_str(if r.below(4) == 0 { " needle " } else { "-" });
    }
    out.truncate(bytes);
    out
}

/// One line that mixes scripts and widths.
pub fn wide_line(bytes: usize) -> String {
    let mut r = Random::new(13);
    let mut out = String::with_capacity(bytes + 32);
    while out.len() < bytes {
        out.push_str(WIDE[r.below(6) as usize]);
        out.push(' ');
        out.push_str(WORDS[r.below(16) as usize]);
        out.push(' ');
    }
    out
}

pub const MB: usize = 1_000_000;

/// Writes `name` once and returns its path.
pub fn file(name: &str, make: impl FnOnce() -> String) -> std::io::Result<PathBuf> {
    let dir = dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    if !path.exists() {
        std::fs::write(&path, make())?;
    }
    Ok(path)
}

pub fn json_100_one_line() -> std::io::Result<PathBuf> {
    file("json-100mb-one-line.json", || minified(100 * MB))
}

pub fn json_100_formatted() -> std::io::Result<PathBuf> {
    file("json-100mb-formatted.json", || formatted(100 * MB))
}

pub fn ascii_100_one_line() -> std::io::Result<PathBuf> {
    file("text-100mb-one-line.txt", || ascii_line(100 * MB))
}

pub fn wide_100_one_line() -> std::io::Result<PathBuf> {
    file("wide-100mb-one-line.txt", || wide_line(100 * MB))
}

pub fn json_10_one_line() -> std::io::Result<PathBuf> {
    file("json-10mb-one-line.json", || minified(10 * MB))
}
