# Arsitektur

Status: disetujui untuk dikerjakan · 24 Desember 2026 · Direvisi untuk Rust + iced

Dokumen terkait: [PRD](prd.md) · [Spesifikasi UI](ui-spec.md) · [Model data](data-model.md) · [Roadmap](roadmap.md)

Tanda **[UJI]** berarti rancangan itu belum terbukti, atau baru terbukti sebagian. Uji teknis U1 sampai U5 di [roadmap](roadmap.md) sudah dijalankan pada 24 dan 25 Desember 2026. Tanda itu kini hanya tersisa di tempat yang masih terbuka, dan kalimat di dekatnya menyebut bagian mana yang belum dibuktikan. Ringkasan hasilnya ada di `docs/spike-results.md`.

Tiga hal berlaku untuk semua angka hasil uji di dokumen ini. Semuanya diukur di satu Mac (Apple M5, macOS 27, Rust 1.100.0). Komputer itu tidak sedang tenang saat diukur maupun saat diukur ulang: build lain berjalan dan layarnya terkunci. Karena itu angka waktu bersifat sementara dan diukur lagi di M6. Windows dan Linux belum diuji sama sekali.

Keputusan yang diambil setelah uji diberi keterangan "asumsi, menunggu konfirmasi", karena Anda belum menyetujuinya.

## 1. Gambaran umum

Aplikasi adalah satu program Rust dengan UI iced. Dua hal dipisah ke proses sendiri karena menjalankan kode milik orang lain: script `pm.*`, dan halaman HTML.

```mermaid
flowchart LR
  subgraph app["Aplikasi utama (Rust)"]
    UI["UI<br/>iced, thread utama"]
    E["Engine<br/>HTTP, auth, urutan script<br/>runtime tokio"]
    S["Store<br/>SQLite, rahasia<br/>satu thread"]
  end
  subgraph locked["Proses terpisah"]
    SH["script-host<br/>QuickJS + sandbox Postman"]
    WH["web-host<br/>jendela HTML"]
  end
  UI <-->|channel| E
  UI <-->|channel| S
  E <-->|channel| S
  E <-->|pipa| SH
  UI <-->|pipa| WH
  E --> NET(("Jaringan"))
  S --> KC(("Keychain"))
```

## 2. Tugas tiap bagian

| Bagian | Bentuk | Tugas | Yang tidak boleh dilakukan |
|---|---|---|---|
| UI | thread utama | Menampilkan state, menerima masukan, dialog file, menu | Bekerja lama di `update` atau `view`; memegang nilai rahasia tanpa diminta pengguna |
| Engine | runtime tokio | Koneksi, HTTP, auth, OAuth 2.0, cookie, urutan script, body ke disk | Menulis database langsung; memakai tipe iced |
| Store | satu thread bernama `storage` | SQLite, enkripsi, impor, ekspor, pencarian | Membuka koneksi jaringan |
| `script-host` | proses terpisah, satu per pengiriman | Menjalankan script `pm.*` | Mengakses file, jaringan, proses lain, atau keychain |
| `web-host` | proses terpisah dengan jendela sendiri | Menampilkan Preview HTML dan Visualize | Membuka koneksi atau berpindah halaman |

`script-host` dan `web-host` adalah program kecil tersendiri, bukan program utama dengan opsi khusus. Dengan begitu keduanya punya izin macOS sendiri, dan `script-host` tidak memuat kode UI, SQLite, TLS, atau HTTP.

**Yang melemah dibanding rancangan Electron:** UI, Engine, dan Store kini berbagi satu proses. "UI tidak memegang rahasia" menjadi aturan yang dijaga tipe data, bukan dinding antarproses. Kesalahan memori di pustaka C (OpenSSL, SQLite) juga berdampak ke seluruh aplikasi. Yang menguat: tidak ada mesin browser di aplikasi utama.

## 3. Struktur kode

Satu workspace Cargo. Nama paketnya berawalan `api-` (`api-core`, `api-store`, dan seterusnya), supaya nama aplikasi hanya ada di satu tempat (`api_core::app`). Yang bertanda *(nanti)* belum ada di repo.

```text
crates/
  core/          model, codec v2.1, pohon JSON tanpa kehilangan, variabel, alamat yang benar-benar dituju
  formats/       impor dan ekspor berkas Postman, konversi v2.0 ke v2.1, impor cURL, perapi JSON dan XML
  engine/        HTTP, TLS, proxy, auth, OAuth, cookie, SSE; memanggil `scripts` saat mengirim
  store/         SQLite, migrasi, draf, riwayat, rahasia
  script-proto/  pesan antara aplikasi dan kedua program pembantu (M4)
  scripts/       menjalankan script dan code snippet: urutan, batas; memulai kedua program pembantu (M4, M5)
  lock/          penguncian program pembantu dan pembuktiannya; dipakai script-host dan web-host
  ui-kit/        token desain, widget buatan sendiri, sistem fokus
  editor/        pembungkus editor kode dan penampil teks besar; satu-satunya crate yang mengimpor pustaka editor
  gallery/       galeri widget dan uji gambar (hanya untuk pengembangan)
  app/           state, pesan, tampilan
  testkit/       server uji lokal dan berkas contoh (hanya untuk pengembangan)
bins/
  desktop/       aplikasi utama
  script-host/   program script dan mode alat (M4, M5)
  web-host/      program jendela HTML
  cli/           Fase 2
vendor/
  iced-code-editor/  salinan editor 0.8.0 yang sudah ditambal; bukan anggota workspace
tools/fixtures/  skrip Node pembuat data uji dari kode terbuka Postman
tools/licenses/  skrip Node pembuat daftar lisensi yang tampil di About
xtask/           paket rilis (nanti)
```

Aturan:

- Hanya `ui-kit`, `editor`, `app`, dan `gallery` yang boleh memakai iced; `gallery` tidak ikut dalam aplikasi. CI memeriksanya dengan `cargo tree`, karena CLI di Fase 2 memakai sisanya.
- Tampilan memanggil fungsi `ui-kit`, bukan widget iced langsung, supaya kenaikan versi iced hanya menyentuh sedikit berkas.
- `unsafe` dilarang di seluruh workspace, kecuali di modul yang tercatat: penyambung macOS (termasuk yang di `web-host`), crate `lock`, dan `script-host`. U4 menambah satu tempat: panggilan `tls::init()` di `engine` (bagian 6.2), satu-satunya `unsafe` di crate itu. M4 menambah satu lagi: modul `process` di `scripts`, yang memulai `script-host` lewat `posix_spawn` (bagian 5.2).
- `engine` memakai `scripts`, bukan sebaliknya. Pengiriman HTTP dan cookie untuk script diberikan `engine` lewat trait.

## 4. Teknologi

| Bagian | Pilihan | Versi saat riset | Alasan singkat |
|---|---|---|---|
| UI | `iced` | 0.14.0 (7 Desember 2025) | Keputusan Anda. Pilihan versinya di bagian 4.1 |
| Editor kode | `iced-code-editor`, disalin ke repo sendiri | 0.8.0, MIT | Nomor baris, lipatan, undo, pewarnaan. Dirawat satu proyek kecil, jadi salinannya kita siapkan. U3: salinan itu wajib ditambal. Sekarang ada tiga tambalan, tercatat di `vendor/iced-code-editor/CHANGES.md`: kecepatan (21 berkas), pencarian lewat kotak cari kita sendiri, serta isi yang utuh sampai ke byte dan batas ukuran. Tanpa tambalan, satu ketikan di 2 MB dalam satu baris memakan 651 sampai 695 ms. Paket di crates.io tidak membawa berkas LICENSE, jadi berkas itu diambil dari GitHub. Fokus editor disimpan satu per proses, jadi ujinya dijalankan satu per satu |
| Fokus dan geser baris | Buatan sendiri di `ui-kit` | – | U2: operasi fokus kita sendiri sudah cukup, jadi `sweeten` tidak dipakai. Geser baris dan tab juga dibuat sendiri di M1 |
| Runtime async | `tokio` | 1.55.0 | Dipakai bersama oleh iced dan Engine |
| HTTP/1.1 | codec sendiri di atas `httparse` | 1.10.1 | Bagian 6.2 |
| HTTP/2 | `hyper` (`client::conn::http2`) | 1.13.1 | Matang. Batasnya ada di bagian 6.2 |
| TLS | `openssl` (dibangun sendiri) + `tokio-openssl` | 0.10.83 (OpenSSL 4.1.0), 0.6.5 | Server lama, PFX, dan nama cipher sama dengan yang dipakai Postman. Batasnya di bagian 11 |
| CA sistem operasi | `rustls-native-certs`, hasilnya dimuat ke OpenSSL | 0.8.5 | OpenSSL bawaan tidak membawa daftar CA |
| Engine JavaScript | `rquickjs` (quickjs-ng) | 0.15.0 | Kecil, tanpa akses sistem bawaan, bisa dihentikan dan dibatasi memorinya. Hanya fitur `std` dan `loader`. Batas memori dijaga pengalokasi kita sendiri (bagian 7.2) |
| API `pm.*` | `postman-sandbox`, tidak diubah | 6.9.0, Apache-2.0 | Kode yang sama dengan Postman |
| Kode native di `script-host` | RustCrypto: `sha1`, `sha2`, `hmac`, `pbkdf2`, `hkdf`, `aes`, `cbc`, `ctr`, `aes-gcm`, `rsa`. Lalu `url`, `encoding_rs`, `getrandom` | 0.11.0, 0.11.3, 0.13.0, 0.13.0, 0.13.0, 0.9.4, 0.2.1, 0.10.1, 0.11.1, 0.10.0. Lalu 2.5.9, 0.8.44, 0.4.4 | Dipakai di U1 untuk `crypto.subtle`, `URL`, pembacaan teks, dan angka acak |
| Database | `rusqlite` dengan SQLite bawaan | 0.44.0 (SQLite 3.55.0) | Sederhana, FTS5 sudah menyala |
| Kunci rahasia | `keyring` | 4.2.0 | Keychain macOS, Windows, dan Linux |
| Enkripsi | `aes-gcm`, `zeroize`, `secrecy` | 0.11.1, 1.9.2, 0.10.3 | |
| Jendela HTML | `objc2-web-kit`, `objc2-app-kit`, `block2`, `dispatch2` | 0.3.2, 0.3.2, 0.6.2, 0.3.1 | WebView milik sistem operasi, tidak menambah ukuran. `wry` dan `tao` tidak dipakai: urutan mulainya harus kita atur sendiri, karena penguncian dipasang di tengahnya (bagian 12) |
| Gambar SVG | `resvg` | dipilih saat M2 | Bagian 12 |
| Satu aplikasi per folder data | `File::try_lock` dari pustaka standar Rust, dan `interprocess` | Rust 1.89 ke atas; 2.4.11 | Bagian 5.1. `fs4` tidak dipakai lagi |
| Dialog, menu macOS | `rfd`, `muda` (tanpa fitur bawaannya) | 0.18.0, 0.22.3 | |
| Penyambung macOS | `objc2`; `objc2-app-kit`, `objc2-foundation`, `objc2-core-foundation`; `block2`; `raw-window-handle` | 0.6.5; 0.3.2; 0.6.2; 0.6.2 | Header, tombol jendela, menu, dan Quit butuh kode AppKit (bagian 4.2 dan 13) |
| Uji widget | `iced_test` | 0.14.0 | Hanya untuk pengujian (bagian 14) |
| JSONPath | ditulis sendiri di `formats` (`jsonpath`), dengan `regex` | 1.13.2 | Mengikuti RFC 9535 dan diuji dengan 753 kasus resminya. `jsonpath-rust` tidak dipakai: pencariannya tidak bisa dihentikan, padahal satu ekspresi bisa memeriksa JSON 20 MB berkali-kali. Punya kita juga mempertahankan tulisan angka asli |
| Markdown | `pulldown-cmark` (tanpa fitur bawaannya) | 0.12.2 | Hanya membaca teksnya. Yang menggambar adalah `ui-kit` sendiri, sehingga tidak ada HTML yang bisa berjalan |
| Log | `tracing` | 0.1.45 | |

Satu versi Rust dikunci di `rust-toolchain.toml`: versi stabil saat Langkah 2 dimulai, paling lama 1.95. Pustaka aplikasi hanya meminta 1.92, tetapi memasang `cargo-deny` meminta 1.95. Uji teknis dijalankan dengan Rust 1.100.0, dan versi itu yang kini dikunci.

### 4.1 Versi iced

Dipakai **0.14.0** dari crates.io, lalu pindah satu kali ke 0.15 setelah rilis.

| | 0.14.0 | Versi pengembangan (0.15-dev) |
|---|---|---|
| Editor kode yang tersedia | Cocok | Belum ada yang cocok |
| Undo di kolom teks | Tidak ada, kita buat | Ada, tetapi riwayatnya tidak dibersihkan saat aplikasi mengganti isi kolom |
| Memotong teks panjang dengan `…` | Tidak ada, kita buat | Ada |
| Memilih teks biasa dengan mouse | Tidak ada; disalin lewat tombol atau klik kanan | Ada |
| Popover | Tidak ada, kita buat | Ada, tetapi API lapisan atas sedang dirancang ulang |
| Kestabilan | Rilis tetap | Bergantung pada tiga pustaka cabang dari git |

`Cargo.lock` harus memuat `iced_winit` 0.14.1 atau lebih baru, yang memperbaiki pemakaian CPU saat aplikasi diam.

Harganya: tanggal rilis 0.15 tidak diketahui, dan setiap widget buatan sendiri harus disesuaikan saat pindah.

### 4.2 Yang tidak disediakan iced

