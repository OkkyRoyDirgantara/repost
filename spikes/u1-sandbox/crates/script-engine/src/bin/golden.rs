//! golden <script-host> <collection.json> <environment.json> <port> <out.json>
//! Runs a collection through our order logic and writes the same record that
//! `golden/record.js` makes with postman-runtime.

use script_engine::{collection, host::Host, limits::Limits, run::Runner, scopes::{Scope, Scopes}};
use script_proto::msg;
use serde_json::{Value, json};
use std::{fs, io::{Read, Write}, net::TcpStream, path::PathBuf, time::Duration};

type Any = Box<dyn std::error::Error>;

fn main() -> Result<(), Any> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [program, file, env, port, out] = args.as_slice() else {
        return Err("usage: golden <script-host> <collection> <environment> <port> <out>".into());
    };
    let doc: Value = serde_json::from_slice(&fs::read(file)?)?;
    let env: Value = serde_json::from_slice(&fs::read(env)?)?;
    let items = collection::items(&doc);
    let mut scopes = Scopes {
        environment: Scope::from_values(&env["values"]).named(env["id"].as_str(), env["name"].as_str()),
        globals: Scope::from_values(&json!([{ "key": "port", "value": port }])),
        collection: Scope::from_values(&doc["variable"]),
        ..Default::default()
    };
    if scopes.collection.get("p").is_some() {
        scopes.collection.set("p", json!(port), None);
    }
    let limits = Limits { script: Duration::from_secs(5), ..Default::default() };
    let program = PathBuf::from(program).canonicalize()?;
    let l = limits.clone();
    let new_host = move || {
        let init = msg::Init { mode: msg::Mode::Sandbox, memory_limit: l.engine_memory, stack_limit: l.engine_stack, initialize: Some(json!({})), native: true };
        let mut h = Host::start(&program, &init, &l)?;
        h.wait_ready(Duration::from_secs(10))?;
        Ok(h)
    };
    let mut runner = Runner::new(limits);
    runner.run_all(&items, &mut scopes, &new_host)?;

    let mut s = TcpStream::connect(("127.0.0.1", port.parse::<u16>()?))?;
    s.write_all(b"GET /__log HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")?;
    let mut text = String::new();
    s.read_to_string(&mut text)?;
    // The record may arrive in chunks; keep only what lies between the outer brackets.
    let body = text.split_once("\r\n\r\n").map(|t| t.1).unwrap_or_default();
    let joined = unchunk(body);
    let sent: Value = serde_json::from_str(&joined)?;

    let vars = |s: &Scope| s.0.iter().map(|v| json!({ "key": v.key, "value": v.value, "disabled": v.disabled })).collect::<Vec<_>>();
    let record = json!({
        "error": null,
        "events": runner.log,
        "environment": vars(&scopes.environment),
        "globals": vars(&scopes.globals),
        "collectionVariables": vars(&scopes.collection),
        "sent": sent,
    });
    fs::write(out, serde_json::to_vec_pretty(&record)?)?;
    Ok(())
}

fn unchunk(body: &str) -> String {
    if body.starts_with('[') {
        return body.to_owned();
    }
    let (mut out, mut rest) = (String::new(), body);
    while let Some((size, tail)) = rest.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else { break };
        if n == 0 || n > tail.len() {
            break;
        }
        out.push_str(&tail[..n]);
        rest = tail[n..].trim_start_matches("\r\n");
    }
    out
}
