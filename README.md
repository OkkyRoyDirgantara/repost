# Repost

A desktop application to try out and test APIs, written in Rust and iced. Collections, environments and globals from Postman can be imported and exported. All data stays on your computer, and there is no account.

"Repost" is a working name. This application is not made by Postman and has no connection with it.

## Systems

| | macOS | Linux | Windows |
|---|---|---|---|
| Package | `.dmg`, Apple Silicon and Intel | `.deb` and `.tar.gz`, x64 | Installer and `.zip`, x64 |
| Requests, collections, environments, import and export | Yes | Yes | Yes |
| Scripts, code snippets, proxies from a PAC file | Yes | Not yet | Yes |
| HTML Preview and Visualize | Yes | Not yet | Not yet |

Scripts, snippets, HTML pages and PAC files run in processes that are locked first. For Linux there is no such lock yet, and on Windows only the one for HTML pages is missing. Where one is missing, the application says so. A request is sent without its scripts, but one that needs a PAC file is not sent.

With the `.zip` for Windows, keep `script-host.exe` in the same folder as `Repost.exe`: scripts run in it.

No package is signed by a known developer, so macOS and Windows warn when it is opened for the first time. On macOS, try to open it once, then press Open Anyway in System Settings, Privacy & Security. On Windows, press More info, then Run anyway. Windows 11 has no such exception where Smart App Control is on.

## Downloads

- **Every change:** open a run of [CI](../../actions/workflows/ci.yml) and take a package from its artifacts. They stay for 7 days, and GitHub asks for an account.
- **Versions:** a tag `v<version>` that equals the version in `Cargo.toml` makes a draft [release](../../releases) with all packages and their checksums. It is public once somebody publishes it.

On Windows, open the `-setup.exe`. It installs for you alone, needs no administrator, and puts the application in the Start menu. To update, run the newer one over it; it asks you to close the application first. Remove it in Settings, Apps. Your collections stay in `.local\share\app.repost.desktop` in your user folder until you delete that folder. The `.zip` holds the same programs, to run without installing.

On Debian, Ubuntu and their relatives, install the `.deb` with `sudo apt install ./repost_<version>_amd64.deb`. On other Linux systems, unpack the `.tar.gz` and start `repost` in it. To have that in the menu, put `repost` in a folder of your `PATH`, such as `~/.local/bin`, and copy the rest with `cp -r share/. ~/.local/share/`. Both need glibc 2.35 or newer, as in Ubuntu 22.04 and Debian 12.

## Running

What you need: Rust (the version is in `rust-toolchain.toml`), a C compiler, and Perl to build OpenSSL. On Linux also `make`. To make a package on macOS or Linux, Node 22.2 or newer. On Windows the C compiler comes with the Visual Studio Build Tools, Perl must be a Windows one such as Strawberry Perl, not the one of Git, and the package script needs PowerShell 7 (`pwsh`), and Inno Setup 6.7 or a newer 6 for the installer.

On macOS, from this folder:

```sh
cargo build --release -p desktop -p script-host -p web-host
target/release/desktop
```

All three programs are built together, because `script-host` runs scripts and `web-host` shows HTML pages. Without those two the application still runs, but scripts, code snippets and Preview do not. On Windows leave out `web-host`, and on Linux `cargo build --release -p desktop` is enough.

## Making a package

| System | Command | Result |
|---|---|---|
| macOS | `tools/package/package.sh` | `out/Repost.app` and a `.dmg` next to it |
| Linux | `tools/package/linux.sh` | `out/repost-<version>-linux-x64.tar.gz` and, where `dpkg-deb` is installed, `out/repost_<version>_amd64.deb` |
| Windows | `pwsh tools/package/windows.ps1` | `out/repost-<version>-windows-x64.zip` and, where Inno Setup 6.7 or a newer 6 is installed, `out/repost-<version>-windows-x64-setup.exe` |

On macOS the script also checks the signature and makes sure that `script-host` and `web-host` in the package really lock themselves. Without an argument the signature is ad hoc, like in the packages of CI. Another Mac is expected to block the application until you allow it, as described above. macOS sees every new build as a different program, so the keychain dialog is expected to appear again. To share it, give the name of a Developer ID identity as the argument, then notarise the result.

On Windows the script makes sure of the same for `script-host`. CI then runs `tools/package/check-setup.ps1`, which installs the application, opens it, updates it and removes it again.

A Linux package needs the C library of the computer that built it, or a newer one.

## Testing

```sh
cargo build -p api-app --example platform_probe --example shell_probe --features api-app/testkit
cargo test --workspace --features api-app/testkit,web-host/probes
cargo build -p web-host
```

On macOS the last line is needed, because the tests use `web-host` with a feature that must not be there when the application is used.

The attacks on the lock of the scripts are run on their own, with `lock_attacks` on macOS and `lock_windows` on Windows:

```sh
cargo test -p script-host --features probes --test lock_attacks -- --nocapture
```

Set `API_APP_SKIP_WINDOW_TESTS=1` where nobody is logged in at a desktop, and `ICED_TEST_BACKEND=tiny-skia` where there is no graphics card. [CI](.github/test.ps1) also leaves out a few tests that need an answer within a fixed time.

## What is in the folders

| Folder | Contents |
|---|---|
| `crates/` | Libraries: `core`, `formats`, `engine`, `store`, `scripts`, `ui-kit`, `editor`, `app`, and others |
| `bins/` | Three programs: `desktop`, `script-host`, `web-host` |
| `vendor/` | The iced code editor with our changes |
| `tools/` | Package, licence list, and the embedded JavaScript |
| `spikes/` | Spikes from before the application was built. Not used by the application |
| `docs/` | Design documents |

Start with the [PRD](docs/prd.md) for what is being made and the [roadmap](docs/roadmap.md) for its current state. What it looks like is in the [UI specification](docs/ui-spec.md), how the code is organised in the [architecture](docs/architecture.md), and the form of the data in the [data model](docs/data-model.md). The [spike results](docs/spike-results.md) hold the decisions that await confirmation and the things that need to be tried by hand.
