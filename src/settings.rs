//! Pengaturan runtime yang bisa diubah dari UI (Meja Redaksi → Pengaturan).
//!
//! Disimpan di tabel `settings` SQLite: IPFS (selalu aktif) dan Storj DCS (opsional).
//! Kunci yang belum pernah ditulis ke DB memakai fallback dari environment.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::config::Config;
use crate::crypto;
use crate::storj::S3Config;

pub const K_IPFS_API: &str = "ipfs.api";
pub const K_IPFS_GATEWAY: &str = "ipfs.gateway";
pub const K_STORJ_ENDPOINT: &str = "storj.endpoint";
pub const K_STORJ_REGION: &str = "storj.region";
pub const K_STORJ_BUCKET: &str = "storj.bucket";
pub const K_STORJ_ACCESS_KEY: &str = "storj.access_key";
pub const K_STORJ_SECRET: &str = "storj.secret_sealed";
pub const K_STORJ_PUBLIC_BASE: &str = "storj.public_base";

pub const K_AI_BASE: &str = "ai.base_url";
pub const K_AI_MODEL: &str = "ai.model";
pub const K_AI_KEY: &str = "ai.key_sealed";

/// Default AI gratis tanpa API key (OpenAI-compatible).
pub const DEFAULT_AI_BASE: &str = "https://text.pollinations.ai/openai";
pub const DEFAULT_AI_MODEL: &str = "openai";

const STORJ_KEYS: [&str; 6] = [
    K_STORJ_ENDPOINT,
    K_STORJ_REGION,
    K_STORJ_BUCKET,
    K_STORJ_ACCESS_KEY,
    K_STORJ_SECRET,
    K_STORJ_PUBLIC_BASE,
];

/// Setelan efektif yang dipakai saat menerbitkan / menampilkan situs.
#[derive(Clone, Debug)]
pub struct RuntimeSettings {
    /// Selalu terisi: IPFS adalah bagian wajib dari alur penerbitan.
    pub ipfs_api: String,
    pub ipfs_gateway: String,
    pub storj: Option<S3Config>,
    pub storj_public_base: Option<String>,
    /// Pemeriksa konsistensi AI (OpenAI-compatible). None = belum diatur.
    pub ai: Option<AiConfig>,
}

#[derive(Clone, Debug)]
pub struct AiConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

#[derive(Clone, Debug)]
pub struct AiForm {
    pub base_url: String,
    pub model: String,
    /// Kosong = pertahankan key yang tersimpan.
    pub api_key: String,
}

#[derive(Clone, Debug)]
pub struct IpfsForm {
    pub api: String,
    pub gateway: String,
}

#[derive(Clone, Debug)]
pub struct StorjForm {
    pub enabled: bool,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    /// Kosong = pertahankan secret yang sudah tersimpan.
    pub secret_key: String,
    pub public_base: String,
}

// --- baca / tulis mentah ----------------------------------------------------

pub fn get_raw(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT v FROM settings WHERE k = ?1", params![key], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .ok()
    .flatten()
}

pub fn set_raw(conn: &Connection, key: &str, value: &str, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings (k, v, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(k) DO UPDATE SET v = excluded.v, updated_at = excluded.updated_at",
        params![key, value, now],
    )?;
    Ok(())
}

/// Nilai efektif: DB dulu (string kosong = sengaja dimatikan), lalu fallback env.
pub fn effective(conn: &Connection, key: &str, fallback: Option<String>) -> Option<String> {
    match get_raw(conn, key) {
        Some(v) if v.trim().is_empty() => None,
        Some(v) => Some(v.trim().to_string()),
        None => fallback,
    }
}

fn source(conn: &Connection, key: &str) -> &'static str {
    match get_raw(conn, key) {
        Some(v) if v.trim().is_empty() => "dimatikan",
        Some(_) => "database",
        None => "env",
    }
}

// --- muat setelan efektif ---------------------------------------------------

