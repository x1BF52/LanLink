use std::env;
use std::fs;
use std::io::{Cursor, Read};
use std::path::PathBuf;

use sha2::{Digest, Sha256};

fn should_verify_bundle_entry(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    lower.ends_with(".exe")
        || lower.ends_with(".dll")
        || lower.ends_with(".so")
        || lower == "lanlink_app"
        || lower == "lanlink-core"
        || lower == "data/icudtl.dat"
        || lower == "data/app.so"
        || lower.starts_with("data/flutter_assets/")
}

fn generate_bundle_manifest(payload_bytes: &[u8]) -> String {
    let mut entries: Vec<(String, String)> = Vec::new();
    let mut archive = zip::ZipArchive::new(Cursor::new(payload_bytes))
        .expect("Failed to open LANLINK_PAYLOAD_ZIP as ZIP archive");
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).expect("Failed to read ZIP entry");
        if file.is_dir() {
            continue;
        }
        let Some(rel) = file.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let norm = rel.to_string_lossy().replace('\\', "/");
        if !should_verify_bundle_entry(&norm) {
            continue;
        }
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf).expect("Failed to hash ZIP entry");
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        entries.push((norm, hex::encode(hasher.finalize())));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut code = String::from("const BUNDLE_FILE_HASHES: &[(&str, &str)] = &[\n");
    for (path, sha) in entries {
        code.push_str(&format!("    ({path:?}, {sha:?}),\n"));
    }
    code.push_str("];\n");
    code
}

fn main() {
    println!("cargo:rerun-if-env-changed=LANLINK_PAYLOAD_ZIP");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let out_zip = out_dir.join("payload.zip");
    let out_manifest = out_dir.join("manifest.rs");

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
    let manifest_code = generate_bundle_manifest(&payload_bytes);

    fs::write(&out_zip, &payload_bytes).expect("Failed to write OUT_DIR/payload.zip");
    fs::write(&out_manifest, manifest_code).expect("Failed to write OUT_DIR/manifest.rs");
    println!("cargo:rustc-env=LANLINK_PAYLOAD_HASH={hash_prefix}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest_dir =
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
        let icon_path = manifest_dir.join("../assets/app_icon.ico");
        println!("cargo:rerun-if-changed={}", icon_path.display());
        if icon_path.is_file() {
            #[cfg(target_os = "windows")]
            {
                let mut res = winresource::WindowsResource::new();
                res.set_icon(icon_path.to_str().expect("Valid UTF-8 icon path"));
                res.set("ProductName", "LanLink");
                res.set("FileDescription", "LanLink — Universal LAN Multiplayer Tool");
                res.compile().expect("Failed to embed Windows icon resource");
            }
        } else if env::var("LANLINK_PAYLOAD_ZIP").is_ok() {
            panic!("Missing required Windows icon at {}", icon_path.display());
        }
    }
}
