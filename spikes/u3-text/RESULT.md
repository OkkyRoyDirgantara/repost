# U3 — Results of the large text and code editor tests

Tested on macOS 27, Apple M5, 120 Hz display, iced 0.14.0. Other spikes ran at the same time, so the timings are provisional. Code was rewritten when a test found a problem; the numbers below are the latest numbers.

"Smooth" means 95% of frames below 16.7 ms, no pause above 100 ms, and typing shows within 50 ms.

## Pass criteria

| Criterion | Result | Numbers |
|---|---|---|
| 100 MB JSON (4.6 million lines): scrolling | **Passed** | Real window: no frame above 16.7 ms while opening, scrolling, jumping at random and searching. Longest 16.6 ms |
| 100 MB in one line: scrolling | **Passed** | The same, longest 16.6 ms. The first text shows within 1 frame; the index is finished after 231 ms in the background |
| Searching in 100 MB | **Passed** | 1.6–119 ms, including regex. The first result is usually below 1 ms |
| Copying from 100 MB | **Passed** | 30 MB in 4.9 ms, the contents are exactly the same. Limit for one copy 32 MB. The real clipboard has not been tried yet |
| Memory goes down after the tab is closed | **Passed, with a condition** | 78 MB before opening, at most 154 MB, 93–118 MB after closing. Flat at 137–141 MB while opening and closing 36 times in a row. The condition is in finding 1 |
| 10 MB JSON in one line is pretty-printed | **Passed** | 23 ms in the background (700 thousand lines). No frame above 16.7 ms |
| Typing in 2 MB JSON | **Passed after patching** | Real window: longest frame 12.2 ms, both with many lines and with one line. Without the patch, 2 MB in one line needs about 700 ms per letter (measured without a window) |

## Other editor checks

| What is tested | Result | Note |
|---|---|---|
| Replace all contents = one undo step | **Passed** | 2 MB: 40 ms, undo 15 ms |
| Colours of `{{variable}}` | **Passed** | Found, not found, circular, and the selected part; light and dark |
| Two separate editors | **Passed** | Text, undo, focus and scroll position, also when switching tabs |
| Built-in shortcuts switched off | **Passed** | ⌘S, ⌘F, ⌘G, ⌘D, ⌘K, ⌘Enter, F6 and others are passed on to the application and type nothing |
| Changing the contents from code, read-only | **Passed** | |
| IME | **Partial** | Passed with synthetic events. Really typing Chinese or Japanese has not been tried yet |
| Fallback: iced's `text_editor` with our own undo | **Runs, limited** | Smooth up to 5 MB if the lines are short, but only about 20 KB for one long line. No line numbers and no folding |

Automated tests: 64 tests of our own code and 1,083 tests of the editor passed. One of the editor's own tests failed once when run in parallel, because its focus is stored globally. That is why its tests are run one by one.

## Findings

1. **macOS holds on to memory that has been freed.** Opening and closing a 3–4 MB body in memory 60 times raises the memory to 323 MB, although there is no leak. One call to `malloc_zone_pressure_relief` after closing keeps it at 5–6 MB and takes almost no time. This call needs `unsafe`, so its place is in the macOS bridge.
2. **`iced-code-editor` 0.8.0 is not usable without a patch.** 21 files are changed, including LICENSE (`patches/iced-code-editor-0.8.0.patch`): long lines, a time limit for highlighting per frame, undo that does not clear all colours, paste as one step, colours of keywords, `{{variable}}`, and scroll position.
3. **The package on crates.io does not include a licence file.** Its licence is MIT according to the package and its repo. The LICENSE file from GitHub has been included and must stay with it.
4. **Lines above 5,000 bytes are not coloured in the editor.** `BigTextView` still colours them.
5. **mmap is not needed.** Reading 50 lines from the file takes only 14 microseconds, so `unsafe` is not needed.
6. **100 MB of mixed writing systems with line wrapping** is heavier: 95% of frames below 15.4 ms, but the longest is 32 ms (measured without a window).
7. **Measuring without a window was misleading for a while.** The test in a real window found a pause of 68 ms per letter that was not visible before. The cause has been fixed, and so has the measuring tool.

## Not tested yet

- Real trackpad, IME, clipboard and non-US keyboard. This needs a person at the computer.
- Windows and Linux.
- XML folding. Only JSON was made.
- Folding inside the code editor. The feature exists and can be switched on, but is not tested.

## What is in the folder

- `crates/bigtext-core`, `crates/bigtext`: the viewer for large text.
- `crates/code-editor`: the wrapper around the editor (`lib.rs`, `guard.rs`, `look.rs`) and its fallback (`fallback.rs`).
- `crates/harness`: measuring tools and tests.
- `shots/`: pictures of the light and dark look. `*.log` files: original output.