pub fn load(conn: &Connection, master: &[u8; 32], cfg: &Config) -> RuntimeSettings {
    let ipfs_api = effective(conn, K_IPFS_API, cfg.ipfs_api.clone())
        .unwrap_or_else(|| crate::ipfs_node::default_api().to_string());
    let ipfs_gateway = effective(conn, K_IPFS_GATEWAY, Some(cfg.ipfs_gateway.clone()))
        .unwrap_or_else(|| "https://dweb.link".to_string());
    let storj_public_base = effective(conn, K_STORJ_PUBLIC_BASE, cfg.storj_public_base.clone());

    let env_storj = cfg.storj.as_ref();
    let storj = (|| -> Option<S3Config> {
        let endpoint = effective(
            conn,
            K_STORJ_ENDPOINT,
            env_storj.map(|s| s.endpoint.clone()),
        )?;
        let region = effective(conn, K_STORJ_REGION, env_storj.map(|s| s.region.clone()))
            .unwrap_or_else(|| "us-east-1".to_string());
        let bucket = effective(conn, K_STORJ_BUCKET, env_storj.map(|s| s.bucket.clone()))?;
        let access_key = effective(
            conn,
            K_STORJ_ACCESS_KEY,
            env_storj.map(|s| s.access_key.clone()),
        )?;
        let secret_key = match get_raw(conn, K_STORJ_SECRET) {
            Some(sealed) if !sealed.trim().is_empty() => {
                let blob = hex::decode(sealed.trim()).ok()?;
                let raw = crypto::open(master, &blob).ok()?;
                String::from_utf8(raw).ok()?
            }
            Some(_) => return None,
            None => env_storj.map(|s| s.secret_key.clone())?,
        };
        Some(S3Config {
            endpoint,
            region,
            bucket,
            access_key,
            secret_key,
        })
    })();

    // AI aktif secara default memakai endpoint gratis tanpa key (Pollinations).
    // K_AI_KEY berisi "" = sengaja dimatikan; terisi (sealed) = pakai key sendiri.
    let ai = (|| -> Option<AiConfig> {
        let stored_key = get_raw(conn, K_AI_KEY);
        let api_key = match stored_key.as_deref() {
            Some(v) if v.trim().is_empty() => return None, // dimatikan lewat UI
            Some(sealed) => {
                let blob = hex::decode(sealed.trim()).ok()?;
                let raw = crypto::open(master, &blob).ok()?;
                String::from_utf8(raw).ok()?
            }
            None => String::new(), // default gratis tanpa key
        };
        let base_url = get_raw(conn, K_AI_BASE)
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_AI_BASE.to_string());
        let model = get_raw(conn, K_AI_MODEL)
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_AI_MODEL.to_string());
        Some(AiConfig {
            base_url,
            model,
            api_key,
        })
    })();

    RuntimeSettings {
        ipfs_api,
        ipfs_gateway,
        storj,
        storj_public_base,
        ai,
    }
}

