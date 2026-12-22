use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Role inside a LanLink virtual room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoomRole {
    #[default]
    Host,
    Client,
}

/// Core EasyTier operating mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NetworkMode {
    /// Virtual LAN (TUN adapter, 10.144.144.x/24). Universal for ~95% of LAN games.
    /// Requires Administrator privileges on Windows to create the Wintun adapter.
    #[default]
    Tun,
    /// Driver-free port forwarding mode (`--no-tun`). Zero admin rights required.
    /// Maps selected game ports to localhost.
    NoTun,
}

/// Lifecycle state of the EasyTier session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    #[default]
    Disconnected,
    Starting,
    Connected,
    Error,
}

/// Transport protocol for a custom port-forwarding rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PortProtocol {
    #[default]
    Tcp,
    Udp,
    Both,
}

fn default_true() -> bool {
    true
}

/// A saved EasyTier relay/coordination node (either community public node or custom node).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayNode {
    pub id: String,
    pub name: String,
    /// EasyTier peer URI, e.g. `tcp://my.server.com:11010` or `udp://1.2.3.4:11010`
    pub uri: String,
    #[serde(default)]
    pub notes: String,
    /// True if pre-seeded as a community public EasyTier relay node.
    #[serde(default)]
    pub is_public: bool,
    /// True if built-in default node.
    #[serde(default)]
    pub is_builtin: bool,
    /// Whether this node participates when connecting (EasyTier supports connecting multiple nodes simultaneously).
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional latency from last TCP probe (milliseconds); None for UDP/untested/unreachable.
    pub last_rtt_ms: Option<f64>,
    pub reachable: Option<bool>,
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
}

/// Payload used when creating a relay node via API.
#[derive(Debug, Clone, Deserialize)]
pub struct RelayNodeInput {
    pub name: String,
    pub uri: String,
    #[serde(default)]
    pub notes: String,
}

/// A per-room physical LAN subnet exposed into this room via EasyTier `[[proxy_network]]`.
/// Strictly restricted to RFC1918 private IPv4 ranges; optional `mapped_cidr` avoids IP collisions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyNetworkRule {
    pub cidr: String,
    #[serde(default)]
    pub mapped_cidr: Option<String>,
}

/// A saved Wake-on-LAN target device scoped to a room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WolDevice {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// Normalized MAC address (`AA:BB:CC:DD:EE:FF`).
    pub mac: String,
    /// Optional relay peer virtual IP (e.g. home router/NAS `10.144.144.1`); None = room host IP.
    #[serde(default)]
    pub relay_ip: Option<String>,
}

/// Request to trigger an authenticated remote Wake-on-LAN broadcast.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WakeWolRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    pub mac: String,
    #[serde(default)]
    pub relay_ip: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WakeWolResponse {
    pub ok: bool,
    pub mac: String,
    pub relay_ip: String,
    pub message: String,
}

/// A saved Room Profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomProfile {
    pub id: String,
    pub label: String,
    pub role: RoomRole,
    pub mode: NetworkMode,
    pub room_name: String,
    /// Decrypted secret for local UI display/edit; persisted encrypted on disk.
    pub room_secret: String,
    #[serde(default)]
    pub peer_uris: Vec<String>,
    #[serde(default = "default_true")]
    pub use_public_relays: bool,
    #[serde(default)]
    pub civ6_addon: bool,
    /// Per-room LAN broadcast relay switch (default OFF so remote desktop / non-broadcast rooms stay clean).
    #[serde(default)]
    pub broadcast_relay: bool,
    /// Per-room custom UDP broadcast relay ports (empty = default UDP 4445 when `broadcast_relay` is enabled).
    #[serde(default)]
    pub broadcast_ports: Vec<u16>,
    #[serde(default)]
    pub game_presets: Vec<String>,
    #[serde(default)]
    pub host_virtual_ip: Option<String>,
    /// Optional per-room pinned static virtual IPv4 for this device (e.g. `10.144.144.10`).
    #[serde(default)]
    pub local_virtual_ip: Option<String>,
    /// Optional physical LAN subnets this device shares into this room (`[[proxy_network]]`).
    #[serde(default)]
    pub proxy_networks: Vec<ProxyNetworkRule>,
    /// Optional explicit whitelist of remote RFC1918 LAN CIDRs accepted into this device's routing table.
    #[serde(default)]
    pub accept_routes: Vec<String>,
    /// Opt-in per-room switch allowing this node to verify & relay signed WoL magic packets onto its local LAN.
    #[serde(default)]
    pub allow_wol_relay: bool,
    /// When true (and `allow_wol_relay` is enabled), only MACs saved in `wol_devices` are accepted by this relay.
    #[serde(default)]
    pub wol_whitelist_only: bool,
    /// Saved Wake-on-LAN target devices for this room.
    #[serde(default)]
    pub wol_devices: Vec<WolDevice>,
    pub updated_at: DateTime<Utc>,
}

