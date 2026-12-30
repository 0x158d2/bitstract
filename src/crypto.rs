//! Kriptografi: Ed25519 untuk tanda tangan konten, XChaCha20-Poly1305 untuk
//! mengenkripsi kunci privat penulis di database.

use chacha20poly1305::{
    aead::{Aead, KeyInit},
    Key, XChaCha20Poly1305, XNonce,
};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::RngCore;
use sha2::{Digest, Sha256};

pub const PUBKEY_LEN: usize = 32;
pub const SECKEY_LEN: usize = 32;
pub const SIG_LEN: usize = 64;
pub const NONCE_LEN: usize = 24;

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf
}

/// Buat pasangan kunci Ed25519 baru: (secret, public).
pub fn new_keypair() -> ([u8; SECKEY_LEN], [u8; PUBKEY_LEN]) {
    let secret = random_bytes::<SECKEY_LEN>();
    let signing = SigningKey::from_bytes(&secret);
    (secret, signing.verifying_key().to_bytes())
}

pub fn sign(secret: &[u8; SECKEY_LEN], message: &[u8]) -> [u8; SIG_LEN] {
    SigningKey::from_bytes(secret).sign(message).to_bytes()
}

pub fn verify(public: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let Ok(pk) = <[u8; PUBKEY_LEN]>::try_from(public) else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&pk) else {
        return false;
    };
    let Ok(sig) = Signature::from_slice(signature) else {
        return false;
    };
    vk.verify(message, &sig).is_ok()
}

/// Sidik jari pendek yang mudah dibaca manusia, deterministik dari public key:
/// `ed25519:ab12cd34:ef56gh78`
pub fn fingerprint(public: &[u8]) -> String {
    let digest = Sha256::digest(public);
    let h = hex::encode(digest);
    format!("ed25519:{}:{}", &h[0..8], &h[8..16])
}

/// Enkripsi kunci privat penulis dengan kunci master server.
pub fn seal(master: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = XChaCha20Poly1305::new(Key::from_slice(master));
    let nonce = random_bytes::<NONCE_LEN>();
    let ct = cipher
        .encrypt(XNonce::from_slice(&nonce), plaintext)
        .map_err(|e| format!("enkripsi gagal: {e}"))?;
    let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

pub fn open(master: &[u8; 32], blob: &[u8]) -> Result<Vec<u8>, String> {
    if blob.len() <= NONCE_LEN {
        return Err("blob kunci terlalu pendek".into());
    }
    let cipher = XChaCha20Poly1305::new(Key::from_slice(master));
    let (nonce, ct) = blob.split_at(NONCE_LEN);
    cipher
        .decrypt(XNonce::from_slice(nonce), ct)
        .map_err(|e| format!("dekripsi gagal: {e}"))
}

pub fn parse_secret(bytes: &[u8]) -> Result<[u8; SECKEY_LEN], String> {
    <[u8; SECKEY_LEN]>::try_from(bytes).map_err(|_| "kunci privat harus 32 byte".to_string())
}

/// Kode OTP 6 angka acak (kriptografis).
pub fn otp6() -> String {
    let n = u32::from_le_bytes(random_bytes::<4>()) % 1_000_000;
    format!("{n:06}")
}

/// Hash OTP yang terikat ke id pengguna + email, supaya kode mentah tidak tersimpan di DB.
pub fn otp_hash(code: &str, user_id: i64, email: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(code.trim().as_bytes());
    hasher.update(b":");
    hasher.update(user_id.to_string().as_bytes());
    hasher.update(b":");
    hasher.update(email.trim().to_lowercase().as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_and_verify_roundtrip() {
        let (sk, pk) = new_keypair();
        let msg = b"berita uji";
        let sig = sign(&sk, msg);
        assert!(verify(&pk, msg, &sig));
        assert!(!verify(&pk, b"berita lain", &sig));
    }

    #[test]
    fn seal_and_open_roundtrip() {
        let master = random_bytes::<32>();
        let blob = seal(&master, b"rahasia").unwrap();
        assert_eq!(open(&master, &blob).unwrap(), b"rahasia");
        let other = random_bytes::<32>();
        assert!(open(&other, &blob).is_err());
    }
}
