//! Router HTTP + seluruh handler API dan halaman.

use std::collections::{HashMap, HashSet};

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::ai;
use crate::auth;
use crate::cbor;
use crate::content::{self, ArticleInput, AuthorRef};
use crate::crypto;
use crate::db::{self, ArticleRow, ListFilter, UserRow};
use crate::error::{ApiResult, AppError};
use crate::inspect;
use crate::ipfs;
use crate::publish::{self, now_secs};
use crate::settings;
use crate::state::{AppState, SharedState};
use crate::verify::{self, StoreSource};

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

pub fn router(state: SharedState) -> Router {
    let web_dir = state.cfg.web_dir.clone();

    Router::new()
        // --- API ---------------------------------------------------------
        .route("/api/health", get(health))
        .route("/api/config", get(get_config))
        .route("/api/stats", get(stats))
        .route("/api/feed", get(feed))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/me", get(me))
        .route("/api/auth/icp", post(icp_login))
        .route("/api/auth/privy/init", post(privy_init))
        .route("/api/auth/privy/verify", post(privy_verify))
        .route("/api/auth/username", post(set_username))
        .route("/api/tokens", get(list_tokens).post(create_token))
        .route("/api/tokens/{id}", delete(delete_token))
        .route("/api/articles", get(list_articles).post(create_article))
        .route(
            "/api/articles/{slug}",
            get(get_article).put(update_article).delete(delete_article),
        )
        .route("/api/articles/{slug}/history", get(article_history))
        .route("/api/articles/{slug}/publish", post(publish_article))
        .route("/api/articles/{slug}/inspect", post(inspect_article))
        .route("/api/articles/{slug}/ai-check", post(ai_recheck))
        .route("/api/articles/{slug}/archive", post(archive_article))
        .route("/api/articles/{slug}/car", get(article_car))
        .route("/api/articles/{slug}/revisions/{cid}", get(get_revision))
        .route("/api/verify", post(verify_car))
        .route("/api/verify/{cid}", get(verify_cid))
        .route("/api/dag/authors", get(dag_authors))
        .route("/api/dag/{cid}", get(dag_graph))
        .route("/api/blocks/{cid}", get(get_block))
        .route("/ipfs/{cid}", get(ipfs_get))
        .route("/api/admin/users", get(admin_users))
        .route("/api/admin/users/{id}", put(admin_update_user))
        .route(
            "/api/admin/settings",
            get(admin_get_settings).put(admin_put_settings),
        )
        .route("/api/admin/settings/test", post(admin_test_settings))
        .route("/api/admin/sync/storj", post(admin_sync_storj))
        .route("/api/authors", get(authors_overview))
        .route("/api/penulis/{handle}", get(penulis_profile))
        // --- Halaman (HTML statis, diisi JS) ----------------------------
        .route("/", get(page_index))
        .route("/berita/{slug}", get(page_berita))
        .route("/penulis/{handle}", get(page_penulis))
        .route("/verifikasi", get(page_verifikasi))
        .route("/dashboard", get(page_dashboard))
        .route("/masuk", get(page_masuk))
        .route("/daftar", get(page_daftar))
        .route("/atur-username", get(page_atur_username))
        .nest_service("/assets", ServeDir::new(web_dir.join("assets")))
        .route("/sw.js", get(serve_sw))
        .route("/download/apk", get(download_apk))
        .route("/manifest.webmanifest", get(serve_manifest))
        .fallback(not_found)
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024))
        // Aset (JS/CSS/HTML) selalu direvalidasi supaya perubahan UI langsung terpakai
        // tanpa perlu minta pengguna membersihkan cache browser secara manual.
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        ))
        .with_state(state)
}

// ---------------------------------------------------------------------------
// Utilitas
// ---------------------------------------------------------------------------

/// Ambil token dari header `Authorization: Bearer <token>`.
fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let rest = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))?
        .trim();
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

fn session_user(state: &AppState, headers: &HeaderMap) -> Option<UserRow> {
    let now = now_secs();
    let conn = state.conn();

    // 1) Token API (otomatisasi): Authorization: Bearer bst_...
    if let Some(token) = bearer_token(headers) {
        let hash = cbor::sha256_hex(token.as_bytes());
        return db::user_by_api_token(&conn, &hash, now)
            .ok()
            .flatten()
            .filter(|u| u.is_active());
    }

    // 2) Sesi cookie seperti biasa
    let token = auth::token_from_headers(headers)?;
    db::session_user(&conn, &token, now)
        .ok()
        .flatten()
        .filter(|u| u.is_active())
}

// --- token API (otomatisasi per akun) ---------------------------------------

#[derive(Deserialize)]
struct CreateTokenReq {
    #[serde(default)]
    name: String,
}

async fn create_token(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<CreateTokenReq>,
) -> ApiResult<Json<Value>> {
    let user = require_user(&st, &headers)?;
    require_username(&user)?;
    let raw_name: String = req.name.trim().chars().take(40).collect();
    let name = if raw_name.is_empty() {
        "token".to_string()
    } else {
        raw_name
    };

    let raw = format!("bst_{}", hex::encode(crypto::random_bytes::<24>()));
    let hash = cbor::sha256_hex(raw.as_bytes());
    let prefix: String = raw.chars().take(12).collect();
    let now = now_secs();

    let id = {
        let conn = st.conn();
        db::create_api_token(&conn, user.id, &name, &hash, &prefix, now)?
    };

    Ok(Json(json!({
        "id": id,
        "name": name,
        "prefix": prefix,
        "token": raw,
        "note": "Simpan token ini sekarang — tidak ditampilkan lagi.",
    })))
}

async fn list_tokens(State(st): State<SharedState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = require_user(&st, &headers)?;
    let conn = st.conn();
    let items = db::list_api_tokens(&conn, user.id)?;
    Ok(Json(json!({ "items": items })))
}

async fn delete_token(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = require_user(&st, &headers)?;
    let conn = st.conn();
    let removed = db::delete_api_token(&conn, user.id, id)?;
    if removed == 0 {
        return Err(AppError::not_found("token tidak ditemukan"));
    }
    Ok(Json(json!({ "ok": true })))
}

fn require_user(state: &AppState, headers: &HeaderMap) -> ApiResult<UserRow> {
    session_user(state, headers)
        .ok_or_else(|| AppError::unauthorized("perlu masuk terlebih dahulu"))
}

fn require_admin(state: &AppState, headers: &HeaderMap) -> ApiResult<UserRow> {
    let user = require_user(state, headers)?;
    if !user.is_admin() {
        return Err(AppError::forbidden("khusus admin"));
    }
    Ok(user)
}

fn user_json(u: &UserRow) -> Value {
    json!({
        "id": u.id,
        "handle": u.handle,
        "name": u.name,
        "email": u.email,
        "role": u.role,
        "status": u.status,
        "bio": u.bio,
        "pubkey": u.pubkey_hex(),
        "fingerprint": u.fingerprint(),
        "email_verified": u.email_verified,
        "icp_principal": u.icp_principal,
        "needs_username": !u.username_set,
        "trust_score": u.trust_score,
        "created_at": u.created_at,
    })
}

/// Ambil URL gambar pertama dari blok isi berita (blok `img`) untuk dipakai sebagai foto daftar.
fn cover_image(st: &SharedState, head_cid: &str) -> Option<String> {
    let cid = cbor::parse_cid(head_cid).ok()?;
    let bytes = st.store.get(&cid).ok().flatten()?;
    let doc = content::read_article(&cid, &bytes).ok()?;
    doc.body.as_array()?.iter().find_map(|b| {
        if b.get("k").and_then(|v| v.as_str()) == Some("img") {
            b.get("src")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        } else {
            None
        }
    })
}

fn article_json(a: &ArticleRow) -> Value {
    json!({
        "slug": a.slug,
        "title": a.title,
        "dek": a.dek,
        "section": a.section,
        "tags": a.tags,
        "status": a.status,
        "head_cid": a.head_cid,
        "rev": a.rev,
        "author": { "handle": a.author_handle, "name": a.author_name, "trust_score": a.author_trust },
        "inconsistent": a.inconsistent_pair || a.ai_consistent == Some(0),
        "ai_checked": a.ai_consistent.is_some(),
        "created_at": a.created_at,
        "updated_at": a.updated_at,
        "published_at": a.published_at,
    })
}

