//! What goes around a foreign page: its address, the rules that come with it, and the line
//! above it. Nothing here calls the system, so all of it is tested on every platform.

use api_script_proto::page::Page;

/// Only this program answers this scheme, and only for [`ADDRESS`].
pub const SCHEME: &str = "html-page";
pub const ADDRESS: &str = "html-page://page/";

/// Blocks every address but our own page and what is written inside of it. WebKit asks it
/// before it looks up a name, which the content security policy does not do for `preconnect`.
pub const BLOCK_ALL: &str = r#"[
{"trigger":{"url-filter":".*"},"action":{"type":"block"}},
{"trigger":{"url-filter":"^html-page://page/$"},"action":{"type":"ignore-previous-rules"}},
{"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}},
{"trigger":{"url-filter":"^blob:"},"action":{"type":"ignore-previous-rules"}}]"#;

/// Goes with the page as a header, so nothing in the page can come before it.
pub fn policy(scripts: bool) -> String {
    let mut policy = "default-src 'none'; img-src data: blob:; media-src data: blob:; \
        font-src data:; style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'; \
        frame-ancestors 'none'"
        .to_owned();
    if scripts {
        policy.push_str("; script-src 'unsafe-inline'");
    }
    policy
}

/// The type of the page. The name of the character set comes from a server.
pub fn content_type(charset: Option<&str>) -> String {
    let is_name = |name: &&str| {
        let fits = |byte: u8| byte.is_ascii_alphanumeric() || b"-_:.".contains(&byte);
        (1..=40).contains(&name.len()) && name.bytes().all(fits)
    };
    match charset.filter(is_name) {
        Some(charset) => format!("text/html; charset={charset}"),
        None => "text/html".to_owned(),
    }
}

/// Runs before anything of the page, in every frame. Lockdown mode already takes these away;
/// this is for a system that changes its mind.
pub const WITHOUT_CONNECTIONS: &str = "for (const name of ['RTCPeerConnection', \
    'webkitRTCPeerConnection', 'WebTransport', 'WebSocketStream']) { try { \
    Object.defineProperty(window, name, {value: undefined, writable: false, configurable: false}); \
    } catch (error) {} }";

/// `pm.getData` as Postman has it. `data` is JSON, so it is also JavaScript.
pub fn get_data(data: &str) -> Option<String> {
    // Only what is JSON can stand in the script: anything else could be code.
    let data: serde_json::Value = serde_json::from_str(data).ok()?;
    Some(format!(
        "Object.defineProperty(window, 'pm', {{value: Object.freeze({{getData: \
         (callback) => {{ callback(undefined, {data}); }}}})}});"
    ))
}

/// The title of the window: one line, and not longer than one can read.
pub fn title(page: &Page) -> String {
    let kind = if page.scripts {
        "Visualization"
    } else {
        "Preview"
    };
    let one_line = |c: char| if c.is_control() { ' ' } else { c };
    let name: String = page.title.chars().map(one_line).take(200).collect();
    match name.trim() {
        "" => kind.to_owned(),
        name => format!("{kind}: {name}"),
    }
}

/// The line above the page: what does not work in it, and what was left out.
pub fn note(page: &Page, html: &[u8]) -> String {
    if !page.scripts {
        return "Scripts and network access are blocked".to_owned();
    }
    let mut text = "Network access is blocked".to_owned();
    let missing = outside_scripts(html);
    if let Some(first) = missing.first() {
        text.push_str(". Not loaded: ");
        text.push_str(first);
        if missing.len() > 1 {
            text.push_str(&format!(" and {} more", missing.len() - 1));
        }
    }
    text
}

/// The addresses of the scripts that the page wants from the network, without their queries.
fn outside_scripts(html: &[u8]) -> Vec<String> {
    const MOST: usize = 100;
    let mut found: Vec<String> = Vec::new();
    let mut rest = html;
    while let Some(at) = find(rest, b"<script") {
        rest = &rest[at + b"<script".len()..];
        let end = rest.iter().position(|byte| *byte == b'>');
        let (tag, after) = rest.split_at(end.unwrap_or(rest.len()));
        // A tag that is never closed, or not a tag at all.
        let tag = &tag[..tag.len().min(4096)];
        rest = after;
        if !tag.first().is_some_and(u8::is_ascii_whitespace) {
            continue;
        }
        let Some(address) = source_of(tag) else {
            continue;
        };
        let lower = address.to_ascii_lowercase();
        let without = ["https://", "http://", "//"]
            .iter()
            .find_map(|start| lower.starts_with(start).then(|| &address[start.len()..]));
        let Some(address) = without else {
            continue;
        };
        let shown: String = address
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_graphic())
            .take(80)
            .collect();
        if !shown.is_empty() && !found.contains(&shown) {
            found.push(shown);
            if found.len() == MOST {
                break;
            }
        }
    }
    found
}

