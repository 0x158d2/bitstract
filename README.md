# BitStract

CMS media berita dengan **konten content-addressed**: setiap berita adalah node IPLD
DAG-CBOR yang ditandatangani penulisnya dengan Ed25519, dialamatkan oleh CID
(`sha256`), dan riwayat revisinya tersambung sebagai DAG lewat tautan `prev`.
Konten diterbitkan ke **IPFS** (Kubo RPC) dan **Storj DCS** (S3) dalam bentuk blok
dag-cbor dan arsip **CAR v1** yang bisa diverifikasi siapa pun tanpa server ini.

- Backend: **Rust** (Axum + Tokio, SQLite lewat `rusqlite`, tanpa SDK berat)
- Frontend: **HTML + CSS + JS modul murni**, tanpa build step, tanpa framework
- Bukti publik: `bitstract-verify` (CLI) dan halaman `/verifikasi`

---

## 1. Arsitektur

```
                    ┌──────────────────────────── browser ─────────────────────────────┐
                    │  /              beranda (lead + terbaru + kronik CID)             │
                    │  /berita/:slug  baca + panel verifikasi + riwayat + unduh .car     │
                    │  /dashboard     Meja Redaksi: tulis, revisi, terbit, kelola akun  │
                    │  /verifikasi    periksa CID atau unggah berkas .car                │
                    └───────────────────────────────┬──────────────────────────────────┘
                                                    │ HTTP JSON + cookie sesi
┌──────────────────────────────────────── Rust: bitstract ─────────────────────────────────┐
│ api.rs        Router Axum, handler, sesi, otorisasi peran                                  │
│ auth.rs       sesi cookie HttpOnly + token API, login Internet Identity (ICP SDK)          │
│ content.rs    bangun/validasi node bs.article/1 & bs.index/1, tanda tangan Ed25519        │
│ cbor.rs       DAG-CBOR kanonik (ipld-core + serde_ipld_dagcbor), CIDv1 sha256              │
│ car.rs        CAR v1 writer/reader                                                         │
│ store.rs      blockstore lokal  data/blocks/<2>/<cid>.blk  (tulis atomik)                  │
│ verify.rs     mesin verifikasi: hash blok, tanda tangan, rantai prev, indeks, CAR          │
│ publish.rs    orkestrasi: indeks → CAR → IPFS (dag/put + pin) → Storj opsional → log       │
│ storj.rs      klien S3-compatible minimal, SigV4 ditulis manual (~150 baris)              │
│ ipfs.rs       klien HTTP RPC Kubo + gateway publik                                         │
│ db.rs         SQLite: users, sessions, articles (indeks), revisions, publish_log, index    │
└────────────────────────────────────────────────────────────────────────────────────────────┘
             │ data/blocks/<cid>            │ s3://bucket/blocks/<cid>   │ IPFS pin (CID sama)
             │ data/car/<slug>-<head>.car   │ s3://bucket/car/<file>     │ gateway publik
             │ data/bitstract.db            │ s3://bucket/heads/latest.json
```

### Alur tulis → terbit

1. `POST /api/articles` → node `bs.article/1` (rev 1, `prev: null`) dibuat, ditandatangani
   kunci penulis, disimpan di blockstore lokal dengan nama CID-nya. Status `draft`.
2. `PUT /api/articles/:slug` → revisi berikutnya: `rev+1`, `prev = CID sebelumnya`,
   `created = sekarang`, ditandatangani ulang. Rantai revisi = DAG.
3. `POST /api/articles/:slug/publish` →
   - seluruh DAG revisi dikumpulkan (`store.collect_dag`),
   - diekspor ke `data/car/<slug>-<12 karakter CID>.car`,
   - node indeks `bs.index/1` dibangun ulang dari semua berita berstatus `published`
     (CID indeks berubah setiap terbitan → jejak publik),
   - semua blok + CAR + `heads/latest.json` diunggah ke Storj (bila dikonfigurasi),
   - semua blok dikirim ke Kubo `dag/put` (dicek CID Kubo == CID lokal) lalu dipin,
   - hasil per target dicatat di `publish_log` dan dikembalikan ke UI.

