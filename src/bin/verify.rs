//! `bitstract-verify` - verifikator publik tanpa perlu server BitStract.
//!
//! Contoh:
//!   bitstract-verify berita-uji-bafyrei.car
//!   bitstract-verify bafybeic... --gateway https://dweb.link
//!   bitstract-verify berita.car --json
//!
//! Keluar dengan kode 0 bila SAH, 1 bila TIDAK SAH, 2 bila argumen salah.

use std::path::Path;
use std::time::Duration;

use bitstract::verify::{self, MemorySource, Report};

struct Args {
    target: Option<String>,
    gateway: Option<String>,
    json: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        target: None,
        gateway: None,
        json: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--json" => args.json = true,
            "--gateway" | "-g" => {
                args.gateway = Some(it.next().ok_or("--gateway butuh URL")?);
            }
            "--help" | "-h" => {
                print_help();
                std::process::exit(0);
            }
            other if other.starts_with('-') => return Err(format!("opsi tidak dikenal: {other}")),
            other => {
                if args.target.is_some() {
                    return Err("hanya satu target yang diterima".into());
                }
                args.target = Some(other.to_string());
            }
        }
    }
    if let Some(gw) = &args.gateway {
        if !gw.starts_with("http://") && !gw.starts_with("https://") {
            return Err("--gateway harus berupa URL http(s)://...".into());
        }
    }
    Ok(args)
}

fn print_help() {
    println!(
        "bitstract-verify - verifikasi publik berita BitStract\n\n\
         PEMAKAIAN:\n  \
           bitstract-verify <berkas.car> [--json]\n  \
           bitstract-verify <CID> [--gateway URL] [--json]\n\n\
         OPSI:\n  \
           -g, --gateway <URL>   gateway IPFS untuk mengambil blok (default: $IPFS_GATEWAY atau https://dweb.link)\n  \
               --json            keluarkan laporan JSON\n  \
           -h, --help            tampilkan bantuan ini\n\n\
         Yang diperiksa:\n  \
           1. sha256 setiap blok sama dengan CID yang dirujuk\n  \
           2. tanda tangan Ed25519 penulis pada node artikel\n  \
           3. rantai revisi `prev`: nomor revisi, slug, penulis, waktu\n\n\
         Kode keluar: 0 = SAH, 1 = TIDAK SAH, 2 = argumen salah"
    );
}

#[tokio::main]
async fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("argumen salah: {e}\n");
            print_help();
            std::process::exit(2);
        }
    };

    let Some(target) = args.target.clone() else {
        eprintln!("target wajib diisi (berkas .car atau CID)\n");
        print_help();
        std::process::exit(2);
    };

    let report = run(&target, args.gateway.clone()).await;

    if args.json {
        match serde_json::to_string_pretty(&report) {
            Ok(json) => println!("{json}"),
            Err(e) => eprintln!("gagal serialisasi laporan: {e}"),
        }
    } else {
        print_human(&report);
    }

    std::process::exit(if report.ok { 0 } else { 1 });
}

