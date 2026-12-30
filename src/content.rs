//! Model konten BitStract di atas IPLD DAG-CBOR.
//!
//! Dua jenis node:
//!
//! `bs.article/1`
//!   { t, v, slug, title, dek, section, lang, tags[], body[], author{handle,name,pubkey},
//!     rev, created, prev (Link|null), sig (64 byte Ed25519) }
//!   - `sig` = tanda tangan penulis atas encode kanonik node TANPA field `sig`.
//!   - `prev` = link ke revisi sebelumnya => riwayat membentuk DAG berantai.
//!
//! `bs.index/1`
//!   { t, v, updated, articles: { slug: Link(article head) } }
//!   - snapshot indeks berita terbit; CID-nya berubah setiap kali ada terbitan baru.

use std::collections::BTreeMap;

use ipld_core::cid::Cid;
use ipld_core::ipld::Ipld;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{cbor, crypto};

pub const T_ARTICLE: &str = "bs.article/1";
pub const T_INDEX: &str = "bs.index/1";
/// Node identitas akun: kode akun = CID dari node ini (handle + public key).
pub const T_AUTHOR: &str = "bs.author/1";

/// Kode identitas akun yang deterministik: CID node `bs.author/1` dari handle + public key.
/// Setiap akun punya satu kode tetap yang bisa ditampilkan & diverifikasi publik.
pub fn author_identity(handle: &str, pubkey: &[u8]) -> Result<(Cid, Vec<u8>), String> {
    let node = cbor::map(vec![
        ("t", cbor::s(T_AUTHOR)),
        ("v", cbor::n(1)),
        ("handle", cbor::s(handle)),
        ("pubkey", cbor::bytes(pubkey.to_vec())),
    ]);
    cbor::put(&node)
}

pub const MAX_BLOCKS: usize = 400;
pub const MAX_BODY_BYTES: usize = 200 * 1024;

/// Jenis blok yang diperbolehkan di badan berita.
pub const ALLOWED_KINDS: &[&str] = &["p", "h2", "h3", "quote", "list", "img", "code", "hr"];

/// Daftar rubrik tetap BitStract. Rubrik bukan isian bebas: pengguna memilih
/// salah satu dari daftar ini supaya taksonomi tetap konsisten dan nav tidak membengkak.
pub const SECTIONS: &[&str] = &["AI", "Ekonomi", "Crypto", "Umum"];

/// Kembalikan nama rubrik kanonik (case-insensitive), atau None bila tidak dikenal.
pub fn normalize_section(input: &str) -> Option<&'static str> {
    let needle = input.trim().to_lowercase();
    SECTIONS
        .iter()
        .find(|s| s.to_lowercase() == needle)
        .copied()
}

#[derive(Clone, Debug)]
pub struct AuthorRef {
    pub handle: String,
    pub name: String,
    pub pubkey: Vec<u8>,
}

impl AuthorRef {
    pub fn to_ipld(&self) -> Ipld {
        cbor::map(vec![
            ("handle", cbor::s(&self.handle)),
            ("name", cbor::s(&self.name)),
            ("pubkey", cbor::bytes(self.pubkey.clone())),
        ])
    }

    pub fn from_ipld(v: &Ipld) -> Option<Self> {
        Some(Self {
            handle: cbor::get_str(v, "handle")?.to_string(),
            name: cbor::get_str(v, "name").unwrap_or("").to_string(),
            pubkey: cbor::get_bytes(v, "pubkey")?.to_vec(),
        })
    }
}

/// Masukan artikel dari API (sudah berupa JSON biasa).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArticleInput {
    #[serde(default)]
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub dek: String,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub body: Vec<Value>,
}

