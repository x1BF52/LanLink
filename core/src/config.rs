use std::fs;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::models::{InvitePayload, PortForwardRule, RelayNode, UserSettings};

pub const INVITE_PREFIX: &str = "lanlink://v1/";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Encryption error: {0}")]
    Crypto(String),
    #[error("Invalid invite code: {0}")]
    InvalidInvite(String),
    #[error("Invalid relay URI: {0}")]
    InvalidRelayUri(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedConfig {
    pub settings: UserSettings,
    pub relays: Vec<RelayNode>,
    pub port_forwards: Vec<PortForwardRule>,
    /// Encrypted room secret cache (never written in plaintext).
    #[serde(default)]
    pub encrypted_last_room_secret: Option<String>,
}

/// Manages encrypted local persistence and safe invite links.
pub struct ConfigStore {
    data_dir: PathBuf,
    config_path: PathBuf,
    key_path: PathBuf,
}

impl ConfigStore {
    pub fn new(data_dir: PathBuf) -> Result<Self, ConfigError> {
        fs::create_dir_all(&data_dir)?;
        let config_path = data_dir.join("config.json");
        let key_path = data_dir.join(".secret.key");
        let store = Self {
            data_dir,
            config_path,
            key_path,
        };
        store.ensure_key()?;
        Ok(store)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn ensure_key(&self) -> Result<[u8; 32], ConfigError> {
        if self.key_path.exists() {
            let raw = fs::read(&self.key_path)?;
            if raw.len() == 32 {
                let mut key = [0u8; 32];
                key.copy_from_slice(&raw);
                return Ok(key);
            }
        }
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        fs::write(&self.key_path, key)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.key_path, fs::Permissions::from_mode(0o600));
        }
        Ok(key)
    }

    pub fn encrypt_secret(&self, plaintext: &str) -> Result<String, ConfigError> {
        let key_bytes = self.ensure_key()?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key_bytes));
        let mut nonce_bytes = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_bytes())
            .map_err(|e| ConfigError::Crypto(e.to_string()))?;

        let mut combined = Vec::with_capacity(12 + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);
        Ok(format!("enc:v1:{}", URL_SAFE_NO_PAD.encode(combined)))
    }

    #[allow(dead_code)]
    pub fn decrypt_secret(&self, encoded: &str) -> Result<String, ConfigError> {
        let b64 = encoded
            .strip_prefix("enc:v1:")
            .ok_or_else(|| ConfigError::Crypto("unsupported ciphertext prefix".into()))?;
        let combined = URL_SAFE_NO_PAD
            .decode(b64)
            .map_err(|e| ConfigError::Crypto(e.to_string()))?;
        if combined.len() <= 12 {
            return Err(ConfigError::Crypto("ciphertext too short".into()));
        }
        let (nonce_bytes, ciphertext) = combined.split_at(12);
        let key_bytes = self.ensure_key()?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key_bytes));
        let plaintext = cipher
            .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
            .map_err(|e| ConfigError::Crypto(e.to_string()))?;
        String::from_utf8(plaintext).map_err(|e| ConfigError::Crypto(e.to_string()))
    }

    pub fn load(&self) -> Result<PersistedConfig, ConfigError> {
        if !self.config_path.exists() {
            return Ok(PersistedConfig::default());
        }
        let raw = fs::read_to_string(&self.config_path)?;
        let cfg: PersistedConfig = serde_json::from_str(&raw)?;
        Ok(cfg)
    }

    pub fn save(&self, cfg: &PersistedConfig) -> Result<(), ConfigError> {
        let json = serde_json::to_string_pretty(cfg)?;
        let tmp_path = self.config_path.with_extension("json.tmp");
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, &self.config_path)?;
        Ok(())
    }
}

