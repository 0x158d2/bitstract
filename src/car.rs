//! CAR v1 (Content Addressable aRchive) - pembaca & penulis.
//!
//! Format (https://ipld.io/specs/transport/car/carv1/):
//!   [varint panjang][dag-cbor header berisi roots+version]
//!   lalu berulang: [varint panjang][byte CID][byte blok]
//!
//! File .car inilah artefak yang diunggah ke Storj dan bisa diunduh siapa pun
//! untuk memverifikasi berita tanpa perlu server BitStract.

use ipld_core::cid::Cid;
use ipld_core::ipld::Ipld;

use crate::cbor;

fn write_varint(out: &mut Vec<u8>, mut x: u64) {
    loop {
        let mut byte = (x & 0x7f) as u8;
        x >>= 7;
        if x != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if x == 0 {
            break;
        }
    }
}

fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u64, String> {
    let mut result: u64 = 0;
    let mut shift = 0u32;
    loop {
        let byte = *buf.get(*pos).ok_or("CAR terpotong saat membaca varint")?;
        *pos += 1;
        result |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
        if shift > 63 {
            return Err("varint CAR tidak valid".into());
        }
    }
}

/// Susun arsip CAR v1 dari root + daftar blok.
pub fn write(roots: &[Cid], blocks: &[(Cid, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let header = cbor::map(vec![
        (
            "roots",
            Ipld::List(roots.iter().map(|c| Ipld::Link(*c)).collect()),
        ),
        ("version", cbor::n(1)),
    ]);
    let header_bytes = cbor::encode(&header)?;

    let mut out = Vec::new();
    write_varint(&mut out, header_bytes.len() as u64);
    out.extend_from_slice(&header_bytes);

    for (cid, data) in blocks {
        let cid_bytes = cid.to_bytes();
        write_varint(&mut out, (cid_bytes.len() + data.len()) as u64);
        out.extend_from_slice(&cid_bytes);
        out.extend_from_slice(data);
    }
    Ok(out)
}

/// Baca arsip CAR v1 menjadi (roots, blok-blok).
pub fn read(bytes: &[u8]) -> Result<(Vec<Cid>, Vec<(Cid, Vec<u8>)>), String> {
    let mut pos = 0usize;
    let header_len = read_varint(bytes, &mut pos)? as usize;
    let header_end = pos
        .checked_add(header_len)
        .filter(|e| *e <= bytes.len())
        .ok_or("header CAR melebihi ukuran berkas")?;
    let header = cbor::decode(&bytes[pos..header_end])?;
    pos = header_end;

    let version = cbor::get_int(&header, "version").unwrap_or(0);
    if version != 1 {
        return Err(format!("versi CAR tidak didukung: {version}"));
    }
    let mut roots = Vec::new();
    if let Some(Ipld::List(items)) = cbor::get(&header, "roots") {
        for item in items {
            if let Ipld::Link(c) = item {
                roots.push(*c);
            }
        }
    }

    let mut blocks = Vec::new();
    while pos < bytes.len() {
        let len = read_varint(bytes, &mut pos)? as usize;
        let end = pos
            .checked_add(len)
            .filter(|e| *e <= bytes.len())
            .ok_or("blok CAR melebihi ukuran berkas")?;
        let record = &bytes[pos..end];
        pos = end;

        // CID varint-prefixed: cid::Cid::try_from(&[u8]) membaca persis sepanjang CID.
        let cid = Cid::try_from(record).map_err(|e| format!("CID blok CAR tidak valid: {e}"))?;
        let cid_len = cid.to_bytes().len();
        let data = record[cid_len..].to_vec();
        blocks.push((cid, data));
    }
    Ok((roots, blocks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn car_roundtrip() {
        let node_a = cbor::map(vec![("t", cbor::s("uji")), ("n", cbor::n(1))]);
        let (cid_a, bytes_a) = cbor::put(&node_a).unwrap();
        let node_b = cbor::map(vec![("t", cbor::s("uji")), ("prev", Ipld::Link(cid_a))]);
        let (cid_b, bytes_b) = cbor::put(&node_b).unwrap();

        let car = write(
            &[cid_b],
            &[(cid_a, bytes_a.clone()), (cid_b, bytes_b.clone())],
        )
        .unwrap();
        let (roots, blocks) = read(&car).unwrap();
        assert_eq!(roots, vec![cid_b]);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].0, cid_a);
        assert_eq!(blocks[1].1, bytes_b);
    }
}