/// Artikel yang sudah didekode dari blok.
#[derive(Clone, Debug, Serialize)]
pub struct ArticleDoc {
    pub cid: String,
    pub slug: String,
    pub title: String,
    pub dek: String,
    pub section: String,
    pub lang: String,
    pub tags: Vec<String>,
    pub body: Value,
    pub author: AuthorJson,
    pub rev: u64,
    pub created: i64,
    pub prev: Option<String>,
    pub sig: String,
    pub sig_ok: bool,
    /// Dokumen lengkap dalam bentuk DAG-JSON (termasuk link & byte).
    pub doc: Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct AuthorJson {
    pub handle: String,
    pub name: String,
    pub pubkey: String,
    pub fingerprint: String,
}

// --- validasi ---------------------------------------------------------------

pub fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true;
    for ch in input.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    let mut s: String = trimmed.chars().take(72).collect();
    while s.ends_with('-') {
        s.pop();
    }
    if s.len() < 3 {
        s = format!("berita-{}", &hex::encode(crypto::random_bytes::<3>()));
    }
    s
}

pub fn valid_slug(slug: &str) -> bool {
    let len = slug.len();
    (3..=80).contains(&len)
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !slug.contains("--")
}

pub fn validate_input(input: &ArticleInput) -> Result<(), String> {
    if !valid_slug(&input.slug) {
        return Err("slug tidak valid (3-80 karakter: a-z, 0-9, tanda hubung)".into());
    }
    let title_len = input.title.trim().chars().count();
    if !(4..=200).contains(&title_len) {
        return Err("judul harus 4-200 karakter".into());
    }
    if input.dek.chars().count() > 400 {
        return Err("dek maksimal 400 karakter".into());
    }
    if normalize_section(&input.section).is_none() {
        return Err(format!(
            "rubrik harus salah satu dari: {}",
            SECTIONS.join(", ")
        ));
    }
    if input.tags.len() > 8 {
        return Err("maksimal 8 tag".into());
    }
    for tag in &input.tags {
        let t = tag.trim();
        if t.is_empty() || t.chars().count() > 24 {
            return Err("tag harus 1-24 karakter".into());
        }
    }
    if input.body.is_empty() {
        return Err("badan berita tidak boleh kosong".into());
    }
    if input.body.len() > MAX_BLOCKS {
        return Err(format!("badan berita maksimal {MAX_BLOCKS} blok"));
    }
    for (i, block) in input.body.iter().enumerate() {
        let kind = block
            .get("k")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("blok #{} tidak punya jenis (k)", i + 1))?;
        if !ALLOWED_KINDS.contains(&kind) {
            return Err(format!("blok #{}: jenis '{kind}' tidak dikenal", i + 1));
        }
        if kind == "hr" {
            continue;
        }
        let text_len = block
            .get("x")
            .and_then(|v| v.as_str())
            .map(|s| s.chars().count())
            .unwrap_or(0);
        if kind != "img" && kind != "list" && text_len == 0 {
            return Err(format!("blok #{}: teks kosong", i + 1));
        }
        if text_len > 6000 {
            return Err(format!("blok #{}: teks terlalu panjang", i + 1));
        }
    }
    let body_json = serde_json::to_vec(&input.body).map_err(|e| e.to_string())?;
    if body_json.len() > MAX_BODY_BYTES {
        return Err("badan berita melebihi 200 KB".into());
    }
    for bad in ["javascript:", "data:text/html"] {
        if let Ok(s) = serde_json::to_string(&input.body) {
            if s.to_ascii_lowercase().contains(bad) {
                return Err(format!("konten memuat skema berbahaya: {bad}"));
            }
        }
    }
    Ok(())
}

// --- pembangun node ---------------------------------------------------------