/// Simpan setelan AI. Semua dikosongkan = nonaktifkan.
pub fn save_ai(
    conn: &Connection,
    master: &[u8; 32],
    form: &AiForm,
    now: i64,
) -> Result<(), String> {
    let base = form.base_url.trim();
    let model = form.model.trim();
    let key = form.api_key.trim();

    if base.is_empty() && model.is_empty() && key.is_empty() {
        set_raw(conn, K_AI_KEY, "", now).map_err(|e| e.to_string())?;
        return Ok(());
    }
    if !base.is_empty() && !valid_http_url(base) {
        return Err("base URL AI harus berupa URL http(s)://".into());
    }
    set_raw(conn, K_AI_BASE, base, now).map_err(|e| e.to_string())?;
    set_raw(conn, K_AI_MODEL, model, now).map_err(|e| e.to_string())?;

    if !key.is_empty() {
        let sealed = crypto::seal(master, key.as_bytes())?;
        set_raw(conn, K_AI_KEY, &hex::encode(sealed), now).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// --- simpan dari UI ---------------------------------------------------------

fn valid_http_url(s: &str) -> bool {
    (s.starts_with("http://") || s.starts_with("https://")) && s.len() > 9 && !s.contains(' ')
}

pub fn save_ipfs(conn: &Connection, form: &IpfsForm, now: i64) -> Result<(), String> {
    let gateway = match form.gateway.trim() {
        "" => "https://dweb.link",
        g => g,
    };
    if !valid_http_url(gateway) {
        return Err("gateway harus berupa URL http(s)://".into());
    }
    set_raw(conn, K_IPFS_GATEWAY, gateway, now).map_err(|e| e.to_string())?;

    let api = form.api.trim();
    if api.is_empty() {
        return Err(format!(
            "alamat API IPFS wajib diisi (default {})",
            crate::ipfs_node::default_api()
        ));
    }
    if !valid_http_url(api) {
        return Err("alamat API IPFS harus berupa URL http(s)://".into());
    }
    set_raw(conn, K_IPFS_API, api, now).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn save_storj(
    conn: &Connection,
    master: &[u8; 32],
    form: &StorjForm,
    now: i64,
) -> Result<(), String> {
    if !form.enabled {
        for key in STORJ_KEYS {
            set_raw(conn, key, "", now).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }

    let endpoint = form.endpoint.trim();
    let bucket = form.bucket.trim();
    let access_key = form.access_key.trim();
    let region = match form.region.trim() {
        "" => "us-east-1",
        r => r,
    };
    if !valid_http_url(endpoint) {
        return Err("endpoint Storj harus berupa URL http(s)://".into());
    }
    if bucket.is_empty() {
        return Err("nama bucket wajib diisi".into());
    }
    if access_key.is_empty() {
        return Err("access key wajib diisi".into());
    }

    let has_secret = get_raw(conn, K_STORJ_SECRET)
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    let new_secret = form.secret_key.trim();
    if new_secret.is_empty() && !has_secret {
        return Err("secret key wajib diisi saat pertama kali menyimpan".into());
    }

    set_raw(conn, K_STORJ_ENDPOINT, endpoint, now).map_err(|e| e.to_string())?;
    set_raw(conn, K_STORJ_REGION, region, now).map_err(|e| e.to_string())?;
    set_raw(conn, K_STORJ_BUCKET, bucket, now).map_err(|e| e.to_string())?;
    set_raw(conn, K_STORJ_ACCESS_KEY, access_key, now).map_err(|e| e.to_string())?;
    set_raw(conn, K_STORJ_PUBLIC_BASE, form.public_base.trim(), now).map_err(|e| e.to_string())?;

    if !new_secret.is_empty() {
        let sealed = crypto::seal(master, new_secret.as_bytes())?;
        set_raw(conn, K_STORJ_SECRET, &hex::encode(sealed), now).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// --- tampilan untuk admin ---------------------------------------------------

/// JSON aman untuk UI admin: secret tidak pernah dikirim balik, hanya status "sudah diisi".
pub fn admin_json(conn: &Connection, master: &[u8; 32], cfg: &Config) -> Value {
    let rt = load(conn, master, cfg);
    let env_storj = cfg.storj.as_ref();

    let secret_set = get_raw(conn, K_STORJ_SECRET)
        .map(|v| !v.trim().is_empty())
        .unwrap_or_else(|| env_storj.map(|s| !s.secret_key.is_empty()).unwrap_or(false));

    json!({
        "ipfs": {
            "api": rt.ipfs_api,
            "gateway": rt.ipfs_gateway,
            "source": source(conn, K_IPFS_API),
        },
        "storj": {
            "enabled": rt.storj.is_some(),
            "endpoint": rt.storj.as_ref().map(|s| s.endpoint.clone())
                .or_else(|| effective(conn, K_STORJ_ENDPOINT, env_storj.map(|s| s.endpoint.clone())))
                .unwrap_or_default(),
            "region": rt.storj.as_ref().map(|s| s.region.clone()).unwrap_or_else(|| "us-east-1".into()),
            "bucket": rt.storj.as_ref().map(|s| s.bucket.clone())
                .or_else(|| effective(conn, K_STORJ_BUCKET, env_storj.map(|s| s.bucket.clone())))
                .unwrap_or_default(),
            "access_key": rt.storj.as_ref().map(|s| s.access_key.clone())
                .or_else(|| effective(conn, K_STORJ_ACCESS_KEY, env_storj.map(|s| s.access_key.clone())))
                .unwrap_or_default(),
            "secret_set": secret_set,
            "public_base": rt.storj_public_base.clone().unwrap_or_default(),
            "source": source(conn, K_STORJ_ENDPOINT),
        },
        "ai": {
            "enabled": rt.ai.is_some(),
            "base_url": rt.ai.as_ref().map(|a| a.base_url.clone()).unwrap_or_default(),
            "model": rt.ai.as_ref().map(|a| a.model.clone()).unwrap_or_default(),
            "key_set": rt.ai.as_ref().map(|a| !a.api_key.is_empty()).unwrap_or(false),
            "mode": match rt.ai.as_ref() {
                Some(a) if a.api_key.is_empty() => "gratis (tanpa API key)",
                Some(_) => "api key tersimpan",
                None => "dimatikan",
            },
        },
    })
}
