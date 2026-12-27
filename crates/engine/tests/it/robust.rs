//! What must not get lost, what must not leak, and what must stay small when the server, the
//! network or the disk does not play along.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use api_core::json;
use api_core::vars::Variable;
use api_engine::{
    Engine, EngineEvent, ExecutionContext, FileAccess as _, GrantedFiles, PausedId, ResumeTarget,
    SendOutcome, SendSummary, Stage, codes,
};
use api_testkit::certs::Certs;
use api_testkit::recorder::{Recorder, Reply};
use api_testkit::slow::{drip, impatient, pattern};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::folder;

const MASK: &str = api_engine::mask::MASK;

/// An empty folder of its own.
fn fresh(name: &str) -> PathBuf {
    let path = folder(name);
    std::fs::remove_dir_all(&path).expect("remove");
    folder(name)
}

fn files_in(path: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(path).expect("read");
    let mut names: Vec<String> = entries
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn context(text: &str) -> ExecutionContext {
    ExecutionContext::new(json::parse(text).expect("item"))
}

fn get(url: &str) -> ExecutionContext {
    context(&format!(r#"{{"request": {{"url": "{url}"}}}}"#))
}

fn secret(key: &str, value: &str) -> Variable {
    Variable {
        key: key.into(),
        value: value.into(),
        enabled: true,
        secret: true,
        locked: false,
    }
}

async fn send_with(
    engine: &Engine,
    ctx: ExecutionContext,
    cancel: CancellationToken,
) -> (SendSummary, Vec<EngineEvent>) {
    let (out, mut events) = mpsc::channel(1000);
    let summary = engine.send(ctx, out, cancel).await;
    let mut list = Vec::new();
    while let Ok(event) = events.try_recv() {
        list.push(event);
    }
    (summary, list)
}

async fn send(engine: &Engine, ctx: ExecutionContext) -> (SendSummary, Vec<EngineEvent>) {
    send_with(engine, ctx, CancellationToken::new()).await
}

fn cancel_after(time: Duration) -> CancellationToken {
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(time).await;
        stop.cancel();
    });
    cancel
}

fn paused(summary: &SendSummary) -> PausedId {
    match summary.outcome {
        SendOutcome::TooLarge {
            paused: Some(id), ..
        } => id,
        ref other => panic!("not paused: {other:?}"),
    }
}

fn body(summary: &SendSummary) -> Vec<u8> {
    let body = summary.body.as_ref().expect("a body");
    body.body.read_all().expect("read").to_vec()
}

/// The part of a body that was there when the user cancelled, or when the time was over, is
/// still shown, from memory as well as from a file.
#[tokio::test]
async fn cancel_and_timeout_keep_the_received_part() {
    for (size, name) in [(1 << 20, "memory"), (7 << 20, "file")] {
        let data = pattern(size);
        let head = format!(
            "HTTP/1.1 200 OK\r\nX-A: 1\r\nContent-Length: {}\r\n\r\n",
            size * 2
        );
        let server = drip(
            &head,
            vec![data.clone(), vec![0; 10]],
            Duration::from_millis(100),
        )
        .await;
        let slow = drip(
            &head,
            vec![data.clone(), vec![0; 10]],
            Duration::from_millis(900),
        )
        .await;
        let bodies = fresh(&format!("kept-{name}"));
        let engine = Engine::new(bodies.clone());

        // Everything but the last bytes is there after 100 ms, and those come 900 ms later.
        let cancel = cancel_after(Duration::from_millis(1400));
        let (summary, _) = send_with(&engine, get(&slow.url("/")), cancel).await;
        assert_eq!(summary.outcome, SendOutcome::Cancelled, "{name}");
        assert_eq!(summary.cancelled_at, Some(Stage::Download));
        assert!(body(&summary) == data, "{name}: {}", body(&summary).len());
        assert!(!summary.body.as_ref().expect("body").complete);
        assert_eq!(
            summary.head.as_ref().and_then(|h| h.header("x-a")),
            Some("1")
        );
        assert!(summary.timings.download >= Duration::from_millis(400));
        drop(summary);

        let mut ctx = get(&slow.url("/"));
        ctx.settings.request.timeout_ms = 1400;
        let (summary, _) = send(&engine, ctx).await;
        let SendOutcome::Failed { stage, error } = &summary.outcome else {
            panic!("{:?}", summary.outcome);
        };
        assert_eq!((*stage, error.code), (Stage::Download, codes::TIMEOUT));
        assert!(body(&summary) == data, "{name}");
        drop((summary, server));
        assert_eq!(files_in(&bodies), Vec::<String>::new(), "{name}");
    }
}

/// Architecture 6.4: the messages of an event stream that arrived before the cancel are kept.
#[tokio::test]
async fn a_cancelled_event_stream_keeps_its_messages() {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
    let pieces = vec![b"data: one\n\n".to_vec(), b"data: two\n\n".to_vec()];
    let server = drip(head, pieces, Duration::from_millis(300)).await;
    let engine = Engine::new(folder("robust"));
    let cancel = cancel_after(Duration::from_millis(450));
    let (summary, events) = send_with(&engine, get(&server.url("/")), cancel).await;
    assert_eq!(summary.outcome, SendOutcome::Cancelled);
    assert_eq!(body(&summary), b"data: one\n\n");
    let messages = events.iter().filter(|e| matches!(e, EngineEvent::Sse(_)));
    assert_eq!(messages.count(), 1);

    // Before the first message there is only the head, and that was on the screen already.
    let cancel = cancel_after(Duration::from_millis(150));
    let (summary, events) = send_with(&engine, get(&server.url("/")), cancel).await;
    assert_eq!(summary.outcome, SendOutcome::Cancelled);
    assert_eq!(summary.head.as_ref().map(|h| h.status), Some(200));
    assert_eq!(body(&summary), b"");
    let heads = events
        .iter()
        .filter(|e| matches!(e, EngineEvent::ResponseHead(_)));
    assert_eq!(heads.count(), 1);
}

/// A save writes to a file of its own first. A `<name>.part` that is already there belongs to
/// the user, and nothing of ours stays behind, whether the save works, fails or is cancelled.
#[tokio::test]
async fn a_save_touches_no_other_file() {
    const SIZE: usize = 8 << 20;
    let data = pattern(SIZE);
    let bodies = fresh("save-bodies");
    let engine = Engine::new(bodies.clone());
    // The part so far is in memory, or in a file.
    for limit in [1, 6] {
        let target = fresh("save-target");
        let chosen = target.join("report.bin");
        std::fs::write(target.join("report.bin.part"), b"mine").expect("write");
        let server = impatient(SIZE, Duration::from_secs(60)).await;
        let mut ctx = get(&server.url("/"));
        ctx.settings.request.max_response_mb = limit;

        let save = async |to: PathBuf, cancel: CancellationToken| {
            let (summary, _) = send(&engine, ctx.clone()).await;
            let (out, _events) = mpsc::channel(1000);
            let id = paused(&summary);
            engine.resume(id, ResumeTarget::File(to), out, cancel).await
        };
        let saved = save(chosen.clone(), CancellationToken::new()).await;
        assert_eq!(saved.outcome, SendOutcome::Completed);
        assert!(std::fs::read(&chosen).expect("read") == data);
        assert_eq!(files_in(&target), ["report.bin", "report.bin.part"]);

        // Cancelled at once: the part of the first send is still there, and the chosen file
        // keeps the content that it had.
        let stop = CancellationToken::new();
        stop.cancel();
        let cancelled = save(chosen.clone(), stop).await;
        assert_eq!(cancelled.outcome, SendOutcome::Cancelled);
        let part = body(&cancelled);
        assert!(part.len() >= (limit as usize) << 20 && data.starts_with(&part));
        assert!(std::fs::read(&chosen).expect("read") == data);

        // The place that was chosen can't be written.
        for bad in [target.clone(), target.join("none/x.bin")] {
            let failed = save(bad, CancellationToken::new()).await;
            let SendOutcome::Failed { stage, error } = &failed.outcome else {
                panic!("{:?}", failed.outcome);
            };
            assert_eq!((*stage, error.code), (Stage::Download, codes::DISK));
            assert!(body(&failed).len() >= (limit as usize) << 20);
        }
        let kept = std::fs::read(target.join("report.bin.part")).expect("read");
        assert_eq!(kept, b"mine");
        drop(cancelled);
        assert_eq!(files_in(&target), ["report.bin", "report.bin.part"]);
    }
    assert_eq!(files_in(&bodies), Vec::<String>::new());
}

/// FR-RES-06: a complete body and the first part of a paused one are saved as they are, and a
/// file that the user saves has the usual permissions, not those of the private files.
#[cfg(unix)]
#[tokio::test]
async fn saved_files_have_the_bytes_and_the_usual_permissions() {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = |path: &Path| std::fs::metadata(path).expect("mode").permissions().mode() & 0o777;
    let target = fresh("saved-files");
    std::fs::write(target.join("usual"), b"").expect("write");
    let usual = mode(&target.join("usual"));
    let engine = Engine::new(fresh("saved-bodies"));
    for size in [1 << 20, 8 << 20] {
        let data = pattern(size);
        let server = impatient(size, Duration::from_secs(60)).await;
        let (summary, _) = send(&engine, get(&server.url("/"))).await;
        let stored = &summary.body.as_ref().expect("body").body;
        let chosen = target.join(format!("new-{size}"));
        stored.save_to(&chosen).expect("save");
        assert!(std::fs::read(&chosen).expect("read") == data);
        assert_eq!(mode(&chosen), usual);
        // A file that is replaced keeps its own.
        let script = target.join("script");
        std::fs::write(&script, b"old").expect("write");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o750)).expect("mode");
        stored.save_to(&script).expect("save");
        assert!(std::fs::read(&script).expect("read") == data);
        assert_eq!(mode(&script), 0o750);
        assert!(stored.save_to(&target.join("none/x")).is_err());

        // Paused, and then saved by the engine: the first handle stays what it was.
        let mut ctx = get(&server.url("/"));
        let limit = size as u64 - (1 << 19);
        ctx.settings.request.max_response_mb = limit >> 20;
        if limit >> 20 == 0 {
            continue;
        }
        let (summary, _) = send(&engine, ctx).await;
        let id = paused(&summary);
        let rest = target.join("rest");
        let (out, _events) = mpsc::channel(1000);
        let to = ResumeTarget::File(rest.clone());
        let done = engine.resume(id, to, out, CancellationToken::new()).await;
        assert_eq!(done.outcome, SendOutcome::Completed);
        assert!(std::fs::read(&rest).expect("read") == data);
        assert_eq!(mode(&rest), usual);
        let first = &summary.body.as_ref().expect("body").body;
        first.save_to(&target.join("first")).expect("save");
        let saved = std::fs::read(target.join("first")).expect("read");
        assert!(saved.len() == (limit >> 20 << 20) as usize && data.starts_with(&saved));
    }
    let names = files_in(&target);
    assert!(names.iter().all(|n| !n.starts_with('.')), "{names:?}");
}

