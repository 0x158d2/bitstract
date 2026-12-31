//! Orkestrasi penerbitan: node indeks -> CAR -> Storj -> IPFS -> log.

use std::collections::BTreeMap;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use ipld_core::cid::Cid;
use serde::Serialize;

use crate::cbor;
use crate::content;
use crate::db;
use crate::ipfs;
use crate::settings;
use crate::state::AppState;

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[derive(Serialize, Clone, Debug)]
pub struct TargetResult {
    pub target: String,
    pub status: String, // ok | skip | err
    pub detail: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct PublishOutcome {
    pub slug: String,
    pub head_cid: String,
    pub rev: i64,
    pub index_cid: String,
    pub car_file: String,
    pub car_cid: String,
    pub car_bytes: usize,
    pub blocks: usize,
    pub targets: Vec<TargetResult>,
}

/// Bangun ulang node indeks dari seluruh berita berstatus `published`,
/// ditambah entri opsional (dipakai saat terbit: status DB baru diubah setelah
/// publish sukses, jadi artikel yang sedang terbit harus disertakan eksplisit).
pub fn rebuild_index(
    state: &AppState,
    include: Option<(String, Cid)>,
) -> Result<(Cid, Vec<u8>, usize), String> {
    let heads = {
        let conn = state.conn();
        db::published_heads(&conn).map_err(|e| e.to_string())?
    };
    let mut entries: BTreeMap<String, Cid> = BTreeMap::new();
    for (slug, cid_str) in &heads {
        let cid = cbor::parse_cid(cid_str)?;
        entries.insert(slug.clone(), cid);
    }
    if let Some((slug, cid)) = include {
        entries.insert(slug, cid);
    }
    let (index_cid, index_bytes) = content::build_index(&entries, now_secs())?;
    state
        .store
        .put(&index_cid, &index_bytes)
        .map_err(|e| e.to_string())?;
    Ok((index_cid, index_bytes, entries.len()))
}

/// Bersihkan blok lokal yang tidak dirujuk lagi oleh revisi artikel mana pun
/// atau oleh node indeks terakhir (mis. blok indeks lama, sisa berita yang dihapus).
pub fn gc_unreferenced(state: &AppState) -> Result<usize, String> {
    let keep: std::collections::HashSet<String> = {
        let conn = state.conn();
        let mut set: std::collections::HashSet<String> = db::all_revision_cids(&conn)
            .map_err(|e| e.to_string())?
            .into_iter()
            .collect();
        if let Ok(Some(idx)) = db::latest_index_head(&conn) {
            set.insert(idx);
        }
        set
    };
    state.store.gc(&keep).map_err(|e| e.to_string())
}

/// Terbitkan berita: ekspor CAR, unggah ke Storj/IPFS, perbarui indeks.
pub async fn publish_article(state: &AppState, slug: &str) -> Result<PublishOutcome, String> {
    let now = now_secs();

    let (head_str, rev, title) = {
        let conn = state.conn();
        let article = db::get_article(&conn, slug)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("berita '{slug}' tidak ditemukan"))?;
        (article.head_cid, article.rev, article.title)
    };
    let head = cbor::parse_cid(&head_str)?;

    // Kumpulkan seluruh DAG revisi berita dari blockstore.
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

