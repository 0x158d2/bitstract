//! Node IPFS terkelola.
//!
//! Penerbitan ke IPFS adalah bagian dari cara kerja BitStract, jadi tidak boleh
//! bergantung pada langkah manual. Modul ini memastikan Kubo (IPFS) hidup:
//!
//!   1. kalau RPC sudah menjawab -> selesai;
//!   2. kalau alamat RPC lokal dan binari `ipfs` belum ada -> unduh rilis resmi
//!      Kubo dari GitHub Releases, verifikasi SHA-512, ekstrak ke `data/bin/`;
//!   3. `ipfs init` (sekali) di `data/ipfs`, matikan AutoTLS, lalu `ipfs daemon`;
//!   4. tunggu RPC menjawab sampai 120 detik (log Kubo ditulis ke data/ipfs/daemon.log).
//!
//! Bila semua gagal, error dikembalikan apa adanya supaya penerbitan berhenti
//! dengan pesan yang jelas (bukan diam-diam dilewati).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use sha2::{Digest, Sha512};
use tokio::sync::Mutex as AsyncMutex;

use crate::config::Config;
use crate::ipfs;

const DEFAULT_API: &str = "http://127.0.0.1:5001";
const WAIT_ATTEMPTS: usize = 240; // 240 x 500ms = 120 detik (hosting kecil kadang lambat start)

pub struct Manager {
    lock: AsyncMutex<()>,
    child: StdMutex<Option<Child>>,
}

impl Default for Manager {
    fn default() -> Self {
        Self::new()
    }
}

impl Manager {
    pub fn new() -> Self {
        Self {
            lock: AsyncMutex::new(()),
            child: StdMutex::new(None),
        }
    }

