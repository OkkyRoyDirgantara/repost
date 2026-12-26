# Hasil uji teknis

Status: Langkah 2 selesai dijalankan · 25 Desember 2026 · menunggu tinjauan Anda

Dokumen terkait: [Roadmap](roadmap.md) · [Arsitektur](architecture.md) · [PRD](prd.md) · [Spesifikasi UI](ui-spec.md) · [Model data](data-model.md)

Lima uji teknis (U1 sampai U5) dijalankan pada 24 dan 25 Desember 2026 di satu Mac (Apple M5, macOS 27). Setelah itu dua pemeriksa terpisah mengukur ulang. Bila laporan uji dan ukur ulang berbeda, halaman ini memakai hasil ukur ulang. Komputer itu sedang sibuk saat diukur (build lain berjalan, layar terkunci), jadi semua angka waktu bersifat sementara dan diukur lagi di M6.

## 1. Hasil U1 sampai U5

| Uji | Putusan | Angka yang penting | Yang membuatnya belum penuh |
|---|---|---|---|
| U1. Sandbox Postman di Rust | Sebagian | 359 uji unit sandbox lolos; di Chrome 360 | Satu script bisa menaikkan memori aplikasi utama sampai 1.200 MB; sejak M5 paling banyak 181 MB. Isolasi: 32 dari 32 percobaan ditolak, tetapi baru dengan tanda tangan ad hoc di satu Mac |
| U2. Fondasi iced | Sebagian | 86 uji widget lolos di dua penggambar; 0 pemeriksaan dengan tangan | Satu bingkai salah saat panel kanan berganti cara tampil (M1). Seret jendela, IME yang sebenarnya, dan Quit dari Dock belum dicoba orang |
| U3. Teks besar dan editor | Sebagian | Menggulir 100 MB: p95 8,7 sampai 9,3 ms per bingkai | 323 MB memori tidak kembali untuk body yang disimpan di memori (M2). Mengetik di JSON 2 MB satu baris kadang 18 sampai 21 ms per bingkai |
| U4. Mesin HTTP | Sebagian | 237 dari 260 kasus sama dengan Postman | 14 perbedaan menunggu keputusan Anda. Izin jaringan lokal belum diuji. PAC baru diuji dengan penilai tiruan |
| U5. Penyimpanan dan paket | Lulus, kecuali yang butuh orang | 0 kerusakan dalam 2.240 kali proses dimatikan paksa; ketikan yang hilang paling lama 1.012 ms | Dialog keychain, `.dmg` di Mac lain, dan mati listrik belum dicoba |

Tidak ada cadangan di roadmap yang perlu dipakai: QuickJS, iced 0.14.0, editor kode, dan codec HTTP sendiri tetap. Satu rancangan berubah: `script-host` di macOS mengunci diri dengan `sandbox_init`, bukan dengan App Sandbox biasa. Hasil per baris ada di [roadmap bagian 2](roadmap.md).

## 2. Yang ternyata keliru

Klaim di laporan uji yang dibatalkan atau dilemahkan oleh ukur ulang:

1. **"Memori aplikasi utama terbatas di 245 MB" (U1).** Keliru. Satu baris script bisa membuatnya memakai 847 sampai 1.200 MB. Uji aslinya mematikan proses sebelum pesan besar itu tiba.
2. **"Semua 5.202 code snippet sama dengan Node" (U1).** Benar hanya untuk 51 request contoh. Pada 1.727 request nyata, 40 dari 18.997 snippet berbeda; 36 di antaranya RestSharp saat host atau port berupa variabel.
3. **"Fitur yang tidak didukung memberi pesan yang jelas" (U1).** Hanya sebagian. `pm.mock`, `pm.state`, dan `pm.message` memberi `TypeError`; `pm.require` memberi "Cannot find package". Sudah dibetulkan di M5.
4. **"Panel kanan berganti tanpa berkedip" (U2).** Keliru. Satu bingkai digambar dengan tata letak lama; di jendela 1.000 px tombol Send terpotong di bingkai itu. Panel yang menutupi juga menutupi tab bar. Terlihat di uji tanpa jendela, belum dihitung di jendela nyata.
5. **"Huruf terakhir selalu tersimpan saat aplikasi ditutup" (U2).** Untuk tombol merah, uji aslinya gagal 27 dari 56 kali. Sebabnya urutan uji, bukan aplikasi: dengan urutan yang wajar, 50 dari 50 tersimpan.
6. **"Memanggil `malloc_zone_pressure_relief` mengembalikan memori" (U3).** Keliru. Panggilan itu mengembalikan 0 MB, dan 323 MB tetap tertahan.
7. **"Mengetik di JSON 2 MB satu baris: p95 11,4 sampai 11,5 ms" (U3).** Tidak andal. Lima dari 14 sesi ukur ulang memberi p95 18 sampai 21 ms. Tidak ada ketikan di atas 50 ms.
8. **"Tidak ada bingkai lambat di penampil 100 MB" (U3).** Tidak terulang. Ada bingkai 25,8 sampai 56,9 ms saat berkas dibuka.
9. **"Tampilan cocok dengan mockup kandidat C" (U2).** Tidak terkonfirmasi. Pemeriksa tidak bisa membuka mockup-nya.
10. **"Semua perbedaan dari Postman sudah terdaftar" (U4).** Satu kasus salah label: dua header yang namanya hanya berbeda huruf besar-kecil. Postman membuang yang pertama; kita mengirim keduanya. Ini perbedaan ke-15.

Tidak diulang saat ukur ulang, jadi belum terkonfirmasi: uji pembanding isolasi tanpa penguncian, uji "penguncian dilepas", dan kebocoran file lewat `std::process::Command` (U1; perintahnya diblokir); layar penuh (U2); kode keychain untuk keadaan terkunci dan build ulang (U5).

## 3. Keputusan yang perlu Anda ketahui

Semua keputusan ini diambil setelah uji dan **belum Anda konfirmasi**. Di dokumen lain tandanya "asumsi, menunggu konfirmasi". Baris yang diawali nama tonggak, misalnya "M5:", adalah pekerjaan yang dijadwalkan di tonggak itu dan belum dikerjakan.

**Mengubah apa yang Anda dapat** (juga di [PRD bagian 10](prd.md), nomor 8 sampai 12)

1. **Memori untuk script.** 512 MB, atau 1 GB bila body respons di atas 20 MB; body terbesar untuk script 50 MB. Pilihan lain: tetap 512 MB, dan script hanya menerima body sampai 25 MB.
2. **14 perbedaan dari Postman** di mesin HTTP diterima, karena di tiap kasus Postman gagal, mengirim yang salah, atau kehilangan data. Daftarnya di [arsitektur bagian 6.3](architecture.md). Perbedaan ke-15 belum diputuskan.
3. **Dua setelan TLS lama** masuk FR-REQ-08, mati sejak awal, dibuat di M6: izinkan TLS 1.0/1.1, dan izinkan server tanpa renegosiasi aman.
4. **Dialog keychain tanpa Developer ID.** Tanpa Apple Developer ID, setiap pembaruan aplikasi diperkirakan memunculkan dialog keychain. Dasarnya: di U5, dengan dialog dimatikan, build yang dibangun ulang ditolak keychain (kode `-25293`). Dialognya sendiri belum pernah terlihat, dan uji itu tidak diulang saat ukur ulang. Ini tidak diputuskan dan diserahkan kepada Anda.
5. **Metode locale di script** (`toLocaleString` dan sejenisnya) berjalan tanpa data locale, dengan satu peringatan di Console per script. Tanggal dan angka bisa berbeda dari Postman. Pustaka `ferrijs-intl` tidak dipakai.

**Script (U1)**

