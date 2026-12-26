# Model data

Status: disetujui untuk dikerjakan · 24 Desember 2026 · Direvisi untuk Rust + iced · Diperbarui dengan hasil uji teknis, 25 Desember 2026

Dokumen terkait: [PRD](prd.md) · [Spesifikasi UI](ui-spec.md) · [Arsitektur](architecture.md) · [Roadmap](roadmap.md)

## 1. Prinsip

1. **JSON asli adalah sumber kebenaran.** Setiap collection, folder, request, dan example menyimpan potongan JSON v2.1 miliknya apa adanya. Pengiriman memakai tipe Rust kita sendiri yang dibuat dari JSON itu. Objek SDK Postman hanya ada di dalam `script-host`.
2. **Yang tidak kita kenal tetap disimpan.** Skema v2.1 mengizinkan field tambahan di semua tingkat, dan berkas nyata memang memuatnya.
3. **Beda bentuk tetap beda.** `auth` yang tidak ada berarti "ikut induk", `noauth` berarti "tanpa auth", dan `null` disimpan sebagai `null`. Teks dan objek, `?a` dan `?a=`, juga dibedakan.
4. **Nilai lokal terpisah dari nilai yang dibagikan.** Ekspor hanya memuat yang dibagikan.
5. **Rahasia tidak pernah tertulis sebagai teks biasa** di database, dengan batasan yang dijelaskan di bagian 5.

## 2. Hubungan antardata

```mermaid
erDiagram
  WORKSPACE ||--o{ COLLECTION : berisi
  WORKSPACE ||--o{ ENVIRONMENT : berisi
  WORKSPACE ||--o{ TAB : membuka
  WORKSPACE ||--o{ HISTORY : mencatat
  WORKSPACE ||--o{ COOKIE : menyimpan
  COLLECTION ||--o{ NODE : berisi
  NODE ||--o{ NODE : "folder berisi"
  NODE ||--o{ EXAMPLE : punya
  COLLECTION ||--o{ VARIABLE : punya
  ENVIRONMENT ||--o{ VARIABLE : punya
  TAB ||--o| DRAFT : "belum disimpan"
  VARIABLE |o--o| SECRET : "nilai terenkripsi"
```

## 3. Tabel SQLite

Semua `id` adalah UUID buatan aplikasi. Waktu disimpan sebagai milidetik Unix. `doc` berisi JSON. `sort_key` berupa angka pecahan dengan jarak awal 1000, sama dengan `order` di format v3.

