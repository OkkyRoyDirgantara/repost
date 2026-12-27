# script-tests

What Postman does with scripts, recorded for the tests of `script-host`. Building the application
and running its tests does not need this folder's programs and does not need Node: the recordings
are stored in `data`.

| File | What it is |
|---|---|
| `collections.mjs` | The collections, one for each subject |
| `random.mjs` | Random collections with scripts at every level, each made from a number |
| `server.mjs` | The server that answers while a recording is made |
| `record.mjs` | Sends each request once with postman-runtime 7.57.0 and writes `data` |
| `sandbox-tests.mjs` | Runs the unit tests of postman-sandbox against `script-host` |
| `data/<name>.collection.json`, `data/environment.json` | What was sent, written by `record.mjs` |
| `data/<name>.record.json` | What happened, written by `record.mjs` |
| `data/<name>.differences.json` | Where `script-host` is different on purpose, written by hand |
| `data/<name>.engine.differences.json` | The same for the engine of the application |
| `data/random` | Some of the random collections with their recordings |

Three test programs send the same collections through `api-scripts` and compare every event in its
order, what arrived at the server, and the variables afterwards. `script_golden` has a small client
that writes requests like Postman, `script_engine` and `script_random` use the engine of the
application:

```sh
cargo test -p script-host --test script_golden --test script_engine --test script_random
```

`package-lock.json` fixes every version with its hash. Node 24 or later.

## Record again

Work with packages outside of the project, so that no `node_modules` ends up in it:

```sh
work=$(mktemp -d)/script-tests
mkdir "$work"
cp tools/script-tests/package.json tools/script-tests/package-lock.json "$work"
cp -R tools/faker-stub "$work/.."   # package.json points to it
(cd "$work" && npm ci --ignore-scripts)
node tools/script-tests/record.mjs --check --modules "$work"   # is `data` still the same?
node tools/script-tests/record.mjs --modules "$work" [name ..] # write it
```

The port, random ids and the marks in multipart bodies become `PORT`, `UUID` and `BOUNDARY`. Two
recordings must be the same to the byte: read the rules at the top of `collections.mjs`.

When the comparison finds something new, it fails and writes the list of differences as it is now
to a file. Read each one. Repair it, or put it with a reason (`why`) into
`data/<name>.differences.json`. An entry that is no longer true fails the test, too.

### Random collections

The differences of a random collection are not in a list. Each one needs a rule in
`script_random.rs`, which says exactly what both sides may have and why. The recorder can make as
many collections as you like:

```sh
node tools/script-tests/record.mjs --modules "$work" --random 1-300 --data "$work/random"
SCRIPT_RANDOM="$work/random" cargo test -p script-host --test script_random -- --ignored --nocapture
```

## The unit tests of postman-sandbox

They are not in the npm package, so they come from the source of the same version:

```sh
work=$(mktemp -d)
curl -sSfL https://codeload.github.com/postmanlabs/postman-sandbox/tar.gz/refs/tags/v6.9.0 | tar xz -C "$work"
(cd "$work/postman-sandbox-6.9.0" && npm ci --ignore-scripts && npm run cache)
cargo build -p script-host
node tools/script-tests/sandbox-tests.mjs --sandbox "$work/postman-sandbox-6.9.0" --program target/debug/script-host
```

The adapter takes the place of the worker thread of uvm, and the program runs behind its lock as in
the application. Tests that cannot pass are listed in `sandbox-tests.mjs` with their reasons. The
command fails when another one fails, or when one of them passes.