| Tidak ada di iced 0.14 | Cara kita |
|---|---|
| Memotong isi mengikuti sudut membulat | Widget `Panel` di `ui-kit` menggambar panel dengan radius 10 px dan menjaga isi berwarna 4 px dari tepinya. iced hanya memotong secara persegi, sehingga warna yang menyentuh sudut akan menutupi lengkungannya. Baris pertama dan terakhir tabel diberi radius per sudut |
| Garis di satu sisi saja | Garis 1 px sebagai elemen tersendiri. Tepi bawaan iced selalu di keempat sisi |
| Fokus keyboard untuk tombol, tab, centang, dan baris | Pembungkus `Focusable` di `ui-kit`, dibuat sebelum layar pertama. Cincinnya bisa di dalam atau di luar tepi, dan rail serta strip menjadi satu kelompok fokus |
| Daftar panjang yang hanya menggambar baris terlihat | Widget `VirtualRows`: sidebar, riwayat, Console, hasil pencarian |
| Undo dan redo di kolom teks | Widget `TextField` di `ui-kit`. Ini widget buatan sendiri, bukan turunan `text_input` iced. Teks, kursor, dan riwayat undo disimpan di state aplikasi. Teks yang sedang disusun IME digambar oleh kolom itu sendiri. Posisi kursor juga kita hitung sendiri, karena hitungan iced salah untuk teks kanan-ke-kiri (U2). Semua kolom satu baris memakainya |
| Kolom satu baris yang mewarnai `{{variabel}}` | Widget `VarInput`, dibangun di atas `TextField` |
| Pemotongan teks dengan `…` | Fungsi di `ui-kit`, dipakai sidebar, tab, dan breadcrumb |
| Perubahan tema sistem yang andal di macOS | `.theme()` hanya diisi untuk pilihan terang atau gelap. Bila selalu diisi, iced berhenti menerima perubahan sistem. U2 membuktikannya dengan 7 dari 7 pemeriksaan, tetapi perubahan temanya ditiru dari dalam aplikasi kita sendiri **[UJI]**: tema di System Settings belum pernah diganti dengan tangan. Masih terbuka dari M1: pada pilihan System, iced memakai tema bawaannya sendiri, bukan palet `ui-kit` |
| Penampil teks 100 MB | Widget `BigTextView` |
| Menu konteks, popover, geser dan lepas | Widget sendiri |
| Pembagi panel | Widget sendiri dengan celah 8 px sebagai area geser dan ukuran dalam piksel. `pane_grid` bawaan tidak dipakai, karena ukurannya berupa rasio dan batas minimumnya sama untuk semua panel |
| Bagian jendela yang tetap di tempatnya | Wadah `Slots` di `ui-kit` menaruh tiap bagian jendela pada persegi yang ditentukan. Posisi gulir dan fokus tetap ada saat panel dibuka, ditutup, mendorong, atau menutupi. Pembungkus `owned` memberi tiap tab state widget sendiri, karena iced mencocokkan state menurut posisi |
| Batang gulir untuk daftar panjang | Buatan sendiri. Pegangan batang gulir iced bisa mengecil sampai 2 px |
| Menu Edit macOS untuk kolom yang sedang difokus | Fungsi `edit_focused` di `ui-kit`. Di U2 fungsi ini dipanggil dari kode uji: potong, tempel, undo, dan redo masing-masing berjalan satu kali, dan tab lain tidak berubah. Menu macOS yang asli belum disambungkan ke fungsi ini di uji itu |
| Header di area bilah judul macOS | Pengaturan jendela iced (`title_hidden`, `titlebar_transparent`, `fullsize_content_view`), ditambah `drag_window` dan widget `TitleBar` buatan sendiri. `window::drag` milik iced tidak dipakai, karena bisa bereaksi pada pelepasan tombol setelah ketukan cepat. Kode AppKit dibutuhkan untuk tiga hal: kejadian mouse di 32 px teratas, posisi tombol jendela, dan menyeret jendela. Terukur di U2 (12 dari 12 pemeriksaan): klik dua kali memperbesar tepat satu kali, tombol jendela tetap di tengah header, dan tombol di header menerima klik. Yang belum **[UJI]**: panggilan seret baru dihitung dan belum dijalankan, jadi jendela belum pernah terlihat bergeser; layar penuh hanya lolos pada build yang lebih lama dan belum diulang pada kode terakhir |
| Tampilan HTML | `web-host` |
| Dukungan pembaca layar | Tidak ada di Fase 1. Widget sendiri sudah diberi nama dan peran, supaya bisa disambungkan nanti |

Tiga aturan dari M1 untuk widget buatan sendiri:

- Uji widget berjalan lewat `api_ui_kit::testkit` (fitur `testkit`) pada dua penggambar, wgpu dan tiny-skia. `iced_test` 0.14 tidak bisa meniru IME, clipboard, dan tombol perintah.
- Dialog mengambil fokus saat dibuka dan mengembalikannya saat ditutup lewat `focus::go`. Yang memanggilnya adalah aplikasi, bukan widget.
- Keluaran `Debug` untuk aksi teks dan state teks hanya mencetak panjangnya, bukan isinya.

## 5. State dan komunikasi

### 5.1 Di dalam aplikasi

UI memakai pola iced: pesan masuk, `update` mengubah state, `view` menggambar.

```rust
enum Message {
    Tab(TabId, PageMsg),      // termasuk hasil pekerjaan yang datang terlambat
    Tabs(..), Sidebar(..), Header(..), Palette(..), Dialog(..),   // satu varian per bagian
    Command(CommandId),       // palette, menu, dan pintasan memakai jalur yang sama
    Run(CommandId),           // perintah yang sama, satu langkah kemudian (nomor 10)
    Store(StoreEvent),
    Window(WindowMsg),
    Quit(QuitMsg),
    Focus(Move),
}
```

Tiap bagian hanya mengubah state miliknya. `update`-nya menjawab dengan `Step`: pekerjaan yang hasilnya kembali ke bagian itu, dan daftar `Effect`, yaitu permintaan untuk hal di luar bagian itu. Hanya `App` yang menjalankan `Effect`. Teks yang diketik pengguna dibungkus `Hidden<T>` di dalam pesan, supaya tidak muncul di keluaran debug.

1. Tab dikenali lewat `TabId` tetap. Pesan untuk tab yang sudah ditutup diabaikan.
2. Setiap kolom dan editor diberi kunci dari id tab dan id baris. Tanpa itu, iced mencocokkan state menurut posisi, sehingga kursor dan undo bisa berpindah ke tab lain.
3. **Undo.** Riwayatnya disimpan di state pemilik kolom, bukan di widget. URL dan tabel Params berbagi satu riwayat, karena mengubah data yang sama. Tabel key-value lain punya satu riwayat untuk seluruh tabel, sehingga menghapus dan menggeser baris bisa dibatalkan. Editor kode memakai riwayatnya sendiri, dan Beautify masuk sebagai satu langkah. Menempel cURL mengganti seluruh request, jadi satu Undo mengembalikan isi draf sebelumnya.
4. Pekerjaan latar punya satu tempat per tab dan jenis, dengan nomor urut dan token pembatalan. Hasil dari nomor lama dibuang.
5. Body respons tidak pernah masuk ke pesan. UI memegang rujukan dan meminta potongan yang terlihat.
6. Merapikan, mencari, dan mengurai data besar berjalan di thread pekerja.
7. Galat menjadi `AppError { code, message, detail }`. `message` berbahasa Inggris untuk pengguna; `detail` untuk Console.
8. Bila thread Store mati, ia dijalankan lagi, dan UI mengirim ulang draf terbaru dari setiap tab yang berubah. Bila tetap gagal, tampil pita "Changes can't be saved right now".
9. **Satu aplikasi per folder data.** Saat dibuka, aplikasi mengunci `app.lock` di folder data sebelum membuka database, migrasi, atau pembersihan apa pun. Bila kuncinya sudah dipakai, salinan kedua meminta salinan pertama tampil ke depan lewat soket `app.sock` di folder yang sama, lalu keluar tanpa mengubah data. Folder data diberi izin `0700` oleh pemegang kunci di setiap pembukaan. Di macOS, lokasi soket yang lebih panjang dari 104 byte hanya mematikan "tampilkan jendela pertama"; kuncinya tetap bekerja. Build pengembangan memakai folder data sendiri. Variabel lingkungan `API_APP_DATA_DIR` mengganti foldernya, dan hanya dibaca oleh build pengembangan dan build uji. Terukur: 20 salinan kedua keluar tanpa mengubah satu berkas pun (U5), dan jendela pertama tampil ke depan setelah 583 sampai 593 ms (U2).
10. **Perintah berjalan satu langkah kemudian.** Setiap perintah dari menu, pintasan, atau palette, dan setiap permintaan Quit, dijalankan satu putaran pesan setelah diterima (`commands::run_later`, `QuitFlow::ask`). Sebabnya: pesan dari luar iced diproses sebelum ketikan pada putaran yang sama, sehingga tanpa aturan ini huruf terakhir tidak ikut. Panggilan dari AppKit hanya boleh mengirim pesan lewat `platform::Inbox`. Terukur di U2: dari 60 kali mengetik cepat lalu `⌘S`, tidak ada huruf yang tertinggal.
11. **Aturan thread `storage`.** Pekerjaan panjang (impor, hapus tuntas) lewat `after_drafts()`, sehingga draf yang menunggu ditulis lebih dulu. Trash dikosongkan satu collection per perintah. Draf yang jatuh tempo bersamaan ditulis dalam satu transaksi. Alasannya dari U5: tanpa aturan ini, di bawah beban, ketikan yang hilang mencapai 3.048 ms, di atas batas 2 detik NFR-04. Kejadian sebuah perintah masuk antrean sebelum jawabannya, dan perintah yang gagal tidak mengirim kejadian. Thread yang berhenti sendiri dijalankan lagi satu kali dan mengirim `Restarted`. Saat pegangan terakhir dilepas, thread ditunggu sampai selesai, dan kunci folder baru dilepas setelah database ditutup.
12. **Kapan tab dianggap berubah.** Tab tidak punya perubahan bila dokumennya sama dengan yang tersimpan, atau bila isian yang diubah (di M1: nama, method, URL) kembali sama. UI menyerahkan setiap perubahan ke Store saat itu juga, dan Store yang menunda penulisannya. Draf hanya dikirim untuk tab yang sudah tercatat terbuka dan belum ditutup. Bila isinya kembali seperti yang tersimpan, drafnya dibuang.
13. **Tab tanpa halaman.** Setelah aplikasi dibuka, hanya tab aktif yang punya halaman; tab lain memuatnya saat pertama kali ditampilkan. Ganti nama, penghapusan, penyimpanan dari tempat lain, dan jawaban Save di pertanyaan harus sampai juga ke tab tanpa halaman. "Tab tercatat terbuka" dan "item selesai dibaca" adalah dua jawaban terpisah. Jendela yang menentukan tab mana yang aktif.
14. **Tata letak dan pengaturan.** `ui.layout` ditulis saat pembagi selesai digeser, saat panel dibuka atau ditutup, paling lambat 1 detik setelah jendela diubah ukurannya, dan saat Quit. Bila Store memberi tahu bahwa pengaturan berubah, aplikasi membacanya lagi dan langsung memakainya, kecuali untuk pilihan jendela ini yang masih dalam perjalanan ke Store.
15. **Tema System.** Untuk pilihan System, jendela tidak diberi tema (`.theme()` mengembalikan `None`), sehingga mengikuti macOS. Palet kita tetap berlaku, karena dipilih dari gelap atau terangnya tema. Tema tetap tidak boleh diberikan untuk System: jendela itu lalu tidak lagi diberi tahu saat sistem berganti tema.
16. **Variabel di layar.** Store mengirim baris variabel hanya untuk pemilik yang sedang dilihat atau dipakai: environment aktif, globals, dan collection dari tab yang terbuka. `variables::Book` menyimpannya di memori, dan setiap kolom bertanya ke sana saat digambar. Setelah setiap pesan, aplikasi mencocokkan nama yang dipakai tab aktif dengan buku itu, untuk tanda "tidak ditemukan" dan panel Variables. Nilai rahasia tidak pernah masuk ke buku; yang tercatat hanya bahwa variabel itu secret. Perubahan variabel dikirim ke Store saat itu juga, dan disimpan sebelum Send serta sebelum Quit.
17. **Keluar.** Permintaan Quit kedua bergabung dengan yang pertama. Bila penyimpanan belum selesai setelah 5 detik, aplikasi bertanya apakah tetap keluar (asumsi, menunggu konfirmasi). Thread `storage` yang mati berulang kali dijalankan lagi paling sering sekali per 10 detik. Folder data yang hanya bisa dibaca ditolak saat aplikasi dibuka, dengan pesan yang menyebut lokasinya.
18. **Pindah workspace.** Urutannya: pengiriman yang masih berjalan dihentikan (pengguna ditanya dulu), semua draf ditulis, Store membuka workspace lain dan membacanya dalam satu perintah, lalu `App` dibangun ulang dari hasil itu seperti saat aplikasi dibuka. Bila draf tidak bisa ditulis, workspace tidak berganti. Yang dibawa ke `App` baru hanya yang tercatat di `take_window_of`, yaitu milik jendela: ukuran, tata letak, menu, dan pengaturan. Bagian yang ditambahkan nanti mulai kosong dengan sendirinya. Setiap pekerjaan latar membawa nomor kunjungan saat ia dimulai (`Message::Of`), dan jawabannya dibuang bila kunjungan itu sudah lewat.
19. **Pintasan pengguna.** `Command::shortcut` bertanya ke peta di `keymap`, dan peta itu dibaca dari pengaturan `ui.shortcuts`. Tabel di `commands.rs` hanya berisi pintasan awal. Menu macOS menyesuaikan butirnya saat peta berubah, dan melepas semua pintasannya selama pengguna memilih tombol baru; tanpa itu macOS menjalankan perintahnya dan tombolnya tidak pernah sampai ke jendela. `muda` 0.22.3 tidak bisa mengosongkan pintasan, jadi langkah itu memanggil AppKit langsung.

