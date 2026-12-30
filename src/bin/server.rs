//! BitStract - server HTTP (API + halaman).
//!
//! Jalankan: `cargo run --bin bitstract --release`

use std::sync::Arc;
use std::time::Duration;

use bitstract::api;
use bitstract::config::Config;
use bitstract::db;
use bitstract::state::AppState;
use bitstract::store::BlockStore;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,bitstract=debug")),
        )
        .with_target(false)
        .init();

    match dotenvy::dotenv() {
        Ok(path) => tracing::info!("konfigurasi .env dimuat dari {}", path.display()),
        Err(e) => tracing::warn!("berkas .env tidak dimuat ({e}); memakai environment proses saja"),
    }

    let cfg = Config::from_env()?;
    cfg.sanity_check();

    let store = Arc::new(BlockStore::new(cfg.data_dir.join("blocks"))?);
    std::fs::create_dir_all(cfg.car_dir()).ok();

    let conn = db::open(&cfg.db_path)?;

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .user_agent("bitstract/0.1")
        .build()?;

    let bind = cfg.bind.clone();
    let state = Arc::new(AppState::new(cfg, conn, store, http));

    // Siapkan node IPFS di latar sejak start supaya penerbitan pertama mulus.
    {
        let boot = state.clone();
        tokio::spawn(async move {
            let api = {
                let conn = boot.conn();
                bitstract::settings::load(&conn, &boot.cfg.master_key, &boot.cfg).ipfs_api
            };
            match boot.ipfs_node.ensure(&boot.cfg, &boot.http, &api).await {
                Ok(version) => tracing::info!("node IPFS siap (Kubo {version}) di {api}"),
                Err(e) => tracing::warn!("node IPFS belum siap saat start: {e}"),
            }
        });
    }

    let app = api::router(state.clone());

    let listener = match tokio::net::TcpListener::bind(&bind).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(
                "tidak bisa membuka {bind}: {e}. Kemungkinan BitStract masih berjalan di port itu — hentikan dulu (Ctrl+C di terminalnya, atau `taskkill /F /IM bitstract.exe`), atau ganti BITSTRACT_BIND di .env."
            );
            return Err(e.into());
        }
    };
    tracing::info!("BitStract aktif di http://{bind}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    state.ipfs_node.stop();
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Mematikan BitStract...");
}

#[cfg(test)]
mod tests {
    #[test]
    fn contoh_dotenv_bisa_diparse() {
        let path = ".env.example";
        if !std::path::Path::new(path).exists() {
            return;
        }
        let iter = dotenvy::from_path_iter(path).expect("buka .env.example");
        for item in iter {
            if let Err(e) = item {
                panic!("parse .env.example gagal: {e}");
            }
        }
    }
}
