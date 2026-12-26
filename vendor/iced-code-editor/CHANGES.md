# Changes to iced-code-editor 0.8.0

This folder is the source of the crate `iced-code-editor` 0.8.0 with the
changes listed here. Only `crates/editor` depends on it.

## Where it comes from

- Crate: `iced-code-editor` 0.8.0 from crates.io. SHA-256 of the downloaded
  `.crate` file, the same as in the crates.io index:
  `c99fd6fbd6a33e0c7d261a51ab76cdc0ab6604f4253a72a06ec258562134832e`.
- Repository: <https://github.com/LuDog71FR/iced-code-editor>.
- Licence: MIT. The package on crates.io has no licence file, so `LICENSE` is
  the file of the repository at commit
  `0e01c21c812da22617b144624280432280ac8a94`, unchanged.
- `Cargo.toml`, `Cargo.toml.orig`, `Cargo.lock`, `README.md`, `benches`,
  `locales` and `tests` are as published.

The six patch files hold every change. Applying them in this order to the
published source gives this folder:

    patch -p0 < spike-0.8.0.patch
    patch -p1 < host-search.patch
    patch -p1 < exact-text-and-limits.patch
    patch -p1 < empty-clipboard.patch
    patch -p1 < host-boxes.patch
    patch -p1 < wrap-width.patch

## 1. Changes from the text spike (`spike-0.8.0.patch`, 21 files)

Long lines. Typing in a line of megabytes took 70 ms a frame.

- `src/buffer/text_utils.rs`: characters are counted in blocks, and
  `LineIndex` remembers the count before each block of a long line.
- `src/canvas_editor/caches.rs`, `src/canvas_editor/mod.rs`: the indexes of
  the long lines on screen are kept for one revision of the text.
- `src/canvas_editor/render/text.rs`, `src/canvas_editor/render/canvas.rs`:
  an unwrapped long line is drawn only where it is visible; what lies before
  a visual line is skipped and not measured.
- `src/canvas_editor/virtual_text.rs`, `src/canvas_editor/features/bracket_match.rs`:
  no count and no bracket scan over a whole long line on every redraw.
- `src/canvas_editor/metrics.rs`: lines above 5,000 bytes (`LONG_LINE`) are
  not highlighted; character widths without a table lookup.

Highlighting.

- `src/canvas_editor/metrics.rs`, `src/canvas_editor/render/highlighting.rs`:
  catching up with highlighting takes at most 4 ms of a frame
  (`HIGHLIGHT_TIME_PER_FRAME`).
- `src/canvas_editor/editing/command/mod.rs`, `composite.rs`, `edit.rs`,
  `src/canvas_editor/editing/history.rs`,
  `src/canvas_editor/input/update/history_ops.rs`: a command knows the first
  line it changes, so undo and redo keep the colours of the lines before it
  instead of dropping all of them.
- `src/theme.rs`, `src/canvas_editor/render/token_colors.rs`: `TokenColors`
  has `keyword` (keywords and operators that read as words) and `other`
  (everything that no other field colours).

`{{variable}}` placeholders.

- `src/canvas_editor/placeholders.rs` (new), `src/canvas_editor/mod.rs`,
  `src/canvas_editor/render/highlighting.rs`, `src/lib.rs`: the host gives a
  function that chooses text and background colour for each `{{name}}`
  (`PlaceholderStyle`, `PlaceholderStyleFn`, `set_placeholder_styles`).

For a host with several editors.

- `src/canvas_editor/input/update/clipboard.rs`: pasting over a selection is
  one undo step.
- `src/canvas_editor/mod.rs`: `revision()`, a number that changes with every
  edit, undo and redo.
- `src/canvas_editor/focus.rs`: `has_keyboard_focus()`.
- `src/canvas_editor/metrics.rs`: `scroll_positions()`, so that an editor
  shown in the place of another one gets its own scroll position back.

- `LICENSE`: added, see above.

## 2. Search with the controls of the host (`host-search.patch`, 3 files)

