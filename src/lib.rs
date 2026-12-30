//! BitStract - inti pustaka untuk CMS berita terverifikasi.
//!
//! Alur data:
//!   draft -> node IPLD DAG-CBOR (ditandatangani Ed25519) -> CID (sha256)
//!         -> blockstore lokal -> CAR v1 -> Storj (S3) + IPFS (Kubo RPC)
//!
//! Semua konten bersifat *content-addressed*: CID adalah sha256 dari byte
//! kanonik node, dan setiap revisi menunjuk revisi sebelumnya lewat link
//! `prev`, sehingga riwayat membentuk DAG yang tidak bisa diubah diam-diam.

pub mod ai;
pub mod api;
pub mod auth;
pub mod car;
pub mod cbor;
pub mod config;
pub mod content;
pub mod crypto;
pub mod db;
pub mod error;
pub mod graph;
pub mod inspect;
pub mod ipfs;
pub mod ipfs_node;
pub mod publish;
pub mod settings;
pub mod state;
pub mod store;
pub mod storj;
pub mod verify;
