# PRD: desktop API client

Status: approved for work · 24 December 2026 · Revised for Rust + iced · Updated with the spike results, 25 December 2026 · Working name: **Repost** (temporary, see K-01)

Related documents: [UI specification](ui-spec.md) · [Architecture](architecture.md) · [Data model](data-model.md) · [Roadmap](roadmap.md)

## 1. Summary

We are building a desktop application for making, sending, and testing API requests. The order of the controls and the way of working follow Postman v12, so people who are used to Postman can use it right away. The look is our own (K-13). All features run on one computer, without an account and without a server of ours.

## 2. The problem and the reasons to build our own

- **Postman without a login is very limited.** Without an account, the Postman application gives only a lightweight client. Collections and environments are not available.
- **Postman's free plan is for one user only** since March 2026. The Team plan costs $19 per user per month (billed yearly).
- **Data is stored in Postman's cloud** for ordinary workspaces. Some teams cannot accept that.

Bruno already offers an offline client without an account that works well with Git. So "offline and without an account" alone does not set us apart. The value of this application is in three things:

1. A layout and behaviour that are familiar to Postman users.
2. Old collections keep working, including `pm.*` scripts, because it uses the same sandbox code as Postman. This has to be proven first in spike U1.
3. Import and export that do not lose data.

The choice of Rust + iced adds one more: a lightweight application, without a browser engine inside.

If these three turn out not to matter to you, using Bruno is cheaper than building this.

## 3. Users

| User | Main needs |
|---|---|
| Backend developer | Send requests quickly, look at responses, switch environments |
| Frontend developer | Try the APIs of other teams, copy code snippets |
| QA | Write tests in scripts, run collections with CSV/JSON data (Phase 2) |

## 4. Basic decisions

These decisions are binding for all other documents. Those marked **assumption** have not been confirmed by you explicitly.

| ID | Decision | Status |
|---|---|---|
| K-01 | For internal use. "Repost" is only a working name, kept in one constant so that it is easy to change. The name is already used by repost.sh for a developer tool. | Assumption |
| K-02 | Desktop only, without cloud sync, without an account. | Assumption |
| K-03 | Rust + iced. Version 0.14.0 from crates.io, then one move to 0.15 after its release. | iced was decided by you; the version is a proposal. U2: 0.14.0 is enough on macOS. The development version was not tried |
| K-04 | The request engine is our own, in Rust. The `pm.*` API uses `postman-sandbox` (Apache-2.0) unchanged, in an embedded JavaScript engine. `postman-runtime` is only a reference for tests. | Proposed. U1 and U4 passed partially on macOS: the sandbox runs unchanged and our own HTTP codec passed. The comparison of the codec with Postman also passes on Linux; scripts also run on Windows, but not on Linux yet. What is not complete yet is in `docs/spike-results.md` |
| K-05 | The internal model is equivalent to collection v2.1. The YAML v3 folder follows in Phase 2. | Approved |
| K-06 | Data in SQLite. Secrets are encrypted with a key in the keychain of the operating system. | Approved |
| K-07 | Scripts from an imported collection are disabled until the user trusts that collection. Scripts are not released on an operating system where the isolation is not proven yet. | Approved, the second sentence is a proposal |
| K-08 | Body and scripts use `iced-code-editor` (MIT), of which we keep a copy. The response and the `{{variable}}` fields use our own widgets. | Proposed, in place of Monaco. U3 passed partially, on macOS only, and only with a copy that we patched (21 files). Typing in 2 MB of JSON on one line is not reliable yet. Using a patched copy: assumption, awaiting confirmation |
| K-09 | Logo, icons, colours, fonts, and CSS are our own or under an open licence. The only design reference is Postman's public documentation. The Postman application is not taken apart. | Approved |
| K-10 | macOS comes first. Windows and Linux are built, tested and packed in CI, but are fully tested after Phase 1. Neither has the HTML window, and Linux has no scripts and code snippets. | Assumption |
| K-11 | UI labels are in English, following the usual API terms. The project documentation is in English too. | Decided by you, 27 December 2026 |
| K-12 | No telemetry. The application opens only connections that the user asks for. | Assumption |
| K-13 | The look follows candidate C: separate panels on a ground colour, a rail on the left, and a main button in a neutral colour. The details are in the [UI specification](ui-spec.md) sections 2 and 12. | Decided by you, 24 December 2026 |

## 5. Functional requirements of Phase 1

