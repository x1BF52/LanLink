use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use chrono::Utc;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::models::{
    InvitePayload, InvitePortForward, NetworkMode, PortForwardRule, PortProtocol, RelayNode,
    RoomProfile, RoomRole, StoredRoomProfile, UserSettings,
};

pub const INVITE_PREFIX: &str = "lanlink://v1/";
pub const DYNAMIC_PUBLIC_NODE_ENDPOINT: &str =
    "https://raw.githubusercontent.com/x1BF52/LanLink/main/relays.json";
/// Parallel domestic mirrors + direct GitHub raw URLs for auto-syncing `relays.json`.
/// Avoids jsDelivr `@main` CDN endpoints whose 12h `s-maxage=43200` cache serves stale node lists.
pub const GITHUB_PUBLIC_RELAYS_URLS: &[&str] = &[
    "https://gh-proxy.org/https://raw.githubusercontent.com/x1BF52/LanLink/main/relays.json",
    "https://hk.gh-proxy.com/https://raw.githubusercontent.com/x1BF52/LanLink/main/relays.json",
    "https://gh-proxy.com/https://raw.githubusercontent.com/x1BF52/LanLink/main/relays.json",
    "https://cdn.gh-proxy.org/https://raw.githubusercontent.com/x1BF52/LanLink/main/relays.json",
    "https://raw.githubusercontent.com/x1BF52/LanLink/main/relays.json",
];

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
    #[serde(default)]
    pub relays: Vec<RelayNode>,
    #[serde(default)]
    pub rooms: Vec<StoredRoomProfile>,
    #[serde(default)]
    pub active_room_id: Option<String>,
    #[serde(default)]
    pub port_forwards: Vec<PortForwardRule>,
    /// True once legacy unscoped port forwards (`room_id == None`) have been migrated once.
    #[serde(default)]
    pub port_forwards_migrated: bool,
    /// True once legacy v0.9.x transport defaults (`enable_kcp=true, latency_first=false`) have been migrated once.
    #[serde(default)]
    pub transport_defaults_v2_migrated: bool,
    /// Per-machine random salt to prevent client virtual IP collisions across identical nicknames.
    #[serde(default)]
    pub machine_salt: String,
}

/// Verified community public EasyTier relay nodes (curated for regional & cross-ISP coverage).
pub fn default_verified_public_relays() -> Vec<RelayNode> {
    let now = Utc::now();
    vec![
        RelayNode {
            id: "pub-fuis".into(),
            name: "华东 · 上海阿里云 BGP (Fuis)".into(),
            uri: "tcp://et1.fuis.top:11010".into(),
            notes: "上海阿里云 BGP 三网直连，全国低延迟主力".into(),
            is_public: true,
            is_builtin: true,
            enabled: true,
            last_rtt_ms: None,
            reachable: None,
            created_at: now,
        },
        RelayNode {
            id: "pub-weiai".into(),
            name: "华东 · 杭州多线公益 (Weiai)".into(),
            uri: "tcp://easytier.weiai.org.cn:11010".into(),
            notes: "长期维护老牌公益域名节点，三网稳定".into(),
            is_public: true,
            is_builtin: true,
            enabled: true,
            last_rtt_ms: None,
            reachable: None,
            created_at: now,
        },
        RelayNode {
            id: "pub-murphy".into(),
            name: "华南 · 广州低延迟 (Murphy)".into(),
            uri: "tcp://183.230.36.171:11010".into(),
            notes: "华南主力节点，移动与港澳线路友好".into(),
            is_public: true,
            is_builtin: true,
            enabled: true,
            last_rtt_ms: None,
            reachable: None,
            created_at: now,
        },
        RelayNode {
            id: "pub-boi".into(),
            name: "华北 · 北京阿里云 BGP (Boi)".into(),
            uri: "tcp://boi.de5.net:11010".into(),
            notes: "北京阿里云 BGP，华北/东北低延迟主力".into(),
            is_public: true,
            is_builtin: true,
            enabled: true,
            last_rtt_ms: None,
            reachable: None,
            created_at: now,
        },
        RelayNode {
            id: "pub-hk-antbox".into(),
            name: "亚太 · 香港直连精品 (Antbox)".into(),
            uri: "tcp://et.117657.xyz:11010".into(),
            notes: "香港 CTGNet/NTT/PCCW 直连优化，大陆与日新港台全亚太低延迟".into(),
            is_public: true,
            is_builtin: true,
            enabled: true,
            last_rtt_ms: None,
            reachable: None,
            created_at: now,
        },
        RelayNode {
            id: "pub-225284".into(),
            name: "海外 · 美西跨区备用 (225284)".into(),
            uri: "tcp://225284.xyz:11010".into(),
            notes: "美国西部高速节点，北美/海外跨区联机兜底".into(),
            is_public: true,
            is_builtin: true,
            enabled: true,
            last_rtt_ms: None,
            reachable: None,
            created_at: now,
        },
    ]
}

/// Unambiguous Base31 alphabet (omits `0/1/i/l/o` for easy human reading & sharing).
const SAFE_ROOM_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

fn random_safe_token(len: usize) -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    (0..len)
        .map(|_| {
            let idx = rng.gen_range(0..SAFE_ROOM_ALPHABET.len());
            SAFE_ROOM_ALPHABET[idx] as char
        })
        .collect()
}

/// Generate a compact, high-entropy random room name & secret for instant 1-click hosting.
/// - `room_name`: `lan-<6 base31 chars>` (10 chars total, ~887 million combinations — compact on room cards)
/// - `room_secret`: `xxxx-xxxx-xxxx` (12 base31 chars, ~7.8e17 combinations)
pub fn generate_random_room_credentials() -> (String, String) {
    let room = format!("lan-{}", random_safe_token(6));
    let secret = format!(
        "{}-{}-{}",
        random_safe_token(4),
        random_safe_token(4),
        random_safe_token(4)
    );
    (room, secret)
}