fn with_cookie(mut resp: Response, cookie: Option<String>) -> Response {
    if let Some(c) = cookie {
        if let Ok(value) = HeaderValue::from_str(&c) {
            resp.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
    resp
}

fn ok_json(value: Value, cookie: Option<String>) -> Response {
    with_cookie(Json(value).into_response(), cookie)
}

fn can_edit(user: &UserRow, article: &ArticleRow) -> bool {
    user.is_admin() || user.id == article.author_id
}

fn unique_slug(conn: &Connection, base: &str) -> rusqlite::Result<String> {
    if !db::slug_taken(conn, base)? {
        return Ok(base.to_string());
    }
    for i in 2..200 {
        let candidate = format!("{base}-{i}");
        if !db::slug_taken(conn, &candidate)? {
            return Ok(candidate);
        }
    }
    Ok(format!(
        "{base}-{}",
        hex::encode(crypto::random_bytes::<3>())
    ))
}

fn load_author_secret(state: &AppState, user: &UserRow) -> ApiResult<[u8; crypto::SECKEY_LEN]> {
    let raw = crypto::open(&state.cfg.master_key, &user.enc_key).map_err(AppError::internal)?;
    crypto::parse_secret(&raw).map_err(AppError::internal)
}

fn author_ref(user: &UserRow) -> AuthorRef {
    AuthorRef {
        handle: user.handle.clone(),
        name: user.name.clone(),
        pubkey: user.pubkey.clone(),
    }
}

// ---------------------------------------------------------------------------
// Meta & publik
// ---------------------------------------------------------------------------

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "service": "bitstract", "time": now_secs() }))
}

async fn get_config(State(st): State<SharedState>) -> Json<Value> {
    let (ipfs_gateway, storj_public_base, has_storj, has_ai) = {
        let conn = st.conn();
        let rt = settings::load(&conn, &st.cfg.master_key, &st.cfg);
        (
            rt.ipfs_gateway,
            rt.storj_public_base,
            rt.storj.is_some(),
            rt.ai.is_some(),
        )
    };
    Json(json!({
        "site_name": st.cfg.site_name,
        "ipfs_gateway": ipfs_gateway,
        "storj_public_base": storj_public_base,
        "sections": content::SECTIONS,
        "features": {
            "storj": has_storj,
            "ipfs": true,
            "ai": has_ai,
        },
        "auth": {
            "provider": "privy",
            "privy_enabled": st.cfg.privy_app_id.is_some(),
        }
    }))
}

async fn stats(State(st): State<SharedState>) -> ApiResult<Json<Value>> {
    let guard = st.conn();
    let s = db::stats(&guard)?;
    let latest_index = db::latest_index_head(&guard)?;
    Ok(Json(json!({
        "articles": s.articles,
        "users": s.users,
        "revisions": s.revisions,
        "sections": s.sections,
        "latest_index": latest_index,
    })))
}

async fn feed(
    State(st): State<SharedState>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let limit = q
        .get("limit")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(8)
        .clamp(1, 50);
    let guard = st.conn();
    let rows = db::recent_feed(&guard, limit)?;
    Ok(Json(json!({ "items": rows })))
}

// ---------------------------------------------------------------------------
// Auth
// ---------------------------------------------------------------------------

/// Verifikasi OTP email -> akun aktif & langsung diberi sesi.

/// Kirim ulang OTP. Selalu membalas 200 agar tidak membocorkan email terdaftar/tidak.

async fn logout(State(st): State<SharedState>, headers: HeaderMap) -> ApiResult<Response> {
    if let Some(token) = auth::token_from_headers(&headers) {
        let conn = st.conn();
        let _ = db::delete_session(&conn, &token);
    }
    Ok(ok_json(json!({ "ok": true }), Some(auth::clear_cookie())))
}

async fn me(State(st): State<SharedState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = require_user(&st, &headers)?;
    Ok(Json(json!({ "user": user_json(&user) })))
}

#[derive(Deserialize)]
struct IcpLoginReq {
    principal: String,
}

/// Login lewat Internet Identity: principal dari SDK ICP dijadikan identitas akun.
/// Akun dibuat otomatis saat pertama kali masuk.
#[derive(Deserialize)]
struct PrivyEmailReq {
    email: String,
}

#[derive(Deserialize)]
struct PrivyVerifyReq {
    email: String,
    code: String,
}

/// Origin yang dikirim ke Privy harus cocok dengan origin situs (untuk allowed origins di dashboard).
fn privy_origin(headers: &HeaderMap) -> String {
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost:8787")
        .trim()
        .to_string();
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("https");
    format!("{proto}://{host}")
}

fn privy_auth(req: reqwest::RequestBuilder, st: &AppState, origin: &str) -> reqwest::RequestBuilder {
    let app_id = st.cfg.privy_app_id.clone().unwrap_or_default();
    let mut r = req
        .header("privy-app-id", app_id.clone())
        .header("origin", origin)
        .header("content-type", "application/json");
    if let Some(client_id) = &st.cfg.privy_client_id {
        r = r.header("privy-client-id", client_id);
    }
    if let Some(secret) = &st.cfg.privy_app_secret {
        r = r.basic_auth(app_id, Some(secret));
    }
    r
}

fn privy_error_message(v: &Value) -> String {
    v.get("error")
        .and_then(|e| e.get("message").or(Some(e)))
        .and_then(|m| m.as_str().map(|s| s.to_string()).or_else(|| m.get("message").and_then(|x| x.as_str()).map(|s| s.to_string())))
        .or_else(|| v.get("message").and_then(|m| m.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| v.to_string().chars().take(200).collect())
}

/// Langkah 1 login Privy: kirim kode OTP ke email lewat API Privy.
async fn privy_init(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<PrivyEmailReq>,
) -> ApiResult<Json<Value>> {
    if st.cfg.privy_app_id.is_none() {
        return Err(AppError::bad(
            "Login Privy belum diatur di server: isi PRIVY_APP_ID (dan PRIVY_CLIENT_ID bila ada)",
        ));
    }
    let email = req.email.trim().to_lowercase();
    if !(5..=120).contains(&email.len()) || !email.contains('@') || email.contains(' ') {
        return Err(AppError::bad("format email tidak valid"));
    }
    let origin = privy_origin(&headers);
    let url = "https://auth.privy.io/api/v1/passwordless/init";
    let resp = privy_auth(
        st.http.post(url).json(&json!({ "email": email })),
        &st,
        &origin,
    )
    .send()
    .await
    .map_err(|e| AppError::internal(format!("tidak bisa menghubungi Privy: {e}")))?;

    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(json!({}));
    if !status.is_success() {
        return Err(AppError::bad(format!(
            "Privy menolak permintaan kirim kode: {}",
            privy_error_message(&body)
        )));
    }
    Ok(Json(json!({ "ok": true })))
}

/// Langkah 2 login Privy: verifikasi kode OTP, lalu buat sesi BitStract.
async fn privy_verify(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<PrivyVerifyReq>,
) -> ApiResult<Response> {
    if st.cfg.privy_app_id.is_none() {
        return Err(AppError::bad(
            "Login Privy belum diatur di server: isi PRIVY_APP_ID (dan PRIVY_CLIENT_ID bila ada)",
        ));
    }
    let email = req.email.trim().to_lowercase();
    let code = req.code.trim().to_string();
    if code.is_empty() {
        return Err(AppError::bad("kode verifikasi wajib diisi"));
    }
    let origin = privy_origin(&headers);
    let url = "https://auth.privy.io/api/v1/passwordless/authenticate";
    let resp = privy_auth(
        st.http.post(url).json(&json!({
            "email": email,
            "code": code,
            "mode": "login-or-sign-up"
        })),
        &st,
        &origin,
    )
    .send()
    .await
    .map_err(|e| AppError::internal(format!("tidak bisa menghubungi Privy: {e}")))?;

    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(json!({}));
    if !status.is_success() {
        return Err(AppError::bad(format!(
            "Privy menolak kode: {}",
            privy_error_message(&body)
        )));
    }
    let did = body
        .get("user")
        .and_then(|u| u.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !did.starts_with("did:privy:") {
        return Err(AppError::internal(
            "respons Privy tidak memuat user id (did:privy:...)",
        ));
    }

    let now = now_secs();
    let token = auth::new_session_token();
    let max_age = st.cfg.session_days * 86_400;

    let user_id = {
        let conn = st.conn();
        let existing = db::find_user_by_privy_did(&conn, &did)?;
        let id = match existing {
            Some(u) => {
                if !u.is_active() {
                    return Err(AppError::forbidden("akun ditangguhkan, hubungi admin"));
                }
                u.id
            }
            None => {
                // Akun lama yang emailnya sama (mis. dari ICP/Google) ditautkan ke DID Privy ini.
                let by_email = db::find_user_by_email(&conn, &email)?;
                if let Some(u) = by_email {
                    if !u.is_active() {
                        return Err(AppError::forbidden("akun ditangguhkan, hubungi admin"));
                    }
                    db::link_privy_did(&conn, u.id, &did)?;
                    u.id
                } else {
                    let hash = cbor::sha256_hex(did.as_bytes());
                    let short: String = hash.chars().take(8).collect();
                    let mut handle = format!("privy-{short}");
                    let mut i = 2;
                    while db::find_user_by_handle(&conn, &handle)?.is_some() {
                        handle = format!("privy-{short}-{i}");
                        i += 1;
                    }
                    let name = format!("Anggota {short}");
                    let mail = if email.is_empty() {
                        format!("{short}@privy.local")
                    } else {
                        email.clone()
                    };
                    // Akun Privy pertama yang masuk otomatis jadi admin (sama seperti
                    // aturan principal ICP pertama dulu), supaya pemilik situs tetap
                    // bisa mengelola akun setelah pindah dari Internet Identity.
                    let privy_count: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM users WHERE privy_did IS NOT NULL",
                        [],
                        |r| r.get(0),
                    )?;
                    let user_count = db::count_users(&conn)?;
                    let role = if privy_count == 0 || user_count == 0 { "admin" } else { "user" };
                    let (secret, public) = crypto::new_keypair();
                    let sealed =
                        crypto::seal(&st.cfg.master_key, &secret).map_err(AppError::internal)?;
                    let id = db::create_user(
                        &conn, &handle, &name, &mail, role, "!privy", &public, &sealed, now, true,
                    )?;
                    db::link_privy_did(&conn, id, &did)?;
                    id
                }
            }
        };
        db::create_session(&conn, &token, id, now, now + max_age)?;
        id
    };

    let user = {
        let conn = st.conn();
        db::find_user_by_id(&conn, user_id)?
            .ok_or_else(|| AppError::internal("pengguna gagal dibuat"))?
    };

    Ok(ok_json(
        json!({ "user": user_json(&user) }),
        Some(auth::session_cookie(&token, max_age, false)),
    ))
}

async fn icp_login(
    State(st): State<SharedState>,
    Json(req): Json<IcpLoginReq>,
) -> ApiResult<Response> {
    let principal = req.principal.trim().to_string();
    let valid = (5..=100).contains(&principal.len())
        && principal
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid {
        return Err(AppError::bad("principal Internet Identity tidak valid"));
    }

    let now = now_secs();
    let token = auth::new_session_token();
    let max_age = st.cfg.session_days * 86_400;

    let user_id = {
        let conn = st.conn();
        let existing = db::find_user_by_icp_principal(&conn, &principal)?;
        let id = match existing {
            Some(u) => {
                if !u.is_active() {
                    return Err(AppError::forbidden("akun ditangguhkan, hubungi admin"));
                }
                u.id
            }
            None => {
                let short: String = principal
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .take(8)
                    .collect();
                let mut handle = format!("icp-{short}");
                let mut i = 2;
                while db::find_user_by_handle(&conn, &handle)?.is_some() {
                    handle = format!("icp-{short}-{i}");
                    i += 1;
                }
                let name = format!("Anggota {short}");
                let email = format!("{short}@icp.local");
                // Principal ICP pertama yang terdaftar menjadi admin (juga untuk database lama
                // yang sudah punya user tanpa icp_principal).
                let icp_count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM users WHERE icp_principal IS NOT NULL",
                    [],
                    |r| r.get(0),
                )?;
                let role = if icp_count == 0 { "admin" } else { "user" };
                let (secret, public) = crypto::new_keypair();
                let sealed =
                    crypto::seal(&st.cfg.master_key, &secret).map_err(AppError::internal)?;
                let id = db::create_user(
                    &conn, &handle, &name, &email, role, "!icp", &public, &sealed, now, true,
                )?;
                db::link_icp_principal(&conn, id, &principal)?;
                id
            }
        };
        db::create_session(&conn, &token, id, now, now + max_age)?;
        id
    };

    let user = {
        let conn = st.conn();
        db::find_user_by_id(&conn, user_id)?
            .ok_or_else(|| AppError::internal("pengguna gagal dibuat"))?
    };

    Ok(ok_json(
        json!({ "user": user_json(&user) }),
        Some(auth::session_cookie(&token, max_age, false)),
    ))
}