Priority: **R** = required for Phase 1. **S** = should have; may move to Phase 2 if Phase 1 is too big.

### 5.1 Application layout

| ID | Requirement | Priority | Accepted when |
|---|---|---|---|
| FR-APP-01 | Five areas: header, left side (rail and sidebar), work area, right side (panel and icon strip), footer. The sidebar and the right panel can be closed and their width can be changed; the rail and the strip are always visible. | R | Sizes, open/closed state, the choice in the rail, the choice of right panel, and the height of the Console are the same again after the application is reopened |
| FR-APP-02 | Tabs: open, close, drag to reorder, preview tab (title in italics), unsaved marker, list of recently closed tabs. | R | Opening a second item replaces the preview tab; a tab that was edited is never replaced |
| FR-APP-03 | Closing a tab that is not saved offers Save, Don't save, Cancel. | R | There is no way to close a tab that loses changes without a question. Closing the whole application does not ask, because the drafts are restored (FR-APP-04), unless a draft could not be written |
| FR-APP-04 | Open tabs and unsaved content are restored after the application is closed or crashes. | R | Kill the process, open it again, the content of the draft is still there |
| FR-APP-05 | Light theme, dark theme, and following the system. | R | Changes without reloading the application |
| FR-APP-06 | Command palette, search, and keyboard shortcuts. All shortcuts come from one list of commands. | R | Every command in the palette can be run from the keyboard |
| FR-APP-09 | A Settings dialog for the application settings, including the request timeout. | R | Every setting applies from the next send on and is kept after the application is reopened |
| FR-APP-07 | Shortcuts can be changed by the user. | S | A shortcut conflict is rejected with a clear message |
| FR-APP-08 | Several local workspaces: make, rename, switch, delete. | S | Data of different workspaces does not get mixed |

### 5.2 Building a request

| ID | Requirement | Priority | Accepted when |
|---|---|---|---|
| FR-REQ-01 | Standard methods and custom methods, URL, a Send button that turns into Cancel while sending. | R | Cancel ends the connection, it does not only hide the result |
| FR-REQ-02 | The Params tab is synchronised with the URL in both directions, including path variables (`:id`). | R | Editing one updates the other at once, without changing the order or any other encoding |
| FR-REQ-03 | Key-value table with an enable/disable checkbox, description, drag to reorder, and Bulk Edit. | R | Going from the table to Bulk Edit and back without changing the text changes nothing, including disabled rows, keys that contain a colon, and values that contain a line break |
| FR-REQ-04 | Automatic headers are shown and can be overridden or turned off. | R | The headers that are really sent are the same as those recorded in the Console. In HTTP/1.1, order, upper and lower case, and duplicate headers are sent exactly as typed |
| FR-REQ-05 | Body: none, form-data (text and files), x-www-form-urlencoded, raw (Text, JavaScript, JSON, HTML, XML), binary, GraphQL. | R | Every type passes a test against the local test server |
| FR-REQ-06 | Beautify for JSON and XML. | S | JSON that contains `{{variable}}` is not damaged |
| FR-REQ-07 | A Docs tab with a Markdown description for the request. | S | Dangerous HTML in Markdown is not executed |
| FR-REQ-08 | Settings per request: SSL verification, follow redirects, redirect limit, HTTP version, automatic URL encoding, cookie jar, sending a body with methods that normally have none (GET, HEAD, COPY, PURGE, UNLOCK). Plus two settings for old servers, both off by default: allow TLS 1.0/1.1, and allow servers without secure renegotiation (assumption, awaiting confirmation). The order of precedence: request, nearest folder, collection, then the application setting. | R | The UI shows the value that applies and where it comes from; the value is the same as the one used when sending |
| FR-REQ-09 | URL suggestions from the history and the collections while typing. | S | A suggestion uses the URL with `{{variable}}` not filled in, and one Undo brings back the previous text |

### 5.3 Authentication

| ID | Requirement | Priority | Accepted when |
|---|---|---|---|
| FR-AUTH-01 | No Auth, Inherit, API Key, Basic, Bearer, JWT Bearer. | R | The header or query that is produced matches the expected value for each type |
| FR-AUTH-02 | Auth is inherited from the nearest folder or collection. | R | The UI shows where the auth comes from |
| FR-AUTH-03 | OAuth 2.0: Authorization Code (with and without PKCE), Client Credentials, Password. Login through the system browser. | R | A token is obtained from the test OAuth server for each grant |
| FR-AUTH-04 | OAuth 2.0: Implicit, automatic token refresh, and management of several tokens. | S | An expired token is refreshed before the request is sent |
| FR-AUTH-05 | Digest, AWS Signature, OAuth 1.0, NTLM, Hawk, ASAP, and EdgeGrid from an imported file can be sent, even though they have no form of their own yet. Done in that order. | S | The result is the same as with `postman-runtime` |