    /// Hentikan daemon yang dijalankan proses ini (dipanggil saat server berhenti).
    pub fn stop(&self) {
        let mut guard = self.child.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Pastikan RPC IPFS hidup di `api`; menjalankan Kubo lokal bila perlu.
    pub async fn ensure(
        &self,
        cfg: &Config,
        http: &reqwest::Client,
        api: &str,
    ) -> Result<String, String> {
        if let Ok(version) = ipfs::ping(http, api).await {
            return Ok(version);
        }

        if !is_local_api(api) {
            return Err(format!(
                "node IPFS di {api} tidak menjawab dan bukan alamat lokal yang bisa dijalankan otomatis"
            ));
        }

        // Hanya satu proses yang boleh menyiapkan daemon pada satu waktu.
        let _guard = self.lock.lock().await;
        if let Ok(version) = ipfs::ping(http, api).await {
            return Ok(version);
        }

        let bin = match locate_binary(cfg) {
            Some(path) => path,
            None => install_kubo(cfg, http).await?,
        };

        let repo = cfg.data_dir.join("ipfs");
        if !repo.join("config").exists() {
            tracing::info!("inisialisasi repo IPFS di {}", repo.display());
            run(&bin, &["init"], &repo).map_err(|e| format!("ipfs init gagal: {e}"))?;
        }

        // AutoTLS butuh jaringan khusus; dimatikan supaya daemon ringan & cepat siap.
        let _ = run(
            &bin,
            &["config", "--json", "AutoTLS.Enabled", "false"],
            &repo,
        );
        let _ = run(
            &bin,
            &[
                "config",
                "--json",
                "Addresses.API",
                "/ip4/127.0.0.1/tcp/5001",
            ],
            &repo,
        );
        // Gateway HTTP bawaan Kubo (port 8080) sering bentrok dengan port platform hosting.
        // BitStract tidak memakainya (blok disajikan sendiri lewat /ipfs/{cid}), jadi matikan.
        let _ = run(&bin, &["config", "Addresses.Gateway", ""], &repo);

        // Kalau mesinnya beramai sedikit (mis. container 512 MB), pakai profil Kubo
        // 'lowpower' supaya daemon mau hidup tanpa kehabisan memori.
        if low_memory_mode() {
            tracing::info!("memori terbatas terdeteksi - menerapkan profil Kubo 'lowpower'");
            let _ = run(&bin, &["config", "profile", "apply", "lowpower"], &repo);
        }

        let child = spawn_daemon(&bin, &repo)?;
        {
            let mut slot = self.child.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(mut old) = slot.take() {
                let _ = old.kill();
            }
            *slot = Some(child);
        }
        tracing::info!(
            "Kubo dijalankan ({}), menunggu RPC di {api}…",
            bin.display()
        );

        let log_path = repo.join("daemon.log");
        for _ in 0..WAIT_ATTEMPTS {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if let Ok(version) = ipfs::ping(http, api).await {
                return Ok(version);
            }
            // Kalau proses Kubo sudah mati (mis. kena OOM), berhenti menunggu dan
            // laporkan log terakhirnya supaya penyebabnya kelihatan.
            let exited = {
                let mut slot = self.child.lock().unwrap_or_else(|p| p.into_inner());
                match slot.as_mut() {
                    Some(c) => match c.try_wait() {
                        Ok(Some(status)) => Some(format!("status {status}")),
                        Ok(None) => None,
                        Err(e) => Some(format!("cek proses gagal: {e}")),
                    },
                    None => Some("proses tidak tercatat".to_string()),
                }
            };
            if let Some(status) = exited {
                let tail = tail_text(&log_path, 700);
                tracing::error!("Kubo berhenti sebelum siap ({status}): {tail}");
                return Err(format!(
                    "proses Kubo berhenti sebelum siap ({status}). Log Kubo: {tail}"
                ));
            }
        }

        let tail = tail_text(&log_path, 700);
        tracing::error!("Kubo timeout menunggu RPC: {tail}");
        // Bersihkan proses yang nyangkut supaya percobaan berikutnya mulai segar.
        self.stop();
        Err(format!(
            "Kubo sudah dijalankan tetapi RPC {api} belum menjawab dalam 120 detik. Log Kubo: {tail}"
        ))
    }

    /// Hook untuk tes/diagnostik: apakah daemon anak masih hidup.
    pub fn is_running(&self) -> bool {
        let mut slot = self.child.lock().unwrap_or_else(|p| p.into_inner());
        match slot.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }
}

/// Deteksi sederhana mesin memori kecil (container 512 MB dsb).
fn low_memory_mode() -> bool {
    if let Ok(v) = std::env::var("IPFS_LOWPOWER") {
        if v == "1" || v.eq_ignore_ascii_case("true") {
            return true;
        }
    }
    #[cfg(target_os = "linux")]
    {
        for path in [
            "/sys/fs/cgroup/memory.max",
            "/sys/fs/cgroup/memory/memory.limit_in_bytes",
        ] {
            if let Ok(text) = fs::read_to_string(path) {
                if let Ok(limit) = text.trim().parse::<u64>() {
                    if limit > 0 && limit < 1_500_000_000 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Ambil ekor berkas log (maks `max` karakter terakhir) untuk pesan galat.
fn tail_text(path: &Path, max: usize) -> String {
    let text = match fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).to_string(),
        Err(_) => return "(log Kubo kosong)".to_string(),
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "(log Kubo kosong)".to_string();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let start = chars.len().saturating_sub(max);
    let tail: String = chars[start..].iter().collect();
    tail.replace('\n', " | ")
}

fn is_local_api(api: &str) -> bool {
    let lower = api.to_lowercase();
    lower.starts_with("http://127.0.0.1") || lower.starts_with("http://localhost")
}

fn bin_name() -> &'static str {
    if cfg!(windows) {
        "ipfs.exe"
    } else {
        "ipfs"
    }
}

fn locate_binary(cfg: &Config) -> Option<PathBuf> {
    if let Ok(p) = std::env::var("IPFS_BIN") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let local = cfg.data_dir.join("bin").join(bin_name());
    if local.is_file() {
        return Some(local);
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin_name());
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn run(bin: &Path, args: &[&str], ipfs_path: &Path) -> Result<String, String> {
    let output = Command::new(bin)
        .args(args)
        .env("IPFS_PATH", ipfs_path)
        .output()
        .map_err(|e| format!("{}: {e}", bin.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail: String = stderr
            .chars()
            .chain(stdout.chars())
            .take(400)
            .collect::<String>()
            .replace('\n', " ");
        return Err(format!("{} {} → {detail}", bin.display(), args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn spawn_daemon(bin: &Path, ipfs_path: &Path) -> Result<Child, String> {
    // Simpan keluaran Kubo ke berkas log supaya kalau gagal start, pesannya kelihatan.
    let log_path = ipfs_path.join("daemon.log");
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| format!("buka log Kubo {}: {e}", log_path.display()))?;
    let log_err = log
        .try_clone()
        .map_err(|e| format!("salin handle log Kubo: {e}"))?;

    let mut cmd = Command::new(bin);
    cmd.arg("daemon")
        .env("IPFS_PATH", ipfs_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map_err(|e| format!("gagal menjalankan {}: {e}", bin.display()))
}

/// Unduh Kubo resmi (GitHub Releases), verifikasi SHA-512, ekstrak ke `data/bin/`.
async fn install_kubo(cfg: &Config, http: &reqwest::Client) -> Result<PathBuf, String> {
    if std::env::var("IPFS_AUTO_INSTALL")
        .map(|v| v == "0")
        .unwrap_or(false)
    {
        return Err("Kubo tidak ditemukan dan IPFS_AUTO_INSTALL=0".into());
    }

    tracing::info!("Kubo belum ada — mengunduh rilis resmi terbaru dari GitHub…");
    let release: serde_json::Value = http
        .get("https://api.github.com/repos/ipfs/kubo/releases/latest")
        .header("User-Agent", "bitstract/0.1")
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| format!("gagal menghubungi GitHub untuk rilis Kubo: {e}"))?
        .json()
        .await
        .map_err(|e| format!("respons rilis Kubo tidak terbaca: {e}"))?;

    let tag = release
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or("rilis Kubo tidak memuat tag_name")?;
    let version = tag.trim_start_matches('v');

    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "amd64",
    };
    let (asset, extract_args): (String, &str) = if cfg!(windows) {
        (format!("kubo_v{version}_windows-{arch}.zip"), "-xf")
    } else if cfg!(target_os = "macos") {
        (format!("kubo_v{version}_darwin-{arch}.tar.gz"), "-xzf")
    } else {
        (format!("kubo_v{version}_linux-{arch}.tar.gz"), "-xzf")
    };

    let base = format!("https://github.com/ipfs/kubo/releases/download/{tag}");
    let archive_url = format!("{base}/{asset}");
    let bytes = download(http, &archive_url, Duration::from_secs(600)).await?;
    let checksum_bytes = download(
        http,
        &format!("{archive_url}.sha512"),
        Duration::from_secs(30),
    )
    .await?;

    let expected = String::from_utf8_lossy(&checksum_bytes)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    let actual = hex::encode(Sha512::digest(&bytes));
    if expected.is_empty() {
        return Err("berkas checksum SHA-512 Kubo kosong".into());
    }
    if expected != actual {
        return Err(format!(
            "checksum SHA-512 Kubo tidak cocok — unduhan dibatalkan (diharapkan {expected}, dapat {actual})"
        ));
    }

    let bin_dir = cfg.data_dir.join("bin");
    let tmp_dir = bin_dir.join("tmp");
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("buat {}: {e}", tmp_dir.display()))?;
    let archive_path = tmp_dir.join(&asset);
    fs::write(&archive_path, &bytes).map_err(|e| format!("tulis arsip Kubo: {e}"))?;

    // `tar` sistem dipakai untuk kedua format: bsdtar di Windows 10+ membaca zip.
    let status = Command::new("tar")
        .arg(extract_args)
        .arg(&archive_path)
        .arg("-C")
        .arg(&tmp_dir)
        .status()
        .map_err(|e| format!("gagal menjalankan tar untuk mengekstrak Kubo: {e}"))?;
    if !status.success() {
        return Err("gagal mengekstrak arsip Kubo dengan tar".into());
    }

    let extracted = tmp_dir.join("kubo").join(bin_name());
    if !extracted.is_file() {
        return Err(format!(
            "binari Kubo tidak ditemukan di dalam arsip (dicari di {})",
            extracted.display()
        ));
    }

    let target = bin_dir.join(bin_name());
    fs::copy(&extracted, &target).map_err(|e| format!("salin binari Kubo: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o755));
    }
    let _ = fs::remove_file(&archive_path);

    tracing::info!("Kubo {version} terpasang di {}", target.display());
    Ok(target)
}

async fn download(http: &reqwest::Client, url: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    let resp = http
        .get(url)
        .header("User-Agent", "bitstract/0.1")
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| format!("unduh {url} gagal: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("unduh {url} → HTTP {}", resp.status().as_u16()));
    }
    Ok(resp
        .bytes()
        .await
        .map_err(|e| format!("baca unduhan {url} gagal: {e}"))?
        .to_vec())
}

/// Dipakai di tes/diagnostik: apakah alamat API IPFS default masih sama.
pub fn default_api() -> &'static str {
    DEFAULT_API
}