#[derive(Deserialize)]
struct UsernameReq {
    handle: String,
    #[serde(default)]
    name: Option<String>,
}

/// Pengguna wajib mengisi username dulu sebelum memakai fitur tulis/token/terbit.
fn require_username(user: &UserRow) -> ApiResult<()> {
    if user.username_set {
        Ok(())
    } else {
        Err(AppError::forbidden(
            "Atur username dulu sebelum memakai fitur ini (buka /atur-username)",
        ))
    }
}

/// Simpan username (handle) + nama tampilan. Handle harus unik & formatnya valid.
async fn set_username(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<UsernameReq>,
) -> ApiResult<Json<Value>> {
    let user = require_user(&st, &headers)?;
    let handle = req.handle.trim().to_lowercase();
    let valid = (3..=24).contains(&handle.len())
        && handle
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && !handle.starts_with('-')
        && !handle.starts_with('_');
    if !valid {
        return Err(AppError::bad(
            "username 3-24 karakter: a-z, 0-9, garis bawah, tanda hubung (tidak diawali - atau _)",
        ));
    }
    let name = match req.name.as_deref().map(|s| s.trim()) {
        Some(n) if !n.is_empty() => {
            if !(2..=60).contains(&n.chars().count()) {
                return Err(AppError::bad("nama tampilan harus 2-60 karakter"));
            }
            n.to_string()
        }
        _ => user.name.clone(),
    };

    {
        let conn = st.conn();
        if let Some(other) = db::find_user_by_handle(&conn, &handle)? {
            if other.id != user.id {
                return Err(AppError::conflict("username sudah dipakai akun lain"));
            }
        }
        db::set_username(&conn, user.id, &handle, &name)?;
    }

    let updated = {
        let conn = st.conn();
        db::find_user_by_id(&conn, user.id)?.ok_or_else(|| AppError::internal("pengguna hilang"))?
    };
    Ok(Json(json!({ "user": user_json(&updated) })))
}

fn ai_rate_limited(err: &str) -> bool {
    let l = err.to_lowercase();
    l.contains("free_limit")
        || l.contains("402")
        || l.contains("429")
        || l.contains("rate limit")
        || l.contains("too many")
}

/// Pemeriksaan konsistensi AI untuk berita yang baru terbit.
/// Bila endpoint gratis sedang dibatasi (1 permintaan/45 dtk), dijadwalkan ulang otomatis di latar belakang.
async fn run_ai_check(state: &SharedState, slug: &str, head_cid: &str, author_id: i64) -> Value {
    let v = run_ai_check_core(state, slug, head_cid, author_id).await;
    let limited = v.get("retrying").and_then(|r| r.as_bool()).unwrap_or(false);
    if limited {
        let st2 = state.clone();
        let (slug2, cid2) = (slug.to_string(), head_cid.to_string());
        tokio::spawn(async move {
            for attempt in 1..=8 {
                tokio::time::sleep(std::time::Duration::from_secs(50)).await;
                let v2 = run_ai_check_core(&st2, &slug2, &cid2, author_id).await;
                if v2.get("checked").and_then(|c| c.as_bool()) == Some(true) {
                    tracing::info!("retry AI #{attempt} selesai untuk {slug2}: {v2}");
                    break;
                }
            }
        });
    }
    v
}

