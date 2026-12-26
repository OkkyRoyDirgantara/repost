# Spesifikasi UI

Status: disetujui untuk dikerjakan · 24 Desember 2026 · Direvisi untuk Rust + iced · Diperbarui dengan hasil uji teknis, 25 Desember 2026

Dokumen terkait: [PRD](prd.md) · [Arsitektur](architecture.md) · [Model data](data-model.md) · [Roadmap](roadmap.md)

## 1. Acuan dan batasan

Acuan kita adalah Postman v12 (Maret 2026 dan sesudahnya), hanya dari dokumentasi dan gambar publiknya. Yang ditiru: urutan kontrol, isi tiap area, dan perilaku. Yang dibuat sendiri: ikon, warna, font, ilustrasi, dan semua teks bantuan.

**Tampilannya mengikuti kandidat C**, yang Anda pilih pada 24 Desember 2026 (K-13). Empat hal sengaja berbeda dari Postman v12 **[K]**: pilihan Items, Env, dan History ada di rail kiri; tiap area berupa panel terpisah di atas warna dasar; tombol utama berwarna netral; dan "Save as example" pindah ke menu `…` bila ruangnya sempit. Gambar semua layarnya ada di [kanvas desain](https://claude.ai/artifact/QgTErrtsQHqEcbcAGGTAfp), halaman "Pilihan: C". Bila gambar dan dokumen ini berbeda, dokumen ini yang berlaku.

Tanda dalam dokumen ini:

- **[P]** terlihat di dokumentasi atau gambar resmi Postman v12.
- **[K]** pilihan kita sendiri, karena sumbernya tidak ada, bertentangan, atau perilaku Postman dikeluhkan pengguna.

Ukuran piksel berasal dari gambar kandidat C, bukan angka resmi Postman.

Pindah ke iced tidak mengubah susunan layar. Yang berubah karenanya: Preview HTML dan Visualize memakai jendela sendiri (bagian 7.2), penanda variabel yang tidak ditemukan (6.4), respons yang terlalu besar (7.1), dan aksesibilitas (13).

## 2. Kerangka jendela

```text
(● ● ●)  ‹ ›  Home            [ Search              ⌘K ]                   ⚙   header 48
┌───────┐ ╭──────────────╮ ╭────────────╮
│   ▤   │ │ [Filter] + … │ │ GET User ● │ POST Login  + ⌄    Staging ▾ {}  ‹›  tab bar 34
│ Items │ │              │ ╰────────────╯                                 {}
└───────┘ │ Collections +│ ╭────────────────────────────────────────────╮ ⓘ
    ◈     │ ▾ API        │ │ API / Users / Get user              Save ▾ │      breadcrumb 44
   Env    │   ▾ Users    │ │ [GET ▾│ {{baseUrl}}/users/:id  ] [Send ▾]  │      URL 40
          │     GET Get… │ │ Docs (Params) Auth Headers Body …  Cookies │      tab request 40
    ◷     │     POST Ad… │ │ isi tab                                    │
 History  │              │ ╰────────────────────────────────────────────╯
          │              │            celah 8 px, bisa digeser
          │              │ ╭────────────────────────────────────────────╮
          │              │ │ (Body) Cookies Headers  200 OK  143 ms   … │      tab respons 40
          │              │ │ JSON ▾  Preview  Visualize          ⤶ ⌕ ⧉  │      baris format 32
          ╰──────────────╯ ╰────────────────────────────────────────────╯
Console                                        Globals  Tools ▾   ◧ ⬓ ◨        footer 30
```

| Area | Lebar atau tinggi awal | Batas |
|---|---|---|
| Rail kiri | 64 px | Tetap, selalu tampil |
| Sidebar | 264 px | 220–480 px, bisa ditutup |
| Panel kanan | 300 px | 280–560 px, awalnya tertutup; strip ikon 40 px selalu tampil |
| Area kerja | sisa lebar | Minimal 480 px |
| Request : respons, atas-bawah | 60 : 40, dihitung dari tinggi panel seluruhnya | Request minimal 200 px, respons minimal 120 px |
| Request : respons, samping | 50 : 50 | Lebar masing-masing minimal 320 px; di bawah itu tampil atas-bawah, dan pilihan pengguna tetap disimpan |
| Console | 240 px | Minimal 120 px, maksimal tinggi jendela dikurangi 456 px; awalnya tertutup |
| Jendela | 1280 × 800 | Minimal 960 × 600 |

**Panel dan celah.** Header, tab bar, rail, strip, dan footer langsung berada di atas warna dasar, tanpa garis pembatas. Sidebar, request, respons, panel kanan, dan Console adalah panel dengan radius 10 px, tanpa garis tepi dan bayangan. Jarak antarpanel, jarak ke tepi kiri dan kanan jendela, dan jarak di bawah tab bar 8 px. Sidebar dan panel kanan yang mendorong mulai tepat di bawah header. Tidak ada celah di atas footer.

**Menggeser pembagi.** Yang digeser adalah celah 8 px itu sendiri: antara sidebar dan area kerja, request dan respons, area kerja dan panel kanan, serta di atas Console. Saat kursor di atasnya, bentuk kursor berubah dan muncul pegangan 36 × 4 px berwarna `border-control` di tengah celah; saat digeser warnanya `link`. Klik dua kali mengembalikan ukuran awal. Rail dan strip tidak bisa digeser.

**Batas saat menggeser.** Selama panel kanan mendorong, sidebar dan panel kanan tidak bisa ditarik sampai area kerja kurang dari 480 px. Saat jendela dikecilkan, hanya sidebar yang ikut menyempit, dan lebarnya dihitung seolah panel kanan tertutup. Panel kanan tidak disempitkan, tetapi berganti menutupi. Selama menutupi, lebarnya paling besar area kerja dikurangi 8 px. Ukuran yang tersimpan tidak berubah.

**Lebar area kerja** dengan sidebar terbuka dan panel kanan tertutup: 552 px di jendela 960, 872 px di 1280, dan 1.032 px di 1440. Menutup sidebar menambah 272 px.

**Panel kanan yang tidak muat.** Bila panel kanan akan membuat area kerja lebih sempit dari 480 px, panel itu menutupi area kerja dan tidak mendorongnya. Dengan ukuran awal, ini terjadi di jendela yang lebih sempit dari 1.196 px. Panel yang menutupi mulai di bawah tab bar, supaya pemilih environment tetap terlihat, dan diberi celah 8 px berwarna dasar di tepi kirinya. Panel yang mendorong memakai tinggi penuh, mulai tepat di bawah header. Pilihan mendorong atau menutupi diambil di dalam tata letak, dari lebar jendela yang sebenarnya, supaya tidak ada bingkai dengan tata letak lama saat lebar jendela melewati 1.196 px. Keduanya sudah dibuat di M1 dan diuji tanpa jendela; di jendela nyata belum dilihat orang.

**Baris yang tidak muat.** Lebarnya diukur saat aplikasi berjalan, bukan ditulis sebagai angka tetap.

- **Tab request [K]:** yang tidak muat pindah ke menu `…` di ujung kanan, dimulai dari Cookies, lalu tab paling kanan. Tab yang aktif selalu terlihat. Bila tab yang tersembunyi punya isi, `…` diberi titik.
- **Jenis body:** keenam pilihan berjajar. Bila tidak muat di samping bahasa dan Beautify, pilihannya menjadi satu dropdown.
- **Baris respons:** "Save as example" lebih dulu pindah ke menu `…`. Setelah itu tab respons menjadi satu dropdown **[P]**, lalu ikon jaringan dan ukuran pindah ke `…`, dan terakhir status hanya menampilkan angkanya. Status dan waktu selalu terlihat. Di menu `…`, pilihannya bernama "Size: 1.1 KB" dan "Network", dan rinciannya (bagian 7) muncul saat kursor atau fokus ada di pilihan itu.

**Jendela di macOS.** Header sekaligus menjadi bilah judul: tombol jendela bawaan berada di kiri, dan isi header dimulai 80 px dari tepi kiri. Dalam layar penuh jaraknya kembali 12 px. Tombol jendela berada di antara 12 px dan 72 px dari tepi kiri, di tengah tinggi header 48 px. Posisinya dipasang lagi setelah jendela diubah ukurannya, masuk atau keluar layar penuh, dan berganti tema. Bagian header yang kosong bisa dipakai menyeret jendela. Klik dua kali di sana mengikuti setelan macOS untuk bilah judul: memperbesar, mengecilkan, atau tidak berbuat apa-apa.

Jalur yang dijaga macOS untuk menyeret adalah 32 px teratas jendela, bukan 40 px seperti perkiraan awal. Dengan perbaikan dari U2, tombol di header menerima klik di jalur itu. Aturan lama tetap dipakai sampai uji dengan tangan selesai: di jalur itu tidak ada yang bisa digeser atau dipilih teksnya, dan dialog serta command palette mulai paling atas 48 px dari tepi jendela. Dua hal belum pernah dilihat orang: jendela benar-benar bergeser saat diseret, dan menyeret sebuah kontrol tidak ikut menggeser jendela. Bila gagal, bilah judul bawaan tampil di atas header, seperti di Windows dan Linux.

Aplikasi memakai satu jendela utama. Dialog dan Settings tampil di dalamnya. Satu-satunya jendela lain adalah jendela HTML di bagian 7.2.

**Posisi respons** (FR-RES-08) dipilih lewat "Response position: Bottom / Right" di menu `…` respons, command palette, dan Settings. Untuk Right ada tiga panel: breadcrumb dan URL selebar area kerja di atas, lalu tab request di kiri dan respons di kanan. Status, waktu, ukuran, ikon jaringan, dan "Save as example" menempati baris sendiri di bawah tab respons. Menu `…` tetap di ujung kanan baris tab. Kedua baris menyempit sendiri-sendiri: tab menjadi dropdown bila barisnya tidak muat, dan baris status memakai urutan di atas tanpa langkah dropdown.

## 3. Header

Tinggi 48 px. Dari kiri **[P]**: Back, Forward, Home, Workspace, Search di tengah (420 × 32 px; menyempit sampai 240 px di jendela kecil), Settings di kanan. People, Invite, Notifications, dan avatar tidak ada, karena aplikasi ini tanpa akun.

- **Search** adalah tombol yang membuka dialog pencarian request, collection, folder, dan environment. Mengetik `>` mengubahnya menjadi command palette **[P]**.
  - Tanpa `>`, yang tampil hanya item: "Recent" lalu "Items". Perintah baru tampil setelah `>`.
  - Selama kolomnya kosong dan belum ada item yang pernah dibuka, tertulis "Type to find a request, a folder or a collection."
  - Klik di luar kotaknya menutup palette. Settings dan dialog pertanyaan tidak tertutup oleh klik di luarnya (asumsi, menunggu konfirmasi).
- **Home** menampilkan halaman yang sama dengan area kerja tanpa tab: item yang baru dibuka (dari daftar tab yang pernah dibuka) serta tombol membuat dan mengimpor. Tab yang terbuka tidak ditutup.
- **Back dan Forward** berpindah di antara tab yang terakhir aktif.
- **Workspace** menampilkan nama workspace yang sedang terbuka, paling lebar 180 px. Menunya: daftar workspace dengan centang di yang terbuka, New workspace, Rename, Delete. Rename dan Delete berlaku untuk workspace yang sedang terbuka. Delete mati bila hanya ada satu workspace.
  - Tiap workspace punya collection, environment, globals, riwayat, cookie, token OAuth, dan tab sendiri. Tab dan isi yang belum disimpan muncul lagi saat workspace itu dibuka lagi. Pengaturan aplikasi dan tata letak jendela berlaku untuk semuanya.
  - Berpindah mengosongkan Console, toast, dan respons yang tampil. Respons yang tersimpan tetap ada di History.
  - Workspace baru langsung dibuka dan masih kosong.

## 4. Sidebar kiri

**Rail** berisi tiga tombol **[K]**, masing-masing 64 × 52 px dengan ikon di atas label:

| Tombol | Isi sidebar |
|---|---|
| Items | Collections |
| Env | Daftar environment. Tooltip dan nama aksesibelnya "Environments" |
| History | Request yang pernah dikirim |

- Memilih tombol hanya mengganti isi sidebar. Tab yang aktif dan environment yang dipakai tidak berubah.
- Mengklik tombol yang sedang aktif menutup sidebar. Mengklik tombol mana pun saat sidebar tertutup membukanya lagi. Selama tertutup, tidak ada tombol yang tampak aktif.
- Tiap tampilan mengingat posisi gulir dan teks filternya sendiri.
- Hanya tombol yang isinya sudah ada yang ditampilkan. Tahapnya ada di [roadmap bagian 3](roadmap.md), di baris FR-APP-01.
- Local Files (Fase 2) akan menjadi tombol keempat dengan label "Files". Sampai saat itu tidak ditampilkan.

**Sidebar.** Di atas ada kolom filter dan menu `…`. Filter hanya menyaring tampilan yang sedang terbuka, dan mencocokkan nama saja. Melipat atau membuka baris selama filter terisi tidak mengubah keadaan pohon yang tersimpan. Bila baris yang diminta lewat "Reveal in sidebar" atau lewat tabnya tersembunyi oleh filter, filter itu dikosongkan. Menu `…` di Items berisi "Expand all" dan "Collapse all", yang mati selama belum ada collection. Menu `…` di Env berisi "New environment" dan "Globals". Items dan Env juga punya tombol `+`. Di bawahnya ada judul daftar dengan `+` untuk langsung membuat collection atau environment baru.

| Baris | Isi dari kiri | Saat kursor di atasnya |
|---|---|---|
| Collection | Panah, nama | `+` tambah request, menu |
| Folder | Panah, ikon folder, nama | `+`, menu |
| Request | Chip method, nama; panah bila punya example | Menu |
| Example | Ikon, nama, kode status | Menu |
| Environment | Warna, nama, tanda centang dan tulisan "Active" bila aktif | Set active, menu |
| History | Chip method, path dari URL. Tooltip berisi URL lengkap dan jam pengiriman, karena host tidak terlihat di baris | Menu |

Baris yang dipilih diberi latar dengan radius 8 px, berjarak 6 px dari tepi panel. Tiap tingkat menjorok 16 px.

**Chip method** di sidebar selebar 52 px. DELETE disingkat DEL dan OPTIONS disingkat OPT. Nama lain ditampilkan utuh sampai 5 huruf, dan yang lebih panjang dipotong menjadi 5 huruf. Singkatan ini hanya untuk tampilan: tooltip, filter, pencarian, dan kotak URL selalu memakai nama lengkap.

Perilaku:

- Klik membuka tab preview. Klik dua kali membuka tab tetap. Baris yang bisa diseret bereaksi saat tombol mouse dilepas, bukan saat ditekan: memilih, membuka, dan melipat (asumsi, menunggu konfirmasi).
- Keyboard: panah atas/bawah berpindah, kanan/kiri membuka dan melipat, `Space` membuka tab preview dan fokus tetap di daftar (asumsi, menunggu konfirmasi), `⇧F10` membuka menu baris. Untuk membuka tab tetap dengan keyboard, pakai "Open in new tab" di menu baris request, atau "Keep open" di menu tab untuk halaman collection dan folder.
- Seret untuk memindah. Garis 2 px menunjukkan posisi jatuh, dimulai dari tingkat tujuannya, dan folder terbuka sendiri setelah 600 ms. Bila kursor keluar dari daftar, sasaran jatuhnya hilang.
- `Enter` mengganti nama, `Delete` (atau `Backspace` di macOS) menghapus **[P]**. Menghapus collection yang berisi request meminta konfirmasi dengan jumlah isinya.
- Nama yang sedang diketik tetap dipakai bila fokus pindah ke tempat lain, misalnya karena klik, `Tab`, atau `F6`. Hanya `Escape` yang membatalkannya.
- Saat aplikasi dibuka, pohon kembali seperti saat ditinggalkan, juga bila baris tab yang aktif sedang terlipat. Yang dipilih lalu baris yang menyembunyikannya (asumsi, menunggu konfirmasi). Berpindah ke tab lain tetap membuka jalan ke barisnya.
- Setelah menghapus muncul toast dengan Undo selama 10 detik. Sesudahnya tersedia perintah "Restore last deleted" di palette, sampai layar Trash ada. Tab request yang dihapus tetap terbuka sebagai request yang belum disimpan, dan Undo menyambungkannya lagi. Tab collection, folder, environment, dan example ditutup; Undo membukanya lagi beserta draf yang belum disimpan.
- Bila fokus tidak di kolom teks, `⌘Z` membatalkan penghapusan yang terakhir (asumsi, menunggu konfirmasi).
- Bila folder asalnya sudah tidak ada, Undo menaruh item di tingkat teratas collection-nya, dengan toast "Restored at the top of its collection, because its folder is deleted". Bila collection-nya yang dihapus, toast berbunyi "Restore its collection first, then try again".
- Mengklik request tidak membuka daftar example-nya **[K]**. `Shift`+klik panah melipat semua turunan **[K]**.
- Ikon perisai tampil di ujung kanan baris yang bertanda belum dipercaya: collection, atau folder dan request yang punya tanda sendiri. Isi di dalamnya tidak diberi ikon lagi, walau script-nya juga tidak berjalan. Mengekliknya membuka dialog Trust untuk collection atau folder teratas yang belum dipercaya di jalurnya, atau untuk item itu sendiri bila hanya ia yang bertanda.

| Menu baris | Isi |
|---|---|
| Collection | Add request, Add folder, Rename, Duplicate, Move up, Move down, Export, Review scripts, Turn scripts off (bila dipercaya), Delete |
| Folder | Add request, Add folder, Rename, Duplicate, Move up, Move down, Move to, Delete |
| Request | Open in new tab, Rename, Duplicate, Move up, Move down, Move to, Delete |
| Example | Rename, Duplicate, Delete |
| Environment | Set active, Open in new tab, Rename, Duplicate, Export, Delete |

Menu `+` berupa popover dengan kolom cari **[P]**: HTTP Request, Collection, Environment, Import.

**History** dikelompokkan per hari: Today, Yesterday, lalu tanggal **[K]**. Klik membuka request di tab baru, dengan breadcrumb "History / *nama*" sampai disimpan ke collection. Save dan Delete ada di menu baris. Clear all dan sakelar Save responses ada di menu `…` sidebar.

## 5. Tab area kerja

Tab yang aktif berupa kotak berwarna panel dengan radius 8 px. Tab lain tidak punya latar, dan teksnya memakai `text-muted`.

| Keadaan | Tampilan | Aturan |
|---|---|---|
| Preview | Judul miring | Diganti oleh item berikutnya yang dibuka |
| Tetap | Judul tegak | Tab preview menjadi tetap setelah diedit, diklik dua kali, atau dikirim |
| Belum disimpan | Titik di kanan judul | Menutup tab memunculkan pertanyaan |
| Konflik | Ikon peringatan | Item yang sama sudah diubah di tab lain; saat menyimpan, pilih Overwrite atau Save as new |
| Mengirim | Garis kemajuan 2 px di tepi bawah tab, 8 px dari kedua sisinya | Tetap terlihat saat pindah tab |

- Isi tab request: chip method dan nama. Chip di tab memakai label pendek yang sama dengan sidebar (DEL, OPT, nama lain dipotong 5 huruf). Tanpa itu, di tab aktif selebar 140 px hanya tersisa satu huruf judul untuk PROPFIND (asumsi, menunggu konfirmasi). Tab collection, folder, environment, Globals, dan example memakai ikon jenisnya di tempat chip.
- Tombol tutup tampil di tab aktif, dan di tab lain saat kursor atau fokus ada di tab itu. Di tab yang belum disimpan, termasuk tab aktif, titik menempati tempat tombol tutup dan berganti menjadi tombol tutup saat kursor atau fokus ada di sana. Tempat tombol tutup termasuk lebar tab; selama tombol atau titik tidak tampil, tempat itu dipakai judul yang panjang. Tab yang konflik menampilkan ikon peringatan di sebelah titik.
- Lebar tab mengikuti isinya, paling lebar 220 px. Bila tidak muat, tab menyusut sampai 140 px, lalu deretannya bisa digulir. Tab yang aktif selalu digulir sampai terlihat.
- Klik kanan: Close, Close others, Close all, Duplicate, Reveal in sidebar. Tab preview juga punya "Keep open", yang menjadikannya tab tetap. Perintah terakhir membuka sidebar dan memilih Items atau Env sesuai jenis itemnya. Untuk Globals dan request yang belum disimpan, perintah itu tidak ditampilkan.
- Tombol `+` dan panah di sebelah kanan tab selalu terlihat. Panah itu membuka daftar tab terbuka dan 20 tab yang baru ditutup, dengan kolom cari. Tab tertutup yang masih punya draf selalu ikut di daftar itu.
- Panah di deretan tab berpindah tab, dan fokus tetap di deretan itu.
- Tiap tab mengingat posisi gulir dan kolom yang terakhir difokus. Tab yang tampil untuk pertama kali memfokus kolom URL (asumsi, menunggu konfirmasi). Request yang dibuat dari sidebar terbuka dengan nama yang siap diketik, dan `Enter` melanjutkan ke kolom URL.
- Menu dan popover di halaman sebuah tab tertutup saat tab itu ditinggalkan.
- Request baru yang masih kosong tidak diberi titik dan ditutup tanpa pertanyaan, juga bila teksnya sempat diketik lalu dihapus lagi. Request yang ada di trash dihitung belum disimpan di tabnya, kecuali bila kosong.
- Di paling kanan: pemilih environment dan ikon variabel. Ikon itu diberi tanda bila ada variabel yang tidak ditemukan **[P]**. Pemilih environment paling lebar 160 px dan tidak pernah disembunyikan, karena daftar environment tidak terlihat saat Items atau History terbuka. Tanpa pilihan, tulisannya "No environment". Bila area kerja kurang dari 560 px, ikon variabel disembunyikan dan tandanya pindah ke ikon Variables di strip kanan.

Pertanyaan saat menutup: judul "Save changes to *nama*?", tombol **Save**, **Don't save**, **Cancel**. Fokus awal di Save. "Close all" bertanya satu per satu untuk tiap tab yang belum disimpan. Selama bertanya, tab yang dimaksud selalu yang tampil.

Pertanyaan saat konflik: judul "Overwrite changes?", tombol **Overwrite**, **Save as new**, **Cancel**. Fokus awal di Cancel.

Menutup aplikasi (`⌘Q`, menu, Dock) **tidak** bertanya. Semua tab dan drafnya kembali saat aplikasi dibuka lagi (FR-APP-04) **[K]**. Pengecualiannya: selama pita "Changes can't be saved right now" tampil, Quit bertanya "Unsaved changes will be lost", dengan tombol "Quit anyway" dan Cancel (fokus awal).

## 6. Halaman request

### 6.1 Baris atas

1. **Breadcrumb.** Kiri: Collection / Folder / nama request (klik untuk mengganti nama). Bila tidak muat, folder di tengah lebih dulu diganti `…`; nama request selalu mendapat paling sedikit 120 px. Kanan: **Save** dengan menu berisi Save as **[P]**. Save memang satu baris di atas Send, bukan di sebelahnya. Request yang belum punya collection membuka dialog Save request; Cancel di sana kembali ke tab tanpa menutupnya.
2. **URL.** Satu kotak berisi method dan URL **[P]**, lalu **Send** dengan menu berisi "Send and download" **[K]**: pengiriman biasa yang hasilnya ditulis ke file (FR-RES-06). Tempat filenya ditanyakan setelah respons datang, dan toast "Response saved" menandai selesai. Bila batas ukuran terlampaui, sisanya langsung dilanjutkan ke file yang sama. Respons tanpa isi, seperti 204, tidak menanyakan apa pun. Selama mengirim, Send berganti menjadi Cancel dengan lebar yang sama dan tampilan tombol biasa, sehingga tidak ada yang bergeser.
3. **Tab request**, dengan tautan **Cookies** di ujung kanan.

Method kustom ditambahkan dengan mengetik nama baru di dropdown. Namanya ditulis dengan huruf besar dan diberi keterangan "Custom method". Teks yang tidak bisa menjadi method menampilkan "Not a valid method name".

Saran URL dari riwayat dan collection muncul saat mengetik, paling banyak 8, dengan nama request-nya atau kata "History" di kanan. Saran memakai URL yang belum diisi variabel, dan satu Undo mengembalikan teks sebelumnya (FR-REQ-09) **[K]**. Tidak ada saran yang terpilih dengan sendirinya: `Enter` tetap mengirim teks yang diketik, sampai sebuah saran ditandai dengan tombol panah. Klik memakai saran itu, `Esc` menutup daftarnya. Yang diganti hanya URL dan parameternya, bukan method. Setelah `{{` yang muncul adalah nama variabel (bagian 6.4). Menempel perintah cURL ke kolom URL mengganti seluruh request **[P]**, juga bila kolomnya sudah berisi. Satu Undo mengembalikan request sebelumnya (asumsi, menunggu konfirmasi).

### 6.2 Tab request

Urutannya **[P]**: **Docs · Params · Authorization · Headers · Body · Scripts · Settings**.

Tab yang aktif berbentuk pil dengan latar `selection`. Titik menandai tab yang punya isi. Headers menampilkan jumlah, termasuk header otomatis. Tab yang terbuka pertama kali adalah Params **[K]**.

| Tab | Isi |
|---|---|
| Docs | Deskripsi Markdown. Yang sudah berisi terbuka dalam mode baca dengan tautan "Edit"; yang kosong langsung berupa editor. Dari editor, "Preview" kembali ke mode baca. HTML tampil sebagai teks, gambar tampil sebagai tautan "Image: …" dan tidak dimuat, dan hanya alamat `http` dan `https` yang bisa diklik |
| Params | Tabel Query Params. Tabel Path Variables muncul bila URL memuat `:nama` |
| Authorization | Dropdown jenis di kiri, form di kanan; bila form-nya mendapat kurang dari 380 px, ia turun ke bawah dropdown. Bila Inherit: "Using *Bearer Token* from *API*", dengan tautan ke induknya. Isi form tiap jenis ada di bagian 9.1 |
| Headers | Tabel. Sakelar "Hide auto-generated headers" / "N hidden" |
| Body | Pilihan none, form-data, x-www-form-urlencoded, raw, binary, GraphQL. Untuk raw: dropdown bahasa dan Beautify. Isi di atas 10 MB hanya bisa dilihat, dengan pilihan mengganti isinya dari file. Untuk GET, HEAD, COPY, PURGE, dan UNLOCK, mengisi body di aplikasi atau mengganti method setelah body diisi otomatis menyalakan "Send body with this method". Setiap request yang body-nya tidak akan terkirim menampilkan pita "This method sends no body" dengan tombol "Send body anyway" |
| Scripts | Pilihan vertikal di kiri: Pre-request dan Post-response. Editor di kanan, dengan menu "Script examples" di kanan atasnya. Script milik induk yang ikut berjalan disebut di atas editor: "From folder *X*" atau "From collection *Y*". Bila collection belum dipercaya, tampil pita "Scripts in this imported collection are off." dengan tombol Review scripts. Beberapa script sejenis di satu item impor digabung menjadi satu saat diubah (asumsi, menunggu konfirmasi) |
| Settings | Daftar opsi dari FR-REQ-08. Tiap opsi menampilkan nilai yang berlaku dan asalnya: "From app settings", "From folder *X*", atau "From collection *Y*". Opsi yang disetel di request diberi tanda, dan Reset mengembalikannya ke nilai warisan. Bila tempatnya lebih sempit dari 640 px, asal nilai pindah ke bawah nama opsi, supaya nama itu tidak terpotong. Dua opsi untuk server lama ada di paling bawah: "Allow TLS 1.0 and 1.1" dan "Allow servers without secure renegotiation" |

Untuk body GraphQL, area dibagi dua: Query dan Variables.

### 6.3 Tabel key-value

Satu komponen dipakai di Params, Headers, form-data, urlencoded, dan variabel.

- Kolom: centang (40 px), Key, Value, Description. Bila tabel lebih sempit dari 420 px, Description disembunyikan. Di atas tabel ada **Bulk Edit** dan pilihan kolom.
- Baris terakhir selalu kosong tanpa centang. Mengetik di sana membuat baris baru **[P]**.
- Saat kursor di atas baris: pegangan geser di kiri, hapus di kanan.
- `Tab` berpindah sel, `Enter` ke baris berikutnya, `⌘/Ctrl+⇧+Backspace` menghapus baris (bisa dibatalkan dengan satu Undo).
- **form-data:** pilihan Text/File di ujung sel Key. File yang tidak ditemukan diberi peringatan di selnya. File impor yang belum pernah dipilih pengguna menampilkan "Choose file".
- **Pengecualian.** Baris Path Variables mengikuti URL, jadi tabelnya tidak punya centang, baris kosong, tombol hapus, Bulk Edit, atau pilihan kolom. Tabel variabel tidak punya Bulk Edit, karena nilai secret akan terlihat, dan pilihan kolomnya ada di judul kolom Value.
- **Header otomatis** tampil di atas baris pengguna dengan latar `surface` dan teks `text-muted`. Yang bisa dimatikan punya centang. Yang berasal dari auth atau cookie terkunci dan punya tautan ke sumbernya **[P]**.
- **Bulk Edit:** satu baris `key:value`, dipisah di titik dua pertama. Baris nonaktif diawali `//` **[K]**. Di dalam key, titik dua ditulis `\:` dan awalan `//` ditulis `\//`. Baris baru ditulis `\n` dan garis miring terbalik `\\`. Baris File tampil terkunci di atas editor. Bila teks tidak berubah, data tidak ditulis ulang. Deskripsi baris yang key-nya tidak berubah tetap disimpan.
- **Tabel besar** (asumsi, menunggu konfirmasi): di atas kira-kira 1.000 baris, hanya baris yang terlihat yang digambar. Di U2, mengetik di tabel 1.000 baris yang digambar seluruhnya memakan p95 7,8 ms dengan puncak 34 ms; di tabel 100 baris p95 1,09 ms.
- **Nilai panjang** (asumsi, menunggu konfirmasi): nilai satu baris di atas 16 KiB tampil terpotong, yaitu 2 KiB pertama lalu tanda "... N KB more". Ini berlaku juga untuk nilai yang disamarkan. Isinya diubah lewat editor.

**Semua kolom teks satu baris.** Karakter pembalik arah teks (U+202A sampai U+202E dan U+2066 sampai U+2069) dan ganti baris digambar sebagai tanda pengganti yang terlihat, supaya sebuah nilai tidak bisa menyamarkan urutan bacanya. Teks yang sedang disusun IME digambar oleh kolom itu sendiri. Nama ditampilkan satu baris dan dipotong di 1.024 byte.

### 6.4 Variabel di kolom

| Keadaan | Tampilan |
|---|---|
| Ditemukan | Teks `link` dengan latar `link-soft` |
| Tidak ditemukan | Teks `danger` dengan latar `danger-soft` |
| Dinamis | Sama seperti ditemukan, dengan keterangan "new value on every send" |
| Referensi melingkar | Teks `warning` dengan latar `warning-soft`; popover menyebut rantainya, misalnya `a → b → a` |

Variabel path seperti `:id` memakai teks `link` tanpa latar. Bagian variabel yang ikut terpilih memakai latar `link` dan teks `panel`, karena latar variabel sama dengan latar teks yang dipilih. Di M2, sebelum pencarian variabel ada, semua variabel memakai teks `text` dengan latar `selection`.

Mengetik `{{` membuka autocomplete dengan nama, scope, dan nilai. Daftarnya tidak pernah menutupi baris yang sedang diketik atau header; di jendela yang rendah daftarnya memendek dan bisa digulir. Popover saat kursor di atas variabel, atau `⌥/Alt+Enter` saat kursor teks di dalamnya, menampilkan nilai yang bisa diedit dan scope asalnya. Bila tidak ditemukan, popover menawarkan membuat variabel di environment, collection, atau globals. Nilai secret disamarkan dengan tombol mata.

Klik kanan di kolom teks membuka menu Cut, Copy, Paste, dan Select all. Bila ada teks yang dipilih, menu itu juga memuat "Set as variable…": form di bawah teksnya dengan nama, nilai, tempat, dan centang "Secret". Setelah disimpan, teks yang dipilih berganti menjadi `{{nama}}`; satu Undo mengembalikannya. Form membuat variabel punya centang "Secret" yang sama. Request yang belum disimpan tidak punya collection, sehingga tempat yang ditawarkan hanya environment aktif dan globals.

Popover yang dibuka mouse tidak mengambil fokus dan tertutup saat mouse meninggalkan variabel dan kotaknya. Popover yang dibuka `⌥/Alt+Enter` langsung menaruh kursor di nilainya, dan `Escape` mengembalikan fokus ke kolom asal. Variabel di dalam nilai rahasia Authorization ikut dihitung; yang dibaca hanya namanya.

Semua ini juga berlaku di editor body (raw, GraphQL) dan Bulk Edit. Kotaknya menempel pada variabelnya, bukan pada tepi editor. Batasnya: "Set as variable…" mengganti teks yang dipilih dengan satu langkah Undo, dan nama hanya ditawarkan pada baris yang sedang diketik. Di editor Docs tidak ada yang ditawarkan, karena isinya tidak dikirim.

## 7. Respons

**Baris pertama.** Kiri: Body, Cookies (jumlah), Headers (jumlah), Test Results (lolos/total, atau 0 bila tidak ada test yang berjalan). Kanan: status, waktu, ukuran, ikon jaringan, Save as example, menu `…` (Save to file, Response position, Clear). Bila ruangnya sempit, Save as example menjadi pilihan pertama di menu `…` (bagian 2). Perintah itu selalu ada di command palette.

| Disorot | Isi popover |
|---|---|
| Status | Nama status dan penjelasan singkat |
| Waktu | Grafik batang tahap: Prepare, Socket, DNS, TCP, TLS, Waiting, Download, Process |
| Ukuran | Header dan body, untuk request dan respons; ukuran terkompresi dan asli |
| Jaringan | Versi HTTP, alamat lokal dan tujuan, protokol TLS, cipher, sertifikat |

**Baris kedua (Body).** Kiri: dropdown format, Preview, Visualize. Kanan: wrap, filter, cari, salin. Tidak ada lagi trio Pretty/Raw/Preview **[P]**. Untuk gambar, Preview tampil di panel ini. Untuk HTML, Preview dan Visualize membuka jendela sendiri (bagian 7.2).

- **Cari** terbuka di kanan atas isi: huruf besar/kecil, kata utuh, regex, jumlah hasil, maju, mundur. Jumlahnya ditulis "3 of 1,234", "100,000+" bila mencapai batas, "Searching", "No results", atau "Not valid" untuk regex yang salah. `Enter` atau panah bawah maju, `Shift`+`Enter` atau panah atas mundur, `Escape` menutup dan mengembalikan fokus ke isi. Di tampilan hex dan Base64 hanya ada pilihan huruf besar/kecil.
- Bila format yang dipilih tidak cocok dengan isinya, teks tampil apa adanya dengan satu baris di atasnya: "Shown as received: *sebab, baris, dan kolomnya*".
- **Filter** menerima JSONPath (FR-RES-05) dan hanya ada untuk format JSON, sampai 20 MB. Kolomnya terbuka di atas isi. Yang ditemukan tampil sebagai satu daftar JSON sesaat setelah pengguna berhenti mengetik, atau langsung dengan `Enter`, dengan jumlahnya di kanan ("2 results"). Titik di tombol menandai bahwa isi yang tampil hanya sebagian. Bagian yang salah digarisbawahi dengan alasannya di bawah kolom, dan hasil terakhir tetap tampil. Cari dan Copy bekerja pada hasil filter. Filter tetap dipakai untuk respons berikutnya di tab yang sama. `Escape` atau `✕` menutup filter dan menampilkan seluruh body lagi.
- **Test Results** bisa disaring: All, Passed, Skipped, Failed. Yang gagal tampil paling atas, 200 baris per halaman. Test yang dilewati tidak dihitung di angka lolos/total (asumsi, menunggu konfirmasi). Menjalankan ulang test tanpa mengirim request menyusul di Fase 2 (FR-SCR-07).
- **Menyalin.** Teks di Body bisa dipilih dengan mouse. Di tabel Headers dan Cookies serta di Test Results, teks tidak bisa dipilih sebagian; nilainya disalin lewat tombol di baris atau klik kanan.
- **SSE (FR-RES-10):** isi Body berganti menjadi daftar pesan, terbaru di atas. Tombol Cancel berlabel Stop.
  - Baris di atas daftar menampilkan status koneksi ("Connected", "Connection closed", "Connection closed by you", "Connection lost", atau "Paused") dan jumlah pesan.
  - Satu baris berisi jam diterima, nama kejadian ("message" bila tidak bernama), dan data. Mengklik baris, atau memilihnya dengan tombol panah, membuka isinya di bawah daftar beserta id, retry, dan jamnya. JSON dirapikan. `Escape` atau `✕` menutupnya.
  - Daftar menyimpan 10.000 pesan terbaru, paling banyak 20 MB. Yang lebih lama tetap ada di teks respons.
  - Setelah koneksi tertutup, tombol "Messages" menukar daftar dengan teks yang diterima. Respons SSE dari History juga dibuka sebagai daftar, tanpa jam.
  - Test baru berjalan setelah server menutup koneksi. Bila pengguna menekan Stop, test tidak berjalan dan Test Results menulis "Tests did not run: you closed the connection".

### 7.1 Keadaan panel respons

| Keadaan | Isi |
|---|---|
| Belum pernah dikirim | "Send a request to see the response here", dan pintasan Send |
| Mengirim | Waktu berjalan. Send berubah menjadi Cancel seketika |
| Dibatalkan | "Request cancelled" dan waktunya. Respons lama tidak kembali |
| SSE tanpa pesan | "Waiting for messages" selama tersambung, "No message arrived" sesudahnya |
| SSE dihentikan | Pesan yang sudah diterima tetap tampil, dengan status "Connection closed by you" di atas daftar |
| Dilewati script | "Request skipped by a pre-request script", nama script, tautan ke Console |
| Gagal terkirim | Judul "Could not send request", penyebab, saran, tautan ke Console. Galat proxy punya tombol "Proxy settings" dan galat sertifikat client punya tombol "Certificate settings", yang membuka halaman Settings itu |
| Sertifikat tidak valid | Seperti di atas, ditambah "Turn off SSL verification for this request" |
| Body terlalu besar | Status, header, dan bagian yang sudah diterima tampil, dengan pita "Showing the first 50 MB". Tombol "Load more" dan "Save full response" melanjutkan respons yang sama. Bila server sudah menutup koneksi, tombolnya menjadi "Send again with a higher limit" dan "Send again and save", dengan keterangan bahwa request dikirim lagi. Test Results menulis "Tests run after the full response is loaded", atau "Tests did not run: the response is incomplete" bila koneksi sudah tertutup, atau "Tests did not run: the response is too large for scripts". Selama body belum lengkap, menu `…` menampilkan "Save full response" sebagai ganti "Save to file", dan "Save as example" memberi tahu bahwa body-nya terpotong |
| Body kosong | "This response has no body" |
| Script tidak dijalankan | Pita di atas hasil: "Scripts in this imported collection are off. This request was sent without them.", tombol Review scripts |
| Script tidak tersedia | Pita "Scripts can't run on this system", penyebabnya, tautan ke Console. Muncul bila isolasi script belum tersedia atau gagal dibuktikan |
| Lampiran hilang | Pita dengan nama file yang tidak ikut terkirim |
| Script gagal | Test Results menampilkan galat dan nomor baris. Respons tetap tampil |

Gagal terkirim dan test yang gagal adalah dua hal berbeda dan tidak boleh memakai tampilan yang sama.

**Teks untuk batas script.** Teks di bawah berasal dari kode uji U1 dan dipakai di M5. Huruf besar dan susunannya dirapikan saat itu. *N* adalah angka batasnya ([arsitektur bagian 5.2](architecture.md)).

- Console: "*N* log entries dropped", bila log satu pengiriman melewati batas. Script tetap berjalan.
- Console: satu peringatan per metode locale per script, misalnya "Date.toLocaleString() has no locale support here, so its result can differ from Postman's".
- Test Results: "The script ran longer than the time limit in Settings and was stopped", "the script used too much memory", "sandbox not responding", atau "the script process ended".
- Test Results, bila batas per pengiriman terlampaui: "more than *N* test results in one script", "more than *N* requests in one script", "more than *N* variables changed in one script", "variable changes above *N* MB in one script", "more than *N* cookie or vault calls in one script", atau "more than *N* MB of results and requests in one script".
- Fitur yang tidak didukung: "pm.vault is not supported yet", "pm.execution.runRequest is not supported", dan "pm.datasets is not supported".

**Bentuk pita.** Pita di dalam panel tidak menyentuh tepi panel: jarak samping 12 px, radius 8 px, latar `warning-soft` atau `danger-soft`, dengan ikon di kiri dan tombol di kanan.

### 7.2 Jendela HTML

Preview HTML (FR-RES-11) dan Visualize (FR-SCR-06) terbuka di jendela terpisah **[K]**. Di Postman keduanya ada di dalam panel.

- Tombol "Preview" tampil bila respons berupa HTML menurut `Content-Type`. Tanpa header itu, isinya harus diawali `<!doctype html` atau `<html`. "Visualize" tampil bila script memanggil `pm.visualizer.set`, juga bila responsnya tanpa body. Keduanya punya tooltip "Opens in a separate window", dan berlatar `surface` selama jendelanya terbuka.
- Satu jendela per tab request, dengan judul "Preview: *nama request*" atau "Visualization: *nama request*". Menekan tombolnya lagi membawa jendela itu ke depan. Tombol yang lain mengganti isi jendela yang sama.
- Setelah request dikirim lagi, isi jendela ikut diperbarui dan jendelanya tetap di tempat. Bila respons baru tidak punya isi untuk jendela itu, halamannya diganti "The new response is not HTML." atau "The scripts of the new response made no visualization."
- Jendela tertutup bersama tab, workspace, atau aplikasinya, dan saat responsnya dibersihkan dengan "Clear response".
- Pita di atas isi: "Scripts and network access are blocked" untuk Preview, dan "Network access is blocked" untuk Visualize. Bila halaman memuat pustaka lewat `<script src>`, pita menyebutnya: "Not loaded: cdn.example.com/chart.js and 2 more". Garis tipis memisahkan pita dari halaman, supaya halaman tidak bisa menirunya.
- Template dengan kesalahan: jendela menampilkan "The template of the visualization has an error:" dan pesannya.
- Halaman di atas 20 MB tidak dibuka, dengan toast "This page is too large to show. The limit is 20 MB."
- Bila jendela gagal dibuka atau berhenti sendiri: toast "The preview window could not open" atau "The preview window stopped", dengan sebabnya di Console.
- Ukuran awal 900 × 640, minimal 360 × 240. Pintasan di dalamnya: `⌘C`, `⌘A`, `⌘W`, `⌘M`. `⌘Q` menutup jendela itu saja.
- Di sistem yang belum punya jendela ini (Windows dan Linux), kedua tombol tidak tampil.

## 8. Halaman lain

Collection, Folder, Environment, Globals, dan Home masing-masing satu panel yang mengisi seluruh area di bawah tab bar. Example memakai dua panel seperti request.

| Halaman | Isi |
|---|---|
| Collection | Tab Overview, Authorization, Scripts, Variables **[P]**. Deskripsi satu baris diketik di sebuah kolom. Deskripsi beberapa baris tampil dalam mode baca seperti tab Docs, dengan "Edit" dan "Preview"; `Enter` di kolom mengubahnya menjadi editor. Folder sama. Runs menyusul di Fase 2 |
| Folder | Overview, Authorization, Scripts **[K]** (tidak ada gambar resminya) |
| Environment, Globals | Baris judul: kotak warna (delapan pilihan warna, tanpa warna, atau "Custom…" berupa enam digit heksadesimal), nama, dan tanda "Active" tepat di sampingnya. Environment yang tidak dipakai menampilkan tautan "Set active". Tabel Variable dan Value dengan centang. Description dan Shared value lewat menu kolom. Tersimpan otomatis, tanpa tombol Save **[P]**. Di ujung kanan ada tulisan "Saved automatically" dan menu `…` (Duplicate, Delete). Globals tidak punya warna, menu, atau "Reveal in sidebar", dan namanya tidak bisa diganti. Baris kosong terakhir bertuliskan "Add variable" |
| Example | Salinan request di atas (Params, Authorization, Headers, Body, tanpa Send), respons yang bisa diedit di bawah: kode status, teks status, Body, dan Headers |

**Menyimpan.** Halaman Collection, Folder, dan Example memakai breadcrumb yang sama dengan request: tombol Save, titik belum disimpan, dan pertanyaan saat menutup. Pengecualiannya tab Variables, yang tersimpan otomatis dan tidak memengaruhi titik.

**Pengaturan warisan.** Bila folder atau collection impor membawa pengaturan request, misalnya verifikasi SSL yang dimatikan, tab Overview menampilkannya di bawah judul "Settings from the import" dengan tautan "Clear these settings".

**Baris variabel.** Saat kursor atau fokus di baris tersedia "Mark as secret" di sel Variable, serta Share value, Reset to shared value, dan Delete di sel Value. Nilai yang dihapus script tampil sebagai "unset on this computer" dengan tombol Restore. Ini berlaku untuk environment, globals, dan variabel collection.

**Kolom Value** menampilkan nilai lokal. Bila hanya ada nilai yang dibagikan, nilai itu tampil dengan keterangan "Shared" di ujung kanan sel. Variabel yang dibuat script diberi keterangan "Added by script", dan variabel secret diberi lencana "Secret" di sel Variable. Di atas tabel tertulis "Values stay on this computer. Exports include only shared values." Tindakan **Share value** memindahkan nilai lokal menjadi nilai yang dibagikan. Bila variabelnya secret, dialog "Share this secret?" bertanya dulu.

## 9. Dialog dan panel

| Bagian | Isi |
|---|---|
| Import | Kolom tempel (cURL atau JSON), area jatuhkan file atau folder, ringkasan yang akan dibuat, peringatan. Setelah file dipilih atau isi ditempel, kolom tempel dan area jatuhkan diganti kartu berisi nama, jenis, dan jumlah isinya, dengan tautan "Choose another file". Peringatan tampil di bawah judul "Check before you import". Tombolnya Cancel dan "Import collection", atau "Import" untuk jenis lain dan untuk folder. Untuk folder, tiap berkas punya centang dan hasil pemeriksaannya sendiri. Bila nama sudah ada: "Create a copy" (awal) atau "Replace existing"; untuk globals "Merge" (awal) atau "Replace". Lalu toast dengan Undo, untuk setiap impor. File yang dijatuhkan hanya diterima selama dialog ini terbuka. File rusak menampilkan galat dengan baris dan kolomnya. Peringatan selalu di dalam dialog ini, bukan dialog kedua **[K]** |
| Save request | Nama, deskripsi, pohon collection dan folder dengan kolom cari, New collection, New folder |
| Export | "What to export" (terisi bila dibuka dari baris sidebar), lokasi, ringkasan nilai lokal yang tidak ikut, dan dua hal terpisah: centang "Include secret values" untuk variabel (awalnya mati), serta peringatan yang mendaftar rahasia di Authorization dan di example (cookie, `Set-Cookie`, header `Authorization`) beserta lokasinya, dengan pilihan "Export with values", "Clear these values", dan Cancel |
| Trust | Daftar script dengan lokasinya, tombol "Trust and enable scripts" dan "Keep scripts off". Muncul juga setelah item berscript yang belum dipercaya dipindah atau disimpan ke collection yang dipercaya. Pemindahannya sudah terjadi dan itemnya tetap bertanda, jadi menutup dialog tidak menyalakan apa pun (asumsi, menunggu konfirmasi) |
| Cookies | Daftar per domain, tambah, ubah, hapus. Tautan "Domains for scripts" membuka daftar domain yang cookie-nya boleh dibaca dan diubah script |
| Get new access token | Dibuka dari tombol di form OAuth 2.0. Keadaan: menunggu browser (Cancel, Copy URL), waktu habis setelah 5 menit, gagal dengan galat dari server, token diterima (Use token). "Use token" menyimpan token dengan nama di form. Bila form sudah memakai token dengan nama yang sama, token itu digantikan. Jawaban browser dengan `state` yang salah ditolak dan disebut di dialog, lalu jawaban yang benar tetap ditunggu |
| Manage tokens | Dibuka dari pilihan "Use" di form OAuth 2.0. Tiap baris: nama, sisa umur, jenis, dan scope, dengan tombol Copy token dan Delete. Delete bertanya lebih dulu, karena request yang memakainya akan dikirim tanpa token |
| Pindah workspace | Hanya bertanya bila ada request yang masih berjalan: "Stop requests?", dengan Cancel dan "Stop and switch". Bila perubahan tidak bisa disimpan, workspace tidak berganti dan toast menulis "Changes can't be saved right now, so this workspace stays open" |
| Hapus workspace | "Delete workspace?" dengan jumlah collection, request, environment, riwayat, dan perubahan yang belum disimpan, serta "This can't be undone." Setelah itu workspace tetangganya terbuka |
| Settings | Dialog: General, Themes, Shortcuts, Data, Certificates, Proxy, About. Isinya di bagian 9.1 |
| Console | Panel di atas footer, selebar jendela: jumlah galat, filter, Clear, salin, tutup. Log script tampil di antara request; request dari `pm.sendRequest` dan permintaan token diberi keterangan "script" dan "OAuth 2.0". `console.clear()` di script hanya menghapus log script, bukan request dan galat (asumsi, menunggu konfirmasi). Baris request bisa dibuka untuk melihat isi mentah; untuk HTTP/2 berupa daftar field. Body di atas 256 KB dipotong dengan keterangan "Showing the first 256 KB". Rahasia disamarkan sampai tombol "Show secret values" di baris itu ditekan; salin mengikuti yang terlihat |
| Rahasia terkunci | Pita di atas tab bar: "Secrets are locked", penyebabnya, dan tombol Retry |
| Kunci rahasia hilang | Pita "Secrets can't be recovered", tombol Retry dan "Reset secrets". Setelah direset, kolom yang nilainya hilang menulis "Can't be read, enter it again" |
| Penyimpanan gagal | Pita "Changes can't be saved right now", penyebabnya, dan tombol "Try again" |
| Tab ditahan setelah dua kali gagal dibuka | Pita "Your tabs were not opened again", penjelasan "The last two starts failed. Nothing is lost.", tombol "Show tabs" yang membuka daftar tab. Bisa ditutup |

**Pita tingkat aplikasi** (empat baris terakhir) selebar area kerja, dengan radius 10 px dan jarak 8 px ke tab bar. Tinggi satu pita 40 px, atau lebih bila teksnya dua baris. Tingginya tetap, jadi tiap baris teks harus muat di area kerja selebar 480 px. Bila ada beberapa, yang berwarna `danger` di atas, dengan jarak 8 px. Bila ruangnya kurang, Console menyusut sampai 120 px, lalu respons sampai 96 px. Bila masih kurang, misalnya ada dua pita di jendela setinggi 600 px, Console ditutup sementara tanpa mengubah status yang tersimpan.

**Lapisan mengambang.** Aturan "tanpa garis dan bayangan" hanya untuk panel. Di belakang dialog ada latar hitam 45% (tema gelap 60%). Popover, menu, autocomplete, dan toast punya garis tepi `line`, supaya tetap terlihat di atas panel yang sewarna. Semuanya punya bayangan 0/8/24 px, hitam 20% (tema gelap 55%).

**Toast** (asumsi, menunggu konfirmasi). Toast tanpa tombol tampil 5 detik. Toast dengan tombol, misalnya Undo, tampil 10 detik. Waktunya berhenti selama kursor ada di atas toast atau fokus ada di dalamnya. Paling banyak 3 toast tampil bersamaan, dan toast yang punya tombol tidak pernah tergeser oleh toast tanpa tombol. Selama sebuah dialog terbuka, toast dari sebelumnya disembunyikan, karena di jendela kecil toast itu menutupi tombol dialog. Setelah dialog ditutup, toast itu tampil lagi selama waktu penuhnya. Toast baru tetap tampil di atas dialog. Command palette tidak menyembunyikan toast.

**Panel kanan.** Urutan ikon di strip dari atas: Code, Variables, Info. Ikon baru muncul setelah isinya ada. Variables mendaftar variabel yang dipakai request di tab aktif, beserta nilai dan asalnya; yang tidak ditemukan ada di atas. Bila area kerja lebih sempit dari 560 px, ikon variabel di tab bar disembunyikan dan tandanya pindah ke strip. Mengklik ikon yang aktif menutup panelnya.

- **Info** (M1): Type, Name, State, Location, Created, Last saved, dan ID dengan tombol "Copy ID" (toast "ID copied"). Lokasi sebuah collection adalah "Top level". Waktu ditulis seperti `25 Dec 2026, 14:03`, menurut zona waktu komputer (asumsi, menunggu konfirmasi).
- **Variables** (M3, FR-VAR-02): variabel yang dipakai request aktif beserta nilai dan scope-nya. Yang tidak ditemukan tampil paling atas.
- **Code** (M4, FR-GEN-01).

Code berisi pilihan bahasa, opsi, sakelar "Show secret values", dan Copy. Copy menyalin persis yang terlihat, dan memberi tahu bila ada nilai yang disamarkan.

**Footer:** Console di kiri. Globals, Tools (Cookies, Import, Export), serta tiga tombol tata letak di kanan: sidebar, panel bawah (Console), dan panel kanan. Tombol yang panelnya terbuka diberi latar berwarna panel. Tombol panel kanan membuka isi yang terakhir dipakai, atau ikon teratas di strip bila belum ada. Rail dan strip tidak ikut tertutup. Vault, Runner, dan Trash muncul setelah fiturnya ada. Tidak ada menu yang ditampilkan dalam keadaan mati.

### 9.1 Isi form

| Form | Isi |
|---|---|
| Settings: General | Timeout, ukuran respons maksimum, versi HTTP, verifikasi SSL, ikuti redirect dan batasnya, encode URL, cookie jar, dua opsi untuk server lama, batas waktu script (100 sampai 600.000 ms, tidak pernah tanpa batas), posisi respons, folder kerja |
| Settings: Themes | Light, Dark, atau System |
| Settings: Shortcuts | Daftar perintah dan pintasannya, dengan kolom cari dan Reset all. Klik atau `Enter` pada satu baris menulis "Press the new keys"; kombinasi yang ditekan berikutnya menjadi pintasannya. `Escape` membatalkan dan `Backspace` menghapus pintasan ("None"). Baris yang sudah diubah punya tombol untuk kembali ke awal. Seluruh daftar adalah satu perhentian `Tab`, dan tombol panah berpindah antarbaris. Yang ditolak dijelaskan di bawah barisnya (bagian 11) |
| New workspace, Rename workspace | Name |
| Settings: About | Nama, versi, dan daftar lisensi pihak ketiga (NFR-08) dengan kolom cari. Klik atau `Enter` pada satu baris menampilkan teks lisensinya dan tautan ke asalnya. Perintah About membuka halaman ini |
| Settings: Data | Simpan respons di riwayat, jumlah riwayat, lokasi data, hapus riwayat |
| Settings: Proxy | System, Manual, atau None. Centang "Also use proxy environment variables", awalnya mati. Manual: jenis (HTTP, HTTPS, SOCKS4, SOCKS5), host, port, username, password, daftar pengecualian. Tiap kolom tersimpan saat fokusnya pindah, dengan `Enter`, dan saat dialog ditutup; yang tidak sah kembali ke nilai terakhir. Alamat proxy lengkap yang ditempel di Host diurai ke semua kolom. Password yang tersimpan tidak pernah ditampilkan, hanya "Saved" dengan tautan Remove. Selama host kosong tampil "Requests can't be sent until the proxy has a host" |
| Settings: Certificates | File CA tambahan. Daftar sertifikat client, tiap baris dengan sakelar, Edit, dan Remove; Remove bertanya dulu, karena passphrase-nya ikut hilang. Form: host (boleh `*.example.com`, boleh ditempel sebagai URL), port (443 bila kosong), CRT dan KEY atau PFX, passphrase. File hanya dipilih lewat dialog file. `Escape` menutup form lebih dulu, baru dialognya |
| API Key | Key, Value, Add to (Header atau Query Params) |
| Basic | Username, Password |
| Bearer | Token |
| JWT Bearer | Algorithm, Secret atau Private key, Secret is Base64, Payload, Headers, Add to, Prefix |
| OAuth 2.0 | Bagian "Current token": Use (token tersimpan atau "Typed below", dengan sisa umurnya dan "Manage tokens…"; baris ini baru muncul bila ada token tersimpan), Token (hanya untuk "Typed below"), Prefix, Add to. Bagian "New token": Token name, Grant type, Callback URL `http://127.0.0.1:{port}` dengan port tetap, atau port acak bila tidak ditulis (login selalu lewat browser sistem), Auth URL, Access token URL, Refresh token URL, Client ID, Client secret, Code challenge method, Code verifier, Username dan Password (grant Password), Scope, State, Client authentication. Kolom yang tidak dipakai grant terpilih disembunyikan |
| Jenis lain dari impor | "This auth type can't be edited here yet", isinya hanya bisa dibaca. Digest, AWS Signature, OAuth 1.0, NTLM, Hawk, ASAP, dan EdgeGrid bisa dikirim (FR-AUTH-05). Untuk jenis yang tidak dikenal, Send menampilkan galat yang menyebutkannya |

## 10. Keadaan kosong

| Tempat | Teks | Tindakan |
|---|---|---|
| Collections | "No collections yet" | New collection, Import |
| Collection kosong | "This collection is empty" | Add request, Add folder |
| Env | "No environments yet" | New environment; tersedia juga di menu pemilih environment |
| History | "Requests you send show up here" | tidak ada |
| Area kerja tanpa tab, belum pernah membuka item | "Send your first request" dan "Everything stays on this computer. You don't need an account." | Tiga kartu: New request, Import, New collection |
| Area kerja tanpa tab, sudah pernah | "Recent": paling banyak 8 baris, dari tab yang terbuka lalu tab yang baru ditutup | New request, Import, New collection |
| Hasil pencarian kosong | "Nothing matches *kata*"; di daftar perintah "No command matches *kata*" | Clear search |

## 11. Pintasan keyboard

| Perintah | macOS | Windows/Linux | Sumber |
|---|---|---|---|
| Send | ⌘ Enter | Ctrl Enter | [K], sama dengan dokumen Postman lama |
| Save / Save as | ⌘ S / ⌘ ⇧ S | Ctrl S / Ctrl Shift S | [K], sama |
| Tab baru / tutup | ⌘ T / ⌘ W | Ctrl T / Ctrl W | [P] / [K] |
| Buka lagi tab tertutup | ⌘ ⇧ T | Ctrl Shift T | [K] |
| Undo / Redo | ⌘ Z / ⌘ ⇧ Z | Ctrl Z / Ctrl Y | [K], umum di sistem |
| Cari tab | ⌘ ⇧ A | Ctrl Shift A | [P] |
| Search | ⌘ K | Ctrl K | [P] |
| Command palette | ⌘ ⇧ P | Ctrl Shift P | [P] |
| Sidebar | ⌘ \ | Ctrl \ | [K] |
| Console | ⌘ ⌥ C | Ctrl Shift Y | [P] di macOS, membuka jendela terpisah di Postman; [K] di lainnya |
| Beautify | ⌘ ⌥ B | Shift Alt F | [P] di macOS; [K] di lainnya |
| Cari di respons atau editor yang sedang fokus | ⌘ F | Ctrl F | [P] |
| Area berikutnya / sebelumnya | F6 / ⇧ F6 | F6 / Shift F6 | [K] |
| Tab berikutnya / sebelumnya | ⌃ Tab / ⌃ ⇧ Tab | Ctrl Tab / Ctrl Shift Tab | [K] |
| Ke kolom URL | ⌘ L | Ctrl L | [K] |
| Settings | ⌘ , | Ctrl , | [P] |

Semua perintah berasal dari satu daftar (`id`, judul, pintasan awal, syarat aktif) yang dipakai menu, palette, tooltip, dan layar Shortcuts.

- **Mengubah pintasan (FR-APP-07).** Perubahan langsung berlaku di menu, tooltip, palette, dan kolom Search. Yang ditolak:
  - tombol yang dipakai perintah lain: "⌘S is already used by "Save"";
  - tombol yang mengetik huruf: "Hold ⌘ or ⌃ with the key, or use F1 to F12";
  - tombol milik macOS, yaitu Hide, Hide Others, Minimize, dan Full Screen: "⌘H belongs to the system";
  - `Ctrl+Alt` di Windows dan Linux.
  - Cut, Copy, Paste, dan Select All tidak bisa diubah, karena kolom teks selalu memakai tombol itu.
- Selama aplikasi menunggu tombol baru, tidak ada perintah yang berjalan, juga dari menu macOS.
- Pintasan aplikasi diperiksa sebelum kolom teks dan editor menerima tombolnya. Tanpa ini, iced mengetik huruf "k" saat ⌘ K ditekan di dalam kolom, dan ⌘ Enter menambah baris.
- Salin, tempel, potong, dan undo selalu berlaku untuk kolom yang sedang fokus, juga saat dipilih dari menu Edit macOS.
- **Menu macOS** berisi App (About, Settings, Quit), File, Edit, View, dan Window. Setiap butir yang menjalankan perintah adalah buatan sendiri dan mengirim perintah dari daftar yang sama. Butir milik sistem dipakai apa adanya: Services, Hide, Hide Others, Show All, Toggle Full Screen, Minimize, Zoom, dan Bring All to Front. macOS menangani pintasan yang ada di menu sebelum iced melihatnya, jadi perintah itu hanya dijalankan satu kali, dari menu.
- Selama tombol ditahan, hanya Undo, Redo, dan Paste yang berulang. Perintah lain berjalan satu kali: menahan `⌘ Enter` mengirim satu kali saja.
- Selama `⌘` ditahan, tidak ada huruf yang terketik, juga untuk kombinasi yang bukan perintah.
- Perintah yang ada di daftar tetapi tidak di tabel di atas: New Collection, Import…, Save as Example, Restore Last Deleted, Toggle Right Panel, Response Position: Bottom / Right, About, dan Quit. Quit memakai `⌘ Q` di macOS dan `Ctrl Q` di Windows dan Linux; yang kedua adalah asumsi dan menunggu konfirmasi. Yang lain tanpa pintasan awal.
- Di M1, pintasan Send, cari di respons, Beautify, dan Console sudah ditangkap supaya tidak mengetik huruf, tetapi butir menunya tampil mati. Perintah yang masih mati di M1 hidup di tonggak berikut, sesuai [roadmap bagian 3](roadmap.md): Send, cari di respons, Console, "Show History", dan Response Position: Bottom / Right di M2; Save as Example, Restore Last Deleted, dan "Show Environments" di M3; Import… di M4; About di M6; Beautify bersama FR-REQ-06, setelah M6.
- Di Windows dan Linux tidak ada menu asli. Semua perintah tersedia lewat pintasan dan palette. Menu di dalam jendela diputuskan sebelum rilis di sana.
- `F6` berpindah dengan urutan: header, pita bila ada, rail, sidebar, tab bar, request, respons, panel kanan atau strip, Console, footer. Yang tertutup dilewati. Fokus kembali ke elemen yang terakhir dipakai di area itu. Pita di sini adalah pita tingkat aplikasi; bila ada beberapa, semuanya satu area. Pada posisi Right, panel breadcrumb dan URL termasuk area request. Halaman satu panel di bagian 8 menempati urutan request.
- Tersedia tiga perintah tanpa pintasan awal: "Show Items", "Show Environments", dan "Show History". Ketiganya membuka sidebar bila tertutup dan memindahkan fokus ke daftarnya.
- `F6` juga berfungsi dari dalam editor, supaya pengguna keyboard tidak terjebak oleh `Tab`.
- Di Windows dan Linux, `Ctrl+Alt` tidak dipakai, karena sama dengan `AltGr` untuk mengetik karakter di sebagian tata letak keyboard.

## 12. Token desain

Palet ini buatan sendiri dan sengaja tidak memakai oranye.

| Token | Terang | Gelap | Dipakai untuk |
|---|---|---|---|
| `ground` | `#E7E9EC` | `#0D0F12` | Jendela, header, tab bar, rail, strip, footer |
| `panel` | `#FFFFFF` | `#1A1D22` | Panel, tab aktif, tombol rail aktif, kolom isian |
| `surface` | `#F3F4F6` | `#23272D` | Judul tabel, blok kode, baris di bawah kursor |
| `selection` | `#E9EBEE` | `#2D3239` | Baris terpilih, pil aktif |
| `hover-ground` | `#DADDE2` | `#181B20` | Tab dan tombol rail di bawah kursor |
| `line` | `#E2E5E9` | `#2F343B` | Garis tabel dan garis antarbaris |
| `border-control` | `#7C828C` | `#727984` | Tepi kolom isian dan tombol biasa |
| `text` | `#17191D` | `#ECEEF1` | Teks utama |
| `text-muted` | `#555B65` | `#A9AFB9` | Teks kedua |
| `primary` | `#17191D` | `#ECEEF1` | Send, tombol utama dialog, centang yang menyala |
| `on-primary` | `#FFFFFF` | `#14171C` | Teks di atas `primary` |
| `link` | `#1D56B3` | `#8AB4F8` | Tautan, variabel, cincin fokus, garis kemajuan, garis posisi jatuh, status 3xx |
| `link-soft` | `#E3ECFA` | `#26354C` | Latar variabel dan teks yang dipilih |
| `success`, `success-soft` | `#1A6B3C`, `#E2F1E7` | `#74CE95`, `#1F3728` | Status 2xx, test lolos |
| `warning`, `warning-soft` | `#855000`, `#FAEFD9` | `#E3B261`, `#3A3221` | Status 4xx, peringatan |
| `danger`, `danger-soft` | `#B3261E`, `#FAE6E4` | `#F39189`, `#402827` | Status 5xx, galat |

Chip method, ditulis sebagai teks lalu latar:

| Method | Terang | Gelap |
|---|---|---|
| GET | `#1A6B3C`, `#E2F1E7` | `#74CE95`, `#1F3728` |
| POST | `#855000`, `#FAEFD9` | `#E3B261`, `#3A3221` |
| PUT | `#1D56B3`, `#E3ECFA` | `#8AB4F8`, `#26354C` |
| PATCH | `#6B3FA0`, `#EFE8F9` | `#C6A2F2`, `#33283F` |
| DELETE | `#B3261E`, `#FAE6E4` | `#F39189`, `#402827` |
| HEAD | `#0B6E6E`, `#DDEEEE` | `#4FC3BD`, `#1E3839` |
| OPTIONS | `#A02C6D`, `#F9E6F0` | `#F08DBB`, `#402637` |
| Lainnya | `#555B65`, `#E9EBEE` | `#A9AFB9`, `#2D3239` |

Di baris terpilih dan di tab yang tidak aktif, latar chip menjadi `panel`.

- **Tombol utama** (`primary`) paling banyak satu per panel atau dialog. Tombol lain berlatar `panel` dengan tepi `border-control`.
- **Kontras.** Teks minimal 4,5:1 terhadap setiap latar tempatnya dipakai. Nilai terendah di palet ini 5,0:1, yaitu `text-muted` di atas `hover-ground` pada tema terang. `border-control` minimal 3:1 di atas `ground`, `panel`, dan `surface`, tetapi tidak di atas `selection` dan `hover-ground`. Karena itu kolom ganti nama di baris terpilih memakai latar `panel` dan cincin fokus. Semua pasangan ini diperiksa oleh uji otomatis.
- **Font:** Inter untuk UI (tebal 400, 500, 600, dan miring untuk tab preview) dan JetBrains Mono NL untuk kode. Keduanya berlisensi OFL dan disertakan di aplikasi. Varian NL dipakai karena iced tidak bisa mematikan ligatur, yang mengubah tampilan `!=` dan `=>`.
- **Ukuran teks:** 13 px untuk isi dan kontrol, 12 px untuk teks kecil dan kode (tinggi baris kode 21 px), 16 px untuk judul halaman. 11 px hanya untuk label rail, chip method, lencana, judul daftar, judul tabel, jumlah, pintasan di kotak Search, dan keterangan pendek di ujung baris.
- **Tinggi:** baris sidebar 30 px, baris tabel 34 px (judulnya 32 px), kontrol 32 px, kotak URL dan Send 40 px, tab 34 px, pil 28 px, tombol ikon 28 px. Tombol di footer 22 px dengan radius 4 px, karena tinggi footer hanya 30 px.
- **Radius:** dialog 12 px; panel dan pita tingkat aplikasi 10 px; kontrol, tabel, baris sidebar, tab, tombol rail, pita di dalam panel, popover, menu, dan toast 8 px; pil 14 px; chip 4 px.
- **Warna kode** di editor dan Body: key `link`, teks `success`, angka `warning`, kata kunci `#6B3FA0` (terang) atau `#C6A2F2` (gelap), komentar dan nomor baris `text-muted`, lainnya `text`. Nama header di Console memakai `text-muted`, supaya tidak tampak seperti tautan.
- **Jarak ke sudut panel.** Isi berwarna, misalnya baris terpilih, sorotan pencarian, dan scrollbar, berjarak paling sedikit 4 px dari tepi panel. iced tidak bisa memotong isi mengikuti sudut membulat (arsitektur bagian 4.2).
- **Ikon:** Lucide (ISC), dijadikan satu font yang hanya berisi ikon yang dipakai.
- **Pewarnaan di editor:** baris di atas 5.000 byte dan isi di atas 2 MB tidak diwarnai. Setelah lompatan jauh, warna bisa muncul beberapa bingkai kemudian, karena pekerjaan pewarnaan dibatasi 4 ms per bingkai.
- **Font cadangan:** di macOS, huruf yang tidak ada di Inter dan JetBrains Mono NL digambar dengan font sistem, jadi tidak ada font cadangan yang disertakan. Di U2, huruf Mandarin, Jepang, Korea, Arab, Ibrani, Thai, Hindi, dan emoji semuanya tampil. Sebagian simbol, misalnya hati dan tanda peringatan, tampil satu warna. Windows dan Linux belum diperiksa.
- Warna environment dipilih pengguna dan hanya dipakai sebagai penanda, tidak pernah sebagai satu-satunya pembeda.

## 13. Aksesibilitas

- Semua alur di PRD bagian 5.2 sampai 5.6 bisa diselesaikan tanpa mouse.
- Semua yang muncul saat kursor di atasnya juga muncul saat fokus. Status, waktu, ukuran, dan jaringan adalah tombol.
- Cincin fokus 2 px warna `link` selalu terlihat saat memakai keyboard. Pada tombol `primary` dan kotak centang, cincin berada di luar tepinya dengan celah 2 px, karena biru di atas hitam sulit terlihat. Di sekelilingnya disisakan ruang kosong paling sedikit 4 px, juga dari tepi area gulir, karena area gulir memotong cincin yang keluar dari batasnya. Send dan menunya menjadi satu perhentian fokus dengan satu cincin: `Enter` mengirim, panah bawah membuka menu. Pada bagian lain, cincin berada di sisi dalam tepinya, karena baris dan tombol saling berdekatan.
- Rail dan strip masing-masing satu perhentian `Tab`. Panah atas/bawah berpindah, `Enter` atau `Space` memilih. Panah saja tidak mengganti isi sidebar.
- Ukuran panel hanya bisa diubah dengan mouse. Membuka dan menutup setiap panel bisa dengan keyboard.
- Panah di sidebar, tab, dan tabel key-value mengikuti pola keyboard ARIA untuk `tree`, `tablist`, dan `grid`.
- Status, method, dan hasil test selalu punya teks, tidak hanya warna. Tab, pil, dan tombol rail yang aktif juga berbeda pada warna teks dan ketebalannya, karena beda latarnya tipis.
- Animasi dimatikan bila sistem meminta pengurangan gerak. iced tidak membacanya, jadi aplikasi membacanya sendiri.
- Menyeret selalu punya padanan menu: Move up, Move down, Move to.
- Menu yang dibuka dengan keyboard langsung menandai butir pertamanya, atau butir yang tercentang. Mengetik huruf melompat ke butir yang cocok, dan spasi di tengah kata ikut dihitung. Di kelompok pilihan (radio), panah memindahkan fokus, dan `Space` atau `Enter` memilih (asumsi, menunggu konfirmasi).

**Batas dari iced** yang akan terasa oleh pengguna:

- Pembaca layar seperti VoiceOver tidak bisa membaca isi aplikasi (NFR-07).
- Menahan tombol untuk memilih huruf beraksen di macOS tidak bekerja. Kombinasi seperti `⌥ E` tetap bisa.
- Teks Arab dan Ibrani tampil, tetapi mengeditnya tidak nyaman, karena tombol panah bergerak menurut urutan simpan, bukan urutan tampil. Posisi kursor, pilihan, dan klik di teks seperti itu sudah benar (U2).
- Dikte macOS dan panel Emoji & Symbols tidak bisa memasukkan teks. Sebabnya di winit 0.30, yang hanya menerima teks seperti itu bila ada teks yang sedang disusun. Butir menu Edit untuk keduanya tidak ditampilkan.

## 14. Yang belum pasti dari Postman v12

Hal berikut tidak ditemukan di sumber publik, jadi memakai pilihan kita sendiri: pintasan Send, Save, tutup tab, dan sidebar; cara Bulk Edit menandai baris nonaktif; susunan halaman folder; susunan dialog Import; tampilan saat mengirim; aturan menutup aplikasi dengan draf; pengelompokan History; isi menu Send; panel respons sebelum pengiriman pertama; tampilan respons yang terlalu besar; dan lebar saat tab berubah menjadi dropdown.

Untuk daftar ini, beri tahu kami perilaku yang Anda inginkan. Jangan memeriksa aplikasi Postman untuk menjawabnya (K-09).

## 15. Sumber utama

- [Navigasi Postman v12](https://learning.postman.com/docs/getting-started/basics/navigating-postman/)
- [Diagram workspace v12](https://assets.postman.com/postman-docs/v12/workspace-diagram-02-28-26-v2.png) dan [contoh request v12](https://assets.postman.com/postman-docs/v12/echo-request.png)
- [Respons](https://learning.postman.com/docs/use/send-requests/response-data/responses), [header](https://learning.postman.com/docs/use/send-requests/create-requests/headers), [variabel](https://learning.postman.com/docs/use/send-requests/variables/use-variables)
