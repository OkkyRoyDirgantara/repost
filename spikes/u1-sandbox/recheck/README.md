Recheck of U1 (engine). Does not change the spike code.

- `src/main.rs`: one script with the default limits, prints the memory of the main application. Example: `recheck-sandbox <script-host> 1 "pm.visualizer.set('x', new Array(1.5e7).fill(1));"`
- `make-own.js`, `both.sh`: a collection made by the reviewer, compared with `postman-runtime`.
- `codegen-corpus.js`: snippets for requests from the survey corpus, Node compared with `script-host`.
- `run-unit.js`, `intl-compare.js`, `order.js`: like the original scripts, but they write to `out/`.
