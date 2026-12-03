use crate::models::{GamePreset, PortProtocol, PresetPort};

/// Returns the catalog of built-in LAN game presets.
/// General-purpose games work natively in TUN mode and via one-click port rules in No-TUN mode.
/// Civilization VI is flagged as an optional special add-on due to its custom 62900/62056 LAN discovery.
pub fn builtin_game_presets() -> Vec<GamePreset> {
    vec![
        GamePreset {
            id: "minecraft_java".into(),
            name_zh: "Minecraft (Java 版)".into(),
            name_en: "Minecraft (Java Edition)".into(),
            description_zh: "支持局域网开放世界（TCP 25565）与 4445 广播自动发现".into(),
            description_en: "Supports LAN worlds (TCP 25565) and UDP 4445 auto-discovery".into(),
            category: "sandbox".into(),
            ports: vec![PresetPort {
                protocol: PortProtocol::Tcp,
                port: 25565,
                label: "Java Server / LAN".into(),
            }],
            broadcast_port: Some(4445),
            requires_special_adapter: false,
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
        },
        GamePreset {
            id: "civ6_addon".into(),
            name_zh: "文明 6 (可选专属增强)".into(),
            name_en: "Civilization VI (Optional Add-on)".into(),
            description_zh: "文明 6 局域网检测机制特殊，需启用专属模块处理 62900 发现与 62056 会话"
                .into(),
            description_en: "Special add-on for Civ VI 62900 discovery & 62056 session handling"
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
        },
    ]
}
