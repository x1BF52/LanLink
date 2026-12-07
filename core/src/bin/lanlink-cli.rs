use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::Notify;

use lanlink_core::config::decode_invite;
use lanlink_core::models::{
    has_forbidden_control_or_format_chars, AddPortForwardRequest, GenerateInviteRequest,
    NetworkMode, PokePeerRequest, PortProtocol, RoomProfileInput, RoomRole, SessionStatus,
    StartSessionRequest, WsEvent,
};
#[cfg(all(unix, not(target_os = "android")))]
use lanlink_core::network::is_elevated_admin;
use lanlink_core::state::AppState;

#[derive(Debug, Parser)]
#[command(
    name = "lanlink-cli",
    version,
    about = "LanLink 轻量级命令行版（Linux / 跨平台交互菜单，支持建房、口令加房、多连、端口转发与节点测速）"
)]
struct CliArgs {
    /// 自定义配置与数据存储目录
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// 自定义 easytier-core / easytier-cli 所在目录
    #[arg(long)]
    easytier_dir: Option<PathBuf>,

    /// 非交互快捷模式：直接启动临时房主并打印邀请口令（Ctrl+C 断开退出）
    #[arg(long, conflicts_with = "join")]
    host: bool,

    /// 非交互快捷模式：直接粘贴邀请口令加入房间（Ctrl+C 断开退出）
    #[arg(long, value_name = "INVITE", conflicts_with = "host")]
    join: Option<String>,

    /// 非交互快捷模式加入不含密码的邀请口令时，可手动指定房间密码
    #[arg(long, value_name = "PASSWORD")]
    secret: Option<String>,

    /// 非交互快捷模式指定网络模式（tun 或 no-tun；--join 时可覆盖邀请推荐模式）
    #[arg(long, value_parser = ["tun", "no-tun", "no_tun"])]
    mode: Option<String>,
}

fn default_cli_data_dir() -> PathBuf {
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

fn parse_mode_flag(raw: &str) -> NetworkMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "no-tun" | "no_tun" | "notun" => NetworkMode::NoTun,
        _ => NetworkMode::Tun,
    }
}

/// Strips ANSI escapes, control characters, and BiDi/zero-width spoofing codepoints
/// before printing any untrusted peer hostname, room label, relay name, or log message.
fn sanitize_for_terminal(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // Skip CSI (`ESC [ ... <final>`) or OSC (`ESC ] ... BEL/ST`) sequences cleanly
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

fn check_linux_tun_hint(mode: NetworkMode) {
    #[cfg(all(unix, not(target_os = "android")))]
    if mode == NetworkMode::Tun && !is_elevated_admin() {
        println!(
            "[提示] 当前非 root 用户：Linux TUN 模式通常需要 root 或 CAP_NET_ADMIN 权限（如遇失败请使用 `sudo ./lanlink-cli` 或加 `--mode no-tun`）。"
        );
    }
    #[cfg(not(all(unix, not(target_os = "android"))))]
    let _ = mode;
}

fn format_cli_error(err: &str) -> String {
    let clean = sanitize_for_terminal(err);
    #[cfg(all(unix, not(target_os = "android")))]
    if clean.contains("Operation not permitted")
        || clean.contains("Permission denied")
        || clean.contains("TUN")
    {
        return format!(
            "{clean}\n[Linux 提示] 请尝试使用 `sudo ./lanlink-cli`（或授予 CAP_NET_ADMIN），或切换免权限模式 `--mode no-tun`。"
        );
    }
    clean
}

fn mode_label(mode: NetworkMode) -> &'static str {
    match mode {
        NetworkMode::Tun => "虚拟局域网 (TUN)",
        NetworkMode::NoTun => "免权限端口隧道 (No-TUN)",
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

/// Extract `lanlink://v1/...` token from pasted share text or raw code.
fn extract_invite_token(raw: &str) -> Option<String> {
    let idx = raw.find("lanlink://v1/")?;
    let rest = &raw[idx..];
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '）' | '】'))
        .unwrap_or(rest.len());
    let token = rest[..end].trim();
    if token.len() > "lanlink://v1/".len() {
        Some(token.to_string())
    } else {
        None
    }
}

async fn prompt_line(
    stdin: &mut BufReader<tokio::io::Stdin>,
    prompt: &str,
) -> io::Result<Option<String>> {
    print!("{prompt}");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let n = stdin.read_line(&mut line).await?;
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(line.trim().to_string()))
}