```sql
CREATE TABLE workspace (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, sort_key REAL NOT NULL,
  active_environment_id TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);

CREATE TABLE collection (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  oauth_token_id TEXT REFERENCES oauth_token(id) ON DELETE SET NULL,
  doc TEXT NOT NULL,                 -- akar v2.1; "item" dan "variable" berupa [] sebagai penanda posisi
  origin TEXT NOT NULL CHECK (origin IN ('local','import')),
  script_trust TEXT NOT NULL CHECK (script_trust IN ('trusted','untrusted')),
  sort_key REAL NOT NULL, rev INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
);

CREATE TABLE node (                  -- folder dan request
  pk INTEGER PRIMARY KEY,            -- rowid tetap, dipakai node_search
  id TEXT NOT NULL UNIQUE, collection_id TEXT NOT NULL REFERENCES collection(id) ON DELETE CASCADE,
  parent_id TEXT REFERENCES node(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('folder','request')),
  protocol TEXT NOT NULL DEFAULT 'http',
  name TEXT, method TEXT, url_text TEXT,            -- salinan untuk sidebar dan pencarian, boleh NULL
  script_trust TEXT CHECK (script_trust IN ('trusted','untrusted')),   -- NULL: ikut collection
  oauth_token_id TEXT REFERENCES oauth_token(id) ON DELETE SET NULL,
  doc TEXT NOT NULL,                 -- item v2.1; "item" dan "response" berupa [] sebagai penanda posisi
  sort_key REAL NOT NULL, rev INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
);
CREATE INDEX node_tree ON node(collection_id, parent_id, sort_key);
CREATE INDEX node_parent ON node(parent_id);

CREATE TABLE example (
  id TEXT PRIMARY KEY, node_id TEXT NOT NULL REFERENCES node(id) ON DELETE CASCADE,
  name TEXT, code INTEGER, doc TEXT NOT NULL, sort_key REAL NOT NULL, rev INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
);
CREATE INDEX example_node ON example(node_id, sort_key);

CREATE TABLE environment (           -- termasuk satu baris globals per workspace
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  scope TEXT NOT NULL CHECK (scope IN ('environment','globals')),
  name TEXT NOT NULL, color TEXT,
  doc TEXT NOT NULL,                 -- JSON ekspor; "values" berupa [] sebagai penanda posisi
  sort_key REAL NOT NULL,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
);
CREATE UNIQUE INDEX one_globals ON environment(workspace_id) WHERE scope = 'globals' AND deleted_at IS NULL;

CREATE TABLE variable (              -- milik collection atau environment (termasuk globals)
  id TEXT PRIMARY KEY,
  collection_id TEXT REFERENCES collection(id) ON DELETE CASCADE,
  environment_id TEXT REFERENCES environment(id) ON DELETE CASCADE,
  key TEXT,                          -- boleh NULL: v2.1 mengizinkan variabel yang hanya punya "id"
  doc TEXT NOT NULL,                 -- objek asli; nilai yang dibagikan ada di sini kecuali bila rahasia
  enabled INTEGER NOT NULL, is_secret INTEGER NOT NULL,
  shared_secret_id TEXT,
  local_state TEXT NOT NULL CHECK (local_state IN ('none','value','unset')),
  local_value TEXT,                  -- JSON; NULL bila rahasia
  local_secret_id TEXT,
  from_script INTEGER NOT NULL DEFAULT 0,
  sort_key REAL NOT NULL, updated_at INTEGER NOT NULL,
  removed INTEGER NOT NULL DEFAULT 0, -- dihapus tetapi masih bisa di-Undo; barisnya hilang saat aplikasi dibuka lagi
  CHECK ((collection_id IS NULL) <> (environment_id IS NULL))
);
CREATE INDEX variable_collection ON variable(collection_id, sort_key);
CREATE INDEX variable_environment ON variable(environment_id, sort_key);
CREATE INDEX variable_shared_secret ON variable(shared_secret_id) WHERE shared_secret_id IS NOT NULL;
CREATE INDEX variable_local_secret ON variable(local_secret_id) WHERE local_secret_id IS NOT NULL;

CREATE TABLE secret (
  id TEXT PRIMARY KEY, key_id TEXT NOT NULL,      -- kunci di keychain yang mengenkripsi baris ini
  nonce BLOB NOT NULL, ciphertext BLOB NOT NULL, created_at INTEGER NOT NULL
);

CREATE TABLE tab (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,                -- request, folder, collection, environment, globals, example, history
  target_id TEXT, base_rev INTEGER,  -- rev saat isi terakhir dimuat dari tabel
  is_preview INTEGER NOT NULL, is_active INTEGER NOT NULL,
  sort_key REAL NOT NULL, ui_state TEXT NOT NULL, closed_at INTEGER
);

CREATE TABLE draft (
  tab_id TEXT PRIMARY KEY REFERENCES tab(id) ON DELETE CASCADE,
  doc TEXT NOT NULL, oauth_token_id TEXT REFERENCES oauth_token(id) ON DELETE SET NULL,
  script_trust TEXT NOT NULL CHECK (script_trust IN ('trusted','untrusted')),
  updated_at INTEGER NOT NULL
);

CREATE TABLE history (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  at INTEGER NOT NULL, method TEXT NOT NULL, url_display TEXT NOT NULL,
  outcome TEXT NOT NULL, status INTEGER, duration_ms INTEGER, size_bytes INTEGER,
  node_id TEXT, environment_id TEXT, doc TEXT NOT NULL,   -- isi draf saat Send, sebelum script dan variabel
  oauth_token_id TEXT REFERENCES oauth_token(id) ON DELETE SET NULL,
  script_trust TEXT NOT NULL CHECK (script_trust IN ('trusted','untrusted')),
  response TEXT,                     -- status, header, waktu, ukuran; NULL bila penyimpanan respons mati
  body_id TEXT REFERENCES response_body(id)
);
CREATE INDEX history_time ON history(workspace_id, at DESC);
CREATE INDEX history_body ON history(body_id);

CREATE TABLE response_body (         -- isi body ada di file, bukan di database
  id TEXT PRIMARY KEY, path TEXT NOT NULL, mime TEXT, size_bytes INTEGER NOT NULL, created_at INTEGER NOT NULL
);

CREATE TABLE cookie (
  workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  domain TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
  attributes TEXT NOT NULL, value_secret_id TEXT NOT NULL REFERENCES secret(id), expires_at INTEGER,
  PRIMARY KEY (workspace_id, domain, path, name)
);
CREATE INDEX cookie_secret ON cookie(value_secret_id);
CREATE TABLE cookie_script_domain (
  workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE, domain TEXT NOT NULL,
  PRIMARY KEY (workspace_id, domain)
);

CREATE TABLE file_grant (            -- file yang dipilih pengguna sendiri; ditulis Store setelah dialog file
  real_path TEXT NOT NULL,
  purpose TEXT NOT NULL CHECK (purpose IN ('attachment','certificate')),
  scope_id TEXT NOT NULL,            -- id collection, id tab untuk request yang belum disimpan, atau 'settings'
  granted_at INTEGER NOT NULL,
  PRIMARY KEY (real_path, purpose, scope_id)
);

CREATE TABLE client_certificate (
  id TEXT PRIMARY KEY, host_pattern TEXT NOT NULL, port INTEGER,
  cert_path TEXT, key_path TEXT, pfx_path TEXT, passphrase_secret_id TEXT, enabled INTEGER NOT NULL
);

CREATE TABLE oauth_token (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  name TEXT NOT NULL, config TEXT NOT NULL,
  access_secret_id TEXT NOT NULL,
  refresh_secret_id TEXT, id_token_secret_id TEXT,
  token_type TEXT, scope TEXT, expires_at INTEGER, created_at INTEGER NOT NULL
);

CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE keybinding (command_id TEXT PRIMARY KEY, binding TEXT);

CREATE VIRTUAL TABLE node_search USING fts5(name, url_text, description, content='', contentless_delete=1);
```

Catatan rancangan:

