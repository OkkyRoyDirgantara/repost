Pemeriksaan ulang U1 (mesin). Tidak mengubah kode spike.

- `src/main.rs`: satu script dengan batas bawaan, mencetak memori aplikasi utama. Contoh: `recheck-sandbox <script-host> 1 "pm.visualizer.set('x', new Array(1.5e7).fill(1));"`
- `make-own.js`, `both.sh`: collection buatan pemeriksa, dibandingkan dengan `postman-runtime`.
- `codegen-corpus.js`: snippet untuk request dari corpus survei, Node dibanding `script-host`.
- `run-unit.js`, `intl-compare.js`, `order.js`: seperti skrip aslinya, tetapi menulis ke `out/`.
