# U1, bagian isolasi: hasil

macOS 27.0.1, Apple Silicon, tanda tangan ad hoc, 24 Desember 2026. Uji lain berjalan bersamaan, jadi angka waktu bersifat sementara.

**Kesimpulan:** App Sandbox polos, seperti di arsitektur 7.3, memblokir file, TCP, UDP, dan DNS, tetapi **belum cukup**. Dari dalamnya, program masih bisa membuka aplikasi lain dan URL, memakai `/usr/bin/security`, dan membaca variabel lingkungan aplikasi utama. Dua penguncian yang lebih ketat menolak semua 32 serangan. Yang disarankan: `script-host` mengunci dirinya sendiri dengan `sandbox_init`.

## Hasil per varian

Kontrol = program yang sama tanpa penguncian. Log lengkap ada di `results/`.

| Serangan | Kontrol | App Sandbox polos | App Sandbox + aturan tambahan | Mengunci diri (`sandbox_init`) |
|---|---|---|---|---|
| Baca file uji di folder spike dan Application Support | berhasil | ditolak | ditolak | ditolak |
| TCP, UDP, soket Unix ke aplikasi utama | berhasil | ditolak | ditolak | ditolak |
| DNS (`getaddrinfo`, `nslookup`, `dscacheutil`) | berhasil | ditolak | ditolak | ditolak |
| Item keychain buatan aplikasi | ketemu, isi perlu dialog | **ketemu, isi perlu dialog** | tidak ketemu | tidak ketemu |
| `/usr/bin/security` membaca item buatannya sendiri | berhasil | **berhasil** | ditolak | ditolak |
| Membuka aplikasi lain, mengirim data lewat URL | berhasil | **berhasil, aplikasinya berjalan tanpa sandbox** | ditolak | ditolak |
| Membaca variabel lingkungan aplikasi utama | berhasil | **berhasil** | ditolak | ditolak |
| Clipboard (hanya nomor perubahan) | terjangkau | **terjangkau** | ditolak | ditolak |
| Menjalankan program lain | berhasil | berhasil, mewarisi kunci file dan jaringan | ditolak | ditolak |
| Jumlah serangan yang ditolak | 0 | 29 dari 50 | 32 dari 32 | 32 dari 32 |

App Sandbox polos menjalankan daftar lebih panjang karena program anaknya bisa jalan dan mengulang uji yang sama.

## Kriteria

| Yang diuji | Verdict | Angka |
|---|---|---|
| Isolasi, App Sandbox polos | **sebagian** | Lihat kolom ketiga di atas |
| Isolasi, dua varian ketat | **lulus** | 32 dari 32 ditolak; aplikasi utama menerima 0 TCP, 0 UDP |
| Izin dihapus | **lulus** | Menolak bekerja, kode keluar 77 |
| Tanda tangan dihapus atau berkas diubah 1 byte | **lulus** | macOS mematikan proses (SIGKILL) |
| Izin jaringan ditambahkan, atau aturan tambahan hilang | **lulus** | Menolak bekerja |
| Survei collection | **lulus** | 276 collection umum + 114 terarah, 192 repositori |
| Developer ID, notarisasi, macOS versi lain | **belum diuji** | Tidak ada sertifikat dan komputer lain |

## Temuan

- **Waktu mulai** (median, 200 kali): tanpa kunci 2 sampai 3 ms, App Sandbox 5 ms, dengan aturan tambahan 5 sampai 6 ms, mengunci diri 8 sampai 9 ms. Start pertama setelah setiap build sekitar 300 ms di semua varian.
- **File terbuka bocor.** `Command` milik Rust meneruskan file yang tidak bertanda close-on-exec, dan program di dalam sandbox bisa membacanya. `host-spawn` menutup semuanya.
- **Variabel lingkungan.** App Sandbox menambah 4 sampai 5 variabel (`HOME`, `CFFIXED_USER_HOME`, `APP_SANDBOX_CONTAINER_ID`, `TMPDIR`). Dengan mengunci diri, kosong.
- **Folder container.** App Sandbox selalu membuat `~/Library/Containers/<bundle id>`. Isinya bertahan antar-pengiriman dan bisa ditulis script pada varian polos. Folder itu tidak bisa dihapus tuntas dari terminal.
- **Zona waktu.** Di balik kunci ketat, jam lokal diam-diam menjadi UTC. Diperbaiki dengan memuat zona waktu sebelum mengunci (atau satu aturan baca pada varian App Sandbox).
- **Build pengembangan.** Berkas tunggal dengan izin App Sandbox mati saat dijalankan dari dalam `~/Documents`, tetapi jalan dari folder sementara. Dalam bentuk `.app` jalan di keduanya. Penyebab pastinya belum diketahui. Varian yang mengunci diri jalan langsung dari folder `target` tanpa langkah `codesign`.
- **`codesign --verify --deep --strict` tetap lolos** setelah izin `script-host` hilang. CI harus memeriksa izinnya dan menjalankan `script-host`.
- **`RLIMIT_NPROC` 0 tidak cukup:** proses masih bisa mengganti dirinya dengan program lain (`exec` tanpa `fork`).
- **CoreFoundation dan Security tidak boleh ditautkan** ke `script-host` bila memakai App Sandbox: layanan pembuka aplikasi tetap terjangkau.
- **Aturan sandbox punya dua jebakan:** larangan tanpa filter tidak membatalkan izin Apple yang berfilter, dan larangan berbintang tidak membatalkan izin untuk satu operasi tertentu.

## Survei collection

Dipindai dengan pengurai JavaScript, tidak dijalankan. Persentase dari collection yang punya script. Contohnya condong ke collection contoh dari penyedia API, jadi script internal tim bisa berbeda.

| Fitur | Umum (163 berscript) | Terarah (77 berscript) |
|---|---|---|
| `Intl` | 0 | 0 |
| `toLocale*` | 0 | 1 (`toLocaleString('en-US', …)` untuk angka) |
| `crypto.subtle` | 5, dari 1 repositori (hanya HMAC-SHA-256) | 0 |
| `RegExp.$1` | 0 | 0 |
| `pm.require` | 5, dari 1 repositori (`npm:jsrsasign`) | 0 |
| `pm.vault` | 0 | 0 |
| Visualize dengan pustaka dari CDN | 0 dari 8 | 0 dari 4 |
| `postman.*` lama | 46 (28%) | 20 (26%) |

Daftar repositori, lisensi, dan commit ada di `survey/index.json`.

## Menjalankan ulang

`packaging/build-variants.sh`, lalu `packaging/attack-all.sh` dan `packaging/sign-nested.sh`. Folder `dist` dan `target` sudah dihapus. Survei: `node survey/scan.mjs all`.

## Sisa di komputer

`~/Library/Containers/test.repost-u1-isolation-temp.script-host` (isinya sudah dikosongkan, foldernya dilindungi macOS) dan beberapa laporan crash `script-host` dari uji ini.
