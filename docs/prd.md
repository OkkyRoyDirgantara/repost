# PRD: API client desktop

Status: disetujui untuk dikerjakan · 24 Desember 2026 · Direvisi untuk Rust + iced · Diperbarui dengan hasil uji teknis, 25 Desember 2026 · Nama kerja: **Repost** (sementara, lihat K-01)

Dokumen terkait: [Spesifikasi UI](ui-spec.md) · [Arsitektur](architecture.md) · [Model data](data-model.md) · [Roadmap](roadmap.md)

## 1. Ringkasan

Kita membangun aplikasi desktop untuk membuat, mengirim, dan menguji request API. Urutan kontrol dan cara kerjanya mengikuti Postman v12, sehingga orang yang terbiasa dengan Postman bisa langsung memakainya. Tampilannya buatan sendiri (K-13). Semua fitur berjalan di satu komputer, tanpa akun dan tanpa server milik kita.

## 2. Masalah dan alasan membuat sendiri

- **Postman tanpa login sangat terbatas.** Tanpa akun, aplikasi Postman hanya memberi client ringan. Collection dan environment tidak tersedia.
- **Paket gratis Postman hanya untuk satu pengguna** sejak Maret 2026. Paket Team berharga $19 per pengguna per bulan (ditagih tahunan).
- **Data tersimpan di cloud Postman** untuk workspace biasa. Sebagian tim tidak bisa menerima itu.

Bruno sudah menawarkan client offline tanpa akun yang ramah Git. Karena itu "offline dan tanpa akun" saja bukan pembeda. Nilai aplikasi ini ada pada tiga hal:

1. Tata letak dan perilaku yang akrab bagi pengguna Postman.
2. Collection lama tetap jalan, termasuk script `pm.*`, karena memakai kode sandbox yang sama dengan Postman. Ini harus dibuktikan lebih dulu di uji teknis U1.
3. Impor dan ekspor yang tidak menghilangkan data.

Pilihan Rust + iced menambah satu lagi: aplikasi yang ringan, tanpa mesin browser di dalamnya.

Bila ketiganya ternyata tidak penting bagi Anda, memakai Bruno lebih murah daripada membangun ini.

## 3. Pengguna

| Pengguna | Kebutuhan utama |
|---|---|
| Developer backend | Mengirim request cepat, melihat respons, berganti environment |
| Developer frontend | Mencoba API milik tim lain, menyalin code snippet |
| QA | Menulis test di script, menjalankan collection dengan data CSV/JSON (Fase 2) |

## 4. Keputusan dasar

Keputusan ini mengikat semua dokumen lain. Yang bertanda **asumsi** belum Anda konfirmasi secara eksplisit.

| ID | Keputusan | Status |
|---|---|---|
| K-01 | Dipakai internal. "Repost" hanya nama kerja, disimpan di satu konstanta supaya mudah diganti. Nama ini sudah dipakai repost.sh untuk alat developer. | Asumsi |
| K-02 | Desktop saja, tanpa sinkronisasi cloud, tanpa akun. | Asumsi |
| K-03 | Rust + iced. Versi 0.14.0 dari crates.io, lalu satu kali pindah ke 0.15 setelah rilis. | iced diputuskan Anda; versinya usulan. U2: 0.14.0 cukup di macOS. Versi pengembangan tidak dicoba |
| K-04 | Mesin request dibuat sendiri di Rust. API `pm.*` memakai `postman-sandbox` (Apache-2.0) tanpa diubah, di mesin JavaScript tertanam. `postman-runtime` hanya menjadi acuan uji. | Usulan. U1 dan U4 lolos sebagian, di macOS saja: sandbox berjalan tanpa diubah dan codec HTTP sendiri lolos. Yang belum penuh ada di `docs/spike-results.md` |
| K-05 | Model internal setara collection v2.1. Folder YAML v3 menyusul di Fase 2. | Disetujui |
| K-06 | Data di SQLite. Rahasia dienkripsi dengan kunci di keychain sistem operasi. | Disetujui |
| K-07 | Script dari collection impor nonaktif sampai pengguna memercayai collection itu. Script tidak dirilis di sistem operasi yang isolasinya belum terbukti. | Disetujui, kalimat kedua usulan |
| K-08 | Body dan script memakai `iced-code-editor` (MIT) yang salinannya kita simpan. Respons dan kolom `{{variabel}}` memakai widget buatan sendiri. | Usulan, pengganti Monaco. U3 lolos sebagian, di macOS saja, dan hanya dengan salinan yang kita tambal (21 berkas). Mengetik di JSON 2 MB dalam satu baris belum andal. Memakai salinan bertambal: asumsi, menunggu konfirmasi |
| K-09 | Logo, ikon, warna, font, dan CSS dibuat sendiri atau berlisensi terbuka. Acuan desain hanya dokumentasi publik Postman. Aplikasi Postman tidak dibongkar. | Disetujui |
| K-10 | macOS didahulukan. Windows dan Linux dijaga tetap bisa dibangun, tetapi diuji penuh setelah Fase 1. | Asumsi |
| K-11 | Label UI berbahasa Inggris, mengikuti istilah umum API. Dokumentasi proyek berbahasa Indonesia. | Asumsi |
| K-12 | Tidak ada telemetri. Aplikasi hanya membuka koneksi yang diminta pengguna. | Asumsi |
| K-13 | Tampilan mengikuti kandidat C: panel terpisah di atas warna dasar, rail kiri, dan tombol utama berwarna netral. Rinciannya di [spesifikasi UI](ui-spec.md) bagian 2 dan 12. | Diputuskan Anda, 24 Desember 2026 |

