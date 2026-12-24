mod commands;
mod daemon;
mod menu;
mod relay_server;
mod ui;
mod upgrade;

#[cfg(all(unix, not(target_os = "android")))]
use std::path::Path;
use std::path::PathBuf;
#[cfg(all(unix, not(target_os = "android")))]
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use tokio::sync::Notify;

use lanlink_core::config::decode_invite;
use lanlink_core::models::{
    GenerateInviteRequest, NetworkMode, RoomRole, SessionStatus, StartSessionRequest, WsEvent,
};
use lanlink_core::state::AppState;

use crate::commands::{
    do_backup_command, do_host_command, do_join_command, do_log_command, do_subnet_command,
    do_wol_command, BackupCmdOpts, HostCmdOpts, JoinCmdOpts, WolCmdOpts,
};
#[cfg(all(unix, not(target_os = "android")))]
use crate::daemon::{has_procd_init, has_systemd_unit, is_unix_root};
use crate::daemon::{
    default_cli_data_dir, is_pid_alive, run_daemon_mode, stop_daemon_service,
    wait_daemon_shutdown_signal, DaemonClient,
};
use crate::menu::{print_relays_table, run_interactive_panel};
use crate::relay_server::{do_relay_server_command, RelayServerCmdOpts};
use crate::ui::{
    check_linux_tun_hint, extract_invite_token, format_cli_error, mode_label, parse_mode_flag,
    print_invite_card, print_peers_table, print_rooms_list, print_status_card,
    sanitize_for_terminal, Palette,
};
use crate::upgrade::{do_uninstall_command, do_update_command};