async fn run(target: &str, gateway: Option<String>) -> Report {
    let path = Path::new(target);

    // 1) Berkas CAR
    if path.is_file() {
        return match std::fs::read(path) {
            Ok(bytes) => verify::verify_car(&bytes),
            Err(e) => Report {
                ok: false,
                root: target.to_string(),
                kind: "berkas".into(),
                blocks: 0,
                block_bytes: 0,
                missing: vec![],
                checks: vec![],
                signature: None,
                chain: vec![],
                article: None,
                errors: vec![format!("gagal membaca berkas: {e}")],
            },
        };
    }
    if target.ends_with(".car") {
        return Report {
            ok: false,
            root: target.to_string(),
            kind: "berkas".into(),
            blocks: 0,
            block_bytes: 0,
            missing: vec![],
            checks: vec![],
            signature: None,
            chain: vec![],
            article: None,
            errors: vec!["berkas tidak ditemukan".into()],
        };
    }

    // 2) CID di gateway IPFS
    let cid = match bitstract::cbor::parse_cid(target) {
        Ok(c) => c,
        Err(e) => {
            return Report {
                ok: false,
                root: target.to_string(),
                kind: "tidak diketahui".into(),
                blocks: 0,
                block_bytes: 0,
                missing: vec![],
                checks: vec![],
                signature: None,
                chain: vec![],
                article: None,
                errors: vec![format!("target bukan berkas .car maupun CID: {e}")],
            }
        }
    };

    let gateway = gateway
        .or_else(|| std::env::var("IPFS_GATEWAY").ok())
        .unwrap_or_else(|| "https://dweb.link".to_string());
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("bitstract-verify/0.1")
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return Report {
                ok: false,
                root: cid.to_string(),
                kind: "tidak diketahui".into(),
                blocks: 0,
                block_bytes: 0,
                missing: vec![],
                checks: vec![],
                signature: None,
                chain: vec![],
                article: None,
                errors: vec![format!("klien HTTP gagal dibuat: {e}")],
            }
        }
    };

    let mem: MemorySource = match verify::prefetch_gateway(&client, &gateway, &cid).await {
        Ok(m) => m,
        Err(e) => {
            return Report {
                ok: false,
                root: cid.to_string(),
                kind: "tidak diketahui".into(),
                blocks: 0,
                block_bytes: 0,
                missing: vec![],
                checks: vec![],
                signature: None,
                chain: vec![],
                article: None,
                errors: vec![format!("ambil blok dari gateway gagal: {e}")],
            }
        }
    };

    verify::verify_root(&mem, &cid)
}

fn print_human(rep: &Report) {
    let line = "-".repeat(72);
    println!("{line}");
    println!("BitStract - verifikasi publik");
    println!("{line}");
    println!("root      : {}", rep.root);
    println!("jenis     : {}", rep.kind);
    println!("blok      : {} ({} byte)", rep.blocks, rep.block_bytes);

    if let Some(art) = &rep.article {
        println!("judul     : {}", art.title);
        println!("slug      : {}", art.slug);
        println!("rubrik    : {}", art.section);
        println!("penulis   : {} (@{})", art.author_name, art.author_handle);
        println!("kunci     : {}", art.author_fingerprint);
        println!("revisi    : {} ({} blok isi)", art.rev, art.body_blocks);
    }

    println!("\nPEMERIKSAAN");
    for check in &rep.checks {
        println!(
            "  [{}] {:<18} {}",
            if check.ok { "OK" } else { "GAGAL" },
            check.name,
            check.detail
        );
    }

    if let Some(sig) = &rep.signature {
        println!("\nTANDA TANGAN");
        println!("  algoritma : {}", sig.alg);
        println!("  fingerprint: {}", sig.fingerprint);
        println!("  publik    : {}", sig.pubkey);
        println!("  payload   : sha256:{}", sig.signed_payload_sha256);
        println!(
            "  status    : {}",
            if sig.ok { "cocok" } else { "tidak cocok" }
        );
    }

    if !rep.chain.is_empty() {
        println!("\nRIWAYAT VERSI (versi 1 -> versi terbaru)");
        for step in &rep.chain {
            println!(
                "  rev {:<3} {}  {}  {}",
                step.rev,
                &step.cid[..step.cid.len().min(24)],
                if step.sig_ok { "sig:ok " } else { "sig:bad" },
                step.title
            );
        }
    }

    if !rep.errors.is_empty() {
        println!("\nMASALAH");
        for err in &rep.errors {
            println!("  - {err}");
        }
    }

    println!("\n{line}");
    if rep.ok {
        println!("HASIL: SAH - isi utuh, tanda tangan cocok, riwayat tersambung.");
    } else {
        println!("HASIL: TIDAK SAH - lihat daftar masalah di atas.");
    }
    println!("{line}");
}