## 5. Kebutuhan fungsional Fase 1

Prioritas: **W** = wajib untuk Fase 1. **S** = sebaiknya ada; boleh digeser ke Fase 2 bila Fase 1 terlalu besar.

### 5.1 Kerangka aplikasi

| ID | Kebutuhan | Prioritas | Diterima bila |
|---|---|---|---|
| FR-APP-01 | Lima area: header, sisi kiri (rail dan sidebar), area kerja, sisi kanan (panel dan strip ikon), footer. Sidebar dan panel kanan bisa ditutup dan diubah lebarnya; rail dan strip selalu tampil. | W | Ukuran, status buka/tutup, pilihan rail, pilihan panel kanan, dan tinggi Console kembali sama setelah aplikasi dibuka ulang |
| FR-APP-02 | Tab: buka, tutup, geser urutan, tab preview (judul miring), penanda belum disimpan, daftar tab yang baru ditutup. | W | Membuka item kedua mengganti tab preview; tab yang sudah diedit tidak pernah tergantikan |
| FR-APP-03 | Menutup tab yang belum disimpan memunculkan pilihan Save, Don't save, Cancel. | W | Tidak ada jalur menutup tab yang menghilangkan perubahan tanpa pertanyaan. Menutup seluruh aplikasi tidak bertanya, karena drafnya pulih (FR-APP-04), kecuali bila draf gagal ditulis |
| FR-APP-04 | Tab yang terbuka dan isi yang belum disimpan pulih setelah aplikasi ditutup atau crash. | W | Matikan paksa proses, buka lagi, isi draf masih ada |
| FR-APP-05 | Tema terang, gelap, dan mengikuti sistem. | W | Berganti tanpa memuat ulang aplikasi |
| FR-APP-06 | Command palette, pencarian, dan pintasan keyboard. Semua pintasan berasal dari satu daftar perintah. | W | Setiap perintah di palette bisa dijalankan lewat keyboard |
| FR-APP-09 | Dialog Settings untuk pengaturan aplikasi, termasuk batas waktu request. | W | Setiap pengaturan berlaku mulai pengiriman berikutnya dan bertahan setelah aplikasi dibuka ulang |
| FR-APP-07 | Pintasan bisa diubah pengguna. | S | Bentrok pintasan ditolak dengan pesan yang jelas |
| FR-APP-08 | Beberapa workspace lokal: buat, ganti nama, pindah, hapus. | S | Data antar-workspace tidak tercampur |

### 5.2 Menyusun request

| ID | Kebutuhan | Prioritas | Diterima bila |
|---|---|---|---|
| FR-REQ-01 | Method standar dan method kustom, URL, tombol Send yang berubah menjadi Cancel saat mengirim. | W | Cancel menghentikan koneksi, bukan hanya menyembunyikan hasil |
| FR-REQ-02 | Tab Params tersinkron dua arah dengan URL, termasuk path variable (`:id`). | W | Mengedit salah satu langsung memperbarui yang lain tanpa mengubah urutan atau encoding lain |
| FR-REQ-03 | Tabel key-value dengan centang aktif/nonaktif, deskripsi, geser urutan, dan Bulk Edit. | W | Bolak-balik tabel ke Bulk Edit tanpa mengubah teks tidak mengubah apa pun, termasuk baris nonaktif, key yang memuat titik dua, dan nilai yang memuat baris baru |
| FR-REQ-04 | Header otomatis ditampilkan dan bisa ditimpa atau dimatikan. | W | Header yang benar-benar terkirim sama dengan yang tercatat di Console. Di HTTP/1.1, urutan, huruf besar-kecil, dan header ganda terkirim persis seperti diketik |
| FR-REQ-05 | Body: none, form-data (teks dan file), x-www-form-urlencoded, raw (Text, JavaScript, JSON, HTML, XML), binary, GraphQL. | W | Tiap jenis lolos uji terhadap server uji lokal |
| FR-REQ-06 | Beautify untuk JSON dan XML. | S | JSON yang berisi `{{variabel}}` tidak rusak |
| FR-REQ-07 | Tab Docs berisi deskripsi Markdown untuk request. | S | HTML berbahaya di Markdown tidak dijalankan |
| FR-REQ-08 | Pengaturan per request: verifikasi SSL, ikuti redirect, batas redirect, versi HTTP, encode URL otomatis, cookie jar, kirim body pada method yang biasanya tanpa body (GET, HEAD, COPY, PURGE, UNLOCK). Ditambah dua setelan untuk server lama, keduanya mati sejak awal: izinkan TLS 1.0/1.1, dan izinkan server tanpa renegosiasi aman (asumsi, menunggu konfirmasi). Urutan yang menang: request, folder terdekat, collection, lalu pengaturan aplikasi. | W | UI menunjukkan nilai yang berlaku dan asalnya; nilainya sama dengan yang dipakai saat mengirim |
| FR-REQ-09 | Saran URL dari riwayat dan collection saat mengetik. | S | Saran memakai URL dengan `{{variabel}}` yang belum diisi, dan satu Undo mengembalikan teks sebelumnya |

