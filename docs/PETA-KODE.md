# Peta kode BitStract

Dibuat manual untuk navigasi cepat. Format: `berkas: simbol - fungsi`.
Cari di sini dulu sebelum membaca berkas utuh.

## Alur utama (call graph singkat)

```
browser ──▶ api::router
              ├─ POST /api/auth/icp ─────────▶ principal Internet Identity → db::find_user_by_icp /
              │                                 db::create_user (kunci Ed25519 baru, principal pertama = admin)
              │                                 ─▶ auth::new_session_token, auth::session_cookie, db::create_session
              ├─ POST /api/auth/username ────▶ db::update_username (wajib sebelum tulis/terbit/token)
              ├─ POST /api/articles ─────────▶ content::slugify/validate_input,
              │                                 content::build_article (crypto::sign) [cid, bytes]
              │                                 ─▶ BlockStore::put_verified ─▶ db::insert_article/revision
              ├─ PUT  /api/articles/{slug} ──▶ content::build_article (prev = head lama)
              └─ POST /api/articles/{slug}/publish
                        ├─ inspect::inspect (gerbang pra-terbit; 409 needs_ack bila berisiko tinggi)
                        └─ publish::publish_article
                               ├─ BlockStore::collect_dag ─▶ BlockStore::car_of (car::write)
                               ├─ publish::rebuild_index ─▶ content::build_index
                               ├─ ipfs_node::Manager::ensure ─▶ Kubo (dag/put + pin)
                               ├─ storj::S3Config::put (opsional, SigV4 manual)
                               └─ ai::check_consistency (skor kepercayaan) ─▶ db::log_publish, db::insert_index_head
verifikasi ─┬─ GET  /api/verify/{cid} ─▶ verify::verify_root(StoreSource)
            ├─ POST /api/verify       ─▶ verify::verify_car ─▶ car::read ─▶ verify_root(MemorySource)
            └─ bin/verify.rs           ─▶ sama seperti di atas, atau verify::prefetch_gateway
graf DAG    ─┬─ GET /api/dag/{cid}     ─▶ graph::build (+ simpul akun via api::dag_graph)
             ├─ GET /api/dag/authors   ─▶ graph::build_author_graph  (akun → versi 1 → versi 2 → …)
             └─ GET /ipfs/{cid}        ─▶ api::ipfs_get (gateway lokal: DAG-JSON / ?format=raw)
```

## Data & CID

- `src/cbor.rs` - `encode`, `decode` (DAG-CBOR kanonik), `cid_of_bytes`, `put`, `parse_cid`,
  `sha256`, `sha256_hex`, `map/s/n/list/bytes`, `collect_links`, `ipld_to_json`, `json_to_ipld`.
- `src/content.rs` - `T_ARTICLE = "bs.article/1"`, `T_INDEX = "bs.index/1"`, `T_AUTHOR = "bs.author/1"`.
  `validate_input` (batas judul/dek/tag/blok, tolak skema `javascript:`), `slugify`, `valid_slug`,
  `SECTIONS` (AI, Ekonomi, Crypto, Umum), `build_article`, `verify_article_node`, `read_article`
  → `ArticleDoc`, `build_index`, `read_index`, `author_identity` (kode akun = CID `bs.author/1`).
- `src/car.rs` - `write(roots, blocks)`, `read(bytes)`; varint internal `write_varint/read_varint`.

## Penyimpanan

- `src/store.rs` - `BlockStore::{new, put, put_verified, get, has, collect_dag, car_of}`.
  Layout: `data/blocks/<2 karakter>/<cid>.blk`.
- `src/db.rs` - `open`, `migrate`, `normalize_sections`; pengguna: `find_user_by_icp_principal`,
  `find_user_by_handle/id/login/email`, `create_user`, `set_username`, `link_icp_principal`,
  `list_users`, `update_user_moderation`, `add_trust_delta`, `user_trust_score`;
  sesi: `create_session`, `session_user`, `delete_session`, `purge_expired_sessions`;
  token API: `create_api_token`, `list_api_tokens`, `delete_api_token`, `user_by_api_token`;
  artikel: `insert_article`, `update_article_head`, `set_article_status`, `get_article`,
  `list_articles`, `published_heads`, `published_slugs_in_section`, `slug_taken`;
  revisi: `insert_revision`, `list_revisions`, `get_revision`; AI: `insert_ai_check`,
  `author_previous_articles`; lain: `log_publish`, `recent_feed`, `insert_index_head`,
  `latest_index_head(s)`, `stats`, `authors_overview`, `count_users`.
  Skema: `src/schema.sql` (di-`include_str!`).