---

## 2. Format data

### `bs.article/1` (satu blok dag-cbor, kanonik)

| field    | tipe            | catatan                                                        |
|----------|-----------------|----------------------------------------------------------------|
| `t`      | string          | `"bs.article/1"`                                               |
| `v`      | int             | `1`                                                            |
| `slug`   | string          | `a-z0-9-`, 3–80 karakter                                       |
| `title`  | string          | 4–200 karakter                                                 |
| `dek`    | string          | ringkasan, ≤ 400 karakter                                      |
| `section`| string          | rubrik: salah satu dari **AI, Ekonomi, Crypto, Umum**           |
| `lang`   | string          | `"id"`                                                         |
| `tags`   | [string]        | ≤ 8                                                            |
| `body`   | [map]           | blok: `p`, `h2`, `h3`, `quote`, `list`, `img`, `code`, `hr`    |
| `author` | map             | `{handle, name, pubkey}` — pubkey 32 byte Ed25519              |
| `rev`    | int             | mulai 1                                                        |
| `created`| int             | unix detik                                                     |
| `prev`   | Link \| null    | CID revisi sebelumnya                                          |
| `sig`    | bytes(64)       | Ed25519 atas encode kanonik node **tanpa** field `sig`         |

CID = `CIDv1(dag-cbor, sha2-256, sha256(byte kanonik))`.

### `bs.index/1`

```
{ t: "bs.index/1", v: 1, updated: <unix>, articles: { "<slug>": Link(head) … } }
```

### CAR v1

`car/<slug>-<head12>.car` berisi header (`version: 1`, `roots: [head]`) + semua blok
rantai revisi. Berkas ini mandiri: siapa pun bisa memeriksanya offline.

---

## 3. Yang diperiksa saat verifikasi

1. **Keutuhan** — `sha256(byte blok)` harus sama dengan CID yang dirujuk (termasuk untuk
   tiap record di dalam CAR).
2. **Tanda tangan** — Ed25519 node artikel valid terhadap `author.pubkey`.
3. **Rantai revisi** — `prev` tersambung sampai genesis; `rev` turun satu per satu;
   `slug`, `author.handle`, dan `author.pubkey` konsisten; waktu tidak mundur.
4. **Indeks** — setiap head yang ditunjuk node indeks ada dan bertanda tangan valid.

Dijalankan di tiga tempat dengan kode yang sama (`src/verify.rs`):

- panel verifikasi di halaman berita (`GET /api/verify/{cid}`),
- halaman `/verifikasi` (CID atau unggah `.car` → `POST /api/verify`),
- CLI `bitstract-verify` (berkas `.car`, atau CID lewat gateway IPFS):

```bash
bitstract-verify berita-uji-bafyrei.car
bitstract-verify bafybeic… --gateway https://dweb.link
bitstract-verify berita.car --json
# keluar 0 = SAH, 1 = TIDAK SAH, 2 = argumen salah
```

---

## 4. Menjalankan

### Prasyarat

- **Rust 1.80+** (`rustup`). Di Windows butuh *Build Tools for Visual Studio* (MSVC)
  karena `rusqlite` dengan fitur `bundled` mengompilasi SQLite dari sumber.
  Alternatif: jalankan di WSL/Linux/macOS.

```bash
rustup default stable
# Windows: winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --add Microsoft.VisualStudio.Workload.VCTools"
```

### Langkah

```bash
cd BitStract
cp .env.example .env        # opsional; nilai bawaan sudah jalan
cargo build --release
cargo run --release --bin bitstract
# → http://127.0.0.1:8787
```

Saat pertama kali jalan:

