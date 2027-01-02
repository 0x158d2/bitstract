//! Lapisan database SQLite (indeks operasional).
//!
//! Database hanya menyimpan *indeks*: pengguna, sesi, status terbit, dan
//! penunjuk ke CID. Isi berita yang sebenarnya selalu berada di blockstore
//! sebagai blok DAG-CBOR content-addressed.

use std::collections::BTreeMap;

use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension, Row};

const SCHEMA: &str = include_str!("schema.sql");

pub fn open(path: &str) -> anyhow::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
    migrate(&conn)?;
    Ok(conn)
}

pub fn migrate(conn: &Connection) -> anyhow::Result<()> {
    conn.execute_batch(SCHEMA)?;
    // Kolom baru untuk database lama: akun yang sudah ada dianggap terverifikasi.
    ensure_column(
        conn,
        "users",
        "email_verified",
        "email_verified INTEGER NOT NULL DEFAULT 1",
    )?;
    ensure_column(conn, "users", "google_sub", "google_sub TEXT")?;
    ensure_column(conn, "users", "icp_principal", "icp_principal TEXT")?;
    ensure_column(
        conn,
        "users",
        "username_set",
        "username_set INTEGER NOT NULL DEFAULT 1",
    )?;
    ensure_column(
        conn,
        "users",
        "trust_score",
        "trust_score INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column(conn, "users", "privy_did", "privy_did TEXT")?;
    conn.execute_batch("CREATE UNIQUE INDEX IF NOT EXISTS idx_users_icp ON users(icp_principal);")?;
    // Akun ICP yang dibuat sebelum fitur username ada masih memakai handle otomatis
    // (icp-xxxxxxxx atau icp-xxxxxxxx-N) → tandai belum mengisi username agar diminta.
    conn.execute(
        "UPDATE users SET username_set = 0
         WHERE username_set = 1 AND icp_principal IS NOT NULL
           AND (handle GLOB 'icp-[a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9]'
             OR handle GLOB 'icp-[a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9]-*')",
        [],
    )?;
    normalize_sections(conn)?;
    backfill_inconsistencies(conn)?;
    Ok(())
}

/// Tambahkan kolom ke tabel lama bila belum ada (SQLite tidak punya ADD COLUMN IF NOT EXISTS).
fn ensure_column(conn: &Connection, table: &str, column: &str, ddl: &str) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    if !names.iter().any(|n| n == column) {
        conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {ddl}"), [])?;
    }
    Ok(())
}

/// Rubrik adalah taksonomi tetap (AI, Ekonomi, Crypto, Umum). Nilai lama yang
/// bukan salah satunya dipindahkan ke "Umum".
pub fn normalize_sections(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE articles SET section = CASE lower(trim(section))
            WHEN 'ai' THEN 'AI'
            WHEN 'ekonomi' THEN 'Ekonomi'
            WHEN 'crypto' THEN 'Crypto'
            ELSE 'Umum' END
         WHERE section NOT IN ('AI', 'Ekonomi', 'Crypto', 'Umum')",
        [],
    )
}

// --- pengguna ---------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct UserRow {
    pub id: i64,
    pub handle: String,
    pub name: String,
    pub email: String,
    pub role: String,
    pub status: String,
    pub bio: String,
    pub pass_hash: String,
    pub pubkey: Vec<u8>,
    pub enc_key: Vec<u8>,
    pub created_at: i64,
    pub email_verified: bool,
    pub google_sub: Option<String>,
    pub icp_principal: Option<String>,
    pub privy_did: Option<String>,
    pub username_set: bool,
    pub trust_score: i64,
}

impl UserRow {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
    pub fn is_active(&self) -> bool {
        self.status == "active"
    }
    pub fn can_write(&self) -> bool {
        self.is_active() && matches!(self.role.as_str(), "admin" | "editor" | "user")
    }
    pub fn pubkey_hex(&self) -> String {
        hex::encode(&self.pubkey)
    }
    pub fn fingerprint(&self) -> String {
        crate::crypto::fingerprint(&self.pubkey)
    }
}

const USER_COLS: &str =
    "id, handle, name, email, role, status, bio, pass_hash, pubkey, enc_key, created_at, email_verified, google_sub, icp_principal, username_set, trust_score, privy_did";

