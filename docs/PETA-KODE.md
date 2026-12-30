# Peta kode BitStract

Dibuat manual untuk navigasi cepat (pengganti/ pelengkap `graphify`). Format:
`berkas: simbol — fungsi`. Cari di sini dulu sebelum membaca file utuh.

## Alur utama (call graph singkat)

```
browser ──▶ api::router
              ├─ POST /api/auth/register ─▶ auth::hash_password, crypto::new_keypair,
              │                              crypto::seal, db::create_user, db::create_session
              ├─ POST /api/articles ──────▶ content::slugify/validate_input,
              │                              content::build_article (crypto::sign) [cid, bytes]
              │                              ─▶ BlockStore::put_verified ─▶ db::insert_article/revision
              ├─ PUT  /api/articles/{slug} ▶ content::build_article (prev = head lama)
              └─ POST /api/articles/{slug}/publish
                        └─ publish::publish_article
                               ├─ BlockStore::collect_dag ─▶ BlockStore::car_of (car::write)
                               ├─ publish::rebuild_index ─▶ content::build_index
                               ├─ storj::S3Config::put   (SigV4 manual)
                               ├─ ipfs::dag_put / ipfs::pin_add
                               └─ db::log_publish, db::insert_index_head
verifikasi ─┬─ GET  /api/verify/{cid} ─▶ verify::verify_root(StoreSource)
            ├─ POST /api/verify       ─▶ verify::verify_car ─▶ car::read ─▶ verify_root(MemorySource)
            └─ bin/verify.rs           ─▶ sama seperti di atas, atau verify::prefetch_gateway
```

## Data & CID

- `src/cbor.rs`
  - `encode`, `decode` — DAG-CBOR kanonik (urutan kunci dijamin `serde_ipld_dagcbor`).
  - `cid_of_bytes`, `put`, `parse_cid`, `sha256`, `sha256_hex`.
  - `map/s/n/list/bytes` — pembangun `Ipld`; `collect_links` — semua Link rekursif.
  - `ipld_to_json` (Link → `{"link":…}`, bytes → `{"bytes":…}`), `json_to_ipld` (kebalikannya).
- `src/content.rs`
  - `T_ARTICLE = "bs.article/1"`, `T_INDEX = "bs.index/1"`.
  - `validate_input` (batas judul/dek/tag/blok, tolak skema `javascript:`), `slugify`, `valid_slug`.
  - `build_article` — susun map, tanda tangani `content::signed_payload` (node tanpa `sig`), kembalikan `(Cid, bytes)`.
  - `verify_article_node`, `read_article` → `ArticleDoc` (dipakai API), `build_index`, `read_index`.
  - `AuthorRef::to_ipld/from_ipld`.
- `src/car.rs` — `write(roots, blocks)`, `read(bytes)`; varint internal `write_varint/read_varint`.

## Penyimpanan

- `src/store.rs` — `BlockStore::{new, put, put_verified, get, has, collect_dag, car_of}`.
  Layout: `data/blocks/<2 karakter>/<cid>.blk`.
- `src/db.rs` — `open`, `migrate`; pengguna: `find_user_by_login/handle/id`, `create_user`,
  `list_users`, `update_user_moderation`; sesi: `create_session`, `session_user`,
  `delete_session`, `purge_expired_sessions`; artikel: `insert_article`, `update_article_head`,
  `set_article_status`, `get_article`, `list_articles` (filter dinamis), `published_heads`,
  `slug_taken`; revisi: `insert_revision`, `list_revisions`, `get_revision`;
  lain: `log_publish`, `recent_feed`, `insert_index_head`, `latest_index_head`, `stats`.
  Skema: `migrations/schema.sql`.
- `src/storj.rs` — `S3Config::{from_env, put, authorization}` (SigV4), `utc_parts_now`, `civil_from_days`.
- `src/ipfs.rs` — `dag_put` (multipart ke `/api/v0/dag/put`), `pin_add`, `fetch_block` (gateway `?format=raw`).

## Verifikasi

- `src/verify.rs`
  - `BlockSource` trait → `StoreSource`, `MemorySource`.
  - `verify_root(src, &root)` — BFS DAG, cek hash tiap blok, cabang `verify_article_chain`
    (sig + rantai `prev`) atau `verify_index` (head ada & bertanda tangan).
  - `verify_car(bytes)` — baca CAR, tolak record yang CID-nya tidak cocok.
  - `prefetch_gateway(client, gateway, &root)` — ambil DAG via gateway (CLI, maks 512 blok).
  - `Report`, `Check`, `SigInfo`, `ChainStep`, `Summary` — bentuk JSON laporan.

## HTTP & halaman

- `src/api.rs`
  - `router(state)` — semua route `/api/*` + halaman `/`, `/berita/{slug}`, `/penulis/{handle}`,
    `/verifikasi`, `/dashboard`, `/masuk`, `/daftar`, `nest_service("/assets")`, fallback 404.
  - Helper: `session_user`, `require_user`, `require_admin`, `can_edit`, `unique_slug`,
    `load_author_secret`, `author_ref`, `user_json`, `article_json`, `ok_json`.
  - Handler: `health`, `get_config`, `stats`, `feed`, `register`, `login`, `logout`, `me`,
    `list_articles`, `get_article`, `create_article`, `update_article`, `publish_article`,
    `archive_article`, `delete_article`, `article_history`, `get_revision`, `article_car`,
    `verify_cid`, `verify_car`, `get_block`, `admin_users`, `admin_update_user`, `serve_page`, `not_found`.
