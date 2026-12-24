//! Passphrase-encrypted configuration backup & cross-device migration (`LLBAK1:...`).
//!
//! Security design:
//! - Key derivation: PBKDF2-HMAC-SHA256 (200,000 iterations, 16-byte CSPRNG salt).
//! - Authenticated encryption: ChaCha20-Poly1305 (12-byte CSPRNG nonce) with the full
//!   39-byte binary header bound as Additional Authenticated Data (AAD), preventing
//!   downgrade or parameter tampering.
//! - Room secrets are decrypted in-memory only when sealing into the passphrase-protected
//!   payload and re-encrypted with the destination device's local `secret.key` on import.
//! - OS-specific settings (Windows auto-start, tray behavior) are deliberately excluded
//!   from portable backups so migrating across Windows / Android / Linux / Docker never
//!   corrupts host boot state.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::crypto::{hmac_sha256, zeroize_bytes};
use crate::models::{NetworkMode, PortForwardRule, RelayNode, RoomProfile, UserSettings};

pub const BACKUP_PREFIX: &str = "LLBAK1:";
const BACKUP_MAGIC: &[u8; 6] = b"LANLKB";
const BACKUP_VERSION: u8 = 1;
const DEFAULT_PBKDF2_ITERS: u32 = 200_000;
const MIN_PBKDF2_ITERS: u32 = 100_000;
const MAX_PBKDF2_ITERS: u32 = 600_000;
const HEADER_LEN: usize = 6 + 1 + 4 + 16 + 12; // 39 bytes
pub const MAX_BACKUP_BLOB_CHARS: usize = 220_000;
pub const MIN_PASSPHRASE_CHARS: usize = 6;
pub const MAX_PASSPHRASE_CHARS: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableBackupSettings {
    pub nickname: String,
    pub preferred_mode: NetworkMode,
    pub enable_kcp: bool,
    pub theme_mode: String,
    pub seed_color_hex: String,
    pub language: String,
    #[serde(default)]
    pub relay_feed_url: String,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f64,
    #[serde(default)]
    pub pro_mode: bool,
    #[serde(default)]
    pub enable_quic_proxy: bool,
    #[serde(default)]
    pub latency_first: bool,
    #[serde(default)]
    pub use_smoltcp: bool,
    #[serde(default)]
    pub listen_port: Option<u16>,
    #[serde(default)]
    pub mtu: Option<u16>,
}

fn default_ui_scale() -> f64 {
    1.0
}