/// Manages encrypted local persistence and safe invite links.
pub struct ConfigStore {
    data_dir: PathBuf,
    config_path: PathBuf,
    key_path: PathBuf,
    key_cache: Mutex<Option<[u8; 32]>>,
    write_lock: Mutex<()>,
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
            key_cache: Mutex::new(None),
            write_lock: Mutex::new(()),
        };
        store.ensure_key()?;
        Ok(store)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn ensure_key(&self) -> Result<[u8; 32], ConfigError> {
        let mut cache = self
            .key_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cached) = *cache {
            return Ok(cached);
        }

        let key_meta = match fs::symlink_metadata(&self.key_path) {
            Ok(meta) => Some(meta),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(ConfigError::Io(e)),
        };
        if let Some(meta) = key_meta {
            if meta.file_type().is_symlink() {
                return Err(ConfigError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "refusing to read .secret.key symlink",
                )));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o077 != 0 {
                    if let Err(e) =
                        fs::set_permissions(&self.key_path, fs::Permissions::from_mode(0o600))
                    {
                        tracing::warn!("failed to set 0600 permissions on .secret.key: {e}");
                    }
                }
            }
            // Retry briefly in case a peer process just created `.secret.key` and is still flushing 32 bytes.
            let mut raw = fs::read(&self.key_path)?;
            if raw.len() != 32 {
                for _ in 0..10 {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                    if let Ok(retry_raw) = fs::read(&self.key_path) {
                        raw = retry_raw;
                        if raw.len() == 32 {
                            break;
                        }
                    }
                }
            }
            if raw.len() == 32 {
                let mut key = [0u8; 32];
                key.copy_from_slice(&raw);
                *cache = Some(key);
                return Ok(key);
            }
            // Move verified corrupt key file aside so subsequent `create_new` remains race-safe
            // and two concurrent processes can never overwrite each other's newly generated key.
            let suffix = &uuid::Uuid::new_v4().simple().to_string()[..8];
            let backup = self.data_dir.join(format!(
                ".secret.key.corrupt.{}-{suffix}",
                Utc::now().timestamp()
            ));
            match fs::rename(&self.key_path, &backup) {
                Ok(_) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if let Err(e) = fs::set_permissions(&backup, fs::Permissions::from_mode(0o600))
                        {
                            tracing::warn!("failed to set 0600 on corrupt key backup: {e}");
                        }
                    }
                    tracing::error!(
                        "密钥文件 `.secret.key` 长度异常 ({} 字节)，已移至 {} 并重新生成",
                        raw.len(),
                        backup.display()
                    );
                }
                Err(re) => {
                    if let Err(ce) = fs::copy(&self.key_path, &backup) {
                        return Err(ConfigError::Io(std::io::Error::new(
                            ce.kind(),
                            format!(
                                "密钥文件 `.secret.key` 长度异常 ({} 字节) 且备份失败 ({re} / {ce})，已拒绝覆盖原密钥",
                                raw.len()
                            ),
                        )));
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if let Err(e) = fs::set_permissions(&backup, fs::Permissions::from_mode(0o600))
                        {
                            tracing::warn!("failed to set 0600 on corrupt key backup: {e}");
                        }
                    }
                    fs::remove_file(&self.key_path)?;
                    tracing::error!(
                        "密钥文件 `.secret.key` 长度异常 ({} 字节)，已复制备份至 {} 后重新生成",
                        raw.len(),
                        backup.display()
                    );
                }
            }
        }

        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        // Always use atomic `create_new` on `key_path` (even after moving aside a corrupt file)
        // so two simultaneous processes can NEVER overwrite each other's newly generated key.
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&self.key_path) {
            Ok(mut f) => {
                f.write_all(&key)?;
                let _ = f.sync_all();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(e) =
                        fs::set_permissions(&self.key_path, fs::Permissions::from_mode(0o600))
                    {
                        tracing::warn!("failed to set 0600 on new .secret.key: {e}");
                    }
                }
                *cache = Some(key);
                Ok(key)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                for _ in 0..12 {
                    if let Ok(raw) = fs::read(&self.key_path) {
                        if raw.len() == 32 {
                            let mut existing = [0u8; 32];
                            existing.copy_from_slice(&raw);
                            *cache = Some(existing);
                            return Ok(existing);
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
                Err(ConfigError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "密钥文件 `.secret.key` 已存在但无法读取有效的 32 字节密钥",
                )))
            }
            Err(e) => Err(e.into()),
        }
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

    pub fn decrypt_secret(&self, encoded: &str) -> Result<String, ConfigError> {
        let b64 = encoded
            .strip_prefix("enc:v1:")
            .ok_or_else(|| ConfigError::Crypto("unsupported ciphertext prefix".into()))?;
        let combined = URL_SAFE_NO_PAD
            .decode(b64)
            .map_err(|e| ConfigError::Crypto(e.to_string()))?;
        if combined.len() < 28 {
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

    #[cfg(test)]
    pub fn load(&self) -> Result<PersistedConfig, ConfigError> {
        self.load_with_warning().map(|(cfg, _)| cfg)
    }

    /// Load configuration safely: if `config.json` is corrupted, backs it up instead of silently
    /// wiping user data, and returns an optional warning message for the UI/log.
    pub fn load_with_warning(&self) -> Result<(PersistedConfig, Option<String>), ConfigError> {
        let mut warning: Option<String> = None;
        let mut is_fresh_config = false;
        let mut cfg = match fs::read_to_string(&self.config_path) {
            Ok(raw) => match serde_json::from_str::<PersistedConfig>(&raw) {
                Ok(parsed) => parsed,
                Err(err) => {
                    is_fresh_config = true;
                    let suffix = &uuid::Uuid::new_v4().simple().to_string()[..8];
                    let backup = self.data_dir.join(format!(
                        "config.json.corrupt.{}-{suffix}",
                        Utc::now().timestamp()
                    ));
                    // Refuse to overwrite/reset a corrupted config unless the original file is safely backed up.
                    let meta = fs::symlink_metadata(&self.config_path)?;
                    if meta.file_type().is_symlink() {
                        return Err(ConfigError::Io(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "refusing to back up corrupted config.json symlink",
                        )));
                    }
                    fs::copy(&self.config_path, &backup).map_err(|be| {
                        ConfigError::Io(std::io::Error::new(
                            be.kind(),
                            format!(
                                "本地配置文件损坏 ({err}) 且备份原文件失败 ({be})，已中止重置以防数据丢失"
                            ),
                        ))
                    })?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if let Err(e) =
                            fs::set_permissions(&backup, fs::Permissions::from_mode(0o600))
                        {
                            tracing::warn!("failed to set 0600 on corrupt config backup: {e}");
                        }
                    }
                    warning = Some(format!(
                        "本地配置文件损坏 ({err})，已备份至 {}，已重置为默认配置",
                        backup.display()
                    ));
                    PersistedConfig::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                is_fresh_config = true;
                PersistedConfig::default()
            }
            // Never reset/clobber an existing config on transient I/O errors (file lock, permission denied, disk error).
            Err(e) => {
                return Err(ConfigError::Io(std::io::Error::new(
                    e.kind(),
                    format!("读取本地配置文件失败（未覆盖原文件）: {e}"),
                )));
            }
        };

        let mut dirty = false;

        if cfg.machine_salt.trim().is_empty() {
            let mut salt = [0u8; 8];
            rand::thread_rng().fill_bytes(&mut salt);
            cfg.machine_salt = hex::encode(salt);
            dirty = true;
        }

        // Pre-seed verified public EasyTier nodes on first launch so beginners can connect immediately.
        if cfg.relays.is_empty() {
            cfg.relays = default_verified_public_relays();
            dirty = true;
        }

        // Pre-seed a ready-to-use default room ONLY on first launch / corrupted-config reset.
        // Once the user intentionally deletes all rooms, keep `rooms: []` across restarts.
        if is_fresh_config && cfg.rooms.is_empty() {
            let (room_name, secret) = generate_random_room_credentials();
            let enc = self.encrypt_secret(&secret)?;
            let id = uuid::Uuid::new_v4().to_string();
            cfg.rooms.push(StoredRoomProfile {
                id: id.clone(),
                label: "默认联机房间".into(),
                role: RoomRole::Host,
                mode: NetworkMode::Tun,
                room_name,
                encrypted_secret: enc,
                peer_uris: Vec::new(),
                use_public_relays: true,
                civ6_addon: false,
                broadcast_relay: false,
                broadcast_ports: Vec::new(),
                game_presets: Vec::new(),
                host_virtual_ip: None,
                local_virtual_ip: None,
                proxy_networks: Vec::new(),
                accept_routes: Vec::new(),
                allow_wol_relay: false,
                wol_whitelist_only: false,
                wol_devices: Vec::new(),
                updated_at: Utc::now(),
            });
            cfg.active_room_id = Some(id);
            dirty = true;
        }

        if !cfg.rooms.is_empty()
            && cfg
                .rooms
                .iter()
                .all(|r| Some(&r.id) != cfg.active_room_id.as_ref())
        {
            cfg.active_room_id = Some(cfg.rooms[0].id.clone());
            dirty = true;
        }

        // True one-time migration: bind legacy unscoped port forwards (`room_id == None`)
        // to the active saved room so every room has isolated port forwarding rules.
        if !cfg.port_forwards_migrated {
            if let Some(ref active_rid) = cfg.active_room_id {
                for rule in &mut cfg.port_forwards {
                    if rule.room_id.is_none() {
                        rule.room_id = Some(active_rid.clone());
                    }
                }
            }
            if !cfg.port_forwards.iter().any(|rule| rule.room_id.is_none()) {
                cfg.port_forwards_migrated = true;
                dirty = true;
            }
        }

        // One-time v0.9.8 transport stability migration:
        // Legacy defaults (`enable_kcp=true, latency_first=false`) caused KCP-over-TCP jitter on
        // relayed connections and arbitrary OSPF tie-breaking across multiple equal-hop public relays.
        // Upgrade untouched legacy configs once while preserving explicit user customizations.
        if !cfg.transport_defaults_v2_migrated {
            if cfg.settings.enable_kcp
                && !cfg.settings.enable_quic_proxy
                && !cfg.settings.latency_first
            {
                cfg.settings.enable_kcp = false;
                cfg.settings.latency_first = true;
            }
            cfg.transport_defaults_v2_migrated = true;
            dirty = true;
        }

        if dirty {
            if let Err(e) = self.save(&cfg) {
                tracing::warn!("failed to persist initial config: {e}");
            }
        }

        Ok((cfg, warning))
    }

    pub fn decrypt_rooms(&self, stored: &[StoredRoomProfile]) -> Vec<RoomProfile> {
        stored
            .iter()
            .map(|r| RoomProfile {
                id: r.id.clone(),
                label: r.label.clone(),
                role: r.role,
                mode: r.mode,
                room_name: r.room_name.clone(),
                room_secret: match self.decrypt_secret(&r.encrypted_secret) {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::warn!("failed to decrypt room `{}` secret: {e}", r.room_name);
                        String::new()
                    }
                },
                peer_uris: r.peer_uris.clone(),
                use_public_relays: r.use_public_relays,
                civ6_addon: r.civ6_addon,
                broadcast_relay: r.broadcast_relay,
                broadcast_ports: r.broadcast_ports.clone(),
                game_presets: r.game_presets.clone(),
                host_virtual_ip: r.host_virtual_ip.clone(),
                local_virtual_ip: r.local_virtual_ip.clone(),
                proxy_networks: r.proxy_networks.clone(),
                accept_routes: r.accept_routes.clone(),
                allow_wol_relay: r.allow_wol_relay,
                wol_whitelist_only: r.wol_whitelist_only,
                wol_devices: r.wol_devices.clone(),
                updated_at: r.updated_at,
            })
            .collect()
    }

    /// Read-only integrity verification of `config.json` + `.secret.key` in `dir`.
    /// Never creates, migrates, or rewrites any files on disk.
    pub fn verify_dir_readonly(dir: &Path) -> Result<(), String> {
        let cfg_path = dir.join("config.json");
        let key_path = dir.join(".secret.key");
        let has_cfg = cfg_path.is_file();
        let has_key = key_path.is_file();
        if !has_cfg && !has_key {
            return Ok(());
        }
        if has_cfg != has_key {
            return Err("源数据目录缺少 config.json 或 .secret.key，文件不完整，已取消迁移".into());
        }
        let raw_key = fs::read(&key_path)
            .map_err(|e| format!("读取暂存 .secret.key 失败: {e}"))?;
        if raw_key.len() != 32 {
            return Err(format!(
                "暂存 .secret.key 长度无效（{} 字节，期望 32 字节），已取消迁移",
                raw_key.len()
            ));
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&raw_key);
        let raw_cfg = fs::read_to_string(&cfg_path)
            .map_err(|e| format!("读取暂存 config.json 失败: {e}"))?;
        let cfg: PersistedConfig = serde_json::from_str(&raw_cfg)
            .map_err(|e| format!("解析暂存 config.json 失败，已取消迁移: {e}"))?;
        let verifier = Self {
            data_dir: dir.to_path_buf(),
            config_path: cfg_path,
            key_path,
            key_cache: Mutex::new(Some(key)),
            write_lock: Mutex::new(()),
        };
        for room in &cfg.rooms {
            verifier
                .decrypt_secret(&room.encrypted_secret)
                .map_err(|e| {
                    format!(
                        "暂存配置与密钥不匹配（无法解密房间「{}」），已取消迁移: {e}",
                        room.label
                    )
                })?;
        }
        Ok(())
    }

    pub fn save(&self, cfg: &PersistedConfig) -> Result<(), ConfigError> {
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let json = serde_json::to_string_pretty(cfg)?;
        let tmp_path = self
            .data_dir
            .join(format!("config.{}.tmp", uuid::Uuid::new_v4()));
        let write_res: Result<(), std::io::Error> = (|| {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp_path)?;
            f.write_all(json.as_bytes())?;
            if let Err(e) = f.sync_all() {
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
                ) {
                    tracing::warn!("config.json sync_all not supported on filesystem: {e}");
                } else {
                    return Err(e);
                }
            }
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.into());
        }
        if let Err(e) = fs::rename(&tmp_path, &self.config_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.into());
        }
        #[cfg(unix)]
        {
            if let Err(e) = fs::File::open(&self.data_dir).and_then(|dir| dir.sync_all()) {
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
                ) {
                    tracing::warn!("failed to fsync data directory after config rename: {e}");
                }
            }
        }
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
            "tcp" | "udp" | "wg" | "ws" | "wss" | "quic" | "faketcp"
        ) {
            return Err(ConfigError::InvalidRelayUri(format!(
                "不支持的协议 `{scheme_lower}`（请使用 tcp:// / udp:// / wss:// / wg:// / quic:// / faketcp://）"
            )));
        }
        (scheme_lower, rest.trim())
    } else {
        ("tcp".to_string(), trimmed)
    };

    if host_port.is_empty()
        || host_port.contains(char::is_whitespace)
        || host_port.chars().any(char::is_control)
    {
        return Err(ConfigError::InvalidRelayUri(
            "主机地址包含非法空白或控制字符".into(),
        ));
    }

    // Split optional `/path` / query / fragment suffix before port validation
    let (authority, path_suffix) = match host_port.find(['/', '?', '#']) {
        Some(idx) => (&host_port[..idx], &host_port[idx..]),
        None => (host_port, ""),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err(ConfigError::InvalidRelayUri("主机地址无效".into()));
    }

    // Bare IPv6 address without brackets (e.g. "2001:db8::1") — default port depends on scheme.
    if authority.parse::<std::net::Ipv6Addr>().is_ok() {
        let default_port = match scheme.as_str() {
            "wss" => 443,
            "ws" => 80,
            _ => 11010,
        };
        return Ok(format!("{scheme}://[{authority}]:{default_port}{path_suffix}"));
    }

    if !authority.starts_with('[')
        && (authority.contains('[') || authority.contains(']') || authority.contains('\\'))
    {
        return Err(ConfigError::InvalidRelayUri(
            "主机地址包含非法字符".into(),
        ));
    }

    // Ensure a valid non-empty host and non-zero port are attached (default EasyTier port is 11010)
    let has_port = if authority.starts_with('[') {
        if let Some((bracket_host, p)) = authority.rsplit_once("]:") {
            let v6_inner = bracket_host.trim_start_matches('[');
            if v6_inner.is_empty() || v6_inner.parse::<std::net::Ipv6Addr>().is_err() {
                return Err(ConfigError::InvalidRelayUri(format!(
                    "IPv6 地址无效: `{bracket_host}]`"
                )));
            }
            let port = p.parse::<u16>().map_err(|_| {
                ConfigError::InvalidRelayUri(format!("IPv6 端口无效: `{p}`"))
            })?;
            if port == 0 {
                return Err(ConfigError::InvalidRelayUri("端口号不能为 0".into()));
            }
            true
        } else if authority.ends_with(']') {
            let v6_inner = &authority[1..authority.len() - 1];
            if v6_inner.is_empty() || v6_inner.parse::<std::net::Ipv6Addr>().is_err() {
                return Err(ConfigError::InvalidRelayUri(format!(
                    "IPv6 地址无效: `{authority}`"
                )));
            }
            false
        } else {
            return Err(ConfigError::InvalidRelayUri(format!(
                "IPv6 地址缺少右括号: `{authority}`"
            )));
        }
    } else if let Some((host_part, p)) = authority.rsplit_once(':') {
        if host_part.trim().is_empty() {
            return Err(ConfigError::InvalidRelayUri("主机名不能为空".into()));
        }
        if host_part.contains(':') || host_part.contains('\\') {
            return Err(ConfigError::InvalidRelayUri("主机名包含非法字符".into()));
        }
        if let Ok(port) = p.parse::<u16>() {
            if port == 0 {
                return Err(ConfigError::InvalidRelayUri("端口号不能为 0".into()));
            }
            true
        } else {
            return Err(ConfigError::InvalidRelayUri(format!("端口无效: `{p}`")));
        }
    } else {
        false
    };

    let normalized = if has_port {
        format!("{scheme}://{authority}{path_suffix}")
    } else {
        let default_port = match scheme.as_str() {
            "wss" => 443,
            "ws" => 80,
            _ => 11010,
        };
        format!("{scheme}://{authority}:{default_port}{path_suffix}")
    };

    Ok(normalized)
}