async fn run_ai_check_core(
    state: &SharedState,
    slug: &str,
    head_cid: &str,
    author_id: i64,
) -> Value {
    let rt = {
        let conn = state.conn();
        settings::load(&conn, &state.cfg.master_key, &state.cfg)
    };
    let Some(ai_cfg) = rt.ai.clone() else {
        return json!({ "configured": false });
    };

    let Ok(cid) = cbor::parse_cid(head_cid) else {
        return json!({ "configured": true, "checked": false, "error": "CID tidak valid" });
    };
    let new_doc = state
        .store
        .get(&cid)
        .ok()
        .flatten()
        .and_then(|b| content::read_article(&cid, &b).ok());
    let Some(new_doc) = new_doc else {
        return json!({ "configured": true, "checked": false, "error": "blok artikel tidak ada" });
    };
    let new_text = ai::blocks_text(&new_doc.body);

    let prev_rows = {
        let conn = state.conn();
        db::author_previous_articles(&conn, author_id, slug, 8).unwrap_or_default()
    };
    if prev_rows.is_empty() {
        return json!({ "configured": true, "checked": false, "reason": "belum ada artikel sebelumnya untuk dibandingkan" });
    }

    // (slug, cid, judul, teks) artikel sebelumnya yang topiknya beririsan.
    let mut previous_full: Vec<(String, String, String, String)> = Vec::new();
    let mut previous: Vec<(String, String)> = Vec::new();
    for (p_slug, title, dek, cid_str) in prev_rows {
        if let Ok(pcid) = cbor::parse_cid(&cid_str) {
            if let Some(bytes) = state.store.get(&pcid).ok().flatten() {
                if let Ok(doc) = content::read_article(&pcid, &bytes) {
                    let text = format!("{} — {}\n{}", title, dek, ai::blocks_text(&doc.body));
                    previous_full.push((p_slug, cid_str.clone(), title.clone(), text.clone()));
                    previous.push((title, text));
                }
            }
        }
    }
    if previous.is_empty() {
        return json!({ "configured": true, "checked": false, "reason": "artikel sebelumnya tidak tersedia" });
    }

    // Hanya kirim artikel yang topiknya beririsan: prompt lebih ringkas, hasil lebih fokus.
    let relevant = ai::select_relevant(
        &new_doc.title,
        &new_doc.dek,
        &new_doc.tags,
        &previous,
        3,
    );
    if relevant.is_empty() {
        return json!({
            "configured": true,
            "checked": false,
            "reason": "tidak ada artikel sebelumnya yang topiknya beririsan"
        });
    }
    // Peta artikel relevan -> entri artikel sebelumnya (untuk menandai kedua sisi).
    let rel_orig: Vec<(String, String, String)> = relevant
        .iter()
        .map(|(rt, rx)| {
            previous_full
                .iter()
                .find(|(_, _, t, x)| t == rt && x == rx)
                .map(|(ps, pc, t, _)| (ps.clone(), pc.clone(), t.clone()))
                .unwrap_or_else(|| (previous_full[0].0.clone(), previous_full[0].1.clone(), previous_full[0].2.clone()))
        })
        .collect();

    // Penyedia utama lalu cadangan (kalau yang satu gagal, pindah ke berikutnya).
    let mut providers: Vec<settings::AiConfig> = vec![ai_cfg.clone()];
    providers.extend(rt.ai_fallbacks.iter().cloned());

    match ai::check_with_fallback(
        &state.http,
        &providers,
        &relevant,
        &new_doc.title,
        &new_doc.dek,
        &new_doc.tags,
        &new_text,
    )
    .await
    {
        Ok((verdict, used_model, tried)) => {
            let now = now_secs();
            let mut related_slugs: Vec<String> = Vec::new();
            let trust = {
                let conn = state.conn();
                let _ = db::insert_ai_check(
                    &conn,
                    slug,
                    head_cid,
                    author_id,
                    verdict.consistent,
                    &verdict.reason,
                    &used_model,
                    now,
                );
                // Nilai yang disimpan = jumlah temuan inkonsistensi.
                // Inkonsisten -> +1, konsisten -> tetap (0 kalau belum pernah ada temuan).
                if verdict.consistent {
                    db::user_trust_score(&conn, author_id).unwrap_or(0)
                } else {
                    // AI nggak bisa memastikan sisi mana yang salah (bisa saja artikel
                    // lama yang keliru), jadi kedua sisi yang bertentangan ikut ditandai
                    // inkonsisten. Kalau model nggak menyebut nomor artikelnya, tandai
                    // semua artikel yang dibandingkan.
                    let mut picked: Vec<usize> = verdict
                        .with_articles
                        .iter()
                        .copied()
                        .filter(|i| *i < rel_orig.len())
                        .collect();
                    if picked.is_empty() {
                        picked = (0..rel_orig.len()).collect();
                    }
                    picked.sort_unstable();
                    picked.dedup();
                    for idx in picked {
                        let (p_slug, p_cid, _p_title) = &rel_orig[idx];
                        if !related_slugs.contains(p_slug) {
                            related_slugs.push(p_slug.clone());
                        }
                        let note = format!(
                            "Ditandai inkonsisten karena bertentangan dengan berita baru '{}': {}",
                            new_doc.title, verdict.reason
                        );
                        let _ = db::insert_ai_check(
                            &conn,
                            p_slug,
                            p_cid,
                            author_id,
                            false,
                            &note,
                            &used_model,
                            now,
                        );
                        // Simpan pasangan unik: pemeriksaan ulang pasangan yang sama
                        // tidak menambah hitungan inkonsistensi penulis lagi.
                        let _ = db::insert_inconsistency(
                            &conn,
                            slug,
                            p_slug,
                            &verdict.reason,
                            now,
                        );
                    }
                    db::recount_user_inconsistency(&conn, author_id).unwrap_or(0)
                }
            };
            json!({
                "configured": true,
                "checked": true,
                "consistent": verdict.consistent,
                "inconsistent": !verdict.consistent,
                "same_topic": verdict.same_topic,
                "conflicts": verdict.conflicts,
                "related_slugs": related_slugs,
                "reason": verdict.reason,
                "trust_score": trust,
                "model": used_model,
                "providers_tried": tried,
                "compared": relevant.len(),
            })
        }
        Err(e) => {
            tracing::warn!("pemeriksaan AI gagal untuk {slug}: {e}");
            if ai_rate_limited(&e) {
                json!({
                    "configured": true,
                    "checked": false,
                    "retrying": true,
                    "error": "Semua penyedia AI sedang dibatasi — pemeriksaan diulang otomatis di latar belakang."
                })
            } else {
                json!({ "configured": true, "checked": false, "error": e })
            }
        }
    }
}

/// Periksa ulang berita dengan AI secara manual (penulis atau admin).
async fn ai_recheck(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let user = require_user(&st, &headers)?;
    let article = {
        let conn = st.conn();
        db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?
    };
    if !can_edit(&user, &article) {
        return Err(AppError::forbidden(
            "hanya penulis atau admin yang boleh memeriksa berita ini",
        ));
    }
    let v = run_ai_check(&st, &slug, &article.head_cid, article.author_id).await;
    Ok(Json(v))
}

/// Profil publik penulis: identitas + jumlah temuan inkonsistensi.
async fn penulis_profile(
    State(st): State<SharedState>,
    Path(handle): Path<String>,
) -> ApiResult<Json<Value>> {
    let conn = st.conn();
    let user = db::find_user_by_handle(&conn, &handle)?
        .ok_or_else(|| AppError::not_found("penulis tidak ditemukan"))?;
    let articles = db::author_published_count(&conn, user.id)?;
    Ok(Json(json!({
        "handle": user.handle,
        "name": user.name,
        "fingerprint": user.fingerprint(),
        "trust_score": user.trust_score,
        "articles": articles,
        "since": user.created_at,
    })))
}

// ---------------------------------------------------------------------------
// Artikel
// ---------------------------------------------------------------------------

async fn list_articles(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let limit = q
        .get("limit")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(20)
        .clamp(1, 100);
    let offset = q
        .get("offset")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0)
        .max(0);
    let mine = matches!(q.get("mine").map(|s| s.as_str()), Some("1") | Some("true"));

    let mut filter = ListFilter {
        status: Some("published".into()),
        section: q.get("section").cloned().filter(|s| !s.is_empty()),
        q: q.get("q").cloned().filter(|s| !s.is_empty()),
        author: q.get("penulis").cloned().filter(|s| !s.is_empty()),
        limit,
        offset,
    };

    if mine {
        let user = require_user(&st, &headers)?;
        require_username(&user)?;
        filter.author = Some(user.handle.clone());
        filter.status = match q.get("status").map(|s| s.as_str()) {
            Some("draft") => Some("draft".into()),
            Some("published") => Some("published".into()),
            Some("archived") => Some("archived".into()),
            Some("all") | None => None,
            Some(other) => return Err(AppError::bad(format!("status tidak dikenal: {other}"))),
        };
    }

    let conn = st.conn();
    let rows = db::list_articles(&conn, &filter)?;
    drop(conn);
    let items: Vec<Value> = rows
        .iter()
        .map(|a| {
            let mut v = article_json(a);
            if let Some(img) = cover_image(&st, &a.head_cid) {
                v["image"] = Value::String(img);
            }
            v
        })
        .collect();

    Ok(Json(
        json!({ "items": items, "limit": limit, "offset": offset }),
    ))
}

async fn get_article(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let viewer = session_user(&st, &headers);
    let (article, history) = {
        let conn = st.conn();
        let article = db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?;
        if article.status != "published" {
            let Some(user) = viewer.as_ref() else {
                return Err(AppError::not_found("berita tidak ditemukan"));
            };
            if !can_edit(user, &article) {
                return Err(AppError::not_found("berita tidak ditemukan"));
            }
        }
        let history = db::list_revisions(&conn, &slug)?;
        (article, history)
    };

    let head_cid = cbor::parse_cid(&article.head_cid).map_err(AppError::internal)?;
    let bytes = st
        .store
        .get(&head_cid)?
        .ok_or_else(|| AppError::internal("blok berita hilang dari blockstore"))?;
    let doc = content::read_article(&head_cid, &bytes).map_err(AppError::internal)?;
    let report = verify::verify_root(&StoreSource(&st.store), &head_cid);

    Ok(Json(json!({
        "article": doc,
        "meta": article_json(&article),
        "history": history,
        "verify": report,
        "needs_publish": article.status == "published" && report.article.as_ref().map(|a| a.rev as i64 != article.rev).unwrap_or(false),
    })))
}

