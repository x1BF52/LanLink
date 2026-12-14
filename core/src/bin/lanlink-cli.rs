use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use lanlink_core::backup::{ExportBackupResponse, ImportBackupResponse};
use lanlink_core::config::decode_invite;
use lanlink_core::easytier::discover_easytier_binaries;
use lanlink_core::models::{
    has_forbidden_control_or_format_chars, AddPortForwardRequest, AppSnapshot, GamePreset,
    GenerateInviteRequest, GenerateInviteResponse, NetworkMode, PokePeerRequest, PortProtocol,
    ProxyNetworkRule, RoomProfile, RoomProfileInput, RoomRole, SessionStatus, StartSessionRequest,
    UserSettings, WakeWolRequest, WakeWolResponse, WolDevice, WsEvent,
};
#[cfg(all(unix, not(target_os = "android")))]
use lanlink_core::network::is_elevated_admin;
use lanlink_core::state::AppState;

const DEFAULT_DAEMON_PORT: u16 = 17890;
#[cfg(unix)]
const RELEASE_MIRROR_PREFIXES: &[&str] = &[
    "",
    "https://edgeone.gh-proxy.com/",
    "https://gh-proxy.com/",
    "https://hk.gh-proxy.com/",
    "https://ghfast.top/",
];

// ============================================================================
// CLI Arguments & Subcommands (233boy-style short commands + interactive panel)
// ============================================================================

#[derive(Debug, Parser)]
#[command(
    name = "lanlink",
    version,
    about = "LanLink 轻量级命令行管理脚本（后台常驻不断线 · 支持一键开房/加房/多连/私服中继/加密备份）",
    after_help = "常用快捷命令:\n  lanlink                 打开交互管理面板（退出不断线）\n  lanlink host            后台一键开房并打印邀请口令\n  lanlink join <口令>      粘贴微信/QQ 邀请口令后台加入（自动开机自连）\n  lanlink url             打印当前房间邀请口令\n  lanlink status          查看运行状态、虚拟 IP 与在线人数\n  lanlink peers           查看在线成员直连/中继与延迟\n  lanlink subnet          配置局域网单机(/32)或子网路由网关\n  lanlink wol             配置 WoL 代发或远程唤醒主机\n  lanlink relay-server    一键部署 VPS 私有中继服务器 (start|stop|status|url|log)\n  lanlink backup          口令加密配置导出与跨设备迁移 (export|import)\n  lanlink stop            断开当前联机（加 --daemon 同时停止后台服务）\n  lanlink log [-f]        查看/实时跟踪后台日志\n  lanlink update          一键在线更新\n  lanlink uninstall       一键卸载"
)]
struct CliArgs {
    /// 自定义配置与数据存储目录
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,

    /// 自定义 easytier-core / easytier-cli 所在目录
    #[arg(long, global = true)]
    easytier_dir: Option<PathBuf>,

    /// [兼容旧版] 前台临时房主模式（Ctrl+C 断开退出；推荐改用 `lanlink host` 后台常驻）
    #[arg(long, conflicts_with = "join")]
    host: bool,

    /// [兼容旧版] 前台口令加房模式（Ctrl+C 断开退出；推荐改用 `lanlink join <口令>` 后台常驻）
    #[arg(long, value_name = "INVITE", conflicts_with = "host")]
    join: Option<String>,

    /// [兼容旧版] 配合 `--join` 手动指定房间密码
    #[arg(long, value_name = "PASSWORD")]
    secret: Option<String>,

    /// [兼容旧版] 配合 `--host` / `--join` 指定网络模式（tun 或 no-tun）
    #[arg(long, value_parser = ["tun", "no-tun", "no_tun"])]
    mode: Option<String>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// 打开彩色交互管理面板（直接输入 `lanlink` 即可）
    Menu,

    /// 后台一键开房并打印邀请口令（关闭 SSH 不断线）
    #[command(visible_aliases = ["add", "h"])]
    Host {
        /// 网络模式（tun 虚拟局域网 / no-tun 免权限端口隧道）
        #[arg(long, short = 'm', value_parser = ["tun", "no-tun", "no_tun"])]
        mode: Option<String>,
        /// 自定义房间显示名称（指定时自动新建或复用同名房间）
        #[arg(long, short = 'n')]
        name: Option<String>,
        /// 指定固定房间号（适合 NAS / Docker 幂等部署，需配合 --room-secret）
        #[arg(long)]
        room_name: Option<String>,
        /// 指定固定房间密码（配合 --room-name 使用）
        #[arg(long)]
        room_secret: Option<String>,
        /// 指定本机固定虚拟 IP（例如 10.144.144.1，自动启用专业组网）
        #[arg(long)]
        virtual_ip: Option<String>,
        /// 额外指定自定义节点 URI（可多次传入，例如 --peer tcp://1.2.3.4:11010）
        #[arg(long = "peer")]
        peers: Vec<String>,
        /// 不使用内置公共中继节点（仅使用 --peer 指定的私有中继）
        #[arg(long)]
        no_public_relays: bool,
        /// 强制新建一个常用房间，不复用现有默认房主房间
        #[arg(long)]
        new: bool,
        /// 临时房间（不保存到常用列表）
        #[arg(long)]
        temp: bool,
        /// 与当前已连接房间同时并发多连（最多 4 房）
        #[arg(long, short = 'c')]
        concurrent: bool,
    },

    /// 解析并加入邀请口令（自动保存，支持开机自连）
    #[command(visible_alias = "j")]
    Join {
        /// 邀请口令（lanlink://v1/...）或整条微信/QQ 聊天分享消息
        invite: String,
        /// 覆盖邀请推荐网络模式（tun / no-tun）
        #[arg(long, short = 'm', value_parser = ["tun", "no-tun", "no_tun"])]
        mode: Option<String>,
        /// 加入不含密码的口令时，手动传入房间密码
        #[arg(long, short = 's')]
        secret: Option<String>,
        /// 自定义本地保存的房间名称
        #[arg(long, short = 'n')]
        name: Option<String>,
        /// 仅临时加入，不保存到常用房间列表
        #[arg(long)]
        temp: bool,
        /// 与当前已连接房间同时并发多连
        #[arg(long, short = 'c')]
        concurrent: bool,
    },

    /// 打印当前房间的邀请口令与一键分享文案
    #[command(visible_aliases = ["u", "invite"])]
    Url {
        /// 指定房间 ID（不填则为当前活跃或默认房间）
        #[arg(long)]
        room_id: Option<String>,
        /// 仅生成不含密码的公开口令
        #[arg(long)]
        no_secret: bool,
    },

    /// 查看后台服务、活跃房间、虚拟 IP 与网络诊断概览
    #[command(visible_aliases = ["s", "info"])]
    Status,

    /// 查看当前活跃房间的在线成员（IP / 直连或中继 / 延迟 / 流量）
    #[command(visible_alias = "p")]
    Peers,

    /// 列出已保存的常用房间
    #[command(visible_aliases = ["ls", "list"])]
    Rooms,

    /// 启动默认房间或指定序号/ID 的已保存房间
    Start {
        /// 可选：房间序号（从 1 开始）、房间 ID 或房间名称
        target: Option<String>,
        /// 与当前房间并发多连
        #[arg(long, short = 'c')]
        concurrent: bool,
    },

    /// 断开联机（默认断开全部房间；加 --daemon 同时停止后台服务）
    Stop {
        /// 仅断开当前焦点房间（多连时保留其他房间）
        #[arg(long)]
        current: bool,
        /// 同时关闭后台守护进程（systemd 或后台常驻进程）
        #[arg(long)]
        daemon: bool,
    },

    /// 重启当前活跃房间（加 --daemon 重启整个后台服务并自动重连）
    #[command(visible_alias = "r")]
    Restart {
        /// 重启后台守护进程本身
        #[arg(long)]
        daemon: bool,
    },

    /// 公共节点查看、测速与一键同步（lanlink relays [list|ping|sync]）
    #[command(visible_aliases = ["node", "nodes"])]
    Relays {
        /// 子动作: list（默认）/ ping（全节点测速）/ sync（同步最新社区节点）
        #[arg(default_value = "list")]
        action: String,
    },

    /// 局域网子网路由网关配置（分享本机物理网段 / 放行远端私有网段）
    #[command(visible_aliases = ["route", "routes"])]
    Subnet {
        /// 分享本机物理局域网网段（例如 192.168.1.0/24）
        #[arg(long)]
        share: Option<String>,
        /// 配合 --share 使用的防冲突映射网段（例如 10.200.1.0/24）
        #[arg(long)]
        map: Option<String>,
        /// 显式放行远端私有局域网网段进入本机路由表（禁止 0.0.0.0/0）
        #[arg(long)]
        accept: Option<String>,
        /// 清空当前房间的子网分享与远端放行路由
        #[arg(long)]
        clear: bool,
        /// 指定房间 ID（不填则操作当前活跃/默认房间）
        #[arg(long)]
        room: Option<String>,
    },

    /// 签名远程唤醒（WoL 魔术包代发开关 / 远程唤醒主机 / 管理唤醒设备）
    Wol {
        /// 开启或关闭本机在当前房间的 WoL 代发服务（on / off）
        #[arg(long, value_parser = ["on", "off"])]
        relay: Option<String>,
        /// 远程唤醒指定 MAC 地址（例如 AA:BB:CC:DD:EE:FF）
        #[arg(long)]
        wake: Option<String>,
        /// 指定代发节点虚拟 IP（默认使用房主 IP；填本机 IP 则直接本机广播）
        #[arg(long)]
        via: Option<String>,
        /// 保存一台常用唤醒设备（需同时提供 --mac）
        #[arg(long)]
        add: Option<String>,
        /// 配合 --add 使用的设备 MAC 地址
        #[arg(long)]
        mac: Option<String>,
        /// 指定房间 ID（不填则操作当前活跃/默认房间）
        #[arg(long)]
        room: Option<String>,
    },

    /// VPS 私有中继服务器一键部署（纯中继无 TUN · 支持房间白名单 / 仅打洞 / 带宽限速）
    #[command(name = "relay-server", visible_alias = "relay")]
    RelayServer {
        /// 子动作: status（默认）/ start / stop / url / log
        #[arg(default_value = "status")]
        action: String,
        /// 监听端口（TCP + UDP，默认 11010）
        #[arg(long, short = 'p', default_value_t = 11010)]
        port: u16,
        /// 允许中继的房间名白名单（空格或逗号分隔，支持通配符如 "home-* game-*"）
        #[arg(long, short = 'w')]
        whitelist: Option<String>,
        /// 允许所有房间中继（等价于白名单 "*"；建议同时配置 --mbps-limit 防止带宽滥用）
        #[arg(long)]
        public: bool,
        /// 仅协助 P2P 打洞与节点发现，不转发任何数据流量（最省 VPS 流量）
        #[arg(long)]
        rpc_only: bool,
        /// 外网中继带宽上限（单位 Mbps，例如 --mbps-limit 20）
        #[arg(long)]
        mbps_limit: Option<u64>,
        /// 允许转发外网房间的 KCP 弱网加速包
        #[arg(long)]
        kcp_relay: bool,
        /// 同时监听 IPv6（[::]:PORT）
        #[arg(long)]
        ipv6: bool,
        /// 生成客户端节点地址时使用的公网 IP 或域名
        #[arg(long)]
        host: Option<String>,
        /// 前台直接运行 easytier-core（供 systemd / procd / Docker 容器调用）
        #[arg(long)]
        foreground: bool,
    },

    /// 口令加密配置备份与跨设备一键迁移（支持 Windows / Android / Linux / Docker 互通）
    #[command(visible_alias = "bak")]
    Backup {
        /// 子动作: export（导出加密备份）/ import（导入恢复）
        action: String,
        /// 导出输出文件路径或导入 .llbak 文件路径
        #[arg(long, short = 'f')]
        file: Option<PathBuf>,
        /// 导入时直接传入 LLBAK1:... 加密文本
        #[arg(long)]
        blob: Option<String>,
        /// 备份加密/解密口令（也可通过环境变量 LANLINK_BACKUP_PASSPHRASE 传入）
        #[arg(long, short = 'p')]
        passphrase: Option<String>,
        /// 导入时覆盖现有房间与自定义节点（默认合并导入，自动去重）
        #[arg(long)]
        replace: bool,
        /// 合并导入时同时恢复昵称、主题和专业组网偏好
        #[arg(long)]
        apply_settings: bool,
        /// 导出时直接向标准输出打印 LLBAK1:... 密文而不写文件
        #[arg(long)]
        stdout: bool,
    },

    /// 修改常用运行参数（昵称 / 专业组网模式 / 传输调优，适合脚本与 Docker 自动化）
    Config {
        /// 设置联机昵称
        #[arg(long)]
        nickname: Option<String>,
        /// 开启或关闭专业组网模式（on / off）
        #[arg(long, value_parser = ["on", "off"])]
        pro_mode: Option<String>,
        /// 开启或关闭 KCP 弱网加速（on / off）
        #[arg(long, value_parser = ["on", "off"])]
        kcp: Option<String>,
        /// 开启或关闭 QUIC 代理（on / off，需专业模式）
        #[arg(long, value_parser = ["on", "off"])]
        quic: Option<String>,
        /// 开启或关闭延迟优先路由（on / off，需专业模式）
        #[arg(long, value_parser = ["on", "off"])]
        latency_first: Option<String>,
        /// 添加一条自定义中继节点 URI（例如 tcp://1.2.3.4:11010）
        #[arg(long)]
        add_relay: Option<String>,
    },

    /// 查看或实时跟踪后台运行日志
    #[command(visible_alias = "logs")]
    Log {
        /// 显示最近多少条日志
        #[arg(short = 'n', long, default_value_t = 30)]
        lines: usize,
        /// 实时持续跟踪日志输出（Ctrl+C 退出查看，不影响后台联机）
        #[arg(short = 'f', long)]
        follow: bool,
    },

    /// 一键在线升级 LanLink（保留全部房间配置）
    #[command(visible_alias = "up")]
    Update {
        /// 可选：升级到指定 Release 标签（如 v0.9.1）
        version: Option<String>,
    },

    /// 一键卸载 LanLink
    Uninstall {
        /// 卸载时保留配置与房间数据目录
        #[arg(long)]
        keep_data: bool,
    },

    /// 运行本地后台守护进程（由 systemd 或 lanlink 自动拉起）
    Daemon {
        /// 监听本机端口（仅绑定 127.0.0.1）
        #[arg(long, default_value_t = DEFAULT_DAEMON_PORT)]
        port: u16,
        /// 启动后自动重连上次关机/重启前处于运行状态的已保存房间
        #[arg(long)]
        auto_reconnect: bool,
    },
}

// ============================================================================
// Terminal Styling & Formatting Helpers
// ============================================================================

#[derive(Clone, Copy)]
struct Palette {
    reset: &'static str,
    bold: &'static str,
    dim: &'static str,
    green: &'static str,
    cyan: &'static str,
    yellow: &'static str,
    red: &'static str,
    magenta: &'static str,
}

impl Palette {
    fn detect() -> Self {
        let color_ok = io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        if color_ok {
            Self {
                reset: "\x1b[0m",
                bold: "\x1b[1m",
                dim: "\x1b[90m",
                green: "\x1b[32m",
                cyan: "\x1b[36m",
                yellow: "\x1b[33m",
                red: "\x1b[31m",
                magenta: "\x1b[35m",
            }
        } else {
            Self {
                reset: "",
                bold: "",
                dim: "",
                green: "",
                cyan: "",
                yellow: "",
                red: "",
                magenta: "",
            }
        }
    }

    fn ok(&self, msg: &str) {
        println!("{}[OK]{} {}", self.green, self.reset, msg);
    }

    fn info(&self, msg: &str) {
        println!("{}[INFO]{} {}", self.cyan, self.reset, msg);
    }

    fn warn(&self, msg: &str) {
        println!("{}[WARN]{} {}", self.yellow, self.reset, msg);
    }

    fn err(&self, msg: &str) {
        eprintln!("{}[ERR]{} {}", self.red, self.reset, msg);
    }
}

/// Strips ANSI escapes, control characters, and BiDi/zero-width spoofing codepoints
/// before printing any untrusted peer hostname, room label, relay name, or log message.
fn sanitize_for_terminal(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if matches!(chars.peek(), Some('[')) {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            } else if matches!(chars.peek(), Some(']')) {
                chars.next();
                while let Some(next) = chars.next() {
                    if next == '\x07' || (next == '\x1b' && matches!(chars.peek(), Some('\\'))) {
                        if next == '\x1b' {
                            chars.next();
                        }
                        break;
                    }
                }
            }
            continue;
        }
        if c.is_control() || has_forbidden_control_or_format_chars(&c.to_string()) {
            continue;
        }
        out.push(c);
    }
    out
}

fn parse_mode_flag(raw: &str) -> NetworkMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "no-tun" | "no_tun" | "notun" => NetworkMode::NoTun,
        _ => NetworkMode::Tun,
    }
}

fn mode_label(mode: NetworkMode) -> &'static str {
    match mode {
        NetworkMode::Tun => "虚拟局域网 (TUN)",
        NetworkMode::NoTun => "免权限端口隧道 (No-TUN)",
    }
}

fn mode_short(mode: NetworkMode) -> &'static str {
    match mode {
        NetworkMode::Tun => "TUN",
        NetworkMode::NoTun => "No-TUN",
    }
}

fn role_label(role: RoomRole) -> &'static str {
    match role {
        RoomRole::Host => "房主",
        RoomRole::Client => "加入者",
    }
}

fn status_label(status: SessionStatus) -> &'static str {
    match status {
        SessionStatus::Disconnected => "未连接",
        SessionStatus::Starting => "正在连接",
        SessionStatus::Connected => "已连接",
        SessionStatus::Error => "异常",
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Extract `lanlink://v1/...` token from pasted share text or raw code.
fn extract_invite_token(raw: &str) -> Option<String> {
    let idx = raw.find("lanlink://v1/")?;
    let rest = &raw[idx..];
    let end = rest
        .find(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '）' | '】')
        })
        .unwrap_or(rest.len());
    let token = rest[..end].trim();
    if token.len() > "lanlink://v1/".len() {
        Some(token.to_string())
    } else {
        None
    }
}

fn format_cli_error(err: &str) -> String {
    let clean = sanitize_for_terminal(err);
    #[cfg(all(unix, not(target_os = "android")))]
    if clean.contains("Operation not permitted")
        || clean.contains("Permission denied")
        || clean.contains("TUN")
    {
        return format!(
            "{clean}\n[Linux 提示] TUN 模式需要 root 或 CAP_NET_ADMIN 权限：请使用 `sudo lanlink`，或改用免权限模式 `--mode no-tun`。"
        );
    }
    clean
}

fn check_linux_tun_hint(mode: NetworkMode, pal: Palette) {
    #[cfg(all(unix, not(target_os = "android")))]
    if mode == NetworkMode::Tun && !is_elevated_admin() {
        pal.warn("当前为非 root 用户：TUN 模式需要 root 或 CAP_NET_ADMIN 权限（如失败可用 `sudo lanlink` 或 `--mode no-tun`）。");
    }
    #[cfg(not(all(unix, not(target_os = "android"))))]
    let _ = (mode, pal);
}

fn prompt_sync(prompt: &str) -> io::Result<Option<String>> {
    print!("{prompt}");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let n = io::stdin().read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(line.trim().to_string()))
}

fn press_enter_to_continue(pal: Palette) {
    if io::stdin().is_terminal() {
        print!("\n{}按 Enter 键返回主菜单...{}", pal.dim, pal.reset);
        let _ = io::stdout().flush();
        let mut buf = String::new();
        let _ = io::stdin().read_line(&mut buf);
    }
}

// ============================================================================
// Data Directory, Daemon Metadata & Auto-Reconnect Persistence
// ============================================================================

#[cfg(all(unix, not(target_os = "android")))]
fn is_unix_root() -> bool {
    is_elevated_admin()
}

fn default_cli_data_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("LANLINK_DATA_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(all(unix, not(target_os = "android")))]
    if is_unix_root() {
        return PathBuf::from("/etc/lanlink");
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("lanlink");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".config").join("lanlink");
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("LanLink");
        }
    }
    PathBuf::from(".lanlink-data")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DaemonMeta {
    pid: u32,
    port: u16,
    token: String,
    version: String,
    started_at: String,
}

fn daemon_meta_path(data_dir: &Path) -> PathBuf {
    data_dir.join("daemon.json")
}

