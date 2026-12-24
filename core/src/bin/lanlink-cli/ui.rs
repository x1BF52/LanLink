use std::io::{self, BufRead, IsTerminal, Read, Write};

use lanlink_core::models::{
    AppSnapshot, GenerateInviteResponse, NetworkMode, RoomRole, SessionStatus,
};
#[cfg(all(unix, not(target_os = "android")))]
use lanlink_core::network::is_elevated_admin;

use crate::daemon::{is_procd_active, is_systemd_active};

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) reset: &'static str,
    pub(crate) bold: &'static str,
    pub(crate) dim: &'static str,
    pub(crate) green: &'static str,
    pub(crate) cyan: &'static str,
    pub(crate) yellow: &'static str,
    pub(crate) red: &'static str,
    pub(crate) magenta: &'static str,
}

impl Palette {
    pub(crate) fn detect() -> Self {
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

    pub(crate) fn ok(&self, msg: &str) {
        println!("{}[OK]{} {}", self.green, self.reset, msg);
    }

    pub(crate) fn info(&self, msg: &str) {
        println!("{}[INFO]{} {}", self.cyan, self.reset, msg);
    }

    pub(crate) fn warn(&self, msg: &str) {
        println!("{}[WARN]{} {}", self.yellow, self.reset, msg);
    }

    pub(crate) fn err(&self, msg: &str) {
        eprintln!("{}[ERR]{} {}", self.red, self.reset, msg);
    }
}

fn consume_csi<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    for next in chars.by_ref() {
        if ('@'..='~').contains(&next) {
            break;
        }
    }
}

fn consume_osc<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    while let Some(next) = chars.next() {
        if next == '\x07' || next == '\u{009c}' {
            break;
        }
        if next == '\x1b' && matches!(chars.peek(), Some('\\')) {
            chars.next();
            break;
        }
    }
}

fn consume_string_ctrl<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    while let Some(next) = chars.next() {
        if next == '\u{009c}' {
            break;
        }
        if next == '\x1b' && matches!(chars.peek(), Some('\\')) {
            chars.next();
            break;
        }
    }
}

/// Strips ANSI escapes (CSI/OSC/DCS), 7-bit/8-bit C1 control characters, and
/// BiDi/zero-width spoofing codepoints before printing untrusted text.
pub(crate) fn sanitize_for_terminal(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    consume_csi(&mut chars);
                }
                Some(']') => {
                    chars.next();
                    consume_osc(&mut chars);
                }
                Some('P' | 'X' | '^' | '_') => {
                    chars.next();
                    consume_string_ctrl(&mut chars);
                }
                _ => {}
            },
            '\u{009b}' => consume_csi(&mut chars),
            '\u{009d}' => consume_osc(&mut chars),
            '\u{0090}' | '\u{0098}' | '\u{009e}' | '\u{009f}' => {
                consume_string_ctrl(&mut chars);
            }
            _ => {
                if c.is_control()
                    || ('\u{0080}'..='\u{009f}').contains(&c)
                    || matches!(
                        c,
                        '\u{200B}'..='\u{200F}'
                            | '\u{202A}'..='\u{202E}'
                            | '\u{2060}'..='\u{2069}'
                            | '\u{FEFF}'
                    )
                {
                    continue;
                }
                out.push(c);
            }
        }
    }
    out
}

pub(crate) fn parse_mode_flag(raw: &str) -> NetworkMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "no-tun" | "no_tun" | "notun" => NetworkMode::NoTun,
        _ => NetworkMode::Tun,
    }
}

pub(crate) fn mode_label(mode: NetworkMode) -> &'static str {
    match mode {
        NetworkMode::Tun => "虚拟局域网 (TUN)",
        NetworkMode::NoTun => "免权限端口隧道 (No-TUN)",
    }
}

pub(crate) fn mode_short(mode: NetworkMode) -> &'static str {
    match mode {
        NetworkMode::Tun => "TUN",
        NetworkMode::NoTun => "No-TUN",
    }
}

pub(crate) fn role_label(role: RoomRole) -> &'static str {
    match role {
        RoomRole::Host => "房主",
        RoomRole::Client => "加入者",
    }
}

pub(crate) fn status_label(status: SessionStatus) -> &'static str {
    match status {
        SessionStatus::Disconnected => "未连接",
        SessionStatus::Starting => "正在连接",
        SessionStatus::Connected => "已连接",
        SessionStatus::Error => "异常",
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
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
pub(crate) fn extract_invite_token(raw: &str) -> Option<String> {
    let idx = raw.find("lanlink://v1/")?;
    let rest = &raw[idx..];
    let end = rest
        .find(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '）' | '】')
        })
        .unwrap_or(rest.len());
    let token = rest[..end].trim();
    const MAX_INVITE_TOKEN_BYTES: usize = 8192;
    if token.len() > "lanlink://v1/".len() && token.len() <= MAX_INVITE_TOKEN_BYTES {
        Some(token.to_string())
    } else {
        None
    }
}

pub(crate) fn format_cli_error(err: &str) -> String {
    let clean = sanitize_for_terminal(err);
    #[cfg(all(unix, not(target_os = "android")))]
    if clean.contains("Operation not permitted")
        || clean.contains("Permission denied")
        || clean.contains("CAP_NET_ADMIN")
        || clean.contains("Failed to create tun")
        || clean.contains("/dev/net/tun")
    {
        return format!(
            "{clean}\n[Linux 提示] TUN 模式需要 root 或 CAP_NET_ADMIN 权限：请使用 `sudo lanlink`，或改用免权限模式 `--mode no-tun`。"
        );
    }
    clean
}

