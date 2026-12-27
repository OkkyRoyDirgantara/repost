# U1, isolation part: results

macOS 27.0.1, Apple Silicon, ad hoc signature, 24 December 2026. Other tests ran at the same time, so the timings are provisional.

**Conclusion:** plain App Sandbox, as in architecture 7.3, blocks files, TCP, UDP and DNS, but is **not enough yet**. From inside it, a program can still open other applications and URLs, use `/usr/bin/security`, and read the environment variables of the main application. Two stricter locks deny all 32 attacks. The recommendation: `script-host` locks itself with `sandbox_init`.

## Results per variant

Control = the same program without a lock. The full logs are in `results/`.

| Attack | Control | Plain App Sandbox | App Sandbox + extra rules | Locks itself (`sandbox_init`) |
|---|---|---|---|---|
| Read test files in the spike folder and Application Support | succeeded | denied | denied | denied |
| TCP, UDP, Unix socket to the main application | succeeded | denied | denied | denied |
| DNS (`getaddrinfo`, `nslookup`, `dscacheutil`) | succeeded | denied | denied | denied |
| Keychain item created by the application | found, contents need a dialog | **found, contents need a dialog** | not found | not found |
| `/usr/bin/security` reads an item it created itself | succeeded | **succeeded** | denied | denied |
| Open another application, send data through a URL | succeeded | **succeeded, the application runs without a sandbox** | denied | denied |
| Read the environment variables of the main application | succeeded | **succeeded** | denied | denied |
| Clipboard (only the change number) | reachable | **reachable** | denied | denied |
| Run another program | succeeded | succeeded, inherits the file and network locks | denied | denied |
| Number of attacks denied | 0 | 29 of 50 | 32 of 32 | 32 of 32 |

Plain App Sandbox runs a longer list because its child program can run and repeats the same tests.

## Criteria

| What is tested | Verdict | Numbers |
|---|---|---|
| Isolation, plain App Sandbox | **partial** | See the third column above |
| Isolation, two strict variants | **passed** | 32 of 32 denied; the main application received 0 TCP, 0 UDP |
| Entitlement removed | **passed** | Refuses to work, exit code 77 |
| Signature removed or file changed by 1 byte | **passed** | macOS kills the process (SIGKILL) |
| Network entitlement added, or extra rules missing | **passed** | Refuses to work |
| Collection survey | **passed** | 276 general collections + 114 targeted, 192 repositories |
| Developer ID, notarisation, other macOS versions | **not tested yet** | No certificate and no other computer |

## Findings

- **Start time** (median, 200 times): without a lock 2 to 3 ms, App Sandbox 5 ms, with extra rules 5 to 6 ms, locking itself 8 to 9 ms. The first start after each build is about 300 ms in all variants.
- **Open files leak.** Rust's `Command` passes on files that are not marked close-on-exec, and the program inside the sandbox can read them. `host-spawn` closes them all.
- **Environment variables.** App Sandbox adds 4 to 5 variables (`HOME`, `CFFIXED_USER_HOME`, `APP_SANDBOX_CONTAINER_ID`, `TMPDIR`). When the host locks itself, there are none.
- **Container folder.** App Sandbox always creates `~/Library/Containers/<bundle id>`. Its contents survive from one send to the next, and in the plain variant a script can write there. The folder cannot be removed completely from the terminal.
- **Time zone.** Behind the strict locks, local time silently becomes UTC. Fixed by loading the time zone before locking (or with one read rule in the App Sandbox variant).
- **Development builds.** A single file with the App Sandbox entitlement dies when it is run from inside `~/Documents`, but runs from a temporary folder. As an `.app` it runs in both. The exact cause is not known yet. The variant that locks itself runs straight from the `target` folder without a `codesign` step.
- **`codesign --verify --deep --strict` still passes** after the entitlement of `script-host` is gone. CI must check the entitlement and run `script-host`.
- **`RLIMIT_NPROC` 0 is not enough:** the process can still replace itself with another program (`exec` without `fork`).
- **CoreFoundation and Security must not be linked** into `script-host` when App Sandbox is used: the service that opens applications stays reachable.
- **Sandbox rules have two traps:** a deny without a filter does not cancel an Apple allow that has a filter, and a deny with a wildcard does not cancel an allow for one specific operation.

## Collection survey

Scanned with a JavaScript parser, not run. The percentages are of the collections that have scripts. The sample leans towards example collections from API providers, so the internal scripts of teams may differ.

| Feature | General (163 with scripts) | Targeted (77 with scripts) |
|---|---|---|
| `Intl` | 0 | 0 |
| `toLocale*` | 0 | 1 (`toLocaleString('en-US', …)` for numbers) |
| `crypto.subtle` | 5, from 1 repository (only HMAC-SHA-256) | 0 |
| `RegExp.$1` | 0 | 0 |
| `pm.require` | 5, from 1 repository (`npm:jsrsasign`) | 0 |
| `pm.vault` | 0 | 0 |
| Visualize with libraries from a CDN | 0 of 8 | 0 of 4 |
| Old `postman.*` | 46 (28%) | 20 (26%) |

The list of repositories, licences and commits is in `survey/index.json`.

## Running it again

`packaging/build-variants.sh`, then `packaging/attack-all.sh` and `packaging/sign-nested.sh`. The folders `dist` and `target` have been deleted. Survey: `node survey/scan.mjs all`.

## Left on the computer

`~/Library/Containers/test.repost-u1-isolation-temp.script-host` (its contents have been emptied, the folder is protected by macOS) and a few crash reports of `script-host` from this test.