- `data/master.key` dibuat otomatis (kunci enkripsi kunci privat penulis) — **cadangkan**.
- Tidak ada akun bawaan: login/daftar lewat **Internet Identity** di `/masuk`
  (`/daftar` dialihkan ke sana). Principal ICP pertama yang masuk otomatis menjadi **admin**,
  akun berikutnya berperan `user` dan wajib memilih username di `/atur-username`.

Tes & verifikasi CLI:

```bash
cargo test
cargo run --release --bin bitstract-verify -- berkas.car
```

### IPFS selalu aktif (node dikelola otomatis)

Menerbitkan ke IPFS adalah bagian dari cara kerja BitStract, jadi tidak ada langkah manual
dan tidak ada opsi untuk melewatinya. Saat start (dan sebelum terbit bila perlu) server
memanggil `ipfs_node::Manager::ensure`:

1. kalau RPC di `IPFS_API` (default `http://127.0.0.1:5001`) sudah menjawab → selesai;
2. kalau alamatnya lokal dan binari `ipfs` belum ada → unduh rilis resmi Kubo terbaru dari
   GitHub Releases, verifikasi **SHA-512**, ekstrak ke `data/bin/ipfs(.exe)`;
3. `ipfs init` sekali di `data/ipfs`, matikan `AutoTLS`, lalu `ipfs daemon` (tanpa jendela
   konsol di Windows) dan tunggu RPC siap sampai 60 detik;
4. untuk setiap terbitan: `POST /api/v0/dag/put` semua blok + node indeks, bandingkan CID
   Kubo dengan CID lokal, lalu `pin/add`.

Jika langkah 4 gagal, penerbitan **gagal** dengan pesan jelas (status berita tidak berubah) —
bukan dilewati diam-diam. Opsi lingkungan: `IPFS_BIN` (path binari Kubo), `IPFS_AUTO_INSTALL=0`
(melarang unduh otomatis).

### Storj (opsional)

Storj butuh akun sendiri sehingga tidak bisa otomatis. Aktifkan dari UI (Meja Redaksi →
Pengaturan, admin): endpoint, region, bucket, access key, secret key, base URL publik.
Secret disimpan terenkripsi dengan kunci master server dan tidak pernah dikirim balik ke
browser (hanya status `secret_set`). Saat Storj belum diatur, kolomnya di hasil terbit
bertanda `tidak dipakai (opsional)`.

---

## 5. Konfigurasi (`.env`)

| variabel                  | default                      | keterangan |
|---------------------------|------------------------------|------------|
| `BITSTRACT_BIND`          | `127.0.0.1:8787`             | alamat server |
| `SITE_NAME`               | `BitStract`                  | nama di masthead |
| `BITSTRACT_DATA_DIR`      | `./data`                     | blockstore, CAR, SQLite, master.key |
| `BITSTRACT_WEB_DIR`       | `./web`                      | berkas HTML/CSS/JS |
| `BITSTRACT_MASTER_KEY`    | (file `data/master.key`)     | hex 32 byte untuk enkripsi kunci privat |
| `BITSTRACT_SESSION_DAYS`  | `14`                         | umur sesi |
| `PORT`                    | —                            | bila `BITSTRACT_BIND` kosong: bind ke `0.0.0.0:$PORT` (untuk hosting PaaS) |
| `IPFS_API`                | `http://127.0.0.1:5001`     | alamat RPC Kubo (bisa diubah juga di UI Pengaturan) |
| `IPFS_BIN`                | dicari otomatis             | path binari Kubo bila tidak ingin diunduh ke `data/bin/` |
| `IPFS_AUTO_INSTALL`       | `1`                         | `0` = jangan unduh Kubo otomatis |
| `IPFS_GATEWAY`            | `https://dweb.link`          | gateway untuk tautan baca & CLI |
| `STORJ_*`                 | kosong                       | opsional — utamakan UI Pengaturan |