async fn wait_shutdown_signal() {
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

fn spawn_poke_printer(state: &Arc<AppState>) {
    let mut rx = state.ws_tx.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(WsEvent::Poke { event }) => {
                    println!(
                        "\x07\n[LanLink 通知] 👆 「{}」({}) 在房间「{}」戳了你一下！",
                        sanitize_for_terminal(&event.from_nickname),
                        sanitize_for_terminal(&event.from_ip),
                        sanitize_for_terminal(&event.room_label),
                    );
                    let _ = io::stdout().flush();
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

async fn wait_headless_until_stop_or_error(state: &Arc<AppState>) -> Result<(), String> {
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
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let snap = state.snapshot().await;
                    if snap.session.status == SessionStatus::Error {
                        return Err(snap
                            .session
                            .error_message
                            .unwrap_or_else(|| "EasyTier 隧道异常退出".to_string()));
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
            }
        }
    };
    tokio::select! {
        _ = wait_shutdown_signal() => {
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

async fn run_headless_host(state: &Arc<AppState>, mode: NetworkMode) -> Result<(), String> {
    check_linux_tun_hint(mode);
    println!("[LanLink] 正在以 {} 启动临时房主...", mode_label(mode));
    state
        .start_quick_ephemeral_host(Some(mode), false)
        .await?;
    let snap = state.snapshot().await;
    let inv = state
        .generate_invite(GenerateInviteRequest {
            include_secret: true,
            include_relays: true,
            room_id: None,
        })
        .await?;
    println!("----------------------------------------------------");
    println!(" 房间号  : {}", sanitize_for_terminal(&snap.session.room_name));
    println!(" 本机 IP : {}", sanitize_for_terminal(&snap.session.virtual_ip));
    println!(" 邀请口令: {}", sanitize_for_terminal(&inv.invite_code));
    println!("----------------------------------------------------");
    println!("运行中，按 Ctrl+C 断开并退出...");
    wait_headless_until_stop_or_error(state).await
}

async fn run_headless_join(
    state: &Arc<AppState>,
    raw_invite: &str,
    mode_override: Option<NetworkMode>,
    secret_override: Option<&str>,
) -> Result<(), String> {
    let token = extract_invite_token(raw_invite).unwrap_or_else(|| raw_invite.trim().to_string());
    let payload = decode_invite(&token).map_err(|e| e.to_string())?;
    let secret = payload
        .room_secret
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            secret_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .ok_or_else(|| {
            "该邀请口令未包含房间密码，请通过 `--secret <密码>` 指定或改用交互菜单加入"
                .to_string()
        })?;
    let effective_mode = mode_override.unwrap_or(payload.recommended_mode);
    check_linux_tun_hint(effective_mode);
    let snap_before = state.snapshot().await;
    println!(
        "[LanLink] 正在加入房间 {}（模式: {}）...",
        sanitize_for_terminal(&payload.room_name),
        mode_label(effective_mode)
    );
    state
        .start_session(StartSessionRequest {
            role: RoomRole::Client,
            nickname: snap_before.settings.nickname,
            room_name: payload.room_name,
            room_secret: secret,
            mode: effective_mode,
            peer_uris: payload.peer_uris,
            enable_kcp: snap_before.settings.enable_kcp,
            virtual_ip_override: None,
            host_virtual_ip_override: Some(payload.host_virtual_ip),
            broadcast_relay: payload.broadcast_relay,
            broadcast_ports: payload.broadcast_ports,
            civ6_addon: payload.civ6_addon_suggested,
            concurrent: false,
            room_id: None,
            label: None,
            game_presets: payload.game_presets,
        })
        .await?;
    let snap = state.snapshot().await;
    println!("----------------------------------------------------");
    println!(" 已加入  : {}", sanitize_for_terminal(&snap.session.room_name));
    println!(" 本机 IP : {}", sanitize_for_terminal(&snap.session.virtual_ip));
    println!(" 房主 IP : {}", sanitize_for_terminal(&snap.session.host_virtual_ip));
    println!("----------------------------------------------------");
    println!("运行中，按 Ctrl+C 断开并退出...");
    wait_headless_until_stop_or_error(state).await
}

async fn print_main_menu(state: &Arc<AppState>) {
    let snap = state.snapshot().await;
    let active_count = snap
        .sessions
        .iter()
        .filter(|s| matches!(s.session.status, SessionStatus::Connected | SessionStatus::Starting))
        .count();
    println!();
    println!("================ LanLink CLI v{} ================", snap.core_version);
    println!(
        " 昵称: {}  |  默认模式: {}",
        snap.settings.nickname,
        mode_label(snap.settings.preferred_mode)
    );
    if !snap.diagnostics.easytier_found {
        println!(" [提示] 未检测到 easytier-core，请确保 easytier-core 在同目录或 PATH 中");
    }
    if active_count > 0 {
        let s = &snap.session;
        let peer_cnt = snap.peers.len();
        println!(
            " 状态: {} ({} 个活跃房间) | 当前: {} [{}]",
            status_label(s.status),
            active_count,
            if s.label.is_empty() { &s.room_name } else { &s.label },
            role_label(s.role)
        );
        println!(
            " IP  : 本机 {} / 房主 {} | 在线成员: {} 人 | 模式: {}",
            if s.virtual_ip.is_empty() { "-" } else { &s.virtual_ip },
            if s.host_virtual_ip.is_empty() { "-" } else { &s.host_virtual_ip },
            peer_cnt,
            mode_label(s.mode)
        );
    } else {
        println!(" 状态: 未连接");
    }
    println!("----------------------------------------------------");
    println!(" 1. 快速开房 / 启动默认房间");
    println!(" 2. 粘贴邀请口令加入");
    println!(" 3. 常用房间管理 (列表启动 / 新建 / 多连 / 删除)");
    println!(" 4. 当前房间与成员 (邀请口令 / 成员 / 切换 / 断开)");
    println!(" 5. 连接模式与端口转发 (TUN / 免权限 / 预设 / 广播)");
    println!(" 6. 公共节点与测速同步");
    println!(" 7. 修改昵称 & 最近日志");
    println!(" 0. 断开全部并退出");
    println!("====================================================");
}

async fn menu_quick_host(
    state: &Arc<AppState>,
    stdin: &mut BufReader<tokio::io::Stdin>,
) -> io::Result<()> {
    let snap = state.snapshot().await;
    let has_active = !snap.sessions.is_empty();
    println!("\n--- 快速开房 ---");
    println!(" 1. 启动当前默认常用房间");
    println!(" 2. 新建临时房间 (自动避让网段，不污染列表)");
    println!(" 0. 返回");
    let Some(choice) = prompt_line(stdin, "请选择 [0-2]: ").await? else {
        return Ok(());
    };
    let concurrent = if has_active && matches!(choice.as_str(), "1" | "2") {
        let Some(c) = prompt_line(stdin, "当前已有运行中房间：1=同时多连  2=替换当前 [1]: ").await?
        else {
            return Ok(());
        };
        c != "2"
    } else {
        false
    };

    let res = match choice.as_str() {
        "1" => state.start_active_room(None, concurrent).await,
        "2" => {
            let mode = snap.settings.preferred_mode;
            state.start_quick_ephemeral_host(Some(mode), concurrent).await
        }
        _ => return Ok(()),
    };
    match res {
        Ok(()) => {
            println!("[成功] 房间已启动！");
            if let Ok(inv) = state
                .generate_invite(GenerateInviteRequest {
                    include_secret: true,
                    include_relays: true,
                    room_id: None,
                })
                .await
            {
                println!("邀请口令（直接发给好友）:\n{}", inv.invite_code);
            }
        }
        Err(e) => println!("[失败] {e}"),
    }
    Ok(())
}

async fn menu_join_invite(
    state: &Arc<AppState>,
    stdin: &mut BufReader<tokio::io::Stdin>,
) -> io::Result<()> {
    println!("\n--- 粘贴邀请口令加入 ---");
    let Some(raw) = prompt_line(stdin, "请粘贴 lanlink://v1/... 口令或整段分享消息（直接回车返回）: ").await?
    else {
        return Ok(());
    };
    if raw.is_empty() {
        return Ok(());
    }
    let token = extract_invite_token(&raw).unwrap_or(raw);
    let payload = match decode_invite(&token) {
        Ok(p) => p,
        Err(e) => {
            println!("[失败] 无法解析口令: {e}");
            return Ok(());
        }
    };
    println!(
        "解析成功 -> 房间: {} | 推荐模式: {} | 房主 IP: {}",
        payload.room_name,
        mode_label(payload.recommended_mode),
        payload.host_virtual_ip
    );
    let secret = match payload.room_secret.clone().filter(|s| !s.is_empty()) {
        Some(s) => s,
        None => {
            let Some(s) = prompt_line(stdin, "口令未含密码，请输入房间密码: ").await? else {
                return Ok(());
            };
            if s.is_empty() {
                println!("[取消] 密码为空");
                return Ok(());
            }
            s
        }
    };
    let snap = state.snapshot().await;
    let concurrent = if !snap.sessions.is_empty() {
        let Some(c) = prompt_line(stdin, "当前已有运行中房间：1=同时多连  2=断开并切换 [1]: ").await?
        else {
            return Ok(());
        };
        c != "2"
    } else {
        false
    };
    let res = state
        .start_session(StartSessionRequest {
            role: RoomRole::Client,
            nickname: snap.settings.nickname,
            room_name: payload.room_name,
            room_secret: secret,
            mode: payload.recommended_mode,
            peer_uris: payload.peer_uris,
            enable_kcp: snap.settings.enable_kcp,
            virtual_ip_override: None,
            host_virtual_ip_override: Some(payload.host_virtual_ip),
            broadcast_relay: payload.broadcast_relay,
            broadcast_ports: payload.broadcast_ports,
            civ6_addon: payload.civ6_addon_suggested,
            concurrent,
            room_id: None,
            label: None,
            game_presets: payload.game_presets,
        })
        .await;
    match res {
        Ok(()) => println!("[成功] 已加入房间！"),
        Err(e) => println!("[失败] {e}"),
    }
    Ok(())
}

async fn menu_rooms(
    state: &Arc<AppState>,
    stdin: &mut BufReader<tokio::io::Stdin>,
) -> io::Result<()> {
    loop {
        let snap = state.snapshot().await;
        println!("\n--- 常用房间列表 ({}) ---", snap.rooms.len());
        if snap.rooms.is_empty() {
            println!(" (暂无保存的房间)");
        } else {
            for (idx, r) in snap.rooms.iter().enumerate() {
                let running = snap
                    .sessions
                    .iter()
                    .any(|s| s.room_id.as_deref() == Some(r.id.as_str()) || s.session.room_name == r.room_name);
                let mark = if running { " [运行中]" } else { "" };
                println!(
                    " {}. {} ({}) [{} / {}]{}",
                    idx + 1,
                    r.label,
                    r.room_name,
                    role_label(r.role),
                    mode_label(r.mode),
                    mark
                );
            }
        }
        println!("----------------------------------------------------");
        println!(" n. 新建房间   d. 删除房间   0. 返回主菜单");
        let Some(input) = prompt_line(stdin, "输入房间序号直接连接，或输入 n/d/0: ").await? else {
            return Ok(());
        };
        match input.as_str() {
            "0" | "" => return Ok(()),
            "n" | "N" => {
                let Some(label) = prompt_line(stdin, "房间显示名（留空自动生成）: ").await? else {
                    return Ok(());
                };
                let Some(mode_in) = prompt_line(stdin, "模式：1=虚拟局域网(TUN)  2=免权限(No-TUN) [1]: ").await?
                else {
                    return Ok(());
                };
                let mode = if mode_in == "2" {
                    NetworkMode::NoTun
                } else {
                    NetworkMode::Tun
                };
                let Some(rname) = prompt_line(stdin, "自定义房间号（留空随机生成）: ").await? else {
                    return Ok(());
                };
                let res = if rname.is_empty() {
                    state
                        .create_random_room((!label.is_empty()).then_some(label), Some(mode))
                        .await
                } else {
                    let Some(sec) = prompt_line(stdin, "房间密码: ").await? else {
                        return Ok(());
                    };
                    state
                        .upsert_room(
                            None,
                            RoomProfileInput {
                                label: if label.is_empty() { rname.clone() } else { label },
                                role: RoomRole::Host,
                                mode,
                                room_name: rname,
                                room_secret: sec,
                                peer_uris: Vec::new(),
                                use_public_relays: true,
                                civ6_addon: false,
                                broadcast_relay: false,
                                broadcast_ports: Vec::new(),
                                game_presets: Vec::new(),
                                host_virtual_ip: None,
                            },
                        )
                        .await
                };
                match res {
                    Ok(r) => println!("[成功] 已创建房间「{}」({})", r.label, r.room_name),
                    Err(e) => println!("[失败] {e}"),
                }
            }
            "d" | "D" => {
                let Some(num) = prompt_line(stdin, "输入要删除的房间序号: ").await? else {
                    return Ok(());
                };
                if let Some(idx) = num.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                    if let Some(room) = snap.rooms.get(idx) {
                        match state.delete_room(&room.id).await {
                            Ok(()) => println!("[成功] 已删除房间「{}」", sanitize_for_terminal(&room.label)),
                            Err(e) => println!("[失败] {}", format_cli_error(&e)),
                        }
                    } else {
                        println!("[提示] 序号无效");
                    }
                } else {
                    println!("[提示] 序号无效");
                }
            }
            other => {
                if let Some(idx) = other.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                    if let Some(room) = snap.rooms.get(idx) {
                        let concurrent = if !snap.sessions.is_empty() {
                            let Some(c) = prompt_line(stdin, "1=同时多连  2=断开其他并切换 [1]: ").await?
                            else {
                                return Ok(());
                            };
                            c != "2"
                        } else {
                            false
                        };
                        check_linux_tun_hint(room.mode);
                        match state.start_active_room(Some(&room.id), concurrent).await {
                            Ok(()) => println!("[成功] 已启动房间「{}」", sanitize_for_terminal(&room.label)),
                            Err(e) => println!("[失败] {}", format_cli_error(&e)),
                        }
                    } else {
                        println!("[提示] 无效序号");
                    }
                } else if !other.is_empty() {
                    println!("[提示] 无效序号");
                }
            }
        }
    }
}

async fn menu_live_room(
    state: &Arc<AppState>,
    stdin: &mut BufReader<tokio::io::Stdin>,
) -> io::Result<()> {
    loop {
        let snap = state.snapshot().await;
        if snap.sessions.is_empty() {
            println!("\n[提示] 当前没有已连接的房间。");
            return Ok(());
        }
        println!("\n--- 当前活跃房间 ({}) ---", snap.sessions.len());
        let focused_id = snap
            .focused_session_id
            .as_deref()
            .unwrap_or(&snap.session.session_id);
        for (i, entry) in snap.sessions.iter().enumerate() {
            let cur = if entry.session_id == focused_id { " *" } else { "" };
            println!(
                " [R{}] {} | {} | IP: {} | {} 人{}",
                i + 1,
                if entry.label.is_empty() { &entry.session.room_name } else { &entry.label },
                status_label(entry.session.status),
                entry.session.virtual_ip,
                entry.peers.len(),
                cur
            );
        }
        println!("\n--- 当前房间成员 ({}) ---", snap.peers.len());
        for (i, p) in snap.peers.iter().enumerate() {
            let tag = if p.is_self {
                "[我]"
            } else if p.virtual_ip == snap.session.host_virtual_ip {
                "[房主]"
            } else {
                ""
            };
            let lat = p
                .latency_ms
                .map(|ms| format!("{ms:.1}ms"))
                .unwrap_or_else(|| "-".into());
            println!(
                " {}. {:<18} {:<15} {:<6} {:<8} {}",
                i + 1,
                sanitize_for_terminal(&p.hostname),
                sanitize_for_terminal(&p.virtual_ip),
                sanitize_for_terminal(&p.route_type),
                lat,
                tag
            );
        }
        println!("----------------------------------------------------");
        println!(" 1. 生成并打印邀请口令");
        println!(" 2. 戳一戳指定成员");
        println!(" 3. 切换焦点房间 (多连时)");
        println!(" 4. 断开当前房间");
        println!(" 5. 断开全部房间");
        println!(" 0. 返回主菜单");
        let Some(choice) = prompt_line(stdin, "请选择 [0-5]: ").await? else {
            return Ok(());
        };
        match choice.as_str() {
            "1" => match state
                .generate_invite(GenerateInviteRequest {
                    include_secret: true,
                    include_relays: true,
                    room_id: None,
                })
                .await
            {
                Ok(inv) => println!("\n邀请口令:\n{}\n", inv.invite_code),
                Err(e) => println!("[失败] {e}"),
            },
            "2" => {
                let Some(num) = prompt_line(stdin, "输入要戳的成员序号: ").await? else {
                    return Ok(());
                };
                if let Some(idx) = num.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                    if let Some(peer) = snap.peers.get(idx) {
                        match state
                            .poke_peer(PokePeerRequest {
                                session_id: None,
                                target_ip: peer.virtual_ip.clone(),
                            })
                            .await
                        {
                            Ok(name) => println!("[成功] 已戳了 {} 一下！", sanitize_for_terminal(&name)),
                            Err(e) => println!("[失败] {}", format_cli_error(&e)),
                        }
                    } else {
                        println!("[提示] 成员序号无效");
                    }
                } else {
                    println!("[提示] 成员序号无效");
                }
            }
            "3" => {
                let Some(num) = prompt_line(stdin, "输入房间编号 (1..): ").await? else {
                    return Ok(());
                };
                if let Some(idx) = num.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                    if let Some(entry) = snap.sessions.get(idx) {
                        if let Err(e) = state.focus_session(&entry.session_id).await {
                            println!("[失败] {}", format_cli_error(&e));
                        }
                    } else {
                        println!("[提示] 房间编号无效");
                    }
                } else {
                    println!("[提示] 房间编号无效");
                }
            }
            "4" => {
                state.stop_session().await;
                println!("[成功] 已断开当前房间");
            }
            "5" => {
                state.stop_all_sessions().await;
                println!("[成功] 已断开所有房间");
                return Ok(());
            }
            _ => return Ok(()),
        }
    }
}