pub(crate) fn check_linux_tun_hint(mode: NetworkMode, pal: Palette) {
    #[cfg(all(unix, not(target_os = "android")))]
    if mode == NetworkMode::Tun && !is_elevated_admin() {
        pal.warn("当前为非 root 用户：TUN 模式需要 root 或 CAP_NET_ADMIN 权限（如失败可用 `sudo lanlink` 或 `--mode no-tun`）。");
    }
    #[cfg(not(all(unix, not(target_os = "android"))))]
    let _ = (mode, pal);
}

const MAX_PROMPT_LINE_BYTES: usize = 4096;

/// Reads at most one line (bounded to `max_bytes` excluding CRLF/LF) from the
/// process stdin without buffering an unbounded line into memory.
fn read_bounded_stdin_line(max_bytes: usize) -> io::Result<Option<String>> {
    let stdin = io::stdin();
    let mut lock = stdin.lock();
    let mut buf = Vec::with_capacity(256);
    let n = {
        let mut limited = (&mut lock).take((max_bytes as u64) + 2);
        limited.read_until(b'\n', &mut buf)?
    };
    if n == 0 {
        return Ok(None);
    }
    let text = String::from_utf8(buf)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "输入包含无效 UTF-8 编码"))?;
    let content_len = text.trim_end_matches(&['\r', '\n'][..]).len();
    if content_len > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("单行输入超过 {max_bytes} 字节上限"),
        ));
    }
    Ok(Some(text))
}

pub(crate) fn prompt_sync(prompt: &str) -> io::Result<Option<String>> {
    print!("{prompt}");
    let _ = io::stdout().flush();
    let Some(line) = read_bounded_stdin_line(MAX_PROMPT_LINE_BYTES)? else {
        return Ok(None);
    };
    Ok(Some(line.trim().to_string()))
}

/// Read a secret/passphrase from stdin with terminal echo disabled on Unix TTYs.
/// Strips only trailing `\r`/`\n` so leading/trailing spaces inside passphrases are preserved.
pub(crate) fn prompt_secret(prompt: &str) -> io::Result<Option<String>> {
    print!("{prompt}");
    let _ = io::stdout().flush();

    #[cfg(unix)]
    struct EchoRestoreGuard {
        fd: libc::c_int,
        orig: libc::termios,
        active: bool,
    }
    #[cfg(unix)]
    impl Drop for EchoRestoreGuard {
        fn drop(&mut self) {
            if self.active {
                unsafe {
                    libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
                }
            }
        }
    }

    #[cfg(unix)]
    let _guard = if io::stdin().is_terminal() {
        use std::os::unix::io::AsRawFd;
        let fd = io::stdin().as_raw_fd();
        let mut orig: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut orig) } == 0 {
            let mut no_echo = orig;
            no_echo.c_lflag &= !libc::ECHO;
            let active = unsafe { libc::tcsetattr(fd, libc::TCSANOW, &no_echo) } == 0;
            Some(EchoRestoreGuard { fd, orig, active })
        } else {
            None
        }
    } else {
        None
    };

    let read_res = read_bounded_stdin_line(MAX_PROMPT_LINE_BYTES);
    #[cfg(unix)]
    if _guard.as_ref().is_some_and(|g| g.active) {
        println!();
    }
    let Some(line) = read_res? else {
        return Ok(None);
    };
    let clean = line.trim_end_matches(&['\r', '\n'][..]).to_string();
    Ok(Some(clean))
}

pub(crate) fn press_enter_to_continue(pal: Palette) {
    if io::stdin().is_terminal() {
        print!("\n{}按 Enter 键返回主菜单...{}", pal.dim, pal.reset);
        let _ = io::stdout().flush();
        let mut buf = String::new();
        let _ = io::stdin().read_line(&mut buf);
    }
}

pub(crate) fn print_invite_card(
    snap: &AppSnapshot,
    inv: &GenerateInviteResponse,
    pal: Palette,
) {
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

pub(crate) fn print_status_card(snap: &AppSnapshot, daemon_pid: Option<u32>, pal: Palette) {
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

pub(crate) fn print_peers_table(snap: &AppSnapshot, pal: Palette) {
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

pub(crate) fn print_rooms_list(snap: &AppSnapshot, pal: Palette) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_osc_and_c1_controls() {
        let dirty = "\x1b]0;owned\x07OK\x1b]8;;https://evil.example\x1b\\Link\x1b]8;;\x1b\\";
        assert_eq!(sanitize_for_terminal(dirty), "OKLink");

        let c1 = "\u{009b}31mRed\u{009b}0m\u{009d}title\u{009c}End\u{0085}\u{009c}";
        assert_eq!(sanitize_for_terminal(c1), "RedEnd");

        let mixed = "\x1b[31mEvil\x1b[0m\r\nPeer\u{202e}Spoof";
        assert_eq!(sanitize_for_terminal(mixed), "EvilPeerSpoof");
    }

    #[test]
    fn invite_token_length_bounded() {
        let prefix = "lanlink://v1/";
        let exact = format!("{prefix}{}", "a".repeat(8192 - prefix.len()));
        assert_eq!(extract_invite_token(&exact).as_deref(), Some(exact.as_str()));
        let too_long = format!("{exact}a");
        assert_eq!(extract_invite_token(&too_long), None);
    }
}
