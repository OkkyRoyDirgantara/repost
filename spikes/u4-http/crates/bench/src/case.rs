//! Turns a request in Postman format into a request of the engine. In the application the
//! `core` crate does this. Here it is only complete enough for the comparison.

use std::sync::Arc;

use engine_http::body::{Body, FormPart, Language, PartValue};
use engine_http::header::{Field, Origin};
use engine_http::proxy::{Proxy, ProxyKind, ProxyRoute};
use engine_http::tls::TlsSettings;
use engine_http::{Auth, Request, Settings};
use serde_json::Value;

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn enabled(rows: &Value) -> impl Iterator<Item = &Value> {
    rows.as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["disabled"].as_bool() != Some(true))
}

fn optional(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

fn body(value: &Value) -> Body {
    if value["disabled"].as_bool() == Some(true) {
        return Body::None;
    }
    match value["mode"].as_str() {
        Some("raw") => Body::Raw {
            text: text(&value["raw"]),
            language: value["options"]["raw"]["language"]
                .as_str()
                .map(|l| match l {
                    "json" => Language::Json,
                    "xml" => Language::Xml,
                    "html" => Language::Html,
                    "javascript" => Language::JavaScript,
                    _ => Language::Text,
                }),
        },
        Some("urlencoded") => Body::UrlEncoded(
            enabled(&value["urlencoded"])
                .map(|row| (text(&row["key"]), text(&row["value"])))
                .collect(),
        ),
        Some("formdata") => Body::FormData(
            enabled(&value["formdata"])
                .map(|row| FormPart {
                    name: text(&row["key"]),
                    value: if row["type"] == "file" {
                        PartValue::Files(match &row["src"] {
                            Value::Array(list) => list.iter().map(|p| text(p).into()).collect(),
                            Value::String(path) => vec![path.into()],
                            _ => Vec::new(),
                        })
                    } else {
                        PartValue::Text(text(&row["value"]))
                    },
                    content_type: optional(&row["contentType"]),
                    file_name: optional(&row["fileName"]),
                })
                .collect(),
        ),
        Some("file") => match value["file"]["src"].as_str() {
            Some(path) => Body::File(path.into()),
            None => Body::None,
        },
        Some("graphql") => {
            let graph = &value["graphql"];
            Body::GraphQl {
                query: graph["query"].as_str().map(str::to_string),
                operation_name: graph["operationName"].as_str().map(str::to_string),
                variables: graph["variables"].as_str().map(str::to_string),
            }
        }
        _ => Body::None,
    }
}

fn auth(value: &Value) -> Option<Auth> {
    let kind = value["type"].as_str()?;
    let get = |key: &str| {
        let row = value[kind].as_array()?.iter().find(|r| r["key"] == key)?;
        Some(text(&row["value"]))
    };
    let get = |key: &str| get(key).unwrap_or_default();
    match kind {
        "basic" => Some(Auth::Basic {
            user: get("username"),
            password: get("password"),
        }),
        "bearer" => Some(Auth::Bearer(get("token"))),
        "apikey" if get("in") == "query" => Some(Auth::ApiKeyQuery {
            name: get("key"),
            value: get("value"),
        }),
        "apikey" => Some(Auth::ApiKeyHeader {
            name: get("key"),
            value: get("value"),
        }),
        _ => None,
    }
}

pub fn request(case: &Value) -> Request {
    let method = case["method"].as_str().unwrap_or("GET").to_uppercase();
    let mut request = Request::new(&method, case["url"].as_str().unwrap_or_default());
    for row in enabled(&case["headers"]) {
        let name = text(&row["key"]);
        // A row without a name is a row that the user has not finished.
        if !name.is_empty() {
            request
                .headers
                .push(Field::new(name, &text(&row["value"]), Origin::User));
        }
    }
    request.body = body(&case["body"]);
    let behavior = &case["behavior"];
    let flag = |name: &str, default: bool| behavior[name].as_bool().unwrap_or(default);
    request.settings = Settings {
        encode_url: !flag("disableUrlEncoding", false),
        follow_redirects: flag("followRedirects", true),
        max_redirects: behavior["maxRedirects"].as_u64().map_or(10, |n| n as u32),
        follow_original_method: flag("followOriginalHttpMethod", false),
        follow_authorization: flag("followAuthorizationHeader", false),
        remove_referer: flag("removeRefererHeaderOnRedirect", false),
        disable_body_pruning: flag("disableBodyPruning", false),
        disabled_headers: behavior["disabledSystemHeaders"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| v.as_bool() == Some(true))
            .map(|(k, _)| k.to_lowercase())
            .collect(),
        // Only for the comparison, so that this line is equal.
        user_agent: "PostmanRuntime/7.57.0".into(),
        timeout: Some(std::time::Duration::from_secs(5)),
        tls: Arc::new(TlsSettings {
            verify: false,
            ..TlsSettings::default()
        }),
        ..Settings::default()
    };
    if let Some(auth) = auth(&case["auth"]) {
        request.authorize(&auth);
    }
    if case["proxy"].is_object() {
        let proxy = &case["proxy"];
        request.settings.proxy = ProxyRoute::via(Proxy {
            kind: ProxyKind::Http,
            host: text(&proxy["host"]),
            port: proxy["port"].as_u64().unwrap_or(80) as u16,
            login: optional(&proxy["username"]).map(|user| (user, text(&proxy["password"]))),
            tunnel: false,
        });
    }
    request
}
