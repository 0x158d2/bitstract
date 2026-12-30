//! Lapisan DAG-CBOR kanonik.
//!
//! Semua node konten direpresentasikan sebagai `ipld_core::ipld::Ipld`.
//! `serde_ipld_dagcbor` mengurutkan kunci map secara kanonik (panjang dulu,
//! lalu leksikografis - RFC 7049 seperti yang diwajibkan spesifikasi DAG-CBOR),
//! sehingga byte hasil encode deterministik dan CID-nya sama di semua bahasa.

use std::collections::BTreeMap;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use ipld_core::cid::{multihash::Multihash, Cid};
use ipld_core::codec::Codec;
use ipld_core::ipld::Ipld;
use serde_ipld_dagcbor::codec::DagCborCodec;
use serde_json::{Map as JMap, Number, Value};
use sha2::{Digest, Sha256};

/// Multicodec dag-cbor.
pub const CODEC_DAG_CBOR: u64 = 0x71;
/// Multicodec sha2-256.
pub const HASH_SHA256: u64 = 0x12;

pub type CborResult<T> = Result<T, String>;

/// Encode nilai IPLD menjadi byte DAG-CBOR kanonik.
pub fn encode(v: &Ipld) -> CborResult<Vec<u8>> {
    DagCborCodec::encode_to_vec(v).map_err(|e| format!("dag-cbor encode: {e}"))
}

/// Decode byte DAG-CBOR menjadi nilai IPLD.
pub fn decode(bytes: &[u8]) -> CborResult<Ipld> {
    DagCborCodec::decode_from_slice(bytes).map_err(|e| format!("dag-cbor decode: {e}"))
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(sha256(bytes))
}

/// CIDv1 dag-cbor + sha2-256 untuk byte blok apa pun.
pub fn cid_of_bytes(bytes: &[u8]) -> CborResult<Cid> {
    let digest = sha256(bytes);
    let mh = Multihash::<64>::wrap(HASH_SHA256, &digest).map_err(|e| format!("multihash: {e}"))?;
    Ok(Cid::new_v1(CODEC_DAG_CBOR, mh))
}

/// Encode + hitung CID sekaligus.
pub fn put(v: &Ipld) -> CborResult<(Cid, Vec<u8>)> {
    let bytes = encode(v)?;
    let cid = cid_of_bytes(&bytes)?;
    Ok((cid, bytes))
}

pub fn parse_cid(s: &str) -> CborResult<Cid> {
    Cid::try_from(s.trim()).map_err(|e| format!("CID tidak valid: {e}"))
}

// --- helper pembangun nilai -------------------------------------------------

pub fn map(pairs: Vec<(&str, Ipld)>) -> Ipld {
    Ipld::Map(
        pairs
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect::<BTreeMap<_, _>>(),
    )
}

pub fn s(v: impl Into<String>) -> Ipld {
    Ipld::String(v.into())
}

pub fn n(v: impl Into<i128>) -> Ipld {
    Ipld::Integer(v.into())
}

pub fn list(items: Vec<Ipld>) -> Ipld {
    Ipld::List(items)
}

pub fn bytes(v: impl Into<Vec<u8>>) -> Ipld {
    Ipld::Bytes(v.into())
}

/// Kumpulkan semua link (CID) di dalam sebuah nilai IPLD, rekursif.
pub fn collect_links(v: &Ipld, out: &mut Vec<Cid>) {
    match v {
        Ipld::Link(c) => out.push(*c),
        Ipld::List(items) => items.iter().for_each(|x| collect_links(x, out)),
        Ipld::Map(m) => m.values().for_each(|x| collect_links(x, out)),
        _ => {}
    }
}

// --- akses field ------------------------------------------------------------

pub fn get<'a>(v: &'a Ipld, key: &str) -> Option<&'a Ipld> {
    match v {
        Ipld::Map(m) => m.get(key),
        _ => None,
    }
}