### 5.3 Autentikasi

| ID | Kebutuhan | Prioritas | Diterima bila |
|---|---|---|---|
| FR-AUTH-01 | No Auth, Inherit, API Key, Basic, Bearer, JWT Bearer. | W | Header atau query yang dihasilkan sesuai nilai harapan untuk tiap jenis |
| FR-AUTH-02 | Auth diwariskan dari folder atau collection terdekat. | W | UI menunjukkan dari mana auth berasal |
| FR-AUTH-03 | OAuth 2.0: Authorization Code (dengan dan tanpa PKCE), Client Credentials, Password. Login lewat browser sistem. | W | Token diperoleh dari server OAuth uji untuk tiap grant |
| FR-AUTH-04 | OAuth 2.0: Implicit, refresh token otomatis, dan pengelolaan beberapa token. | S | Token kedaluwarsa diperbarui sebelum request dikirim |
| FR-AUTH-05 | Digest, AWS Signature, OAuth 1.0, NTLM, Hawk, ASAP, dan EdgeGrid dari file impor bisa dikirim, walau belum punya form khusus. Dikerjakan menurut urutan itu. | S | Hasilnya sama dengan `postman-runtime` |

Semua jenis auth dari file impor selalu tersimpan dan diekspor kembali tanpa berubah, termasuk yang belum bisa dikirim (FR-EXP-01). Request dengan auth yang belum didukung tidak dikirim, dan pesannya menyebutkan sebabnya.

### 5.4 Collection, environment, dan variabel

| ID | Kebutuhan | Prioritas | Diterima bila |
|---|---|---|---|
| FR-COL-01 | Buat, ganti nama, duplikat, pindah (drag and drop), dan hapus collection, folder, serta request. Folder bisa bersarang. | W | Urutan bertahan setelah aplikasi dibuka ulang |
| FR-COL-02 | Collection dan folder punya auth, script, deskripsi; collection punya variabel. | W | Diwariskan ke semua request di dalamnya |
| FR-COL-03 | Simpan respons sebagai example di bawah request. | W | Example bisa dibuka lagi dan ikut terekspor |
| FR-COL-04 | Item yang dihapus masih bisa dipulihkan. | W | Tersedia Undo setelah menghapus dan perintah "Restore last deleted"; layar Trash menyusul di Fase 2 |
| FR-VAR-01 | Scope: global, collection, environment, dan local. Scope tersempit menang. Scope data, di antara environment dan local, baru terisi bersama Runner di Fase 2. | W | Lolos tabel uji untuk semua kombinasi scope; scope data diuji di tingkat modul |
| FR-VAR-02 | Variabel dipakai di URL, params, header, body, auth, dan script, dengan sorotan serta popover nilai dan asalnya. | W | Variabel yang tidak ditemukan terlihat berbeda |
| FR-VAR-03 | Nilai variabel yang dibuat di aplikasi bersifat lokal. Nilai yang dibagikan (ikut terekspor) dipilih secara eksplisit; nilai dari file impor langsung dianggap dibagikan. Perubahan variabel tersimpan otomatis. | W | Ekspor tidak memuat nilai lokal. Nilai dibagikan dari variabel secret hanya ikut bila pengguna memilihnya |
| FR-VAR-04 | Pengguna bisa menandai variabel sebagai secret. Nilainya disamarkan di UI dan dienkripsi saat disimpan, baik nilai lokal maupun yang dibagikan. | W | Nilainya tidak ditemukan sebagai teks biasa di file database |
| FR-VAR-05 | Variabel dinamis, misalnya `{{$guid}}` dan `{{$timestamp}}`. | W | Seluruh variabel dinamis dari SDK Postman dikenali |
| FR-ENV-01 | Pemilih environment di kanan atas area kerja, dengan warna penanda per environment. | W | Environment aktif terlihat dari setiap tab request, juga di jendela 960 × 600, saat banyak tab terbuka, dan saat panel kanan menutupi area kerja |
| FR-ENV-02 | Buat, ganti nama, duplikat, dan hapus environment, serta halaman untuk menyunting variabel environment dan globals. | W | Perubahan bertahan setelah aplikasi dibuka ulang; environment yang dihapus bisa dikembalikan lewat Undo |

### 5.5 Script