const INVITE_BIN_VERSION: u8 = 0x01;

const FLAG_MODE_NOTUN: u8 = 1 << 0;
const FLAG_HAS_SECRET: u8 = 1 << 1;
const FLAG_HAS_CUSTOM_VIP: u8 = 1 << 2;
const FLAG_BROADCAST_RELAY: u8 = 1 << 3;
const FLAG_CIV6_ADDON: u8 = 1 << 4;
const FLAG_HAS_LABEL: u8 = 1 << 5;
const FLAG_CUSTOM_RELAYS_ONLY: u8 = 1 << 6;
const FLAG_HAS_EXT: u8 = 1 << 7;

const EXT_HAS_PEERS: u8 = 1 << 0;
const EXT_HAS_PRESETS: u8 = 1 << 1;
const EXT_HAS_BROADCAST_PORTS: u8 = 1 << 2;
const EXT_HAS_PORT_FORWARDS: u8 = 1 << 3;

fn push_len_str(buf: &mut Vec<u8>, s: &str) -> Result<(), ConfigError> {
    let bytes = s.as_bytes();
    if bytes.len() > u8::MAX as usize {
        return Err(ConfigError::InvalidInvite("邀请码字段长度超过 255 字节上限".into()));
    }
    buf.push(bytes.len() as u8);
    buf.extend_from_slice(bytes);
    Ok(())
}

