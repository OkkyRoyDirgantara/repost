# Architecture

Status: approved for work · 24 December 2026 · Revised for Rust + iced

Related documents: [PRD](prd.md) · [UI specification](ui-spec.md) · [Data model](data-model.md) · [Roadmap](roadmap.md)

The mark **[TEST]** means that the design is not proven yet, or only proven in part. Spikes U1 to U5 in the [roadmap](roadmap.md) were run on 24 and 25 December 2026. The mark is now left only in places that are still open, and the sentence next to it says which part has not been proven yet. A summary of the results is in `docs/spike-results.md`.

Three things hold for all measured numbers in this document. They were all measured on one Mac (Apple M5, macOS 27, Rust 1.100.0). That computer was not quiet, neither during the measurement nor during the re-measurement: other builds were running and its screen was locked. The times are therefore provisional and will be measured again in M6. No number was measured on Windows or Linux; what has been tried there is in [spike results section 5](spike-results.md#5-not-tested-yet).

Decisions that were taken after the spikes carry the note "assumption, awaiting confirmation", because you have not approved them yet.

## 1. Overview

The application is one Rust program with an iced UI. Two things are separated into processes of their own because they run code that belongs to other people: `pm.*` scripts, and HTML pages.

```mermaid
flowchart LR
  subgraph app["Main application (Rust)"]
    UI["UI<br/>iced, main thread"]
    E["Engine<br/>HTTP, auth, script order<br/>tokio runtime"]
    S["Store<br/>SQLite, secrets<br/>one thread"]
  end
  subgraph locked["Separate processes"]
    SH["script-host<br/>QuickJS + Postman sandbox"]
    WH["web-host<br/>HTML window"]
  end
  UI <-->|channel| E
  UI <-->|channel| S
  E <-->|channel| S
  E <-->|pipe| SH
  UI <-->|pipe| WH
  E --> NET(("Network"))
  S --> KC(("Keychain"))
```

## 2. The task of each part

| Part | Form | Task | What it must not do |
|---|---|---|---|
| UI | main thread | Shows the state, takes input, file dialogs, menu | Work for long in `update` or `view`; hold secret values without being asked by the user |
| Engine | tokio runtime | Connections, HTTP, auth, OAuth 2.0, cookies, script order, body to disk | Write to the database directly; use iced types |
| Store | one thread named `storage` | SQLite, encryption, import, export, search | Open network connections |
| `script-host` | separate process, one per send | Runs `pm.*` scripts | Access files, the network, other processes or the keychain |
| `web-host` | separate process with its own window | Shows HTML Preview and Visualize | Open connections or navigate to another page |

`script-host` and `web-host` are small programs of their own, not the main program with a special option. This way both have their own macOS entitlements, and `script-host` contains no code for UI, SQLite, TLS or HTTP.

**What is weaker than in the Electron design:** UI, Engine and Store now share one process. "The UI holds no secrets" becomes a rule that is kept by data types, not a wall between processes. A memory error in a C library (OpenSSL, SQLite) also affects the whole application. What is stronger: there is no browser engine in the main application.

## 3. Code structure

One Cargo workspace. The package names start with `api-` (`api-core`, `api-store`, and so on), so that the name of the application exists in one place only (`api_core::app`). What is marked *(later)* is not in the repo yet.

```text
crates/
  core/          model, v2.1 codec, lossless JSON tree, variables, the address that is really contacted
  formats/       import and export of Postman files, conversion from v2.0 to v2.1, cURL import, JSON and XML pretty-printing
  engine/        HTTP, TLS, proxy, auth, OAuth, cookies, SSE; calls `scripts` while sending
  store/         SQLite, migrations, drafts, history, secrets
  script-proto/  messages between the application and the two helper programs (M4)
  scripts/       runs scripts and code snippets: order, limits; starts the two helper programs (M4, M5)
  lock/          the lock of the helper programs and its proof; used by script-host and web-host
  ui-kit/        design tokens, our own widgets, focus system
  editor/        wrapper of the code editor and the viewer for large text; the only crate that imports the editor library
  gallery/       widget gallery and image tests (for development only)
  app/           state, messages, views
  testkit/       local test servers and sample files (for development only)
bins/
  desktop/       main application
  script-host/   script program and tool mode (M4, M5)
  web-host/      program of the HTML window
  cli/           Phase 2
vendor/
  iced-code-editor/  copy of the editor 0.8.0, already patched; not a member of the workspace
tools/fixtures/  Node scripts that make test data from Postman's open source code
tools/licenses/  Node script that makes the list of licences shown in About
xtask/           release package (later)
```

Rules:

- Only `ui-kit`, `editor`, `app` and `gallery` may use iced; `gallery` is not part of the application. CI checks this with `cargo tree`, because the CLI in Phase 2 uses the rest.
- Views call functions of `ui-kit`, not iced widgets directly, so that a new iced version touches only a few files.
- `unsafe` is forbidden in the whole workspace, except in modules that are listed: the macOS glue (including the one in `web-host`), the crate `lock`, and `script-host`. U4 added one place: the call of `tls::init()` in `engine` (section 6.2), the only `unsafe` in that crate. M4 added one more: the module `process` in `scripts`, which starts `script-host` through `posix_spawn` (section 5.2). The Windows code added its glue in `app`, `lock` and `scripts`.
- `engine` uses `scripts`, not the other way round. `engine` provides HTTP sending and cookies to scripts through a trait.

## 4. Technology

| Part | Choice | Version at research time | Reason in short |
|---|---|---|---|
| UI | `iced` | 0.14.0 (7 December 2025) | Your decision. The choice of version is in section 4.1 |
| Code editor | `iced-code-editor`, copied into our own repo | 0.8.0, MIT | Line numbers, folding, undo, highlighting. It is maintained by one small project, so we keep a copy ready. U3: that copy must be patched. There are three patches now, listed in `vendor/iced-code-editor/CHANGES.md`: speed (21 files), searching through our own find bar, and content that stays exact to the byte together with size limits. Without the patches, one keystroke in 2 MB on a single line takes 651 to 695 ms. The package on crates.io has no LICENSE file, so that file was taken from GitHub. The editor stores its focus once per process, so its tests are run one by one |
| Focus and row dragging | Our own in `ui-kit` | – | U2: our own focus operations are enough, so `sweeten` is not used. Dragging of rows and tabs is also made by us in M1 |
| Async runtime | `tokio` | 1.55.0 | Shared by iced and the Engine |
| HTTP/1.1 | our own codec on top of `httparse` | 1.10.1 | Section 6.2 |
| HTTP/2 | `hyper` (`client::conn::http2`) | 1.13.1 | Mature. Its limits are in section 6.2 |
| TLS | `openssl` (built by ourselves) + `tokio-openssl` | 0.10.83 (OpenSSL 4.1.0), 0.6.5 | Old servers, PFX, and the same cipher names that Postman uses. Its limits are in section 11 |
| CAs of the operating system | `rustls-native-certs`, the result is loaded into OpenSSL | 0.8.5 | The bundled OpenSSL brings no list of CAs |
| JavaScript engine | `rquickjs` (quickjs-ng) | 0.15.0 | Small, no built-in access to the system, can be stopped and limited in memory. Only the features `std` and `loader`. The memory limit is kept by our own allocator (section 7.2) |
| `pm.*` API | `postman-sandbox`, unchanged | 6.9.0, Apache-2.0 | The same code as Postman |
| Native code in `script-host` | RustCrypto: `sha1`, `sha2`, `hmac`, `pbkdf2`, `hkdf`, `aes`, `cbc`, `ctr`, `aes-gcm`, `rsa`. Then `url`, `encoding_rs`, `getrandom` | 0.11.0, 0.11.3, 0.13.0, 0.13.0, 0.13.0, 0.9.4, 0.2.1, 0.10.1, 0.11.1, 0.10.0. Then 2.5.9, 0.8.44, 0.4.4 | Used in U1 for `crypto.subtle`, `URL`, text decoding and random numbers |
| Database | `rusqlite` with bundled SQLite | 0.44.0 (SQLite 3.55.0) | Simple, FTS5 is already on |
| Key of the secrets | `keyring` | 4.2.0 | Keychain of macOS, Windows and Linux |
| Encryption | `aes-gcm`, `zeroize`, `secrecy` | 0.11.1, 1.9.2, 0.10.3 | |
| HTML window | `objc2-web-kit`, `objc2-app-kit`, `block2`, `dispatch2` | 0.3.2, 0.3.2, 0.6.2, 0.3.1 | The WebView belongs to the operating system and adds no size. `wry` and `tao` are not used: we have to control the start order ourselves, because the lock is applied in the middle of it (section 12) |
| SVG images | `resvg` | chosen in M2 | Section 12 |
| One application per data folder | `File::try_lock` of the Rust standard library, and `interprocess` | Rust 1.89 and later; 2.4.11 | Section 5.1. `fs4` is no longer used |
| Dialogs, macOS menu | `rfd`, `muda` (without its default features) | 0.18.0, 0.22.3 | |
| macOS glue | `objc2`; `objc2-app-kit`, `objc2-foundation`, `objc2-core-foundation`; `block2`; `raw-window-handle` | 0.6.5; 0.3.2; 0.6.2; 0.6.2 | Header, window buttons, menu and Quit need AppKit code (sections 4.2 and 13) |
| Widget tests | `iced_test` | 0.14.0 | For testing only (section 14) |
| JSONPath | written by ourselves in `formats` (`jsonpath`), with `regex` | 1.13.2 | Follows RFC 9535 and is tested with its 753 official cases. `jsonpath-rust` is not used: its search cannot be stopped, although one expression can go through 20 MB of JSON many times. Ours also keeps numbers as they were written |
| Markdown | `pulldown-cmark` (without its default features) | 0.12.2 | Only reads the text. The drawing is done by `ui-kit` itself, so there is no HTML that could run |
| Log | `tracing` | 0.1.45 | |

One Rust version is pinned in `rust-toolchain.toml`: the stable version at the time Step 2 started, 1.95 at the oldest. The libraries of the application only ask for 1.92, but installing `cargo-deny` asks for 1.95. The spikes were run with Rust 1.100.0, and that is the version pinned now.

### 4.1 The iced version

We use **0.14.0** from crates.io, then move once to 0.15 after its release.

| | 0.14.0 | Development version (0.15-dev) |
|---|---|---|
| Available code editor | Fits | None that fits yet |
| Undo in text fields | None, we build it | Yes, but its history is not cleared when the application replaces the content of the field |
| Cutting long text with `…` | None, we build it | Yes |
| Selecting plain text with the mouse | None; copied with a button or a right click | Yes |
| Popover | None, we build it | Yes, but the overlay API is being redesigned |
| Stability | Fixed release | Depends on three forked libraries from git |

`Cargo.lock` must contain `iced_winit` 0.14.1 or newer, which fixes the CPU use while the application is idle.

The price: the release date of 0.15 is not known, and every widget of our own has to be adapted when we move.

### 4.2 What iced does not provide

| Missing in iced 0.14 | What we do |
|---|---|
| Clipping content to rounded corners | The widget `Panel` in `ui-kit` draws a panel with a radius of 10 px and keeps coloured content 4 px away from its edge. iced only clips to rectangles, so a colour that touches a corner would cover the curve. The first and last row of a table get a radius per corner |
| A line on one side only | A 1 px line as an element of its own. The built-in borders of iced are always on all four sides |
| Keyboard focus for buttons, tabs, checkboxes and rows | The wrapper `Focusable` in `ui-kit`, built before the first screen. Its ring can be inside or outside of the edge, and the rail and the strip are each one focus group |
| Long lists that draw only the visible rows | The widget `VirtualRows`: sidebar, history, Console, search results |
| Undo and redo in text fields | The widget `TextField` in `ui-kit`. This is a widget of our own, not derived from iced's `text_input`. Text, cursor and undo history are stored in the state of the application. Text that is being composed by an IME is drawn by the field itself. We also calculate the cursor position ourselves, because iced's calculation is wrong for right-to-left text (U2). All single-line fields use it |
| A single-line field that colours `{{variable}}` | The widget `VarInput`, built on top of `TextField` |
| Cutting text with `…` | A function in `ui-kit`, used by the sidebar, tabs and breadcrumb |
| Reliable changes of the system theme on macOS | `.theme()` is only filled in for the choices light and dark. If it is always filled in, iced stops receiving changes of the system. U2 proved this with 7 of 7 checks, but the theme change was imitated from inside our own application **[TEST]**: the theme in System Settings has never been changed by hand yet. Still open from M1: with the choice System, iced uses its own built-in theme, not the palette of `ui-kit` |
| Viewer for 100 MB of text | The widget `BigTextView` |
| Context menu, popover, drag and drop | Our own widgets |
| Panel splitter | Our own widget with the 8 px gap as its drag area and sizes in pixels. The built-in `pane_grid` is not used, because its sizes are ratios and its minimum is the same for all panels |
| Parts of the window that stay in their place | The container `Slots` in `ui-kit` puts each part of the window on a given rectangle. Scroll position and focus are kept when a panel is opened, is closed, pushes or covers. The wrapper `owned` gives each tab its own widget state, because iced matches state by position |
| Scrollbar for long lists | Our own. The thumb of iced's scrollbar can shrink down to 2 px |
| macOS Edit menu for the focused field | The function `edit_focused` in `ui-kit`. In U2 this function was called from test code: cut, paste, undo and redo each ran once, and other tabs did not change. The real macOS menu was not connected to this function in that test yet |
| Header in the area of the macOS title bar | Window settings of iced (`title_hidden`, `titlebar_transparent`, `fullsize_content_view`), plus `drag_window` and our own widget `TitleBar`. iced's `window::drag` is not used, because it can react to the release of the button after a quick tap. AppKit code is needed for three things: mouse events in the top 32 px, the position of the window buttons, and dragging the window. Measured in U2 (12 of 12 checks): a double click zooms exactly once, the window buttons stay centred in the header, and buttons in the header receive clicks. Not done yet **[TEST]**: the drag calls were only counted and not carried out yet, so the window has never been seen moving yet; full screen only passed on an older build and has not been repeated on the latest code yet |
| Showing HTML | `web-host` |
| Screen reader support | None in Phase 1. Our own widgets already have names and roles, so that it can be connected later |

Three rules from M1 for our own widgets:

- Widget tests run through `api_ui_kit::testkit` (feature `testkit`) on two renderers, wgpu and tiny-skia. `iced_test` 0.14 cannot imitate IME, clipboard and the command key.
- A dialog takes the focus when it opens and gives it back when it closes, through `focus::go`. It is the application that calls it, not the widget.
- The `Debug` output of text actions and text state only prints their length, not their content.

## 5. State and communication

### 5.1 Inside the application

The UI uses the iced pattern: a message comes in, `update` changes the state, `view` draws.

```rust
enum Message {
    Tab(TabId, PageMsg),      // also results of work that arrive late
    Tabs(..), Sidebar(..), Header(..), Palette(..), Dialog(..),   // one variant per part
    Command(CommandId),       // palette, menu and shortcuts use the same path
    Run(CommandId),           // the same command, one step later (number 10)
    Store(StoreEvent),
    Window(WindowMsg),
    Quit(QuitMsg),
    Focus(Move),
}
```

Each part only changes its own state. Its `update` answers with a `Step`: work whose result comes back to that part, and a list of `Effect`, which are requests for things outside of that part. Only `App` carries out an `Effect`. Text typed by the user is wrapped in `Hidden<T>` inside messages, so that it does not appear in debug output.

1. A tab is identified by a fixed `TabId`. Messages for a tab that is already closed are ignored.
2. Every field and editor gets a key made of the tab id and the row id. Without it, iced matches state by position, so cursor and undo could move to another tab.
3. **Undo.** The history is stored in the state of the owner of the field, not in the widget. The URL and the Params table share one history, because they change the same data. Every other key-value table has one history for the whole table, so deleting and dragging rows can be undone. The code editor uses its own history, and Beautify enters it as one step. Pasting a cURL command replaces the whole request, so one Undo brings back the previous content of the draft.
4. Background work has one slot per tab and kind, with a sequence number and a cancellation token. Results of an old number are thrown away.
5. A response body never goes into a message. The UI holds a reference and asks for the pieces that are visible.
6. Formatting, searching and parsing of large data run on worker threads.
7. An error becomes `AppError { code, message, detail }`. `message` is in English for the user; `detail` is for the Console.
8. When the Store thread dies, it is started again, and the UI sends the latest draft of every changed tab again. If it still fails, the banner "Changes can't be saved right now" is shown.
9. **One application per data folder.** When it opens, the application locks `app.lock` in the data folder before it opens the database, migrates or cleans up anything. If the lock is already taken, the second copy asks the first copy to come to the front through the socket `app.sock` in the same folder, then quits without changing data. The holder of the lock gives the data folder the permission `0700` at every opening. On macOS, a socket location longer than 104 bytes only turns off "show the first window"; the lock still works. Development builds use a data folder of their own. The environment variable `API_APP_DATA_DIR` replaces the folder, and only development builds and test builds read it. Measured: 20 copies that were opened second quit without changing a single file (U5), and the first window came to the front after 583 to 593 ms (U2).
10. **Commands run one step later.** Every command from the menu, a shortcut or the palette, and every Quit request, is run one message round after it was received (`commands::run_later`, `QuitFlow::ask`). The reason: messages from outside of iced are processed before the keystrokes of the same round, so without this rule the last letter is left out. Calls from AppKit may only send messages through `platform::Inbox`. Measured in U2: in 60 times of typing fast and then `⌘S`, no letter was left behind.
11. **Rules of the `storage` thread.** Long work (import, permanent deletion) goes through `after_drafts()`, so that waiting drafts are written first. Trash is emptied one collection per command. Drafts that are due at the same time are written in one transaction. The reason comes from U5: without this rule, under load, the typing that was lost reached 3,048 ms, above the limit of 2 seconds in NFR-04. The event of a command enters the queue before its answer, and a failed command sends no event. A thread that stops by itself is started again once and sends `Restarted`. When the last handle is dropped, the thread is waited for until it is finished, and the lock of the folder is only released after the database is closed.
12. **When a tab counts as changed.** A tab has no changes when its document is the same as the stored one, or when the fields that were changed (in M1: name, method, URL) are the same again. The UI hands every change to the Store at once, and it is the Store that delays writing it. Drafts are only sent for tabs that are already recorded as open and are not closed yet. When the content is back to what is stored, its draft is thrown away.
13. **Tabs without a page.** After the application opens, only the active tab has a page; other tabs load theirs when they are shown for the first time. Renames, deletions, saves from another place, and the answer Save to a question must also reach tabs without a page. "Tab is recorded as open" and "item has been read" are two separate answers. It is the window that decides which tab is active.
14. **Layout and settings.** `ui.layout` is written when dragging a splitter ends, when a panel is opened or closed, no later than 1 second after the window is resized, and at Quit. When the Store says that settings have changed, the application reads them again and uses them immediately, except for choices of this window that are still on their way to the Store.
15. **The System theme.** For the choice System, the window is given no theme (`.theme()` returns `None`), so it follows macOS. Our palette still applies, because it is chosen by whether the theme is dark or light. A theme still must not be given for System: that window would then no longer be told when the system changes its theme.
16. **Variables on screen.** The Store sends variable rows only for the owners that are being looked at or used: the active environment, globals, and the collections of open tabs. `variables::Book` keeps them in memory, and every field asks there when it is drawn. After every message, the application compares the names used by the active tab with that book, for the "not found" mark and the Variables panel. Secret values never enter the book; it only records that the variable is secret. Changes of variables are sent to the Store at once, and are saved before Send and before Quit.
17. **Quitting.** A second Quit request joins the first one. If saving is not finished after 5 seconds, the application asks whether to quit anyway (assumption, awaiting confirmation). A `storage` thread that dies again and again is started again at most once per 10 seconds. A data folder that can only be read is refused when the application opens, with a message that names its location.
18. **Switching workspaces.** The order is: sends that are still running are stopped (the user is asked first), all drafts are written, the Store opens the other workspace and reads it in one command, then `App` is built anew from that result as when the application opens. If the drafts cannot be written, the workspace does not change. Only what is listed in `take_window_of` is carried over to the new `App`, which is what belongs to the window: size, layout, menu and settings. Parts that are added later start empty by themselves. All background work carries the number of the stay in which it began (`Message::Of`), and its answer is thrown away when that stay is over.
19. **Shortcuts of the user.** `Command::shortcut` asks the map in `keymap`, and that map is read from the setting `ui.shortcuts`. The table in `commands.rs` only holds the default shortcuts. The macOS menu adapts its items when the map changes, and removes all its shortcuts while the user is choosing a new key; without that, macOS runs the command and the key never reaches the window. `muda` 0.22.3 cannot clear a shortcut, so that step calls AppKit directly.

### 5.2 With other processes

- Messages are sent over stdin and stdout as frames: length, kind, content. There is a size limit per frame.
- Everything that comes from `script-host` and `web-host` is considered dangerous: it is parsed into fixed types, without `panic`, and tested with random input.
- Besides the limit per frame there are total limits per send. Excess logs are dropped and replaced by one line "*N* log entries dropped"; the script keeps running. If variable changes, test results or `pm.sendRequest` exceed their limit, the process is killed and the reason is shown as a script error. The numbers are in the table below this list.
- Both processes are started without environment variables, without the location of the data folder, and without open files other than their pipes. `std::process::Command` is not used for this, because it passes on files that are still open. The processes are started through our own `posix_spawn` module, which closes all other files. Measured in U1: through `std::process::Command` one open file was carried along, and 13 bytes of its content were read from inside the locked process; through our module there were no extra files. This measurement of the leak was not repeated in the re-measurement. With the `sandbox_init` lock, the environment of `script-host` is empty. `web-host` is also started with an empty environment; AppKit adds one variable of its own. On Windows, `CreateProcessW` gets a list of the three pipes, so nothing else can come along, and `script-host` gets two variables without data of the user (section 7.3).
- The main application never puts secrets into its own arguments or environment variables, because other programs of the same user can read them.

**Limits per send** (numbers from U1; assumption, awaiting confirmation):

| What | Limit | When exceeded |
|---|---|---|
| One frame | 32 MB | The process is killed, script error |
| Console log | 5,000 entries, 1 MB per entry, 16 MB in total | The rest is dropped and counted; the script keeps running |
| Test results | 10,000 | The process is killed, script error |
| Variable changes | 10,000, or 16 MB of values | Same |
| `pm.sendRequest` | 1,000 calls, 10 running at the same time, 50 MB per response, 64 MB of responses held in the application | Same. New calls wait as long as more than 8 MB is still queued for `script-host` |
| Cookie or vault calls | 10,000 | Same |
| All other events | 64 MB | Same |

Measured in U1: 100,000 log lines followed by a normal end leave 5,000 entries and one line "95000 log entries dropped"; the test results and variables still arrive, in 0.67 to 0.75 seconds.

**Memory of the main application.** The U1 report gave a peak of 245 MB, and the re-measurement showed that this number is wrong: one 32 MB frame from a script can take 847 MB (`pm.environment.set` with a list of 10 million numbers) to 1,200 MB (`pm.visualizer.set` with a list of 15 million numbers). The reason is that the event reader first built the whole data tree and only then counted its budget. Since M5 the budget is counted while parsing, and the data tree is no longer built: the reader marks the place of each part in the original text, then only opens what is needed. The test `floods` in `script-host` runs every way of using up a limit in a process of its own and fails if the main application grows by more than 200 MB. The heaviest case takes 181 MB.

### 5.3 File permissions

- For one-time actions (choosing an import file, an export target, "Save to file"), the file permission module makes a value of the type `GrantedPath`. It has only two sources: the result of a file dialog, and files or folders that the user drops while the Import dialog is open. Only that module can make one; other code that tries does not compile. The type stays in the crate `app` (`grant::GrantedPath`) and does not move to `core` as first planned: in another crate its constructor would have to be public, and the guarantee would drop to a lint rule. All functions in `app` that read or write a file chosen by the user ask for that type. Only after that is the location passed on to the Engine, for example to write the rest of a download (assumption, awaiting confirmation).
- iced sends one event per dropped file, without the cursor position. The whole Import dialog is therefore the target, and the import only runs after the user presses Import. Outside of that dialog, dropped files are ignored. On Linux Wayland, dropping files is not available.
- For attachments and certificates, `src` stays a file location. The Engine only reads it if it is in the working folder or in `file_grant`.
- The working folder, additional CAs and the locations of certificates can only be set through a dialog.
- The parent folder of the data folder may be chosen. What is refused is the data folder inside it, except for the default working folder. This refusal also holds when the data folder is created later or is reached through a link, and also for a save target that is a link whose destination does not exist yet. These three cases were fixed and tested in M1.

## 6. Sending one request

```mermaid
sequenceDiagram
  participant U as UI
  participant D as Store
  participant E as Engine
  participant S as script-host
  U->>E: send(tab, draft content, cancellation token)
  E->>D: ask for the context (draft, active environment)
  D-->>E: content of the item and all its parents, variables, cookies, certificates, tokens, file permissions, trust status
  E->>S: Pre-request scripts one by one
  S-->>E: changes of the request and of variables
  E->>E: fill in variables, auth, connection, send
  E-->>U: headers, then body ready
  E->>S: Post-response scripts one by one
  S-->>E: test results and variable changes
  E->>D: save history, cookies, variable changes
  E-->>U: finished(summary)
```

What the Engine receives from the Store for one send: the content of the item; every parent from the collection to the nearest folder, with its auth, scripts and settings; the variables of the collection, the active environment and globals, once to fill in the request and once for scripts to read; the domains whose cookies scripts may use; the active client certificates; the files that may be read; tokens that can be refreshed; and only those secrets that this content refers to. A proxy password or certificate passphrase that cannot be opened does not stop the send, unless that request really needs it.

The UI only sends the content of the draft. The Engine takes secrets from the Store. For the Console, automatic headers and `Set-Cookie`, the Engine sends a masked version; the original value is only given when the user chooses to show it. The Engine keeps the original values in memory until the Console is cleared or the row is pushed out by the Console limit (section 13).

### 6.1 The interface of the engine

```rust
pub fn init();                          // first thing in `main`, see section 6.2

impl Engine {                           // one per workspace: holds connections, cookies and paused downloads
    pub async fn warm_up(&self) -> Result<(), AppError>;   // loads the system certificates, once when the application opens
    pub fn with(body_folder: PathBuf, hold: Hold, system: SystemProxy) -> Self;   // `system`: section 11
    pub async fn send(&self, ctx: ExecutionContext, out: Sender<EngineEvent>, cancel: CancellationToken) -> SendSummary;
    pub async fn resume(&self, id: PausedId, to: ResumeTarget, out: Sender<EngineEvent>, cancel: CancellationToken) -> SendSummary;
    pub fn discard(&self, id: PausedId);
    pub async fn new_token(&self, ctx: &ExecutionContext, wait: Duration, out: &Sender<EngineEvent>, cancel: &CancellationToken) -> Result<NewToken, TokenError>;   // section 9
    pub async fn snippet_request(&self, ctx: &ExecutionContext, secrets: ShowSecrets) -> Result<SnippetRequest, AppError>;
    pub async fn preview_headers(&self, ctx: &ExecutionContext) -> Result<Vec<HeaderLine>, AppError>;   // the same code as send
    pub fn reveal(&self, id: ExchangeId) -> Option<Revealed>;   // original values of a Console row
}

pub enum ResumeTarget { Memory { new_limit: u64 }, File(PathBuf) }

pub enum EngineEvent {
    RequestSent(SentRequest),          // also redirects, repeated auth and pm.sendRequest
    ResponseReceived(ReceivedResponse), // the partner of each RequestSent, for the Console
    ResponseHead(ResponseHead),
    Progress(DownloadProgress),
    PausedClosed(PausedId),            // the paused connection is closed now (section 10)
    Sse(SseEvent),
    Body(BodyHandle),
    Console(ConsoleEntry),
    Login(LoginStep),                  // steps of an OAuth 2.0 login in the browser
    Script(ScriptEvent),               // start, log, test, error and variable changes of a script
}

pub enum Purpose { Main, Script, Token }   // in every RequestSent and ResponseReceived

pub enum SendOutcome {
    Completed,
    Cancelled,
    Skipped,                           // pm.execution.skipRequest
    TooLarge { limit: u64, paused: Option<PausedId> },   // None: the connection is already closed
    Failed { stage: Stage, error: AppError },
}
```

Rules for using it:

- `ExecutionContext` holds the item, its parents, variables, settings, and two traits: `SecretSource` to open secrets and `FileAccess` for file permissions. The application always fills in `FileAccess` with `GrantedFiles`, including the location of the data folder; the default value of this trait allows all files. Files in the data folder are never attached, except from the working folder inside it.
- An attachment with a relative location starts at the working folder, and is checked after its location is resolved. A refused file is sent as an empty part with a warning.
- `remove_old_bodies` is called when the application opens, before the first Engine, and only if no other copy is using that folder.
- A response that is finished is saved to a file with `StoredBody::save_to`.
- The texts of errors and warnings are masked as well, because they are shown in the Console.
- `ExecutionContext.scripts` holds the scripts that run, already in order from collection to request, and only the trusted ones. `SendSummary.scripts` holds their results. The Post-response scripts of a paused download run inside `resume`, after the body is complete.
- `ExecutionContext.certificates` holds the active client certificates. Their files are only read when sending, and which one is used is decided at every redirect hop.

### 6.2 HTTP is made by ourselves

`reqwest` and `hyper` change header names to lower case and group duplicate headers in HTTP/1.1, without a general way to prevent it. An API client must be able to send exactly what was typed (FR-REQ-04, FR-CON-01). Therefore:

- **HTTP/1.1:** our own codec. It writes the list of headers in the order, letter case and number given, and never adds anything. The bytes written are also kept for the Console.
- **HTTP/2:** through `hyper`. The protocol requires lower case, and the library groups duplicate headers by name. The Console shows a list of fields, not raw text. A path with `<`, `>` or a backtick is refused by that library. Raw spaces and control characters are not in this list, because both are already refused by the Engine and also by `postman-runtime` (U4). When URL encoding is turned off and the path contains `<`, `>` or a backtick, the mode `auto` only offers HTTP/1.1; an explicit choice of HTTP/2 gives an error.
- **Connections:** DNS, TCP, proxy and TLS are separate steps of our own. The time of each stage, the address, the certificate and the kind of error are known directly from the step.
- **A host without a domain**, as in `http://api/login`, is completed by the system with the domain of the network. If that only leads to servers on the internet, the request is stopped with an error before anything is sent, because nobody meant that server and the request can hold a password. Names that lead to the own network, such as `http://nas/`, work. Postman sends the request in both cases. For a request that goes through a proxy, the proxy looks the name up, and this rule does not apply (except for `SOCKS4` and `SOCKS5`, where the application does it).
- **A connection is reused** only if all of these are the same: scheme, host, port, proxy, SSL verification, list of CAs, client certificate, HTTP version, and TLS server name. A connection that is holding back a response (section 10) is not used by other requests. NTLM uses one fixed connection during login, and a connection that is already logged in is only reused for the same NTLM auth. Idle connections are closed after a few seconds (NFR-06). On a reused connection, DNS, TCP and TLS show 0 with the note "Reused connection".
- CR, LF and NUL in the method, URL and headers are always refused, so that the value of a variable cannot slip in a header or a second request.
- **OpenSSL must not read an `openssl.cnf` from outside of the application.** That is why `tls::init()` is called first in `main`. In U4 such a file was proven to be able to turn off TLS 1.3.
- **The system certificates are loaded in the background when the application opens** (`Engine::warm_up`). Loading them takes about 75 ms. Without this step, the first HTTPS request takes 77 to 85 ms, above the limit of 50 ms in NFR-02. After that, the added time to localhost is 0.08 ms for HTTP and 0.7 ms for HTTPS.

**Fallback:** `libcurl` (crate `curl`). Less code of our own, but `Host` always comes first, and certificate details and brotli/zstd need additions. Result of U4: our own codec passed. Mixed-case, duplicate and interleaved headers, and paths with `..` and `%2F`, arrived at the server exactly as written, 6 of 6 times. This fallback is not needed.

### 6.3 Behaviour that follows Postman

`postman-runtime` 7.57.0 is not part of the application, but it is the **test reference**: the same collection is run in both against a local server that records the raw bytes.

| What | Rule |
|---|---|
| Order of work | Remove JSON comments, open files, auth, proxy, certificate, send |
| Automatic headers | Written after the headers of the user: `User-Agent`, `Accept`, `Cache-Control: no-cache`, `Host`, `Accept-Encoding: gzip, deflate, br`, `Connection`. The positions of `Content-Type`, `Cookie` and `Content-Length` are taken from the reference recording |
| When one is skipped | The user has already filled in the same header, or its name is in `disabledSystemHeaders` |
| Body with GET, HEAD, COPY, PURGE, UNLOCK | Dropped unless `disableBodyPruning` is on |
| URL encoding | An existing `%XX` is not changed, `..` in the path is kept. The crate `url` is not used to build the address that is sent |
| Redirect | At most 10. The method becomes GET except for HEAD, 307, 308, or if set otherwise. To another origin, `Host`, `Cookie`, `Authorization` and headers from the Authorization tab (for example an API Key) are removed. Headers typed by the user still go along |
| Missing attachments | The request is still sent, as in Postman, but the warning is also shown in the response area |
| `request.proxy` and `request.certificate` from a file | Never used. The input type of the Engine has no place for them |

**Form of the body:**

| Kind | Rule |
|---|---|
| raw | `Content-Type` from the chosen language, if the user has not filled it in. JSON comments are removed |
| form-data | A boundary of 26 hyphens and 24 digits, unless the user fills in one. `filename*` for non-ASCII names. The type of a file comes from its name, otherwise `application/octet-stream` |
| urlencoded | Equal keys are grouped at the place of the first one. Keys that are JavaScript array indexes (whole numbers) are put first, in the order of their numbers, as in `postman-runtime`. A space becomes `%20`, and `!'()*` are encoded too |
| binary | Length from the file size |
| GraphQL | JSON with `query`, `operationName` and `variables` |
| Empty, or all rows disabled | No body |

Files are streamed from disk and never loaded into memory as a whole. Their source can be read again from the start, because auth signatures, repeated auth and 307/308 redirects need that. If the size of a file changes while it is being sent, the send fails with an error.

**Intended differences:**

- The name of our application in `User-Agent`, without `Postman-Token`.
- Duplicate headers stay in the order they were typed (HTTP/1.1).
- If Authorization puts an API Key into the query, that key is removed from `Referer` on a redirect to another origin.
- HTTP/2 may be used through a proxy in the mode `auto`.
- Headers from the Authorization tab do not go along to another origin on a redirect.
- `pm.sendRequest` to a domain that is not allowed is sent without cookies (section 7.3).

**Additional differences from U4** (assumption, awaiting confirmation). The comparison test found 14 kinds of differences that were not in the list above yet. All of them are accepted as intended differences, because in each kind Postman fails, sends something wrong, or loses data. If you reject any of them, it is the Engine that will be changed.

1. Header text is always sent as UTF-8. Postman uses Latin-1 or gives an error.
2. When URL encoding is turned off, non-ASCII letters in the URL are sent as UTF-8. Postman uses Latin-1 or gives an error.
3. Quotation marks and line breaks in the name of a form-data field become `%22`, `%0D` and `%0A`. Postman sends them raw.
4. `Transfer-Encoding: chunked` filled in by the user is sent without `Content-Length`. Postman sends both.
5. Cookies are chosen again at every redirect step. In Postman, a cookie that was already deleted is still sent.
6. A cookie that is deleted and then set again counts as the newest (RFC 6265). In Postman it returns to its old place in the order.
7. `Referer` on a redirect does not contain the login and the fragment.
8. A `Location` with UTF-8 is encoded once, not twice.
9. A 307 redirect with a body from a file still works. In Postman that request times out.
10. A 307 redirect keeps the multipart boundary filled in by the user.
11. An API Key header whose name is a number stays in its usual place.
12. `zstd` and `x-gzip` responses are decoded.
13. A wrong gzip label shows the raw body with a warning, not an error.
14. A body that is cut off becomes an error, and the part already received is kept. Postman reports it as a success.

**Differences found in M2** (assumption, awaiting confirmation). All of them concern input that is rare or invalid. Each kind has its own mark in the comparison test.

15. Two headers whose names only differ in upper and lower case are both sent. Postman drops the first one.
16. A cookie without a name and without a value is not stored.
17. A value whose type does not match the format (a number, `true`, `null`, or an object in the place of text) is sent as its text, or skipped. Postman writes "null", "undefined" or "[object Object]" for some of them.
18. Two `Host` rows are sent as typed. In Postman that request fails.
19. An item without a method becomes GET without a body. Postman still sends its body.
20. A port that contains a `+` sign is refused.
21. An API Key in the query without a value is sent as `k=`, not `k`.
22. Names in `disabledSystemHeaders` are compared without regard to upper and lower case.

Numbers of the U4 comparison test: 237 of 260 cases are the same. The remaining 23 cases are of 16 kinds: 2 kinds were already in the first list, 14 kinds are the numbered list above. Of the random cases, 2,998 of 3,000 are the same, and in the re-measurement 9,994 of 10,000. All deviations in the random cases are of kind number 6.

The comparison test contains this list, so that any other difference shows up as a mistake. The reference is run with `useWhatWGUrlParser: true`; its default uses the old encoding rules.

### 6.4 Time, limits and cancelling

- The request timeout uses one timer, and stops when a response of the type `text/event-stream` starts to arrive.
- **Cancelling** is one action for the user and several steps in the Engine: the cancellation token is set, the connection is closed (HTTP/2: the stream is reset), `script-host` is killed, and any running `pm.sendRequest` stops too. Because the token is checked at every step, a request that is cancelled during preparation is never sent.
- What was received before cancelling or before the timeout expired is still stored and can be shown.
- The timeout applies to the whole send, including the repeated requests for Digest and NTLM. Downloads that are continued ("Load more", save to a file) have no timeout; what stops them is Cancel.
- Redirects stop after 1,000 steps, whatever limit the file asks for.
- The pair of Console rows appears after its HTTP exchange is finished. Long downloads and SSE streams that are still open are not shown in the Console yet.
- A DNS lookup of the system that is already running cannot be stopped. Its result is ignored, and the UI does not wait.
- For SSE, messages that were already received are still stored. The screen holds the latest 10,000 messages, at most 20 MB. All of them are in the response body on disk, and the list from History is read again from there with the same parser.

## 7. Scripts

### 7.1 How it works

The browser version of the `postman-sandbox` library is one JavaScript file of 2 MB that contains all of `pm.*`, `chai`, `lodash`, `moment`, `ajv` and more. We run it **unchanged** in QuickJS, and answer its messages from Rust. U1 proved this on macOS: the sandbox is ready 41 to 48 ms after the process starts; of the unit tests of `postman-sandbox` itself 359 pass, compared with 360 in Chrome, and the only difference is `Intl`; a collection with three levels gives 159 of 159 events in the same order as `postman-runtime`. In the finished application the UI keeps answering while a script runs: every letter is processed in at most 2.2 ms. The tests of the scripts also run on Windows in CI. Not tested yet: Linux.

1. One `script-host` process serves one send, and is then thrown away. In this way the scripts of one collection never share memory with the secrets of another collection.
2. One spare process is prepared when a trusted collection that contains scripts is opened. As soon as a send takes it, a new spare is prepared in the background. For tabs that are restored when the application opens, the spare is started after the window can be used, so that NFR-01 is not disturbed. The spare is stopped when no tab of a collection with scripts is open any more.
3. Before the sandbox is loaded, a prelude of our own provides what QuickJS does not have: timers, `File`, `Blob`, `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`, `structuredClone`, `Event`, `EventTarget`, `AbortController`, `AbortSignal`, `crypto`, and a part of `crypto.subtle`. Two parts are replaced by native code without changing the sandbox file: the `Buffer` helpers (utf8, hex, base64, latin1), and the PBKDF2 of CryptoJS, which for 100,000 rounds went down from more than 10 seconds to 18 ms. The prelude, the sandbox and the code snippet generator are compiled to bytecode in `build.rs` with the same version of `rquickjs`; that is what brought the time to ready down from 133–206 ms to 41–48 ms. Bytecode is never read from outside the signed program.
4. The coordinator in the Engine imitates `postman-runtime`: the order of the scripts, changes of variables and of the request, `pm.sendRequest`, cookies, `skipRequest`, and time limits. The results are compared with recordings of the original runtime.
5. The Engine streams the response body through the pipe as raw byte chunks, not as the location of a file. In `script-host` the chunks become one `Buffer`.
6. Several `pm.sendRequest` that are called one after another are started from one task, in the order of their calls. At most ten run at the same time; the rest wait for their turn. The test code of U1 used one thread per request, and there two parallel requests swapped their order in 5 of 20 runs. Since M5 the order is fixed and tested.

**There is no earlier example.** Several API clients in Rust use a JavaScript engine, but all of them write `pm.*` themselves. That is why this spike came first.

### 7.2 Stopping

| Layer | When |
|---|---|
| Timer of the sandbox itself | At the time limit of the script (10 seconds by default) |
| Interrupt of QuickJS | Limit + 0.5 seconds, for `while(true){}`, regex, and promise chains |
| The application kills the process | Limit + 1 second |

The memory of the engine is limited to 512 MB, or 1 GB when the response body is above 20 MB. The whole process may use at most 384 MB above that limit (assumption, awaiting confirmation). When the engine refuses to give memory, or throws an error that the script cannot catch, the process is ended and the script error names the cause ("the script used too much memory"). Without this rule QuickJS could report success or hang. A process that has been stopped once is not used again.

Measured in U1 with a limit of 10 seconds: 34 of 34 endless scripts stopped. The slowest one stopped after 11.01 seconds, 10 ms above the hard limit of 11.00 seconds. Of 22 inputs that were made to do damage, not one made the process crash natively. But 5 of them only stopped when the process was killed at 11.01 seconds, so the user waits 11 seconds in such a case. Since M5 those cases also stop by themselves, at the latest half a second after their limit.

### 7.3 Isolation

QuickJS is **not** regarded as a security boundary. A vulnerability in this engine was reported as exploited in December 2026 (RUSTSEC-2026-0709). Therefore:

- On macOS, `script-host` locks itself before it reads any input. On Windows, the main application starts it inside the lock, so there is no moment without it. On Linux there is no lock yet: there the application does not start `script-host`, and `script-host` itself refuses to work. It also refuses when somebody starts it by hand on Windows.
- **Start order on macOS:** load the time zone, close files that are not used, lock, prove, then accept scripts. The time zone is loaded first, because after the lock the local clock silently becomes UTC.
- `script-host` **proves** its lock before it accepts a script. It tries to read a test file, to reach a local test port over TCP and UDP, to run another program, to read the environment of the main application, and to reach the services for the keychain, the clipboard and opening applications. Only the answer "not permitted" counts as proof; "not found" or a timeout counts as failed. If even one fails, the script is not run and the UI names the cause. A process that dies before it reports that it is ready is treated the same way. This also applies to development builds and to tool mode.
- On Windows the attempts are different, but the rule is the same: reading and writing next to a test file, opening the TCP and UDP drivers, starting a program, opening the process of the main application, and reading two parts of the registry that belong to the user. All must be answered with "access denied" (for a program also "process creation blocked"), and the calls for windows must be switched off. Then the application asks Windows itself: the process must be in the container that was made for it, without permissions, in the Job Object, and with the policies on.
- **Scripts are not released on an operating system before the lock there is proven.** On a system that has not passed yet, requests can still be sent without scripts.

| System | Lock |
|---|---|
| macOS | `sandbox_init` with a "deny everything" rule, except for reading information about the hardware and about its own process. Other programs cannot be run at all. Result of U1 on macOS 27: 32 of 32 attempts denied, with the limits that are written below this table |
| Linux | Planned, not made yet: Landlock and seccomp |
| Windows | An AppContainer without a single permission, of the kind that also loses what every container may do (LPAC), and a Job Object that ends the process together with the application. The calls for windows and the clipboard, other programs, and new machine code are switched off. Result on Windows Server 2022 and 2025: 40 and 39 of 50 attempts denied, with the limits that are written below this table |

**Why not the plain App Sandbox.** U1 showed that the bare App Sandbox blocks files and the network, but from inside it a script can still open other applications and URLs, find keychain items, read the environment of the main application, and reach the clipboard. The App Sandbox with additional deny rules also passed 32 of 32 and is kept as a fallback, because Apple marks `sandbox_init` as deprecated. The two cannot be applied together. Both are tested again on every new version of macOS. `script-host` must not be linked to CoreFoundation or Security.

**Limits of this evidence.** The figure of 32 of 32 was repeated in the re-measurement, for both ways of locking. But 10 of the 32 rows fail for one and the same reason (other programs cannot be run), and 7 rows are counted as denied on an answer other than "not permitted". Everything was run with an ad hoc signature on one Mac. Developer ID, notarisation, a clean Mac, and macOS 14 or 15 have not been tried yet. On macOS 26, with Apple Silicon and with Intel, both programs proved their lock in CI, but the 32 attempts were not repeated there. The test "lock removed on purpose" (`script-host` refuses with exit code 77) was only run by the author of the test; in the re-measurement its command was blocked, so it is not confirmed yet. The refusal for the case "network entitlement added" is not in any result file. The comparison test, which is the same attempts without the lock, was also not repeated in the re-measurement. Cost of the lock when the process starts: a median of 5.4 to 5.5 ms, compared with 1.6 ms without the lock.

**The lock on Windows.** Every process gets a new container with a random name. Windows makes a folder and a part of the registry for it, the only places where it could write; the application removes both before the first script runs. The process gets its three pipes and two variables, without the name of the user in them. A container of the ordinary kind was tried as well and is not enough: in it the process could read the settings of the user in the registry, which hold their environment variables, and could ask the name service, which carries data out of the computer.

**Limits of the evidence on Windows.** It comes from Windows Server 2022 and 2025 in CI, where the attacks run on every change (`lock_windows`). Windows 10 and 11 have not been tried yet; if the lock fails there, scripts do not run and the reason is shown. Three of the 50 attempts work: reading `win.ini` and `hosts`, which Windows lets every program read, and asking for the location of `script-host.exe`. Seven or eight fail with another answer than "access denied", for example because the libraries for the network, for windows and for other programs do not even start. Because the network library does not start, the attacks also talk to the network driver without it. That works outside the lock and is denied inside. `script-host.exe` is not signed.

The results of a script are filtered in the Engine:

- A new file location in `pm.request.body` is rejected. Otherwise a script could tell the Engine to send any file. In `pm.sendRequest`, all file attachments are dropped with a warning in the Console, the same as in Postman.
- **Cookies.** A script can only read, write and delete cookies for the domain of the main request and for allowed domains (FR-COK-02). `getAllCookies` and `removeAllCookies` are limited to the same domains.
- **The domain of the main request** is the host of the URL in the content of the draft that is sent, after variables are filled in, computed before the first script runs. If a script changes that host, directly or through a variable, the request is still sent. But if the new host is not in the list of allowed domains, `pm.cookies` is empty, cookie operations for that host are rejected, and the Console names the cause.
- `pm.sendRequest` to another domain is sent without stored cookies, and its reply is stripped of cookies and `Set-Cookie`. The check is repeated at every redirect.
- The template of `pm.visualizer` is compiled in `script-host`, not in the main application. Only the HTML and its data come out.

What a trusted script can still do: send the variables it can read to anywhere through `pm.sendRequest`. That is what it is for. The controls are trust (K-07) and the record in the Console.

### 7.4 Trust

- A collection that is made in the application: trusted. An imported collection: untrusted. Its requests are sent without scripts, and a banner explains this.
- The "Review scripts" button shows all scripts with their locations. Trust can be withdrawn at any time.
- A re-import that overwrites a collection sets its status back to untrusted.
- **The effective status** of an item is `untrusted` if the collection, one of the parent folders, or the item itself is untrusted. Scripts only run if the effective status is trusted. The mark on folders and requests is stored in `node.script_trust`.
- Restoring from the trash follows this rule: an item whose original folder no longer exists returns to the root of the collection, and carries the `untrusted` mark if that folder was untrusted. The effective status is computed **before** every action that changes the parent: move (also inside the same collection), duplicate, "Save as", saving from History, and restore. If the item is untrusted and its new place is trusted, move and "Save as" show the Trust dialog. Duplicate and restore write the `untrusted` mark on that item directly. In the Store (M1), an item that is moved, duplicated, or saved as a new item from an untrusted place always gets an `untrusted` mark of its own, so an item never becomes trusted only because it moved. From M2 on, a duplicate also seals its own copy of its secrets and does not share `secret` rows with its source (assumption, awaiting confirmation).
- **The Trust dialog** that is opened from the shield icon or the banner always applies to the topmost untrusted parent on the path of that item: the collection, or a folder if its collection is already trusted. It shows all scripts in that parent and below it. "Trust and enable scripts" sets `collection.script_trust` to `trusted` if that parent is a collection, and removes the mark from all items that are shown. The dialog for a move or "Save as" only applies to the item that is moved and its contents.
- When Send is pressed, the tab uses the effective status that its item has at that moment. The status in the draft and in history is used when the original item does not exist, or when saving to another collection.
- **A tab from History** has one more condition. If the scripts in history differ from the scripts of that item now and the status in history is `untrusted`, its scripts are not run until they are reviewed in that tab. Without this rule, a script that was deleted because it was dangerous could run again from history.

### 7.5 Support for `pm.*`

| Group | Phase 1 | Notes |
|---|---|---|
| `pm.test`, `pm.expect`, `pm.info`, `pm.request`, `pm.response`, all variable scopes | Yes | Code of Postman |
| `pm.sendRequest`, `pm.cookies` | Yes | Carried out by the Engine, with the filtering of 7.3 |
| `pm.execution.skipRequest`, `location`, `setNextRequest` | Yes | `setNextRequest` only has an effect in the Runner |
| `require()` of built-in libraries | Yes | Code of Postman |
| `pm.visualizer` | Should have | Shown in the `web-host` window |
| `pm.vault`, `pm.iterationData` | Phase 2 | `pm.vault` gives the message "not supported yet" |
| `pm.require` of npm packages, `pm.execution.runRequest`, `pm.datasets`, `pm.message`, `pm.mock`, `pm.state` | No | Gives the message "not supported yet", not a `TypeError` (assumption, awaiting confirmation) |

**Differences from Postman:**

- `Intl` does not exist in QuickJS, and using it gives an ordinary error. Methods that use a locale still run, but without locale data: `Date.toLocaleString`, `toLocaleDateString`, `toLocaleTimeString`, `Number.toLocaleString`, `BigInt.toLocaleString`, and `String.localeCompare`. Their results can differ from Postman without an error, so each method gives one warning in the Console per script.
- The crate `ferrijs-intl` was tested in U1 and is **not used** (assumption, awaiting confirmation). Of 1,125 results, 1,039 are the same as in Node and 86 differ. For example, the default date of `id-ID` becomes `01/01/1970`, not `1/1/1970`. The crate also makes the program grow to 20.6 MB.
- `RegExp.$1` and streams (`ReadableStream`, `CompressionStream`) do not exist.
- `crypto.subtle` only supports: digest, HMAC, AES-CBC, AES-CTR with a 128-bit counter, AES-GCM with a 96-bit IV and a 128-bit tag, PBKDF2, HKDF, and RSASSA-PKCS1-v1_5. Its key formats are `raw`, `pkcs8`, and `spki`. Anything else is rejected with `NotSupportedError`. HMAC-SHA-256 (`importKey('raw')` followed by `sign`) is required, because it is the only one that was found in the survey.
- The wording of engine errors differs, for example "cannot read property 'x' of undefined", and "not a function" without the name of the function. A test that matches the text of an error can fail.
- `Date.toString` does not contain the name of the time zone. `Date.parse` accepts a zone offset without minutes such as `+07`, which gives `NaN` in Node. The last digit of some calculated results, for example `Math.tan(10)`, can differ.
- The U1 survey of 390 open collections, 240 of them with scripts: `Intl`, `RegExp.$1`, `pm.vault`, and Visualize with libraries from a CDN were not found. `crypto.subtle` and `pm.require` are each in only one repository. The old `postman.*` API is used by 66 collections, so it must work. `toLocale*` methods were found 1 time.
- Heavy computation (RSA in JavaScript, JSON of tens of MB) is slower. Measured in U1: an RSA-2048 signature in JavaScript 0.48 to 0.60 seconds; HMAC-SHA256 of 1 MB 0.32 to 0.33 seconds; `pm.response.json()` of 5 MB 60 to 62 ms. All of them are below the limits of the roadmap.

### 7.6 If it fails

QuickJS is regarded as not sufficient if the speed or compatibility tests in U1 still fail after repairs. **Result of U1: that condition is not met, so QuickJS stays in use.** On macOS, the speed tests passed except for the part with 50 MB of JSON (section 10). The compatibility tests passed for the unit tests of the sandbox and for the order of scripts; two differences became work items: the RestSharp snippet (M4) and the order of parallel `pm.sendRequest` (M5). `ferrijs-intl` was tested and is not used (section 7.5); the absence of `Intl` is no reason to change the engine, because `Intl` was not found in the survey of 240 collections with scripts. A failure of the **isolation** is not solved by changing the engine: scripts are not released on that system.

1. **QuickJS is not sufficient:** the engine is replaced by V8 (`v8` 158.1). The process, the messages and their tests stay. The cost: an application that is tens of MB larger, the `allow-jit` entitlement, and security updates on an irregular schedule.
2. **The Postman sandbox cannot be embedded at all:** include a dedicated Node for scripts. This changes the size and the security of the application, so it is brought to you first.

### 7.7 Tool mode

`script-host` also has a tool mode, with the same lock. Each tool uses a process of its own and never shares it with another tool or with scripts of the user:

- **Code snippets:** `postman-code-generators`, which we bundle and check with a hash. In U1, 5,202 of 5,202 snippets for 51 sample requests were the same as in Node. For 1,727 requests from the collections of the survey, 18,957 of 18,997 were the same and 40 differed: 36 are RestSharp snippets where the host or the port in the URL is a variable, and 4 differ only in the wording of an error. The RestSharp fix is part of M4, and the comparison over those 1,727 requests is kept as a test.
- **PAC files** for the proxy (section 11), which are treated as untrusted code. A PAC file only receives the scheme, the host and the port; path, query and login are dropped so that they do not leak through DNS lookups. This tool accepts one file and answers one question at a time. When the file asks for the address of a name, the process stops there and gives the name; the Engine looks it up, and then the file is run again from the start with that answer. So the locked process never opens the network.

  | Item | Limit |
  |---|---|
  | Size of the file | 1 MB |
  | Names looked up per question | 20, each 5 seconds; those without an answer count as unknown |
  | One question as a whole | 20 seconds |
  | Memory of the process | 64 MB |
  | An idle process | stopped after 30 seconds |

## 8. Variables

One module in `core` is used for the preview, the popover, code snippets, and sending. Its rules are rewritten from the Postman SDK and tested against it. The complete rules are in the [data model](data-model.md).

We add two warnings of our own: variables that are not found and circular references. Both are shown before sending but do not prevent it.

## 9. Auth and OAuth 2.0

All auth is written in Rust. The algorithms follow `postman-runtime` (Apache-2.0), so the names of parameters and the small details of behaviour are the same.

| Group | When |
|---|---|
| API Key, Basic, Bearer, JWT Bearer | Basic requests |
| OAuth 2.0 | Required in Phase 1 (FR-AUTH-03). Implicit, token refresh, and stored tokens are also done (FR-AUTH-04) |
| Digest, AWS Signature, OAuth 1.0a, NTLM, Hawk, ASAP, EdgeGrid | From imports, done (FR-AUTH-05). The results are compared with `postman-runtime` |

An imported request with an auth type that is not made yet is **not sent**, and the message names the cause. Sending it without auth would be misleading.

OAuth 2.0:

- Required grants: Authorization Code, Authorization Code + PKCE, Client Credentials, Password. Implicit is also supported, for old servers.
- The login uses the system browser and the callback address `http://127.0.0.1:{port}`. The port can be random or fixed, because some providers reject a random port.
- The callback address `oauth.pstmn.io` of Postman is not used. Login in a window of the application follows in Phase 2 (FR-AUTH-06), and will not use `web-host`, because a login page needs the network and navigation, which are exactly what is forbidden there.
- `state` is made automatically when it is empty, and is always checked. An answer with a wrong `state` is rejected, and the right answer is still waited for. The whole login takes at most 5 minutes.
- The callback address may only be `http` to `127.0.0.1`, `[::1]`, or `localhost`. Without a port, the Engine picks a free port. The listener only exists while the login is going on.
- Token requests use the same proxy, CA and client certificate as ordinary requests. They do not follow redirects and carry no cookies, so that the client secret is not sent to another place.
- A client without a secret is treated as a public client: `client_id` is sent in the body, without a Basic header.
- A request that uses OAuth 2.0 without a token is still sent, with a warning in the Console.
- **Implicit.** The token comes after the `#` sign, which the browser never sends to the callback address. Therefore our callback page contains one small script that sends that part through `POST` to the same address. The CSP of the page only allows that script. `POST` is only accepted for this grant, and `state` is still checked.
- **Token refresh.** A stored token that expires in less than 10 seconds is refreshed before the Pre-request script and before the request is sent, with a limit of 30 seconds. One token is only refreshed once at a time: other requests that use it wait for the same result, because many servers accept a refresh token only once. The Engine remembers the newest token until the Store has finished writing it.
- **If the refresh fails,** the request is still sent with the old token, because only the server knows whether that token is still accepted. The failure is shown in the Console and in a toast.
- A token without `refresh_token` or without `expires_in` is not refreshed automatically. The same goes for Client Credentials if the server does not give a refresh token.

## 10. Large responses

1. The default limit is 50 MB, counted after decompression. It can be changed per application.
2. A body of up to 1 MB is kept in memory. A larger one is written to a temporary folder with the permission `0600`, and deleted when the tab is closed, the response is cleared, the request is sent again, or the application is closed. What is left after a crash of the application is deleted when it opens.
3. **Beyond the limit:** the Engine stops reading and keeps what it has received. As long as the connection is still open, "Load more" and "Save full response" **continue the same response without sending again**. U4 proved this against a test server: more than 1,100 times stopping and continuing on 40 MB of data, without losing a single byte. If the server has already closed the connection, the text changes to "Send again", because that matters for POST.
4. When the limit is exceeded, the history and the cookies are already stored, but the Post-response script has not run yet. The script runs once after the body is complete, whether it is loaded or saved to a file. If the rest is never received, the script is not run. The connection is held until the tab is closed, the request is sent again, or 10 minutes have passed (assumption, awaiting confirmation). While it is held, the Engine reads 2 MB every 15 seconds so that the server does not close the connection. If the connection breaks earlier or the 10 minutes are over, the Engine sends `PausedClosed`, and the UI changes the button to "Send again".

   The Engine cannot see that the server has given up as long as there is data that has not been read. So continuing can still end with a truncated body, also before 10 minutes. Measured in U4 with a file of 200 MB that was held for 900 seconds without reading: Node, Python `http.server`, Go `net/http`, and WEBrick continued to the end; Apache 2.4.67 (Timeout 60) and Node with a limit of 30 seconds were cut off at about 13.6 MB, and that only became known when continuing. With small reads by the Engine during 300 seconds, all six servers were complete. nginx and Kestrel have not been measured yet.
5. The Console keeps at most the first 256 KB of each body.
6. How it is shown, by size (measured in U3; the numbers are unchanged):

| Size | Request body and scripts | Response |
|---|---|---|
| Up to 2 MB | Full editor | `BigTextView` |
| 2–10 MB | Editor without colouring | `BigTextView` |
| Above 10 MB | View only; content from a file | `BigTextView` |
| One line above 500,000 bytes | Cannot be typed in until it is beautified; Beautify, copy, find, undo, and replacing the selection still work. The explanation is shown above the editor | `BigTextView` |

Results of U3 for this table, in a real window at 120 Hz with the screen locked:

- **Editor, JSON of 2 MB with many lines:** the frame after one keystroke is finished in 9.4 to 10.6 ms.
- **Editor, JSON of 2 MB in one line: not reliable yet.** In the re-measurement there were 14 sessions: nine gave a p95 of 11.3 to 15.5 ms, and five gave 18.0 to 21.0 ms, above 16.7 ms. No keystroke was above 50 ms. The cause of the slow sessions is not known yet. Therefore the limit for text in one line was lowered to 500,000 bytes in M2. At that limit the p95 of one keystroke is 4.0 ms with wrap and 7.4 ms without wrap, but measured without a window.
- Memory rose from 162 MB to 346 MB while typing in JSON of 2 MB with many lines. The cause was found and fixed in M2: the colour cache kept data of every line above the cursor. In a test without a window, memory rose from 20 to 106 MB before, and now rises from 21 to 26 MB. In a real window it has not been measured again yet.
- The undo history is limited to 64 MB in total, and the newest step is always kept. Finding in the editor stops after 100 ms and marks the result as not complete.
- Lines above 5,000 bytes are not coloured in the editor.
- **`BigTextView`, 100 MB:** scrolls with a p95 of 8.7 to 9.3 ms. When a file of 100 MB with many lines is opened there are one or two slow frames (25.8 to 56.9 ms), and one session had one frame of 25.7 ms while scrolling. There is no pause above 100 ms. The "0 slow frames" of the first report did not occur again.
- JSON of 10 MB in one line is formatted in 23 ms on a worker thread; in a window 26 to 33 ms, and once 226 ms. The longest frame during that time is 9.7 ms.
- Other limits: copy at most 32 MiB, find at most 100,000 results, one regex match at most 64 KB long. Files are read in chunks at a given position, not with `mmap`.

**`BigTextView`** reads the body directly from memory or from the file, and only lays out the lines that are visible. The line index, formatting and finding are done by a worker thread. The raw text is shown first until the formatting is finished. Folding exists for JSON and XML that have been formatted. HTML is formatted without folding. If the chosen format does not fit the content, the text is shown as it is with an explanation above it. Very long lines are cut when they are drawn, not in their data.

**Memory after a tab is closed: not finished yet.** For a body that is read from a file, memory goes down again: 82 MB before opening, a peak of 160 MB, then 101 to 124 MB after closing. It does not return fully to the start. For a body of 3 to 4 MB that is kept in memory, opening and closing 60 times leaves 323 MB. The U3 report proposed calling `malloc_zone_pressure_relief` after a tab is closed. The re-measurement showed that this call gives back 0 MB, so that rule is **not** used.

The cause: macOS holds back freed blocks of 2 MB and more until the same size is asked for again. The rule since M2: no large text is collected in one block that keeps growing. A body above 1 MB is written to a file, text in memory is kept in chunks of 1 MB, and large results of formatting go to a file. In the HTTP engine alone, 60 bodies of 3 to 4 MB leave 4.5 MB. In the finished application it has not been measured yet. An XML body of 50 MB still leaves 188 MB, because XML and HTML are formatted from one block.

**Long values in fields and tables** (U2; assumption, awaiting confirmation). A value in one line above 16 KiB is shown cut off: the first 2 KiB plus a mark for the rest, and its content is changed through the editor. The reason: typing in a value of 100 KB takes about 14 ms per keystroke, and at 1 MB about 150 ms. A key-value table above roughly 1,000 rows only draws the rows that are visible. Names are shown in one line and cut at 1,024 bytes, and characters that reverse the direction of text are made visible.

Scripts receive the complete body (section 7.1) up to the body limit for scripts: **50 MB**, with 1 GB of script memory for a body above 20 MB (assumption, awaiting confirmation). The other option: memory stays 512 MB and the body limit is 25 MB. Above that limit, the Post-response script is not run and Test Results names the cause. Above 50 MB a memory warning appears.

Measured in U1. With 512 MB, a body of 50 MB can be parsed once in about 0.5 seconds, with a process peak of 637 MB. With the usual checks, which parse more than once, only 25 MB passed; 30 MB failed with "the script used too much memory". With 1 GB, 50 MB passed in about 1 second with a process peak of 1,096 MB. Above 50 MB the Postman sandbox itself empties `responseBody`, so Postman behaves the same.

## 11. Network

**Proxy.** HTTP, HTTPS, SOCKS4, and SOCKS5, with login by username and password and with a list of exceptions. NTLM or Kerberos login to a proxy is not in Phase 1.

| Source | How |
|---|---|
| System settings | The crate `proxy-watch` 0.4.0 behind an interface of our own (`SystemProxy`), read again for every request. The only thing ever read is "no proxy" (0.29 to 0.51 ms), because the test computer does not use a proxy **[TEST]**: a proxy or PAC that is really set in the system has never been read yet. The automatic tests use imitated settings. On Linux, the settings of GNOME and KDE are read, and both were tried with a proxy that is really set. A desktop with neither counts as having no proxy, apart from the environment variables. GNOME ends every program that reads its settings, and so this one, when the D-Bus of the session goes away |
| PAC file | Loaded directly without a proxy, at most 1 MB, and reused for 5 minutes. Run in the tool mode of `script-host` (section 7.7); its DNS lookups are answered by the Engine. The built-in function of macOS is not used, because it drops `HTTPS` and `SOCKS5` results, so that a request could be sent directly without a warning. On Linux `script-host` does not run yet, so a request that needs a PAC file is stopped with an error |
| Automatic detection (WPAD) | On Windows, where this option is on by default, Windows itself searches and runs the file that it finds (WinHTTP, at most 15 seconds). When there is none, the proxy that is set beside it counts, or the request goes out directly; the environment variables do not count while this option is on. WinHTTP does not understand `SOCKS5` results of such a file. This has never been tried in a network that has such a file. Elsewhere it is not supported yet; the request is stopped with an error that says so |
| Environment variables | Only if the user chooses them, and only if the system does not use a proxy |

- The proxy is chosen again for every redirect hop. In System mode, addresses of the computer itself (`localhost` and loopback addresses) are always direct, as in browsers (assumption, awaiting confirmation).
- With SOCKS4 and SOCKS5, the host name is looked up by the proxy, not by this computer (assumption, awaiting confirmation).
- If the proxy cannot be determined, sending is stopped with an error, not sent directly. A proxy that cannot be reached has an error of its own, so that it does not look like a dead target server.

**Certificates.** CAs that are installed in the operating system are trusted as well, plus a CA file that the user chooses. A CA file that cannot be read stops sending. Client certificates are matched per host and port, and are read from disk when sending. A host that is exactly the same goes before a pattern such as `*.example.com`, and one pair of host and port only has one certificate (assumption, awaiting confirmation). The certificate is chosen again at every redirect hop, so it is never sent to another host. If its file cannot be read, only the request to that host fails. Client certificates in the keychain are not supported.

**TLS limits.** SSLv3 no longer exists in OpenSSL 4. RC4 and 3DES are not turned on. TLS 1.0/1.1 and servers without secure renegotiation need settings that weaken the connection, so they are off by default and the error message names the cause. U4 showed that the two settings work and are separate from each other: "Allow TLS 1.0 and 1.1" and "Allow servers without secure renegotiation". Both are part of FR-REQ-08 and off by default. Both can be set in the Settings of the application and in the request; values from the collection and the folder are read as well. The error message names the setting that is needed. A server without secure renegotiation has only been tested with a server made by ourselves, not yet with a real old server. A client certificate that is requested through TLS 1.2 renegotiation works against a Node server; a real IIS has not been tried yet. A client certificate that the server only requests after the TLS 1.3 handshake is not supported. Old PFX files (RC2-40 and 3DES) with a non-ASCII passphrase can be opened.

**macOS** asks for permission when the application accesses the local network for the first time. If a request to a private address fails, the error message mentions this possibility. The error code when the permission is denied is not known yet: the test needs the permission dialog and a device on the local network, so it has not been run yet. Its steps are in the checklist of `docs/spike-results.md`.

## 12. Security

| Area | Rule |
|---|---|
| Scripts | Section 7.3 |
| HTML Preview | JavaScript off, plus the layers that are written below this table |
| Visualize | The same, but JavaScript on. `web-host` provides `pm.getData` in the page, with the data from `script-host` |
| Markdown in Docs | Drawn by iced (`ui-kit/src/markdown.rs`), not HTML. HTML inside it is shown as text, HTML comments are dropped. Images are never loaded, only linked (NFR-06). At most 200,000 bytes, 2,000 blocks and 12 levels are read; the rest is replaced by an explanation |
| External links | Opened in the system browser after their scheme is checked (`http`, `https`, `mailto`) |
| Files | Only the working folder and files that are recorded in `file_grant`, after their real location is checked. The data folder of the application is always refused, even if the user chooses its parent folder. The only exception is the default working folder inside it. A location from an imported file outside the working folder asks the user to choose the file again |
| Response images | The size in pixels is limited before the image is opened. SVG is **not** drawn with the `svg` widget of iced, because that widget opens local files that the SVG refers to. We use `resvg` on a worker thread with a reference reader of our own that only accepts `data:`, plus limits of size and time |
| Dependencies | Versions are pinned in `Cargo.lock`. `cargo-deny` checks vulnerabilities, licences, and the origin of crates in CI. The files of the Postman sandbox are checked with a hash |

**HTML window.** The content of the window is regarded as dangerous. Its containment is in layers, and U6 measured each layer on its own:

| Layer | What it holds back | What gets through with only this layer |
|---|---|---|
| `web-host` locks itself with `sandbox_init` | Files, network, other programs, the arguments of other programs, keychain, shared memory. The network process of WebKit is held back as well | UDP packets through WebRTC and 2 DNS lookups |
| WebKit content rule list: all addresses are blocked except our page, `data:`, and `blob:` | All requests, including DNS lookups from `preconnect` | 4 empty TCP connections |
| CSP, sent as a header, not inserted into the HTML | All sources from outside | `location` and `preconnect` |
| All navigation is refused except for the first page | Links, forms, `meta refresh`, `location`, new windows | Almost everything else |
| Lockdown Mode | WebRTC, WebGL, and JIT. Removing `RTCPeerConnection` with a script alone can be bypassed from `javascript:` and `blob:` iframes | — |

With all layers, the test server did not receive a single connection, UDP packet, or DNS lookup. Without any of them, 41 attempts reached it. The test pages are now automatic tests in `bins/web-host/tests`.

**Start order.** AppKit is started, the content rules are compiled (WebKit writes one temporary file, which is deleted at once), the lock is applied, the first message is read, and the lock is proven with 11 attempts. Only after that is HTML accepted. If AppKit is started after the lock, the process dies. The application checks the lock once more from outside, the same as for `script-host`.

**Rules that are not enough on their own.** The profile of `web-host` starts from "allow everything", because AppKit and WebKit use too many system services. In such a profile macOS only refuses reading the arguments of other programs if `process-info*` and `sysctl-read` are both closed, and only refuses System V shared memory if `ipc-sysv*` and its system calls are both closed. Both gaps were found by the proof at program start, not by reading the profile.

**What is still open in the `web-host` process:** the clipboard and the service that opens applications stay reachable, because AppKit needs them. Reaching them takes two breakouts: out of the page process of WebKit, which Apple itself locks, and then a takeover of `web-host`.

**Pages that never stop.** Each page gets a new WebKit process. WebKit does not stop the process of a page whose script does not end as long as `web-host` lives. Therefore the old page is asked first before it is replaced; if it does not answer within 1 second, the application replaces the whole `web-host` process, and the new window appears in the same place.

`web-host` runs as an accessory application, so there is no second Dock icon. The storage of the WebView is temporary. The App Sandbox is not used, so no folder is made in `~/Library/Containers`.

CSP of the `web-host` page:

```text
default-src 'none'; img-src data: blob:; media-src data: blob:; font-src data:;
style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'
```

Visualize adds `script-src 'unsafe-inline'`. As a result of this policy, images and CSS from the internet are not shown in Preview, and Visualize cannot load libraries from a CDN. A template that loads Chart.js or D3 through `<script src>` does not show its chart, and the banner above the page names the libraries that were not loaded. This is intended. The HTML and the data for `pm.getData` are at most 20 MB each.

### Secrets

1. One random 256-bit key is stored directly in the keychain, in an entry that is named after the id of the key. `keys.json` in the data folder only contains that id and a check value. If `keys.json` is missing, the id is read from the `key_id` of the newest `secret` row, and the file is then written again.
2. The Store encrypts each secret with AES-256-GCM. The key id and the row id are bound to it as well, so content that is moved to another row cannot be opened.
3. When it opens, there are three possibilities:

| State | Action |
|---|---|
| `keys.json` does not exist yet **and** the `secret` table is empty | A new key and id are made. The key of another data folder, for example of a development build, is neither used nor changed |
| The keychain refuses or does not answer, for example because the user presses Deny | **Locked.** A banner with the "Retry" button |
| The keychain answers "not found" although `keys.json` or content in `secret` exists, for example because the data folder was moved to another Mac; or the key does not match the check value | **Key lost.** A banner with "Retry" and "Reset secrets". After confirmation, a new key is made and the old values are marked "can't be read, enter it again". Cookies and OAuth tokens cannot be typed again, so both are deleted, and the confirmation dialog says so |

4. While locked or lost, the application stays open. Requests that need stored secrets, including matching cookies, are stopped with an error of their own. New secrets are only kept in memory, with a warning.
5. An old key is not deleted as long as there is a copy of the database that uses it.
6. On Linux without a keychain service, the user is told and secrets are only kept in memory.
7. Calls to the keychain run on a thread of their own, not on the UI thread or the `storage` thread, because a macOS dialog can hold them up.
8. A damaged `keys.json` is treated as missing. Old keys whose id is still used by `secret` rows are loaded as well.
9. The code `-25293` from the keychain can mean two things: the keychain is locked, or the entry was made by another build. Both lead to the state **Locked**.
10. **Without an Apple Developer ID, every update of the application is expected to bring up the keychain dialog.** macOS regards a build with an ad hoc signature as a different program after it is rebuilt: in U5, with dialogs turned off, the second build got `-25293` when reading. A self-made certificate does not avoid this. The dialog itself (Deny, Always Allow) has never been tried yet, and this rebuild test was not repeated in the re-measurement. It is also not tested yet that a Developer ID avoids it. The question of the Developer ID is left to you ([PRD section 10](prd.md)).

The UI only holds markers for secrets. The real value is requested from the Store when the user presses the eye icon. Text that has been shown in an iced field cannot be erased from memory by us.

What counts as a secret is explained in the [data model](data-model.md).

## 13. Errors and logs

- The type of an error comes from the step that failed: DNS, refused, disconnected, certificate, TLS, proxy, timeout, invalid response, too large. For private addresses on macOS there is an additional hint about the local network permission **[TEST]**: its error code has never been seen yet (section 11).
- The Console keeps at most 5,000 entries **and 100 MB**, only in memory; the oldest are dropped first. One script log entry is cut at 64 KB. This is a limit of the display. The limits on the pipe from `script-host`, per send, are in section 5.2.
- What is masked in the Console follows the rules in [data model section 5](data-model.md).
- The application log is written to a local file without URLs, headers, bodies, or variable values. The data types of requests have no debug output that contains their values.
- A `panic` in the Engine or the Store becomes an error and does not end the application. Its report is written locally without the content of requests.
- If the application dies twice in a row while restoring tabs, the tabs are not opened automatically the next time it opens. Their drafts still exist and can be opened from the list of tabs. How it works (M1): the internal settings row `session.restoreAttempts` counts the starts that never got to report `session_restored`. After 2 such starts, the next start holds back all tabs as closed tabs together with their drafts. `session_restored` is reported after the restored page has really been laid out, or at a normal Quit, so closing the application right after opening it does not count as a failure.

**Closing the application on macOS.** The application does not ask when it is closed, because all drafts are restored (FR-APP-04). The exception: if the last draft could not be written, Quit asks first. Only the last keystrokes need care: `⌘Q`, Quit from the Dock, and logout end an iced application directly without notice. Therefore we make the Quit menu ourselves and write the drafts first, and the ways through the Dock and logout are intercepted with `applicationShouldTerminate:` **[TEST]**.

The design that works in U2 and M1: that method is added to the delegate class of winit, it answers "later", the drafts are written, and then the answer is sent through `CFRunLoop`. The red button of the window also loses the last keystrokes, so `exit_on_close_request` is turned off and that button uses the same flow. If a Quit from the application and a Quit from macOS arrive at the same time, both are answered. A draft that cannot be written cancels the Quit, and logout as well. Quit also takes a name that is still being typed in the sidebar, and writes again (at most 10 times) if there is new content after the last write. After a Quit from the system, the process ends inside AppKit and `run()` does not return, so everything must be on disk before the answer.

Evidence and its limits: through the menu, the Dock, and logout, the last letter was saved 12 of 12 times each; without the interception only `ab` of `abc` was saved. But the Dock and logout in that test were **imitated** by sending the Quit event to our own process. A real Quit from the Dock and a real logout have not been tried yet; that is why the [TEST] mark is still there. For the red button, the original test lost the last letter in 27 of 56 runs because the order of the test was wrong; with a natural order, 25 of 25 and 25 of 25 were saved. In the code of M1 the order of that test is corrected, and four full runs in a row passed.

If the interception fails, what is lost is still at most 2 seconds (NFR-04): a draft is written 500 ms after the last keystroke, or 1 second after the first change that is not saved yet.

## 14. Testing

| Layer | Scope | Tools |
|---|---|---|
| Unit | v2.1 codec, resolver, cURL, proxy, variable changes, models of lists and dragging | `cargo test`, `proptest` |
| Wire | Bytes that are sent and received: headers, encoding, redirects, bodies, TLS, mTLS, proxy, SSE | Local server in `testkit` |
| Comparison | The same collection in our application and in `postman-runtime` 7.57.0 | JSON recordings; making them again needs Node and is done by hand |
| Sandbox | The unit tests of `postman-sandbox` run against `script-host` | `tools/script-tests/sandbox-tests.mjs`, run by hand |
| Random input | Parsers of HTTP, JSON, `script-host` messages | `cargo-fuzz` |
| Round trip of data | Import and then export of all sample files | `cargo test` |
| Security | A script tries files, the network, and processes; a script sets a file location; an SVG refers to a local file; the entitlements of `script-host` are removed on purpose; an imported file attaches the database, brings a `proxy`, or contains variables that multiply; Preview and Visualize try to get out to the network | Signed build, on each operating system |
| UI | Messages and state without a window, then some screens and the widget gallery | `cargo test`, `iced_test` |
| Release package | Installed, opened, creates a database, sends one request, runs one script | By hand. CI packs it, checks the signature on macOS and the lock on macOS and Windows, and on Windows also installs, opens, updates and removes it |

`iced_test` 0.14 cannot send `⌘` or `Ctrl`, so the mapping of shortcuts is made as an ordinary function and tested separately. For image tests, `ICED_TEST_BACKEND` is always set, because without it the result depends on the GPU of the computer. The contrast of every pair of tokens in [UI specification section 12](ui-spec.md) is computed by one unit test; the lowest text contrast that was measured is 5.02. The catalogue of the widget gallery is an image test: its reference images are stored per renderer in `crates/gallery/tests/snapshots`, and are made again with `UPDATE_SNAPSHOTS=1` on both renderers.

## 15. Packages and distribution

- **Phase 1:** a `.dmg` for Apple Silicon and one for Intel, made with `tools/package/package.sh`; a `.deb` and a `.tar.gz` for Linux x64, made with `tools/package/linux.sh`; and an installer and a `.zip` for Windows x64, made with `tools/package/windows.ps1`. The ones for Linux only hold the main application, and the ones for Windows also `script-host.exe`. Updates are installed by hand, in line with NFR-06. The finished application on Apple Silicon: `.app` 49 MB and `.dmg` 17 MB. The lowest macOS version written in the package is 13.0; the application was only opened on macOS 27, and packed and checked in CI on macOS 26.
- `script-host` and `web-host` are stored inside the main application and are signed first, from the inside out, without `--deep`. After the package is finished, `script-host` is run from inside the package and must pass the proof of the lock. `codesign --verify` alone is not enough, because it still passes even when the entitlements are gone.
- **The installer for Windows** is made with Inno Setup from `tools/package/windows.iss`. It installs into `%LOCALAPPDATA%\Programs` for one user, so Windows does not ask for an administrator. While the application is open it holds a mutex with its identifier, and the installer and the uninstaller refuse to go on until the user has closed it; they never close it themselves. Neither touches the data folder. `tools/package/check-setup.ps1` proves this in CI, and also that `script-host` locks itself in the folder where it is installed.
- Development builds need no additional signing step for the two helper programs. It is enough that both are in the same folder as the application: `cargo build -p script-host -p web-host`. The App Sandbox, if it is ever used as a fallback, is different: its helpers must be wrapped as an `.app` during development too, because in U1 a signed program without a wrapper died when it was run from below `~/Documents`.
- The `probes` feature of `web-host` makes windows that are not shown and is only for tests. A release build with that feature fails to compile. After running its tests, build `web-host` once more without that feature before using the application from the same folder.
- `package.sh` checks its package twice with `tools/package/check-bundle.sh`: before it is packed and inside the finished `.dmg`. What is checked: the signature of each part, the hardened runtime, the absence of additional entitlements, the content of `Info.plist`, and the proof of the lock of `script-host` and `web-host` from inside that package. A package that is signed again with `--deep` and a package with one changed byte are rejected. A package is also rejected if its program contains folder paths of the computer that built it.
- Numbers from the U5 test package, for comparison (a minimal iced window, not the finished application): `.app` 7,972 KB, `.dmg` about 2.97 MB, first opening after signing 1.1 to 1.3 seconds, later openings 130 to 191 ms, memory 115 to 123 MB with wgpu and 28 MB with tiny-skia. That `.dmg` has never been opened on another Mac. Opening after a restart of the computer and opening from Finder have not been measured yet.
- For colleagues, the application is signed with a Developer ID and notarised.
- `Info.plist` contains `NSLocalNetworkUsageDescription`.
- Since 27 December 2026, CI checks and packs macOS, Linux and Windows (`.github/workflows/`). A tag `v<version>` makes a draft release with all packages; somebody has to publish it. Both come without the HTML window, and the one for Linux also without scripts, code snippets and PAC files.
- Every release includes the list of licences (NFR-08). The list is made by `node tools/licenses/licenses.mjs` into `crates/app/assets/licenses.json` and is shown in Settings, on the About page. It contains the crates from `Cargo.lock`, the embedded JavaScript, fonts, icons, C libraries, and code that was ported from JavaScript. The script is run again every time `Cargo.lock` changes; one test fails if the list is behind. For crates that offer a choice of licence, MIT is used if it is available (assumption, awaiting confirmation).
- Code from GPL or AGPL projects is neither copied nor translated. This includes two similar iced applications, Halloy and sanchaar.

## 16. Decisions and alternatives

| Decision | Rejected alternative | Reason |
|---|---|---|
| Rust + iced | Electron | Your decision. Advantage: light, no browser engine, body and cancelling completely in our hands. Disadvantage: the HTTP engine, auth, the order of scripts, and many widgets are made by ourselves |
| iced 0.14.0 | Development version; `libcosmic` | Section 4.1. `libcosmic` has the MPL-2.0 licence and puts Linux first |
| Postman sandbox in QuickJS | Writing `pm.*` ourselves | Compatibility with old collections is the main reason to make this application |
| `script-host` locks itself with `sandbox_init` | Plain App Sandbox | The plain App Sandbox still allows opening other applications, `/usr/bin/security`, and the clipboard (U1). Disadvantage: the function is marked as deprecated by Apple, so a fallback is prepared. Assumption, awaiting confirmation |
| `web-host` locks itself with `sandbox_init`, without `wry` | App Sandbox; `wry` and `tao` | Tested in U6: 0 connections. The App Sandbox leaves a folder behind that cannot be deleted and may require the network permission. Disadvantage: macOS only; other systems need a window of their own. Assumption, awaiting confirmation |
| QuickJS | V8, boa | V8 is large and needs JIT. boa has no memory limit and cannot be stopped from outside |
| Locale methods in scripts run without locale data, with a warning | `ferrijs-intl` | 86 of its 1,125 results differ from Node, and the program grows to 20.6 MB (U1). Assumption, awaiting confirmation |
| `TextField` of our own | A derivative of `text_input` of iced | The calculation of the cursor position in iced is wrong for right-to-left text, and IME text that is still being composed can make iced 0.14 stop with a `panic` (U2) |
| Lock on the data folder with `File::try_lock` | `fs4` | Already in the standard library since Rust 1.89 |
| HTTP/1.1 codec of our own | `reqwest`, `hyper`, `libcurl` | Section 6.2 |
| OpenSSL | `rustls` | `rustls` does not support TLS 1.0/1.1, old ciphers, and renegotiation. The cost: we must release security fixes of OpenSSL ourselves |
| Preview in a separate window | WebView inside the panel | The system WebView always covers the menus and dialogs of iced, and does not run on Linux Wayland. Drawing HTML inside iced is also possible, but without scripts and less accurate |
| JSON tree of our own | `serde_json` | `serde_json` changes how numbers are written, drops duplicate keys, and rejects some texts that Postman accepts |
| One SQLite thread | `sqlx` | One writer and short queries do not need an async connection pool |

## 17. Main sources

- [iced 0.14.0](https://github.com/iced-rs/iced/tree/0.14.0), [development version](https://github.com/iced-rs/iced/compare/0.14.0...master), [iced-code-editor](https://github.com/LuDog71FR/iced-code-editor), [sweeten](https://github.com/airstrike/sweeten), [clipping of rounded corners in iced](https://github.com/iced-rs/iced/issues/2093)
- [postman-sandbox 6.9.0](https://github.com/postmanlabs/postman-sandbox/tree/v6.9.0), [uvm 4.0.2](https://github.com/postmanlabs/uvm/tree/v4.0.2), [postman-runtime 7.57.0](https://github.com/postmanlabs/postman-runtime/tree/v7.57.0)
- [rquickjs](https://github.com/DelSkayn/rquickjs), [RUSTSEC-2026-0709](https://rustsec.org/advisories/RUSTSEC-2026-0709.html), [quickjs-ng and Intl](https://github.com/quickjs-ng/quickjs/blob/master/docs/docs/es_features.md)
- [HeaderMap does not guarantee order](https://docs.rs/http/1.6.0/http/header/struct.HeaderMap.html), [rustls features](https://docs.rs/crate/rustls/0.23.49/source/src/manual/features.rs)
- [Closing a winit application on macOS](https://github.com/rust-windowing/winit/issues/4925), [App Sandbox for helper programs](https://developer.apple.com/documentation/xcode/embedding-a-helper-tool-in-a-sandboxed-app), [local network permission](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy)
- [RFC 8252: OAuth for native apps](https://www.rfc-editor.org/rfc/rfc8252)
