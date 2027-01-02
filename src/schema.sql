PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS users (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  handle        TEXT NOT NULL UNIQUE,
  name          TEXT NOT NULL,
  email         TEXT NOT NULL UNIQUE,
  role          TEXT NOT NULL DEFAULT 'user',      -- admin | editor | user
  status        TEXT NOT NULL DEFAULT 'active',    -- active | suspended
  bio           TEXT NOT NULL DEFAULT '',
  pass_hash     TEXT NOT NULL,
  pubkey        TEXT NOT NULL,                     -- hex 32 byte Ed25519 public key
  enc_key       TEXT NOT NULL,                     -- hex(nonce24 || ciphertext) kunci privat terenkripsi
  created_at    INTEGER NOT NULL,
  email_verified INTEGER NOT NULL DEFAULT 0,
  google_sub    TEXT,                                    -- lama (tidak dipakai lagi)
  icp_principal TEXT,                                    -- principal Internet Identity (login ICP)
  privy_did     TEXT,                                    -- DID Privy (login email OTP lewat Privy)
  username_set  INTEGER NOT NULL DEFAULT 0,              -- 1 = user sudah mengisi username sendiri
  trust_score   INTEGER NOT NULL DEFAULT 0               -- skor kepercayaan (0 awal, -1 per inkonsistensi AI)
);

-- Kode OTP verifikasi email (disimpan sebagai hash, bukan kode mentah).
CREATE TABLE IF NOT EXISTS email_codes (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  email       TEXT NOT NULL,
  code_hash   TEXT NOT NULL,
  purpose     TEXT NOT NULL DEFAULT 'verify',
  attempts    INTEGER NOT NULL DEFAULT 0,
  used        INTEGER NOT NULL DEFAULT 0,
  created_at  INTEGER NOT NULL,
  expires_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_email_codes_user ON email_codes(user_id, purpose);

-- Token API per akun (untuk otomatisasi). Disimpan sebagai hash; plaintext hanya tampil sekali.
CREATE TABLE IF NOT EXISTS api_tokens (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id       INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  name          TEXT NOT NULL,
  token_hash    TEXT NOT NULL UNIQUE,
  prefix        TEXT NOT NULL,
  created_at    INTEGER NOT NULL,
  last_used_at  INTEGER
);
CREATE INDEX IF NOT EXISTS idx_api_tokens_user ON api_tokens(user_id);

CREATE TABLE IF NOT EXISTS sessions (
  token       TEXT PRIMARY KEY,
  user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at  INTEGER NOT NULL,
  expires_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS articles (
  slug          TEXT PRIMARY KEY,
  author_id     INTEGER NOT NULL REFERENCES users(id),
  status        TEXT NOT NULL DEFAULT 'draft',     -- draft | published | archived
  head_cid      TEXT NOT NULL,
  rev           INTEGER NOT NULL DEFAULT 1,
  title         TEXT NOT NULL,
  dek           TEXT NOT NULL DEFAULT '',
  section       TEXT NOT NULL DEFAULT 'Umum',
  tags          TEXT NOT NULL DEFAULT '[]',        -- JSON array string
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL,
  published_at  INTEGER
);

CREATE TABLE IF NOT EXISTS revisions (
  cid         TEXT PRIMARY KEY,
  slug        TEXT NOT NULL,
  seq         INTEGER NOT NULL,
  parent_cid  TEXT,
  author_id   INTEGER NOT NULL,
  created_at  INTEGER NOT NULL,
  note        TEXT NOT NULL DEFAULT '',
  size        INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_revisions_slug ON revisions(slug, seq);

CREATE TABLE IF NOT EXISTS publish_log (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  cid     TEXT NOT NULL,
  target  TEXT NOT NULL,                           -- storj | ipfs | index | car
  status  TEXT NOT NULL,                           -- ok | skip | err
  detail  TEXT NOT NULL DEFAULT '',
  ts      INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS index_heads (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  cid         TEXT NOT NULL,
  updated_at  INTEGER NOT NULL
);

-- Pengaturan runtime (IPFS/Storj) yang bisa diubah dari UI tanpa menyentuh .env.
-- Nilai string kosong berarti "sengaja dimatikan".
CREATE TABLE IF NOT EXISTS settings (
  k           TEXT PRIMARY KEY,
  v           TEXT NOT NULL,
  updated_at  INTEGER NOT NULL
);

-- Hasil pemeriksaan konsistensi AI tiap terbitan.
CREATE TABLE IF NOT EXISTS ai_checks (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  slug        TEXT NOT NULL,
  cid         TEXT NOT NULL,
  author_id   INTEGER NOT NULL,
  consistent  INTEGER NOT NULL,
  reason      TEXT NOT NULL DEFAULT '',
  model       TEXT NOT NULL DEFAULT '',
  created_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ai_checks_author ON ai_checks(author_id, created_at);

-- Pasangan berita yang ditemukan bertentangan oleh AI. Dipakai supaya temuan yang
-- sama tidak dihitung dua kali saat berita diperiksa ulang, dan kedua sisi ditandai.
CREATE TABLE IF NOT EXISTS inconsistencies (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  slug_a      TEXT NOT NULL,
  slug_b      TEXT NOT NULL,
  reason      TEXT NOT NULL DEFAULT '',
  created_at  INTEGER NOT NULL,
  UNIQUE(slug_a, slug_b)
);
CREATE INDEX IF NOT EXISTS idx_inconsistencies_a ON inconsistencies(slug_a);
CREATE INDEX IF NOT EXISTS idx_inconsistencies_b ON inconsistencies(slug_b);