/// Normalize and validate an EasyTier peer URI.
/// Accepts inputs like `my.vps.com:11010`, `tcp://my.vps.com:11010`, `udp://[2001:db8::1]:11010`.
pub fn normalize_easytier_uri(raw: &str) -> Result<String, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ConfigError::InvalidRelayUri("地址不能为空".into()));
    }

    let (scheme, host_port) = if let Some((s, rest)) = trimmed.split_once("://") {
        let scheme_lower = s.to_ascii_lowercase();
        if !matches!(
            scheme_lower.as_str(),
            "tcp" | "udp" | "wg" | "ws" | "wss" | "quic"
        ) {
            return Err(ConfigError::InvalidRelayUri(format!(
                "不支持的协议 `{scheme_lower}`（请使用 tcp:// / udp:// / wss:// / wg://）"
            )));
        }
        (scheme_lower, rest.trim())
    } else {
        ("tcp".to_string(), trimmed)
    };

    if host_port.is_empty() || host_port.contains(char::is_whitespace) {
        return Err(ConfigError::InvalidRelayUri(
            "主机地址包含非法空白字符".into(),
        ));
    }

    // Bare IPv6 address without brackets (e.g. "2001:db8::1")
    if host_port.parse::<std::net::Ipv6Addr>().is_ok() {
        return Ok(format!("{scheme}://[{host_port}]:11010"));
    }

    // Ensure a port is attached (default EasyTier port is 11010)
    let has_port = if host_port.starts_with('[') {
        host_port.contains("]:")
    } else {
        host_port
            .rsplit_once(':')
            .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
    };

    let normalized = if has_port {
        format!("{scheme}://{host_port}")
    } else {
        format!("{scheme}://{host_port}:11010")
    };

    Ok(normalized)
}

/// Encode an InvitePayload into a compact `lanlink://v1/...` string.
pub fn encode_invite(payload: &InvitePayload) -> Result<String, ConfigError> {
    let json = serde_json::to_vec(payload)?;
    Ok(format!("{INVITE_PREFIX}{}", URL_SAFE_NO_PAD.encode(json)))
}

/// Parse a `lanlink://v1/...` invite code.
pub fn decode_invite(raw: &str) -> Result<InvitePayload, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.starts_with("c6vps://") || trimmed.starts_with("c6p2://") {
        return Err(ConfigError::InvalidInvite(
            "这是旧版文明6助手的邀请码，请使用新版 LanLink 生成的 `lanlink://v1/...` 邀请码".into(),
        ));
    }

    let b64 = trimmed
        .strip_prefix(INVITE_PREFIX)
        .ok_or_else(|| ConfigError::InvalidInvite("邀请码必须以 `lanlink://v1/` 开头".into()))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(b64)
        .map_err(|e| ConfigError::InvalidInvite(format!("Base64 解码失败: {e}")))?;
    let payload: InvitePayload = serde_json::from_slice(&bytes)
        .map_err(|e| ConfigError::InvalidInvite(format!("JSON 解析失败: {e}")))?;
    if payload.room_name.trim().is_empty() {
        return Err(ConfigError::InvalidInvite("邀请码缺少房间名称".into()));
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NetworkMode;

    #[test]
    fn test_uri_normalization() {
        assert_eq!(
            normalize_easytier_uri("1.2.3.4").unwrap(),
            "tcp://1.2.3.4:11010"
        );
        assert_eq!(
            normalize_easytier_uri("udp://vps.example.com:11010").unwrap(),
            "udp://vps.example.com:11010"
        );
        assert_eq!(
            normalize_easytier_uri("2001:db8::1").unwrap(),
            "tcp://[2001:db8::1]:11010"
        );
        assert!(normalize_easytier_uri("http://bad.com").is_err());
    }

    #[test]
    fn test_secret_encryption_roundtrip() {
        let dir = std::env::temp_dir().join(format!("lanlink_test_{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::new(dir.clone()).unwrap();
        let enc = store.encrypt_secret("super-secret-room-key").unwrap();
        assert!(enc.starts_with("enc:v1:"));
        assert!(!enc.contains("super-secret"));
        let dec = store.decrypt_secret(&enc).unwrap();
        assert_eq!(dec, "super-secret-room-key");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_invite_roundtrip_and_legacy_rejection() {
        let payload = InvitePayload {
            version: 1,
            room_name: "weekend-lan".into(),
            room_secret: Some("pass123".into()),
            peer_uris: vec!["tcp://1.2.3.4:11010".into()],
            recommended_mode: NetworkMode::Tun,
            host_virtual_ip: "10.144.144.1".into(),
            civ6_addon_suggested: true,
        };
        let code = encode_invite(&payload).unwrap();
        let decoded = decode_invite(&code).unwrap();
        assert_eq!(decoded.room_name, "weekend-lan");
        assert_eq!(decoded.room_secret.as_deref(), Some("pass123"));
        assert!(decoded.civ6_addon_suggested);

        assert!(decode_invite("c6vps://legacy").is_err());
    }
}
