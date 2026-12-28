# Spike results

Status: Step 2 was completed · 25 December 2026 · awaiting your review

Related documents: [Roadmap](roadmap.md) · [Architecture](architecture.md) · [PRD](prd.md) · [UI specification](ui-spec.md) · [Data model](data-model.md)

Five spikes (U1 to U5) were run on 24 and 25 December 2026 on one Mac (Apple M5, macOS 27). After that, two separate reviewers measured again. Where the spike report and the re-measurement differ, this page uses the result of the re-measurement. That computer was busy while it was measured (other builds running, screen locked), so all timings are provisional and are measured again in M6.

## 1. Results of U1 to U5

| Spike | Verdict | The numbers that matter | What keeps it from being complete |
|---|---|---|---|
| U1. The Postman sandbox in Rust | Partial | 359 unit tests of the sandbox passed; in Chrome 360 | One script can raise the memory of the main application to 1,200 MB; since M5 at most 181 MB. Isolation: 32 of 32 attempts were refused, but so far only with an ad hoc signature on one Mac |
| U2. The iced foundation | Partial | 86 widget tests passed on two renderers; 0 checks by hand | One wrong frame when the right panel changes the way it is shown (M1). Dragging the window, a real IME, and Quit from the Dock have not been tried by a person yet |
| U3. Large text and the editor | Partial | Scrolling 100 MB: p95 8.7 to 9.3 ms per frame | 323 MB of memory is not given back for bodies that are kept in memory (M2). Typing in JSON of 2 MB on a single line sometimes takes 18 to 21 ms per frame |
| U4. HTTP engine | Partial | 237 of 260 cases are the same as in Postman | 14 differences await your decision. The local network permission is not tested yet. PAC has so far only been tested with a simulated evaluator |
| U5. Storage and package | Passed, except for what needs a person | 0 cases of damage after killing the process 2,240 times; at most 1,012 ms of typing was lost | The keychain dialog, the `.dmg` on another Mac, and power failure have not been tried yet |

None of the fallbacks in the roadmap has to be used: QuickJS, iced 0.14.0, the code editor, and our own HTTP codec stay. One design changed: `script-host` on macOS locks itself with `sandbox_init`, not with the plain App Sandbox. The results per row are in [roadmap section 2](roadmap.md).

## 2. What turned out to be wrong

Claims in the spike reports that the re-measurement withdrew or weakened:

1. **"The memory of the main application is limited to 245 MB" (U1).** Wrong. A single line of script can make it use 847 to 1,200 MB. The original test killed the process before that large message arrived.
2. **"All 5,202 code snippets are the same as in Node" (U1).** True only for 51 sample requests. On 1,727 real requests, 40 of 18,997 snippets differ; 36 of them are RestSharp when the host or port is a variable.
3. **"Features that are not supported give a clear message" (U1).** Only in part. `pm.mock`, `pm.state`, and `pm.message` give a `TypeError`; `pm.require` gives "Cannot find package". Fixed in M5.
4. **"The right panel switches without flicker" (U2).** Wrong. One frame is drawn with the old layout; in a window of 1,000 px the Send button is cut off in that frame. The covering panel also covers the tab bar. Seen in a test without a window, not counted in a real window yet.
5. **"The last letter is always saved when the app is closed" (U2).** For the red button, the original test failed 27 of 56 times. The cause was the order of steps in the test, not the app: with a normal order, 50 of 50 were saved.
6. **"Calling `malloc_zone_pressure_relief` gives the memory back" (U3).** Wrong. The call gave back 0 MB, and 323 MB was still held.
7. **"Typing in JSON of 2 MB on a single line: p95 11.4 to 11.5 ms" (U3).** Not reliable. Five of the 14 re-measurement sessions gave a p95 of 18 to 21 ms. No key press took more than 50 ms.
8. **"There are no slow frames in the 100 MB viewer" (U3).** Did not recur. There are frames of 25.8 to 56.9 ms while the file is being opened.
9. **"The look matches the mockup of candidate C" (U2).** Not confirmed. The reviewer could not open the mockup.
10. **"All differences from Postman are already listed" (U4).** One case had the wrong label: two headers whose names differ only in upper and lower case. Postman drops the first one; we send both. This is difference 15.

Not repeated in the re-measurement, so not confirmed yet: the comparison test of the isolation without the lock, the "lock removed" test, and the file leak through `std::process::Command` (U1; the commands were blocked); full screen (U2); the keychain codes for the locked state and for a rebuild (U5).

## 3. Decisions you need to know about