All auth types from an imported file are always stored and exported again unchanged, including those that cannot be sent yet (FR-EXP-01). A request with an auth type that is not supported yet is not sent, and the message gives the reason.

### 5.4 Collections, environments, and variables

| ID | Requirement | Priority | Accepted when |
|---|---|---|---|
| FR-COL-01 | Make, rename, duplicate, move (drag and drop), and delete collections, folders, and requests. Folders can be nested. | R | The order is kept after the application is reopened |
| FR-COL-02 | Collections and folders have auth, scripts, a description; collections have variables. | R | Inherited by all requests inside |
| FR-COL-03 | Save a response as an example under the request. | R | An example can be opened again and is exported too |
| FR-COL-04 | Deleted items can still be restored. | R | There is an Undo after deleting and a command "Restore last deleted"; the Trash screen follows in Phase 2 |
| FR-VAR-01 | Scopes: global, collection, environment, and local. The narrowest scope wins. The data scope, between environment and local, is filled only together with the Runner in Phase 2. | R | Passes the test table for all combinations of scopes; the data scope is tested at module level |
| FR-VAR-02 | Variables can be used in the URL, params, headers, body, auth, and scripts, with highlighting and a popover with the value and where it comes from. | R | A variable that is not found looks different |
| FR-VAR-03 | The value of a variable that is made in the application is local. A shared value (which is exported) is chosen explicitly; a value from an imported file counts as shared at once. Changes to variables are saved automatically. | R | An export contains no local values. The shared value of a secret variable is included only if the user chooses it |
| FR-VAR-04 | The user can mark a variable as secret. Its value is masked in the UI and encrypted when stored, both the local value and the shared one. | R | The value is not found as plain text in the database file |
| FR-VAR-05 | Dynamic variables, for example `{{$guid}}` and `{{$timestamp}}`. | R | All dynamic variables of the Postman SDK are recognised |
| FR-ENV-01 | An environment selector at the top right of the work area, with a marker colour per environment. | R | The active environment is visible from every request tab, also in a window of 960 × 600, when many tabs are open, and when the right panel covers the work area |
| FR-ENV-02 | Make, rename, duplicate, and delete environments, and a page for editing the variables of an environment and of globals. | R | Changes are kept after the application is reopened; a deleted environment can be brought back with Undo |

### 5.5 Scripts

| ID | Requirement | Priority | Accepted when |
|---|---|---|---|
| FR-SCR-01 | Pre-request and Post-response scripts on collections, folders, and requests. The order is collection, all parent folders from the outside in, then request, for both. | R | The log of the order is exactly the same as with `postman-runtime` 7.57.0 on a collection of three levels |
| FR-SCR-02 | Core API: `pm.test`, `pm.expect`, `pm.request`, `pm.response`, `pm.variables`, `pm.environment`, `pm.globals`, `pm.collectionVariables`, `pm.info`, `pm.cookies`, `pm.sendRequest`, `pm.execution`. | R | A test collection with each API passes |
| FR-SCR-03 | `require()` for the libraries built into the sandbox. | R | `lodash`, `moment`, `crypto-js`, `uuid`, `ajv`, and `chai` can be used. Differences from Postman, for example `Intl`, are recorded in the documentation and give a warning in the Console |
| FR-SCR-04 | Scripts of an imported collection are disabled until the collection is trusted. The user can review the scripts before trusting it. | R | The request can still be sent without scripts, with a clear notice |
| FR-SCR-05 | Scripts run in a process separate from the UI, with a time limit and a memory limit. | R | A script with `while(true){}`, an endless promise chain, an exploding regex, and excessive memory use all stop by themselves; the UI stays responsive |
| FR-SCR-06 | `pm.visualizer`, shown in a separate window. | S | The content of a visualisation cannot reach the application or the network. As a result, libraries from a CDN are not loaded |

Note on FR-SCR-01: the Postman documentation mentions only requests that are directly inside a folder. The code of its open-source library runs the scripts of all parent folders. We follow the code, because that decides the results of old collections.

