use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

fn escape_tsv(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let in_dir = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("lang/id-ID"));
    let out_file = args
        .get(2)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("lang/id-ID.lpack"));

    let mut files: Vec<PathBuf> = fs::read_dir(&in_dir)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", in_dir.display()))
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    files.sort();

    let mut merged = BTreeMap::new();
    for path in &files {
        let text = fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let entries = larp_game::localize::parse_flat_json(&text)
            .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()));
        for (k, v) in entries {
            if !k.is_empty() && !v.is_empty() {
                merged.insert(k, v);
            }
        }
    }

    let mut tsv = String::with_capacity(merged.len() * 64);
    for (k, v) in &merged {
        tsv.push_str(&escape_tsv(k));
        tsv.push('\t');
        tsv.push_str(&escape_tsv(v));
        tsv.push('\n');
    }

    let nonce_hash = blake3::hash(tsv.as_bytes());
    let mut nonce = [0u8; 24];
    nonce.copy_from_slice(&nonce_hash.as_bytes()[..24]);

    let packed = larp_game::lpack::pack_tsv(tsv.as_bytes(), nonce)
        .expect("pack_tsv failed");
    if let Some(parent) = out_file.parent() {
        fs::create_dir_all(parent).ok();
    }
    fs::write(&out_file, &packed)
        .unwrap_or_else(|e| panic!("failed to write {}: {e}", out_file.display()));

    // Quick round-trip verify
    let roundtrip = larp_game::lpack::unpack_tsv(&packed).expect("roundtrip unpack failed");
    assert_eq!(roundtrip.as_bytes(), tsv.as_bytes(), "roundtrip mismatch");

    println!(
        "Packed {} JSON files ({} entries, {} bytes TSV) -> {} ({} bytes encrypted)",
        files.len(),
        merged.len(),
        tsv.len(),
        out_file.display(),
        packed.len()
    );
}