- `script-host` di macOS mengunci diri dengan `sandbox_init`; cadangannya App Sandbox dengan aturan tambahan.
- Batas per pengiriman: Console 5.000 entri dan 16 MB; 10.000 hasil test; 10.000 perubahan variabel; 1.000 `pm.sendRequest`; 32 MB per bingkai. Rinciannya di [arsitektur bagian 5.2](architecture.md).
- M5: pesan "not supported" untuk `pm.mock`, `pm.state`, `pm.message`, dan `pm.require` paket npm. Sudah dibuat.
- M5: pembaca kejadian menghitung anggaran saat mengurai; `pm.sendRequest` paralel dimulai sesuai urutan panggilan. Keduanya sudah dibuat.
- M4: snippet RestSharp dibetulkan, dengan uji atas 1.727 request.

**Tampilan dan jendela (U2, M1)**

- Kolom teks, fokus, dan kunci folder data dibuat sendiri; `sweeten` dan `fs4` tidak dipakai; folder data berizin `0700`.
- Tab memakai label method pendek; lebar minimum tetap 140 px.
- Toast tampil 5 detik, atau 10 detik bila punya tombol; paling banyak 3. Selama sebuah dialog terbuka, toast lama menunggu.
- Baris yang bisa diseret bereaksi saat tombol mouse dilepas. Pil yang tidak muat masuk menu `…`. Di kelompok radio, panah berpindah dan `Space` atau `Enter` memilih.
- Tiap tab mengingat posisi gulir dan fokus; daftar tab punya kolom cari.
- Nilai di atas 16 KiB tampil terpotong; tabel di atas kira-kira 1.000 baris hanya menggambar baris yang terlihat; nama dipotong di 1.024 byte.
- Header macOS, tombol jendela, dan Quit memakai kode AppKit sendiri. Saat tombol ditahan, hanya Undo, Redo, dan Paste yang berulang.
- Batas yang diterima: dikte dan panel Emoji tidak bisa memasukkan teks; panah di teks kanan-ke-kiri mengikuti urutan simpan.
- M1: bingkai lama di 1.196 px dibetulkan; panel yang menutupi mulai di bawah tab bar.
- Quit di Windows dan Linux: `Ctrl Q`. Tipe izin file `GrantedPath` tetap di crate `app`, karena di sana pembuatnya terkunci oleh kompilator.

**Teks besar (U3)**

- Tabel ukuran tetap: editor lengkap sampai 2 MB, tanpa warna sampai 10 MB, hanya bisa dilihat di atasnya. Salin paling banyak 32 MiB; 100.000 hasil cari.
- Editor kode disalin ke repo dengan enam tambalan; isinya di `vendor/iced-code-editor/CHANGES.md`.
- Memori body yang disimpan dan mengetik di baris yang panjang sudah diukur ([PRD bagian 7](prd.md)). Lipatan XML menjadi pekerjaan terpisah.

**HTTP (U4)**

- Codec HTTP/1.1 sendiri tetap; `libcurl` tidak dipakai. Sertifikat sistem dimuat saat aplikasi dibuka.
- urlencoded: key yang sama dikelompokkan; key berupa indeks array ditaruh di depan, seperti di Postman.
- Unduhan yang ditahan dijaga paling lama 10 menit, lalu koneksinya ditutup.
- Sertifikat client yang diminta setelah handshake TLS 1.3 tidak didukung.

**Penyimpanan (U5, M1)**

- Database bernama `data.db`, dengan `synchronous=FULL` dan `fullfsync`. Hapus tuntas ikut membersihkan indeks pencarian. Kueri cari dipotong 16 kata.
- Berkas JSON: BOM dan UTF-16 diterima; UTF-8 yang tidak sah diganti dan dilaporkan; kedalaman paling banyak 1.000 tingkat.
- Keychain dipanggil di thread sendiri. Kunci baru hanya dibuat untuk folder yang belum pernah punya kunci.
- Tanda tangan dari dalam ke luar, tanpa `--deep`; paket diperiksa pada isi `.dmg`.
- M2: duplikat menyegel salinan rahasianya sendiri.
- Draf untuk tab yang tidak dikenal dicoba lagi tanpa batas dan dilaporkan setiap kali. Kode M1 sudah berperilaku begitu; yang menunggu Anda adalah apakah aturan itu tetap.