All these decisions were made after the spikes and **you have not confirmed them yet**. In the other documents they are marked "assumption, awaiting confirmation". Lines that begin with the name of a milestone, for example "M5:", are work that is scheduled in that milestone and not done yet.

**These change what you get** (also in [PRD section 10](prd.md), numbers 8 to 12)

1. **Memory for scripts.** 512 MB, or 1 GB when the response body is above 20 MB; the largest body for scripts is 50 MB. The other option: stay at 512 MB, and scripts only receive bodies up to 25 MB.
2. **14 differences from Postman** in the HTTP engine are accepted, because in each case Postman fails, sends the wrong thing, or loses data. The list is in [architecture section 6.3](architecture.md). Difference 15 is not decided yet.
3. **Two settings for old TLS servers** become part of FR-REQ-08, off by default, made in M6: allow TLS 1.0/1.1, and allow servers without secure renegotiation.
4. **Keychain dialogs without a Developer ID.** Without an Apple Developer ID, every app update is expected to bring up a keychain dialog. The basis: in U5, with dialogs turned off, the keychain refused a build that was built again (code `-25293`). The dialog itself has never been seen, and that test was not repeated in the re-measurement. This is not decided and is left to you.
5. **Locale methods in scripts** (`toLocaleString` and the like) run without locale data, with one warning in the Console per script. Dates and numbers can differ from Postman. The library `ferrijs-intl` is not used.

**Scripts (U1)**

- `script-host` on macOS locks itself with `sandbox_init`; its fallback is App Sandbox with extra rules.
- Limits per send: Console 5,000 entries and 16 MB; 10,000 test results; 10,000 variable changes; 1,000 `pm.sendRequest` calls; 32 MB per frame. The details are in [architecture section 5.2](architecture.md).
- M5: the message "not supported" for `pm.mock`, `pm.state`, `pm.message`, and `pm.require` of npm packages. Already made.
- M5: the event reader counts its budget while parsing; parallel `pm.sendRequest` calls are started in the order of the calls. Both are already made.
- M4: RestSharp snippets get fixed, with a test over 1,727 requests.

**Look and window (U2, M1)**

- Text fields, focus, and the lock of the data folder are our own; `sweeten` and `fs4` are not used; the data folder has the permission `0700`.
- Tabs use the short method label; the minimum width stays 140 px.
- A toast is shown for 5 seconds, or 10 seconds if it has a button; at most 3. While a dialog is open, earlier toasts wait.
- Rows that can be dragged react when the mouse button is released. Pills that do not fit go into the `…` menu. In a radio group, the arrow keys move and `Space` or `Enter` selects.
- Each tab remembers its scroll position and focus; the tab list has a search field.
- Values above 16 KiB are shown cut off; tables above roughly 1,000 rows only draw the visible rows; names are cut at 1,024 bytes.
- The macOS header, the window buttons, and Quit use AppKit code of our own. While a key is held down, only Undo, Redo, and Paste repeat.
- Accepted limits: dictation and the Emoji panel cannot insert text; the arrow keys in right-to-left text follow the stored order.
- M1: the frame with the old layout at 1,196 px gets fixed; a covering panel starts below the tab bar.
- Quit on Windows and Linux: `Ctrl Q`. The file permission type `GrantedPath` stays in the crate `app`, because there the compiler locks its constructor.

**Large text (U3)**

- The size table stays: full editor up to 2 MB, no colours up to 10 MB, view only above that. Copying at most 32 MiB; 100,000 search results.
- The code editor is copied into the repo with six patches; their contents are in `vendor/iced-code-editor/CHANGES.md`.
- The memory of kept bodies and typing in long lines have been measured ([PRD section 7](prd.md)). XML folding becomes separate work.

**HTTP (U4)**

- Our own HTTP/1.1 codec stays; `libcurl` is not used. The system certificates are loaded when the app opens.
- urlencoded: equal keys are grouped; keys that are array indexes are put at the front, as in Postman.
- A paused download is kept for at most 10 minutes, then its connection is closed.
- Client certificates requested after the TLS 1.3 handshake are not supported.

**Storage (U5, M1)**

- The database is named `data.db`, with `synchronous=FULL` and `fullfsync`. Deleting for good also cleans the search index. Search queries are cut to 16 words.
- JSON files: BOM and UTF-16 are accepted; invalid UTF-8 is replaced and reported; the depth is at most 1,000 levels.
- The keychain is called on a thread of its own. A new key is only created for a folder that never had a key.
- Signing goes from the inside out, without `--deep`; the package is checked on the contents of the `.dmg`.
- M2: a duplicate seals its own copy of the secrets.
- Drafts for an unknown tab are tried again without limit and reported every time. The M1 code already behaves that way; what awaits you is whether that rule stays.