fn map_user(row: &Row<'_>) -> rusqlite::Result<UserRow> {
    Ok(UserRow {
        id: row.get(0)?,
        handle: row.get(1)?,
        name: row.get(2)?,
        email: row.get(3)?,
        role: row.get(4)?,
        status: row.get(5)?,
        bio: row.get(6)?,
        pass_hash: row.get(7)?,
        pubkey: row.get(8)?,
        enc_key: row.get(9)?,
        created_at: row.get(10)?,
        email_verified: row.get::<_, i64>(11).unwrap_or(1) != 0,
        google_sub: row.get::<_, Option<String>>(12).unwrap_or(None),
        icp_principal: row.get::<_, Option<String>>(13).unwrap_or(None),
        username_set: row.get::<_, i64>(14).unwrap_or(1) != 0,
        trust_score: row.get::<_, i64>(15).unwrap_or(0),
        privy_did: row.get::<_, Option<String>>(16).unwrap_or(None),
    })
}

pub fn count_users(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
}

pub fn find_user_by_login(conn: &Connection, login: &str) -> rusqlite::Result<Option<UserRow>> {
    let sql = format!(
        "SELECT {USER_COLS} FROM users WHERE lower(email) = lower(?1) OR lower(handle) = lower(?1) LIMIT 1"
    );
    conn.query_row(&sql, params![login.trim()], map_user)
        .optional()
}

pub fn find_user_by_id(conn: &Connection, id: i64) -> rusqlite::Result<Option<UserRow>> {
    let sql = format!("SELECT {USER_COLS} FROM users WHERE id = ?1");
    conn.query_row(&sql, params![id], map_user).optional()
}

pub fn find_user_by_handle(conn: &Connection, handle: &str) -> rusqlite::Result<Option<UserRow>> {
    let sql = format!("SELECT {USER_COLS} FROM users WHERE lower(handle) = lower(?1)");
    conn.query_row(&sql, params![handle.trim()], map_user)
        .optional()
}

pub fn find_user_by_email(conn: &Connection, email: &str) -> rusqlite::Result<Option<UserRow>> {
    let sql = format!("SELECT {USER_COLS} FROM users WHERE lower(email) = lower(?1)");
    conn.query_row(&sql, params![email.trim()], map_user)
        .optional()
}

pub fn find_user_by_google_sub(conn: &Connection, sub: &str) -> rusqlite::Result<Option<UserRow>> {
    let sql = format!("SELECT {USER_COLS} FROM users WHERE google_sub = ?1");
    conn.query_row(&sql, params![sub], map_user).optional()
}

pub fn find_user_by_privy_did(
    conn: &Connection,
    did: &str,
) -> rusqlite::Result<Option<UserRow>> {
    let sql = format!("SELECT {USER_COLS} FROM users WHERE privy_did = ?1");
    conn.query_row(&sql, params![did.trim()], map_user).optional()
}

pub fn link_privy_did(conn: &Connection, user_id: i64, did: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE users SET privy_did = ?2 WHERE id = ?1",
        params![user_id, did],
    )?;
    Ok(())
}

pub fn find_user_by_icp_principal(
    conn: &Connection,
    principal: &str,
) -> rusqlite::Result<Option<UserRow>> {
    let sql = format!("SELECT {USER_COLS} FROM users WHERE icp_principal = ?1");
    conn.query_row(&sql, params![principal], map_user)
        .optional()
}

/// Skor kepercayaan penulis saat ini.
pub fn user_trust_score(conn: &Connection, user_id: i64) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT trust_score FROM users WHERE id = ?1",
        params![user_id],
        |r| r.get(0),
    )
}

/// Tambah delta skor kepercayaan (mis. -1 saat inkonsisten) dan kembalikan nilai barunya.
pub fn add_trust_delta(conn: &Connection, user_id: i64, delta: i64) -> rusqlite::Result<i64> {
    conn.execute(
        "UPDATE users SET trust_score = trust_score + ?2 WHERE id = ?1",
        params![user_id, delta],
    )?;
    user_trust_score(conn, user_id)
}

/// Catat hasil pemeriksaan konsistensi AI.
#[allow(clippy::too_many_arguments)]
pub fn insert_ai_check(
    conn: &Connection,
    slug: &str,
    cid: &str,
    author_id: i64,
    consistent: bool,
    reason: &str,
    model: &str,
    created_at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO ai_checks (slug, cid, author_id, consistent, reason, model, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            slug,
            cid,
            author_id,
            if consistent { 1 } else { 0 },
            reason,
            model,
            created_at
        ],
    )?;
    Ok(())
}

/// Artikel terbit sebelumnya milik penulis (judul, dek, head CID) untuk konteks AI.
pub fn author_previous_articles(
    conn: &Connection,
    author_id: i64,
    exclude_slug: &str,
    limit: i64,
) -> rusqlite::Result<Vec<(String, String, String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT slug, title, dek, head_cid FROM articles
         WHERE author_id = ?1 AND status = 'published' AND slug != ?2
         ORDER BY COALESCE(published_at, updated_at) DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![author_id, exclude_slug, limit.max(1)], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    rows.collect()
}