- `src/settings.rs` - `load` → `RuntimeSettings` (ipfs_api, ai_*, storj opsional), `save_ipfs`,
  `save_ai`, `save_storj`, `admin_json` (secret tidak dikirim balik), `effective/get_raw/set_raw`.
- `src/storj.rs` - `S3Config::{from_env, put, authorization}` (SigV4), `utc_parts_now`, `civil_from_days`.
- `src/ipfs.rs` - `dag_put` (multipart ke `/api/v0/dag/put`), `pin_add`, `ping`, `fetch_block`.
- `src/ipfs_node.rs` - `Manager::ensure`: cek RPC → unduh Kubo resmi (SHA-512) → `ipfs init` →
  `ipfs daemon` (native Windows/Linux/macOS); `spawn_daemon`, `stop`; `default_api()`.

## Verifikasi, graf, gerbang, AI

- `src/verify.rs` - `BlockSource` trait → `StoreSource`, `MemorySource`; `verify_root` (cek hash tiap
  blok, tanda tangan, rantai `prev`, indeks), `verify_car`, `prefetch_gateway`; `Report`, `Check`,
  `SigInfo`, `ChainStep`.
- `src/graph.rs` - `build(src, &root)` (`DagGraph`: node `index`/`author`/`article`/`missing`, edge
  `author-article`/`rev-next`/`articles`/`link`, batas `MAX_NODES = 160`), `build_index_graph`,
  `build_author_graph(seeds)`.
- `src/inspect.rs` - `inspect(state, slug)` + `scan_text` (pola kunci privat, token, email, telepon, NIK).
- `src/ai.rs` - `blocks_text`, `check_consistency` (OpenAI-compatible; default gratis Pollinations).

## HTTP & server

- `src/api.rs` - `router(state)` semua route `/api/*`, `/ipfs/{cid}`, halaman `/`, `/berita/{slug}`,
  `/penulis/{handle}`, `/verifikasi`, `/dashboard`, `/masuk`, `/daftar`, `/atur-username`,
  `nest_service("/assets")`, fallback 404, `Cache-Control: no-cache`.
  Helper: `session_user`, `require_user`, `require_username`, `require_admin`, `can_edit`,
  `unique_slug`, `load_author_secret`, `article_json`, `cover_image` (gambar pertama utk daftar),
  `ok_json`. Handler: `health`, `get_config`, `stats`, `feed`, `icp_login`, `set_username`,
  `logout`, `me`, `list_tokens`, `create_token`, `delete_token`, `list_articles`, `get_article`,
  `create_article`, `update_article`, `delete_article`, `article_history`, `get_revision`,
  `publish_article`, `inspect_article`, `archive_article`, `article_car`, `verify_cid`, `verify_car`,
  `dag_graph`, `dag_authors`, `ipfs_get`, `get_block`, `authors_overview`, `penulis_profile`,
  `admin_users`, `admin_update_user`, `admin_get_settings`, `admin_put_settings`,
  `admin_test_settings`, `admin_sync_storj`, `run_ai_check`.
- `src/state.rs` - `AppState { cfg, db: Mutex<Connection>, store, http, ipfs_node }`, `AppState::conn()`.
- `src/error.rs` - `AppError::{bad, unauthorized, forbidden, not_found, conflict, internal}`, `ApiResult`.
- `src/auth.rs` - `new_session_token`, `session_cookie`, `clear_cookie`, `token_from_headers`,
  `normalize_tags` (cookie `HttpOnly; SameSite=Lax`, `Secure` di HTTPS).
- `src/config.rs` - `Config::from_env` (bind dari `BITSTRACT_BIND`, atau `0.0.0.0:$PORT` untuk PaaS),
  `load_or_create_master`, `car_dir`, `sanity_check`.
- `src/publish.rs` - `now_secs`, `rebuild_index`, `publish_article` → `PublishOutcome`, `TargetResult`.
- `src/bin/server.rs` - `main` (+ worker AI latar), `shutdown_signal`.
- `src/bin/verify.rs` - `parse_args`, `run`, `print_human`, `print_help`.

## Frontend (`web/`)

