# Results of spike U5: storage, JSON, keychain and package

Tested on 24 December 2026 on macOS 27 (M5, 16 GB), Rust 1.100.0. Other spikes ran at the same time (load 7 to 27), so the timings are provisional.

**Conclusion:** JSON, the database and the package meet the criteria. The kill test failed at first, the cause was found and fixed. The keychain dialog and a clean Mac still have to be checked by a person.

| Criterion | Result | Numbers |
|---|---|---|
| Official files come back the same after import and export | Passed | 420 of 445 files are the same. The other 25 contain comments, so they are not valid JSON (Node rejects them too) |
| Odd cases (long numbers, duplicate keys, BOM, UTF-16) | Passed | 200,000 cases compared with Node, 0 different. 4 property tests, 100,000 cases each |
| 50 MB JSON | Recorded | Read 55 to 175 ms, write about 60 ms, memory 64 to 604 MB |
| Collection with 2,000 requests opens < 1 second | Passed | Data ready in 1.7 to 2.5 ms (warm), 15 to 110 ms (cold). Drawing the sidebar is not included yet (U2) |
| Search, delete, restore | Passed | Search takes at most 1.5 ms |
| Kill: database intact, at most 2 seconds lost | Passed after a fix | 1,800 kills, 0 corruptions, worst 1,009 ms |
| Kill during migration | Passed | 40 kills in the final round: 28 old version, 12 new version, none half finished |
| Second copy exits without changing data | Passed | 20 times, at most 7 ms. 10 times 12 copies at once: always only one runs |
| Secret key in the real keychain | Passed | Save, read and delete succeeded. The test entry has been deleted |
| Keychain missing, locked, denied | Partial | The error codes are recorded and a new key was never created by mistake. The real dialog is not tested yet |
| Rebuild with an ad hoc signature | Recorded | The new build **cannot** read the old key without the user's permission |
| App Sandbox of `script-host` is still there in the `.dmg` | Passed | Checked inside the `.dmg` and after copying |
| First window < 3 seconds | Passed | The first time 1.1 to 1.3 seconds, after that 0.15 to 0.19 seconds |
| Size and memory | Recorded | `.app` 8 MB, `.dmg` 3 MB, memory 115 MB (wgpu) or 28 MB (tiny-skia) |
| `.dmg` on a clean Mac | Not tested yet | Needs another Mac |

## Important findings

1. **More than 2 seconds of drafts could be lost.** With 8 processes at once, 69 of 800 kills went over the limit (worst 3,048 ms). Drafts that had already waited almost 1 second still had to wait for the import to finish. Now all drafts are written first, before long work (`after_drafts()`), and the trash is emptied one collection per command. With one process, this limit was never exceeded.
2. **The kill test also found two bugs in the search index** (items in a deleted folder, and permanent deletion). Both have been fixed and have their own tests.
3. **Every update of an ad hoc application will bring up the keychain dialog.** A self-made certificate does not help with the current keychain format. According to Apple's source code, what is recognised across versions is the Team ID from an Apple certificate. This is not tested yet because there is no such certificate.
4. **Error code `-25293` means "locked" and also "different build".** To tell them apart, ask for the keychain status.
5. **Signing with `--deep` breaks the sandbox.** `scripts/check-bundle.sh` catches this and must be run on the contents of the `.dmg`.
6. **The search only matches from the start of a word.** `OrderById` does not find `getOrderById`. Filtering in memory finds it in 1.7 ms for 22,400 items, so the schema does not need to change.

## Not tested yet

- Power loss, a start after the computer has been restarted, and Gatekeeper on another Mac.
- What is inside the `script-host` sandbox (part of U1). The helper was only packaged, not run.
- Conversion of v2.0 collections to v2.1 and the cleanup of unused secrets have not been made yet.

## To be checked by a person

1. Run `scripts/keychain-dialog.sh`, follow its instructions, and note the result of each step.
2. Open `out/spike-u5.dmg` on another Mac that got the file through a download.

## Repeating it

`scripts/fetch-fixtures.sh`, then `cargo test`, `cargo build --release -p harness`, `target/release/kill_test drafts 8 100`, `target/release/db_bench run`, and `scripts/package.sh`.
