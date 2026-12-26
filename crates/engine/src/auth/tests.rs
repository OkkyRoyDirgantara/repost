//! Compares every scheme with tables that were made by running postman-runtime 7.57.0 in Node
//! with a fixed clock and a repeatable random source.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use proptest::prelude::*;
use serde::Deserialize;

use super::*;

const NOW_MS: i64 = 1_700_000_000_123;

/// Cases where the reference itself makes a request that cannot work.
const REFERENCE_FAULTS: [&str; 4] = [
    // Signs the parameters of an earlier signature and then removes or repeats them.
    "awsv4 old query",
    "awsv4 old query only",
    // Changes the first of two equal headers to the joined value and still sends the second.
    "awsv4 repeated headers",
    // Sends an empty header instead of a message.
    "hawk bad algorithm",
];

/// The random source of the Node script.
#[derive(Default)]
struct Counter(u32);

impl Entropy for Counter {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), AuthError> {
        for byte in out {
            self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
            *byte = (self.0 >> 16) as u8;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Param {
    name: String,
    /// Name of a key in `auth-keys.json`.
    key: Option<String>,
    /// Text of a value that is an object or a list. Its key order matters.
    json: Option<String>,
    value: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Body {
    text: String,
    repeat: usize,
}

#[derive(Deserialize)]
struct Request {
    method: String,
    scheme: String,
    authority: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Body,
    form: Vec<(String, String)>,
    raw_url: bool,
}

impl Request {
    fn as_auth<'a>(&'a self, body: Option<&'a [u8]>) -> AuthRequest<'a> {
        AuthRequest {
            method: &self.method,
            target: &self.target,
            scheme: &self.scheme,
            authority: &self.authority,
            headers: &self.headers,
            body,
            body_digest: None,
            form: &self.form,
            raw_url: self.raw_url,
        }
    }
}

#[derive(Deserialize)]
struct Case {
    name: String,
    kind: String,
    params: Vec<Param>,
    request: Request,
    error: Option<String>,
    target: String,
    headers: Vec<(String, String)>,
    form: Vec<(String, String)>,
}

fn keys() -> HashMap<String, String> {
    serde_json::from_str(include_str!("../../tests/fixtures/auth-keys.json")).unwrap()
}

fn to_param(value: Option<serde_json::Value>) -> ParamValue {
    match value {
        None | Some(serde_json::Value::Null) => ParamValue::Null,
        Some(serde_json::Value::Bool(value)) => ParamValue::Bool(value),
        Some(serde_json::Value::Number(number)) => ParamValue::Number(number.as_f64().unwrap()),
        Some(serde_json::Value::String(text)) => ParamValue::Text(text),
        Some(other) => ParamValue::Json(other.to_string()),
    }
}

fn to_params(params: Vec<Param>, keys: &HashMap<String, String>) -> AuthParams {
    let value = |p: &mut Param| match (&p.key, p.json.take()) {
        (Some(key), _) => ParamValue::Text(keys[key].clone()),
        (None, Some(json)) => ParamValue::Json(json),
        (None, None) => to_param(p.value.take()),
    };
    params
        .into_iter()
        .map(|mut p| (std::mem::take(&mut p.name), value(&mut p)))
        .collect()
}

fn sorted(headers: &[(String, String)]) -> Vec<(String, String)> {
    let mut sorted: Vec<_> = headers.to_vec();
    sorted.sort();
    sorted
}

/// Cuts a random signature off a token and checks it with the public key.
fn verified(headers: &[(String, String)], name: &str, public_key: &str) -> Vec<(String, String)> {
    let mut headers = headers.to_vec();
    let (_, value) = headers
        .iter_mut()
        .find(|(n, _)| n == "Authorization")
        .unwrap();
    let (signed, signature) = value.rsplit_once('.').unwrap();
    let data = signed.strip_prefix("Bearer ").unwrap().as_bytes();
    let signature = URL_SAFE_NO_PAD.decode(signature).unwrap();
    verify(name, public_key, data, &signature);
    *value = signed.to_owned();
    headers
}

fn verify(name: &str, public_key: &str, data: &[u8], signature: &[u8]) {
    use p256::ecdsa::signature::Verifier;
    use rsa::pkcs8::DecodePublicKey;
    let der = js::decode_base64(public_key.split("-----").nth(2).unwrap());
    let is_valid = if name.contains("PS") {
        use rsa::pss::{Signature, VerifyingKey};
        let key = rsa::PublicKey::from_public_key_der(&der).unwrap();
        let signature = Signature::try_from(signature).unwrap();
        match name.get(name.len() - 3..).unwrap() {
            "256" => VerifyingKey::<sha2::Sha256>::new(key).verify(data, &signature),
            "384" => VerifyingKey::<sha2::Sha384>::new(key).verify(data, &signature),
            _ => VerifyingKey::<sha2::Sha512>::new(key).verify(data, &signature),
        }
        .is_ok()
    } else if name.contains("256") {
        let key = p256::ecdsa::VerifyingKey::from_public_key_der(&der).unwrap();
        key.verify(
            data,
            &p256::ecdsa::Signature::from_slice(signature).unwrap(),
        )
        .is_ok()
    } else if name.contains("384") {
        let key = p384::ecdsa::VerifyingKey::from_public_key_der(&der).unwrap();
        key.verify(
            data,
            &p384::ecdsa::Signature::from_slice(signature).unwrap(),
        )
        .is_ok()
    } else {
        let key = p521::ecdsa::VerifyingKey::from_public_key_der(&der).unwrap();
        key.verify(
            data,
            &p521::ecdsa::Signature::from_slice(signature).unwrap(),
        )
        .is_ok()
    };
    assert!(is_valid, "{name}");
}

#[test]
fn schemes_match_the_reference() {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../../tests/fixtures/auth.json")).unwrap();
    assert!(cases.len() > 250);
    compare(cases);
}

/// The same with random parameters, URLs, headers and bodies.
#[test]
fn random_requests_match_the_reference() {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../../tests/fixtures/auth-random.json")).unwrap();
    assert!(cases.len() > 300);
    compare(cases);
}

fn compare(cases: Vec<Case>) {
    let keys = keys();
    let mut failures = Vec::new();
    for case in cases
        .into_iter()
        .filter(|case| !REFERENCE_FAULTS.contains(&&*case.name))
    {
        let params = to_params(case.params, &keys);
        let body = case.request.body.text.repeat(case.request.body.repeat);
        let mut entropy = Counter::default();
        let mut env = AuthEnv {
            now_ms: NOW_MS,
            entropy: &mut entropy,
        };
        let request = case.request.as_auth(Some(body.as_bytes()));
        let result = sign(&case.kind, &params, &request, &mut env);

        // A stream that is hashed in pieces must give the same signature.
        let mut stream = body_digest(&case.kind, &params, request.method, request.headers);
        let digest = stream.take().map(|mut digest| {
            body.as_bytes()
                .chunks(7)
                .for_each(|chunk| digest.update(chunk));
            digest.finish()
        });
        if !body.is_empty() {
            let streamed = AuthRequest {
                body: None,
                body_digest: digest.as_deref(),
                ..request
            };
            let mut entropy = Counter::default();
            let mut env = AuthEnv {
                now_ms: NOW_MS,
                entropy: &mut entropy,
            };
            let from_stream = sign(&case.kind, &params, &streamed, &mut env);
            assert!(from_stream == result, "{}: stream", case.name);
        }

        let output = match (result, case.error) {
            (Ok(output), None) => output,
            (Err(AuthError::Invalid(_)), Some(_)) => continue,
            (result, error) => {
                failures.push(format!("{}: got {result:?}, wanted {error:?}", case.name));
                continue;
            }
        };
        let actual = output.apply(&case.request.as_auth(Some(body.as_bytes())));
        let (mut headers, mut expected) = (sorted(&actual.headers), sorted(&case.headers));
        if case.name.contains(" PS") || case.name.contains(" ES") {
            let bits = case.name.get(case.name.len() - 3..).unwrap();
            let key = if case.name.contains(" PS") {
                "rsa".into()
            } else {
                format!("ec{bits}")
            };
            let public_key = &keys[&format!("{key}.pub")];
            headers = verified(&headers, &case.name, public_key);
            expected = verified(&expected, &case.name, public_key);
        }
        if (&actual.target, &headers, sorted(&actual.form))
            != (&case.target, &expected, sorted(&case.form))
        {
            failures.push(format!(
                "{}:\n  got    {} {headers:?} {:?}\n  wanted {} {expected:?} {:?}",
                case.name, actual.target, actual.form, case.target, case.form
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[derive(Deserialize)]
struct Step {
    /// Missing in the first step, which is the request before any response.
    status: Option<u16>,
    #[serde(default)]
    headers: Vec<(String, String)>,
    error: Option<String>,
    #[serde(default)]
    retry: bool,
    /// The `Authorization` headers of the next request.
    sent: Vec<String>,
}

#[derive(Deserialize)]
struct Flow {
    name: String,
    kind: String,
    params: Vec<Param>,
    steps: Vec<Step>,
}

#[test]
fn challenges_are_answered_like_the_reference() {
    let flows: Vec<Flow> =
        serde_json::from_str(include_str!("../../tests/fixtures/auth-steps.json")).unwrap();
    assert!(flows.len() > 40);
    compare_flows(flows);
}

#[derive(Deserialize)]
struct JsFixture {
    helpers: Vec<HelperCase>,
    json: Vec<JsonCase>,
}

#[derive(Deserialize)]
struct HelperCase {
    text: String,
    trim: String,
    spaces: String,
    number: Option<String>,
    int: Option<String>,
    component: String,
    uri: String,
    from_component: Option<String>,
    from_uri: Option<String>,
    /// Missing where the reference cuts raw characters down to one byte.
    unescape: Option<String>,
    escape: String,
    base64: String,
}

#[derive(Deserialize)]
struct JsonCase {
    text: String,
    out: Option<String>,
}

#[test]
fn javascript_helpers_match_node() {
    let file = include_str!("../../tests/fixtures/auth-js-random.json");
    let fixture: JsFixture = serde_json::from_str(file).unwrap();
    assert!(fixture.helpers.len() > 300 && fixture.json.len() > 300);
    let mut failures = Vec::new();
    for case in fixture.helpers {
        let text = case.text.as_str();
        let number = |number: Option<f64>| number.map(js::number_text);
        let hex: String = js::decode_base64(text)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        for (what, actual, wanted) in [
            ("trim", Some(js::trim(text).to_owned()), Some(case.trim)),
            ("spaces", Some(js::collapse_spaces(text)), Some(case.spaces)),
            ("Number", number(js::number(text)), case.number),
            ("parseInt", number(js::parse_int(text)), case.int),
            (
                "encodeURIComponent",
                Some(js::encode_rfc3986(text)),
                Some(case.component),
            ),
            ("encodeURI", Some(js::encode_uri(text)), Some(case.uri)),
            (
                "decodeURIComponent",
                js::decode_uri_component(text),
                case.from_component,
            ),
            ("decodeURI", js::decode_uri(text), case.from_uri),
            (
                "unescape",
                case.unescape.is_some().then(|| js::decode_lenient(text)),
                case.unescape,
            ),
            ("escape", Some(js::escape(text)), Some(case.escape)),
            ("base64", Some(hex), Some(case.base64)),
        ] {
            if actual != wanted {
                failures.push(format!(
                    "{what} {text:?}: got {actual:?}, wanted {wanted:?}"
                ));
            }
        }
    }
    for JsonCase { text, out } in fixture.json {
        let actual = json::Json::parse(&text).map(|json| {
            let mut object = json::Object::default();
            object.set("k", json);
            object.to_text()
        });
        if actual != out.as_ref().map(|out| format!("{{\"k\":{out}}}")) {
            failures.push(format!("JSON {text:?}: got {actual:?}, wanted {out:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn random_challenges_are_answered_like_the_reference() {
    let file = include_str!("../../tests/fixtures/auth-steps-random.json");
    let flows: Vec<Flow> = serde_json::from_str(file).unwrap();
    assert!(flows.len() > 300);
    compare_flows(flows);
}

fn compare_flows(flows: Vec<Flow>) {
    let mut failures = Vec::new();
    for flow in flows {
        let mut params = to_params(flow.params, &HashMap::new());
        let mut entropy = Counter::default();
        let mut handshake = ntlm::Handshake::default();
        let headers = [("Authorization".to_owned(), "mine".to_owned())];
        let request = request("/dir/index.html", &headers);
        for (at, step) in flow.steps.iter().enumerate() {
            let name = format!("{} step {at}", flow.name);
            if let Some(status) = step.status {
                let next = if flow.kind == "ntlm" {
                    handshake.on_response(&params, status, &step.headers, NOW_MS, &mut entropy)
                } else {
                    digest::on_response(&mut params, status, &step.headers, &mut entropy)
                };
                if (next.is_err(), next == Ok(NextStep::Retry))
                    != (step.error.is_some(), step.retry)
                {
                    failures.push(format!(
                        "{name}: got {next:?}, wanted {:?} {}",
                        step.error, step.retry
                    ));
                    break;
                }
            }
            let output = match flow.kind.as_str() {
                "ntlm" => handshake.sign(),
                _ => digest::sign(&params, &request).unwrap(),
            };
            let sent: Vec<String> = output
                .apply(&request)
                .headers
                .into_iter()
                .map(|(_, value)| value)
                .collect();
            if sent != step.sent {
                failures.push(format!(
                    "{name}:\n  got    {sent:?}\n  wanted {:?}",
                    step.sent
                ));
                break;
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The example of RFC 7616 section 3.9.1, against mistakes in the reference.
#[test]
fn digest_example_of_the_rfc() {
    let server = [(
        "www-authenticate".to_owned(),
        "Digest realm=\"http-auth@example.org\", qop=\"auth, auth-int\", algorithm=SHA-256, \
         nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", \
         opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\""
            .to_owned(),
    )];
    let list = [
        ("username", "Mufasa"),
        ("password", "Circle of Life"),
        ("algorithm", "SHA-256"),
        ("qop", "auth"),
        (
            "clientNonce",
            "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ",
        ),
    ];
    let mut params: AuthParams = list.into_iter().collect();
    let next = digest::on_response(&mut params, 401, &server, &mut Counter::default());
    assert_eq!(next, Ok(NextStep::Retry));
    let output = digest::sign(&params, &request("/dir/index.html", &[])).unwrap();
    assert!(
        output.headers[0].value.contains(
            "response=\"753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1\""
        )
    );
}

#[test]
fn several_challenges_in_one_header() {
    type Expected<'a> = (&'a str, Option<&'a str>, &'a [(&'a str, &'a str)]);
    let cases: [(&str, &[Expected<'_>]); 12] = [
        (
            "Basic realm=\"a, b\"",
            &[("Basic", None, &[("realm", "a, b")])],
        ),
        (
            "Digest realm=\"x\", qop=\"auth,auth-int\", stale = FALSE , Basic realm=\"y\",charset=\"UTF-8\"",
            &[
                (
                    "Digest",
                    None,
                    &[("realm", "x"), ("qop", "auth,auth-int"), ("stale", "FALSE")],
                ),
                ("Basic", None, &[("realm", "y"), ("charset", "UTF-8")]),
            ],
        ),
        (
            "Negotiate, NTLM",
            &[("Negotiate", None, &[]), ("NTLM", None, &[])],
        ),
        (
            "NTLM TlRMTVNTUAAC+/==, Negotiate abc",
            &[
                ("NTLM", Some("TlRMTVNTUAAC+/=="), &[]),
                ("Negotiate", Some("abc"), &[]),
            ],
        ),
        ("Bearer", &[("Bearer", None, &[])]),
        (
            "Digest realm=\"a \\\"b\\\" c\"",
            &[("Digest", None, &[("realm", "a \\\"b\\\" c")])],
        ),
        (
            "Digest realm=\"open",
            &[("Digest", None, &[("realm", "open")])],
        ),
        (
            "Digest realm=, nonce=",
            &[("Digest", None, &[("realm", ""), ("nonce", "")])],
        ),
        ("realm=\"x\", Basic", &[("Basic", None, &[])]),
        (" ,, ,Basic ,", &[("Basic", None, &[])]),
        (
            "@@ Basic \u{e9} realm=x",
            &[("Basic", None, &[("realm", "x")])],
        ),
        ("", &[]),
    ];
    for (value, expected) in cases {
        let challenges = challenge::parse_challenges(value);
        let actual: Vec<_> = challenges
            .iter()
            .map(|c| {
                let params: Vec<_> = c
                    .params
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                (c.scheme.as_str(), c.token.as_deref(), params)
            })
            .collect();
        let expected: Vec<_> = expected
            .iter()
            .map(|(s, t, p)| (*s, *t, p.to_vec()))
            .collect();
        assert_eq!(actual, expected, "{value}");
    }
}

#[test]
fn long_input_takes_linear_time() {
    // A linear reader needs less than a second, a quadratic one several minutes.
    let start = std::time::Instant::now();
    for part in ["Basic, ", "a=\"\\\"", "a ", "a=b,", "NTLM ab c ", "= "] {
        challenge::parse_challenges(&part.repeat(200_000));
    }
    for kind in ["awsv4", "oauth1", "hawk", "edgegrid"] {
        for part in ["a=b&", "%41", "/..", "%", "+"] {
            let target = format!("/?{}", part.repeat(50_000));
            let headers = vec![("Accept".to_owned(), "a".to_owned()); 5_000];
            let _ = sign_with(kind, &[("consumerKey", "a")], &request(&target, &headers));
        }
    }
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

fn request<'a>(target: &'a str, headers: &'a [(String, String)]) -> AuthRequest<'a> {
    AuthRequest {
        method: "GET",
        target,
        scheme: "https",
        authority: "example.com",
        headers,
        body: Some(b""),
        body_digest: None,
        form: &[],
        raw_url: false,
    }
}

fn sign_with(
    kind: &str,
    params: &[(&str, &str)],
    request: &AuthRequest<'_>,
) -> Result<AuthOutput, AuthError> {
    let params = params.iter().copied().collect();
    let mut entropy = Counter::default();
    let mut env = AuthEnv {
        now_ms: NOW_MS,
        entropy: &mut entropy,
    };
    sign(kind, &params, request, &mut env)
}

const AWS: [(&str, &str); 3] = [
    ("accessKey", "AKID"),
    ("secretKey", "s3cr3t"),
    ("service", "s3"),
];

#[test]
fn aws_ignores_an_earlier_signature() {
    let clean = request("/a?b=2", &[]);
    let signed_before = "/a?X-Amz-Signature=1&b=2&X-Amz-Date=20200101T000000Z&X-Amz-Algorithm=x";
    for params in [
        AWS.to_vec(),
        [&AWS[..], &[("addAuthDataToQuery", "true")]].concat(),
    ] {
        let old = request(signed_before, &[]);
        let expected = sign_with("awsv4", &params, &clean).unwrap().apply(&clean);
        assert!(sign_with("awsv4", &params, &old).unwrap().apply(&old) == expected);
    }
}

#[test]
fn aws_signs_repeated_headers_as_one() {
    let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    let (twice, joined) = ([pair("X-A", "1"), pair("X-A", "2")], [pair("X-A", "1,2")]);
    let sign = |headers| sign_with("awsv4", &AWS, &request("/", headers)).unwrap();
    assert!(sign(&twice) == sign(&joined));
}

#[test]
fn private_keys_in_every_format() {
    let keys = keys();
    let token = |algorithm: &str, key: &str| {
        let params = [
            ("algorithm", algorithm),
            ("payload", "{}"),
            ("privateKey", key),
        ];
        sign_with("jwt", &params, &request("/", &[]))
    };
    let windows_lines = keys["rsa.pkcs1"].replace('\n', "\r\n");
    let expected = token("RS256", &keys["rsa.pkcs8"]).unwrap();
    for key in [
        &keys["rsa.pkcs1"],
        &windows_lines,
        &keys["rsa.pkcs1"].replace('\n', " "),
    ] {
        assert!(token("RS256", key).unwrap() == expected);
    }
    for bits in ["256", "384", "512"] {
        let algorithm = format!("ES{bits}");
        let expected = token(&algorithm, &keys[&format!("ec{bits}.pkcs8")]).unwrap();
        assert!(token(&algorithm, &keys[&format!("ec{bits}.sec1")]).unwrap() == expected);
        // OpenSSL writes the curve in a block of its own before the key.
        assert!(token(&algorithm, &keys[&format!("ec{bits}.params")]).is_ok());
    }
    assert!(token("PS256", &keys["rsapss.pkcs8"]).is_ok());

    for (algorithm, key) in [
        ("RS256", &keys["rsapss.pkcs8"]),
        ("RS256", &keys["rsa.encrypted"]),
        ("RS256", &keys["rsa.pub"]),
        ("ES256", &keys["ec384.sec1"]),
        ("ES512", &keys["rsa.pkcs1"]),
    ] {
        let Err(AuthError::Invalid(message)) = token(algorithm, key) else {
            panic!("{algorithm} accepted a wrong key");
        };
        assert!(!message.contains("MII"), "{message}");
    }
}

#[test]
fn unknown_schemes_are_not_sent() {
    for kind in ["vault", "something"] {
        let result = sign_with(kind, &[], &request("/", &[]));
        assert!(matches!(result, Err(AuthError::Unsupported(text)) if text.contains(kind)));
    }
    assert!(sign_with("noauth", &[], &request("/", &[])).unwrap() == AuthOutput::default());
}

#[test]
fn debug_output_has_no_secrets() {
    let params: AuthParams = [("username", "bob"), ("password", "hunter2")]
        .into_iter()
        .collect();
    let output = basic::sign(&params);
    let account = ntlm::Account::from_params(&params);
    let text = format!(
        "{params:?} {:?} {output:?} {account:?}",
        params.get("password")
    );
    assert!(text.contains("Authorization") && text.contains("password"));
    assert!(!text.contains("hunter2") && !text.contains("bob") && !text.contains("Basic"));
}

#[test]
fn system_entropy_gives_different_values() {
    let mut entropy = SystemEntropy;
    let mut env = AuthEnv {
        now_ms: 0,
        entropy: &mut entropy,
    };
    let first = env.uuid_v4().unwrap();
    assert_eq!((first.len(), first.as_bytes()[14]), (36, b'4'));
    assert_ne!(first, env.uuid_v4().unwrap());
}

const KINDS: [&str; 11] = [
    "apikey", "basic", "bearer", "jwt", "digest", "awsv4", "oauth1", "hawk", "asap", "edgegrid",
    "ntlm",
];
const NAMES: [&str; 34] = [
    "key",
    "value",
    "in",
    "username",
    "password",
    "token",
    "algorithm",
    "secret",
    "payload",
    "header",
    "privateKey",
    "realm",
    "nonce",
    "qop",
    "accessKey",
    "secretKey",
    "service",
    "region",
    "addAuthDataToQuery",
    "consumerKey",
    "consumerSecret",
    "signatureMethod",
    "includeBodyHash",
    "authId",
    "authKey",
    "extraData",
    "claims",
    "iss",
    "aud",
    "kid",
    "accessToken",
    "clientToken",
    "clientSecret",
    "maxBodySize",
];
const VALUES: [&str; 12] = [
    "query",
    "HS256",
    "sha256",
    "auth-int",
    "HMAC-SHA256",
    "RSA-SHA1",
    "{\"exp\":\"x\"}",
    "%",
    "-----BEGIN PRIVATE KEY-----MA==-----END ",
    "s3",
    "-5",
    "\u{e9}\n\\\"",
];

proptest! {
    #[test]
    fn never_panics(
        kind in prop::sample::select(&KINDS[..]),
        params in prop::collection::vec(
            (
                prop::sample::select(&NAMES[..]),
                prop_oneof![prop::sample::select(&VALUES[..]).prop_map(str::to_owned), ".{0,12}"],
            ),
            0..20,
        ),
        target in "[/a%?&=.+ \u{e9}]{0,12}",
        authority in "[a:\\[\\]1\u{e9}]{0,8}",
        body in prop::option::of(prop::collection::vec(any::<u8>(), 0..20)),
        now_ms in any::<i64>(),
    ) {
        let headers = [("Date".to_owned(), authority.clone()), (target.clone(), String::new())];
        let form = [(target.clone(), authority.clone())];
        let request = AuthRequest {
            authority: &authority,
            body: body.as_deref(),
            form: &form,
            ..request(&target, &headers)
        };
        let params: AuthParams = params.into_iter().collect();
        let mut entropy = Counter::default();
        let mut env = AuthEnv { now_ms, entropy: &mut entropy };
        if let Ok(output) = sign(kind, &params, &request, &mut env) {
            output.apply(&request);
        }
    }

    #[test]
    fn challenges_never_panic(value in "[a-c =,\"\\\\\t\u{e9}]{0,40}") {
        challenge::parse_challenges(&value);
    }
}
