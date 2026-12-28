# Roadmap

Status: approved for work · 24 December 2026 · Revised for Rust + iced · Step 2 was completed on 25 December 2026; its results await your review

Related documents: [PRD](prd.md) · [UI specification](ui-spec.md) · [Architecture](architecture.md) · [Data model](data-model.md)

**Spike results:** [one-page summary](spike-results.md#spike-results). Read that first. It contains: the results of U1 to U5, the claims that turned out to be wrong, the decisions awaiting your confirmation, and the list of things to try by hand.

## 1. Overall order

```mermaid
flowchart LR
  A["Step 1<br/>Documents"] --> B{"Your<br/>approval"}
  B --> C["Step 2<br/>5 spikes"]
  C --> D{"Spike results<br/>reviewed"}
  D --> E["Phase 1<br/>M1 to M6"]
  E --> F["Phase 2"] --> G["Phase 3"]
```

This document contains no time estimates. Estimates only make sense after the spikes are finished, because their results can change the amount of work. The "Size" column only compares the milestones with each other (S, M, L).

Compared with the Electron design, the number of spikes grew from three to five. The reason: we now build the HTTP engine, a number of widgets, and the bridge to the Postman sandbox ourselves.

## 2. Step 2: spikes

The spike code is throwaway code and is kept in `spikes/`. All of it is run on macOS Apple Silicon. The numbers below are proposals; if they need to change, change them before measuring. "Smooth" means that 95% of the frames stay under 16.7 ms with no pause above 100 ms, and that typed text appears after 50 ms at the latest.

**U1 and U2 are done first**, because their results can change the design. U3 to U5 follow.

**How to read the "Result" column.** The five spikes were run on 24 and 25 December 2026, then measured again by two separate reviewers. The column uses four words: passed, partial, failed, and not tested yet. Where the spike report and the re-measurement differ, the result of the re-measurement is given. The test computer was not quiet (other builds running, screen locked), so all timings are provisional and are measured again in M6. All results in these tables are from macOS. What was tried on Windows and Linux later is in [spike results section 5](spike-results.md#5-not-tested-yet).

### U1. The Postman sandbox inside Rust

This is the biggest risk. No other app does this yet, and script compatibility is the main reason for making this app.

| What is tested | Passed when | Result |
|---|---|---|
| The sandbox `postman-sandbox` 6.9.0 is loaded unchanged in QuickJS | No errors, and the sandbox answers `ping`. **If this step fails, the other tests in U1 are not continued** | **Passed.** The sandbox answers `ping` and is ready 41 to 48 ms after the process starts. Its file is identical to the contents of the npm package |
| The unit tests of `postman-sandbox` itself | Everything that passes in Chrome also passes here, except for a written list that is limited to missing web features | **Passed.** 359 passed, 10 pending, 1 failed; in Chrome 360 passed. The only difference: `Intl` does not exist in QuickJS |
| Script order in a collection three levels deep | The Console contents, test results, final variables, and the requests sent are the same as in the recording of `postman-runtime` 7.57.0 | **Passed.** 159 of 159 events have the same order; 2 differences are only the wording of one syntax error. In another collection, two parallel `pm.sendRequest` calls were swapped in 5 of 20 runs; that is work for M5 |
| Endless scripts: loops, promise chains, timers, regex, memory | They stop at most 1 second after the limit; the UI keeps responding; the next send is normal | **Partial.** 34 of 34 stopped, and the next send was normal. The slowest stopped after 11.01 seconds with a limit of 10 seconds, 10 ms above the requirement. "The UI keeps responding" is not tested yet, because this test has no UI |
| A loop that calls `console.log`, `pm.environment.set`, and `pm.sendRequest` | The memory of the main application stays limited, and the limit is recorded | **Partial.** The log is limited correctly: of 100,000 lines, 5,000 are kept. But the memory of the main application rose to 847 MB and 1,200 MB from a single 32 MB frame, 3 of 3 times. The figure of 245 MB in the spike report is wrong. The fix is in M5 |
| macOS isolation, on a signed build | The test program inside `script-host` fails to read user files and the app's data folder, open TCP or UDP connections, look up DNS, read the app's secret key, open other apps or URLs, and read the environment of the main application. Other programs that it starts fail as well. Clipboard access is tried and the result recorded | **Passed.** 32 of 32 attempts were refused and 0 got through, and the re-measurement gave the same. The clipboard is out of reach. The limits: an ad hoc signature and one Mac. 10 of the 32 rows come from a single cause, and 7 rows were counted as refused from an answer other than "not permitted". The comparison test without the lock was not repeated in the re-measurement |
| The lock is removed on purpose | `script-host` refuses to work | **Partial.** Run on the App Sandbox fallback: without its entitlement `script-host` refuses with exit code 77, and with a broken signature macOS kills it at once. Only the author of the test has run it; during the re-measurement the command was blocked. It has to be run once by hand |
| Speed | An empty script takes less than 50 ms; the first time less than 500 ms (NFR-09). JSON of 5 MB less than 500 ms, and 50 MB less than 5 seconds under the memory limit. If only the 50 MB one fails, U1 still passes and the body limit for scripts is lowered | **Passed**, except for the 50 MB part. Empty script 0.7 to 1.2 ms; first time 38 to 40 ms (361 ms for a program that was just built; the spike report recorded up to 514 ms, above the 500 ms limit, and that figure did not recur in the re-measurement). JSON of 5 MB: 60 to 62 ms. JSON of 50 MB: 0.53 seconds when parsed once; with the usual checks only 25 MB passes at 512 MB. With 1 GB, 50 MB passes in 0.97 seconds |
| Cryptography in scripts | HMAC-SHA256 of 1 MB less than 1 second, AES of 1 MB less than 2 seconds, an RSA-2048 signature less than 3 seconds | **Passed.** HMAC-SHA256 0.32 to 0.33 seconds; AES with a direct key 0.28 to 0.33 seconds; RSA-2048 signature 0.48 to 0.60 seconds |
| `Intl` through `ferrijs-intl` | Dates, numbers, and time zones for `id-ID` and `en-US` are the same as in Node. If it is not good enough, the crate is not used and the warning in the Console stays in force; U1 can still pass | **Failed.** 1,039 of 1,125 results are the same as in Node; 86 differ. The crate is not used, and the warning in the Console stays in force |
| Real use | The scripts in at least 100 collections with an open licence are scanned without being run. It is recorded how many use `Intl`, `crypto.subtle`, `RegExp.$1`, and Visualize templates that load libraries from a CDN | **Passed.** 390 collections from 192 repositories were scanned; 240 have scripts. `Intl` 0, `RegExp.$1` 0, libraries from a CDN 0, `crypto.subtle` 5 (one repository), `toLocale*` 1 |
| `postman-code-generators` in the same engine | The output is the same as in Node for the 8 languages in FR-GEN-01 | **Partial.** 5,202 of 5,202 snippets are the same on 51 sample requests. On 1,727 real requests: 18,957 of 18,997 are the same; 36 of the 40 differences are RestSharp snippets. The fix is in M4 |

**If it fails:** the fallbacks are in [architecture section 7.6](architecture.md), namely V8, then a Node only for scripts. Both change the size of the app, so they are brought to you first. A failure of the isolation is not solved by changing the engine; scripts are then not released on that system.

**Conclusion for U1:** partial. Of the 12 rows above, 7 passed, 4 passed in part, and 1 failed. The sandbox is loaded unchanged on macOS, so QuickJS stays and the fallback is not needed. The isolation passed with `sandbox_init`, not with the plain App Sandbox; its comparison test, which runs without the lock, was not repeated in the re-measurement. The only failure is `ferrijs-intl`, and that does not make U1 fail. Three new pieces of work appeared: the memory limit of the event reader (M5), the RestSharp snippets (M4), and the order of parallel `pm.sendRequest` calls (M5).

### U2. The iced foundation

| What is tested | Passed when | Result |
|---|---|---|
| iced 0.14.0 compared with the development version | All tests are run on 0.14.0. On the development version only those that use built-in widgets, because the code editor cannot be built there yet. 0.14.0 stays in use unless a test fails there, passes on the development version, and cannot be fixed by us | **Not tested yet** for the development version. All tests were run on 0.14.0, and none failed because of iced, so 0.14.0 stays in use |
| Shortcuts while the cursor is in a text field or the editor | `⌘K`, `⌘S`, `⌘F`, and `⌘Enter` run their command and type nothing, also while a dialog is open. With the macOS menu installed, `⌘C`, `⌘V`, `⌘X`, and `⌘Z` work exactly once in fields and in the editor | **Passed.** 9 of 9 through the menu and 8 of 8 without a menu; copy, paste, cut, and undo 50 of 50; 0 of 60 last letters lost. The keys were sent by the test program, not pressed by a person yet |
| The panels of candidate C | Three panels with a radius of 10 px on the ground colour: while scrolling, their contents do not cover the corners. The 8 px gap can be dragged. The right panel switches between pushing and covering without flicker | **Partial.** Corners: 752,640 edge pixels did not change during 60 scroll steps. The gap can be dragged (simulated mouse). Switching between pushing and covering did **not** pass: one frame is drawn with the old layout (79,186 of 952,000 pixels differ), and the covering panel still covers the tab bar. That old frame was seen in a test without a window, and has not been counted in a real window yet. The fix is in M1 |
| The header as the macOS title bar | The window can be dragged by the header, a double click zooms only once, full screen works, and the window buttons do not cover the contents of the header | **Partial.** 12 of 12 checks: a double click zooms once, and the window buttons move by 0 px. Dragging the window has never been seen, because its call was only counted. Full screen was not repeated on the latest code |
| Keyboard focus | `Tab` and `F6` reach the buttons, tabs, rail, and sidebar; the focus ring is visible on the primary button and on adjoining rows, in both themes; `Tab` does not leave a dialog | **Passed.** 7 of 7 tests on both renderers: 60 `Tab` stops, `F6` goes through 8 areas, a dialog holds `Tab`. The focus ring was checked pixel by pixel in both themes |
| `VarInput` | `{{variable}}` is coloured, the popover appears, undo works, and typing Chinese and Japanese does not damage the text, also in the code editor | **Partial.** Colours, the popover (off by at most 1 px), and undo passed. Chinese and Japanese are so far tested only with a simulated IME; a real IME has not been tried yet, not in the code editor either |
| Switching tabs | The cursor and undo do not move to another tab | **Passed.** 2 tests on both renderers: the cursor, undo, a drag, and unfinished IME text do not move to another tab |
| Mixed text in JetBrains Mono NL, on a release build | Chinese characters, Arabic letters, and emoji are **shown** and do not kill the app. If they are missing, a fallback font is included | **Passed** on macOS. 0 characters missing for Chinese, Japanese, Korean, Arabic, Hebrew, Thai, Hindi, and emoji; the app does not die. No fallback font has to be included |
| Copying `→`, `é`, and Chinese characters to another app | The text arrives intact. There is a report that iced 0.14 damages it on macOS; if so, our own code writes the clipboard | **Partial.** The 10 bytes written are identical to their source, and the reported damage did not appear. But the test uses a private pasteboard; copying to another app has not been tried yet |
| The theme follows the system | The app changes along when the macOS theme is changed, and a choice of light or dark stays fixed | **Partial.** 7 of 7 checks, with a theme change simulated from inside the app. The theme in System Settings has never been changed |
| A key-value table of 100 rows and a sidebar of 2,000 rows, drawn as in candidate C (chips and radius) | Scrolling and typing are smooth | **Passed** with wgpu. Sidebar in a window: p95 9.2 ms per frame, 0 of 120 frames above 17.7 ms. Table: from key to screen p95 6.8 ms, 20.6 ms at the longest; scrolling the table was only measured without a window (p95 0.17 ms). With the tiny-skia renderer, scrolling the sidebar has p95 18.5 ms, above 16.7 ms. The scrolling was sent by the test program, not by a trackpad |
| Closing the app with `⌘Q`, the Dock, and logout | The last draft is saved | **Partial.** The last letter was saved 12 of 12 times for each of these ways: the menu, the terminate command, the Dock, and logout. Without the interception only `ab` of `abc`. For the red button, the original test lost that letter in 27 of 56 runs because of the order of steps in the test; with a normal order, 50 of 50 were saved. The Dock and logout were simulated from inside the process; the real ones have not been tried yet |

**If it fails:** that depends on the row. For `VarInput`, the first step is a coloured field without a popover. For the header, the built-in title bar is used above it. For the panel corners, the radius is made smaller. For the others, the iced version is reviewed again.

**Conclusion for U2:** none of the fallbacks above has to be used. iced 0.14.0 is good enough, but the header, the menu, and Quit need AppKit code of our own. Six rows are only proven in part so far. Five of them because no person touched the window: all key presses and mouse movements were sent by the test program. The other one, the right panel, because there really is a defect, which is fixed in M1. Known limit: macOS dictation and the Emoji & Symbols panel cannot insert text.

### U3. Large text and the editor

| What is tested | Passed when | Result |
|---|---|---|
| `BigTextView` with JSON of 100 MB, and 100 MB on a single line | Scrolls smoothly, can search and copy; memory goes down again after the tab is closed | **Partial.** Scrolling p95 8.7 to 9.3 ms; search 1.6 to 120 ms; copying 30 MB in 2.6 to 4.9 ms. While the file is being opened there are frames of 25.8 to 56.9 ms. For a body from a file, memory goes down but not to its starting value: 82 MB before opening, a peak of 160 MB, 101 to 124 MB after closing, and flat at around 140 MB over 36 rounds of opening and closing. For a body in memory, memory does **not** go down: 323 MB is left after 60 rounds of opening and closing. That is work for M2 |
| JSON of 10 MB on a single line | Beautified without freezing the UI | **Passed.** 23 ms on a worker thread; in a window 26 to 33 ms, and once 226 ms. The longest frame during that time was 9.7 ms |
| Code editor | Typing in JSON of 2 MB stays smooth. If not, the limit in [architecture section 10](architecture.md) is lowered; below 500 KB counts as failed, and the fallback is iced's `text_editor` with our own undo | **Partial.** JSON of 2 MB with many lines: 9.4 to 10.6 ms per key press. JSON of 2 MB on a single line: p95 11.3 to 21.0 ms depending on the session; 5 of the 14 re-measurement sessions exceeded 16.7 ms. No key press took more than 50 ms. The 2 MB limit stays and is measured again in M2. It passes only with the patched copy of the editor |

**If it fails:** the size limit for display is lowered and the number is updated in the PRD.

**Conclusion for U3:** the size limit is not lowered now. Two things are carried over to M2: the memory for bodies that are kept in memory, and typing in JSON of 2 MB on a single line. Both, and XML folding, were finished in M2.

### U4. HTTP engine

| What is tested | Passed when | Result |
|---|---|---|
| HTTP/1.1 codec | Headers in mixed case, duplicated and interleaved, and paths with `..` and `%2F`, reach the server exactly as written | **Passed.** The bytes arrive exactly as written, 6 of 6 times, also with a separate recorder (7 paths, 15 headers each) |
| Comparison with `postman-runtime` | No differences other than the list in [architecture section 6.3](architecture.md) | **Partial.** 237 of 260 cases are the same. 14 new kinds of difference are accepted as an assumption; 1 more kind is not decided yet. Random cases: 9,994 of 10,000 are the same |
| OpenSSL | It can be built and signed. A TLS 1.0 server, a server without secure renegotiation, client certificates (also those requested through renegotiation), and old PFX files are tested; what is not supported is recorded | **Passed.** OpenSSL 4.1.0 was built in 45 to 50 seconds and signed ad hoc. TLS 1.0, a server without secure renegotiation, a certificate through TLS 1.2 renegotiation, and old PFX files work. That server without secure renegotiation is a test server of our own, not a real old server. Not supported: a certificate requested after the TLS 1.3 handshake. Developer ID and IIS have not been tried yet |
| Speed and memory | The added time to localhost is under 50 ms (NFR-02). A form-data upload of 1 GB does not raise memory by more than 50 MB | **Passed.** The added time is 0.08 ms (HTTP) and 0.7 ms (HTTPS). An upload of 1 GB raises memory by at most 1.3 MB. The condition: the system certificates are loaded when the app opens; without that the first HTTPS request takes 77 to 85 ms |
| Cancelling | 100 requests are cancelled with no late results. A request that is cancelled while it is being prepared never reaches the test server | **Passed.** 399 to 400 of 400 requests were cancelled per session, with no late results. 38 to 48 per session were cancelled before they were sent, and not one of them reached the server |
| Pausing a large download and then resuming it | It is known how long common servers keep the connection (FR-RES-07) | **Passed.** Paused for 900 seconds: 4 of 6 servers continued to the end; Apache (Timeout 60) and Node (30 seconds) broke off at around 13.6 MB. With small reads by the Engine, 6 of 6 were complete after 300 seconds. nginx and Kestrel are not measured yet |
| System proxy and PAC files | The results `HTTPS` and `SOCKS5` in a PAC are used, not skipped silently | **Partial.** The results `HTTPS` and `SOCKS5` are used, but the PAC was answered by a simulated evaluator. The system proxy was only ever read as "no proxy", in 0.29 to 0.51 ms, because the test computer does not use a proxy |
| macOS local network permission | The error code when the permission is refused is recorded | **Not tested yet.** Needs the permission dialog and a device on the local network |

**If the codec fails:** move to `libcurl` behind the same interface.

**Conclusion for U4:** our own codec passed, so `libcurl` is not needed. The comparison with Postman is only finished once you have decided on the 14 differences that were found, plus the one that is not decided yet.

### U5. Storage and package

| What is tested | Passed when | Result |
|---|---|---|
| A collection of 2,000 requests | Opens in under 1 second (NFR-03) | **Passed.** 2,240 rows are ready in 1.5 to 2.5 ms; 13 to 15 ms when the file is not in the system's memory yet, and 105 to 110 ms for a file of 102 MB. In the M1 code: 229 ms for a database of 106 MB. What was measured is a copy of the file that the system had not read yet, not a computer that was just started. Drawing the sidebar is not included |
| The process is killed while writing | The database stays intact, at most 2 seconds of the draft are lost (NFR-04) | **Passed.** Killed 2,240 times, 0 cases of damage; at most 1,012 ms of typing was lost. Before the fix: up to 3,048 ms. Power failure is not tested yet |
| Two copies of the app opened at the same time | The second copy exits without changing data | **Passed.** 20 of 20 second copies exited; 5 files unchanged; 7 ms at the slowest |
| JSON tree | All sample files come back the same after import and export, including long numbers and duplicate keys | **Passed.** 420 of 445 files come back the same. The other 25 files contain comments and are refused by Node as well. 200,000 random inputs: 0 that differ from Node |
| Keychain | The behaviour is recorded for an unsigned build, a rebuild, the user pressing Deny, a locked keychain, and a missing key. No new key is created by mistake | **Partial.** With dialogs turned off: a key is created and read in 14 ms; locked gives `-25293`, missing `-25300`, a rebuild `-25293`. Of 24 combinations, a new key is only created for a folder that never had a key. The codes for the locked state and for a rebuild were not measured again. Deny was only simulated inside the test code. The real dialog has not been tried yet |
| The `.dmg` package | Opens on a clean macOS if the app will be shared ([PRD section 10](prd.md) number 5); if not, your computer is enough. `script-host` inside the finished package passes the proof of the lock. The time to open is under 3 seconds (NFR-01); size and memory are recorded | **Partial.** The package check passed on the contents of the `.dmg`. The first opening takes 1.1 to 1.3 seconds; the `.app` is 7,972 KB; memory 115 to 123 MB. Not tried yet: a clean Mac, opening after the computer is restarted, and opening from the Finder. `script-host` inside the package has never been run |

**Conclusion for U5:** the storage passed. What is left needs a person or another Mac: the keychain dialog, the `.dmg` on a clean Mac, and power failure.

**Result of Step 2:** a one-page summary in `docs/spike-results.md`, and the other documents updated to match the findings. Both were done on 25 December 2026.

### U6. HTML window

Run on 26 December 2026, before FR-RES-11 and FR-SCR-06. The test page tries to get out through images, CSS, fonts, `fetch`, WebSocket, forms, links, iframes, `meta refresh`, prefetch, and WebRTC, and then tries to open `file://` and to call other apps.

| What is tested | Passed when | Result |
|---|---|---|
| Comparison without protection | The attempts reach the test server | **Yes.** 41 ways out with JavaScript on, 2 to 4 DNS lookups, 11 to 21 UDP packets |
| All layers in place, JavaScript off and on | Not a single connection or DNS lookup | **Passed.** 0 connections, 0 UDP packets, 0 DNS lookups in 10 of 10 runs |
| Code inside the `web-host` process | Fails to read user files, write, open connections, and run programs | **Passed** |
| Content is shown without network permission | Text, CSS, `data:` images, canvas, and SVG are shown | **Passed** |
| Graphics with Lockdown Mode | Canvas and SVG are shown | **Passed.** WebGL is off |

**Conclusion for U6:** passed on macOS, with an ad hoc signature on one Mac. The window uses `sandbox_init`, not App Sandbox as in the first design. Windows and Linux have not been looked into yet. The details of the layers are in [architecture section 12](architecture.md).

## 3. Phase 1

Each milestone produces an app that can be used, so the work can stop anywhere without leaving something half finished.

| Milestone | What can be done after it | PRD requirements | Size |
|---|---|---|---|
| **M1. UI foundation and storage** | Open the app, create collections and requests, save them, work with tabs, change the theme | FR-APP-01 to 06, FR-APP-09, FR-COL-01, NFR-04 | L |
| **M2. Basic requests** | Send HTTP requests and read the responses | FR-REQ-01 to 05, FR-REQ-08, FR-AUTH-01, FR-RES-01 to 04, FR-RES-06 to 09, FR-CON-01, FR-HIS-01, FR-COK-01, NFR-10 | L |
| **M3. Collections and variables** | Organise collections and switch environments | FR-COL-02 to 04, FR-AUTH-02, FR-VAR-01 to 05, FR-ENV-01, FR-ENV-02 | L |
| **M4. Import, export, snippets** | Move collections over from Postman | FR-IMP-01 to 03, FR-EXP-01, FR-EXP-02, FR-GEN-01 | M |
| **M5. Scripts** | Run old collections together with their tests | FR-SCR-01 to 05, FR-COK-02, NFR-05, NFR-09 | L |
| **M6. OAuth, network, stabilisation** | Use the app on an office network | FR-AUTH-03, FR-NET-01, FR-NET-02, NFR-01 to 03, NFR-06 to 08 | M |

**Order inside M1.** The basic components are made before the screens, because iced does not provide them and changing them later touches every screen:

1. Colour tokens, method chips, fonts, and icons, with one widget gallery to check them in both themes and an automatic test for contrast.
2. The command list and the shortcut catcher.
3. Keyboard focus and `F6`.
4. Text fields with undo, redo, copy, paste, and IME.
5. Popovers, menus, dialogs, and toasts.
6. Panels and their dividers, rail and strip, long lists, the sidebar with drag and drop, the row of tabs, then the right panel that pushes or covers.
7. The lock of the data folder, storage, drafts, recovery, and delete with Undo.

**State of M1** (25 December 2026). Done: the sidebar, tabs, the pages for requests, collections, and folders, the palette, Settings, drafts, and recovery, including the check of the look against the picture of candidate C and the check of robustness. All checks by hand are still open. The catalogue of the widget gallery became a picture test; its reference pictures are in `crates/gallery/tests/snapshots`, per renderer, and are made again with `UPDATE_SNAPSHOTS=1` on both renderers.

**State of M2** (25 December 2026). Done and connected to the window: sending requests, bodies, basic auth, responses, the Console, cookies, history, and encrypted secrets. Beautify was made here as well. "Send and download" in the Send menu followed on 26 December 2026. Its test found a defect in responses above the size limit: the window kept showing "Sending" for up to 10 minutes, so "Load more" and "Save full response" could not be used. That defect is fixed. Memory in a real window: about 126 MB when just opened and 50 MB after four seconds, also with 2,000 saved requests.

**State of M3** (25 December 2026). Done: environments, globals, collection variables, the colours and popover of variables, autocomplete, "Set as variable", secret variables, examples, inherited auth, the Variables panel, and "Restore last deleted". The automatic tests are in `crates/app/tests/variables.rs`, `variables_in_body.rs`, `examples.rs`, and `visual.rs`. The popover, autocomplete, and "Set as variable" inside the body editor followed on 26 December 2026.

**State of M4 and M5** (25 December 2026). Done and connected to the window: import, export, cURL, the Code panel, the Scripts tab, Test Results, the Trust dialog, script logs in the Console, and the list of domains for scripts. The automatic tests are in `crates/app/tests` and `bins/script-host/tests`. "The UI keeps responding while a script runs" was measured on 26 December 2026 in the finished app without a window: during an endless loop, a flood of logs, 10,000 tests, or 9,000 variable changes, every typed letter was processed in at most 2.2 ms (median 0.2 to 0.3 ms). The test is in `crates/app/tests/script_runs.rs`. What is left: a round trip of import and export with the real Postman app.

**State of M6** (25 December 2026). Done and connected to the window: OAuth 2.0 through the system browser, proxy (system, manual, and PAC), client certificates per host, the two settings for old TLS servers, and the pages Proxy, Certificates, and About with the list of licences. NFR-01 to NFR-03, NFR-06, and NFR-08 have been measured in the finished app ([PRD section 7](prd.md)). The `.app` and `.dmg` packages are made with one command (`tools/package/package.sh`), complete with an icon of our own, and are checked automatically. What is left needs another computer or other hands: reading the system proxy on a computer that uses one, measuring on the slowest supported Mac, and recording the error code of the local network permission.

**M2 is the largest milestone** and is done in two parts. Part one: encrypted secrets, the key-value table, the code editor, building a request, sending it, and viewing the response as simple text. Part two: `BigTextView` with search, the details of time and network, the Console, cookies, and history.

Some requirements are finished in stages, because part of their contents only exists in a later milestone:

| Requirement | Part that follows later |
|---|---|
| FR-APP-01 | Rail: Items in M1, History in M2, Env in M3. Strip: Info in M1, Variables in M3, Code in M4. Console in M2 |
| FR-APP-06 | The "Show History" command in M2. The environment search and the "Show Environments" command in M3 |
| FR-APP-09 | Themes and Shortcuts (read-only until FR-APP-07) in M1; General and Data in M2; the script time limit in M5; Certificates, Proxy, and About in M6 |
| FR-COL-04 | Undo after deleting is already in M1; "Restore last deleted" in M3 |
| FR-NET-02 | Support for CAs from the operating system was already made in M2, because without it all HTTPS requests fail. Extra CAs and client certificates in M6 |
| FR-NET-01 | All of it in M6. Before that all requests are sent directly |
| NFR-10 | Auth, cookies, and history in M2; secret variables in M3; OAuth tokens, proxy passwords, and passphrases in M6 |
| FR-SCR-04 | In M4, together with import: the untrusted state, the shield icon, the banner "Scripts are not run in this version", and the `untrusted` mark that goes along when an item is moved or copied. The Trust dialog in M5 |
| NFR-05 | M5 only covers the script process on macOS. The HTML window on macOS has been tested with U6. Windows was added on 28 December 2026 (architecture section 7.3). Linux together with the CLI |
| FR-APP-02, FR-APP-04 | M1 only has a name, method, and URL that can be edited, without Send. The other contents follow in M2 |
| FR-AUTH-01 | "Inherit auth from parent" has been the default choice since M1 (the field `auth` is not written). Its result is No Auth until the parent's auth exists in M3 |
| FR-CON-01, FR-RES-01 | Script logs and the contents of Test Results in M5 |
| FR-RES-09 | Proxy error messages in M6 |
| FR-COL-03, FR-VAR-03 | The part that concerns export in M4 |
| FR-COL-02, FR-VAR-01, FR-VAR-02 | The part that concerns scripts in M5. In M2, `{{variable}}` has a neutral colour; the found state, the popover, and autocomplete in M3 |
| FR-REQ-08 | Showing that a value comes from a folder or collection in M4, once there is import. The two settings for old TLS servers in M6, together with the work on certificates (assumption, awaiting confirmation) |
| FR-GEN-01 | Uses the `script-host` process in tool mode, so the skeleton of that process and its lock on macOS are made in M4, not M5 |

**Work that came out of the spikes.** The rows below add to the contents of the milestones; no PRD requirement moves to another milestone.

| Milestone | Work | Origin |
|---|---|---|
| M1 | The choice between pushing and covering for the right panel is made inside the layout, from the actual width. Already made | U2, re-measurement |
| M1 | A right panel that covers starts below the tab bar, with a gap of 8 px on its left: already made | U2, re-measurement |
| M1 | A search field in the tab list, and a memory of scroll position and focus per tab: already made | M1 `ui-kit` |
| M1 | The `ui-kit` palette is also used with the theme choice System: already made | M1 platform |
| M1 | A note about what M1 leaves open, not work for M1. The dialog to choose several files at once is not made yet; the report on it names no milestone. The Windows and Linux code came after M6: both are compiled, tested and packed in CI, and on Linux the packed application was opened and sent requests. Neither has the HTML window, and Linux has no scripts, code snippets or PAC files. Changing shortcuts was made after M6 | M1 platform |
| M1 | The red button test: the original test in U2 lost the last letter in 27 of 56 runs because of the order of steps in the test. In the M1 code the order is fixed, and four full runs in a row passed. The View menu in the U2 test code contains "Toggle Full Screen" twice. In the M1 code, macOS itself adds one hidden twin item; the M1 menu test only compares the visible items, and the 31 shortcuts in the menu bar are all different | U2, re-measurement, M1 platform |
| M1 | Checks by hand for the window, IME, dragging, and the theme, following the list in `docs/spike-results.md` | U2, M1 |
| M2 | Memory for bodies in memory: the cause was found, and bodies above 1 MB are now put in a file. Already measured in the finished app (without a window): after 300 rounds of sending and closing the tab, memory is flat at 54 MB for responses of 900 KB and at 113 MB for 20 MB. The rise in the first 100 rounds is a cache with a limit | U3, re-measurement |
| M2 | The limit for text on a single line in the editor was lowered to 500,000 bytes, and the cause of memory rising while typing is fixed. Already measured in the finished app (without a window): in a single line of 490 KB one letter takes 2.0 ms, 2.5 ms at the longest, and memory does not grow after 300 letters. In 2 MB with many lines: 4.5 ms, p95 16.7 ms, 30 ms at the longest | U3, re-measurement |
| M2 | `tls::init()` is called first of all in `main`, and the system certificates are loaded when the app opens | U4 |
| M2 | The comparison test from U4 (260 cases and the generator of random cases) is kept as a permanent test. Already done; differences 15 to 22 are in [architecture section 6.3](architecture.md) | U4, re-measurement |
| M2 | `GrantedPath` moves to the crate `core`. Dropped: in the crate `app` the compiler locks its constructor, see [architecture section 5.3](architecture.md) | M1 platform |
| M2 | A duplicate seals its own copy of the secrets (assumption, awaiting confirmation). `secret` rows that nothing refers to are cleaned up when the app opens. Both were made in M2 | M1 data, U5 |
| M2 | XML folding in `BigTextView`: already made | U3 |
| M4 | The snippet generator bundle and its tool mode from U1 are moved to `script-host` | U1 |
| M4 | RestSharp snippets get fixed for URLs whose host or port is a variable. The comparison over 1,727 requests is kept as a test | U1, re-measurement |
| M4 | The conversion of collection v2.0 to v2.1 is made | U5 |
| M5 | The script event reader counts its budget while parsing, not after the data tree is complete. Already made: the worst case uses 181 MB, and the test fails above 200 MB | U1, re-measurement |
| M5 | The message "not supported" for `pm.mock`, `pm.state`, `pm.message`, and `pm.require` of npm packages: already made | U1, re-measurement |
| M5 | Several `pm.sendRequest` calls are started from one task, in the order of the calls: already made | U1 |
| M5 | The comparison of the recordings with `postman-runtime` runs in every test run (`script_golden.rs`). The unit tests of `postman-sandbox` itself are run with `tools/script-tests/sandbox-tests.mjs`, because their source has to be downloaded. The first runs in CI on macOS; the second is still run by hand | U1 |
| M5 | The cases that only stopped after 11 seconds (5 of 22 hostile inputs) were reviewed: now every hostile script in `script_hostile.rs` stops by itself at most half a second after its limit, and the next script still runs. "The UI keeps responding while a script runs" has been measured in the finished app, without a window | U1 |
| M6 | The two settings for old TLS servers: allow TLS 1.0/1.1, and allow servers without secure renegotiation. Already made | U4 |
| M6 | The real PAC engine in `script-host` in tool mode: already made. On Windows, automatic detection (WPAD) is left to Windows itself, but this was never tried in a network that uses it; on macOS and Linux it is not supported yet. A system proxy that is really set is read on a computer that uses one | U4 |
| M6 | NFR-01 to NFR-03 are measured again on a quiet computer and on the slowest supported Mac | All spikes |
| M6 | The error code of the local network permission is recorded and used in the error message | U4 |

Requirements with priority **S** are done after M6, in this order:

1. FR-AUTH-04 and FR-AUTH-05 (the rest of OAuth and other auth): already made and tested
2. FR-RES-05 (JSONPath filter): already made and tested. JSON of 20 MB is filtered in 0.08 to 0.19 seconds
3. FR-REQ-06, FR-REQ-07, and FR-REQ-09 (Beautify, Docs, URL suggestions): already made and tested. Finding suggestions among 10,000 requests and 1,000 history entries takes about 18 ms per letter
4. FR-RES-11 and FR-SCR-06 (HTML Preview and Visualize): already made and tested on macOS
5. FR-RES-10 (SSE responses): already made and tested
6. FR-APP-08 and FR-APP-07 (workspaces and changing shortcuts): already made and tested

Whatever there was no time for moves to Phase 2.

**Checkpoint after M4.** At that point the app can already replace Postman for requests without scripts, without OAuth 2.0, and without a proxy or client certificates. Use it for real work for a few days, then decide whether the order of M5 and M6 is still right.

### When a milestone is done

1. The "Accepted when" column in the PRD is met for all requirements in that milestone, except for the parts listed above as following later.
2. There are automatic tests for the behaviour, not only for the functions.
3. The empty, loading, and failed states in the [UI specification](ui-spec.md) are made.
4. The flow can be done with the keyboard.
5. The documents are updated if a decision changes.

## 4. Phase 2

| Order | Contents | Depends on |
|---|---|---|
| 1 | Collection Runner and CSV/JSON data (FR-RUN-01), then running the tests again on the last response (FR-SCR-07) | M5 |
| 2 | CLI (FR-CLI-01), built on the same `engine` crate and `script-host` | Runner |
| 3 | OpenAPI import (FR-IMP-04) | M4 |
| 4 | Trash screen (FR-COL-05) | M3 |
| 5 | Vault and `pm.vault` (FR-VLT-01) | M5 |
| 6 | YAML v3 folder workspace (FR-GIT-01) | M4, the list of data losses in [data model section 12](data-model.md) |
| 7 | WebSocket (FR-WS-01) | M2 |
| 8 | OAuth login in an app window (FR-AUTH-06) | M6 and a spike of its own |
| 9 | XPath filter for XML (FR-RES-12) | FR-RES-05 |

The CLI uses the same script isolation as the app. Without a lock on the operating system it runs on, the CLI refuses to run scripts. The collection must also be declared trusted through an explicit option. Because the CLI is often used in Linux CI, the Linux lock is made together with it.

## 5. Phase 3

Local mock server (FR-MCK-01), documentation view (FR-DOC-01), gRPC (FR-GRPC-01), Socket.IO (FR-SIO-01), and MQTT (FR-MQT-01). Their order is decided from real needs after Phase 2.

## 6. Recurring work

- **iced:** move once to 0.15 after it is released and after the code editor supports it. Not done in the middle of a milestone.
- **JavaScript engine and OpenSSL:** a security hole in either one requires a new release outside the schedule. `cargo-deny` is not in CI yet; it should run there every day, but it is not enough for these two C libraries. `rquickjs` carries a copy of quickjs-ng without a correct version number, so the hash of that copy is recorded and the list of quickjs-ng fixes is reviewed at every release. Its minimum version is 0.15.0. The OpenSSL security announcements are followed directly.
- **`postman-sandbox`:** the version is pinned. Every upgrade must pass its unit tests and the reference recordings.
- **`postman-runtime`:** only a test reference. When its version goes up, the folder `lib/runner` is compared with our code again.
- **Code editor:** our copy is updated from the original project when there are fixes we need. The copy carries the patch of 21 files from U3, which is applied again each time the copy is updated.
- **The lock of `script-host` on macOS:** Apple marks `sandbox_init` as deprecated. That lock and its fallback are tested again on every new macOS version.
- **Timings:** all numbers from Step 2 were measured on a computer that was busy. NFR-01 to NFR-03 are measured again in M6.

## 7. What blocks Step 2

Step 2 was run on 24 and 25 December 2026, with the assumptions written in number 2. The list below is kept as a record. What is waiting for you now is in `docs/spike-results.md`: the decisions that need confirmation, and the checks by hand.

1. Your approval of these five documents, especially the decisions marked **Proposed** in [PRD section 4](prd.md).
2. Answers to the questions in [PRD section 10](prd.md). Without answers, the following is used: the assumptions K-01, K-02, K-10, and K-11 (numbers 1, 2, and 4), all R requirements in Phase 1 (number 3), installed only on your computer (number 5), and the proposals in numbers 6 and 7.
3. Permission to download Rust libraries from crates.io and the npm packages `postman-sandbox`, `uvm`, `postman-code-generators`, and `postman-runtime` into the folder `spikes/`. Also, from GitHub: the development version of iced with its forked libraries, the `postman-sandbox` repository (its unit tests are not in the npm package), the sample files from `schemas` and `newman`, and 100 sample collections with an open licence. Node and Chrome are only used for comparison during testing; neither becomes part of the app.
4. The latest stable Rust. The lower limit is 1.95, which `cargo-deny` requires; the development version of iced requires 1.93. I have not checked yet whether it is installed on your computer. The spikes use Rust 1.100.0.
