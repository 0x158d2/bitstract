# BitStract

CMS media berita yang isinya bisa dicek siapa pun. Tiap artikel disimpan sebagai blok IPLD DAG-CBOR, ditandatangani penulisnya pakai Ed25519, lalu diberi alamat CID dari sha256. Riwayat perubahannya nyambung sebagai DAG lewat tautan `prev`, jadi versi lama nggak bisa hilang diam-diam. Saat terbit, blok dan arsip CAR-nya ikut dikirim ke IPFS, dan siapa pun bisa memeriksa keasliannya tanpa percaya ke server ini.

- Backend: Rust (Axum + Tokio), database SQLite lewat `rusqlite`
- Tampilan: HTML, CSS, dan JS modul biasa. Nggak ada framework, nggak ada build step
- Alat cek publik: CLI `bitstract-verify` dan halaman `/verifikasi`

## Isi repo

```
src/         server Rust (API, verifikasi, graf DAG, IPFS, AI check, dll)
web/         halaman HTML, CSS, JS, ikon, service worker PWA
mobile/      pembungkus APK pakai Capacitor
docs/        peta kode dan panduan mobile
netlify.toml konfigurasi Netlify (frontend + proxy ke backend)
Dockerfile   untuk hosting backend di VPS/Render/Railway/Fly
.github/     workflow CI, deploy Netlify, build APK
```

## Cara kerjanya

Tulis sampai terbit alurnya begini:

1. `POST /api/articles` bikin node `bs.article/1` versi 1 (`prev: null`), ditandatangani kunci penulis, lalu bloknya disimpan di `data/blocks/<2 huruf>/<cid>.blk`. Statusnya masih draf.
2. `PUT /api/articles/:slug` bikin versi berikutnya. Nomor versi naik, `prev` menunjuk CID sebelumnya, ditandatangani ulang. Rantai versi inilah DAG-nya.
3. `POST /api/articles/:slug/publish` jalan satu klik:
   - konten dicek dulu di gerbang pra-terbit (lihat bagian bawah)
   - semua blok versi dikumpulkan, terus diekspor jadi `data/car/<slug>-<12 karakter CID>.car`
   - node indeks `bs.index/1` dibangun ulang dari semua berita yang terbit
   - blok dikirim ke Kubo (`dag/put`, CID dicek cocok, lalu `pin/add`)
   - Storj opsional, kalau memang diatur saja
   - hasilnya dicatat di `publish_log`
   - AI pemeriksa konsistensi jalan di latar dan bisa nurunin skor kepercayaan penulis

## Format data

### `bs.article/1`

Satu blok dag-cbor kanonik. Isinya kira-kira:

| field | keterangan |
|---|---|
| `t` | selalu `bs.article/1` |
| `slug`, `title`, `dek`, `section`, `tags`, `lang` | metadata berita |
| `body` | daftar blok isi (`p` paragraf, `h2` subjudul, `q` kutipan, `img` gambar, `list`, `code`, `hr`) |
| `author` | `{ handle, name, pubkey }` |
| `rev` | nomor versi, mulai 1 |
| `created` | waktu bikin, detik epoch |
| `prev` | tautan CID versi sebelumnya, atau null |
| `sig` | tanda tangan Ed25519 atas payload tanpa field `sig` |

CID = CIDv1, codec dag-cbor, hash sha256.

### `bs.index/1`

Node indeks berisi daftar `{ slug, head, section }` semua berita yang terbit, plus waktu dibangun. CID indeks berubah tiap ada terbitan, jadi bisa dipakai buat jejak publik.

### `bs.author/1`

Kode akun penulis, dibentuk dari handle dan kunci publiknya. Deterministik, jadi satu akun selalu punya kode yang sama.

### CAR v1

Arsip CAR berisi semua blok satu berita dari versi pertama sampai terakhir. Bisa diunduh dari `/api/articles/{slug}/car` atau lewat tombol di halaman berita.

## Yang dicek waktu verifikasi

