//! Native helpers for our own JavaScript.

use crate::raw::{self, slice};
use crate::{bootcode, codec, timers::Timers};
use rquickjs::{Ctx, Function, Object, Result, TypedArray, Value, function::Opt};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

type Bytes<'js> = TypedArray<'js, u8>;

/// Streaming text decoders that a script may have open at a time.
const MAX_DECODERS: usize = 1024;

/// Copies bytes into engine memory. `Bytes::new` would keep the Rust buffer,
/// which the memory limit of the engine does not see.
fn bytes<'js>(ctx: Ctx<'js>, data: impl AsRef<[u8]>) -> Result<Bytes<'js>> {
    Bytes::new_copy(ctx, data)
}

pub fn install<'js>(
    ctx: &Ctx<'js>,
    timers: &Rc<RefCell<Timers>>,
    native: bool,
) -> Result<Object<'js>> {
    let host = Object::new(ctx.clone())?;
    host.set("native", native)?;
    let set = |name: &str, f: Function<'js>| host.set(name, f);

    let t = timers.clone();
    set(
        "arm",
        Function::new(ctx.clone(), move |id: u32, ms: f64| {
            t.borrow_mut().arm(id, ms)
        })?,
    )?;
    let t = timers.clone();
    set(
        "disarm",
        Function::new(ctx.clone(), move |id: u32| t.borrow_mut().disarm(id))?,
    )?;

    set(
        "utf8Encode",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, s: String| bytes(ctx, s))?,
    )?;
    set(
        "random",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, n: usize| {
            let mut buf = vec![0u8; n.min(1 << 16)];
            getrandom::fill(&mut buf)
                .map_err(|_| rquickjs::Exception::throw_message(&ctx, "no random source"))?;
            bytes(ctx, buf)
        })?,
    )?;
    set(
        "hide",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, object: Value<'js>| {
            raw::hide(&ctx, &object);
            object
        })?,
    )?;
    set(
        "handlebars",
        Function::new(ctx.clone(), |ctx: Ctx<'js>| {
            bootcode::HANDLEBARS.run::<Value>(&ctx)
        })?,
    )?;
    text(ctx, &host)?;
    buffers(ctx, &host)?;
    urls(ctx, &host)?;
    crypto(ctx, &host)?;
    Ok(host)
}

fn text<'js>(ctx: &Ctx<'js>, host: &Object<'js>) -> Result<()> {
    use encoding_rs::{DecoderResult, Encoding};
    fn enc(label: &str) -> &'static Encoding {
        Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::UTF_8)
    }
    host.set(
        "encodingName",
        Function::new(ctx.clone(), |label: String| {
            Encoding::for_label_no_replacement(label.as_bytes())
                .map(|e| e.name().to_ascii_lowercase())
        })?,
    )?;
    host.set(
        "decode",
        Function::new(
            ctx.clone(),
            |label: String, bytes: Bytes<'js>, fatal: bool, keep_bom: bool| {
                let (enc, data) = (enc(&label), slice(&bytes));
                let data = match Encoding::for_bom(data) {
                    Some((e, n)) if !keep_bom && e == enc => &data[n..],
                    _ => data,
                };
                if fatal {
                    enc.decode_without_bom_handling_and_without_replacement(data)
                        .map(|t| t.into_owned())
                } else {
                    Some(enc.decode_without_bom_handling(data).0.into_owned())
                }
            },
        )?,
    )?;
    type Decoders = Rc<RefCell<(u32, HashMap<u32, encoding_rs::Decoder>)>>;
    let decoders: Decoders = Rc::default();
    let d = decoders.clone();
    host.set(
        "decoderNew",
        Function::new(ctx.clone(), move |label: String, keep_bom: bool| {
            let e = enc(&label);
            let mut d = d.borrow_mut();
            if d.1.len() >= MAX_DECODERS {
                // Forget the oldest; a script that leaves so many open is broken.
                if let Some(old) = d.1.keys().min().copied() {
                    d.1.remove(&old);
                }
            }
            d.0 += 1;
            let id = d.0;
            d.1.insert(
                id,
                if keep_bom {
                    e.new_decoder_without_bom_handling()
                } else {
                    e.new_decoder_with_bom_removal()
                },
            );
            id
        })?,
    )?;
    let d = decoders;
    host.set(
        "decoderPush",
        Function::new(
            ctx.clone(),
            move |id: u32, bytes: Bytes<'js>, fatal: bool, last: bool| {
                let mut d = d.borrow_mut();
                let dec = d.1.get_mut(&id)?;
                let data = slice(&bytes);
                let mut out = String::with_capacity(
                    dec.max_utf8_buffer_length(data.len()).unwrap_or(data.len()),
                );
                let ok = if fatal {
                    matches!(
                        dec.decode_to_string_without_replacement(data, &mut out, last)
                            .0,
                        DecoderResult::InputEmpty
                    )
                } else {
                    let _ = dec.decode_to_string(data, &mut out, last);
                    true
                };
                if last || !ok {
                    d.1.remove(&id);
                }
                ok.then_some(out)
            },
        )?,
    )?;
    Ok(())
}

