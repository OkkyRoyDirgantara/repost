# Repost

A desktop application to try out and test APIs, written in Rust and iced. Collections, environments and globals from Postman can be imported and exported. All data stays on your computer, and there is no account.

"Repost" is a working name. This application is not made by Postman and has no connection with it.

## Running

What you need: a Mac with Apple Silicon, Rust (the version is in `rust-toolchain.toml`), and Node to make a package.

From this folder:

```sh
cargo build --release -p desktop -p script-host -p web-host
target/release/desktop
```

All three programs are built together, because `script-host` runs scripts and `web-host` shows HTML pages. Without those two the application still runs, but scripts, code snippets and Preview do not.

## Making a package

```sh
tools/package/package.sh
```

The result is `out/Repost.app` and a `.dmg` next to it. The script also checks the signature and makes sure that `script-host` and `web-host` in the package really lock themselves.

Without an argument the signature is ad hoc and is only suitable for this Mac. macOS sees every new build as a different program, so the keychain dialog is expected to appear again. To share it, give the name of a Developer ID identity as the argument, then notarise the result.

## Testing

```sh
cargo build -p api-app --example platform_probe --example shell_probe --features api-app/testkit
cargo test --workspace --features api-app/testkit,web-host/probes
cargo build -p web-host
```

The last line is needed, because the tests use `web-host` with a feature that must not be there when the application is used.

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