1. Keutuhan: sha256 byte blok harus sama dengan CID yang dirujuk, termasuk tiap record di dalam CAR.
2. Tanda tangan: Ed25519 node artikel valid terhadap `author.pubkey`.
3. Rantai versi: `prev` nyambung sampai versi pertama, `rev` turun satu-satu, slug, handle, dan pubkey konsisten, waktu nggak mundur.
4. Indeks: tiap head yang ditunjuk node indeks ada dan tanda tangannya valid.

Kode yang sama (`src/verify.rs`) dipakai di tiga tempat:

- panel verifikasi di halaman berita (`GET /api/verify/{cid}`)
- halaman `/verifikasi`, bisa isi CID atau unggah `.car` (`POST /api/verify`)
- CLI `bitstract-verify`

```bash
bitstract-verify berita.car
bitstract-verify bafybeic... --gateway https://dweb.link
bitstract-verify berita.car --json
# exit 0 artinya sah, 1 tidak sah, 2 salah argumen
```

## Menjalankan

Butuh Rust 1.80 ke atas. Di Windows perlu Build Tools for Visual Studio (MSVC) karena `rusqlite` bundled mengompilasi SQLite dari source. Kalau malas urus itu, pakai WSL, Linux, atau macOS.

```bash
cd BitStract
cp .env.example .env        # opsional, defaultnya sudah jalan
cargo build --release
cargo run --release --bin bitstract
# buka http://127.0.0.1:8787
```

Saat pertama kali jalan:

- `data/master.key` dibuat otomatis. Ini kunci buat enkripsi kunci privat penulis, simpan cadangannya baik-baik.
- Nggak ada akun bawaan. Login dan daftar lewat Internet Identity di `/masuk` (`/daftar` dialihkan ke sana). Principal ICP pertama yang masuk otomatis jadi admin, akun berikutnya jadi user biasa dan wajib isi username dulu di `/atur-username`.

Tes dan CLI:

```bash
cargo test
cargo run --release --bin bitstract-verify -- berkas.car
```

### IPFS selalu aktif

Terbit ke IPFS itu bagian dari cara kerja BitStract, jadi nggak ada opsi buat melewatinya. Waktu start (dan sebelum terbit kalau perlu), server manggil `ipfs_node::Manager::ensure`:

1. Kalau RPC di `IPFS_API` (default `http://127.0.0.1:5001`) sudah jawab, selesai.
2. Kalau alamatnya lokal dan binari `ipfs` belum ada, server unduh rilis resmi Kubo terbaru dari GitHub, cek SHA-512-nya, terus ekstrak ke `data/bin/ipfs(.exe)`.
3. `ipfs init` sekali di `data/ipfs`, matikan AutoTLS, lalu `ipfs daemon` jalan di latar dan ikut berhenti saat server dimatikan.
4. Tiap terbitan: `dag/put` semua blok plus node indeks, CID Kubo dibandingkan dengan CID lokal, lalu `pin/add`.

Kalau langkah 4 gagal, penerbitan ikut gagal dengan pesan yang jelas. Status berita nggak berubah, dan nggak ada yang dilewati diam-diam. Env opsional: `IPFS_BIN` buat nunjuk binari Kubo sendiri, `IPFS_AUTO_INSTALL=0` buat melarang unduh otomatis.

### Storj (opsional)

Storj butuh akun sendiri jadi nggak bisa otomatis. Backend-nya masih ada dan bisa dipakai, tapi menunya sudah nggak muncul di UI Pengaturan. Kalau nanti mau dipakai, isi lewat env `STORJ_*` atau API admin. Secret disimpan terenkripsi pakai kunci master dan nggak pernah dikirim balik ke browser.

### Gateway IPFS lokal

- `GET /ipfs/{cid}` menampilkan blok sebagai DAG-JSON yang rapi, enak dibaca di browser.
- `GET /ipfs/{cid}?format=raw` mengembalikan byte dag-cbor mentah.
- Node Kubo lokal biasanya ada di belakang NAT, jadi gateway publik kayak ipfs.io atau dweb.link sering jawab "No providers found". Itu normal. Konten tetap terpin di node kamu dan verifikasinya bisa lewat halaman Verifikasi, berkas `.car`, atau `/ipfs/{cid}`. Kalau mau cermin publik, jalankan node di server yang port 4001-nya kebuka atau pakai pinning service.