- Halaman: `index.html` (beranda/kategori/penulis/cari), `berita.html`, `verifikasi.html`,
  `dashboard.html`, `masuk.html`, `atur-username.html`, `daftar.html` (redirect ke `/masuk`).
- `web/assets/js/common.js` - `el`, `api`, `ApiError`, `shortCid`, `safeUrl`, `toast`, `copyText`,
  `cidChip`, `trustTag` (tag `kepercayaan N`), `statusBadge`, `initSite`, `mastheadNodes`,
  `renderBlocks`, `renderVerifyReport(host, report, {showChain, showVerdict})`, footer/tabbar.
- `web/assets/js/home.js` - `leadStory`, `storyCard`, `chronoRow(item, i, withThumb)` (nomor kiri,
  foto + judul, waktu kanan), `renderRail`; filter kategori `?kategori=`, pencarian `?q=`, `/penulis/:handle`.
- `web/assets/js/article.js` - `render(article, data, viewingRev, report)`: kepala artikel + badge
  Terverifikasi di byline, badan, tag, panel verifikasi ringkas + `<details>` bukti, riwayat versi,
  "Baca berikutnya". Tanpa tombol ubah (edit hanya di Meja Redaksi).
- `web/assets/js/editor.js` - Meja Redaksi: `showArticles`, `openEditor`, `renderBlocksEditor`,
  `collectPayload`, `saveDraft`, `renderPublishOutcome`, `openPublishGate`/`renderGate` (gerbang
  pra-terbit 409 `needs_ack`), `showSettings` (IPFS, AI, Storj opsional), `showTokens`, `showUsers`.
- `web/assets/js/dag.js` - `renderDagGraph(host, graph)`: peta gelembung interaktif (force-directed,
  canvas 2D) - `tick()` fisika, `draw()`, drag/pan/zoom/hover/klik, kartu info overlay di dalam
  kanvas (pojok kiri-bawah), pil judul; mengembalikan `{destroy}`.
- `web/assets/js/verify.js` - `runVerify`, `showReport`, `showGraph`, tombol "Graf indeks terbit".
- `web/assets/js/auth.js` - login Internet Identity (SDK ICP lokal di `web/assets/vendor/icp-auth-client.js`).
- `web/assets/js/username.js` - formulir `/atur-username`.
- `web/assets/css/bitstract.css` - tema broadsheet (terang/gelap via `prefers-color-scheme`),
  masthead + logo (`/assets/img/logo-bitstract.png`, favicon `/assets/img/favicon.png`).

## "Kalau mau ubah X, sentuh Y"

| Ingin mengubah | Berkas |
|---|---|
| bentuk node / field baru di artikel | `content.rs` (`build_article`, `read_article`), naikkan versi `t` |
| batas panjang judul/body/tag | `content.rs::validate_input` |
| jenis blok baru di editor & render | `content.rs::ALLOWED_KINDS`, `common.js::renderBlocks`, `editor.js::KINDS` |
| tampilan masthead / nav / logo | `common.js::mastheadNodes` + `bitstract.css` bagian Masthead/Nav |
| tampilan panel verifikasi | `common.js::renderVerifyReport` + CSS `.verify-panel`/`.stamp` |
| daftar kategori (foto & waktu) | `home.js::chronoRow` + CSS `.chrono__row--thumb` |
| tambah target penyimpanan baru | modul baru di `src/` + `publish.rs`, `settings.rs` |
| setelan IPFS/AI/Storj (UI vs DB vs env) | `settings.rs`, handler `admin_*_settings`, `editor.js::showSettings` |
| node IPFS otomatis (unduh/init/daemon Kubo) | `ipfs_node.rs` (`Manager::ensure`, `install_kubo`, `spawn_daemon`) |
| daftar kategori tetap | `content.rs::SECTIONS`, `config.sections` → `common.js`/`editor.js` |
| visualisasi graf Merkle DAG | `graph.rs` (data), `api.rs::dag_graph`/`dag_authors`, `dag.js::renderDagGraph` |
| pola sensitif gerbang pra-terbit | `inspect.rs::scan_text` + tes di bawahnya |
| aturan verifikasi baru | `verify.rs::verify_root` / `verify_article_chain` + tes |
| skema database | `src/schema.sql` + fungsi di `db.rs` |
| rute/halaman baru | `api.rs::router` + berkas di `web/` + (`netlify.toml` bila perlu rewrite) |
| hosting / deploy | `netlify.toml`, `Dockerfile`, `.github/workflows/*.yml`, README §9 |