/// Jumlah berita terbit milik penulis.
pub fn author_published_count(conn: &Connection, author_id: i64) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM articles WHERE author_id = ?1 AND status = 'published'",
        params![author_id],
        |r| r.get(0),
    )
}

pub fn set_username(
    conn: &Connection,
    user_id: i64,
    handle: &str,
    name: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE users SET handle = ?2, name = ?3, username_set = 1 WHERE id = ?1",
        params![user_id, handle, name],
    )?;
    Ok(())
}

pub fn link_icp_principal(
    conn: &Connection,
    user_id: i64,
    principal: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE users SET icp_principal = ?2 WHERE id = ?1",
        params![user_id, principal],
    )?;
    Ok(())
}

/// Tautkan akun dengan Google: simpan `sub` dan tandai email terverifikasi.
pub fn link_google_account(conn: &Connection, user_id: i64, sub: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE users SET google_sub = ?2, email_verified = 1 WHERE id = ?1",
        params![user_id, sub],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn create_user(
    conn: &Connection,
    handle: &str,
    name: &str,
    email: &str,
    role: &str,
    pass_hash: &str,
    pubkey: &[u8],
    enc_key: &[u8],
    now: i64,
    email_verified: bool,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO users (handle, name, email, role, status, pass_hash, pubkey, enc_key, created_at, email_verified)
         VALUES (?1, ?2, ?3, ?4, 'active', ?5, ?6, ?7, ?8, ?9)",
        params![handle, name, email, role, pass_hash, pubkey, enc_key, now, if email_verified { 1 } else { 0 }],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn list_users(conn: &Connection) -> rusqlite::Result<Vec<UserRow>> {
    let sql = format!("SELECT {USER_COLS} FROM users ORDER BY created_at DESC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], map_user)?;
    rows.collect()
}

pub fn update_user_moderation(
    conn: &Connection,
    id: i64,
    role: &str,
    status: &str,
) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE users SET role = ?1, status = ?2 WHERE id = ?3",
        params![role, status, id],
    )
}

// --- kode verifikasi email (OTP) --------------------------------------------

#[derive(Clone, Debug)]
pub struct EmailCodeRow {
    pub id: i64,
    pub code_hash: String,
    pub attempts: i64,
    pub created_at: i64,
    pub expires_at: i64,
}

pub fn set_email_verified(conn: &Connection, user_id: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE users SET email_verified = 1 WHERE id = ?1",
        params![user_id],
    )?;
    Ok(())
}