fn daemon_log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("daemon.log")
}

fn autostart_rooms_path(data_dir: &Path) -> PathBuf {
    data_dir.join("autostart_rooms.json")
}

fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("无法创建目录 {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn write_private_file_atomic(path: &Path, content: &[u8]) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("lanlink");
    let tmp = parent.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4()));
    {
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = opts
            .open(&tmp)
            .map_err(|e| format!("写入 {} 失败: {e}", tmp.display()))?;
        if let Err(e) = file.write_all(content) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("写入 {} 失败: {e}", tmp.display()));
        }
        let _ = file.sync_all();
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("替换 {} 失败: {e}", path.display()));
    }
    Ok(())
}

#[cfg(unix)]
struct DaemonLockGuard {
    _file: fs::File,
}

#[cfg(unix)]
fn acquire_daemon_lock(data_dir: &Path) -> Result<DaemonLockGuard, String> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    let lock_path = data_dir.join("daemon.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&lock_path)
        .map_err(|e| format!("打开守护进程锁文件失败: {e}"))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        return Err("另一个 LanLink 守护进程正在运行或启动中".to_string());
    }
    Ok(DaemonLockGuard { _file: file })
}

fn read_daemon_meta(data_dir: &Path) -> Option<DaemonMeta> {
    let raw = fs::read_to_string(daemon_meta_path(data_dir)).ok()?;
    serde_json::from_str::<DaemonMeta>(&raw).ok()
}

fn read_autostart_rooms(data_dir: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(autostart_rooms_path(data_dir)) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default()
}

fn write_autostart_rooms(data_dir: &Path, room_ids: &[String]) {
    if let Ok(json) = serde_json::to_vec_pretty(room_ids) {
        let _ = write_private_file_atomic(&autostart_rooms_path(data_dir), &json);
    }
}

fn generate_random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[cfg(all(unix, not(target_os = "android")))]
fn has_systemd_unit() -> bool {
    Path::new("/run/systemd/system").is_dir()
        && Path::new("/etc/systemd/system/lanlink.service").is_file()
}

#[cfg(all(unix, not(target_os = "android")))]
fn has_procd_init() -> bool {
    Path::new("/sbin/procd").exists() && Path::new("/etc/init.d/lanlink").is_file()
}

fn is_systemd_active() -> bool {
    #[cfg(all(unix, not(target_os = "android")))]
    {
        if !has_systemd_unit() {
            return false;
        }
        Command::new("systemctl")
            .args(["is-active", "--quiet", "lanlink"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(all(unix, not(target_os = "android"))))]
    {
        false
    }
}

fn is_procd_active() -> bool {
    #[cfg(all(unix, not(target_os = "android")))]
    {
        if !has_procd_init() {
            return false;
        }
        Command::new("/etc/init.d/lanlink")
            .arg("running")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(all(unix, not(target_os = "android"))))]
    {
        false
    }
}

// ============================================================================
// Daemon HTTP Client (talks to background `lanlink daemon` on 127.0.0.1)
// ============================================================================

struct DaemonClient {
    base_url: String,
    token: String,
    pid: u32,
    agent: ureq::Agent,
}

impl DaemonClient {
    fn from_meta(meta: &DaemonMeta) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(3))
            .timeout_read(Duration::from_secs(45))
            .timeout_write(Duration::from_secs(10))
            .build();
        Self {
            base_url: format!("http://127.0.0.1:{}", meta.port),
            token: meta.token.clone(),
            pid: meta.pid,
            agent,
        }
    }

    fn try_connect(data_dir: &Path) -> Option<Self> {
        let meta = read_daemon_meta(data_dir)?;
        let quick_agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(800))
            .timeout_read(Duration::from_millis(1500))
            .build();
        let url = format!("http://127.0.0.1:{}/api/v1/snapshot", meta.port);
        let ok = quick_agent
            .get(&url)
            .set("X-LanLink-Token", &meta.token)
            .call()
            .is_ok();
        if ok {
            Some(Self::from_meta(&meta))
        } else {
            None
        }
    }

    fn ensure_running(
        data_dir: &Path,
        easytier_dir: Option<&Path>,
        pal: Palette,
    ) -> Result<Self, String> {
        if let Some(client) = Self::try_connect(data_dir) {
            return Ok(client);
        }

        // Friendly guidance if a non-root user runs `lanlink` while root's systemd service is installed
        #[cfg(all(unix, not(target_os = "android")))]
        if !is_unix_root() && has_systemd_unit() && data_dir != Path::new("/etc/lanlink") {
            pal.warn("检测到系统级服务 lanlink.service 已安装；若需管理该系统服务请使用 `sudo lanlink`（当前将以普通用户独立后台运行）。");
        }
        #[cfg(not(all(unix, not(target_os = "android"))))]
        let _ = pal;

        // If root + systemd or OpenWrt procd service is installed and managing /etc/lanlink, start via init
        #[cfg(all(unix, not(target_os = "android")))]
        if is_unix_root() && data_dir == Path::new("/etc/lanlink") {
            let started_init = if has_systemd_unit() {
                let _ = Command::new("systemctl")
                    .args(["start", "lanlink"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                true
            } else if has_procd_init() {
                let _ = Command::new("/etc/init.d/lanlink")
                    .arg("start")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                true
            } else {
                false
            };
            if started_init {
                let deadline = Instant::now() + Duration::from_secs(6);
                while Instant::now() < deadline {
                    if let Some(client) = Self::try_connect(data_dir) {
                        return Ok(client);
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
            }
        }

        // Otherwise spawn a detached background daemon process (survives SSH disconnect!)
        ensure_private_dir(data_dir)?;
        let exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))?;
        let log_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(daemon_log_path(data_dir))
            .map_err(|e| format!("无法打开后台日志文件: {e}"))?;
        let log_err = log_file
            .try_clone()
            .map_err(|e| format!("无法复制日志句柄: {e}"))?;

        let mut cmd = Command::new(&exe);
        cmd.arg("daemon")
            .arg("--data-dir")
            .arg(data_dir)
            .arg("--auto-reconnect")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err));
        if let Some(et) = easytier_dir {
            cmd.arg("--easytier-dir").arg(et);
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: setsid() is async-signal-safe and detaches the daemon into its own session
            // so closing SSH / terminal SIGHUP will never kill the running VPN/EasyTier sessions.
            unsafe {
                cmd.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
        }

        cmd.spawn()
            .map_err(|e| format!("启动后台守护进程失败: {e}"))?;

        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Some(client) = Self::try_connect(data_dir) {
                return Ok(client);
            }
            std::thread::sleep(Duration::from_millis(120));
        }

        Err(format!(
            "后台守护进程启动超时，请检查日志: {}",
            daemon_log_path(data_dir).display()
        ))
    }

    fn parse_response<T: for<'de> Deserialize<'de>>(
        res: Result<ureq::Response, ureq::Error>,
    ) -> Result<T, String> {
        match res {
            Ok(resp) => {
                let text = resp
                    .into_string()
                    .map_err(|e| format!("读取响应失败: {e}"))?;
                serde_json::from_str::<T>(&text).map_err(|e| format!("解析响应 JSON 失败: {e}"))
            }
            Err(ureq::Error::Status(code, resp)) => {
                let text = resp.into_string().unwrap_or_default();
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(msg) = val.get("error").and_then(|v| v.as_str()) {
                        return Err(msg.to_string());
                    }
                }
                Err(format!("服务返回错误 (HTTP {code}): {text}"))
            }
            Err(e) => Err(format!("连接后台守护进程失败: {e}")),
        }
    }

    fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let res = self
            .agent
            .get(&url)
            .set("X-LanLink-Token", &self.token)
            .call();
        Self::parse_response(res)
    }

    fn post_json<B: Serialize, T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let payload = serde_json::to_string(body).map_err(|e| format!("序列化请求失败: {e}"))?;
        let res = self
            .agent
            .post(&url)
            .set("X-LanLink-Token", &self.token)
            .set("Content-Type", "application/json")
            .send_string(&payload);
        Self::parse_response(res)
    }

    fn post_empty<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let res = self
            .agent
            .post(&url)
            .set("X-LanLink-Token", &self.token)
            .set("Content-Type", "application/json")
            .send_string("{}");
        Self::parse_response(res)
    }

    fn put_json<B: Serialize, T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let payload = serde_json::to_string(body).map_err(|e| format!("序列化请求失败: {e}"))?;
        let res = self
            .agent
            .put(&url)
            .set("X-LanLink-Token", &self.token)
            .set("Content-Type", "application/json")
            .send_string(&payload);
        Self::parse_response(res)
    }

    fn delete<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let res = self
            .agent
            .delete(&url)
            .set("X-LanLink-Token", &self.token)
            .call();
        Self::parse_response(res)
    }

    fn snapshot(&self) -> Result<AppSnapshot, String> {
        self.get("/api/v1/snapshot")
    }

    fn create_room(&self, input: &RoomProfileInput) -> Result<RoomProfile, String> {
        self.post_json("/api/v1/rooms", input)
    }

    fn update_room(&self, id: &str, input: &RoomProfileInput) -> Result<RoomProfile, String> {
        self.put_json(&format!("/api/v1/rooms/{id}"), input)
    }

    fn wake_wol(&self, req: &WakeWolRequest) -> Result<WakeWolResponse, String> {
        self.post_json("/api/v1/wol/wake", req)
    }

    fn local_subnets(&self) -> Vec<String> {
        self.get::<serde_json::Value>("/api/v1/network/local-subnets")
            .ok()
            .and_then(|v| {
                v.get("subnets")?
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
            })
            .unwrap_or_default()
    }

    fn create_quick_room(
        &self,
        label: Option<String>,
        mode: Option<NetworkMode>,
    ) -> Result<RoomProfile, String> {
        self.post_json(
            "/api/v1/rooms/quick",
            &serde_json::json!({
                "label": label,
                "mode": mode,
            }),
        )
    }

    fn get_game_presets(&self) -> Result<Vec<GamePreset>, String> {
        self.get("/api/v1/games/presets")
    }

    fn delete_room(&self, id: &str) -> Result<(), String> {
        let _: serde_json::Value = self.delete(&format!("/api/v1/rooms/{id}"))?;
        Ok(())
    }

    fn select_room(&self, id: &str) -> Result<(), String> {
        let _: serde_json::Value = self.post_empty(&format!("/api/v1/rooms/{id}/select"))?;
        Ok(())
    }

    fn start_active_room(&self, room_id: Option<&str>, concurrent: bool) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/rooms/start-active",
            &serde_json::json!({
                "room_id": room_id,
                "concurrent": concurrent,
            }),
        )?;
        Ok(())
    }

    fn start_quick_host(
        &self,
        mode: Option<NetworkMode>,
        concurrent: bool,
    ) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/session/quick-host",
            &serde_json::json!({
                "mode": mode,
                "concurrent": concurrent,
            }),
        )?;
        Ok(())
    }

    fn start_session(&self, req: &StartSessionRequest) -> Result<(), String> {
        let _: serde_json::Value = self.post_json("/api/v1/session/start", req)?;
        Ok(())
    }

    fn save_current_session(
        &self,
        label: Option<String>,
        session_id: Option<String>,
    ) -> Result<RoomProfile, String> {
        self.post_json(
            "/api/v1/session/save-current",
            &serde_json::json!({
                "label": label,
                "session_id": session_id,
            }),
        )
    }

    fn stop_session(&self, session_id: Option<&str>, all: bool) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/session/stop",
            &serde_json::json!({
                "session_id": session_id,
                "all": all,
            }),
        )?;
        Ok(())
    }

    fn focus_session(&self, session_id: &str) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/session/focus",
            &serde_json::json!({ "session_id": session_id }),
        )?;
        Ok(())
    }

    fn poke_peer(&self, req: &PokePeerRequest) -> Result<String, String> {
        let val: serde_json::Value = self.post_json("/api/v1/session/poke", req)?;
        Ok(val
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or("成员")
            .to_string())
    }

    fn switch_mode(&self, mode: NetworkMode, session_id: Option<&str>) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/session/mode",
            &serde_json::json!({
                "mode": mode,
                "session_id": session_id,
            }),
        )?;
        Ok(())
    }

    fn generate_invite(
        &self,
        req: &GenerateInviteRequest,
    ) -> Result<GenerateInviteResponse, String> {
        self.post_json("/api/v1/invite/generate", req)
    }

    fn ping_all_relays(&self) -> Result<(), String> {
        let _: serde_json::Value = self.post_empty("/api/v1/relays/ping-all")?;
        Ok(())
    }

    fn sync_public_relays(&self) -> Result<(), String> {
        let _: serde_json::Value = self.post_empty("/api/v1/relays/sync-public")?;
        Ok(())
    }

    fn toggle_relay(&self, id: &str, enabled: bool) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            &format!("/api/v1/relays/{id}/toggle"),
            &serde_json::json!({ "enabled": enabled }),
        )?;
        Ok(())
    }

    fn toggle_game_preset(&self, preset_id: &str, enable: bool) -> Result<usize, String> {
        let val: serde_json::Value = self.post_json(
            "/api/v1/games/presets/toggle",
            &serde_json::json!({
                "preset_id": preset_id,
                "enable": enable,
            }),
        )?;
        Ok(val.get("changed").and_then(|v| v.as_u64()).unwrap_or(0) as usize)
    }

    fn add_port_forward(&self, req: &AddPortForwardRequest) -> Result<(), String> {
        let _: serde_json::Value = self.post_json("/api/v1/games/forwards", req)?;
        Ok(())
    }

    fn delete_port_forward(&self, id: &str) -> Result<(), String> {
        let _: serde_json::Value = self.delete(&format!("/api/v1/games/forwards/{id}"))?;
        Ok(())
    }

    fn toggle_broadcast(
        &self,
        enable: bool,
        ports: Option<Vec<u16>>,
        session_id: Option<&str>,
    ) -> Result<(), String> {
        let _: serde_json::Value = self.post_json(
            "/api/v1/games/broadcast/toggle",
            &serde_json::json!({
                "enable": enable,
                "ports": ports,
                "session_id": session_id,
            }),
        )?;
        Ok(())
    }

    fn update_settings(&self, settings: &UserSettings) -> Result<(), String> {
        let _: serde_json::Value = self.put_json("/api/v1/settings", settings)?;
        Ok(())
    }

    fn run_diagnostics(&self) -> Result<(), String> {
        let _: serde_json::Value = self.post_empty("/api/v1/diagnostics/run")?;
        Ok(())
    }

    fn export_backup(&self, passphrase: &str) -> Result<ExportBackupResponse, String> {
        self.post_json(
            "/api/v1/backup/export",
            &serde_json::json!({ "passphrase": passphrase }),
        )
    }

    fn import_backup(
        &self,
        passphrase: &str,
        blob: &str,
        replace: bool,
        apply_settings: bool,
    ) -> Result<ImportBackupResponse, String> {
        self.post_json(
            "/api/v1/backup/import",
            &serde_json::json!({
                "passphrase": passphrase,
                "blob": blob,
                "mode": if replace { "replace" } else { "merge" },
                "apply_settings": apply_settings,
            }),
        )
    }

    fn shutdown_daemon(&self) -> Result<(), String> {
        let _: serde_json::Value = self.post_empty("/api/v1/shutdown")?;
        Ok(())
    }
}

// ============================================================================
// Daemon Server Mode (`lanlink daemon`)
// ============================================================================

fn pick_available_port(preferred: u16) -> Result<u16, String> {
    if TcpListener::bind(("127.0.0.1", preferred)).is_ok() {
        return Ok(preferred);
    }
    if preferred == DEFAULT_DAEMON_PORT {
        for p in (DEFAULT_DAEMON_PORT + 1)..=(DEFAULT_DAEMON_PORT + 40) {
            if TcpListener::bind(("127.0.0.1", p)).is_ok() {
                return Ok(p);
            }
        }
    }
    Err(format!("本地端口 127.0.0.1:{preferred} 已被占用"))
}