fn read_u8(data: &[u8], pos: &mut usize) -> Result<u8, ConfigError> {
    if *pos >= data.len() {
        return Err(ConfigError::InvalidInvite("邀请码数据不完整或已被截断".into()));
    }
    let v = data[*pos];
    *pos += 1;
    Ok(v)
}

fn read_u16_be(data: &[u8], pos: &mut usize) -> Result<u16, ConfigError> {
    if *pos + 2 > data.len() {
        return Err(ConfigError::InvalidInvite("邀请码数据不完整或已被截断".into()));
    }
    let v = u16::from_be_bytes([data[*pos], data[*pos + 1]]);
    *pos += 2;
    Ok(v)
}

fn read_len_str(data: &[u8], pos: &mut usize) -> Result<String, ConfigError> {
    let len = read_u8(data, pos)? as usize;
    if *pos + len > data.len() {
        return Err(ConfigError::InvalidInvite("邀请码数据不完整或已被截断".into()));
    }
    let slice = &data[*pos..*pos + len];
    *pos += len;
    std::str::from_utf8(slice)
        .map(str::to_string)
        .map_err(|_| ConfigError::InvalidInvite("邀请码包含无效 UTF-8 字符".into()))
}

fn default_port_for_scheme_code(code: u8) -> u16 {
    match code {
        3 => 80,
        4 => 443,
        _ => 11010,
    }
}

fn scheme_code_to_str(code: u8) -> Option<&'static str> {
    match code {
        0 => Some("tcp"),
        1 => Some("udp"),
        2 => Some("wg"),
        3 => Some("ws"),
        4 => Some("wss"),
        5 => Some("quic"),
        6 => Some("faketcp"),
        _ => None,
    }
}

fn encode_compact_uri(buf: &mut Vec<u8>, raw_uri: &str) -> Result<(), ConfigError> {
    let norm = normalize_easytier_uri(raw_uri).unwrap_or_else(|_| raw_uri.trim().to_string());
    if let Some((scheme, rest)) = norm.split_once("://") {
        let code_opt = match scheme {
            "tcp" => Some(0u8),
            "udp" => Some(1u8),
            "wg" => Some(2u8),
            "ws" => Some(3u8),
            "wss" => Some(4u8),
            "quic" => Some(5u8),
            "faketcp" => Some(6u8),
            _ => None,
        };
        if let Some(code) = code_opt {
            let (authority, path_suffix) = match rest.find('/') {
                Some(idx) => (&rest[..idx], &rest[idx..]),
                None => (rest, ""),
            };
            let (host, port_opt) = if let Some(after_bracket) = authority.strip_prefix('[') {
                if let Some((h, tail)) = after_bracket.split_once(']') {
                    let p = tail.strip_prefix(':').and_then(|s| s.parse::<u16>().ok());
                    (format!("[{h}]"), p)
                } else {
                    (authority.to_string(), None)
                }
            } else if let Some((h, p_str)) = authority.rsplit_once(':') {
                if let Ok(p) = p_str.parse::<u16>() {
                    (h.to_string(), Some(p))
                } else {
                    (authority.to_string(), None)
                }
            } else {
                (authority.to_string(), None)
            };
            let host_and_path = format!("{host}{path_suffix}");
            if host_and_path.len() <= u8::MAX as usize {
                let def_port = default_port_for_scheme_code(code);
                let custom_port = port_opt.filter(|&p| p != def_port);
                let tag = code | if custom_port.is_some() { 0x80 } else { 0 };
                buf.push(tag);
                push_len_str(buf, &host_and_path)?;
                if let Some(p) = custom_port {
                    buf.extend_from_slice(&p.to_be_bytes());
                }
                return Ok(());
            }
        }
    }
    buf.push(0x0F);
    push_len_str(buf, &norm)
}