/// Simpan kode baru; kode lama untuk tujuan yang sama langsung dinonaktifkan.
pub fn insert_email_code(
    conn: &Connection,
    user_id: i64,
    email: &str,
    code_hash: &str,
    purpose: &str,
    created_at: i64,
    expires_at: i64,
) -> rusqlite::Result<i64> {
    conn.execute(
        "UPDATE email_codes SET used = 1 WHERE user_id = ?1 AND purpose = ?2 AND used = 0",
        params![user_id, purpose],
    )?;
    conn.execute(
        "INSERT INTO email_codes (user_id, email, code_hash, purpose, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![user_id, email, code_hash, purpose, created_at, expires_at],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn latest_email_code(
    conn: &Connection,
    user_id: i64,
    purpose: &str,
) -> rusqlite::Result<Option<EmailCodeRow>> {
    conn.query_row(
        "SELECT id, code_hash, attempts, created_at, expires_at FROM email_codes
         WHERE user_id = ?1 AND purpose = ?2 AND used = 0 ORDER BY id DESC LIMIT 1",
        params![user_id, purpose],
        |r| {
            Ok(EmailCodeRow {
                id: r.get(0)?,
                code_hash: r.get(1)?,
                attempts: r.get(2)?,
                created_at: r.get(3)?,
                expires_at: r.get(4)?,
            })
        },
    )
    .optional()
}

pub fn bump_email_code_attempts(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE email_codes SET attempts = attempts + 1 WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

pub fn mark_email_code_used(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE email_codes SET used = 1 WHERE id = ?1", params![id])?;
    Ok(())
}

// --- sesi -------------------------------------------------------------------

pub fn create_session(
    conn: &Connection,
    token: &str,
    user_id: i64,
    now: i64,
    expires_at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sessions (token, user_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
        params![token, user_id, now, expires_at],
    )?;
    Ok(())
}

pub fn session_user(conn: &Connection, token: &str, now: i64) -> rusqlite::Result<Option<UserRow>> {
    let sql = format!(
        "SELECT u.id, u.handle, u.name, u.email, u.role, u.status, u.bio, u.pass_hash, u.pubkey, u.enc_key, u.created_at, u.email_verified, u.google_sub, u.icp_principal, u.username_set, u.trust_score, u.privy_did
         FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token = ?1 AND s.expires_at > ?2"
    );
    conn.query_row(&sql, params![token, now], map_user)
        .optional()
}

pub fn delete_session(conn: &Connection, token: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM sessions WHERE token = ?1", params![token])?;
    Ok(())
}

pub fn purge_expired_sessions(conn: &Connection, now: i64) -> rusqlite::Result<usize> {
    conn.execute("DELETE FROM sessions WHERE expires_at <= ?1", params![now])
}

// --- artikel ----------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ArticleRow {
    pub slug: String,
    pub author_id: i64,
    pub status: String,
    pub head_cid: String,
    pub rev: i64,
    pub title: String,
    pub dek: String,
    pub section: String,
    pub tags: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub published_at: Option<i64>,
    pub author_handle: String,
    pub author_name: String,
    pub author_trust: i64,
    /// Hasil pemeriksaan AI terakhir untuk berita ini: 1 = konsisten, 0 = inkonsisten, None = belum diperiksa.
    pub ai_consistent: Option<i64>,
    /// true bila berita ini terlibat pasangan inkonsistensi (ditandai dari salah satu sisi).
    pub inconsistent_pair: bool,
}

const ARTICLE_SELECT: &str = "SELECT a.slug, a.author_id, a.status, a.head_cid, a.rev, a.title, a.dek, a.section, a.tags, a.created_at, a.updated_at, a.published_at, u.handle, u.name, u.trust_score, (SELECT c.consistent FROM ai_checks c WHERE c.slug = a.slug ORDER BY c.id DESC LIMIT 1), EXISTS(SELECT 1 FROM inconsistencies i WHERE i.slug_a = a.slug OR i.slug_b = a.slug) FROM articles a JOIN users u ON u.id = a.author_id";

fn map_article(row: &Row<'_>) -> rusqlite::Result<ArticleRow> {
    let tags_json: String = row.get(8)?;
    Ok(ArticleRow {
        slug: row.get(0)?,
        author_id: row.get(1)?,
        status: row.get(2)?,
        head_cid: row.get(3)?,
        rev: row.get(4)?,
        title: row.get(5)?,
        dek: row.get(6)?,
        section: row.get(7)?,
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        published_at: row.get(11)?,
        author_handle: row.get(12)?,
        author_name: row.get(13)?,
        author_trust: row.get(14)?,
        ai_consistent: row.get(15)?,
        inconsistent_pair: row.get::<_, i64>(16)? != 0,
    })
}

#[derive(Default, Clone, Debug)]
pub struct ListFilter {
    pub status: Option<String>,
    pub section: Option<String>,
    pub q: Option<String>,
    pub author: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

pub fn list_articles(conn: &Connection, f: &ListFilter) -> rusqlite::Result<Vec<ArticleRow>> {
    let mut sql = format!("{ARTICLE_SELECT} WHERE 1=1");
    let mut args: Vec<Value> = Vec::new();
    if let Some(s) = &f.status {
        sql.push_str(" AND a.status = ?");
        args.push(Value::Text(s.clone()));
    }
    if let Some(s) = &f.section {
        sql.push_str(" AND lower(a.section) = lower(?)");
        args.push(Value::Text(s.clone()));
    }
    if let Some(a) = &f.author {
        sql.push_str(" AND lower(u.handle) = lower(?)");
        args.push(Value::Text(a.clone()));
    }
    if let Some(q) = &f.q {
        let like = format!("%{}%", q.to_lowercase());
        sql.push_str(" AND (lower(a.title) LIKE ? OR lower(a.dek) LIKE ?)");
        args.push(Value::Text(like.clone()));
        args.push(Value::Text(like));
    }
    sql.push_str(" ORDER BY COALESCE(a.published_at, a.updated_at) DESC LIMIT ? OFFSET ?");
    args.push(Value::Integer(f.limit.max(1).min(100)));
    args.push(Value::Integer(f.offset.max(0)));

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(args.iter()), map_article)?;
    rows.collect()
}

pub fn get_article(conn: &Connection, slug: &str) -> rusqlite::Result<Option<ArticleRow>> {
    let sql = format!("{ARTICLE_SELECT} WHERE a.slug = ?1");
    conn.query_row(&sql, params![slug], map_article).optional()
}

pub fn slug_taken(conn: &Connection, slug: &str) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM articles WHERE slug = ?1",
        params![slug],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

#[allow(clippy::too_many_arguments)]
pub fn insert_article(
    conn: &Connection,
    slug: &str,
    author_id: i64,
    head_cid: &str,
    title: &str,
    dek: &str,
    section: &str,
    tags_json: &str,
    status: &str,
    now: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO articles (slug, author_id, status, head_cid, rev, title, dek, section, tags, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![slug, author_id, status, head_cid, title, dek, section, tags_json, now],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn update_article_head(
    conn: &Connection,
    slug: &str,
    head_cid: &str,
    rev: i64,
    title: &str,
    dek: &str,
    section: &str,
    tags_json: &str,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE articles SET head_cid = ?2, rev = ?3, title = ?4, dek = ?5, section = ?6, tags = ?7, updated_at = ?8 WHERE slug = ?1",
        params![slug, head_cid, rev, title, dek, section, tags_json, now],
    )
}

pub fn set_article_status(
    conn: &Connection,
    slug: &str,
    status: &str,
    published_at: Option<i64>,
) -> rusqlite::Result<usize> {
    match published_at {
        Some(ts) => conn.execute(
            "UPDATE articles SET status = ?2, published_at = COALESCE(published_at, ?3), updated_at = ?3 WHERE slug = ?1",
            params![slug, status, ts],
        ),
        None => conn.execute(
            "UPDATE articles SET status = ?2 WHERE slug = ?1",
            params![slug, status],
        ),
    }
}

/// Semua head terbit: slug -> CID. Dipakai untuk membangun node indeks.
pub fn published_heads(conn: &Connection) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut stmt = conn
        .prepare("SELECT slug, head_cid FROM articles WHERE status = 'published' ORDER BY slug")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (slug, cid) = row?;
        out.insert(slug, cid);
    }
    Ok(out)
}