fn buffers<'js>(ctx: &Ctx<'js>, host: &Object<'js>) -> Result<()> {
    host.set(
        "bytesToText",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, bytes: Bytes<'js>, enc: String, start: usize, end: usize| {
                let data = slice(&bytes);
                let end = end.min(data.len());
                let data = data.get(start..end).unwrap_or(&[]);
                let text = |s: &str| rquickjs::String::from_str(ctx.clone(), s);
                match enc.as_str() {
                    "hex" => text(&codec::hex(data)),
                    "base64" => text(&codec::base64(data)),
                    "latin1" => text(&data.iter().map(|&b| b as char).collect::<String>()),
                    _ => text(&String::from_utf8_lossy(data)),
                }
            },
        )?,
    )?;
    host.set(
        "textToBytes",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, s: rquickjs::String<'js>, enc: String| {
                if enc == "utf8" {
                    return bytes(ctx, s.to_string()?);
                }
                // Text with lone surrogates is not valid here and simply has no such digits.
                let s = s.to_string().unwrap_or_default();
                bytes(
                    ctx,
                    match enc.as_str() {
                        "hex" => codec::from_hex(&s),
                        "base64" => codec::from_base64(&s),
                        _ => s.encode_utf16().map(|u| u as u8).collect(),
                    },
                )
            },
        )?,
    )?;
    host.set(
        "utf8Length",
        Function::new(ctx.clone(), |s: String| s.len())?,
    )?;
    Ok(())
}

fn urls<'js>(ctx: &Ctx<'js>, host: &Object<'js>) -> Result<()> {
    use url::{Url, form_urlencoded, quirks};
    fn fields(u: &Url) -> Vec<String> {
        vec![
            quirks::href(u).into(),
            quirks::origin(u),
            quirks::protocol(u).into(),
            quirks::username(u).into(),
            quirks::password(u).into(),
            quirks::host(u).into(),
            quirks::hostname(u).into(),
            quirks::port(u).into(),
            quirks::pathname(u).into(),
            quirks::search(u).into(),
            quirks::hash(u).into(),
        ]
    }
    host.set(
        "urlParse",
        Function::new(ctx.clone(), |url: String, base: Opt<Option<String>>| {
            let parsed = match base.0.flatten() {
                Some(b) => Url::parse(&b).and_then(|b| b.join(&url)),
                None => Url::parse(&url),
            };
            parsed.ok().map(|u| fields(&u))
        })?,
    )?;
    host.set(
        "urlSet",
        Function::new(ctx.clone(), |href: String, field: String, value: String| {
            let mut u = Url::parse(&href).ok()?;
            let ok = match field.as_str() {
                "href" => quirks::set_href(&mut u, &value).is_ok(),
                "protocol" => quirks::set_protocol(&mut u, &value).is_ok(),
                "username" => quirks::set_username(&mut u, &value).is_ok(),
                "password" => quirks::set_password(&mut u, &value).is_ok(),
                "host" => quirks::set_host(&mut u, &value).is_ok(),
                "hostname" => quirks::set_hostname(&mut u, &value).is_ok(),
                "port" => quirks::set_port(&mut u, &value).is_ok(),
                "pathname" => {
                    quirks::set_pathname(&mut u, &value);
                    true
                }
                "search" => {
                    quirks::set_search(&mut u, &value);
                    true
                }
                "hash" => {
                    quirks::set_hash(&mut u, &value);
                    true
                }
                _ => false,
            };
            ok.then(|| fields(&u))
        })?,
    )?;
    host.set(
        "formEncode",
        Function::new(ctx.clone(), |s: String| {
            form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>()
        })?,
    )?;
    host.set(
        "formDecode",
        Function::new(ctx.clone(), |s: String| {
            // One name or value, so `&` and `=` are data here.
            let s = s.replace('&', "%26").replace('=', "%3D");
            form_urlencoded::parse(s.as_bytes())
                .next()
                .map(|(k, _)| k.into_owned())
                .unwrap_or_default()
        })?,
    )?;
    Ok(())
}