### 5.2 Dengan proses lain

- Pesan dikirim lewat stdin dan stdout sebagai bingkai: panjang, jenis, isi. Ada batas ukuran per bingkai.
- Semua yang datang dari `script-host` dan `web-host` dianggap berbahaya: diurai ke tipe tetap, tanpa `panic`, dan diuji dengan masukan acak.
- Selain batas per bingkai, ada batas total per pengiriman. Log yang berlebih dibuang dan diganti satu baris "*N* log entries dropped"; script tetap berjalan. Bila perubahan variabel, hasil test, atau `pm.sendRequest` melewati batasnya, proses dimatikan dan sebabnya tampil sebagai galat script. Angkanya ada di tabel di bawah daftar ini.
- Kedua proses dimulai tanpa variabel lingkungan, tanpa lokasi folder data, dan tanpa file terbuka selain pipanya. `std::process::Command` tidak dipakai untuk ini, karena meneruskan file yang masih terbuka. Prosesnya dimulai lewat modul `posix_spawn` sendiri yang menutup semua file lain. Terukur di U1: lewat `std::process::Command` satu file terbuka ikut terbawa, dan 13 byte isinya terbaca dari dalam proses yang terkunci; lewat modul kita tidak ada file tambahan. Pengukuran kebocoran ini tidak diulang saat ukur ulang. Dengan penguncian `sandbox_init`, lingkungan `script-host` kosong. `web-host` juga dimulai dengan lingkungan kosong; AppKit menambah satu variabel sendiri.
- Aplikasi utama tidak pernah menaruh rahasia di argumen atau variabel lingkungannya sendiri, karena program lain milik pengguna yang sama bisa membacanya.

**Batas per pengiriman** (angka dari U1; asumsi, menunggu konfirmasi):

| Hal | Batas | Bila terlampaui |
|---|---|---|
| Satu bingkai | 32 MB | Proses dimatikan, galat script |
| Log Console | 5.000 entri, 1 MB per entri, 16 MB seluruhnya | Sisanya dibuang dan dihitung; script tetap berjalan |
| Hasil test | 10.000 | Proses dimatikan, galat script |
| Perubahan variabel | 10.000, atau 16 MB nilai | Sama |
| `pm.sendRequest` | 1.000 panggilan, 10 berjalan bersamaan, 50 MB per respons, 64 MB respons ditahan di aplikasi | Sama. Panggilan baru menunggu selama lebih dari 8 MB masih antre ke `script-host` |
| Panggilan cookie atau vault | 10.000 | Sama |
| Semua kejadian lain | 64 MB | Sama |

Terukur di U1: 100.000 baris log lalu selesai biasa menyisakan 5.000 entri dan satu baris "95000 log entries dropped"; hasil test dan variabelnya tetap sampai dalam 0,67 sampai 0,75 detik.

**Memori aplikasi utama.** Laporan U1 menyebut puncak 245 MB, dan pengukuran ulang menunjukkan angka itu keliru: satu bingkai 32 MB dari script bisa memakan 847 MB (`pm.environment.set` dengan daftar 10 juta angka) sampai 1.200 MB (`pm.visualizer.set` dengan daftar 15 juta angka). Sebabnya, pembaca kejadian menyusun seluruh pohon data dulu, baru menghitung anggarannya. Sejak M5 anggaran dihitung saat mengurai, dan pohon data tidak lagi disusun: pembaca menandai tempat setiap bagian di teks aslinya, lalu hanya membuka yang diperlukan. Uji `floods` di `script-host` menjalankan setiap cara menghabiskan batas dalam prosesnya sendiri dan gagal bila aplikasi utama tumbuh lebih dari 200 MB. Kasus terberat memakan 181 MB.

### 5.3 Izin file

- Untuk tindakan sekali jalan (memilih berkas impor, tujuan ekspor, "Save to file"), modul izin file membuat nilai bertipe `GrantedPath`. Sumbernya hanya dua: hasil dialog file, dan file atau folder yang dijatuhkan pengguna saat dialog Import terbuka. Hanya modul itu yang bisa membuatnya; kode lain yang mencobanya tidak bisa dikompilasi. Tipe itu tetap di crate `app` (`grant::GrantedPath`), tidak pindah ke `core` seperti rencana awal: di crate lain pembuatnya harus terbuka untuk umum, dan jaminannya turun menjadi aturan lint. Semua fungsi di `app` yang membaca atau menulis file pilihan pengguna meminta tipe itu. Baru setelah itu lokasinya diteruskan ke Engine, misalnya untuk menulis sisa unduhan (asumsi, menunggu konfirmasi).
- iced mengirim satu kejadian per file yang dijatuhkan, tanpa posisi kursor. Karena itu seluruh dialog Import menjadi sasaran, dan impor baru berjalan setelah pengguna menekan Import. Di luar dialog itu, file yang dijatuhkan diabaikan. Di Linux Wayland, menjatuhkan file tidak tersedia.
- Untuk lampiran dan sertifikat, `src` tetap berupa lokasi file. Engine hanya membacanya bila ada di folder kerja atau di `file_grant`.
- Folder kerja, CA tambahan, dan lokasi sertifikat hanya bisa disetel lewat dialog.
- Folder induk dari folder data boleh dipilih. Yang ditolak adalah folder data di dalamnya, kecuali folder kerja bawaan. Penolakan ini tetap berlaku bila folder data dibuat belakangan atau dicapai lewat tautan, dan juga untuk tujuan simpan berupa tautan yang sasarannya belum ada. Ketiga kasus ini diperbaiki dan diuji di M1.

## 6. Mengirim satu request

```mermaid
sequenceDiagram
  participant U as UI
  participant D as Store
  participant E as Engine
  participant S as script-host
  U->>E: send(tab, isi draf, token batal)
  E->>D: minta konteks (draf, environment aktif)
  D-->>E: isi item dan semua induknya, variabel, cookie, sertifikat, token, izin file, status trust
  E->>S: script Pre-request satu per satu
  S-->>E: perubahan request dan variabel
  E->>E: isi variabel, auth, koneksi, kirim
  E-->>U: header, lalu body siap
  E->>S: script Post-response satu per satu
  S-->>E: hasil test dan perubahan variabel
  E->>D: simpan riwayat, cookie, perubahan variabel
  E-->>U: selesai(ringkasan)
```

Yang diterima Engine dari Store untuk satu pengiriman: isi item; setiap induk dari collection sampai folder terdekat, beserta auth, script, dan pengaturannya; variabel collection, environment aktif, dan globals, sekali untuk mengisi request dan sekali untuk dibaca script; domain yang cookie-nya boleh dipakai script; sertifikat client yang aktif; file yang boleh dibaca; token yang bisa diperbarui; dan rahasia yang dirujuk isi itu saja. Password proxy atau passphrase sertifikat yang tidak bisa dibuka tidak menghentikan pengiriman, kecuali request itu memang membutuhkannya.

UI hanya mengirim isi draf. Rahasia diambil Engine dari Store. Untuk Console, header otomatis, dan `Set-Cookie`, Engine mengirim versi tersamar; nilai aslinya baru diberikan saat pengguna memilih menampilkannya. Engine menyimpan nilai asli di memori sampai Console dibersihkan atau barisnya tergusur batas Console (bagian 13).

### 6.1 Antarmuka mesin

```rust
pub fn init();                          // paling awal di `main`, lihat bagian 6.2

impl Engine {                           // satu per workspace: memegang koneksi, cookie, dan unduhan yang ditahan
    pub async fn warm_up(&self) -> Result<(), AppError>;   // memuat sertifikat sistem, satu kali saat dibuka
    pub fn with(body_folder: PathBuf, hold: Hold, system: SystemProxy) -> Self;   // `system`: bagian 11
    pub async fn send(&self, ctx: ExecutionContext, out: Sender<EngineEvent>, cancel: CancellationToken) -> SendSummary;
    pub async fn resume(&self, id: PausedId, to: ResumeTarget, out: Sender<EngineEvent>, cancel: CancellationToken) -> SendSummary;
    pub fn discard(&self, id: PausedId);
    pub async fn new_token(&self, ctx: &ExecutionContext, wait: Duration, out: &Sender<EngineEvent>, cancel: &CancellationToken) -> Result<NewToken, TokenError>;   // bagian 9
    pub async fn snippet_request(&self, ctx: &ExecutionContext, secrets: ShowSecrets) -> Result<SnippetRequest, AppError>;
    pub async fn preview_headers(&self, ctx: &ExecutionContext) -> Result<Vec<HeaderLine>, AppError>;   // kode yang sama dengan send
    pub fn reveal(&self, id: ExchangeId) -> Option<Revealed>;   // nilai asli sebuah baris Console
}

pub enum ResumeTarget { Memory { new_limit: u64 }, File(PathBuf) }

pub enum EngineEvent {
    RequestSent(SentRequest),          // termasuk redirect, auth ulang, dan pm.sendRequest
    ResponseReceived(ReceivedResponse), // pasangan setiap RequestSent, untuk Console
    ResponseHead(ResponseHead),
    Progress(DownloadProgress),
    PausedClosed(PausedId),            // koneksi yang ditahan sudah tertutup (bagian 10)
    Sse(SseEvent),
    Body(BodyHandle),
    Console(ConsoleEntry),
    Login(LoginStep),                  // langkah login OAuth 2.0 di browser
    Script(ScriptEvent),               // mulai, log, test, galat, dan perubahan variabel sebuah script
}

pub enum Purpose { Main, Script, Token }   // ada di setiap RequestSent dan ResponseReceived

pub enum SendOutcome {
    Completed,
    Cancelled,
    Skipped,                           // pm.execution.skipRequest
    TooLarge { limit: u64, paused: Option<PausedId> },   // None: koneksi sudah ditutup
    Failed { stage: Stage, error: AppError },
}
```

Aturan memakainya:

- `ExecutionContext` memuat item, induknya, variabel, pengaturan, dan dua trait: `SecretSource` untuk membuka rahasia dan `FileAccess` untuk izin file. Aplikasi selalu mengisi `FileAccess` dengan `GrantedFiles`, termasuk lokasi folder data; nilai awalnya mengizinkan semua file. File di folder data tidak pernah dilampirkan, kecuali dari folder kerja di dalamnya.
- Lampiran dengan lokasi relatif dimulai dari folder kerja, dan diperiksa setelah lokasinya diuraikan. File yang ditolak dikirim sebagai bagian kosong dengan peringatan.
- `remove_old_bodies` dipanggil saat aplikasi dibuka, sebelum Engine pertama, dan hanya bila tidak ada salinan lain yang memakai folder itu.
- Respons yang sudah selesai disimpan ke file dengan `StoredBody::save_to`.
- Teks galat dan peringatan ikut disamarkan, karena tampil di Console.
- `ExecutionContext.scripts` memuat script yang berjalan, sudah berurutan dari collection sampai request, dan hanya yang dipercaya. `SendSummary.scripts` memuat hasilnya. Script Post-response dari unduhan yang ditahan berjalan di dalam `resume`, setelah body lengkap.
- `ExecutionContext.certificates` memuat sertifikat client yang aktif. Berkasnya baru dibaca saat mengirim, dan yang dipakai ditentukan di setiap hop redirect.

### 6.2 HTTP dibuat sendiri

`reqwest` dan `hyper` mengubah huruf header menjadi kecil dan mengelompokkan header ganda di HTTP/1.1, tanpa cara umum untuk mencegahnya. API client harus bisa mengirim persis yang diketik (FR-REQ-04, FR-CON-01). Karena itu:

- **HTTP/1.1:** codec sendiri. Ia menulis daftar header sesuai urutan, huruf, dan jumlah yang diberikan, dan tidak pernah menambah apa pun. Byte yang ditulis juga disimpan untuk Console.
- **HTTP/2:** lewat `hyper`. Protokolnya mewajibkan huruf kecil, dan pustakanya mengelompokkan header ganda menurut nama. Console menampilkan daftar field, bukan teks mentah. Path dengan `<`, `>`, atau backtick ditolak pustaka itu. Spasi dan karakter kontrol mentah tidak masuk daftar ini, karena keduanya sudah ditolak oleh Engine dan juga oleh `postman-runtime` (U4). Bila encode URL dimatikan dan path memuatnya, mode `auto` hanya menawarkan HTTP/1.1; pilihan HTTP/2 yang eksplisit memberi galat.
- **Koneksi:** DNS, TCP, proxy, dan TLS adalah langkah terpisah milik kita. Waktu tiap tahap, alamat, sertifikat, dan jenis galat langsung diketahui dari langkahnya.
- **Koneksi dipakai ulang** hanya bila semua ini sama: skema, host, port, proxy, verifikasi SSL, daftar CA, sertifikat client, versi HTTP, dan nama server TLS. Koneksi yang sedang menahan respons (bagian 10) tidak dipakai request lain. NTLM memakai satu koneksi tetap selama login, dan koneksi yang sudah login hanya dipakai ulang untuk auth NTLM yang sama. Koneksi menganggur ditutup setelah beberapa detik (NFR-06). Pada koneksi yang dipakai ulang, DNS, TCP, dan TLS tampil 0 dengan keterangan "Reused connection".
- CR, LF, dan NUL di method, URL, dan header selalu ditolak, supaya nilai variabel tidak bisa menyelipkan header atau request kedua.
- **OpenSSL tidak boleh membaca `openssl.cnf` dari luar aplikasi.** Karena itu `tls::init()` dipanggil paling awal di `main`. Di U4, berkas seperti itu terbukti bisa mematikan TLS 1.3.
- **Sertifikat sistem dimuat di latar saat aplikasi dibuka** (`Engine::warm_up`). Memuatnya butuh sekitar 75 ms. Tanpa langkah ini, request HTTPS pertama memakan 77 sampai 85 ms, di atas batas 50 ms NFR-02. Setelah itu, tambahan waktu ke localhost adalah 0,08 ms untuk HTTP dan 0,7 ms untuk HTTPS.