async fn create_article(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(mut input): Json<ArticleInput>,
) -> ApiResult<Response> {
    let user = require_user(&st, &headers)?;
    if !user.can_write() {
        return Err(AppError::forbidden("akun tidak punya izin menulis"));
    }
    require_username(&user)?;

    // Slug: pakai dari body bila valid, kalau kosong turunkan dari judul.
    input.slug = input.slug.trim().to_lowercase();
    if input.slug.is_empty() {
        input.slug = content::slugify(&input.title);
    }
    if !content::valid_slug(&input.slug) {
        return Err(AppError::bad("slug tidak valid"));
    }
    input.tags = auth::normalize_tags(&input.tags);
    input.section = content::normalize_section(&input.section)
        .unwrap_or("Umum")
        .to_string();
    content::validate_input(&input).map_err(AppError::bad)?;

    let secret = load_author_secret(&st, &user)?;
    let now = now_secs();
    let tags_json = serde_json::to_string(&input.tags)?;

    let (slug, cid, bytes) = {
        let conn = st.conn();
        let slug = unique_slug(&conn, &input.slug)?;
        input.slug = slug.clone();
        let (cid, bytes) =
            content::build_article(&input, &author_ref(&user), 1, now, None, &secret)
                .map_err(AppError::internal)?;
        (slug, cid, bytes)
    };

    st.store
        .put_verified(&cid, &bytes)
        .map_err(AppError::internal)?;

    {
        let conn = st.conn();
        db::insert_article(
            &conn,
            &slug,
            user.id,
            &cid.to_string(),
            input.title.trim(),
            input.dek.trim(),
            input.section.trim(),
            &tags_json,
            "draft",
            now,
        )?;
        db::insert_revision(
            &conn,
            &cid.to_string(),
            &slug,
            1,
            None,
            user.id,
            now,
            "draf awal",
            bytes.len() as i64,
        )?;
    }

    // Mode otomatisasi: ?publish=1 → langsung terbitkan setelah dibuat.
    // Bila konten memuat pola sensitif, tambahkan juga ?acknowledge=1.
    if matches!(
        q.get("publish").map(|s| s.as_str()),
        Some("1") | Some("true") | Some("yes")
    ) {
        let ack = matches!(
            q.get("acknowledge").map(|s| s.as_str()),
            Some("1") | Some("true") | Some("yes")
        );
        let insp = inspect::inspect(&st, &slug)
            .await
            .map_err(|e| AppError::internal(format!("pemeriksaan pra-terbit gagal: {e}")))?;
        if insp.needs_ack && !ack {
            return Ok((
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "Konten memuat data berpotensi sensitif. Tambahkan ?acknowledge=1 untuk tetap menerbitkan.",
                    "needs_ack": true,
                    "inspect": insp,
                    "slug": slug,
                    "cid": cid.to_string(),
                    "rev": 1,
                })),
            )
                .into_response());
        }

        let outcome = publish::publish_article(&st, &slug)
            .await
            .map_err(|e| AppError::internal(e))?;
        {
            let conn = st.conn();
            db::set_article_status(&conn, &slug, "published", Some(now_secs()))?;
        }

        let ai_result = run_ai_check(&st, &slug, &cid.to_string(), user.id).await;

        return Ok(Json(json!({
            "slug": slug,
            "cid": cid.to_string(),
            "rev": 1,
            "status": "published",
            "published": outcome,
            "ai": ai_result,
        }))
        .into_response());
    }

    Ok(Json(json!({
        "slug": slug,
        "cid": cid.to_string(),
        "rev": 1,
        "status": "draft",
        "title": input.title,
    }))
    .into_response())
}

async fn update_article(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Json(mut input): Json<ArticleInput>,
) -> ApiResult<Json<Value>> {
    let user = require_user(&st, &headers)?;
    require_username(&user)?;
    let article = {
        let conn = st.conn();
        db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?
    };
    if !can_edit(&user, &article) {
        return Err(AppError::forbidden(
            "hanya penulis atau admin yang boleh mengubah",
        ));
    }
    if article.status == "archived" {
        return Err(AppError::conflict("berita sudah diarsipkan"));
    }

    input.slug = slug.clone();
    input.tags = auth::normalize_tags(&input.tags);
    input.section = content::normalize_section(&input.section)
        .unwrap_or("Umum")
        .to_string();
    content::validate_input(&input).map_err(AppError::bad)?;

    let secret = load_author_secret(&st, &user)?;
    let now = now_secs();
    let rev = (article.rev + 1) as u64;
    let prev = cbor::parse_cid(&article.head_cid).map_err(AppError::internal)?;
    let tags_json = serde_json::to_string(&input.tags)?;

    let (cid, bytes) =
        content::build_article(&input, &author_ref(&user), rev, now, Some(prev), &secret)
            .map_err(AppError::internal)?;
    st.store
        .put_verified(&cid, &bytes)
        .map_err(AppError::internal)?;

    {
        let conn = st.conn();
        let updated = db::update_article_head(
            &conn,
            &slug,
            &cid.to_string(),
            rev as i64,
            input.title.trim(),
            input.dek.trim(),
            input.section.trim(),
            &tags_json,
            now,
        )?;
        if updated == 0 {
            return Err(AppError::not_found("berita tidak ditemukan"));
        }
        db::insert_revision(
            &conn,
            &cid.to_string(),
            &slug,
            rev as i64,
            Some(&prev.to_string()),
            user.id,
            now,
            "revisi",
            bytes.len() as i64,
        )?;
    }

    Ok(Json(json!({
        "slug": slug,
        "cid": cid.to_string(),
        "rev": rev,
        "needs_publish": article.status == "published",
        "status": article.status,
    })))
}

fn parse_ack(body: &Bytes) -> bool {
    if body.is_empty() {
        return false;
    }
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("acknowledge").and_then(|b| b.as_bool()))
        .unwrap_or(false)
}

async fn publish_article(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let user = require_user(&st, &headers)?;
    require_username(&user)?;
    let article = {
        let conn = st.conn();
        db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?
    };
    if !can_edit(&user, &article) {
        return Err(AppError::forbidden(
            "hanya penulis atau admin yang boleh menerbitkan",
        ));
    }
    if article.status == "archived" {
        return Err(AppError::conflict("berita sudah diarsipkan"));
    }

    // Gerbang pra-terbit: periksa isi konten sebelum ada data yang diunggah keluar.
    let insp = inspect::inspect(&st, &slug)
        .await
        .map_err(|e| AppError::internal(format!("pemeriksaan pra-terbit gagal: {e}")))?;
    if insp.needs_ack && !parse_ack(&body) {
        return Ok((
            StatusCode::CONFLICT,
            Json(json!({
                "error": "Konten memuat data berpotensi sensitif. Periksa hasil pemeriksaan lalu konfirmasi ulang.",
                "needs_ack": true,
                "inspect": insp,
            })),
        )
            .into_response());
    }

    let outcome = publish::publish_article(&st, &slug)
        .await
        .map_err(|e| AppError::internal(format!("penerbitan gagal: {e}")))?;

    {
        let conn = st.conn();
        db::set_article_status(&conn, &slug, "published", Some(now_secs()))?;
    }

    // Pemeriksaan konsistensi AI: inkonsisten → jumlah inkonsistensi penulis +1.
    let ai_result = run_ai_check(&st, &slug, &article.head_cid, article.author_id).await;

    Ok(Json(json!({ "ok": true, "publish": outcome, "ai": ai_result })).into_response())
}

async fn inspect_article(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let user = require_user(&st, &headers)?;
    require_username(&user)?;
    let article = {
        let conn = st.conn();
        db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?
    };
    if !can_edit(&user, &article) {
        return Err(AppError::forbidden("hanya penulis atau admin"));
    }
    let insp = inspect::inspect(&st, &slug)
        .await
        .map_err(|e| AppError::internal(format!("pemeriksaan pra-terbit gagal: {e}")))?;
    Ok(Json(serde_json::to_value(&insp)?))
}

// --- Pengaturan (admin) -----------------------------------------------------

#[derive(Deserialize)]
struct IpfsReq {
    #[serde(default)]
    api: String,
    #[serde(default)]
    gateway: String,
}

#[derive(Deserialize)]
struct StorjReq {
    enabled: bool,
    #[serde(default)]
    endpoint: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    bucket: String,
    #[serde(default)]
    access_key: String,
    #[serde(default)]
    secret_key: String,
    #[serde(default)]
    public_base: String,
}

#[derive(Deserialize)]
struct AiReq {
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    fallbacks: String,
}

