#![allow(clippy::unwrap_used, clippy::panic)]

use proptest::prelude::*;

use super::*;

const NOW: i64 = 1_700_000_000_123;

/// The reference stores these under a name that it never finds again.
const REFERENCE_FAULTS: [&str; 3] = [
    "suffix [::1] [::1]",
    "suffix [2001:db8::1] [2001:db8::1]",
    "suffix b\u{fc}cher.de b\u{fc}cher.de",
];

#[derive(Deserialize)]
struct Fixture {
    lines: Vec<Line>,
    dates: Vec<DateCase>,
    jars: Vec<JarCase>,
}

#[derive(Deserialize)]
struct Line {
    line: String,
    cookie: Option<ParsedLine>,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ParsedLine {
    name: String,
    value: String,
    domain: Option<String>,
    path: Option<String>,
    secure: bool,
    http_only: bool,
    same_site: Option<SameSite>,
    expires: Option<i64>,
    max_age: Option<f64>,
    extensions: Vec<String>,
}

#[derive(Deserialize)]
struct DateCase {
    text: String,
    ms: Option<i64>,
}

#[derive(Deserialize)]
struct JarCase {
    name: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    scheme: String,
    host: String,
    target: String,
    now: i64,
    set: Option<String>,
    result: Option<String>,
    get: Option<String>,
}

/// Made by running `@postman/tough-cookie` 4.1.3-postman.1 in Node.
fn fixture() -> Fixture {
    serde_json::from_str(include_str!("../../tests/fixtures/cookies.json")).unwrap()
}

/// The same with random lines, dates and sequences of responses.
#[test]
fn random_cookies_match_the_reference() {
    let file = include_str!("../../tests/fixtures/cookies-random.json");
    let fixture: Fixture = serde_json::from_str(file).unwrap();
    assert!(fixture.lines.len() > 300 && fixture.dates.len() > 300 && fixture.jars.len() >= 300);
    assert_eq!(compare_lines(fixture.lines), [""; 0]);
    assert_eq!(compare_dates(fixture.dates), [""; 0]);
    assert_eq!(compare_jars(fixture.jars), [""; 0]);
}

#[test]
fn lines_match_the_reference() {
    let lines = fixture().lines;
    assert!(lines.len() > 50);
    assert_eq!(compare_lines(lines), [""; 0]);
}

fn compare_lines(lines: Vec<Line>) -> Vec<String> {
    let mut failures = Vec::new();
    for case in lines {
        let actual = SetCookie::parse(&case.line).map(|cookie| ParsedLine {
            name: cookie.name,
            value: cookie.value,
            domain: cookie.domain.map(|domain| domain.to_lowercase()),
            path: cookie.path,
            secure: cookie.attributes.secure,
            http_only: cookie.attributes.http_only,
            same_site: cookie.attributes.same_site,
            expires: cookie.expires_at,
            max_age: cookie.max_age,
            extensions: cookie.attributes.extensions,
        });
        // The reference stores a cookie without name and value, which RFC 6265bis forbids.
        let is_empty = |c: &ParsedLine| c.name.is_empty() && c.value.is_empty();
        let wanted = case.cookie.filter(|c| !is_empty(c));
        if actual != wanted {
            failures.push(format!(
                "{:?}\n  got    {actual:?}\n  wanted {wanted:?}",
                case.line
            ));
        }
    }
    failures
}

#[test]
fn dates_match_the_reference() {
    assert_eq!(compare_dates(fixture().dates), [""; 0]);
}

fn compare_dates(dates: Vec<DateCase>) -> Vec<String> {
    let mut failures = Vec::new();
    for DateCase { text, ms } in dates {
        let actual = parse_date(&text);
        if actual != ms {
            failures.push(format!("{text:?}: got {actual:?}, wanted {ms:?}"));
        }
    }
    failures
}

#[test]
fn jar_matches_the_reference() {
    let jars = fixture().jars;
    assert!(jars.len() > 60);
    assert_eq!(compare_jars(jars), [""; 0]);
}

fn compare_jars(jars: Vec<JarCase>) -> Vec<String> {
    let mut failures = Vec::new();
    for case in jars
        .into_iter()
        .filter(|case| !REFERENCE_FAULTS.contains(&&*case.name))
    {
        let mut jar = CookieJar::default();
        for (at, step) in case.steps.iter().enumerate() {
            let name = format!("{} step {at}", case.name);
            let url = CookieUrl::new(&step.scheme, &step.host, &step.target);
            if let Some(line) = &step.set {
                let result = jar.set(&url, line, step.now);
                if result.is_ok() != (step.result.as_deref() == Some("stored")) {
                    failures.push(format!("{name}: {} {line}: {result:?}", step.host));
                    break;
                }
            } else {
                let header = jar.header(&url, None, step.now);
                let wanted = step.get.as_ref().filter(|header| !header.is_empty());
                if header.as_ref() != wanted {
                    failures.push(format!("{name}: got {header:?}, wanted {wanted:?}"));
                    break;
                }
            }
        }
    }
    failures
}

fn url(text: &str) -> CookieUrl {
    let (scheme, rest) = text.split_once("://").unwrap();
    let (host, _) = rest.split_once('/').unwrap_or((rest, ""));
    CookieUrl::new(scheme, host, &rest[host.len()..])
}

fn key(domain: &str, path: &str, name: &str) -> CookieKey {
    CookieKey {
        domain: domain.into(),
        path: path.into(),
        name: name.into(),
    }
}

#[test]
fn domains_are_stored_in_one_form() {
    for (host, domain) in [
        ("[::1]", "[::1]"),
        ("[2001:DB8::1]", "2001:db8::1"),
        ("b\u{fc}cher.de", "B\u{dc}CHER.de"),
        ("xn--bcher-kva.de", "b\u{fc}cher.de"),
    ] {
        let mut jar = CookieJar::default();
        let site = CookieUrl::new("http", host, "/");
        jar.set(&site, &format!("a=1; Domain={domain}"), NOW)
            .unwrap();
        assert_eq!(
            jar.header(&site, None, NOW).as_deref(),
            Some("a=1"),
            "{host}"
        );
    }
}

/// Everybody can get a host right below these domains.
#[test]
fn cookies_do_not_reach_strangers() {
    let evil = url("https://evil.compute.amazonaws.com/");
    let victim = url("https://victim.compute.amazonaws.com/");
    let mut jar = CookieJar::default();
    for domain in ["compute.amazonaws.com", "com"] {
        let line = format!("a=1; Domain={domain}");
        assert_eq!(
            jar.set(&evil, &line, NOW),
            Err(CookieError::PublicSuffix),
            "{domain}"
        );
    }
    // Stored, as in Postman, but only for hosts that are not behind another shared domain.
    jar.set(&evil, "b=1; Domain=amazonaws.com", NOW).unwrap();
    assert_eq!(jar.header(&victim, None, NOW), None);
    let console = url("https://console.amazonaws.com/");
    assert_eq!(jar.header(&console, None, NOW).as_deref(), Some("b=1"));

    let scope = ScriptScope::new("x.dev", ["compute.amazonaws.com"]);
    assert!(!scope.allows_host("victim.compute.amazonaws.com"));
    // A script sees what is sent to its host, not more.
    let nothing: [&str; 0] = [];
    for (host, names) in [
        ("victim.compute.amazonaws.com", vec![]),
        ("console.amazonaws.com", vec!["b"]),
    ] {
        assert_eq!(
            visible(&jar, &ScriptScope::new(host, nothing)),
            names,
            "{host}"
        );
    }
}

#[test]
fn hosts_with_many_parts_are_fast() {
    let start = std::time::Instant::now();
    let mut jar = CookieJar::default();
    let site = CookieUrl::new(
        "https",
        &format!("{}example.com", "a.".repeat(1_000_000)),
        "/",
    );
    jar.set(&site, "a=1", NOW).unwrap();
    assert_eq!(jar.header(&site, None, NOW).as_deref(), Some("a=1"));
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn max_age_counts_from_the_last_response() {
    let mut jar = CookieJar::default();
    let site = url("http://example.com/");
    jar.set(&site, "a=1; Max-Age=10", NOW).unwrap();
    jar.set(&site, "a=2; Max-Age=10", NOW + 9_000).unwrap();
    assert_eq!(
        jar.header(&site, None, NOW + 18_999).as_deref(),
        Some("a=2")
    );
    assert_eq!(jar.header(&site, None, NOW + 19_000), None);
    assert_eq!(jar.iter().count(), 1);
    jar.remove_expired(NOW + 19_000);
    assert_eq!(jar.iter().count(), 0);
}

#[test]
fn typed_header_comes_first() {
    let mut jar = CookieJar::default();
    let site = url("http://example.com/");
    assert_eq!(jar.header(&site, None, NOW), None);
    assert_eq!(jar.header(&site, Some("x=y"), NOW).as_deref(), Some("x=y"));
    jar.set(&site, "a=1", NOW).unwrap();
    assert_eq!(
        jar.header(&site, Some("a=0"), NOW).as_deref(),
        Some("a=0; a=1")
    );
}

#[test]
fn errors_say_what_is_wrong() {
    let mut jar = CookieJar::default();
    let site = url("https://a.example.com/");
    for (line, error) in [
        ("", CookieError::Malformed),
        ("a=\u{1}", CookieError::Malformed),
        ("a=1; Domain=com", CookieError::PublicSuffix),
        ("a=1; Domain=b.example.com", CookieError::OtherDomain),
        ("__Host-a=1", CookieError::Prefix),
    ] {
        assert_eq!(jar.set(&site, line, NOW), Err(error), "{line}");
    }
    assert!(jar.take_changes().is_empty());
}

#[test]
fn user_edits() {
    let mut jar = CookieJar::default();
    let first = key("example.com", "/", "a");
    let stored = jar.edit("example.com", "a=1; HttpOnly", None, NOW);
    assert_eq!(stored, Ok(CookieOutcome::Stored(first.clone())));
    let line = jar.get(&first).unwrap().to_set_cookie();
    assert_eq!(line, "a=1; Path=/; HttpOnly");

    let second = key("example.com", "/x", "b");
    let line = "b=2; Path=/x; Domain=example.com; Expires=Fri, 01 Jan 2100 00:00:00 GMT; Secure; SameSite=None; Priority=High";
    jar.edit("example.com", line, Some(&first), NOW + 1)
        .unwrap();
    assert!(jar.get(&first).is_none());
    let cookie = jar.get(&second).unwrap().clone();
    assert_eq!(
        cookie.to_set_cookie(),
        "b=2; Expires=Fri, 01 Jan 2100 00:00:00 GMT; Domain=example.com; Path=/x; Secure; SameSite=None; Priority=High"
    );
    // Reading back what the edit screen shows changes nothing.
    jar.edit(
        "example.com",
        &cookie.to_set_cookie(),
        Some(&second),
        NOW + 2,
    )
    .unwrap();
    assert_eq!(jar.get(&second), Some(&cookie));

    // A refused edit leaves the old cookie alone.
    assert!(
        jar.edit("example.com", "b=3; Domain=com", Some(&second), NOW)
            .is_err()
    );
    assert_eq!(jar.get(&second), Some(&cookie));
}

#[test]
fn edits_keep_unusual_cookies() {
    let mut jar = CookieJar::default();
    let site = url("https://example.com/");
    let nameless = key("example.com", "/", "");
    // The value has a "=", and the date is after the year 9999.
    for (set, value) in [("==a=b", "=a=b"), ("= =a=", "a=")] {
        jar.set(&site, &format!("{set}; Max-Age=999999999999"), NOW)
            .unwrap();
        assert_eq!(jar.header(&site, None, NOW).as_deref(), Some(value));
        let line = jar.get(&nameless).unwrap().to_set_cookie();
        let end = "; Expires=Fri, 31 Dec 9999 23:59:59 GMT; Path=/";
        assert_eq!(line, format!("= ={value}{end}"));
        jar.edit("example.com", &line, Some(&nameless), NOW)
            .unwrap();
        assert_eq!(jar.header(&site, None, NOW).as_deref(), Some(value));
        assert_eq!(jar.iter().count(), 1);
    }
}

#[test]
fn changes_for_the_database() {
    let mut jar = CookieJar::default();
    let site = url("http://example.com/");
    for line in ["a=1", "b=1", "c=1", "a=2", "c=; Max-Age=0"] {
        jar.set(&site, line, NOW).unwrap();
    }
    let changes = jar.take_changes();
    let CookieChange::Put(a) = &changes[0] else {
        panic!("{changes:?}")
    };
    assert_eq!((a.value.as_str(), a.attributes.sequence), ("2", 0));
    assert!(matches!(&changes[1], CookieChange::Put(b) if b.key.name == "b"));
    assert_eq!(
        changes[2],
        CookieChange::Remove(key("example.com", "/", "c"))
    );
    assert!(jar.take_changes().is_empty());

    // A new jar from the stored rows behaves the same and continues the order.
    let rows: Vec<Cookie> = jar.iter().cloned().collect();
    let json = serde_json::to_string(&rows[1].attributes).unwrap();
    assert_eq!(
        serde_json::from_str::<CookieAttributes>(&json).unwrap(),
        rows[1].attributes
    );
    let mut again = CookieJar::from_stored(rows);
    again.set(&site, "0=new", NOW).unwrap();
    assert_eq!(
        again.header(&site, None, NOW).as_deref(),
        Some("a=2; b=1; 0=new")
    );

    again.take_changes();
    again.remove_domain("example.com");
    assert_eq!(again.take_changes().len(), 3);
    jar.clear();
    assert_eq!(jar.take_changes().len(), 2);
    assert!(!jar.remove(&key("example.com", "/", "a")));
    assert!(jar.take_changes().is_empty());
}

#[test]
fn debug_output_has_no_value() {
    let mut jar = CookieJar::default();
    jar.set(&url("http://example.com/"), "a=hunter2", NOW)
        .unwrap();
    let text = format!("{jar:?} {:?}", jar.clone().take_changes());
    assert!(text.contains("example.com") && !text.contains("hunter2"));
}

fn sample_jar() -> CookieJar {
    let mut jar = CookieJar::default();
    for (site, line) in [
        ("https://api.example.com/", "main=1"),
        ("https://api.example.com/", "parent=1; Domain=example.com"),
        ("https://example.com/", "parenthost=1"),
        ("https://www.example.com/", "sibling=1"),
        ("https://sub.api.example.com/", "below=1"),
        ("https://partner.net/", "partner=1"),
        ("https://x.partner.net/", "partnersub=1"),
        ("https://evil.org/", "evil=1"),
        ("https://partner.net.evil.org/", "tricky=1"),
    ] {
        jar.set(&url(site), line, NOW).unwrap();
    }
    jar.take_changes();
    jar
}

fn visible(jar: &CookieJar, scope: &ScriptScope) -> Vec<String> {
    let mut names: Vec<_> = jar
        .visible_to_script(scope)
        .map(|c| c.key.name.clone())
        .collect();
    names.sort();
    names
}

#[test]
fn scripts_see_only_allowed_domains() {
    let mut jar = sample_jar();
    let nothing: [&str; 0] = [];
    let scope = ScriptScope::new("API.example.com", nothing);
    assert!(scope.allows_host("api.example.com"));
    for host in [
        "example.com",
        "sub.api.example.com",
        "www.example.com",
        "evil.org",
        "",
    ] {
        assert!(!scope.allows_host(host), "{host}");
    }
    assert_eq!(visible(&jar, &scope), ["main", "parent"]);

    let scope = ScriptScope::new("api.example.com", [" *.Partner.net ", ""]);
    assert!(scope.allows_host("partner.net") && scope.allows_host("a.b.partner.net"));
    assert!(!scope.allows_host("partner.net.evil.org") && !scope.allows_host("xpartner.net"));
    assert_eq!(
        visible(&jar, &scope),
        ["main", "parent", "partner", "partnersub"]
    );

    jar.remove_visible_to_script(&scope);
    assert_eq!(jar.iter().count(), 5);
    assert_eq!(jar.take_changes().len(), 4);
    assert_eq!(visible(&jar, &scope), [""; 0]);
}

#[test]
fn script_scope_without_wide_entries() {
    let jar = sample_jar();
    for entry in ["com", "org", "co.uk", "."] {
        let scope = ScriptScope::new("other.dev", [entry]);
        assert_eq!(visible(&jar, &scope), [""; 0], "{entry}");
        assert!(
            !scope.allows_host("evil.org") && !scope.allows_host("a.co.uk"),
            "{entry}"
        );
    }
    // A single name is fine when it is the host itself.
    assert!(ScriptScope::new("x.dev", ["localhost"]).allows_host("localhost"));
    assert!(ScriptScope::new("[::1]", ["10.0.0.1"]).allows_host("::1"));
    assert!(!ScriptScope::new("x.dev", ["0.0.1"]).allows_host("10.0.0.1"));
    let message = ScriptScope::denied_message("evil.org");
    assert_eq!(
        message,
        "CookieStore: programmatic access to \"evil.org\" is denied"
    );
}

proptest! {
    #[test]
    fn never_panics(
        line in "[ab=;, \\t\\x00:.0-9\\u{e9}/-]{0,30}",
        attribute in "(Expires|Max-Age|Domain|Path)=[ a-z0-9:.,\\u{e9}/-]{0,24}",
        host in "[a.\\[\\]:1\\u{e9}]{0,10}",
        target in "[/a?\\u{e9}]{0,8}",
    ) {
        let mut jar = CookieJar::default();
        let url = CookieUrl::new("http", &host, &target);
        let _ = jar.set(&url, &format!("{line};{attribute}"), i64::MAX);
        let _ = jar.set(&url, &format!("a=b;{attribute}"), i64::MIN);
        jar.header(&url, None, 0);
        jar.iter().for_each(|cookie| drop(cookie.to_set_cookie()));
    }

    #[test]
    fn the_edit_screen_changes_nothing_by_itself(
        pair in "[ab= \"%\\u{e9}]{0,6}",
        attributes in prop::collection::vec(
            "(Path=/[a =]{0,3}|Domain=(example.com|a.example.com)|Secure|HttpOnly|SameSite=(Lax|None)\
             |Max-Age=[1-9][0-9]{0,30}|[xX=]{0,3})",
            0..5,
        ),
    ) {
        // Dates have no milliseconds.
        let now = NOW / 1000 * 1000;
        let mut jar = CookieJar::default();
        let line = format!("{pair}; {}", attributes.join("; "));
        if let Ok(CookieOutcome::Stored(key)) = jar.set(&url("https://a.example.com/x/y"), &line, now) {
            let mut before = jar.get(&key).unwrap().clone();
            let edited = jar.edit(&key.domain, &before.to_set_cookie(), Some(&key), now);
            prop_assert_eq!(edited, Ok(CookieOutcome::Stored(key.clone())), "{}", before.to_set_cookie());
            before.expires_at = before.expires_at.map(|time| time.min(LAST_DATE));
            prop_assert_eq!(jar.get(&key), Some(&before));
            prop_assert_eq!(jar.iter().count(), 1);
        }
    }

    #[test]
    fn a_host_cookie_never_leaves_its_host(host in "[ab.]{1,8}", other in "[ab.]{1,8}") {
        let mut jar = CookieJar::default();
        let (from, to) = (CookieUrl::new("http", &host, "/"), CookieUrl::new("http", &other, "/"));
        jar.set(&from, "a=1", NOW).unwrap();
        prop_assert_eq!(jar.header(&to, None, NOW).is_some(), from.host() == to.host());
    }
}