**Cadangan:** `libcurl` (crate `curl`). Kode kita lebih sedikit, tetapi `Host` selalu di depan, dan detail sertifikat serta brotli/zstd perlu tambahan. Hasil U4: codec sendiri lolos. Header dengan huruf campuran, ganda, dan berselang-seling, serta path dengan `..` dan `%2F`, sampai di server persis seperti ditulis, 6 dari 6 kali. Cadangan ini tidak diperlukan.

### 6.3 Perilaku yang mengikuti Postman

`postman-runtime` 7.57.0 tidak ikut dalam aplikasi, tetapi menjadi **acuan uji**: collection yang sama dijalankan di keduanya terhadap server lokal yang mencatat byte mentah.

| Hal | Aturan |
|---|---|
| Urutan kerja | Buang komentar JSON, buka file, auth, proxy, sertifikat, kirim |
| Header otomatis | Ditulis setelah header pengguna: `User-Agent`, `Accept`, `Cache-Control: no-cache`, `Host`, `Accept-Encoding: gzip, deflate, br`, `Connection`. Posisi `Content-Type`, `Cookie`, dan `Content-Length` diambil dari rekaman acuan |
| Kapan dilewati | Pengguna sudah mengisi header yang sama, atau namanya ada di `disabledSystemHeaders` |
| Body pada GET, HEAD, COPY, PURGE, UNLOCK | Dibuang kecuali `disableBodyPruning` menyala |
| Encoding URL | `%XX` yang sudah ada tidak diubah, `..` di path dipertahankan. Crate `url` tidak dipakai untuk menyusun alamat kirim |
| Redirect | Paling banyak 10. Method menjadi GET kecuali HEAD, 307, 308, atau bila diatur. Ke origin lain, `Host`, `Cookie`, `Authorization`, dan header dari tab Authorization (misalnya API Key) dilepas. Header yang diketik pengguna tetap ikut |
| Lampiran yang hilang | Tetap mengirim request seperti Postman, tetapi peringatannya tampil di area respons juga |
| `request.proxy` dan `request.certificate` dari berkas | Tidak pernah dipakai. Tipe masukan Engine tidak punya tempat untuknya |

**Bentuk body:**

| Jenis | Aturan |
|---|---|
| raw | `Content-Type` dari bahasa yang dipilih, bila pengguna tidak mengisinya. Komentar JSON dibuang |
| form-data | Pembatas 26 tanda hubung dan 24 angka, kecuali diisi sendiri. `filename*` untuk nama non-ASCII. Tipe file dari namanya, selain itu `application/octet-stream` |
| urlencoded | Key yang sama dikelompokkan di tempat key yang pertama. Key yang berupa indeks array JavaScript (angka bulat) ditaruh paling depan, urut menurut angkanya, seperti di `postman-runtime`. Spasi menjadi `%20`, dan `!'()*` ikut dikodekan |
| binary | Panjang dari ukuran file |
| GraphQL | JSON berisi `query`, `operationName`, dan `variables` |
| Kosong, atau semua baris nonaktif | Tanpa body |

File dialirkan dari disk dan tidak pernah dimuat utuh ke memori. Sumbernya bisa dibaca ulang dari awal, karena tanda tangan auth, auth ulang, dan redirect 307/308 membutuhkannya. Bila ukuran file berubah saat dikirim, pengiriman gagal dengan galat.

**Perbedaan yang disengaja:**

- Nama aplikasi kita di `User-Agent`, tanpa `Postman-Token`.
- Header ganda tetap di urutan yang diketik (HTTP/1.1).
- Bila Authorization menaruh API Key di query, key itu dibuang dari `Referer` saat redirect ke origin lain.
- HTTP/2 boleh dipakai lewat proxy pada mode `auto`.
- Header dari tab Authorization tidak ikut ke origin lain saat redirect.
- `pm.sendRequest` ke domain yang tidak diizinkan dikirim tanpa cookie (bagian 7.3).

**Perbedaan tambahan dari U4** (asumsi, menunggu konfirmasi). Uji pembanding menemukan 14 jenis perbedaan yang belum ada di daftar di atas. Semuanya diterima sebagai perbedaan yang disengaja, karena di setiap jenis Postman gagal, mengirim sesuatu yang salah, atau kehilangan data. Bila ada yang Anda tolak, Engine yang diubah.

1. Teks header selalu dikirim sebagai UTF-8. Postman memakai Latin-1 atau memberi galat.
2. Bila encode URL dimatikan, huruf non-ASCII di URL dikirim sebagai UTF-8. Postman memakai Latin-1 atau memberi galat.
3. Tanda kutip dan ganti baris di nama field form-data menjadi `%22`, `%0D`, dan `%0A`. Postman mengirimnya mentah.
4. `Transfer-Encoding: chunked` yang diisi pengguna dikirim tanpa `Content-Length`. Postman mengirim keduanya.
5. Cookie dipilih ulang di setiap langkah redirect. Di Postman, cookie yang sudah dihapus tetap terkirim.
6. Cookie yang dihapus lalu disetel lagi dihitung sebagai yang terbaru (RFC 6265). Di Postman ia kembali ke urutan lamanya.
7. `Referer` saat redirect tidak memuat login dan fragmen.
8. `Location` berisi UTF-8 dikodekan satu kali, bukan dua kali.
9. Redirect 307 dengan body dari file tetap berjalan. Di Postman request itu habis waktu.
10. Redirect 307 mempertahankan pembatas multipart yang diisi pengguna.
11. Header API Key yang namanya berupa angka tetap di tempat biasanya.
12. Respons `zstd` dan `x-gzip` didekode.
13. Label gzip yang salah menampilkan body mentah dengan peringatan, bukan galat.
14. Body yang terputus menjadi galat, dan bagian yang sudah diterima dipertahankan. Postman melaporkannya sebagai berhasil.

**Perbedaan yang ditemukan di M2** (asumsi, menunggu konfirmasi). Semuanya menyangkut isian yang jarang atau tidak sah. Tiap jenis punya tanda sendiri di uji pembanding.

15. Dua header yang namanya hanya berbeda huruf besar-kecil dikirim keduanya. Postman membuang yang pertama.
16. Cookie tanpa nama dan tanpa nilai tidak disimpan.
17. Nilai yang jenisnya tidak sesuai format (angka, `true`, `null`, atau objek di tempat teks) dikirim sebagai teksnya, atau dilewati. Postman menulis "null", "undefined", atau "[object Object]" untuk sebagian di antaranya.
18. Dua baris `Host` dikirim seperti diketik. Di Postman request itu gagal.
19. Item tanpa method menjadi GET tanpa body. Postman tetap mengirim body-nya.
20. Port yang memuat tanda `+` ditolak.
21. API Key di query tanpa nilai dikirim sebagai `k=`, bukan `k`.
22. Nama di `disabledSystemHeaders` dicocokkan tanpa membedakan huruf besar-kecil.

Angka uji pembanding U4: 237 dari 260 kasus sama. Sisanya 23 kasus dalam 16 jenis: 2 jenis sudah ada di daftar awal, 14 jenis adalah daftar bernomor di atas. Pada kasus acak, 2.998 dari 3.000 sama, dan pada ukur ulang 9.994 dari 10.000. Semua selisih di kasus acak adalah jenis nomor 6.

Uji pembanding memuat daftar ini supaya perbedaan lain terlihat sebagai kesalahan. Acuannya dijalankan dengan `useWhatWGUrlParser: true`; bawaannya memakai aturan encoding lama.

### 6.4 Waktu, batas, dan pembatalan

- Batas waktu request memakai satu timer, dan berhenti saat respons berjenis `text/event-stream` mulai diterima.
- **Membatalkan** adalah satu tindakan bagi pengguna dan beberapa langkah di Engine: token batal dipasang, koneksi ditutup (HTTP/2: aliran direset), `script-host` dimatikan, dan `pm.sendRequest` yang berjalan ikut berhenti. Karena token diperiksa di setiap langkah, request yang dibatalkan saat persiapan tidak pernah terkirim.
- Yang sudah diterima sebelum dibatalkan atau sebelum batas waktu habis tetap tersimpan dan bisa ditampilkan.
- Batas waktu berlaku untuk seluruh pengiriman, termasuk request ulang untuk Digest dan NTLM. Unduhan yang dilanjutkan ("Load more", simpan ke file) tidak punya batas waktu; yang menghentikannya Cancel.
- Redirect berhenti setelah 1.000 langkah, berapa pun batas yang diminta berkas.
- Pasangan baris Console muncul setelah pertukaran HTTP-nya selesai. Unduhan panjang dan SSE yang masih terbuka belum tampil di Console.
- Pencarian DNS sistem yang sedang berjalan tidak bisa dihentikan. Hasilnya diabaikan, dan UI tidak menunggu.
- Untuk SSE, pesan yang sudah diterima tetap disimpan. Layar memegang 10.000 pesan terbaru, paling banyak 20 MB. Seluruhnya ada di body respons di disk, dan daftar dari History dibaca lagi dari sana dengan pengurai yang sama.

## 7. Script

### 7.1 Cara kerja

Pustaka `postman-sandbox` versi browser adalah satu berkas JavaScript 2 MB yang memuat seluruh `pm.*`, `chai`, `lodash`, `moment`, `ajv`, dan lainnya. Kita menjalankannya **tanpa diubah** di QuickJS, lalu menjawab pesan-pesannya dari Rust. U1 membuktikannya di macOS: sandbox siap 41 sampai 48 ms setelah proses dimulai; uji unit milik `postman-sandbox` lolos 359, dibanding 360 di Chrome, dan satu-satunya selisih adalah `Intl`; collection tiga tingkat menghasilkan 159 dari 159 kejadian dalam urutan yang sama dengan `postman-runtime`. Di aplikasi jadi, UI tetap menjawab selama script berjalan: setiap huruf diproses dalam paling lama 2,2 ms. Yang belum diuji: Windows dan Linux.

1. Satu proses `script-host` melayani satu pengiriman, lalu dibuang. Dengan begitu script satu collection tidak pernah berbagi memori dengan rahasia collection lain.
2. Satu proses cadangan disiapkan saat collection yang dipercaya dan berisi script dibuka. Begitu satu pengiriman mengambilnya, cadangan baru disiapkan di latar. Untuk tab yang dipulihkan saat aplikasi dibuka, cadangan dimulai setelah jendela bisa dipakai, supaya NFR-01 tidak terganggu. Cadangan dihentikan bila tidak ada lagi tab dari collection berscript yang terbuka.
3. Sebelum sandbox dimuat, pembuka buatan kita menyediakan yang tidak ada di QuickJS: timer, `File`, `Blob`, `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`, `structuredClone`, `Event`, `EventTarget`, `AbortController`, `AbortSignal`, `crypto`, dan sebagian `crypto.subtle`. Dua bagian diganti kode native tanpa mengubah berkas sandbox: pembantu `Buffer` (utf8, hex, base64, latin1), dan PBKDF2 milik CryptoJS, yang untuk 100.000 putaran turun dari lebih dari 10 detik menjadi 18 ms. Pembuka, sandbox, dan pembuat code snippet dikompilasi menjadi bytecode di `build.rs` dengan versi `rquickjs` yang sama; itu yang menurunkan waktu siap dari 133–206 ms menjadi 41–48 ms. Bytecode tidak pernah dibaca dari luar program yang ditandatangani.
4. Pengatur di Engine meniru `postman-runtime`: urutan script, perubahan variabel dan request, `pm.sendRequest`, cookie, `skipRequest`, dan batas waktu. Hasilnya dicocokkan dengan rekaman dari runtime asli.
5. Body respons dialirkan Engine lewat pipa sebagai potongan byte mentah, bukan lokasi file. Di `script-host` potongan itu menjadi satu `Buffer`.
6. Beberapa `pm.sendRequest` yang dipanggil berurutan dimulai dari satu tugas, sesuai urutan panggilannya. Paling banyak sepuluh berjalan bersamaan; sisanya menunggu giliran. Kode uji U1 memakai satu thread per request, dan di sana dua request paralel tertukar urutannya pada 5 dari 20 kali jalan. Sejak M5 urutannya tetap dan diuji.

**Tidak ada contoh sebelumnya.** Beberapa API client Rust memakai mesin JavaScript, tetapi semuanya menulis `pm.*` sendiri. Karena itu uji ini didahulukan.

### 7.2 Penghentian

| Lapisan | Kapan |
|---|---|
| Timer milik sandbox | Di batas waktu script (awalnya 10 detik) |
| Penghenti QuickJS | Batas + 0,5 detik, untuk `while(true){}`, regex, dan rantai promise |
| Aplikasi mematikan proses | Batas + 1 detik |

Memori mesin dibatasi 512 MB, atau 1 GB bila body respons di atas 20 MB. Seluruh proses boleh memakai paling banyak 384 MB di atas batas itu (asumsi, menunggu konfirmasi). Bila mesin menolak memberi memori, atau melempar galat yang tidak bisa ditangkap script, proses diakhiri dan galat script menyebutkan sebabnya ("the script used too much memory"). Tanpa aturan ini QuickJS bisa melaporkan berhasil atau menggantung. Proses yang pernah dihentikan tidak dipakai lagi.

Terukur di U1 dengan batas 10 detik: 34 dari 34 script tanpa akhir berhenti. Yang paling lambat berhenti setelah 11,01 detik, 10 ms di atas batas ketat 11,00 detik. Dari 22 masukan yang sengaja dibuat merusak, tidak satu pun membuat proses mati secara native. Tetapi 5 di antaranya baru berhenti saat proses dimatikan di 11,01 detik, jadi pengguna menunggu 11 detik untuk kasus seperti itu. Sejak M5 kasus-kasus itu juga berhenti sendiri, paling lambat setengah detik setelah batasnya.