// --- revisi -----------------------------------------------------------------

#[derive(Clone, Debug, serde::Serialize)]
pub struct RevisionRow {
    pub cid: String,
    pub slug: String,
    pub seq: i64,
    pub parent_cid: Option<String>,
    pub author_id: i64,
    pub created_at: i64,
    pub note: String,
    pub size: i64,
}

#[allow(clippy::too_many_arguments)]
pub fn insert_revision(
    conn: &Connection,
    cid: &str,
    slug: &str,
    seq: i64,
    parent_cid: Option<&str>,
    author_id: i64,
    created_at: i64,
    note: &str,
    size: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO revisions (cid, slug, seq, parent_cid, author_id, created_at, note, size)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![cid, slug, seq, parent_cid, author_id, created_at, note, size],
    )?;
    Ok(())
}

pub fn list_revisions(conn: &Connection, slug: &str) -> rusqlite::Result<Vec<RevisionRow>> {
    let mut stmt = conn.prepare(
        "SELECT cid, slug, seq, parent_cid, author_id, created_at, note, size
         FROM revisions WHERE slug = ?1 ORDER BY seq DESC",
    )?;
    let rows = stmt.query_map(params![slug], |r| {
        Ok(RevisionRow {
            cid: r.get(0)?,
            slug: r.get(1)?,
            seq: r.get(2)?,
            parent_cid: r.get(3)?,
            author_id: r.get(4)?,
            created_at: r.get(5)?,
            note: r.get(6)?,
            size: r.get(7)?,
        })
    })?;
    rows.collect()
}

pub fn get_revision(conn: &Connection, cid: &str) -> rusqlite::Result<Option<RevisionRow>> {
    conn.query_row(
        "SELECT cid, slug, seq, parent_cid, author_id, created_at, note, size FROM revisions WHERE cid = ?1",
        params![cid],
        |r| {
            Ok(RevisionRow {
                cid: r.get(0)?,
                slug: r.get(1)?,
                seq: r.get(2)?,
                parent_cid: r.get(3)?,
                author_id: r.get(4)?,
                created_at: r.get(5)?,
                note: r.get(6)?,
                size: r.get(7)?,
            })
        },
    )
    .optional()
}

// --- ringkasan penulis (pantau per rubrik) ----------------------------------