async fn wait_daemon_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn run_daemon_mode(
    data_dir: PathBuf,
    easytier_dir: Option<PathBuf>,
    preferred_port: u16,
    auto_reconnect: bool,
) -> Result<(), String> {
    ensure_private_dir(&data_dir)?;

    // Avoid launching a duplicate daemon for the same data_dir
    if DaemonClient::try_connect(&data_dir).is_some() {
        tracing::info!(
            "LanLink daemon already running for data_dir={}",
            data_dir.display()
        );
        return Ok(());
    }

    // Ignore SIGHUP so SSH closure never tears down detached background daemons
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut sighup) = signal(SignalKind::hangup()) {
            tokio::spawn(async move {
                while sighup.recv().await.is_some() {}
            });
        }
    }

    #[cfg(unix)]
    let _daemon_lock = acquire_daemon_lock(&data_dir)?;

    let port = pick_available_port(preferred_port)?;
    let token = generate_random_token();
    let my_pid = std::process::id();
    let meta = DaemonMeta {
        pid: my_pid,
        port,
        token: token.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        started_at: chrono::Utc::now().to_rfc3339(),
    };
    let meta_json =
        serde_json::to_vec_pretty(&meta).map_err(|e| format!("序列化 daemon.json 失败: {e}"))?;

    let shutdown_notify = Arc::new(Notify::new());
    let daemon_shutting_down = Arc::new(AtomicBool::new(false));

    // Handle SIGTERM / SIGINT cleanly without erasing autostart_rooms.json on reboot
    {
        let sn = shutdown_notify.clone();
        let flag = daemon_shutting_down.clone();
        tokio::spawn(async move {
            wait_daemon_shutdown_signal().await;
            flag.store(true, Ordering::SeqCst);
            sn.notify_one();
        });
    }

    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<Arc<AppState>, String>>();
    let data_dir_watch = data_dir.clone();
    let flag_watch = daemon_shutting_down.clone();

    tokio::spawn(async move {
        let Ok(Ok(Ok(state))) = tokio::task::spawn_blocking(move || ready_rx.recv()).await else {
            return;
        };

        // Only publish daemon.json AFTER TcpListener::bind succeeded so a failed launch never clobbers a live daemon.
        if let Err(e) = write_private_file_atomic(&daemon_meta_path(&data_dir_watch), &meta_json) {
            tracing::error!("写入 daemon.json 失败: {e}");
        }

        // 1. Auto-reconnect saved rooms that were running before reboot/restart
        if auto_reconnect {
            let saved_ids = read_autostart_rooms(&data_dir_watch);
            if !saved_ids.is_empty() {
                let snap = state.snapshot().await;
                let valid_ids: Vec<String> = saved_ids
                    .into_iter()
                    .filter(|id| snap.rooms.iter().any(|r| &r.id == id))
                    .collect();
                for (idx, room_id) in valid_ids.iter().enumerate() {
                    if flag_watch.load(Ordering::SeqCst) || state.is_shutting_down() {
                        break;
                    }
                    tracing::info!(
                        "Auto-reconnecting saved room {} ({}/{})",
                        room_id,
                        idx + 1,
                        valid_ids.len()
                    );
                    if let Err(e) = state.start_active_room(Some(room_id), idx > 0).await {
                        tracing::warn!("Auto-reconnect room {} failed: {}", room_id, e);
                    }
                }
            }
        }

        // 2. Continuously sync active saved rooms -> autostart_rooms.json (unless shutting down)
        let mut rx = state.ws_tx.subscribe();
        let mut last_written: Option<Vec<String>> = None;
        loop {
            match rx.recv().await {
                Ok(WsEvent::Snapshot { data }) => {
                    if flag_watch.load(Ordering::SeqCst) || state.is_shutting_down() {
                        break;
                    }
                    // Preserve autostart list on transient startup error when 0 sessions are active
                    if data.sessions.is_empty() && data.session.status == SessionStatus::Error {
                        continue;
                    }
                    let mut active_saved: Vec<String> = Vec::new();
                    for entry in &data.sessions {
                        if entry.session.status == SessionStatus::Connected {
                            if let Some(rid) = &entry.room_id {
                                if !active_saved.contains(rid) {
                                    active_saved.push(rid.clone());
                                }
                            }
                        }
                    }
                    if last_written.as_ref() != Some(&active_saved) {
                        write_autostart_rooms(&data_dir_watch, &active_saved);
                        last_written = Some(active_saved);
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let res = lanlink_core::run_core_server(
        port,
        data_dir.clone(),
        easytier_dir,
        None,
        Some(token),
        None,
        shutdown_notify,
        Some(ready_tx),
        false,
    )
    .await;

    // Clean up daemon.json if it still belongs to us
    if let Some(cur) = read_daemon_meta(&data_dir) {
        if cur.pid == my_pid {
            let _ = fs::remove_file(daemon_meta_path(&data_dir));
        }
    }

    res
}

// ============================================================================
// High-Level Display Printers (233boy style)
// ============================================================================

fn print_invite_card(snap: &AppSnapshot, inv: &GenerateInviteResponse, pal: Palette) {
    let matched_room = snap
        .rooms
        .iter()
        .find(|r| r.room_name == inv.payload.room_name);
    let label = if !snap.session.label.is_empty() && snap.session.room_name == inv.payload.room_name
    {
        snap.session.label.as_str()
    } else if let Some(r) = matched_room {
        r.label.as_str()
    } else {
        inv.payload.room_name.as_str()
    };
    let vip = if !snap.session.virtual_ip.is_empty()
        && snap.session.room_name == inv.payload.room_name
    {
        snap.session.virtual_ip.as_str()
    } else if !inv.payload.host_virtual_ip.is_empty() {
        inv.payload.host_virtual_ip.as_str()
    } else {
        "-"
    };
    let mode = if !snap.sessions.is_empty() && snap.session.room_name == inv.payload.room_name {
        snap.session.mode
    } else {
        inv.payload.recommended_mode
    };
    println!(
        "\n{}============================================================{}",
        pal.cyan, pal.reset
    );
    println!(
        "{}  房间邀请口令 · {}{}",
        pal.bold,
        sanitize_for_terminal(label),
        pal.reset
    );
    println!(
        "{}============================================================{}",
        pal.cyan, pal.reset
    );
    println!(
        "  房 间 号 : {}{}{}",
        pal.bold,
        sanitize_for_terminal(&inv.payload.room_name),
        pal.reset
    );
    println!(
        "  虚拟 IP  : {}{}{}  ({})",
        pal.green,
        sanitize_for_terminal(vip),
        pal.reset,
        mode_label(mode)
    );
    println!(
        "  邀请口令 : {}{}{}",
        pal.cyan,
        sanitize_for_terminal(&inv.invite_code),
        pal.reset
    );
    println!(
        "{}------------------------------------------------------------{}",
        pal.dim, pal.reset
    );
    println!(
        "  {}一键复制发给微信/QQ 好友（Windows/Android/Linux 三端通用）:{}",
        pal.dim, pal.reset
    );
    println!(
        "  快来 LanLink 联机「{}」！复制整条消息打开软件自动进房：{}",
        sanitize_for_terminal(label),
        sanitize_for_terminal(&inv.invite_code)
    );
    println!(
        "{}============================================================{}\n",
        pal.cyan, pal.reset
    );
}

fn print_status_card(snap: &AppSnapshot, daemon_pid: Option<u32>, pal: Palette) {
    let service_desc = if let Some(pid) = daemon_pid {
        if is_systemd_active() {
            format!("{}运行中{} (systemd · PID {pid})", pal.green, pal.reset)
        } else if is_procd_active() {
            format!("{}运行中{} (OpenWrt procd · PID {pid})", pal.green, pal.reset)
        } else {
            format!("{}运行中{} (后台常驻 · PID {pid})", pal.green, pal.reset)
        }
    } else {
        format!("{}未运行{}", pal.yellow, pal.reset)
    };

    println!(
        "\n{}============================================================{}",
        pal.cyan, pal.reset
    );
    println!(
        "{}  LanLink v{}  ·  状态概览{}",
        pal.bold, snap.core_version, pal.reset
    );
    println!(
        "{}============================================================{}",
        pal.cyan, pal.reset
    );
    println!(
        "  后台服务 : {service_desc}   |   昵称: {}{}{}",
        pal.bold,
        sanitize_for_terminal(&snap.settings.nickname),
        pal.reset
    );
    println!(
        "  网络诊断 : NAT {} | IPv6 {} | EasyTier {}",
        sanitize_for_terminal(if snap.diagnostics.nat_hint.is_empty() {
            "检测中"
        } else {
            &snap.diagnostics.nat_hint
        }),
        if snap.diagnostics.has_public_ipv6 {
            "有公网"
        } else {
            "无"
        },
        if snap.diagnostics.easytier_found {
            format!("{}就绪{}", pal.green, pal.reset)
        } else {
            format!("{}未找到{}", pal.red, pal.reset)
        }
    );
    println!(
        "{}------------------------------------------------------------{}",
        pal.dim, pal.reset
    );

    if snap.sessions.is_empty() {
        if snap.session.status == SessionStatus::Error {
            println!(
                "  联机状态 : {}异常{} — {}",
                pal.red,
                pal.reset,
                sanitize_for_terminal(snap.session.error_message.as_deref().unwrap_or("未知错误"))
            );
        } else {
            println!("  联机状态 : {}未连接{}", pal.yellow, pal.reset);
            println!(
                "  快捷操作 : {}lanlink host{} 一键开房  |  {}lanlink join <口令>{} 加入房间",
                pal.cyan, pal.reset, pal.cyan, pal.reset
            );
        }
    } else {
        println!(
            "  联机状态 : {}已连接{} ({} 个活跃房间)",
            pal.green,
            pal.reset,
            snap.sessions.len()
        );
        for (idx, sess) in snap.sessions.iter().enumerate() {
            let focus = if snap.focused_session_id.as_deref() == Some(sess.session_id.as_str()) {
                format!("{}[当前]{}", pal.cyan, pal.reset)
            } else {
                String::new()
            };
            let title = if sess.label.is_empty() {
                &sess.session.room_name
            } else {
                &sess.label
            };
            let st_color = match sess.session.status {
                SessionStatus::Connected => pal.green,
                SessionStatus::Starting => pal.yellow,
                SessionStatus::Error => pal.red,
                SessionStatus::Disconnected => pal.dim,
            };
            println!(
                "  [{}] {} {} [{}] · {}{}{} · {}",
                idx + 1,
                focus,
                sanitize_for_terminal(title),
                role_label(sess.session.role),
                st_color,
                status_label(sess.session.status),
                pal.reset,
                mode_short(sess.session.mode)
            );
            println!(
                "      本机 IP: {}{}{}  |  房主 IP: {}  |  成员: {} 人  |  广播: {}",
                pal.green,
                sanitize_for_terminal(if sess.session.virtual_ip.is_empty() {
                    "-"
                } else {
                    &sess.session.virtual_ip
                }),
                pal.reset,
                sanitize_for_terminal(if sess.session.host_virtual_ip.is_empty() {
                    "-"
                } else {
                    &sess.session.host_virtual_ip
                }),
                sess.peers.len(),
                if sess.session.broadcast_relay {
                    "开启"
                } else {
                    "关闭"
                }
            );
        }
    }
    println!(
        "{}============================================================{}\n",
        pal.cyan, pal.reset
    );
}

fn print_peers_table(snap: &AppSnapshot, pal: Palette) {
    if snap.sessions.is_empty() {
        pal.warn("当前未连接到任何房间。可运行 `lanlink host` 或 `lanlink join <口令>`。");
        return;
    }
    let title = if snap.session.label.is_empty() {
        &snap.session.room_name
    } else {
        &snap.session.label
    };
    println!(
        "\n{}[在线成员]{} 房间: {} ({})  ·  共 {} 人",
        pal.cyan,
        pal.reset,
        sanitize_for_terminal(title),
        mode_short(snap.session.mode),
        snap.peers.len()
    );
    println!(
        "{}------------------------------------------------------------------------{}",
        pal.dim, pal.reset
    );
    if snap.peers.is_empty() {
        println!("  暂无成员信息（正在同步 EasyTier 节点拓扑...）");
    } else {
        for (idx, p) in snap.peers.iter().enumerate() {
            let role_tag = if p.is_self {
                format!("{}[本机]{}", pal.cyan, pal.reset)
            } else if p.virtual_ip == snap.session.host_virtual_ip {
                format!("{}[房主]{}", pal.magenta, pal.reset)
            } else {
                "      ".to_string()
            };
            let route_str = match p.route_type.as_str() {
                "local" => format!("{}本机{}", pal.cyan, pal.reset),
                "p2p" => format!("{}P2P直连{}", pal.green, pal.reset),
                "relay" => format!("{}中继{}", pal.yellow, pal.reset),
                other => sanitize_for_terminal(other),
            };
            let lat_str = match p.latency_ms {
                Some(ms) if ms < 50.0 => format!("{}{:.1}ms{}", pal.green, ms, pal.reset),
                Some(ms) if ms < 120.0 => format!("{}{:.1}ms{}", pal.yellow, ms, pal.reset),
                Some(ms) => format!("{}{:.1}ms{}", pal.red, ms, pal.reset),
                None => "-".to_string(),
            };
            println!(
                "  {:>2}. {} {:<16} {:<15} {:<10} {:<6} {:<9} ↓{} / ↑{}",
                idx + 1,
                role_tag,
                sanitize_for_terminal(&p.hostname),
                sanitize_for_terminal(&p.virtual_ip),
                route_str,
                sanitize_for_terminal(&p.tunnel_proto),
                lat_str,
                format_bytes(p.rx_bytes),
                format_bytes(p.tx_bytes),
            );
        }
    }
    println!(
        "{}------------------------------------------------------------------------{}\n",
        pal.dim, pal.reset
    );
}

fn print_rooms_list(snap: &AppSnapshot, pal: Palette) {
    println!("\n{}[已保存房间]{}", pal.cyan, pal.reset);
    if snap.rooms.is_empty() {
        println!("  (暂无已保存房间，运行 `lanlink host` 或 `lanlink join <口令>` 将自动保存)");
        return;
    }
    for (idx, r) in snap.rooms.iter().enumerate() {
        let is_running = snap
            .sessions
            .iter()
            .any(|s| s.room_id.as_deref() == Some(r.id.as_str()));
        let is_default = snap.active_room_id.as_deref() == Some(r.id.as_str());
        let badge = if is_running {
            format!("{}[运行中]{}", pal.green, pal.reset)
        } else if is_default {
            format!("{}[默认]  {}", pal.cyan, pal.reset)
        } else {
            "        ".to_string()
        };
        println!(
            "  {:>2}. {} {} [{}]  房间号:{}  {}  广播:{}",
            idx + 1,
            badge,
            sanitize_for_terminal(&r.label),
            role_label(r.role),
            sanitize_for_terminal(&r.room_name),
            mode_short(r.mode),
            if r.broadcast_relay { "开" } else { "关" }
        );
    }
    println!();
}

// ============================================================================
// Core CLI Operations (backed by background daemon)
// ============================================================================

#[derive(Default)]
struct HostCmdOpts<'a> {
    mode_arg: Option<&'a str>,
    name: Option<String>,
    room_name: Option<String>,
    room_secret: Option<String>,
    virtual_ip: Option<String>,
    peers: Vec<String>,
    no_public_relays: bool,
    force_new: bool,
    ephemeral: bool,
    concurrent: bool,
}

fn do_host_command(
    client: &DaemonClient,
    opts: HostCmdOpts<'_>,
    pal: Palette,
) -> Result<(), String> {
    let HostCmdOpts {
        mode_arg,
        name,
        room_name,
        room_secret,
        virtual_ip,
        peers,
        no_public_relays,
        force_new,
        ephemeral,
        concurrent,
    } = opts;
    let mode = mode_arg.map(parse_mode_flag);
    if let Some(m) = mode {
        check_linux_tun_hint(m, pal);
    } else {
        check_linux_tun_hint(NetworkMode::Tun, pal);
    }

    let snap = client.snapshot()?;

    // Deterministic host room setup (ideal for NAS / Docker / unattended Linux servers)
    if let Some(rn) = room_name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        let rs = room_secret
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "使用 `--room-name` 时必须同时提供 `--room-secret <房间密码>`".to_string())?;
        let target_mode = mode.unwrap_or(NetworkMode::Tun);
        let label = name.unwrap_or_else(|| rn.clone());
        let local_vip = virtual_ip
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if local_vip.is_some() && !snap.settings.pro_mode {
            let mut next_settings = snap.settings.clone();
            next_settings.pro_mode = true;
            let _ = client.update_settings(&next_settings);
        }
        let target_id = if let Some(existing) = snap.rooms.iter().find(|r| r.room_name == rn) {
            let mut input = room_to_input(existing);
            input.label = label;
            input.role = RoomRole::Host;
            input.mode = target_mode;
            input.room_secret = rs;
            if !peers.is_empty() {
                input.peer_uris = peers;
            }
            input.use_public_relays = !no_public_relays;
            if let Some(vip) = local_vip {
                input.host_virtual_ip = Some(vip.clone());
                input.local_virtual_ip = Some(vip);
            }
            let updated = client.update_room(&existing.id, &input)?;
            updated.id
        } else {
            let created = client.create_room(&RoomProfileInput {
                label,
                role: RoomRole::Host,
                mode: target_mode,
                room_name: rn,
                room_secret: rs,
                peer_uris: peers,
                use_public_relays: !no_public_relays,
                civ6_addon: false,
                broadcast_relay: false,
                broadcast_ports: Vec::new(),
                game_presets: Vec::new(),
                host_virtual_ip: local_vip.clone(),
                local_virtual_ip: local_vip,
                proxy_networks: Vec::new(),
                accept_routes: Vec::new(),
                allow_wol_relay: false,
                wol_whitelist_only: false,
                wol_devices: Vec::new(),
            })?;
            created.id
        };
        pal.info("正在启动固定配置的房主房间...");
        client.start_active_room(Some(&target_id), concurrent)?;
    } else if ephemeral {
        pal.info("正在后台启动临时房主...");
        client.start_quick_host(mode, concurrent)?;
    } else if force_new || name.is_some() {
        let next_num = snap.rooms.len() + 1;
        let label = name.unwrap_or_else(|| format!("房间 {next_num}"));
        pal.info(&format!(
            "正在创建并启动房主房间「{}」...",
            sanitize_for_terminal(&label)
        ));
        let created = client.create_quick_room(Some(label), mode)?;
        client.start_active_room(Some(&created.id), concurrent)?;
    } else if !concurrent && !snap.sessions.is_empty() && snap.session.role == RoomRole::Host {
        pal.ok("已有房主房间在后台运行，直接显示当前邀请口令（如需同时多开请加 `-c --new`）：");
    } else if let Some(existing_host) = snap
        .rooms
        .iter()
        .find(|r| snap.active_room_id.as_deref() == Some(r.id.as_str()) && r.role == RoomRole::Host)
        .or_else(|| snap.rooms.iter().find(|r| r.role == RoomRole::Host))
    {
        if let Some(m) = mode {
            if existing_host.mode != m {
                pal.info(&format!(
                    "正在以 {} 启动房间「{}」...",
                    mode_label(m),
                    sanitize_for_terminal(&existing_host.label)
                ));
                client.start_active_room(Some(&existing_host.id), concurrent)?;
                client.switch_mode(m, None)?;
            } else {
                pal.info(&format!(
                    "正在后台启动房主房间「{}」...",
                    sanitize_for_terminal(&existing_host.label)
                ));
                client.start_active_room(Some(&existing_host.id), concurrent)?;
            }
        } else {
            pal.info(&format!(
                "正在后台启动房主房间「{}」...",
                sanitize_for_terminal(&existing_host.label)
            ));
            client.start_active_room(Some(&existing_host.id), concurrent)?;
        }
    } else {
        let label = format!("房间 {}", snap.rooms.len() + 1);
        pal.info(&format!("首次开房：正在创建并启动「{label}」..."));
        let created = client.create_quick_room(Some(label), mode)?;
        client.start_active_room(Some(&created.id), concurrent)?;
    }

    let after = client.snapshot()?;
    let inv = client.generate_invite(&GenerateInviteRequest {
        include_secret: true,
        include_relays: true,
        room_id: None,
    })?;
    print_invite_card(&after, &inv, pal);
    pal.ok("已在后台常驻运行，关闭 SSH 不断线！（查看状态: `lanlink status` · 断开: `lanlink stop`）");
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn do_join_command(
    client: &DaemonClient,
    raw_invite: &str,
    mode_arg: Option<&str>,
    secret_override: Option<&str>,
    name_override: Option<String>,
    ephemeral: bool,
    concurrent: bool,
    pal: Palette,
) -> Result<(), String> {
    let token = extract_invite_token(raw_invite).unwrap_or_else(|| raw_invite.trim().to_string());
    let payload = decode_invite(&token).map_err(|e| e.to_string())?;
    let secret = payload
        .room_secret
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| secret_override.map(|s| s.to_string()))
        .ok_or_else(|| "该邀请口令不含房间密码，请通过 `--secret <密码>` 指定".to_string())?;

    let mode = mode_arg
        .map(parse_mode_flag)
        .unwrap_or(payload.recommended_mode);
    check_linux_tun_hint(mode, pal);

    let snap = client.snapshot()?;
    let label = name_override
        .clone()
        .or_else(|| payload.label.clone())
        .unwrap_or_else(|| payload.room_name.clone());

    pal.info(&format!(
        "正在以 {} 加入房间「{}」({})...",
        mode_label(mode),
        sanitize_for_terminal(&label),
        sanitize_for_terminal(&payload.room_name)
    ));

    if !ephemeral {
        let room_id = if let Some(existing) = snap
            .rooms
            .iter()
            .find(|r| r.room_name == payload.room_name && r.role == RoomRole::Client)
        {
            // Refresh existing saved Client room with the latest invite secret, mode, relay nodes & presets
            // while preserving local-only Pro settings (pinned VIP, subnet routing, WoL devices).
            let updated = client.update_room(
                &existing.id,
                &RoomProfileInput {
                    label: name_override
                        .clone()
                        .unwrap_or_else(|| existing.label.clone()),
                    role: RoomRole::Client,
                    mode,
                    room_name: payload.room_name.clone(),
                    room_secret: secret.clone(),
                    peer_uris: payload.peer_uris.clone(),
                    use_public_relays: payload.use_public_relays,
                    civ6_addon: existing.civ6_addon,
                    broadcast_relay: payload.broadcast_relay,
                    broadcast_ports: payload.broadcast_ports.clone(),
                    game_presets: payload.game_presets.clone(),
                    host_virtual_ip: Some(payload.host_virtual_ip.clone()),
                    local_virtual_ip: existing.local_virtual_ip.clone(),
                    proxy_networks: existing.proxy_networks.clone(),
                    accept_routes: existing.accept_routes.clone(),
                    allow_wol_relay: existing.allow_wol_relay,
                    wol_whitelist_only: existing.wol_whitelist_only,
                    wol_devices: existing.wol_devices.clone(),
                },
            )?;
            updated.id
        } else {
            let saved = client.create_room(&RoomProfileInput {
                label: label.clone(),
                role: RoomRole::Client,
                mode,
                room_name: payload.room_name.clone(),
                room_secret: secret.clone(),
                peer_uris: payload.peer_uris.clone(),
                use_public_relays: payload.use_public_relays,
                civ6_addon: false,
                broadcast_relay: payload.broadcast_relay,
                broadcast_ports: payload.broadcast_ports.clone(),
                game_presets: payload.game_presets.clone(),
                host_virtual_ip: Some(payload.host_virtual_ip.clone()),
                local_virtual_ip: None,
                proxy_networks: Vec::new(),
                accept_routes: Vec::new(),
                allow_wol_relay: false,
                wol_whitelist_only: false,
                wol_devices: Vec::new(),
            })?;
            saved.id
        };
        client.start_active_room(Some(&room_id), concurrent)?;
        let after = client.snapshot()?;
        if after.session.mode != mode {
            let _ = client.switch_mode(mode, None);
        }
    } else {
        client.start_session(&StartSessionRequest {
            role: RoomRole::Client,
            nickname: snap.settings.nickname.clone(),
            room_name: payload.room_name.clone(),
            room_secret: secret,
            mode,
            peer_uris: payload.peer_uris.clone(),
            enable_kcp: snap.settings.enable_kcp,
            virtual_ip_override: None,
            host_virtual_ip_override: Some(payload.host_virtual_ip.clone()),
            broadcast_relay: payload.broadcast_relay,
            broadcast_ports: payload.broadcast_ports.clone(),
            civ6_addon: false,
            concurrent,
            room_id: None,
            label: Some(label.clone()),
            game_presets: payload.game_presets.clone(),
            use_public_relays: Some(payload.use_public_relays),
            custom_port_forwards: payload.custom_port_forwards.clone(),
            proxy_networks: Vec::new(),
            accept_routes: Vec::new(),
            allow_wol_relay: false,
            wol_allowed_macs: None,
            enable_quic_proxy: false,
            latency_first: false,
            use_smoltcp: false,
            listen_port: None,
            mtu: None,
            force_relay: false,
            disable_auto_relay_fallback: false,
        })?;
    }

    let after = client.snapshot()?;
    pal.ok(&format!(
        "已加入房间「{}」！本机 IP: {} | 房主 IP: {}",
        sanitize_for_terminal(&after.session.label),
        sanitize_for_terminal(&after.session.virtual_ip),
        sanitize_for_terminal(&after.session.host_virtual_ip)
    ));
    pal.info("后台常驻运行中（关闭 SSH 不断线，开机自动重连）。查看成员: `lanlink peers`");
    Ok(())
}

fn room_to_input(r: &RoomProfile) -> RoomProfileInput {
    RoomProfileInput {
        label: r.label.clone(),
        role: r.role,
        mode: r.mode,
        room_name: r.room_name.clone(),
        room_secret: r.room_secret.clone(),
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
    }
}

fn find_target_room<'a>(snap: &'a AppSnapshot, room_arg: Option<&str>) -> Option<&'a RoomProfile> {
    if let Some(q) = room_arg.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(r) = snap
            .rooms
            .iter()
            .find(|r| r.id == q || r.room_name == q || r.label == q)
        {
            return Some(r);
        }
        if let Ok(idx) = q.parse::<usize>() {
            if idx >= 1 {
                if let Some(r) = snap.rooms.get(idx - 1) {
                    return Some(r);
                }
            }
        }
        return None;
    }
    if let Some(ref rid) = snap.session.room_id {
        if let Some(r) = snap.rooms.iter().find(|r| &r.id == rid) {
            return Some(r);
        }
    }
    if let Some(ref rid) = snap.active_room_id {
        if let Some(r) = snap.rooms.iter().find(|r| &r.id == rid) {
            return Some(r);
        }
    }
    snap.rooms.first()
}