/// Bangun node artikel, tanda tangani, lalu hitung CID.
pub fn build_article(
    input: &ArticleInput,
    author: &AuthorRef,
    rev: u64,
    created: i64,
    prev: Option<Cid>,
    secret: &[u8; crypto::SECKEY_LEN],
) -> Result<(Cid, Vec<u8>), String> {
    validate_input(input)?;

    let body = cbor::json_to_ipld(&Value::Array(input.body.clone()))?;
    let tags = cbor::list(input.tags.iter().map(|t| cbor::s(t.trim())).collect());

    let pairs: Vec<(&str, Ipld)> = vec![
        ("t", cbor::s(T_ARTICLE)),
        ("v", cbor::n(1)),
        ("slug", cbor::s(&input.slug)),
        ("title", cbor::s(input.title.trim())),
        ("dek", cbor::s(input.dek.trim())),
        (
            "section",
            cbor::s(normalize_section(&input.section).unwrap_or("Umum")),
        ),
        (
            "lang",
            cbor::s(if input.lang.trim().is_empty() {
                "id"
            } else {
                input.lang.trim()
            }),
        ),
        ("tags", tags),
        ("body", body),
        ("author", author.to_ipld()),
        ("rev", cbor::n(rev as i128)),
        ("created", cbor::n(created as i128)),
        (
            "prev",
            match prev {
                Some(c) => Ipld::Link(c),
                None => Ipld::Null,
            },
        ),
    ];

    let unsigned = cbor::map(pairs.clone());
    let signed_bytes = cbor::encode(&unsigned)?;
    let sig = crypto::sign(secret, &signed_bytes);

    let mut all = pairs;
    all.push(("sig", cbor::bytes(sig.to_vec())));
    cbor::put(&cbor::map(all))
}

/// Ambil byte yang ditandatangani: encode kanonik node tanpa field `sig`.
pub fn signed_payload(node: &Ipld) -> Result<Vec<u8>, String> {
    let Ipld::Map(m) = node else {
        return Err("node bukan map".into());
    };
    let mut clone = m.clone();
    clone.remove("sig");
    cbor::encode(&Ipld::Map(clone))
}

/// Periksa tanda tangan sebuah node artikel.
pub fn verify_article_node(node: &Ipld) -> Result<(), String> {
    if cbor::get_str(node, "t") != Some(T_ARTICLE) {
        return Err("bukan node bs.article/1".into());
    }
    let author = cbor::get(node, "author").ok_or("field author hilang")?;
    let pubkey = cbor::get_bytes(author, "pubkey").ok_or("pubkey penulis hilang")?;
    let sig = cbor::get_bytes(node, "sig").ok_or("tanda tangan hilang")?;
    let payload = signed_payload(node)?;
    if crypto::verify(pubkey, &payload, sig) {
        Ok(())
    } else {
        Err("tanda tangan tidak cocok dengan isi node".into())
    }
}