#[derive(Clone, Debug, serde::Serialize)]
pub struct AuthorArticle {
    pub slug: String,
    pub title: String,
    pub head_cid: String,
    pub rev: i64,
    pub published_at: i64,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct AuthorOverview {
    pub handle: String,
    pub name: String,
    pub pubkey: String,
    pub fingerprint: String,
    pub revisions: i64,
    pub last_published_at: i64,
    pub trust_score: i64,
    pub items: Vec<AuthorArticle>,
}

/// Daftar penulis yang punya berita terbit (opsional difilter satu rubrik),
/// lengkap dengan daftar beritanya masing-masing.
pub fn authors_overview(
    conn: &Connection,
    section: Option<&str>,
) -> rusqlite::Result<Vec<AuthorOverview>> {
    let mut sql =
        String::from("SELECT DISTINCT author_id FROM articles WHERE status = 'published'");
    let mut args: Vec<Value> = Vec::new();
    if let Some(s) = section {
        sql.push_str(" AND lower(section) = lower(?)");
        args.push(Value::Text(s.to_string()));
    }

    let author_ids: Vec<i64> = {
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args.iter()), |r| r.get::<_, i64>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut out = Vec::new();
    for author_id in author_ids {
        let Some(user) = find_user_by_id(conn, author_id)? else {
            continue;
        };

        let mut asql = String::from(
            "SELECT slug, title, head_cid, rev, COALESCE(published_at, updated_at)
             FROM articles WHERE author_id = ?1 AND status = 'published'",
        );
        let mut aargs: Vec<Value> = vec![Value::Integer(author_id)];
        if let Some(s) = section {
            asql.push_str(" AND lower(section) = lower(?)");
            aargs.push(Value::Text(s.to_string()));
        }
        asql.push_str(" ORDER BY COALESCE(published_at, updated_at) DESC");

        let items: Vec<AuthorArticle> = {
            let mut stmt = conn.prepare(&asql)?;
            let rows = stmt.query_map(params_from_iter(aargs.iter()), |r| {
                Ok(AuthorArticle {
                    slug: r.get(0)?,
                    title: r.get(1)?,
                    head_cid: r.get(2)?,
                    rev: r.get(3)?,
                    published_at: r.get(4)?,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        if items.is_empty() {
            continue;
        }
        let revisions: i64 = items.iter().map(|i| i.rev).sum();
        let last_published_at = items.first().map(|i| i.published_at).unwrap_or(0);

        out.push(AuthorOverview {
            handle: user.handle.clone(),
            name: user.name.clone(),
            pubkey: user.pubkey_hex(),
            fingerprint: user.fingerprint(),
            revisions,
            last_published_at,
            trust_score: user.trust_score,
            items,
        });
    }

    out.sort_by(|a, b| {
        b.last_published_at
            .cmp(&a.last_published_at)
            .then_with(|| a.handle.cmp(&b.handle))
    });
    Ok(out)
}

// --- token API (otomatisasi per akun) -----------------------------------------

#[derive(Clone, Debug, serde::Serialize)]
pub struct ApiTokenRow {
    pub id: i64,
    pub name: String,
    pub prefix: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

pub fn create_api_token(
    conn: &Connection,
    user_id: i64,
    name: &str,
    token_hash: &str,
    prefix: &str,
    now: i64,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO api_tokens (user_id, name, token_hash, prefix, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![user_id, name, token_hash, prefix, now],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn list_api_tokens(conn: &Connection, user_id: i64) -> rusqlite::Result<Vec<ApiTokenRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, prefix, created_at, last_used_at FROM api_tokens WHERE user_id = ?1 ORDER BY id DESC",
    )?;
    let rows = stmt.query_map(params![user_id], |r| {
        Ok(ApiTokenRow {
            id: r.get(0)?,
            name: r.get(1)?,
            prefix: r.get(2)?,
            created_at: r.get(3)?,
            last_used_at: r.get(4)?,
        })
    })?;
    rows.collect()
}

pub fn delete_api_token(conn: &Connection, user_id: i64, id: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM api_tokens WHERE id = ?1 AND user_id = ?2",
        params![id, user_id],
    )
}

/// Cari pemilik token dari hash-nya (sekalian perbarui last_used_at).
pub fn user_by_api_token(
    conn: &Connection,
    token_hash: &str,
    now: i64,
) -> rusqlite::Result<Option<UserRow>> {
    let sql = format!(
        "SELECT {USER_COLS} FROM users WHERE id = (SELECT user_id FROM api_tokens WHERE token_hash = ?1)"
    );
    let user = conn
        .query_row(&sql, params![token_hash], map_user)
        .optional()?;
    if user.is_some() {
        conn.execute(
            "UPDATE api_tokens SET last_used_at = ?1 WHERE token_hash = ?2",
            params![now, token_hash],
        )?;
    }
    Ok(user)
}

// --- log terbit & umpan -----------------------------------------------------

pub fn log_publish(
    conn: &Connection,
    cid: &str,
    target: &str,
    status: &str,
    detail: &str,
    ts: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO publish_log (cid, target, status, detail, ts) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![cid, target, status, detail, ts],
    )?;
    Ok(())
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct FeedRow {
    pub slug: String,
    pub title: String,
    pub section: String,
    pub cid: String,
    pub rev: i64,
    pub created_at: i64,
    pub author_handle: String,
    pub author_name: String,
    pub author_trust: i64,
}

/// Umpan revisi terbit terbaru (kronik on-chain di beranda).
pub fn recent_feed(conn: &Connection, limit: i64) -> rusqlite::Result<Vec<FeedRow>> {
    let mut stmt = conn.prepare(
        "SELECT a.slug, a.title, a.section, a.head_cid, a.rev, COALESCE(a.published_at, a.updated_at), u.handle, u.name, u.trust_score
         FROM articles a JOIN users u ON u.id = a.author_id
         WHERE a.status = 'published'
         ORDER BY COALESCE(a.published_at, a.updated_at) DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit.clamp(1, 50)], |r| {
        Ok(FeedRow {
            slug: r.get(0)?,
            title: r.get(1)?,
            section: r.get(2)?,
            cid: r.get(3)?,
            rev: r.get(4)?,
            created_at: r.get(5)?,
            author_handle: r.get(6)?,
            author_name: r.get(7)?,
            author_trust: r.get(8)?,
        })
    })?;
    rows.collect()
}

pub fn insert_index_head(conn: &Connection, cid: &str, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO index_heads (cid, updated_at) VALUES (?1, ?2)",
        params![cid, now],
    )?;
    Ok(())
}

pub fn latest_index_head(conn: &Connection) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT cid FROM index_heads ORDER BY id DESC LIMIT 1",
        [],
        |r| r.get(0),
    )
    .optional()
}

/// Beberapa versi node indeks terakhir (terbaru dulu).
pub fn latest_index_heads(conn: &Connection, limit: i64) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT cid FROM index_heads ORDER BY id DESC LIMIT ?1")?;
    let rows = stmt.query_map(params![limit.max(1)], |r| r.get::<_, String>(0))?;
    rows.collect()
}

/// Slug berita terbit (opsional hanya satu rubrik) — dipakai filter graf indeks.
pub fn published_slugs_in_section(
    conn: &Connection,
    section: Option<&str>,
) -> rusqlite::Result<Vec<String>> {
    match section {
        Some(s) => {
            let mut stmt = conn.prepare(
                "SELECT slug FROM articles WHERE status = 'published' AND lower(section) = lower(?1)",
            )?;
            let rows = stmt.query_map(params![s], |r| r.get::<_, String>(0))?;
            rows.collect()
        }
        None => {
            let mut stmt = conn.prepare("SELECT slug FROM articles WHERE status = 'published'")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect()
        }
    }
}

#[derive(Default, Clone, Debug, serde::Serialize)]
pub struct Stats {
    pub articles: i64,
    pub users: i64,
    pub revisions: i64,
    pub sections: Vec<(String, i64)>,
}

pub fn stats(conn: &Connection) -> rusqlite::Result<Stats> {
    let articles: i64 = conn.query_row(
        "SELECT COUNT(*) FROM articles WHERE status = 'published'",
        [],
        |r| r.get(0),
    )?;
    let users: i64 = conn.query_row(
        "SELECT COUNT(*) FROM users WHERE status = 'active'",
        [],
        |r| r.get(0),
    )?;
    let revisions: i64 = conn.query_row(
        "SELECT COUNT(*) FROM revisions r JOIN articles a ON a.slug = r.slug WHERE a.status = 'published'",
        [],
        |r| r.get(0),
    )?;
    let mut stmt = conn.prepare(
        "SELECT section, COUNT(*) FROM articles WHERE status = 'published' GROUP BY section ORDER BY COUNT(*) DESC, section LIMIT 8",
    )?;
    let sections = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Stats {
        articles,
        users,
        revisions,
        sections,
    })
}

