//! Starts the helper programs of a finished package and says whether each one is locked and
//! proved it. `codesign --verify` says nothing about that.
//!
//! `cargo run -p api-scripts --example prove_lock -- <script-host> <web-host>`, and on Windows,
//! which has no `web-host` yet, `-- <script-host>`

use std::process::ExitCode;

use api_scripts::process;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(script), web, None) = (args.next(), args.next(), args.next()) else {
        return usage();
    };
    if web.is_some() == cfg!(windows) {
        return usage();
    }
    // The helpers start in a folder of their own, so a path from here would lead nowhere.
    let full = |path: std::ffi::OsString| std::path::absolute(&path).unwrap_or(path.into());
    let mut started = vec![("script-host", process::start(&full(script)))];
    if let Some(web) = web {
        // Without a page to show it opens no window.
        started.push(("web-host", process::start_window(&full(web))));
    }
    let mut proven = true;
    for (name, started) in started {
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

fn usage() -> ExitCode {
    let web = if cfg!(windows) { "" } else { " <web-host>" };
    eprintln!("usage: prove_lock <script-host>{web}");
    ExitCode::FAILURE
}
