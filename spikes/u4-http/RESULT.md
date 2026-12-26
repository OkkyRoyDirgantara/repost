# Hasil U4: mesin HTTP

Status: selesai, dengan dua hal terbuka (perbandingan dengan Postman dan izin jaringan lokal) · 24 Desember 2026

Mesin uji: macOS 27, Apple Silicon M5, Rust 1.100.0. Spike lain dibangun bersamaan, jadi angka waktu bersifat sementara.

**Kesimpulan:** codec sendiri berhasil. `libcurl` tidak diperlukan.

## Kriteria

| Kriteria | Hasil | Bukti |
|---|---|---|
| Codec HTTP/1.1 | Lulus | Huruf campuran, header ganda dan berselang-seling, `..`, `%2F`, dan `%zz` sampai persis seperti yang ditulis |
| Perbandingan dengan `postman-runtime` 7.57.0 | **Sebagian** | 260 kasus tetap: 237 sama, 23 berbeda. 3.000 kasus acak: 2.998 sama. Ada 14 jenis perbedaan yang **belum ada** di arsitektur 6.3 (daftar di bawah) |
| OpenSSL: dibangun dan ditandatangani | Lulus | OpenSSL 4.1.0 vendored, build pertama 50 detik. Tanda tangan ad hoc dengan hardened runtime sah dan programnya berjalan. Developer ID belum dicoba |
| Server TLS 1.0 | Lulus | Python (LibreSSL 2.8.3) dan Node. Mati sejak awal, galatnya menyebut sebabnya, berhasil bila setelan dinyalakan |
| Server tanpa renegosiasi aman | Lulus | Server uji buatan sendiri tanpa RFC 5746. Perilaku setelannya sama seperti TLS 1.0 |
| Sertifikat client | Lulus | TLS 1.2, TLS 1.3, dan lewat renegosiasi TLS 1.2 (server Node). IIS asli belum dicoba |
| File PFX lama | Lulus | RC2-40 dan 3DES buatan LibreSSL, dengan password non-ASCII |
| Waktu ke localhost < 50 ms | Lulus, dengan syarat | Median: HTTP 0,08 ms, HTTPS 0,71 ms. HTTPS **pertama** 78-85 ms (sekali 141 ms), karena memuat sertifikat sistem butuh 75 ms. Setelah `warm_up()`: 1,5 ms |
| Unggah form-data 1 GB, memori naik <= 50 MB | Lulus | HTTP +0,9 MB, HTTPS +0,8 MB, HTTP/2 +1,3 MB |
| Pembatalan | Lulus | 400 request per putaran. Tidak ada hasil terlambat, dan yang batal sebelum tahap kirim tidak pernah sampai ke server |
| Menahan lalu melanjutkan | Lulus | Tabel di bawah |
| PAC: `HTTPS` dan `SOCKS5` | Lulus | Dengan pengganti evaluator PAC dan proxy uji. Mesin PAC di `script-host` belum ada |
| `proxy-watch` di mesin ini | Sebagian | Terbaca dalam 0,4 ms, tetapi mesin ini tidak memakai proxy |
| Izin jaringan lokal macOS | **Belum diuji** | Butuh orang di depan komputer |

Di luar tabel roadmap, semua ini juga lulus: gzip, deflate, br, dan zstd dengan batas ukuran, body chunked/panjang tetap/sampai tutup, 1xx, trailer, respons rusak, SSE, waktu tiap tahap, dan proxy HTTP, HTTPS, SOCKS4, dan SOCKS5 dengan login.

## Berapa lama server menunggu unduhan yang ditahan

| Server (setelan bawaan) | Ditahan 15 menit tanpa membaca | Ditahan 5 menit dengan bacaan kecil |
|---|---|---|
| Node, Python, Go, WEBrick | Lanjut utuh | Lanjut utuh |
| Apache 2.4.67 | **Terpotong** di 13,6 dari 210 MB | Lanjut utuh |
| Node dengan batas 30 detik | **Terpotong** di 13,7 dari 210 MB | Lanjut utuh |

Client **tidak bisa melihat** bahwa server sudah menyerah, karena tanda tutupnya mengantre di belakang data yang belum dibaca. Karena itu engine membaca 2 MB tiap 15 detik selama ditahan, paling lama 10 menit, lalu menutup koneksi dan mengirim `PausedClosed`. nginx, Kestrel, dan jeda lama lewat TLS atau HTTP/2 belum diukur.

## Perbedaan dengan Postman yang perlu diputuskan

| Perbedaan | Engine | Postman |
|---|---|---|
| Teks header non-ASCII | Selalu UTF-8 | Latin-1, UTF-8, atau galat, tergantung isinya |
| URL non-ASCII saat encode dimatikan | Dikirim sebagai UTF-8 | Latin-1 atau galat |
| `"` dan baris baru di nama form-data | Menjadi `%22`, `%0D%0A` | Dikirim mentah, sehingga body bisa rusak |
| Pengguna mengisi `Transfer-Encoding: chunked` | Tanpa `Content-Length` | Mengirim keduanya |
| Cookie saat redirect | Dihitung ulang tiap langkah | Cookie yang sudah dihapus tetap terkirim |
| Cookie dihapus lalu dibuat lagi | Menjadi yang terakhir (RFC 6265) | Kembali ke urutan lama |
| `Referer` saat redirect | Tanpa login dan fragment | Login ikut terkirim |
| `Location` berisi UTF-8 | Dikodekan sekali | Dikodekan dua kali, alamatnya salah |
| Redirect 307 dengan body file | Berhasil | Macet sampai habis waktu |
| Redirect 307 dengan boundary sendiri | Boundary dipertahankan | Diganti |
| Nama header API key berupa angka | Di posisi biasa | Pindah ke paling depan |
| zstd dan `x-gzip` | Dibuka | Ditampilkan mentah |
| Label gzip salah | Body mentah dan peringatan | Galat, body hilang |
| Body terpotong | Galat, bagian yang diterima tetap ada | Dianggap berhasil |

## Batas pembuktian

- Kasus acak sengaja tidak memuat hal yang sudah ada di daftar perbedaan, dan `Referer` disamakan sebelum dibandingkan. Dua kasus acak yang berbeda berasal dari urutan cookie di atas.
- Urutan urlencoded semula tidak mengikuti arsitektur 6.3 dan pembuat kasus acak menghindarinya. Keduanya sudah diperbaiki.

## Temuan lain

- OpenSSL membaca `openssl.cnf` dari luar aplikasi (`/usr/local/ssl` atau `OPENSSL_CONF`), dan file itu terbukti bisa mematikan TLS 1.3. `tls::init()` mencegahnya dan harus dipanggil paling awal di `main`.
- Membaca saat ditahan hanya boleh dihentikan ketika menunggu jaringan. Bila dihentikan saat menulis ke disk, isi body rusak tanpa galat. Ada tes yang menangkapnya (1.158 kali berhenti).
- Sertifikat client yang diminta setelah handshake TLS 1.3 tidak didukung.

## Menjalankan ulang

```
cargo test -j 4 -p engine-http --features system-proxy
node reference/cases.mjs > reference/cases.json
cargo run --release -p bench -- compare cases.json
cargo run --release -p bench -- overhead
cargo run --release -p bench -- lan-probe <ip:port>
```
