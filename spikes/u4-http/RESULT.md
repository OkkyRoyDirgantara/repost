# Results of U4: HTTP engine

Status: finished, with two open points (comparison with Postman and the local network permission) · 24 December 2026

Test machine: macOS 27, Apple Silicon M5, Rust 1.100.0. Other spikes were being built at the same time, so the timings are provisional.

**Conclusion:** our own codec works. `libcurl` is not needed.

## Criteria

| Criterion | Result | Evidence |
|---|---|---|
| HTTP/1.1 codec | Passed | Mixed letter case, duplicate and interleaved headers, `..`, `%2F` and `%zz` arrive exactly as written |
| Comparison with `postman-runtime` 7.57.0 | **Partial** | 260 fixed cases: 237 the same, 23 different. 3,000 random cases: 2,998 the same. There are 14 kinds of differences that are **not yet** in architecture 6.3 (list below) |
| OpenSSL: built and signed | Passed | OpenSSL 4.1.0 vendored, first build 50 seconds. The ad hoc signature with hardened runtime is valid and the program runs. Developer ID has not been tried yet |
| TLS 1.0 server | Passed | Python (LibreSSL 2.8.3) and Node. Off by default, the error names the cause, works when the setting is switched on |
| Server without secure renegotiation | Passed | Our own test server without RFC 5746. The setting behaves the same as for TLS 1.0 |
| Client certificate | Passed | TLS 1.2, TLS 1.3, and through TLS 1.2 renegotiation (Node server). A real IIS has not been tried yet |
| Old PFX files | Passed | RC2-40 and 3DES made by LibreSSL, with a non-ASCII password |
| Time to localhost < 50 ms | Passed, with a condition | Median: HTTP 0.08 ms, HTTPS 0.71 ms. The **first** HTTPS 78-85 ms (once 141 ms), because loading the system certificates takes 75 ms. After `warm_up()`: 1.5 ms |
| Upload 1 GB form-data, memory grows <= 50 MB | Passed | HTTP +0.9 MB, HTTPS +0.8 MB, HTTP/2 +1.3 MB |
| Cancelling | Passed | 400 requests per round. No late results, and what was cancelled before the send stage never reached the server |
| Pausing and then resuming | Passed | Table below |
| PAC: `HTTPS` and `SOCKS5` | Passed | With a stand-in for the PAC evaluator and test proxies. The PAC engine in `script-host` does not exist yet |
| `proxy-watch` on this machine | Partial | Read in 0.4 ms, but this machine does not use a proxy |
| macOS local network permission | **Not tested yet** | Needs a person at the computer |

Outside the roadmap table, all of these passed too: gzip, deflate, br and zstd with a size limit, chunked/fixed length/until close bodies, 1xx, trailers, broken responses, SSE, the time of each stage, and HTTP, HTTPS, SOCKS4 and SOCKS5 proxies with a login.

## How long a server waits for a paused download

| Server (default settings) | Paused 15 minutes without reading | Paused 5 minutes with small reads |
|---|---|---|
| Node, Python, Go, WEBrick | Continues, complete | Continues, complete |
| Apache 2.4.67 | **Cut off** at 13.6 of 210 MB | Continues, complete |
| Node with a limit of 30 seconds | **Cut off** at 13.7 of 210 MB | Continues, complete |

The client **cannot see** that the server has given up, because its close signal queues behind the data that has not been read yet. That is why the engine reads 2 MB every 15 seconds while paused, for at most 10 minutes, then closes the connection and sends `PausedClosed`. nginx, Kestrel, and long pauses over TLS or HTTP/2 have not been measured yet.

## Differences from Postman that need a decision

| Difference | Engine | Postman |
|---|---|---|
| Non-ASCII header text | Always UTF-8 | Latin-1, UTF-8 or an error, depending on the contents |
| Non-ASCII URL when encoding is switched off | Sent as UTF-8 | Latin-1 or an error |
| `"` and line breaks in form-data names | Become `%22`, `%0D%0A` | Sent raw, so the body can break |
| User sets `Transfer-Encoding: chunked` | Without `Content-Length` | Sends both |
| Cookies on redirect | Worked out again at each step | Cookies that were already deleted are still sent |
| Cookie deleted and then created again | Becomes the last one (RFC 6265) | Goes back to its old position |
| `Referer` on redirect | Without login and fragment | The login is sent along |
| `Location` contains UTF-8 | Encoded once | Encoded twice, the address is wrong |
| Redirect 307 with a file body | Works | Hangs until it times out |
| Redirect 307 with the user's own boundary | Boundary is kept | Replaced |
| API key header name that is a number | In the usual position | Moves to the very front |
| zstd and `x-gzip` | Decoded | Shown raw |
| Wrong gzip label | Raw body and a warning | Error, the body is lost |
| Body cut off | Error, the part that was received is kept | Treated as success |

## Limits of the proof

- The random cases deliberately leave out what is already in the list of differences, and `Referer` is made equal before comparing. The two random cases that differ come from the cookie order above.
- The urlencoded order did not follow architecture 6.3 at first, and the generator of the random cases avoided it. Both have been fixed.

## Other findings

- OpenSSL reads `openssl.cnf` from outside the application (`/usr/local/ssl` or `OPENSSL_CONF`), and that file was shown to be able to switch off TLS 1.3. `tls::init()` prevents this and must be called first of all in `main`.
- Reading while paused may only be stopped while it waits for the network. If it is stopped while writing to disk, the body is corrupted without an error. There is a test that catches this (1,158 stops).
- Client certificates that are requested after the TLS 1.3 handshake are not supported.

## Running it again

```
cargo test -j 4 -p engine-http --features system-proxy
node reference/cases.mjs > reference/cases.json
cargo run --release -p bench -- compare cases.json
cargo run --release -p bench -- overhead
cargo run --release -p bench -- lan-probe <ip:port>
```