impl From<&UserSettings> for PortableBackupSettings {
    fn from(s: &UserSettings) -> Self {
        Self {
            nickname: s.nickname.clone(),
            preferred_mode: s.preferred_mode,
            enable_kcp: s.enable_kcp,
            theme_mode: s.theme_mode.clone(),
            seed_color_hex: s.seed_color_hex.clone(),
            language: s.language.clone(),
            relay_feed_url: s.relay_feed_url.clone(),
            ui_scale: s.ui_scale,
            pro_mode: s.pro_mode,
            enable_quic_proxy: s.enable_quic_proxy,
            latency_first: s.latency_first,
            use_smoltcp: s.use_smoltcp,
            listen_port: s.listen_port,
            mtu: s.mtu,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupPayloadV1 {
    pub version: u8,
    pub exported_at: String,
    pub source_app_version: String,
    #[serde(default)]
    pub rooms: Vec<RoomProfile>,
    #[serde(default)]
    pub custom_relays: Vec<RelayNode>,
    #[serde(default)]
    pub port_forwards: Vec<PortForwardRule>,
    pub settings: PortableBackupSettings,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExportBackupRequest {
    pub passphrase: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportBackupResponse {
    pub format: String,
    pub filename: String,
    pub blob: String,
    pub rooms_count: usize,
    pub custom_relays_count: usize,
    pub port_forwards_count: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportBackupRequest {
    pub passphrase: String,
    pub blob: String,
    /// `"merge"` (default: keep existing rooms & deduplicate) or `"replace"` (overwrite rooms/custom relays/rules).
    #[serde(default = "default_import_mode")]
    pub mode: String,
    /// Whether to apply portable preferences (nickname/theme/Pro mode/transport) during `"merge"`.
    /// Always applied during `"replace"`.
    #[serde(default)]
    pub apply_settings: bool,
}

fn default_import_mode() -> String {
    "merge".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportBackupResponse {
    pub mode: String,
    pub imported_rooms: usize,
    pub skipped_rooms: usize,
    pub imported_relays: usize,
    pub imported_forwards: usize,
    pub settings_applied: bool,
}

pub fn validate_passphrase(passphrase: &str) -> Result<(), String> {
    let trimmed_len = passphrase.trim().chars().count();
    if trimmed_len < MIN_PASSPHRASE_CHARS {
        return Err(format!("备份口令至少需要 {MIN_PASSPHRASE_CHARS} 位非空字符"));
    }
    if passphrase.chars().count() > MAX_PASSPHRASE_CHARS {
        return Err(format!("备份口令长度不能超过 {MAX_PASSPHRASE_CHARS} 位"));
    }
    Ok(())
}

/// RFC 2898 PBKDF2-HMAC-SHA256 deriving a 32-byte key.
pub fn pbkdf2_hmac_sha256_32(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    assert!(iterations >= 1, "PBKDF2 iterations must be >= 1");
    // Pre-compute HMAC inner/outer padded key blocks once to keep 200k iterations fast (~40ms release).
    const BLOCK_SIZE: usize = 64;
    let mut k_block = [0u8; BLOCK_SIZE];
    if password.len() > BLOCK_SIZE {
        let digest = Sha256::digest(password);
        k_block[..32].copy_from_slice(&digest);
    } else {
        k_block[..password.len()].copy_from_slice(password);
    }
    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }
    let mut inner_base = Sha256::new();
    inner_base.update(ipad);
    let mut outer_base = Sha256::new();
    outer_base.update(opad);

    // Block index 1 (big-endian u32 = 1) yields 32 bytes directly.
    let mut init_data = Vec::with_capacity(salt.len() + 4);
    init_data.extend_from_slice(salt);
    init_data.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &init_data);
    let mut dk = u;

    for _ in 1..iterations {
        let mut inner = inner_base.clone();
        inner.update(u);
        let ih = inner.finalize();

        let mut outer = outer_base.clone();
        outer.update(ih);
        let oh = outer.finalize();
        u.copy_from_slice(&oh);
        for (dst, src) in dk.iter_mut().zip(u.iter()) {
            *dst ^= *src;
        }
    }

    // `dk` is the return value and must stay intact; only wipe intermediate key material.
    zeroize_bytes(&mut u);
    zeroize_bytes(&mut k_block);
    zeroize_bytes(&mut ipad);
    zeroize_bytes(&mut opad);
    dk
}

/// Seal a `BackupPayloadV1` into a portable `LLBAK1:...` encrypted string.
pub fn seal_backup(payload: &BackupPayloadV1, passphrase: &str) -> Result<String, String> {
    seal_backup_with_iters(payload, passphrase, DEFAULT_PBKDF2_ITERS)
}

fn seal_backup_with_iters(
    payload: &BackupPayloadV1,
    passphrase: &str,
    iterations: u32,
) -> Result<String, String> {
    validate_passphrase(passphrase)?;
    if !(MIN_PBKDF2_ITERS..=MAX_PBKDF2_ITERS).contains(&iterations) {
        return Err(format!(
            "备份加密迭代次数必须在 {MIN_PBKDF2_ITERS}..={MAX_PBKDF2_ITERS} 范围内"
        ));
    }
    let mut plaintext = serde_json::to_vec(payload).map_err(|e| format!("序列化备份数据失败: {e}"))?;
    if plaintext.len() > 150_000 {
        zeroize_bytes(&mut plaintext);
        return Err("备份数据过大，请减少房间或规则数量后重试".into());
    }

    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    let mut rng = rand::thread_rng();
    rng.fill_bytes(&mut salt);
    rng.fill_bytes(&mut nonce_bytes);

    let mut header = [0u8; HEADER_LEN];
    header[0..6].copy_from_slice(BACKUP_MAGIC);
    header[6] = BACKUP_VERSION;
    header[7..11].copy_from_slice(&iterations.to_be_bytes());
    header[11..27].copy_from_slice(&salt);
    header[27..39].copy_from_slice(&nonce_bytes);

    let mut derived_key = pbkdf2_hmac_sha256_32(passphrase.as_bytes(), &salt, iterations);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&derived_key));
    let encrypted = cipher.encrypt(
        Nonce::from_slice(&nonce_bytes),
        Payload {
            msg: &plaintext,
            aad: &header,
        },
    );
    zeroize_bytes(&mut derived_key);
    zeroize_bytes(&mut plaintext);
    let ciphertext = encrypted.map_err(|e| format!("加密备份失败: {e}"))?;

    let mut combined = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    combined.extend_from_slice(&header);
    combined.extend_from_slice(&ciphertext);
    Ok(format!("{BACKUP_PREFIX}{}", URL_SAFE_NO_PAD.encode(combined)))
}

/// Open and authenticate an `LLBAK1:...` encrypted backup string.
pub fn open_backup(blob: &str, passphrase: &str) -> Result<BackupPayloadV1, String> {
    validate_passphrase(passphrase)?;
    if blob.len() > MAX_BACKUP_BLOB_CHARS * 2 {
        return Err("备份数据体积超出安全上限，已拒绝导入".into());
    }
    // Skip only full-line `#` comments and blank lines, require an exact prefix match,
    // and strip whitespace solely from the base64 payload (never inside `BACKUP_PREFIX`).
    let body: String = blob
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    if body.is_empty() {
        return Err("请先粘贴备份密文或选择 .llbak 备份文件".into());
    }
    let b64_raw = body
        .strip_prefix(BACKUP_PREFIX)
        .ok_or_else(|| "备份格式不受支持，请确认内容完整".to_string())?;
    let b64: String = b64_raw.chars().filter(|c| !c.is_whitespace()).collect();
    if b64.is_empty() {
        return Err("请先粘贴备份密文或选择 .llbak 备份文件".into());
    }
    if b64.len() > MAX_BACKUP_BLOB_CHARS {
        return Err("备份数据体积超出安全上限，已拒绝导入".into());
    }
    let combined = URL_SAFE_NO_PAD
        .decode(&b64)
        .map_err(|_| "备份内容编码损坏，请确认已完整复制全部字符".to_string())?;
    if combined.len() <= HEADER_LEN + 16 {
        return Err("备份数据长度不完整或已截断".into());
    }
    let (header, ciphertext) = combined.split_at(HEADER_LEN);
    if &header[0..6] != BACKUP_MAGIC {
        return Err("不是有效的 LanLink 加密备份文件".into());
    }
    let version = header[6];
    if version != BACKUP_VERSION {
        return Err(format!("不支持的备份版本 v{version}，请先升级 LanLink"));
    }
    let iterations = u32::from_be_bytes([header[7], header[8], header[9], header[10]]);
    if !(MIN_PBKDF2_ITERS..=MAX_PBKDF2_ITERS).contains(&iterations) {
        return Err("备份加密参数异常，已拒绝解密".into());
    }
    let salt = &header[11..27];
    let nonce_bytes = &header[27..39];

    let mut derived_key = pbkdf2_hmac_sha256_32(passphrase.as_bytes(), salt, iterations);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&derived_key));
    let decrypted = cipher.decrypt(
        Nonce::from_slice(nonce_bytes),
        Payload {
            msg: ciphertext,
            aad: header,
        },
    );
    zeroize_bytes(&mut derived_key);
    let mut plaintext =
        decrypted.map_err(|_| "口令错误或备份内容已被篡改，无法解密".to_string())?;

    let parsed = serde_json::from_slice::<BackupPayloadV1>(&plaintext);
    zeroize_bytes(&mut plaintext);
    let payload: BackupPayloadV1 =
        parsed.map_err(|_| "备份内容损坏或版本不兼容，无法导入".to_string())?;
    if payload.version != BACKUP_VERSION {
        return Err(format!("备份版本 v{} 不受支持，请先升级 LanLink", payload.version));
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pbkdf2_hmac_sha256_rfc_vector() {
        // Test vector from draft-josefsson-scrypt / RFC 7914 / OpenSSL PBKDF2-HMAC-SHA256:
        // password = "password", salt = "salt", c = 2, dkLen = 32
        let dk = pbkdf2_hmac_sha256_32(b"password", b"salt", 2);
        assert_eq!(
            hex::encode(dk),
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
        );
    }

    #[test]
    fn test_backup_seal_open_roundtrip_and_tamper_rejection() {
        let payload = BackupPayloadV1 {
            version: 1,
            exported_at: "2026-12-08T00:00:00Z".into(),
            source_app_version: "0.9.1".into(),
            rooms: Vec::new(),
            custom_relays: Vec::new(),
            port_forwards: Vec::new(),
            settings: PortableBackupSettings::from(&UserSettings::default()),
        };

        // Use min allowed iterations in test so unit tests stay snappy in debug builds.
        let blob = seal_backup_with_iters(&payload, "my-secret-pass", MIN_PBKDF2_ITERS).unwrap();
        assert!(blob.starts_with(BACKUP_PREFIX));

        // Whitespace/comment wrapped file form should decode seamlessly.
        let wrapped = format!("# LanLink Encrypted Backup\n{}\n  {}  \n", &blob[..24], &blob[24..]);
        let opened = open_backup(&wrapped, "my-secret-pass").unwrap();
        assert_eq!(opened.version, 1);
        assert_eq!(opened.source_app_version, "0.9.1");

        // Wrong passphrase must fail authentication.
        assert!(open_backup(&blob, "wrong-password").is_err());

        // Tampering with ciphertext or header must fail AEAD authentication.
        let mut raw = URL_SAFE_NO_PAD
            .decode(blob.strip_prefix(BACKUP_PREFIX).unwrap())
            .unwrap();
        raw[10] ^= 0x01; // flip bit in header (AAD)
        let tampered_header = format!("{BACKUP_PREFIX}{}", URL_SAFE_NO_PAD.encode(&raw));
        assert!(open_backup(&tampered_header, "my-secret-pass").is_err());

        // Short passphrase rejected.
        assert!(seal_backup_with_iters(&payload, "12345", MIN_PBKDF2_ITERS).is_err());
    }
}
