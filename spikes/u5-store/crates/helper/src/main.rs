//! Stand-in for `script-host`: echoes one line. The sandbox comes from the
//! entitlement in its signature, not from code. What the sandbox blocks is
//! tested in spike U1; here only the packaging is.
use std::io::BufRead;

fn main() {
    if let Some(Ok(line)) = std::io::stdin().lock().lines().next() {
        println!("{line}");
    }
}