- **Penanda posisi.** `"item": []` dan sejenisnya tetap ada di `doc`, sehingga urutan field asli bertahan saat diekspor. Isinya diganti dengan baris dari tabel anak.
- **Rev.** `tab.base_rev` diisi setiap kali tab memuat isi dari tabel. Bila `rev` di tabel sudah berbeda ketika disimpan, UI menampilkan konflik. `rev` naik saat isi `doc` berubah, bukan saat item dipindah atau diganti namanya. Mengganti nama, dari sidebar maupun breadcrumb, langsung tersimpan dan ikut memperbarui nama di draf yang sedang terbuka.
- **Id baris.** Untuk item yang dibuat di aplikasi, id baris sama dengan `id` di dokumennya (`_postman_id` untuk collection). Item hasil impor mendapat id baris baru, dan `id` dari berkas tetap tersimpan di `doc`.
- **Tab dan item yang dihapus.** Tab folder dan collection ditutup saat itemnya dihapus, dengan `closed_at` sama dengan `deleted_at` item itu. Undo membuka lagi tepat tab-tab itu. Tab request tetap terbuka dan berperilaku seperti request yang belum pernah disimpan. Daftar tab tertutup menyimpan 20 entri, ditambah setiap tab tertutup yang masih punya draf.
- **Tab preview.** Store hanya mengganti tab preview yang terbuka dan tidak punya isi yang belum disimpan. Tab lain tidak pernah diganti: preview yang sudah diedit menjadi tab tetap, tab baru dibuka di sampingnya, dan Store mengirim kejadian `TabsChanged`.
- **Draf untuk tab yang tidak dikenal.** UI hanya mengirim draf di antara pembukaan dan penutupan tab. Draf untuk tab yang tidak dikenal Store disimpan dan dicoba lagi tanpa batas, dan tiap kegagalan dilaporkan. Draf itu tidak dibuang diam-diam (asumsi, menunggu konfirmasi).
- **Example** punya tabel sendiri karena body-nya bisa besar dan jarang dibuka.
- **`local_state = 'unset'`** dibutuhkan ketika script memanggil `pm.environment.unset()` pada variabel yang punya nilai dibagikan: variabel dianggap tidak ada di komputer ini, tetapi ekspor tidak berubah.
- **Kepercayaan script.** Script hanya berjalan bila collection dipercaya dan tidak ada item di jalurnya yang bertanda `untrusted`. Item yang dipindah atau diduplikat dari tempat yang belum dipercaya mendapat tanda `untrusted` sendiri, jadi ia tidak menjadi dipercaya hanya karena berpindah. Aturan lengkapnya di [arsitektur bagian 7.4](architecture.md).
- **Izin file.** `src` di `doc` selalu berisi lokasi file. Izin membacanya dicatat terpisah di `file_grant`, per collection dan per keperluan, sehingga kunci sertifikat yang pernah dipilih tidak bisa dilampirkan oleh request impor. Saat request baru disimpan, izinnya disalin dari tab ke collection.
- **Pintasan** yang diubah pengguna disimpan di pengaturan `ui.shortcuts` (bagian 13). Tabel `keybinding` ada di skema sejak awal, tetapi tidak dipakai.
- **Pertama kali dibuka,** aplikasi membuat satu workspace beserta baris globals-nya.
- **Menghapus workspace** berlaku saat itu juga dan tidak bisa dibatalkan. Collection dihapus tuntas satu per satu, lalu baris workspace beserta environment, riwayat, cookie, token, dan tabnya. Body respons dan rahasia yang tidak dipakai lagi ikut dihapus, juga kata-katanya di indeks pencarian. Workspace terakhir tidak bisa dihapus.
- **Token OAuth tersimpan.** Blok `oauth2` menunjuk tokennya lewat atribut `$token` yang berisi `oauth_token.id`, dan `accessToken` tidak ditulis di sebelahnya. Jadi token yang diperbarui langsung berlaku untuk semua request yang memakainya, tanpa satu `doc` pun berubah. Atribut itu hanya berarti di folder data ini: impor dan ekspor selalu membuangnya. Bila tokennya dihapus, request dikirim tanpa token. Kolom `oauth_token_id` di skema awal belum dipakai. `config` berisi satu rahasia dengan alamat, client, dan parameter untuk memperbarui token, dengan nilai variabel saat token didapat. `created_at` berisi waktu token terakhir diberikan, dan jawaban yang lebih lama tidak menimpa yang lebih baru.
- **Kolom salinan boleh kosong.** Skema v2.1 tidak mewajibkan nama. UI menampilkan URL atau "Untitled", dan `doc` tidak ditambah field.
- **Hapus tuntas dari indeks.** `secure_delete` saja tidak membersihkan sisa kata di indeks FTS5; U5 menunjukkan kata yang sudah dihapus masih ada di file. Karena itu penghapusan permanen mengeluarkan baris indeks di transaksi yang sama, lalu menjalankan `optimize` pada `node_search` dan memotong WAL. Hal yang sama dilakukan setelah penggantian collection.
- **Pencarian.** `node_search.rowid` sama dengan `node.pk`. Indeks ditulis di transaksi yang sama dengan perubahan `node`, dan `description` dibaca dari `doc`. Saat folder atau collection dihapus, seluruh isinya dikeluarkan dari indeks; Undo memasukkannya lagi. Membangun ulang berarti `delete-all` lalu mengisi lagi. Teks rahasia tidak masuk indeks. Indeks ini hanya menemukan awal kata: `OrderById` tidak menemukan `getOrderById`. Karena itu filter sidebar bekerja di memori dan mencocokkan potongan teks di mana pun. Kueri pencarian dipotong menjadi paling banyak 16 kata yang berbeda, masing-masing paling panjang 64 karakter. Skema tidak berubah. Terukur di U5: pencarian selesai dalam 0,02 sampai 1,5 ms.

## 4. Bentuk internal request

UI dan mesin bekerja langsung pada JSON v2.1, dengan pembaca dan penulis di crate `core` yang menerima semua bentuk sah.

**Pohon JSON sendiri.** Dokumen Postman tidak diurai dengan `serde_json`, karena pustaka itu mengubah tulisan angka (`1E5`, `1.0`, angka 25 digit), membuang kunci ganda, dan menolak potongan emoji yang diterima Postman. Pohon di `core` menyimpan teks angka, urutan kunci, dan kunci ganda (yang terakhir berlaku). `serde_json` tetap dipakai untuk pengaturan dan pesan antarproses.

Hasil U5 untuk pohon ini: dari 445 berkas contoh resmi, 420 kembali dengan pohon yang sama setelah dibaca dan ditulis lagi, dan 370 di antaranya sama sampai ke byte. Sisanya 25 berkas adalah sumber skema berisi komentar, yang juga ditolak `JSON.parse` di Node. Dari 200.000 masukan acak, tidak ada yang hasilnya berbeda dari Node. Collection 50 MB diurai dalam 100 sampai 127 ms dan ditulis dalam 63 sampai 68 ms.

Bentuk yang diterima:

| Bagian | Bentuk yang harus diterima |
|---|---|
| `request` | Teks (berarti GET ke URL itu) atau objek |
| `url` | Teks atau objek; `host` dan `path` bisa teks atau larik |
| `header` | Larik atau satu teks |
| `description` | Teks, objek `{content, type}`, atau `null` |
| `script.exec` | Larik baris atau satu teks |
| `formdata[].src` | Teks, larik, `null`, atau tidak ada |
| `auth`, `body` | Objek, `null`, atau tidak ada |

Aturan saat mengedit:

1. Bagian yang tidak disentuh tidak ditulis ulang, termasuk bentuknya.
2. Bila URL berubah, `raw`, `protocol`, `auth`, `host`, `port`, `path`, `query`, `hash`, dan `variable` dibangun ulang bersama. Bagian yang tidak ada di URL baru dihapus. Bila satu saja tertinggal, alamat lama bisa terpakai, karena Postman dan Newman membaca bagian-bagian itu dan bukan `raw`. Mesin kita mengikuti aturan yang sama. Baris query nonaktif hanya ada di `query`.
   Baris lama dan baru dicocokkan menurut key dan urutan kemunculannya. Baris yang cocok mempertahankan deskripsi dan field lainnya, dan baris nonaktif tetap di posisinya. Bila nama path variable diubah, nilainya dipertahankan menurut posisi.
   Bila objek `url` dari impor hanya punya `raw`, mesin mengurainya sebelum mengirim tanpa mengubah `doc`.
   Rincian yang dipakai sejak M1: `raw` selalu ditulis. Path variable baru ditulis sebagai `{"type":"any","key":nama}`. Anggota `query` atau `variable` yang menjadi kosong dihapus, kecuali bila sebelumnya memang sudah `[]`.
3. Mengganti jenis body tidak menghapus isi jenis lain. `mode` hanya memilih yang aktif.
4. Jenis auth yang tidak punya form di UI ditampilkan sebagai "tidak bisa diedit di sini", dan isinya tetap utuh (FR-EXP-01).

## 5. Rahasia

Yang dienkripsi (AES-256-GCM, lihat [arsitektur bagian 12](architecture.md)):

- Nilai lokal **dan** nilai yang dibagikan dari variabel bertanda secret. Mengubah tanda secret memindahkan keduanya.
- Nilai cookie, passphrase sertifikat, password proxy, dan semua token OAuth.
- Atribut auth yang sensitif di semua `doc`: collection, folder, request, draf, riwayat, example (`originalRequest`), dan seluruh isi `oauth_token.config`:

| Jenis auth | Atribut |
|---|---|
| basic, digest, ntlm | `password` |
| bearer | `token` |
| apikey | `value` |
| jwt | `secret`, `privateKey` |
| oauth2 | `accessToken`, `refreshToken`, `idToken`, `clientSecret`, `password`, `code`, `codeVerifier`, `code_verifier` |
| oauth1 | `consumerSecret`, `tokenSecret`, `privateKey`, `verifier` |
| awsv4 | `secretKey`, `sessionToken` |
| hawk | `authKey` |
| edgegrid | `accessToken`, `clientToken`, `clientSecret` |
| asap | `privateKey` |

Untuk `oauth2`, setiap `value` di `authRequestParams`, `tokenRequestParams`, dan `refreshRequestParams` juga dienkripsi, begitu pula nilai `Set-Cookie` di `history.response`. Yang berikut diperlakukan sama: passphrase `certificate` dan password `proxy` di sebuah request impor, serta nilai variabel bertanda secret di folder atau request.

Di `doc`, nilai itu diganti dengan `{"$secret": "<id>"}` dan dikembalikan saat mengirim atau mengekspor. Bila nilainya hanya berupa referensi seperti `{{token}}`, teksnya dibiarkan.

Penanda itu hanya dibaca di posisi yang disebut di atas. Di tempat lain, objek dengan bentuk yang sama adalah data biasa. UI menerima penandanya, bukan nilainya: kolom isian tampil tersamar, dan nilai aslinya diminta ke Store saat pengguna menekan ikon mata. Kolom yang tidak disentuh mengirim balik penanda yang sama. Selama keychain terkunci, nilai baru disimpan di memori saja: penandanya sudah ada di `doc`, barisnya menyusul saat keychain terbuka. Data dari sebelum M2 dienkripsi sekali saat keychain pertama kali terbuka; kunci `secrets.documentsSealed` di tabel `setting` mencatat bahwa itu sudah selesai. Kunci `secrets.sealedPlaces` mencatat daftar posisi yang dipakai saat itu. Bila daftarnya bertambah di versi baru, semua `doc`, termasuk riwayat, diperiksa sekali lagi.

**Aturan baris `secret`.** Baris tidak pernah diubah: nilai baru berarti baris baru. Karena itu beberapa `doc` boleh memakai `id` yang sama, dan "Don't save" tidak merusak nilai yang tersimpan. Isi yang dienkripsi adalah JSON dari nilai asli, sehingga angka tetap angka saat diekspor. Baris yang tidak lagi dirujuk dihapus saat aplikasi dibuka (bagian 14). Duplikat menyegel salinan rahasianya sendiri (asumsi, menunggu konfirmasi).

**Batasannya.** Rahasia yang diketik langsung di header, URL, body, atau script tersimpan sebagai teks biasa, karena aplikasi tidak bisa mengenalinya dengan pasti. UI menawarkan "Set as variable" untuk header yang namanya umum dipakai untuk rahasia, misalnya `Authorization`. Body respons yang disimpan di riwayat, serta body, header, dan cookie di example, juga tidak dienkripsi.

**Riwayat** menyimpan isi draf saat Send ditekan, **sebelum script Pre-request dan sebelum variabel diisi**. Perubahan dari script tidak disimpan, karena script sering menempelkan token langsung ke header.

**Example.** "Save as example" menyimpan `originalRequest` dari isi yang benar-benar dikirim, dengan aturan yang sama. Responsnya disimpan apa adanya. Body di atas 5 MB atau yang bukan teks tidak ikut disimpan, dan toast menyebutkannya (asumsi, menunggu konfirmasi).

**Aturan penyamaran** dipakai bersama oleh `url_display` dan Console. Yang ditulis sebagai `••••`:

1. Semua header dan query yang dihasilkan auth, termasuk `Basic` dan `Proxy-Authorization`.
2. Nilai `Cookie` dan `Set-Cookie`.
3. Nilai setiap rahasia yang dipakai pengiriman itu, di mana pun muncul di request, respons, dan log script, juga dalam bentuk percent-encoding, base64, dan escape JSON. Rahasia yang memuat `+` juga dicari dengan spasi di tempat itu, karena server membaca `+` di query sebagai spasi. Nilai yang lebih pendek dari 4 karakter hanya disamarkan di posisi yang diketahui, karena mencarinya di seluruh teks merusak log.

