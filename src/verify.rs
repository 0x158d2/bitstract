//! Mesin verifikasi publik.
//!
//! Siapa pun bisa memverifikasi sebuah berita:
//!   1. Ambil blok dari blockstore lokal, dari blockstore sendiri (CAR), atau gateway IPFS.
//!   2. Untuk tiap blok: sha256(byte) harus sama dengan CID yang dirujuk.
//!   3. Tanda tangan Ed25519 pada node artikel harus valid untuk public key penulis.
//!   4. Rantai `prev` harus tersambung: rev turun satu per satu, slug & penulis tetap,
//!      waktu tidak mundur.
//!
//! Tidak ada rahasia server yang dibutuhkan di sini - semua bukti ada di data.

use std::collections::{HashMap, HashSet, VecDeque};

use ipld_core::cid::Cid;
use ipld_core::ipld::Ipld;
use serde::Serialize;

use crate::car;
use crate::cbor;
use crate::content::{self, T_ARTICLE, T_INDEX};
use crate::crypto;
use crate::store::BlockStore;

pub trait BlockSource {
    fn get(&self, cid: &Cid) -> Option<Vec<u8>>;
}

pub struct StoreSource<'a>(pub &'a BlockStore);

impl BlockSource for StoreSource<'_> {
    fn get(&self, cid: &Cid) -> Option<Vec<u8>> {
        self.0.get(cid).ok().flatten()
    }
}

#[derive(Default, Clone, Debug)]
pub struct MemorySource {
    pub blocks: HashMap<String, Vec<u8>>,
}

impl MemorySource {
    pub fn insert(&mut self, cid: &Cid, bytes: Vec<u8>) {
        self.blocks.insert(cid.to_string(), bytes);
    }
}

