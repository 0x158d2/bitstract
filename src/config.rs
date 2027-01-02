//! Konfigurasi aplikasi dari environment.

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::crypto;
use crate::storj::S3Config;

#[derive(Clone, Debug)]
pub struct Config {
    pub bind: String,
    pub site_name: String,
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub db_path: String,
    pub master_key: [u8; 32],
    pub session_days: i64,
    pub storj: Option<S3Config>,
    pub storj_public_base: Option<String>,
    pub ipfs_api: Option<String>,
    pub ipfs_gateway: String,
    /// Autentikasi lewat Privy (email OTP). App ID & client ID dari dashboard Privy.
    pub privy_app_id: Option<String>,
    pub privy_client_id: Option<String>,
    pub privy_app_secret: Option<String>,
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().and_then(|v| {
        let t = v.trim().to_string();
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    })
}

/// Muat atau buat kunci master (hex 32 byte) di `<data_dir>/master.key`.
fn load_or_create_master(data_dir: &PathBuf) -> Result<[u8; 32]> {
    if let Some(hex_key) = env_nonempty("BITSTRACT_MASTER_KEY") {
        let raw = hex::decode(hex_key.trim()).context("BITSTRACT_MASTER_KEY harus hex")?;
        return <[u8; 32]>::try_from(raw.as_slice())
            .map_err(|_| anyhow::anyhow!("BITSTRACT_MASTER_KEY harus 32 byte (64 karakter hex)"));
    }
    let path = data_dir.join("master.key");
    if path.exists() {
        let raw = hex::decode(fs::read_to_string(&path)?.trim()).context("master.key rusak")?;
        return <[u8; 32]>::try_from(raw.as_slice())
            .map_err(|_| anyhow::anyhow!("master.key harus 32 byte"));
    }
    fs::create_dir_all(data_dir)?;
    let key = crypto::random_bytes::<32>();
    fs::write(&path, hex::encode(key))?;
    tracing::warn!(
        "Kunci master baru dibuat di {} - jangan pernah dibagikan. Simpan cadangannya.",
        path.display()
    );
    Ok(key)
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let data_dir =
            PathBuf::from(env_nonempty("BITSTRACT_DATA_DIR").unwrap_or_else(|| "./data".into()));
        fs::create_dir_all(&data_dir).ok();
        let web_dir =
            PathBuf::from(env_nonempty("BITSTRACT_WEB_DIR").unwrap_or_else(|| "./web".into()));
        let master_key = load_or_create_master(&data_dir)?;
        let db_path = data_dir.join("bitstract.db").to_string_lossy().to_string();

        let storj = S3Config::from_env();
        // IPFS adalah bagian dari cara kerja BitStract: alamat default selalu ada,
        // dan node Kubo lokal dijalankan otomatis bila belum hidup.
        let ipfs_api =
            Some(env_nonempty("IPFS_API").unwrap_or_else(|| "http://127.0.0.1:5001".to_string()));

        Ok(Self {
            bind: env_nonempty("BITSTRACT_BIND").unwrap_or_else(|| match env_nonempty("PORT") {
                // Platform hosting (Render/Railway/Fly/Heroku-style) memberi port lewat PORT.
                Some(port) => format!("0.0.0.0:{port}"),
                None => "127.0.0.1:8787".into(),
            }),
            site_name: env_nonempty("SITE_NAME").unwrap_or_else(|| "BitStract".into()),
            data_dir,
            web_dir,
            db_path,
            master_key,
            session_days: env_nonempty("BITSTRACT_SESSION_DAYS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(14),
            storj,
            storj_public_base: env_nonempty("STORJ_PUBLIC_BASE"),
            ipfs_api,
            ipfs_gateway: env_nonempty("IPFS_GATEWAY")
                .unwrap_or_else(|| "https://dweb.link".into()),
            privy_app_id: env_nonempty("PRIVY_APP_ID"),
            privy_client_id: env_nonempty("PRIVY_CLIENT_ID"),
            privy_app_secret: env_nonempty("PRIVY_APP_SECRET"),
        })
    }

    pub fn car_dir(&self) -> PathBuf {
        self.data_dir.join("car")
    }

    /// Hash pendek untuk nama berkas CAR (12 karakter pertama CID).
    pub fn short(cid: &str) -> String {
        cid.chars().take(12).collect()
    }

    /// Validasi ringan agar kesalahan konfigurasi cepat ketahuan.
    pub fn sanity_check(&self) {
        if self.master_key == [0u8; 32] {
            tracing::warn!("Kunci master nol - jangan dipakai di produksi");
        }
        if !self.web_dir.exists() {
            tracing::warn!("Direktori web tidak ditemukan: {}", self.web_dir.display());
        }
    }
}