| ID | Kebutuhan | Prioritas | Diterima bila |
|---|---|---|---|
| FR-SCR-01 | Script Pre-request dan Post-response di collection, folder, dan request. Urutannya collection, semua folder induk dari luar ke dalam, lalu request, untuk keduanya. | W | Log urutan sama persis dengan `postman-runtime` 7.57.0 pada collection tiga tingkat |
| FR-SCR-02 | API inti: `pm.test`, `pm.expect`, `pm.request`, `pm.response`, `pm.variables`, `pm.environment`, `pm.globals`, `pm.collectionVariables`, `pm.info`, `pm.cookies`, `pm.sendRequest`, `pm.execution`. | W | Collection uji berisi tiap API lolos |
| FR-SCR-03 | `require()` untuk pustaka bawaan sandbox. | W | `lodash`, `moment`, `crypto-js`, `uuid`, `ajv`, dan `chai` bisa dipakai. Perbedaan dari Postman, misalnya `Intl`, tercatat di dokumentasi dan memberi peringatan di Console |
| FR-SCR-04 | Script collection impor nonaktif sampai collection dipercaya. Pengguna bisa meninjau script sebelum memercayainya. | W | Request tetap bisa dikirim tanpa script, dengan pemberitahuan yang jelas |
| FR-SCR-05 | Script berjalan di proses terpisah dari UI, dengan batas waktu dan memori. | W | Script `while(true){}`, rantai promise tanpa akhir, regex yang meledak, dan pemakaian memori berlebihan berhenti sendiri; UI tetap responsif |
| FR-SCR-06 | `pm.visualizer`, tampil di jendela terpisah. | S | Isi visualisasi tidak bisa mengakses aplikasi maupun jaringan. Akibatnya, pustaka dari CDN tidak termuat |

Catatan untuk FR-SCR-01: dokumentasi Postman hanya menyebut request yang langsung berada di dalam folder. Kode pustaka terbukanya menjalankan script semua folder induk. Kita mengikuti kodenya, karena itu yang menentukan hasil collection lama.

Tidak didukung pada Fase 1: `pm.vault` (Fase 2), `pm.iterationData` dengan data (Fase 2, bersama Runner), `pm.message`, `pm.mock`, `pm.datasets`, `pm.state`, `pm.execution.runRequest`, serta paket npm lewat `pm.require`. Pemanggilannya harus memberi pesan "belum didukung", bukan gagal diam-diam. `pm.mock` dan `pm.state` memang tidak ada di pustaka sandbox Postman yang terbuka.

Hasil U1 untuk kalimat di atas: `pm.vault`, `pm.execution.runRequest`, dan `pm.datasets` sudah memberi pesan "not supported". `pm.mock`, `pm.state`, dan `pm.message` masih memberi `TypeError`, dan `pm.require` memberi "Cannot find package". Keempatnya sudah dibetulkan di M5 dan sekarang memberi pesan yang sama.

Catatan untuk FR-SCR-03 (asumsi, menunggu konfirmasi): `Intl` tidak ada, dan memakainya memberi galat biasa. Metode yang memakai locale, seperti `toLocaleString` dan `localeCompare`, berjalan tanpa data locale. Hasilnya bisa berbeda dari Postman, dan tiap metode memberi satu peringatan di Console per script. Pustaka pengganti `ferrijs-intl` sudah diuji dan tidak dipakai, karena 86 dari 1.125 hasilnya berbeda dari Node.

### 5.6 Respons

| ID | Kebutuhan | Prioritas | Diterima bila |
|---|---|---|---|
| FR-RES-01 | Tab Body, Cookies, Headers, Test Results, dengan status, waktu, ukuran, dan rincian jaringan. | W | Rincian waktu dan ukuran muncul saat kursor diarahkan |
| FR-RES-02 | Body dengan pemilih format: JSON, XML, HTML, JavaScript, Raw, Hex, Base64. Format awal dideteksi otomatis. JSON dan XML dirapikan, HTML sebisanya, JavaScript hanya diwarnai. | W | Format terdeteksi dari Content-Type, lalu dari isi bila header tidak ada |
| FR-RES-03 | Preview untuk gambar di dalam panel respons. | W | PNG, JPEG, GIF, WebP, dan SVG tampil; gambar yang terlalu besar ditolak dengan pesan |
| FR-RES-04 | Cari di body. | W | Tetap responsif pada body 10 MB |
| FR-RES-05 | Filter JSONPath (RFC 9535) untuk JSON sampai 20 MB. | S | Ekspresi salah memberi pesan, bukan hasil kosong |
| FR-RES-06 | Simpan respons ke file. | W | Byte di file sama dengan yang diterima |
| FR-RES-07 | Batas ukuran respons (awal 50 MB, bisa diubah). Body besar disimpan di disk dan hanya sebagian yang ditampilkan. Bila batas terlampaui, bagian yang sudah diterima tetap tampil, dan pengguna bisa memuat sisanya atau menyimpannya ke file tanpa mengirim ulang. Bila server sudah menutup koneksi, UI mengatakan bahwa request harus dikirim lagi. Koneksi yang ditahan ditutup setelah 10 menit, dan server bisa menolak sisanya lebih cepat dari itu (asumsi, menunggu konfirmasi). | W | Respons 100 MB tidak membuat UI membeku setelah batas dinaikkan |
| FR-RES-08 | Panel respons bisa di bawah atau di samping request. | W | Pilihan tersimpan |
| FR-RES-09 | Kegagalan koneksi menampilkan penyebab dan saran, misalnya DNS, koneksi ditolak, sertifikat, proxy, atau timeout. Untuk alamat privat di macOS, pesannya menyebut kemungkinan izin jaringan lokal. | W | Tiap jenis kegagalan punya pesan sendiri |
| FR-RES-10 | Respons `text/event-stream` (SSE) tampil sebagai daftar pesan saat diterima. | S | Pesan muncul sebelum koneksi ditutup dan tetap ada setelah dihentikan |
| FR-RES-11 | Preview HTML di jendela terpisah. | S | HTML respons tidak bisa menjalankan script atau membuka koneksi. Akibatnya, gambar dan CSS dari internet tidak tampil |

