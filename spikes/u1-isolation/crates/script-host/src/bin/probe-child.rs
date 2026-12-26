//! A second program without entitlements. Reads a plan on stdin, prints the results.
//! Started by the sandboxed host it shows what a child can do; started by the runner it is
//! the control that shows every attack works when there is no sandbox.
use std::io;

fn main() -> io::Result<()> {
    let plan = serde_json::from_reader(io::stdin().lock())?;
    serde_json::to_writer(io::stdout().lock(), &script_host::probes::run_all(&plan))?;
    Ok(())
}
