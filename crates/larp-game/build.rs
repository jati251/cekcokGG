use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let pack_src = manifest_dir.join("..").join("..").join("lang").join("id-ID.lpack");
    let pack_dst = out_dir.join("id-ID.lpack");

    println!("cargo:rerun-if-changed={}", pack_src.display());

    if pack_src.is_file() {
        fs::copy(&pack_src, &pack_dst).expect("copy lang/id-ID.lpack to OUT_DIR");
    } else {
        fs::write(&pack_dst, b"").expect("write empty placeholder id-ID.lpack");
    }
}
