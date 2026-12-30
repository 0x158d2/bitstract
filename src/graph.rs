//! Graf Merkle DAG untuk visualisasi.
//!
//! Menelusuri blok dari sebuah root lalu mengembalikan simpul + sisi bertanda:
//!   - `article` : simpul artikel, sisi `prev` ke revisi sebelumnya
//!   - `index`   : simpul indeks, sisi `articles` ke kepala tiap berita
//!   - `missing` : blok yang dirujuk tapi tidak ada di sumber
//!
//! Dua pembangun:
//!   - `build`              : dari satu CID (artikel / indeks / blok biasa)
//!   - `build_index_graph`  : dari satu atau beberapa versi node indeks, opsional
//!                            difilter ke satu rubrik (hanya slug rubrik itu yang diikuti)

use std::collections::{HashSet, VecDeque};

use ipld_core::cid::Cid;
use ipld_core::ipld::Ipld;
use serde::Serialize;

use crate::cbor;
use crate::content::{self, T_ARTICLE, T_INDEX};
use crate::verify::BlockSource;

/// Batas simpul supaya graf tetap ringan dirender browser.
pub const MAX_NODES: usize = 160;

#[derive(Serialize, Clone, Debug)]
pub struct DagNode {
    pub id: String,
    /// index | article | missing | lain
    pub kind: String,
    pub label: String,
    pub title: Option<String>,
    pub slug: Option<String>,
    pub rev: Option<u64>,
    pub size: usize,
    pub sig_ok: Option<bool>,
    pub missing: bool,
    /// Skor kepercayaan akun (hanya untuk simpul author).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust: Option<i64>,
}