fn decode_compact_uri(data: &[u8], pos: &mut usize) -> Result<String, ConfigError> {
    let tag = read_u8(data, pos)?;
    if (tag & 0x70) != 0 {
        return Err(ConfigError::InvalidInvite("邀请码节点标签包含非法保留位".into()));
    }
    let code = tag & 0x0F;
    if code == 0x0F {
        if tag != 0x0F {
            return Err(ConfigError::InvalidInvite("邀请码原始节点标签格式非法".into()));
        }
        return read_len_str(data, pos);
    }
    let scheme = scheme_code_to_str(code)
        .ok_or_else(|| ConfigError::InvalidInvite("邀请码包含未知节点协议".into()))?;
    let host_and_path = read_len_str(data, pos)?;
    let port = if (tag & 0x80) != 0 {
        read_u16_be(data, pos)?
    } else {
        default_port_for_scheme_code(code)
    };
    let (host, path_suffix) = match host_and_path.find('/') {
        Some(idx) => (&host_and_path[..idx], &host_and_path[idx..]),
        None => (host_and_path.as_str(), ""),
    };
    Ok(format!("{scheme}://{host}:{port}{path_suffix}"))
}

fn is_valid_private_host_vip(ip: std::net::Ipv4Addr) -> bool {
    ip.is_private()
        && !ip.is_loopback()
        && !ip.is_multicast()
        && !ip.is_unspecified()
        && !ip.is_broadcast()
}

/// Encode an InvitePayload into an ultra-compact binary `lanlink://v1/<base64url>` string.
pub fn encode_invite(payload: &InvitePayload) -> Result<String, ConfigError> {
    let room_name = payload.room_name.trim();
    if room_name.is_empty() || room_name.chars().count() > 64 || room_name.len() > 255 {
        return Err(ConfigError::InvalidInvite("房间名称为空或过长（最多 64 字符）".into()));
    }
    let secret_opt = payload
        .room_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let label_opt = payload
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != room_name)
        .map(|s| crate::models::truncate_chars(s, 48));

    let custom_vip_octets: Option<[u8; 4]> = payload
        .host_virtual_ip
        .trim()
        .parse::<std::net::Ipv4Addr>()
        .ok()
        .filter(|ip| *ip != std::net::Ipv4Addr::new(10, 144, 144, 1))
        .map(|ip| ip.octets());

    let peers: Vec<&String> = payload.peer_uris.iter().take(8).collect();
    let presets: Vec<&String> = payload.game_presets.iter().take(16).collect();
    let custom_bports: Vec<u16> = if payload.broadcast_relay
        && !payload.broadcast_ports.is_empty()
        && payload.broadcast_ports.as_slice() != [4445u16]
    {
        payload.broadcast_ports.iter().copied().take(16).collect()
    } else {
        Vec::new()
    };
    let custom_pfs: Vec<&InvitePortForward> = payload.custom_port_forwards.iter().take(16).collect();

    let mut ext_flags: u8 = 0;
    if !peers.is_empty() {
        ext_flags |= EXT_HAS_PEERS;
    }
    if !presets.is_empty() {
        ext_flags |= EXT_HAS_PRESETS;
    }
    if !custom_bports.is_empty() {
        ext_flags |= EXT_HAS_BROADCAST_PORTS;
    }
    if !custom_pfs.is_empty() {
        ext_flags |= EXT_HAS_PORT_FORWARDS;
    }

    let mut flags: u8 = 0;
    if payload.recommended_mode == NetworkMode::NoTun {
        flags |= FLAG_MODE_NOTUN;
    }
    if secret_opt.is_some() {
        flags |= FLAG_HAS_SECRET;
    }
    if custom_vip_octets.is_some() {
        flags |= FLAG_HAS_CUSTOM_VIP;
    }
    if payload.broadcast_relay {
        flags |= FLAG_BROADCAST_RELAY;
    }
    if payload.civ6_addon_suggested {
        flags |= FLAG_CIV6_ADDON;
    }
    if label_opt.is_some() {
        flags |= FLAG_HAS_LABEL;
    }
    if !payload.use_public_relays {
        flags |= FLAG_CUSTOM_RELAYS_ONLY;
    }
    if ext_flags != 0 {
        flags |= FLAG_HAS_EXT;
    }

    let mut buf = Vec::with_capacity(64);
    buf.push(INVITE_BIN_VERSION);
    buf.push(flags);
    push_len_str(&mut buf, room_name)?;
    if let Some(sec) = secret_opt {
        push_len_str(&mut buf, sec)?;
    }
    if let Some(octets) = custom_vip_octets {
        buf.extend_from_slice(&octets);
    }
    if let Some(ref lbl) = label_opt {
        push_len_str(&mut buf, lbl)?;
    }

    if ext_flags != 0 {
        buf.push(ext_flags);
        if (ext_flags & EXT_HAS_PEERS) != 0 {
            buf.push(peers.len() as u8);
            for uri in peers {
                encode_compact_uri(&mut buf, uri)?;
            }
        }
        if (ext_flags & EXT_HAS_PRESETS) != 0 {
            buf.push(presets.len() as u8);
            for pid in presets {
                push_len_str(&mut buf, pid.trim())?;
            }
        }
        if (ext_flags & EXT_HAS_BROADCAST_PORTS) != 0 {
            buf.push(custom_bports.len() as u8);
            for p in custom_bports {
                buf.extend_from_slice(&p.to_be_bytes());
            }
        }
        if (ext_flags & EXT_HAS_PORT_FORWARDS) != 0 {
            buf.push(custom_pfs.len() as u8);
            for pf in custom_pfs {
                let proto_bits: u8 = match pf.protocol {
                    PortProtocol::Tcp => 0,
                    PortProtocol::Udp => 1,
                    PortProtocol::Both => 2,
                };
                let same_port = pf.local_port == pf.remote_port;
                buf.push(proto_bits | if same_port { 0x04 } else { 0 });
                buf.extend_from_slice(&pf.local_port.to_be_bytes());
                if !same_port {
                    buf.extend_from_slice(&pf.remote_port.to_be_bytes());
                }
                let trimmed_name = crate::models::truncate_chars(pf.name.trim(), 48);
                push_len_str(&mut buf, &trimmed_name)?;
            }
        }
    }

    Ok(format!("{INVITE_PREFIX}{}", URL_SAFE_NO_PAD.encode(buf)))
}

