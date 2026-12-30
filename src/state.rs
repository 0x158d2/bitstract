//! State bersama yang dibagikan ke seluruh handler Axum.

use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use crate::config::Config;
use crate::ipfs_node::Manager as IpfsManager;
use crate::store::BlockStore;

pub struct AppState {
    pub cfg: Config,
    pub db: Mutex<Connection>,
    pub store: Arc<BlockStore>,
    pub http: reqwest::Client,
    /// Pengelola node IPFS lokal (Kubo) agar penerbitan selalu berjalan otomatis.
    pub ipfs_node: IpfsManager,
}

impl AppState {
    pub fn new(cfg: Config, db: Connection, store: Arc<BlockStore>, http: reqwest::Client) -> Self {
        Self {
            cfg,
            db: Mutex::new(db),
            store,
            http,
            ipfs_node: IpfsManager::new(),
        }
    }

    /// Kunci database; mengubah poison menjadi pesan galat agar tidak panik.
    pub fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|p| p.into_inner())
    }
}

pub type SharedState = Arc<AppState>;
