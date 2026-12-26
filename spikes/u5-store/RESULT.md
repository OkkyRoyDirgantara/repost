# Hasil Spike U5: penyimpanan, JSON, keychain, dan paket

Diuji 24 Desember 2026 di macOS 27 (M5, 16 GB), Rust 1.100.0. Spike lain berjalan bersamaan (beban 7 sampai 27), jadi angka waktu bersifat sementara.

**Kesimpulan:** JSON, database, dan paket memenuhi kriteria. Uji kill sempat gagal, penyebabnya ditemukan dan diperbaiki. Dialog keychain dan Mac yang bersih masih harus dicek orang.

| Kriteria | Hasil | Angka |
|---|---|---|
| File resmi kembali sama setelah impor dan ekspor | Lulus | 420 dari 445 file sama. 25 sisanya berisi komentar, jadi bukan JSON sah (Node juga menolak) |
| Kasus aneh (angka panjang, kunci ganda, BOM, UTF-16) | Lulus | 200.000 kasus dibandingkan dengan Node, 0 berbeda. 4 uji properti, masing-masing 100.000 kasus |
| JSON 50 MB | Tercatat | Baca 55 sampai 175 ms, tulis sekitar 60 ms, memori 64 sampai 604 MB |
| Koleksi 2.000 request terbuka < 1 detik | Lulus | Data siap 1,7 sampai 2,5 ms (hangat), 15 sampai 110 ms (dingin). Belum termasuk menggambar sidebar (U2) |
| Cari, hapus, pulihkan | Lulus | Cari paling lama 1,5 ms |
| Kill: database utuh, hilang paling lama 2 detik | Lulus setelah diperbaiki | 1.800 kill, 0 kerusakan, terburuk 1.009 ms |
| Kill saat migrasi | Lulus | 40 kill di putaran akhir: 28 versi lama, 12 versi baru, tidak ada yang setengah jadi |
| Salinan kedua keluar tanpa mengubah data | Lulus | 20 kali, paling lama 7 ms. 10 kali 12 salinan bersamaan: selalu hanya satu yang jalan |
| Kunci rahasia di keychain asli | Lulus | Simpan, baca, hapus berhasil. Entri uji sudah dihapus |
| Keychain hilang, terkunci, ditolak | Sebagian | Kode error tercatat dan kunci baru tidak pernah dibuat keliru. Dialog asli belum diuji |
| Build ulang dengan tanda tangan ad hoc | Tercatat | Build baru **tidak bisa** membaca kunci lama tanpa izin pengguna |
| App Sandbox `script-host` tetap ada di `.dmg` | Lulus | Dicek di dalam `.dmg` dan setelah disalin |
| Jendela pertama < 3 detik | Lulus | Pertama kali 1,1 sampai 1,3 detik, berikutnya 0,15 sampai 0,19 detik |
| Ukuran dan memori | Tercatat | `.app` 8 MB, `.dmg` 3 MB, memori 115 MB (wgpu) atau 28 MB (tiny-skia) |
| `.dmg` di Mac yang bersih | Belum diuji | Butuh Mac lain |

## Temuan penting

1. **Draft bisa hilang lebih dari 2 detik.** Dengan 8 proses sekaligus, 69 dari 800 kill melewati batas (terburuk 3.048 ms). Draft yang sudah menunggu hampir 1 detik masih harus menunggu impor selesai. Sekarang semua draft ditulis dulu sebelum pekerjaan panjang (`after_drafts()`), dan sampah dikosongkan satu koleksi per perintah. Dengan satu proses, batas ini tidak pernah terlewati.
2. **Uji kill juga menemukan dua bug indeks pencarian** (item di folder terhapus, dan hapus permanen). Keduanya sudah diperbaiki dan punya uji sendiri.
3. **Setiap pembaruan aplikasi ad hoc akan memunculkan dialog keychain.** Sertifikat buatan sendiri tidak menolong pada format keychain sekarang. Menurut kode sumber Apple, yang dikenali antarversi adalah Team ID dari sertifikat Apple. Ini belum diuji karena tidak ada sertifikatnya.
4. **Kode error `-25293` berarti "terkunci" dan juga "build berbeda".** Untuk membedakannya, tanyakan status keychain.
5. **Menandatangani dengan `--deep` merusak sandbox.** `scripts/check-bundle.sh` menangkap ini dan harus dijalankan pada isi `.dmg`.
6. **Pencarian hanya cocok dari awal kata.** `OrderById` tidak menemukan `getOrderById`. Penyaringan di memori menemukannya dalam 1,7 ms untuk 22.400 item, jadi skema tidak perlu diubah.

## Belum diuji

- Mati listrik, start setelah komputer dinyalakan ulang, dan Gatekeeper di Mac lain.
- Isi sandbox `script-host` (bagian U1). Helper hanya dipaketkan, tidak dijalankan.
- Konversi koleksi v2.0 ke v2.1 dan pembersihan rahasia yang tidak dipakai belum dibuat.

## Yang perlu dicek orang

1. Jalankan `scripts/keychain-dialog.sh`, ikuti petunjuknya, dan catat hasil tiap langkah.
2. Buka `out/spike-u5.dmg` di Mac lain yang mendapat file itu lewat unduhan.

## Mengulang

`scripts/fetch-fixtures.sh`, lalu `cargo test`, `cargo build --release -p harness`, `target/release/kill_test drafts 8 100`, `target/release/db_bench run`, dan `scripts/package.sh`.