> Catatan: nilai yang mengandung spasi **wajib** diberi tanda kutip ganda di `.env`,
> misalnya `BITSTRACT_ADMIN_NAME="Redaksi BitStract"`. Tanpa kutip, `dotenvy` menolak
> seluruh berkas dan server jatuh ke environment proses saja (galatnya dicatat di log).

### Menyiapkan Storj (opsional)

1. Buat akun & bucket (mis. `bitstract`) di Storj DCS.
2. Di **Access** → **Create Access** → pilih *S3 Access* → dapatkan `Access Key` & `Secret Key`
   (region default `us-east-1`, endpoint `https://gateway.storjshare.io`).
3. Buka Meja Redaksi → **Pengaturan** → bagian Storj → centang aktif, isi endpoint, bucket,
   access key, secret key → Simpan → **Uji koneksi** (HEAD bucket, tidak menulis apa pun).
4. Tekan **Sinkronkan arsip ke Storj** untuk mengunggah seluruh isi lokal yang sudah ada
   (semua blok dag-cbor + semua berkas CAR di `data/car/` + `heads/latest.json`). Berita baru
   setelah itu otomatis ikut terunggah setiap kali diterbitkan.

Isi bucket: `blocks/<cid>`, `car/<slug>-<head12>.car`, `heads/latest.json` (indeks terakhir,
jumlah blok, waktu sinkron). Dengan `STORJ_PUBLIC_BASE` (link sharing) tombol “Storj ↗” di
halaman berita mengarah ke salinan publik di Storj.

Struktur objek di bucket:

```
blocks/<cid>            blok dag-cbor mentah (content-type application/vnd.ipld.dag-cbor)
car/<slug>-<head12>.car arsip CAR v1 rantai revisi
heads/latest.json       { site, index: "<CID indeks>", article, car, updated }
```

### IPFS (otomatis)

Tidak perlu menjalankan apa pun secara manual. Saat pertama kali start, server mengunduh
Kubo resmi (~30 MB) ke `data/bin/`, memverifikasi SHA-512, menjalankan `ipfs init` di
`data/ipfs`, lalu menyalakan `ipfs daemon` di latar dan menghentikannya saat server berhenti.
Blok dikirim lewat `POST /api/v0/dag/put?input-codec=dag-cbor&store-codec=dag-cbor&pin=true`,
CID Kubo dibandingkan dengan CID lokal (mismatch = blok tidak kanonik), lalu `pin/add`.

---

## 6. API ringkas

