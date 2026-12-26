//! Generated collections in the shape Postman exports.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write;

/// Small deterministic generator, so every run tests the same cases.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 32) as usize) % n
    }
}

/// A v2.1 collection with exactly `requests` requests in folders three levels
/// deep. `example_bytes` is the size of the saved response of every request.
pub fn collection(name: &str, requests: usize, example_bytes: usize) -> String {
    collection_with_bodies(name, requests, example_bytes, 0)
}

/// `body_bytes` is added to the raw body of every request.
pub fn collection_with_bodies(
    name: &str,
    requests: usize,
    example_bytes: usize,
    body_bytes: usize,
) -> String {
    let mut rng = Rng(0xC011_EC71_0A05);
    let mut out = String::new();
    write!(out, r#"{{"info":{{"_postman_id":"{}","name":"{name}","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json","_exporter_id":"1"}},"item":["#, id(&mut rng)).unwrap();
    let mut made = 0;
    let mut group = 0;
    while made < requests {
        if group > 0 {
            out.push(',');
        }
        // One top folder: 5 subfolders with up to 10 requests each.
        write!(
            out,
            r#"{{"name":"Service {group}","description":"Endpoints of service {group}","item":["#
        )
        .unwrap();
        for sub in 0..5 {
            if made >= requests {
                break;
            }
            if sub > 0 {
                out.push(',');
            }
            write!(out, r#"{{"name":"Resource {sub}","item":["#).unwrap();
            for n in 0..10 {
                if made >= requests {
                    break;
                }
                if n > 0 {
                    out.push(',');
                }
                request(&mut out, &mut rng, group, made, example_bytes, body_bytes);
                made += 1;
            }
            out.push_str("]}");
        }
        out.push_str("]}");
        group += 1;
    }
    out.push_str(r#"],"auth":{"type":"bearer","bearer":[{"key":"token","value":"{{token}}","type":"string"}]},"variable":[{"key":"baseUrl","value":"https://api.example.com"},{"key":"apiKey","value":"k-123","type":"secret"}]}"#);
    out
}

fn id(rng: &mut Rng) -> String {
    let (a, b) = (rng.next(), rng.next());
    format!(
        "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xFFFF,
        a & 0xFFF,
        b >> 52,
        b & 0xFFFF_FFFF_FFFF
    )
}

fn request(
    out: &mut String,
    rng: &mut Rng,
    group: usize,
    n: usize,
    example_bytes: usize,
    body_bytes: usize,
) {
    let padding = "x".repeat(body_bytes);
    let method = ["GET", "POST", "PUT", "DELETE", "PATCH"][n % 5];
    let noun = [
        "user", "invoice", "order", "session", "report", "webhook", "product",
    ][rng.below(7)];
    let title = format!("{method} {noun} by id {n}");
    let req = format!(
        r#""request":{{"method":"{method}","header":[{{"key":"Accept","value":"application/json"}},{{"key":"X-Trace","value":"{{{{$guid}}}}","disabled":true,"description":"only for debugging"}}],"body":{{"mode":"raw","raw":"{{\n  \"id\": {n},\n  \"name\": \"{noun} {n}\",\n  \"active\": true,\n  \"note\": \"{padding}\"\n}}","options":{{"raw":{{"language":"json"}}}}}},"url":{{"raw":"{{{{baseUrl}}}}/v{group}/{noun}s/:id?page=1&limit={n}","host":["{{{{baseUrl}}}}"],"path":["v{group}","{noun}s",":id"],"query":[{{"key":"page","value":"1"}},{{"key":"limit","value":"{n}"}}],"variable":[{{"key":"id","value":"{n}"}}]}},"description":"Returns one {noun}. Needs the scope {noun}.read."}}"#
    );
    write!(out, r#"{{"name":"{title}","id":"{}","event":[{{"listen":"test","script":{{"type":"text/javascript","exec":["pm.test('status is 200', function () {{","    pm.response.to.have.status(200);","}});"]}}}}],"protocolProfileBehavior":{{"disableBodyPruning":true}},{req},"response":["#, id(rng)).unwrap();
    if example_bytes > 0 {
        write!(out, r#"{{"id":"{}","name":"OK","originalRequest":{{"method":"{method}","header":[],"url":{{"raw":"{{{{baseUrl}}}}/{noun}"}}}},"status":"OK","code":200,"_postman_previewlanguage":"json","header":[{{"key":"Content-Type","value":"application/json"}}],"cookie":[],"body":"["#, id(rng)).unwrap();
        let stop = out.len() + example_bytes;
        let mut first = true;
        while out.len() < stop {
            if !std::mem::take(&mut first) {
                out.push(',');
            }
            write!(
                out,
                r#"\n  {{\"id\": {}, \"total\": {}.50, \"label\": \"{noun} number {}\"}}"#,
                rng.below(1_000_000),
                rng.below(9999),
                rng.below(1000)
            )
            .unwrap();
        }
        out.push_str(r#"\n]"}"#);
    }
    out.push_str("]}");
}