- `src/state.rs` — `AppState { cfg, db: Mutex<Connection>, store, http }`, `AppState::conn()`.
- `src/error.rs` — `AppError::{bad, unauthorized, forbidden, not_found, conflict, internal}`, `ApiResult`.
- `src/auth.rs` — `hash_password`, `verify_password`, `new_session_token`, `session_cookie`,
  `clear_cookie`, `token_from_headers`, `valid_handle/email/password`, `normalize_tags`.
- `src/config.rs` — `Config::from_env`, `load_or_create_master`, `car_dir`, `has_storj`, `has_ipfs`.
- `src/publish.rs` — `now_secs`, `rebuild_index`, `publish_article` → `PublishOutcome`, `TargetResult`.
- `src/bin/server.rs` — `main` (init tracing, cfg, store, db, http client, serve), `bootstrap_admin`, `shutdown_signal`.
- `src/bin/verify.rs` — `parse_args`, `run`, `print_human`, `print_help`.

## Frontend

- `web/assets/js/common.js` — `el`, `appendChildren`, `api`, `ApiError`, format tanggal,
  `shortCid`, `safeUrl`, `toast`, `copyText`, `cidChip`, `statusBadge`, `initSite`,
  `renderBlocks`, `renderVerifyReport`.
- `web/assets/js/home.js` — `leadStory`, `storyCard`, `chronoRow`, `renderRail` (+ pencarian, statistik, kronik bit).
- `web/assets/js/article.js` — `render(article, data, viewingRev)`: kepala artikel, badan,
  tag, panel verifikasi, riwayat revisi, tombol unduh/verifikasi ulang/gateway.
- `web/assets/js/editor.js` — `state`, `showArticles`, `openEditor`, `renderBlocksEditor`,
  `collectPayload`, `saveDraft`, `renderPublishOutcome`, `showUsers`, `publishFromList`, `archive`.
- `web/assets/js/dag.js` — `renderDagGraph(host, graph)`: peta gelembung interaktif (force-directed, canvas 2D) — `tick()` fisika, `draw()` gambar, drag/pan/zoom/hover/klik, panel info; mengembalikan handle `{destroy}`.
- `src/graph.rs` — `build(src, &root) -> DagGraph` (simpul `index`/`article`/`missing`, sisi `prev`/`articles`/`link`, batas `MAX_NODES = 160`); endpoint `GET /api/dag/{cid}` (pakai `index` untuk indeks terakhir).
- `web/assets/js/verify.js` — `runVerify`, `showReport`, `showGraph`; tombol “Graf indeks terbit”.
- `web/assets/js/auth.js` — submit formulir masuk/daftar (register → arahkan ke `/verifikasi-email` bila perlu; login 403 `email_unverified` → tautan verifikasi).
- `web/assets/js/verify-email.js` — halaman input OTP + kirim ulang kode.
- `src/mail.rs` — `send_otp()` (mode `log` / ketik SMTP via lettre), `send_smtp()`.
- `db.rs` bagian OTP: `insert_email_code`, `latest_email_code`, `bump_email_code_attempts`, `mark_email_code_used`, `set_email_verified`, `find_user_by_email`; `crypto::otp6`, `crypto::otp_hash`.
- `api.rs` bagian auth: `register`, `login`, `verify_email`, `resend_code` (konstanta `OTP_TTL_SECS`, `OTP_MAX_ATTEMPTS`, `OTP_RESEND_COOLDOWN_SECS`).

## "Kalau mau ubah X, sentuh Y"

| Ingin mengubah | Berkas |
|---|---|
| bentuk node / field baru di artikel | `content.rs` (`build_article`, `read_article`), naikkan versi `v`/`t` |
| batas panjang judul/body/tag | `content.rs::validate_input` |
| jenis blok baru di editor & render | `content.rs::ALLOWED_KINDS`, `common.js::renderBlocks`, `editor.js::KINDS` |
| tampilan masthead / nav | `common.js::mastheadNodes` + `bitstract.css` bagian Masthead/Nav |
| tampilan panel verifikasi | `common.js::renderVerifyReport` + CSS `.verify-panel` |
| tambah target penyimpanan baru | `src/` modul baru + `publish.rs` (blok `match`), `settings.rs` |
| setelan IPFS/Storj (UI vs DB vs env) | `settings.rs`, handler `admin_*_settings` di `api.rs`, `editor.js::showSettings` |
| node IPFS otomatis (unduh/init/daemon Kubo) | `ipfs_node.rs` (`Manager::ensure`, `install_kubo`, `spawn_daemon`) |
| daftar rubrik tetap | `content.rs::SECTIONS`, `db.rs::normalize_sections`, `config.sections` → `common.js`/`editor.js` |
| visualisasi graf Merkle DAG | `graph.rs` (data), `api.rs::dag_graph` (endpoint), `dag.js::renderDagGraph` (SVG), `verify.js::showGraph` (pemicu) |
| pola sensitif gerbang pra-terbit | `inspect.rs::scan_text` + daftar `TOKEN_PREFIXES` / `CREDENTIAL_KEYWORDS`, tes di bawahnya |
| tampilan gerbang pra-terbit | `editor.js::renderGate` + CSS `.gate` |
| aturan verifikasi baru | `verify.rs::verify_root` / `verify_article_chain` + tes di bawahnya |
| skema database | `migrations/schema.sql` + fungsi di `db.rs` |
| rute/halaman baru | `api.rs::router` + berkas di `web/` |
