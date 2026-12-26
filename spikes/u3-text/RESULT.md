# U3 — Hasil uji teks besar dan editor kode

Diuji di macOS 27, Apple M5, layar 120 Hz, iced 0.14.0. Spike lain berjalan bersamaan, jadi angka waktu bersifat sementara. Kode ditulis ulang bila uji menemukan masalah; angka di bawah adalah angka terakhir.

"Lancar" berarti 95% frame di bawah 16,7 ms, tanpa jeda di atas 100 ms, dan ketikan tampil dalam 50 ms.

## Kriteria lulus

| Kriteria | Hasil | Angka |
|---|---|---|
| JSON 100 MB (4,6 juta baris): bergulir | **Lulus** | Jendela asli: tidak ada frame di atas 16,7 ms saat membuka, bergulir, melompat acak, dan mencari. Terlama 16,6 ms |
| 100 MB dalam satu baris: bergulir | **Lulus** | Sama, terlama 16,6 ms. Teks pertama tampil dalam 1 frame; indeks selesai 231 ms di latar belakang |
| Mencari di 100 MB | **Lulus** | 1,6–119 ms, termasuk regex. Hasil pertama biasanya di bawah 1 ms |
| Menyalin dari 100 MB | **Lulus** | 30 MB dalam 4,9 ms, isinya sama persis. Batas sekali salin 32 MB. Clipboard asli belum dicoba |
| Memori turun setelah tab ditutup | **Lulus, dengan syarat** | 78 MB sebelum dibuka, paling tinggi 154 MB, 93–118 MB setelah ditutup. Rata di 137–141 MB selama 36 kali buka-tutup beruntun. Syaratnya ada di temuan 1 |
| JSON 10 MB satu baris dirapikan | **Lulus** | 23 ms di latar belakang (700 ribu baris). Tidak ada frame di atas 16,7 ms |
| Mengetik di JSON 2 MB | **Lulus setelah ditambal** | Jendela asli: frame terlama 12,2 ms, baik banyak baris maupun satu baris. Tanpa tambalan, 2 MB dalam satu baris butuh sekitar 700 ms per huruf (diukur tanpa jendela) |

## Pemeriksaan editor lain

| Yang diuji | Hasil | Catatan |
|---|---|---|
| Ganti semua isi = satu langkah undo | **Lulus** | 2 MB: 40 ms, undo 15 ms |
| Warna `{{variabel}}` | **Lulus** | Ditemukan, tidak ditemukan, melingkar, dan bagian yang dipilih; terang dan gelap |
| Dua editor terpisah | **Lulus** | Teks, undo, fokus, dan posisi gulir, juga saat berganti tab |
| Pintasan bawaan dimatikan | **Lulus** | ⌘S, ⌘F, ⌘G, ⌘D, ⌘K, ⌘Enter, F6, dan lainnya diteruskan ke aplikasi dan tidak mengetik apa pun |
| Mengubah isi dari kode, hanya-baca | **Lulus** | |
| IME | **Sebagian** | Lulus dengan event buatan. Mengetik Mandarin atau Jepang sungguhan belum dicoba |
| Cadangan: `text_editor` iced dengan undo sendiri | **Berjalan, terbatas** | Lancar sampai 5 MB bila barisnya pendek, tetapi hanya sekitar 20 KB untuk satu baris panjang. Tanpa nomor baris dan lipatan |

Uji otomatis: 64 uji kode sendiri dan 1.083 uji milik editor lulus. Satu uji bawaan editor pernah gagal sekali bila dijalankan paralel, karena fokusnya disimpan global. Karena itu ujinya dijalankan satu per satu.

## Temuan

1. **macOS menahan memori yang sudah dibebaskan.** Membuka dan menutup body 3–4 MB di memori 60 kali menaikkan memori ke 323 MB, padahal tidak ada kebocoran. Satu panggilan `malloc_zone_pressure_relief` setelah menutup menahannya di 5–6 MB dan hampir tidak makan waktu. Panggilan ini perlu `unsafe`, jadi tempatnya di jembatan macOS.
2. **`iced-code-editor` 0.8.0 tidak layak tanpa tambalan.** Ada 21 file yang berubah, termasuk LICENSE (`patches/iced-code-editor-0.8.0.patch`): baris panjang, batas waktu pewarnaan per frame, undo yang tidak menghapus semua warna, tempel sebagai satu langkah, warna kata kunci, `{{variabel}}`, dan posisi gulir.
3. **Paket di crates.io tidak menyertakan file lisensi.** Lisensinya MIT menurut paket dan repo-nya. File LICENSE dari GitHub sudah disertakan dan harus tetap ikut.
4. **Baris di atas 5.000 byte tidak diwarnai di editor.** `BigTextView` tetap mewarnainya.
5. **mmap tidak diperlukan.** Membaca 50 baris dari file hanya 14 mikrodetik, jadi tidak perlu `unsafe`.
6. **100 MB campuran aksara dengan lipat baris** lebih berat: 95% frame di bawah 15,4 ms, tetapi yang terlama 32 ms (diukur tanpa jendela).
7. **Pengukuran tanpa jendela sempat menyesatkan.** Uji di jendela asli menemukan jeda 68 ms per huruf yang tidak terlihat sebelumnya. Penyebabnya sudah diperbaiki, dan alat ukurnya juga.

## Belum diuji

- Trackpad, IME, clipboard, dan keyboard non-US sungguhan. Ini perlu orang di depan komputer.
- Windows dan Linux.
- Lipatan XML. Hanya JSON yang dibuat.
- Lipatan di dalam editor kode. Fiturnya ada dan bisa dinyalakan, tetapi tidak diuji.

## Isi folder

- `crates/bigtext-core`, `crates/bigtext`: penampil teks besar.
- `crates/code-editor`: pembungkus editor (`lib.rs`, `guard.rs`, `look.rs`) dan cadangannya (`fallback.rs`).
- `crates/harness`: alat ukur dan uji.
- `shots/`: gambar tampilan terang dan gelap. File `*.log`: keluaran asli.