**Decisions during M2 to M6** (already in force in the code; all of them can be changed)

- **Storage.** The app does not open if its data file is read-only. Quit waits at most 5 seconds for saving, then asks. The body of an example is at most 5 MB and text only.
- **Import.** The limits are 100 MB per file and 200,000 rows; for a folder 2,000 files and 200 MB. A `null` entry in `item` makes the file be refused. Copies are named "X Copy". "Replace existing" is not offered when there are several items with the same name.
- **Trust.** The question appears after an item is moved or saved, not before. The item stays marked until you choose Trust.
- **Scripts.** The time limit is 100 to 600,000 ms and cannot be turned off. Several scripts of the same kind in one item are joined when they are edited. Skipped tests are not counted in the passed/total number. `console.clear()` only clears script logs. If the user stops an SSE response, the tests do not run.
- **OAuth 2.0.** The login is waited for 5 minutes. Token requests do not follow redirects. A client without a secret does not send the Basic header.
- **Saved tokens.** Tokens are stored per workspace under a name, and a request only points to one. A token is refreshed when it expires in less than 10 seconds. If that fails, the request is still sent with the old token and a toast. A deleted token is not replaced by anything: the request is sent without a token.
- **JSONPath filter.** The library is our own so that it can be stopped. Spaces inside `@[ 0 ]` are accepted although the RFC forbids them in one place. The result is always a list, also when there is only one.
- **Docs.** A description that has contents opens in reading mode. Images are only shown as links.
- **URL suggestions.** `Enter` sends the text that was typed; a suggestion is only used after it is marked with the arrow keys or clicked. Only the 300 latest history entries are searched, and entries with a request above 64 KB are skipped. The method is not changed along with it.
- **SSE.** The screen keeps the latest 10,000 messages or 20 MB. After Stop, the tests do not run.
- **Workspaces.** Switching stops the requests that are still running, after asking, and empties the Console. Deleting a workspace cannot be undone. Only the workspace that is open can be renamed or deleted.
- **Shortcuts.** Conflicts are refused; the key is not moved from the old command automatically. Cut, Copy, Paste, and Select All stay as they are.
- **HTML window.** `web-host` is locked with `sandbox_init`, not App Sandbox. One window per tab: Preview and Visualize take turns in the same window. The right-click menu in it only contains Copy. WebGL is off, so charts that need it are not shown. If the new response is not HTML, the window says so and does not keep the old page.
- **Proxy.** In System mode, the computer's own addresses are always direct, and environment variables are only used if the system has no proxy. With SOCKS, the proxy looks up the host name.
- **Client certificates.** One per pair of host and port. An exactly equal host goes before a pattern.
- **Licences.** For libraries that offer a choice, MIT is used. The Public Suffix List uses MPL 2.0.

## 4. To be tried by hand

No person touched the windows during the spikes: all key presses and mouse movements were sent by the test program. Commands are run from `/Users/rdirg/Documents/my-project/repost`, unless stated otherwise.

**Five minutes or less**

1. Delete the folder left over from the test, `~/Library/Containers/test.repost-u1-isolation-temp.script-host`, in the Finder. macOS does not let the terminal delete it.
2. Check the real data folder: `ls ~/Library/"Application Support" | grep app.repost`. Note what appears.
3. Think back: on 24 December, between about 22:05 and 22:35, did a macOS dialog appear about `script-host`, `runner`, `probe-child`, or `U1OpenTarget`?
4. The keychain dialog: `spikes/u5-store/scripts/keychain-dialog.sh`. Three steps: press Deny; then enter the password and press Always Allow; in the third step there must be no dialog. Note the text of the dialog and the result of each step.
5. `open spikes/u2-window/run/U2Window.app`. Copy `→ é 漢` from the URL field to TextEdit; the text must arrive intact. Then, while another app is in front, run `open -n spikes/u2-window/run/U2Window.app` to start a second copy. Without `-n`, macOS only activates the copy that is already running. The second copy must exit, and the first window must come to the front.

**About 15 minutes: the widget gallery**

6. `cargo run -p gallery`, then `cargo run -p gallery -- --catalog` and `cargo run -p gallery -- --catalog --dark`. Compare both themes with the mockup of candidate C, and the pictures in `crates/gallery/out/` with the mockups of the dialogs and Settings.
7. Type with a macOS IME (Pinyin, Japanese, Korean) in the URL field and in a table cell. Unfinished text must stay in the field, the candidate window appears next to the cursor, and nothing is lost when the focus moves.
8. In the same fields: the emoji picker, dead keys (`⌥ E` then `E`), and holding a key for accented letters.
9. Scroll the sidebar and the table with a trackpad. Drag rows of the tree and tabs. Move both dividers with the mouse and watch the shape of the cursor. Look at the tooltips.
10. Open the right panel, then slowly change the width of the window past 1,196 px. Note whether the flicker is visible to the eye.

