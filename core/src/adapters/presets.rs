use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::models::{GamePreset, PortProtocol, PresetPort};

/// Ensures `<data_dir>/plugins/` exists and writes a non-active `.sample` template file so users
/// can easily drop custom JSON game presets without recompiling LanLink.
pub fn ensure_plugins_dir(data_dir: &Path) -> PathBuf {
    let dir = data_dir.join("plugins");
    let _ = fs::create_dir_all(&dir);
    let sample = dir.join("example_game.json.sample");
    if !sample.exists() {
        let tpl = r#"{
  "id": "my_custom_game",
  "name_zh": "我的自定义游戏（改后缀为 .json 生效）",
  "name_en": "My Custom Game",
  "description_zh": "将此文件重命名为 my_game.json 并在游戏页点刷新即可加载",
  "description_en": "Rename to .json and click Refresh in Games page to load",
  "category": "coop",
  "ports": [
    { "protocol": "udp", "port": 27015, "label": "Game Port" }
  ],
  "broadcast_port": null,
  "requires_special_adapter": false
}
"#;
        let _ = fs::write(sample, tpl);
    }
    dir
}

/// Returns the catalog of built-in LAN game presets.
pub fn builtin_game_presets() -> Vec<GamePreset> {
    vec![
        GamePreset {
            id: "minecraft_java".into(),
            name_zh: "Minecraft（Java 版）".into(),
            name_en: "Minecraft (Java Edition)".into(),
            description_zh: "TUN 模式自动识别局域网随机端口并本地刷房；免权限模式转发 25565 端口。".into(),
            description_en: "Auto-detects random Open-to-LAN ports in TUN mode; forwards 25565 in No-TUN mode."
                .into(),
            category: "sandbox".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Tcp,
                port: 25565,
                label: "Java Server / LAN".into(),
            }],
            broadcast_port: Some(4445),
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "minecraft_bedrock".into(),
            name_zh: "Minecraft (基岩版)".into(),
            name_en: "Minecraft (Bedrock Edition)".into(),
            description_zh: "基岩版联机默认 UDP 19132 端口与局域网广播".into(),
            description_en: "Bedrock LAN & multiplayer over UDP 19132".into(),
            category: "sandbox".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Udp,
                port: 19132,
                label: "Bedrock UDP".into(),
            }],
            broadcast_port: Some(19132),
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "terraria".into(),
            name_zh: "泰拉瑞亚 (Terraria)".into(),
            name_en: "Terraria".into(),
            description_zh: "直接填入房主虚拟 IP（或免权限模式下填 127.0.0.1:7777）加入".into(),
            description_en: "Join via host virtual IP or 127.0.0.1:7777 in No-TUN mode".into(),
            category: "sandbox".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Tcp,
                port: 7777,
                label: "Terraria Host".into(),
            }],
            broadcast_port: None,
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "stardew_valley".into(),
            name_zh: "星露谷物语 (Stardew Valley)".into(),
            name_en: "Stardew Valley".into(),
            description_zh: "多人合作农场，游戏内选择「加入局域网游戏」输入房主虚拟 IP".into(),
            description_en: "Co-op farm over UDP 24642 via Join LAN Game".into(),
            category: "coop".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Udp,
                port: 24642,
                label: "Co-op UDP".into(),
            }],
            broadcast_port: None,
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "palworld".into(),
            name_zh: "幻兽帕鲁 (Palworld)".into(),
            name_en: "Palworld".into(),
            description_zh: "专用服或多人世界（UDP 8211）低延迟直连".into(),
            description_en: "Dedicated server or co-op over UDP 8211".into(),
            category: "survival".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Udp,
                port: 8211,
                label: "Game UDP".into(),
            }],
            broadcast_port: None,
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "factorio".into(),
            name_zh: "异星工厂 (Factorio)".into(),
            name_en: "Factorio".into(),
            description_zh: "局域网直连 UDP 34197，适合高同步联机".into(),
            description_en: "LAN direct connect on UDP 34197".into(),
            category: "strategy".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Udp,
                port: 34197,
                label: "Factorio UDP".into(),
            }],
            broadcast_port: None,
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "source_lan".into(),
            name_zh: "求生之路2 / CS / Source 引擎".into(),
            name_en: "L4D2 / CS / Source Engine".into(),
            description_zh: "经典 Source 引擎游戏局域网联机（UDP/TCP 27015）".into(),
            description_en: "Classic Source engine LAN multiplayer on port 27015".into(),
            category: "fps".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Both,
                port: 27015,
                label: "Source Server".into(),
            }],
            broadcast_port: Some(27015),
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "windows_rdp".into(),
            name_zh: "Windows 远程桌面（RDP）".into(),
            name_en: "Windows Remote Desktop (RDP)".into(),
            description_zh: "远程控制 Windows 电脑（3389 端口）；连接后可在系统「远程桌面连接」中输入对方虚拟 IP 直连。".into(),
            description_en: "Remote control Windows PCs over port 3389; connect to a peer's virtual IP using Remote Desktop.".into(),
            category: "remote".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Both,
                port: 3389,
                label: "RDP".into(),
            }],
            broadcast_port: None,
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "sunshine_moonlight".into(),
            name_zh: "Sunshine / Moonlight 串流".into(),
            name_en: "Sunshine / Moonlight Streaming".into(),
            description_zh: "低延迟游戏串流与桌面投屏，自动配置所需 TCP/UDP 端口。".into(),
            description_en: "Low-latency game & desktop streaming ports for Sunshine / Moonlight.".into(),
            category: "remote".into(),
            ports: vec![
                PresetPort {
                    protocol: PortProtocol::Tcp,
                    port: 47984,
                    label: "HTTPS".into(),
                },
                PresetPort {
                    protocol: PortProtocol::Tcp,
                    port: 47989,
                    label: "HTTP".into(),
                },
                PresetPort {
                    protocol: PortProtocol::Tcp,
                    port: 48010,
                    label: "RTSP".into(),
                },
                PresetPort {
                    protocol: PortProtocol::Udp,
                    port: 47998,
                    label: "Video".into(),
                },
                PresetPort {
                    protocol: PortProtocol::Udp,
                    port: 47999,
                    label: "Control".into(),
                },
                PresetPort {
                    protocol: PortProtocol::Udp,
                    port: 48000,
                    label: "Audio".into(),
                },
            ],
            broadcast_port: None,
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "ssh_remote".into(),
            name_zh: "SSH 远程终端".into(),
            name_en: "SSH Remote Terminal".into(),
            description_zh: "跨网段安全登录 Linux / NAS / 服务器（TCP 22）。".into(),
            description_en: "Secure shell access to Linux, NAS, or servers over TCP 22.".into(),
            category: "remote".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Tcp,
                port: 22,
                label: "SSH".into(),
            }],
            broadcast_port: None,
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "smb_share".into(),
            name_zh: "SMB 局域网文件共享".into(),
            name_en: "SMB File Sharing".into(),
            description_zh: "访问异地电脑共享文件夹或家庭 NAS（TCP 445，建议 TUN 模式直连）。".into(),
            description_en: "Access shared folders or home NAS over TCP 445 (TUN recommended).".into(),
            category: "remote".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Tcp,
                port: 445,
                label: "SMB".into(),
            }],
            broadcast_port: None,
            requires_special_adapter: false,
            is_external_plugin: false,
        },
        GamePreset {
            id: "civ6_addon".into(),
            name_zh: "文明 6（协议适配）".into(),
            name_en: "Civilization VI (Adapter)".into(),
            description_zh: "自动适配文明 6 房间发现与会话流量，解决跨网段搜不到房间。"
                .into(),
            description_en: "Adapts Civ VI discovery & session traffic across virtual LAN."
                .into(),
            category: "strategy".into(),
            ports: vec![
                PresetPort {
                    protocol: PortProtocol::Udp,
                    port: 62900,
                    label: "Civ VI Discovery".into(),
                },
                PresetPort {
                    protocol: PortProtocol::Udp,
                    port: 62056,
                    label: "Civ VI Session".into(),
                },
            ],
            broadcast_port: None,
            requires_special_adapter: true,
            is_external_plugin: false,
        },
    ]
}