/// Hapus permanen baris artikel beserta revisi dan catatan AI-nya.
pub fn delete_article_rows(conn: &Connection, slug: &str) -> rusqlite::Result<()> {
    let author_id: Option<i64> = conn
        .query_row(
            "SELECT author_id FROM articles WHERE slug = ?1",
            params![slug],
            |r| r.get(0),
        )
        .optional()?;
    conn.execute("DELETE FROM revisions WHERE slug = ?1", params![slug])?;
    conn.execute("DELETE FROM ai_checks WHERE slug = ?1", params![slug])?;
    conn.execute(
        "DELETE FROM inconsistencies WHERE slug_a = ?1 OR slug_b = ?1",
        params![slug],
    )?;
    conn.execute("DELETE FROM articles WHERE slug = ?1", params![slug])?;
    if let Some(aid) = author_id {
        recount_user_inconsistency(conn, aid)?;
    }
    Ok(())
}

/// Catat pasangan berita yang bertentangan. True = pasangan baru (belum pernah tercatat).
pub fn insert_inconsistency(
    conn: &Connection,
    slug_a: &str,
    slug_b: &str,
    reason: &str,
    created_at: i64,
) -> rusqlite::Result<bool> {
    if slug_a == slug_b {
        return Ok(false);
    }
    let (a, b) = if slug_a <= slug_b {
        (slug_a, slug_b)
    } else {
        (slug_b, slug_a)
    };
    let changed = conn.execute(
        "INSERT OR IGNORE INTO inconsistencies (slug_a, slug_b, reason, created_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![a, b, reason, created_at],
    )?;
    Ok(changed > 0)
}