## 6. Variabel

### 6.1 Nilai yang berlaku

Nilai satu variabel = nilai lokal bila ada, kalau tidak nilai yang dibagikan. **Share value** memindahkan nilai lokal menjadi nilai yang dibagikan; setelahnya tidak ada lagi nilai lokal. **Reset to shared value** membuang nilai lokal. Nilai secret yang tidak bisa dibaca karena keychain terkunci dianggap belum diketahui, bukan kosong: request yang memakainya tidak dikirim. Urutan scope, dari yang menang:

1. Lokal (`pm.variables.set`)
2. Data iterasi (Fase 2)
3. Environment aktif
4. Collection
5. Globals
6. Variabel dinamis

`variable` pada folder atau request di berkas v2.1 tidak dipakai saat mengirim, sama seperti di runtime Postman. Isinya tetap disimpan, dan UI memberi tahu bahwa itu tidak berpengaruh.

### 6.2 Aturan substitusi

| Keadaan | Hasil |
|---|---|
| Nama tidak ditemukan | Teks `{{nama}}` tetap ada dan ikut terkirim |
| Nilai memuat `{{lain}}` | Diisi lagi, paling banyak 19 putaran. Teks yang ditambahkan variabel dibatasi 10 MB per kolom dan diperiksa sebelum memori dipakai. Bila terlampaui, pengiriman dihentikan dengan galat yang menyebut nama variabelnya. Pratinjau dan popover berhenti di 64 KB |
| `{{a-{{b}}}}` | Bagian dalam diisi lebih dulu |
| Referensi melingkar | Berhenti di batas putaran tanpa galat; UI memberi peringatan |
| `{{ nama }}` dengan spasi | Spasi dianggap bagian dari nama |
| Variabel nonaktif | Dilewati, pencarian lanjut ke scope berikutnya |
| Nama ganda dalam satu scope | Baris aktif terakhir yang menang |
| Path variable `:id` | Diisi lebih dulu, jadi nilainya boleh memuat `{{...}}` |
| Variabel dinamis | Nilai baru untuk setiap kemunculan |

Ada 118 variabel dinamis. Daftar kata dan fungsinya dipindahkan ke tabel Rust dari SDK Postman dan faker 5.5.3 (MIT), sehingga variabel ini tidak perlu menunggu mesin JavaScript. Uji otomatis membandingkan nama dan bentuk hasilnya dengan SDK. Crate `fake` tidak dipakai karena daftar katanya berbeda. Pratinjau menampilkan contoh dengan keterangan bahwa nilai yang terkirim akan berbeda.

### 6.3 Perubahan dari script

`pm.environment.set`, `pm.collectionVariables.set`, dan `pm.globals.set` mengubah **nilai lokal**. Variabel baru dibuat dengan nilai lokal saja. `pm.variables.set` hanya berlaku selama satu pengiriman.

- `set` mengubah baris aktif terakhir dengan nama itu. Bila semuanya nonaktif, baris baru dibuat.
- `unset` menandai **semua** baris aktif dengan nama itu, supaya nilai lama dari baris ganda tidak muncul lagi.
- Baris yang dibuat script dan tidak punya nilai dibagikan dihapus oleh `unset`. Baris dari pengguna atau impor tidak pernah dihapus.
- Opsi `secret: true` dari script menyetel `is_secret` dan mengenkripsi nilainya. `secret: false` tidak membuka variabel yang sudah bertanda secret.
- Nilai yang bukan teks disimpan sebagai teks JSON-nya.
- Variabel secret yang terkunci terbaca kosong oleh script.

## 7. Impor collection v2.1

1. Baca berkas, deteksi encoding, lalu urai JSON dengan pengurai `core`. Yang diterima: UTF-8 dengan atau tanpa satu BOM, dan UTF-16 dengan atau tanpa BOM. Byte UTF-8 yang tidak sah diganti dan dilaporkan, bukan ditolak. Kegagalan melaporkan baris dan kolom. Kedalaman dibatasi 1.000 tingkat, dan ukuran juga dibatasi, dengan pesan yang jelas.
2. Kenali jenisnya dari isi, bukan nama berkas: `info.schema` untuk collection, `_postman_variable_scope` untuk environment dan globals.
3. Collection v2.0 dikonversi dengan fungsi kecil di `core`: setiap `auth.<jenis>` diubah dari objek menjadi larik `{key, value, type}`, termasuk di `originalRequest`, lalu `info.schema` diganti. Field lain tidak disentuh. Collection v1 ditolak dengan pesan yang jelas. Folder YAML v3 dikenali dan diberi tahu akan didukung di Fase 2.
4. Periksa struktur dasar saja: `info.name`, `item` berupa larik, dan setiap entri berupa objek. Validasi skema penuh **tidak** dipakai untuk menolak, karena skema v2.1 tidak memuat auth `jwt` dan `asap` yang memang dipakai Postman.
5. Pecah menjadi baris tabel. Entri dengan kunci `item` adalah folder; selain itu request.
6. Pindahkan atribut auth sensitif ke tabel `secret`. Bila berkas impor sudah memuat objek `{"$secret": ...}` di posisi itu, objek tersebut dienkripsi seperti nilai lain, supaya `$secret` di berkas tidak bisa menunjuk rahasia milik pengguna. Nilai variabel dari berkas menjadi nilai yang dibagikan; bila variabelnya secret, nilai itu langsung dienkripsi (`shared_secret_id`).
7. Setel `origin = 'import'` dan `script_trust = 'untrusted'`.
8. Tampilkan ringkasan: jumlah folder, request, dan script, ditambah hal yang perlu diketahui: verifikasi SSL yang dimatikan di berkas, `proxy` atau `certificate` bawaan request (disimpan tetapi tidak dipakai), lampiran file beserta lokasinya, variabel di folder, dan auth tanpa form. Ringkasan juga menyebut variabel yang dirujuk tetapi tidak ada di berkas, dikelompokkan per host tujuan bila host-nya tertulis langsung. Nama yang saat ini bernilai secret di environment aktif atau globals diberi tanda, karena nilainya akan terkirim ke host itu.