/// Parse a compact binary `lanlink://v1/<base64url>` invite code with strict sanitization.
pub fn decode_invite(raw: &str) -> Result<InvitePayload, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.len() > 8 * 1024 {
        return Err(ConfigError::InvalidInvite("邀请码长度超出安全上限".into()));
    }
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
    if bytes.len() < 3 {
        return Err(ConfigError::InvalidInvite("邀请码格式无效或长度不足".into()));
    }
    if bytes[0] == b'{' {
        return Err(ConfigError::InvalidInvite(
            "这是早期测试版的旧格式邀请码，请让房主更新到新版 LanLink 后重新复制邀请链接".into(),
        ));
    }
    if bytes[0] != INVITE_BIN_VERSION {
        return Err(ConfigError::InvalidInvite(format!(
            "不支持的邀请码版本 v{}，请更新 LanLink 到最新版本",
            bytes[0]
        )));
    }

    let mut pos = 1usize;
    let flags = read_u8(&bytes, &mut pos)?;
    let recommended_mode = if (flags & FLAG_MODE_NOTUN) != 0 {
        NetworkMode::NoTun
    } else {
        NetworkMode::Tun
    };
    let use_public_relays = (flags & FLAG_CUSTOM_RELAYS_ONLY) == 0;
    let broadcast_relay = (flags & FLAG_BROADCAST_RELAY) != 0;
    let civ6_addon_suggested = (flags & FLAG_CIV6_ADDON) != 0;

    let room_name = read_len_str(&bytes, &mut pos)?.trim().to_string();
    if room_name.is_empty() || room_name.chars().count() > 64 {
        return Err(ConfigError::InvalidInvite(
            "邀请码房间名称为空或过长（最多 64 字符）".into(),
        ));
    }
    if crate::models::has_forbidden_control_or_format_chars(&room_name) {
        return Err(ConfigError::InvalidInvite("邀请码房间名称包含非法字符".into()));
    }

    let room_secret = if (flags & FLAG_HAS_SECRET) != 0 {
        let sec = read_len_str(&bytes, &mut pos)?;
        if sec.chars().count() > 128 || crate::models::has_forbidden_control_or_format_chars(&sec) {
            return Err(ConfigError::InvalidInvite("邀请码包含非法字符或密码过长".into()));
        }
        (!sec.is_empty()).then_some(sec)
    } else {
        None
    };

    // Enforce RFC1918 private unicast IPv4 for `host_virtual_ip` so a crafted invite
    // can never redirect No-TUN port forwards or Civ6 probes toward public/loopback hosts.
    let host_virtual_ip = if (flags & FLAG_HAS_CUSTOM_VIP) != 0 {
        if pos + 4 > bytes.len() {
            return Err(ConfigError::InvalidInvite("邀请码虚拟 IP 字段不完整".into()));
        }
        let ip = std::net::Ipv4Addr::new(bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]);
        pos += 4;
        if is_valid_private_host_vip(ip) {
            ip.to_string()
        } else {
            "10.144.144.1".to_string()
        }
    } else {
        "10.144.144.1".to_string()
    };

    let label = if (flags & FLAG_HAS_LABEL) != 0 {
        let lbl = read_len_str(&bytes, &mut pos)?.trim().to_string();
        if lbl.chars().count() > 64 || crate::models::has_forbidden_control_or_format_chars(&lbl) {
            return Err(ConfigError::InvalidInvite("邀请码房间标题包含非法字符或过长".into()));
        }
        (!lbl.is_empty()).then_some(lbl)
    } else {
        None
    };

    let mut clean_uris = Vec::new();
    let mut game_presets = Vec::new();
    let mut broadcast_ports = Vec::new();
    let mut custom_port_forwards: Vec<InvitePortForward> = Vec::new();

    if (flags & FLAG_HAS_EXT) != 0 {
        let ext_flags = read_u8(&bytes, &mut pos)?;
        if (ext_flags & EXT_HAS_PEERS) != 0 {
            let count = read_u8(&bytes, &mut pos)? as usize;
            if count > 16 {
                return Err(ConfigError::InvalidInvite("邀请码节点数量超出安全上限".into()));
            }
            for _ in 0..count {
                let raw_uri = decode_compact_uri(&bytes, &mut pos)?;
                if clean_uris.len() < 8 {
                    if let Ok(norm) = normalize_easytier_uri(&raw_uri) {
                        if is_safe_invite_relay_uri(&norm) && !clean_uris.contains(&norm) {
                            clean_uris.push(norm);
                        }
                    }
                }
            }
        }
        if (ext_flags & EXT_HAS_PRESETS) != 0 {
            let count = read_u8(&bytes, &mut pos)? as usize;
            if count > 32 {
                return Err(ConfigError::InvalidInvite("邀请码预设数量超出安全上限".into()));
            }
            for _ in 0..count {
                let pid = read_len_str(&bytes, &mut pos)?.trim().to_string();
                if game_presets.len() < 16
                    && !pid.is_empty()
                    && pid.len() <= 64
                    && !crate::models::has_forbidden_control_or_format_chars(&pid)
                    && !game_presets.contains(&pid)
                {
                    game_presets.push(pid);
                }
            }
        }
        if (ext_flags & EXT_HAS_BROADCAST_PORTS) != 0 {
            let count = read_u8(&bytes, &mut pos)? as usize;
            if count > 32 {
                return Err(ConfigError::InvalidInvite("邀请码广播端口数量超出安全上限".into()));
            }
            for _ in 0..count {
                let p = read_u16_be(&bytes, &mut pos)?;
                if SAFE_INVITE_BROADCAST_PORTS.contains(&p)
                    && !broadcast_ports.contains(&p)
                    && broadcast_ports.len() < 16
                {
                    broadcast_ports.push(p);
                }
            }
        }
        if (ext_flags & EXT_HAS_PORT_FORWARDS) != 0 {
            let count = read_u8(&bytes, &mut pos)? as usize;
            if count > 32 {
                return Err(ConfigError::InvalidInvite("邀请码端口规则数量超出安全上限".into()));
            }
            for _ in 0..count {
                let pf_flags = read_u8(&bytes, &mut pos)?;
                let protocol = match pf_flags & 0x03 {
                    0 => PortProtocol::Tcp,
                    1 => PortProtocol::Udp,
                    2 => PortProtocol::Both,
                    _ => {
                        return Err(ConfigError::InvalidInvite("邀请码包含无效端口协议".into()));
                    }
                };
                let local_port = read_u16_be(&bytes, &mut pos)?;
                let remote_port = if (pf_flags & 0x04) != 0 {
                    local_port
                } else {
                    read_u16_be(&bytes, &mut pos)?
                };
                let raw_name = read_len_str(&bytes, &mut pos)?;
                if crate::models::has_forbidden_control_or_format_chars(&raw_name) {
                    return Err(ConfigError::InvalidInvite("邀请码端口名称包含非法字符".into()));
                }
                let blocked_local = remote_port == 0 || is_reserved_local_port(local_port, 17890);
                if blocked_local || custom_port_forwards.len() >= 16 {
                    continue;
                }
                let dup = custom_port_forwards.iter().any(|existing| {
                    existing.local_port == local_port
                        && (existing.protocol == PortProtocol::Both
                            || protocol == PortProtocol::Both
                            || existing.protocol == protocol)
                });
                if dup {
                    continue;
                }
                let trimmed_name = raw_name.trim();
                let name = if trimmed_name.is_empty() {
                    format!("Port {remote_port}")
                } else {
                    crate::models::truncate_chars(trimmed_name, 64)
                };
                custom_port_forwards.push(InvitePortForward {
                    name,
                    protocol,
                    local_port,
                    remote_port,
                });
            }
        }
    }

    if pos != bytes.len() {
        return Err(ConfigError::InvalidInvite("邀请码包含多余的未识别数据".into()));
    }

    if broadcast_relay && broadcast_ports.is_empty() {
        broadcast_ports.push(4445);
    }

    Ok(InvitePayload {
        version: 1,
        room_name,
        room_secret,
        label,
        peer_uris: clean_uris,
        use_public_relays,
        recommended_mode,
        host_virtual_ip,
        game_presets,
        custom_port_forwards,
        broadcast_relay,
        broadcast_ports,
        civ6_addon_suggested,
    })
}

/// Well-known LAN game discovery UDP ports safe to accept automatically from an invite link.
pub(crate) const SAFE_INVITE_BROADCAST_PORTS: &[u16] =
    &[4445, 6112, 19132, 19133, 27015, 27036, 25565, 7777, 62900];

/// Single source of truth for local ports reserved by the OS or LanLink internal services
/// (HTTP/WS core API, Poke, WoL, Civ6 No-TUN tunnel, SSDP, mDNS).
pub fn is_reserved_local_port(port: u16, core_listen_port: u16) -> bool {
    port == 0
        || port == core_listen_port
        || port == 1900
        || port == 5353
        || port == crate::poke::POKE_UDP_PORT
        || port == crate::wol::WOL_UDP_PORT
        || port == crate::easytier::CIV6_TUNNEL_PORT
}