impl BlockSource for MemorySource {
    fn get(&self, cid: &Cid) -> Option<Vec<u8>> {
        self.blocks.get(&cid.to_string()).cloned()
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

impl Check {
    fn new(name: &str, ok: bool, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            ok,
            detail: detail.into(),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct SigInfo {
    pub alg: String,
    pub pubkey: String,
    pub fingerprint: String,
    pub ok: bool,
    pub signed_payload_sha256: String,
    pub sig: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ChainStep {
    pub rev: u64,
    pub cid: String,
    pub created: i64,
    pub title: String,
    pub sig_ok: bool,
    pub prev: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Summary {
    pub slug: String,
    pub title: String,
    pub dek: String,
    pub section: String,
    pub author_handle: String,
    pub author_name: String,
    pub author_pubkey: String,
    pub author_fingerprint: String,
    pub rev: u64,
    pub created: i64,
    pub tags: Vec<String>,
    pub body_blocks: usize,
}

#[derive(Serialize, Clone, Debug)]
pub struct Report {
    pub ok: bool,
    pub root: String,
    pub kind: String,
    pub blocks: usize,
    pub block_bytes: usize,
    pub missing: Vec<String>,
    pub checks: Vec<Check>,
    pub signature: Option<SigInfo>,
    pub chain: Vec<ChainStep>,
    pub article: Option<Summary>,
    pub errors: Vec<String>,
}

impl Report {
    fn new(root: &Cid) -> Self {
        Self {
            ok: false,
            root: root.to_string(),
            kind: "tidak diketahui".into(),
            blocks: 0,
            block_bytes: 0,
            missing: Vec::new(),
            checks: Vec::new(),
            signature: None,
            chain: Vec::new(),
            article: None,
            errors: Vec::new(),
        }
    }

    fn failed(root: &str, error: impl Into<String>) -> Self {
        Self {
            ok: false,
            root: root.to_string(),
            kind: "tidak diketahui".into(),
            blocks: 0,
            block_bytes: 0,
            missing: Vec::new(),
            checks: Vec::new(),
            signature: None,
            chain: Vec::new(),
            article: None,
            errors: vec![error.into()],
        }
    }

    fn finalize(&mut self) {
        self.ok =
            self.checks.iter().all(|c| c.ok) && self.errors.is_empty() && self.missing.is_empty();
    }
}

/// Verifikasi penuh dimulai dari sebuah root CID.
pub fn verify_root<S: BlockSource>(src: &S, root: &Cid) -> Report {
    let mut rep = Report::new(root);
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<Cid> = VecDeque::from([*root]);
    let mut decoded: HashMap<String, Ipld> = HashMap::new();

    // 1) telusuri DAG & cocokkan CID dengan isi blok
    let mut hash_bad = 0usize;
    while let Some(cid) = queue.pop_front() {
        if !seen.insert(cid.to_string()) {
            continue;
        }
        let Some(bytes) = src.get(&cid) else {
            rep.missing.push(cid.to_string());
            continue;
        };
        match cbor::cid_of_bytes(&bytes) {
            Ok(actual) if actual == cid => {
                rep.blocks += 1;
                rep.block_bytes += bytes.len();
            }
            Ok(actual) => {
                hash_bad += 1;
                rep.errors
                    .push(format!("blok {cid} isinya menghasilkan CID {actual}"));
                continue; // jangan telusuri anak dari blok yang sudah rusak
            }
            Err(e) => {
                hash_bad += 1;
                rep.errors.push(format!("blok {cid}: {e}"));
                continue;
            }
        }
        let node = match cbor::decode(&bytes) {
            Ok(n) => n,
            Err(e) => {
                rep.errors.push(format!("blok {cid} gagal didekode: {e}"));
                continue;
            }
        };
        let mut links = Vec::new();
        cbor::collect_links(&node, &mut links);
        for link in links {
            if !seen.contains(&link.to_string()) {
                queue.push_back(link);
            }
        }
        decoded.insert(cid.to_string(), node);
    }

    rep.checks.push(Check::new(
        "keutuhan-blok",
        hash_bad == 0 && rep.blocks > 0,
        format!(
            "{} blok terverifikasi ({} byte), {} rusak, {} hilang",
            rep.blocks,
            rep.block_bytes,
            hash_bad,
            rep.missing.len()
        ),
    ));

    let Some(root_node) = decoded.get(&root.to_string()).cloned() else {
        rep.errors.push(format!("blok root {root} tidak ditemukan"));
        rep.finalize();
        return rep;
    };

    match cbor::get_str(&root_node, "t").unwrap_or("") {
        T_ARTICLE => verify_article_chain(src, root, &root_node, &mut rep),
        T_INDEX => verify_index(src, &root_node, &mut rep),
        other => {
            rep.kind = format!("tak dikenal ({other})");
            rep.errors
                .push(format!("jenis node tidak dikenal: {other}"));
        }
    }

    rep.finalize();
    rep
}

fn verify_article_chain<S: BlockSource>(src: &S, root: &Cid, root_node: &Ipld, rep: &mut Report) {
    rep.kind = T_ARTICLE.to_string();

    // Ringkasan + tanda tangan head
    let author = cbor::get(root_node, "author");
    let pubkey = author
        .and_then(|a| cbor::get_bytes(a, "pubkey"))
        .unwrap_or(&[])
        .to_vec();
    let sig = cbor::get_bytes(root_node, "sig").unwrap_or(&[]).to_vec();
    let payload = content::signed_payload(root_node).unwrap_or_default();
    let sig_ok = match content::verify_article_node(root_node) {
        Ok(()) => true,
        Err(e) => {
            rep.errors.push(e);
            false
        }
    };

    rep.signature = Some(SigInfo {
        alg: "Ed25519".into(),
        pubkey: hex::encode(&pubkey),
        fingerprint: crypto::fingerprint(&pubkey),
        ok: sig_ok,
        signed_payload_sha256: cbor::sha256_hex(&payload),
        sig: hex::encode(&sig),
    });
    rep.checks.push(Check::new(
        "tanda-tangan",
        sig_ok,
        format!(
            "Ed25519 oleh {} ({})",
            crypto::fingerprint(&pubkey),
            hex::encode(&pubkey[..pubkey.len().min(8)])
        ),
    ));

    let body_blocks = match cbor::get(root_node, "body") {
        Some(Ipld::List(items)) => items.len(),
        _ => 0,
    };
    rep.article = Some(Summary {
        slug: cbor::get_str(root_node, "slug").unwrap_or("").into(),
        title: cbor::get_str(root_node, "title").unwrap_or("").into(),
        dek: cbor::get_str(root_node, "dek").unwrap_or("").into(),
        section: cbor::get_str(root_node, "section").unwrap_or("").into(),
        author_handle: author
            .and_then(|a| cbor::get_str(a, "handle"))
            .unwrap_or("")
            .into(),
        author_name: author
            .and_then(|a| cbor::get_str(a, "name"))
            .unwrap_or("")
            .into(),
        author_pubkey: hex::encode(&pubkey),
        author_fingerprint: crypto::fingerprint(&pubkey),
        rev: cbor::get_int(root_node, "rev").unwrap_or(0) as u64,
        created: cbor::get_int(root_node, "created").unwrap_or(0) as i64,
        tags: match cbor::get(root_node, "tags") {
            Some(Ipld::List(items)) => items
                .iter()
                .filter_map(|x| match x {
                    Ipld::String(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        body_blocks,
    });

    // Telusuri rantai prev
    let mut expected_rev = cbor::get_int(root_node, "rev").unwrap_or(1) as i64;
    let root_slug = cbor::get_str(root_node, "slug").unwrap_or("").to_string();
    let root_author = cbor::get_str(author.unwrap_or(&Ipld::Null), "handle")
        .unwrap_or("")
        .to_string();
    let mut prev_created: Option<i64> = None;
    let mut chain_ok = true;

    let mut cursor: Option<Cid> = Some(*root);
    let mut current = root_node.clone();
    let mut steps = 0usize;

    loop {
        steps += 1;
        if steps > 2000 {
            chain_ok = false;
            rep.errors
                .push("rantai revisi lebih dari 2000 langkah".into());
            break;
        }
        let rev = cbor::get_int(&current, "rev").unwrap_or(0) as u64;
        let created = cbor::get_int(&current, "created").unwrap_or(0) as i64;
        let sig_ok_step = content::verify_article_node(&current).is_ok();
        let prev_link = cbor::get_link(&current, "prev");

        rep.chain.push(ChainStep {
            rev,
            cid: cursor.map(|c| c.to_string()).unwrap_or_default(),
            created,
            title: cbor::get_str(&current, "title").unwrap_or("").to_string(),
            sig_ok: sig_ok_step,
            prev: prev_link.map(|c| c.to_string()),
        });

        if !sig_ok_step {
            chain_ok = false;
            rep.errors
                .push(format!("revisi {rev}: tanda tangan tidak valid"));
        }
        if rev as i64 != expected_rev {
            chain_ok = false;
            rep.errors.push(format!(
                "revisi {rev}: nomor revisi tidak berurutan (diharapkan {expected_rev})"
            ));
        }
        if let Some(prev_ts) = prev_created {
            if created > prev_ts {
                chain_ok = false;
                rep.errors.push(format!(
                    "revisi {rev}: waktu lebih baru dari revisi sesudahnya"
                ));
            }
        }
        if cbor::get_str(&current, "slug").unwrap_or("") != root_slug {
            chain_ok = false;
            rep.errors.push(format!("revisi {rev}: slug berubah"));
        }
        let step_author = cbor::get(&current, "author")
            .and_then(|a| cbor::get_str(a, "handle"))
            .unwrap_or("");
        if step_author != root_author {
            chain_ok = false;
            rep.errors.push(format!("revisi {rev}: penulis berubah"));
        }
        let step_pk = cbor::get(&current, "author")
            .and_then(|a| cbor::get_bytes(a, "pubkey"))
            .unwrap_or(&[]);
        if step_pk != pubkey.as_slice() {
            chain_ok = false;
            rep.errors
                .push(format!("revisi {rev}: public key penulis berubah"));
        }

        prev_created = Some(created);
        expected_rev -= 1;

        let Some(prev_cid) = prev_link else {
            if expected_rev != 0 {
                chain_ok = false;
                rep.errors.push(format!(
                    "rantai berakhir di revisi {rev}, tetapi masih diharapkan {expected_rev} revisi sebelumnya"
                ));
            }
            break;
        };

        let Some(prev_bytes) = src.get(&prev_cid) else {
            chain_ok = false;
            rep.missing.push(prev_cid.to_string());
            rep.errors
                .push(format!("revisi sebelumnya {prev_cid} tidak tersedia"));
            break;
        };
        match cbor::decode(&prev_bytes) {
            Ok(node) => {
                cursor = Some(prev_cid);
                current = node;
            }
            Err(e) => {
                chain_ok = false;
                rep.errors.push(format!("blok {prev_cid} rusak: {e}"));
                break;
            }
        }
    }

    // Simpan rantai dalam urutan kronologis: versi 1 (genesis) -> versi terbaru (head).
    rep.chain.reverse();

    rep.checks.push(Check::new(
        "rantai-revisi",
        chain_ok,
        format!(
            "{} revisi tersambung dari genesis sampai head",
            rep.chain.len()
        ),
    ));
}

fn verify_index<S: BlockSource>(src: &S, root_node: &Ipld, rep: &mut Report) {
    rep.kind = T_INDEX.to_string();
    let mut total = 0usize;
    let mut ok = 0usize;
    let mut bad = Vec::new();

    if let Some(Ipld::Map(articles)) = cbor::get(root_node, "articles") {
        for (slug, val) in articles {
            total += 1;
            let Ipld::Link(head_cid) = val else {
                bad.push(format!("{slug}: bukan link"));
                continue;
            };
            let Some(bytes) = src.get(head_cid) else {
                bad.push(format!("{slug}: blok {} tidak ada", head_cid));
                continue;
            };
            match cbor::decode(&bytes) {
                Ok(node) if content::verify_article_node(&node).is_ok() => ok += 1,
                Ok(_) => bad.push(format!("{slug}: tanda tangan tidak valid")),
                Err(e) => bad.push(format!("{slug}: {e}")),
            }
        }
    }

    rep.checks.push(Check::new(
        "indeks",
        total > 0 && bad.is_empty(),
        format!(
            "{ok}/{total} berita terbit terverifikasi{}",
            if bad.is_empty() {
                String::new()
            } else {
                format!("; masalah: {}", bad.join(" | "))
            }
        ),
    ));
}

/// Verifikasi berkas .car yang diunggah pengguna.
pub fn verify_car(bytes: &[u8]) -> Report {
    let (roots, blocks) = match car::read(bytes) {
        Ok(v) => v,
        Err(e) => return Report::failed("(car)", format!("CAR tidak valid: {e}")),
    };
    let Some(root) = roots.first().copied() else {
        return Report::failed("(car)", "CAR tidak punya root");
    };

    let mut mem = MemorySource::default();
    let mut mismatches: Vec<String> = Vec::new();
    let mut accepted = 0usize;
    for (cid, data) in blocks {
        match cbor::cid_of_bytes(&data) {
            Ok(actual) if actual == cid => {
                mem.insert(&cid, data);
                accepted += 1;
            }
            Ok(actual) => mismatches.push(format!("{cid} != {actual}")),
            Err(e) => mismatches.push(format!("{cid}: {e}")),
        }
    }

    let mut rep = verify_root(&mem, &root);
    let car_ok = mismatches.is_empty() && accepted > 0;
    rep.checks.insert(
        0,
        Check::new(
            "berkas-car",
            car_ok,
            if mismatches.is_empty() {
                format!("{accepted} blok dalam CAR, semua CID cocok")
            } else {
                format!("CID tidak cocok: {}", mismatches.join("; "))
            },
        ),
    );
    for m in mismatches {
        rep.errors.push(format!("blok CAR palsu: {m}"));
    }
    rep.finalize();
    rep
}

/// Ambil DAG dari gateway IPFS publik ke memori (untuk CLI verifikasi jarak jauh).
pub async fn prefetch_gateway(
    client: &reqwest::Client,
    gateway: &str,
    root: &Cid,
) -> Result<MemorySource, String> {
    let mut mem = MemorySource::default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<Cid> = VecDeque::from([*root]);

    while let Some(cid) = queue.pop_front() {
        if !seen.insert(cid.to_string()) {
            continue;
        }
        if seen.len() > 512 {
            return Err("DAG terlalu besar untuk pratinjau gateway (>512 blok)".into());
        }
        let bytes = crate::ipfs::fetch_block(client, gateway, &cid).await?;
        let actual = cbor::cid_of_bytes(&bytes)?;
        if actual != cid {
            return Err(format!(
                "gateway mengembalikan blok yang tidak cocok untuk {cid} (dapat {actual})"
            ));
        }
        if let Ok(node) = cbor::decode(&bytes) {
            let mut links = Vec::new();
            cbor::collect_links(&node, &mut links);
            for l in links {
                if !seen.contains(&l.to_string()) {
                    queue.push_back(l);
                }
            }
        }
        mem.insert(&cid, bytes);
    }
    Ok(mem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{build_article, ArticleInput, AuthorRef};

    fn author() -> (AuthorRef, [u8; 32]) {
        let (sk, pk) = crypto::new_keypair();
        (
            AuthorRef {
                handle: "uji".into(),
                name: "Penulis Uji".into(),
                pubkey: pk.to_vec(),
            },
            sk,
        )
    }

    fn input(title: &str) -> ArticleInput {
        ArticleInput {
            slug: "berita-uji".into(),
            title: title.into(),
            dek: "dek".into(),
            section: "Ekonomi".into(),
            tags: vec!["uji".into()],
            lang: "id".into(),
            body: vec![serde_json::json!({"k":"p","x":"isi berita"})],
        }
    }

    #[test]
    fn full_chain_verifies() {
        let (author, sk) = author();
        let (c1, b1) = build_article(&input("Versi satu"), &author, 1, 100, None, &sk).unwrap();
        let (c2, b2) = build_article(&input("Versi dua"), &author, 2, 200, Some(c1), &sk).unwrap();

        let mut mem = MemorySource::default();
        mem.insert(&c1, b1);
        mem.insert(&c2, b2);

        let rep = verify_root(&mem, &c2);
        assert!(rep.ok, "errors: {:?}", rep.errors);
        assert_eq!(rep.chain.len(), 2);
        assert_eq!(rep.chain[0].rev, 1);
        assert_eq!(rep.chain[1].rev, 2);
    }

    #[test]
    fn tampered_car_is_rejected() {
        let (author, sk) = author();
        let (c1, b1) = build_article(&input("Asli"), &author, 1, 100, None, &sk).unwrap();
        let car_bytes = crate::car::write(&[c1], &[(c1, b1.clone())]).unwrap();
        assert!(verify_car(&car_bytes).ok);

        // Ganti isi blok tanpa mengganti CID -> harus ditolak.
        let mut forged = b1.clone();
        let last = forged.len() - 1;
        forged[last] ^= 0xff;
        let bad_car = crate::car::write(&[c1], &[(c1, forged)]).unwrap();
        let rep = verify_car(&bad_car);
        assert!(!rep.ok);
    }
}