**Keputusan selama M2 sampai M6** (sudah berlaku di kode; semuanya bisa diubah)

- **Penyimpanan.** Aplikasi tidak mau dibuka bila file datanya hanya bisa dibaca. Quit menunggu penyimpanan paling lama 5 detik, lalu bertanya. Body example paling besar 5 MB dan hanya teks.
- **Impor.** Batasnya 100 MB per berkas dan 200.000 baris; untuk folder 2.000 berkas dan 200 MB. Entri `null` di `item` membuat berkas ditolak. Salinan diberi nama "X Copy". "Replace existing" tidak ditawarkan bila ada beberapa item dengan nama yang sama.
- **Trust.** Pertanyaannya muncul setelah item dipindah atau disimpan, bukan sebelumnya. Item itu tetap bertanda sampai Anda memilih Trust.
- **Script.** Batas waktunya 100 sampai 600.000 ms dan tidak bisa dimatikan. Beberapa script sejenis di satu item digabung saat diubah. Test yang dilewati tidak dihitung di angka lolos/total. `console.clear()` hanya menghapus log script. Bila respons SSE dihentikan pengguna, test tidak berjalan.
- **OAuth 2.0.** Login ditunggu 5 menit. Request token tidak mengikuti redirect. Client tanpa secret tidak mengirim header Basic.
- **Token tersimpan.** Token disimpan per workspace dengan nama, dan request hanya menunjuk ke sana. Token diperbarui bila berakhir kurang dari 10 detik lagi. Bila gagal, request tetap dikirim dengan token lama dan sebuah toast. Token yang dihapus tidak diganti apa pun: request dikirim tanpa token.
- **Filter JSONPath.** Pustakanya ditulis sendiri supaya bisa dihentikan. Spasi di dalam `@[ 0 ]` diterima walau RFC melarangnya di satu tempat. Hasilnya selalu berupa daftar, juga bila hanya satu.
- **Docs.** Deskripsi yang sudah berisi terbuka dalam mode baca. Gambar hanya ditampilkan sebagai tautan.
- **Saran URL.** `Enter` mengirim teks yang diketik; saran baru dipakai setelah ditandai dengan tombol panah atau diklik. Riwayat yang dicari hanya 300 entri terbaru, dan entri dengan request di atas 64 KB dilewati. Method tidak ikut diganti.
- **SSE.** Layar menyimpan 10.000 pesan terbaru atau 20 MB. Setelah Stop, test tidak berjalan.
- **Workspace.** Berpindah menghentikan request yang masih berjalan, setelah bertanya, dan mengosongkan Console. Menghapus workspace tidak bisa dibatalkan. Hanya workspace yang sedang terbuka yang bisa diganti namanya atau dihapus.
- **Pintasan.** Bentrok ditolak; tombolnya tidak dipindahkan otomatis dari perintah lama. Cut, Copy, Paste, dan Select All tetap.
- **Jendela HTML.** `web-host` dikunci dengan `sandbox_init`, bukan App Sandbox. Satu jendela per tab: Preview dan Visualize bergantian di jendela yang sama. Menu klik kanan di dalamnya hanya berisi Copy. WebGL mati, jadi grafik yang membutuhkannya tidak tampil. Bila respons baru bukan HTML, jendela mengatakannya dan tidak menahan halaman lama.
- **Proxy.** Pada mode System, alamat komputer sendiri selalu langsung, dan variabel lingkungan hanya dipakai bila sistem tidak punya proxy. Dengan SOCKS, nama host dicari oleh proxy.
- **Sertifikat client.** Satu per pasangan host dan port. Host yang persis sama didahulukan dari pola.
- **Lisensi.** Untuk pustaka yang menawarkan pilihan, dipakai MIT. Daftar Public Suffix List memakai MPL 2.0.