## Konfigurasi (`.env`)

| variabel | default | keterangan |
|---|---|---|
| `BITSTRACT_BIND` | `127.0.0.1:8787` | alamat server |
| `PORT` | kosong | kalau `BITSTRACT_BIND` kosong, server bind ke `0.0.0.0:$PORT` (buat hosting PaaS) |
| `SITE_NAME` | `BitStract` | nama di masthead |
| `BITSTRACT_DATA_DIR` | `./data` | blockstore, CAR, SQLite, master.key |
| `BITSTRACT_WEB_DIR` | `./web` | berkas HTML/CSS/JS |
| `BITSTRACT_MASTER_KEY` | file `data/master.key` | hex 32 byte buat enkripsi kunci privat |
| `BITSTRACT_SESSION_DAYS` | `14` | umur sesi login |
| `IPFS_API` | `http://127.0.0.1:5001` | alamat RPC Kubo, bisa juga diubah dari UI Pengaturan |
| `IPFS_BIN` | dicari otomatis | path binari Kubo kalau nggak mau diunduh ke `data/bin/` |
| `IPFS_AUTO_INSTALL` | `1` | `0` artinya jangan unduh Kubo otomatis |
| `IPFS_GATEWAY` | `https://dweb.link` | gateway buat tautan baca dan CLI |
| `STORJ_*` | kosong | opsional |

Nilai yang ada spasi wajib pakai tanda kutip ganda di `.env`, misalnya `SITE_NAME="Redaksi BitStract"`.

## API ringkas

| metode | path | akses | fungsi |
|---|---|---|---|
| GET | `/api/health` | publik | status server |
| GET | `/api/config` | publik | nama situs, daftar kategori, fitur aktif, gateway |
| GET | `/api/stats` | publik | jumlah berita, versi, akun, CID indeks terakhir |
| GET | `/api/feed?limit=` | publik | berita terbit terbaru |
| POST | `/api/auth/icp` | publik | login Internet Identity: `{principal}` dicari atau dibuat otomatis, lalu cookie sesi dipasang |
| POST | `/api/auth/username` | sesi | simpan username (3-24 karakter `a-z0-9_-`, unik) dan nama tampilan |
| POST | `/api/auth/logout` | sesi | keluar |
| GET | `/api/auth/me` | sesi | profil yang lagi login |
| GET | `/api/articles?section=&q=&penulis=&mine=&status=&limit=&offset=` | publik, sesi buat `mine` | daftar berita. Tiap item ada `image` kalau beritanya punya gambar |
| POST | `/api/articles` | sesi atau Bearer | bikin draf. `?publish=1` langsung terbit, tambah `&acknowledge=1` kalau kontennya ditandai sensitif |
| GET | `/api/tokens` | sesi atau Bearer | daftar token API |
| POST | `/api/tokens` | sesi atau Bearer | bikin token API (ditampilkan sekali) |
| DELETE | `/api/tokens/{id}` | sesi atau Bearer | cabut token API |
| GET | `/api/articles/{slug}` | publik, draf cuma penulis atau admin | isi berita, riwayat versi, laporan verifikasi |
| PUT | `/api/articles/{slug}` | penulis atau admin | bikin versi baru yang ditandatangani |
| POST | `/api/articles/{slug}/publish` | penulis atau admin | gerbang pra-terbit, lalu indeks, CAR, IPFS, dan Storj kalau diatur |
| POST | `/api/articles/{slug}/inspect` | penulis atau admin | ringkasan unggahan dan pemindaian pola sensitif |
| POST | `/api/articles/{slug}/archive` | penulis atau admin | tarik dari indeks |
| DELETE | `/api/articles/{slug}` | admin | arsipkan (hapus lunak) |
| GET | `/api/articles/{slug}/history` | publik | daftar versi dan status tanda tangan |
| GET | `/api/articles/{slug}/revisions/{cid}` | publik | isi versi tertentu |
| GET | `/api/articles/{slug}/car` | publik | unduh CAR v1 rantai versi |
| GET | `/api/verify/{cid}` | publik | verifikasi dari blockstore lokal |
| POST | `/api/verify` | publik | badan request berisi berkas `.car` (maks 8 MB) |
| GET | `/api/blocks/{cid}` | publik | blok dag-cbor mentah |
| GET | `/ipfs/{cid}` | publik | gateway lokal, DAG-JSON rapi atau `?format=raw` |
| GET | `/api/authors?section=` | publik | daftar penulis dan berita terbitnya |
| GET | `/api/penulis/{handle}` | publik | profil penulis, sidik kunci, skor kepercayaan |
| GET | `/api/dag/{cid}` | publik | graf DAG dari sebuah CID. Kalau root-nya artikel, simpul akun penulis ikut di depan |
| GET | `/api/dag/authors?section=` | publik | graf penulis: akun, berita, lalu rantai versi |
| GET | `/api/admin/users` | admin | daftar akun |
| PUT | `/api/admin/users/{id}` | admin | ubah peran atau status akun |
| GET | `/api/admin/settings` | admin | setelan IPFS, AI, Storj (secret nggak pernah dikirim) |
| PUT | `/api/admin/settings` | admin | simpan setelan, secret dienkripsi |
| POST | `/api/admin/settings/test` | admin | uji koneksi `{target:"ipfs"}` atau `{target:"storj"}` |
| POST | `/api/admin/sync/storj` | admin | unggah ulang semua blok, CAR, dan `heads/latest.json` ke Storj |

