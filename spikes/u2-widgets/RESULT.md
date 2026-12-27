# Results of spike U2, widget part

Tested on 24 December 2026 on macOS 27, Apple M5, Rust 1.100.0, iced 0.14.0. Other spikes ran at the same time (load about 14 on 10 cores), so all timings are provisional.

**Conclusion:** all requested widgets in architecture 4.2 can be made in iced 0.14.0 with the look of candidate C. None of the fallbacks in the roadmap is needed. What is not proven yet is what needs a person: typing with a real IME, a trackpad, and resizing a real window.

## Criteria

| Criterion | Result | Evidence |
|---|---|---|
| Panel: content does not cover the corners while scrolling | Passed | 752,640 edge pixels did not change during 60 scroll steps, per theme and per renderer |
| The 8 px gap can be dragged | Passed with a simulated mouse | The limits of 220 and 480 px are respected, a double click restores the initial size |
| Right panel pushes or covers without flicker | Partial | Without a window: exactly 2 switches, 1 pass per frame, state intact. In the real window only the width of the layout was changed, not the window |
| `Tab`, `F6`, dialog | Passed | 60 stops in order and in reverse, 8 areas, the dialog traps `Tab` and then gives the focus back |
| Focus ring on the primary button and on adjoining rows | Passed | Pixels checked in both themes |
| `VarInput`: colours, popover, undo | Passed | The popover anchor is off by at most 1 px |
| Chinese and Japanese in `VarInput` | Passed with simulated IME events | Pinyin, Japanese, cancel, and broken ranges. A real IME is not tested yet. The code editor is tested in another spike |
| Switching tabs: cursor and undo stay with their tab | Passed | Also while dragging a selection and while there is unfinished IME text |
| Mixed text, release build | Passed on macOS | Chinese, Arabic and emoji: 0 missing glyphs, no crash. Windows and Linux not tested yet |
| Sidebar with 2,000 rows | Passed | Computation per frame p95 0.46 ms. In the real window p95 8.5 ms between frames, longest 8.7 ms |
| Table with 100 rows | Passed | Typing: computation p95 1.09 ms, in the real window p95 8.5 ms between frames. Scrolling: p95 0.52 ms, only measured without a window |
| Automatic contrast | Passed | Lowest text 5.02:1 (`text-muted` on `hover-ground`, light theme) |

Automated tests: 85 passed and 0 failed on both `tiny-skia` and `wgpu`. One click test for Arabic and Hebrew text was added afterwards, and the 54 `ui-kit` library tests passed in the release build.

The real window was driven by application messages, not by mouse or keyboard, and was run before the Edit menu commands were added. Of 600 frames only one took more than 17.7 ms, during warm-up (27.2 ms). The time from a key press until it shows on the screen was not measured.

## Findings

1. **The text field is our own, not derived from `text_input`.** Contents, cursor and undo belong to the application state. The widget only keeps the focus and is cleared when its owner changes.
2. **IME text is drawn by us.** iced cuts that text without checking letter boundaries and can crash. We send `preedit: None` to iced.
3. **iced's cursor position is wrong for Arabic text.** `grapheme_position` counts from left to right. It has been replaced by our own calculation. The arrow keys still follow the order of the letters, so in Arabic text their direction is reversed on the screen.
4. **Very long single-line values are slow.** Per keystroke: 10 KB 1.1 ms, 100 KB 14 ms, 1 MB 152 ms. A limit is needed.
5. **A table with 1,000 rows** is still at p95 7.8 ms, but once took 34 ms. Above that, only the visible rows should be drawn.
6. **A 140 px tab is too narrow for long methods.** `PROPFIND` leaves only one letter of the title in the active tab.
7. **The Edit menu commands** (`⌘C`, `⌘Z` and others) have the function `edit_focused`. The simulated test runs each command once. The real macOS menu is not connected yet.
8. **iced's built-in scroll thumb can shrink to 2 px.** Long lists use their own thumb.
9. **Fallback fonts do not need to be included on macOS.** ❤️ and ⚠️ appear in one colour, because the main font has its own shapes for them.

## Not made yet

Drag and drop for table rows and tabs (so far only `⌥↑` and `⌥↓` for rows), and a menu for pills that do not fit.

## Files

- `ui-kit/`: a crate that can be moved. `gallery/`: examples and tests. `out/`: pictures and numbers.
- Tests: `ICED_TEST_BACKEND=wgpu cargo test --workspace`. Pictures: `cargo run -p gallery --bin render`. Timings: `cargo run --release -p gallery --bin bench`.