pub fn get_str<'a>(v: &'a Ipld, key: &str) -> Option<&'a str> {
    match get(v, key) {
        Some(Ipld::String(x)) => Some(x.as_str()),
        _ => None,
    }
}

pub fn get_int(v: &Ipld, key: &str) -> Option<i128> {
    match get(v, key) {
        Some(Ipld::Integer(x)) => Some(*x),
        _ => None,
    }
}

pub fn get_link(v: &Ipld, key: &str) -> Option<Cid> {
    match get(v, key) {
        Some(Ipld::Link(c)) => Some(*c),
        _ => None,
    }
}

pub fn get_bytes<'a>(v: &'a Ipld, key: &str) -> Option<&'a [u8]> {
    match get(v, key) {
        Some(Ipld::Bytes(b)) => Some(b.as_slice()),
        _ => None,
    }
}

// --- jembatan Ipld <-> JSON (gaya DAG-JSON) --------------------------------

/// Ipld -> JSON. Link menjadi `{"link":"bafy..."}`, byte menjadi `{"bytes":"<base64>"}`.
pub fn ipld_to_json(v: &Ipld) -> Value {
    match v {
        Ipld::Null => Value::Null,
        Ipld::Bool(b) => Value::Bool(*b),
        Ipld::Integer(i) => int_to_json(*i),
        Ipld::Float(f) => Number::from_f64(*f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        Ipld::String(x) => Value::String(x.clone()),
        Ipld::Bytes(b) => {
            let mut m = JMap::new();
            m.insert("bytes".into(), Value::String(B64.encode(b)));
            Value::Object(m)
        }
        Ipld::Link(c) => {
            let mut m = JMap::new();
            m.insert("link".into(), Value::String(c.to_string()));
            Value::Object(m)
        }
        Ipld::List(items) => Value::Array(items.iter().map(ipld_to_json).collect()),
        Ipld::Map(m) => {
            let mut out = JMap::new();
            for (k, val) in m {
                out.insert(k.clone(), ipld_to_json(val));
            }
            Value::Object(out)
        }
    }
}

fn int_to_json(i: i128) -> Value {
    if let Ok(x) = i64::try_from(i) {
        Value::Number(Number::from(x))
    } else if let Ok(x) = u64::try_from(i) {
        Value::Number(Number::from(x))
    } else {
        Value::String(i.to_string())
    }
}

/// JSON -> Ipld. Mengenali objek `{"link": ...}` dan `{"bytes": ...}`.
pub fn json_to_ipld(v: &Value) -> CborResult<Ipld> {
    Ok(match v {
        Value::Null => Ipld::Null,
        Value::Bool(b) => Ipld::Bool(*b),
        Value::Number(num) => {
            if let Some(i) = num.as_i64() {
                Ipld::Integer(i as i128)
            } else if let Some(u) = num.as_u64() {
                Ipld::Integer(u as i128)
            } else if let Some(f) = num.as_f64() {
                Ipld::Float(f)
            } else {
                return Err("angka tidak didukung".into());
            }
        }
        Value::String(x) => Ipld::String(x.clone()),
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(json_to_ipld(it)?);
            }
            Ipld::List(out)
        }
        Value::Object(m) => {
            if m.len() == 1 {
                if let Some(Value::String(link)) = m.get("link") {
                    return Ok(Ipld::Link(parse_cid(link)?));
                }
                if let Some(Value::String(b)) = m.get("bytes") {
                    let raw = B64
                        .decode(b)
                        .map_err(|e| format!("base64 tidak valid: {e}"))?;
                    return Ok(Ipld::Bytes(raw));
                }
            }
            let mut out = BTreeMap::new();
            for (k, val) in m {
                out.insert(k.clone(), json_to_ipld(val)?);
            }
            Ipld::Map(out)
        }
    })
}

/// Representasi byte blok dalam hex (untuk `sig` di API/CLI).
pub fn hex_of_ipld_bytes(v: &Ipld, key: &str) -> Option<String> {
    get_bytes(v, key).map(hex::encode)
}