async fn menu_mode_and_ports(
    state: &Arc<AppState>,
    stdin: &mut BufReader<tokio::io::Stdin>,
) -> io::Result<()> {
    loop {
        let snap = state.snapshot().await;
        println!("\n--- 连接模式与端口转发 ---");
        println!(
            " 当前默认模式: {} | 广播转发: {}",
            mode_label(snap.settings.preferred_mode),
            if snap.broadcast_relay.enabled { "已开启" } else { "关闭" }
        );
        if !snap.port_forwards.is_empty() {
            println!(" 当前端口转发规则:");
            for (i, r) in snap.port_forwards.iter().enumerate() {
                println!(
                    "  [P{}] {} ({:?} 本地 {} -> 远端 {})",
                    i + 1,
                    r.name,
                    r.protocol,
                    r.local_port,
                    r.remote_port
                );
            }
        }
        println!("----------------------------------------------------");
        println!(" 1. 切换为 虚拟局域网 (TUN)");
        println!(" 2. 切换为 免权限端口隧道 (No-TUN)");
        println!(" 3. 启用/关闭应用预设 (RDP / SSH / SMB / MC / 泰拉瑞亚等)");
        println!(" 4. 手动添加端口转发规则");
        println!(" 5. 删除端口转发规则");
        println!(" 6. 开关当前房间的局域网广播转发 (仅 TUN)");
        println!(" 0. 返回");
        let Some(choice) = prompt_line(stdin, "请选择 [0-6]: ").await? else {
            return Ok(());
        };
        match choice.as_str() {
            "1" => match state.switch_network_mode(NetworkMode::Tun, None).await {
                Ok(_) => println!("[成功] 已切换为 TUN 模式"),
                Err(e) => println!("[失败] {e}"),
            },
            "2" => match state.switch_network_mode(NetworkMode::NoTun, None).await {
                Ok(_) => println!("[成功] 已切换为免权限 No-TUN 模式"),
                Err(e) => println!("[失败] {e}"),
            },
            "3" => {
                let presets = state.all_game_presets();
                let enabled_ids: std::collections::HashSet<&str> = snap
                    .port_forwards
                    .iter()
                    .filter(|r| r.enabled)
                    .filter_map(|r| r.preset_id.as_deref())
                    .collect();
                for (i, p) in presets.iter().enumerate() {
                    let on = if enabled_ids.contains(p.id.as_str()) { "[已开]" } else { "[关闭]" };
                    println!(" {}. {} {} ({})", i + 1, on, p.name_zh, p.category);
                }
                let Some(num) = prompt_line(stdin, "输入序号切换开关（回车取消）: ").await? else {
                    return Ok(());
                };
                if let Some(idx) = num.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                    if let Some(p) = presets.get(idx) {
                        let enable = !enabled_ids.contains(p.id.as_str());
                        match state.toggle_game_preset(&p.id, enable).await {
                            Ok(_) => println!("[成功] {} 已{}", sanitize_for_terminal(&p.name_zh), if enable { "开启" } else { "关闭" }),
                            Err(e) => println!("[失败] {}", format_cli_error(&e)),
                        }
                    } else {
                        println!("[提示] 序号无效");
                    }
                }
            }
            "4" => {
                let Some(name) = prompt_line(stdin, "规则名称 (如 SSH / RDP / Minecraft): ").await? else {
                    return Ok(());
                };
                let Some(proto_in) = prompt_line(stdin, "协议 (1=TCP 2=UDP 3=TCP+UDP) [1]: ").await? else {
                    return Ok(());
                };
                let protocol = match proto_in.as_str() {
                    "2" => PortProtocol::Udp,
                    "3" => PortProtocol::Both,
                    _ => PortProtocol::Tcp,
                };
                let Some(port_in) = prompt_line(stdin, "端口号 (1-65535): ").await? else {
                    return Ok(());
                };
                let Ok(port) = port_in.parse::<u16>() else {
                    println!("[失败] 端口号无效");
                    continue;
                };
                match state
                    .add_port_forward(AddPortForwardRequest {
                        name: if name.is_empty() { format!("Port {port}") } else { name },
                        protocol,
                        local_port: port,
                        remote_port: port,
                        preset_id: None,
                    })
                    .await
                {
                    Ok(_) => println!("[成功] 已添加端口转发 {port}"),
                    Err(e) => println!("[失败] {e}"),
                }
            }
            "5" => {
                let Some(num) = prompt_line(stdin, "输入要删除的规则序号: ").await? else {
                    return Ok(());
                };
                if let Some(idx) = num.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                    if let Some(rule) = snap.port_forwards.get(idx) {
                        match state.remove_port_forward(&rule.id).await {
                            Ok(()) => println!("[成功] 已删除 {}", sanitize_for_terminal(&rule.name)),
                            Err(e) => println!("[失败] {}", format_cli_error(&e)),
                        }
                    } else {
                        println!("[提示] 序号无效");
                    }
                } else {
                    println!("[提示] 序号无效");
                }
            }
            "6" => {
                let next = !snap.broadcast_relay.enabled;
                match state.toggle_broadcast_relay(next, None, None).await {
                    Ok(()) => println!("[成功] 广播转发已{}", if next { "开启" } else { "关闭" }),
                    Err(e) => println!("[失败] {e}"),
                }
            }
            _ => return Ok(()),
        }
    }
}