### 7.3 Isolasi

QuickJS **tidak** dianggap batas keamanan. Celah di mesin ini dilaporkan dieksploitasi pada Desember 2026 (RUSTSEC-2026-0709). Karena itu:

- Di macOS dan Linux, `script-host` mengunci dirinya sendiri sebelum membaca masukan apa pun. Di Windows, AppContainer dibuat oleh aplikasi utama.
- **Urutan mulai:** muat zona waktu, tutup file yang tidak dipakai, kunci, buktikan, lalu terima script. Zona waktu dimuat lebih dulu, karena setelah terkunci jam lokal diam-diam menjadi UTC.
- `script-host` **membuktikan** pengunciannya sebelum menerima script. Ia mencoba membaca file uji, menghubungi port lokal uji lewat TCP dan UDP, menjalankan program lain, membaca lingkungan aplikasi utama, serta menghubungi layanan keychain, clipboard, dan pembuka aplikasi. Hanya jawaban "tidak diizinkan" yang dianggap bukti; "tidak ditemukan" atau waktu habis dianggap gagal. Bila satu saja gagal, script tidak dijalankan dan UI menyebutkan sebabnya. Proses yang mati sebelum menyatakan siap diperlakukan sama. Ini berlaku juga untuk build pengembangan dan mode alat.
- **Script tidak dirilis di sebuah sistem operasi sebelum penguncian di sana terbukti.** Di sistem yang belum lolos, request tetap bisa dikirim tanpa script.

| Sistem | Penguncian |
|---|---|
| macOS | `sandbox_init` dengan aturan "tolak semua", kecuali membaca informasi perangkat keras dan prosesnya sendiri. Program lain tidak bisa dijalankan sama sekali. Hasil U1 pada macOS 27: 32 dari 32 percobaan ditolak, dengan batas yang tertulis di bawah tabel ini |
| Linux | Landlock dan seccomp |
| Windows | AppContainer tanpa kemampuan jaringan, ditambah Job Object |

**Mengapa bukan App Sandbox biasa.** U1 menunjukkan bahwa App Sandbox polos memblokir file dan jaringan, tetapi dari dalamnya script masih bisa membuka aplikasi lain dan URL, menemukan item keychain, membaca lingkungan aplikasi utama, dan menjangkau clipboard. App Sandbox dengan aturan larangan tambahan juga lolos 32 dari 32 dan disimpan sebagai cadangan, karena Apple menandai `sandbox_init` sebagai usang. Keduanya tidak bisa dipasang bersamaan. Keduanya diuji ulang di setiap versi macOS baru. `script-host` tidak boleh ditautkan ke CoreFoundation atau Security.

**Batas bukti ini.** Angka 32 dari 32 terulang saat ukur ulang, untuk kedua cara penguncian. Tetapi 10 dari 32 baris gagal karena satu sebab yang sama (program lain tidak bisa dijalankan), dan 7 baris dihitung ditolak atas jawaban selain "tidak diizinkan". Semuanya dijalankan dengan tanda tangan ad hoc di satu Mac. Developer ID, notarisasi, Mac bersih, macOS 14 atau 15, dan Mac Intel belum dicoba. Uji "penguncian sengaja dilepas" (`script-host` menolak dengan kode keluar 77) hanya dijalankan oleh pembuat uji; saat ukur ulang perintahnya diblokir, jadi belum terkonfirmasi. Penolakan untuk kasus "izin jaringan ditambahkan" tidak ada di berkas hasil mana pun. Uji pembanding, yaitu percobaan yang sama tanpa penguncian, juga tidak diulang saat ukur ulang. Biaya penguncian saat proses dimulai: nilai tengah 5,4 sampai 5,5 ms, dibanding 1,6 ms tanpa penguncian.

Hasil script disaring di Engine:

- Lokasi file baru di `pm.request.body` ditolak. Bila tidak, script bisa menyuruh Engine mengirim file apa pun. Di `pm.sendRequest`, semua lampiran file dibuang dengan peringatan di Console, sama seperti di Postman.
- **Cookie.** Script hanya bisa membaca, menulis, dan menghapus cookie untuk domain request utama dan domain yang diizinkan (FR-COK-02). `getAllCookies` dan `removeAllCookies` dibatasi ke domain yang sama.
- **Domain request utama** adalah host dari URL di isi draf yang dikirim, setelah variabel diisi, dihitung sebelum script pertama berjalan. Bila script mengganti host itu, langsung atau lewat variabel, request tetap dikirim. Tetapi bila host barunya tidak ada di daftar yang diizinkan, `pm.cookies` kosong, operasi cookie untuk host itu ditolak, dan Console menyebutkan sebabnya.
- `pm.sendRequest` ke domain lain dikirim tanpa cookie tersimpan, dan balasannya dibersihkan dari cookie dan `Set-Cookie`. Pemeriksaan diulang di setiap redirect.
- Template `pm.visualizer` dikompilasi di `script-host`, bukan di aplikasi utama. Yang keluar hanya HTML dan datanya.

Yang tetap bisa dilakukan script yang dipercaya: mengirim variabel yang bisa dibacanya ke mana pun lewat `pm.sendRequest`. Itu memang fungsinya. Pengendalinya adalah kepercayaan (K-07) dan catatan di Console.

### 7.4 Kepercayaan (trust)

- Collection yang dibuat di aplikasi: dipercaya. Collection hasil impor: belum dipercaya. Request terkirim tanpa script, dan banner menjelaskan hal itu.
- Tombol "Review scripts" menampilkan semua script beserta lokasinya. Kepercayaan bisa dicabut kapan saja.
- Impor ulang yang menimpa collection mengembalikan statusnya menjadi belum dipercaya.
- **Status efektif** sebuah item adalah `untrusted` bila collection, salah satu folder induk, atau item itu sendiri belum dipercaya. Script hanya berjalan bila status efektifnya dipercaya. Tanda pada folder dan request disimpan di `node.script_trust`.
- Pemulihan dari tempat sampah ikut aturan ini: item yang folder asalnya sudah tidak ada kembali ke akar collection, dan membawa tanda `untrusted` bila folder itu belum dipercaya. Status efektif dihitung **sebelum** setiap tindakan yang mengubah induk: pindah (juga di dalam collection yang sama), duplikat, "Save as", penyimpanan dari History, dan pemulihan. Bila item belum dipercaya dan tempat barunya dipercaya, pindah dan "Save as" memunculkan dialog Trust. Duplikat dan pemulihan langsung menulis tanda `untrusted` pada item itu. Di Store (M1), item yang dipindah, diduplikat, atau disimpan sebagai item baru dari tempat yang belum dipercaya selalu mendapat tanda `untrusted` sendiri, jadi sebuah item tidak pernah menjadi dipercaya hanya karena berpindah. Mulai M2, duplikat juga menyegel salinan rahasianya sendiri dan tidak berbagi baris `secret` dengan sumbernya (asumsi, menunggu konfirmasi).
- **Dialog Trust** yang dibuka dari ikon perisai atau pita selalu berlaku untuk induk teratas yang belum dipercaya di jalur item itu: collection, atau folder bila collection-nya sudah dipercaya. Isinya semua script di induk itu dan di bawahnya. "Trust and enable scripts" menyetel `collection.script_trust` menjadi `trusted` bila induk itu collection, dan menghapus tanda pada semua item yang ditampilkan. Dialog saat memindah atau "Save as" hanya berlaku untuk item yang dipindah beserta isinya.
- Saat Send ditekan, tab memakai status efektif itemnya saat itu. Status di draf dan riwayat dipakai bila item asalnya tidak ada, atau saat menyimpan ke collection lain.
- **Tab dari History** punya satu syarat tambahan. Bila script di riwayat berbeda dari script item itu sekarang dan status di riwayat `untrusted`, script-nya tidak dijalankan sampai ditinjau di tab itu. Tanpa aturan ini, script yang sudah dihapus karena berbahaya bisa berjalan lagi dari riwayat.

### 7.5 Dukungan `pm.*`

| Kelompok | Fase 1 | Catatan |
|---|---|---|
| `pm.test`, `pm.expect`, `pm.info`, `pm.request`, `pm.response`, semua scope variabel | Ya | Kode Postman |
| `pm.sendRequest`, `pm.cookies` | Ya | Dijalankan Engine, dengan penyaringan di 7.3 |
| `pm.execution.skipRequest`, `location`, `setNextRequest` | Ya | `setNextRequest` baru berpengaruh di Runner |
| `require()` pustaka bawaan | Ya | Kode Postman |
| `pm.visualizer` | Sebaiknya | Tampil di jendela `web-host` |
| `pm.vault`, `pm.iterationData` | Fase 2 | `pm.vault` memberi pesan "belum didukung" |
| `pm.require` paket npm, `pm.execution.runRequest`, `pm.datasets`, `pm.message`, `pm.mock`, `pm.state` | Tidak | Memberi pesan "belum didukung", bukan `TypeError` (asumsi, menunggu konfirmasi) |

**Beda dari Postman:**

- `Intl` tidak ada di QuickJS, dan memakainya memberi galat biasa. Metode yang memakai locale tetap berjalan, tetapi tanpa data locale: `Date.toLocaleString`, `toLocaleDateString`, `toLocaleTimeString`, `Number.toLocaleString`, `BigInt.toLocaleString`, dan `String.localeCompare`. Hasilnya bisa berbeda dari Postman tanpa galat, jadi tiap metode memberi satu peringatan di Console per script.
- Crate `ferrijs-intl` sudah diuji di U1 dan **tidak dipakai** (asumsi, menunggu konfirmasi). Dari 1.125 hasil, 1.039 sama dengan Node dan 86 berbeda. Contohnya, tanggal bawaan `id-ID` menjadi `01/01/1970`, bukan `1/1/1970`. Crate itu juga membuat program menjadi 20,6 MB.
- `RegExp.$1` dan stream (`ReadableStream`, `CompressionStream`) tidak ada.
- `crypto.subtle` hanya mendukung: digest, HMAC, AES-CBC, AES-CTR dengan pencacah 128 bit, AES-GCM dengan IV 96 bit dan tag 128 bit, PBKDF2, HKDF, dan RSASSA-PKCS1-v1_5. Format kuncinya `raw`, `pkcs8`, dan `spki`. Selain itu ditolak dengan `NotSupportedError`. HMAC-SHA-256 (`importKey('raw')` lalu `sign`) wajib ada, karena hanya itu yang ditemukan di survei.
- Kata-kata galat mesin berbeda, misalnya "cannot read property 'x' of undefined", dan "not a function" tanpa nama fungsinya. Test yang mencocokkan teks galat bisa gagal.
- `Date.toString` tidak memuat nama zona waktu. `Date.parse` menerima selisih zona tanpa menit seperti `+07`, yang di Node menghasilkan `NaN`. Digit terakhir sebagian hasil hitung, misalnya `Math.tan(10)`, bisa berbeda.
- Survei U1 atas 390 collection terbuka, 240 di antaranya berscript: `Intl`, `RegExp.$1`, `pm.vault`, dan Visualize dengan pustaka CDN tidak ditemukan. `crypto.subtle` dan `pm.require` hanya ada di masing-masing satu repositori. API lama `postman.*` dipakai 66 collection, jadi wajib jalan. Metode `toLocale*` ditemukan 1 kali.
- Perhitungan berat (RSA di JavaScript, JSON puluhan MB) lebih lambat. Terukur di U1: tanda tangan RSA-2048 di JavaScript 0,48 sampai 0,60 detik; HMAC-SHA256 atas 1 MB 0,32 sampai 0,33 detik; `pm.response.json()` atas 5 MB 60 sampai 62 ms. Semuanya di bawah batas roadmap.

### 7.6 Bila gagal

QuickJS dianggap tidak cukup bila uji kecepatan atau kecocokan di U1 tetap gagal setelah diperbaiki. **Hasil U1: syarat itu tidak terpenuhi, jadi QuickJS tetap dipakai.** Di macOS, uji kecepatan lolos kecuali bagian JSON 50 MB (bagian 10). Uji kecocokan lolos untuk uji unit sandbox dan urutan script; dua selisih menjadi pekerjaan: snippet RestSharp (M4) dan urutan `pm.sendRequest` paralel (M5). `ferrijs-intl` sudah diuji dan tidak dipakai (bagian 7.5); tidak adanya `Intl` bukan alasan berganti mesin, karena di survei 240 collection berscript `Intl` tidak ditemukan. Kegagalan **isolasi** tidak diselesaikan dengan mengganti mesin: script tidak dirilis di sistem itu.

1. **QuickJS tidak cukup:** mesin diganti V8 (`v8` 158.1). Proses, pesan, dan ujinya tetap. Biayanya: aplikasi puluhan MB lebih besar, izin `allow-jit`, dan pembaruan keamanan yang jadwalnya tidak teratur.
2. **Sandbox Postman tidak bisa ditanam sama sekali:** menyertakan Node khusus untuk script. Ini mengubah ukuran dan keamanan aplikasi, jadi dibawa ke Anda dulu.

### 7.7 Mode alat

`script-host` juga punya mode alat, dengan penguncian yang sama. Setiap alat memakai prosesnya sendiri dan tidak pernah berbagi dengan alat lain atau script pengguna:

- **Code snippet:** `postman-code-generators`, yang kita bundel dan periksa dengan hash. Di U1, 5.202 dari 5.202 snippet atas 51 request contoh sama dengan Node. Pada 1.727 request dari collection survei, 18.957 dari 18.997 sama dan 40 berbeda: 36 adalah snippet RestSharp saat host atau port di URL berupa variabel, dan 4 hanya beda kata-kata galat. Perbaikan RestSharp masuk M4, dan perbandingan atas 1.727 request itu disimpan sebagai uji.
- **Berkas PAC** untuk proxy (bagian 11), yang diperlakukan sebagai kode tidak tepercaya. PAC hanya menerima skema, host, dan port; path, query, dan login dibuang supaya tidak bocor lewat pencarian DNS. Alat ini menerima satu berkas dan menjawab satu pertanyaan pada satu waktu. Saat berkas meminta alamat sebuah nama, proses itu berhenti dan menyebut namanya; Engine mencarinya, lalu berkas dijalankan lagi dari awal dengan jawaban itu. Jadi proses terkunci tidak pernah membuka jaringan.

  | Hal | Batas |
  |---|---|
  | Ukuran berkas | 1 MB |
  | Nama yang dicari per pertanyaan | 20, masing-masing 5 detik; yang tidak terjawab dianggap tidak dikenal |
  | Satu pertanyaan seluruhnya | 20 detik |
  | Memori proses | 64 MB |
  | Proses yang menganggur | dihentikan setelah 30 detik |

## 8. Variabel

Satu modul di `core` dipakai untuk pratinjau, popover, code snippet, dan pengiriman. Aturannya ditulis ulang dari SDK Postman dan diuji terhadapnya. Aturan lengkapnya ada di [model data](data-model.md).

Dua peringatan kita tambahkan sendiri: variabel yang tidak ditemukan dan referensi melingkar. Keduanya tampil sebelum kirim tetapi tidak menghalangi pengiriman.

## 9. Auth dan OAuth 2.0

Semua auth ditulis di Rust. Algoritmenya mengikuti `postman-runtime` (Apache-2.0), sehingga nama parameter dan perilaku kecilnya sama.

| Kelompok | Kapan |
|---|---|
| API Key, Basic, Bearer, JWT Bearer | Request dasar |
| OAuth 2.0 | Wajib di Fase 1 (FR-AUTH-03). Implicit, pembaruan token, dan token tersimpan juga sudah dibuat (FR-AUTH-04) |
| Digest, AWS Signature, OAuth 1.0a, NTLM, Hawk, ASAP, EdgeGrid | Dari impor, sudah dibuat (FR-AUTH-05). Hasilnya dibandingkan dengan `postman-runtime` |

Request impor dengan jenis auth yang belum dibuat **tidak dikirim**, dan pesannya menyebutkan sebabnya. Mengirimnya tanpa auth akan menyesatkan.

OAuth 2.0:

- Grant wajib: Authorization Code, Authorization Code + PKCE, Client Credentials, Password. Implicit juga didukung untuk server lama.
- Login memakai browser sistem dan alamat balik `http://127.0.0.1:{port}`. Port bisa acak atau tetap, karena sebagian penyedia menolak port acak.
- Alamat balik `oauth.pstmn.io` milik Postman tidak dipakai. Login di jendela aplikasi menyusul di Fase 2 (FR-AUTH-06), dan tidak memakai `web-host`, karena halaman login butuh jaringan dan navigasi yang justru dilarang di sana.
- `state` dibuat otomatis bila kosong, dan selalu diperiksa. Jawaban dengan `state` yang salah ditolak, dan jawaban yang benar tetap ditunggu. Seluruh login paling lama 5 menit.
- Alamat balik hanya boleh `http` ke `127.0.0.1`, `[::1]`, atau `localhost`. Tanpa port, Engine memilih port kosong. Pendengarnya hanya ada selama login berlangsung.
- Request token memakai proxy, CA, dan sertifikat client yang sama dengan request biasa. Request itu tidak mengikuti redirect dan tidak membawa cookie, supaya client secret tidak terkirim ke tempat lain.
- Client tanpa secret diperlakukan sebagai client publik: `client_id` dikirim di body, tanpa header Basic.
- Request yang memakai OAuth 2.0 tanpa token tetap dikirim, dengan peringatan di Console.
- **Implicit.** Token datang di belakang tanda `#`, yang tidak pernah dikirim browser ke alamat balik. Karena itu halaman balik kita memuat satu skrip kecil yang mengirim bagian itu lewat `POST` ke alamat yang sama. CSP halaman hanya mengizinkan skrip itu. `POST` hanya diterima untuk grant ini, dan `state` tetap diperiksa.
- **Pembaruan token.** Token tersimpan yang berakhir kurang dari 10 detik lagi diperbarui sebelum script Pre-request dan sebelum request dikirim, dengan batas 30 detik. Satu token hanya diperbarui satu kali pada satu waktu: request lain yang memakainya menunggu hasil yang sama, karena banyak server menerima satu refresh token hanya satu kali. Engine mengingat token terbaru sampai Store selesai menulisnya.
- **Bila pembaruan gagal,** request tetap dikirim dengan token lama, karena hanya server yang tahu apakah token itu masih diterima. Kegagalannya tampil di Console dan toast.
- Token tanpa `refresh_token` atau tanpa `expires_in` tidak diperbarui otomatis. Begitu pula Client Credentials bila servernya tidak memberi refresh token.

## 10. Respons besar

1. Batas awal 50 MB, dihitung setelah dekompresi. Bisa diubah per aplikasi.
2. Body sampai 1 MB disimpan di memori. Yang lebih besar ditulis ke folder sementara dengan izin `0600`, lalu dihapus saat tab ditutup, respons dibersihkan, request dikirim lagi, atau aplikasi ditutup. Sisa akibat aplikasi mati mendadak dihapus saat dibuka.
3. **Lewat batas:** Engine berhenti membaca dan mempertahankan yang sudah diterima. Selama koneksinya masih terbuka, "Load more" dan "Save full response" **melanjutkan respons yang sama tanpa mengirim ulang**. U4 membuktikannya terhadap server uji: lebih dari 1.100 kali berhenti dan lanjut pada 40 MB data, tanpa satu byte pun hilang. Bila server sudah menutup koneksi, teksnya berubah menjadi "Send again", karena itu penting untuk POST.
4. Saat batas terlampaui, riwayat dan cookie sudah disimpan, tetapi script Post-response belum dijalankan. Script berjalan satu kali setelah body lengkap, baik dimuat maupun disimpan ke file. Bila sisanya tidak pernah diterima, script tidak dijalankan. Koneksi ditahan sampai tab ditutup, request dikirim lagi, atau 10 menit berlalu (asumsi, menunggu konfirmasi). Selama ditahan, Engine membaca 2 MB setiap 15 detik supaya server tidak menutup koneksi. Bila koneksi itu putus lebih dulu atau 10 menit habis, Engine mengirim `PausedClosed`, dan UI mengganti tombolnya menjadi "Send again".

   Engine tidak bisa melihat bahwa server sudah menyerah selama masih ada data yang belum dibaca. Jadi melanjutkan tetap bisa berakhir dengan body terputus, juga sebelum 10 menit. Terukur di U4 dengan berkas 200 MB yang ditahan 900 detik tanpa dibaca: Node, Python `http.server`, Go `net/http`, dan WEBrick melanjutkan sampai lengkap; Apache 2.4.67 (Timeout 60) dan Node dengan batas 30 detik terputus di sekitar 13,6 MB, dan itu baru ketahuan saat dilanjutkan. Dengan bacaan kecil dari Engine selama 300 detik, keenam server lengkap. nginx dan Kestrel belum diukur.
5. Console menyimpan paling banyak 256 KB pertama dari tiap body.
6. Cara tampil menurut ukuran (diukur di U3; angkanya tetap):

| Ukuran | Body request dan script | Respons |
|---|---|---|
| Sampai 2 MB | Editor lengkap | `BigTextView` |
| 2–10 MB | Editor tanpa pewarnaan | `BigTextView` |
| Di atas 10 MB | Hanya bisa dilihat; isi dari file | `BigTextView` |
| Satu baris di atas 500.000 byte | Tidak bisa diketik sampai dirapikan; Beautify, salin, cari, undo, dan mengganti pilihan tetap bisa. Keterangannya tampil di atas editor | `BigTextView` |

Hasil U3 untuk tabel ini, di jendela nyata 120 Hz dengan layar terkunci:

- **Editor, JSON 2 MB dengan banyak baris:** bingkai setelah satu ketikan selesai dalam 9,4 sampai 10,6 ms.
- **Editor, JSON 2 MB dalam satu baris: belum andal.** Pada ukur ulang ada 14 sesi: sembilan memberi p95 11,3 sampai 15,5 ms, dan lima memberi 18,0 sampai 21,0 ms, di atas 16,7 ms. Tidak ada ketikan di atas 50 ms. Sebab sesi lambat belum diketahui. Karena itu batas untuk teks satu baris diturunkan ke 500.000 byte di M2. Di batas itu p95 satu ketikan 4,0 ms dengan wrap dan 7,4 ms tanpa wrap, tetapi diukur tanpa jendela.
- Memori naik dari 162 MB ke 346 MB selama mengetik di JSON 2 MB dengan banyak baris. Sebabnya ditemukan dan diperbaiki di M2: penyimpan warna menahan data setiap baris di atas kursor. Pada uji tanpa jendela, kenaikannya dulu 20 ke 106 MB dan sekarang 21 ke 26 MB. Di jendela nyata belum diukur ulang.
- Riwayat undo dibatasi 64 MB seluruhnya, dan langkah terbaru selalu disimpan. Mencari di editor berhenti setelah 100 ms dan menandai hasilnya belum lengkap.
- Baris di atas 5.000 byte tidak diwarnai di editor.
- **`BigTextView`, 100 MB:** bergulir dengan p95 8,7 sampai 9,3 ms. Saat berkas 100 MB berbaris banyak dibuka ada satu atau dua bingkai lambat (25,8 sampai 56,9 ms), dan satu sesi punya satu bingkai 25,7 ms saat menggulir. Tidak ada jeda di atas 100 ms. Laporan awal "0 bingkai lambat" tidak terulang.
- JSON 10 MB dalam satu baris dirapikan dalam 23 ms di thread pekerja; di jendela 26 sampai 33 ms, dan satu kali 226 ms. Bingkai terpanjang selama itu 9,7 ms.
- Batas lain: salin paling banyak 32 MiB, pencarian paling banyak 100.000 hasil, satu kecocokan regex paling panjang 64 KB. Berkas dibaca per potongan pada posisi tertentu, bukan dengan `mmap`.

**`BigTextView`** membaca body langsung dari memori atau file, dan hanya menyusun baris yang terlihat. Indeks baris, perapian, dan pencarian dikerjakan thread pekerja. Teks mentah tampil lebih dulu sampai perapian selesai. Lipatan ada untuk JSON dan XML yang sudah dirapikan. HTML dirapikan tanpa lipatan. Bila format yang dipilih tidak cocok dengan isinya, teks tampil apa adanya dengan keterangan di atasnya. Baris yang sangat panjang dipotong saat digambar, bukan di datanya.

**Memori setelah tab ditutup: belum selesai.** Untuk body yang dibaca dari file, memori turun kembali: 82 MB sebelum dibuka, puncak 160 MB, lalu 101 sampai 124 MB setelah ditutup. Angkanya tidak kembali penuh ke awal. Untuk body 3 sampai 4 MB yang disimpan di memori, membuka dan menutup 60 kali menyisakan 323 MB. Laporan U3 mengusulkan memanggil `malloc_zone_pressure_relief` setelah tab ditutup. Pengukuran ulang menunjukkan panggilan itu mengembalikan 0 MB, jadi aturan itu **tidak** dipakai.

Sebabnya: macOS menahan blok berukuran 2 MB ke atas yang sudah dilepas sampai ukuran yang sama diminta lagi. Aturan sejak M2: tidak ada teks besar yang dikumpulkan dalam satu blok yang terus membesar. Body di atas 1 MB ditulis ke file, teks di memori disimpan per potongan 1 MB, dan hasil perapian yang besar masuk ke file. Di mesin HTTP saja, 60 body berukuran 3 sampai 4 MB menyisakan 4,5 MB. Di aplikasi jadi belum diukur. Body XML 50 MB masih menyisakan 188 MB, karena XML dan HTML dirapikan dari satu blok.

**Nilai panjang di kolom dan tabel** (U2; asumsi, menunggu konfirmasi). Nilai satu baris di atas 16 KiB ditampilkan terpotong: 2 KiB pertama ditambah tanda sisa, dan isinya diubah lewat editor. Alasannya: mengetik di nilai 100 KB memakan sekitar 14 ms per ketikan, dan di 1 MB sekitar 150 ms. Tabel key-value di atas kira-kira 1.000 baris hanya menggambar baris yang terlihat. Nama ditampilkan satu baris dan dipotong di 1.024 byte, dan karakter pembalik arah teks dibuat terlihat.

Script menerima body lengkap (bagian 7.1) sampai batas body untuk script: **50 MB**, dengan memori script 1 GB untuk body di atas 20 MB (asumsi, menunggu konfirmasi). Pilihan lainnya: memori tetap 512 MB dan batas body 25 MB. Di atas batas itu, script Post-response tidak dijalankan dan Test Results menyebutkan sebabnya. Di atas 50 MB muncul peringatan memori.

Terukur di U1. Dengan 512 MB, body 50 MB bisa diurai satu kali dalam sekitar 0,5 detik, dengan puncak proses 637 MB. Dengan pemeriksaan yang lazim, yang mengurai lebih dari sekali, hanya 25 MB yang lolos; 30 MB gagal dengan "the script used too much memory". Dengan 1 GB, 50 MB lolos dalam sekitar 1 detik dengan puncak proses 1.096 MB. Di atas 50 MB sandbox Postman sendiri mengosongkan `responseBody`, jadi Postman berperilaku sama.

## 11. Jaringan

**Proxy.** HTTP, HTTPS, SOCKS4, dan SOCKS5, dengan login username dan password serta daftar pengecualian. Login NTLM atau Kerberos ke proxy tidak ada di Fase 1.

