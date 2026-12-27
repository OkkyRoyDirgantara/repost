//! The places where the engine does not follow `postman-runtime` 7.57.0 on purpose. Each of
//! the 14 differences that were accepted after the HTTP spike has its own test here, and so
//! have the older ones of architecture 6.3 that a recording can show.
//!
//! A test names what we send and what Postman did, from the same recorded case. When Postman
//! or the engine changes, the test says which side moved.

use crate::postman::{Seen, World, expected};

/// What Postman did with a case of `cases.json`, and what the engine does.
async fn sides(name: &str) -> (Seen, Seen) {
    let world = World::start().await;
    let cases = world.cases("cases");
    let case = cases
        .iter()
        .find(|case| case["name"] == name)
        .unwrap_or_else(|| panic!("no case {name}"));
    let recorded = expected("cases");
    (recorded[name].clone(), world.ours(case).await)
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

#[track_caller]
fn has(seen: &Seen, request: usize, part: &str) {
    let text = seen.requests.get(request).map_or("(no request)", |r| r);
    assert!(text.contains(part), "{part:?} is not in:\n{text}");
}

#[track_caller]
fn has_not(seen: &Seen, request: usize, part: &str) {
    let text = seen.requests.get(request).map_or("", |r| r);
    assert!(!text.contains(part), "{part:?} is in:\n{text}");
}

/// 1. Header text is always sent as UTF-8. Postman sends Latin-1 when the request has no
/// body, and does not send the request at all for characters beyond Latin-1.
#[tokio::test]
async fn difference_01_header_text_is_utf8() {
    let (postman, ours) = sides("headers latin1 without body").await;
    has(&ours, 0, "X-c: caf\u{c3}\u{a9}\r\n");
    has(&postman, 0, "X-c: caf\u{e9}\r\n");
    let (postman, ours) = sides("headers beyond latin1").await;
    has(&ours, 0, "X-a: \u{e6}\u{97}\u{a5}\r\n");
    assert!(postman.failed && postman.requests.is_empty());
    assert!(!ours.failed);
}

/// 2. With URL encoding off, characters beyond ASCII go out as UTF-8. Postman sends Latin-1
/// or fails.
#[tokio::test]
async fn difference_02_unencoded_url_is_utf8() {
    let (postman, ours) = sides("url encoding off, latin1").await;
    has(&ours, 0, "GET /\u{c3}\u{a9} HTTP/1.1\r\n");
    has(&postman, 0, "GET /\u{e9} HTTP/1.1\r\n");
    let (postman, ours) = sides("url encoding off, unicode").await;
    has(&ours, 0, "GET /?a=\u{e6}\u{97}\u{a5} HTTP/1.1\r\n");
    assert!(postman.failed && postman.requests.is_empty());
}

/// 3. A quote or line break in a form-data name or file name is escaped, so it can't end the
/// name or start a new header. Postman writes it as it is.
#[tokio::test]
async fn difference_03_form_data_names_are_escaped() {
    let (postman, ours) = sides("data name quote").await;
    has(&ours, 0, "name=\"a%22b\"\r\n");
    has(&ours, 0, "name=\"c%0D%0Ad\"\r\n");
    has(&postman, 0, "name=\"a\"b\"\r\n");
    has(&postman, 0, "name=\"c\r\nd\"\r\n");
    // Windows does not allow a file with such a name.
    #[cfg(not(windows))]
    {
        let (postman, ours) = sides("data file quote").await;
        has(&ours, 0, "filename=\"quote%22d.txt\"");
        has(&postman, 0, "filename=\"quote\"d.txt\"");
    }
}

/// 4. `Transfer-Encoding: chunked` typed by the user is sent without `Content-Length`.
/// Postman sends both, which RFC 9112 forbids.
#[tokio::test]
async fn difference_04_chunked_has_no_content_length() {
    let (postman, ours) = sides("headers chunked").await;
    has(&ours, 0, "Transfer-Encoding: chunked\r\n");
    has_not(&ours, 0, "Content-Length");
    has(&ours, 0, "\r\n\r\n5\r\nhello\r\n0\r\n\r\n");
    has(&postman, 0, "Content-Length: 5\r\n");
}

/// 5. The `Cookie` header is made again for every step of a redirect. Postman keeps sending
/// a cookie that the redirect deleted, or that does not belong to the new path.
#[tokio::test]
async fn difference_05_cookies_are_computed_at_every_redirect() {
    let (postman, ours) = sides("redirect deletes cookie").await;
    has(&ours, 0, "Cookie: j=1\r\n");
    has_not(&ours, 1, "Cookie");
    has(&postman, 1, "Cookie: j=1\r\n");
    let (postman, ours) = sides("redirect leaves cookie path").await;
    has(&ours, 0, "Cookie: j=1\r\n");
    has_not(&ours, 1, "Cookie");
    has(&postman, 1, "Cookie: j=1\r\n");
}

/// 6. A cookie that was deleted and is set again is the newest one, as RFC 6265 says.
/// Postman gives it back its old place.
#[tokio::test]
async fn difference_06_cookie_set_again_is_the_newest() {
    let (postman, ours) = sides("cookie deleted, then set again").await;
    has(&ours, 0, "Cookie: b=2; a=3\r\n");
    has(&postman, 0, "Cookie: a=3; b=2\r\n");
}

/// 7. `Referer` on a redirect has no login and no fragment (RFC 9110). Postman sends both.
#[tokio::test]
async fn difference_07_referer_has_no_login_and_no_fragment() {
    let (postman, ours) = sides("redirect login in url").await;
    has(&ours, 1, "Referer: http://127.0.0.1:{PORT_A}/x\r\n");
    has(&postman, 1, "Referer: http://u:p@127.0.0.1:{PORT_A}/x\r\n");
    let (postman, ours) = sides("redirect fragment").await;
    has(&ours, 1, "Referer: http://127.0.0.1:{PORT_A}/x\r\n");
    has(&postman, 1, "Referer: http://127.0.0.1:{PORT_A}/x#frag\r\n");
}

/// 8. A `Location` in UTF-8 is percent-encoded once. Postman reads it as Latin-1 first, so
/// each byte is encoded twice.
#[tokio::test]
async fn difference_08_utf8_location_is_encoded_once() {
    let (postman, ours) = sides("redirect to unicode").await;
    has(&ours, 1, "GET /caf%C3%A9 HTTP/1.1\r\n");
    has(&postman, 1, "GET /caf%C3%83%C2%A9 HTTP/1.1\r\n");
}

/// 9. A 307 with a file as body sends the file again. Postman fails.
#[tokio::test]
async fn difference_09_redirect_307_with_a_file_body_works() {
    let (postman, ours) = sides("redirect 307 file").await;
    has(&ours, 1, "POST /n HTTP/1.1\r\n");
    has(&ours, 1, "Content-Length: 8\r\n");
    has(&ours, 1, "\r\n\r\n{\"a\": 1}");
    assert_eq!((ours.status, ours.failed), (Some(200), false));
    assert!(postman.failed && postman.requests.len() == 1);
}

/// 10. A 307 keeps the form-data boundary that the user typed. Postman makes a new one, so
/// the header of the user no longer fits the body.
#[tokio::test]
async fn difference_10_redirect_307_keeps_the_typed_boundary() {
    let (postman, ours) = sides("redirect 307 data own boundary").await;
    has(
        &ours,
        1,
        "Content-Type: multipart/form-data; boundary=own\r\n",
    );
    has(&ours, 1, "\r\n\r\n--own\r\n");
    has_not(&postman, 1, "boundary=own");
}

/// 11. An API key header whose name is a number stays behind the headers of the user.
/// In Postman it jumps to the front, because JavaScript sorts such keys first.
#[tokio::test]
async fn difference_11_numeric_api_key_name_stays_in_place() {
    let (postman, ours) = sides("auth key like a number").await;
    has(&ours, 0, "X-a: 1\r\n9: v\r\n");
    has(&postman, 0, "9: v\r\nX-a: 1\r\n");
}

/// 12. `zstd` and `x-gzip` bodies are decoded. Postman shows the packed bytes.
#[tokio::test]
async fn difference_12_zstd_and_x_gzip_are_decoded() {
    let text = hex(&"hello ".repeat(50));
    for name in ["response zstd", "response x-gzip"] {
        let (postman, ours) = sides(name).await;
        assert_eq!(ours.body, text, "{name}");
        assert_ne!(postman.body, text, "{name}");
        assert_eq!(postman.status, Some(200));
    }
}

/// 13. A body that is labelled `gzip` but is not packed is shown as it came, with a
/// warning. Postman fails and shows nothing.
#[tokio::test]
async fn difference_13_wrong_gzip_label_shows_the_raw_body() {
    let (postman, ours) = sides("response wrong gzip").await;
    assert_eq!(
        (ours.status, ours.body.as_str(), ours.failed),
        (Some(200), hex("plain").as_str(), false)
    );
    assert!(postman.failed);
    // The warning reaches the user.
    let world = World::start().await;
    let cases = world.cases("cases");
    let case = cases
        .iter()
        .find(|c| c["name"] == "response wrong gzip")
        .expect("case");
    world.script(case);
    let engine = api_engine::Engine::new(crate::folder("differences"));
    let (out, _events) = tokio::sync::mpsc::channel(64);
    let cancel = tokio_util::sync::CancellationToken::new();
    let summary = engine
        .send(crate::postman::context(case), out, cancel)
        .await;
    assert!(
        summary.warnings.iter().any(|w| w.contains("gzip")),
        "{:?}",
        summary.warnings
    );
}

/// 14. A body that ends before its `Content-Length` is an error, and the part that arrived
/// is kept. Postman reports success with the short body.
#[tokio::test]
async fn difference_14_cut_body_is_an_error_and_the_part_is_kept() {
    let (postman, ours) = sides("response cut body").await;
    assert!(ours.failed);
    assert_eq!(ours.body, hex("abc"));
    assert_eq!((postman.status, postman.failed), (Some(200), false));
}

/// Architecture 6.3: headers with the same name stay where they were typed. Postman moves
/// them together.
#[tokio::test]
async fn difference_duplicate_headers_keep_their_order() {
    let (postman, ours) = sides("headers same name, apart").await;
    has(&ours, 0, "X-D: 1\r\nX-E: 2\r\nX-D: 3\r\n");
    has(&postman, 0, "X-D: 1\r\nX-D: 3\r\nX-E: 2\r\n");
}

/// Architecture 6.3, number 15: two headers whose names differ only in letter case. Postman
/// sends only the last one; we send both, as typed (FR-REQ-04).
#[tokio::test]
async fn difference_headers_that_differ_in_case_are_both_sent() {
    let (postman, ours) = sides("headers same name, other case").await;
    has(&ours, 0, "X-D: 1\r\nx-d: 2\r\n");
    has(&postman, 0, "x-d: 2\r\n");
    has_not(&postman, 0, "X-D: 1");
}

/// Architecture 6.3: a header of the Authorization tab does not follow a redirect to another
/// origin. Postman only removes `Authorization`.
#[tokio::test]
async fn difference_auth_headers_stay_at_their_origin() {
    let (postman, ours) = sides("redirect other origin, key header").await;
    has(&ours, 0, "X-Key: v\r\n");
    has_not(&ours, 1, "X-Key");
    has(&postman, 1, "X-Key: v\r\n");
}

/// Architecture 6.3: our name in `User-Agent`, and no `Postman-Token`.
#[tokio::test]
async fn difference_user_agent_and_no_postman_token() {
    let recorder = api_testkit::recorder::Recorder::start().await;
    let item = format!(
        r#"{{"request": {{"method": "GET", "url": "{}"}}}}"#,
        recorder.server.url("/")
    );
    let ctx = api_engine::ExecutionContext::new(api_core::json::parse(&item).expect("item"));
    let engine = api_engine::Engine::new(crate::folder("differences"));
    let (out, _events) = tokio::sync::mpsc::channel(64);
    let cancel = tokio_util::sync::CancellationToken::new();
    engine.send(ctx, out, cancel).await;
    let head = recorder.script.take()[0].head_text();
    let agent = format!(
        "User-Agent: {}/{}\r\n",
        api_core::app::APP_NAME,
        env!("CARGO_PKG_VERSION")
    );
    assert!(head.contains(&agent), "{head}");
    assert!(!head.to_lowercase().contains("postman"), "{head}");
}
