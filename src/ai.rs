//! Pemeriksa konsistensi berita dengan AI (endpoint OpenAI-compatible).
//!
//! Strategi supaya efisien dan tahan gangguan:
//!   1. Artikel sebelumnya disaring dulu berdasarkan irisan kata kunci (judul, dek, tag)
//!      supaya yang dikirim ke model hanya berita yang topiknya benar-benar relevan.
//!   2. Prompt dibuat tegas: hanya mencari pertentangan fakta (angka, tanggal, nama,
//!      jabatan, sikap), mengabaikan topik berbeda dan perbedaan gaya.
//!   3. Penyedia AI dicoba berurutan (utama lalu cadangan). Kalau satu gagal/dibatasi,
//!      otomatis pindah ke penyedia berikutnya.
//!
//! Bila model menilai TIDAK konsisten, skor kepercayaan penulis dikurangi 1.

use std::time::Duration;

use serde_json::{json, Value};

use crate::settings::AiConfig;

pub struct Verdict {
    pub consistent: bool,
    pub same_topic: bool,
    pub reason: String,
    pub conflicts: Vec<String>,
    /// Indeks (0-based) artikel sebelumnya yang terlibat pertentangan.
    pub with_articles: Vec<usize>,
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

const STOPWORDS: &[&str] = &[
    "yang", "dan", "di", "ke", "dari", "untuk", "pada", "dalam", "dengan", "itu", "ini", "akan",
    "tidak", "juga", "atau", "karena", "sebagai", "oleh", "telah", "sudah", "lebih", "masih",
    "bisa", "dapat", "harus", "ada", "adalah", "seperti", "sampai", "hingga", "para", "sebuah",
    "the", "and", "for", "with", "that", "this", "from", "have", "will", "are", "was", "not",
];

fn keywords(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            cur.extend(ch.to_lowercase());
        } else if !cur.is_empty() {
            if cur.chars().count() >= 4 && !STOPWORDS.contains(&cur.as_str()) && !out.contains(&cur) {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.chars().count() >= 4 && !STOPWORDS.contains(&cur.as_str()) && !out.contains(&cur) {
        out.push(cur);
    }
    out
}

/// Pilih artikel sebelumnya yang topiknya beririsan dengan artikel baru.
/// `previous` = daftar (judul, teks lengkap). Urutan hasil: skor irisan tertinggi.
/// Kalau tidak ada yang beririsan, ambil `max` artikel terbaru sebagai jaring pengaman.
pub fn select_relevant(
    new_title: &str,
    new_dek: &str,
    new_tags: &[String],
    previous: &[(String, String)],
    max: usize,
) -> Vec<(String, String)> {
    if previous.is_empty() || max == 0 {
        return Vec::new();
    }
    let mut new_kw = keywords(new_title);
    new_kw.extend(keywords(new_dek));
    for t in new_tags {
        new_kw.extend(keywords(t));
    }
    new_kw.sort();
    new_kw.dedup();

    let mut scored: Vec<(usize, usize, (String, String))> = previous
        .iter()
        .enumerate()
        .map(|(idx, (title, text))| {
            // Cukup judul + potongan awal teks supaya cepat.
            let sample: String = format!("{} {}", title, text.chars().take(400).collect::<String>());
            let prev_kw = keywords(&sample);
            let overlap = prev_kw.iter().filter(|k| new_kw.contains(k)).count();
            (overlap, idx, (title.clone(), text.clone()))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let picked: Vec<(String, String)> = scored
        .iter()
        .filter(|(score, _, _)| *score > 0)
        .take(max)
        .map(|(_, _, item)| item.clone())
        .collect();
    if !picked.is_empty() {
        return picked;
    }
    previous.iter().take(max).cloned().collect()
}

fn build_prompts(
    previous: &[(String, String)],
    new_title: &str,
    new_dek: &str,
    new_tags: &[String],
    new_text: &str,
) -> (String, String) {
    let system = "Kamu pemeriksa konsistensi untuk kantor berita. Tugasmu HANYA mencari pertentangan fakta antara ARTIKEL BARU dan ARTIKEL SEBELUMNYA milik penulis yang sama.\n\
Aturan:\n\
1. Bandingkan hanya topik/entitas yang sama (tokoh, lembaga, negara, angka, tanggal, peristiwa).\n\
2. Abaikan perbedaan gaya, opini, atau berita yang topiknya berbeda. Kalau topik tidak beririsan, isi same_topic=false dan consistent=true.\n\
3. Tandai consistent=false HANYA bila ada klaim baru yang bertentangan langsung dengan klaim lama (angka, waktu, nama, jabatan, sikap/posisi). Tambahan informasi baru yang tidak bertentangan tetap consistent=true.\n\
4. Untuk tiap pertentangan, isi \"with\" dengan nomor artikel sebelumnya (angka 1..N sesuai daftar) yang bertentangan. Kalau consistent=true, conflicts boleh kosong.\n\
5. Jawab HANYA satu objek JSON valid tanpa teks lain, format: {\"same_topic\": true|false, \"consistent\": true|false, \"conflicts\": [{\"with\": 1, \"new\": \"klaim di artikel baru\", \"old\": \"klaim di artikel sebelumnya\", \"why\": \"kenapa bertentangan\"}], \"reason\": \"satu kalimat singkat Bahasa Indonesia\"}.";

    let mut ctx = String::new();
    for (i, (title, text)) in previous.iter().enumerate() {
        ctx.push_str(&format!(
            "[{}] {}\n{}\n\n",
            i + 1,
            title,
            truncate(text, 800)
        ));
    }
    let tags = if new_tags.is_empty() {
        "-".to_string()
    } else {
        new_tags.join(", ")
    };
    let user = format!(
        "ARTIKEL BARU\nJudul: {}\nDek: {}\nTag: {}\nTeks: {}\n\nARTIKEL SEBELUMNYA (paling relevan)\n{}Apakah artikel baru konsisten dengan artikel-artikel sebelumnya?",
        new_title,
        truncate(new_dek, 300),
        tags,
        truncate(new_text, 1500),
        if ctx.is_empty() { "(tidak ada)\n" } else { ctx.as_str() }
    );
    (system.to_string(), user)
}

async fn ask_provider(
    http: &reqwest::Client,
    cfg: &AiConfig,
    system: &str,
    user: &str,
) -> Result<Verdict, String> {
    let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
    let body = json!({
        "model": cfg.model,
        "temperature": 0,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user }
        ]
    });

    let mut req = http.post(&url).json(&body).timeout(Duration::from_secs(45));
    if !cfg.api_key.trim().is_empty() {
        req = req.bearer_auth(cfg.api_key.trim());
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("{}: tidak bisa dihubungi ({e})", cfg.model))?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "{}: HTTP {} ({})",
            cfg.model,
            status.as_u16(),
            text.chars().take(160).collect::<String>()
        ));
    }

    let parsed_resp: Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: respons bukan JSON ({e})", cfg.model))?;
    let content = parsed_resp
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let (Some(s), Some(e)) = (content.find('{'), content.rfind('}')) else {
        return Err(format!(
            "{}: tidak mengembalikan JSON ({})",
            cfg.model,
            content.chars().take(120).collect::<String>()
        ));
    };
    let parsed: Value = serde_json::from_str(&content[s..=e])
        .map_err(|e| format!("{}: JSON tidak valid ({e})", cfg.model))?;
    let consistent = parsed
        .get("consistent")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| format!("{}: JSON tanpa field consistent", cfg.model))?;
    let same_topic = parsed
        .get("same_topic")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let reason = parsed
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mut conflicts: Vec<String> = Vec::new();
    let mut with_articles: Vec<usize> = Vec::new();
    if let Some(arr) = parsed.get("conflicts").and_then(|v| v.as_array()) {
        for c in arr {
            if let Some(sw) = c.as_str() {
                let sw = sw.trim();
                if !sw.is_empty() && conflicts.len() < 4 {
                    conflicts.push(sw.to_string());
                }
            } else if c.is_object() {
                let with = c
                    .get("with")
                    .and_then(|v| v.as_u64())
                    .map(|n| n.saturating_sub(1) as usize);
                let new_c = c.get("new").and_then(|v| v.as_str()).unwrap_or("").trim();
                let old_c = c.get("old").and_then(|v| v.as_str()).unwrap_or("").trim();
                let why = c.get("why").and_then(|v| v.as_str()).unwrap_or("").trim();
                let mut text = String::new();
                if !new_c.is_empty() && !old_c.is_empty() {
                    text.push_str(&format!("{new_c} vs {old_c}"));
                    if !why.is_empty() {
                        text.push_str(&format!(" ({why})"));
                    }
                } else {
                    text.push_str(why);
                }
                if !text.trim().is_empty() && conflicts.len() < 4 {
                    conflicts.push(text.trim().to_string());
                }
                if let Some(i) = with {
                    if !with_articles.contains(&i) {
                        with_articles.push(i);
                    }
                }
            }
        }
    }

    Ok(Verdict {
        consistent,
        same_topic,
        reason,
        conflicts,
        with_articles,
    })
}

