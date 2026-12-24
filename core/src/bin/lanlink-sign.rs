use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::RngCore;
use sha2::{Digest, Sha256};

const RELEASE_SIGN_DOMAIN: &[u8] = b"LanLink-Release-v1\n";
const RELAYS_SIGN_DOMAIN: &[u8] = b"LanLink-Relays-v1\n";

fn sha256_file_hex(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn build_signed_payload(domain: &[u8], sha256_hex: &str) -> Vec<u8> {
    let mut msg = Vec::with_capacity(domain.len() + sha256_hex.len());
    msg.extend_from_slice(domain);
    msg.extend_from_slice(sha256_hex.to_ascii_lowercase().as_bytes());
    msg
}

fn write_private_temp_file(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(content)?;
    file.sync_all()?;
    Ok(())
}

fn write_file_atomic(path: &Path, content: &[u8]) -> io::Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("signature.sig");
    let tmp = parent.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4()));
    if let Err(e) = write_private_temp_file(&tmp, content) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn parse_32_byte_key(raw: &str) -> Result<[u8; 32], String> {
    let trimmed = raw.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let bytes = hex::decode(trimmed).map_err(|e| format!("invalid hex key: {e}"))?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| "hex key must be 32 bytes".to_string())?;
        return Ok(arr);
    }
    let bytes = B64
        .decode(trimmed)
        .map_err(|e| format!("invalid base64 key: {e}"))?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "base64 key must decode to exactly 32 bytes".to_string())?;
    Ok(arr)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("keygen") => {
            let mut seed = [0u8; 32];
            rand::rngs::OsRng.fill_bytes(&mut seed);
            let signing = SigningKey::from_bytes(&seed);
            let verifying = signing.verifying_key();
            println!("LANLINK_SIGNING_KEY={}", B64.encode(signing.to_bytes()));
            println!("LANLINK_PUBLIC_KEY={}", B64.encode(verifying.to_bytes()));
        }
        Some(cmd @ ("sign" | "sign-relays")) if args.len() == 3 => {
            let domain = if cmd == "sign-relays" {
                RELAYS_SIGN_DOMAIN
            } else {
                RELEASE_SIGN_DOMAIN
            };
            let key_env = std::env::var("LANLINK_SIGNING_KEY").unwrap_or_else(|_| {
                eprintln!("Error: LANLINK_SIGNING_KEY environment variable is not set");
                std::process::exit(1);
            });
            let seed = parse_32_byte_key(&key_env).unwrap_or_else(|e| {
                eprintln!("Error parsing LANLINK_SIGNING_KEY: {e}");
                std::process::exit(1);
            });
            let signing = SigningKey::from_bytes(&seed);
            let input_path = Path::new(&args[1]);
            let output_sig_path = Path::new(&args[2]);

            let sha_hex = sha256_file_hex(input_path).unwrap_or_else(|e| {
                eprintln!("Error hashing {}: {e}", input_path.display());
                std::process::exit(1);
            });
            let payload = build_signed_payload(domain, &sha_hex);
            let sig: Signature = signing.sign(&payload);
            let sig_b64 = B64.encode(sig.to_bytes());
            let content = format!("v1:{sig_b64}\n");
            write_file_atomic(output_sig_path, content.as_bytes()).unwrap_or_else(|e| {
                eprintln!("Error writing {}: {e}", output_sig_path.display());
                std::process::exit(1);
            });
            println!(
                "Signed {} (domain={}, sha256={}) -> {} (pubkey={})",
                input_path.display(),
                String::from_utf8_lossy(domain).trim(),
                sha_hex,
                output_sig_path.display(),
                B64.encode(signing.verifying_key().to_bytes())
            );
        }
        Some(cmd @ ("verify" | "verify-relays")) if args.len() == 4 => {
            let domain = if cmd == "verify-relays" {
                RELAYS_SIGN_DOMAIN
            } else {
                RELEASE_SIGN_DOMAIN
            };
            let input_path = Path::new(&args[1]);
            let sig_path = Path::new(&args[2]);
            let pub_bytes = parse_32_byte_key(&args[3]).unwrap_or_else(|e| {
                eprintln!("Error parsing public key: {e}");
                std::process::exit(1);
            });
            let verifying = VerifyingKey::from_bytes(&pub_bytes).unwrap_or_else(|e| {
                eprintln!("Invalid Ed25519 public key: {e}");
                std::process::exit(1);
            });
            let sig_text = std::fs::read_to_string(sig_path).unwrap_or_else(|e| {
                eprintln!("Error reading {}: {e}", sig_path.display());
                std::process::exit(1);
            });
            let sig_b64 = sig_text.trim().strip_prefix("v1:").unwrap_or(sig_text.trim());
            let sig_bytes = B64.decode(sig_b64).unwrap_or_else(|e| {
                eprintln!("Invalid signature base64: {e}");
                std::process::exit(1);
            });
            let sig_arr: [u8; 64] = sig_bytes.try_into().unwrap_or_else(|_| {
                eprintln!("Signature must be 64 bytes");
                std::process::exit(1);
            });
            let sig = Signature::from_bytes(&sig_arr);
            let sha_hex = sha256_file_hex(input_path).unwrap_or_else(|e| {
                eprintln!("Error hashing {}: {e}", input_path.display());
                std::process::exit(1);
            });
            let payload = build_signed_payload(domain, &sha_hex);
            verifying.verify(&payload, &sig).unwrap_or_else(|e| {
                eprintln!("Signature verification FAILED: {e}");
                std::process::exit(1);
            });
            println!(
                "OK: signature verified (domain={}, sha256={sha_hex})",
                String::from_utf8_lossy(domain).trim()
            );
        }
        _ => {
            eprintln!("Usage:");
            eprintln!("  lanlink-sign keygen");
            eprintln!("  lanlink-sign sign <file> <out.sig>          (requires LANLINK_SIGNING_KEY env)");
            eprintln!("  lanlink-sign verify <file> <in.sig> <pubkey_b64>");
            eprintln!("  lanlink-sign sign-relays <file> <out.sig>   (requires LANLINK_SIGNING_KEY env)");
            eprintln!("  lanlink-sign verify-relays <file> <in.sig> <pubkey_b64>");
            std::process::exit(2);
        }
    }
}