/// Disk representation of RoomProfile (secret is ChaCha20-Poly1305 encrypted).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredRoomProfile {
    pub id: String,
    pub label: String,
    pub role: RoomRole,
    pub mode: NetworkMode,
    pub room_name: String,
    pub encrypted_secret: String,
    #[serde(default)]
    pub peer_uris: Vec<String>,
    #[serde(default = "default_true")]
    pub use_public_relays: bool,
    #[serde(default)]
    pub civ6_addon: bool,
    #[serde(default)]
    pub broadcast_relay: bool,
    #[serde(default)]
    pub broadcast_ports: Vec<u16>,
    #[serde(default)]
    pub game_presets: Vec<String>,
    #[serde(default)]
    pub host_virtual_ip: Option<String>,
    #[serde(default)]
    pub local_virtual_ip: Option<String>,
    #[serde(default)]
    pub proxy_networks: Vec<ProxyNetworkRule>,
    #[serde(default)]
    pub accept_routes: Vec<String>,
    #[serde(default)]
    pub allow_wol_relay: bool,
    #[serde(default)]
    pub wol_whitelist_only: bool,
    #[serde(default)]
    pub wol_devices: Vec<WolDevice>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomProfileInput {
    pub label: String,
    pub role: RoomRole,
    pub mode: NetworkMode,
    pub room_name: String,
    pub room_secret: String,
    #[serde(default)]
    pub peer_uris: Vec<String>,
    #[serde(default = "default_true")]
    pub use_public_relays: bool,
    #[serde(default)]
    pub civ6_addon: bool,
    #[serde(default)]
    pub broadcast_relay: bool,
    #[serde(default)]
    pub broadcast_ports: Vec<u16>,
    #[serde(default)]
    pub game_presets: Vec<String>,
    #[serde(default)]
    pub host_virtual_ip: Option<String>,
    #[serde(default)]
    pub local_virtual_ip: Option<String>,
    #[serde(default)]
    pub proxy_networks: Vec<ProxyNetworkRule>,
    #[serde(default)]
    pub accept_routes: Vec<String>,
    #[serde(default)]
    pub allow_wol_relay: bool,
    #[serde(default)]
    pub wol_whitelist_only: bool,
    #[serde(default)]
    pub wol_devices: Vec<WolDevice>,
}

