//! Blockstore lokal: direktori berisi blok DAG-CBOR dengan nama = CID.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ipld_core::cid::Cid;

use crate::{car, cbor};

#[derive(Clone, Debug)]
pub struct BlockStore {
    root: PathBuf,
}

impl BlockStore {
    pub fn new(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path_of(&self, cid: &Cid) -> PathBuf {
        let name = cid.to_string();
        let shard = &name[..name.len().min(2)];
        self.root.join(shard).join(format!("{name}.blk"))
    }

    pub fn put(&self, cid: &Cid, bytes: &[u8]) -> io::Result<()> {
        let path = self.path_of(cid);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Tulis atomik: tulis ke file sementara lalu rename.
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Simpan blok sekaligus pastikan CID cocok dengan isinya.
    pub fn put_verified(&self, cid: &Cid, bytes: &[u8]) -> Result<(), String> {
        let actual = cbor::cid_of_bytes(bytes)?;
        if actual != *cid {
            return Err(format!(
                "CID tidak cocok: diharapkan {cid}, dihitung {actual}"
            ));
        }
        self.put(cid, bytes)
            .map_err(|e| format!("gagal menulis blok: {e}"))
    }

    pub fn get(&self, cid: &Cid) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.path_of(cid)) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn has(&self, cid: &Cid) -> bool {
        self.path_of(cid).exists()
    }

    /// Telusuri DAG dari `root` (BFS) dan kumpulkan semua blok yang ada.
    /// Mengembalikan (blok, link yang hilang).
    pub fn collect_dag(&self, root: &Cid) -> Result<(Vec<(Cid, Vec<u8>)>, Vec<Cid>), String> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<Cid> = VecDeque::new();
        let mut blocks: Vec<(Cid, Vec<u8>)> = Vec::new();
        let mut missing: Vec<Cid> = Vec::new();

        queue.push_back(*root);
        while let Some(cid) = queue.pop_front() {
            if !seen.insert(cid.to_string()) {
                continue;
            }
            let Some(bytes) = self
                .get(&cid)
                .map_err(|e| format!("baca blok gagal: {e}"))?
            else {
                missing.push(cid);
                continue;
            };
            let node = cbor::decode(&bytes).map_err(|e| format!("blok {cid}: {e}"))?;
            let mut links = Vec::new();
            cbor::collect_links(&node, &mut links);
            for link in links {
                if !seen.contains(&link.to_string()) {
                    queue.push_back(link);
                }
            }
            blocks.push((cid, bytes));
        }
        Ok((blocks, missing))
    }

    /// Hapus satu blok dari blockstore lokal.
    pub fn remove(&self, cid: &Cid) -> io::Result<bool> {
        match fs::remove_file(self.path_of(cid)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Garbage collection lokal: buang blok yang CID-nya tidak ada di daftar `keep`.
    pub fn gc(&self, keep: &HashSet<String>) -> io::Result<usize> {
        let all = self.list_all()?;
        let mut removed = 0usize;
        for (cid, _) in all {
            if !keep.contains(&cid.to_string()) && self.remove(&cid)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Telusuri direktori blockstore dan kembalikan semua blok (cid, byte).
    /// Dipakai untuk sinkronisasi penuh ke Storj.
    pub fn list_all(&self) -> io::Result<Vec<(Cid, Vec<u8>)>> {
        let mut out = Vec::new();
        let mut stack = vec![self.root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("blk") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                let Ok(cid) = Cid::try_from(stem) else {
                    continue;
                };
                out.push((cid, fs::read(&path)?));
            }
        }
        out.sort_by(|a, b| a.0.to_string().cmp(&b.0.to_string()));
        Ok(out)
    }

    /// Ekspor seluruh DAG dari `root` menjadi satu arsip CAR v1.
    pub fn car_of(&self, root: &Cid) -> Result<Vec<u8>, String> {
        let (blocks, missing) = self.collect_dag(root)?;
        if !missing.is_empty() {
            return Err(format!("blok hilang saat ekspor CAR: {missing:?}"));
        }
        car::write(&[*root], &blocks)
    }
}