#[derive(Deserialize)]
struct SettingsReq {
    ipfs: IpfsReq,
    #[serde(default)]
    storj: Option<StorjReq>,
    #[serde(default)]
    ai: Option<AiReq>,
}

async fn admin_get_settings(
    State(st): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let _admin = require_admin(&st, &headers)?;
    let conn = st.conn();
    Ok(Json(settings::admin_json(
        &conn,
        &st.cfg.master_key,
        &st.cfg,
    )))
}

async fn admin_put_settings(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<SettingsReq>,
) -> ApiResult<Json<Value>> {
    let _admin = require_admin(&st, &headers)?;
    let now = now_secs();
    let ipfs_form = settings::IpfsForm {
        api: req.ipfs.api,
        gateway: req.ipfs.gateway,
    };
    {
        let conn = st.conn();
        settings::save_ipfs(&conn, &ipfs_form, now).map_err(AppError::bad)?;
        if let Some(storj) = req.storj {
            let storj_form = settings::StorjForm {
                enabled: storj.enabled,
                endpoint: storj.endpoint,
                region: storj.region,
                bucket: storj.bucket,
                access_key: storj.access_key,
                secret_key: storj.secret_key,
                public_base: storj.public_base,
            };
            settings::save_storj(&conn, &st.cfg.master_key, &storj_form, now)
                .map_err(AppError::bad)?;
        }
        if let Some(ai_req) = req.ai {
            let ai_form = settings::AiForm {
                base_url: ai_req.base_url,
                model: ai_req.model,
                api_key: ai_req.api_key,
                fallbacks: ai_req.fallbacks,
            };
            settings::save_ai(&conn, &st.cfg.master_key, &ai_form, now).map_err(AppError::bad)?;
        }
    }
    let conn = st.conn();
    Ok(Json(settings::admin_json(
        &conn,
        &st.cfg.master_key,
        &st.cfg,
    )))
}

#[derive(Deserialize)]
struct TestTargetReq {
    target: String,
}

/// Unggah ulang seluruh arsip lokal (semua blok + berkas CAR + heads/latest.json) ke Storj.
/// Dipakai saat Storj baru diaktifkan, atau untuk memastikan cadangan lengkap.
async fn admin_sync_storj(
    State(st): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let _admin = require_admin(&st, &headers)?;
    let (rt, index_head, published_count) = {
        let conn = st.conn();
        let rt = settings::load(&conn, &st.cfg.master_key, &st.cfg);
        (
            rt,
            db::latest_index_head(&conn)?,
            db::published_heads(&conn)?.len(),
        )
    };
    let Some(storj) = rt.storj else {
        return Err(AppError::bad(
            "Storj belum diatur / dimatikan — isi dan aktifkan bagian Storj dulu",
        ));
    };

    let now = now_secs();
    let mut errors: Vec<String> = Vec::new();

    // 1) semua blok dag-cbor
    let blocks = st.store.list_all()?;
    let mut uploaded = 0usize;
    for (cid, bytes) in &blocks {
        if errors.len() > 20 {
            errors.push("terlalu banyak galat — sinkronisasi dihentikan".into());
            break;
        }
        match storj
            .put(
                &st.http,
                &format!("blocks/{cid}"),
                bytes.clone(),
                "application/vnd.ipld.dag-cbor",
            )
            .await
        {
            Ok(()) => uploaded += 1,
            Err(e) => errors.push(e),
        }
    }

    // 2) berkas CAR
    let mut cars = 0usize;
    if let Ok(entries) = std::fs::read_dir(st.cfg.car_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("car") {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            match std::fs::read(&path) {
                Ok(bytes) => match storj
                    .put(
                        &st.http,
                        &format!("car/{name}"),
                        bytes,
                        "application/vnd.ipld.car",
                    )
                    .await
                {
                    Ok(()) => cars += 1,
                    Err(e) => errors.push(e),
                },
                Err(e) => errors.push(format!("baca CAR {name}: {e}")),
            }
        }
    }

    // 3) penanda indeks terakhir
    let mut head_uploaded = false;
    if let Some(index_cid) = &index_head {
        let latest = json!({
            "site": st.cfg.site_name,
            "index": index_cid,
            "articles": published_count,
            "blocks": blocks.len(),
            "updated": now,
            "note": "sinkronisasi penuh dari node lokal",
        });
        match storj
            .put(
                &st.http,
                "heads/latest.json",
                latest.to_string().into_bytes(),
                "application/json",
            )
            .await
        {
            Ok(()) => head_uploaded = true,
            Err(e) => errors.push(e),
        }
    }

    let ok = errors.is_empty();
    {
        let conn = st.conn();
        let _ = db::log_publish(
            &conn,
            index_head.as_deref().unwrap_or("-"),
            "storj-sync",
            if ok { "ok" } else { "err" },
            &format!("{uploaded}/{} blok · {cars} CAR", blocks.len()),
            now,
        );
    }

    Ok(Json(json!({
        "ok": ok,
        "blocks": uploaded,
        "blocks_total": blocks.len(),
        "cars": cars,
        "head_uploaded": head_uploaded,
        "errors": errors,
    })))
}

async fn admin_test_settings(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<TestTargetReq>,
) -> ApiResult<Json<Value>> {
    let _admin = require_admin(&st, &headers)?;
    let rt = {
        let conn = st.conn();
        settings::load(&conn, &st.cfg.master_key, &st.cfg)
    };
    match req.target.as_str() {
        "ipfs" => match ipfs::ping(&st.http, &rt.ipfs_api).await {
            Ok(version) => Ok(Json(json!({
                "ok": true,
                "detail": format!("Kubo {version} menjawab di {}", rt.ipfs_api)
            }))),
            Err(e) => Ok(Json(json!({
                "ok": false,
                "detail": format!("{e} — node akan dijalankan otomatis (diunduh bila perlu) saat terbit")
            }))),
        },
        "storj" => match &rt.storj {
            None => Ok(Json(
                json!({ "ok": false, "detail": "Storj belum diatur / dimatikan" }),
            )),
            Some(storj) => match storj.head_bucket(&st.http).await {
                Ok(detail) => Ok(Json(json!({ "ok": true, "detail": detail }))),
                Err(e) => Ok(Json(json!({ "ok": false, "detail": e }))),
            },
        },
        other => Err(AppError::bad(format!("target tidak dikenal: {other}"))),
    }
}

/// Daftar penulis + artikel terbit mereka, bisa difilter per rubrik.
async fn authors_overview(
    State(st): State<SharedState>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let section = q
        .get("section")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("semua"));

    let conn = st.conn();
    let authors = db::authors_overview(&conn, section.as_deref())?;
    let out: Vec<Value> = authors
        .into_iter()
        .map(|a| {
            json!({
                "handle": a.handle,
                "name": a.name,
                "fingerprint": a.fingerprint,
                "pubkey": a.pubkey,
                "articles": a.items.len(),
                "revisions": a.revisions,
                "last_published_at": a.last_published_at,
                "items": a.items,
            })
        })
        .collect();

    Ok(Json(json!({ "section": section, "authors": out })))
}

async fn archive_article(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let user = require_user(&st, &headers)?;
    require_username(&user)?;
    let article = {
        let conn = st.conn();
        db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?
    };
    if !can_edit(&user, &article) {
        return Err(AppError::forbidden("hanya penulis atau admin"));
    }
    {
        let conn = st.conn();
        db::set_article_status(&conn, &slug, "archived", None)?;
    }
    let (index_cid, _, _) = publish::rebuild_index(&st, None).map_err(AppError::internal)?;
    Ok(Json(
        json!({ "ok": true, "status": "archived", "index_cid": index_cid.to_string() }),
    ))
}