| metode | path | akses | fungsi |
|---|---|---|---|
| GET | `/api/health` | publik | status |
| GET | `/api/config` | publik | nama situs, fitur aktif, gateway |
| GET | `/api/stats` | publik | jumlah berita/revisi/akun, rubrik, CID indeks terakhir |
| GET | `/api/feed?limit=` | publik | umpan berita terbit terbaru |
| POST | `/api/auth/icp` | publik | login Internet Identity: `{principal}` → akun dicari/dibuat otomatis + cookie sesi |
| POST | `/api/auth/username` | sesi | simpan username (3-24 `a-z0-9_-`, unik) + nama tampilan; wajib sebelum fitur tulis/terbit/token |
| POST | `/api/auth/logout` | sesi | keluar |
| GET | `/api/auth/me` | sesi | profil aktif |
| GET | `/api/articles?section=&q=&penulis=&mine=&status=&limit=&offset=` | publik / sesi untuk `mine` | daftar (tiap item membawa `image` = URL gambar pertama bila ada) |
| POST | `/api/articles` | sesi/Bearer | buat draf; `?publish=1` = langsung terbitkan, `&acknowledge=1` untuk konten sensitif |
| GET/POST | `/api/tokens` | sesi/Bearer | daftar / buat token API akun (token tampil sekali) |
| DELETE | `/api/tokens/{id}` | sesi/Bearer | cabut token API |
| GET | `/api/articles/{slug}` | publik (draf: penulis/admin) | dokumen + riwayat + laporan verifikasi |
| PUT | `/api/articles/{slug}` | penulis/admin | revisi baru (ditandatangani) |
| POST | `/api/articles/{slug}/publish` | penulis/admin | gerbang pra-terbit → indeks + CAR + IPFS (+ Storj bila diatur) |
| POST | `/api/articles/{slug}/inspect` | penulis/admin | ringkasan unggahan + pemindaian pola sensitif |
| POST | `/api/articles/{slug}/archive` | penulis/admin | tarik dari indeks |
| DELETE | `/api/articles/{slug}` | admin | arsipkan (hapus lunak) |
| GET | `/api/articles/{slug}/history` | publik | daftar revisi + status tanda tangan |
| GET | `/api/articles/{slug}/revisions/{cid}` | publik | isi revisi tertentu |
| GET | `/api/articles/{slug}/car` | publik | unduh CAR v1 rantai revisi |
| GET | `/api/verify/{cid}` | publik | verifikasi dari blockstore lokal |
| GET | `/api/authors?section=` | publik | daftar penulis + berita terbitnya, opsional per rubrik (dipakai bagian “Pantau penulis” di /verifikasi) |
| GET | `/api/dag/authors?section=AI` | publik | graf penulis: simpul akun (kode = CID `bs.author/1`) → berita terbit → rantai revisi, opsional satu rubrik |
| GET | `/api/dag/{cid}` | publik | graf Merkle DAG (simpul + sisi) dari CID; `/api/dag/index?section=AI` = graf indeks terbit terakhir |
| POST | `/api/verify` | publik | badan request = isi berkas `.car` (maks 8 MB) |
| GET | `/api/blocks/{cid}` | publik | blok dag-cbor mentah (immutable, ETag) |
| GET | `/ipfs/{cid}` | publik | gateway IPFS lokal: DAG-JSON rapi; `?format=raw` = dag-cbor mentah |
| GET | `/api/admin/users` | admin | daftar akun |
| PUT | `/api/admin/users/{id}` | admin | ubah peran/status |
| GET | `/api/admin/settings` | admin | setelan IPFS/Storj efektif (secret tidak pernah dikirim) |
| PUT | `/api/admin/settings` | admin | simpan setelan IPFS/Storj (secret dienkripsi) |
| POST | `/api/admin/settings/test` | admin | uji koneksi `{target:"ipfs"|"storj"}` (ping Kubo / HEAD bucket) |
| POST | `/api/admin/sync/storj` | admin | unggah ulang semua blok + CAR + `heads/latest.json` ke Storj |

Peran: `user` (tulis & terbitkan miliknya), `editor` (sama), `admin` (semua + kelola akun).

---

## 6b. Gerbang pra-terbit

Sebelum blok dikirim keluar, `POST /api/articles/{slug}/inspect` (dan otomatis tombol
**Terbitkan** di editor) memeriksa:

1. Ringkasan yang akan diunggah: revisi, jumlah blok, ukuran, ukuran CAR, jumlah entri indeks, status tiap target.
2. Pemindaian pola sensitif pada judul, dek, rubrik, tag, dan seluruh blok isi:
   - tingkat **tinggi**: penanda kunci privat PEM/PGP, prefix token populer (`AKIA…`, `ghp_…`, `sk-…`, `xoxb-…`, `AIza…`), pola `password = …` / `secret: …`;
   - tingkat **sedang**: 16 digit angka berurutan (kemungkinan NIK), string acak ≥ 40 karakter (kemungkinan kunci/hash);
   - tingkat **info**: alamat email, nomor telepon.
3. Bila ada temuan tingkat tinggi, `publish` mengembalikan **409** dengan `needs_ack: true` + laporan `inspect`; penerbitan baru jalan setelah klien mengirim `{"acknowledge": true}`. Tanpa temuan tinggi, penerbitan berjalan satu klik.