Setiap berkas diimpor dalam satu transaksi. Kegagalan di tengah tidak meninggalkan data setengah jadi dari berkas itu.

**Folder.** Semua berkas `.json` di dalamnya dibaca, termasuk subfolder. Tautan simbolik tidak diikuti, dan jumlah serta ukuran totalnya dibatasi. Jenis tiap berkas dikenali dari isinya (langkah 2). JSON yang bukan milik Postman dilewati dan jumlahnya disebutkan. Ringkasan mendaftar tiap berkas dengan centang dan pilihan salinan atau ganti. Berkas rusak tampil dengan lokasi kesalahannya dan tidak menggagalkan yang lain.

Bila nama sudah ada, pengguna memilih membuat salinan (pilihan awal) atau mengganti yang lama. Saat mengganti, nilai lokal disalin ke variabel baru dengan `key` yang sama, dan ringkasan menyebutkan nilai lokal yang tidak punya pasangan. Yang lama ditandai `deleted_at` dan bisa dikembalikan lewat Undo. Aturan ini juga berlaku untuk environment.

- Variabel lama yang bertanda secret membuat variabel barunya ikut bertanda secret, supaya nilai yang disalin tidak menjadi teks biasa.
- Bila environment yang diganti sedang aktif, `active_environment_id` pindah ke yang baru. Undo mengembalikannya. Warna environment lama ikut pindah.
- Undo untuk globals hanya tersedia sampai aplikasi ditutup.
- **Globals** hanya ada satu per workspace, jadi tidak ada pilihan salinan. Pengguna memilih menggabungkan menurut `key` (pilihan awal) atau mengganti semuanya.

## 8. Ekspor

- `info.schema` ditulis dengan domain `schema.getpostman.com`. Dokumentasi Postman menyebut domain `schema.postman.com` ditolak saat diimpor.
- `id` ditulis untuk item baru atau item yang memang sudah punya `id` di berkas asal.
- Nilai lokal tidak ikut. Variabel yang hanya punya nilai lokal diekspor dengan nilai kosong, dan UI menyebutkan jumlahnya sebelum menyimpan.
- Nilai variabel secret dikosongkan kecuali pengguna mencentang "Include secret values". Yang disertakan hanya nilai yang dibagikan, bukan nilai lokal.
- Atribut auth sensitif dikembalikan ke bentuk asli setelah peringatan (FR-EXP-02), dengan pilihan mengosongkannya.
- Rahasia yang tidak bisa dibaca, misalnya karena keychain terkunci, diekspor sebagai teks kosong, dan jumlahnya disebutkan.
- Peringatan yang sama mendaftar example yang memuat `Set-Cookie`, daftar cookie, atau header `Authorization` dengan nilai langsung. Dialog mengingatkan bahwa body example ikut diekspor dan tidak diperiksa. Mengosongkan nilai hanya berlaku di berkas ekspor.

**Uji utama:** impor lalu ekspor tanpa perubahan harus menghasilkan pohon JSON yang setara secara mendalam, termasuk urutan kunci dan larik, tulisan angka, field asing, dan beda antara `null` dan tidak ada. Pengecualiannya: nilai variabel secret, berkas v2.0, dan `info.schema` yang memakai domain `schema.postman.com`.

## 9. Environment dan globals

Bentuk berkas: `name`, `values[]` berisi `{key, value, type, enabled}`, dan `_postman_variable_scope`.

- `enabled` yang tidak ada atau `null` berarti aktif.
- Secara internal hanya ada satu kolom `enabled`. Bentuk aslinya (`enabled` atau `disabled`) dikembalikan saat ekspor.
- `type: "secret"` di berkas tetap memuat nilainya sebagai teks biasa. Saat diimpor, nilai itu menjadi nilai dibagikan yang terenkripsi.
- `color` di berkas Postman berupa angka yang skalanya tidak terdokumentasi. Angka asli disimpan di `doc`, dan warna di aplikasi dipilih sendiri oleh pengguna.

## 10. Impor cURL

Pengurai ditulis sendiri di crate `formats`. Paket milik Postman (`curl-to-postmanv2`) membuang atau salah membaca banyak opsi, dan crate Rust yang ada hanya mengenal sedikit opsi. Perintah uji milik paket Postman (Apache-2.0) tetap dipakai sebagai data uji.

| Opsi | Hasil |
|---|---|
| Method, header, `-d`, `--data-raw`, `--data-urlencode`, `-G`, `-u`, `-b`, `-I` | Dipetakan ke request |
| `-k`, `-L`, versi HTTP dan TLS | Dipetakan ke pengaturan request bila ada padanannya |
| `-m` (`--max-time`) | Dilaporkan sebagai tidak dipakai, karena format collection tidak punya tempat untuk batas waktu per request |
| `--json`, `-e`, `--oauth2-bearer` | Dipetakan ke body dan header |
| `-F` dengan file | Baris form-data dengan `src` |
| `-d @file` | Body file; pengguna diminta memilih file |
| `-x`, `--cert`, `--cacert`, dan opsi lain | Dilaporkan sebagai tidak dipakai, tidak dibuang diam-diam |

Kutipan gaya bash, `$'...'`, dan "Copy as cURL (cmd)" dari Chrome didukung. Perintah aslinya tidak disalin ke `description`, karena bisa memuat token.

## 11. Code snippet

`postman-code-generators` 2.1.1 (Apache-2.0) dibundel saat aplikasi dibangun dan dijalankan di `script-host` mode alat, terpisah dari script pengguna. Ia menerima salinan objek request, karena generator cURL mengubah objek yang diterimanya. Variabel diisi lebih dulu. Nilai secret disamarkan sampai pengguna menyalakan "Show secret values". Rahasia di bawah empat karakter tidak dicari di dalam teks, karena akan ikut menutupi teks biasa; body diisi ulang tanpa rahasia itu. Copy menyalin persis yang terlihat. Generator `postman-cli` disembunyikan.