fn do_subnet_command(
    client: &DaemonClient,
    share: Option<String>,
    map: Option<String>,
    accept: Option<String>,
    clear: bool,
    room: Option<String>,
    pal: Palette,
) -> Result<(), String> {
    let snap = client.snapshot()?;
    let target = find_target_room(&snap, room.as_deref())
        .ok_or_else(|| "暂无已保存的房间，请先执行 `lanlink host` 或 `lanlink join`".to_string())?
        .clone();

    if map.as_deref().is_some_and(|s| !s.trim().is_empty()) && share.is_none() {
        return Err("`--map` 必须配合 `--share <物理网段>` 一起使用".to_string());
    }
    let mut modified = false;
    let mut input = room_to_input(&target);
    if clear {
        input.proxy_networks.clear();
        input.accept_routes.clear();
        modified = true;
    }
    if let Some(cidr) = share {
        let mapped = map.filter(|s| !s.trim().is_empty());
        input.proxy_networks.push(ProxyNetworkRule {
            cidr,
            mapped_cidr: mapped,
        });
        modified = true;
    }
    if let Some(route_cidr) = accept {
        input.accept_routes.push(route_cidr);
        modified = true;
    }

    let final_room = if modified {
        if !snap.settings.pro_mode {
            let mut next_settings = snap.settings.clone();
            next_settings.pro_mode = true;
            let _ = client.update_settings(&next_settings);
        }
        let updated = client.update_room(&target.id, &input)?;
        pal.ok(&format!(
            "已更新房间「{}」的子网路由配置",
            sanitize_for_terminal(&updated.label)
        ));
        let is_live = snap.sessions.iter().any(|s| {
            s.room_id.as_deref() == Some(updated.id.as_str())
                && matches!(
                    s.session.status,
                    SessionStatus::Connected | SessionStatus::Starting
                )
        });
        if is_live {
            pal.info("正在平滑重连该房间以立即生效...");
            let concurrent = snap.sessions.len() > 1;
            client.start_active_room(Some(&updated.id), concurrent)?;
            pal.ok("子网路由已生效");
        }
        updated
    } else {
        target
    };

    println!(
        "\n{}[子网路由网关 · {}]{}",
        pal.cyan,
        sanitize_for_terminal(&final_room.label),
        pal.reset
    );
    let local_nets = client.local_subnets();
    if !local_nets.is_empty() {
        println!("  本机物理私网段 : {}", local_nets.join(", "));
    }
    if final_room.proxy_networks.is_empty() {
        println!("  分享本机网段   : (未开启)");
    } else {
        for r in &final_room.proxy_networks {
            match &r.mapped_cidr {
                Some(m) => println!(
                    "  分享本机网段   : {}  →  映射 {}",
                    sanitize_for_terminal(&r.cidr),
                    sanitize_for_terminal(m)
                ),
                None => println!("  分享本机网段   : {}", sanitize_for_terminal(&r.cidr)),
            }
        }
    }
    if final_room.accept_routes.is_empty() {
        println!("  放行远端网段   : (空 · 严格隔离本机默认上网路由)");
    } else {
        let safe_routes: Vec<String> = final_room
            .accept_routes
            .iter()
            .map(|r| sanitize_for_terminal(r))
            .collect();
        println!("  放行远端网段   : {}", safe_routes.join(", "));
    }
    if !snap.session.discovered_routes.is_empty() {
        println!("  远端发现网段   :");
        for d in &snap.session.discovered_routes {
            let tag = if d.accepted {
                format!("{}[已放行]{}", pal.green, pal.reset)
            } else if d.conflicts_local {
                format!("{}[本地冲突]{}", pal.yellow, pal.reset)
            } else {
                format!("{}[可放行]{}", pal.cyan, pal.reset)
            };
            println!(
                "    - {}  (来自 {} · {})  {}",
                d.cidr,
                sanitize_for_terminal(&d.peer_hostname),
                d.peer_ip,
                tag
            );
        }
    }
    println!(
        "  {}示例: lanlink subnet --share 192.168.1.50/32 --map 10.200.1.50/32 | lanlink subnet --accept 10.200.1.50/32{}",
        pal.dim, pal.reset
    );
    Ok(())
}

struct WolCmdOpts {
    relay: Option<String>,
    wake: Option<String>,
    via: Option<String>,
    add: Option<String>,
    mac: Option<String>,
    room: Option<String>,
}

fn do_wol_command(client: &DaemonClient, opts: WolCmdOpts, pal: Palette) -> Result<(), String> {
    let WolCmdOpts {
        relay,
        wake,
        via,
        add,
        mac,
        room,
    } = opts;
    let snap = client.snapshot()?;
    let target = find_target_room(&snap, room.as_deref());

    let mut final_room: Option<RoomProfile> = target.cloned();
    if relay.is_some() || add.is_some() {
        let tgt = target
            .ok_or_else(|| "未找到目标房间，请先执行 `lanlink host` 或 `lanlink join`".to_string())?
            .clone();
        let mut input = room_to_input(&tgt);
        let mut modified = false;
        let mut relay_changed = false;

        if let Some(flag) = relay {
            let enable = flag.eq_ignore_ascii_case("on");
            if input.allow_wol_relay != enable {
                input.allow_wol_relay = enable;
                modified = true;
                relay_changed = true;
            }
        }
        if let Some(dev_name) = add {
            let mac_str =
                mac.ok_or_else(|| "添加唤醒设备需同时提供 `--mac AA:BB:CC:DD:EE:FF`".to_string())?;
            input.wol_devices.push(WolDevice {
                id: String::new(),
                name: dev_name,
                mac: mac_str,
                relay_ip: via.clone(),
            });
            modified = true;
        }
        if modified {
            if !snap.settings.pro_mode {
                let mut next_settings = snap.settings.clone();
                next_settings.pro_mode = true;
                let _ = client.update_settings(&next_settings);
            }
            let updated = client.update_room(&tgt.id, &input)?;
            pal.ok(&format!(
                "已更新房间「{}」的 WoL 唤醒配置",
                sanitize_for_terminal(&updated.label)
            ));
            if relay_changed {
                let is_live = snap.sessions.iter().any(|s| {
                    s.room_id.as_deref() == Some(updated.id.as_str())
                        && matches!(
                            s.session.status,
                            SessionStatus::Connected | SessionStatus::Starting
                        )
                });
                if is_live {
                    pal.info("正在平滑重连该房间以启停 WoL 代发监听...");
                    let concurrent = snap.sessions.len() > 1;
                    client.start_active_room(Some(&updated.id), concurrent)?;
                }
            }
            final_room = Some(updated);
        }
    }

    if let Some(wake_target) = wake {
        // Allow waking either by MAC address or by saved device name
        let (mac_to_wake, relay_ip) = if let Some(dev) = final_room.as_ref().and_then(|r| {
            r.wol_devices
                .iter()
                .find(|d| d.name.eq_ignore_ascii_case(wake_target.trim()))
        }) {
            (dev.mac.clone(), via.or_else(|| dev.relay_ip.clone()))
        } else {
            (wake_target, via)
        };
        let resp = client.wake_wol(&WakeWolRequest {
            session_id: None,
            mac: mac_to_wake,
            relay_ip,
        })?;
        pal.ok(&resp.message);
        return Ok(());
    }

    let final_room = final_room
        .ok_or_else(|| "暂无已保存的房间，请先执行 `lanlink host` 或 `lanlink join`".to_string())?;

    println!(
        "\n{}[签名远程唤醒 WoL · {}]{}",
        pal.cyan,
        sanitize_for_terminal(&final_room.label),
        pal.reset
    );
    println!(
        "  本机代发服务   : {}",
        if final_room.allow_wol_relay {
            format!("{}已开启{} (监听虚拟 IP UDP 17893 · HMAC-SHA256 验签)", pal.green, pal.reset)
        } else {
            format!("{}未开启{}（开启命令: `lanlink wol --relay on`）", pal.dim, pal.reset)
        }
    );
    if final_room.wol_devices.is_empty() {
        println!("  已保存设备     : (空)");
    } else {
        println!("  已保存设备     :");
        for d in &final_room.wol_devices {
            println!(
                "    - {}  [{}]  代发节点: {}",
                sanitize_for_terminal(&d.name),
                sanitize_for_terminal(&d.mac),
                sanitize_for_terminal(d.relay_ip.as_deref().unwrap_or("默认房主"))
            );
        }
    }
    println!(
        "  {}示例: lanlink wol --relay on | lanlink wol --wake AA:BB:CC:DD:EE:FF --via 10.144.144.1{}",
        pal.dim, pal.reset
    );
    Ok(())
}

// ============================================================================
// Private VPS Relay Server (`lanlink relay-server`)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RelayServerConfig {
    port: u16,
    whitelist: String,
    rpc_only: bool,
    mbps_limit: Option<u64>,
    kcp_relay: bool,
    ipv6: bool,
    host: Option<String>,
    network_name: String,
    network_secret: String,
}

struct RelayServerCmdOpts {
    action: String,
    port: u16,
    whitelist: Option<String>,
    public: bool,
    rpc_only: bool,
    mbps_limit: Option<u64>,
    kcp_relay: bool,
    ipv6: bool,
    host: Option<String>,
    foreground: bool,
}

fn relay_server_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("relay-server")
}

fn relay_server_config_path(data_dir: &Path) -> PathBuf {
    relay_server_dir(data_dir).join("relay-server.json")
}

fn relay_server_toml_path(data_dir: &Path) -> PathBuf {
    relay_server_dir(data_dir).join("relay-server.toml")
}

fn relay_server_pid_path(data_dir: &Path) -> PathBuf {
    relay_server_dir(data_dir).join("relay-server.pid")
}

fn relay_server_log_path(data_dir: &Path) -> PathBuf {
    relay_server_dir(data_dir).join("relay-server.log")
}

fn sanitize_relay_whitelist(raw: &str) -> Result<String, String> {
    if has_forbidden_control_or_format_chars(raw) || raw.contains('"') || raw.contains('\\') {
        return Err("白名单不能包含引号、反斜杠或控制字符".into());
    }
    let tokens: Vec<String> = raw
        .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    if tokens.len() > 64 {
        return Err("白名单房间条目过多（最多 64 条）".into());
    }
    for tok in &tokens {
        if tok.chars().count() > 64 {
            return Err(format!("白名单条目过长: {tok}"));
        }
    }
    Ok(tokens.join(" "))
}

fn validate_relay_port(port: u16) -> Result<(), String> {
    if port < 1024
        || port == 1900
        || port == 5353
        || port == DEFAULT_DAEMON_PORT
        || port == lanlink_core::poke::POKE_UDP_PORT
        || port == lanlink_core::wol::WOL_UDP_PORT
    {
        return Err(format!(
            "中继监听端口 {port} 不可用（请选择 1024~65535 且避开系统与 LanLink 保留端口）"
        ));
    }
    Ok(())
}

fn build_relay_server_toml(cfg: &RelayServerConfig, rpc_port: u16) -> Result<String, String> {
    validate_relay_port(cfg.port)?;
    let clean_wl = sanitize_relay_whitelist(&cfg.whitelist)?;
    if has_forbidden_control_or_format_chars(&cfg.network_name)
        || has_forbidden_control_or_format_chars(&cfg.network_secret)
    {
        return Err("内部中继凭据包含非法字符".into());
    }
    let mut listeners = vec![
        format!("\"tcp://0.0.0.0:{}\"", cfg.port),
        format!("\"udp://0.0.0.0:{}\"", cfg.port),
    ];
    if cfg.ipv6 {
        listeners.push(format!("\"tcp://[::]:{}\"", cfg.port));
        listeners.push(format!("\"udp://[::]:{}\"", cfg.port));
    }

    let mut lines = vec![
        "# Generated by LanLink `relay-server` — Private EasyTier Relay Node (No-TUN)".to_string(),
        "instance_name = \"lanlink-relay\"".to_string(),
        "hostname = \"lanlink-relay\"".to_string(),
        "dhcp = false".to_string(),
        format!("listeners = [{}]", listeners.join(", ")),
        format!("rpc_portal = \"127.0.0.1:{rpc_port}\""),
        String::new(),
        "[network_identity]".to_string(),
        format!("network_name = \"{}\"", cfg.network_name),
        format!("network_secret = \"{}\"", cfg.network_secret),
        String::new(),
        "[flags]".to_string(),
        "no_tun = true".to_string(),
        "enable_exit_node = false".to_string(),
        "accept_dns = false".to_string(),
        format!("enable_ipv6 = {}", cfg.ipv6),
        "multi_thread = true".to_string(),
        format!("relay_network_whitelist = \"{clean_wl}\""),
        format!("relay_all_peer_rpc = {}", cfg.rpc_only),
        format!("disable_relay_data = {}", cfg.rpc_only),
        format!("enable_relay_foreign_network_kcp = {}", cfg.kcp_relay),
    ];
    if let Some(mbps) = cfg.mbps_limit.filter(|&m| m > 0) {
        let clamped_mbps = mbps.min(100_000);
        let bps = clamped_mbps.saturating_mul(125_000);
        lines.push(format!("foreign_relay_bps_limit = {bps}"));
    }
    lines.push(String::new());
    Ok(lines.join("\n"))
}

fn generate_hex_token(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

fn pick_free_loopback_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(15889)
}

fn detect_public_ipv4_best_effort() -> Option<String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(2))
        .build();
    for url in ["https://4.ipw.cn", "https://api.ipify.org", "https://ifconfig.me/ip"] {
        if let Ok(resp) = agent.get(url).set("User-Agent", "LanLink-CLI").call() {
            if let Ok(body) = resp.into_string() {
                let ip = body.trim();
                if ip.parse::<std::net::Ipv4Addr>().is_ok() {
                    return Some(ip.to_string());
                }
            }
        }
    }
    None
}

fn read_relay_server_pid(data_dir: &Path) -> Option<u32> {
    let raw = fs::read_to_string(relay_server_pid_path(data_dir)).ok()?;
    let pid = raw.trim().parse::<u32>().ok()?;
    if pid <= 1 {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        let cmdline = fs::read_to_string(format!("/proc/{pid}/cmdline")).ok()?;
        if !cmdline.contains("easytier-core") || !cmdline.contains("relay-server.toml") {
            return None;
        }
        Some(pid)
    }
    #[cfg(not(target_os = "linux"))]
    {
        // Without /proc cmdline verification, avoid blindly signaling potentially recycled PIDs.
        None
    }
}

#[cfg(all(unix, not(target_os = "android")))]
fn validate_service_path_arg(p: &Path, label: &str) -> Result<String, String> {
    let s = p
        .to_str()
        .ok_or_else(|| format!("{label} 路径包含非 UTF-8 字符，无法写入系统服务"))?;
    if s.is_empty()
        || has_forbidden_control_or_format_chars(s)
        || s.contains('"')
        || s.contains('\'')
        || s.contains('\\')
        || s.contains('%')
        || s.contains('$')
        || s.contains('`')
    {
        return Err(format!(
            "{label} 路径包含系统服务不支持的特殊字符（引号/反斜杠/%/$/` 或控制字符）: {s}"
        ));
    }
    Ok(s.to_string())
}

#[cfg(all(unix, not(target_os = "android")))]
fn has_systemd_root_for_relay() -> bool {
    is_elevated_admin() && Path::new("/run/systemd/system").is_dir()
}

#[cfg(all(unix, not(target_os = "android")))]
fn has_procd_root_for_relay() -> bool {
    is_elevated_admin() && Path::new("/sbin/procd").exists()
}

