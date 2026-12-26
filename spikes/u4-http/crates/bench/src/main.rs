//! Measurements and comparisons of the spike. Each command prints its numbers.

mod case;
mod compare;
mod measure;

use std::path::PathBuf;
use std::time::Instant;

fn main() {
    engine_http::tls::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let number = |i: usize| arg(i).and_then(|a| a.parse().ok()).unwrap_or(0u64);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = measure::folder(&root);
    runtime.block_on(async {
        match arg(0) {
            Some("compare") => {
                let file = arg(1).unwrap_or("cases.json");
                compare::run(&root.join("reference"), file, arg(2)).await;
            }
            Some("overhead") => measure::overhead(&files).await,
            Some("certs") => {
                testkit::certs::Certs::new(&files.join("certs"));
            }
            Some("sink") => measure::sink(&files, arg(1) == Some("tls")).await,
            Some("upload") => {
                measure::upload(&files, number(1) as u16, arg(2).unwrap_or("http")).await;
            }
            Some("download") => measure::download(number(1) as u16).await,
            Some("pause") => {
                let (name, url) = (arg(1).unwrap_or("?"), arg(2).unwrap_or_default());
                measure::pause(name, url, number(3)).await;
            }
            Some("system-proxy") => system_proxy(),
            Some("lan-probe") => lan_probe(arg(1).unwrap_or_default()).await,
            other => eprintln!("unknown command {other:?}"),
        }
    });
}

/// Only reads. Prints the kind of the setting, not its addresses.
fn system_proxy() {
    let start = Instant::now();
    let config = engine_http::system_proxy::read();
    let time = start.elapsed();
    match config {
        Ok(config) => println!(
            "{} ({time:.2?})",
            engine_http::system_proxy::describe(&config)
        ),
        Err(err) => println!("{err} ({time:.2?})"),
    }
}

/// For the check of the local network permission: prints the error code of the system.
async fn lan_probe(address: &str) {
    let request = engine_http::Request::new("GET", &format!("http://{address}/"));
    let engine = engine_http::Engine::new(std::env::temp_dir());
    let (out, _events) = tokio::sync::mpsc::channel(100);
    let cancel = tokio_util::sync::CancellationToken::new();
    let summary = engine.send(&request, &out, &cancel).await;
    match summary.outcome {
        engine_http::Outcome::Failed(err) => println!(
            "{err}\nstage {:?}, kind {:?}, errno {:?}, hint {:?}",
            err.stage, err.kind, err.os_code, err.hint
        ),
        other => println!("{other:?}"),
    }
}
