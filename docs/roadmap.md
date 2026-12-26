# Roadmap

Status: disetujui untuk dikerjakan · 24 Desember 2026 · Direvisi untuk Rust + iced · Langkah 2 selesai dijalankan pada 25 Desember 2026; hasilnya menunggu tinjauan Anda

Dokumen terkait: [PRD](prd.md) · [Spesifikasi UI](ui-spec.md) · [Arsitektur](architecture.md) · [Model data](data-model.md)

**Hasil uji teknis:** [ringkasan satu halaman](spike-results.md#hasil-uji-teknis). Bacalah itu lebih dulu. Isinya: hasil U1 sampai U5, klaim yang ternyata keliru, keputusan yang menunggu konfirmasi Anda, dan daftar yang perlu dicoba dengan tangan.

## 1. Urutan besar

```mermaid
flowchart LR
  A["Langkah 1<br/>Dokumen"] --> B{"Persetujuan<br/>Anda"}
  B --> C["Langkah 2<br/>5 uji teknis"]
  C --> D{"Hasil uji<br/>ditinjau"}
  D --> E["Fase 1<br/>M1 sampai M6"]
  E --> F["Fase 2"] --> G["Fase 3"]
```

Dokumen ini tidak memuat perkiraan waktu. Perkiraan baru masuk akal setelah uji teknis selesai, karena hasilnya bisa mengubah besar pekerjaan. Kolom "Ukuran" hanya perbandingan antar-tonggak (S, M, L).

Dibanding rancangan Electron, uji teknis bertambah dari tiga menjadi lima. Penyebabnya: mesin HTTP, sejumlah widget, dan penghubung sandbox Postman kini kita buat sendiri.

## 2. Langkah 2: uji teknis

Kode uji bersifat sekali pakai dan disimpan di `spikes/`. Semuanya dijalankan di macOS Apple Silicon. Angka di bawah adalah usulan; bila perlu diubah, ubah sebelum mengukur. "Lancar" berarti 95% bingkai di bawah 16,7 ms tanpa jeda di atas 100 ms, dan ketikan tampil paling lambat 50 ms.

**U1 dan U2 dikerjakan lebih dulu**, karena hasilnya bisa mengubah rancangan. U3 sampai U5 menyusul.

**Cara membaca kolom "Hasil".** Kelima uji dijalankan pada 24 dan 25 Desember 2026, lalu diukur ulang oleh dua pemeriksa terpisah. Kolom itu memakai empat kata: lulus, sebagian, gagal, dan belum diuji. Bila laporan uji dan ukur ulang berbeda, yang ditulis adalah hasil ukur ulang. Komputer uji tidak sedang tenang (build lain berjalan, layar terkunci), jadi semua angka waktu bersifat sementara dan diukur lagi di M6. Windows dan Linux belum diuji di baris mana pun.

### U1. Sandbox Postman di dalam Rust

Ini risiko terbesar. Belum ada aplikasi lain yang melakukannya, dan kecocokan script adalah alasan utama membuat aplikasi ini.

| Yang diuji | Lulus bila | Hasil |
|---|---|---|
| Sandbox `postman-sandbox` 6.9.0 dimuat tanpa diubah di QuickJS | Tidak ada galat, dan sandbox menjawab `ping`. **Bila langkah ini gagal, uji lain di U1 tidak dilanjutkan** | **Lulus.** Sandbox menjawab `ping` dan siap 41 sampai 48 ms setelah proses dimulai. Berkasnya sama persis dengan isi paket npm |
| Uji unit milik `postman-sandbox` | Semua yang lolos di Chrome juga lolos di sini, kecuali daftar tertulis yang terbatas pada fitur web yang tidak ada | **Lulus.** 359 lolos, 10 ditunda, 1 gagal; di Chrome 360 lolos. Satu-satunya selisih: `Intl` tidak ada di QuickJS |
| Urutan script pada collection tiga tingkat | Isi Console, hasil test, variabel akhir, dan request yang terkirim sama dengan rekaman `postman-runtime` 7.57.0 | **Lulus.** 159 dari 159 kejadian sama urutannya; 2 selisih hanya kata-kata satu galat sintaks. Di collection lain, dua `pm.sendRequest` paralel tertukar pada 5 dari 20 kali jalan; itu pekerjaan M5 |
| Script tanpa akhir: perulangan, rantai promise, timer, regex, memori | Berhenti paling lambat 1 detik setelah batas; UI tetap menjawab; pengiriman berikutnya normal | **Sebagian.** 34 dari 34 berhenti, dan pengiriman berikutnya normal. Yang paling lambat berhenti setelah 11,01 detik pada batas 10 detik, 10 ms di atas syarat. "UI tetap menjawab" belum diuji, karena uji ini tanpa UI |
| Perulangan yang memanggil `console.log`, `pm.environment.set`, dan `pm.sendRequest` | Memori aplikasi utama tetap terbatas, dan angka batasnya dicatat | **Sebagian.** Log dibatasi dengan benar: dari 100.000 baris, 5.000 disimpan. Tetapi memori aplikasi utama naik sampai 847 MB dan 1.200 MB dari satu bingkai 32 MB, 3 dari 3 kali. Angka 245 MB di laporan uji keliru. Perbaikannya di M5 |
| Isolasi macOS, pada build bertanda tangan | Program uji di dalam `script-host` gagal membaca file pengguna dan folder data aplikasi, membuka koneksi TCP atau UDP, mencari DNS, membaca kunci rahasia aplikasi, membuka aplikasi lain atau URL, dan membaca lingkungan aplikasi utama. Program lain yang dijalankannya juga gagal. Akses clipboard dicoba dan hasilnya dicatat | **Lulus.** 32 dari 32 percobaan ditolak dan 0 lolos, terulang saat ukur ulang. Clipboard tidak terjangkau. Batasnya: tanda tangan ad hoc dan satu Mac. 10 dari 32 baris bersumber dari satu sebab, dan 7 baris dihitung ditolak dari jawaban selain "tidak diizinkan". Uji pembanding tanpa penguncian tidak diulang saat ukur ulang |
| Penguncian sengaja dilepas | `script-host` menolak bekerja | **Sebagian.** Dijalankan pada cadangan App Sandbox: tanpa izinnya `script-host` menolak dengan kode keluar 77, dan dengan tanda tangan rusak ia langsung dimatikan macOS. Hanya pembuat uji yang menjalankannya; saat ukur ulang perintahnya diblokir. Perlu dijalankan sekali dengan tangan |
| Kecepatan | Script kosong kurang dari 50 ms; pertama kali kurang dari 500 ms (NFR-09). JSON 5 MB kurang dari 500 ms, dan 50 MB kurang dari 5 detik di bawah batas memori. Bila hanya yang 50 MB gagal, U1 tetap lolos dan batas body untuk script diturunkan | **Lulus**, kecuali bagian 50 MB. Script kosong 0,7 sampai 1,2 ms; pertama kali 38 sampai 40 ms (361 ms untuk program yang baru dibangun; laporan uji mencatat sampai 514 ms, di atas batas 500 ms, dan angka itu tidak terulang saat ukur ulang). JSON 5 MB: 60 sampai 62 ms. JSON 50 MB: 0,53 detik bila diurai satu kali; dengan pemeriksaan yang lazim hanya 25 MB yang lolos di 512 MB. Dengan 1 GB, 50 MB lolos dalam 0,97 detik |
| Kriptografi di script | HMAC-SHA256 1 MB kurang dari 1 detik, AES 1 MB kurang dari 2 detik, tanda tangan RSA-2048 kurang dari 3 detik | **Lulus.** HMAC-SHA256 0,32 sampai 0,33 detik; AES dengan kunci langsung 0,28 sampai 0,33 detik; tanda tangan RSA-2048 0,48 sampai 0,60 detik |
| `Intl` lewat `ferrijs-intl` | Tanggal, angka, dan zona waktu untuk `id-ID` dan `en-US` sama dengan Node. Bila tidak layak, crate tidak dipakai dan peringatan di Console tetap berlaku; U1 tetap bisa lolos | **Gagal.** 1.039 dari 1.125 hasil sama dengan Node; 86 berbeda. Crate tidak dipakai, dan peringatan di Console tetap berlaku |
| Pemakaian nyata | Script di paling sedikit 100 collection berlisensi terbuka dipindai tanpa dijalankan. Dicatat berapa yang memakai `Intl`, `crypto.subtle`, `RegExp.$1`, dan template Visualize yang memuat pustaka dari CDN | **Lulus.** 390 collection dari 192 repositori dipindai; 240 berscript. `Intl` 0, `RegExp.$1` 0, pustaka dari CDN 0, `crypto.subtle` 5 (satu repositori), `toLocale*` 1 |
| `postman-code-generators` di mesin yang sama | Hasilnya sama dengan di Node untuk 8 bahasa di FR-GEN-01 | **Sebagian.** 5.202 dari 5.202 snippet sama pada 51 request contoh. Pada 1.727 request nyata: 18.957 dari 18.997 sama; 36 dari 40 selisihnya snippet RestSharp. Perbaikannya di M4 |

**Bila gagal:** cadangannya di [arsitektur bagian 7.6](architecture.md), yaitu V8, lalu Node khusus script. Keduanya mengubah ukuran aplikasi, jadi dibawa ke Anda dulu. Kegagalan isolasi tidak diselesaikan dengan mengganti mesin; script tidak dirilis di sistem itu.

**Kesimpulan U1:** sebagian. Dari 12 baris di atas, 7 lulus, 4 lulus sebagian, dan 1 gagal. Sandbox dimuat tanpa diubah di macOS, jadi QuickJS tetap dipakai dan cadangan tidak diperlukan. Isolasi lolos dengan `sandbox_init`, bukan dengan App Sandbox biasa; uji pembandingnya, yang berjalan tanpa penguncian, tidak diulang saat ukur ulang. Yang gagal hanya `ferrijs-intl`, dan itu tidak menggagalkan U1. Tiga pekerjaan baru muncul: batas memori pembaca kejadian (M5), snippet RestSharp (M4), dan urutan `pm.sendRequest` paralel (M5).

### U2. Fondasi iced

| Yang diuji | Lulus bila | Hasil |
|---|---|---|
| iced 0.14.0 dibanding versi pengembangan | Semua uji dijalankan di 0.14.0. Di versi pengembangan hanya yang memakai widget bawaan, karena editor kode belum bisa dibangun di sana. 0.14.0 tetap dipakai kecuali ada uji yang gagal di sana, lolos di versi pengembangan, dan tidak bisa kita perbaiki sendiri | **Belum diuji** untuk versi pengembangan. Semua uji dijalankan di 0.14.0, dan tidak ada yang gagal karena iced, jadi 0.14.0 tetap dipakai |
| Pintasan saat kursor ada di kolom teks atau editor | `⌘K`, `⌘S`, `⌘F`, dan `⌘Enter` menjalankan perintah dan tidak mengetik apa pun, juga saat dialog terbuka. Dengan menu macOS terpasang, `⌘C`, `⌘V`, `⌘X`, dan `⌘Z` bekerja tepat satu kali di kolom dan editor | **Lulus.** 9 dari 9 lewat menu dan 8 dari 8 tanpa menu; salin, tempel, potong, dan undo 50 dari 50; 0 dari 60 huruf terakhir hilang. Tombolnya dikirim program uji, belum ditekan orang |
| Panel kandidat C | Tiga panel dengan radius 10 px di atas warna dasar: saat digulir, isinya tidak menutupi sudut. Celah 8 px bisa digeser. Panel kanan berganti antara mendorong dan menutupi tanpa berkedip | **Sebagian.** Sudut: 752.640 piksel tepi tidak berubah selama 60 langkah gulir. Celah bisa digeser (mouse tiruan). Berganti mendorong dan menutupi **tidak** lolos: satu bingkai digambar dengan tata letak lama (79.186 dari 952.000 piksel berbeda), dan panel yang menutupi masih menutupi tab bar. Bingkai lama itu terlihat di uji tanpa jendela, belum dihitung di jendela nyata. Perbaikannya di M1 |
| Header sebagai bilah judul macOS | Jendela bisa diseret dari header, klik dua kali memperbesar satu kali saja, layar penuh berjalan, dan tombol jendela tidak menutupi isi header | **Sebagian.** 12 dari 12 pemeriksaan: klik dua kali memperbesar satu kali, dan tombol jendela bergeser 0 px. Menyeret jendela belum pernah terlihat, karena panggilannya hanya dihitung. Layar penuh tidak diulang pada kode terakhir |
| Fokus keyboard | `Tab` dan `F6` mencapai tombol, tab, rail, dan sidebar; cincin fokus terlihat di tombol utama dan di baris yang berimpit, di kedua tema; `Tab` tidak keluar dari dialog | **Lulus.** 7 dari 7 uji di kedua penggambar: 60 perhentian `Tab`, `F6` melewati 8 area, dialog menahan `Tab`. Cincin fokus diperiksa per piksel di kedua tema |
| `VarInput` | `{{variabel}}` berwarna, popover muncul, undo bekerja, dan mengetik bahasa Mandarin serta Jepang tidak merusak teks, juga di editor kode | **Sebagian.** Warna, popover (meleset paling banyak 1 px), dan undo lulus. Mandarin dan Jepang baru diuji dengan IME tiruan; IME nyata belum dicoba, juga di editor kode |
| Pindah tab | Kursor dan undo tidak berpindah ke tab lain | **Lulus.** 2 uji di kedua penggambar: kursor, undo, seretan, dan teks IME yang belum selesai tidak pindah ke tab lain |
| Teks campuran di JetBrains Mono NL, pada build rilis | Huruf Mandarin, Arab, dan emoji **tampil** dan tidak membuat aplikasi mati. Bila hilang, font cadangan disertakan | **Lulus** di macOS. 0 huruf hilang untuk Mandarin, Jepang, Korea, Arab, Ibrani, Thai, Hindi, dan emoji; aplikasi tidak mati. Font cadangan tidak perlu disertakan |
| Menyalin `→`, `é`, dan huruf Mandarin ke aplikasi lain | Teks sampai utuh. Ada laporan bahwa iced 0.14 merusaknya di macOS; bila benar, clipboard ditulis oleh kode kita | **Sebagian.** 10 byte yang ditulis sama persis dengan sumbernya, dan kerusakan yang dilaporkan tidak muncul. Tetapi ujinya memakai papan klip privat; menyalin ke aplikasi lain belum dicoba |
| Tema mengikuti sistem | Aplikasi ikut berganti saat tema macOS diubah, dan pilihan terang atau gelap tetap terkunci | **Sebagian.** 7 dari 7 pemeriksaan, dengan perubahan tema yang ditiru dari dalam aplikasi. Tema di System Settings belum pernah diganti |
| Tabel key-value 100 baris dan sidebar 2.000 baris, digambar seperti kandidat C (chip dan radius) | Digulir dan diketik dengan lancar | **Lulus** dengan wgpu. Sidebar di jendela: p95 9,2 ms per bingkai, 0 dari 120 bingkai di atas 17,7 ms. Tabel: dari tombol ke layar p95 6,8 ms, paling lama 20,6 ms; gulir tabel hanya diukur tanpa jendela (p95 0,17 ms). Dengan penggambar tiny-skia, gulir sidebar p95 18,5 ms, di atas 16,7 ms. Gulirannya dikirim program uji, bukan trackpad |
| Menutup aplikasi lewat `⌘Q`, Dock, dan logout | Draf terakhir tersimpan | **Sebagian.** Huruf terakhir tersimpan 12 dari 12 kali untuk tiap jalur ini: menu, perintah terminate, Dock, dan logout. Tanpa cegatan hanya `ab` dari `abc`. Untuk tombol merah, uji aslinya kehilangan huruf itu pada 27 dari 56 kali karena urutan ujinya; dengan urutan yang wajar, 50 dari 50 tersimpan. Dock dan logout ditiru dari dalam proses; yang sebenarnya belum dicoba |

**Bila gagal:** tergantung barisnya. Untuk `VarInput`, langkah pertama adalah kolom berwarna tanpa popover. Untuk header, bilah judul bawaan dipakai di atasnya. Untuk sudut panel, radiusnya diperkecil. Untuk yang lain, versi iced ditinjau lagi.

**Kesimpulan U2:** tidak ada cadangan di atas yang perlu dipakai. iced 0.14.0 cukup, tetapi header, menu, dan Quit butuh kode AppKit kita sendiri. Enam baris baru terbukti sebagian. Lima di antaranya karena tidak ada orang yang menyentuh jendelanya: semua tombol dan gerakan mouse dikirim program uji. Satu lagi, panel kanan, karena memang ada cacat yang dibetulkan di M1. Batas yang diketahui: dikte macOS dan panel Emoji & Symbols tidak bisa memasukkan teks.

### U3. Teks besar dan editor

| Yang diuji | Lulus bila | Hasil |
|---|---|---|
| `BigTextView` dengan JSON 100 MB, dan 100 MB dalam satu baris | Bergulir lancar, bisa mencari dan menyalin; memori kembali turun setelah tab ditutup | **Sebagian.** Gulir p95 8,7 sampai 9,3 ms; cari 1,6 sampai 120 ms; salin 30 MB dalam 2,6 sampai 4,9 ms. Saat berkas dibuka ada bingkai 25,8 sampai 56,9 ms. Untuk body dari file, memori turun tetapi tidak sampai nilai awal: 82 MB sebelum dibuka, puncak 160 MB, 101 sampai 124 MB setelah ditutup, dan rata di sekitar 140 MB selama 36 kali buka-tutup. Untuk body di memori, memori **tidak** turun: 323 MB tersisa setelah 60 kali buka-tutup. Itu pekerjaan M2 |
| JSON 10 MB dalam satu baris | Dirapikan tanpa membekukan UI | **Lulus.** 23 ms di thread pekerja; di jendela 26 sampai 33 ms, dan satu kali 226 ms. Bingkai terpanjang selama itu 9,7 ms |
| Editor kode | Mengetik di JSON 2 MB tetap lancar. Bila tidak, batas di [arsitektur bagian 10](architecture.md) diturunkan; di bawah 500 KB dianggap gagal, dan cadangannya `text_editor` iced dengan undo sendiri | **Sebagian.** JSON 2 MB berbaris banyak: 9,4 sampai 10,6 ms per ketikan. JSON 2 MB dalam satu baris: p95 11,3 sampai 21,0 ms tergantung sesi; 5 dari 14 sesi ukur ulang melewati 16,7 ms. Tidak ada ketikan di atas 50 ms. Batas 2 MB tetap dan diukur lagi di M2. Hanya lolos dengan salinan editor yang ditambal |

**Bila gagal:** batas ukuran tampilan diturunkan dan angkanya diperbarui di PRD.

**Kesimpulan U3:** batas ukuran tidak diturunkan sekarang. Dua hal dibawa ke M2: memori untuk body yang disimpan di memori, dan mengetik di JSON 2 MB dalam satu baris. Keduanya, dan lipatan XML, sudah selesai di M2.

### U4. Mesin HTTP

| Yang diuji | Lulus bila | Hasil |
|---|---|---|
| Codec HTTP/1.1 | Header dengan huruf campuran, ganda, dan berselang-seling, serta path dengan `..` dan `%2F`, sampai di server persis seperti yang ditulis | **Lulus.** Byte sampai persis seperti ditulis, 6 dari 6 kali, juga dengan perekam terpisah (7 path, masing-masing 15 header) |
| Perbandingan dengan `postman-runtime` | Tidak ada perbedaan selain daftar di [arsitektur bagian 6.3](architecture.md) | **Sebagian.** 237 dari 260 kasus sama. 14 jenis perbedaan baru diterima sebagai asumsi; 1 jenis lagi belum diputuskan. Kasus acak: 9.994 dari 10.000 sama |
| OpenSSL | Bisa dibangun dan ditandatangani. Server TLS 1.0, server tanpa renegosiasi aman, sertifikat client (juga yang diminta lewat renegosiasi), dan file PFX lama diuji; yang tidak didukung dicatat | **Lulus.** OpenSSL 4.1.0 dibangun dalam 45 sampai 50 detik dan ditandatangani ad hoc. TLS 1.0, server tanpa renegosiasi aman, sertifikat lewat renegosiasi TLS 1.2, dan PFX lama bekerja. Server tanpa renegosiasi aman itu server uji buatan sendiri, bukan server lama yang sebenarnya. Tidak didukung: sertifikat yang diminta setelah handshake TLS 1.3. Developer ID dan IIS belum dicoba |
| Kecepatan dan memori | Tambahan waktu ke localhost di bawah 50 ms (NFR-02). Unggahan form-data 1 GB tidak menaikkan memori lebih dari 50 MB | **Lulus.** Tambahan waktu 0,08 ms (HTTP) dan 0,7 ms (HTTPS). Unggahan 1 GB menaikkan memori paling banyak 1,3 MB. Syaratnya: sertifikat sistem dimuat saat aplikasi dibuka; tanpa itu request HTTPS pertama 77 sampai 85 ms |
| Pembatalan | 100 request dibatalkan tanpa hasil terlambat. Request yang dibatalkan saat persiapan tidak pernah sampai ke server uji | **Lulus.** 399 sampai 400 dari 400 request dibatalkan per sesi, tanpa hasil terlambat. 38 sampai 48 per sesi dibatalkan sebelum terkirim, dan tidak satu pun sampai ke server |
| Menahan lalu melanjutkan unduhan besar | Diketahui berapa lama server umum mempertahankan koneksi (FR-RES-07) | **Lulus.** Ditahan 900 detik: 4 dari 6 server melanjutkan sampai lengkap; Apache (Timeout 60) dan Node (30 detik) memutus di sekitar 13,6 MB. Dengan bacaan kecil dari Engine, 6 dari 6 lengkap setelah 300 detik. nginx dan Kestrel belum diukur |
| Proxy sistem dan berkas PAC | Hasil `HTTPS` dan `SOCKS5` di PAC dipakai, bukan dilewati diam-diam | **Sebagian.** Hasil `HTTPS` dan `SOCKS5` dipakai, tetapi PAC-nya dijawab penilai tiruan. Proxy sistem hanya terbaca "tanpa proxy" dalam 0,29 sampai 0,51 ms, karena komputer uji tidak memakai proxy |
| Izin jaringan lokal macOS | Kode galat saat izin ditolak dicatat | **Belum diuji.** Butuh dialog izin dan satu perangkat di jaringan lokal |

**Bila codec gagal:** pindah ke `libcurl` di balik antarmuka yang sama.

**Kesimpulan U4:** codec sendiri lolos, jadi `libcurl` tidak diperlukan. Perbandingan dengan Postman baru selesai setelah Anda memutuskan 14 perbedaan yang ditemukan, ditambah satu yang belum diputuskan.

### U5. Penyimpanan dan paket

| Yang diuji | Lulus bila | Hasil |
|---|---|---|
| Collection 2.000 request | Terbuka di bawah 1 detik (NFR-03) | **Lulus.** 2.240 baris siap dalam 1,5 sampai 2,5 ms; 13 sampai 15 ms bila berkasnya belum ada di memori sistem, dan 105 sampai 110 ms untuk berkas 102 MB. Di kode M1: 229 ms untuk database 106 MB. Yang diukur adalah salinan berkas yang belum dibaca sistem, bukan komputer yang baru dinyalakan. Menggambar sidebar tidak termasuk |
| Proses dimatikan paksa saat menulis | Database tetap utuh, draf hilang paling banyak 2 detik (NFR-04) | **Lulus.** 2.240 kali dimatikan, 0 kerusakan; ketikan yang hilang paling lama 1.012 ms. Sebelum diperbaiki: sampai 3.048 ms. Mati listrik belum diuji |
| Dua salinan aplikasi dibuka bersamaan | Salinan kedua keluar tanpa mengubah data | **Lulus.** 20 dari 20 salinan kedua keluar; 5 berkas tidak berubah; paling lambat 7 ms |
| Pohon JSON | Semua berkas contoh kembali sama setelah diimpor dan diekspor, termasuk angka panjang dan kunci ganda | **Lulus.** 420 dari 445 berkas kembali sama. Sisanya 25 berkas berisi komentar dan juga ditolak Node. 200.000 masukan acak: 0 yang berbeda dari Node |
| Keychain | Perilaku build tanpa tanda tangan, build ulang, pengguna menekan Deny, keychain terkunci, dan kunci yang hilang dicatat. Tidak ada kunci baru yang dibuat secara keliru | **Sebagian.** Dengan dialog dimatikan: kunci dibuat dan dibaca dalam 14 ms; terkunci memberi `-25293`, hilang `-25300`, build ulang `-25293`. Dari 24 kombinasi, kunci baru hanya dibuat untuk folder yang belum pernah punya kunci. Kode untuk keadaan terkunci dan build ulang tidak diukur ulang. Deny hanya ditiru di dalam kode uji. Dialog yang sebenarnya belum dicoba |
| Paket `.dmg` | Terbuka di macOS bersih bila aplikasi akan dibagikan ([PRD bagian 10](prd.md) nomor 5); bila tidak, cukup di komputer Anda. `script-host` di dalam paket jadi lolos pembuktian penguncian. Waktu buka di bawah 3 detik (NFR-01); ukuran dan memori dicatat | **Sebagian.** Pemeriksaan paket lolos pada isi `.dmg`. Pembukaan pertama 1,1 sampai 1,3 detik; `.app` 7.972 KB; memori 115 sampai 123 MB. Belum dicoba: Mac bersih, pembukaan setelah komputer dinyalakan ulang, dan pembukaan dari Finder. `script-host` di dalam paket belum pernah dijalankan |

**Kesimpulan U5:** penyimpanan lolos. Yang tersisa butuh orang atau Mac lain: dialog keychain, `.dmg` di Mac bersih, dan mati listrik.

**Hasil Langkah 2:** satu halaman ringkasan di `docs/spike-results.md`, dan dokumen lain diperbarui sesuai temuan. Keduanya sudah dikerjakan pada 25 Desember 2026.

### U6. Jendela HTML

Dijalankan pada 26 Desember 2026, sebelum FR-RES-11 dan FR-SCR-06. Halaman ujinya mencoba keluar lewat gambar, CSS, font, `fetch`, WebSocket, form, tautan, iframe, `meta refresh`, prefetch, dan WebRTC, lalu mencoba membuka `file://` dan memanggil aplikasi lain.

| Yang diuji | Lulus bila | Hasil |
|---|---|---|
| Pembanding tanpa perlindungan | Percobaannya sampai ke server uji | **Ya.** 41 jalan keluar dengan JavaScript hidup, 2 sampai 4 pencarian DNS, 11 sampai 21 paket UDP |
| Semua lapisan terpasang, JavaScript mati dan hidup | Tidak ada satu koneksi atau pencarian DNS pun | **Lulus.** 0 koneksi, 0 paket UDP, 0 pencarian DNS dalam 10 dari 10 kali |
| Kode di dalam proses `web-host` | Gagal membaca file pengguna, menulis, membuka koneksi, dan menjalankan program | **Lulus** |
| Isi tampil tanpa izin jaringan | Teks, CSS, gambar `data:`, canvas, dan SVG tampil | **Lulus** |
| Grafik dengan Lockdown Mode | Canvas dan SVG tampil | **Lulus.** WebGL mati |

**Kesimpulan U6:** lolos di macOS, dengan tanda tangan ad hoc di satu Mac. Jendelanya memakai `sandbox_init`, bukan App Sandbox seperti rancangan awal. Windows dan Linux belum diteliti. Rincian lapisannya ada di [arsitektur bagian 12](architecture.md).

## 3. Fase 1

Setiap tonggak menghasilkan aplikasi yang bisa dipakai, sehingga pekerjaan bisa berhenti di mana saja tanpa sisa setengah jadi.

| Tonggak | Yang bisa dilakukan setelahnya | Kebutuhan PRD | Ukuran |
|---|---|---|---|
| **M1. Fondasi UI dan penyimpanan** | Membuka aplikasi, membuat collection dan request, menyimpannya, bekerja dengan tab, berganti tema | FR-APP-01 s.d. 06, FR-APP-09, FR-COL-01, NFR-04 | L |
| **M2. Request dasar** | Mengirim request HTTP dan membaca respons | FR-REQ-01 s.d. 05, FR-REQ-08, FR-AUTH-01, FR-RES-01 s.d. 04, FR-RES-06 s.d. 09, FR-CON-01, FR-HIS-01, FR-COK-01, NFR-10 | L |
| **M3. Collection dan variabel** | Mengatur collection dan berganti environment | FR-COL-02 s.d. 04, FR-AUTH-02, FR-VAR-01 s.d. 05, FR-ENV-01, FR-ENV-02 | L |
| **M4. Impor, ekspor, snippet** | Memindahkan collection dari Postman | FR-IMP-01 s.d. 03, FR-EXP-01, FR-EXP-02, FR-GEN-01 | M |
| **M5. Script** | Menjalankan collection lama beserta test-nya | FR-SCR-01 s.d. 05, FR-COK-02, NFR-05, NFR-09 | L |
| **M6. OAuth, jaringan, pemantapan** | Memakai aplikasi di jaringan kantor | FR-AUTH-03, FR-NET-01, FR-NET-02, NFR-01 s.d. 03, NFR-06 s.d. 08 | M |

**Urutan di dalam M1.** Komponen dasar dibuat sebelum layar, karena iced tidak menyediakannya dan mengubahnya belakangan menyentuh semua layar:

1. Token warna, chip method, font, dan ikon, dengan satu galeri widget untuk memeriksanya di kedua tema dan uji otomatis untuk kontras.
2. Daftar perintah dan penangkap pintasan.
3. Fokus keyboard dan `F6`.
4. Kolom teks dengan undo, redo, salin, tempel, dan IME.
5. Popover, menu, dialog, dan toast.
6. Panel dan pembaginya, rail dan strip, daftar panjang, sidebar dengan geser dan lepas, deretan tab, lalu panel kanan yang mendorong atau menutupi.
7. Kunci folder data, penyimpanan, draf, pemulihan, dan hapus dengan Undo.

**Keadaan M1** (25 Desember 2026). Selesai: sidebar, tab, halaman request, collection, dan folder, palette, Settings, draf, dan pemulihan, termasuk pemeriksaan tampilan terhadap gambar kandidat C dan pemeriksaan ketahanan. Semua pemeriksaan dengan tangan masih terbuka. Katalog galeri widget menjadi uji gambar; gambar acuannya ada di `crates/gallery/tests/snapshots`, per penggambar, dan dibuat ulang dengan `UPDATE_SNAPSHOTS=1` pada kedua penggambar.

**Keadaan M2** (25 Desember 2026). Selesai dan tersambung ke jendela: mengirim request, body, auth dasar, respons, Console, cookie, riwayat, dan rahasia terenkripsi. Beautify ikut dibuat di sini. "Send and download" di menu Send menyusul pada 26 Desember 2026. Ujinya menemukan cacat pada respons di atas batas ukuran: jendela tetap menulis "Sending" sampai 10 menit, sehingga "Load more" dan "Save full response" tidak bisa dipakai. Cacat itu sudah dibetulkan. Memori di jendela nyata: sekitar 126 MB saat baru dibuka dan 50 MB setelah empat detik, juga dengan 2.000 request tersimpan.

**Keadaan M3** (25 Desember 2026). Selesai: environment, globals, variabel collection, warna dan popover variabel, autocomplete, "Set as variable", variabel secret, example, auth yang diwariskan, panel Variables, dan "Restore last deleted". Uji otomatisnya ada di `crates/app/tests/variables.rs`, `variables_in_body.rs`, `examples.rs`, dan `visual.rs`. Popover, autocomplete, dan "Set as variable" di dalam editor body menyusul pada 26 Desember 2026.

**Keadaan M4 dan M5** (25 Desember 2026). Selesai dan tersambung ke jendela: impor, ekspor, cURL, panel Code, tab Scripts, Test Results, dialog Trust, log script di Console, dan daftar domain untuk script. Uji otomatisnya ada di `crates/app/tests` dan `bins/script-host/tests`. "UI tetap menjawab selama script berjalan" diukur pada 26 Desember 2026 di aplikasi jadi tanpa jendela: selama perulangan tanpa akhir, banjir log, 10.000 test, atau 9.000 perubahan variabel, setiap huruf yang diketik diproses dalam paling lama 2,2 ms (nilai tengah 0,2 sampai 0,3 ms). Ujinya ada di `crates/app/tests/script_runs.rs`. Yang tersisa: impor dan ekspor bolak-balik dengan aplikasi Postman yang sebenarnya.

**Keadaan M6** (25 Desember 2026). Selesai dan tersambung ke jendela: OAuth 2.0 lewat browser sistem, proxy (sistem, manual, dan PAC), sertifikat client per host, dua setelan TLS lama, dan halaman Proxy, Certificates, serta About dengan daftar lisensi. NFR-01 sampai NFR-03, NFR-06, dan NFR-08 sudah diukur di aplikasi jadi ([PRD bagian 7](prd.md)). Paket `.app` dan `.dmg` dibuat dengan satu perintah (`tools/package/package.sh`), lengkap dengan ikon buatan sendiri, dan diperiksa otomatis. Yang tersisa butuh komputer atau tangan lain: membaca proxy sistem di komputer yang memakainya, mengukur di Mac paling lambat yang didukung, dan mencatat kode galat izin jaringan lokal.

**M2 adalah tonggak terbesar** dan dikerjakan dalam dua bagian. Bagian pertama: rahasia terenkripsi, tabel key-value, editor kode, menyusun request, mengirim, dan melihat respons sebagai teks sederhana. Bagian kedua: `BigTextView` dengan pencarian, rincian waktu dan jaringan, Console, cookie, dan riwayat.

Beberapa kebutuhan selesai bertahap, karena sebagian isinya baru ada di tonggak berikutnya:

| Kebutuhan | Bagian yang menyusul |
|---|---|
| FR-APP-01 | Rail: Items di M1, History di M2, Env di M3. Strip: Info di M1, Variables di M3, Code di M4. Console di M2 |
| FR-APP-06 | Perintah "Show History" di M2. Pencarian environment dan perintah "Show Environments" di M3 |
| FR-APP-09 | Themes dan Shortcuts (hanya baca sampai FR-APP-07) di M1; General dan Data di M2; batas waktu script di M5; Certificates, Proxy, dan About di M6 |
| FR-COL-04 | Undo setelah menghapus sudah ada di M1; "Restore last deleted" di M3 |
| FR-NET-02 | CA dari sistem operasi sudah dibuat di M2, karena tanpa itu semua request HTTPS gagal. CA tambahan dan sertifikat client di M6 |
| FR-NET-01 | Seluruhnya di M6. Sebelum itu semua request dikirim langsung |
| NFR-10 | Auth, cookie, dan riwayat di M2; variabel secret di M3; token OAuth, password proxy, dan passphrase di M6 |
| FR-SCR-04 | Di M4, bersama impor: status belum dipercaya, ikon perisai, pita "Scripts are not run in this version", dan tanda `untrusted` yang ikut saat item dipindah atau disalin. Dialog Trust di M5 |
| NFR-05 | M5 hanya proses script di macOS. Jendela HTML di macOS sudah diuji bersama U6. Linux bersama CLI, Windows sebelum script dirilis di sana |
| FR-APP-02, FR-APP-04 | M1 hanya punya nama, method, dan URL yang bisa diubah, tanpa Send. Isi lain menyusul di M2 |
| FR-AUTH-01 | "Inherit auth from parent" sudah menjadi pilihan awal sejak M1 (field `auth` tidak ditulis). Hasilnya No Auth sampai auth induk ada di M3 |
| FR-CON-01, FR-RES-01 | Log script dan isi Test Results di M5 |
| FR-RES-09 | Pesan galat proxy di M6 |
| FR-COL-03, FR-VAR-03 | Bagian yang menyangkut ekspor di M4 |
| FR-COL-02, FR-VAR-01, FR-VAR-02 | Bagian yang menyangkut script di M5. Di M2, `{{variabel}}` diwarnai netral; status ditemukan, popover, dan autocomplete di M3 |
| FR-REQ-08 | Tampilan asal nilai dari folder dan collection di M4, setelah ada impor. Dua setelan TLS lama di M6, bersama pekerjaan sertifikat (asumsi, menunggu konfirmasi) |
| FR-GEN-01 | Memakai proses `script-host` mode alat, jadi kerangka proses itu dan pengunciannya di macOS dibuat di M4, bukan M5 |

**Pekerjaan yang muncul dari uji teknis.** Baris di bawah menambah isi tonggak; tidak ada kebutuhan PRD yang pindah tonggak.

| Tonggak | Pekerjaan | Asal |
|---|---|---|
| M1 | Pilihan mendorong atau menutupi untuk panel kanan diambil di dalam tata letak, dari lebar yang sebenarnya. Sudah dibuat | U2, ukur ulang |
| M1 | Panel kanan yang menutupi mulai di bawah tab bar, dengan celah 8 px di kirinya: sudah dibuat | U2, ukur ulang |
| M1 | Kolom cari di daftar tab, dan ingatan posisi gulir serta fokus per tab: sudah dibuat | M1 `ui-kit` |
| M1 | Palet `ui-kit` dipakai juga pada pilihan tema System: sudah dibuat | M1 platform |
| M1 | Catatan tentang yang ditinggalkan terbuka oleh M1, bukan pekerjaan M1. Dialog untuk memilih beberapa berkas sekaligus belum dibuat; laporannya tidak menyebut tonggak. Kode Windows dan Linux masih kerangka: Windows baru dikompilasi, Linux belum pernah. Mengubah pintasan sudah dibuat setelah M6 | M1 platform |
| M1 | Uji tombol merah: uji aslinya di U2 kehilangan huruf terakhir pada 27 dari 56 kali karena urutan ujinya. Di kode M1 urutannya sudah dibetulkan, dan empat kali jalan penuh berturut-turut lolos. Menu View di kode uji U2 memuat "Toggle Full Screen" dua kali. Di kode M1, macOS sendiri menambah satu butir kembaran yang tersembunyi; uji menu M1 hanya membandingkan butir yang terlihat, dan 31 pintasan di bilah menu semuanya berbeda | U2, ukur ulang, M1 platform |
| M1 | Pemeriksaan dengan tangan untuk jendela, IME, seret, dan tema, sesuai daftar di `docs/spike-results.md` | U2, M1 |
| M2 | Memori untuk body di memori: sebab ditemukan, dan body di atas 1 MB kini ditaruh di file. Sudah diukur di aplikasi jadi (tanpa jendela): setelah 300 kali kirim lalu tutup tab, memori rata di 54 MB untuk respons 900 KB dan 113 MB untuk 20 MB. Kenaikan di 100 putaran pertama adalah cache yang berbatas | U3, ukur ulang |
| M2 | Batas teks satu baris di editor sudah diturunkan ke 500.000 byte, dan sebab memori naik saat mengetik sudah diperbaiki. Sudah diukur di aplikasi jadi (tanpa jendela): di satu baris 490 KB satu huruf butuh 2,0 ms, paling lama 2,5 ms, dan memori tidak bertambah setelah 300 huruf. Di 2 MB berbaris banyak: 4,5 ms, p95 16,7 ms, paling lama 30 ms | U3, ukur ulang |
| M2 | `tls::init()` dipanggil paling awal di `main`, dan sertifikat sistem dimuat saat aplikasi dibuka | U4 |
| M2 | Uji pembanding dari U4 (260 kasus dan pembuat kasus acak) disimpan sebagai uji tetap. Sudah dikerjakan; perbedaan ke-15 sampai ke-22 ada di [arsitektur bagian 6.3](architecture.md) | U4, ukur ulang |
| M2 | `GrantedPath` pindah ke crate `core`. Dibatalkan: di crate `app` pembuatnya terkunci oleh kompilator, lihat [arsitektur bagian 5.3](architecture.md) | M1 platform |
| M2 | Duplikat menyegel salinan rahasianya sendiri (asumsi, menunggu konfirmasi). Baris `secret` yang tidak dirujuk dibersihkan saat aplikasi dibuka. Keduanya sudah dibuat di M2 | M1 data, U5 |
| M2 | Lipatan XML di `BigTextView`: sudah dibuat | U3 |
| M4 | Bundel pembuat snippet dan mode alatnya dari U1 dipindahkan ke `script-host` | U1 |
| M4 | Snippet RestSharp dibetulkan untuk URL yang host atau port-nya berupa variabel. Perbandingan atas 1.727 request disimpan sebagai uji | U1, ukur ulang |
| M4 | Konversi collection v2.0 ke v2.1 dibuat | U5 |
| M5 | Pembaca kejadian script menghitung anggarannya saat mengurai, bukan setelah pohon data jadi. Sudah dibuat: kasus terberat memakan 181 MB, dan ujinya gagal di atas 200 MB | U1, ukur ulang |
| M5 | Pesan "not supported" untuk `pm.mock`, `pm.state`, `pm.message`, dan `pm.require` paket npm: sudah dibuat | U1, ukur ulang |
| M5 | Beberapa `pm.sendRequest` dimulai dari satu tugas, sesuai urutan panggilan: sudah dibuat | U1 |
| M5 | Perbandingan rekaman dengan `postman-runtime` berjalan di setiap uji (`script_golden.rs`). Uji unit milik `postman-sandbox` dijalankan dengan `tools/script-tests/sandbox-tests.mjs`, karena sumbernya harus diunduh. Keduanya masuk CI begitu proyek punya repositori | U1 |
| M5 | Kasus yang baru berhenti setelah 11 detik (5 dari 22 masukan perusak) ditinjau: sekarang setiap script perusak di `script_hostile.rs` berhenti sendiri paling lambat setengah detik setelah batasnya, dan script berikutnya tetap berjalan. "UI tetap menjawab selama script berjalan" sudah diukur di aplikasi jadi, tanpa jendela | U1 |
| M6 | Dua setelan TLS lama: izinkan TLS 1.0/1.1, dan izinkan server tanpa renegosiasi aman. Sudah dibuat | U4 |
| M6 | Mesin PAC yang sebenarnya di `script-host` mode alat: sudah dibuat. Deteksi otomatis (WPAD) belum didukung dan harus diselesaikan sebelum rilis di Windows. Proxy sistem yang benar-benar disetel dibaca di komputer yang memakainya | U4 |
| M6 | NFR-01 sampai NFR-03 diukur lagi di komputer yang tenang dan di Mac paling lambat yang didukung | Semua uji |
| M6 | Kode galat izin jaringan lokal dicatat dan dipakai di pesan galat | U4 |

Kebutuhan berprioritas **S** dikerjakan setelah M6, dengan urutan ini:

1. FR-AUTH-04 dan FR-AUTH-05 (sisa OAuth dan auth lain): sudah dibuat dan diuji
2. FR-RES-05 (filter JSONPath): sudah dibuat dan diuji. JSON 20 MB disaring dalam 0,08 sampai 0,19 detik
3. FR-REQ-06, FR-REQ-07, dan FR-REQ-09 (Beautify, Docs, saran URL): sudah dibuat dan diuji. Mencari saran di antara 10.000 request dan 1.000 entri riwayat butuh sekitar 18 ms per huruf
4. FR-RES-11 dan FR-SCR-06 (Preview HTML dan Visualize): sudah dibuat dan diuji di macOS
5. FR-RES-10 (respons SSE): sudah dibuat dan diuji
6. FR-APP-08 dan FR-APP-07 (workspace dan ubah pintasan): sudah dibuat dan diuji

Yang belum sempat dikerjakan pindah ke Fase 2.

**Titik periksa setelah M4.** Saat itu aplikasi sudah bisa menggantikan Postman untuk request tanpa script, tanpa OAuth 2.0, dan tanpa proxy atau sertifikat client. Pakai beberapa hari untuk pekerjaan nyata, lalu putuskan apakah urutan M5 dan M6 masih tepat.

### Selesai per tonggak

1. Kolom "Diterima bila" di PRD terpenuhi untuk semua kebutuhan di tonggak itu, selain bagian yang tercatat menyusul di atas.
2. Ada uji otomatis untuk perilakunya, bukan hanya untuk fungsinya.
3. Keadaan kosong, memuat, dan gagal di [spesifikasi UI](ui-spec.md) sudah dibuat.
4. Alurnya bisa dilakukan dengan keyboard.
5. Dokumen diperbarui bila keputusannya berubah.

## 4. Fase 2

| Urutan | Isi | Bergantung pada |
|---|---|---|
| 1 | Collection Runner dan data CSV/JSON (FR-RUN-01), lalu menjalankan ulang test pada respons terakhir (FR-SCR-07) | M5 |
| 2 | CLI (FR-CLI-01), dibangun di atas crate `engine` dan `script-host` yang sama | Runner |
| 3 | Impor OpenAPI (FR-IMP-04) | M4 |
| 4 | Layar Trash (FR-COL-05) | M3 |
| 5 | Vault dan `pm.vault` (FR-VLT-01) | M5 |
| 6 | Workspace folder YAML v3 (FR-GIT-01) | M4, daftar kehilangan data di [model data bagian 12](data-model.md) |
| 7 | WebSocket (FR-WS-01) | M2 |
| 8 | Login OAuth di jendela aplikasi (FR-AUTH-06) | M6 dan uji teknis tersendiri |
| 9 | Filter XPath untuk XML (FR-RES-12) | FR-RES-05 |

CLI memakai isolasi script yang sama dengan aplikasi. Tanpa penguncian di sistem operasi tempat ia dijalankan, CLI menolak menjalankan script. Collection juga harus dinyatakan dipercaya lewat opsi eksplisit. Karena CLI sering dipakai di CI Linux, penguncian Linux dikerjakan bersamanya.

## 5. Fase 3

Mock server lokal (FR-MCK-01), tampilan dokumentasi (FR-DOC-01), gRPC (FR-GRPC-01), Socket.IO (FR-SIO-01), dan MQTT (FR-MQT-01). Urutannya ditentukan dari kebutuhan nyata setelah Fase 2.

## 6. Pekerjaan berulang

- **iced:** pindah satu kali ke 0.15 setelah rilis dan setelah editor kode mendukungnya. Tidak dikerjakan di tengah tonggak.
- **Mesin JavaScript dan OpenSSL:** celah keamanan di keduanya mengharuskan rilis baru di luar jadwal. `cargo-deny` berjalan di CI setiap hari, tetapi tidak cukup untuk dua pustaka C ini. `rquickjs` membawa salinan quickjs-ng tanpa nomor versi yang benar, jadi hash salinan itu dicatat dan daftar perbaikan quickjs-ng ditinjau di setiap rilis. Versi minimumnya 0.15.0. Pengumuman keamanan OpenSSL dipantau langsung.
- **`postman-sandbox`:** versi dikunci. Setiap kenaikan harus lolos uji unitnya dan rekaman acuan.
- **`postman-runtime`:** hanya acuan uji. Saat versinya naik, folder `lib/runner` dibandingkan lagi dengan kode kita.
- **Editor kode:** salinan kita diperbarui dari proyek asalnya bila ada perbaikan yang diperlukan. Salinan itu membawa tambalan 21 berkas dari U3, yang dipasang lagi setiap kali salinan diperbarui.
- **Penguncian `script-host` di macOS:** Apple menandai `sandbox_init` sebagai usang. Penguncian itu dan cadangannya diuji ulang di setiap versi macOS baru.
- **Angka waktu:** semua angka dari Langkah 2 diukur di komputer yang sedang sibuk. NFR-01 sampai NFR-03 diukur lagi di M6.

## 7. Yang menghalangi Langkah 2

Langkah 2 sudah dijalankan pada 24 dan 25 Desember 2026, dengan asumsi yang tertulis di nomor 2. Daftar di bawah disimpan sebagai catatan. Yang sekarang menunggu Anda ada di `docs/spike-results.md`: keputusan yang perlu dikonfirmasi, dan pemeriksaan dengan tangan.

1. Persetujuan Anda atas kelima dokumen ini, terutama keputusan bertanda **Usulan** di [PRD bagian 4](prd.md).
2. Jawaban atas pertanyaan di [PRD bagian 10](prd.md). Tanpa jawaban, yang dipakai: asumsi K-01, K-02, K-10, dan K-11 (nomor 1, 2, dan 4), semua kebutuhan W di Fase 1 (nomor 3), hanya dipasang di komputer Anda (nomor 5), serta usulan di nomor 6 dan 7.
3. Izin mengunduh pustaka Rust dari crates.io dan paket npm `postman-sandbox`, `uvm`, `postman-code-generators`, serta `postman-runtime` ke folder `spikes/`. Juga, dari GitHub: iced versi pengembangan beserta pustaka cabangnya, repositori `postman-sandbox` (uji unitnya tidak ada di paket npm), berkas contoh dari `schemas` dan `newman`, serta 100 collection contoh berlisensi terbuka. Node dan Chrome hanya dipakai sebagai pembanding saat pengujian; keduanya tidak ikut dalam aplikasi.
4. Rust stabil terbaru. Batas bawahnya 1.95, yang diminta `cargo-deny`; iced versi pengembangan meminta 1.93. Belum saya periksa apakah sudah terpasang di komputer Anda. Uji teknis memakai Rust 1.100.0.