### 5.7 Riwayat, cookies, jaringan, Console, dan code snippet

| ID | Kebutuhan | Prioritas | Diterima bila |
|---|---|---|---|
| FR-HIS-01 | Riwayat request per tanggal, bisa dibuka lagi, disimpan ke collection, dan dihapus. | W | Menyimpan body respons bersifat opsional dan mati secara default |
| FR-COK-01 | Cookie jar per domain dengan layar kelola: lihat, tambah, ubah, hapus. | W | Cookie dari respons terkirim lagi pada request yang cocok |
| FR-COK-02 | Script hanya bisa membaca atau mengubah cookie dari domain request utama dan domain yang diizinkan. | W | Domain lain memberi pesan galat, dan balasan `pm.sendRequest` ke domain itu tidak memuat cookie |
| FR-NET-01 | Proxy: ikut sistem, manual (HTTP, HTTPS, atau SOCKS, dengan auth username/password dan daftar pengecualian), atau tanpa proxy. Login proxy NTLM/Kerberos belum didukung. | W | Lolos uji dengan proxy lokal yang memakai auth |
| FR-NET-02 | CA dari sistem operasi, CA tambahan dari file, dan sertifikat client per host (PEM, PFX). | W | Lolos uji terhadap server mTLS lokal |
| FR-CON-01 | Console mencatat request, respons, log script, dan galat, dengan filter dan Clear. | W | Request dan respons mentah terlihat persis seperti yang dikirim dan diterima (HTTP/2: daftar field, karena bentuk aslinya biner). Body ditampilkan paling banyak 256 KB pertama, dengan keterangan; nilai rahasia disamarkan sampai pengguna memilih menampilkannya |
| FR-GEN-01 | Code snippet dari request aktif, minimal cURL, JavaScript Fetch, Axios, Python Requests, Go, Java, PHP, dan C#. | W | Snippet cURL dengan nilai secret ditampilkan menghasilkan request yang setara saat dijalankan |

### 5.8 Impor dan ekspor

| ID | Kebutuhan | Prioritas | Diterima bila |
|---|---|---|---|
| FR-IMP-01 | Impor collection v2.1 dari file, folder, atau teks tempel. Format v2.0 dikonversi. | W | File rusak ditolak dengan lokasi kesalahannya |
| FR-IMP-02 | Impor environment dan globals. | W | Tipe secret dan status nonaktif terbaca |
| FR-IMP-03 | Impor cURL lewat dialog Import atau tempel di kolom URL. | W | Lolos kumpulan perintah cURL uji, termasuk "Copy as cURL" dari Chrome |
| FR-EXP-01 | Ekspor collection v2.1, environment, dan globals. | W | Impor lalu ekspor tanpa perubahan menghasilkan JSON yang setara; field yang tidak kita kenal, urutan kunci, dan tulisan angka tetap sama. Pengecualian: nilai variabel secret dikosongkan kecuali pengguna memilih menyertakannya; berkas v2.0 diekspor sebagai v2.1; dan `info.schema` selalu memakai domain `schema.getpostman.com` |
| FR-EXP-02 | Peringatan bila ekspor memuat rahasia, misalnya token di tab Authorization atau cookie di example. | W | Pengguna bisa membatalkan atau mengosongkan nilai itu |

## 6. Fase berikutnya

**Fase 2**

| ID | Kebutuhan |
|---|---|
| FR-RUN-01 | Collection Runner: pilih dan urutkan request, iterasi, jeda, data CSV/JSON, hasil per iterasi |
| FR-CLI-01 | CLI untuk menjalankan collection di terminal dan CI, dengan laporan JSON dan JUnit |
| FR-SCR-07 | Menjalankan ulang test pada respons terakhir tanpa mengirim request |
| FR-AUTH-06 | Login OAuth 2.0 di jendela aplikasi, untuk penyedia yang menolak alamat balik lokal |
| FR-RES-12 | Filter XPath untuk XML |
| FR-IMP-04 | Impor OpenAPI 3.0, 3.1, dan Swagger 2.0 |
| FR-WS-01 | Request WebSocket |
| FR-VLT-01 | Vault lokal dan `pm.vault` |
| FR-GIT-01 | Workspace berbasis folder dengan format YAML v3 resmi Postman, supaya bisa dibagikan lewat Git |
| FR-COL-05 | Layar Trash |