/// Sanitizes user-configured UDP broadcast relay ports:
/// - Rejects privileged ports (<1024), reserved LAN discovery/system ports (1900 SSDP, 5353 mDNS),
///   LanLink's own core API port, and internal Poke/WoL/Civ6 tunnel ports.
/// - Deduplicates and caps at 16 ports.
pub(crate) fn sanitize_broadcast_ports(ports: &[u16], core_listen_port: u16) -> Vec<u16> {
    let mut out = Vec::new();
    for &p in ports {
        if p < 1024 || is_reserved_local_port(p, core_listen_port) {
            continue;
        }
        if !out.contains(&p) {
            out.push(p);
            if out.len() >= 16 {
                break;
            }
        }
    }
    out
}

/// IPv4 ranges allowed for untrusted invite/feed relays (RFC1918 private LAN relays permitted).
fn is_safe_invite_ipv4(v4: std::net::Ipv4Addr) -> bool {
    let o = v4.octets();
    // Note: RFC1918 private ranges are intentionally permitted for LAN relays.
    !v4.is_loopback()
        && !v4.is_link_local()
        && !v4.is_unspecified()
        && !v4.is_multicast()
        && !v4.is_broadcast()
        && o[0] != 0 // 0.0.0.0/8 ("this" network)
        && o[0] < 240 // 240.0.0.0/4 (reserved / Class E)
        && !(o[0] == 100 && (64..=127).contains(&o[1])) // 100.64.0.0/10 (CGNAT)
        && !(o[0] == 198 && (o[1] == 18 || o[1] == 19)) // 198.18.0.0/15 (benchmarking)
}