/// When the folder for large bodies can't be used, the user reads why, and sees the part that
/// fits in memory.
#[tokio::test]
async fn a_full_disk_keeps_the_part_in_memory() {
    let server = impatient(8 << 20, Duration::from_secs(60)).await;
    let bodies = fresh("gone").join("not-there");
    let (summary, _) = send(&Engine::new(bodies), get(&server.url("/"))).await;
    let SendOutcome::Failed { stage, error } = &summary.outcome else {
        panic!("{:?}", summary.outcome);
    };
    assert_eq!((*stage, error.code), (Stage::Download, codes::DISK));
    assert!(error.message.contains("disk"), "{error}");
    let part = body(&summary);
    assert!(part.len() > 900_000 && pattern(8 << 20).starts_with(&part));
}

/// Large bodies are private, and what a killed run left behind is removed at the next start.
#[cfg(unix)]
#[tokio::test]
async fn body_files_are_private_and_old_ones_are_removed() {
    use std::os::unix::fs::PermissionsExt as _;
    let bodies = fresh("old-bodies");
    let server = impatient(8 << 20, Duration::from_secs(60)).await;
    let engine = Engine::new(bodies.clone());
    let (summary, _) = send(&engine, get(&server.url("/"))).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    let names = files_in(&bodies);
    assert_eq!(names.len(), 1);
    let mode = |path: PathBuf| std::fs::metadata(path).expect("mode").permissions().mode() & 0o777;
    assert_eq!(mode(bodies.join(&names[0])), 0o600);

    // As if the program had been killed.
    std::mem::forget(summary);
    std::fs::write(bodies.join("body-notes.tmp"), b"").expect("write");
    std::fs::write(bodies.join("other.txt"), b"").expect("write");
    assert_eq!(api_engine::remove_old_bodies(&bodies).expect("clean"), 1);
    assert_eq!(files_in(&bodies), ["body-notes.tmp", "other.txt"]);
}