Di UI, pemindaian berjalan otomatis saat tombol **Terbitkan** ditekan: konten bersih langsung
terbit; hanya bila ada temuan berisiko tinggi panel “Pra-terbit — periksa dulu” muncul dan
penulis harus mencentang konfirmasi sebelum “Terbitkan sekarang” aktif. Pemindaian ini
heuristik (mencegah kebocoran tak sengaja), bukan jaminan deteksi sempurna.

---

## 6c. Visualisasi Merkle DAG (peta gelembung interaktif)

Halaman `/verifikasi` menggambar graf Merkle DAG sebagai **peta gelembung interaktif** di canvas 2D
(tanpa pustaka luar), mirip peta node di bubblemaps.io:

- **tata letak tidak tetap** — simulasi fisika force-directed (tolak-menolak antar gelembung, pegas
di tautan, gravitasi ke tengah) berjalan saat graf dimuat lalu mereda sendiri;
- **geser gelembung** untuk memindahkannya (tetap di tempat sampai tombol *Putar ulang* ditekan);
- **roda tetikus** = zoom ke arah kursor, **seret latar** = pan, **klik ganda latar** = sesuaikan layar;
- **hover** menyorot gelembung + tautannya, menampilkan pil judul mengambang di atas gelembung,
dan mengisi **kartu info di pojok kiri-bawah ruang graf** (jenis, ukuran, tanda tangan, slug, CID,
tautan *Buka berita*). Kartu itu tetap menempel setelah kursor bergerak pergi; klik latar kosong
atau tombol × untuk menutupnya;
- **klik gelembung artikel** = membuka beritanya;
- gelembung `indeks` berbingkai aksen, gelembung artikel berbingkai tinta, blok hilang putus-putus
merah; warna mengikuti variabel CSS (mode terang/gelap).

Graf muncul otomatis setelah verifikasi CID/CAR, dan tombol **Graf indeks terbit** menampilkan
pohon indeks → semua kepala berita → rantai revisi masing-masing. Data berasal dari
`GET /api/dag/{cid}` (`src/graph.rs`, batas 160 simpul) dan dirender oleh `web/assets/js/dag.js`.
Halaman berita punya tautan **Buka di halaman verifikasi** ke `/verifikasi?cid=<CID>` (grafiknya ikut tampil). Untuk add root artikel, simpul **akun penulis** disertakan di depan: `akun → versi 1 → versi 2 → …`.

---

## 6d. Login dengan Internet Identity (ICP SDK)

Tidak ada email, sandi, OTP, atau formulir daftar — login dan daftar menyatu:

- Browser memakai SDK ICP `@dfinity/auth-client` (dibundel lokal di
  `web/assets/vendor/icp-auth-client.js`) untuk membuka Internet Identity
  (`https://identity.ic0.app`).
- Setelah login, **principal** Internet Identity dikirim ke `POST /api/auth/icp`; server mencari
  akun dengan `icp_principal` tersebut. Bila belum ada, akun dibuat otomatis: handle internal
  `icp-<8 huruf pertama principal>`, nama `Anggota <…>`, email placeholder `…@icp.local` (tidak
  dipakai), kunci Ed25519 baru untuk menandatangani berita, peran `user` (principal pertama = `admin`).
- Sesi memakai cookie HttpOnly; token API (`Authorization: Bearer bst_…`) tetap ada untuk otomatisasi.
- **Pengaturan** kini hanya berisi IPFS (selalu aktif; Kubo diunduh & dijalankan server otomatis).
  Menu Storj/Email/Google dihapus dari UI — backend Storj tetap ada untuk penerbitan.

Endpoint: `POST /api/auth/icp {principal}` · `POST /api/auth/username {handle, name?}` · `POST /api/auth/logout` · `GET /api/auth/me`.

**Wajib username:** akun ICP baru belum punya username (handle sementara `icp-xxxx`, `needs_username: true`).
Sebelum mengisi username di `/atur-username`, fitur **Tulisan saya** (`GET /api/articles?mine=1`), **Tulis baru**
(`POST/PUT /api/articles`), **Terbitkan** (`/inspect`, `/publish`, `/archive`), dan **Token API**
(`POST /api/tokens`) ditolak 403. `POST /api/auth/username` memvalidasi 3–24 karakter `a-z0-9_-`,
unik, dan menyimpan nama tampilan opsional. Dashboard membelokkan pengguna ke `/atur-username`
selama username belum diisi.