    // Ekspor CAR v1 (immutable, dinamai dari CID head).
    let car_bytes = state.store.car_of(&head)?;
    let car_cid = cbor::cid_of_bytes(&car_bytes)?.to_string();
    let car_file = format!(
        "{slug}-{}.car",
        &head.to_string()[..head.to_string().len().min(12)]
    );
    let car_dir = state.cfg.car_dir();
    fs::create_dir_all(&car_dir).map_err(|e| format!("buat direktori CAR: {e}"))?;
    fs::write(car_dir.join(&car_file), &car_bytes).map_err(|e| format!("tulis CAR: {e}"))?;
    // Simpan hanya berkas CAR terbaru per berita; CAR lama isinya sudah ada di blok riwayat.
    if let Ok(entries) = fs::read_dir(&car_dir) {
        let prefix = format!("{slug}-");
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name != car_file && name.starts_with(&prefix) && name.ends_with(".car") {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    let (index_cid, index_bytes, _indexed) = rebuild_index(state, Some((slug.to_string(), head)))?;
    let mut targets: Vec<TargetResult> = Vec::new();

    // Setelan runtime dari database (fallback .env) - dibaca sekali per penerbitan.
    let rt = {
        let conn = state.conn();
        settings::load(&conn, &state.cfg.master_key, &state.cfg)
    };

    {
        let conn = state.conn();
        let _ = db::log_publish(&conn, &car_cid, "car", "ok", &car_file, now);
        let _ = db::insert_index_head(&conn, &index_cid.to_string(), now);
    }

    // --- Storj DCS (S3) ------------------------------------------------------
    match &rt.storj {
        Some(storj) => {
            let mut errors: Vec<String> = Vec::new();
            let mut uploaded_blocks = 0usize;

            for (cid, bytes) in &blocks {
                let key = format!("blocks/{cid}");
                match storj
                    .put(
                        &state.http,
                        &key,
                        bytes.clone(),
                        "application/vnd.ipld.dag-cbor",
                    )
                    .await
                {
                    Ok(()) => uploaded_blocks += 1,
                    Err(e) => errors.push(e),
                }
            }
            if let Err(e) = storj
                .put(
                    &state.http,
                    &format!("blocks/{index_cid}"),
                    index_bytes.clone(),
                    "application/vnd.ipld.dag-cbor",
                )
                .await
            {
                errors.push(e);
            }
            if let Err(e) = storj
                .put(
                    &state.http,
                    &format!("car/{car_file}"),
                    car_bytes.clone(),
                    "application/vnd.ipld.car",
                )
                .await
            {
                errors.push(e);
            }

            let latest = serde_json::json!({
                "site": state.cfg.site_name,
                "index": index_cid.to_string(),
                "article": { "slug": slug, "head": head.to_string(), "rev": rev, "title": title },
                "car": format!("car/{car_file}"),
                "updated": now,
            });
            if let Err(e) = storj
                .put(
                    &state.http,
                    "heads/latest.json",
                    latest.to_string().into_bytes(),
                    "application/json",
                )
                .await
            {
                errors.push(e);
            }

            let status = if errors.is_empty() { "ok" } else { "err" };
            let detail = if errors.is_empty() {
                format!("{uploaded_blocks} blok + 1 indeks + CAR + heads/latest.json")
            } else {
                errors.join(" | ")
            };
            {
                let conn = state.conn();
                let _ = db::log_publish(&conn, &head.to_string(), "storj", status, &detail, now);
            }
            targets.push(TargetResult {
                target: "storj".into(),
                status: status.into(),
                detail,
            });
        }
        None => targets.push(TargetResult {
            target: "storj".into(),
            status: "skip".into(),
            detail: "tidak dipakai (opsional — butuh akun Storj)".into(),
        }),
    }

    // --- IPFS (wajib: bagian dari cara kerja BitStract) ----------------------
    // Pastikan node Kubo hidup; bila belum ada, modul ipfs_node mengunduh &
    // menjalankannya otomatis. Kegagalan di sini menggagalkan penerbitan.
    let ipfs_version = state
        .ipfs_node
        .ensure(&state.cfg, &state.http, &rt.ipfs_api)
        .await
        .map_err(|e| format!("node IPFS tidak siap: {e}"))?;

    let mut errors: Vec<String> = Vec::new();
    let mut pushed = 0usize;
    for (cid, bytes) in &blocks {
        match ipfs::dag_put(&state.http, &rt.ipfs_api, bytes.clone()).await {
            Ok(remote) if remote == cid.to_string() => pushed += 1,
            Ok(remote) => errors.push(format!(
                "CID Kubo {remote} berbeda dari lokal {cid} (blok tidak kanonik?)"
            )),
            Err(e) => errors.push(e),
        }
    }
    match ipfs::dag_put(&state.http, &rt.ipfs_api, index_bytes.clone()).await {
        Ok(remote) if remote == index_cid.to_string() => pushed += 1,
        Ok(remote) => errors.push(format!("indeks: CID Kubo {remote} != lokal {index_cid}")),
        Err(e) => errors.push(e),
    }
    if errors.is_empty() {
        if let Err(e) = ipfs::pin_add(&state.http, &rt.ipfs_api, &head.to_string()).await {
            errors.push(e);
        }
    }

    if !errors.is_empty() {
        let detail = errors.join(" | ");
        {
            let conn = state.conn();
            let _ = db::log_publish(&conn, &head.to_string(), "ipfs", "err", &detail, now);
        }
        return Err(format!("unggah ke IPFS gagal: {detail}"));
    }

    let detail = format!("{pushed} blok + indeks masuk dag-cbor Kubo {ipfs_version} dan dipin");
    {
        let conn = state.conn();
        let _ = db::log_publish(&conn, &head.to_string(), "ipfs", "ok", &detail, now);
    }
    targets.push(TargetResult {
        target: "ipfs".into(),
        status: "ok".into(),
        detail,
    });

    // Bersihkan blok lokal yang sudah tidak dirujuk (hemat ruang dalam jangka panjang).
    if let Err(e) = gc_unreferenced(state) {
        tracing::warn!("GC blok lokal gagal: {e}");
    }

    Ok(PublishOutcome {
        slug: slug.to_string(),
        head_cid: head.to_string(),
        rev,
        index_cid: index_cid.to_string(),
        car_file,
        car_cid,
        car_bytes: car_bytes.len(),
        blocks: blocks.len(),
        targets,
    })
}