#[cfg(all(unix, not(target_os = "android")))]
fn is_relay_systemd_active() -> bool {
    Path::new("/etc/systemd/system/lanlink-relay.service").is_file()
        && Command::new("systemctl")
            .args(["is-active", "--quiet", "lanlink-relay"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
}

#[cfg(all(unix, not(target_os = "android")))]
fn is_relay_procd_active() -> bool {
    Path::new("/etc/init.d/lanlink-relay").is_file()
        && Command::new("/etc/init.d/lanlink-relay")
            .arg("running")
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
}

fn print_relay_server_urls(cfg: &RelayServerConfig, pal: Palette) {
    let host = sanitize_for_terminal(
        &cfg.host
            .clone()
            .or_else(detect_public_ipv4_best_effort)
            .unwrap_or_else(|| "<你的VPS公网IP或域名>".to_string()),
    );
    let mode_desc = if cfg.rpc_only {
        "仅打洞信令 (RPC-Only · 零中继数据流量)".to_string()
    } else if cfg.whitelist == "*" {
        "公开全放行 (白名单: *)".to_string()
    } else {
        format!("私有白名单 ({})", sanitize_for_terminal(&cfg.whitelist))
    };
    println!(
        "\n{}================ LanLink 私有中继服务器 ================ {}",
        pal.cyan, pal.reset
    );
    println!("  运行模式 : {mode_desc}");
    println!(
        "  监听端口 : TCP/UDP {}{}",
        cfg.port,
        if cfg.ipv6 { " (IPv4 + IPv6)" } else { " (IPv4)" }
    );
    if let Some(mbps) = cfg.mbps_limit.filter(|&m| m > 0) {
        println!("  带宽上限 : {mbps} Mbps");
    }
    println!("\n  {}在 LanLink「节点 → 添加自定义节点」中填入任意一条:{}", pal.bold, pal.reset);
    println!("    {}tcp://{host}:{}{}", pal.green, cfg.port, pal.reset);
    println!("    {}udp://{host}:{}{}", pal.green, cfg.port, pal.reset);
    println!(
        "\n  {}防火墙放行提示: 请确保 VPS 安全组/防火墙已放行 TCP & UDP {} 端口{}",
        pal.dim, cfg.port, pal.reset
    );
    println!(
        "{}========================================================{}\n",
        pal.cyan, pal.reset
    );
}

fn stop_relay_server(data_dir: &Path, pal: Palette) -> Result<(), String> {
    let mut stopped_any = false;
    #[cfg(all(unix, not(target_os = "android")))]
    {
        if Path::new("/etc/systemd/system/lanlink-relay.service").is_file() {
            let _ = Command::new("systemctl")
                .args(["stop", "lanlink-relay"])
                .status();
            stopped_any = true;
        }
        if Path::new("/etc/init.d/lanlink-relay").is_file() {
            let _ = Command::new("/etc/init.d/lanlink-relay")
                .arg("stop")
                .status();
            stopped_any = true;
        }
    }
    if let Some(pid) = read_relay_server_pid(data_dir) {
        #[cfg(unix)]
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
        #[cfg(windows)]
        {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        stopped_any = true;
    }
    let _ = fs::remove_file(relay_server_pid_path(data_dir));
    if stopped_any {
        pal.ok("私有中继服务器已停止。");
    } else {
        pal.warn("私有中继服务器当前未在运行。");
    }
    Ok(())
}

fn do_relay_server_command(
    data_dir: &Path,
    easytier_dir: Option<&Path>,
    opts: RelayServerCmdOpts,
    pal: Palette,
) -> Result<(), String> {
    let action = opts.action.trim().to_ascii_lowercase();
    match action.as_str() {
        "stop" => stop_relay_server(data_dir, pal),
        "url" | "urls" => {
            let raw = fs::read_to_string(relay_server_config_path(data_dir)).map_err(|_| {
                "尚未配置私有中继服务器，请先运行 `lanlink relay-server start --whitelist \"房间名\"`".to_string()
            })?;
            let cfg: RelayServerConfig =
                serde_json::from_str(&raw).map_err(|e| format!("读取中继配置失败: {e}"))?;
            print_relay_server_urls(&cfg, pal);
            Ok(())
        }
        "log" | "logs" => {
            #[cfg(all(unix, not(target_os = "android")))]
            if is_relay_systemd_active() {
                let _ = Command::new("journalctl")
                    .args(["-u", "lanlink-relay", "-n", "50", "--no-pager"])
                    .status();
                return Ok(());
            }
            let log_p = relay_server_log_path(data_dir);
            if !log_p.is_file() {
                pal.warn("暂无私有中继服务器日志。");
                return Ok(());
            }
            let content = fs::read_to_string(&log_p).unwrap_or_default();
            let all_lines: Vec<&str> = content.lines().collect();
            let skip = all_lines.len().saturating_sub(50);
            for l in &all_lines[skip..] {
                println!("{}", sanitize_for_terminal(l));
            }
            Ok(())
        }
        "status" => {
            let cfg_opt: Option<RelayServerConfig> = fs::read_to_string(relay_server_config_path(data_dir))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok());
            #[cfg(all(unix, not(target_os = "android")))]
            let active_desc = if is_relay_systemd_active() {
                Some(format!("{}运行中{} (systemd: lanlink-relay)", pal.green, pal.reset))
            } else if is_relay_procd_active() {
                Some(format!("{}运行中{} (OpenWrt procd)", pal.green, pal.reset))
            } else {
                read_relay_server_pid(data_dir)
                    .map(|p| format!("{}运行中{} (PID {p})", pal.green, pal.reset))
            };
            #[cfg(not(all(unix, not(target_os = "android"))))]
            let active_desc = read_relay_server_pid(data_dir)
                .map(|p| format!("{}运行中{} (PID {p})", pal.green, pal.reset));

            println!("\n{}[LanLink 私有中继服务器状态]{}", pal.cyan, pal.reset);
            println!(
                "  服务状态 : {}",
                active_desc.unwrap_or_else(|| format!("{}未运行{}", pal.yellow, pal.reset))
            );
            if let Some(cfg) = cfg_opt {
                print_relay_server_urls(&cfg, pal);
            } else {
                println!(
                    "  {}快速启动示例:{}\n    仅限指定房间 : lanlink relay-server start --port 11010 --whitelist \"myroom-*\"\n    仅协助打洞   : lanlink relay-server start --port 11010 --rpc-only\n    全放行带限速 : lanlink relay-server start --port 11010 --public --mbps-limit 20\n",
                    pal.dim, pal.reset
                );
            }
            Ok(())
        }
        "start" | "restart" => {
            let rdir = relay_server_dir(data_dir);
            ensure_private_dir(&rdir)?;
            let existing: Option<RelayServerConfig> =
                fs::read_to_string(relay_server_config_path(data_dir))
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok());

            let has_explicit_policy =
                opts.whitelist.is_some() || opts.public || opts.rpc_only;
            let cfg = if opts.foreground && !has_explicit_policy {
                // Systemd / procd restarts with `--foreground` reuse persisted relay-server.json
                existing.ok_or_else(|| {
                    "未找到 relay-server.json，请指定 --whitelist / --rpc-only / --public".to_string()
                })?
            } else {
                if !has_explicit_policy {
                    return Err(
                        "为防止 VPS 带宽被陌生人滥用，启动私有中继需明确指定转发策略：\n  \
                         1) 仅限指定房间: lanlink relay-server start --whitelist \"房间名1 房间名2\"\n  \
                         2) 仅打洞零流量: lanlink relay-server start --rpc-only\n  \
                         3) 公开全放行  : lanlink relay-server start --public --mbps-limit 20"
                            .to_string(),
                    );
                }
                let whitelist = if opts.rpc_only {
                    String::new()
                } else if opts.public {
                    "*".to_string()
                } else {
                    sanitize_relay_whitelist(opts.whitelist.as_deref().unwrap_or(""))?
                };
                if !opts.rpc_only && whitelist.is_empty() {
                    return Err("白名单不能为空（如需仅打洞请使用 `--rpc-only`）".into());
                }
                let host = opts
                    .host
                    .map(|h| h.trim().to_string())
                    .filter(|h| !h.is_empty() && !has_forbidden_control_or_format_chars(h));
                let (network_name, network_secret) = match existing {
                    Some(prev) => (prev.network_name, prev.network_secret),
                    None => (
                        format!("lanlink-relay-{}", generate_hex_token(4)),
                        generate_hex_token(12),
                    ),
                };
                let next = RelayServerConfig {
                    port: opts.port,
                    whitelist,
                    rpc_only: opts.rpc_only,
                    mbps_limit: opts.mbps_limit,
                    kcp_relay: opts.kcp_relay,
                    ipv6: opts.ipv6,
                    host,
                    network_name,
                    network_secret,
                };
                let cfg_json = serde_json::to_string_pretty(&next)
                    .map_err(|e| format!("序列化中继配置失败: {e}"))?;
                write_private_file_atomic(
                    &relay_server_config_path(data_dir),
                    cfg_json.as_bytes(),
                )?;
                next
            };

            let bins = discover_easytier_binaries(easytier_dir);
            let core_bin = bins.core_path.ok_or_else(|| {
                "未找到 easytier-core 可执行文件，请先通过官方脚本安装或传入 --easytier-dir"
                    .to_string()
            })?;

            let rpc_port = pick_free_loopback_port();
            let toml_text = build_relay_server_toml(&cfg, rpc_port)?;
            let toml_path = relay_server_toml_path(data_dir);
            write_private_file_atomic(&toml_path, toml_text.as_bytes())?;

            if opts.foreground {
                pal.info(&format!(
                    "正在前台运行 LanLink 私有中继服务器 (TCP/UDP {} · No-TUN)...",
                    cfg.port
                ));
                #[cfg(unix)]
                {
                    // Replace current process with `easytier-core` via exec() so PID 1 in
                    // Docker / systemd / procd receives SIGTERM/SIGINT directly with zero orphans.
                    use std::os::unix::process::CommandExt;
                    let err = Command::new(&core_bin).arg("-c").arg(&toml_path).exec();
                    return Err(format!("exec easytier-core 失败: {err}"));
                }
                #[cfg(not(unix))]
                {
                    let status = Command::new(&core_bin)
                        .arg("-c")
                        .arg(&toml_path)
                        .status()
                        .map_err(|e| format!("启动 easytier-core 失败: {e}"))?;
                    if !status.success() {
                        return Err(format!("easytier-core 退出异常 ({status})"));
                    }
                    return Ok(());
                }
            }

            #[cfg(all(unix, not(target_os = "android")))]
            if has_systemd_root_for_relay() {
                let exe = std::env::current_exe()
                    .unwrap_or_else(|_| PathBuf::from("/usr/local/bin/lanlink"));
                let exe_str = validate_service_path_arg(&exe, "可执行文件")?;
                let data_str = validate_service_path_arg(data_dir, "数据目录")?;
                let mut exec_line = format!(
                    "\"{exe_str}\" relay-server start --foreground --data-dir \"{data_str}\""
                );
                if let Some(et) = easytier_dir {
                    let et_str = validate_service_path_arg(et, "EasyTier 目录")?;
                    exec_line.push_str(&format!(" --easytier-dir \"{et_str}\""));
                }
                let unit = format!(
                    "[Unit]\nDescription=LanLink Private Relay Server (No-TUN)\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nType=simple\nExecStart={exec_line}\nRestart=always\nRestartSec=3\nLimitNOFILE=65535\nPrivateTmp=true\nNoNewPrivileges=true\n\n[Install]\nWantedBy=multi-user.target\n"
                );
                fs::write("/etc/systemd/system/lanlink-relay.service", unit)
                    .map_err(|e| format!("写入 systemd 服务文件失败: {e}"))?;
                let _ = Command::new("systemctl").arg("daemon-reload").status();
                let st = Command::new("systemctl")
                    .args(["enable", "--now", "lanlink-relay"])
                    .status()
                    .map_err(|e| format!("启动 lanlink-relay.service 失败: {e}"))?;
                if !st.success() {
                    return Err("systemctl enable --now lanlink-relay 失败，请运行 `journalctl -u lanlink-relay` 查看原因".into());
                }
                let _ = Command::new("systemctl")
                    .args(["restart", "lanlink-relay"])
                    .status();
                pal.ok("私有中继服务器已注册为 systemd 服务 (lanlink-relay) 并启动！");
                print_relay_server_urls(&cfg, pal);
                return Ok(());
            }

            #[cfg(all(unix, not(target_os = "android")))]
            if has_procd_root_for_relay() {
                let exe = std::env::current_exe()
                    .unwrap_or_else(|_| PathBuf::from("/usr/local/bin/lanlink"));
                let exe_str = validate_service_path_arg(&exe, "可执行文件")?;
                let data_str = validate_service_path_arg(data_dir, "数据目录")?;
                let mut cmd_line = format!(
                    "'{exe_str}' relay-server start --foreground --data-dir '{data_str}'"
                );
                if let Some(et) = easytier_dir {
                    let et_str = validate_service_path_arg(et, "EasyTier 目录")?;
                    cmd_line.push_str(&format!(" --easytier-dir '{et_str}'"));
                }
                let script = format!(
                    "#!/bin/sh /etc/rc.common\nSTART=96\nSTOP=10\nUSE_PROCD=1\n\nstart_service() {{\n    procd_open_instance\n    procd_set_param command {cmd_line}\n    procd_set_param respawn 3600 5 5\n    procd_set_param stdout 1\n    procd_set_param stderr 1\n    procd_close_instance\n}}\n"
                );
                let init_path = Path::new("/etc/init.d/lanlink-relay");
                fs::write(init_path, script)
                    .map_err(|e| format!("写入 OpenWrt procd 脚本失败: {e}"))?;
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(init_path, fs::Permissions::from_mode(0o755));
                let _ = Command::new(init_path).arg("enable").status();
                let _ = Command::new(init_path).arg("restart").status();
                pal.ok("私有中继服务器已注册为 OpenWrt procd 服务并启动！");
                print_relay_server_urls(&cfg, pal);
                return Ok(());
            }

            // Detached background fallback (non-root Linux / container / macOS / Windows)
            let _ = stop_relay_server(data_dir, pal);
            let log_p = relay_server_log_path(data_dir);
            let log_out = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_p)
                .map_err(|e| format!("打开中继日志文件失败: {e}"))?;
            let log_err = log_out
                .try_clone()
                .map_err(|e| format!("复制日志句柄失败: {e}"))?;
            let mut cmd = Command::new(&core_bin);
            cmd.arg("-c")
                .arg(&toml_path)
                .stdin(Stdio::null())
                .stdout(Stdio::from(log_out))
                .stderr(Stdio::from(log_err));
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                unsafe {
                    cmd.pre_exec(|| {
                        libc::setsid();
                        Ok(())
                    });
                }
            }
            let child = cmd
                .spawn()
                .map_err(|e| format!("后台启动 easytier-core 失败: {e}"))?;
            write_private_file_atomic(
                &relay_server_pid_path(data_dir),
                child.id().to_string().as_bytes(),
            )?;
            pal.ok(&format!(
                "私有中继服务器已在后台常驻启动 (PID {} · 日志: {})",
                child.id(),
                log_p.display()
            ));
            print_relay_server_urls(&cfg, pal);
            Ok(())
        }
        other => Err(format!(
            "未知 relay-server 子命令: {other}（可用: start / stop / status / url / log）"
        )),
    }
}

// ============================================================================
// Encrypted Backup Export / Import (`lanlink backup`)
// ============================================================================

struct BackupCmdOpts {
    action: String,
    file: Option<PathBuf>,
    blob: Option<String>,
    passphrase: Option<String>,
    replace: bool,
    apply_settings: bool,
    stdout: bool,
}

fn resolve_backup_passphrase(explicit: Option<String>, confirm: bool) -> Result<String, String> {
    if let Some(p) = explicit.filter(|s| !s.is_empty()) {
        return Ok(p);
    }
    if let Ok(env_p) = std::env::var("LANLINK_BACKUP_PASSPHRASE") {
        if !env_p.is_empty() {
            return Ok(env_p);
        }
    }
    let p1 = prompt_sync("请输入备份加密口令 (至少 6 位): ")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "已取消".to_string())?;
    if confirm {
        let p2 = prompt_sync("请再次确认备份口令: ")
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "已取消".to_string())?;
        if p1 != p2 {
            return Err("两次输入的口令不一致".into());
        }
    }
    Ok(p1)
}

fn do_backup_command(
    client: &DaemonClient,
    opts: BackupCmdOpts,
    pal: Palette,
) -> Result<(), String> {
    match opts.action.trim().to_ascii_lowercase().as_str() {
        "export" => {
            let pass = resolve_backup_passphrase(opts.passphrase, true)?;
            let resp = client.export_backup(&pass)?;
            if opts.stdout {
                println!("{}", resp.blob);
                return Ok(());
            }
            let out_path = opts
                .file
                .unwrap_or_else(|| PathBuf::from(&resp.filename));
            let file_body = format!(
                "# LanLink Encrypted Backup (format={})\n# Rooms: {}, Custom Relays: {}, Port Forwards: {}\n{}\n",
                resp.format,
                resp.rooms_count,
                resp.custom_relays_count,
                resp.port_forwards_count,
                resp.blob
            );
            write_private_file_atomic(&out_path, file_body.as_bytes())?;
            pal.ok(&format!(
                "已导出加密备份至 {}（房间 {} 个 / 自定义节点 {} 个 / 端口规则 {} 条）",
                out_path.display(),
                resp.rooms_count,
                resp.custom_relays_count,
                resp.port_forwards_count
            ));
            Ok(())
        }
        "import" => {
            let blob = if let Some(inline) = opts.blob.filter(|s| !s.trim().is_empty()) {
                inline
            } else if let Some(path) = opts.file {
                fs::read_to_string(&path)
                    .map_err(|e| format!("读取备份文件 {} 失败: {e}", path.display()))?
            } else {
                return Err(
                    "导入备份需要指定 `--file <备份文件.llbak>` 或 `--blob \"LLBAK1:...\"`"
                        .to_string(),
                );
            };
            let pass = resolve_backup_passphrase(opts.passphrase, false)?;
            let resp = client.import_backup(&pass, &blob, opts.replace, opts.apply_settings)?;
            pal.ok(&format!(
                "加密备份恢复成功（模式: {} · 新增房间 {}，跳过重复 {}，自定义节点 {}，端口规则 {}）",
                resp.mode,
                resp.imported_rooms,
                resp.skipped_rooms,
                resp.imported_relays,
                resp.imported_forwards
            ));
            Ok(())
        }
        other => Err(format!("未知 backup 子命令: {other}（可用: export / import）")),
    }
}

fn do_log_command(data_dir: &Path, lines: usize, follow: bool, pal: Palette) -> Result<(), String> {
    if follow {
        #[cfg(all(unix, not(target_os = "android")))]
        if is_systemd_active() && data_dir == Path::new("/etc/lanlink") {
            pal.info("正在实时跟踪 systemd 日志（按 Ctrl+C 退出查看，后台服务不受影响）...");
            let _ = Command::new("journalctl")
                .args(["-u", "lanlink", "-n", &lines.to_string(), "-f"])
                .status();
            return Ok(());
        } else if is_procd_active() && data_dir == Path::new("/etc/lanlink") {
            pal.info("正在实时跟踪 OpenWrt procd 日志（按 Ctrl+C 退出查看，后台服务不受影响）...");
            let _ = Command::new("logread")
                .args(["-f", "-e", "lanlink"])
                .status();
            return Ok(());
        }

        let log_file = if data_dir.join("lanlink-core.log").is_file() {
            data_dir.join("lanlink-core.log")
        } else {
            daemon_log_path(data_dir)
        };
        if !log_file.is_file() {
            pal.warn("暂无日志文件可跟踪。");
            return Ok(());
        }
        pal.info(&format!(
            "正在实时跟踪 {}（按 Ctrl+C 退出查看，不影响后台联机）...",
            log_file.display()
        ));
        let _ = Command::new("tail")
            .args(["-n", &lines.to_string(), "-f"])
            .arg(&log_file)
            .status();
        return Ok(());
    }

    // Prefer structured logs from live daemon snapshot if running
    if let Some(client) = DaemonClient::try_connect(data_dir) {
        if let Ok(snap) = client.snapshot() {
            println!(
                "\n{}[最近运行日志 ({} 条)]{}",
                pal.cyan,
                snap.recent_logs.len().min(lines),
                pal.reset
            );
            let skip = snap.recent_logs.len().saturating_sub(lines);
            for l in snap.recent_logs.iter().skip(skip) {
                let lv_color = match l.level.as_str() {
                    "ok" => pal.green,
                    "warn" => pal.yellow,
                    "error" => pal.red,
                    _ => pal.dim,
                };
                println!(
                    "  {}[{}]{} [{}] {}",
                    lv_color,
                    l.level.to_uppercase(),
                    pal.reset,
                    sanitize_for_terminal(&l.source),
                    sanitize_for_terminal(&l.message)
                );
            }
            println!();
            return Ok(());
        }
    }

    // Fallback to on-disk log file (bounded to last 256 KB so huge log files never OOM)
    let log_file = if data_dir.join("lanlink-core.log").is_file() {
        data_dir.join("lanlink-core.log")
    } else {
        daemon_log_path(data_dir)
    };
    if let Ok(mut file) = fs::File::open(&log_file) {
        use std::io::{Read, Seek, SeekFrom};
        const MAX_TAIL_BYTES: u64 = 256 * 1024;
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let truncated_head = len > MAX_TAIL_BYTES;
        if truncated_head {
            let _ = file.seek(SeekFrom::End(-(MAX_TAIL_BYTES as i64)));
        }
        let mut raw = Vec::new();
        let _ = file.read_to_end(&mut raw);
        let text = String::from_utf8_lossy(&raw);
        let mut iter = text.lines();
        if truncated_head {
            // Drop partial first line when seeking mid-file
            let _ = iter.next();
        }
        let all: Vec<&str> = iter.collect();
        let capped = lines.clamp(1, 2000);
        let skip = all.len().saturating_sub(capped);
        for line in all.into_iter().skip(skip) {
            println!("  {}", sanitize_for_terminal(line));
        }
        Ok(())
    } else {
        pal.warn("暂无运行日志。");
        Ok(())
    }
}

#[cfg(unix)]
fn is_safe_root_script(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            meta.file_type().is_file()
                && meta.uid() == 0
                && (meta.mode() & 0o022) == 0
        }
        Err(_) => false,
    }
}

#[cfg(unix)]
fn find_cached_install_script() -> Option<PathBuf> {
    let elevated = is_elevated_admin();
    let mut candidates: Vec<PathBuf> = vec![PathBuf::from("/usr/local/lib/lanlink/install-linux.sh")];
    // Never load scripts from `$HOME` when running elevated (e.g. `sudo -E`) to prevent local privilege escalation.
    if !elevated {
        if let Ok(h) = std::env::var("HOME") {
            candidates.push(PathBuf::from(h).join(".local/lib/lanlink/install-linux.sh"));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            candidates.push(p.join("install-linux.sh"));
        }
    }
    candidates.into_iter().find(|p| {
        if elevated {
            is_safe_root_script(p)
        } else {
            p.is_file()
        }
    })
}