/// Request to start a room session directly (or from an active RoomProfile).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartSessionRequest {
    pub role: RoomRole,
    pub nickname: String,
    pub room_name: String,
    pub room_secret: String,
    pub mode: NetworkMode,
    /// Relay URIs to connect to simultaneously.
    #[serde(default)]
    pub peer_uris: Vec<String>,
    /// Optional KCP proxy for lossy networks.
    #[serde(default = "default_true")]
    pub enable_kcp: bool,
    /// Optional fixed virtual IPv4 override (e.g. "10.144.144.1").
    pub virtual_ip_override: Option<String>,
    /// Optional host virtual IPv4 override for clients (defaults to 10.144.144.1).
    #[serde(default)]
    pub host_virtual_ip_override: Option<String>,
    /// Optional per-room LAN broadcast relay toggle (default false).
    #[serde(default)]
    pub broadcast_relay: bool,
    /// Optional per-room UDP broadcast relay ports (empty = default UDP 4445 when enabled).
    #[serde(default)]
    pub broadcast_ports: Vec<u16>,
    /// Optional per-room Civilization VI protocol adapter toggle (default false).
    #[serde(default)]
    pub civ6_addon: bool,
    /// Desktop-only: when true, keep existing active room(s) running and connect this room concurrently.
    #[serde(default)]
    pub concurrent: bool,
    /// Optional saved room ID linked to this session.
    #[serde(default)]
    pub room_id: Option<String>,
    /// Optional display label for this session.
    #[serde(default)]
    pub label: Option<String>,
    /// Optional preset IDs bound to this room (used for per-room No-TUN ports & broadcast hints).
    #[serde(default)]
    pub game_presets: Vec<String>,
    /// Optional explicit public-relay fallback flag (used by temporary invite joins).
    #[serde(default)]
    pub use_public_relays: Option<bool>,
    /// Optional custom port forwarding rules carried from an invite link into a temporary session.
    #[serde(default)]
    pub custom_port_forwards: Vec<InvitePortForward>,
    /// Optional physical LAN subnets this device exposes into this room (`[[proxy_network]]`).
    #[serde(default)]
    pub proxy_networks: Vec<ProxyNetworkRule>,
    /// Optional explicit whitelist of remote RFC1918 LAN CIDRs accepted into this device's routing table.
    #[serde(default)]
    pub accept_routes: Vec<String>,
    /// Opt-in per-room WoL relay listener switch.
    #[serde(default)]
    pub allow_wol_relay: bool,
    /// Optional MAC allowlist enforced by the WoL relay listener (Pro mode).
    #[serde(default)]
    pub wol_allowed_macs: Option<Vec<String>>,
    /// Optional Pro-mode transport flags (strictly ignored when `settings.pro_mode == false`).
    #[serde(default)]
    pub enable_quic_proxy: bool,
    #[serde(default)]
    pub latency_first: bool,
    #[serde(default)]
    pub use_smoltcp: bool,
    #[serde(default)]
    pub listen_port: Option<u16>,
    /// Optional Pro-mode TUN MTU override (`1200..=1420`, None = EasyTier default 1380).
    #[serde(default)]
    pub mtu: Option<u16>,
    /// When true, disables UDP hole punching & P2P (`disable_p2p = true`, `disable_udp_hole_punching = true`)
    /// so traffic immediately falls back to reliable TCP relay nodes (protects against severe UDP P2P packet loss).
    #[serde(default)]
    pub force_relay: bool,
    /// When true, suppresses automatic UDP-loss relay fallback for this session (e.g. after user manually restores P2P).
    #[serde(default)]
    pub disable_auto_relay_fallback: bool,
    /// Internal runtime-only automatic client IP collision-avoidance override (never accepted from API JSON;
    /// preserved across Simple-mode hot-reloads unlike user-pinned `virtual_ip_override`).
    #[serde(skip)]
    pub auto_virtual_ip: Option<String>,
    /// Internal runtime-only Civilization VI game host IP override (separate from the room's
    /// network `host_virtual_ip_override` so redirecting Civ VI never alters unrelated No-TUN forwards).
    #[serde(skip)]
    pub civ6_host_ip_override: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ForceRelayRequest {
    pub force_relay: bool,
    #[serde(default)]
    pub session_id: Option<String>,
}

/// Request to restart (hot-reload) one specific live session without disturbing other concurrent rooms.
#[derive(Debug, Clone, Deserialize)]
pub struct RestartSessionRequest {
    pub session_id: String,
    #[serde(default)]
    pub expected_generation: Option<u64>,
}

/// Connected peer reported by EasyTier RPC (`easytier-cli -o json peer`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub hostname: String,
    pub virtual_ip: String,
    /// "local", "p2p", "relay", or "unknown"
    pub route_type: String,
    pub tunnel_proto: String,
    pub latency_ms: Option<f64>,
    pub loss_rate: Option<f64>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub nat_type: String,
    pub is_self: bool,
    /// True for EasyTier PublicServer_* relay nodes (not a game player).
    #[serde(default)]
    pub is_public_server: bool,
    /// Valid private RFC1918 CIDRs (`/12..=/32`) advertised by this peer via `[[proxy_network]]`.
    #[serde(default)]
    pub proxy_cidrs: Vec<String>,
}

/// A remote private LAN subnet or `/32` single device advertised by an online peer in the room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredRoute {
    pub cidr: String,
    pub peer_hostname: String,
    pub peer_ip: String,
    /// True if this CIDR overlaps with one of this device's own local physical NIC subnets.
    pub conflicts_local: bool,
    /// True if this CIDR is currently whitelisted in the session's `accept_routes`.
    pub accepted: bool,
}

/// Local OS ARP cache neighbor entry (zero-scan read-only helper for `/32` sharing & WoL MAC picking).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArpNeighbor {
    pub ip: String,
    pub mac: String,
}

/// Request to toggle a discovered remote route into the current session/room's `accept_routes`.
#[derive(Debug, Clone, Deserialize)]
pub struct ToggleAcceptRouteRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    pub cidr: String,
    pub accept: bool,
}

