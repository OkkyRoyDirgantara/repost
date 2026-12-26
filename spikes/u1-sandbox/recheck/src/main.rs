//! recheck-sandbox <script-host> <body size, e.g. 100k or 5m> <code>
//! Runs one test script with the default limits (10 s) and prints what happened,
//! including the highest memory use of this (parent) process.
//! SCRIPT_S changes the script limit, ENGINE_MB the engine memory.
use script_engine::probe::{Probe, footprint, mb};
use serde_json::json;
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut probe = Probe::from_args()?;
    let var = |n: &str| std::env::var(n).ok().and_then(|v| v.parse::<usize>().ok());
    if let Some(v) = var("ENGINE_MB") {
        probe.limits.engine_memory = v << 20;
    }
    if let Some(v) = var("SCRIPT_S") {
        probe.limits.script = Duration::from_secs(v as u64);
    }
    let size = std::env::args().nth(2).unwrap_or_default();
    let digits: usize = size.trim_end_matches(char::is_alphabetic).parse()?;
    let size = digits << match size.chars().last() { Some('m') => 20, Some('k') => 10, _ => 0 };
    let code = std::env::args().nth(3).unwrap_or_default();
    let mut body = String::from("[");
    let mut i = 0;
    while body.len() < size {
        if i > 0 { body.push(','); }
        body += &format!(r#"{{"id":{i},"name":"item {i}","ok":true}}"#);
        i += 1;
    }
    body.push(']');
    let mut host = probe.host()?;
    let o = probe.run(&mut probe.runner(), &mut host, &code, Some(body.as_bytes()), json!({ "values": [] }));
    println!("{:.2} s, parent peak {:.0} MB, host peak {:.0} MB, lost {}, vars {}, console {:?}, tests {:?}, error {:?}", o.time.as_secs_f64(), mb(footprint(std::process::id()).1), mb(footprint(host.pid()).1), o.result.host_lost, o.result.environment.0.len(), o.console, o.tests.iter().take(5).map(|t| (t["name"].clone(), t["passed"].clone(), t["error"]["message"].clone())).collect::<Vec<_>>(), o.error());
    Ok(())
}