#[cfg(unix)]
fn resolve_signed_release_tag(agent: &ureq::Agent, requested: Option<&str>) -> Result<String, String> {
    if let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        let tag = if raw.starts_with('v') {
            raw.to_string()
        } else {
            format!("v{raw}")
        };
        if !tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err("版本号包含非法字符".to_string());
        }
        return Ok(tag);
    }

    let api_urls = [
        "https://api.github.com/repos/x1BF52/LanLink/releases?per_page=10",
        "https://api.github.com/repos/x1BF52/LanLink/releases/latest",
    ];
    for api in api_urls {
        if let Ok(resp) = agent
            .get(api)
            .set("User-Agent", "LanLink-CLI")
            .set("Accept", "application/vnd.github+json")
            .call()
        {
            if let Some(val) = resp
                .into_string()
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            {
                let items: Vec<&serde_json::Value> = if let Some(arr) = val.as_array() {
                    arr.iter().collect()
                } else {
                    vec![&val]
                };
                for rel in items {
                    if rel.get("draft").and_then(|v| v.as_bool()) == Some(true) {
                        continue;
                    }
                    let has_sig = rel
                        .get("assets")
                        .and_then(|v| v.as_array())
                        .is_some_and(|assets| {
                            assets.iter().any(|a| {
                                matches!(
                                    a.get("name").and_then(|n| n.as_str()),
                                    Some("SHA256SUMS.sig") | Some("install-linux.sh.sig")
                                )
                            })
                        });
                    if !has_sig {
                        continue;
                    }
                    if let Some(tag) = rel.get("tag_name").and_then(|t| t.as_str()) {
                        let t = tag.trim();
                        if !t.is_empty()
                            && t.chars()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                        {
                            return Ok(t.to_string());
                        }
                    }
                }
            }
        }
    }
    Err("未能从 GitHub Release 获取带 Ed25519 签名的安装脚本版本，请检查网络或使用 --version 指定版本".to_string())
}

#[cfg(unix)]
fn read_http_bytes_bounded(resp: ureq::Response, max_bytes: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(max_bytes + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    Some(buf)
}

#[cfg(unix)]
fn fetch_install_script_to_temp(version: Option<&str>) -> Result<PathBuf, String> {
    use sha2::{Digest, Sha256};

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(20))
        .build();

    let tag = resolve_signed_release_tag(&agent, version)?;
    let base_canonical = format!("https://github.com/x1BF52/LanLink/releases/download/{tag}");
    let script_canonical = format!("{base_canonical}/install-linux.sh");
    let sums_canonical = format!("{base_canonical}/SHA256SUMS");
    let sums_sig_canonical = format!("{base_canonical}/SHA256SUMS.sig");
    let legacy_sig_canonical = format!("{script_canonical}.sig");

    let mut prefixes: Vec<String> = Vec::new();
    if let Ok(mirror) = std::env::var("LANLINK_MIRROR") {
        let m = mirror.trim().trim_end_matches('/');
        if m.starts_with("https://") {
            prefixes.push(format!("{m}/"));
        }
    }
    for p in RELEASE_MIRROR_PREFIXES {
        prefixes.push((*p).to_string());
    }

    let mut last_err = "所有镜像均下载失败".to_string();
    for prefix in &prefixes {
        let script_url = format!("{prefix}{script_canonical}");
        let Ok(resp) = agent.get(&script_url).set("User-Agent", "LanLink-CLI").call() else {
            continue;
        };
        let Some(body_bytes) = read_http_bytes_bounded(resp, 512 * 1024) else {
            last_err = format!("镜像 {script_url} 返回的脚本体积异常");
            continue;
        };
        let Ok(body_str) = std::str::from_utf8(&body_bytes) else {
            last_err = format!("镜像 {script_url} 返回的内容非有效文本");
            continue;
        };
        let valid_shebang =
            body_str.starts_with("#!/bin/sh") || body_str.starts_with("#!/usr/bin/env bash");
        if !valid_shebang || !body_str.contains("LanLink") {
            last_err = format!("镜像 {script_url} 返回的内容非有效安装脚本");
            continue;
        }
        let sha_hex = hex::encode(Sha256::digest(&body_bytes));

        // 1. Prefer unified SHA256SUMS + SHA256SUMS.sig
        let sums_url = format!("{prefix}{sums_canonical}");
        let sums_sig_url = format!("{prefix}{sums_sig_canonical}");
        let mut verified = false;
        if let (Ok(m_resp), Ok(s_resp)) = (
            agent.get(&sums_url).set("User-Agent", "LanLink-CLI").call(),
            agent
                .get(&sums_sig_url)
                .set("User-Agent", "LanLink-CLI")
                .call(),
        ) {
            if let (Some(sums_bytes), Ok(sig_text)) = (
                read_http_bytes_bounded(m_resp, 256 * 1024),
                s_resp.into_string(),
            ) {
                match lanlink_core::updater::verify_sha256sums_manifest(
                    &sums_bytes,
                    &sig_text,
                    "install-linux.sh",
                ) {
                    Ok(expected_sha) if expected_sha == sha_hex => {
                        verified = true;
                    }
                    Ok(_) => {
                        last_err =
                            "安装脚本 SHA-256 与官方签名清单 SHA256SUMS 不一致（已拒绝执行）"
                                .to_string();
                        continue;
                    }
                    Err(e) => {
                        last_err =
                            format!("SHA256SUMS 官方 Ed25519 签名校验失败（已拒绝执行）: {e}");
                        continue;
                    }
                }
            }
        }

        // 2. Fallback to legacy per-file install-linux.sh.sig (e.g. v0.9.1-rc15)
        if !verified {
            let legacy_sig_url = format!("{prefix}{legacy_sig_canonical}");
            let Ok(sig_resp) = agent
                .get(&legacy_sig_url)
                .set("User-Agent", "LanLink-CLI")
                .call()
            else {
                last_err = format!("未能下载官方签名文件 ({sums_sig_url})");
                continue;
            };
            let Ok(sig_text) = sig_resp.into_string() else {
                last_err = "读取签名文件内容失败".to_string();
                continue;
            };
            if let Err(e) = lanlink_core::updater::verify_release_signature(&sha_hex, &sig_text) {
                last_err = format!("安装脚本 Ed25519 官方签名校验失败（已拒绝执行）: {e}");
                continue;
            }
        }

        use std::os::unix::fs::OpenOptionsExt;
        let out = std::env::temp_dir()
            .join(format!("lanlink-install-{}.sh", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&out)
            .map_err(|e| format!("创建临时更新脚本失败: {e}"))?;
        file.write_all(&body_bytes)
            .map_err(|e| format!("写入临时更新脚本失败: {e}"))?;
        let _ = file.sync_all();
        return Ok(out);
    }
    Err(format!(
        "下载并验签在线安装/更新脚本失败: {last_err}"
    ))
}

fn do_update_command(version: Option<String>, pal: Palette) -> Result<(), String> {
    #[cfg(not(unix))]
    {
        let _ = (version, pal);
        Err("命令行一键更新仅支持 Linux/Unix，Windows 请使用桌面客户端内热更新".to_string())
    }
    #[cfg(unix)]
    {
        pal.info("正在拉取并校验 Ed25519 官方签名安装脚本，执行平滑升级（保留全部房间配置）...");
        let script = fetch_install_script_to_temp(version.as_deref())?;
        let mut cmd = Command::new("sh");
        cmd.arg(&script).arg("--update");
        if let Some(v) = version {
            cmd.arg("--version").arg(v);
        }
        let status = cmd
            .status()
            .map_err(|e| format!("执行更新脚本失败: {e}"))?;
        let _ = fs::remove_file(&script);
        if status.success() {
            Ok(())
        } else {
            Err("更新流程未完成，请查看上方输出信息".to_string())
        }
    }
}

fn do_uninstall_command(keep_data: bool, pal: Palette) -> Result<(), String> {
    #[cfg(not(unix))]
    {
        let _ = (keep_data, pal);
        Err("命令行一键卸载仅支持 Linux/Unix".to_string())
    }
    #[cfg(unix)]
    {
        let (script, is_temp) = if let Some(cached) = find_cached_install_script() {
            (cached, false)
        } else {
            pal.info("本地未找到卸载脚本缓存，正在拉取并验签官方卸载脚本...");
            (fetch_install_script_to_temp(None)?, true)
        };
        let mut cmd = Command::new("sh");
        cmd.arg(&script).arg("--uninstall");
        if keep_data {
            cmd.arg("--keep-data");
        }
        let status = cmd
            .status()
            .map_err(|e| format!("执行卸载脚本失败: {e}"))?;
        if is_temp {
            let _ = fs::remove_file(&script);
        }
        if status.success() {
            Ok(())
        } else {
            Err("卸载流程未完成".to_string())
        }
    }
}

// ============================================================================
// 233boy-Style Interactive Management Panel (`lanlink`)
// ============================================================================

fn print_panel_header(snap: &AppSnapshot, client: &DaemonClient, pal: Palette) {
    let svc = if is_systemd_active() {
        format!("{}运行中{} (systemd · PID {})", pal.green, pal.reset, client.pid)
    } else if is_procd_active() {
        format!("{}运行中{} (OpenWrt procd · PID {})", pal.green, pal.reset, client.pid)
    } else {
        format!("{}运行中{} (后台常驻 · PID {})", pal.green, pal.reset, client.pid)
    };
    println!(
        "\n{}=========================================================={}",
        pal.cyan, pal.reset
    );
    println!(
        "{}  LanLink v{}  ·  虚拟局域网联机管理面板 (Linux){}",
        pal.bold, snap.core_version, pal.reset
    );
    println!(
        "{}=========================================================={}",
        pal.cyan, pal.reset
    );
    println!(
        "  服务状态: {svc}   昵称: {}{}{}",
        pal.bold,
        sanitize_for_terminal(&snap.settings.nickname),
        pal.reset
    );
    if !snap.sessions.is_empty() {
        let s = &snap.session;
        let title = if s.label.is_empty() {
            &s.room_name
        } else {
            &s.label
        };
        let st_color = match s.status {
            SessionStatus::Connected => pal.green,
            SessionStatus::Starting => pal.yellow,
            _ => pal.red,
        };
        println!(
            "  联机状态: {}{}{} ({} 房活跃) · {}",
            st_color,
            status_label(s.status),
            pal.reset,
            snap.sessions.len(),
            mode_short(s.mode)
        );
        println!(
            "  当前房间: {}{}{} [{}] | 本机 {}{}{} | 成员 {} 人",
            pal.bold,
            sanitize_for_terminal(title),
            pal.reset,
            role_label(s.role),
            pal.green,
            sanitize_for_terminal(if s.virtual_ip.is_empty() {
                "-"
            } else {
                &s.virtual_ip
            }),
            pal.reset,
            snap.peers.len()
        );
    } else {
        println!(
            "  联机状态: {}未连接{}  |  已保存房间: {} 个",
            pal.yellow,
            pal.reset,
            snap.rooms.len()
        );
    }
    println!(
        "{}----------------------------------------------------------{}",
        pal.dim, pal.reset
    );
    println!(
        "  {}1.{} 一键开房 (创建/启动房主并输出邀请口令)",
        pal.green, pal.reset
    );
    println!(
        "  {}2.{} 加入房间 (粘贴微信/QQ 邀请口令)",
        pal.green, pal.reset
    );
    println!(
        "  {}3.{} 邀请口令 & 成员列表 (查看 IP / 延迟 / 戳一戳)",
        pal.cyan, pal.reset
    );
    println!(
        "  {}4.{} 房间管理 (多连启动 / 切换焦点 / 新建 / 删除)",
        pal.cyan, pal.reset
    );
    println!(
        "  {}5.{} 断开 / 重启联机",
        pal.yellow, pal.reset
    );
    println!(
        "{}----------------------------------------------------------{}",
        pal.dim, pal.reset
    );
    println!(
        "  {}6.{} 模式与端口转发 (TUN / 免权限 / 应用预设 / 广播)",
        pal.cyan, pal.reset
    );
    println!(
        "  {}7.{} 公共节点管理 (测速 / 同步最新社区节点 / 启停)",
        pal.cyan, pal.reset
    );
    println!(
        "  {}8.{} 系统设置 (修改昵称 / 后台日志 / 网络诊断)",
        pal.cyan, pal.reset
    );
    println!(
        "  {}9.{} 更新 LanLink / 卸载管理",
        pal.magenta, pal.reset
    );
    println!(
        "  {}0.{} 退出面板{}（保持后台联机不断线）{}",
        pal.dim, pal.reset, pal.dim, pal.reset
    );
    println!(
        "{}=========================================================={}",
        pal.cyan, pal.reset
    );
    println!(
        "  {}快捷命令: lanlink host | join | url | status | peers | stop | log{}",
        pal.dim, pal.reset
    );
}

fn menu_quick_host(client: &DaemonClient, pal: Palette) -> io::Result<()> {
    let Ok(snap) = client.snapshot() else {
        pal.err("读取状态失败");
        return Ok(());
    };
    println!("\n{}--- 一键开房 ---{}", pal.cyan, pal.reset);
    println!("  1. 启动默认房主房间（若无则自动新建保存）");
    println!("  2. 新建一个常驻房主房间（可自定义名称）");
    println!("  3. 开一个临时房间（不占常用房间列表）");
    println!("  0. 返回");
    let Some(choice) = prompt_sync("请选择 [0-3] (默认 1): ")? else {
        return Ok(());
    };
    let choice = if choice.is_empty() { "1" } else { choice.as_str() };
    if choice == "0" {
        return Ok(());
    }

    let concurrent = if !snap.sessions.is_empty() && matches!(choice, "1" | "2" | "3") {
        let Some(c) = prompt_sync("当前已有运行中房间：1=同时多连  2=替换当前 [1]: ")? else {
            return Ok(());
        };
        c != "2"
    } else {
        false
    };

    let res = match choice {
        "1" => do_host_command(
            client,
            HostCmdOpts {
                concurrent,
                ..Default::default()
            },
            pal,
        ),
        "2" => {
            let Some(name) = prompt_sync("房间名称 (留空自动命名): ")? else {
                return Ok(());
            };
            let Some(m) = prompt_sync("连接模式 (1=TUN虚拟局域网  2=No-TUN免权限) [1]: ")? else {
                return Ok(());
            };
            let mode = if m == "2" { Some("no-tun") } else { Some("tun") };
            let name_opt = if name.is_empty() { None } else { Some(name) };
            do_host_command(
                client,
                HostCmdOpts {
                    mode_arg: mode,
                    name: name_opt,
                    force_new: true,
                    concurrent,
                    ..Default::default()
                },
                pal,
            )
        }
        "3" => do_host_command(
            client,
            HostCmdOpts {
                ephemeral: true,
                concurrent,
                ..Default::default()
            },
            pal,
        ),
        _ => return Ok(()),
    };
    if let Err(e) = res {
        pal.err(&format_cli_error(&e));
    }
    press_enter_to_continue(pal);
    Ok(())
}

fn menu_join_invite(client: &DaemonClient, pal: Palette) -> io::Result<()> {
    let Ok(snap) = client.snapshot() else {
        pal.err("读取状态失败");
        return Ok(());
    };
    println!("\n{}--- 加入房间 ---{}", pal.cyan, pal.reset);
    let Some(raw) = prompt_sync("请粘贴邀请口令或整条微信/QQ 邀请消息 (回车返回): ")? else {
        return Ok(());
    };
    if raw.is_empty() {
        return Ok(());
    }
    let token = extract_invite_token(&raw).unwrap_or_else(|| raw.clone());
    let payload = match decode_invite(&token) {
        Ok(p) => p,
        Err(e) => {
            pal.err(&format!("邀请口令无效: {e}"));
            press_enter_to_continue(pal);
            return Ok(());
        }
    };
    let secret = if payload.room_secret.as_deref().unwrap_or("").is_empty() {
        let Some(s) = prompt_sync("该口令不含密码，请输入房间密码: ")? else {
            return Ok(());
        };
        if s.is_empty() {
            pal.warn("未输入密码，已取消。");
            return Ok(());
        }
        Some(s)
    } else {
        None
    };

    let concurrent = if !snap.sessions.is_empty() {
        let Some(c) = prompt_sync("当前已有运行中房间：1=同时多连  2=替换当前 [1]: ")? else {
            return Ok(());
        };
        c != "2"
    } else {
        false
    };

    if let Err(e) = do_join_command(
        client,
        &raw,
        None,
        secret.as_deref(),
        None,
        false,
        concurrent,
        pal,
    ) {
        pal.err(&format_cli_error(&e));
    }
    press_enter_to_continue(pal);
    Ok(())
}

fn menu_invite_and_peers(client: &DaemonClient, pal: Palette) -> io::Result<()> {
    let Ok(snap) = client.snapshot() else {
        pal.err("读取状态失败");
        return Ok(());
    };
    if snap.sessions.is_empty() {
        pal.warn("当前没有活跃房间。");
        press_enter_to_continue(pal);
        return Ok(());
    }
    let focused_is_ephemeral = snap
        .sessions
        .iter()
        .find(|s| snap.focused_session_id.as_deref() == Some(s.session_id.as_str()))
        .map(|s| s.is_ephemeral)
        .unwrap_or(false);
    print_peers_table(&snap, pal);
    println!("  1. 打印当前房间邀请口令");
    println!("  2. 戳一戳在线成员");
    if focused_is_ephemeral {
        println!("  3. 收藏当前临时房间为常用房间");
    }
    println!("  0. 返回");
    let Some(c) = prompt_sync("请选择: ")? else {
        return Ok(());
    };
    match c.as_str() {
        "1" => match client.generate_invite(&GenerateInviteRequest {
            include_secret: true,
            include_relays: true,
            room_id: None,
        }) {
            Ok(inv) => print_invite_card(&snap, &inv, pal),
            Err(e) => pal.err(&format_cli_error(&e)),
        },
        "2" => {
            let remotes: Vec<_> = snap.peers.iter().filter(|p| !p.is_self).collect();
            if remotes.is_empty() {
                pal.warn("当前房间没有其他在线成员。");
            } else {
                for (i, p) in remotes.iter().enumerate() {
                    println!(
                        "  {}. {} ({})",
                        i + 1,
                        sanitize_for_terminal(&p.hostname),
                        sanitize_for_terminal(&p.virtual_ip)
                    );
                }
                if let Some(pick) = prompt_sync("输入要戳的成员序号: ")? {
                    if let Some(p) = pick
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| idx.checked_sub(1))
                        .and_then(|i| remotes.get(i))
                    {
                        match client.poke_peer(&PokePeerRequest {
                            session_id: snap.focused_session_id.clone(),
                            target_ip: p.virtual_ip.clone(),
                        }) {
                            Ok(t) => pal.ok(&format!(
                                "已戳一下「{}」！",
                                sanitize_for_terminal(&t)
                            )),
                            Err(e) => pal.err(&format_cli_error(&e)),
                        }
                    } else {
                        pal.warn("无效序号");
                    }
                }
            }
        }
        "3" if focused_is_ephemeral => {
            if let Some(lbl) = prompt_sync("输入收藏名称 (留空使用默认): ")? {
                let l = if lbl.is_empty() { None } else { Some(lbl) };
                match client.save_current_session(l, snap.focused_session_id.clone()) {
                    Ok(r) => pal.ok(&format!(
                        "已收藏为常用房间「{}」",
                        sanitize_for_terminal(&r.label)
                    )),
                    Err(e) => pal.err(&format_cli_error(&e)),
                }
            }
        }
        _ => return Ok(()),
    }
    press_enter_to_continue(pal);
    Ok(())
}