/// A game port-forwarding rule (used in No-TUN mode and shown as reference in TUN mode).
/// Scoped to a specific saved room via `room_id` (or ephemeral session in memory).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortForwardRule {
    pub id: String,
    pub name: String,
    pub protocol: PortProtocol,
    pub local_port: u16,
    pub remote_port: u16,
    pub enabled: bool,
    pub preset_id: Option<String>,
    #[serde(default)]
    pub room_id: Option<String>,
    /// Optional Pro-mode target IP inside the virtual LAN or routed subnet (None = room host IP).
    #[serde(default)]
    pub remote_ip: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddPortForwardRequest {
    pub name: String,
    pub protocol: PortProtocol,
    pub local_port: u16,
    pub remote_port: u16,
    #[serde(default)]
    pub preset_id: Option<String>,
    #[serde(default)]
    pub room_id: Option<String>,
    #[serde(default)]
    pub remote_ip: Option<String>,
}

/// Built-in or external JSON plugin preset for common LAN games.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GamePreset {
    pub id: String,
    pub name_zh: String,
    pub name_en: String,
    pub description_zh: String,
    pub description_en: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub ports: Vec<PresetPort>,
    #[serde(default)]
    pub broadcast_port: Option<u16>,
    #[serde(default)]
    pub requires_special_adapter: bool,
    #[serde(default)]
    pub is_external_plugin: bool,
}

fn default_category() -> String {
    "other".to_string()
}

/// Generic action exposed by a pluggable game protocol adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterActionSpec {
    pub id: String,
    pub label_zh: String,
    pub label_en: String,
}

/// Unified status summary for any registered special game protocol adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterSummary {
    pub id: String,
    pub name_zh: String,
    pub name_en: String,
    pub description_zh: String,
    pub description_en: String,
    pub enabled: bool,
    pub active_mode: String,
    pub status_text: String,
    pub actions: Vec<AdapterActionSpec>,
    /// Session ID currently owning this host-wide adapter (if enabled while connected).
    #[serde(default)]
    pub owner_session_id: Option<String>,
}

/// Request to test connectivity to a specific game port on a virtual LAN peer (usually the host).
#[derive(Debug, Clone, Deserialize)]
pub struct PortTestRequest {
    pub target_ip: String,
    pub port: u16,
    #[serde(default)]
    pub protocol: PortProtocol,
}

#[derive(Debug, Clone, Serialize)]
pub struct PortTestResponse {
    pub reachable: bool,
    /// Three-state probe verdict: `"reachable"` | `"unknown"` (UDP timeout / silent drop) | `"unreachable"`.
    pub status: String,
    pub latency_ms: Option<f64>,
    pub detail: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ContinuousPingRequest {
    pub target_ip: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub count: Option<u8>,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContinuousPingReport {
    pub target_ip: String,
    pub method: String,
    pub samples_ms: Vec<Option<f64>>,
    pub sent: u8,
    pub received: u8,
    pub loss_pct: f64,
    pub min_ms: Option<f64>,
    pub avg_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub route_type: Option<String>,
    pub tunnel_proto: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresetPort {
    pub protocol: PortProtocol,
    pub port: u16,
    pub label: String,
}

/// A live LAN game session sniffed automatically by the LAN discovery relay (e.g. MC Java random port).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedLanGame {
    pub game: String,
    pub motd: String,
    pub host_ip: String,
    pub remote_port: u16,
    #[serde(default)]
    pub local_proxy_port: Option<u16>,
    #[serde(default)]
    pub is_local: bool,
}

/// General-purpose LAN broadcast relay status (e.g. Minecraft UDP 4445 + auto random-port proxy).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BroadcastRelayStatus {
    pub enabled: bool,
    pub ports: Vec<u16>,
    #[serde(default)]
    pub bound_ports: Vec<u16>,
    #[serde(default)]
    pub failed_ports: Vec<u16>,
    pub forwarded_packets: u64,
    pub last_activity: String,
    #[serde(default)]
    pub detected_games: Vec<DetectedLanGame>,
    /// Session ID currently owning the host-wide UDP broadcast relay (if enabled).
    #[serde(default)]
    pub owner_session_id: Option<String>,
}

/// Latest GitHub Release check result for in-app update notifications and 1-click self-update.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    #[serde(default)]
    pub release_notes: String,
    #[serde(default)]
    pub download_url: String,
    #[serde(default)]
    pub release_url: String,
    #[serde(default)]
    pub asset_name: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub sha256_url: Option<String>,
    #[serde(default)]
    pub sig_url: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub checked_via: String,
}

