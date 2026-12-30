//! Klien minimal S3-compatible (SigV4) untuk Storj DCS.
//!
//! Cukup untuk kebutuhan BitStract: PUT objek (blok dag-cbor, berkas .car,
//! heads/latest.json). Tidak memakai SDK besar supaya binari tetap ringan.

use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone, Debug)]
pub struct S3Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
}

impl S3Config {
    pub fn from_env() -> Option<Self> {
        let get = |k: &str| {
            std::env::var(k)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let access_key = get("STORJ_ACCESS_KEY")?;
        let secret_key = get("STORJ_SECRET_KEY")?;
        let bucket = get("STORJ_BUCKET").unwrap_or_else(|| "bitstract".into());
        Some(Self {
            endpoint: get("STORJ_ENDPOINT")
                .unwrap_or_else(|| "https://gateway.storjshare.io".into()),
            region: get("STORJ_REGION").unwrap_or_else(|| "us-east-1".into()),
            bucket,
            access_key,
            secret_key,
        })
    }

    fn host(&self) -> String {
        self.endpoint
            .trim_end_matches('/')
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .to_string()
    }

    fn url(&self, key: &str) -> String {
        format!(
            "{}/{}/{}",
            self.endpoint.trim_end_matches('/'),
            self.bucket,
            key
        )
    }

    /// Header Authorization SigV4 untuk sebuah request.
    /// `canonical_uri` harus sudah ter-encode, mis. `/bucket/blocks/bafy…` atau `/bucket`.
    fn authorization(
        &self,
        method: &str,
        canonical_uri: &str,
        payload_hash: &str,
        datestamp: &str,
        amzdate: &str,
    ) -> String {
        let canonical_headers = format!(
            "host:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\n",
            self.host(),
            payload_hash,
            amzdate
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";

        let canonical_request = format!(
            "{method}\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );
        let scope = format!("{datestamp}/{}/s3/aws4_request", self.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amzdate}\n{scope}\n{}",
            hex::encode(sha256(canonical_request.as_bytes()))
        );

        let k_date = hmac(
            ("AWS4".to_string() + &self.secret_key).as_bytes(),
            datestamp.as_bytes(),
        );
        let k_region = hmac(&k_date, self.region.as_bytes());
        let k_service = hmac(&k_region, b"s3");
        let k_signing = hmac(&k_service, b"aws4_request");
        let signature = hex::encode(hmac(&k_signing, string_to_sign.as_bytes()));

        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.access_key
        )
    }

    /// Unggah satu objek. `key` contoh: `blocks/bafy...` atau `car/slug-x.car`.
    pub async fn put(
        &self,
        client: &reqwest::Client,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
    ) -> Result<(), String> {
        let (datestamp, amzdate) = utc_parts_now();
        let payload_hash = hex::encode(sha256(&body));
        let canonical_uri = format!("/{}/{}", self.bucket, uri_encode_path(key));
        let auth = self.authorization("PUT", &canonical_uri, &payload_hash, &datestamp, &amzdate);

        let resp = client
            .put(self.url(key))
            .header("x-amz-date", amzdate)
            .header("x-amz-content-sha256", payload_hash)
            .header("authorization", auth)
            .header("content-type", content_type)
            .body(body)
            .send()
            .await
            .map_err(|e| format!("request Storj gagal: {e}"))?;

        let status = resp.status();
        if status.is_success() {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(format!(
                "Storj menolak PUT {key} ({} tanggal {}): {}",
                status.as_u16(),
                datestamp,
                text.chars().take(300).collect::<String>()
            ))
        }
    }

    /// Cek bucket tanpa menulis apa pun (HEAD). Dipakai tombol "Uji koneksi".
    pub async fn head_bucket(&self, client: &reqwest::Client) -> Result<String, String> {
        let (datestamp, amzdate) = utc_parts_now();
        let payload_hash = hex::encode(sha256(b""));
        let canonical_uri = format!("/{}", self.bucket);
        let auth = self.authorization("HEAD", &canonical_uri, &payload_hash, &datestamp, &amzdate);

        let resp = client
            .head(format!(
                "{}/{}",
                self.endpoint.trim_end_matches('/'),
                self.bucket
            ))
            .header("x-amz-date", amzdate)
            .header("x-amz-content-sha256", payload_hash)
            .header("authorization", auth)
            .timeout(std::time::Duration::from_secs(8))
            .send()
            .await
            .map_err(|e| format!("tidak bisa menghubungi {}: {e}", self.endpoint))?;

        match resp.status().as_u16() {
            200 | 204 => Ok(format!("bucket '{}' dapat diakses", self.bucket)),
            403 => Err("kredensial ditolak (HTTP 403): periksa access key / secret key".into()),
            404 => Err(format!(
                "bucket '{}' tidak ditemukan (HTTP 404)",
                self.bucket
            )),
            other => Err(format!("Storj membalas HTTP {other}")),
        }
    }
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    use sha2::Digest;
    Sha256::digest(bytes).to_vec()
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC menerima semua panjang kunci");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// Encode path S3: tiap segmen dipisah '/', karakter tidak-aman di-percent-encode.
fn uri_encode_path(path: &str) -> String {
    let mut out = String::new();
    for (i, segment) in path.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        for byte in segment.bytes() {
            let unreserved =
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
            if unreserved {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{:02X}", byte));
            }
        }
    }
    out
}

fn utc_parts_now() -> (String, String) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let datestamp = format!("{y:04}{m:02}{d:02}");
    let amzdate = format!("{datestamp}T{hh:02}{mm:02}{ss:02}Z");
    (datestamp, amzdate)
}

/// Algoritma civil_from_days (Howard Hinnant) - konversi hari sejak epoch ke Y/M/D.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civils() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
    }

    #[test]
    fn path_encoding() {
        assert_eq!(uri_encode_path("blocks/bafy123"), "blocks/bafy123");
        assert_eq!(uri_encode_path("car/a b.car"), "car/a%20b.car");
    }

    #[test]
    fn auth_header_shape() {
        let cfg = S3Config {
            endpoint: "https://gateway.storjshare.io".into(),
            region: "us-east-1".into(),
            bucket: "bitstract".into(),
            access_key: "AK".into(),
            secret_key: "SK".into(),
        };
        let auth = cfg.authorization(
            "PUT",
            "/bitstract/blocks/tes",
            &"0".repeat(64),
            "20260101",
            "20260101T000000Z",
        );
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AK/"));
        assert!(auth.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"));
    }
}
