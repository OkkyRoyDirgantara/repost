# Results of U2: window and macOS

Tested on 24 December 2026 on macOS 27, Apple Silicon, release build. Versions: iced 0.14.0, iced_winit 0.14.1, winit 0.30.13, muda 0.22.3, rfd 0.18.0, fs4 1.1.1, interprocess 2.4.11, objc2 0.6.5.

**Conclusion: iced 0.14.0 can be used for the window and the macOS integration.** All criteria that can be tested without a person passed, but the header, Quit and the menu need AppKit code of our own. That code already exists in `src/platform/`.

The clicks and keystrokes in the tests are synthetic events sent to the test application itself. What still has to be tried by hand is in the last section. The computer was in use by other builds, so the timings are still provisional.

## Criteria

| Criterion | Result | Evidence |
|---|---|---|
| `⌘K` `⌘S` `⌘F` `⌘Enter` `⌘T` `⌘W` type nothing | Passed | Each one runs exactly once in a field, the editor and a dialog, with the menu and without the menu. Without the menu and without the shortcut gate, the letters are typed (`aksftw`) |
| Holding `⌘Enter` sends only once | Passed | 5 key repeats, 1 Send |
| `⌘C` `⌘V` `⌘X` `⌘Z` exactly once | Passed | 50 of 50 checks, through keys and menu clicks, in a field and the editor |
| A command after fast typing sees the last letter | Passed | 0 of 60 tries lost a letter |
| A double click on the header zooms once | Passed | At y = 8, 24 and 44 px, 1 zoom for each double click |
| Window buttons do not cover the header | Passed | They are at 12 to 72 px, the content starts at 80 px, exactly centred (y = 24 of 48) |
| Full screen | Passed | The left spacing becomes 12 px, then 80 px again, and the buttons stay centred |
| The window can be dragged by the header | Partial | One drag command reaches AppKit with the right event. The movement of the window has not been seen yet |
| Theme follows the system | Partial | Passed when the appearance of the application itself was changed, and a fixed choice does not change with it. The theme in System Settings was not touched |
| Copying `→ é 漢` | Partial | The UTF-8 bytes are right when another process reads them, through a clipboard used only for the test. The general clipboard was not touched |
| Draft is saved on `⌘Q`, red button, Dock and logout | Partial | The last letter is always saved. Without the interception that letter is lost. Dock and logout were imitated from inside the process |
| File dialog does not freeze the application | Passed | 75 ticks of 20 ms in 1.5 seconds while the dialog was open. Quit while the dialog is open also works |
| One application per data folder | Passed | The second copy exits, and the first window comes back from the Dock to the front within 0.6 seconds. The lock is released after `kill -9` |
| List of commands and shortcuts | Passed | 21 automated tests passed |
| CPU when idle | Passed | Empty window 0 ms in 20 seconds. Test application 0.2%. Blinking cursor about 0.1% |
| Opening time of an empty window | Recorded | 79 to 85 ms to the first picture, 122 to 177 ms when the computer is busy. First launch after a build 424 to 506 ms |
| Memory | Recorded | Empty window 26 to 29 MB, test application 100 to 106 MB. About 74 MB of that is graphics memory, and the reason has not been looked into yet |

## Findings

1. **Quit.** winit has no `applicationShouldTerminate:`. We add it, answer "later", write the drafts, and then allow the exit. The first attempt hung because the answer was sent through the main queue, which was blocked at that moment. Through `CFRunLoop`, all paths finish.
2. **The red button** also throws away the last letter if `exit_on_close_request` is left on.
3. **Header.** In the top 32 px (not 40), iced receives no clicks at all while the window is not active. One extra method on `WinitView` fixes this.
4. **iced's built-in `window::drag`** can use the wrong event after a quick tap. We use our own `drag_window`.
5. **The "Edit" menu** automatically gets Writing Tools and AutoFill added by macOS. An invisible character after its title prevents that.
6. **Dictation and the Emoji panel** cannot insert text. winit 0.30 throws away text that arrives without a key.
7. **iced report #3402** (`→` becomes `‚Üí`) does not appear in the same code path. `write_clipboard` is ready as a fallback.
8. **Commands from the menu** must be run one step later, so that the letter just typed is read as well.

## Not tested yet

- Windows and Linux: `platform/other.rs` has never been compiled.
- Development version of iced: not tried, because no test failed on 0.14.0.

## To be tried by hand

Open `run/U2Window.app`, then:

1. Drag the window by an empty part of the header. Then press the Search button and drag: the window must not move along.
2. Resize the window from its corner, and see whether the window buttons flicker.
3. Copy `→ é 漢` from the URL field to TextEdit.
4. Change the macOS theme while the application is open.
5. Type one letter and immediately choose Quit from the Dock. Then open the file `draft.txt` in the folder `u2-window` inside `$TMPDIR`. Repeat with logout.