const DEFAULT_DAEMON_PORT: u16 = 17890;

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
        /// 指定固定房间密码（配合 --room-name 使用；亦可由环境变量 LANLINK_ROOM_SECRET 传入以防命令行泄露）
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
        /// 不打印含密码的邀请口令（适合 Docker / 无人值守服务日志防泄露）
        #[arg(long)]
        no_invite: bool,
    },

    /// 解析并加入邀请口令（自动保存，支持开机自连）
    #[command(visible_alias = "j")]
    Join {
        /// 邀请口令（lanlink://v1/...）或整条微信/QQ 聊天分享消息（省略时读取环境变量 LANLINK_INVITE）
        invite: Option<String>,
        /// 覆盖邀请推荐网络模式（tun / no-tun）
        #[arg(long, short = 'm', value_parser = ["tun", "no-tun", "no_tun"])]
        mode: Option<String>,
        /// 加入不含密码的口令时，手动传入房间密码（亦可由环境变量 LANLINK_ROOM_SECRET 传入）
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
        /// 固定本机虚拟 IP（可选，需与房间同网段）
        #[arg(long)]
        virtual_ip: Option<String>,
        /// 额外或指定私有中继节点 URI（可多次传入）
        #[arg(long = "peer")]
        peers: Vec<String>,
        /// 禁用默认公共中继节点（仅走私有节点或直连）
        #[arg(long)]
        no_public_relays: bool,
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
    Status {
        /// 仅用于健康探测：后台未运行或不可达时返回非零退出码
        #[arg(long)]
        check: bool,
    },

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

    /// 重启当前焦点房间（加 --all 重启全部活跃房间，加 --daemon 重启整个后台服务）
    #[command(visible_alias = "r")]
    Restart {
        /// 重启后台守护进程本身
        #[arg(long)]
        daemon: bool,
        /// 重启全部活跃房间（默认仅重启当前焦点房间）
        #[arg(long)]
        all: bool,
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
                auto_virtual_ip: None,
                civ6_host_ip_override: None,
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

fn restart_standalone_daemon(
    data_dir: &std::path::Path,
    easytier_dir: Option<&std::path::Path>,
    pal: Palette,
) -> Result<(), String> {
    let old_pid = DaemonClient::try_connect(data_dir).map(|client| client.pid);
    stop_daemon_service(data_dir, None, pal)?;
    if let Some(pid) = old_pid {
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline {
            if !is_pid_alive(pid) && DaemonClient::try_connect(data_dir).is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        if is_pid_alive(pid) {
            return Err(format!(
                "旧后台守护进程 (PID {pid}) 在超时时间内仍未退出，已取消重启以避免误报成功"
            ));
        }
        if DaemonClient::try_connect(data_dir).is_some() {
            return Err(format!(
                "旧后台守护进程 (PID {pid}) 停止后仍有服务在监听，已取消重启以避免误报成功"
            ));
        }
    } else {
        for _ in 0..20 {
            if DaemonClient::try_connect(data_dir).is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    std::thread::sleep(Duration::from_millis(250));
    let client = DaemonClient::ensure_running(data_dir, easytier_dir, pal)?;
    pal.ok(&format!("后台守护进程已重启 (PID {})", client.pid));
    Ok(())
}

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
            no_invite,
        }) => {
            let effective_secret = room_secret
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    std::env::var("LANLINK_ROOM_SECRET")
                        .ok()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                });
            DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
                |client| {
                    do_host_command(
                        &client,
                        HostCmdOpts {
                            mode_arg: mode.as_deref(),
                            name,
                            room_name,
                            room_secret: effective_secret,
                            virtual_ip,
                            peers,
                            no_public_relays,
                            force_new: new,
                            ephemeral: temp,
                            concurrent,
                            no_invite,
                        },
                        pal,
                    )
                },
            )
        }
        Some(Commands::Join {
            invite,
            mode,
            secret,
            name,
            temp,
            concurrent,
            virtual_ip,
            peers,
            no_public_relays,
        }) => {
            let raw_invite = invite
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    std::env::var("LANLINK_INVITE")
                        .ok()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                })
                .ok_or_else(|| {
                    "请传入邀请口令（`lanlink join <邀请口令>`）或设置环境变量 LANLINK_INVITE"
                        .to_string()
                });
            let effective_secret = secret
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    std::env::var("LANLINK_ROOM_SECRET")
                        .ok()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                });
            raw_invite.and_then(|inv| {
                DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
                    |client| {
                        do_join_command(
                            &client,
                            JoinCmdOpts {
                                raw_invite: inv,
                                mode_arg: mode,
                                secret_override: effective_secret,
                                name_override: name,
                                ephemeral: temp,
                                concurrent,
                                virtual_ip,
                                peers,
                                no_public_relays,
                            },
                            pal,
                        )
                    },
                )
            })
        }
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
        Some(Commands::Status { check }) => {
            if let Some(client) = DaemonClient::try_connect(&data_dir) {
                let snap = client.snapshot();
                match snap {
                    Ok(s) => {
                        if !check {
                            print_status_card(&s, Some(client.pid), pal);
                        }
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            } else if check {
                Err("LanLink 后台守护进程尚未就绪".to_string())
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
                stop_daemon_service(&data_dir, None, pal)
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
        Some(Commands::Restart { daemon, all }) => {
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
                    restart_standalone_daemon(&data_dir, easytier_dir.as_deref(), pal)
                }
                #[cfg(not(all(unix, not(target_os = "android"))))]
                {
                    restart_standalone_daemon(&data_dir, easytier_dir.as_deref(), pal)
                }
            } else {
                DaemonClient::ensure_running(&data_dir, easytier_dir.as_deref(), pal).and_then(
                    |client| {
                        let snap = client.snapshot()?;
                        if snap.sessions.is_empty() {
                            client.start_active_room(None, false)?;
                        } else if all {
                            for s in &snap.sessions {
                                let exp_gen = (s.session.engine_generation > 0)
                                    .then_some(s.session.engine_generation);
                                client.restart_session(&s.session_id, exp_gen)?;
                            }
                        } else {
                            let target = snap
                                .focused_session_id
                                .as_deref()
                                .and_then(|fid| snap.sessions.iter().find(|s| s.session_id == fid))
                                .or_else(|| snap.sessions.first());
                            if let Some(s) = target {
                                let exp_gen = (s.session.engine_generation > 0)
                                    .then_some(s.session.engine_generation);
                                client.restart_session(&s.session_id, exp_gen)?;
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
                let mut pro_transport_requested = false;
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
                    let enabled = v.eq_ignore_ascii_case("on");
                    if enabled {
                        pro_transport_requested = true;
                    }
                    next.enable_quic_proxy = enabled;
                    changed = true;
                }
                if let Some(v) = latency_first {
                    let enabled = v.eq_ignore_ascii_case("on");
                    if enabled {
                        pro_transport_requested = true;
                    }
                    next.latency_first = enabled;
                    changed = true;
                }
                if changed {
                    client.update_settings(&next)?;
                    pal.ok("配置参数已更新");
                }
                if !next.pro_mode && pro_transport_requested {
                    pal.warn("当前专业组网模式未开启（pro_mode = false），`--quic` / `--latency-first` 仅在专业组网模式下生效；请先执行 `lanlink config --pro-mode on`。");
                }
                if let Some(uri) = add_relay
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let safe_uri = sanitize_for_terminal(uri);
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
                        pal.ok(&format!("已添加自定义节点: {safe_uri}"));
                    } else {
                        pal.info(&format!("自定义节点已存在，未重复添加: {safe_uri}"));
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

    use crate::relay_server::{build_relay_server_toml, RelayServerConfig};
    use crate::ui::format_bytes;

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
