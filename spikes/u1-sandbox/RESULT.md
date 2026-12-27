# U1, engine part: the Postman sandbox in QuickJS

Conclusion: **the `postman-sandbox` 6.9.0 sandbox runs unchanged in QuickJS.** All criteria of the engine part passed, with two notes: `ferrijs-intl` does not match Node, and a 50 MB JSON body only fits if it is parsed once under the 512 MB limit.

Machine: macOS 27, Apple M5, Rust 1.100.0, `rquickjs` 0.15.0. Timings are provisional because other tests ran at the same time (load 5 to 14 on 10 cores).

| Criterion | Result | Numbers |
|---|---|---|
| Sandbox is loaded and answers `ping` | Passed | Ready in 43–47 ms as bytecode, 133–206 ms from source code. Initial memory 15 MB |
| `postman-sandbox` unit tests | Passed | 359 passed, 10 pending, 1 failed. Chrome: 360 passed, 10 pending. The only difference: `Intl` does not exist |
| Three-level collection compared with `postman-runtime` 7.57.0 | Passed | 159 of 159 events in sequence are the same. Console 56/56, tests 11/11, final variables 13/13, requests sent 7/7. Only the engine's wording of syntax errors differs |
| 11 groups of `pm.*` features and built-in libraries | Passed, with a list of differences | Console 132/145, tests 48/50, requests 19/19. The rest is in the list below |
| Endless scripts (34 kinds) | Passed | Limit 10 seconds: the slowest stopped at 11.01 seconds. The next script was always normal |
| Floods of logs, variables, requests (29 kinds) | Passed | Memory of the main application at most 245 MB, mostly below 90 MB |
| Empty script / first time | Passed | 0.7–3 ms / 36–97 ms. First launch after the program is built: 344–514 ms |
| JSON 5 MB / 50 MB | Passed / partial | 59–116 ms / 0.5–1.4 seconds. If parsed twice, anything above 25 MB goes over 512 MB. With 1 GB, 50 MB finishes in 1.3 seconds |
| HMAC-SHA256 1 MB | Passed | 0.30–0.76 seconds with CryptoJS |
| AES 1 MB | Passed | Encryption 0.4–1.1 seconds, decryption 0.5–1.4 seconds |
| RSA-2048 | Passed | 0.74–1.46 seconds (jsrsasign, node-forge); through `crypto.subtle` about 1 ms |
| `ferrijs-intl` 0.13.1 | **Failed** | 1,039 of 1,125 are the same. `toLocaleDateString('id-ID')` gives `01/01/1970`, Node `1/1/1970` |
| `postman-code-generators` | Passed | 5,202 of 5,202 snippets are the same: 51 requests, 11 variants (8 languages), all options. Ready in 7 ms |
| UI keeps responding | Not tested yet | This part has no UI |
| macOS isolation, lock removed, collection survey | Not here | Done by the other part of U1 |

## Important findings

1. **Running out of memory can look like success.** QuickJS sometimes throws `null` when memory runs out, and the sandbox takes that as no error. Now our allocator records the refusal, and the process is stopped with a clear message.
2. **Native helpers can go past the memory limit.** An early version of `TextEncoder` made the process use 8.9 GB. Now the result is copied into the memory of the engine, and the whole process has a second limit (engine limit + 384 MB).
3. **Internal QuickJS errors cannot be caught by `try/catch`**, for example `s += s` until it is too long. The script hung until the time limit. Now it is stopped at once.
4. **The sandbox's `Buffer` is too wasteful** for large bodies (50 MB runs out of memory). Replaced by native functions through a prelude script, without changing the sandbox file.
5. **CryptoJS PBKDF2 with 100,000 rounds** does not finish in 10 seconds. With a native helper: 18 ms, same result.
6. **Half an emoji (lone surrogate)** in one variable made the whole result of the script disappear, because JSON in Rust rejects it. This is fixed.
7. Two `pm.sendRequest` calls that run at the same time sometimes arrive at the server in reverse order (3 of 8 rounds), because this test uses one thread per request. The real engine must start them from one task, in the order of the calls.

## Remaining differences from Postman

- Wording of engine errors: `cannot read property 'x' of undefined`, not `Cannot read properties of undefined (reading 'x')`; `not a function` without the name of the function.
- `Intl` does not exist. `toLocaleString`, `toLocaleDateString`, `toLocaleTimeString` and `localeCompare` run without language data and give one warning per script.
- `ReadableStream`, `CompressionStream` and `RegExp.$1` do not exist.
- `new Date().toString()` does not contain the time zone name in brackets.
- `crypto.subtle` only: SHA-1/256/384/512, HMAC, AES-CBC, AES-CTR (128), AES-GCM (IV 96 bits), PBKDF2, HKDF and RSASSA-PKCS1-v1_5, with `raw`, `pkcs8`, `spki` keys. Anything else gives `NotSupportedError`.

## Proposed limits (per script)

Console box: 5,000 entries, 1 MB per entry, 16 MB in total; the rest is dropped and counted. Test results 10,000. Variable changes 10,000 or 16 MB. `pm.sendRequest` 1,000, 10 at the same time, 50 MB per response. All messages other than Console 64 MB, one message 32 MB. Cookie calls 10,000. Engine memory 512 MB, or 1 GB if the body is above 20 MB; body at most 50 MB.

## Repeating it

```sh
cargo test --release && cargo build --release
./target/release/{speed,endless,flood,hostile} ./target/release/script-host
golden/run-node.sh && golden/run-host.sh && node golden/compare.js
node node/codegen/compare.js
```

The details are in `results/`. Only macOS was tested; Windows and Linux not yet.