/// Architecture 10.2: only small bodies stay in memory, and in blocks that fit the next one too.
#[tokio::test]
async fn bodies_above_one_megabyte_are_in_a_file() {
    use api_engine::http::store::StoredBody;
    for (size, in_memory) in [(1 << 20, true), ((1 << 20) + 4, false), (3 << 20, false)] {
        let bodies = fresh("body-place");
        let server = impatient(size, Duration::from_secs(60)).await;
        let (summary, _) = send(&Engine::new(bodies.clone()), get(&server.url("/"))).await;
        assert_eq!(summary.outcome, SendOutcome::Completed);
        let body = summary.body.as_ref().expect("body").body.clone();
        assert_eq!(matches!(body, StoredBody::Memory(_)), in_memory, "{size}");
        assert_eq!(files_in(&bodies).len(), usize::from(!in_memory), "{size}");
        assert_eq!(body.read_all().expect("read"), pattern(size));
    }
}

/// Architecture 6.4: one timer for the request, also when a login needs several requests.
#[tokio::test]
async fn a_login_does_not_start_the_time_limit_again() {
    let recorder = Recorder::start().await;
    let challenge = r#"Digest realm="r", nonce="abc""#;
    let late = Duration::from_millis(400);
    recorder.script.replies([
        Reply::new(401, &[("WWW-Authenticate", challenge)], b"").delay(late),
        Reply::new(200, &[], b"").delay(late),
    ]);
    let mut ctx = context(&format!(
        r#"{{"request": {{"url": "{}", "auth": {{"type": "digest", "digest": [
            {{"key": "username", "value": "u"}}, {{"key": "password", "value": "p"}}]}}}}}}"#,
        recorder.server.url("/")
    ));
    ctx.settings.request.timeout_ms = 600;
    let start = Instant::now();
    let (summary, _) = send(&Engine::new(folder("robust")), ctx).await;
    let SendOutcome::Failed { error, .. } = &summary.outcome else {
        panic!("{:?}", summary.outcome);
    };
    assert_eq!(error.code, codes::TIMEOUT);
    assert_eq!(summary.requests, 2);
    assert!(
        start.elapsed() < Duration::from_millis(790),
        "{:?}",
        start.elapsed()
    );
}

