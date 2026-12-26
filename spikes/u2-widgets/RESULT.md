# Hasil spike U2, bagian widget

Diuji 24 Desember 2026 di macOS 27, Apple M5, Rust 1.100.0, iced 0.14.0. Spike lain berjalan bersamaan (beban sekitar 14 dari 10 core), jadi semua waktu bersifat sementara.

**Kesimpulan:** semua widget di arsitektur 4.2 yang diminta bisa dibuat di iced 0.14.0 dengan tampilan kandidat C. Tidak ada cadangan di roadmap yang perlu dipakai. Yang belum terbukti adalah hal yang butuh orang: mengetik dengan IME sungguhan, trackpad, dan mengubah ukuran jendela sungguhan.

## Kriteria

| Kriteria | Hasil | Bukti |
|---|---|---|
| Panel: isi tidak menutupi sudut saat digulir | Lulus | 752.640 piksel tepi tidak berubah selama 60 langkah gulir, per tema dan per renderer |
| Celah 8 px bisa digeser | Lulus dengan mouse simulasi | Batas 220 dan 480 px dipatuhi, klik dua kali mengembalikan ukuran awal |
| Panel kanan mendorong atau menutupi tanpa berkedip | Sebagian | Tanpa jendela: tepat 2 pergantian, 1 putaran per frame, state utuh. Di jendela asli hanya lebar tata letaknya yang diubah, jendelanya tidak |
| `Tab`, `F6`, dialog | Lulus | 60 perhentian berurutan dan terbalik, 8 area, dialog mengurung `Tab` lalu mengembalikan fokus |
| Cincin fokus di tombol utama dan baris berimpit | Lulus | Piksel diperiksa di kedua tema |
| `VarInput`: warna, popover, undo | Lulus | Jangkar popover meleset paling banyak 1 px |
| Mandarin dan Jepang di `VarInput` | Lulus dengan peristiwa IME simulasi | Pinyin, Jepang, batal, dan rentang rusak. IME asli belum diuji. Editor kode diuji di spike lain |
| Pindah tab: kursor dan undo tetap di tabnya | Lulus | Termasuk saat menyeret pilihan dan saat ada teks IME yang belum selesai |
| Teks campuran, build rilis | Lulus di macOS | Mandarin, Arab, dan emoji: 0 glyph hilang, tidak mati. Windows dan Linux belum diuji |
| Sidebar 2.000 baris | Lulus | Hitungan per frame p95 0,46 ms. Di jendela asli p95 8,5 ms antar-frame, terlama 8,7 ms |
| Tabel 100 baris | Lulus | Mengetik: hitungan p95 1,09 ms, di jendela asli p95 8,5 ms antar-frame. Menggulir: p95 0,52 ms, hanya diukur tanpa jendela |
| Kontras otomatis | Lulus | Teks terendah 5,02:1 (`text-muted` di atas `hover-ground`, tema terang) |

Uji otomatis: 85 lulus dan 0 gagal di `tiny-skia` maupun `wgpu`. Satu uji klik teks Arab dan Ibrani ditambahkan sesudahnya, dan 54 uji pustaka `ui-kit` lulus di build rilis.

Jendela asli digerakkan oleh pesan aplikasi, bukan mouse atau keyboard, dan dijalankan sebelum perintah menu Edit ditambahkan. Dari 600 frame hanya satu yang lebih dari 17,7 ms, yaitu saat pemanasan (27,2 ms). Jarak dari tombol ditekan sampai tampak di layar tidak diukur.

## Temuan

1. **Kolom teks dibuat sendiri, bukan turunan `text_input`.** Isi, kursor, dan undo dimiliki state aplikasi. Widget hanya menyimpan fokus dan dikosongkan saat pemiliknya berganti.
2. **Teks IME digambar sendiri.** iced memotong teks itu tanpa memeriksa batas huruf dan bisa mati. Kita mengirim `preedit: None` ke iced.
3. **Posisi kursor iced salah untuk teks Arab.** `grapheme_position` menghitung dari kiri ke kanan. Sudah diganti dengan hitungan sendiri. Tombol panah masih mengikuti urutan huruf, jadi di teks Arab arahnya terbalik di layar.
4. **Nilai satu baris yang sangat panjang lambat.** Per ketikan: 10 KB 1,1 ms, 100 KB 14 ms, 1 MB 152 ms. Perlu batas.
5. **Tabel 1.000 baris** masih p95 7,8 ms, tetapi pernah 34 ms. Di atas itu perlu hanya menggambar baris yang terlihat.
6. **Tab 140 px terlalu sempit untuk method panjang.** `PROPFIND` hanya menyisakan satu huruf judul di tab aktif.
7. **Perintah menu Edit** (`⌘C`, `⌘Z`, dan lainnya) punya fungsi `edit_focused`. Uji simulasinya menjalankan setiap perintah satu kali. Menu macOS asli belum disambungkan.
8. **Pegangan gulir bawaan iced bisa mengecil sampai 2 px.** Daftar panjang memakai pegangan sendiri.
9. **Font cadangan tidak perlu disertakan di macOS.** ❤️ dan ⚠️ tampil satu warna, karena font utama punya bentuknya sendiri.

## Belum dibuat

Geser dan lepas untuk baris tabel dan tab (baru `⌥↑` dan `⌥↓` untuk baris), serta menu untuk pil yang tidak muat.

## Berkas

- `ui-kit/`: crate yang bisa dipindah. `gallery/`: contoh dan uji. `out/`: gambar dan angka.
- Uji: `ICED_TEST_BACKEND=wgpu cargo test --workspace`. Gambar: `cargo run -p gallery --bin render`. Waktu: `cargo run --release -p gallery --bin bench`.