**Fase 3**

| ID | Kebutuhan |
|---|---|
| FR-MCK-01 | Mock server lokal dari example yang tersimpan |
| FR-DOC-01 | Tampilan dokumentasi collection |
| FR-GRPC-01 | Request gRPC |
| FR-SIO-01 | Socket.IO |
| FR-MQT-01 | MQTT |

**Tidak dibuat:** monitor, mock di cloud, Flows, kolaborasi tim real-time, dokumentasi publik, dan fitur AI.

## 7. Kebutuhan non-fungsional

Angka di bawah adalah target awal kita sendiri. Angkanya ditinjau setelah uji teknis di [roadmap](roadmap.md).

| ID | Kebutuhan | Target |
|---|---|---|
| NFR-01 | Waktu buka sampai bisa dipakai | < 3 detik pada MacBook Apple Silicon |
| NFR-02 | Tambahan waktu aplikasi pada satu request ke localhost, tanpa script | < 50 ms |
| NFR-03 | Membuka collection berisi 2.000 request | < 1 detik, sidebar tetap lancar digulir |
| NFR-04 | Kehilangan data saat crash | Paling banyak 2 detik ketikan terakhir. Tidak termasuk nama yang masih diketik di sidebar dan belum selesai (asumsi, menunggu konfirmasi) |
| NFR-05 | Isolasi | Proses script tidak bisa mengakses file pengguna, jaringan, atau kunci rahasia aplikasi. Proses HTML tidak bisa membaca file pengguna, dan halaman yang ditampilkannya tidak bisa membuka koneksi. Dibuktikan pada build bertanda tangan sebelum fiturnya dirilis di sebuah sistem operasi |
| NFR-06 | Privasi | Tidak ada koneksi keluar saat aplikasi diam |
| NFR-07 | Aksesibilitas | Alur utama bisa dilakukan dengan keyboard; kontras teks minimal 4,5:1. Pembaca layar (VoiceOver) **tidak** didukung, karena iced belum menyediakannya |
| NFR-08 | Lisensi | Setiap rilis menyertakan daftar lisensi pihak ketiga, termasuk JavaScript yang ditanam dan kode yang dipindahkan ke Rust |
| NFR-09 | Tambahan waktu script kosong pada satu request | < 50 ms bila proses script sudah siap; < 500 ms bila belum, misalnya pada pengiriman pertama |
| NFR-10 | Rahasia tersimpan | Nilai variabel secret, atribut auth yang sensitif, cookie, token OAuth, password proxy, dan passphrase sertifikat tidak ditemukan sebagai teks biasa di file database (batasannya di [model data bagian 5](data-model.md)) |

Hasil uji teknis untuk angka di atas. Semuanya diukur di satu Mac yang juga sedang dipakai untuk pekerjaan lain. NFR-01 sampai NFR-03, serta memori dan ketikan di teks besar, bisa diukur ulang dengan `crates/app/tests/measure.rs`; perintahnya tertulis di awal berkas itu. Tidak ada target yang diubah.

| ID | Yang terukur | Batasnya |
|---|---|---|
| NFR-01 | Aplikasi jadi, build rilis: halaman tab terakhir tampil 126 ms setelah program dijalankan (nilai tengah dari 15 pembukaan, dengan 2.000 request tersimpan), paling lama 133 ms. Pembukaan pertama setelah program dibangun 781 sampai 882 ms | Satu Mac, bukan dari `.dmg`. Pembukaan setelah komputer dinyalakan ulang belum diukur |
| NFR-02 | Aplikasi jadi: 5,6 ms dari klik Send sampai respons tersusun, termasuk menyimpan riwayat; p95 7,1 ms. Server ujinya sendiri menjawab dalam 0,14 ms. Pengukuran ini menemukan jeda 70 ms yang tidak perlu di aplikasi, dan jeda itu sudah dibuang | Diukur tanpa jendela, jadi tanpa menunggu bingkai layar berikutnya. Memuat sertifikat sistem 83 sampai 85 ms, satu kali saat aplikasi dibuka |
| NFR-03 | Aplikasi jadi: collection berisi 2.000 request diimpor lewat dialognya dalam 75 sampai 121 ms dan dibuka di sidebar dalam 6 ms. Menggulir daftar 2.000 baris: 5,3 ms per gambar pada skala 2x, p95 5,6 ms, satu kali 32 ms | Diukur tanpa jendela. Di jendela nyata, U2 mengukur p95 9,2 ms per bingkai. Belum diukur setelah komputer dinyalakan ulang |
| NFR-04 | Ketikan yang hilang paling lama 1.012 ms dalam 2.240 kali proses dimatikan paksa | Mati listrik belum diuji |
| NFR-05 | Proses script: 32 dari 32 percobaan keluar ditolak | Tanda tangan ad hoc, satu Mac. Uji pembanding tanpa penguncian dan uji "penguncian dilepas" tidak diulang saat ukur ulang. Jendela HTML: 0 koneksi dan 0 pencarian DNS dari halaman yang mencoba 41 jalan keluar (U6) |
| NFR-06 | Tidak ada soket jaringan yang terbuka selama aplikasi diam sekitar 45 detik (diperiksa tiap setengah detik dengan `lsof`) | Satu kali, tanpa tab dan tanpa proxy sistem |
| NFR-07 | Kontras teks terendah 5,02 | Dihitung dari token warna oleh uji otomatis |
| NFR-08 | 595 pustaka dan 298 teks lisensi, tampil di Settings, halaman About | Daftarnya dibuat skrip; uji otomatis gagal bila tertinggal dari `Cargo.lock` |
| NFR-09 | Script kosong 0,7 sampai 1,2 ms bila proses siap; 38 sampai 40 ms bila belum | 361 ms pada pembukaan pertama program yang baru dibangun. Laporan uji mencatat sampai 514 ms, di atas target 500 ms; angka itu tidak terulang saat ukur ulang |