## 12. Folder YAML v3 (Fase 2)

Format resmi Postman v3 punya skema publik. Tiga hal sudah memengaruhi rancangan sekarang:

1. Semua objek v3 tertutup, sehingga data milik aplikasi disimpan di berkas terpisah, tidak di dalam YAML Postman.
2. Konversi v2.1 ke v3 menghilangkan data. Sebelum mengonversi, aplikasi menampilkan daftar yang hilang dan menyimpan berkas asalnya.
3. Nilai lokal tetap di database, tidak pernah di folder yang masuk Git.

Yang tidak punya tempat di v3 antara lain: variabel folder dan request, `type` variabel, event nonaktif, `script.src`, proxy dan sertifikat per request, `disableBodyPruning`, isi body yang tidak aktif, serta waktu dan cookie pada example. Event nonaktif tidak boleh berubah menjadi script yang aktif.

## 13. Pengaturan awal

| Kunci | Nilai awal |
|---|---|
| `request.timeoutMs` | 0 (tanpa batas) |
| `request.maxResponseMb` | 50 |
| `request.httpVersion` | `auto` |
| `request.verifySsl` | hidup |
| `request.followRedirects`, `request.maxRedirects` | hidup, 10 |
| `request.encodeUrl` | hidup |
| `request.useCookieJar` | hidup |
| `request.allowOldTls`, `request.allowUnsafeRenegotiation` | mati |
| `network.proxy.mode` | ikut sistem; pilihan lain: manual, tanpa proxy |
| `network.proxy.url`, `.bypass`, `.useEnvironment`, `.username`, `.password` | kosong; password disimpan sebagai `{"$secret": "<id>"}` |
| `network.extraCaPath` | kosong |
| `script.timeoutMs`, `script.memoryMb` | 10.000 dan 512 |
| `history.saveResponses` | mati |
| `history.maxEntries` | 5.000, dihitung dari semua workspace bersama (asumsi, menunggu konfirmasi) |
| `ui.theme` | ikut sistem |
| `ui.responsePosition` | bawah |
| `ui.layout` | lihat di bawah tabel |
| `ui.activeWorkspaceId` | workspace pertama; berganti setiap kali pengguna berpindah |
| `ui.snippet` | `{}`; berisi `language` dan `options` dari panel Code |
| `ui.shortcuts` | `{}`; satu isian untuk tiap perintah yang pintasannya diubah, misalnya `{"view.search": "cmd+shift+k", "tab.new": null}`. `null` berarti tanpa pintasan. Nama perintah yang tidak dikenal dibiarkan |
| `files.workingDirectory` | `<data aplikasi>/files`, folder khusus yang awalnya kosong |

`ui.layout` adalah satu objek JSON. Nilai awalnya:

```json
{
  "sidebar": { "view": "items", "open": true, "width": 264 },
  "right":   { "view": null, "open": false, "width": 300 },
  "console": { "open": false, "height": 240 },
  "split":   { "bottom": 0.60, "right": 0.50 },
  "window":  { "width": 1280, "height": 800 }
}
```

`sidebar.view` berisi `items`, `environments`, atau `history`. `right.view` berisi `code`, `variables`, atau `info`. `window` memuat ukuran jendela di luar layar penuh, karena pembukaan berikutnya selalu berupa jendela biasa. Saat dibaca, ukuran dibatasi menurut [spesifikasi UI bagian 2](ui-spec.md) tanpa mengubah nilai yang tersimpan. Pilihan yang belum tersedia di versi itu dianggap `items` atau tertutup. Bila respons terpaksa tampil di bawah karena ruangnya sempit, `ui.responsePosition` tidak ikut diubah.

Aturan penyimpanan sejak M1: hanya nilai yang berbeda dari nilai awal yang ditulis ke tabel `setting`. Kunci yang tidak dikenal dan nilai yang tidak terbaca dibiarkan apa adanya. Field yang tidak dikenal di dalam `ui.layout` tidak dipertahankan.

Angka yang diketik di Settings disimpan setelah selesai diketik (`Enter`, atau fokus pindah), bukan per huruf.

Tabel `setting` juga memuat empat kunci internal yang bukan pengaturan pengguna: `session.restoreAttempts` (penghitung untuk pemulihan tab, [arsitektur bagian 13](architecture.md)), `session.sidebarExpanded` (baris sidebar yang terbuka), serta `secrets.documentsSealed` dan `secrets.sealedPlaces` (bagian 5).

Catatan dari uji teknis, asumsi yang menunggu konfirmasi: nilai 512 untuk `script.memoryMb` berlaku untuk body respons sampai 20 MB. Di atas itu batasnya nilai yang lebih besar antara `script.memoryMb` dan 1.024 MB ([arsitektur bagian 7.2](architecture.md)).

Pengaturan per request disimpan di `protocolProfileBehavior`, sehingga ikut terekspor. Folder dan collection dari berkas impor bisa memilikinya juga. Urutan yang menang: request, folder terdekat, collection, lalu pengaturan aplikasi. UI selalu menunjukkan dari mana nilai yang berlaku berasal.

| Opsi di UI | Kunci di `protocolProfileBehavior` |
|---|---|
| Verifikasi SSL | `strictSSL` |
| Ikuti redirect, batas redirect | `followRedirects`, `maxRedirects` |
| Versi HTTP | `protocolVersion` |
| Encode URL otomatis | `disableUrlEncoding` (terbalik) |
| Cookie jar | `disableCookies` (terbalik) |
| Kirim body pada GET, HEAD, COPY, PURGE, UNLOCK | `disableBodyPruning`; tidak punya pengaturan aplikasi, awalnya mati |
| Header otomatis yang dimatikan | `disabledSystemHeaders` |
| Dua setelan untuk server lama | `allowOldTls`, `allowUnsafeRenegotiation`. Kunci ini buatan kita; Postman mengabaikannya (asumsi, menunggu konfirmasi) |