/// The key that the Authorization tab puts into the query belongs to one origin, so the
/// `Referer` of a redirect does not take it to another one.
#[tokio::test]
async fn a_key_in_the_query_stays_at_its_origin() {
    let (a, b) = (Recorder::start().await, Recorder::start().await);
    a.script.replies([
        Reply::new(302, &[("Location", "/two?x=1")], b""),
        Reply::new(302, &[("Location", "/three?my%20key=K-secret-1&x=2")], b""),
        Reply::new(302, &[("Location", &b.server.url("/end"))], b""),
    ]);
    let ctx = context(&format!(
        r#"{{"request": {{"url": "{}?q=1", "auth": {{"type": "apikey", "apikey": [
            {{"key": "key", "value": "my key"}}, {{"key": "value", "value": "K-secret-1"}},
            {{"key": "in", "value": "query"}}]}}}}}}"#,
        a.server.url("/one")
    ));
    let (summary, _) = send(&Engine::new(folder("robust")), ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    let own = a.script.take();
    let start = own[0].head_text();
    assert!(
        start.starts_with("GET /one?q=1&my%20key=K-secret-1 "),
        "{start}"
    );
    // The same origin knows the key already.
    assert!(
        own[1]
            .head_text()
            .contains("/one?q=1&my%20key=K-secret-1\r\n")
    );
    let other = b.script.take()[0].head_text();
    let referer = format!("Referer: {}\r\n", a.server.url("/three?x=2"));
    assert!(other.contains(&referer), "{other}");
    assert!(!other.contains("K-secret-1"), "{other}");
}