/// Optional Civilization VI adapter status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Civ6AdapterState {
    pub enabled: bool,
    pub active_mode: String,
    pub game_running: bool,
    pub processes: Vec<String>,
    pub room_port_62900_ready: bool,
    pub session_port_62056_ready: bool,
    pub ephemeral_port_count: usize,
    pub target_host_ip: String,
    pub fake_host_ip: String,
    pub discovery_requests: u64,
    pub discovery_responses: u64,
    pub session_tx_packets: u64,
    pub session_rx_packets: u64,
    pub last_activity: String,
    /// Session ID currently owning the Civ VI adapter (if running).
    #[serde(default)]
    pub owner_session_id: Option<String>,
}

impl Default for Civ6AdapterState {
    fn default() -> Self {
        Self {
            enabled: false,
            active_mode: "inactive".to_string(),
            game_running: false,
            processes: Vec::new(),
            room_port_62900_ready: false,
            session_port_62056_ready: false,
            ephemeral_port_count: 0,
            target_host_ip: "10.144.144.1".to_string(),
            fake_host_ip: "127.0.127.1".to_string(),
            discovery_requests: 0,
            discovery_responses: 0,
            session_tx_packets: 0,
            session_rx_packets: 0,
            last_activity: "未启用（可选插件）".to_string(),
            owner_session_id: None,
        }
    }
}

/// Compact custom port forwarding entry embedded inside an invite link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvitePortForward {
    pub name: String,
    pub protocol: PortProtocol,
    pub local_port: u16,
    pub remote_port: u16,
}

/// Invite link payload encoded inside compact binary `lanlink://v1/<base64url>`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvitePayload {
    pub version: u8,
    pub room_name: String,
    pub room_secret: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub peer_uris: Vec<String>,
    /// When true, the joiner also connects to enabled public relays (in addition to any anchor/private `peer_uris`).
    #[serde(default = "default_true")]
    pub use_public_relays: bool,
    #[serde(default)]
    pub recommended_mode: NetworkMode,
    #[serde(default = "default_host_vip")]
    pub host_virtual_ip: String,
    /// Enabled built-in game preset IDs to sync on join (e.g. `["minecraft_java", "terraria"]`).
    #[serde(default)]
    pub game_presets: Vec<String>,
    /// Optional non-preset custom port forwarding rules configured on this room.
    #[serde(default)]
    pub custom_port_forwards: Vec<InvitePortForward>,
    /// Whether LAN broadcast relay should be enabled on join.
    #[serde(default)]
    pub broadcast_relay: bool,
    /// Optional custom UDP broadcast ports configured on the room.
    #[serde(default)]
    pub broadcast_ports: Vec<u16>,
    /// Optional Civilization VI adapter flag.
    #[serde(default)]
    pub civ6_addon_suggested: bool,
}

