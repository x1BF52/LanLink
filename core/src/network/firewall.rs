use std::path::Path;
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use super::cidr::is_elevated_admin;
#[cfg(windows)]
use super::cidr::sanitize_private_virtual_subnet_cidr;

/// Instantly set a LanLink Wintun adapter's IPv4 & IPv6 `InterfaceMetric` via Win32 IP Helper API
/// (<1ms, zero PowerShell/WMI) so Windows & FlClash never treat the 10Gbps Wintun adapter as a
/// higher-priority interface than the host's physical Ethernet/Wi-Fi NIC.
pub fn set_lanlink_adapter_metric_win32_for(dev_name: &str, metric: u32) -> bool {
    #[cfg(not(windows))]
    {
        let _ = (dev_name, metric);
        false
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            ConvertInterfaceAliasToLuid, GetIpInterfaceEntry, InitializeIpInterfaceEntry,
            SetIpInterfaceEntry, MIB_IPINTERFACE_ROW,
        };
        use windows_sys::Win32::NetworkManagement::Ndis::NET_LUID_LH;
        use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

        let clean_name = if dev_name.trim().is_empty() {
            "LanLink"
        } else {
            dev_name.trim()
        };
        let mut alias_wide: Vec<u16> = clean_name.encode_utf16().collect();
        alias_wide.push(0);
        let mut luid: NET_LUID_LH = unsafe { std::mem::zeroed() };
        if unsafe { ConvertInterfaceAliasToLuid(alias_wide.as_ptr(), &mut luid) } != 0 {
            return false;
        }

        let mut updated = false;
        for family in [AF_INET, AF_INET6] {
            let mut row: MIB_IPINTERFACE_ROW = unsafe { std::mem::zeroed() };
            unsafe { InitializeIpInterfaceEntry(&mut row) };
            row.Family = family;
            row.InterfaceLuid = luid;
            if unsafe { GetIpInterfaceEntry(&mut row) } == 0 {
                row.UseAutomaticMetric = 0;
                row.Metric = metric;
                if family == AF_INET {
                    // Required by Windows SetIpInterfaceEntry to avoid ERROR_INVALID_PARAMETER on IPv4
                    row.SitePrefixLength = 0;
                }
                if unsafe { SetIpInterfaceEntry(&mut row) } == 0 {
                    updated = true;
                }
            }
        }
        updated
    }
}

pub fn set_lanlink_adapter_metric_win32(metric: u32) -> bool {
    set_lanlink_adapter_metric_win32_for("LanLink", metric)
}

#[cfg(windows)]
fn resolve_windows_system_tool(program: &str) -> std::path::PathBuf {
    match program.to_ascii_lowercase().as_str() {
        "powershell" | "powershell.exe" => {
            crate::win_util::system32_tool(r"WindowsPowerShell\v1.0\powershell.exe")
        }
        "netsh" | "netsh.exe" => crate::win_util::system32_tool("netsh.exe"),
        _ => std::path::PathBuf::from(program),
    }
}

#[cfg(windows)]
async fn run_win_cmd_with_timeout(
    program: &str,
    args: &[&str],
    max_wait: Duration,
) -> Option<std::process::Output> {
    use std::process::Stdio;
    use tokio::time::timeout;

    let resolved = resolve_windows_system_tool(program);
    let mut cmd = tokio::process::Command::new(&resolved);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .creation_flags(crate::win_util::CREATE_NO_WINDOW);

    match timeout(max_wait, cmd.output()).await {
        Ok(Ok(out)) => Some(out),
        _ => None,
    }
}

/// On Windows (when elevated), raises `LanLink` Wintun `InterfaceMetric` to 200 immediately via
/// Win32 API, sets ONLY LanLink/EasyTier virtual adapters to `Private` profile (with strict timeout
/// so a hung PowerShell/WMI service can never deadlock disconnect), creates scoped Windows Firewall
/// allow rules for `easytier-core.exe`, AND allows inbound traffic strictly within the encrypted
/// virtual `/24` subnet.
pub async fn fix_windows_firewall_for_lanlink(
    easytier_core_path: Option<&Path>,
    virtual_subnet_cidr: Option<&str>,
) -> Result<String, String> {
    fix_windows_firewall_for_lanlink_adapter(easytier_core_path, virtual_subnet_cidr, "LanLink")
        .await
}