async fn menu_relays(
    state: &Arc<AppState>,
    stdin: &mut BufReader<tokio::io::Stdin>,
) -> io::Result<()> {
    loop {
        let snap = state.snapshot().await;
        println!("\n--- 中继节点列表 ({}) ---", snap.relays.len());
        for (i, r) in snap.relays.iter().enumerate() {
            let state_tag = if r.enabled { "开" } else { "关" };
            let rtt = match (r.reachable, r.last_rtt_ms) {
                (Some(true), Some(ms)) => format!("{ms:.0}ms"),
                (Some(false), _) => "不可达".into(),
                _ => "未测".into(),
            };
            println!(" {}. [{}] {:<24} {:<8} {}", i + 1, state_tag, r.name, rtt, r.uri);
        }
        println!("----------------------------------------------------");
        println!(" 1. 全部测速   2. 同步社区公共节点   3. 切换指定节点开关   0. 返回");
        let Some(choice) = prompt_line(stdin, "请选择 [0-3]: ").await? else {
            return Ok(());
        };
        match choice.as_str() {
            "1" => {
                println!("正在并发测速，请稍候...");
                state.ping_all_relays().await;
                println!("[完成] 测速结果已更新");
            }
            "2" => {
                println!("正在同步社区公共节点...");
                match state.sync_public_relays().await {
                    Ok(added) => println!("[完成] 新增 {} 个社区公共节点", added.len()),
                    Err(e) => println!("[失败] {e}"),
                }
            }
            "3" => {
                let Some(num) = prompt_line(stdin, "输入节点序号: ").await? else {
                    return Ok(());
                };
                if let Some(idx) = num.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                    if let Some(node) = snap.relays.get(idx) {
                        match state.toggle_relay_enabled(&node.id, !node.enabled).await {
                            Ok(_) => println!("[成功] 已切换节点「{}」", sanitize_for_terminal(&node.name)),
                            Err(e) => println!("[失败] {}", format_cli_error(&e)),
                        }
                    } else {
                        println!("[提示] 序号无效");
                    }
                } else {
                    println!("[提示] 序号无效");
                }
            }
            _ => return Ok(()),
        }
    }
}