Catatan keamanan: server menerima principal dari browser (verifikasi rantai delegasi Internet Identity
penuh butuh canister/replika). Cocok untuk demo/self-host; untuk produksi verifikasi di canister.

---

## 6e. AI pemeriksa konsistensi & skor kepercayaan

Diatur di **Pengaturan → AI pemeriksa konsistensi** (Base URL OpenAI-compatible, Model, API key).
Saat berita terbit, server membandingkan isinya dengan maksimal 3 berita terbit sebelumnya milik
penulis yang sama; model diminta menjawab `{consistent, reason}`. **Tidak konsisten → skor
kepercayaan penulis −1** (konsisten tetap), tiap pemeriksaan dicatat di tabel `ai_checks`.

Skor kepercayaan tampil sebagai **tag di setiap berita** (`kepercayaan 0`, `kepercayaan −1`, …):
beranda (lead, kartu, daftar terbaru), halaman baca, “Baca berikutnya”, profil `/penulis/:handle`,
panel info simpul akun/artikel di graf, dan respons publish (`ai.consistent/reason/trust_score`).
API: `author.trust_score` di `/api/articles` & `/api/articles/{slug}`, `author_trust` di `/api/feed`,
`trust_score` di `/api/penulis/{handle}` & `/api/auth/me`.

---

## 7. Keamanan & batasan yang perlu diketahui

- **Konten di DAG publik tidak bisa ditarik.** "Hapus" berarti menarik dari indeks
  (`status = archived`) dan membangun ulang node indeks. Blok lama tetap ada di IPFS/Storj
  dan tetap valid secara kriptografis — ini konsekuensi desain, bukan bug.
- Kunci privat penulis disimpan terenkripsi XChaCha20-Poly1305 dengan kunci master server.
  Server yang berkompromi bisa menandatangani atas nama penulis; untuk model ancaman tinggi
  gunakan penandatanganan di sisi klien (roadmap).
- Session cookie `HttpOnly; SameSite=Lax`; mutasi API memakai JSON sehingga form lintas-situs
  tidak bisa memicu aksi. Belum ada rate limit / CSRF token eksplisit (tambahkan di depan proxy).
- Login memakai Internet Identity (tanpa password/email/OTP). Server menerima principal dari browser; verifikasi rantai delegasi penuh butuh canister/replika (lihat 6d).
- `STORJ_PUBLIC_BASE` & `IPFS_GATEWAY` hanya untuk tautan baca; verifikasi tidak bergantung
  pada keduanya (hash & tanda tangan selalu dicek).
- `rusqlite` (bukan async): semua query dibungkus `Mutex<Connection>`, cukup untuk satu node redaksi.

---

## 8. Peta jalan (belum dikerjakan)

- Penandatanganan di browser (WebCrypto Ed25519) agar kunci privat tidak pernah menyentuh server.
- Penandatanganan revisi oleh editor kedua (multi-sig) untuk berita kolaboratif.
- Anchor CID indeks ke rantai publik (mis. OP Return / kvstore) untuk bukti waktu terbit.
- Pencarian penuh teks (SQLite FTS5 atas salinan indeks).
- Unggah gambar ke IPFS (saat ini blok `img` memakai URL `https://…`).
- Anti-spam: rate limit, moderasi draf, verifikasi email.
- `graphify` / peta kode otomatis untuk navigasi repo (lihat `docs/PETA-KODE.md` untuk peta manual).

---

## 9. Hosting: GitHub + Netlify