## 14. Pemeliharaan

- **Satu aplikasi per folder data.** Semua pembersihan di bawah baru berjalan setelah kunci folder data diperoleh ([arsitektur bagian 5.1](architecture.md)). Folder sementara untuk body respons dibuat terpisah untuk tiap folder data.
- **Draf** ditulis 500 milidetik setelah ketikan terakhir, atau 1 detik setelah perubahan pertama yang belum tersimpan, mana yang lebih dulu (NFR-04). Database memakai mode WAL dengan `synchronous=FULL` dan `fullfsync=1`, supaya draf yang sudah ditulis bertahan bila listrik padam. Biayanya terukur 3 sampai 4,6 ms per penulisan draf (nilai tengah), dan paling lama 45 ms. Terukur di U5: proses dimatikan paksa 1.800 kali saat menulis draf, ditambah 440 kali saat ukur ulang, tanpa kerusakan database; ketikan yang hilang paling lama 1.012 ms. Mati listrik yang sebenarnya belum pernah diuji.
- **Isi folder data:** `data.db` (database; nama berkasnya tidak memuat nama aplikasi), `app.lock`, `app.sock`, `keys.json` (baru ada sejak M2), `bodies/` (body respons yang disimpan riwayat, satu berkas per body), `backups/`, dan `files/`. Folder itu berizin `0700`. Lokasi bawaannya di macOS adalah `~/Library/Application Support/app.repost.desktop`, dan `app.repost.desktop.dev` untuk build pengembangan. Nama `data.db` adalah asumsi yang menunggu konfirmasi.
- **Item yang dihapus.** Hanya item yang dihapus langsung yang diberi `deleted_at`. Sebuah item dianggap terhapus bila ia atau salah satu induknya terhapus, sehingga Undo pada folder tidak menghidupkan request yang sudah dihapus sebelumnya. Bila induknya terhapus atau tidak ada saat dipulihkan, item masuk ke akar collection, dan tanda `untrusted` dari induk lamanya ikut ditulis ke item itu. Menghapus environment aktif mengosongkan `active_environment_id`.
- **Pembersihan permanen** setelah 30 hari baru dinyalakan bersama layar Trash di Fase 2. Di Fase 1 tidak ada yang dibuang.
- **Riwayat** di atas `history.maxEntries` dihapus dari yang paling lama. Setiap kali riwayat berkurang, dengan cara apa pun, baris `response_body` yang tidak dirujuk lagi dihapus bersama filenya. Pemeriksaan yang sama berjalan saat aplikasi dibuka, termasuk untuk file tanpa baris.
- **Baris `secret`** dihapus saat aplikasi dibuka bila tidak dirujuk kolom `*_secret_id` mana pun (di `variable`, `cookie`, `client_certificate`, dan `oauth_token`) maupun penanda `$secret`. Penanda dicari di semua `doc`, `history.response`, `oauth_token.config`, dan `setting`, termasuk item terhapus dan draf. Pembersihan saat aplikasi dibuka juga membuang baris `variable` yang bertanda `removed`; sesudah itu penghapusannya tidak bisa di-Undo lagi.
- **`PRAGMA secure_delete = ON`** pada setiap koneksi, lalu `wal_checkpoint(TRUNCATE)` setelah impor dan setelah variabel ditandai secret. Tanpa itu, teks lama masih terbaca di ruang kosong file database. Penghapusan permanen juga membersihkan indeks pencarian dan memotong WAL (bagian 3).
- **Migrasi** memakai `PRAGMA user_version`. Sebelum migrasi, database disalin dengan API cadangan SQLite, bukan dengan menyalin berkasnya, karena mode WAL. Kuncinya tetap di keychain. Tiga salinan terakhir disimpan. Salinan lama bisa memuat nilai yang baru belakangan ditandai secret. Terukur: proses dimatikan paksa di tengah migrasi 40 kali di U5 dan 300 kali di M1. Hasilnya selalu versi lama atau versi baru, tidak pernah di antaranya, dan pembukaan berikutnya selalu berhasil.
- **Versi lebih baru:** database dari versi aplikasi yang lebih baru tidak dibuka, supaya tidak rusak.

## 15. Berkas contoh untuk uji

Diambil dari repositori publik Postman berlisensi Apache-2.0 (`schemas` dan `newman`), ditambah buatan sendiri untuk kasus berikut:

- Field asing di setiap tingkat, `auth: null`, `request` berupa teks, `exec` berupa satu teks.
- Folder dan request tanpa `name`, variabel tanpa `key`, objek `url` yang hanya punya `raw`.
- Berkas v2.0, termasuk auth di dalam example.
- `1E5`, `1.0`, `-0`, angka 25 digit, kunci ganda, kunci berupa angka, setengah pasangan emoji (`"\ud800"`), dan kedalaman di atas 128.
- Variabel yang berlipat ganda: `a` berisi sepuluh `{{b}}`, `b` berisi sepuluh `{{c}}`, dan seterusnya.
- `formdata` dengan `src` kosong, `null`, dan `[]`.
- Auth `jwt` dan `asap`, serta jenis auth yang tidak dikenal.
- Variabel ganda, nonaktif, dan bertipe boolean dengan isi teks `"false"`.
- Collection tiga tingkat dengan script di semua tingkat.
- Collection 2.000 request untuk NFR-03.

## 16. Sumber utama

- [Skema collection v2.1.0 dan v3.0.0](https://github.com/postmanlabs/schemas) (Apache-2.0)
- [SDK postman-collection 5.3.1](https://github.com/postmanlabs/postman-collection/tree/v5.3.1), termasuk [aturan substitusi](https://github.com/postmanlabs/postman-collection/blob/v5.3.1/lib/superstring/index.js)
- [Perbedaan format dan perilaku aplikasi Postman](https://github.com/postmanlabs/collection-format-docs)
- [Pewarisan script dari folder induk](https://github.com/postmanlabs/postman-collection/blob/v5.3.1/lib/collection/event-list.js)