The application has its own find bar, so the editor searches without opening
its dialog.

- `src/canvas_editor/mod.rs`: field `host_search`.
- `src/canvas_editor/features/search/mod.rs`: matches are also drawn while
  `host_search` is on.
- `src/canvas_editor/features/search/update.rs`: `host_search`,
  `host_search_step`, `end_host_search` and `search_summary`.

## 3. Exact text, and limits for large texts (`exact-text-and-limits.patch`, 16 files)

The text of a request must leave the editor as it came in.

- `src/buffer/mod.rs`: `to_string` gives back exactly what `new` was given. A
  text is CRLF only when every line break is; otherwise each `\r` stays in its
  line. A line break at the end opens an empty last line that can be seen and
  deleted, instead of a hidden flag.
- `src/canvas_editor/lsp/sync.rs`: follows from that.
- `src/canvas_editor/editing/clipboard.rs`: every kind of line break in pasted
  text becomes a new line.
- `src/canvas_editor/editing/command/edit.rs`: comments of two tests.

Search in a long line.

- `src/canvas_editor/render/overlays.rs`, `src/canvas_editor/render/text.rs`,
  `src/canvas_editor/features/search/mod.rs`: only matches on screen are
  measured and drawn. A 490 KB line with 10,000 matches took 8.4 s a frame
  without wrapping, now 4 ms. `matches_between` replaces
  `get_visible_match_range`. `MAX_MATCHES` also holds inside one line.
- `src/canvas_editor/features/search/pattern.rs`,
  `src/canvas_editor/features/search/update.rs`: positions are counted from
  the match before; a search with an expression stops after 100 ms
  (`search_is_partial`); very large expressions are refused.

Memory.

- `src/canvas_editor/caches.rs`, `src/canvas_editor/render/highlighting.rs`:
  equal parser states are stored once, and only the last 4,096 lines keep
  their coloured parts. Other lines are coloured again from the state before
  them. In a text of 88,290 lines the cache took about 84 MB, now 4 MB. The
  minimap, which this project does not use, shows lines without colours when
  their parts were dropped.
- `src/canvas_editor/editing/history.rs`,
  `src/canvas_editor/editing/command/{mod,edit,composite,comment}.rs`: the
  steps to undo take at most 64 MB together. The newest one always stays.

For the host.

- `src/canvas_editor/mod.rs`: `content_sizes()` and `line_bytes()`, sizes
  without a copy of the text.

## 4. Pasting nothing (`empty-clipboard.patch`, 1 file)

- `src/canvas_editor/input/update/clipboard.rs`: an empty text in
  `Message::Paste` means "ask the clipboard". When the clipboard held an empty
  text, the editor asked again and again and never ended. Now it stops.

## 5. Boxes of the host next to the text (`host-boxes.patch`, 3 files)

The application shows the value of a variable next to its name.

- `src/canvas_editor/host_boxes.rs`, `src/canvas_editor/mod.rs`: `line`,
  `character_at`, `bounds_of` and `select`: the character under the mouse,
  where a part of a line is on the screen, and selecting that part.
- `src/canvas_editor/render/view.rs`: without entries there is no context
  menu. The empty one opened after a right click all the same, and took the
  next click.

## 6. Wrapped text beside the scrollbar (`wrap-width.patch`, 1 file)

- `src/canvas_editor/render/wrapping.rs`: text wraps before the scrollbar.
  The width did not count the 5 px between the gutter and the text, so the last
  character was cut off, and the scrollbar covered the one before it.

## 7. Features of iced (`Cargo.toml`)

- `highlighter` is gone: the crate has its own highlighter and never used it.
  It brought a second set of syntax definitions into the program.
- `markdown` is only there with `lsp-process`, the only part that uses it.

## Tests

The tests of the crate keep the focus in a global, so they must run one at a
time: `cargo test -- --test-threads=1` in this folder. With the
patches and the default features, 818 unit tests, 16 integration tests and
262 doc tests pass. The feature `lsp-process`, which starts language servers, is not used
and was not tested.