#[derive(Serialize, Clone, Debug)]
pub struct DagEdge {
    pub from: String,
    pub to: String,
    pub label: String,
    /// prev | articles | index-prev | link
    pub kind: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct DagGraph {
    pub root: String,
    pub kind: String,
    pub nodes: Vec<DagNode>,
    pub edges: Vec<DagEdge>,
    pub truncated: bool,
}

// --- helper ----------------------------------------------------------------

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

/// "DD/MM HH:MM UTC" dari unix detik.
fn fmt_utc(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let rem = ts.rem_euclid(86_400);
    let (_, m, d) = civil_from_days(days);
    format!(
        "{d:02}/{m:02} {:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// Bangun `DagNode` + daftar tautan berlabel dari byte blok.
fn node_and_links(cid: &Cid, bytes: Option<&[u8]>) -> (DagNode, Vec<(Cid, String)>) {
    let key = cid.to_string();
    let Some(bytes) = bytes else {
        return (
            DagNode {
                id: key,
                kind: "missing".into(),
                label: "hilang".into(),
                title: None,
                slug: None,
                rev: None,
                size: 0,
                sig_ok: None,
                missing: true,
                trust: None,
            },
            Vec::new(),
        );
    };

    let size = bytes.len();
    let node = cbor::decode(bytes).ok();
    let node_type = node
        .as_ref()
        .and_then(|n| cbor::get_str(n, "t"))
        .unwrap_or("")
        .to_string();

    let mut dag_node = DagNode {
        id: key,
        kind: "lain".into(),
        label: "blok".into(),
        title: None,
        slug: None,
        rev: None,
        size,
        sig_ok: None,
        missing: false,
        trust: None,
    };
    let mut links: Vec<(Cid, String)> = Vec::new();

    if let Some(n) = &node {
        match node_type.as_str() {
            T_ARTICLE => {
                dag_node.kind = "article".into();
                let rev = cbor::get_int(n, "rev").unwrap_or(0) as u64;
                dag_node.label = format!("versi {rev}");
                dag_node.rev = Some(rev);
                dag_node.title = cbor::get_str(n, "title").map(|s| s.to_string());
                dag_node.slug = cbor::get_str(n, "slug").map(|s| s.to_string());
                dag_node.sig_ok = Some(content::verify_article_node(n).is_ok());
                if let Some(prev) = cbor::get_link(n, "prev") {
                    links.push((prev, "prev".into()));
                }
            }
            T_INDEX => {
                dag_node.kind = "index".into();
                let mut count = 0usize;
                if let Some(Ipld::Map(articles)) = cbor::get(n, "articles") {
                    for (slug, value) in articles {
                        if let Ipld::Link(c) = value {
                            links.push((*c, format!("artikel: {slug}")));
                            count += 1;
                        }
                    }
                }
                dag_node.label = format!("indeks · {count} berita");
                let updated = cbor::get_int(n, "updated").unwrap_or(0) as i64;
                if updated > 0 {
                    dag_node.title = Some(format!("diperbarui {}", fmt_utc(updated)));
                }
            }
            _ => {
                let mut found = Vec::new();
                cbor::collect_links(n, &mut found);
                for link in found {
                    links.push((link, "link".into()));
                }
            }
        }
    }

    (dag_node, links)
}

// --- graf dari satu root ----------------------------------------------------

/// Rantai revisi satu artikel dalam urutan kronologis: [rev 1, rev 2, …, head].
/// Menelusuri tautan `prev` dari head ke genesis lalu membalik urutannya.
fn article_chain<S: BlockSource>(src: &S, head: &Cid) -> Vec<Cid> {
    let mut chain = vec![*head];
    let mut cursor = *head;
    let mut guard = 0;
    loop {
        guard += 1;
        if guard > 500 {
            break;
        }
        let Some(bytes) = src.get(&cursor) else {
            break;
        };
        let Ok(node) = cbor::decode(&bytes) else {
            break;
        };
        if cbor::get_str(&node, "t") != Some(T_ARTICLE) {
            break;
        }
        match cbor::get_link(&node, "prev") {
            Some(prev) => {
                chain.push(prev);
                cursor = prev;
            }
            None => break,
        }
    }
    chain.reverse();
    chain
}

pub fn build<S: BlockSource>(src: &S, root: &Cid) -> DagGraph {
    // Artikel: susun berurutan maju rev 1 → rev 2 → … → head supaya konsisten.
    let root_type = src
        .get(root)
        .and_then(|b| cbor::decode(&b).ok())
        .and_then(|n| cbor::get_str(&n, "t").map(|t| t.to_string()));
    if root_type.as_deref() == Some(T_ARTICLE) {
        let chain = article_chain(src, root);
        let genesis = chain.first().copied().unwrap_or(*root);
        let mut graph = DagGraph {
            root: genesis.to_string(),
            kind: "article".into(),
            nodes: Vec::new(),
            edges: Vec::new(),
            truncated: false,
        };
        let mut prev_key: Option<String> = None;
        for cid in &chain {
            if graph.nodes.len() >= MAX_NODES {
                graph.truncated = true;
                break;
            }
            let key = cid.to_string();
            let bytes = src.get(cid);
            let (node, _links) = node_and_links(cid, bytes.as_deref());
            if let Some(pk) = &prev_key {
                graph.edges.push(DagEdge {
                    from: pk.clone(),
                    to: key.clone(),
                    label: "revisi".into(),
                    kind: "rev-next".into(),
                });
            }
            prev_key = Some(key);
            graph.nodes.push(node);
        }
        return graph;
    }

    let mut graph = DagGraph {
        root: root.to_string(),
        kind: "lain".into(),
        nodes: Vec::new(),
        edges: Vec::new(),
        truncated: false,
    };

    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<Cid> = VecDeque::from([*root]);

    while let Some(cid) = queue.pop_front() {
        let key = cid.to_string();
        if !seen.insert(key.clone()) {
            continue;
        }
        if graph.nodes.len() >= MAX_NODES {
            graph.truncated = true;
            break;
        }

        let bytes = src.get(&cid);
        let (node, links) = node_and_links(&cid, bytes.as_deref());

        if graph.nodes.is_empty() {
            graph.kind = match node.kind.as_str() {
                "index" => "index".into(),
                "article" => "article".into(),
                _ => "lain".into(),
            };
        }

        for (to, label) in &links {
            let edge_kind = if label == "prev" {
                "prev"
            } else if node.kind == "index" {
                "articles"
            } else {
                "link"
            };
            let to_key = to.to_string();
            graph.edges.push(DagEdge {
                from: key.clone(),
                to: to_key.clone(),
                label: label.clone(),
                kind: edge_kind.into(),
            });
            if !seen.contains(&to_key) {
                queue.push_back(*to);
            }
        }
        graph.nodes.push(node);
    }

    graph
}

// --- graf indeks (satu / banyak versi, opsional per rubrik) -----------------

/// Graf untuk satu atau beberapa node indeks (versi terbaru lebih dulu).
/// `include_slugs`: bila Some, hanya tautan artikel dengan slug di dalamnya yang diikuti
/// (filter rubrik). Versi indeks dihubungkan sebagai rantai `index-prev` (baru → lama).
pub fn build_index_graph<S: BlockSource>(
    src: &S,
    roots: &[Cid],
    include_slugs: Option<&HashSet<String>>,
) -> DagGraph {
    let mut graph = DagGraph {
        root: roots.first().map(|c| c.to_string()).unwrap_or_default(),
        kind: "index".into(),
        nodes: Vec::new(),
        edges: Vec::new(),
        truncated: false,
    };
    if roots.is_empty() {
        return graph;
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut articles: VecDeque<Cid> = VecDeque::new();

    for (i, root) in roots.iter().enumerate() {
        let key = root.to_string();
        if !seen.insert(key.clone()) {
            continue;
        }
        if graph.nodes.len() >= MAX_NODES {
            graph.truncated = true;
            break;
        }

        let bytes = src.get(root);
        let (mut node, links) = node_and_links(root, bytes.as_deref());

        if node.kind == "index" {
            let kept: Vec<(Cid, String)> = links
                .into_iter()
                .filter(|(_, label)| match include_slugs {
                    None => true,
                    Some(set) => label
                        .strip_prefix("artikel: ")
                        .map(|slug| set.contains(slug))
                        .unwrap_or(false),
                })
                .collect();
            node.label = format!("indeks · {} berita", kept.len());

            for (to, label) in &kept {
                let to_key = to.to_string();
                graph.edges.push(DagEdge {
                    from: key.clone(),
                    to: to_key.clone(),
                    label: label.clone(),
                    kind: "articles".into(),
                });
                if !seen.contains(&to_key) {
                    articles.push_back(*to);
                }
            }
        } else {
            for (to, label) in &links {
                let to_key = to.to_string();
                graph.edges.push(DagEdge {
                    from: key.clone(),
                    to: to_key.clone(),
                    label: label.clone(),
                    kind: if label == "prev" {
                        "prev".into()
                    } else {
                        "link".into()
                    },
                });
                if !seen.contains(&to_key) {
                    articles.push_back(*to);
                }
            }
        }

        // Hubungkan versi indeks: baru → lama.
        if i + 1 < roots.len() {
            graph.edges.push(DagEdge {
                from: key.clone(),
                to: roots[i + 1].to_string(),
                label: "indeks sebelumnya".into(),
                kind: "index-prev".into(),
            });
        }

        graph.nodes.push(node);
    }

    // Telusuri rantai revisi artikel (prev).
    while let Some(cid) = articles.pop_front() {
        let key = cid.to_string();
        if !seen.insert(key.clone()) {
            continue;
        }
        if graph.nodes.len() >= MAX_NODES {
            graph.truncated = true;
            break;
        }
        let bytes = src.get(&cid);
        let (node, links) = node_and_links(&cid, bytes.as_deref());
        for (to, label) in &links {
            let to_key = to.to_string();
            graph.edges.push(DagEdge {
                from: key.clone(),
                to: to_key.clone(),
                label: label.clone(),
                kind: if label == "prev" {
                    "prev".into()
                } else {
                    "link".into()
                },
            });
            if !seen.contains(&to_key) {
                articles.push_back(*to);
            }
        }
        graph.nodes.push(node);
    }

    graph
}

// --- graf penulis (akun -> berita -> revisi) ---------------------------------

/// Satu akun untuk graf: kode (CID bs.author/1) + kepala berita terbitnya.
pub struct AuthorSeed {
    pub code: Cid,
    pub handle: String,
    pub name: String,
    pub trust: i64,
    pub heads: Vec<Cid>,
}

/// Graf penulis: tiap akun = simpul berkode (CID node bs.author/1), lalu berita
/// digambar berurutan kronologis: akun → rev 1 → rev 2 → … → head.
/// Dipakai untuk memantau banyak akun sekaligus (mis. dalam satu rubrik).
pub fn build_author_graph<S: BlockSource>(src: &S, authors: &[AuthorSeed]) -> DagGraph {
    let mut graph = DagGraph {
        root: authors
            .first()
            .map(|a| a.code.to_string())
            .unwrap_or_default(),
        kind: "author".into(),
        nodes: Vec::new(),
        edges: Vec::new(),
        truncated: false,
    };

    let mut seen: HashSet<String> = HashSet::new();

    for author in authors {
        let key = author.code.to_string();
        if !seen.insert(key.clone()) {
            continue;
        }
        if graph.nodes.len() >= MAX_NODES {
            graph.truncated = true;
            break;
        }
        graph.nodes.push(DagNode {
            id: key.clone(),
            kind: "author".into(),
            label: format!("@{}", author.handle),
            title: Some(author.name.clone()),
            slug: Some(author.handle.clone()),
            rev: None,
            size: 0,
            sig_ok: None,
            missing: false,
            trust: Some(author.trust),
        });

        for head in &author.heads {
            // [rev 1, rev 2, …, head]
            let chain = article_chain(src, head);
            let mut prev_key: Option<String> = None;

            for (idx, cid) in chain.iter().enumerate() {
                let ckey = cid.to_string();
                if idx == 0 {
                    // akun → rev 1 (genesis)
                    graph.edges.push(DagEdge {
                        from: key.clone(),
                        to: ckey.clone(),
                        label: "berita".into(),
                        kind: "author-article".into(),
                    });
                } else if let Some(pk) = &prev_key {
                    // rev sebelumnya → rev berikutnya (maju berurutan)
                    graph.edges.push(DagEdge {
                        from: pk.clone(),
                        to: ckey.clone(),
                        label: "revisi".into(),
                        kind: "rev-next".into(),
                    });
                }

                if seen.insert(ckey.clone()) {
                    if graph.nodes.len() >= MAX_NODES {
                        graph.truncated = true;
                        break;
                    }
                    let bytes = src.get(cid);
                    let (mut node, _links) = node_and_links(cid, bytes.as_deref());
                    // tag kepercayaan penulis ikut menempel di tiap berita/revisi
                    node.trust = Some(author.trust);
                    graph.nodes.push(node);
                }
                prev_key = Some(ckey);
            }
        }
    }

    graph
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{build_article, build_index, ArticleInput, AuthorRef};
    use crate::crypto;
    use crate::verify::MemorySource;
    use std::collections::BTreeMap;

    #[test]
    fn graph_has_chain_and_index_edges() {
        let (sk, pk) = crypto::new_keypair();
        let author = AuthorRef {
            handle: "uji".into(),
            name: "Penulis Uji".into(),
            pubkey: pk.to_vec(),
        };
        let make = |title: &str| ArticleInput {
            slug: "berita-graf".into(),
            title: title.into(),
            dek: "dek".into(),
            section: "AI".into(),
            tags: vec![],
            lang: "id".into(),
            body: vec![serde_json::json!({"k":"p","x":"isi"})],
        };

        let (c1, b1) = build_article(&make("Versi satu"), &author, 1, 100, None, &sk).unwrap();
        let (c2, b2) = build_article(&make("Versi dua"), &author, 2, 200, Some(c1), &sk).unwrap();

        let mut mem = MemorySource::default();
        mem.insert(&c1, b1);
        mem.insert(&c2, b2);

        let g = build(&mem, &c2);
        assert_eq!(g.kind, "article");
        assert_eq!(g.root, c1.to_string()); // root = genesis (rev 1)
        assert_eq!(g.nodes.len(), 2);
        assert_eq!(g.edges[0].kind, "rev-next");
        assert_eq!(g.edges[0].from, c1.to_string());
        assert_eq!(g.edges[0].to, c2.to_string());

        let mut entries = BTreeMap::new();
        entries.insert("berita-graf".to_string(), c2);
        let (ic, ib) = build_index(&entries, 300).unwrap();
        mem.insert(&ic, ib);
        let g2 = build(&mem, &ic);
        assert_eq!(g2.kind, "index");
        assert_eq!(g2.nodes.len(), 3);
        assert_eq!(g2.edges.iter().filter(|e| e.kind == "articles").count(), 1);
        // dari node indeks, rantai revisi tetap ditelusuri (prev)
        assert_eq!(g2.edges.iter().filter(|e| e.kind == "prev").count(), 1);
    }

    #[test]
    fn index_graph_filters_rubric_and_chains_versions() {
        let (sk, pk) = crypto::new_keypair();
        let author = AuthorRef {
            handle: "uji".into(),
            name: "Penulis Uji".into(),
            pubkey: pk.to_vec(),
        };
        let make = |slug: &str, section: &str| ArticleInput {
            slug: slug.into(),
            title: format!("Judul {slug}"),
            dek: "dek".into(),
            section: section.into(),
            tags: vec![],
            lang: "id".into(),
            body: vec![serde_json::json!({"k":"p","x":"isi"})],
        };

        let (c_ai, b_ai) =
            build_article(&make("berita-ai", "AI"), &author, 1, 100, None, &sk).unwrap();
        let (c_um, b_um) =
            build_article(&make("berita-umum", "Umum"), &author, 1, 110, None, &sk).unwrap();

        let mut mem = MemorySource::default();
        mem.insert(&c_ai, b_ai);
        mem.insert(&c_um, b_um);

        // dua versi indeks: i1 hanya AI, i2 AI + Umum
        let mut e1 = BTreeMap::new();
        e1.insert("berita-ai".to_string(), c_ai);
        let (i1, ib1) = build_index(&e1, 200).unwrap();
        let mut e2 = BTreeMap::new();
        e2.insert("berita-ai".to_string(), c_ai);
        e2.insert("berita-umum".to_string(), c_um);
        let (i2, ib2) = build_index(&e2, 300).unwrap();
        mem.insert(&i1, ib1);
        mem.insert(&i2, ib2);

        // filter rubrik AI: hanya 2 node indeks + artikel AI (Umum tidak ikut)
        let same: HashSet<String> = ["berita-ai".to_string()].into_iter().collect();
        let g = build_index_graph(&mem, &[i2, i1], Some(&same));
        assert_eq!(g.kind, "index");
        assert_eq!(g.root, i2.to_string());
        assert_eq!(g.nodes.iter().filter(|n| n.kind == "index").count(), 2);
        assert_eq!(g.nodes.iter().filter(|n| n.kind == "article").count(), 1);
        assert_eq!(
            g.nodes.iter().find(|n| n.kind == "index").unwrap().label,
            "indeks · 1 berita"
        );
        assert_eq!(g.edges.iter().filter(|e| e.kind == "index-prev").count(), 1);
        assert!(g.edges.iter().all(|e| !e.label.contains("berita-umum")));

        // tanpa filter: semua artikel dari kedua versi ikut (Umum + AI)
        let g_all = build_index_graph(&mem, &[i2, i1], None);
        assert_eq!(
            g_all.nodes.iter().filter(|n| n.kind == "article").count(),
            2
        );
        assert_eq!(
            g_all.edges.iter().filter(|e| e.kind == "articles").count(),
            3
        );
    }
}