async fn menu_misc(
    state: &Arc<AppState>,
    stdin: &mut BufReader<tokio::io::Stdin>,
) -> io::Result<()> {
    println!("\n--- 设置与日志 ---");
    println!(" 1. 修改联机昵称");
    println!(" 2. 查看最近 20 条日志");
    println!(" 0. 返回");
    let Some(choice) = prompt_line(stdin, "请选择 [0-2]: ").await? else {
        return Ok(());
    };
    match choice.as_str() {
        "1" => {
            let Some(nick) = prompt_line(stdin, "输入新昵称: ").await? else {
                return Ok(());
            };
            if !nick.is_empty() {
                let mut settings = state.snapshot().await.settings;
                settings.nickname = nick;
                settings.nickname_customized = true;
                match state.update_settings(settings).await {
                    Ok(_) => println!("[成功] 昵称已更新"),
                    Err(e) => println!("[失败] {e}"),
                }
            }
        }
        "2" => {
            let snap = state.snapshot().await;
            println!("\n--- 最近日志 ---");
            let start = snap.recent_logs.len().saturating_sub(20);
            for log in &snap.recent_logs[start..] {
                println!(
                    "[{}][{}][{}] {}",
                    log.timestamp.format("%H:%M:%S"),
                    sanitize_for_terminal(&log.level),
                    sanitize_for_terminal(&log.source),
                    sanitize_for_terminal(&log.message),
                );
            }
        }
        _ => {}
    }
    Ok(())
}