pub async fn fix_windows_firewall_for_lanlink_adapter(
    easytier_core_path: Option<&Path>,
    virtual_subnet_cidr: Option<&str>,
    dev_name: &str,
) -> Result<String, String> {
    #[cfg(not(windows))]
    {
        let _ = (easytier_core_path, virtual_subnet_cidr, dev_name);
        Ok("非 Windows 系统无需配置 Windows 防火墙。".to_string())
    }

    #[cfg(windows)]
    {
        if !is_elevated_admin() {
            return Err(
                "修复 Windows 防火墙需要管理员权限（请先开启一次 TUN 授权或点「授权 TUN 权限」）。"
                    .to_string(),
            );
        }

        let mut actions = Vec::new();

        // 1. Instant Win32 native InterfaceMetric = 200 (both IPv4 & IPv6, <1ms, zero PowerShell)
        if set_lanlink_adapter_metric_win32_for(dev_name, 200) {
            actions.push(format!("已降低虚拟网卡 {dev_name} 路由优先级 (Metric 200)"));
        }

        // 2. Allow easytier-core.exe outer tunnel traffic FIRST (fast netsh, ~100ms) so initial
        //    LAN/P2P handshakes are never blocked while slower PowerShell network profile runs.
        if let Some(exe) = easytier_core_path {
            if exe.is_file() {
                let exe_str = exe.to_string_lossy().to_string();
                let prog_arg = format!("program={exe_str}");
                let _ = run_win_cmd_with_timeout(
                    "netsh",
                    &["advfirewall", "firewall", "delete", "rule", "name=LanLink EasyTier"],
                    Duration::from_millis(2000),
                )
                .await;
                if let Some(out) = run_win_cmd_with_timeout(
                    "netsh",
                    &[
                        "advfirewall",
                        "firewall",
                        "add",
                        "rule",
                        "name=LanLink EasyTier",
                        "dir=in",
                        "action=allow",
                        &prog_arg,
                        "enable=yes",
                        "profile=any",
                    ],
                    Duration::from_millis(2500),
                )
                .await
                {
                    if out.status.success() {
                        actions.push("已放行 easytier-core 隧道入站".to_string());
                    }
                }
            }
        }

        // 3. Strictly allow inner virtual-subnet peer traffic (ICMP ping + all game ports)
        //    ONLY when a specific active TUN subnet CIDR is provided (never leave orphan default rules when idle).
        if let Some(raw_cidr) = virtual_subnet_cidr {
            let clean_cidr = sanitize_private_virtual_subnet_cidr(Some(raw_cidr));
            let rule_name_arg = format!("name=LanLink Virtual LAN ({clean_cidr})");
            let local_ip_arg = format!("localip={clean_cidr}");
            let remote_ip_arg = format!("remoteip={clean_cidr}");
            let _ = run_win_cmd_with_timeout(
                "netsh",
                &[
                    "advfirewall",
                    "firewall",
                    "delete",
                    "rule",
                    &rule_name_arg,
                ],
                Duration::from_millis(2000),
            )
            .await;
            if let Some(out) = run_win_cmd_with_timeout(
                "netsh",
                &[
                    "advfirewall",
                    "firewall",
                    "add",
                    "rule",
                    &rule_name_arg,
                    "dir=in",
                    "action=allow",
                    "protocol=any",
                    "enable=yes",
                    "profile=any",
                    &local_ip_arg,
                    &remote_ip_arg,
                ],
                Duration::from_millis(2500),
            )
            .await
            {
                if out.status.success() {
                    actions.push(format!("已放行虚拟网段 {clean_cidr} 内互通与 Ping"));
                }
            }
        }

        // 4. Best-effort set ONLY LanLink-owned virtual adapters to Private network category
        //    (never modify independent user-deployed EasyTier adapters).
        let ps_script = "$p = Get-NetConnectionProfile -ErrorAction SilentlyContinue | \
            Where-Object { $_.InterfaceAlias -match '^LanLink($|-)' -or $_.Name -match '^LanLink($|-)' }; \
            if ($p) { \
                foreach ($item in $p) { \
                    Set-NetConnectionProfile -InterfaceIndex $item.InterfaceIndex -NetworkCategory Private -ErrorAction SilentlyContinue; \
                    $item.InterfaceAlias \
                } \
            }";
        if let Some(out) = run_win_cmd_with_timeout(
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                ps_script,
            ],
            Duration::from_millis(3500),
        )
        .await
        {
            let changed = String::from_utf8_lossy(&out.stdout);
            if out.status.success() && !changed.trim().is_empty() {
                actions.push("已将虚拟网卡设为「专用网络」".to_string());
            }
        }

        if actions.is_empty() {
            Err(
                "防火墙规则未成功应用（未匹配到虚拟网卡且 netsh 规则添加失败，请检查安全软件拦截）"
                    .to_string(),
            )
        } else {
            Ok(actions.join("，"))
        }
    }
}

/// Best-effort removal of a specific subnet's ephemeral virtual-subnet inbound firewall rule
/// (or legacy `"LanLink Virtual LAN"` when `subnet_cidr` is `None`).
pub async fn cleanup_windows_virtual_lan_firewall_rule_for(subnet_cidr: Option<&str>) {
    #[cfg(not(windows))]
    {
        let _ = subnet_cidr;
    }
    #[cfg(windows)]
    {
        if !is_elevated_admin() {
            return;
        }
        if let Some(cidr) = subnet_cidr {
            let clean = sanitize_private_virtual_subnet_cidr(Some(cidr));
            let rule_name_arg = format!("name=LanLink Virtual LAN ({clean})");
            let _ = run_win_cmd_with_timeout(
                "netsh",
                &["advfirewall", "firewall", "delete", "rule", &rule_name_arg],
                Duration::from_millis(1500),
            )
            .await;
        }
        if subnet_cidr.is_none() {
            let _ = run_win_cmd_with_timeout(
                "netsh",
                &[
                    "advfirewall",
                    "firewall",
                    "delete",
                    "rule",
                    "name=LanLink Virtual LAN",
                ],
                Duration::from_millis(1500),
            )
            .await;
        }
    }
}

/// Best-effort removal of LanLink's legacy ephemeral virtual-subnet inbound firewall rule.
pub async fn cleanup_windows_virtual_lan_firewall_rule() {
    cleanup_windows_virtual_lan_firewall_rule_for(None).await;
}
