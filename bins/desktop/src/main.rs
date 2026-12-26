//! The desktop program. Everything lives in `api-app`; this only starts it and says why if
//! it could not.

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