/// Reject loopback (`127.0.0.0/8`, `::1`, `localhost`), link-local / cloud metadata (`169.254.0.0/16`,
/// `fe80::/10`), and unspecified (`0.0.0.0`, `::`) relay endpoints embedded inside untrusted invite codes or relay feeds.
pub(crate) fn is_safe_invite_relay_uri(norm_uri: &str) -> bool {
    let Some((scheme, rest)) = norm_uri.split_once("://") else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("ws") {
        // Reject cleartext WebSocket relays from untrusted invites/feeds; prefer tcp/udp/quic/wg/wss.
        return false;
    }
    let authority = rest.split('/').next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let is_bracketed_v6 = authority.starts_with('[');
    let host = if let Some(after) = authority.strip_prefix('[') {
        let Some((v6_raw, _)) = after.split_once(']') else {
            return false;
        };
        v6_raw
    } else {
        authority.split(':').next().unwrap_or("")
    };
    let lower = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if lower.is_empty()
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.contains('%')
        || lower.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    if let Ok(v4) = lower.parse::<std::net::Ipv4Addr>() {
        return is_safe_invite_ipv4(v4);
    }
    if let Ok(v6) = lower.parse::<std::net::Ipv6Addr>() {
        if let Some(v4) = v6.to_ipv4_mapped() {
            return is_safe_invite_ipv4(v4);
        }
        let seg = v6.segments();
        let seg0 = seg[0];
        let is_link_local = (seg0 & 0xffc0) == 0xfe80; // fe80::/10
        let is_site_local = (seg0 & 0xffc0) == 0xfec0; // fec0::/10
        let is_ula = (seg0 & 0xfe00) == 0xfc00; // fc00::/7
        let is_nat64_well_known = seg[0] == 0x0064
            && seg[1] == 0xff9b
            && seg[2] == 0
            && seg[3] == 0
            && seg[4] == 0
            && seg[5] == 0; // 64:ff9b::/96
        let is_nat64_local = seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0x0001; // 64:ff9b:1::/48
        let is_v4_compatible = seg[..6].iter().all(|&s| s == 0); // ::/96 (IPv4-compatible)
        let is_6to4 = seg[0] == 0x2002; // 2002::/16
        let is_teredo = seg[0] == 0x2001 && seg[1] == 0x0000; // 2001::/32
        let is_doc = seg[0] == 0x2001 && seg[1] == 0x0db8; // 2001:db8::/32
        return !v6.is_loopback()
            && !v6.is_unspecified()
            && !v6.is_multicast()
            && !is_link_local
            && !is_site_local
            && !is_ula
            && !is_nat64_well_known
            && !is_nat64_local
            && !is_v4_compatible
            && !is_6to4
            && !is_teredo
            && !is_doc;
    }
    if is_bracketed_v6 {
        return false;
    }
    // Reject non-standard IPv4 literals rejected by strict `Ipv4Addr` parsing but accepted by
    // libc `inet_aton` / browser URL parsers: single decimal `2130706433`, hex `0x7f000001`,
    // octal `0177.0.0.1`, shorthand `127.1` (all end in an all-digit or `0x` hex numeric label).
    let last_label = lower.rsplit('.').next().unwrap_or("");
    let all_digits = !last_label.is_empty() && last_label.bytes().all(|b| b.is_ascii_digit());
    let hex_literal = last_label
        .strip_prefix("0x")
        .is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()));
    if all_digits || hex_literal {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            normalize_easytier_uri("wss://relay.example.com:443/ws").unwrap(),
            "wss://relay.example.com:443/ws"
        );
        assert_eq!(
            normalize_easytier_uri("wss://relay.example.com/ws").unwrap(),
            "wss://relay.example.com:443/ws"
        );
        assert_eq!(
            normalize_easytier_uri("faketcp://relay.example.com:11010").unwrap(),
            "faketcp://relay.example.com:11010"
        );
        assert_eq!(
            normalize_easytier_uri("faketcp://relay.example.com").unwrap(),
            "faketcp://relay.example.com:11010"
        );
        assert!(SAFE_INVITE_BROADCAST_PORTS.contains(&6112));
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
    fn test_first_run_seeds_public_relays_and_room() {
        let dir = std::env::temp_dir().join(format!("lanlink_seed_{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::new(dir.clone()).unwrap();
        let cfg = store.load().unwrap();
        assert!(cfg.relays.len() >= 4);
        assert!(cfg.relays.iter().all(|r| r.is_public));
        assert_eq!(cfg.rooms.len(), 1);
        assert_ne!(cfg.rooms[0].id, "default-room");
        assert!(cfg.active_room_id.is_some());
        let rooms = store.decrypt_rooms(&cfg.rooms);
        assert!(!rooms[0].room_secret.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_invite_roundtrip_and_legacy_rejection() {
        let payload = InvitePayload {
            version: 1,
            room_name: "weekend-lan".into(),
            room_secret: Some("pass123".into()),
            label: Some("周末联机".into()),
            peer_uris: vec![
                "tcp://et1.fuis.top:11010".into(),
                "faketcp://ft.example.com:11010".into(),
            ],
            use_public_relays: true,
            recommended_mode: NetworkMode::Tun,
            host_virtual_ip: "10.144.144.1".into(),
            game_presets: vec!["minecraft_java".into()],
            custom_port_forwards: vec![InvitePortForward {
                name: "RDP".into(),
                protocol: PortProtocol::Tcp,
                local_port: 3389,
                remote_port: 3389,
            }],
            broadcast_relay: true,
            broadcast_ports: vec![4445, 19132],
            civ6_addon_suggested: true,
        };
        let code = encode_invite(&payload).unwrap();
        let decoded = decode_invite(&code).unwrap();
        assert_eq!(decoded.room_name, "weekend-lan");
        assert_eq!(decoded.room_secret.as_deref(), Some("pass123"));
        assert_eq!(decoded.label.as_deref(), Some("周末联机"));
        assert_eq!(
            decoded.peer_uris,
            vec![
                "tcp://et1.fuis.top:11010",
                "faketcp://ft.example.com:11010"
            ]
        );
        assert!(decoded.use_public_relays);
        assert_eq!(decoded.game_presets, vec!["minecraft_java"]);
        assert_eq!(decoded.custom_port_forwards.len(), 1);
        assert_eq!(decoded.custom_port_forwards[0].name, "RDP");
        assert_eq!(decoded.custom_port_forwards[0].local_port, 3389);
        assert!(decoded.broadcast_relay);
        assert_eq!(decoded.broadcast_ports, vec![4445, 19132]);
        assert!(decoded.civ6_addon_suggested);

        // Verify high information density for a typical default room + label + 1 anchor relay (< 105 chars!)
        let typical = InvitePayload {
            version: 1,
            room_name: "lanlink-a8f3c2".into(),
            room_secret: Some("x9k2m7p4q1r8".into()),
            label: Some("周末开黑".into()),
            peer_uris: vec!["tcp://et1.fuis.top:11010".into()],
            use_public_relays: true,
            recommended_mode: NetworkMode::Tun,
            host_virtual_ip: "10.144.144.1".into(),
            game_presets: Vec::new(),
            custom_port_forwards: Vec::new(),
            broadcast_relay: false,
            broadcast_ports: Vec::new(),
            civ6_addon_suggested: false,
        };
        let typical_code = encode_invite(&typical).unwrap();
        assert!(
            typical_code.len() < 105,
            "Expected compact invite <105 chars, got {} chars: {}",
            typical_code.len(),
            typical_code
        );
        let typical_dec = decode_invite(&typical_code).unwrap();
        assert_eq!(typical_dec.room_name, "lanlink-a8f3c2");
        assert_eq!(typical_dec.label.as_deref(), Some("周末开黑"));
        assert_eq!(typical_dec.peer_uris, vec!["tcp://et1.fuis.top:11010"]);
        assert!(typical_dec.use_public_relays);

        // Public/non-RFC1918 host_virtual_ip and privileged/service broadcast_ports in crafted invite must be stripped
        let evil_payload = InvitePayload {
            host_virtual_ip: "8.8.8.8".into(),
            broadcast_ports: vec![53, 123, 1900, 5353, 17892, 4445, 27015],
            custom_port_forwards: vec![
                InvitePortForward {
                    name: "PokeHijack".into(),
                    protocol: PortProtocol::Udp,
                    local_port: 17892,
                    remote_port: 17892,
                },
                InvitePortForward {
                    name: "SSH".into(),
                    protocol: PortProtocol::Tcp,
                    local_port: 2222,
                    remote_port: 22,
                },
            ],
            ..payload
        };
        let evil_decoded = decode_invite(&encode_invite(&evil_payload).unwrap()).unwrap();
        assert_eq!(evil_decoded.host_virtual_ip, "10.144.144.1");
        assert_eq!(evil_decoded.broadcast_ports, vec![4445, 27015]);
        assert_eq!(evil_decoded.custom_port_forwards.len(), 1);
        assert_eq!(evil_decoded.custom_port_forwards[0].name, "SSH");
        assert_eq!(evil_decoded.custom_port_forwards[0].local_port, 2222);
        assert_eq!(evil_decoded.custom_port_forwards[0].remote_port, 22);

        assert_eq!(
            sanitize_broadcast_ports(&[0, 53, 1023, 1900, 5353, 17890, 17892, 4445, 19132, 4445], 17890),
            vec![4445, 19132]
        );

        assert!(decode_invite("c6vps://legacy").is_err());
        // Legacy JSON-encoded v1 invite must return clear upgrade error
        assert!(decode_invite("lanlink://v1/eyJ2ZXJzaW9uIjoxLCJyb29tX25hbWUiOiJ0ZXN0In0").is_err());
    }

    #[test]
    fn test_corrupted_config_backs_up_with_warning() {
        let dir = std::env::temp_dir().join(format!("lanlink_corrupt_{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::new(dir.clone()).unwrap();
        fs::write(dir.join("config.json"), "{ invalid json !!!").unwrap();
        let (cfg, warn) = store.load_with_warning().unwrap();
        assert!(warn.is_some());
        assert!(!cfg.rooms.is_empty());
        let has_backup = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("config.json.corrupt."));
        assert!(has_backup);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_deleting_all_rooms_persists_empty_across_reload() {
        let dir = std::env::temp_dir().join(format!("lanlink_empty_rooms_{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::new(dir.clone()).unwrap();
        let mut cfg = store.load().unwrap();
        assert_eq!(cfg.rooms.len(), 1);
        cfg.rooms.clear();
        cfg.active_room_id = None;
        store.save(&cfg).unwrap();

        let reloaded = store.load().unwrap();
        assert!(
            reloaded.rooms.is_empty(),
            "deleting all rooms must not resurrect a default room on restart"
        );
        assert!(reloaded.active_room_id.is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_transport_defaults_v2_migration_runs_once_and_preserves_custom_choice() {
        let dir = std::env::temp_dir().join(format!("lanlink_mig_v2_{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::new(dir.clone()).unwrap();
        let mut legacy = PersistedConfig::default();
        legacy.settings.enable_kcp = true;
        legacy.settings.enable_quic_proxy = false;
        legacy.settings.latency_first = false;
        legacy.transport_defaults_v2_migrated = false;
        store.save(&legacy).unwrap();

        let mut migrated = store.load().unwrap();
        assert!(!migrated.settings.enable_kcp);
        assert!(migrated.settings.latency_first);
        assert!(migrated.transport_defaults_v2_migrated);

        // User explicitly re-enables KCP and disables latency_first afterwards: must NOT be reverted.
        migrated.settings.enable_kcp = true;
        migrated.settings.latency_first = false;
        store.save(&migrated).unwrap();

        let reloaded = store.load().unwrap();
        assert!(reloaded.settings.enable_kcp);
        assert!(!reloaded.settings.latency_first);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_invite_relay_uri_blocks_ipv6_zone_and_malformed_brackets() {
        assert!(!is_safe_invite_relay_uri("tcp://[fe80::1%25eth0]:11010"));
        assert!(!is_safe_invite_relay_uri("tcp://[::1]:11010"));
        assert!(!is_safe_invite_relay_uri("tcp://[not-ipv6]:11010"));
        assert!(!is_safe_invite_relay_uri("tcp://user@example.com:11010"));
        assert!(!is_safe_invite_relay_uri("tcp://127.0.0.1:11010"));
        assert!(is_safe_invite_relay_uri("tcp://[2400:da00::6666]:11010"));
        assert!(is_safe_invite_relay_uri("tcp://et1.fuis.top:11010"));

        assert!(normalize_easytier_uri("tcp://:11010").is_err());
        assert!(normalize_easytier_uri("tcp://[]:11010").is_err());
        assert!(normalize_easytier_uri("tcp://[bad-v6]:11010").is_err());
        assert!(normalize_easytier_uri("tcp://user@example.com:11010").is_err());
        assert!(normalize_easytier_uri("tcp://[2400:da00::6666]:11010").is_ok());

        assert!(is_reserved_local_port(0, 17890));
        assert!(is_reserved_local_port(17890, 17890));
        assert!(is_reserved_local_port(crate::easytier::CIV6_TUNNEL_PORT, 17890));
        assert!(!is_reserved_local_port(25565, 17890));
    }
}
