//! Starts the two helper programs of a finished bundle and says whether each one locked
//! itself and proved it. `codesign --verify` says nothing about that.
//!
//! `cargo run -p api-scripts --example prove_lock -- <script-host> <web-host>`

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(script), Some(web), None) = (args.next(), args.next(), args.next()) else {
        eprintln!("usage: prove_lock <script-host> <web-host>");
        return ExitCode::FAILURE;
    };
    // The helpers start in a folder of their own, so a path from here would lead nowhere.
    let full = |path: std::ffi::OsString| std::path::absolute(&path).unwrap_or(path.into());
    let (script, web) = (full(script), full(web));
    let mut proven = true;
    for (name, started) in [
        ("script-host", api_scripts::process::start(&script)),
        // Without a page to show it opens no window.
        ("web-host", api_scripts::process::start_window(&web)),
    ] {
        match started {
            Ok(_) => println!("ok: {name} is locked"),
            Err(error) => {
                eprintln!("FAIL: {name}: {error}");
                proven = false;
            }
        }
    }
    if proven {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
