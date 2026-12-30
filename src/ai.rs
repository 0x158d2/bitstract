//! Pemeriksa konsistensi berita dengan AI (endpoint OpenAI-compatible: OpenAI, dll).
//! Berita baru dibandingkan dengan berita-berita sebelumnya milik penulis yang sama.
//! Bila model menilai TIDAK konsisten, skor kepercayaan penulis dikurangi 1.

use std::time::Duration;

use serde_json::{json, Value};

use crate::settings::AiConfig;

pub struct Verdict {
    pub consistent: bool,
    pub reason: String,
}

fn truncate(s: &str, max: usize) -> String {
    let t: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        format!("{t}…")
    } else {
        t
    }
}

/// Gabungkan teks badan artikel (blok DAG-JSON) jadi satu string polos.
pub fn blocks_text(body: &Value) -> String {
    let mut out = String::new();
    if let Some(items) = body.as_array() {
        for b in items {
            if let Some(x) = b.get("x").and_then(|v| v.as_str()) {
                out.push_str(x);
                out.push('\n');
            }
            if let Some(list) = b.get("items").and_then(|v| v.as_array()) {
                for it in list {
                    if let Some(s) = it.as_str() {
                        out.push_str("- ");
                        out.push_str(s);
                        out.push('\n');
                    }
                }
            }
        }
    }
    out
}

/// Tanya model AI apakah artikel baru konsisten dengan artikel-artikel sebelumnya.
pub async fn check_consistency(
    http: &reqwest::Client,
    cfg: &AiConfig,
    previous: &[(String, String)],
    new_title: &str,
    new_text: &str,
) -> Result<Verdict, String> {
    let mut ctx = String::new();
    for (i, (title, text)) in previous.iter().enumerate() {
        ctx.push_str(&format!(
            "[Artikel {}] {}\n{}\n\n",
            i + 1,
            title,
            truncate(text, 1200)
        ));
    }

    let system = "Kamu adalah pemeriksa konsistensi berita. Tugasmu membandingkan artikel baru seorang penulis dengan artikel-artikel yang pernah ia tulis sebelumnya. Tandai TIDAK KONSISTEN (consistent=false) hanya jika ada klaim, angka, fakta, atau sikap yang bertentangan secara nyata dengan artikel sebelumnya. Jawab HANYA satu objek JSON valid tanpa teks lain: {\"consistent\": true atau false, \"reason\": \"alasan singkat dalam bahasa Indonesia\"}.";
    let user = format!(
        "Artikel-artikel sebelumnya:\n{}\nArtikel baru berjudul: {}\n{}\n\nApakah artikel baru konsisten dengan artikel-artikel sebelumnya?",
        if ctx.is_empty() { "(tidak ada)" } else { ctx.as_str() },
        new_title,
        truncate(new_text, 1600)
    );

    let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
    let body = json!({
        "model": cfg.model,
        "temperature": 0,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user }
        ]
    });

    let mut req = http.post(&url).json(&body).timeout(Duration::from_secs(60));
    if !cfg.api_key.trim().is_empty() {
        req = req.bearer_auth(cfg.api_key.trim());
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("AI tidak bisa dihubungi: {e}"))?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "AI membalas HTTP {}: {}",
            status.as_u16(),
            text.chars().take(200).collect::<String>()
        ));
    }

    let parsed_resp: Value =
        serde_json::from_str(&text).map_err(|e| format!("respons AI bukan JSON: {e}"))?;
    let content = parsed_resp
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let (Some(s), Some(e)) = (content.find('{'), content.rfind('}')) else {
        return Err(format!(
            "AI tidak mengembalikan JSON: {}",
            content.chars().take(200).collect::<String>()
        ));
    };
    let parsed: Value =
        serde_json::from_str(&content[s..=e]).map_err(|e| format!("JSON AI tidak valid: {e}"))?;
    let consistent = parsed
        .get("consistent")
        .and_then(|v| v.as_bool())
        .ok_or("JSON AI tanpa field consistent")?;
    let reason = parsed
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    Ok(Verdict { consistent, reason })
}