## 8. Fase 1 dianggap selesai bila

1. Semua kebutuhan berprioritas **W** memenuhi kolom "Diterima bila".
2. Kumpulan collection uji diimpor lalu diekspor tanpa kehilangan data (FR-EXP-01).
3. Urutan script dan byte yang terkirim sama dengan `postman-runtime` 7.57.0 (FR-SCR-01, FR-REQ-04), kecuali perbedaan yang tercatat di arsitektur. Prioritas variabel sama dengan dokumentasi Postman (FR-VAR-01).
4. Aplikasi bekerja penuh dengan jaringan dimatikan, kecuali untuk request ke luar.
5. Satu orang memakai aplikasi ini untuk pekerjaan nyata selama satu minggu tanpa kembali ke Postman, dan semua hambatan yang ditemukan sudah dicatat.

## 9. Risiko

| Risiko | Dampak | Penanganan |
|---|---|---|
| Ketentuan Postman melarang penggunanya menyalin UI. Larangan itu ada di versi Juli 2025 dan tampaknya masih berlaku; versi terbaru hanya terbaca lewat kutipan. | Masalah hukum, terutama bila dirilis ke publik | K-09. Tinjauan hukum wajib sebelum rilis publik. Ini mengurangi risiko, bukan menghilangkannya |
| Sandbox Postman ternyata tidak bisa berjalan di mesin JavaScript tertanam. Belum ada aplikasi yang melakukannya | Collection lama dengan script tidak jalan, padahal itu alasan utama aplikasi ini | Diuji paling awal (U1). Cadangan: mesin V8, lalu Node khusus script. Hasil U1: sandbox berjalan tanpa diubah di macOS, dan 359 uji unitnya lolos (Chrome: 360). Cadangan tidak diperlukan. Windows dan Linux belum diuji |
| Mesin JavaScript punya celah yang sudah pernah dieksploitasi (RUSTSEC-2026-0709, Desember 2026) | Collection jahat bisa menjalankan kode di komputer pengguna | K-07, FR-SCR-05, NFR-05: script tidak dirilis di sistem yang isolasinya belum terbukti |
| Berkas impor yang berbahaya tanpa script: `proxy` tersembunyi, verifikasi SSL dimatikan, lampiran yang menunjuk file pribadi, atau variabel seperti `{{token}}` yang diisi dari environment pengguna lalu dikirim ke host pembuat berkas | Rahasia terkirim ke pihak lain saat pengguna menekan Send | `proxy` dari berkas tidak pernah dipakai, file di luar folder kerja harus dipilih sendiri oleh pengguna, dan ringkasan impor menampilkan semuanya. Untuk variabel, aplikasi hanya memberi tahu; pengiriman tetap keputusan pengguna, sama seperti di Postman |
| Mesin HTTP, auth, dan urutan script ditulis sendiri | Kesalahan protokol yang tidak terjadi bila memakai pustaka jadi | Setiap perilaku dibandingkan dengan `postman-runtime` 7.57.0 di CI. Cadangan untuk HTTP: `libcurl`. Hasil U4: 237 dari 260 kasus sama; 14 jenis perbedaan diterima sebagai asumsi (bagian 10 nomor 9). `libcurl` tidak diperlukan |
| iced belum 1.0, dirawat terutama satu orang, dan tanggal rilis 0.15 tidak diketahui | Widget buatan sendiri harus disesuaikan saat pindah versi | Semua widget di satu crate, satu kali pindah versi |
| Editor kode bergantung pada satu proyek muda | Harus kita rawat sendiri bila ditinggalkan | Salinan kode (MIT) disimpan sejak awal, di balik antarmuka sendiri. Hasil U3: salinan itu sudah harus kita tambal di 21 berkas supaya baris panjang bisa dipakai |
| OpenSSL ikut di dalam aplikasi | Celah OpenSSL mengharuskan kita merilis versi baru | Pengumuman keamanan OpenSSL dipantau langsung, dan rilis perbaikan di luar jadwal |
| Aplikasi yang tidak ditandatangani Apple Developer ID diblokir macOS di komputer lain, dan izin Keychain serta jaringan lokal diminta berulang | Sulit dibagikan ke rekan kerja | Untuk satu komputer pengembang, build lokal cukup. Untuk dibagikan, perlu keanggotaan Apple Developer berbayar. Hasil U5: build yang dibangun ulang tanpa Developer ID ditolak keychain (kode `-25293`, dengan dialog dimatikan). Jadi dialog keychain diperkirakan muncul lagi setelah setiap pembaruan aplikasi, juga di komputer pengembang. Dialognya sendiri belum pernah terlihat (bagian 10 nomor 11) |
| Cakupan Fase 1 besar | Tidak pernah selesai | Prioritas W dan S, serta potongan yang bisa dipakai lebih awal di roadmap |