| Sumber | Cara |
|---|---|
| Pengaturan sistem | Crate `proxy-watch` 0.4.0 di balik antarmuka sendiri (`SystemProxy`), dibaca lagi untuk setiap request. Yang pernah terbaca hanya "tanpa proxy" (0,29 sampai 0,51 ms), karena komputer uji tidak memakai proxy **[UJI]**: proxy atau PAC yang benar-benar disetel di sistem belum pernah dibaca. Uji otomatisnya memakai pengaturan tiruan |
| Berkas PAC | Dimuat langsung tanpa proxy, paling besar 1 MB, dan dipakai ulang selama 5 menit. Dijalankan di `script-host` mode alat (bagian 7.7); pencarian DNS-nya dijawab Engine. Fungsi bawaan macOS tidak dipakai, karena membuang hasil `HTTPS` dan `SOCKS5`, sehingga request bisa terkirim langsung tanpa peringatan |
| Deteksi otomatis (WPAD) | Belum didukung; request dihentikan dengan galat yang menyebutkannya. Harus diselesaikan sebelum rilis di Windows, karena di sana pilihan itu menyala sejak awal |
| Variabel lingkungan | Hanya bila pengguna memilihnya, dan hanya bila sistem tidak memakai proxy |

- Proxy dipilih lagi untuk setiap hop redirect. Pada mode System, alamat komputer sendiri (`localhost` dan alamat loopback) selalu langsung, seperti di browser (asumsi, menunggu konfirmasi).
- Dengan SOCKS4 dan SOCKS5, nama host dicari oleh proxy, bukan oleh komputer ini (asumsi, menunggu konfirmasi).
- Bila proxy tidak bisa ditentukan, pengiriman dihentikan dengan galat, bukan dikirim langsung. Proxy yang tidak terjangkau punya galat sendiri, supaya tidak tampak seperti server tujuan yang mati.

**Sertifikat.** CA yang dipasang di sistem operasi ikut dipercaya, ditambah file CA pilihan pengguna. File CA yang tidak bisa dibaca menghentikan pengiriman. Sertifikat client dicocokkan per host dan port, dan dibaca dari disk saat mengirim. Host yang persis sama didahulukan dari pola `*.example.com`, dan satu pasangan host dan port hanya punya satu sertifikat (asumsi, menunggu konfirmasi). Sertifikat dipilih lagi di setiap hop redirect, jadi tidak pernah dikirim ke host lain. Bila berkasnya tidak bisa dibaca, hanya request ke host itu yang gagal. Sertifikat client di keychain tidak didukung.

**Batas TLS.** SSLv3 sudah tidak ada di OpenSSL 4. RC4 dan 3DES tidak dinyalakan. TLS 1.0/1.1 dan server tanpa renegosiasi aman butuh setelan yang melemahkan koneksi, jadi mati sejak awal dan pesan galatnya menyebutkan sebabnya. U4 menunjukkan dua setelan itu bekerja dan terpisah satu sama lain: "izinkan TLS 1.0/1.1" dan "izinkan server tanpa renegosiasi aman". Keduanya masuk FR-REQ-08 dan mati sejak awal. Keduanya bisa disetel di Settings aplikasi dan di request; nilai dari collection dan folder ikut dibaca. Pesan galatnya menyebut setelan yang diperlukan. Server tanpa renegosiasi aman baru diuji dengan server buatan sendiri, belum dengan server lama yang sebenarnya. Sertifikat client yang diminta lewat renegosiasi TLS 1.2 bekerja terhadap server Node; IIS yang sebenarnya belum dicoba. Sertifikat client yang baru diminta server setelah handshake TLS 1.3 tidak didukung. Berkas PFX lama (RC2-40 dan 3DES) dengan passphrase non-ASCII bisa dibuka.

**macOS** meminta izin saat aplikasi pertama kali mengakses jaringan lokal. Bila request ke alamat privat gagal, pesan galat menyebutkan kemungkinan ini. Kode galat saat izin ditolak belum diketahui: ujinya butuh dialog izin dan satu perangkat di jaringan lokal, jadi belum dijalankan. Langkahnya ada di daftar periksa `docs/spike-results.md`.

## 12. Keamanan

| Area | Aturan |
|---|---|
| Script | Bagian 7.3 |
| Preview HTML | JavaScript mati, ditambah lapisan yang tertulis di bawah tabel ini |
| Visualize | Sama, tetapi JavaScript hidup. `web-host` menyediakan `pm.getData` di halaman, berisi data dari `script-host` |
| Markdown di Docs | Digambar iced (`ui-kit/src/markdown.rs`), bukan HTML. HTML di dalamnya tampil sebagai teks, komentar HTML dibuang. Gambar tidak pernah dimuat, hanya ditautkan (NFR-06). Yang dibaca paling banyak 200.000 byte, 2.000 blok, dan 12 tingkat; sisanya diganti keterangan |
| Tautan luar | Dibuka di browser sistem setelah skemanya diperiksa (`http`, `https`, `mailto`) |
| File | Hanya folder kerja dan file yang tercatat di `file_grant`, setelah lokasi aslinya diperiksa. Folder data aplikasi selalu ditolak, meskipun pengguna memilih folder induknya. Satu-satunya pengecualian adalah folder kerja bawaan di dalamnya. Lokasi dari berkas impor di luar folder kerja meminta pengguna memilih filenya lagi |
| Gambar respons | Ukuran piksel dibatasi sebelum dibuka. SVG **tidak** digambar dengan widget `svg` iced, karena widget itu membuka file lokal yang dirujuk SVG. Kita memakai `resvg` di thread pekerja dengan pembaca rujukan sendiri yang hanya menerima `data:`, ditambah batas ukuran dan waktu |
| Dependensi | Versi dikunci di `Cargo.lock`. `cargo-deny` memeriksa celah, lisensi, dan asal crate di CI. Berkas sandbox Postman diperiksa dengan hash |

**Jendela HTML.** Isi jendela dianggap berbahaya. Penahannya berlapis, dan U6 mengukur tiap lapisan sendiri-sendiri:

| Lapisan | Yang ditahan | Yang lolos bila hanya lapisan ini |
|---|---|---|
| `web-host` mengunci diri dengan `sandbox_init` | File, jaringan, program lain, argumen program lain, keychain, memori bersama. Proses jaringan milik WebKit ikut tertahan | Paket UDP lewat WebRTC dan 2 pencarian DNS |
| Daftar aturan konten WebKit: semua alamat diblokir selain halaman kita, `data:`, dan `blob:` | Semua request, juga pencarian DNS dari `preconnect` | 4 koneksi TCP kosong |
| CSP, dikirim sebagai header, bukan disisipkan ke HTML | Semua sumber dari luar | `location` dan `preconnect` |
| Semua navigasi ditolak kecuali halaman pertama | Tautan, form, `meta refresh`, `location`, jendela baru | Hampir semua yang lain |
| Lockdown Mode | WebRTC, WebGL, dan JIT. Menghapus `RTCPeerConnection` lewat script saja bisa dilewati dari iframe `javascript:` dan `blob:` | — |

Dengan semua lapisan, server uji tidak menerima satu koneksi, paket UDP, atau pencarian DNS pun. Tanpa satu pun, 41 percobaan sampai ke sana. Halaman ujinya kini menjadi uji otomatis di `bins/web-host/tests`.

**Urutan mulai.** AppKit dimulai, aturan konten disusun (WebKit menulis satu berkas sementara, yang langsung dihapus), penguncian dipasang, pesan pertama dibaca, dan penguncian dibuktikan dengan 11 percobaan. Baru setelah itu HTML diterima. Bila AppKit dimulai setelah penguncian, prosesnya mati. Aplikasi memeriksa penguncian itu sekali lagi dari luar, sama seperti untuk `script-host`.

**Aturan yang tidak cukup sendirian.** Profil `web-host` dimulai dari "izinkan semua", karena AppKit dan WebKit memakai terlalu banyak layanan sistem. Di profil seperti itu macOS baru menolak pembacaan argumen program lain bila `process-info*` dan `sysctl-read` keduanya ditutup, dan baru menolak memori bersama System V bila `ipc-sysv*` dan panggilan sistemnya keduanya ditutup. Kedua celah ini ditemukan oleh pembuktian saat program dimulai, bukan oleh pembacaan profil.

**Yang masih terbuka di proses `web-host`:** clipboard dan layanan pembuka aplikasi tetap terjangkau, karena AppKit membutuhkannya. Menjangkaunya butuh dua kali jebol: keluar dari proses halaman milik WebKit, yang dikunci Apple sendiri, lalu menguasai `web-host`.

**Halaman yang tidak pernah berhenti.** Tiap halaman mendapat proses WebKit baru. WebKit tidak menghentikan proses halaman yang scriptnya tidak berakhir selama `web-host` hidup. Karena itu halaman lama ditanya dulu sebelum diganti; bila tidak menjawab dalam 1 detik, aplikasi mengganti seluruh proses `web-host`, dan jendela baru muncul di tempat yang sama.

`web-host` berjalan sebagai aplikasi aksesori, jadi tidak ada ikon Dock kedua. Penyimpanan WebView bersifat sementara. App Sandbox tidak dipakai, jadi tidak ada folder yang dibuat di `~/Library/Containers`.

CSP halaman `web-host`:

```text
default-src 'none'; img-src data: blob:; media-src data: blob:; font-src data:;
style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'
```

Visualize menambah `script-src 'unsafe-inline'`. Akibat kebijakan ini, gambar dan CSS dari internet tidak tampil di Preview, dan Visualize tidak bisa memuat pustaka dari CDN. Template yang memuat Chart.js atau D3 lewat `<script src>` tidak menampilkan grafiknya, dan pita di atas halaman menyebut pustaka mana yang tidak dimuat. Ini disengaja. HTML dan data untuk `pm.getData` masing-masing paling besar 20 MB.

### Rahasia

1. Satu kunci acak 256-bit disimpan langsung di keychain, di entri yang dinamai menurut id kuncinya. `keys.json` di folder data hanya memuat id itu dan nilai pemeriksa. Bila `keys.json` hilang, id-nya dibaca dari `key_id` baris `secret` terbaru, lalu berkas itu ditulis ulang.
2. Store mengenkripsi tiap rahasia dengan AES-256-GCM. Id kunci dan id baris ikut diikat, sehingga isi yang dipindah ke baris lain tidak bisa dibuka.
3. Saat dibuka, ada tiga kemungkinan:

| Keadaan | Tindakan |
|---|---|
| `keys.json` belum ada **dan** tabel `secret` kosong | Kunci dan id baru dibuat. Kunci milik folder data lain, misalnya dari build pengembangan, tidak dipakai dan tidak diubah |
| Keychain menolak atau tidak menjawab, misalnya pengguna menekan Deny | **Terkunci.** Pita dengan tombol "Retry" |
| Keychain menjawab "tidak ada" padahal `keys.json` atau isi `secret` ada, misalnya folder data dipindah ke Mac lain; atau kunci tidak cocok dengan nilai pemeriksa | **Kunci hilang.** Pita dengan "Retry" dan "Reset secrets". Setelah konfirmasi, kunci baru dibuat dan nilai lama ditandai "can't be read, enter it again". Cookie dan token OAuth tidak bisa diketik ulang, jadi keduanya dihapus, dan dialog konfirmasi menyebutkannya |

4. Selama terkunci atau hilang, aplikasi tetap terbuka. Request yang membutuhkan rahasia tersimpan, termasuk cookie yang cocok, dihentikan dengan galat sendiri. Rahasia baru hanya disimpan di memori, dengan peringatan.
5. Kunci lama tidak dihapus selama masih ada salinan database yang memakainya.
6. Di Linux tanpa layanan keychain, pengguna diberi tahu dan rahasia hanya disimpan di memori.
7. Panggilan ke keychain berjalan di thread tersendiri, bukan di thread UI atau `storage`, karena dialog macOS bisa menahannya.
8. `keys.json` yang rusak diperlakukan sebagai hilang. Kunci lama yang id-nya masih dipakai baris `secret` ikut dimuat.
9. Kode `-25293` dari keychain bisa berarti dua hal: keychain terkunci, atau entri itu dibuat oleh build lain. Keduanya masuk keadaan **Terkunci**.
10. **Tanpa Apple Developer ID, setiap pembaruan aplikasi diperkirakan memunculkan dialog keychain.** Build bertanda tangan ad hoc dianggap macOS sebagai program lain setelah dibangun ulang: di U5, dengan dialog dimatikan, build kedua mendapat `-25293` saat membaca. Sertifikat buatan sendiri tidak menghindarinya. Dialognya sendiri (Deny, Always Allow) belum pernah dicoba, dan uji bangun ulang ini tidak diulang saat ukur ulang. Belum diuji juga bahwa Developer ID menghindarinya. Soal Developer ID diserahkan kepada Anda ([PRD bagian 10](prd.md)).

UI hanya memegang penanda rahasia. Nilai asli diminta ke Store saat pengguna menekan ikon mata. Teks yang sudah tampil di kolom iced tidak bisa kita hapus dari memori.

Yang termasuk rahasia dijelaskan di [model data](data-model.md).

## 13. Galat dan log

- Jenis galat berasal dari langkah yang gagal: DNS, ditolak, terputus, sertifikat, TLS, proxy, timeout, respons tidak sah, terlalu besar. Untuk alamat privat di macOS ada petunjuk tambahan tentang izin jaringan lokal **[UJI]**: kode galatnya belum pernah dilihat (bagian 11).
- Console menyimpan paling banyak 5.000 entri **dan 100 MB**, hanya di memori; yang terlama dibuang lebih dulu. Satu entri log script dipotong di 64 KB. Ini batas tampilan. Batas di pipa dari `script-host`, per pengiriman, ada di bagian 5.2.
- Yang disamarkan di Console mengikuti aturan di [model data bagian 5](data-model.md).
- Log aplikasi ditulis ke file lokal tanpa URL, header, body, atau nilai variabel. Tipe data request tidak punya keluaran debug yang memuat nilainya.
- `panic` di Engine atau Store menjadi galat, bukan mematikan aplikasi. Laporannya ditulis lokal tanpa isi request.
- Bila aplikasi mati dua kali berturut-turut saat memulihkan tab, tab tidak dibuka otomatis pada pembukaan berikutnya. Drafnya tetap ada dan bisa dibuka dari daftar tab. Caranya (M1): baris setelan internal `session.restoreAttempts` menghitung pembukaan yang tidak sampai melaporkan `session_restored`. Setelah 2 pembukaan seperti itu, pembukaan berikutnya menahan semua tab sebagai tab tertutup beserta drafnya. `session_restored` dilaporkan setelah halaman yang dipulihkan benar-benar disusun, atau saat Quit yang wajar, sehingga menutup aplikasi segera setelah dibuka tidak dihitung sebagai kegagalan.

