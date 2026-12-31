use std::path::Path;
use std::{env, fs};

fn main() {
    let dict_path = Path::new("assets/block_entities_v1.dict");
    println!("cargo:rerun-if-changed={}", dict_path.display());

    let raw = fs::read(dict_path).expect("read assets/block_entities_v1.dict");
    assert!(
        raw.len() >= 8,
        "block_entities_v1.dict must contain a 4-byte Zstd dictionary ID at bytes 4..8"
    );
    let dict_id = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
    let deflated = miniz_oxide::deflate::compress_to_vec(&raw, 10);

    let out_dir = std::path::PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("block_entities_v1.dict.deflate"), deflated)
        .expect("write deflated dictionary");
    fs::write(
        out_dir.join("block_entities_dict_id.rs"),
        format!("pub const BLOCK_ENTITIES_DICT_ID: u32 = {dict_id:#010X};\n"),
    )
    .expect("write dictionary id");
}