## 4. Perlu dicoba dengan tangan

Tidak ada orang yang menyentuh jendela selama uji: semua tombol dan gerakan mouse dikirim program uji. Perintah dijalankan dari `/Users/rdirg/Documents/my-project/repost`, kecuali disebut lain.

**Lima menit atau kurang**

1. Hapus folder sisa uji `~/Library/Containers/test.repost-u1-isolation-temp.script-host` lewat Finder. macOS tidak mengizinkan terminal menghapusnya.
2. Periksa folder data yang asli: `ls ~/Library/"Application Support" | grep app.repost`. Catat apa yang muncul.
3. Ingat kembali: apakah pada 24 Desember, sekitar pukul 22.05 sampai 22.35, muncul dialog macOS tentang `script-host`, `runner`, `probe-child`, atau `U1OpenTarget`?
4. Dialog keychain: `spikes/u5-store/scripts/keychain-dialog.sh`. Tiga langkah: tekan Deny; lalu isi password dan tekan Always Allow; pada langkah ketiga tidak boleh ada dialog. Catat teks dialog dan hasil tiap langkah.
5. `open spikes/u2-window/run/U2Window.app`. Salin `→ é 漢` dari kolom URL ke TextEdit; teks harus sampai utuh. Lalu, saat aplikasi lain ada di depan, jalankan `open -n spikes/u2-window/run/U2Window.app` untuk memulai salinan kedua. Tanpa `-n`, macOS hanya mengaktifkan salinan yang sudah berjalan. Salinan kedua harus keluar, dan jendela pertama harus tampil ke depan.

**Sekitar 15 menit: galeri widget**

6. `cargo run -p gallery`, lalu `cargo run -p gallery -- --catalog` dan `cargo run -p gallery -- --catalog --dark`. Bandingkan kedua tema dengan mockup kandidat C, dan gambar di `crates/gallery/out/` dengan mockup dialog dan Settings.
7. Ketik dengan IME macOS (Pinyin, Jepang, Korea) di kolom URL dan di sel tabel. Teks yang belum selesai harus tetap di kolom, jendela pilihan muncul di samping kursor, dan tidak ada yang hilang saat fokus pindah.
8. Di kolom yang sama: pemilih emoji, tombol mati (`⌥ E` lalu `E`), dan menahan tombol untuk huruf beraksen.
9. Gulir sidebar dan tabel dengan trackpad. Seret baris pohon dan tab. Geser kedua pembagi dengan mouse dan perhatikan bentuk kursornya. Lihat tooltip.
10. Buka panel kanan, lalu ubah lebar jendela pelan-pelan melewati 1.196 px. Catat apakah kedipannya terlihat mata.

**Sekitar 15 menit: jendela uji platform**

11. `PROBE_ACTIVE=1 PROBE_LIMIT=300 cargo run -p api-app --example platform_probe`. Jendela menutup sendiri setelah 300 detik. Seret dari bagian header yang kosong. Tekan tombol Search lalu seret: jendela tidak boleh bergerak. Ubah ukuran dari sudut dan lihat apakah tombol merah, kuning, dan hijau melompat.
12. Di jendela itu: ganti tema macOS di System Settings. Jendela harus ikut berganti.
13. Di jendela itu: ketik Mandarin atau Jepang dengan IME di kolom URL dan editor, lalu tekan `⌘S` dan `⌘K`. Pintasan tidak boleh mengetik huruf.
14. Di jendela itu: ketik satu huruf, lalu segera pilih Quit dari Dock. Huruf itu harus ada di `draft.txt`, di folder `app.repost.desktop-probe-<pid>` di dalam `$TMPDIR`.
15. Layar penuh: `PROBE_ACTIVE=1 PROBE_SCENARIO=fullscreen cargo run -p api-app --example platform_probe`, lalu baca baris PASS dan FAIL.