fn menu_rooms_manage(client: &DaemonClient, pal: Palette) -> io::Result<()> {
    let Ok(snap) = client.snapshot() else {
        pal.err("读取状态失败");
        return Ok(());
    };
    print_rooms_list(&snap, pal);
    println!("  1. 启动指定房间（支持多连）");
    println!("  2. 切换多连焦点房间");
    println!("  3. 新建自定义房主房间");
    println!("  4. 删除已保存房间");
    println!("  0. 返回");
    let Some(c) = prompt_sync("请选择 [0-4]: ")? else {
        return Ok(());
    };
    match c.as_str() {
        "1" => {
            if snap.rooms.is_empty() {
                pal.warn("暂无已保存房间。");
            } else if let Some(s) = prompt_sync("输入房间序号: ")? {
                if let Some(room) = s
                    .parse::<usize>()
                    .ok()
                    .and_then(|idx| idx.checked_sub(1))
                    .and_then(|i| snap.rooms.get(i))
                {
                    let concurrent = if !snap.sessions.is_empty() {
                        let c2 = prompt_sync("1=同时多连  2=替换当前 [1]: ")?
                            .unwrap_or_default();
                        c2 != "2"
                    } else {
                        false
                    };
                    match client.start_active_room(Some(&room.id), concurrent) {
                        Ok(()) => pal.ok(&format!(
                            "已启动房间「{}」",
                            sanitize_for_terminal(&room.label)
                        )),
                        Err(e) => pal.err(&format_cli_error(&e)),
                    }
                } else {
                    pal.warn("无效序号");
                }
            }
        }
        "2" => {
            if snap.sessions.len() < 2 {
                pal.warn("当前少于 2 个活跃房间，无需切换。");
            } else {
                for (i, s) in snap.sessions.iter().enumerate() {
                    println!(
                        "  {}. {} [{}] {}",
                        i + 1,
                        sanitize_for_terminal(&s.label),
                        role_label(s.session.role),
                        sanitize_for_terminal(&s.session.virtual_ip)
                    );
                }
                if let Some(s) = prompt_sync("选择要切换为焦点的序号: ")? {
                    if let Some(sess) = s
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| idx.checked_sub(1))
                        .and_then(|i| snap.sessions.get(i))
                    {
                        match client.focus_session(&sess.session_id) {
                            Ok(()) => pal.ok("已切换焦点房间"),
                            Err(e) => pal.err(&format_cli_error(&e)),
                        }
                    } else {
                        pal.warn("无效序号");
                    }
                }
            }
        }
        "3" => {
            let Some(label) = prompt_sync("房间名称: ")? else {
                return Ok(());
            };
            if label.is_empty() {
                return Ok(());
            }
            let rn = prompt_sync("自定义房间号 (留空自动生成): ")?.unwrap_or_default();
            let rs = prompt_sync("自定义房间密码 (留空自动生成): ")?.unwrap_or_default();
            let m = prompt_sync("连接模式 (1=TUN  2=No-TUN) [1]: ")?.unwrap_or_default();
            let br = prompt_sync("开启局域网广播转发 (MC/局域网刷房)? [y/N]: ")?
                .unwrap_or_default();
            let mode = if m == "2" {
                NetworkMode::NoTun
            } else {
                NetworkMode::Tun
            };
            let created_res = if rn.is_empty() && rs.is_empty() && !br.eq_ignore_ascii_case("y") {
                client.create_quick_room(Some(label), Some(mode))
            } else {
                let gen_suffix = &generate_random_token()[..6];
                let room_name = if rn.is_empty() {
                    format!("lanlink-{gen_suffix}")
                } else {
                    rn
                };
                let room_secret = if rs.is_empty() {
                    generate_random_token()[..12].to_string()
                } else {
                    rs
                };
                client.create_room(&RoomProfileInput {
                    label,
                    role: RoomRole::Host,
                    mode,
                    room_name,
                    room_secret,
                    peer_uris: Vec::new(),
                    use_public_relays: true,
                    civ6_addon: false,
                    broadcast_relay: br.eq_ignore_ascii_case("y"),
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: None,
                    local_virtual_ip: None,
                    proxy_networks: Vec::new(),
                    accept_routes: Vec::new(),
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                })
            };
            match created_res {
                Ok(r) => {
                    let _ = client.select_room(&r.id);
                    pal.ok(&format!(
                        "已创建房间「{}」(房间号: {})",
                        sanitize_for_terminal(&r.label),
                        sanitize_for_terminal(&r.room_name)
                    ));
                }
                Err(e) => pal.err(&format_cli_error(&e)),
            }
        }
        "4" => {
            if let Some(s) = prompt_sync("输入要删除的房间序号: ")? {
                if let Some(room) = s
                    .parse::<usize>()
                    .ok()
                    .and_then(|idx| idx.checked_sub(1))
                    .and_then(|i| snap.rooms.get(i))
                {
                    match client.delete_room(&room.id) {
                        Ok(()) => pal.ok(&format!(
                            "已删除房间「{}」",
                            sanitize_for_terminal(&room.label)
                        )),
                        Err(e) => pal.err(&format_cli_error(&e)),
                    }
                } else {
                    pal.warn("无效序号");
                }
            }
        }
        _ => return Ok(()),
    }
    press_enter_to_continue(pal);
    Ok(())
}

fn menu_stop_or_restart(
    client: &DaemonClient,
    data_dir: &Path,
    pal: Palette,
) -> io::Result<bool> {
    println!("\n{}--- 断开 / 重启 ---{}", pal.yellow, pal.reset);
    println!("  1. 断开当前焦点房间");
    println!("  2. 断开全部房间（保留后台守护进程）");
    println!("  3. 重启当前活跃房间");
    println!("  4. 彻底停止后台守护进程（systemd/后台常驻）");
    println!("  0. 返回");
    let Some(c) = prompt_sync("请选择 [0-4]: ")? else {
        return Ok(false);
    };
    match c.as_str() {
        "1" => match client.snapshot() {
            Ok(snap) => match client.stop_session(snap.focused_session_id.as_deref(), false) {
                Ok(()) => pal.ok("已断开当前焦点房间"),
                Err(e) => pal.err(&format_cli_error(&e)),
            },
            Err(e) => pal.err(&format_cli_error(&e)),
        },
        "2" => match client.stop_session(None, true) {
            Ok(()) => pal.ok("已断开全部房间"),
            Err(e) => pal.err(&format_cli_error(&e)),
        },
        "3" => match client.snapshot() {
            Ok(snap) => {
                let room_ids: Vec<String> = snap
                    .sessions
                    .iter()
                    .filter_map(|s| s.room_id.clone())
                    .collect();
                if let Err(e) = client.stop_session(None, true) {
                    pal.err(&format_cli_error(&e));
                } else {
                    let mut had_err = false;
                    if room_ids.is_empty() {
                        if let Err(e) = client.start_active_room(None, false) {
                            pal.err(&format_cli_error(&e));
                            had_err = true;
                        }
                    } else {
                        for (i, id) in room_ids.iter().enumerate() {
                            if let Err(e) = client.start_active_room(Some(id), i > 0) {
                                pal.err(&format_cli_error(&e));
                                had_err = true;
                            }
                        }
                    }
                    if !had_err {
                        pal.ok("已完成重启");
                    }
                }
            }
            Err(e) => pal.err(&format_cli_error(&e)),
        },
        "4" => {
            stop_daemon_service(data_dir, Some(client), pal);
            return Ok(true);
        }
        _ => return Ok(false),
    }
    press_enter_to_continue(pal);
    Ok(false)
}

fn menu_mode_and_ports(client: &DaemonClient, pal: Palette) -> io::Result<()> {
    let Ok(snap) = client.snapshot() else {
        pal.err("读取状态失败");
        return Ok(());
    };
    println!("\n{}--- 连接模式 / 端口转发 / 广播 ---{}", pal.cyan, pal.reset);
    println!("  默认模式 : {}", mode_label(snap.settings.preferred_mode));
    println!(
        "  当前广播 : {} (端口: {:?})",
        if snap.broadcast_relay.enabled {
            "运行中"
        } else {
            "关闭"
        },
        snap.broadcast_relay.ports
    );
    println!("  端口规则 : {} 条", snap.port_forwards.len());
    println!();
    println!("  1. 切换模式为 TUN (虚拟局域网)");
    println!("  2. 切换模式为 No-TUN (免权限端口隧道)");
    println!("  3. 开关常用应用/游戏端口预设 (SSH / RDP / MC / Sunshine...)");
    println!("  4. 添加自定义端口转发规则");
    println!("  5. 删除端口转发规则");
    println!("  6. 开关当前房间的局域网广播转发");
    println!("  0. 返回");
    let Some(c) = prompt_sync("请选择 [0-6]: ")? else {
        return Ok(());
    };
    match c.as_str() {
        "1" | "2" => {
            let mode = if c == "1" {
                NetworkMode::Tun
            } else {
                NetworkMode::NoTun
            };
            check_linux_tun_hint(mode, pal);
            let mut settings = snap.settings.clone();
            settings.preferred_mode = mode;
            if let Err(e) = client.update_settings(&settings) {
                pal.err(&format_cli_error(&e));
            } else if !snap.sessions.is_empty() {
                match client.switch_mode(mode, None) {
                    Ok(()) => pal.ok(&format!("已切换为 {}", mode_label(mode))),
                    Err(e) => pal.err(&format_cli_error(&e)),
                }
            } else {
                pal.ok(&format!("默认模式已设为 {}", mode_label(mode)));
            }
        }
        "3" => {
            let presets = match client.get_game_presets() {
                Ok(list) => list,
                Err(e) => {
                    pal.err(&format_cli_error(&e));
                    press_enter_to_continue(pal);
                    return Ok(());
                }
            };
            for (i, p) in presets.iter().enumerate() {
                let ports: Vec<String> = p
                    .ports
                    .iter()
                    .map(|r| format!("{:?}:{}", r.protocol, r.port))
                    .collect();
                println!(
                    "  {:>2}. {} ({})",
                    i + 1,
                    sanitize_for_terminal(&p.name_zh),
                    ports.join(", ")
                );
            }
            if let Some(pick) = prompt_sync("输入预设序号: ")? {
                if let Some(p) = pick
                    .parse::<usize>()
                    .ok()
                    .and_then(|idx| idx.checked_sub(1))
                    .and_then(|i| presets.get(i))
                {
                    let act = prompt_sync("1=启用  2=关闭 [1]: ")?.unwrap_or_default();
                    let enable = act != "2";
                    match client.toggle_game_preset(&p.id, enable) {
                        Ok(n) => pal.ok(&format!(
                            "已{}预设「{}」(影响 {n} 条端口规则)",
                            if enable { "启用" } else { "关闭" },
                            sanitize_for_terminal(&p.name_zh)
                        )),
                        Err(e) => pal.err(&format_cli_error(&e)),
                    }
                } else {
                    pal.warn("无效序号");
                }
            }
        }
        "4" => {
            let Some(name) = prompt_sync("规则名称 (如 SSH / MC): ")? else {
                return Ok(());
            };
            if name.is_empty() {
                return Ok(());
            }
            let proto_s = prompt_sync("协议 (tcp / udp) [tcp]: ")?.unwrap_or_default();
            let protocol = if proto_s.eq_ignore_ascii_case("udp") {
                PortProtocol::Udp
            } else {
                PortProtocol::Tcp
            };
            let Some(port_s) = prompt_sync("端口号 (1-65535): ")? else {
                return Ok(());
            };
            if let Ok(port) = port_s.parse::<u16>() {
                match client.add_port_forward(&AddPortForwardRequest {
                    name,
                    protocol,
                    local_port: port,
                    remote_port: port,
                    preset_id: None,
                    room_id: None,
                    remote_ip: None,
                }) {
                    Ok(()) => pal.ok("已添加端口转发规则"),
                    Err(e) => pal.err(&format_cli_error(&e)),
                }
            } else {
                pal.err("端口号无效");
            }
        }
        "5" => {
            if snap.port_forwards.is_empty() {
                pal.warn("当前没有端口转发规则。");
            } else {
                for (i, pf) in snap.port_forwards.iter().enumerate() {
                    println!(
                        "  {:>2}. {} ({:?} {} -> {})",
                        i + 1,
                        sanitize_for_terminal(&pf.name),
                        pf.protocol,
                        pf.local_port,
                        pf.remote_port
                    );
                }
                if let Some(pick) = prompt_sync("输入要删除的序号: ")? {
                    if let Some(pf) = pick
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| idx.checked_sub(1))
                        .and_then(|i| snap.port_forwards.get(i))
                    {
                        match client.delete_port_forward(&pf.id) {
                            Ok(()) => pal.ok("已删除规则"),
                            Err(e) => pal.err(&format_cli_error(&e)),
                        }
                    } else {
                        pal.warn("无效序号");
                    }
                }
            }
        }
        "6" => {
            let next = !snap.broadcast_relay.enabled;
            let ports = if next {
                let p = prompt_sync("自定义广播 UDP 端口（逗号分隔，留空默认 4445）: ")?
                    .unwrap_or_default();
                let parsed: Vec<u16> = p
                    .split([',', ' ', '，'])
                    .filter_map(|s| s.trim().parse::<u16>().ok())
                    .filter(|&v| v > 0)
                    .collect();
                if parsed.is_empty() {
                    None
                } else {
                    Some(parsed)
                }
            } else {
                None
            };
            match client.toggle_broadcast(next, ports, snap.focused_session_id.as_deref()) {
                Ok(()) => pal.ok(if next {
                    "已为当前房间开启局域网广播转发"
                } else {
                    "已关闭当前房间局域网广播转发"
                }),
                Err(e) => pal.err(&format_cli_error(&e)),
            }
        }
        _ => return Ok(()),
    }
    press_enter_to_continue(pal);
    Ok(())
}

fn print_relays_table(snap: &AppSnapshot, pal: Palette) {
    println!("\n{}[公共节点列表]{}", pal.cyan, pal.reset);
    for (i, r) in snap.relays.iter().enumerate() {
        let en = if r.enabled {
            format!("{}[启用]{}", pal.green, pal.reset)
        } else {
            format!("{}[停用]{}", pal.dim, pal.reset)
        };
        let rtt = match (r.reachable, r.last_rtt_ms) {
            (Some(true), Some(ms)) if ms < 60.0 => {
                format!("{}{:.0}ms{}", pal.green, ms, pal.reset)
            }
            (Some(true), Some(ms)) if ms < 150.0 => {
                format!("{}{:.0}ms{}", pal.yellow, ms, pal.reset)
            }
            (Some(true), Some(ms)) => format!("{}{:.0}ms{}", pal.red, ms, pal.reset),
            (Some(false), _) => format!("{}超时{}", pal.red, pal.reset),
            _ => format!("{}未测{}", pal.dim, pal.reset),
        };
        println!(
            "  {:>2}. {} {:<24} {:<8} {}",
            i + 1,
            en,
            sanitize_for_terminal(&r.name),
            rtt,
            sanitize_for_terminal(&r.uri)
        );
    }
    println!();
}

fn menu_relays_manage(client: &DaemonClient, pal: Palette) -> io::Result<()> {
    let Ok(snap) = client.snapshot() else {
        pal.err("读取状态失败");
        return Ok(());
    };
    print_relays_table(&snap, pal);
    println!("  1. 全部节点并发测速");
    println!("  2. 从 GitHub 同步最新社区公共节点");
    println!("  3. 启用/停用指定节点");
    println!("  0. 返回");
    let Some(c) = prompt_sync("请选择 [0-3]: ")? else {
        return Ok(());
    };
    match c.as_str() {
        "1" => {
            pal.info("正在并发测速全部节点...");
            if let Err(e) = client.ping_all_relays() {
                pal.err(&format_cli_error(&e));
            } else if let Ok(after) = client.snapshot() {
                print_relays_table(&after, pal);
            }
        }
        "2" => {
            pal.info("正在同步最新社区节点并测速...");
            if let Err(e) = client.sync_public_relays() {
                pal.err(&format_cli_error(&e));
            } else if let Ok(after) = client.snapshot() {
                pal.ok("同步完成");
                print_relays_table(&after, pal);
            }
        }
        "3" => {
            if let Some(pick) = prompt_sync("输入要切换启停的节点序号: ")? {
                if let Some(r) = pick
                    .parse::<usize>()
                    .ok()
                    .and_then(|idx| idx.checked_sub(1))
                    .and_then(|i| snap.relays.get(i))
                {
                    match client.toggle_relay(&r.id, !r.enabled) {
                        Ok(()) => pal.ok(&format!(
                            "节点「{}」已{}",
                            sanitize_for_terminal(&r.name),
                            if !r.enabled { "启用" } else { "停用" }
                        )),
                        Err(e) => pal.err(&format_cli_error(&e)),
                    }
                } else {
                    pal.warn("无效序号");
                }
            }
        }
        _ => return Ok(()),
    }
    press_enter_to_continue(pal);
    Ok(())
}

fn menu_system_settings(client: &DaemonClient, data_dir: &Path, pal: Palette) -> io::Result<()> {
    let Ok(snap) = client.snapshot() else {
        pal.err("读取状态失败");
        return Ok(());
    };
    println!("\n{}--- 系统设置 & 诊断 ---{}", pal.cyan, pal.reset);
    println!("  当前昵称 : {}", sanitize_for_terminal(&snap.settings.nickname));
    println!("  配置目录 : {}", data_dir.display());
    println!(
        "  EasyTier : {}",
        snap.diagnostics
            .easytier_path
            .as_deref()
            .unwrap_or("未检测到")
    );
    println!();
    println!("  1. 修改联机昵称");
    println!("  2. 查看最近 30 条运行日志");
    println!("  3. 实时跟踪日志 (Ctrl+C 退出查看)");
    println!("  4. 重新执行网络诊断 (NAT / IPv6 / 冲突网段)");
    println!("  0. 返回");
    let Some(c) = prompt_sync("请选择 [0-4]: ")? else {
        return Ok(());
    };
    match c.as_str() {
        "1" => {
            if let Some(nick) = prompt_sync("输入新昵称: ")? {
                if !nick.is_empty() {
                    let mut settings = snap.settings.clone();
                    settings.nickname = nick;
                    settings.nickname_customized = true;
                    match client.update_settings(&settings) {
                        Ok(()) => pal.ok("昵称已更新"),
                        Err(e) => pal.err(&format_cli_error(&e)),
                    }
                }
            }
        }
        "2" => {
            let _ = do_log_command(data_dir, 30, false, pal);
        }
        "3" => {
            let _ = do_log_command(data_dir, 30, true, pal);
        }
        "4" => {
            pal.info("正在执行网络诊断...");
            if let Err(e) = client.run_diagnostics() {
                pal.err(&format_cli_error(&e));
            } else if let Ok(after) = client.snapshot() {
                print_status_card(&after, Some(client.pid), pal);
            }
        }
        _ => return Ok(()),
    }
    press_enter_to_continue(pal);
    Ok(())
}

fn menu_update_uninstall(pal: Palette) -> io::Result<bool> {
    println!("\n{}--- 更新与卸载 ---{}", pal.magenta, pal.reset);
    println!("  1. 一键在线更新 LanLink 到最新版本（保留全部房间配置）");
    println!("  2. 安装指定 Release 版本（如 v0.9.1）");
    println!("  3. 卸载 LanLink");
    println!("  0. 返回");
    let Some(c) = prompt_sync("请选择 [0-3]: ")? else {
        return Ok(false);
    };
    match c.as_str() {
        "1" => {
            if let Err(e) = do_update_command(None, pal) {
                pal.err(&e);
            }
            press_enter_to_continue(pal);
        }
        "2" => {
            if let Some(v) = prompt_sync("输入 Release 标签 (如 v0.9.1): ")? {
                if !v.is_empty() {
                    if let Err(e) = do_update_command(Some(v), pal) {
                        pal.err(&e);
                    }
                    press_enter_to_continue(pal);
                }
            }
        }
        "3" => {
            if let Err(e) = do_uninstall_command(false, pal) {
                pal.err(&e);
                press_enter_to_continue(pal);
            } else {
                return Ok(true);
            }
        }
        _ => {}
    }
    Ok(false)
}

fn stop_daemon_service(data_dir: &Path, client: Option<&DaemonClient>, pal: Palette) {
    #[cfg(all(unix, not(target_os = "android")))]
    if is_unix_root() && data_dir == Path::new("/etc/lanlink") {
        if is_systemd_active() {
            let _ = Command::new("systemctl").args(["stop", "lanlink"]).status();
            pal.ok("已停止 systemd 后台服务 (lanlink.service)");
            return;
        }
        if is_procd_active() {
            let _ = Command::new("/etc/init.d/lanlink").arg("stop").status();
            pal.ok("已停止 OpenWrt procd 后台服务 (/etc/init.d/lanlink)");
            return;
        }
    }
    if let Some(c) = client {
        let _ = c.shutdown_daemon();
        pal.ok("已停止 LanLink 后台守护进程");
    } else if let Some(c) = DaemonClient::try_connect(data_dir) {
        let _ = c.shutdown_daemon();
        pal.ok("已停止 LanLink 后台守护进程");
    } else {
        pal.info("后台守护进程当前未运行。");
    }
}

