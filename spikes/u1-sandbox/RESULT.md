# U1 bagian mesin: sandbox Postman di QuickJS

Kesimpulan: **sandbox `postman-sandbox` 6.9.0 berjalan tanpa diubah di QuickJS.** Semua kriteria bagian mesin lolos, dengan dua catatan: `ferrijs-intl` tidak cocok dengan Node, dan body JSON 50 MB hanya muat bila di-parse satu kali di bawah batas 512 MB.

Mesin: macOS 27, Apple M5, Rust 1.100.0, `rquickjs` 0.15.0. Waktu bersifat sementara karena uji lain berjalan bersamaan (load 5 sampai 14 pada 10 inti).

| Kriteria | Hasil | Angka |
|---|---|---|
| Sandbox dimuat dan menjawab `ping` | Lolos | Siap dalam 43–47 ms sebagai bytecode, 133–206 ms dari kode sumber. Memori awal 15 MB |
| Uji unit `postman-sandbox` | Lolos | 359 lolos, 10 tertunda, 1 gagal. Chrome: 360 lolos, 10 tertunda. Satu-satunya selisih: `Intl` tidak ada |
| Collection tiga tingkat dibanding `postman-runtime` 7.57.0 | Lolos | 159 dari 159 kejadian berurutan sama. Console 56/56, test 11/11, variabel akhir 13/13, request terkirim 7/7. Yang beda hanya kalimat galat sintaks milik mesin |
| 11 kelompok fitur `pm.*` dan pustaka bawaan | Lolos, dengan daftar beda | Console 132/145, test 48/50, request 19/19. Sisanya ada di daftar di bawah |
| Script tanpa akhir (34 macam) | Lolos | Batas 10 detik: paling lambat berhenti di 11,01 detik. Script berikutnya selalu normal |
| Banjir log, variabel, request (29 macam) | Lolos | Memori aplikasi utama paling tinggi 245 MB, sebagian besar di bawah 90 MB |
| Script kosong / pertama kali | Lolos | 0,7–3 ms / 36–97 ms. Peluncuran pertama sesudah program dibuat: 344–514 ms |
| JSON 5 MB / 50 MB | Lolos / sebagian | 59–116 ms / 0,5–1,4 detik. Bila di-parse dua kali, di atas 25 MB melewati 512 MB. Dengan 1 GB, 50 MB selesai dalam 1,3 detik |
| HMAC-SHA256 1 MB | Lolos | 0,30–0,76 detik dengan CryptoJS |
| AES 1 MB | Lolos | Enkripsi 0,4–1,1 detik, dekripsi 0,5–1,4 detik |
| RSA-2048 | Lolos | 0,74–1,46 detik (jsrsasign, node-forge); lewat `crypto.subtle` sekitar 1 ms |
| `ferrijs-intl` 0.13.1 | **Gagal** | 1.039 dari 1.125 sama. `toLocaleDateString('id-ID')` memberi `01/01/1970`, Node `1/1/1970` |
| `postman-code-generators` | Lolos | 5.202 dari 5.202 snippet sama: 51 request, 11 varian (8 bahasa), semua opsi. Siap dalam 7 ms |
| UI tetap menjawab | Belum diuji | Bagian ini tidak punya UI |
| Isolasi macOS, penguncian dilepas, survei collection | Tidak di sini | Dikerjakan bagian lain U1 |

## Temuan penting

1. **Kehabisan memori bisa terlihat seperti sukses.** QuickJS kadang melempar `null` saat memori habis, dan sandbox menganggapnya tanpa galat. Sekarang alokator kita mencatat penolakan, dan proses dihentikan dengan pesan yang jelas.
2. **Bantuan native bisa melewati batas memori.** `TextEncoder` versi awal membuat proses memakai 8,9 GB. Sekarang hasilnya disalin ke memori mesin, dan seluruh proses punya batas kedua (batas mesin + 384 MB).
3. **Galat internal QuickJS tidak bisa ditangkap `try/catch`**, misalnya `s += s` sampai terlalu panjang. Script diam sampai batas waktu. Sekarang langsung dihentikan.
4. **`Buffer` sandbox terlalu boros** untuk body besar (50 MB kehabisan memori). Diganti fungsi native lewat script awal, tanpa mengubah berkas sandbox.
5. **PBKDF2 CryptoJS 100.000 putaran** tidak selesai dalam 10 detik. Dengan bantuan native: 18 ms, hasil sama.
6. **Separuh emoji (lone surrogate)** di satu variabel membuat seluruh hasil script hilang, karena JSON di Rust menolaknya. Sudah diperbaiki.
7. Dua `pm.sendRequest` yang berjalan bersamaan kadang tiba terbalik di server (3 dari 8 putaran), karena uji ini memakai satu thread per request. Engine asli harus memulainya dari satu tugas, sesuai urutan panggilan.

## Beda dari Postman yang tersisa

- Kalimat galat mesin: `cannot read property 'x' of undefined`, bukan `Cannot read properties of undefined (reading 'x')`; `not a function` tanpa nama fungsinya.
- `Intl` tidak ada. `toLocaleString`, `toLocaleDateString`, `toLocaleTimeString`, dan `localeCompare` berjalan tanpa data bahasa dan memberi satu peringatan per script.
- `ReadableStream`, `CompressionStream`, dan `RegExp.$1` tidak ada.
- `new Date().toString()` tidak memuat nama zona waktu dalam kurung.
- `crypto.subtle` hanya: SHA-1/256/384/512, HMAC, AES-CBC, AES-CTR (128), AES-GCM (IV 96 bit), PBKDF2, HKDF, dan RSASSA-PKCS1-v1_5, dengan kunci `raw`, `pkcs8`, `spki`. Lainnya memberi `NotSupportedError`.

## Batas yang diusulkan (per script)

Kotak Console: 5.000 entri, 1 MB per entri, 16 MB total; sisanya dibuang dan dihitung. Hasil test 10.000. Perubahan variabel 10.000 atau 16 MB. `pm.sendRequest` 1.000, 10 bersamaan, 50 MB per respons. Semua pesan selain Console 64 MB, satu pesan 32 MB. Panggilan cookie 10.000. Memori mesin 512 MB, atau 1 GB bila body di atas 20 MB; body paling besar 50 MB.

## Mengulang

```sh
cargo test --release && cargo build --release
./target/release/{speed,endless,flood,hostile} ./target/release/script-host
golden/run-node.sh && golden/run-host.sh && node golden/compare.js
node node/codegen/compare.js
```

Rincian ada di `results/`. Hanya macOS yang diuji; Windows dan Linux belum.
