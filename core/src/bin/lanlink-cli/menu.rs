use std::io;
use std::path::Path;

use lanlink_core::config::decode_invite;
use lanlink_core::models::{
    AddPortForwardRequest, AppSnapshot, GenerateInviteRequest, NetworkMode, PokePeerRequest,
    PortProtocol, RoomProfileInput, RoomRole, SessionStatus,
};

use crate::commands::{
    do_host_command, do_join_command, do_log_command, HostCmdOpts, JoinCmdOpts,
};
use crate::daemon::{
    generate_random_token, is_procd_active, is_systemd_active, stop_daemon_service, DaemonClient,
};
use crate::ui::{
    check_linux_tun_hint, extract_invite_token, format_cli_error, mode_label, mode_short,
    press_enter_to_continue, print_invite_card, print_peers_table, print_rooms_list,
    print_status_card, prompt_secret, prompt_sync, role_label, sanitize_for_terminal, status_label,
    Palette,
};
use crate::upgrade::{do_uninstall_command, do_update_command};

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
        let Some(s) = prompt_secret("该口令不含密码，请输入房间密码: ")? else {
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
        JoinCmdOpts {
            raw_invite: raw,
            mode_arg: None,
            secret_override: secret,
            name_override: None,
            ephemeral: false,
            concurrent,
            virtual_ip: None,
            peers: Vec::new(),
            no_public_relays: false,
        },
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
            let rs = prompt_secret("自定义房间密码 (留空自动生成): ")?.unwrap_or_default();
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
                let suffix_token = generate_random_token();
                let gen_suffix = suffix_token.get(..6).unwrap_or(suffix_token.as_str());
                let room_name = if rn.is_empty() {
                    format!("lanlink-{gen_suffix}")
                } else {
                    rn
                };
                let room_secret = if rs.is_empty() {
                    let secret_token = generate_random_token();
                    secret_token
                        .get(..12)
                        .unwrap_or(secret_token.as_str())
                        .to_string()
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
                let mut had_err = false;
                if snap.sessions.is_empty() {
                    if let Err(e) = client.start_active_room(None, false) {
                        pal.err(&format_cli_error(&e));
                        had_err = true;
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
                        if let Err(e) = client.restart_session(&s.session_id, exp_gen) {
                            pal.err(&format_cli_error(&e));
                            had_err = true;
                        }
                    }
                }
                if !had_err {
                    pal.ok("已完成重启");
                }
            }
            Err(e) => pal.err(&format_cli_error(&e)),
        },
        "4" => match stop_daemon_service(data_dir, Some(client), pal) {
            Ok(()) => return Ok(true),
            Err(e) => {
                pal.err(&format_cli_error(&e));
            }
        },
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
                        Ok(true) => pal.ok(&format!(
                            "已{}预设「{}」",
                            if enable { "启用" } else { "关闭" },
                            sanitize_for_terminal(&p.name_zh)
                        )),
                        Ok(false) => pal.info(&format!(
                            "预设「{}」当前已是{}状态",
                            sanitize_for_terminal(&p.name_zh),
                            if enable { "启用" } else { "关闭" }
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
            let protocol = match proto_s.trim().to_ascii_lowercase().as_str() {
                "" | "tcp" => PortProtocol::Tcp,
                "udp" => PortProtocol::Udp,
                _ => {
                    pal.err("协议无效：仅支持 tcp / udp（留空默认 tcp）");
                    return Ok(());
                }
            };
            let Some(port_s) = prompt_sync("端口号 (1-65535): ")? else {
                return Ok(());
            };
            match port_s.trim().parse::<u16>() {
                Ok(port) if port >= 1 => {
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
                }
                _ => pal.err("端口号无效（须为 1-65535 的整数）"),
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

pub(crate) fn print_relays_table(snap: &AppSnapshot, pal: Palette) {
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
    println!(
        "  配置目录 : {}",
        sanitize_for_terminal(&data_dir.display().to_string())
    );
    println!(
        "  EasyTier : {}",
        sanitize_for_terminal(
            snap.diagnostics
                .easytier_path
                .as_deref()
                .unwrap_or("未检测到"),
        )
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

pub(crate) fn run_interactive_panel(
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
