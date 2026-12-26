# Repost

Aplikasi desktop untuk mencoba dan menguji API, ditulis dengan Rust dan iced. Collection, environment, dan globals dari Postman bisa diimpor dan diekspor. Semua data tinggal di komputer Anda, dan tidak ada akun.

"Repost" adalah nama kerja. Aplikasi ini tidak dibuat oleh Postman dan tidak berhubungan dengannya.

## Menjalankan

Yang dibutuhkan: Mac dengan Apple Silicon, Rust (versinya tertulis di `rust-toolchain.toml`), dan Node untuk membuat paket.

Dari folder ini:

```sh
cargo build --release -p desktop -p script-host -p web-host
target/release/desktop
```

Ketiga program dibangun sekaligus, karena `script-host` menjalankan script dan `web-host` menampilkan halaman HTML. Tanpa keduanya aplikasi tetap berjalan, tetapi script, snippet kode, dan Preview tidak.

## Membuat paket

```sh
tools/package/package.sh
```

Hasilnya `out/Repost.app` dan sebuah `.dmg` di sebelahnya. Skrip itu juga memeriksa tanda tangannya dan memastikan `script-host` dan `web-host` di dalam paket benar-benar mengunci diri.

Tanpa argumen, tanda tangannya ad hoc dan hanya cocok untuk Mac ini. Setiap build baru dianggap macOS sebagai program lain, jadi dialog keychain diperkirakan muncul lagi. Untuk dibagikan, berikan nama identitas Developer ID sebagai argumen, lalu notarisasi hasilnya.

## Menguji

```sh
cargo build -p api-app --example platform_probe --example shell_probe --features api-app/testkit
cargo test --workspace --features api-app/testkit,web-host/probes
cargo build -p web-host
```

Baris terakhir perlu, karena uji memakai `web-host` dengan fitur yang tidak boleh ada saat aplikasi dipakai.

## Isi folder

| Folder | Isi |
|---|---|
| `crates/` | Pustaka: `core`, `formats`, `engine`, `store`, `scripts`, `ui-kit`, `editor`, `app`, dan lainnya |
| `bins/` | Tiga program: `desktop`, `script-host`, `web-host` |
| `vendor/` | Editor kode iced dengan perubahan kita |
| `tools/` | Paket, daftar lisensi, dan JavaScript yang ditanam |
| `spikes/` | Uji teknis sebelum pembangunan. Tidak dipakai aplikasi |
| `docs/` | Dokumen rancangan |

Mulailah dari [PRD](docs/prd.md) untuk apa yang dibuat dan [roadmap](docs/roadmap.md) untuk keadaannya. Bentuk tampilannya ada di [spesifikasi UI](docs/ui-spec.md), susunan kodenya di [arsitektur](docs/architecture.md), dan bentuk datanya di [model data](docs/data-model.md). [Hasil uji teknis](docs/spike-results.md) memuat keputusan yang menunggu konfirmasi dan hal yang perlu dicoba dengan tangan.