**About 15 minutes: the platform test window**

11. `PROBE_ACTIVE=1 PROBE_LIMIT=300 cargo run -p api-app --example platform_probe`. The window closes itself after 300 seconds. Drag it by an empty part of the header. Press the Search button and then drag: the window must not move. Resize from a corner and see whether the red, yellow, and green buttons jump.
12. In that window: change the macOS theme in System Settings. The window must change along.
13. In that window: type Chinese or Japanese with an IME in the URL field and the editor, then press `⌘S` and `⌘K`. The shortcuts must not type any letters.
14. In that window: type one letter, then choose Quit from the Dock right away. That letter must be in `draft.txt`, in the folder `app.repost.desktop-probe-<pid>` inside `$TMPDIR`.
15. Full screen: `PROBE_ACTIVE=1 PROBE_SCENARIO=fullscreen cargo run -p api-app --example platform_probe`, then read the PASS and FAIL lines.

**Longer, or needs other equipment**

16. Repeat number 14 with a real logout.
17. A physical keyboard, in the window of number 11: shortcuts that use Shift, `⌃ Tab`, and one non-US layout.
18. The "lock removed" test: `cd spikes/u1-isolation && packaging/build-variants.sh && packaging/attack-all.sh && packaging/sign-nested.sh`. Expected: the line `REFUSED` with exit code 77, and `DIED: signal: 9` for the broken signature. The comparison test without the lock is not part of this script; that test has not been repeated either.
19. Local network permission: `cd spikes/u4-http && cargo run --release -p bench -- lan-probe <ip:port of a device on your network>`, from a terminal that does not have that permission yet. Choose Don't Allow and note the `errno`. Then allow it and run it again.
20. After this Mac is restarted: open the app from `out/Repost-0.1.0.dmg` before anything else, and note how long it takes for its window to appear.
21. If the app will be shared: open the same `.dmg` on another Mac that receives it as a download. Note what Gatekeeper says.
22. Optional, on a computer that uses a proxy or PAC: `cd spikes/u4-http && cargo run --release -p bench -- system-proxy`.
23. Optional: allow the `script-host*` crash reports in `~/Library/Logs/DiagnosticReports` to be read. Only matters if the App Sandbox fallback is used.
24. The code editor: IME, copy and paste with other apps, a non-US layout (`{ } [ ] @ | \` on the German layout), and scrolling 100 MB with a trackpad. Use the app itself: the Body tab with raw, and a large response.

25. The HTML window: send a request to any web page, then press Preview in the format row. Check `⌘C`, `⌘W`, zooming with two fingers, and that a click on a link has no effect at all. Send again while the window is open: its contents must change in place.

## 5. Not tested yet

- **Windows and Linux.** The automatic tests run there in CI, apart from those of pictures, and on Linux those of scripts. On Linux the packed application was opened on one laptop, on a screen without a person, and sent requests directly and through the proxies of GNOME and KDE. On Windows one person has opened it and sent requests. The HTML window works on neither, and scripts, code snippets and PAC files do not work on Linux.
- **Other Macs.** A clean Mac, macOS 14 or 15, Developer ID, and notarisation. On an Intel Mac only the packing and the proof of the lock were run, in CI on macOS 26.
- **Power failure** while writing. Only a process that is killed was tested.
- **A person's hands and eyes.** A real IME, dictation, a trackpad, a physical keyboard, a 60 Hz screen, dragging the window, Quit from the Dock, logout, and the theme in System Settings.
- **The real keychain dialog**, the Deny button, and a locked keychain, on a signed build.
- **Package.** `script-host` and `web-host` inside the `.dmg` of the finished app have been run and are proven to be locked. Still open: opening that `.dmg` from the Finder, and measuring the opening after the computer is restarted.
- **The development version of iced.**
- **Network.** The local network permission; a system proxy and PAC file that are really set in macOS (the PAC engine has been tested with simulated settings); automatic proxy detection; client certificates against IIS; how long nginx and Kestrel hold a connection.
- **The HTML window outside this Mac.** U6 was run on one Mac with an ad hoc signature. Windows and Linux do not have this window yet, so HTML Preview and Visualize are not offered there.
- **Folding inside the code editor.**
- **Timings on a quiet computer.**