Not supported in Phase 1: `pm.vault` (Phase 2), `pm.iterationData` with data (Phase 2, together with the Runner), `pm.message`, `pm.mock`, `pm.datasets`, `pm.state`, `pm.execution.runRequest`, and npm packages through `pm.require`. Calling them must give a "not supported yet" message, not fail silently. `pm.mock` and `pm.state` do not exist at all in Postman's open-source sandbox library.

Result of U1 for the sentences above: `pm.vault`, `pm.execution.runRequest`, and `pm.datasets` already give the message "not supported". `pm.mock`, `pm.state`, and `pm.message` still gave a `TypeError` in U1, and `pm.require` gave "Cannot find package". All four were corrected in M5 and now give the same message.

Note on FR-SCR-03 (assumption, awaiting confirmation): `Intl` does not exist, and using it gives an ordinary error. Methods that use a locale, such as `toLocaleString` and `localeCompare`, run without locale data. Their results can differ from Postman, and each method gives one warning in the Console per script. The replacement library `ferrijs-intl` was tested and is not used, because 86 of its 1,125 results differ from Node.

### 5.6 Response

| ID | Requirement | Priority | Accepted when |
|---|---|---|---|
| FR-RES-01 | Tabs Body, Cookies, Headers, Test Results, with status, time, size, and network details. | R | The details of time and size appear when the pointer is over them |
| FR-RES-02 | Body with a format selector: JSON, XML, HTML, JavaScript, Raw, Hex, Base64. The initial format is detected automatically. JSON and XML are formatted, HTML as far as possible, JavaScript is only coloured. | R | The format is detected from the Content-Type, then from the content if the header is missing |
| FR-RES-03 | Preview for images inside the response panel. | R | PNG, JPEG, GIF, WebP, and SVG are shown; an image that is too large is rejected with a message |
| FR-RES-04 | Search in the body. | R | Stays responsive on a 10 MB body |
| FR-RES-05 | JSONPath filter (RFC 9535) for JSON up to 20 MB. | S | A wrong expression gives a message, not an empty result |
| FR-RES-06 | Save the response to a file. | R | The bytes in the file are the same as those received |
| FR-RES-07 | Response size limit (50 MB by default, can be changed). A large body is stored on disk and only part of it is shown. If the limit is exceeded, the part that was already received stays visible, and the user can load the rest or save it to a file without sending again. If the server has already closed the connection, the UI says that the request has to be sent again. A connection that is held open is closed after 10 minutes, and the server can refuse the rest sooner than that (assumption, awaiting confirmation). | R | A 100 MB response does not freeze the UI after the limit is raised |
| FR-RES-08 | The response panel can be below or beside the request. | R | The choice is stored |
| FR-RES-09 | A connection failure shows the cause and a suggestion, for example DNS, connection refused, certificate, proxy, or timeout. For a private address on macOS, the message mentions that the local network permission may be the cause. | R | Every kind of failure has its own message |
| FR-RES-10 | A `text/event-stream` (SSE) response is shown as a list of messages while it is received. | S | Messages appear before the connection is closed and stay after it is stopped |
| FR-RES-11 | HTML preview in a separate window. | S | The HTML of a response cannot run scripts or open connections. As a result, images and CSS from the internet are not shown |

### 5.7 History, cookies, network, Console, and code snippets

| ID | Requirement | Priority | Accepted when |
|---|---|---|---|
| FR-HIS-01 | Request history by date, which can be opened again, saved to a collection, and deleted. | R | Storing the response body is optional and off by default |
| FR-COK-01 | Cookie jar per domain with a management screen: view, add, change, delete. | R | Cookies from a response are sent again with a matching request |
| FR-COK-02 | A script can read or change only cookies of the domain of the main request and of domains that are allowed. | R | Another domain gives an error message, and the reply to `pm.sendRequest` to that domain contains no cookies |
| FR-NET-01 | Proxy: follow the system, manual (HTTP, HTTPS, or SOCKS, with username/password auth and a list of exceptions), or no proxy. NTLM/Kerberos proxy login is not supported yet. | R | Passes a test with a local proxy that uses auth |
| FR-NET-02 | CAs from the operating system, additional CAs from a file, and client certificates per host (PEM, PFX). | R | Passes a test against a local mTLS server |
| FR-CON-01 | The Console records requests, responses, script logs, and errors, with a filter and Clear. | R | Raw requests and responses are shown exactly as they were sent and received (HTTP/2: a list of fields, because its original form is binary). At most the first 256 KB of a body is shown, with a note; secret values are masked until the user chooses to show them |
| FR-GEN-01 | Code snippets from the active request, at least cURL, JavaScript Fetch, Axios, Python Requests, Go, Java, PHP, and C#. | R | A cURL snippet with secret values shown produces an equivalent request when it is run |

