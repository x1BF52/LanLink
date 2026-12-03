use std::env;
use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

fn main() {
    println!("cargo:rerun-if-env-changed=LANLINK_PAYLOAD_ZIP");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let out_zip = out_dir.join("payload.zip");

    let payload_bytes = if let Ok(src_path) = env::var("LANLINK_PAYLOAD_ZIP") {
        let src = PathBuf::from(&src_path);
        println!("cargo:rerun-if-changed={}", src.display());
        fs::read(&src).unwrap_or_else(|e| {
            panic!(
                "Failed to read LANLINK_PAYLOAD_ZIP at {}: {e}",
                src.display()
            )
        })
    } else {
        // Minimal valid empty ZIP archive so `cargo clippy` / `cargo test` works without a payload.
        vec![
            0x50, 0x4b, 0x05, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ]
    };

    let digest = Sha256::digest(&payload_bytes);
    let hash_prefix = &hex::encode(digest)[..12];

    fs::write(&out_zip, &payload_bytes).expect("Failed to write OUT_DIR/payload.zip");
    println!("cargo:rustc-env=LANLINK_PAYLOAD_HASH={hash_prefix}");
}