**Menutup aplikasi di macOS.** Aplikasi tidak bertanya saat ditutup, karena semua draf pulih (FR-APP-04). Pengecualiannya: bila draf terakhir gagal ditulis, Quit bertanya dulu. Yang perlu dijaga hanya ketikan terakhir: `⌘Q`, Quit dari Dock, dan logout langsung mengakhiri aplikasi iced tanpa pemberitahuan. Karena itu menu Quit kita buat sendiri dan menulis draf dulu, lalu jalur Dock dan logout dicegat lewat `applicationShouldTerminate:` **[UJI]**.

Rancangan yang bekerja di U2 dan M1: metode itu ditambahkan ke kelas delegate milik winit, menjawab "nanti", draf ditulis, lalu jawabannya dikirim lewat `CFRunLoop`. Tombol merah jendela juga kehilangan ketikan terakhir, jadi `exit_on_close_request` dimatikan dan tombol itu memakai alur yang sama. Bila Quit dari aplikasi dan Quit dari macOS datang bersamaan, keduanya dijawab. Draf yang gagal ditulis membatalkan Quit, juga logout. Quit juga mengambil nama yang masih diketik di sidebar, dan menulis lagi (paling banyak 10 kali) bila ada isi baru setelah penulisan terakhir. Setelah Quit dari sistem, proses berakhir di dalam AppKit dan `run()` tidak kembali, jadi semua harus sudah ada di disk sebelum menjawab.

Bukti dan batasnya: lewat menu, Dock, dan logout, huruf terakhir tersimpan masing-masing 12 dari 12 kali; tanpa cegatan hanya `ab` dari `abc` yang tersimpan. Tetapi Dock dan logout di uji itu **ditiru** dengan mengirim kejadian Quit ke proses kita sendiri. Quit dari Dock yang sebenarnya dan logout yang sebenarnya belum dicoba; itu sebabnya tanda [UJI] tetap ada. Untuk tombol merah, uji asli kehilangan huruf terakhir pada 27 dari 56 kali karena urutan ujinya salah; dengan urutan yang wajar, 25 dari 25 dan 25 dari 25 tersimpan. Di kode M1 urutan uji itu sudah dibetulkan, dan empat kali jalan penuh berturut-turut lolos.

Bila cegatan itu gagal, yang hilang tetap paling banyak 2 detik (NFR-04): draf ditulis 500 ms setelah ketikan terakhir, atau 1 detik setelah perubahan pertama yang belum tersimpan.

## 14. Pengujian

| Lapisan | Cakupan | Alat |
|---|---|---|
| Unit | Codec v2.1, resolver, cURL, proxy, perubahan variabel, model daftar dan geser | `cargo test`, `proptest` |
| Kawat | Byte yang terkirim dan diterima: header, encoding, redirect, body, TLS, mTLS, proxy, SSE | Server lokal di `testkit` |
| Pembanding | Collection yang sama di aplikasi kita dan `postman-runtime` 7.57.0 | Rekaman JSON; Node hanya dipakai di CI |
| Sandbox | Uji unit `postman-sandbox` dijalankan terhadap `script-host` | Penyambung khusus di CI |
| Masukan acak | Pengurai HTTP, JSON, pesan `script-host` | `cargo-fuzz` |
| Data bolak-balik | Impor lalu ekspor semua berkas contoh | `cargo test` |
| Keamanan | Script mencoba file, jaringan, dan proses; script menyetel lokasi file; SVG merujuk file lokal; izin `script-host` sengaja dihapus; berkas impor melampirkan database, membawa `proxy`, atau memuat variabel yang berlipat ganda; Preview dan Visualize mencoba keluar jaringan | Build bertanda tangan, tiap sistem operasi |
| UI | Pesan dan state tanpa jendela, lalu beberapa layar dan galeri widget | `cargo test`, `iced_test` |
| Paket rilis | Terpasang, terbuka, membuat database, mengirim satu request, menjalankan satu script | Pemeriksaan singkat di CI |

`iced_test` 0.14 tidak bisa mengirim `⌘` atau `Ctrl`, jadi pemetaan pintasan dibuat sebagai fungsi biasa dan diuji terpisah. Untuk uji gambar, `ICED_TEST_BACKEND` selalu disetel, karena tanpanya hasil bergantung pada GPU di komputer itu. Kontras setiap pasangan token di [spesifikasi UI bagian 12](ui-spec.md) dihitung oleh satu uji unit; kontras teks terendah yang terukur 5,02. Katalog galeri widget menjadi uji gambar: gambar acuannya disimpan per penggambar di `crates/gallery/tests/snapshots`, dan dibuat ulang dengan `UPDATE_SNAPSHOTS=1` pada kedua penggambar.

## 15. Paket dan distribusi

- **Fase 1:** `.dmg` untuk Apple Silicon, dibuat dengan `tools/package/package.sh`. Pembaruan dipasang manual, sejalan dengan NFR-06. Aplikasi jadi: `.app` 49 MB dan `.dmg` 17 MB. Versi macOS terendah yang ditulis di paket 13.0; yang pernah dicoba hanya macOS 27.
- `script-host` dan `web-host` disimpan di dalam aplikasi utama dan ditandatangani lebih dulu dari dalam ke luar, tanpa `--deep`. Setelah paket jadi, `script-host` dijalankan dari dalam paket itu dan harus lolos pembuktian penguncian. `codesign --verify` saja tidak cukup, karena tetap lolos walau izinnya hilang.
- Build pengembangan tidak butuh langkah tanda tangan tambahan untuk kedua program pembantu. Keduanya cukup ada di folder yang sama dengan aplikasi: `cargo build -p script-host -p web-host`. App Sandbox, bila suatu saat dipakai sebagai cadangan, berbeda: pembantunya harus dibungkus sebagai `.app` juga saat pengembangan, karena di U1 program tanpa bungkus yang ditandatangani mati saat dijalankan dari bawah `~/Documents`.
- Fitur `probes` milik `web-host` membuat jendela yang tidak tampil dan hanya untuk uji. Build rilis dengan fitur itu gagal dikompilasi. Setelah menjalankan ujinya, bangun `web-host` sekali lagi tanpa fitur itu sebelum memakai aplikasi dari folder yang sama.
- `package.sh` memeriksa paketnya dua kali dengan `tools/package/check-bundle.sh`: sebelum dikemas dan di dalam `.dmg` yang sudah jadi. Yang diperiksa: tanda tangan tiap bagian, hardened runtime, tidak adanya izin tambahan, isi `Info.plist`, dan pembuktian penguncian `script-host` dan `web-host` dari dalam paket itu. Paket yang ditandatangani ulang dengan `--deep` dan paket dengan satu byte yang diubah ditolak. Paket juga ditolak bila programnya memuat jalur folder komputer yang membangunnya.
- Angka dari paket uji U5, sebagai pembanding (jendela iced minimal, bukan aplikasi jadi): `.app` 7.972 KB, `.dmg` sekitar 2,97 MB, pembukaan pertama setelah ditandatangani 1,1 sampai 1,3 detik, pembukaan berikutnya 130 sampai 191 ms, memori 115 sampai 123 MB dengan wgpu dan 28 MB dengan tiny-skia. `.dmg` itu belum pernah dibuka di Mac lain. Pembukaan setelah komputer dinyalakan ulang dan pembukaan dari Finder belum diukur.
- Untuk rekan kerja, aplikasi ditandatangani Developer ID dan dinotarisasi.
- `Info.plist` memuat `NSLocalNetworkUsageDescription`.
- Windows dan Linux dibangun di CI sejak awal, tetapi belum dirilis di Fase 1.
- Setiap rilis menyertakan daftar lisensi (NFR-08). Daftarnya dibuat `node tools/licenses/licenses.mjs` ke `crates/app/assets/licenses.json` dan tampil di Settings, halaman About. Isinya crate dari `Cargo.lock`, JavaScript yang ditanam, font, ikon, pustaka C, dan kode yang dipindahkan dari JavaScript. Skrip itu dijalankan lagi setiap kali `Cargo.lock` berubah; satu uji gagal bila daftarnya tertinggal. Untuk crate yang menawarkan pilihan lisensi, dipakai MIT bila ada (asumsi, menunggu konfirmasi).
- Kode dari proyek GPL atau AGPL tidak disalin maupun diterjemahkan. Ini termasuk dua aplikasi iced yang mirip, Halloy dan sanchaar.

## 16. Keputusan dan alternatif

| Keputusan | Alternatif yang ditolak | Alasan |
|---|---|---|
| Rust + iced | Electron | Keputusan Anda. Untung: ringan, tanpa mesin browser, body dan pembatalan sepenuhnya di tangan kita. Rugi: mesin HTTP, auth, urutan script, dan banyak widget dibuat sendiri |
| iced 0.14.0 | Versi pengembangan; `libcosmic` | Bagian 4.1. `libcosmic` berlisensi MPL-2.0 dan mengutamakan Linux |
| Sandbox Postman di QuickJS | Menulis `pm.*` sendiri | Kecocokan dengan collection lama adalah alasan utama membuat aplikasi ini |
| `script-host` mengunci diri dengan `sandbox_init` | App Sandbox biasa | App Sandbox biasa masih mengizinkan membuka aplikasi lain, `/usr/bin/security`, dan clipboard (U1). Rugi: fungsinya ditandai usang oleh Apple, jadi cadangannya disiapkan. Asumsi, menunggu konfirmasi |
| `web-host` mengunci diri dengan `sandbox_init`, tanpa `wry` | App Sandbox; `wry` dan `tao` | Diuji di U6: 0 koneksi. App Sandbox meninggalkan folder yang tidak bisa dihapus dan mungkin menuntut izin jaringan. Rugi: hanya macOS; sistem lain butuh jendela sendiri. Asumsi, menunggu konfirmasi |
| QuickJS | V8, boa | V8 besar dan butuh JIT. boa tidak punya batas memori dan penghentian dari luar |
| Metode locale di script berjalan tanpa data locale, dengan peringatan | `ferrijs-intl` | 86 dari 1.125 hasilnya berbeda dari Node, dan programnya menjadi 20,6 MB (U1). Asumsi, menunggu konfirmasi |
| `TextField` buatan sendiri | Turunan `text_input` iced | Hitungan posisi kursor iced salah untuk teks kanan-ke-kiri, dan teks IME yang sedang disusun bisa membuat iced 0.14 berhenti dengan `panic` (U2) |
| Kunci folder data dengan `File::try_lock` | `fs4` | Sudah ada di pustaka standar sejak Rust 1.89 |
| Codec HTTP/1.1 sendiri | `reqwest`, `hyper`, `libcurl` | Bagian 6.2 |
| OpenSSL | `rustls` | `rustls` tidak mendukung TLS 1.0/1.1, cipher lama, dan renegosiasi. Biayanya: perbaikan keamanan OpenSSL harus kita rilis sendiri |
| Preview di jendela terpisah | WebView di dalam panel | WebView sistem selalu menutupi menu dan dialog iced, dan tidak berjalan di Linux Wayland. Menggambar HTML di dalam iced juga mungkin, tetapi tanpa script dan kurang akurat |
| Pohon JSON sendiri | `serde_json` | `serde_json` mengubah tulisan angka, membuang kunci ganda, dan menolak sebagian teks yang diterima Postman |
| Satu thread SQLite | `sqlx` | Satu penulis dan kueri pendek tidak butuh kumpulan koneksi async |

## 17. Sumber utama

- [iced 0.14.0](https://github.com/iced-rs/iced/tree/0.14.0), [versi pengembangan](https://github.com/iced-rs/iced/compare/0.14.0...master), [iced-code-editor](https://github.com/LuDog71FR/iced-code-editor), [sweeten](https://github.com/airstrike/sweeten), [pemotongan sudut membulat di iced](https://github.com/iced-rs/iced/issues/2093)
- [postman-sandbox 6.9.0](https://github.com/postmanlabs/postman-sandbox/tree/v6.9.0), [uvm 4.0.2](https://github.com/postmanlabs/uvm/tree/v4.0.2), [postman-runtime 7.57.0](https://github.com/postmanlabs/postman-runtime/tree/v7.57.0)
- [rquickjs](https://github.com/DelSkayn/rquickjs), [RUSTSEC-2026-0709](https://rustsec.org/advisories/RUSTSEC-2026-0709.html), [quickjs-ng dan Intl](https://github.com/quickjs-ng/quickjs/blob/master/docs/docs/es_features.md)
- [HeaderMap tidak menjamin urutan](https://docs.rs/http/1.6.0/http/header/struct.HeaderMap.html), [fitur rustls](https://docs.rs/crate/rustls/0.23.49/source/src/manual/features.rs)
- [Menutup aplikasi winit di macOS](https://github.com/rust-windowing/winit/issues/4925), [App Sandbox untuk program pembantu](https://developer.apple.com/documentation/xcode/embedding-a-helper-tool-in-a-sandboxed-app), [izin jaringan lokal](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy)
- [RFC 8252: OAuth untuk aplikasi native](https://www.rfc-editor.org/rfc/rfc8252)
