use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lanlink_core::config::decode_invite;
use lanlink_core::models::{
    AddPortForwardRequest, AppSnapshot, GenerateInviteRequest, NetworkMode, ProxyNetworkRule,
    RoomProfile, RoomProfileInput, RoomRole, SessionStatus, StartSessionRequest, WakeWolRequest,
    WolDevice,
};

#[cfg(all(unix, not(target_os = "android")))]
use crate::daemon::{is_procd_active, is_systemd_active};
use crate::daemon::{daemon_log_path, write_private_file_atomic, DaemonClient};
use crate::ui::{
    check_linux_tun_hint, extract_invite_token, mode_label, parse_mode_flag, print_invite_card,
    sanitize_for_terminal, Palette,
};

#[derive(Default)]
pub(crate) struct HostCmdOpts<'a> {
    pub(crate) mode_arg: Option<&'a str>,
    pub(crate) name: Option<String>,
    pub(crate) room_name: Option<String>,
    pub(crate) room_secret: Option<String>,
    pub(crate) virtual_ip: Option<String>,
    pub(crate) peers: Vec<String>,
    pub(crate) no_public_relays: bool,
    pub(crate) force_new: bool,
    pub(crate) ephemeral: bool,
    pub(crate) concurrent: bool,
    pub(crate) no_invite: bool,
}

pub(crate) fn do_host_command(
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
        no_invite,
    } = opts;
    let mode = mode_arg.map(parse_mode_flag);
    if let Some(m) = mode {
        check_linux_tun_hint(m, pal);
    } else {
        check_linux_tun_hint(NetworkMode::Tun, pal);
    }

    let snap = client.snapshot()?;

    let has_fixed_room_name = room_name
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let has_fixed_room_secret = room_secret
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if has_fixed_room_secret && !has_fixed_room_name {
        return Err("使用 `--room-secret` 时必须同时指定 `--room-name <房间号>`".to_string());
    }
    if ephemeral && (has_fixed_room_name || force_new || name.is_some()) {
        return Err(
            "`--temp`（临时房间）不能与 `--room-name` / `--new` / `--name` 同时使用".to_string(),
        );
    }
    if !has_fixed_room_name
        && (no_public_relays
            || !peers.is_empty()
            || virtual_ip.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()))
    {
        return Err(
            "使用 `--no-public-relays` / `--peer` / `--virtual-ip` 时，请同时指定 `--room-name <房间号> --room-secret <密码>`，以免安全/私有节点策略被忽略"
                .to_string(),
        );
    }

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
            client.update_settings(&next_settings)?;
        }
        let target_id = if let Some(existing) = snap
            .rooms
            .iter()
            .find(|r| r.room_name == rn && r.role == RoomRole::Host && r.room_secret == rs)
        {
            let mut input = room_to_input(existing);
            input.label = label;
            input.role = RoomRole::Host;
            input.mode = target_mode;
            input.room_secret = rs;
            if !peers.is_empty() {
                input.peer_uris = peers;
            }
            if no_public_relays {
                input.use_public_relays = false;
            }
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
        if let Some(m) = mode {
            if snap.session.mode != m {
                pal.info(&format!(
                    "正在将当前房主房间「{}」切换为 {}...",
                    sanitize_for_terminal(&snap.session.label),
                    mode_label(m)
                ));
                let sid = if snap.session.session_id.trim().is_empty() {
                    None
                } else {
                    Some(snap.session.session_id.as_str())
                };
                client.switch_mode(m, sid)?;
            }
        }
        if no_invite {
            pal.ok("已有房主房间在后台运行（已启用 --no-invite 隐藏敏感口令；如需同时多开请加 `-c --new`）。");
        } else {
            pal.ok("已有房主房间在后台运行，直接显示当前邀请口令（如需同时多开请加 `-c --new`）：");
        }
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
                // Persist target mode BEFORE starting so `--mode no-tun` never tries TUN first.
                let mut upd = room_to_input(existing_host);
                upd.mode = m;
                client.update_room(&existing_host.id, &upd)?;
                client.start_active_room(Some(&existing_host.id), concurrent)?;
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
    if no_invite {
        pal.ok("已在后台常驻运行（已启用 --no-invite 隐藏敏感口令；如需分享请手动执行 `lanlink url`）");
    } else {
        let inv = client.generate_invite(&GenerateInviteRequest {
            include_secret: true,
            include_relays: true,
            room_id: None,
        })?;
        print_invite_card(&after, &inv, pal);
        pal.ok("已在后台常驻运行，关闭 SSH 不断线！（查看状态: `lanlink status` · 断开: `lanlink stop`）");
    }
    Ok(())
}