/// A connection that a typed NTLM header has logged in is not used by other requests.
#[tokio::test]
async fn a_connection_that_is_logged_in_is_not_shared() {
    let recorder = Recorder::start().await;
    let engine = Engine::new(folder("robust"));
    let url = recorder.server.url("/");
    for value in ["NTLM TlRMTVNTUAAB", "negotiate abc"] {
        let typed = context(&format!(
            r#"{{"request": {{"url": "{url}", "header": [
                {{"key": "authorization", "value": "{value}"}}]}}}}"#
        ));
        send(&engine, typed).await;
        send(&engine, get(&url)).await;
    }
    let seen: Vec<u64> = recorder
        .script
        .take()
        .iter()
        .map(|r| r.connection)
        .collect();
    assert_eq!(seen.len(), 4);
    assert!(seen[0] != seen[1] && seen[2] != seen[3], "{seen:?}");
}

/// A redirect that never ends is stopped even when the file asks for four billion steps.
#[tokio::test]
async fn an_endless_redirect_stops() {
    let server = api_testkit::Server::start(|mut io| async move {
        let mut buf = Vec::new();
        while api_testkit::recorder::read_request(&mut io, &mut buf)
            .await
            .is_some()
        {
            use tokio::io::AsyncWriteExt as _;
            let reply = b"HTTP/1.1 302 X\r\nLocation: /\r\nContent-Length: 0\r\n\r\n";
            if io.write_all(reply).await.is_err() {
                return;
            }
        }
    })
    .await;
    let ctx = context(&format!(
        r#"{{"request": {{"url": "{}"}}, "protocolProfileBehavior": {{"maxRedirects": 4294967295}}}}"#,
        server.url("/")
    ));
    let (out, mut events) = mpsc::channel(100);
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let engine = Engine::new(folder("robust"));
    let summary = engine.send(ctx, out, CancellationToken::new()).await;
    let SendOutcome::Failed { error, .. } = &summary.outcome else {
        panic!("{:?}", summary.outcome);
    };
    assert_eq!(error.code, codes::TOO_MANY_REDIRECTS);
    assert_eq!(summary.requests, 1001);
}

/// Heads that cost much more memory than their bytes are refused.
#[tokio::test]
async fn hostile_heads_are_refused() {
    let engine = Engine::new(folder("robust"));
    let many = format!("HTTP/1.1 200 OK\r\n{}\r\n", "a:\n".repeat(100_000));
    let hint = format!("HTTP/1.1 103 Early\r\nX: {}\r\n\r\n", "x".repeat(300_000));
    let interim = format!(
        "{}HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
        hint.repeat(20)
    );
    for (name, reply) in [("many", many), ("interim", interim)] {
        let recorder = Recorder::start().await;
        recorder.script.replies([Reply::raw(reply)]);
        let mut ctx = get(&recorder.server.url("/"));
        ctx.settings.request.timeout_ms = 5000;
        let (summary, _) = send(&engine, ctx).await;
        let SendOutcome::Failed { stage, error } = &summary.outcome else {
            panic!("{name}: {:?}", summary.outcome);
        };
        assert_eq!((*stage, error.code), (Stage::Wait, codes::BAD_RESPONSE));
    }
    // Large but honest ones are not.
    let honest: String = (0..5000).map(|i| format!("X-{i}: value\r\n")).collect();
    let recorder = Recorder::start().await;
    recorder.script.replies([Reply::raw(format!(
        "HTTP/1.1 200 OK\r\n{honest}Content-Length: 0\r\n\r\n"
    ))]);
    let (summary, _) = send(&engine, get(&recorder.server.url("/"))).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    assert_eq!(summary.head.expect("head").headers.len(), 5001);
}

/// The header limit of HTTP/2 is the one of HTTP/1.1, not the 16 KB of the library.
#[tokio::test]
async fn large_http2_headers_are_read() {
    let certs = Certs::new(&folder("robust-h2"));
    let server = api_testkit::h2::start(&certs, false).await;
    let ctx = context(&format!(
        r#"{{"request": {{"url": "https://localhost:{}/large-head"}},
            "protocolProfileBehavior": {{"strictSSL": false}}}}"#,
        server.addr.port()
    ));
    let (summary, _) = send(&Engine::new(folder("robust")), ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed, "{summary:?}");
    let head = summary.head.expect("head");
    assert_eq!(head.header("x-large").map(str::len), Some(100_000));
}