### 5.8 Import and export

| ID | Requirement | Priority | Accepted when |
|---|---|---|---|
| FR-IMP-01 | Import of collection v2.1 from a file, a folder, or pasted text. The v2.0 format is converted. | R | A broken file is rejected with the location of the error |
| FR-IMP-02 | Import of environments and globals. | R | The secret type and the disabled state are read |
| FR-IMP-03 | cURL import through the Import dialog or by pasting into the URL field. | R | Passes the set of test cURL commands, including "Copy as cURL" from Chrome |
| FR-EXP-01 | Export of collection v2.1, environments, and globals. | R | An import followed by an export without changes gives equivalent JSON; fields that we do not know, the key order, and the way numbers are written stay the same. Exceptions: the values of secret variables are emptied unless the user chooses to include them; a v2.0 file is exported as v2.1; and `info.schema` always uses the domain `schema.getpostman.com` |
| FR-EXP-02 | A warning if an export contains secrets, for example a token in the Authorization tab or a cookie in an example. | R | The user can cancel or empty those values |

## 6. Later phases

**Phase 2**

| ID | Requirement |
|---|---|
| FR-RUN-01 | Collection Runner: choose and order requests, iterations, delay, CSV/JSON data, results per iteration |
| FR-CLI-01 | CLI for running collections in the terminal and in CI, with JSON and JUnit reports |
| FR-SCR-07 | Running the tests again on the last response without sending the request |
| FR-AUTH-06 | OAuth 2.0 login in a window of the application, for providers that refuse a local callback address |
| FR-RES-12 | XPath filter for XML |
| FR-IMP-04 | Import of OpenAPI 3.0, 3.1, and Swagger 2.0 |
| FR-WS-01 | WebSocket requests |
| FR-VLT-01 | Local vault and `pm.vault` |
| FR-GIT-01 | Folder-based workspace in Postman's official YAML v3 format, so that it can be shared through Git |
| FR-COL-05 | Trash screen |

**Phase 3**

| ID | Requirement |
|---|---|
| FR-MCK-01 | Local mock server from stored examples |
| FR-DOC-01 | Documentation view of a collection |
| FR-GRPC-01 | gRPC requests |
| FR-SIO-01 | Socket.IO |
| FR-MQT-01 | MQTT |

**Will not be built:** monitors, mocks in the cloud, Flows, real-time team collaboration, public documentation, and AI features.

## 7. Non-functional requirements

The numbers below are our own first targets. They are reviewed after the spikes in the [roadmap](roadmap.md).

| ID | Requirement | Target |
|---|---|---|
| NFR-01 | Time from opening until it can be used | < 3 seconds on an Apple Silicon MacBook |
| NFR-02 | Time that the application adds to one request to localhost, without scripts | < 50 ms |
| NFR-03 | Opening a collection with 2,000 requests | < 1 second, the sidebar still scrolls smoothly |
| NFR-04 | Data loss in a crash | At most the last 2 seconds of typing. This does not include a name that is still being typed in the sidebar and is not finished (assumption, awaiting confirmation) |
| NFR-05 | Isolation | The script process cannot reach the user's files, the network, or the secret keys of the application. The HTML process cannot read the user's files, and the page that it shows cannot open connections. Proven on a signed build before the feature is released on an operating system |
| NFR-06 | Privacy | No outgoing connections while the application is idle |
| NFR-07 | Accessibility | The main flows can be done with the keyboard; text contrast is at least 4.5:1. Screen readers (VoiceOver) are **not** supported, because iced does not provide this yet |
| NFR-08 | Licences | Every release includes a list of third-party licences, including embedded JavaScript and code that was moved to Rust |
| NFR-09 | Time that an empty script adds to one request | < 50 ms if the script process is ready; < 500 ms if it is not yet, for example on the first send |
| NFR-10 | Stored secrets | The values of secret variables, sensitive auth attributes, cookies, OAuth tokens, the proxy password, and certificate passphrases are not found as plain text in the database file (the limits are in [data model section 5](data-model.md)) |

