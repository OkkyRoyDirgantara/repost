//! speed [script-host] [filter]: time of typical work inside scripts.
//! Each case runs in a new process, as a real send would.

use script_engine::probe::{Probe, footprint, mb};
use serde_json::json;
use std::time::Instant;

type Any = Box<dyn std::error::Error>;

fn json_body(size: usize) -> Vec<u8> {
    let mut out = String::with_capacity(size + 200);
    out.push('[');
    let mut i = 0u64;
    while out.len() < size {
        if i > 0 {
            out.push(',');
        }
        out += &format!(r#"{{"id":{i},"name":"Barang nomor {i} é","price":{}.5,"tags":["a","b","c"],"ok":true,"none":null}}"#, i % 997);
        i += 1;
    }
    out.push(']');
    out.into_bytes()
}

fn main() -> Result<(), Any> {
    let mut probe = Probe::from_args()?;
    if let Some(mb) = std::env::var("ENGINE_MB").ok().and_then(|v| v.parse::<usize>().ok()) {
        probe.limits.engine_memory = mb << 20;
    }
    let filter = std::env::args().nth(2).unwrap_or_default();
    let node = concat!(env!("CARGO_MANIFEST_DIR"), "/../../node/node_modules");
    let read = |p: &str| std::fs::read_to_string(format!("{node}/{p}"));
    let key = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../golden/test-key.pem"))?;
    let libs = json!({ "values": [
        { "key": "forge", "value": read("node-forge/dist/forge.min.js")? },
        { "key": "rsasign", "value": read("jsrsasign/lib/jsrsasign-all-min.js")? },
        { "key": "pem", "value": key },
    ] });
    let none = json!({ "values": [] });

    // First run, from the start of the process.
    if filter.is_empty() || "first".contains(&filter) {
        let mut t: Vec<f64> = Vec::new();
        for _ in 0..10 {
            let start = Instant::now();
            let mut host = probe.host()?;
            let o = probe.run(&mut probe.runner(), &mut host, "pm.test('a', () => {})", Some(b"{}"), none.clone());
            assert_eq!(o.tests.len(), 1, "{}", o.error());
            t.push(start.elapsed().as_secs_f64() * 1e3);
        }
        println!("first script incl. process start: {} ms", t.iter().map(|t| format!("{t:.0}")).collect::<Vec<_>>().join(" "));
    }
    let empty = |code: &str| -> Result<Vec<f64>, Any> {
        let mut host = probe.host()?;
        let mut runner = probe.runner();
        (0..10).map(|_| Ok(probe.run(&mut runner, &mut host, code, Some(b"{}"), none.clone()).time.as_secs_f64() * 1e3)).collect()
    };
    if filter.is_empty() || "empty".contains(&filter) {
        println!("empty script, 10 runs in one process: {} ms", empty(";")?.iter().map(|t| format!("{t:.1}")).collect::<Vec<_>>().join(" "));
    }

    let time = "const T = Date.now(); const done = (...a) => console.log(Date.now() - T, ...a);";
    let mb1 = "const text = 'abcdefgh'.repeat(131072); const C = require('crypto-js');";
    let cases: Vec<(&str, usize, bool, String)> = vec![
        ("json 1 MB", 1, false, "done(pm.response.json().length)".into()),
        ("json 5 MB", 5, false, "done(pm.response.json().length)".into()),
        ("json 5 MB, typical checks", 5, false, "pm.test('t', () => { const j = pm.response.json(); pm.expect(j).to.be.an('array'); pm.expect(j[5].id).to.eql(5); pm.response.to.have.jsonBody(); }); done()".into()),
        ("json 10 MB", 10, false, "done(pm.response.json().length)".into()),
        ("json 20 MB", 20, false, "done(pm.response.json().length)".into()),
        ("json 50 MB", 50, false, "done(pm.response.json().length)".into()),
        ("json 20 MB, typical checks", 20, false, "pm.test('t', () => { const j = pm.response.json(); pm.expect(j).to.be.an('array'); pm.expect(j[5].id).to.eql(5); pm.response.to.have.jsonBody(); }); done()".into()),
        ("json 25 MB, typical checks", 25, false, "pm.test('t', () => { const j = pm.response.json(); pm.expect(j).to.be.an('array'); pm.expect(j[5].id).to.eql(5); pm.response.to.have.jsonBody(); }); done()".into()),
        ("json 30 MB, typical checks", 30, false, "pm.test('t', () => { const j = pm.response.json(); pm.expect(j).to.be.an('array'); pm.expect(j[5].id).to.eql(5); pm.response.to.have.jsonBody(); }); done()".into()),
        ("json 40 MB, typical checks", 40, false, "pm.test('t', () => { const j = pm.response.json(); pm.expect(j).to.be.an('array'); pm.expect(j[5].id).to.eql(5); pm.response.to.have.jsonBody(); }); done()".into()),
        ("json 50 MB, typical checks", 50, false, "pm.test('t', () => { const j = pm.response.json(); pm.expect(j).to.be.an('array'); pm.expect(j[5].id).to.eql(5); pm.response.to.have.jsonBody(); }); done()".into()),
        ("json 50 MB, parsed twice", 50, false, "const a = pm.response.json(), b = pm.response.json(); done(a.length, b.length)".into()),
        ("text 50 MB", 50, false, "done(pm.response.text().length)".into()),
        ("JSON.parse(responseBody) 50 MB", 50, false, "done(JSON.parse(responseBody).length)".into()),
        ("schema 5 MB (ajv)", 5, false, "pm.response.to.have.jsonSchema({ type: 'array', items: { type: 'object', required: ['id'], properties: { id: { type: 'integer' }, name: { type: 'string' } } } }); done()".into()),
        ("CryptoJS SHA256 1 MB", 0, false, format!("{mb1} done(C.SHA256(text).toString())")),
        ("CryptoJS SHA512 1 MB", 0, false, format!("{mb1} done(C.SHA512(text).toString().slice(0, 32))")),
        ("CryptoJS MD5 1 MB", 0, false, format!("{mb1} done(C.MD5(text).toString())")),
        ("CryptoJS HMAC-SHA256 1 MB", 0, false, format!("{mb1} done(C.HmacSHA256(text, 'key').toString())")),
        ("CryptoJS AES 1 MB, key", 0, false, format!("{mb1} const k = C.enc.Hex.parse('00112233445566778899aabbccddeeff'); const e = C.AES.encrypt(text, k, {{ iv: k }}); done('enc', e.ciphertext.sigBytes); const p = C.AES.decrypt(e, k, {{ iv: k }}).toString(C.enc.Utf8); done('dec', p === text)")),
        ("CryptoJS AES 1 MB, passphrase and text", 0, false, format!("{mb1} const e = C.AES.encrypt(text, 'secret').toString(); done('enc', e.length); done('dec', C.AES.decrypt(e, 'secret').toString(C.enc.Utf8) === text)")),
        ("CryptoJS PBKDF2 1000", 0, false, format!("{mb1} done(C.PBKDF2('p', 's', {{ keySize: 8, iterations: 1000 }}).toString())")),
        ("CryptoJS PBKDF2 100000", 0, false, format!("{mb1} done(C.PBKDF2('p', 's', {{ keySize: 8, iterations: 100000 }}).toString())")),
        ("RSA-2048 jsrsasign", 0, true, "var window = {}, navigator = {}; eval(pm.globals.get('rsasign')); done('loaded'); const s = new KJUR.crypto.Signature({ alg: 'SHA256withRSA' }); s.init(pm.globals.get('pem')); s.updateString('hello'); done(s.sign().slice(0, 32))".into()),
        ("RSA-2048 jsrsasign JWT", 0, true, "var window = {}, navigator = {}; eval(pm.globals.get('rsasign')); done('loaded'); done(KJUR.jws.JWS.sign('RS256', { alg: 'RS256' }, { a: 1 }, pm.globals.get('pem')).length)".into()),
        ("RSA-2048 node-forge", 0, true, "var window = {}, navigator = {}, self = {}; eval(pm.globals.get('forge')); const f = window.forge || self.forge; done('loaded'); const md = f.md.sha256.create(); md.update('hello', 'utf8'); done(f.util.bytesToHex(f.pki.privateKeyFromPem(pm.globals.get('pem')).sign(md)).slice(0, 32))".into()),
        ("lodash and moment", 0, false, "const _ = require('lodash'), m = require('moment'); const a = _.range(20000).map((i) => ({ i, k: 'k' + (i % 100) })); done(Object.keys(_.groupBy(a, 'k')).length, _.sortBy(a, 'k').length); for (let i = 0; i < 1000; i++) m('2026-12-24').add(i, 'day').format('YYYY-MM-DD'); done()".into()),
        ("loop 10M", 0, false, "let x = 0; for (let i = 0; i < 1e7; i++) x = (x + i * 3) | 0; done(x)".into()),
        ("subtle all", 0, true, "const t = new TextEncoder().encode('abcdefgh'.repeat(131072)); const k = await crypto.subtle.importKey('raw', new Uint8Array(16), 'AES-CBC', false, ['encrypt']); done('import'); await crypto.subtle.encrypt({ name: 'AES-CBC', iv: new Uint8Array(16) }, k, t); done('aes'); const der = Buffer.from(pm.globals.get('pem').replace(/-----[^-]+-----|\\s/g, ''), 'base64'); const r = await crypto.subtle.importKey('pkcs8', der, { name: 'RSASSA-PKCS1-v1_5', hash: 'SHA-256' }, false, ['sign']); done('rsa import'); const s = await crypto.subtle.sign('RSASSA-PKCS1-v1_5', r, new TextEncoder().encode('hello')); done(Buffer.from(s).toString('hex').slice(0, 32))".into()),
    ];
    for (name, size, with_libs, code) in cases {
        if !name.to_lowercase().contains(&filter.to_lowercase()) {
            continue;
        }
        let body = if size > 0 { json_body(size << 20) } else { b"{}".to_vec() };
        let mut host = probe.host()?;
        let globals = if with_libs { &libs } else { &none };
        let o = probe.run(&mut probe.runner(), &mut host, &format!("{time} {code}"), Some(&body), globals.clone());
        let peak = footprint(host.pid()).1;
        println!("{name}: total {:.0} ms, host peak {:.0} MB, script says [{}]{}", o.time.as_secs_f64() * 1e3, mb(peak), o.console.join(" | "), if o.error().is_empty() { String::new() } else { format!(" ERROR {}", o.error()) });
    }
    Ok(())
}