/// Two `Transfer-Encoding` rows are one list. The body has to be written as the last one says,
/// otherwise the server waits for a chunk that never comes.
#[tokio::test]
async fn two_transfer_encoding_rows_are_one_list() {
    let recorder = Recorder::start().await;
    let mut ctx = context(&format!(
        r#"{{"request": {{"method": "POST", "url": "{}",
            "header": [{{"key": "Transfer-Encoding", "value": "gzip"}},
                       {{"key": "Transfer-Encoding", "value": "chunked"}}],
            "body": {{"mode": "raw", "raw": "hello"}}}}}}"#,
        recorder.server.url("/")
    ));
    ctx.settings.request.timeout_ms = 3000;
    let (_, _) = send(&Engine::new(folder("robust")), ctx).await;
    // The recorder looks at the first row only, so it takes the body for the next request.
    let seen = recorder.script.take();
    let head = seen[0].head_text();
    assert!(!head.contains("Content-Length"), "{head}");
    assert!(
        head.contains("gzip\r\nTransfer-Encoding: chunked\r\n"),
        "{head}"
    );
}

/// Architecture section 12: the data folder is never read, also when the user granted a folder
/// around it. Only the default working folder inside of it is.
#[test]
fn the_data_folder_is_never_attached() {
    let home = fresh("grant-home");
    let data = home.join("data");
    let work = data.join("files");
    std::fs::create_dir_all(&work).expect("folders");
    for file in [home.join("a.txt"), data.join("data.db"), work.join("w.txt")] {
        std::fs::write(file, b"x").expect("write");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(data.join("data.db"), home.join("link.txt")).expect("link");
    let access = |folder: &Path, files: Vec<PathBuf>| GrantedFiles {
        folders: vec![folder.to_path_buf()],
        files,
        data_folder: Some(data.clone()),
    };

    let around = access(&home, vec![data.join("data.db")]);
    assert!(around.may_read(&home.join("a.txt")));
    assert!(!around.may_read(&data.join("data.db")));
    assert!(!around.may_read(&home.join("data/files/../data.db")));
    #[cfg(unix)]
    assert!(!around.may_read(&home.join("link.txt")));
    assert!(!access(&data, Vec::new()).may_read(&data.join("data.db")));

    let default = access(&work, Vec::new());
    assert!(default.may_read(&work.join("w.txt")));
    assert!(!default.may_read(&data.join("data.db")));
    assert!(!default.may_read(&home.join("a.txt")));
}

/// The name of a header can come from a secret too, and the preview is on the screen.
#[tokio::test]
async fn the_preview_hides_secrets_in_names_and_values() {
    let mut ctx = context(
        r#"{"request": {"url": "http://127.0.0.1:1/", "header": [
            {"key": "X-{{token}}", "value": "a"}, {"key": "X-B", "value": "b {{token}}"},
            {"key": "X-Pin", "value": "{{pin}}"}]}}"#,
    );
    ctx.scopes.globals = Arc::from(vec![secret("token", "Tok-Secret"), secret("pin", "42")]);
    let engine = Engine::new(folder("robust"));
    let lines = engine.preview_headers(&ctx).await.expect("preview");
    let shown: Vec<(&str, &str)> = lines
        .iter()
        .take(3)
        .map(|l| (l.name.as_str(), l.value.as_str()))
        .collect();
    let (name, value) = (format!("X-{MASK}"), format!("b {MASK}"));
    assert_eq!(
        shown,
        [
            (name.as_str(), "a"),
            ("X-B", value.as_str()),
            ("X-Pin", MASK)
        ]
    );
}