async fn delete_article(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let _admin = require_admin(&st, &headers)?;
    let purge = matches!(
        q.get("purge").map(|s| s.as_str()),
        Some("1") | Some("true")
    );

    if !purge {
        // Penghapusan lunak (default): tarik dari indeks, blok & riwayat tetap tersimpan.
        {
            let conn = st.conn();
            db::get_article(&conn, &slug)?
                .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?;
            db::set_article_status(&conn, &slug, "archived", None)?;
        }
        let (index_cid, _, _) = publish::rebuild_index(&st, None).map_err(AppError::internal)?;
        {
            let conn = st.conn();
            let _ = db::insert_index_head(&conn, &index_cid.to_string(), now_secs());
        }
        return Ok(Json(json!({
            "ok": true,
            "status": "archived",
            "index_cid": index_cid.to_string(),
        })));
    }

    // Hapus permanen (admin): buang baris DB, berkas CAR, blok yang tak terpakai, lepas pin Kubo.
    let removed_cids: Vec<String> = {
        let conn = st.conn();
        db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?;
        let revs = db::list_revisions(&conn, &slug)?;
        db::delete_article_rows(&conn, &slug)?;
        revs.into_iter().map(|r| r.cid).collect()
    };

    let (index_cid, _, _) = publish::rebuild_index(&st, None).map_err(AppError::internal)?;
    {
        let conn = st.conn();
        let _ = db::insert_index_head(&conn, &index_cid.to_string(), now_secs());
    }
    let removed_blocks = publish::gc_unreferenced(&st).map_err(AppError::internal)?;

    // Berkas CAR milik slug ini.
    let mut car_removed = 0usize;
    if let Ok(entries) = std::fs::read_dir(st.cfg.car_dir()) {
        let prefix = format!("{slug}-");
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(&prefix) && name.ends_with(".car") && std::fs::remove_file(e.path()).is_ok()
            {
                car_removed += 1;
            }
        }
    }

    // Lepas pin Kubo (best-effort; kalau Kubo tidak jalan, abaikan).
    let ipfs_api = {
        let conn = st.conn();
        settings::load(&conn, &st.cfg.master_key, &st.cfg).ipfs_api
    };
    for cid in &removed_cids {
        let _ = crate::ipfs::pin_rm(&st.http, &ipfs_api, cid).await;
    }

    Ok(Json(json!({
        "ok": true,
        "purged": true,
        "slug": slug,
        "revisions_removed": removed_cids.len(),
        "blocks_removed": removed_blocks,
        "car_files_removed": car_removed,
        "index_cid": index_cid.to_string(),
    })))
}

async fn article_history(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let viewer = session_user(&st, &headers);
    let (article, revisions) = {
        let conn = st.conn();
        let article = db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?;
        if article.status != "published" {
            let Some(user) = viewer.as_ref() else {
                return Err(AppError::not_found("berita tidak ditemukan"));
            };
            if !can_edit(user, &article) {
                return Err(AppError::not_found("berita tidak ditemukan"));
            }
        }
        let revisions = db::list_revisions(&conn, &slug)?;
        (article, revisions)
    };

    let mut items = Vec::new();
    for rev in revisions {
        let sig_ok = match cbor::parse_cid(&rev.cid) {
            Ok(cid) => match st.store.get(&cid) {
                Ok(Some(bytes)) => match cbor::decode(&bytes) {
                    Ok(node) => content::verify_article_node(&node).is_ok(),
                    Err(_) => false,
                },
                _ => false,
            },
            Err(_) => false,
        };
        let mut value = serde_json::to_value(&rev)?;
        if let Value::Object(map) = &mut value {
            map.insert("sig_ok".into(), Value::Bool(sig_ok));
        }
        items.push(value);
    }

    Ok(Json(json!({
        "slug": slug,
        "head_cid": article.head_cid,
        "rev": article.rev,
        "items": items,
    })))
}

async fn get_revision(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path((slug, cid_str)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let viewer = session_user(&st, &headers);
    let revision = {
        let conn = st.conn();
        db::get_revision(&conn, &cid_str)?
            .ok_or_else(|| AppError::not_found("revisi tidak ditemukan"))?
    };
    if revision.slug != slug {
        return Err(AppError::not_found("revisi bukan milik berita ini"));
    }
    {
        let conn = st.conn();
        let article = db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?;
        if article.status != "published" {
            let Some(user) = viewer.as_ref() else {
                return Err(AppError::not_found("berita tidak ditemukan"));
            };
            if !can_edit(user, &article) {
                return Err(AppError::not_found("berita tidak ditemukan"));
            }
        }
    }

    let cid = cbor::parse_cid(&cid_str).map_err(AppError::bad)?;
    let bytes = st
        .store
        .get(&cid)?
        .ok_or_else(|| AppError::not_found("blok revisi hilang"))?;
    let doc = content::read_article(&cid, &bytes).map_err(AppError::internal)?;

    Ok(Json(json!({ "revision": revision, "article": doc })))
}

async fn article_car(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> ApiResult<Response> {
    let viewer = session_user(&st, &headers);
    let article = {
        let conn = st.conn();
        db::get_article(&conn, &slug)?
            .ok_or_else(|| AppError::not_found("berita tidak ditemukan"))?
    };
    if article.status != "published" {
        let Some(user) = viewer.as_ref() else {
            return Err(AppError::not_found("berita tidak ditemukan"));
        };
        if !can_edit(user, &article) {
            return Err(AppError::not_found("berita tidak ditemukan"));
        }
    }

    let head = cbor::parse_cid(&article.head_cid).map_err(AppError::internal)?;
    let car_bytes = st.store.car_of(&head).map_err(AppError::internal)?;
    let filename = format!("{slug}-{}.car", &head.to_string()[..12]);

    let mut resp = car_bytes.into_response();
    let headers_mut = resp.headers_mut();
    headers_mut.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.ipld.car"),
    );
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        headers_mut.insert(header::CONTENT_DISPOSITION, v);
    }
    if let Ok(v) = HeaderValue::from_str(&format!("\"{head}\"")) {
        headers_mut.insert(header::ETAG, v);
    }
    Ok(resp)
}

// ---------------------------------------------------------------------------
// Verifikasi publik & blok
// ---------------------------------------------------------------------------

async fn verify_cid(
    State(st): State<SharedState>,
    Path(cid_str): Path<String>,
) -> ApiResult<Json<Value>> {
    let cid = cbor::parse_cid(&cid_str).map_err(AppError::bad)?;
    if !st.store.has(&cid) {
        return Err(AppError::not_found(
            "blok tidak ada di node ini. Unggah berkas .car ke halaman verifikasi, atau pakai `bitstract-verify <cid> --gateway https://dweb.link`",
        ));
    }
    let report = verify::verify_root(&StoreSource(&st.store), &cid);
    Ok(Json(serde_json::to_value(&report)?))
}

async fn verify_car(State(_st): State<SharedState>, body: Bytes) -> ApiResult<Json<Value>> {
    if body.is_empty() {
        return Err(AppError::bad("badan request kosong; kirim isi berkas .car"));
    }
    let report = verify::verify_car(&body);
    Ok(Json(serde_json::to_value(&report)?))
}

/// Graf Merkle DAG dari sebuah CID (atau `index` = indeks terbit terakhir).
async fn dag_graph(
    State(st): State<SharedState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    // Graf indeks: /api/dag/index?section=AI (section opsional, hanya artikel rubrik itu)
    if id == "index" {
        let section = q
            .get("section")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("semua"));

        let (root_cid, slug_filter) = {
            let conn = st.conn();
            let latest = db::latest_index_head(&conn)?
                .ok_or_else(|| AppError::not_found("belum ada indeks terbit"))?;
            let slugs = db::published_slugs_in_section(&conn, section.as_deref())?;
            (latest, slugs)
        };

        let root = cbor::parse_cid(&root_cid).map_err(AppError::internal)?;
        if !st.store.has(&root) {
            return Err(AppError::not_found("blok indeks tidak ada di blockstore"));
        }

        let allow: HashSet<String> = slug_filter.into_iter().collect();
        let graph = crate::graph::build_index_graph(
            &StoreSource(&st.store),
            &[root],
            if section.is_some() {
                Some(&allow)
            } else {
                None
            },
        );
        return Ok(Json(serde_json::to_value(&graph)?));
    }

    let cid = cbor::parse_cid(&id).map_err(AppError::bad)?;
    if !st.store.has(&cid) {
        return Err(AppError::not_found("blok tidak ada di node ini"));
    }

    let mut graph = crate::graph::build(&StoreSource(&st.store), &cid);

    // Root artikel: tambahkan simpul akun penulis di depan → akun → versi 1 → versi 2 → …
    if graph.kind == "article" {
        if let Some(bytes) = st.store.get(&cid).ok().flatten() {
            if let Ok(doc) = content::read_article(&cid, &bytes) {
                if let Ok(pk) = hex::decode(&doc.author.pubkey) {
                    if let Ok((code, _)) = content::author_identity(&doc.author.handle, &pk) {
                        let trust = {
                            let conn = st.conn();
                            db::find_user_by_handle(&conn, &doc.author.handle)
                                .ok()
                                .flatten()
                                .map(|u| u.trust_score)
                                .unwrap_or(0)
                        };
                        let genesis = graph.root.clone();
                        graph.edges.push(crate::graph::DagEdge {
                            from: code.to_string(),
                            to: genesis,
                            label: "berita".into(),
                            kind: "author-article".into(),
                        });
                        graph.nodes.insert(
                            0,
                            crate::graph::DagNode {
                                id: code.to_string(),
                                kind: "author".into(),
                                label: doc.author.handle.clone(),
                                title: Some(doc.author.name.clone()),
                                slug: Some(doc.author.handle.clone()),
                                rev: None,
                                size: 0,
                                sig_ok: None,
                                missing: false,
                                trust: Some(trust),
                            },
                        );
                        graph.root = code.to_string();
                        graph.kind = "author".into();
                    }
                }
            }
        }
    }

    Ok(Json(serde_json::to_value(&graph)?))
}