fn default_host_vip() -> String {
    "10.144.144.1".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerateInviteRequest {
    #[serde(default = "default_true")]
    pub include_secret: bool,
    #[serde(default = "default_true")]
    pub include_relays: bool,
    #[serde(default)]
    pub room_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerateInviteResponse {
    pub invite_code: String,
    pub payload: InvitePayload,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RotateRoomSecretResponse {
    pub room: RoomProfile,
    pub invite_code: String,
    pub reloaded: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ParseInviteRequest {
    pub invite_code: String,
}

/// Network diagnostic summary.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiagnosticReport {
    pub checked_at: Option<DateTime<Utc>>,
    pub has_public_ipv6: bool,
    pub local_ipv4s: Vec<String>,
    pub local_ipv6s: Vec<String>,
    pub stun_public_addr: Option<String>,
    pub nat_hint: String,
    pub easytier_found: bool,
    pub easytier_path: Option<String>,
    pub easytier_cli_found: bool,
    pub is_elevated_admin: bool,
    #[serde(default)]
    pub proxy_tun_detected: bool,
    /// True when system DNS returns Clash/Mihomo/sing-box Fake-IP (`198.18.0.0/15`) even without a local TUN adapter
    /// (typical of upstream router transparent proxies like OpenClash / ShellCrash / Nikki / PassWall).
    #[serde(default)]
    pub router_fake_ip_detected: bool,
    #[serde(default)]
    pub occupied_subnets: Vec<String>,
    #[serde(default)]
    pub log_file_path: Option<String>,
    pub notes: Vec<String>,
}

fn default_repeat_count() -> u32 {
    1
}

/// Structured log entry streamed to Flutter UI over WebSocket.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: u64,
    pub timestamp: DateTime<Utc>,
    pub level: String,
    pub source: String,
    pub message: String,
    #[serde(default = "default_repeat_count")]
    pub repeat_count: u32,
}

/// User preferences persisted to disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserSettings {
    pub nickname: String,
    pub preferred_mode: NetworkMode,
    pub enable_kcp: bool,
    pub theme_mode: String,
    pub seed_color_hex: String,
    pub language: String,
    /// Optional custom HTTP/HTTPS URL returning newline-separated EasyTier URIs or JSON list.
    #[serde(default)]
    pub relay_feed_url: String,
    /// True once the user has explicitly customized their nickname or dismissed the onboarding nudge.
    #[serde(default)]
    pub nickname_customized: bool,
    /// When true, closing the window while connected minimizes LanLink to the Windows system tray.
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// Optional desktop UI zoom factor (0.85..=1.25, default 1.0).
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f64,
    /// Legacy preference kept for config backward-compatibility; broadcast relay is now per-room and OFF by default.
    #[serde(default)]
    pub broadcast_relay_enabled: bool,
    /// Windows desktop auto-start on boot preference.
    #[serde(default)]
    pub auto_start_on_boot: bool,
    /// When true, Windows auto-start launches LanLink silently into the system tray.
    #[serde(default = "default_true")]
    pub auto_start_silent: bool,
    /// When true, Windows auto-start launches pure headless `lanlink-core` without Flutter GUI (~15 MB RAM).
    #[serde(default)]
    pub auto_start_headless: bool,
    /// Saved room IDs (up to 4) to automatically connect on Windows boot auto-start.
    #[serde(default)]
    pub auto_start_room_ids: Vec<String>,
    /// UI & runtime mode: `false` = Simple Multiplayer (ignores all Pro overrides for guaranteed clean defaults),
    /// `true` = Pro Networking (enables subnet routing, WoL, Windows service, static IP, multi-target forwards, transport tuning).
    #[serde(default)]
    pub pro_mode: bool,
    /// Pro-mode transport: enable EasyTier QUIC proxy (lower jitter on 5G/lossy networks).
    #[serde(default)]
    pub enable_quic_proxy: bool,
    /// Pro-mode transport: prefer lowest-latency route (allows faster relays to beat slow/throttled
    /// cross-ISP P2P and prevents OSPF arbitrary tie-breaking across multiple equal-hop relays).
    #[serde(default = "default_true")]
    pub latency_first: bool,
    /// Pro-mode transport: force user-space TCP/IP stack (`use_smoltcp`); also auto-enabled when sharing `proxy_networks`.
    #[serde(default)]
    pub use_smoltcp: bool,
    /// Pro-mode transport: optional fixed EasyTier listener port (1024..=65535) for direct IPv4/IPv6 port-forwarded anchor.
    #[serde(default)]
    pub listen_port: Option<u16>,
    /// Pro-mode transport: optional TUN MTU override (`1200..=1420`; `None` = auto/EasyTier default 1380).
    #[serde(default)]
    pub mtu: Option<u16>,
}

/// Real-time OS auto-start registration status (Windows Registry / Task Scheduler).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AutoStartStatus {
    pub supported: bool,
    pub enabled: bool,
    /// `"none"`, `"registry"`, or `"task_scheduler"` (elevated `/RL HIGHEST` for zero-UAC TUN auto-connect).
    pub mode: String,
    #[serde(default)]
    pub headless: bool,
    #[serde(default)]
    pub registered_exe: Option<String>,
    #[serde(default)]
    pub current_exe: Option<String>,
    #[serde(default)]
    pub path_mismatch: bool,
    #[serde(default)]
    pub needs_elevation_for_tun: bool,
}

/// Real-time Windows Service (`LanLinkService`) & headless background core status.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WindowsServiceStatus {
    pub supported: bool,
    pub installed: bool,
    pub running: bool,
    /// True when the currently connected core instance itself is running inside Windows SCM (`--service`).
    pub active_in_this_core: bool,
    /// `"managed"` (GUI child), `"headless"` (detached user daemon), or `"service"` (Windows Service).
    pub run_mode: String,
    #[serde(default)]
    pub installed_version: Option<String>,
    #[serde(default)]
    pub version_mismatch: bool,
    /// True when required binaries/DLLs (e.g. `Packet.dll`, `wintun.dll`) are missing from service bin dir.
    #[serde(default)]
    pub needs_repair: bool,
    /// Names of missing files inside `C:\ProgramData\LanLink\service\bin\` when `needs_repair` is true.
    #[serde(default)]
    pub missing_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateAutoStartRequest {
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub silent: bool,
    #[serde(default)]
    pub headless: bool,
    #[serde(default)]
    pub room_ids: Vec<String>,
    #[serde(default)]
    pub prefer_elevated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InstallServiceRequest {
    #[serde(default)]
    pub auto_start_room_ids: Option<Vec<String>>,
}

fn default_ui_scale() -> f64 {
    1.0
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            nickname: default_hostname(),
            preferred_mode: NetworkMode::Tun,
            enable_kcp: false,
            theme_mode: "system".to_string(),
            seed_color_hex: "#1A73E8".to_string(),
            language: "zh".to_string(),
            relay_feed_url: String::new(),
            nickname_customized: false,
            close_to_tray: true,
            ui_scale: 1.0,
            broadcast_relay_enabled: false,
            auto_start_on_boot: false,
            auto_start_silent: true,
            auto_start_headless: false,
            auto_start_room_ids: Vec::new(),
            pro_mode: false,
            enable_quic_proxy: false,
            latency_first: true,
            use_smoltcp: false,
            listen_port: None,
            mtu: None,
        }
    }
}

