//! The desktop program. Everything lives in `api-app`; this only starts it and says why if
//! it could not.

// Without this, Windows opens a console next to the window. A build for development keeps it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    match api_app::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            api_app::app::report_start_failure(&error);
            ExitCode::FAILURE
        }
    }
}
