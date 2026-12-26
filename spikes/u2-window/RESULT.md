# Hasil U2: jendela dan macOS

Diuji 24 Desember 2026 di macOS 27, Apple Silicon, build rilis. Versi: iced 0.14.0, iced_winit 0.14.1, winit 0.30.13, muda 0.22.3, rfd 0.18.0, fs4 1.1.1, interprocess 2.4.11, objc2 0.6.5.

**Kesimpulan: iced 0.14.0 bisa dipakai untuk jendela dan integrasi macOS.** Semua kriteria yang bisa diuji tanpa orang lulus, tetapi header, Quit, dan menu butuh kode AppKit sendiri. Kode itu sudah ada di `src/platform/`.

Klik dan ketikan dalam uji adalah event buatan yang dikirim ke aplikasi uji sendiri. Yang masih perlu dicoba dengan tangan ada di bagian terakhir. Komputer sedang dipakai build lain, jadi angka waktu masih sementara.

## Kriteria

| Kriteria | Hasil | Bukti |
|---|---|---|
| `⌘K` `⌘S` `⌘F` `⌘Enter` `⌘T` `⌘W` tidak mengetik apa pun | Lulus | Masing-masing jalan tepat satu kali di kolom, editor, dan dialog, dengan menu maupun tanpa menu. Tanpa keduanya, hurufnya terketik (`aksftw`) |
| Menahan `⌘Enter` hanya mengirim satu kali | Lulus | 5 pengulangan tombol, 1 Send |
| `⌘C` `⌘V` `⌘X` `⌘Z` tepat satu kali | Lulus | 50 dari 50 pemeriksaan, lewat tombol dan klik menu, di kolom dan editor |
| Perintah setelah mengetik cepat melihat huruf terakhir | Lulus | 0 dari 60 percobaan kehilangan huruf |
| Klik dua kali di header memperbesar satu kali | Lulus | Di y = 8, 24, dan 44 px, 1 kali zoom setiap klik dua kali |
| Tombol jendela tidak menutupi header | Lulus | Berada di 12 sampai 72 px, isi mulai di 80 px, tepat di tengah (y = 24 dari 48) |
| Layar penuh | Lulus | Jarak kiri menjadi 12 px, lalu kembali 80 px, dan tombol tetap di tengah |
| Jendela bisa diseret dari header | Sebagian | Satu perintah seret terkirim ke AppKit dengan event yang benar. Gerak jendelanya belum dilihat |
| Tema mengikuti sistem | Sebagian | Lulus saat tampilan aplikasi sendiri diubah, dan pilihan tetap tidak ikut berubah. Tema di System Settings tidak disentuh |
| Menyalin `→ é 漢` | Sebagian | Byte UTF-8 benar saat dibaca proses lain, lewat clipboard khusus uji. Clipboard umum tidak disentuh |
| Draf tersimpan saat `⌘Q`, tombol merah, Dock, dan logout | Sebagian | Huruf terakhir selalu tersimpan. Tanpa cegatan, huruf itu hilang. Dock dan logout ditiru dari dalam proses |
| Dialog file tidak membekukan aplikasi | Lulus | 75 detak 20 ms dalam 1,5 detik selama dialog terbuka. Quit saat dialog terbuka juga jalan |
| Satu aplikasi per folder data | Lulus | Salinan kedua keluar, dan jendela pertama kembali dari Dock ke depan dalam 0,6 detik. Kunci lepas setelah `kill -9` |
| Daftar perintah dan pintasan | Lulus | 21 uji otomatis lulus |
| CPU saat diam | Lulus | Jendela kosong 0 ms dalam 20 detik. Aplikasi uji 0,2%. Kursor berkedip sekitar 0,1% |
| Waktu buka jendela kosong | Tercatat | 79 sampai 85 ms ke gambar pertama, 122 sampai 177 ms saat komputer sibuk. Peluncuran pertama setelah build 424 sampai 506 ms |
| Memori | Tercatat | Jendela kosong 26 sampai 29 MB, aplikasi uji 100 sampai 106 MB. Sekitar 74 MB di antaranya memori grafis, dan sebabnya belum dicari |

## Temuan

1. **Quit.** winit tidak punya `applicationShouldTerminate:`. Kita menambahkannya, menjawab "nanti", menulis draf, lalu mengizinkan keluar. Percobaan pertama macet karena jawabannya dikirim lewat antrean utama yang sedang terblokir. Lewat `CFRunLoop`, semua jalur selesai.
2. **Tombol merah** juga membuang huruf terakhir bila `exit_on_close_request` dibiarkan menyala.
3. **Header.** Di 32 px teratas (bukan 40), iced tidak menerima klik sama sekali selama jendela tidak aktif. Satu metode tambahan di `WinitView` memperbaikinya.
4. **`window::drag` bawaan iced** bisa memakai event yang salah setelah ketukan cepat. Kita memakai `drag_window` sendiri.
5. **Menu "Edit"** otomatis ditambahi Writing Tools dan AutoFill oleh macOS. Karakter tak terlihat di belakang judulnya mencegah itu.
6. **Dikte dan panel Emoji** tidak bisa memasukkan teks. winit 0.30 membuang teks yang datang tanpa tombol.
7. **Laporan iced #3402** (`→` menjadi `‚Üí`) tidak muncul di jalur kode yang sama. `write_clipboard` disiapkan sebagai cadangan.
8. **Perintah dari menu** harus dijalankan satu langkah kemudian, supaya huruf yang baru diketik ikut terbaca.

## Belum diuji

- Windows dan Linux: `platform/other.rs` belum pernah dikompilasi.
- Versi pengembangan iced: tidak dicoba, karena tidak ada uji yang gagal di 0.14.0.

## Perlu dicoba dengan tangan

Buka `run/U2Window.app`, lalu:

1. Seret jendela dari bagian header yang kosong. Lalu tekan tombol Search dan seret: jendela tidak boleh ikut bergerak.
2. Ubah ukuran jendela dari sudutnya, dan lihat apakah tombol jendela berkedip.
3. Salin `→ é 漢` dari kolom URL ke TextEdit.
4. Ganti tema macOS selagi aplikasi terbuka.
5. Ketik satu huruf lalu langsung pilih Quit dari Dock. Buka lagi berkas `draft.txt` di folder `u2-window` dalam `$TMPDIR`. Ulangi dengan logout.