fn crypto<'js>(ctx: &Ctx<'js>, host: &Object<'js>) -> Result<()> {
    use crate::crypto as c;
    fn out<'js>(ctx: Ctx<'js>, r: Option<Vec<u8>>) -> Result<Option<Bytes<'js>>> {
        r.map(|v| bytes(ctx, v)).transpose()
    }
    host.set(
        "digest",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, h: String, d: Bytes<'js>| {
            out(ctx, c::digest(&h, slice(&d)))
        })?,
    )?;
    host.set(
        "hmac",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, h: String, k: Bytes<'js>, d: Bytes<'js>| {
                out(ctx, c::hmac(&h, slice(&k), slice(&d)))
            },
        )?,
    )?;
    host.set(
        "pbkdf2",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, h: String, p: Bytes<'js>, s: Bytes<'js>, rounds: u32, len: usize| {
                out(ctx, c::pbkdf2(&h, slice(&p), slice(&s), rounds, len))
            },
        )?,
    )?;
    host.set(
        "hkdf",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>,
             h: String,
             k: Bytes<'js>,
             s: Bytes<'js>,
             info: Bytes<'js>,
             len: usize| {
                out(ctx, c::hkdf(&h, slice(&k), slice(&s), slice(&info), len))
            },
        )?,
    )?;
    host.set(
        "aes",
        // Seven values are the most that rquickjs accepts, so the bytes come as one list.
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, mode: String, encrypt: bool, parts: Vec<Bytes<'js>>, extra: u32| {
                let [key, iv, data, aad] = parts.as_slice() else {
                    return Ok(None);
                };
                out(
                    ctx,
                    c::aes(
                        &mode,
                        encrypt,
                        slice(key),
                        slice(iv),
                        slice(data),
                        slice(aad),
                        extra,
                    ),
                )
            },
        )?,
    )?;
    host.set(
        "rsaCheck",
        Function::new(ctx.clone(), |private: bool, der: Bytes<'js>| {
            c::pkcs1::check(private, slice(&der))
        })?,
    )?;
    host.set(
        "rsaSign",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, h: String, der: Bytes<'js>, d: Bytes<'js>| {
                out(ctx, c::pkcs1::sign(&h, slice(&der), slice(&d)))
            },
        )?,
    )?;
    host.set(
        "rsaVerify",
        Function::new(
            ctx.clone(),
            |h: String, der: Bytes<'js>, s: Bytes<'js>, d: Bytes<'js>| {
                c::pkcs1::verify(&h, slice(&der), slice(&s), slice(&d))
            },
        )?,
    )?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use rquickjs::{Context, Runtime};
    use std::time::{Duration, Instant};

    /// Calls every helper with values of every kind, also with bytes whose memory changes while
    /// the values are read. A script cannot reach the helpers, but whoever finds a way must only
    /// get errors. `SCRIPT_FUZZ_SECS` makes it longer.
    #[test]
    fn wrong_values_only_give_errors() {
        const VALUES: &str = r#"
            const evil = (value, act) => ({ toString() { act(); return value; }, valueOf() { act(); return value; } });
            const growing = () => new Uint8Array(new ArrayBuffer(4096, { maxByteLength: 1 << 20 }));
            const gone = () => { const b = new Uint8Array(4096); b.buffer.transfer(); return b; };
            const make = [
                () => undefined, () => null, () => true, () => false, () => 0, () => -1, () => 1.5, () => NaN, () => Infinity,
                () => 2 ** 32, () => 2 ** 53, () => 1e300, () => 10n, () => Symbol("s"), () => "", () => "x", () => "é\ud800",
                () => "\0", () => "x".repeat(70000), () => "http://[::1]:99999/", () => "javascript:x", () => "http://h/?a#b",
                () => pick(["hex", "base64", "latin1", "utf8", "utf-8", "utf-16le", "gb18030", "iso-2022-jp", "replacement", "href", "host", "port", "protocol", "SHA-1", "SHA-256", "SHA-512", "AES-CBC", "AES-CTR", "AES-GCM"]),
                () => pick(["hex", "base64", "utf-8", "SHA-256", "AES-CBC", "AES-GCM", "SHA-384"]),
                () => 128, () => 32, () => 1, () => ({}), () => [], () => [1, 2], () => () => 1, () => new Proxy({}, {}), () => new Proxy(new Uint8Array(4), {}),
                () => new Uint8Array(0), () => new Uint8Array(16), () => new Uint8Array(32).fill(7), () => new Uint8Array(12), () => new Uint8Array(70000).fill(200),
                () => new Uint8Array([48, 130, 1, 34, 48, 13, 6, 9, 42, 134, 72, 134, 247, 13, 1, 1, 1, 5, 0, 3, 130, 1, 15]),
                () => new Uint16Array(8), () => new DataView(new ArrayBuffer(8)), () => new ArrayBuffer(8), gone, growing,
                () => new Uint8Array(new SharedArrayBuffer(64)), () => { const b = growing(); b.buffer.resize(3); return b; },
                () => { const b = new Uint8Array(growing().buffer, 100, 200); b.buffer.resize(50); return b; },
                () => Object.setPrototypeOf({}, Uint8Array.prototype), () => Object.setPrototypeOf(new Uint8Array(8), null),
                () => { const b = growing(); shared.push(b); return b; }, () => evil("hex", () => shared.forEach((b) => b.buffer.resize(0))),
                () => evil(3, () => shared.forEach((b) => b.buffer.resize(1 << 20))),
                () => [new Uint8Array(16), new Uint8Array(16), new Uint8Array(33), new Uint8Array(1)],
                () => [new Uint8Array(32), new Uint8Array(12), growing(), gone()], () => [gone(), gone(), gone(), gone()],
                () => { const l = [new Uint8Array(24), new Uint8Array(16)]; Object.defineProperty(l, 2, { get() { l[0].buffer.transfer(); return new Uint8Array(5); } }); l[3] = l[0]; return l; },
            ];
            let state = SEED >>> 0; const shared = [];
            const below = (n) => { state = (Math.imul(state, 1103515245) + 12345) >>> 0; return (state >>> 8) % n; };
            const pick = (list) => list[below(list.length)];
            const names = Object.keys(host).filter((name) => typeof host[name] === "function");
            let calls = 0, fine = 0;
            for (let i = 0; i < 2000; i++) {
                shared.length = 0;
                const name = pick(names), args = Array.from({ length: below(8) }, () => pick(make)());
                // Billions of rounds take their time, which is what the end of the time is for.
                if (name === "pbkdf2" && typeof args[3] === "number" && args[3] > 1000) args[3] = 2;
                calls++;
                try { host[name](...args); fine++; } catch (e) { if (!(e instanceof Error)) throw e; }
            }
            `${calls} ${fine}`
        "#;
        let seconds = std::env::var("SCRIPT_FUZZ_SECS").map_or(2, |text| text.parse().unwrap());
        let (start, mut seed, mut calls, mut fine) = (Instant::now(), 1_u32, 0_u64, 0_u64);
        while start.elapsed() < Duration::from_secs(seconds) {
            let runtime = Runtime::new().unwrap();
            runtime.set_memory_limit(256 << 20);
            let context = Context::full(&runtime).unwrap();
            context.with(|ctx| {
                let host = install(&ctx, &Rc::default(), true).unwrap();
                // Needs the rest of the prelude, and is no use with wrong values: it has none.
                host.remove("handlebars").unwrap();
                ctx.globals().set("host", host).unwrap();
                let code = VALUES.replace("SEED", &seed.to_string());
                let result: Result<String> = ctx.eval(code);
                let done = result.unwrap_or_else(|_| {
                    let error = ctx.catch();
                    panic!("seed {seed}: {error:?}")
                });
                let (a, b) = done.split_once(' ').unwrap();
                calls += a.parse::<u64>().unwrap();
                fine += b.parse::<u64>().unwrap();
            });
            seed += 1;
        }
        println!(
            "NATIVE {calls} calls, {fine} without an error, {} seeds",
            seed - 1
        );
        assert!(
            fine > calls / 50,
            "hardly any call was valid: {fine} of {calls}"
        );
    }
}