/// The value of `src` in the inside of a tag.
fn source_of(tag: &[u8]) -> Option<String> {
    let mut from = 0;
    loop {
        let at = from + find(&tag[from..], b"src")?;
        from = at + 3;
        let starts =
            at > 0 && (tag[at - 1].is_ascii_whitespace() || b"\"'/".contains(&tag[at - 1]));
        let value = tag[from..].trim_ascii_start().strip_prefix(b"=");
        let (true, Some(value)) = (starts, value) else {
            continue;
        };
        let value = value.trim_ascii_start();
        let value = match value.first()? {
            quote @ (b'"' | b'\'') => value[1..].split(|byte| byte == quote).next()?,
            _ => value.split(u8::is_ascii_whitespace).next()?,
        };
        return Some(String::from_utf8_lossy(value).trim().to_owned());
    }
}

/// Where `wanted`, in small letters, begins, whatever the size of the letters.
fn find(text: &[u8], wanted: &[u8]) -> Option<usize> {
    text.windows(wanted.len())
        .position(|part| part.eq_ignore_ascii_case(wanted))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn visual() -> Page {
        Page {
            scripts: true,
            ..Page::default()
        }
    }

    #[test]
    fn a_preview_has_no_scripts() {
        assert!(!policy(false).contains("script-src"));
        assert!(policy(true).ends_with("; script-src 'unsafe-inline'"));
        for scripts in [false, true] {
            let policy = policy(scripts);
            assert!(policy.starts_with("default-src 'none'; "));
            // No address of the network and no star anywhere.
            assert!(!policy.contains("http") && !policy.contains('*'));
        }
    }

    #[test]
    fn a_character_set_cannot_bring_a_header() {
        assert_eq!(content_type(Some("utf-8")), "text/html; charset=utf-8");
        assert_eq!(content_type(None), "text/html");
        for bad in ["", "a\r\nX: y", "a;b", "a b", &"x".repeat(41)] {
            assert_eq!(content_type(Some(bad)), "text/html");
        }
    }

    #[test]
    fn data_is_never_code() {
        let script = get_data(r#"{"a":[1,"</script>"]}"#).unwrap();
        assert!(script.contains(r#"callback(undefined, {"a":[1,"</script>"]})"#));
        for bad in ["alert(1)", "1); alert(1", "", "{a:1}"] {
            assert_eq!(get_data(bad), None);
        }
    }

    #[test]
    fn titles_have_one_line() {
        let mut page = Page {
            title: " Orders\nof today ".into(),
            ..Page::default()
        };
        assert_eq!(title(&page), "Preview: Orders of today");
        page.scripts = true;
        page.title = "\n".into();
        assert_eq!(title(&page), "Visualization");
        page.title = "x".repeat(1000);
        assert_eq!(title(&page).len(), "Visualization: ".len() + 200);
    }

    #[test]
    fn the_note_names_the_scripts_that_are_missing() {
        let html = br#"<h1>x</h1><script src="https://cdn.example.com/chart.js?v=3"></script>
            <SCRIPT type=module defer SRC = '//unpkg.example/d3'></SCRIPT><script>1</script>
            <script data-src="https://no.example/a.js"></script><scripts src="https://no.example/b">
            <script src="https://cdn.example.com/chart.js"></script><script src="local.js"></script>
            <script src=http://plain.example/x.js async></script>"#;
        assert_eq!(
            outside_scripts(html),
            [
                "cdn.example.com/chart.js",
                "unpkg.example/d3",
                "plain.example/x.js"
            ]
        );
        assert_eq!(
            note(&visual(), html),
            "Network access is blocked. Not loaded: cdn.example.com/chart.js and 2 more"
        );
        assert_eq!(note(&visual(), b"<b>x"), "Network access is blocked");
        assert_eq!(
            note(&Page::default(), html),
            "Scripts and network access are blocked"
        );
    }

    #[test]
    fn broken_tags_are_no_trouble() {
        for html in [
            "<script",
            "<script ",
            "<script src",
            "<script src=",
            "<script src=\"",
            "<script src=>",
            "<script src='http://",
            "<script src=\"http://\u{fffd}\">",
            "<script src=http://>",
            "<script \u{e9}src=x>",
            "<script srcsrc=src=src>",
        ] {
            let _ = outside_scripts(html.as_bytes());
        }
        let many = "<script src=http://a/>".repeat(200_000);
        assert_eq!(outside_scripts(many.as_bytes()), ["a/"]);
    }
}