Peran: `user` bisa nulis dan nerbitin tulisannya sendiri, `editor` sama, `admin` bisa semua plus kelola akun.

## Gerbang pra-terbit

Sebelum blok dikirim keluar, `POST /api/articles/{slug}/inspect` (otomatis jalan waktu tombol Terbitkan ditekan) memeriksa dua hal:

1. Ringkasan yang bakal diunggah: versi, jumlah blok, ukuran, ukuran CAR, jumlah entri indeks, status tiap target.
2. Pola sensitif di judul, dek, kategori, tag, dan seluruh isi:
   - tinggi: penanda kunci privat PEM/PGP, prefix token populer (`AKIA...`, `ghp_...`, `sk-...`, `xoxb-...`, `AIza...`), pola `password = ...` atau `secret: ...`
   - sedang: 16 digit angka berderet (kemungkinan NIK), string acak 40 karakter ke atas
   - info: alamat email dan nomor telepon

Kalau ada temuan tingkat tinggi, `publish` balas 409 dengan `needs_ack: true` plus laporannya. Terbit baru jalan setelah klien kirim `{"acknowledge": true}`. Kalau bersih, terbit jalan satu klik.

Di UI, pengecekan jalan otomatis waktu Terbitkan ditekan. Konten bersih langsung terbit, dan kalau ada temuan berisiko, panel "Pra-terbit, periksa dulu" muncul dengan kotak centang konfirmasi. Pemindaian ini heuristik, gunanya mencegah kebocoran nggak sengaja, bukan jaminan deteksi sempurna.

## Graf DAG (peta gelembung)

Halaman `/verifikasi` menggambar graf Merkle DAG sebagai peta gelembung interaktif di canvas 2D, tanpa pustaka luar:

- tata letaknya disimulasikan (force-directed), gelembung saling tolak dan tertarik ke tautannya, lalu diam sendiri
- gelembung bisa digeser, roda tetikus buat zoom ke arah kursor, seret latar buat pan, klik ganda buat sesuaikan layar
- hover menyorot gelembung dan tautannya, memunculkan pil judul di atasnya, dan mengisi kartu info di pojok kiri bawah ruang graf. Kartu itu tetap nempel setelah kursor pergi, bisa ditutup dengan klik latar atau tombol silang
- klik gelembung artikel buat buka beritanya
- simpul akun pakai warna sorotan, simpul artikel pakai warna tinta, blok hilang putus-putus merah

