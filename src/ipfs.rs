//! Klien tipis untuk IPFS HTTP RPC (Kubo) dan gateway publik.

use std::time::Duration;

use ipld_core::cid::Cid;

/// Cek apakah Kubo hidup. Dipakai sebelum mengunggah apa pun supaya node yang
/// tidak berjalan tidak dianggap galat penerbitan.
pub async fn ping(client: &reqwest::Client, api: &str) -> Result<String, String> {
    let url = format!("{}/api/v0/id", api.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .timeout(Duration::from_millis(2500))
        .send()
        .await
        .map_err(|_| format!("Kubo tidak menjawab di {api}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "RPC {api} membalas HTTP {} (pastikan Kubo berjalan dengan --enable-unixfs atau RPC aktif)",
            resp.status().as_u16()
        ));
    }
    let value: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("respons {api} bukan JSON: {e}"))?;
    let raw = value
        .get("Version")
        .or_else(|| value.get("AgentVersion"))
        .and_then(|v| v.as_str())
        .unwrap_or("?");
    Ok(raw.trim_start_matches("kubo/").to_string())
}

/// Kirim satu blok DAG-CBOR ke Kubo lewat `dag/put` lalu pin.
/// Mengembalikan CID versi Kubo (harus sama dengan CID lokal kalau blok kanonik).
pub async fn dag_put(
    client: &reqwest::Client,
    api: &str,
    bytes: Vec<u8>,
) -> Result<String, String> {
    let url = format!(
        "{}/api/v0/dag/put?input-codec=dag-cbor&store-codec=dag-cbor&pin=true",
        api.trim_end_matches('/')
    );
    let part = reqwest::multipart::Part::bytes(bytes)
        .file_name("block.cbor")
        .mime_str("application/vnd.ipld.dag-cbor")
        .map_err(|e| e.to_string())?;
    let form = reqwest::multipart::Form::new().part("file", part);

    let resp = client
        .post(&url)
        .multipart(form)
        .send()
        .await
        .map_err(|e| format!("IPFS RPC gagal: {e}"))?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "IPFS menolak dag/put ({}): {}",
            status.as_u16(),
            text.chars().take(300).collect::<String>()
        ));
    }
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("respons IPFS bukan JSON: {e}"))?;
    value
        .get("Cid")
        .and_then(|c| c.get("/"))
        .and_then(|c| c.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| format!("respons IPFS tanpa Cid: {text}"))
}

/// Minta node mem-pin CID (biasanya sudah dipin oleh dag/put pin=true).
/// Kubo RPC menerima argumen lewat query string, bukan body form-urlencoded.
pub async fn pin_add(client: &reqwest::Client, api: &str, cid: &str) -> Result<(), String> {
    let url = format!("{}/api/v0/pin/add?arg={}", api.trim_end_matches('/'), cid);
    let resp = client
        .post(&url)
        .send()
        .await
        .map_err(|e| format!("IPFS pin/add gagal: {e}"))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        Err(format!(
            "IPFS pin/add menolak {cid} ({status}): {}",
            text.chars().take(200).collect::<String>()
        ))
    }
}

/// Ambil blok mentah (`?format=raw`) dari gateway IPFS publik.
pub async fn fetch_block(
    client: &reqwest::Client,
    gateway: &str,
    cid: &Cid,
) -> Result<Vec<u8>, String> {
    let url = format!("{}/ipfs/{}?format=raw", gateway.trim_end_matches('/'), cid);
    let resp = client
        .get(&url)
        .header("accept", "application/vnd.ipld.raw")
        .send()
        .await
        .map_err(|e| format!("gateway {gateway}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "gateway {gateway} mengembalikan {} untuk {cid}",
            resp.status().as_u16()
        ));
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    Ok(bytes.to_vec())
}

/// Lepas pin sebuah CID di Kubo (best-effort, dipakai saat hapus permanen berita).
pub async fn pin_rm(client: &reqwest::Client, api: &str, cid: &str) -> Result<(), String> {
    let url = format!(
        "{}/api/v0/pin/rm?arg={}&recursive=true",
        api.trim_end_matches('/'),
        cid
    );
    let resp = client
        .post(&url)
        .send()
        .await
        .map_err(|e| format!("IPFS pin/rm: {e}"))?;
    if !resp.status().is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(format!(
            "IPFS pin/rm menolak {cid}: {}",
            text.chars().take(160).collect::<String>()
        ));
    }
    Ok(())
}