pub(crate) struct JoinCmdOpts {
    pub(crate) raw_invite: String,
    pub(crate) mode_arg: Option<String>,
    pub(crate) secret_override: Option<String>,
    pub(crate) name_override: Option<String>,
    pub(crate) ephemeral: bool,
    pub(crate) concurrent: bool,
    pub(crate) virtual_ip: Option<String>,
    pub(crate) peers: Vec<String>,
    pub(crate) no_public_relays: bool,
}

pub(crate) fn do_join_command(
    client: &DaemonClient,
    opts: JoinCmdOpts,
    pal: Palette,
) -> Result<(), String> {
    let JoinCmdOpts {
        raw_invite,
        mode_arg,
        secret_override,
        name_override,
        ephemeral,
        concurrent,
        virtual_ip,
        peers,
        no_public_relays,
    } = opts;
    let token = extract_invite_token(&raw_invite).unwrap_or_else(|| raw_invite.trim().to_string());
    let payload = decode_invite(&token).map_err(|e| e.to_string())?;
    let secret = payload
        .room_secret
        .clone()
        .filter(|s| !s.is_empty())
        .or(secret_override)
        .ok_or_else(|| "该邀请口令不含房间密码，请通过 `--secret <密码>` 指定".to_string())?;

    let mode = mode_arg
        .as_deref()
        .map(parse_mode_flag)
        .unwrap_or(payload.recommended_mode);
    check_linux_tun_hint(mode, pal);

    let snap = client.snapshot()?;
    let local_vip = virtual_ip
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if local_vip.is_some() && !snap.settings.pro_mode {
        let mut next_settings = snap.settings.clone();
        next_settings.pro_mode = true;
        client.update_settings(&next_settings)?;
    }
    let effective_use_public_relays = if no_public_relays {
        false
    } else {
        payload.use_public_relays
    };
    let mut effective_peer_uris = payload.peer_uris.clone();
    for p in peers {
        let trimmed = p.trim();
        if !trimmed.is_empty() && !effective_peer_uris.iter().any(|u| u == trimmed) {
            effective_peer_uris.push(trimmed.to_string());
        }
    }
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

    let joined_session = if !ephemeral {
        // Security (P0-01): Only refresh an existing saved Client room when BOTH `room_name` AND
        // `room_secret` match, so an untrusted invite sharing a room name can never inherit
        // local-only Pro authorizations (pinned VIP, subnet routing, WoL relay/devices).
        let room_id = if let Some(existing) = snap.rooms.iter().find(|r| {
            r.room_name == payload.room_name
                && r.role == RoomRole::Client
                && r.room_secret == secret
        }) {
            // Refresh existing saved Client room with the latest mode, relay nodes & presets
            // while preserving local-only Pro settings for this exact same cryptographic room.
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
                    peer_uris: effective_peer_uris.clone(),
                    use_public_relays: effective_use_public_relays,
                    civ6_addon: existing.civ6_addon,
                    broadcast_relay: payload.broadcast_relay,
                    broadcast_ports: payload.broadcast_ports.clone(),
                    game_presets: payload.game_presets.clone(),
                    host_virtual_ip: Some(payload.host_virtual_ip.clone()),
                    local_virtual_ip: local_vip.clone().or_else(|| existing.local_virtual_ip.clone()),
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
                peer_uris: effective_peer_uris.clone(),
                use_public_relays: effective_use_public_relays,
                civ6_addon: false,
                broadcast_relay: payload.broadcast_relay,
                broadcast_ports: payload.broadcast_ports.clone(),
                game_presets: payload.game_presets.clone(),
                host_virtual_ip: Some(payload.host_virtual_ip.clone()),
                local_virtual_ip: local_vip.clone(),
                proxy_networks: Vec::new(),
                accept_routes: Vec::new(),
                allow_wol_relay: false,
                wol_whitelist_only: false,
                wol_devices: Vec::new(),
            })?;
            saved.id
        };
        // Migrate any custom port forwards carried by the invite onto the saved room (avoiding duplicates).
        if !payload.custom_port_forwards.is_empty() {
            let mut known_forwards: Vec<_> = client
                .snapshot()
                .unwrap_or_else(|_| snap.clone())
                .port_forwards
                .into_iter()
                .filter(|f| f.room_id.as_deref() == Some(room_id.as_str()))
                .map(|f| (f.protocol, f.local_port, f.remote_port))
                .collect();
            let mut failed: Vec<String> = Vec::new();
            for cf in &payload.custom_port_forwards {
                let key = (cf.protocol, cf.local_port, cf.remote_port);
                if known_forwards.contains(&key) {
                    continue;
                }
                match client.add_port_forward(&AddPortForwardRequest {
                    name: cf.name.clone(),
                    protocol: cf.protocol,
                    local_port: cf.local_port,
                    remote_port: cf.remote_port,
                    preset_id: None,
                    remote_ip: None,
                    room_id: Some(room_id.clone()),
                }) {
                    Ok(()) => known_forwards.push(key),
                    Err(e) => failed.push(format!(
                        "{} ({:?} {}/{}) : {e}",
                        sanitize_for_terminal(&cf.name),
                        cf.protocol,
                        cf.local_port,
                        cf.remote_port
                    )),
                }
            }
            if !failed.is_empty() {
                pal.warn(&format!(
                    "部分邀请自定义端口转发导入失败（其余已继续应用）: {}",
                    failed.join("; ")
                ));
            }
        }
        client.start_active_room(Some(&room_id), concurrent)?;
        let after = client.snapshot()?;
        let entry = after
            .sessions
            .iter()
            .find(|entry| entry.room_id.as_deref() == Some(room_id.as_str()))
            .cloned()
            .ok_or_else(|| "房间已启动，但未能在后台快照中定位到该房间会话".to_string())?;
        let mut joined_session = entry.session;
        if joined_session.mode != mode {
            client.switch_mode(mode, Some(&entry.session_id))?;
            let after = client.snapshot()?;
            if let Some(updated) = after
                .sessions
                .into_iter()
                .find(|e| e.session_id == entry.session_id)
            {
                joined_session = updated.session;
            }
        }
        joined_session
    } else {
        client.start_session(&StartSessionRequest {
            role: RoomRole::Client,
            nickname: snap.settings.nickname.clone(),
            room_name: payload.room_name.clone(),
            room_secret: secret,
            mode,
            peer_uris: effective_peer_uris,
            enable_kcp: snap.settings.enable_kcp,
            virtual_ip_override: local_vip,
            host_virtual_ip_override: Some(payload.host_virtual_ip.clone()),
            broadcast_relay: payload.broadcast_relay,
            broadcast_ports: payload.broadcast_ports.clone(),
            civ6_addon: false,
            concurrent,
            room_id: None,
            label: Some(label.clone()),
            game_presets: payload.game_presets.clone(),
            use_public_relays: Some(effective_use_public_relays),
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
        })?;
        client.snapshot()?.session
    };

    pal.ok(&format!(
        "已加入房间「{}」！本机 IP: {} | 房主 IP: {}",
        sanitize_for_terminal(&joined_session.label),
        sanitize_for_terminal(&joined_session.virtual_ip),
        sanitize_for_terminal(&joined_session.host_virtual_ip)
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

pub(crate) fn do_subnet_command(
    client: &DaemonClient,
    share: Option<String>,
    map: Option<String>,
    accept: Option<String>,
    clear: bool,
    room: Option<String>,
    pal: Palette,
) -> Result<(), String> {
    let mut snap = client.snapshot()?;
    let target = find_target_room(&snap, room.as_deref())
        .ok_or_else(|| "暂无已保存的房间，请先执行 `lanlink host` 或 `lanlink join`".to_string())?
        .clone();

    if map.as_deref().is_some_and(|s| !s.trim().is_empty()) && share.is_none() {
        return Err("`--map` 必须配合 `--share <物理网段>` 一起使用".to_string());
    }
    let mut modified = false;
    let mut input = room_to_input(&target);
    if clear && (!input.proxy_networks.is_empty() || !input.accept_routes.is_empty()) {
        input.proxy_networks.clear();
        input.accept_routes.clear();
        modified = true;
    }
    if let Some(cidr) = share {
        let mapped = map.filter(|s| !s.trim().is_empty());
        if let Some(existing) = input.proxy_networks.iter_mut().find(|r| r.cidr == cidr) {
            if existing.mapped_cidr != mapped {
                existing.mapped_cidr = mapped;
                modified = true;
            }
        } else {
            input.proxy_networks.push(ProxyNetworkRule {
                cidr,
                mapped_cidr: mapped,
            });
            modified = true;
        }
    }
    if let Some(route_cidr) = accept {
        if !input.accept_routes.iter().any(|r| r == &route_cidr) {
            input.accept_routes.push(route_cidr);
            modified = true;
        }
    }

    let final_room = if modified {
        // Only auto-enable Pro mode when adding/keeping subnet rules; clearing rules must never flip `pro_mode = true`.
        if !snap.settings.pro_mode
            && (!input.proxy_networks.is_empty() || !input.accept_routes.is_empty())
        {
            let mut next_settings = snap.settings.clone();
            next_settings.pro_mode = true;
            client.update_settings(&next_settings)?;
        }
        let updated = client.update_room(&target.id, &input)?;
        pal.ok(&format!(
            "已更新房间「{}」的子网路由配置",
            sanitize_for_terminal(&updated.label)
        ));
        let live_session = snap.sessions.iter().find(|s| {
            s.room_id.as_deref() == Some(updated.id.as_str())
                && matches!(
                    s.session.status,
                    SessionStatus::Connected | SessionStatus::Starting
                )
        }).map(|s| {
            (
                s.session_id.clone(),
                (s.session.engine_generation > 0).then_some(s.session.engine_generation),
            )
        });
        if let Some((sid, expected_gen)) = live_session {
            pal.info("正在平滑重连该房间以立即生效...");
            client.restart_session(&sid, expected_gen)?;
            pal.ok("子网路由已生效");
            snap = client.snapshot()?;
            snap.rooms
                .iter()
                .find(|r| r.id == updated.id)
                .cloned()
                .unwrap_or(updated)
        } else {
            updated
        }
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
    let target_discovered_routes = snap
        .sessions
        .iter()
        .find(|s| s.room_id.as_deref() == Some(final_room.id.as_str()))
        .map(|s| s.session.discovered_routes.as_slice())
        .unwrap_or(&[]);
    if !target_discovered_routes.is_empty() {
        println!("  远端发现网段   :");
        for d in target_discovered_routes {
            let tag = if d.accepted {
                format!("{}[已放行]{}", pal.green, pal.reset)
            } else if d.conflicts_local {
                format!("{}[本地冲突]{}", pal.yellow, pal.reset)
            } else {
                format!("{}[可放行]{}", pal.cyan, pal.reset)
            };
            println!(
                "    - {}  (来自 {} · {})  {}",
                sanitize_for_terminal(&d.cidr),
                sanitize_for_terminal(&d.peer_hostname),
                sanitize_for_terminal(&d.peer_ip),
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

pub(crate) struct WolCmdOpts {
    pub(crate) relay: Option<String>,
    pub(crate) wake: Option<String>,
    pub(crate) via: Option<String>,
    pub(crate) add: Option<String>,
    pub(crate) mac: Option<String>,
    pub(crate) room: Option<String>,
}

pub(crate) fn do_wol_command(
    client: &DaemonClient,
    opts: WolCmdOpts,
    pal: Palette,
) -> Result<(), String> {
    let WolCmdOpts {
        relay,
        wake,
        via,
        add,
        mac,
        room,
    } = opts;
    let mut snap = client.snapshot()?;
    let target = find_target_room(&snap, room.as_deref()).cloned();

    let mut final_room: Option<RoomProfile> = target.clone();
    if relay.is_some() || add.is_some() {
        let tgt = target
            .ok_or_else(|| "未找到目标房间，请先执行 `lanlink host` 或 `lanlink join`".to_string())?;
        let mut input = room_to_input(&tgt);
        let mut modified = false;
        let mut relay_changed = false;

        if let Some(ref flag) = relay {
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
                client.update_settings(&next_settings)?;
            }
            let updated = client.update_room(&tgt.id, &input)?;
            pal.ok(&format!(
                "已更新房间「{}」的 WoL 唤醒配置",
                sanitize_for_terminal(&updated.label)
            ));
            if relay_changed {
                let live_session = snap
                    .sessions
                    .iter()
                    .find(|s| {
                        s.room_id.as_deref() == Some(updated.id.as_str())
                            && matches!(
                                s.session.status,
                                SessionStatus::Connected | SessionStatus::Starting
                            )
                    })
                    .map(|s| {
                        (
                            s.session_id.clone(),
                            (s.session.engine_generation > 0)
                                .then_some(s.session.engine_generation),
                        )
                    });
                if let Some((sid, expected_gen)) = live_session {
                    pal.info("正在平滑重连该房间以启停 WoL 代发监听...");
                    client.restart_session(&sid, expected_gen)?;
                    snap = client.snapshot()?;
                    final_room = Some(
                        snap.rooms
                            .iter()
                            .find(|r| r.id == updated.id)
                            .cloned()
                            .unwrap_or(updated),
                    );
                } else {
                    final_room = Some(updated);
                }
            } else {
                final_room = Some(updated);
            }
        }
    }

    let mut latest_snap = snap;
    if let Some(wake_target) = wake {
        if relay.is_some() {
            if let Ok(fresh) = client.snapshot() {
                latest_snap = fresh;
            }
        }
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
        let target_session_id = final_room.as_ref().and_then(|r| {
            latest_snap.sessions.iter().find_map(|s| {
                (s.room_id.as_deref() == Some(r.id.as_str())
                    && matches!(
                        s.session.status,
                        SessionStatus::Connected | SessionStatus::Starting
                    ))
                .then(|| s.session_id.clone())
            })
        });
        if (room.is_some() || final_room.is_some()) && target_session_id.is_none() {
            return Err("目标房间当前未处于联机状态，已拒绝跨房间回退发送远程唤醒".to_string());
        }
        let resp = client.wake_wol(&WakeWolRequest {
            session_id: target_session_id,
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
// Encrypted Backup Export / Import (`lanlink backup`)
// ============================================================================

pub(crate) struct BackupCmdOpts {
    pub(crate) action: String,
    pub(crate) file: Option<PathBuf>,
    pub(crate) blob: Option<String>,
    pub(crate) passphrase: Option<String>,
    pub(crate) replace: bool,
    pub(crate) apply_settings: bool,
    pub(crate) stdout: bool,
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
    let p1 = crate::ui::prompt_secret("请输入备份加密口令 (至少 6 位): ")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "已取消".to_string())?;
    if confirm {
        let p2 = crate::ui::prompt_secret("请再次确认备份口令: ")
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "已取消".to_string())?;
        if p1 != p2 {
            return Err("两次输入的口令不一致".into());
        }
    }
    Ok(p1)
}

pub(crate) fn do_backup_command(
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

fn report_follow_command_status(
    result: std::io::Result<std::process::ExitStatus>,
    tool: &str,
    pal: Palette,
) -> Result<(), String> {
    match result {
        Ok(status) if status.success() => Ok(()),
        // Ctrl+C / terminal signal termination is the normal way to leave follow mode.
        Ok(status) if status.code().is_none() => Ok(()),
        Ok(status) => {
            pal.warn(&format!(
                "外部命令 {tool} 执行失败（{status}），请确认已安装或改用 `lanlink log` 查看本地日志。"
            ));
            Ok(())
        }
        Err(e) => {
            pal.warn(&format!(
                "无法执行外部命令 {tool}: {e}；可改用 `lanlink log` 查看本地日志。"
            ));
            Ok(())
        }
    }
}

pub(crate) fn do_log_command(
    data_dir: &Path,
    lines: usize,
    follow: bool,
    pal: Palette,
) -> Result<(), String> {
    let lines = lines.clamp(1, 2000);
    if follow {
        #[cfg(all(unix, not(target_os = "android")))]
        if is_systemd_active() && data_dir == Path::new("/etc/lanlink") {
            pal.info("正在实时跟踪 systemd 日志（按 Ctrl+C 退出查看，后台服务不受影响）...");
            let status = Command::new("journalctl")
                .args(["-u", "lanlink", "-n", &lines.to_string(), "-f"])
                .status();
            return report_follow_command_status(status, "journalctl", pal);
        } else if is_procd_active() && data_dir == Path::new("/etc/lanlink") {
            pal.info("正在实时跟踪 OpenWrt procd 日志（按 Ctrl+C 退出查看，后台服务不受影响）...");
            let status = Command::new("logread")
                .args(["-f", "-e", "lanlink"])
                .status();
            return report_follow_command_status(status, "logread", pal);
        }

        let log_file = if data_dir.join("logs").join("lanlink-core.log").is_file() {
            data_dir.join("logs").join("lanlink-core.log")
        } else if data_dir.join("lanlink-core.log").is_file() {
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
        let status = Command::new("tail")
            .args(["-n", &lines.to_string(), "-f"])
            .arg(&log_file)
            .status();
        return report_follow_command_status(status, "tail", pal);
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
    let log_file = if data_dir.join("logs").join("lanlink-core.log").is_file() {
        data_dir.join("logs").join("lanlink-core.log")
    } else if data_dir.join("lanlink-core.log").is_file() {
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
        if let Err(e) = file.take(MAX_TAIL_BYTES).read_to_end(&mut raw) {
            pal.warn(&format!("读取日志文件 {} 失败: {e}", log_file.display()));
            return Ok(());
        }
        let text = String::from_utf8_lossy(&raw);
        let mut iter = text.lines();
        if truncated_head {
            // Drop partial first line when seeking mid-file
            let _ = iter.next();
        }
        let all: Vec<&str> = iter.collect();
        let skip = all.len().saturating_sub(lines);
        for line in all.into_iter().skip(skip) {
            println!("  {}", sanitize_for_terminal(line));
        }
        Ok(())
    } else {
        pal.warn("暂无运行日志。");
        Ok(())
    }
}
