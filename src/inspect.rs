//! Pemeriksaan pra-terbit ("gerbang unggah").
//!
//! Sebelum blok apa pun dikirim keluar (Storj / IPFS), isi berita diperiksa dulu:
//!   1. Ringkasan apa yang akan diunggah: jumlah blok, ukuran, riwayat, target aktif.
//!   2. Pemindaian pola sensitif: kunci privat, token populer, `password = ...`,
//!      email / nomor telepon / 16 digit angka (NIK).
//!   3. Bila ada temuan tingkat "tinggi", penerbitan ditahan sampai penulis
//!      mengonfirmasi (`acknowledge: true`).
//!
//! Pemindaian ini sengaja berbasis heuristik tanpa dependensi tambahan; tujuannya
//! mencegah kebocoran tak sengaja, bukan menjamin deteksi sempurna.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::cbor;
use crate::content;
use crate::db;
use crate::ipfs;
use crate::settings;
use crate::state::AppState;

#[derive(Serialize, Clone, Debug)]
pub struct Warning {
    pub level: String, // tinggi | sedang | info
    pub field: String,
    pub message: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct BlockInfo {
    pub cid: String,
    pub size: usize,
    pub rev: u64,
    pub created: i64,
    pub title: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct TargetPreview {
    pub target: String,
    pub ready: bool,
    pub detail: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct PublishInspect {
    pub slug: String,
    pub head_cid: String,
    pub rev: i64,
    pub status: String,
    pub blocks: usize,
    pub bytes: usize,
    pub car_bytes: usize,
    pub history: Vec<BlockInfo>,
    pub index_entries: usize,
    pub targets: Vec<TargetPreview>,
    pub any_external_target: bool,
    pub warnings: Vec<Warning>,
    pub needs_ack: bool,
}

/// Jalankan pemeriksaan pra-terbit untuk sebuah berita (head saat ini).
pub async fn inspect(state: &AppState, slug: &str) -> Result<PublishInspect, String> {
    let article = {
        let conn = state.conn();
        db::get_article(&conn, slug)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("berita '{slug}' tidak ditemukan"))?
    };

    let head = cbor::parse_cid(&article.head_cid)?;
    let (blocks, missing) = state.store.collect_dag(&head)?;
    if !missing.is_empty() {
        return Err(format!(
            "blok hilang di blockstore: {}",
            missing
                .iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    let car_bytes = state.store.car_of(&head)?.len();
    let total_bytes: usize = blocks.iter().map(|(_, b)| b.len()).sum();

    let mut history = Vec::new();
    for (cid, bytes) in &blocks {
        if let Ok(doc) = content::read_article(cid, bytes) {
            history.push(BlockInfo {
                cid: cid.to_string(),
                size: bytes.len(),
                rev: doc.rev,
                created: doc.created,
                title: doc.title,
            });
        }
    }
    history.sort_by(|a, b| b.rev.cmp(&a.rev));

    let index_entries = {
        let conn = state.conn();
        let mut heads = db::published_heads(&conn).map_err(|e| e.to_string())?;
        heads.insert(slug.to_string(), article.head_cid.clone());
        heads.len()
    };

    // Pemindaian isi head
    let mut warnings: Vec<Warning> = Vec::new();
    if let Ok(Some(bytes)) = state.store.get(&head) {
        if let Ok(doc) = content::read_article(&head, &bytes) {
            scan_article(&doc, &mut warnings);
        }
    }

    // Target yang aktif + status keterjangkauan
    let rt = {
        let conn = state.conn();
        settings::load(&conn, &state.cfg.master_key, &state.cfg)
    };
    let mut targets: Vec<TargetPreview> = Vec::new();
    // IPFS selalu menjadi target unggah: bagian dari cara kerja BitStract.
    let any_external_target = true;

    match ipfs::ping(&state.http, &rt.ipfs_api).await {
        Ok(version) => targets.push(TargetPreview {
            target: "ipfs".into(),
            ready: true,
            detail: format!("Kubo {version} siap di {}", rt.ipfs_api),
        }),
        Err(_) => targets.push(TargetPreview {
            target: "ipfs".into(),
            ready: true,
            detail: format!(
                "Kubo belum berjalan di {} — akan dijalankan otomatis (diunduh bila perlu) saat terbit",
                rt.ipfs_api
            ),
        }),
    }

    match &rt.storj {
        Some(storj) => {
            targets.push(TargetPreview {
                target: "storj".into(),
                ready: true,
                detail: format!(
                    "opsional: akan diunggah ke {}/{}",
                    storj.endpoint.trim_end_matches('/'),
                    storj.bucket
                ),
            });
        }
        None => targets.push(TargetPreview {
            target: "storj".into(),
            ready: false,
            detail: "tidak dipakai (opsional — butuh akun Storj)".into(),
        }),
    }

    let needs_ack = warnings.iter().any(|w| w.level == "tinggi");

    Ok(PublishInspect {
        slug: slug.to_string(),
        head_cid: article.head_cid,
        rev: article.rev,
        status: article.status,
        blocks: blocks.len(),
        bytes: total_bytes,
        car_bytes,
        history,
        index_entries,
        targets,
        any_external_target,
        warnings,
        needs_ack,
    })
}

fn scan_article(doc: &content::ArticleDoc, out: &mut Vec<Warning>) {
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut push = |level: &str, field: &str, message: &str| {
        let key = (field.to_string(), message.to_string());
        if seen.insert(key) {
            out.push(Warning {
                level: level.to_string(),
                field: field.to_string(),
                message: message.to_string(),
            });
        }
    };

    scan_text("judul", &doc.title, &mut push);
    scan_text("dek", &doc.dek, &mut push);
    scan_text("rubrik", &doc.section, &mut push);
    for tag in &doc.tags {
        scan_text("tag", tag, &mut push);
    }

    if let Some(items) = doc.body.as_array() {
        for (i, block) in items.iter().enumerate() {
            let label = format!("blok #{}", i + 1);
            if let Some(x) = block.get("x").and_then(|v| v.as_str()) {
                scan_text(&label, x, &mut push);
            }
            if let Some(by) = block.get("by").and_then(|v| v.as_str()) {
                scan_text(&label, by, &mut push);
            }
            if let Some(cap) = block.get("cap").and_then(|v| v.as_str()) {
                scan_text(&label, cap, &mut push);
            }
            if let Some(src) = block.get("src").and_then(|v| v.as_str()) {
                scan_text(&format!("{label} (gambar)"), src, &mut push);
            }
            if let Some(arr) = block.get("items").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        scan_text(&label, s, &mut push);
                    }
                }
            }
        }
    }
}

const TOKEN_PREFIXES: &[(&str, &str)] = &[
    ("akia", "AWS access key"),
    ("ghp_", "token GitHub"),
    ("github_pat_", "token GitHub"),
    ("glpat-", "token GitLab"),
    ("xoxb-", "token Slack"),
    ("xoxp-", "token Slack"),
    ("aiza", "API key Google"),
    ("sk-", "API key (sk-…)"),
];

const CREDENTIAL_KEYWORDS: &[&str] = &[
    "password",
    "passwd",
    "kata sandi",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api key",
    "private key",
    "kunci privat",
];

const PRIVATE_KEY_MARKERS: &[&str] = &[
    "begin private key",
    "begin rsa private key",
    "begin openssh private key",
    "begin ec private key",
    "begin pgp private key",
];

fn scan_text<F: FnMut(&str, &str, &str)>(field: &str, text: &str, push: &mut F) {
    if text.is_empty() {
        return;
    }
    let lower = text.to_lowercase();
    let bytes = lower.as_bytes();

    for marker in PRIVATE_KEY_MARKERS {
        if lower.contains(marker) {
            push("tinggi", field, "memuat penanda kunci privat (PEM/PGP)");
        }
    }

    for (prefix, label) in TOKEN_PREFIXES {
        if has_prefixed_token(bytes, prefix.as_bytes()) {
            push("tinggi", field, &format!("pola {label} terdeteksi"));
        }
    }

    for keyword in CREDENTIAL_KEYWORDS {
        if has_credential_assignment(bytes, keyword.as_bytes()) {
            push(
                "tinggi",
                field,
                &format!("kemungkinan kredensial tertulis ('{keyword} = …')"),
            );
        }
    }

    if has_email(bytes) {
        push("info", field, "memuat alamat email (data pribadi)");
    }
    if has_phone(bytes) {
        push("info", field, "memuat nomor telepon (data pribadi)");
    }
    if has_digit_run(bytes, 16) {
        push(
            "sedang",
            field,
            "memuat 16 digit angka berurutan (kemungkinan NIK)",
        );
    }
    if let Some(len) = longest_token(bytes) {
        if len >= 40 {
            push(
                "sedang",
                field,
                &format!("string panjang tanpa spasi ({len} karakter, kemungkinan kunci/hash)"),
            );
        }
    }
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+' | b'/' | b'=')
}

fn has_prefixed_token(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() + 12 {
        return false;
    }
    let mut i = 0;
    while i + prefix.len() <= bytes.len() {
        if &bytes[i..i + prefix.len()] == prefix {
            let boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if boundary {
                let mut j = i + prefix.len();
                let mut run = 0;
                while j < bytes.len() && is_token_char(bytes[j]) {
                    run += 1;
                    j += 1;
                }
                if run >= 12 {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn has_credential_assignment(bytes: &[u8], kw: &[u8]) -> bool {
    if bytes.len() < kw.len() + 4 {
        return false;
    }
    let mut i = 0;
    while i + kw.len() <= bytes.len() {
        if &bytes[i..i + kw.len()] == kw {
            let boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if boundary {
                // cari '=' atau ':' dalam 4 karakter setelah kata kunci
                let mut j = i + kw.len();
                let end = (j + 4).min(bytes.len());
                let mut sep: Option<usize> = None;
                while j < end {
                    match bytes[j] {
                        b'=' | b':' => {
                            sep = Some(j);
                            break;
                        }
                        b' ' | b'"' | b'\'' | b'\t' => j += 1,
                        _ => break,
                    }
                }
                if let Some(pos) = sep {
                    let mut k = pos + 1;
                    while k < bytes.len()
                        && (bytes[k] == b' ' || bytes[k] == b'"' || bytes[k] == b'\'')
                    {
                        k += 1;
                    }
                    let mut run = 0;
                    while k < bytes.len()
                        && !bytes[k].is_ascii_whitespace()
                        && !matches!(bytes[k], b'"' | b'\'' | b',' | b')' | b'}' | b']')
                    {
                        run += 1;
                        k += 1;
                    }
                    if run >= 8 {
                        return true;
                    }
                }
            }
            i += kw.len();
        } else {
            i += 1;
        }
    }
    false
}

fn has_email(bytes: &[u8]) -> bool {
    if bytes.len() < 8 {
        return false;
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let mut l = i;
            while l > 0
                && (bytes[l - 1].is_ascii_alphanumeric()
                    || matches!(bytes[l - 1], b'.' | b'_' | b'%' | b'+' | b'-'))
            {
                l -= 1;
            }
            let local_len = i - l;
            let mut r = i + 1;
            while r < bytes.len()
                && (bytes[r].is_ascii_alphanumeric() || bytes[r] == b'.' || bytes[r] == b'-')
            {
                r += 1;
            }
            let domain = &bytes[i + 1..r];
            let dot_ok = domain
                .iter()
                .position(|&b| b == b'.')
                .map(|p| p > 0 && p + 2 < domain.len())
                .unwrap_or(false);
            if local_len >= 2 && dot_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn digit_run_lengths(bytes: &[u8], from: usize) -> (usize, usize) {
    let mut j = from;
    let mut digits = 0usize;
    while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'-' || bytes[j] == b' ') {
        if bytes[j].is_ascii_digit() {
            digits += 1;
        }
        j += 1;
    }
    (digits, j)
}

fn has_phone(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let (digits, end) = digit_run_lengths(bytes, i);
            let run = &bytes[i..end];
            let starts_local = run.starts_with(b"08");
            let starts_intl = run.starts_with(b"62") || run.starts_with(b"+62");
            if (starts_local && (10..=14).contains(&digits))
                || (starts_intl && (11..=15).contains(&digits))
            {
                return true;
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    false
}

fn has_digit_run(bytes: &[u8], len: usize) -> bool {
    let mut run = 0usize;
    for &b in bytes {
        if b.is_ascii_digit() {
            run += 1;
            if run >= len {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

fn longest_token(bytes: &[u8]) -> Option<usize> {
    let mut best = 0usize;
    let mut run = 0usize;
    for &b in bytes {
        if is_token_char(b) {
            run += 1;
            if run > best {
                best = run;
            }
        } else {
            run = 0;
        }
    }
    if best == 0 {
        None
    } else {
        Some(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(text: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut push = |level: &str, field: &str, message: &str| {
            out.push((level.to_string(), format!("{field}: {message}")))
        };
        scan_text("uji", text, &mut push);
        out
    }

    #[test]
    fn kunci_privat_terdeteksi() {
        let w = scan("-----BEGIN PRIVATE KEY-----\nMIIEvQ...\n-----END PRIVATE KEY-----");
        assert!(w.iter().any(|(lvl, _)| lvl == "tinggi"));
    }

    #[test]
    fn token_dan_kredensial_terdeteksi() {
        assert!(scan("kunci AWS: AKIAIOSFODNN7EXAMPLE")
            .iter()
            .any(|(l, _)| l == "tinggi"));
        assert!(scan("password = rahasia123")
            .iter()
            .any(|(l, _)| l == "tinggi"));
        assert!(scan("ghp_abcdefghijklmnopqrstuvwxyz0123")
            .iter()
            .any(|(l, _)| l == "tinggi"));
    }

    #[test]
    fn data_pribadi_ditandai() {
        assert!(scan("hubungi budi@contoh.id untuk keterangan")
            .iter()
            .any(|(l, _)| l == "info"));
        assert!(scan("nomor 081234567890 bisa dihubungi")
            .iter()
            .any(|(l, _)| l == "info"));
        assert!(scan("NIK 3201010101010001")
            .iter()
            .any(|(l, _)| l == "sedang"));
    }

    #[test]
    fn prosa_biasa_tidak_berisik() {
        let w = scan("Pemerintah daerah menetapkan tarif baru transportasi umum mulai pekan depan di seluruh kota.");
        assert!(w.is_empty(), "kena false positive: {w:?}");
    }
}