fn is_machine_default_hostname(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    let upper = trimmed.to_ascii_uppercase();
    upper == "PLAYER"
        || upper.starts_with("DESKTOP-")
        || upper.starts_with("LAPTOP-")
        || upper.starts_with("WIN-")
        || upper.starts_with("PC-")
}

/// Generate a friendly, high-entropy random Chinese multiplayer nickname (~518k combinations)
/// so first-time users never expose raw `DESKTOP-XXXX` machine hostnames in friends' rooms.
pub fn generate_random_friendly_nickname() -> String {
    use rand::Rng;
    const ADJS: &[&str] = &[
        "星海", "极光", "暗夜", "疾风", "量子", "像素", "霜月", "赤焰",
        "微光", "碧落", "云端", "苍穹", "幻影", "轻舟", "深空", "晨曦",
        "银翼", "雷鸣", "霓虹", "落日", "晴空", "琥珀", "幽蓝", "跃迁",
    ];
    const NOUNS: &[&str] = &[
        "旅人", "领航员", "开拓者", "游侠", "建筑师", "探险家", "指挥官", "追风客",
        "骑士", "工匠", "舰长", "信使", "猎手", "智者", "守望者", "学者",
        "玩家", "队友", "先锋", "行者", "极客", "车手", "画师", "猫头鹰",
    ];
    let mut rng = rand::thread_rng();
    let adj = ADJS[rng.gen_range(0..ADJS.len())];
    let noun = NOUNS[rng.gen_range(0..NOUNS.len())];
    let num: u16 = rng.gen_range(100..=999);
    format!("{adj}{noun}{num}")
}

fn default_hostname() -> String {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    let trimmed = host.trim();
    if is_machine_default_hostname(trimmed) {
        generate_random_friendly_nickname()
    } else {
        trimmed.to_string()
    }
}

/// Active session metadata visible in the UI snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ActiveSessionInfo {
    /// Stable runtime ID for this active session slot (empty when disconnected).
    #[serde(default)]
    pub session_id: String,
    /// Optional saved RoomProfile ID backing this session.
    #[serde(default)]
    pub room_id: Option<String>,
    /// Friendly display label for this session (saved room label or temporary room label).
    #[serde(default)]
    pub label: String,
    /// Virtual TUN adapter name assigned to this session (e.g. `LanLink`, `LanLink-2`).
    #[serde(default)]
    pub dev_name: String,
    /// Per-room LAN broadcast relay toggle state for this session.
    #[serde(default)]
    pub broadcast_relay: bool,
    /// Per-room Civilization VI protocol adapter toggle state for this session.
    #[serde(default)]
    pub civ6_addon: bool,
    /// Shared physical LAN subnets exposed by this device in this session (`[[proxy_network]]`).
    #[serde(default)]
    pub proxy_networks: Vec<ProxyNetworkRule>,
    /// Explicitly whitelisted remote private LAN CIDRs accepted in this session.
    #[serde(default)]
    pub accept_routes: Vec<String>,
    /// Whether this session is actively listening for signed WoL relay requests on its virtual IP.
    #[serde(default)]
    pub allow_wol_relay: bool,
    /// Remote private LAN subnets / `/32` single devices currently advertised by online peers in this room.
    #[serde(default)]
    pub discovered_routes: Vec<DiscoveredRoute>,
    pub status: SessionStatus,
    pub role: RoomRole,
    pub mode: NetworkMode,
    pub nickname: String,
    pub room_name: String,
    pub virtual_ip: String,
    pub host_virtual_ip: String,
    pub peer_uris: Vec<String>,
    pub enable_kcp: bool,
    pub started_at: Option<DateTime<Utc>>,
    pub error_message: Option<String>,
    #[serde(default)]
    pub connected_relay_name: Option<String>,
    #[serde(default)]
    pub connected_relay_rtt_ms: Option<f64>,
    #[serde(default)]
    pub total_rx_bytes: u64,
    #[serde(default)]
    pub total_tx_bytes: u64,
    /// True if LanLink automatically shifted away from the requested/default subnet due to a conflict.
    #[serde(default)]
    pub subnet_avoided_conflict: bool,
    /// Non-null when settings/nodes changed mid-session and a quick reconnect is needed to apply them.
    #[serde(default)]
    pub config_dirty_reason: Option<String>,
    /// Non-null when another player in the room has the same virtual IP (e.g. two hosts both on .1).
    #[serde(default)]
    pub ip_conflict_warning: Option<String>,
    /// True when this session is currently forcing reliable TCP relay mode (auto-triggered on severe UDP P2P loss or manually toggled).
    #[serde(default)]
    pub force_relay: bool,
    /// Human-readable reason explaining why relay fallback was activated (if any).
    #[serde(default)]
    pub force_relay_reason: Option<String>,
    /// Monotonic engine instance generation for this session (increments on every reload/restart).
    #[serde(default)]
    pub engine_generation: u64,
    /// Effective TUN MTU configured for this session (None = default 1380).
    #[serde(default)]
    pub effective_mtu: Option<u16>,
}