Spike results for the numbers above. All of them were measured on one Mac that was also in use for other work. NFR-01 to NFR-03, and memory and typing in large text, can be measured again with `crates/app/tests/measure.rs`; the command is written at the start of that file. No target was changed.

| ID | What was measured | Its limits |
|---|---|---|
| NFR-01 | Finished application, release build: the page of the last tab is shown 126 ms after the program is started (median of 15 starts, with 2,000 stored requests), at most 133 ms. The first start after the program is built takes 781 to 882 ms | One Mac, not from the `.dmg`. A start after the computer was restarted has not been measured yet |
| NFR-02 | Finished application: 5.6 ms from the click on Send until the response is laid out, including storing the history; p95 7.1 ms. The test server itself answers in 0.14 ms. This measurement found an unnecessary pause of 70 ms in the application, and that pause has been removed | Measured without a window, so without waiting for the next screen frame. Loading the system certificates takes 83 to 85 ms, once when the application is opened |
| NFR-03 | Finished application: a collection with 2,000 requests is imported through its dialog in 75 to 121 ms and opened in the sidebar in 6 ms. Scrolling a list of 2,000 rows: 5.3 ms per drawing at 2x scale, p95 5.6 ms, once 32 ms | Measured without a window. In a real window, U2 measured a p95 of 9.2 ms per frame. Not measured yet after a restart of the computer |
| NFR-04 | At most 1,012 ms of typing was lost in 2,240 times that the process was killed | A power failure is not tested yet |
| NFR-05 | Script process: 32 of 32 attempts to get out were refused | Ad hoc signature, one Mac. The comparison test without the lock and the test "lock removed" were not repeated in the re-measurement. HTML window: 0 connections and 0 DNS lookups from a page that tried 41 ways out (U6) |
| NFR-06 | No network socket was open while the application was idle for about 45 seconds (checked every half second with `lsof`) | Once, without tabs and without a system proxy |
| NFR-07 | Lowest text contrast 5.02 | Computed from the colour tokens by an automatic test |
| NFR-08 | 601 libraries and 302 licence texts, shown in Settings, About page | The list is made by a script; an automatic test fails if it falls behind `Cargo.lock` |
| NFR-09 | Empty script 0.7 to 1.2 ms if the process is ready; 38 to 40 ms if not yet | 361 ms on the first start of a program that was just built. The test report recorded up to 514 ms, above the target of 500 ms; that number did not come up again in the re-measurement |

## 8. Phase 1 counts as finished when

1. All requirements with priority **R** meet the column "Accepted when".
2. The set of test collections is imported and then exported without data loss (FR-EXP-01).
3. The script order and the bytes that are sent are the same as with `postman-runtime` 7.57.0 (FR-SCR-01, FR-REQ-04), except for differences that are recorded in the architecture. The precedence of variables is the same as in the Postman documentation (FR-VAR-01).
4. The application works fully with the network turned off, except for requests to the outside.
5. One person uses this application for real work for one week without going back to Postman, and all obstacles that were found have been recorded.

## 9. Risks

