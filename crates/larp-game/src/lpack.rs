//! Encrypted & compressed language pack (`LPACK001`) for offline-ready
//! embedding without exposing raw JSON translations in public repositories.

/// Embedded encrypted Indonesian (`id-ID`) pack compiled into the binary.
/// Empty when `lang/id-ID.lpack` is absent at build time.
pub static EMBEDDED_ID_ID: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/id-ID.lpack"));

const MAGIC: &[u8; 8] = b"LPACK001";
const NONCE_LEN: usize = 24;
const MAC_LEN: usize = 32;
const HEADER_LEN: usize = 8 + NONCE_LEN + MAC_LEN;

const ENC_KEY: [u8; 32] = [
    0x7c, 0x41, 0x9b, 0x2e, 0xd3, 0x08, 0x5f, 0xa4,
    0x19, 0xe6, 0x33, 0x8d, 0x62, 0xb7, 0x05, 0xf1,
    0x4a, 0xc8, 0x21, 0x96, 0x5d, 0x0e, 0xe3, 0x74,
    0x8b, 0x12, 0x6f, 0xd9, 0x3a, 0x47, 0xc0, 0x55,
];

const MAC_KEY: [u8; 32] = [
    0x2f, 0x84, 0x1d, 0xe9, 0x63, 0xb0, 0x48, 0xc5,
    0x91, 0x0a, 0x76, 0xd2, 0x3e, 0x5b, 0xf4, 0x18,
    0xa7, 0x39, 0x6c, 0x02, 0x85, 0xd4, 0x4f, 0xe1,
    0x50, 0x9e, 0x27, 0xb3, 0x14, 0x68, 0xf9, 0x3c,
];

fn apply_keystream(nonce: &[u8; NONCE_LEN], data: &mut [u8]) {
    let mut hasher = blake3::Hasher::new_keyed(&ENC_KEY);
    hasher.update(nonce);
    let mut xof = hasher.finalize_xof();

    let mut ks = [0u8; 4096];
    for chunk in data.chunks_mut(ks.len()) {
        let n = chunk.len();
        xof.fill(&mut ks[..n]);
        for (b, k) in chunk.iter_mut().zip(&ks[..n]) {
            *b ^= *k;
        }
    }
}

fn compute_mac(nonce: &[u8; NONCE_LEN], ciphertext: &[u8]) -> [u8; MAC_LEN] {
    let mut hasher = blake3::Hasher::new_keyed(&MAC_KEY);
    hasher.update(MAGIC);
    hasher.update(nonce);
    hasher.update(ciphertext);
    *hasher.finalize().as_bytes()
}

/// Compresses UTF-8 TSV bytes with zlib and encrypts them into `LPACK001`.
pub fn pack_tsv(tsv: &[u8], nonce: [u8; NONCE_LEN]) -> Result<Vec<u8>, &'static str> {
    let bound = zlib_rs::compress_bound(tsv.len());
    let mut compressed = vec![0u8; bound];
    let (zlib_slice, rc) = zlib_rs::compress_slice(&mut compressed, tsv, zlib_rs::DeflateConfig::default());
    if rc != zlib_rs::ReturnCode::Ok {
        return Err("zlib compress failed");
    }
    let mut ciphertext = zlib_slice.to_vec();
    apply_keystream(&nonce, &mut ciphertext);
    let mac = compute_mac(&nonce, &ciphertext);

    let mut out = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&mac);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Verifies MAC, decrypts, and decompresses an `LPACK001` blob into UTF-8 TSV.
pub fn unpack_tsv(blob: &[u8]) -> Result<String, &'static str> {
    if blob.len() < HEADER_LEN || &blob[0..8] != MAGIC {
        return Err("invalid lpack header");
    }
    let nonce: [u8; NONCE_LEN] = blob[8..32].try_into().map_err(|_| "bad nonce")?;
    let expected_mac: [u8; MAC_LEN] = blob[32..64].try_into().map_err(|_| "bad mac")?;
    let ciphertext = &blob[HEADER_LEN..];

    let actual_mac = compute_mac(&nonce, ciphertext);
    let mut diff = 0u8;
    for (a, b) in expected_mac.iter().zip(actual_mac.iter()) {
        diff |= a ^ b;
    }
    if diff != 0 {
        return Err("lpack mac mismatch");
    }

    let mut plain_zlib = ciphertext.to_vec();
    apply_keystream(&nonce, &mut plain_zlib);

    let decompressed = decompress_zlib(&plain_zlib)?;
    String::from_utf8(decompressed).map_err(|_| "lpack utf8 error")
}

fn decompress_zlib(input: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut state = zlib_rs::Inflate::new(true, 15);
    let mut out = Vec::with_capacity(input.len().saturating_mul(4).max(65536));
    let mut in_pos = 0usize;
    let mut buf = [0u8; 65536];

    loop {
        let before_in = state.total_in();
        let before_out = state.total_out();
        let status = state
            .decompress(&input[in_pos..], &mut buf, zlib_rs::InflateFlush::NoFlush)
            .map_err(|_| "zlib inflate error")?;
        let consumed = (state.total_in() - before_in) as usize;
        in_pos += consumed;
        let wrote = (state.total_out() - before_out) as usize;
        out.extend_from_slice(&buf[..wrote]);

        match status {
            zlib_rs::Status::StreamEnd => return Ok(out),
            zlib_rs::Status::Ok | zlib_rs::Status::BufError if wrote > 0 || consumed > 0 => {
                continue;
            }
            _ => return Err("zlib truncated stream"),
        }
    }
}