/// Dekode blok artikel menjadi dokumen siap-API.
pub fn read_article(cid: &Cid, bytes: &[u8]) -> Result<ArticleDoc, String> {
    let node = cbor::decode(bytes)?;
    if cbor::get_str(&node, "t") != Some(T_ARTICLE) {
        return Err("blok bukan bs.article/1".into());
    }
    let author_ipld = cbor::get(&node, "author").ok_or("field author hilang")?;
    let author = AuthorRef::from_ipld(author_ipld).ok_or("data penulis rusak")?;

    let tags = match cbor::get(&node, "tags") {
        Some(Ipld::List(items)) => items
            .iter()
            .filter_map(|x| match x {
                Ipld::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };

    let sig = cbor::get_bytes(&node, "sig").unwrap_or(&[]).to_vec();

    Ok(ArticleDoc {
        cid: cid.to_string(),
        slug: cbor::get_str(&node, "slug").unwrap_or("").to_string(),
        title: cbor::get_str(&node, "title").unwrap_or("").to_string(),
        dek: cbor::get_str(&node, "dek").unwrap_or("").to_string(),
        section: normalize_section(cbor::get_str(&node, "section").unwrap_or("Umum"))
            .unwrap_or("Umum")
            .to_string(),
        lang: cbor::get_str(&node, "lang").unwrap_or("id").to_string(),
        tags,
        body: cbor::get(&node, "body")
            .map(cbor::ipld_to_json)
            .unwrap_or(Value::Array(vec![])),
        author: AuthorJson {
            handle: author.handle.clone(),
            name: author.name.clone(),
            pubkey: hex::encode(&author.pubkey),
            fingerprint: crypto::fingerprint(&author.pubkey),
        },
        rev: cbor::get_int(&node, "rev").unwrap_or(0) as u64,
        created: cbor::get_int(&node, "created").unwrap_or(0) as i64,
        prev: cbor::get_link(&node, "prev").map(|c| c.to_string()),
        sig: hex::encode(&sig),
        sig_ok: verify_article_node(&node).is_ok(),
        doc: cbor::ipld_to_json(&node),
    })
}

// --- node indeks ------------------------------------------------------------

/// Bangun node indeks dari daftar slug -> article head.
pub fn build_index(
    entries: &BTreeMap<String, Cid>,
    updated: i64,
) -> Result<(Cid, Vec<u8>), String> {
    let mut articles = BTreeMap::new();
    for (slug, cid) in entries {
        articles.insert(slug.clone(), Ipld::Link(*cid));
    }
    let node = cbor::map(vec![
        ("t", cbor::s(T_INDEX)),
        ("v", cbor::n(1)),
        ("updated", cbor::n(updated as i128)),
        ("articles", Ipld::Map(articles)),
    ]);
    cbor::put(&node)
}

/// Baca node indeks menjadi daftar slug -> article head.
pub fn read_index(bytes: &[u8]) -> Result<BTreeMap<String, Cid>, String> {
    let node = cbor::decode(bytes)?;
    if cbor::get_str(&node, "t") != Some(T_INDEX) {
        return Err("blok bukan bs.index/1".into());
    }
    let mut out = BTreeMap::new();
    if let Some(Ipld::Map(map)) = cbor::get(&node, "articles") {
        for (slug, val) in map {
            if let Ipld::Link(c) = val {
                out.insert(slug.clone(), *c);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_input() -> ArticleInput {
        ArticleInput {
            slug: "uji-coba-berita".into(),
            title: "Uji Coba Berita".into(),
            dek: "Ringkasan singkat".into(),
            section: "Ekonomi".into(),
            tags: vec!["uji".into()],
            lang: "id".into(),
            body: vec![serde_json::json!({ "k": "p", "x": "Paragraf pertama berita." })],
        }
    }

    #[test]
    fn article_roundtrip_and_tamper_detection() {
        let (sk, pk) = crypto::new_keypair();
        let author = AuthorRef {
            handle: "penulis".into(),
            name: "Penulis Uji".into(),
            pubkey: pk.to_vec(),
        };
        let (cid, bytes) =
            build_article(&sample_input(), &author, 1, 1_700_000_000, None, &sk).unwrap();
        let doc = read_article(&cid, &bytes).unwrap();
        assert!(doc.sig_ok);
        assert_eq!(doc.title, "Uji Coba Berita");

        // Ubah satu byte isi -> CID berubah & tanda tangan gagal.
        let tampered = cbor::map(vec![("t", cbor::s(T_ARTICLE)), ("x", cbor::s("diubah"))]);
        assert!(verify_article_node(&tampered).is_err());
    }

    #[test]
    fn history_is_chained() {
        let (sk, pk) = crypto::new_keypair();
        let author = AuthorRef {
            handle: "penulis".into(),
            name: "Penulis Uji".into(),
            pubkey: pk.to_vec(),
        };
        let (cid1, _) =
            build_article(&sample_input(), &author, 1, 1_700_000_000, None, &sk).unwrap();
        let mut second = sample_input();
        second.title = "Uji Coba Berita (revisi)".into();
        let (cid2, bytes2) =
            build_article(&second, &author, 2, 1_700_000_100, Some(cid1), &sk).unwrap();
        let doc2 = read_article(&cid2, &bytes2).unwrap();
        assert_eq!(doc2.prev.as_deref(), Some(cid1.to_string().as_str()));
        assert_ne!(cid1, cid2);
    }
}