/// Data model section 5: a secret with fewer than 4 characters is hidden where it was filled
/// in, but not everywhere, because that would hide parts of ordinary text.
#[tokio::test]
async fn short_secrets_are_hidden_where_they_were_filled_in() {
    let recorder = Recorder::start().await;
    let mut ctx = context(&format!(
        r#"{{"request": {{"method": "POST", "url": "{}?page=42&pin={{{{pin}}}}",
            "header": [{{"key": "X-Pin", "value": "p {{{{pin}}}}"}}, {{"key": "X-Other", "value": "42"}}],
            "body": {{"mode": "urlencoded", "urlencoded": [
                {{"key": "code", "value": "{{{{pin}}}}"}}, {{"key": "count", "value": "42"}}]}}}}}}"#,
        recorder.server.url("/")
    ));
    ctx.scopes.globals = Arc::from(vec![secret("pin", "42")]);
    let (summary, events) = send(&Engine::new(folder("robust")), ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    assert_eq!(recorder.script.take()[0].body, b"code=42&count=42");
    let sent = events.iter().find_map(|e| match e {
        EngineEvent::RequestSent(sent) => Some(sent),
        _ => None,
    });
    let sent = sent.expect("sent");
    assert!(sent.masked);
    assert_eq!(
        sent.request_line,
        format!("POST /?page=42&pin={MASK} HTTP/1.1")
    );
    assert!(sent.url.ends_with(&format!("/?page=42&pin={MASK}")));
    let value = |name: &str| {
        let line = sent.headers.iter().find(|h| h.name == name);
        line.expect("header").value.clone()
    };
    assert_eq!(
        (value("X-Pin"), value("X-Other")),
        (MASK.into(), "42".into())
    );
    let text = String::from_utf8_lossy(&sent.body.bytes).into_owned();
    assert_eq!(text, format!("code={MASK}&count=42"));
}