/// Summary of an individual live session in multi-connect mode (Desktop supports up to 4 concurrent rooms).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveSessionEntry {
    pub session_id: String,
    #[serde(default)]
    pub room_id: Option<String>,
    pub label: String,
    #[serde(default)]
    pub is_ephemeral: bool,
    pub session: ActiveSessionInfo,
    pub peers: Vec<PeerInfo>,
}

/// Complete state snapshot sent on `/api/v1/snapshot` and pushed over `/api/v1/ws`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub core_version: String,
    /// Mirrors the currently focused session (or disconnected default when no room is active).
    pub session: ActiveSessionInfo,
    /// Mirrors the currently focused session's peers.
    pub peers: Vec<PeerInfo>,
    /// All active concurrent sessions (1 on single-connect / Android; up to 4 on Desktop multi-connect).
    #[serde(default)]
    pub sessions: Vec<ActiveSessionEntry>,
    /// Currently focused session ID shown in the Live Room page.
    #[serde(default)]
    pub focused_session_id: Option<String>,
    /// True on desktop platforms where concurrent multi-room connection is supported.
    #[serde(default)]
    pub supports_multi_session: bool,
    pub relays: Vec<RelayNode>,
    pub rooms: Vec<RoomProfile>,
    pub active_room_id: Option<String>,
    pub port_forwards: Vec<PortForwardRule>,
    pub broadcast_relay: BroadcastRelayStatus,
    pub civ6: Civ6AdapterState,
    #[serde(default)]
    pub adapters: Vec<AdapterSummary>,
    pub diagnostics: DiagnosticReport,
    #[serde(default)]
    pub auto_start: AutoStartStatus,
    #[serde(default)]
    pub service_status: WindowsServiceStatus,
    pub settings: UserSettings,
    #[serde(default)]
    pub update_info: Option<UpdateInfo>,
    pub recent_logs: Vec<LogEntry>,
}

/// Real-time update download progress pushed over `/api/v1/ws`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub mirror: String,
    pub stage: String,
    #[serde(default)]
    pub speed_bps: Option<u64>,
}

/// Returns true if `s` contains ASCII/Unicode control characters or invisible/spoofing format
/// characters (such as BiDi override `U+202E`, zero-width space `U+200B`, BOM `U+FEFF`).
pub fn has_forbidden_control_or_format_chars(s: &str) -> bool {
    s.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{2069}'
                    | '\u{FEFF}'
            )
    })
}

/// Truncate a string cleanly at a Unicode scalar boundary to at most `max_chars` characters.
pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Incoming authenticated peer poke event forwarded over WebSocket.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PokeEvent {
    pub session_id: String,
    pub room_label: String,
    pub from_nickname: String,
    pub from_ip: String,
    pub timestamp: DateTime<Utc>,
}

/// Request to nudge/poke an online peer inside an active TUN session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PokePeerRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    pub target_ip: String,
}

/// WebSocket envelope sent from Rust core to Flutter client.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsEvent {
    Snapshot { data: Box<AppSnapshot> },
    Log { entry: LogEntry },
    UpdateProgress { progress: UpdateProgress },
    Poke { event: PokeEvent },
}