/// Hitung ulang jumlah inkonsistensi penulis saat ini lalu simpan ke `users.trust_score`.
/// Yang dihitung: jumlah pasangan unik + berita bertanda inkonsisten yang belum masuk pasangan.
pub fn recount_user_inconsistency(conn: &Connection, author_id: i64) -> rusqlite::Result<i64> {
    let pairs: i64 = conn.query_row(
        "SELECT COUNT(DISTINCT i.id) FROM inconsistencies i
         JOIN articles a ON (a.slug = i.slug_a OR a.slug = i.slug_b)
         WHERE a.author_id = ?1",
        params![author_id],
        |r| r.get(0),
    )?;
    let standalone: i64 = conn.query_row(
        "SELECT COUNT(*) FROM articles a
         WHERE a.author_id = ?1
           AND (SELECT c.consistent FROM ai_checks c WHERE c.slug = a.slug ORDER BY c.id DESC LIMIT 1) = 0
           AND NOT EXISTS (SELECT 1 FROM inconsistencies i WHERE i.slug_a = a.slug OR i.slug_b = a.slug)",
        params![author_id],
        |r| r.get(0),
    )?;
    let total = pairs + standalone;
    conn.execute(
        "UPDATE users SET trust_score = ?2 WHERE id = ?1",
        params![author_id, total],
    )?;
    Ok(total)
}

/// Backfill pasangan inkonsistensi dari data lama:
///  1) ai_checks dengan catatan "bertentangan dengan berita baru '<judul>'" → pasangkan.
///  2) berita bertanda inkonsisten tapi belum berpasangan → pasangkan berurutan.
///  3) hitung ulang total inkonsistensi semua penulis.
pub fn backfill_inconsistencies(conn: &Connection) -> rusqlite::Result<()> {
    let notes: Vec<(String, String, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT slug, reason, author_id FROM ai_checks
             WHERE consistent = 0 AND reason LIKE 'Ditandai inkonsisten karena bertentangan dengan berita baru %'",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (slug, reason, author_id) in notes {
        let Some(start) = reason.find('\'') else { continue };
        let rest = &reason[start + 1..];
        let Some(end) = rest.find('\'') else { continue };
        let title = &rest[..end];
        let other: Option<String> = conn
            .query_row(
                "SELECT slug FROM articles WHERE author_id = ?1 AND title = ?2 ORDER BY updated_at DESC LIMIT 1",
                params![author_id, title],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(other_slug) = other {
            insert_inconsistency(conn, &slug, &other_slug, &reason, 0)?;
        }
    }

    // Berita bertanda inkonsisten yang belum masuk pasangan mana pun.
    let authors: Vec<i64> = {
        let mut stmt = conn.prepare("SELECT id FROM users")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for aid in authors {
        let flagged: Vec<String> = {
            let mut stmt = conn.prepare(
                "SELECT a.slug FROM articles a
                 WHERE a.author_id = ?1
                   AND (SELECT c.consistent FROM ai_checks c WHERE c.slug = a.slug ORDER BY c.id DESC LIMIT 1) = 0
                   AND NOT EXISTS (SELECT 1 FROM inconsistencies i WHERE i.slug_a = a.slug OR i.slug_b = a.slug)
                 ORDER BY a.slug",
            )?;
            let rows = stmt.query_map(params![aid], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for pair in flagged.chunks(2) {
            if pair.len() == 2 {
                insert_inconsistency(conn, &pair[0], &pair[1], "ditandai inkonsisten oleh AI", 0)?;
            }
        }
        recount_user_inconsistency(conn, aid)?;
    }
    Ok(())
}

/// Semua CID revisi yang masih tercatat di database (dipakai untuk menjaga blok saat GC).
pub fn all_revision_cids(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT cid FROM revisions")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    rows.collect()
}