/// Graf penulis: tiap akun = simpul berkode (CID node bs.author/1), bercabang ke berita
/// terbit masing-masing lalu rantai revisi. Opsional difilter satu rubrik.
/// GET /api/dag/authors?section=AI
async fn dag_authors(
    State(st): State<SharedState>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let section = q
        .get("section")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("semua"));

    let overview = {
        let conn = st.conn();
        db::authors_overview(&conn, section.as_deref())?
    };

    let mut seeds: Vec<crate::graph::AuthorSeed> = Vec::new();
    for a in overview {
        let Ok(pubkey) = hex::decode(&a.pubkey) else {
            continue;
        };
        let Ok((code, _)) = content::author_identity(&a.handle, &pubkey) else {
            continue;
        };
        let mut heads = Vec::new();
        for it in &a.items {
            if let Ok(c) = cbor::parse_cid(&it.head_cid) {
                if st.store.has(&c) {
                    heads.push(c);
                }
            }
        }
        if heads.is_empty() {
            continue;
        }
        seeds.push(crate::graph::AuthorSeed {
            code,
            handle: a.handle,
            name: a.name,
            trust: a.trust_score,
            heads,
        });
    }

    let graph = crate::graph::build_author_graph(&StoreSource(&st.store), &seeds);
    Ok(Json(serde_json::to_value(&graph)?))
}

/// Gateway IPFS lokal: `/ipfs/{cid}` menampilkan blok sebagai DAG-JSON rapi (bisa dibaca di browser),
/// `?format=raw` mengembalikan byte dag-cbor apa adanya.
async fn ipfs_get(
    State(st): State<SharedState>,
    Path(cid_str): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let cid = cbor::parse_cid(&cid_str).map_err(AppError::bad)?;
    let bytes = st
        .store
        .get(&cid)?
        .ok_or_else(|| AppError::not_found("blok tidak ada di node ini"))?;

    if matches!(q.get("format").map(|s| s.as_str()), Some("raw")) {
        let mut resp = bytes.into_response();
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/vnd.ipld.dag-cbor"),
        );
        resp.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
        return Ok(resp);
    }

    let node = cbor::decode(&bytes).map_err(AppError::internal)?;
    let pretty = serde_json::to_string_pretty(&cbor::ipld_to_json(&node))?;
    let mut resp = pretty.into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    Ok(resp)
}

async fn get_block(
    State(st): State<SharedState>,
    Path(cid_str): Path<String>,
) -> ApiResult<Response> {
    let cid = cbor::parse_cid(&cid_str).map_err(AppError::bad)?;
    let bytes = st
        .store
        .get(&cid)?
        .ok_or_else(|| AppError::not_found("blok tidak ada"))?;

    let mut resp = bytes.into_response();
    let headers_mut = resp.headers_mut();
    headers_mut.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.ipld.dag-cbor"),
    );
    headers_mut.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    if let Ok(v) = HeaderValue::from_str(&format!("\"{cid}\"")) {
        headers_mut.insert(header::ETAG, v);
    }
    Ok(resp)
}

// ---------------------------------------------------------------------------
// Admin
// ---------------------------------------------------------------------------

async fn admin_users(State(st): State<SharedState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _admin = require_admin(&st, &headers)?;
    let conn = st.conn();
    let users = db::list_users(&conn)?;
    let items: Vec<Value> = users.iter().map(user_json).collect();
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
struct AdminUserReq {
    role: Option<String>,
    status: Option<String>,
}

async fn admin_update_user(
    State(st): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<AdminUserReq>,
) -> ApiResult<Json<Value>> {
    let admin = require_admin(&st, &headers)?;
    if id == admin.id && (req.role.is_some() || req.status.is_some()) {
        return Err(AppError::bad(
            "tidak bisa mengubah peran/status akun sendiri",
        ));
    }
    let (user, role, status) = {
        let conn = st.conn();
        let user = db::find_user_by_id(&conn, id)?
            .ok_or_else(|| AppError::not_found("pengguna tidak ditemukan"))?;
        let role = req.role.unwrap_or_else(|| user.role.clone());
        let status = req.status.unwrap_or_else(|| user.status.clone());
        if !matches!(role.as_str(), "admin" | "editor" | "user") {
            return Err(AppError::bad("peran tidak dikenal"));
        }
        if !matches!(status.as_str(), "active" | "suspended") {
            return Err(AppError::bad("status tidak dikenal"));
        }
        db::update_user_moderation(&conn, id, &role, &status)?;
        (user, role, status)
    };
    Ok(Json(
        json!({ "ok": true, "user": { "id": id, "handle": user.handle, "role": role, "status": status } }),
    ))
}

// ---------------------------------------------------------------------------
// Halaman HTML
// ---------------------------------------------------------------------------

async fn serve_page(st: &AppState, file: &str) -> Response {
    let path = st.cfg.web_dir.join(file);
    match tokio::fs::read_to_string(&path).await {
        Ok(html) => Html(html).into_response(),
        Err(e) => {
            tracing::error!("halaman {} gagal dibaca: {e}", path.display());
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Html(format!(
                    "<!doctype html><meta charset=\"utf-8\"><title>BitStract</title><body style=\"font-family:Georgia,serif;padding:3rem\"><h1>Halaman belum tersedia</h1><p>Berkas <code>{file}</code> tidak ditemukan di <code>{}</code>.</p></body>",
                    st.cfg.web_dir.display()
                )),
            )
                .into_response()
        }
    }
}

async fn page_index(State(st): State<SharedState>) -> Response {
    serve_page(&st, "index.html").await
}
async fn page_berita(State(st): State<SharedState>) -> Response {
    serve_page(&st, "berita.html").await
}
async fn page_penulis(State(st): State<SharedState>) -> Response {
    serve_page(&st, "index.html").await
}
async fn page_verifikasi(State(st): State<SharedState>) -> Response {
    serve_page(&st, "verifikasi.html").await
}
async fn page_dashboard(State(st): State<SharedState>) -> Response {
    serve_page(&st, "dashboard.html").await
}
async fn page_masuk(State(st): State<SharedState>) -> Response {
    serve_page(&st, "masuk.html").await
}
async fn page_daftar(State(st): State<SharedState>) -> Response {
    serve_page(&st, "daftar.html").await
}
async fn page_atur_username(State(st): State<SharedState>) -> Response {
    serve_page(&st, "atur-username.html").await
}

/// Berkas statis pendukung PWA (service worker & manifest) dari folder web/.
async fn serve_web_file(st: &AppState, file: &str, content_type: &'static str) -> Response {
    let path = st.cfg.web_dir.join(file);
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            [(header::CONTENT_TYPE, HeaderValue::from_static(content_type))],
            bytes,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "tidak ditemukan").into_response(),
    }
}

/// Unduh langsung berkas APK Android (web/download/bitstract.apk).
async fn download_apk(State(st): State<SharedState>) -> Response {
    let path = st.cfg.web_dir.join("download").join("bitstract.apk");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/vnd.android.package-archive"),
                ),
                (
                    header::CONTENT_DISPOSITION,
                    HeaderValue::from_static("attachment; filename=\"bitstract.apk\""),
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Html(
                "<!doctype html><meta charset=\"utf-8\"><title>APK belum tersedia</title>\
                 <body style=\"font-family:Georgia,serif;padding:3rem;max-width:34rem\">\
                 <p>APK belum tersedia di server ini.</p>\
                 <p><a href=\"/\">Kembali ke beranda</a></p></body>",
            ),
        )
            .into_response(),
    }
}

async fn serve_sw(State(st): State<SharedState>) -> Response {
    serve_web_file(&st, "sw.js", "application/javascript; charset=utf-8").await
}

async fn serve_manifest(State(st): State<SharedState>) -> Response {
    serve_web_file(&st, "manifest.webmanifest", "application/manifest+json; charset=utf-8").await
}

async fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Html(
            "<!doctype html><meta charset=\"utf-8\"><title>404 - BitStract</title>\
             <body style=\"font-family:Georgia,serif;padding:3rem;max-width:34rem\">\
             <p style=\"font-family:ui-monospace,monospace;letter-spacing:.12em;font-size:.75rem\">404</p>\
             <h1>Halaman tidak ada di arsip</h1>\
             <p><a href=\"/\">Kembali ke beranda</a></p></body>",
        ),
    )
        .into_response()
}

/// Berguna untuk tes integrasi: memeriksa apakah blok adalah artikel valid.
#[allow(dead_code)]
pub fn is_article(cid: &ipld_core::cid::Cid, bytes: &[u8]) -> bool {
    content::read_article(cid, bytes)
        .map(|d| d.sig_ok)
        .unwrap_or(false)
}