**Penting dipahami dulu:** BitStract adalah satu server **Rust** (Axum) dengan database
**SQLite**, blockstore lokal, dan daemon **IPFS Kubo** — Netlify (hosting statis/serverless)
**tidak bisa menjalankan backend ini**. Jadi arsitektur hosting yang disiapkan repo ini:

```
Browser
  │
  ▼
Netlify  ──(folder web/: HTML + CSS + JS statis, rewrite rute halaman)
  │  /api/*  dan  /ipfs/*  diproxy (netlify.toml)
  ▼
Backend Rust (VPS / Render / Railway / Fly / Koyeb) + volume data/ (SQLite, blocks, CAR, Kubo)
```

Karena proxy berjalan di sisi Netlify, cookie sesi tetap **same-origin** — login Internet
Identity, verifikasi, dan unduhan `.car` bekerja tanpa ubah kode.

### Langkah

1. **Unggah ke GitHub**
   ```bash
   git remote add origin https://github.com/<akun>/<repo>.git
   git push -u origin main
   ```
   Sudah termasuk: `LICENSE` (MIT), `.gitignore` (data/, .env, target/ tidak ikut), CI
   `.github/workflows/ci.yml` (cargo test + cek sintaks JS).

2. **Jalankan backend Rust** di VPS/PaaS pilihanmu (pakai `Dockerfile`, atau `cargo build --release`
   + `./target/release/bitstract`). Cukup set beberapa env:
   - `PORT` (PaaS mengisi otomatis → server bind `0.0.0.0:$PORT`) atau `BITSTRACT_BIND=0.0.0.0:8787`
   - `BITSTRACT_DATA_DIR=/data` → **wajib volume persisten** (SQLite + blockstore + kunci master + node Kubo)
   - opsional: `SITE_NAME`, `BITSTRACT_MASTER_KEY`
   - Catat URL publik backend, mis. `https://bitstract-backend.onrender.com`.

3. **Netlify** — import repo GitHub → Build command **kosong**, Publish directory `web`
   (sudah tertulis di `netlify.toml`). Lalu ganti `GANTI-DENGAN-URL-BACKEND` di `netlify.toml`
   dengan URL backend dari langkah 2. Selesai — Netlify menyajikan UI dan memproxy API.

   Otomatis via GitHub Actions (opsional): isi secret repo `NETLIFY_AUTH_TOKEN` dan
   `NETLIFY_SITE_ID` → workflow `.github/workflows/deploy-netlify.yml` mengunggah folder `web`
   setiap push ke `main`.

### Aplikasi HP (PWA / APK)

- **PWA** sudah aktif (manifest + service worker): buka situs HTTPS → Chrome ⋮ → *Install app*.
- **APK** bisa dibangun dari GitHub: tab **Actions → Build APK Android → Run workflow**,
  isi URL situs; APK debug ada di Artifacts (pembungkus WebView Capacitor di folder `mobile/`).
- Panduan lengkap: [`docs/MOBILE.md`](docs/MOBILE.md).

### Alternatif: satu server tanpa Netlify

Kalau tidak butuh CDN Netlify, server Rust sudah melayani halaman + API + aset sekaligus:
arahkan domain ke port 8787 (di belakang reverse proxy Nginx/Caddy untuk HTTPS). Ini paling
sederhana dan semua fitur (IPFS, verifikasi, `/ipfs/{cid}`) langsung aktif.

### Catatan gateway IPFS lokal & NAT

- Setiap blok bisa dibuka lewat `GET /ipfs/{cid}` (tampilan DAG-JSON rapi) atau
  `/ipfs/{cid}?format=raw` (dag-cbor mentah).
- Node Kubo lokal umumnya berada di belakang NAT sehingga gateway publik (ipfs.io / dweb.link)
  sering menjawab `No providers found`. Konten tetap terpin di node kamu, dan verifikasi publik
  berjalan lewat halaman Verifikasi, berkas `.car`, atau `/ipfs/{cid}`. Untuk cermin publik,
  jalankan node di server dengan port 4001 terbuka atau pakai pinning service.