Graf muncul otomatis setelah verifikasi CID atau CAR, dan tombol "Graf indeks terbit" nampilin pohon indeks ke semua kepala berita beserta rantai versinya. Datanya dari `GET /api/dag/{cid}` (batas 160 simpul, di `src/graph.rs`) dan digambar oleh `web/assets/js/dag.js`. Di halaman berita ada tautan "Buka di halaman verifikasi" ke `/verifikasi?cid=<CID>`, dan graf artikelnya menyertakan simpul akun penulis di depan: akun, versi 1, versi 2, dan seterusnya.

## Login pakai Internet Identity

Nggak ada email, sandi, atau OTP. Login dan daftar jadi satu:

- Browser pakai SDK ICP `@dfinity/auth-client` yang dibundel lokal di `web/assets/vendor/icp-auth-client.js`, jadi nggak butuh CDN.
- Setelah login, principal Internet Identity dikirim ke `POST /api/auth/icp`. Server nyari akun dengan principal itu. Kalau belum ada, akun dibuat otomatis: handle sementara `icp-<8 huruf pertama principal>`, nama `Anggota <...>`, kunci Ed25519 baru buat tanda tangan berita, peran `user`. Principal pertama dapat peran `admin`.
- Sesi pakai cookie HttpOnly. Token API (`Authorization: Bearer bst_...`) tetap ada buat otomatisasi.

Wajib username: akun ICP baru belum punya username. Sebelum isi di `/atur-username`, fitur Tulisan saya, Tulis baru, Terbitkan, dan Token API ditolak 403. Dashboard bakal ngarahin ke `/atur-username` selama username belum diisi.

Catatan: server menerima principal dari browser. Verifikasi rantai delegasi Internet Identity penuh butuh canister atau replika. Cukup buat self-host dan demo, buat produksi ketat verifikasi di canister.

## AI pemeriksa konsistensi dan skor kepercayaan

Diatur di Pengaturan, bagian AI pemeriksa konsistensi (Base URL OpenAI-compatible, model, API key). Defaultnya pakai endpoint gratis tanpa API key, bisa diganti atau dimatikan. Waktu berita terbit, server membandingkan isinya dengan maksimal 3 berita terbit sebelumnya dari penulis yang sama, dan model diminta jawab `{consistent, reason}`. Kalau nggak konsisten, skor kepercayaan penulis turun 1. Tiap pemeriksaan dicatat di tabel `ai_checks`.

Supaya hemat dan fokus, artikel sebelumnya disaring dulu berdasarkan irisan kata kunci (judul, dek, tag), lalu model diminta mencari pertentangan fakta saja (angka, tanggal, nama, jabatan, sikap) dan mengabaikan berita yang topiknya beda. Kalau penyedia AI utama gagal atau kena batas, server otomatis pindah ke daftar penyedia cadangan (bisa diatur di Pengaturan, satu baris `base_url | model | api_key`), lalu ke preset gratis yang aktif lewat env: `GROQ_API_KEY`, `GEMINI_API_KEY`/`GOOGLE_API_KEY`, `CEREBRAS_API_KEY`, `MISTRAL_API_KEY`, `OPENROUTER_API_KEY`, `POLLINATIONS_API_KEY` (nama model bisa diganti lewat `GROQ_MODEL`, `GEMINI_MODEL`, dst). Daftar penyedia gratis yang sah (tanpa reverse-engineering): github.com/cheahjs/free-llm-api-resources. Yang sifatnya g4f/komunitas: github.com/zukixa/cool-ai-stuff, pakai dengan risiko sendiri.

Skor kepercayaan tampil sebagai tag di tiap berita (`kepercayaan 0`, `kepercayaan -1`, dan seterusnya): di beranda, halaman baca, "Baca berikutnya", profil `/penulis/:handle`, dan kartu info simpul di graf. Datanya ada di `author.trust_score` di API artikel, `author_trust` di feed, dan `trust_score` di profil penulis serta `/api/auth/me`.