/// Tanya penyedia AI berurutan (utama lalu cadangan) sampai ada yang menjawab.
/// Mengembalikan `(verdict, model yang menjawab, jumlah penyedia yang dicoba)`.
pub async fn check_with_fallback(
    http: &reqwest::Client,
    providers: &[AiConfig],
    previous: &[(String, String)],
    new_title: &str,
    new_dek: &str,
    new_tags: &[String],
    new_text: &str,
) -> Result<(Verdict, String, usize), String> {
    if providers.is_empty() {
        return Err("tidak ada penyedia AI".into());
    }
    // Buang duplikat (base_url + model sama).
    let mut unique: Vec<&AiConfig> = Vec::new();
    for p in providers {
        if !unique
            .iter()
            .any(|u| u.base_url == p.base_url && u.model == p.model)
        {
            unique.push(p);
        }
    }

    let (system, user) = build_prompts(previous, new_title, new_dek, new_tags, new_text);
    let mut errors: Vec<String> = Vec::new();
    let mut limited_bases: Vec<String> = Vec::new();
    let mut tried = 0usize;
    for cfg in unique {
        // Kalau base URL ini barusan kena batas jaringan (402/429), model lain di
        // endpoint yang sama juga akan kena; langsung lompat ke penyedia cadangan.
        if limited_bases
            .iter()
            .any(|b| b == &cfg.base_url.trim_end_matches('/').to_string())
        {
            continue;
        }
        tried += 1;
        match ask_provider(http, cfg, &system, &user).await {
            Ok(v) => return Ok((v, cfg.model.clone(), tried)),
            Err(e) => {
                let lower = e.to_lowercase();
                if lower.contains("402")
                    || lower.contains("429")
                    || lower.contains("free_limit")
                    || lower.contains("rate limit")
                    || lower.contains("too many")
                {
                    limited_bases.push(cfg.base_url.trim_end_matches('/').to_string());
                }
                errors.push(e);
                if errors.len() >= 5 {
                    break;
                }
            }
        }
    }
    Err(errors.join(" | "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_only_related_previous_articles() {
        let prev = vec![
            (
                "Harga Bitcoin naik tajam".to_string(),
                "Bitcoin dan pasar kripto menguat di bursa.".to_string(),
            ),
            (
                "Resep nasi goreng rumahan".to_string(),
                "Cara memasak nasi goreng dengan telur.".to_string(),
            ),
        ];
        let picked = select_relevant(
            "Bitcoin tembus rekor baru",
            "Pasar kripto kembali menguat.",
            &[],
            &prev,
            3,
        );
        assert_eq!(picked.len(), 1);
        assert!(picked[0].0.contains("Bitcoin"));
    }

    #[test]
    fn falls_back_to_latest_when_no_overlap() {
        let prev = vec![
            ("Berita ekonomi".to_string(), "Inflasi naik.".to_string()),
            ("Berita olahraga".to_string(), "Tim nasional menang.".to_string()),
        ];
        let picked = select_relevant("Crypto", "Aset digital", &[], &prev, 2);
        assert_eq!(picked.len(), 2);
        // Tanpa irisan, urutan asli (terbaru dulu dari DB) dipertahankan.
        assert_eq!(picked[0].0, "Berita ekonomi");
    }

    #[test]
    fn prompts_contain_rubric_and_new_article() {
        let prev = vec![("Lama".to_string(), "Isi lama".to_string())];
        let (system, user) = build_prompts(&prev, "Baru", "Dek baru", &["AI".to_string()], "Isi baru");
        assert!(system.contains("same_topic"));
        assert!(user.contains("ARTIKEL BARU"));
        assert!(user.contains("Judul: Baru"));
        assert!(user.contains("[1] Lama"));
    }
}