#[tokio::main]
async fn main() {
    let args = CliArgs::parse();
    let data_dir = args.data_dir.unwrap_or_else(default_cli_data_dir);
    let shutdown_notify = Arc::new(Notify::new());

    let state = match AppState::new_with_options(
        data_dir,
        args.easytier_dir,
        Arc::clone(&shutdown_notify),
        None,
        None,
        None,
        0,
    ) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[LanLink CLI] 初始化失败: {e}");
            std::process::exit(1);
        }
    };

    spawn_poke_printer(&state);

    // Headless quick modes for NAS / server / systemd
    if let Some(invite) = args.join.as_deref() {
        let mode_override = args.mode.as_deref().map(parse_mode_flag);
        if let Err(e) = run_headless_join(&state, invite, mode_override, args.secret.as_deref()).await {
            eprintln!("[失败] {}", format_cli_error(&e));
            state.stop_all_sessions().await;
            std::process::exit(1);
        }
        return;
    }
    if args.host {
        let mode = args
            .mode
            .as_deref()
            .map(parse_mode_flag)
            .unwrap_or(NetworkMode::Tun);
        if let Err(e) = run_headless_host(&state, mode).await {
            eprintln!("[失败] {}", format_cli_error(&e));
            state.stop_all_sessions().await;
            std::process::exit(1);
        }
        return;
    }

    // Cooperative Ctrl+C / SIGTERM cancellation for interactive mode (never abrupt process::exit!)
    let cancel_notify = Arc::new(Notify::new());
    let cancel_sig = Arc::clone(&cancel_notify);
    tokio::spawn(async move {
        wait_shutdown_signal().await;
        eprintln!("\n[LanLink CLI] 收到退出信号，正在断开连接并清理子进程...");
        cancel_sig.notify_waiters();
    });

    let mut stdin = BufReader::new(tokio::io::stdin());
    loop {
        print_main_menu(&state).await;
        let choice = tokio::select! {
            _ = cancel_notify.notified() => break,
            res = prompt_line(&mut stdin, "请输入序号 [0-7]: ") => match res {
                Ok(Some(c)) => c,
                Ok(None) | Err(_) => break,
            }
        };
        let action = async {
            match choice.as_str() {
                "1" => menu_quick_host(&state, &mut stdin).await,
                "2" => menu_join_invite(&state, &mut stdin).await,
                "3" => menu_rooms(&state, &mut stdin).await,
                "4" => menu_live_room(&state, &mut stdin).await,
                "5" => menu_mode_and_ports(&state, &mut stdin).await,
                "6" => menu_relays(&state, &mut stdin).await,
                "7" => menu_misc(&state, &mut stdin).await,
                "0" | "q" | "Q" | "exit" => Err(io::Error::new(io::ErrorKind::Interrupted, "exit")),
                "" => Ok(()),
                _ => {
                    println!("[提示] 无效序号，请输入 0~7");
                    Ok(())
                }
            }
        };
        tokio::select! {
            _ = cancel_notify.notified() => break,
            res = action => {
                if let Err(e) = res {
                    if e.kind() != io::ErrorKind::Interrupted {
                        eprintln!("[输入错误] {e}");
                    }
                    break;
                }
            }
        }
    }

    println!("正在断开全部连接并安全退出...");
    state.stop_all_sessions().await;
    println!("再见！");
}
