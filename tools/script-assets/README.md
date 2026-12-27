# script-assets

Makes and checks the JavaScript inside of `script-host`, and the list of its licences. Building the
application does not need this folder and does not need Node: the results are stored in
`bins/script-host`, and `build.rs` compares them with `assets/SHA256SUMS`.

| File in `bins/script-host/assets` | Comes from |
|---|---|
| `bootcode.browser.js` | npm package postman-sandbox 6.9.0, unchanged |
| `uvm-bridge-client.js` | npm package uvm 4.0.2, unchanged |
| `codegen.js` | npm package postman-code-generators 2.1.1, bundled here with the changes in `codegen/patches.mjs` |

`src/js/handlebars.js` is `dist/handlebars.js` of the npm package handlebars 4.7.10, unchanged. Its
hash is in `build.rs`, and it is here only for the list of licences.

`package-lock.json` fixes every version with its hash. Node 24 or later.

postman-collection wants faker.js 5.5.3, which has a known hole. `tools/faker-stub` takes its place, so
`codegen.js` has no faker.js inside. `bootcode.browser.js` is unchanged and still has it.

## Check that the stored files are what this folder makes

Work in a copy, so that no `node_modules` ends up in the project:

```sh
work=$(mktemp -d)
cp -R tools/script-assets tools/faker-stub "$work"
export ASSETS="$PWD/bins/script-host/assets" DATA="$PWD/bins/script-host/tests/snippets_data"
export HOST="$PWD/bins/script-host" MANIFEST="$PWD/Cargo.toml"
cd "$work/script-assets"
npm ci --ignore-scripts
npm run check
```

## Change something

1. `npm run build` writes `codegen.js` and `SHA256SUMS`. It never writes the two unchanged files:
   those differ only after an update of their packages, and then they are replaced by hand.
2. `npm run reference -- --corpus <folder with collections>` writes the answers of Node to `DATA`:
   for each snippet the hash of the bundle's answer. A snippet that differs from the one of the
   unchanged package is marked. `--show 20` prints the first differences: read them.
3. `npm run third-party -- <folder>` writes `THIRD-PARTY.md`. The folder is the source of
   postman-sandbox 6.9.0 from GitHub after `npm ci --ignore-scripts` in it. The script makes the
   sandbox again from there and stops when the result is not the stored file.
4. Run the tests:

   ```sh
   cargo test -p script-host
   cargo test -p script-host --test snippets_answers -- --ignored
   ```

## The changes in the generators

Each entry of `patches.mjs` says why. Many close holes: a value of the request could become code of
the snippet, and requests come from collections of other people. The others repair snippets that
sent something else than the request, for example a form in Python without a file. The build stops when the
text that a change looks for is not there any more. `NO_PATCHES=1 npm run build` with another
`ASSETS` folder makes the bundle without them. `tests/snippets_hostile.rs` fails for that one.