## 10. Yang masih perlu Anda putuskan

1. **Internal atau publik (K-01)?** Bila publik, nama harus diganti dan perlu tinjauan hukum atas desain visualnya (K-13) sebelum M1 dimulai.
2. **Tanpa cloud (K-02)?** Bila nanti butuh sinkronisasi, model datanya sebaiknya disiapkan sejak awal.
3. **Cakupan Fase 1 (bagian 5): semua kebutuhan W wajib selesai di Fase 1, dan S dikerjakan sesudahnya?** Ini paling menentukan besarnya pekerjaan. Bila ingin lebih kecil, potongan terbesar yang bisa ditunda adalah script (M5) serta OAuth 2.0, proxy, dan sertifikat (M6). Tanpa keduanya, aplikasi sudah bisa dipakai untuk request biasa sejak M4, tetapi collection lama berjalan tanpa script.
4. **macOS dulu (K-10) dan label berbahasa Inggris (K-11)?**
5. **Akan dipasang di komputer rekan kerja?** Bila ya, perlu keanggotaan Apple Developer berbayar, sebaiknya sebelum uji U5. Bila tidak, tanda tangan lokal tanpa keanggotaan sudah cukup, juga untuk uji isolasi script.
6. **Preview HTML dan Visualize di jendela terpisah, dengan prioritas S (FR-RES-11, FR-SCR-06)?** iced tidak punya penampil HTML. WebView di dalam panel bisa dibuat di macOS, tetapi selalu menutupi menu dan dialog. Saya mengusulkan jendela terpisah karena isolasinya paling baik. Akibat pemblokiran jaringan, template Visualize yang memuat pustaka dari internet tidak menampilkan grafiknya.
7. **Tanpa dukungan pembaca layar (NFR-07)?** iced belum menyediakannya. Penghubung buatan sendiri mungkin bisa dibuat, tetapi besar dan belum terbukti, jadi saya usulkan tidak di Fase 1.

Lima pertanyaan berikut muncul dari uji teknis, dan semuanya mengubah apa yang Anda dapat. Empat sudah diputuskan sementara supaya pekerjaan tidak berhenti; nomor 11 belum diputuskan. Keputusan lain yang lebih teknis ada di `docs/spike-results.md`.

8. **Memori untuk script.** Usulan: 512 MB, atau 1 GB bila body respons di atas 20 MB, dengan body terbesar untuk script 50 MB. Pilihan lain: tetap 512 MB, dan script hanya menerima body sampai 25 MB.
9. **14 perbedaan dari Postman di mesin HTTP** ([arsitektur bagian 6.3](architecture.md)). Usulan: diterima semuanya, karena di tiap kasus Postman gagal, mengirim yang salah, atau kehilangan data. Satu perbedaan ke-15 belum diputuskan: dua header yang namanya hanya berbeda huruf besar-kecil.
10. **Dua setelan TLS lama di FR-REQ-08.** Usulan: ditambahkan dan mati sejak awal. Keduanya sudah dibuat di M6. Tanpa keduanya, server TLS 1.0/1.1 dan server tanpa renegosiasi aman tidak bisa dihubungi.
11. **Apple Developer ID.** Tanpa itu, macOS diperkirakan memunculkan dialog keychain setelah setiap pembaruan aplikasi. Dasarnya: di U5, dengan dialog dimatikan, build yang dibangun ulang ditolak keychain. Dialognya sendiri belum pernah terlihat, dan belum diuji bahwa Developer ID menghindarinya. Ini melengkapi nomor 5, dan belum diputuskan.
12. **Metode locale di script.** Usulan: `toLocaleString` dan sejenisnya berjalan tanpa data locale, dengan satu peringatan di Console. Tanggal dan angka yang diformat dengan locale di script bisa berbeda dari Postman.