/// The Console keeps the first 256 KB of a body. A secret that lies across that border does
/// not show its first half.
#[tokio::test]
async fn a_secret_at_the_end_of_a_preview_is_not_cut_open() {
    const KEEP: usize = 256 * 1024;
    let token = "Border-Secret-0123456789";
    let text = format!("{}{token}{}", "x".repeat(KEEP - 12), "y".repeat(1000));
    let recorder = Recorder::start().await;
    recorder
        .script
        .replies([Reply::new(200, &[], text.as_bytes())]);
    let mut ctx = context(&format!(
        r#"{{"request": {{"method": "POST", "url": "{}", "body": {{"mode": "raw", "raw": "{}"}}}}}}"#,
        recorder.server.url("/"),
        text.replace(token, "{{token}}")
    ));
    ctx.scopes.globals = Arc::from(vec![secret("token", token)]);
    let (summary, events) = send(&Engine::new(folder("robust")), ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    let mut bodies = Vec::new();
    for event in &events {
        match event {
            EngineEvent::RequestSent(sent) => bodies.push(&sent.body),
            EngineEvent::ResponseReceived(received) => bodies.push(&received.body),
            _ => {}
        }
    }
    assert_eq!(bodies.len(), 2);
    for preview in bodies {
        assert!(preview.is_cut());
        assert!(preview.bytes.len() > KEEP - 200);
        let shown = String::from_utf8_lossy(&preview.bytes);
        assert!(!shown.contains("Border"), "{}", &shown[KEEP - 200..]);
    }
}

/// Two megabytes that unpack to two gigabytes, from a server that closes at once: while the
/// download is paused, only a bounded part goes to the disk.
#[tokio::test]
async fn a_paused_bomb_does_not_fill_the_disk() {
    use tokio::io::AsyncWriteExt as _;
    let zeros = vec![0u8; 1 << 20];
    let mut packer = flate2::Compress::new(flate2::Compression::best(), false);
    let mut block = |zeros: &[u8]| {
        let mut out = Vec::with_capacity(1 << 16);
        packer
            .compress_vec(zeros, &mut out, flate2::FlushCompress::Sync)
            .expect("compress");
        out
    };
    // Every block after the first only looks back at zeros, so it can be repeated.
    let (first, next) = (block(&zeros), block(&zeros));
    let mut bomb = b"\x1f\x8b\x08\0\0\0\0\0\0\xff".to_vec();
    bomb.extend_from_slice(&first);
    for _ in 0..2000 {
        bomb.extend_from_slice(&next);
    }
    let server = api_testkit::Server::start(move |mut io| {
        let bomb = bomb.clone();
        async move {
            let mut buf = Vec::new();
            api_testkit::recorder::read_request(&mut io, &mut buf).await;
            let head = "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nConnection: close\r\n\r\n";
            let _ = io.write_all(head.as_bytes()).await;
            let _ = io.write_all(&bomb).await;
            let _ = io.shutdown().await;
        }
    })
    .await;
    let bodies = fresh("bomb");
    let engine = Engine::new(bodies.clone());
    let mut ctx = get(&server.url("/"));
    ctx.settings.request.max_response_mb = 6;
    let (summary, _) = send(&engine, ctx).await;
    let id = paused(&summary);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let size: u64 = std::fs::read_dir(&bodies)
        .expect("read")
        .map(|e| e.expect("entry").metadata().expect("size").len())
        .sum();
    assert!(size < 200 << 20, "{} MB on the disk", size >> 20);
    engine.discard(id);
}

/// Items and answers at the limits. A path whose time grows with the square of the size would
/// take minutes here, also in the slow build of the tests.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_items_and_answers_stay_fast() {
    let recorder = Recorder::start().await;
    let url = recorder.server.url("/");
    let rows = |count: usize, value: &str| -> String {
        let row = |i: usize| format!(r#"{{"key": "k{i}", "value": "{value}"}}"#);
        (0..count).map(row).collect::<Vec<_>>().join(",")
    };
    let request =
        |more: String| format!(r#"{{"request": {{"method": "POST", "url": "{url}", {more}}}}}"#);
    let cookies: String = (0..15_000)
        .map(|i| format!("Set-Cookie: c{i}=v; Path=/other\r\n"))
        .collect();
    let answer = |head: String, body: &str| {
        let length = body.len();
        Reply::raw(format!(
            "HTTP/1.1 200 OK\r\n{head}Content-Length: {length}\r\n\r\n{body}"
        ))
    };
    let plain = || request(r#""header": []"#.into());
    let cases = [
        (
            "raw body of 10 MB",
            request(format!(
                r#""body": {{"mode": "raw", "raw": "{}"}}"#,
                "{{v}} {{none}} {{ \\u00e9 ".repeat(400_000)
            )),
            None,
        ),
        (
            "50,000 form rows",
            request(format!(
                r#""body": {{"mode": "urlencoded", "urlencoded": [{}]}}"#,
                rows(50_000, "{{v}}")
            )),
            None,
        ),
        (
            "20,000 form-data rows",
            request(format!(
                r#""body": {{"mode": "formdata", "formdata": [{}]}}"#,
                rows(20_000, "{{v}}")
            )),
            None,
        ),
        (
            "5,000 headers",
            request(format!(r#""header": [{}]"#, rows(5_000, "{{v}}"))),
            None,
        ),
        (
            "50,000 query parameters",
            format!(
                r#"{{"request": {{"url": {{"raw": "x", "protocol": "http", "host": "127.0.0.1",
                    "port": "{}", "path": ["{}"], "query": [{}],
                    "variable": [{}]}}}}}}"#,
                recorder.server.addr.port(),
                ":k7/".repeat(20_000),
                rows(50_000, "{{v}}"),
                rows(5_000, "7")
            ),
            None,
        ),
        ("15,000 cookies", plain(), Some(answer(cookies, ""))),
        (
            "a header of 1 MB",
            plain(),
            Some(answer(format!("X-A: {}\r\n", "{{v ".repeat(250_000)), "")),
        ),
        (
            "a body of 20 MB that is nearly a secret everywhere",
            plain(),
            Some(answer(
                String::new(),
                &"Large-Secret-Large-Secre".repeat(800_000),
            )),
        ),
        (
            "an event stream of 300,000 messages",
            plain(),
            Some(answer(
                "Content-Type: text/event-stream\r\n".into(),
                &"data: x\n\n".repeat(300_000),
            )),
        ),
    ];
    let engine = Engine::new(folder("robust"));
    for (name, item, reply) in cases {
        recorder.script.replies(reply);
        let mut ctx = context(&item);
        ctx.scopes.globals = Arc::from(vec![secret("v", "Large-Secret-Large-Secret")]);
        let (out, mut events) = mpsc::channel(1000);
        let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
        let start = Instant::now();
        engine.preview_headers(&ctx).await.expect("preview");
        let preview = start.elapsed();
        let summary = engine.send(ctx, out, CancellationToken::new()).await;
        let time = start.elapsed();
        drain.await.expect("events");
        println!("{name}: {time:.2?}, {preview:.2?} of it for the preview");
        assert_eq!(summary.outcome, SendOutcome::Completed, "{name}");
        assert!(time < Duration::from_secs(20), "{name}: {time:?}");
    }
}
