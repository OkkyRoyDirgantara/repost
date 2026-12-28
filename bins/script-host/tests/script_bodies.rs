//! Bodies of responses: bytes that arrive unchanged, from memory and from a file, up to the limit
//! of 50 MB.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_scripts::ResponseBody;
use script_common::Bench;
use std::path::PathBuf;
use std::sync::Arc;

struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The start of the names of the files that this process writes.
fn prefix() -> String {
    format!("script-test-file-{}-", std::process::id())
}

fn file(bytes: &[u8]) -> ResponseBody {
    let path = std::env::temp_dir().join(format!("{}{}", prefix(), api_scripts::uuid()));
    std::fs::write(&path, bytes).unwrap();
    let keep = Arc::new(TempFile(path.clone()));
    ResponseBody::File {
        path,
        len: bytes.len() as u64,
        keep: Some(keep),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn bytes_arrive_unchanged() {
    let bench = Bench::new();
    let all: Vec<u8> = (0..=255).cycle().take(3 << 20).collect();
    let code = "
        const b = pm.response.stream;
        let wrong = 0;
        for (let i = 0; i < b.length; i++) if (b[i] !== i % 256) wrong++;
        console.log(b.length, wrong, pm.response.responseSize, Buffer.isBuffer(b), b.toString('hex', 254, 258));";
    for body in [ResponseBody::Memory(all.clone().into()), file(&all)] {
        let outcome = bench.with_body(code, body).await.fine();
        assert_eq!(outcome.logs(), ["3145728 0 3145728 true feff0001"]);
    }
    let code = "console.log(pm.response.text(), pm.response.responseSize)";
    for text in ["", "a", "héllo \u{1f600}"] {
        let outcome = bench
            .with_body(code, ResponseBody::Memory(text.to_owned().into()))
            .await
            .fine();
        assert_eq!(outcome.logs(), [format!("{text} {}", text.len())]);
    }
}

/// Tests never run on a part of a body, or on none.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_gone_or_too_short_stops_the_script() {
    let bench = Bench::new();
    let code = "console.log(pm.response.text().length); pm.test('t', () => {});";
    let gone = |len| ResponseBody::File {
        path: std::env::temp_dir().join("script-test-that-is-not-there"),
        len,
        keep: None,
    };
    let ResponseBody::File { path, keep, .. } = file(&[b'x'; 300_000]) else {
        panic!()
    };
    let short = ResponseBody::File {
        path,
        len: 300_001,
        keep,
    };
    for body in [gone(0), gone(5), short] {
        let outcome = bench.with_body(code, body).await;
        assert_eq!(outcome.error(), "Error: the script process ended");
        assert!(outcome.logs().is_empty() && outcome.tests().is_empty());
        // The deadline did not have to end it.
        assert!(outcome.time < std::time::Duration::from_secs(3));
    }
    bench.pre("1").await.fine();
}

#[tokio::test(flavor = "multi_thread")]
async fn large_bodies_that_are_no_text() {
    let mut bench = Bench::new();
    bench.limits.script = std::time::Duration::from_secs(60);
    // Every byte, but never in the order of a character.
    let bytes: Vec<u8> = (0..50_u32 << 20)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let sum = bytes.iter().map(|b| u64::from(*b)).sum::<u64>();
    let code = "
        const b = pm.response.stream; let sum = 0;
        for (let i = 0; i < b.length; i++) sum += b[i];
        console.log(b.length, sum, pm.response.text().length > 0, pm.response.responseSize);
        pm.test('no json', () => pm.expect(() => pm.response.json()).to.throw());";
    let len = bytes.len();
    let outcome = bench.with_body(code, file(&bytes)).await.fine();
    println!("BODY 50 MB of bytes: {:.1} s", outcome.time.as_secs_f64());
    assert_eq!(outcome.logs(), [format!("{len} {sum} true {len}")]);
    assert_eq!(outcome.tests(), ["ok no json"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_body_as_large_as_scripts_may_read() {
    let mut bench = Bench::new();
    // This is about memory. The usual limit of ten seconds would only measure the computer.
    bench.limits.script = std::time::Duration::from_secs(60);
    let row = r#"{"id":123456,"name":"a name","tags":["one","two"],"price":12.5},"#;
    let rows = (50 << 20) / row.len() - 1;
    let json = format!("[{}{{}}]", row.repeat(rows));
    assert!(json.len() <= 50 << 20);
    let code = "const list = pm.response.json(); console.log(list.length, list[5].name, pm.response.text().length);";
    let outcome = bench.with_body(code, file(json.as_bytes())).await.fine();
    println!("BODY 50 MB of JSON: {:.1} s", outcome.time.as_secs_f64());
    assert_eq!(
        outcome.logs(),
        [format!("{} a name {}", rows + 1, json.len())]
    );
    // The files are gone with the last user.
    let mut files = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
    assert!(!files.any(|file| {
        file.file_name().to_string_lossy().starts_with(&prefix())
            && std::fs::metadata(file.path()).is_ok_and(|m| m.len() == json.len() as u64)
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_body_gives_more_memory() {
    let bench = Bench::new();
    let code = "const a = []; for (let i = 0; i < 7; i++) a.push(new Uint8Array(100 << 20)); console.log(a.length)";
    let small = bench
        .with_body(code, ResponseBody::Memory(vec![b'x'; 19 << 20].into()))
        .await;
    assert_eq!(small.error(), "Error: the script used too much memory");
    let large = bench
        .with_body(code, ResponseBody::Memory(vec![b'x'; 21 << 20].into()))
        .await;
    assert_eq!(
        (large.error(), large.logs()),
        (String::new(), vec!["7".into()])
    );
}