| Risk | Impact | Handling |
|---|---|---|
| Postman's terms forbid its users to copy the UI. That ban is in the version of July 2025 and seems to be still in force; the latest version could be read only through quotations. | Legal problems, above all if it is released to the public | K-09. A legal review is required before a public release. This reduces the risk, it does not remove it |
| The Postman sandbox turns out not to run in an embedded JavaScript engine. No application has done this yet | Old collections with scripts do not work, while that is the main reason for this application | Tested first of all (U1). Fallback: the V8 engine, then Node for scripts only. Result of U1: the sandbox runs unchanged on macOS, and 359 of its unit tests pass (Chrome: 360). The fallback is not needed. Scripts also run on Windows; Linux is not tested yet |
| The JavaScript engine has a vulnerability that has been exploited before (RUSTSEC-2026-0709, December 2026) | A malicious collection can run code on the user's computer | K-07, FR-SCR-05, NFR-05: scripts are not released on a system where the isolation is not proven yet |
| An imported file that is dangerous without a script: a hidden `proxy`, SSL verification turned off, an attachment that points to a private file, or a variable such as `{{token}}` that is filled in from the user's environment and then sent to a host of the file's author | Secrets are sent to someone else when the user presses Send | A `proxy` from a file is never used, a file outside the working folder has to be chosen by the user, and the import summary shows all of it. For variables, the application only tells the user; sending remains the user's decision, the same as in Postman |
| The HTTP engine, auth, and script order are written by ourselves | Protocol mistakes that would not happen with a ready-made library | Every behaviour is compared with `postman-runtime` 7.57.0 in CI. Fallback for HTTP: `libcurl`. Result of U4: 237 of 260 cases are the same; 14 kinds of difference are accepted as an assumption (section 10 number 9). `libcurl` is not needed |
| iced is not at 1.0 yet, is maintained mainly by one person, and the release date of 0.15 is not known | Our own widgets have to be adapted when moving to another version | All widgets in one crate, one move to another version |
| The code editor depends on one young project | We have to maintain it ourselves if it is abandoned | A copy of the code (MIT) is kept from the start, behind an interface of our own. Result of U3: we already had to patch that copy in 21 files to make long lines usable |
| OpenSSL is part of the application | A vulnerability in OpenSSL forces us to release a new version | OpenSSL security announcements are followed directly, and fixes are released outside the schedule |
| An application that is not signed with an Apple Developer ID is blocked by macOS on other computers, and the Keychain and local network permissions are asked for repeatedly | Hard to share with colleagues | For one developer computer, a local build is enough. To share it, a paid Apple Developer membership is needed. Result of U5: a build that is rebuilt without a Developer ID is refused by the keychain (code `-25293`, with dialogs turned off). So the keychain dialog is expected to appear again after every update of the application, also on the developer's computer. The dialog itself has never been seen yet (section 10 number 11) |
| The scope of Phase 1 is large | It never gets finished | Priorities R and S, and slices in the roadmap that can be used earlier |

## 10. What you still have to decide

1. **Internal or public (K-01)?** If public, the name has to change and a legal review of the visual design (K-13) is needed before M1 starts.
2. **No cloud (K-02)?** If sync is needed later, the data model should be prepared for it from the start.
3. **Scope of Phase 1 (section 5): do all R requirements have to be finished in Phase 1, and is S done after that?** This decides the amount of work the most. If you want it smaller, the largest slices that can be postponed are scripts (M5) and OAuth 2.0, proxy, and certificates (M6). Without these two, the application can already be used for ordinary requests from M4 on, but old collections run without scripts.
4. **macOS first (K-10)?** The labels in English (K-11), which were also part of this question, are decided.
5. **Will it be installed on the computers of colleagues?** If so, a paid Apple Developer membership is needed, preferably before spike U5. If not, a local signature without a membership is enough, also for testing the script isolation.
6. **HTML preview and Visualize in a separate window, with priority S (FR-RES-11, FR-SCR-06)?** iced has no HTML viewer. A WebView inside a panel can be made on macOS, but it always covers menus and dialogs. I propose a separate window because its isolation is the best. Because the network is blocked, a Visualize template that loads a library from the internet does not show its chart.
7. **No screen reader support (NFR-07)?** iced does not provide it yet. A bridge of our own may be possible, but it is large and not proven yet, so I propose not to do it in Phase 1.

The next five questions came out of the spikes, and all of them change what you get. Four have been decided provisionally so that the work does not stop; number 11 is not decided yet. Other, more technical decisions are in `docs/spike-results.md`.

8. **Memory for scripts.** Proposal: 512 MB, or 1 GB if the response body is over 20 MB, with 50 MB as the largest body for scripts. The other choice: stay at 512 MB, and scripts receive only bodies up to 25 MB.
9. **14 differences from Postman in the HTTP engine** ([architecture section 6.3](architecture.md)). Proposal: accept all of them, because in each case Postman fails, sends something wrong, or loses data. One difference, the 15th, is not decided yet: two headers whose names differ only in upper and lower case.
10. **Two settings for old TLS servers in FR-REQ-08.** Proposal: add them, off by default. Both have already been built in M6. Without them, TLS 1.0/1.1 servers and servers without secure renegotiation cannot be reached.
11. **Apple Developer ID.** Without it, macOS is expected to show a keychain dialog after every update of the application. The basis: in U5, with dialogs turned off, a build that was rebuilt was refused by the keychain. The dialog itself has never been seen yet, and it is not tested yet that a Developer ID avoids it. This adds to number 5, and is not decided yet.
12. **Locale methods in scripts.** Proposal: `toLocaleString` and the like run without locale data, with one warning in the Console. Dates and numbers that a script formats with a locale can differ from Postman.