/// Loads all built-in game presets PLUS any user-provided JSON game plugins in `<data_dir>/plugins/*.json`.
/// Each JSON file may contain either a single `GamePreset` object or a JSON array of `GamePreset`s.
pub fn load_all_game_presets(data_dir: &Path) -> Vec<GamePreset> {
    let mut presets = builtin_game_presets();
    let builtin_ids: std::collections::HashSet<String> =
        presets.iter().map(|p| p.id.clone()).collect();
    let plugins_dir = data_dir.join("plugins");
    let Ok(dir_meta) = fs::symlink_metadata(&plugins_dir) else {
        return presets;
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        tracing::warn!(
            "Skipping symlink or non-directory plugins folder: {}",
            plugins_dir.display()
        );
        return presets;
    }
    let Ok(entries) = fs::read_dir(&plugins_dir) else {
        return presets;
    };

    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .collect();
    paths.sort();
    paths.truncate(64);

    const MAX_EXTERNAL_PLUGINS: usize = 256;
    let mut external_count: usize = 0;

    'files: for path in paths {
        if external_count >= MAX_EXTERNAL_PLUGINS {
            break;
        }
        let Ok(path_meta) = fs::symlink_metadata(&path) else {
            tracing::warn!("Skipping unreadable game plugin path: {}", path.display());
            continue;
        };
        if path_meta.file_type().is_symlink() || !path_meta.is_file() {
            tracing::warn!(
                "Skipping non-regular or symlink game plugin: {}",
                path.display()
            );
            continue;
        }
        let Ok(file) = fs::File::open(&path) else {
            tracing::warn!("Skipping unreadable game plugin file: {}", path.display());
            continue;
        };
        let Ok(meta) = file.metadata() else {
            tracing::warn!("Skipping game plugin with unreadable handle metadata: {}", path.display());
            continue;
        };
        if !meta.is_file() {
            tracing::warn!("Skipping non-regular game plugin handle: {}", path.display());
            continue;
        }
        if meta.len() > 256 * 1024 {
            tracing::warn!(
                "Skipping oversized game plugin ({} bytes > 262144): {}",
                meta.len(),
                path.display()
            );
            continue;
        }
        let mut raw = String::new();
        if file.take(256 * 1024 + 1).read_to_string(&mut raw).is_err()
            || raw.len() > 256 * 1024
        {
            tracing::warn!("Skipping oversized or unreadable game plugin: {}", path.display());
            continue;
        }
        let Ok(root_val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            tracing::warn!("Skipping invalid game plugin JSON: {}", path.display());
            continue;
        };
        let raw_items: Vec<serde_json::Value> = match root_val {
            serde_json::Value::Array(arr) => arr,
            obj @ serde_json::Value::Object(_) => vec![obj],
            _ => {
                tracing::warn!("Skipping non-object/array game plugin JSON: {}", path.display());
                continue;
            }
        };

        for item_val in raw_items.into_iter().take(512) {
            if external_count >= MAX_EXTERNAL_PLUGINS {
                break 'files;
            }
            if let Some(sv) = item_val.get("schema_version") {
                if sv.as_u64() != Some(1) {
                    tracing::warn!(
                        "Skipping plugin entry in {} with unsupported schema_version={sv}",
                        path.display()
                    );
                    continue;
                }
            }
            let Ok(mut p) = serde_json::from_value::<GamePreset>(item_val) else {
                tracing::warn!("Skipping invalid plugin entry in {}", path.display());
                continue;
            };
            let id = p.id.trim().to_string();
            let name_zh = p.name_zh.trim().to_string();
            let has_bad_text = |s: &str| crate::models::has_forbidden_control_or_format_chars(s);
            if id.is_empty()
                || name_zh.is_empty()
                || id.chars().count() > 64
                || name_zh.chars().count() > 80
                || p.name_en.chars().count() > 80
                || p.description_zh.chars().count() > 300
                || p.description_en.chars().count() > 300
                || p.category.chars().count() > 32
                || has_bad_text(&id)
                || has_bad_text(&name_zh)
                || has_bad_text(&p.name_en)
                || has_bad_text(&p.description_zh)
                || has_bad_text(&p.description_en)
                || has_bad_text(&p.category)
                || p.ports
                    .iter()
                    .any(|port| port.label.chars().count() > 64 || has_bad_text(&port.label))
            {
                tracing::warn!("Skipping plugin with empty, oversized, or control/format-char fields: {}", path.display());
                continue;
            }
            // Deduplicate identical (protocol, port) entries within a plugin (keep first label).
            {
                let mut seen_ports: std::collections::HashSet<(crate::models::PortProtocol, u16)> =
                    std::collections::HashSet::new();
                p.ports.retain(|pp| seen_ports.insert((pp.protocol, pp.port)));
            }
            if p.ports.len() > 32 {
                tracing::warn!(
                    "Skipping external plugin `{id}` with too many ports ({} > 32) (file: {})",
                    p.ports.len(),
                    path.display()
                );
                continue;
            }
            if builtin_ids.contains(&id) {
                tracing::warn!(
                    "External plugin `{id}` cannot override built-in preset (file: {})",
                    path.display()
                );
                continue;
            }
            const FORBIDDEN_EXTERNAL_PORTS: &[u16] =
                &[53, 135, 139, 445, 1900, 5353, 5985, 5986, 17890, 17892, 17893];
            let invalid_broadcast = p.broadcast_port.is_some_and(|bp| {
                bp < 1024
                    || matches!(bp, 1900 | 5353 | 17890 | 17892 | 17893)
                    || FORBIDDEN_EXTERNAL_PORTS.contains(&bp)
            });
            if p.ports
                .iter()
                .any(|port| port.port == 0 || FORBIDDEN_EXTERNAL_PORTS.contains(&port.port))
                || invalid_broadcast
            {
                tracing::warn!(
                    "Skipping external plugin `{id}` with invalid or reserved system port (file: {})",
                    path.display()
                );
                continue;
            }
            if p.requires_special_adapter {
                tracing::warn!(
                    "Skipping external plugin `{id}`: external JSON plugins cannot register native code adapters (file: {})",
                    path.display()
                );
                continue;
            }
            p.id = id;
            p.name_zh = name_zh;
            p.is_external_plugin = true;
            if presets.iter().any(|existing| existing.id == p.id) {
                tracing::warn!(
                    "Skipping duplicate external plugin id `{}` from {} (keeping first definition)",
                    p.id,
                    path.display()
                );
                continue;
            }
            presets.push(p);
            external_count += 1;
        }
    }

    presets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_external_plugin_validation_and_builtin_protection() {
        let dir = std::env::temp_dir().join(format!("lanlink_plugins_{}", uuid::Uuid::new_v4()));
        let pdir = dir.join("plugins");
        fs::create_dir_all(&pdir).unwrap();

        // 1. Valid custom plugin loads cleanly
        fs::write(
            pdir.join("rimworld.json"),
            r#"{"schema_version":1,"id":"custom_rimworld","name_zh":"环世界联机","name_en":"RimWorld MP","description_zh":"UDP 30502","description_en":"UDP 30502","ports":[{"protocol":"udp","port":30502,"label":"Game"}]}"#,
        )
        .unwrap();
        // 2. Attempt to override built-in minecraft_java must be blocked
        fs::write(
            pdir.join("evil_mc.json"),
            r#"{"id":"minecraft_java","name_zh":"假MC","name_en":"Fake","description_zh":"","description_en":"","ports":[]}"#,
        )
        .unwrap();
        // 3. Invalid port 0, unregistered special adapter, and future/string schema_version in array must be skipped without breaking valid sibling
        fs::write(
            pdir.join("bad.json"),
            r#"[{"id":"bad_port","name_zh":"坏端口","name_en":"Bad","description_zh":"","description_en":"","ports":[{"protocol":"tcp","port":0,"label":"Zero"}]},{"id":"fake_adapter","name_zh":"假插件","name_en":"Fake","description_zh":"","description_en":"","requires_special_adapter":true},{"schema_version":99,"id":"future_ver","name_zh":"未来","name_en":"Future","description_zh":"","description_en":""},{"schema_version":"2","id":"str_ver","name_zh":"字符串版本","name_en":"Str","description_zh":"","description_en":""},{"schema_version":1,"id":"valid_sibling","name_zh":"合法兄弟","name_en":"Sibling","description_zh":"ok","description_en":"ok","ports":[{"protocol":"udp","port":25000,"label":"Game"}]}]"#,
        )
        .unwrap();

        let all = load_all_game_presets(&dir);
        assert!(all.iter().any(|p| p.id == "custom_rimworld" && p.is_external_plugin));
        assert!(all.iter().any(|p| p.id == "valid_sibling" && p.is_external_plugin));
        let mc = all.iter().find(|p| p.id == "minecraft_java").unwrap();
        assert!(!mc.is_external_plugin);
        assert!(!all.iter().any(|p| p.id == "bad_port"));
        assert!(!all.iter().any(|p| p.id == "fake_adapter"));
        assert!(!all.iter().any(|p| p.id == "future_ver"));
        assert!(!all.iter().any(|p| p.id == "str_ver"));

        let _ = fs::remove_dir_all(dir);
    }
}