**Lebih lama, atau butuh alat lain**

16. Ulangi nomor 14 dengan logout yang sebenarnya.
17. Keyboard fisik, di jendela nomor 11: pintasan yang memakai Shift, `⌃ Tab`, dan satu tata letak non-US.
18. Uji "penguncian dilepas": `cd spikes/u1-isolation && packaging/build-variants.sh && packaging/attack-all.sh && packaging/sign-nested.sh`. Yang diharapkan: baris `REFUSED` dengan kode keluar 77, dan `DIED: signal: 9` untuk tanda tangan yang rusak. Uji pembanding tanpa penguncian tidak termasuk di skrip ini; uji itu juga belum diulang.
19. Izin jaringan lokal: `cd spikes/u4-http && cargo run --release -p bench -- lan-probe <ip:port perangkat di jaringan Anda>`, dari terminal yang belum punya izin itu. Pilih Don't Allow dan catat `errno`. Lalu izinkan dan jalankan lagi.
20. Setelah Mac ini dinyalakan ulang: buka aplikasi dari `out/Repost-0.1.0.dmg` sebelum yang lain, dan catat berapa lama jendelanya muncul.
21. Bila aplikasi akan dibagikan: buka `.dmg` yang sama di Mac lain yang menerimanya lewat unduhan. Catat apa kata Gatekeeper.
22. Pilihan, di komputer yang memakai proxy atau PAC: `cd spikes/u4-http && cargo run --release -p bench -- system-proxy`.
23. Pilihan: izinkan pembacaan laporan crash `script-host*` di `~/Library/Logs/DiagnosticReports`. Hanya penting bila cadangan App Sandbox dipakai.
24. Editor kode: IME, salin dan tempel dengan aplikasi lain, tata letak non-US (`{ } [ ] @ | \` di tata letak Jerman), dan menggulir 100 MB dengan trackpad. Pakai aplikasinya sendiri: tab Body dengan raw, dan respons yang besar.

25. Jendela HTML: kirim request ke halaman web mana pun, lalu tekan Preview di baris format. Periksa `⌘C`, `⌘W`, memperbesar dengan dua jari, dan bahwa klik pada tautan tidak berakibat apa-apa. Kirim lagi saat jendelanya terbuka: isinya harus berganti di tempat.

## 5. Belum diuji

- **Windows dan Linux.** Tidak ada uji yang dijalankan di sana. Kode platform Windows baru dikompilasi; Linux belum pernah.
- **Mac lain.** Mac bersih, macOS 14 atau 15, Mac Intel, Developer ID, dan notarisasi.
- **Mati listrik** saat menulis. Yang diuji hanya proses yang dimatikan paksa.
- **Tangan dan mata orang.** IME yang sebenarnya, dikte, trackpad, keyboard fisik, layar 60 Hz, menyeret jendela, Quit dari Dock, logout, dan tema di System Settings.
- **Dialog keychain** yang sebenarnya, tombol Deny, dan keychain yang terkunci, pada build bertanda tangan.
- **Paket.** `script-host` dan `web-host` di dalam `.dmg` aplikasi jadi sudah dijalankan dan terbukti terkunci. Yang belum: membuka `.dmg` itu dari Finder, dan mengukur pembukaan setelah komputer dinyalakan ulang.
- **iced versi pengembangan.**
- **Jaringan.** Izin jaringan lokal; proxy sistem dan berkas PAC yang benar-benar disetel di macOS (mesin PAC-nya sudah diuji dengan pengaturan tiruan); deteksi proxy otomatis; sertifikat client terhadap IIS; lama tahan nginx dan Kestrel.
- **Jendela HTML di luar Mac ini.** U6 dijalankan di satu Mac dengan tanda tangan ad hoc. Windows dan Linux belum punya jendela ini, jadi Preview HTML dan Visualize tidak ditawarkan di sana.
- **Lipatan di dalam editor kode.**
- **Angka waktu di komputer yang tenang.**