fn run_interactive_panel(
    data_dir: &Path,
    easytier_dir: Option<&Path>,
    pal: Palette,
) -> Result<(), String> {
    let client = DaemonClient::ensure_running(data_dir, easytier_dir, pal)?;
    loop {
        let snap = client.snapshot()?;
        print_panel_header(&snap, &client, pal);
        let choice = match prompt_sync("请选择 [0-9]: ") {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => return Err(format!("读取终端输入失败: {e}")),
        };
        let exit_now = match choice.as_str() {
            "1" => {
                let _ = menu_quick_host(&client, pal);
                false
            }
            "2" => {
                let _ = menu_join_invite(&client, pal);
                false
            }
            "3" => {
                let _ = menu_invite_and_peers(&client, pal);
                false
            }
            "4" => {
                let _ = menu_rooms_manage(&client, pal);
                false
            }
            "5" => menu_stop_or_restart(&client, data_dir, pal).unwrap_or(false),
            "6" => {
                let _ = menu_mode_and_ports(&client, pal);
                false
            }
            "7" => {
                let _ = menu_relays_manage(&client, pal);
                false
            }
            "8" => {
                let _ = menu_system_settings(&client, data_dir, pal);
                false
            }
            "9" => menu_update_uninstall(pal).unwrap_or(false),
            "0" | "q" | "exit" => true,
            "" => false,
            _ => {
                pal.warn("无效选项，请输入 0~9。");
                false
            }
        };
        if exit_now {
            break;
        }
    }
    pal.info("已退出管理面板（后台联机保持运行；随时输入 `lanlink` 重新打开）。");
    Ok(())
}

// ============================================================================
// Legacy Foreground Headless Compatibility (`--host` / `--join`)
// ============================================================================

async fn wait_legacy_until_stop_or_error(state: &Arc<AppState>) -> Result<(), String> {
    let mut rx = state.ws_tx.subscribe();
    let watch_session = async {
        loop {
            match rx.recv().await {
                Ok(WsEvent::Snapshot { data: snapshot }) => {
                    if snapshot.session.status == SessionStatus::Error {
                        let msg = snapshot
                            .session
                            .error_message
                            .unwrap_or_else(|| "EasyTier 隧道异常退出".to_string());
                        return Err(msg);
                    }
                    if snapshot.session.status == SessionStatus::Disconnected
                        && snapshot.sessions.is_empty()
                    {
                        return Err("会话已意外断开".to_string());
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
            }
        }
    };
    tokio::select! {
        _ = wait_daemon_shutdown_signal() => {
            println!("\n正在断开联机并清理进程...");
            state.stop_all_sessions().await;
            Ok(())
        }
        err = watch_session => {
            state.stop_all_sessions().await;
            err
        }
    }
}

async fn run_legacy_foreground(
    data_dir: PathBuf,
    easytier_dir: Option<PathBuf>,
    host: bool,
    join: Option<String>,
    mode_arg: Option<String>,
    secret: Option<String>,
    pal: Palette,
) -> Result<(), String> {
    let shutdown_notify = Arc::new(Notify::new());
    let state = AppState::new_with_options(
        data_dir,
        easytier_dir,
        shutdown_notify,
        None,
        None,
        None,
        0,
    )?;

    if host {
        let mode = mode_arg
            .as_deref()
            .map(parse_mode_flag)
            .unwrap_or(NetworkMode::Tun);
        check_linux_tun_hint(mode, pal);
        pal.info(&format!("正在前台以 {} 启动临时房主...", mode_label(mode)));
        state.start_quick_ephemeral_host(Some(mode), false).await?;
        let snap = state.snapshot().await;
        let inv = state
            .generate_invite(GenerateInviteRequest {
                include_secret: true,
                include_relays: true,
                room_id: None,
            })
            .await?;
        print_invite_card(&snap, &inv, pal);
        println!("运行中，按 Ctrl+C 断开并退出（提示：使用 `lanlink host` 可后台常驻不断线）...");
        wait_legacy_until_stop_or_error(&state).await
    } else if let Some(raw_invite) = join {
        let token =
            extract_invite_token(&raw_invite).unwrap_or_else(|| raw_invite.trim().to_string());
        let payload = decode_invite(&token).map_err(|e| e.to_string())?;
        let sec = payload
            .room_secret
            .clone()
            .filter(|s| !s.is_empty())
            .or(secret)
            .ok_or_else(|| "该邀请口令不含房间密码，请通过 `--secret <密码>` 指定".to_string())?;
        let mode = mode_arg
            .as_deref()
            .map(parse_mode_flag)
            .unwrap_or(payload.recommended_mode);
        check_linux_tun_hint(mode, pal);
        let snap = state.snapshot().await;
        state
            .start_session(StartSessionRequest {
                role: RoomRole::Client,
                nickname: snap.settings.nickname,
                room_name: payload.room_name.clone(),
                room_secret: sec,
                mode,
                peer_uris: payload.peer_uris.clone(),
                enable_kcp: snap.settings.enable_kcp,
                virtual_ip_override: None,
                host_virtual_ip_override: Some(payload.host_virtual_ip.clone()),
                broadcast_relay: payload.broadcast_relay,
                broadcast_ports: payload.broadcast_ports.clone(),
                civ6_addon: false,
                concurrent: false,
                room_id: None,
                label: Some(
                    payload
                        .label
                        .clone()
                        .unwrap_or_else(|| payload.room_name.clone()),
                ),
                game_presets: payload.game_presets.clone(),
                use_public_relays: Some(payload.use_public_relays),
                custom_port_forwards: payload.custom_port_forwards.clone(),
                proxy_networks: Vec::new(),
                accept_routes: Vec::new(),
                allow_wol_relay: false,
                wol_allowed_macs: None,
                enable_quic_proxy: false,
                latency_first: false,
                use_smoltcp: false,
                listen_port: None,
                mtu: None,
                force_relay: false,
                disable_auto_relay_fallback: false,
            })
            .await?;
        let after = state.snapshot().await;
        pal.ok(&format!(
            "已加入房间「{}」| 本机 {} | 房主 {}",
            sanitize_for_terminal(&after.session.label),
            sanitize_for_terminal(&after.session.virtual_ip),
            sanitize_for_terminal(&after.session.host_virtual_ip)
        ));
        println!("运行中，按 Ctrl+C 断开并退出...");
        wait_legacy_until_stop_or_error(&state).await
    } else {
        Ok(())
    }
}

// ============================================================================
// Entrypoint
// ============================================================================

fn main() {
    let args = CliArgs::parse();
    let pal = Palette::detect();
    let data_dir = args.data_dir.unwrap_or_else(default_cli_data_dir);
    let easytier_dir = args.easytier_dir;

    // 1. Daemon mode runs Tokio runtime directly
    if let Some(Commands::Daemon {
        port,
        auto_reconnect,
    }) = args.command
    {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
            )
            .try_init();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime");
        if let Err(e) = rt.block_on(run_daemon_mode(
            data_dir,
            easytier_dir,
            port,
            auto_reconnect,
        )) {
            eprintln!("[LanLink daemon] {e}");
            std::process::exit(1);
        }
        return;
    }

    // 2. Legacy foreground `--host` / `--join` compatibility
    if args.host || args.join.is_some() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime");
        if let Err(e) = rt.block_on(run_legacy_foreground(
            data_dir,
            easytier_dir,
            args.host,
            args.join,
            args.mode,
            args.secret,
            pal,
        )) {
            pal.err(&format_cli_error(&e));
            std::process::exit(1);
        }
        return;
    }

    // 3. Fast synchronous 233boy-style subcommands & interactive panel
    let res: Result<(), String> = match args.command {
        None | Some(Commands::Menu) => {
            run_interactive_panel(&data_dir, easytier_dir.as_deref(), pal)
        }
        Some(Commands::Host {
            mode,
            name,
            room_name,
            room_secret,
            virtual_ip,
            peers,
            no_public_relays,
            new,
            temp,
            concurrent,
        }) => DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
            |client| {
                do_host_command(
                    &client,
                    HostCmdOpts {
                        mode_arg: mode.as_deref(),
                        name,
                        room_name,
                        room_secret,
                        virtual_ip,
                        peers,
                        no_public_relays,
                        force_new: new,
                        ephemeral: temp,
                        concurrent,
                    },
                    pal,
                )
            },
        ),
        Some(Commands::Join {
            invite,
            mode,
            secret,
            name,
            temp,
            concurrent,
        }) => DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
            |client| {
                do_join_command(
                    &client,
                    &invite,
                    mode.as_deref(),
                    secret.as_deref(),
                    name,
                    temp,
                    concurrent,
                    pal,
                )
            },
        ),
        Some(Commands::Url { room_id, no_secret }) => {
            DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
                |client| {
                    let snap = client.snapshot()?;
                    let inv = client.generate_invite(&GenerateInviteRequest {
                        include_secret: !no_secret,
                        include_relays: true,
                        room_id,
                    })?;
                    print_invite_card(&snap, &inv, pal);
                    Ok(())
                },
            )
        }
        Some(Commands::Status) => {
            if let Some(client) = DaemonClient::try_connect(&data_dir) {
                let snap = client.snapshot();
                match snap {
                    Ok(s) => {
                        print_status_card(&s, Some(client.pid), pal);
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            } else {
                pal.warn("LanLink 后台守护进程当前未运行。");
                pal.info("运行 `lanlink` 打开管理面板，或 `lanlink host` / `lanlink join <口令>` 立即启动。");
                Ok(())
            }
        }
        Some(Commands::Peers) => {
            if let Some(client) = DaemonClient::try_connect(&data_dir) {
                client.snapshot().map(|s| print_peers_table(&s, pal))
            } else {
                pal.warn("后台服务未运行，当前无在线成员。");
                Ok(())
            }
        }
        Some(Commands::Rooms) => {
            DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
                |client| client.snapshot().map(|s| print_rooms_list(&s, pal)),
            )
        }
        Some(Commands::Start { target, concurrent }) => {
            DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
                |client| {
                    let snap = client.snapshot()?;
                    let resolved_id = match target {
                        None => None,
                        Some(t) => {
                            if let Ok(idx) = t.parse::<usize>() {
                                idx.checked_sub(1)
                                    .and_then(|i| snap.rooms.get(i))
                                    .map(|r| r.id.clone())
                                    .ok_or_else(|| format!("未找到序号为 {idx} 的房间"))?
                                    .into()
                            } else {
                                snap.rooms
                                    .iter()
                                    .find(|r| r.id == t || r.label == t || r.room_name == t)
                                    .map(|r| r.id.clone())
                                    .ok_or_else(|| format!("未找到房间: {t}"))?
                                    .into()
                            }
                        }
                    };
                    client.start_active_room(resolved_id.as_deref(), concurrent)?;
                    let after = client.snapshot()?;
                    print_status_card(&after, Some(client.pid), pal);
                    Ok(())
                },
            )
        }
        Some(Commands::Stop { current, daemon }) => {
            if daemon {
                stop_daemon_service(&data_dir, None, pal);
                Ok(())
            } else if let Some(client) = DaemonClient::try_connect(&data_dir) {
                client.snapshot().and_then(|snap| {
                    if current {
                        client.stop_session(snap.focused_session_id.as_deref(), false)?;
                        pal.ok("已断开当前焦点房间。");
                    } else {
                        client.stop_session(None, true)?;
                        pal.ok("已断开全部联机房间（后台服务保持待命；彻底停止后台可加 `--daemon`）。");
                    }
                    Ok(())
                })
            } else {
                pal.info("后台服务未运行，当前无活跃联机。");
                Ok(())
            }
        }
        Some(Commands::Restart { daemon }) => {
            if daemon {
                #[cfg(all(unix, not(target_os = "android")))]
                if is_unix_root() && has_systemd_unit() && data_dir == Path::new("/etc/lanlink") {
                    let st = Command::new("systemctl")
                        .args(["restart", "lanlink"])
                        .status()
                        .map_err(|e| format!("重启 systemd 服务失败: {e}"));
                    match st {
                        Ok(s) if s.success() => {
                            pal.ok("已重启 systemd 后台服务 (lanlink.service)");
                            Ok(())
                        }
                        Ok(_) => Err("systemctl restart lanlink 返回非零退出码".to_string()),
                        Err(e) => Err(e),
                    }
                } else if is_unix_root()
                    && has_procd_init()
                    && data_dir == Path::new("/etc/lanlink")
                {
                    let st = Command::new("/etc/init.d/lanlink")
                        .arg("restart")
                        .status()
                        .map_err(|e| format!("重启 OpenWrt procd 服务失败: {e}"));
                    match st {
                        Ok(s) if s.success() => {
                            pal.ok("已重启 OpenWrt procd 后台服务 (/etc/init.d/lanlink)");
                            Ok(())
                        }
                        Ok(_) => Err("/etc/init.d/lanlink restart 返回非零退出码".to_string()),
                        Err(e) => Err(e),
                    }
                } else {
                    stop_daemon_service(&data_dir, None, pal);
                    for _ in 0..20 {
                        if DaemonClient::try_connect(&data_dir).is_none() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    std::thread::sleep(Duration::from_millis(250));
                    DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).map(
                        |c| {
                            pal.ok(&format!("后台守护进程已重启 (PID {})", c.pid));
                        },
                    )
                }
                #[cfg(not(all(unix, not(target_os = "android"))))]
                {
                    stop_daemon_service(&data_dir, None, pal);
                    for _ in 0..20 {
                        if DaemonClient::try_connect(&data_dir).is_none() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    std::thread::sleep(Duration::from_millis(250));
                    DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).map(
                        |c| {
                            pal.ok(&format!("后台守护进程已重启 (PID {})", c.pid));
                        },
                    )
                }
            } else {
                DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
                    |client| {
                        let snap = client.snapshot()?;
                        let ids: Vec<String> = snap
                            .sessions
                            .iter()
                            .filter_map(|s| s.room_id.clone())
                            .collect();
                        client.stop_session(None, true)?;
                        if ids.is_empty() {
                            client.start_active_room(None, false)?;
                        } else {
                            for (i, id) in ids.iter().enumerate() {
                                client.start_active_room(Some(id), i > 0)?;
                            }
                        }
                        let after = client.snapshot()?;
                        print_status_card(&after, Some(client.pid), pal);
                        Ok(())
                    },
                )
            }
        }
        Some(Commands::Relays { action }) => {
            DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
                |client| {
                    match action.to_ascii_lowercase().as_str() {
                        "ping" => {
                            pal.info("正在并发测速全部节点...");
                            client.ping_all_relays()?;
                        }
                        "sync" => {
                            pal.info("正在从 GitHub 同步最新社区公共节点...");
                            client.sync_public_relays()?;
                        }
                        _ => {}
                    }
                    let snap = client.snapshot()?;
                    print_relays_table(&snap, pal);
                    Ok(())
                },
            )
        }
        Some(Commands::Subnet {
            share,
            map,
            accept,
            clear,
            room,
        }) => DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
            |client| do_subnet_command(&client, share, map, accept, clear, room, pal),
        ),
        Some(Commands::Wol {
            relay,
            wake,
            via,
            add,
            mac,
            room,
        }) => DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
            |client| {
                do_wol_command(
                    &client,
                    WolCmdOpts {
                        relay,
                        wake,
                        via,
                        add,
                        mac,
                        room,
                    },
                    pal,
                )
            },
        ),
        Some(Commands::RelayServer {
            action,
            port,
            whitelist,
            public,
            rpc_only,
            mbps_limit,
            kcp_relay,
            ipv6,
            host,
            foreground,
        }) => do_relay_server_command(
            &data_dir,
            easytier_dir.as_deref(),
            RelayServerCmdOpts {
                action,
                port,
                whitelist,
                public,
                rpc_only,
                mbps_limit,
                kcp_relay,
                ipv6,
                host,
                foreground,
            },
            pal,
        ),
        Some(Commands::Backup {
            action,
            file,
            blob,
            passphrase,
            replace,
            apply_settings,
            stdout,
        }) => DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
            |client| {
                do_backup_command(
                    &client,
                    BackupCmdOpts {
                        action,
                        file,
                        blob,
                        passphrase,
                        replace,
                        apply_settings,
                        stdout,
                    },
                    pal,
                )
            },
        ),
        Some(Commands::Config {
            nickname,
            pro_mode,
            kcp,
            quic,
            latency_first,
            add_relay,
        }) => DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
            |client| {
                let snap = client.snapshot()?;
                let mut next = snap.settings.clone();
                let mut changed = false;
                if let Some(nick) = nickname.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
                {
                    next.nickname = nick;
                    next.nickname_customized = true;
                    changed = true;
                }
                if let Some(v) = pro_mode {
                    next.pro_mode = v.eq_ignore_ascii_case("on");
                    changed = true;
                }
                if let Some(v) = kcp {
                    next.enable_kcp = v.eq_ignore_ascii_case("on");
                    changed = true;
                }
                if let Some(v) = quic {
                    next.enable_quic_proxy = v.eq_ignore_ascii_case("on");
                    changed = true;
                }
                if let Some(v) = latency_first {
                    next.latency_first = v.eq_ignore_ascii_case("on");
                    changed = true;
                }
                if changed {
                    client.update_settings(&next)?;
                    pal.ok("配置参数已更新");
                }
                if let Some(uri) = add_relay
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let exists = snap
                        .relays
                        .iter()
                        .any(|r| r.uri.eq_ignore_ascii_case(uri));
                    if !exists {
                        let _: serde_json::Value = client.post_json(
                            "/api/v1/relays",
                            &serde_json::json!({
                                "name": "自定义节点",
                                "uri": uri,
                                "notes": "CLI/Docker",
                            }),
                        )?;
                        pal.ok(&format!("已添加自定义节点: {uri}"));
                    }
                }
                if !changed && add_relay.is_none() {
                    println!(
                        "昵称: {} | 模式: {} | KCP: {} | QUIC: {} | 延迟优先: {}",
                        sanitize_for_terminal(&next.nickname),
                        if next.pro_mode { "专业组网" } else { "简洁联机" },
                        if next.enable_kcp { "开" } else { "关" },
                        if next.enable_quic_proxy { "开" } else { "关" },
                        if next.latency_first { "开" } else { "关" },
                    );
                }
                Ok(())
            },
        ),
        Some(Commands::Log { lines, follow }) => do_log_command(&data_dir, lines, follow, pal),
        Some(Commands::Update { version }) => do_update_command(version, pal),
        Some(Commands::Uninstall { keep_data }) => do_uninstall_command(keep_data, pal),
        Some(Commands::Daemon { .. }) => unreachable!(),
    };

    if let Err(e) = res {
        pal.err(&format_cli_error(&e));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_invite_from_chat_text() {
        let msg = "快来 LanLink 联机！口令：lanlink://v1/abcDEF_123-456 记得开 MC";
        assert_eq!(
            extract_invite_token(msg).as_deref(),
            Some("lanlink://v1/abcDEF_123-456")
        );
        assert_eq!(extract_invite_token("lanlink://v1/"), None);
    }

    #[test]
    fn sanitize_strips_ansi_and_control_chars() {
        let dirty = "\x1b[31mEvil\x1b[0m\r\nPeer\u{202E}Spoof";
        assert_eq!(sanitize_for_terminal(dirty), "EvilPeerSpoof");
    }

    #[test]
    fn format_bytes_human_readable() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn parse_mode_variants() {
        assert_eq!(parse_mode_flag("tun"), NetworkMode::Tun);
        assert_eq!(parse_mode_flag("no-tun"), NetworkMode::NoTun);
        assert_eq!(parse_mode_flag("NO_TUN"), NetworkMode::NoTun);
    }

    #[test]
    fn relay_server_toml_whitelist_rpc_only_and_security_guards() {
        let cfg = RelayServerConfig {
            port: 11010,
            whitelist: "home-*, game-room".into(),
            rpc_only: false,
            mbps_limit: Some(20),
            kcp_relay: true,
            ipv6: false,
            host: Some("relay.example.com".into()),
            network_name: "lanlink-relay-1234abcd".into(),
            network_secret: "abcdef1234567890".into(),
        };
        let toml_text = build_relay_server_toml(&cfg, 15889).unwrap();
        assert!(toml_text.contains("no_tun = true"));
        assert!(toml_text.contains("enable_exit_node = false"));
        assert!(toml_text.contains("relay_network_whitelist = \"home-* game-room\""));
        assert!(toml_text.contains("foreign_relay_bps_limit = 2500000"));
        assert!(toml_text.contains("enable_relay_foreign_network_kcp = true"));
        assert!(!toml_text.contains("[::]"));

        // Injection / reserved port rejected
        let mut bad = cfg.clone();
        bad.whitelist = "ok\"\n[flags]\nenable_exit_node = true".into();
        assert!(build_relay_server_toml(&bad, 15889).is_err());

        let mut bad_port = cfg;
        bad_port.port = 17890;
        assert!(build_relay_server_toml(&bad_port, 15889).is_err());
    }
}