## Keamanan dan batasan

- Konten di DAG publik nggak bisa ditarik beneran. Arsipkan artinya menarik dari indeks (`status = archived`) dan bangun ulang node indeks. Blok lama tetap ada di IPFS atau Storj dan tetap valid secara kriptografis. Ini konsekuensi desain, bukan bug.
- Admin bisa **Hapus permanen** berita dari Meja Redaksi: baris database, revisi, berkas `.car`, dan blok yang tidak dipakai berita lain dibuang, pin Kubo dilepas, indeks dibangun ulang. Salinan yang sudah tersebar di IPFS publik tetap tidak bisa ditarik.
- Setiap publish menjalankan pembersihan blok lokal otomatis (blok indeks lama dan blok yatim dibuang), jadi storage tidak menumpuk.
- Kunci privat penulis disimpan terenkripsi XChaCha20-Poly1305 pakai kunci master server. Server yang dibobol masih bisa tanda tangan atas nama penulis. Kalau butuh model ancaman lebih tinggi, perlu tanda tangan di sisi klien (masih di roadmap).
- Cookie sesi `HttpOnly; SameSite=Lax`, plus `Secure` kalau lewat HTTPS. Belum ada rate limit atau CSRF token eksplisit, kalau perlu taruh di depan proxy.
- `rusqlite` jalan di dalam `Mutex<Connection>`. Cukup buat satu node redaksi.
- Login pakai Internet Identity, jadi nggak ada password yang disimpan di server.

## Hosting

BitStract itu satu server Rust dengan SQLite dan Kubo IPFS, jadi nggak bisa jalan di hosting statis semacam Netlify atau canister ICP. Yang disiapkan di repo ini:

```
Browser
   |
   v
Netlify (folder web/: HTML, CSS, JS, rewrite rute halaman)
   |  /api/* dan /ipfs/* diproxy lewat netlify.toml
   v
Backend Rust di VPS / Render / Railway / Fly (volume /data buat SQLite, blocks, CAR, Kubo)
```

Karena proxynya di sisi Netlify, cookie sesi tetap same-origin. Login Internet Identity, verifikasi, dan unduhan `.car` jalan tanpa ubah kode.

Langkahnya:

1. Push ke GitHub (sudah ada CI di `.github/workflows/ci.yml`).
2. Jalankan backend pakai `Dockerfile`, atau `cargo build --release` lalu jalanin `./target/release/bitstract`. Env yang perlu: `PORT` (biasanya diisi otomatis sama PaaS) atau `BITSTRACT_BIND=0.0.0.0:8787`, dan `BITSTRACT_DATA_DIR=/data` di volume yang persisten.
3. Import repo di Netlify, build command dikosongkan, publish directory `web` (sudah ada di `netlify.toml`). Ganti `GANTI-DENGAN-URL-BACKEND` dengan URL backend kamu.

Atau lebih simpel: satu server tanpa Netlify. Server Rust sudah melayani halaman, API, dan aset sekaligus. Tinggal arahkan domain ke port 8787 di belakang Nginx atau Caddy buat HTTPS.

## Aplikasi HP (PWA dan APK)

- PWA sudah aktif (manifest, ikon, service worker). Buka situs lewat HTTPS, lalu di Chrome pilih menu Install app.
- APK bisa dibangun dari tab Actions di GitHub: Run workflow "Build APK Android", isi URL situs, lalu unduh `app-debug.apk` di Artifacts. Pembungkusnya Capacitor, ada di folder `mobile/`.
- Panduan lengkapnya di [`docs/MOBILE.md`](docs/MOBILE.md).

## Roadmap

- tanda tangan di browser (WebCrypto Ed25519) supaya kunci privat nggak pernah nyentuh server
- tanda tangan versi oleh editor kedua buat berita kolaboratif
- anchor CID indeks ke rantai publik buat bukti waktu terbit
- pencarian teks penuh pakai SQLite FTS5
- unggah gambar ke IPFS (sekarang blok `img` masih pakai URL `https://...`)
- rate limit dan moderasi buat anti-spam
