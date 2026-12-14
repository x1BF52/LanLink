use std::path::{Path, PathBuf};

use crate::easytier::strip_windows_verbatim_prefix;
use crate::models::AutoStartStatus;

#[cfg(windows)]
const REG_RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
#[cfg(windows)]
const REG_VALUE_NAME: &str = "LanLink";
#[cfg(windows)]
const TASK_NAME: &str = "LanLinkAutoStart";

/// Resolve the best executable path to register for Windows auto-start:
/// 1. Prefer the single-file `LanLink.exe` launcher (survives in-app self-updates!).
/// 2. Fall back to sibling `lanlink_app.exe` (unpacked desktop distribution).
/// 3. Final fallback to current executable.
pub fn resolve_autostart_exe(launcher_exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = launcher_exe {
        if p.is_file() {
            let clean = p
                .canonicalize()
                .map(strip_windows_verbatim_prefix)
                .unwrap_or_else(|_| p.to_path_buf());
            return Some(clean);
        }
    }
    if let Ok(cur) = std::env::current_exe() {
        let cur_clean = cur
            .canonicalize()
            .map(strip_windows_verbatim_prefix)
            .unwrap_or(cur);
        if let Some(dir) = cur_clean.parent() {
            let sibling_gui = dir.join(if cfg!(windows) {
                "lanlink_app.exe"
            } else {
                "lanlink_app"
            });
            if sibling_gui.is_file() {
                return Some(sibling_gui);
            }
        }
        return Some(cur_clean);
    }
    None
}

/// Build the exact command-line string written to HKCU `...\Run\LanLink`.
pub fn format_registry_command(exe_path: &Path, silent: bool, headless: bool) -> String {
    let exe_str = exe_path.to_string_lossy();
    if headless {
        format!("\"{exe_str}\" --autostart --headless")
    } else if silent {
        format!("\"{exe_str}\" --autostart --silent")
    } else {
        format!("\"{exe_str}\" --autostart")
    }
}

/// Parse the executable path out of a Windows Registry `Run` command string
/// such as `"C:\Tools\LanLink.exe" --autostart --silent`.
pub fn parse_exe_from_registry_command(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let exe = rest[..end].trim();
        return (!exe.is_empty()).then(|| exe.to_string());
    }
    let first = trimmed.split_whitespace().next()?;
    (!first.is_empty()).then(|| first.to_string())
}

/// Escape text safely for XML element content.
pub fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Unescape common XML entities when reading `<Command>` back from `schtasks /Query /XML`.
pub fn xml_unescape(raw: &str) -> String {
    raw.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Extract `<Command>...</Command>` from `schtasks /Query /TN LanLinkAutoStart /XML` output.
pub fn parse_command_from_task_xml(xml: &str) -> Option<String> {
    let start_tag = "<Command>";
    let end_tag = "</Command>";
    let start_idx = xml.find(start_tag)? + start_tag.len();
    let rest = &xml[start_idx..];
    let end_idx = rest.find(end_tag)?;
    let inner = xml_unescape(rest[..end_idx].trim());
    let unquoted = inner
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(&inner)
        .trim();
    (!unquoted.is_empty()).then(|| unquoted.to_string())
}

/// Build a Windows Task Scheduler 1.2 XML definition for elevated ONLOGON startup:
/// - Runs under the current interactive user token with `HighestAvailable` (zero UAC popup at boot!)
/// - 6-second logon delay so Windows Wi-Fi/DHCP settles
/// - Never blocked or killed on laptop battery (`DisallowStartIfOnBatteries=false`, `ExecutionTimeLimit=PT0S`)
pub fn build_task_scheduler_xml(
    exe_path: &Path,
    silent: bool,
    headless: bool,
    user_sid: Option<&str>,
) -> String {
    let exe_escaped = xml_escape(&exe_path.to_string_lossy());
    let args = if headless {
        "--autostart --headless"
    } else if silent {
        "--autostart --silent"
    } else {
        "--autostart"
    };
    let user_id_trigger = user_sid
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|sid| format!("\n      <UserId>{}</UserId>", xml_escape(sid)))
        .unwrap_or_default();
    let user_id_principal = user_sid
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|sid| format!("\n      <UserId>{}</UserId>", xml_escape(sid)))
        .unwrap_or_default();

    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>LanLink Auto-Start (Virtual LAN)</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>{user_id_trigger}
      <Delay>PT6S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">{user_id_principal}
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe_escaped}</Command>
      <Arguments>{args}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// Encode a UTF-8 string as Windows-native UTF-16LE with BOM (handles non-ASCII/Chinese paths cleanly).
pub fn encode_utf16le_with_bom(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + s.len() * 2);
    out.extend_from_slice(&[0xFF, 0xFE]);
    for unit in s.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// Compare two Windows executable paths case-insensitively and separator-agnostically.
pub fn paths_match_windows(a: &str, b: &str) -> bool {
    let na = a.trim().trim_matches('"').replace('/', "\\");
    let nb = b.trim().trim_matches('"').replace('/', "\\");
    na.eq_ignore_ascii_case(&nb)
}

/// Extract Windows SID (`S-1-5-...`) from `whoami /user /fo csv /nh` output line:
/// e.g. `"DESKTOP-ABC\Alice","S-1-5-21-123456-7890-1001"`.
pub fn parse_sid_from_whoami_csv(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((_, right)) = trimmed.rsplit_once(',') {
            let sid = right.trim().trim_matches('"').trim();
            if sid.starts_with("S-1-") && sid.len() >= 8 && sid.chars().all(|c| c.is_ascii_digit() || c == '-' || c == 'S') {
                return Some(sid.to_string());
            }
        }
    }
    None
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn query_registry_run() -> Option<(String, bool)> {
        let subkey = to_wide_null(REG_RUN_SUBKEY);
        let value = to_wide_null(REG_VALUE_NAME);
        let mut hkey: HKEY = std::ptr::null_mut();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let mut value_type: u32 = 0;
        let mut cb_data: u32 = 0;
        let rc_size = unsafe {
            RegQueryValueExW(
                hkey,
                value.as_ptr(),
                std::ptr::null(),
                &mut value_type,
                std::ptr::null_mut(),
                &mut cb_data,
            )
        };
        if rc_size != ERROR_SUCCESS || cb_data == 0 || cb_data > 65536 {
            unsafe {
                RegCloseKey(hkey);
            }
            return None;
        }
        let mut buf = vec![0u16; (cb_data as usize).div_ceil(2)];
        let mut cb_actual = (buf.len() * 2) as u32;
        let rc_read = unsafe {
            RegQueryValueExW(
                hkey,
                value.as_ptr(),
                std::ptr::null(),
                &mut value_type,
                buf.as_mut_ptr() as *mut u8,
                &mut cb_actual,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }
        if rc_read != ERROR_SUCCESS {
            return None;
        }
        let u16_len = (cb_actual as usize) / 2;
        let slice = &buf[..u16_len.min(buf.len())];
        let trimmed_end = slice.iter().rposition(|&c| c != 0).map(|i| i + 1).unwrap_or(0);
        let raw = String::from_utf16_lossy(&slice[..trimmed_end]);
        let exe = parse_exe_from_registry_command(&raw)?;
        let is_headless = raw.contains("--headless");
        Some((exe, is_headless))
    }

    pub fn set_registry_run(exe_path: &Path, silent: bool, headless: bool) -> Result<(), String> {
        let subkey = to_wide_null(REG_RUN_SUBKEY);
        let value = to_wide_null(REG_VALUE_NAME);
        let cmd_str = format_registry_command(exe_path, silent, headless);
        let data_wide = to_wide_null(&cmd_str);
        let mut hkey: HKEY = std::ptr::null_mut();
        let rc_open = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if rc_open != ERROR_SUCCESS {
            return Err(format!("打开开机启动注册表项失败 (Win32 error {rc_open})"));
        }
        let rc_set = unsafe {
            RegSetValueExW(
                hkey,
                value.as_ptr(),
                0,
                REG_SZ,
                data_wide.as_ptr() as *const u8,
                (data_wide.len() * 2) as u32,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }
        if rc_set != ERROR_SUCCESS {
            return Err(format!("写入开机启动注册表项失败 (Win32 error {rc_set})"));
        }
        Ok(())
    }

    pub fn delete_registry_run() -> Result<(), String> {
        let subkey = to_wide_null(REG_RUN_SUBKEY);
        let value = to_wide_null(REG_VALUE_NAME);
        let mut hkey: HKEY = std::ptr::null_mut();
        let rc_open = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if rc_open == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if rc_open != ERROR_SUCCESS {
            return Err(format!("打开开机启动注册表项失败 (Win32 error {rc_open})"));
        }
        let rc_del = unsafe { RegDeleteValueW(hkey, value.as_ptr()) };
        unsafe {
            RegCloseKey(hkey);
        }
        if rc_del == ERROR_SUCCESS || rc_del == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("移除开机启动注册表项失败 (Win32 error {rc_del})"))
        }
    }

    fn decode_windows_output(bytes: &[u8]) -> String {
        if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
            let mut units = Vec::with_capacity((bytes.len() - 2) / 2);
            let mut i = 2;
            while i + 1 < bytes.len() {
                units.push(u16::from_le_bytes([bytes[i], bytes[i + 1]]));
                i += 2;
            }
            return String::from_utf16_lossy(&units);
        }
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn system32_tool(name: &str) -> PathBuf {
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buf = [0u16; 512];
        let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if len > 0 && len < buf.len() {
            let sys_dir = String::from_utf16_lossy(&buf[..len]);
            let candidate = PathBuf::from(sys_dir).join(name);
            if candidate.is_file() {
                return candidate;
            }
        }
        PathBuf::from(r"C:\Windows\System32").join(name)
    }

    pub fn query_scheduled_task() -> Option<(String, bool)> {
        let out = Command::new(system32_tool("schtasks.exe"))
            .args(["/Query", "/TN", TASK_NAME, "/XML"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let xml = decode_windows_output(&out.stdout);
        let exe = parse_command_from_task_xml(&xml)?;
        let is_headless = xml.contains("--headless");
        Some((exe, is_headless))
    }

    fn current_user_sid() -> Option<String> {
        let out = Command::new(system32_tool("whoami.exe"))
            .args(["/user", "/fo", "csv", "/nh"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        parse_sid_from_whoami_csv(&text)
    }

    pub fn create_scheduled_task(
        exe_path: &Path,
        silent: bool,
        headless: bool,
        data_dir: &Path,
    ) -> Result<(), String> {
        let sid = current_user_sid();
        let xml = build_task_scheduler_xml(exe_path, silent, headless, sid.as_deref());
        let xml_bytes = encode_utf16le_with_bom(&xml);
        let _ = std::fs::create_dir_all(data_dir);
        let tmp_xml = data_dir.join(format!("autostart-{}.xml", uuid::Uuid::new_v4()));
        {
            let mut f = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp_xml)
                .map_err(|e| format!("创建临时计划任务 XML 失败: {e}"))?;
            f.write_all(&xml_bytes)
                .map_err(|e| format!("写入临时计划任务 XML 失败: {e}"))?;
        }
        let out = Command::new(system32_tool("schtasks.exe"))
            .args(["/Create", "/TN", TASK_NAME, "/XML"])
            .arg(&tmp_xml)
            .arg("/F")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output();
        let _ = std::fs::remove_file(&tmp_xml);

        let out = out.map_err(|e| format!("调用 schtasks 失败: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let err_text = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let out_text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let detail = if !err_text.is_empty() { err_text } else { out_text };
            Err(format!("创建 Windows 计划任务失败: {detail}"))
        }
    }

    pub fn delete_scheduled_task() -> Result<(), String> {
        if query_scheduled_task().is_none() {
            return Ok(());
        }
        let out = Command::new(system32_tool("schtasks.exe"))
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("调用 schtasks 删除任务失败: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let err_text = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(format!("NEEDS_ELEVATION:删除已提权的开机自启计划任务需要管理员权限 ({err_text})"))
        }
    }
}

/// Query current OS auto-start registration status.
pub fn query_autostart_status(
    launcher_exe: Option<&Path>,
    any_selected_room_is_tun: bool,
) -> AutoStartStatus {
    #[cfg(windows)]
    {
        let current_exe_path = resolve_autostart_exe(launcher_exe);

        let task_entry = win_impl::query_scheduled_task();
        let reg_entry = win_impl::query_registry_run();

        let (enabled, mode, headless, registered_exe) = if let Some((texe, h)) = task_entry {
            (true, "task_scheduler".to_string(), h, Some(texe))
        } else if let Some((rexe, h)) = reg_entry {
            (true, "registry".to_string(), h, Some(rexe))
        } else {
            (false, "none".to_string(), false, None)
        };

        let expected_exe_path = if headless && launcher_exe.is_none() {
            std::env::current_exe()
                .ok()
                .map(|p| p.canonicalize().map(strip_windows_verbatim_prefix).unwrap_or(p))
                .or(current_exe_path)
        } else {
            current_exe_path
        };
        let expected_exe = expected_exe_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());

        let path_mismatch = match (&registered_exe, &expected_exe) {
            (Some(reg), Some(cur)) => !paths_match_windows(reg, cur),
            _ => false,
        };
        let needs_elevation_for_tun =
            enabled && mode == "registry" && any_selected_room_is_tun;

        AutoStartStatus {
            supported: true,
            enabled,
            mode,
            headless,
            registered_exe,
            current_exe: expected_exe,
            path_mismatch,
            needs_elevation_for_tun,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (launcher_exe, any_selected_room_is_tun);
        AutoStartStatus {
            supported: false,
            enabled: false,
            mode: "none".to_string(),
            headless: false,
            registered_exe: None,
            current_exe: None,
            path_mismatch: false,
            needs_elevation_for_tun: false,
        }
    }
}

/// Apply OS-level Windows auto-start registration (Task Scheduler `/RL HIGHEST` when elevated & requested,
/// otherwise standard HKCU Registry `Run`). Ensures only ONE backend is registered so Windows never double-launches.
#[allow(clippy::too_many_arguments)]
pub fn apply_autostart_os(
    enable: bool,
    silent: bool,
    headless: bool,
    prefer_elevated_task: bool,
    is_elevated_admin: bool,
    launcher_exe: Option<&Path>,
    data_dir: &Path,
    any_selected_room_is_tun: bool,
) -> Result<AutoStartStatus, String> {
    #[cfg(windows)]
    {
        if !enable {
            win_impl::delete_registry_run()?;
            win_impl::delete_scheduled_task()?;
            return Ok(query_autostart_status(launcher_exe, any_selected_room_is_tun));
        }

        let target_exe = if headless && launcher_exe.is_none() {
            std::env::current_exe()
                .ok()
                .map(|p| p.canonicalize().map(strip_windows_verbatim_prefix).unwrap_or(p))
                .or_else(|| resolve_autostart_exe(None))
        } else {
            resolve_autostart_exe(launcher_exe)
        };
        let Some(exe_path) = target_exe else {
            return Err("无法定位 LanLink 可执行文件路径，无法配置开机自启".to_string());
        };
        let exe_str = exe_path.to_string_lossy();
        if exe_str.chars().any(char::is_control) {
            return Err("可执行文件路径包含非法控制字符".to_string());
        }

        if prefer_elevated_task && is_elevated_admin {
            win_impl::create_scheduled_task(&exe_path, silent, headless, data_dir)?;
            // Clean up HKCU Run so Windows never launches LanLink twice
            let _ = win_impl::delete_registry_run();
        } else {
            // If an elevated scheduled task already exists and we cannot remove it without admin,
            // tell the caller so the UI can elevate and switch cleanly instead of double-launching.
            if win_impl::query_scheduled_task().is_some() {
                if is_elevated_admin {
                    win_impl::delete_scheduled_task()?;
                } else {
                    return Err(
                        "NEEDS_ELEVATION:当前已存在管理员权限的开机计划任务，修改方式需要管理员权限"
                            .to_string(),
                    );
                }
            }
            win_impl::set_registry_run(&exe_path, silent, headless)?;
        }

        Ok(query_autostart_status(launcher_exe, any_selected_room_is_tun))
    }
    #[cfg(not(windows))]
    {
        let _ = (
            enable,
            silent,
            headless,
            prefer_elevated_task,
            is_elevated_admin,
            launcher_exe,
            data_dir,
            any_selected_room_is_tun,
        );
        Err("当前平台不支持桌面开机自启（Linux 请使用一键安装脚本配置 systemd 服务）".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_registry_command_format_and_parse() {
        let path = Path::new(r"C:\Users\张三\Desktop\LanLink.exe");
        let cmd_silent = format_registry_command(path, true, false);
        assert_eq!(
            cmd_silent,
            r#""C:\Users\张三\Desktop\LanLink.exe" --autostart --silent"#
        );
        assert_eq!(
            parse_exe_from_registry_command(&cmd_silent).as_deref(),
            Some(r"C:\Users\张三\Desktop\LanLink.exe")
        );

        let cmd_headless = format_registry_command(path, true, true);
        assert_eq!(
            cmd_headless,
            r#""C:\Users\张三\Desktop\LanLink.exe" --autostart --headless"#
        );

        let cmd_visible = format_registry_command(path, false, false);
        assert_eq!(
            cmd_visible,
            r#""C:\Users\张三\Desktop\LanLink.exe" --autostart"#
        );
        assert_eq!(
            parse_exe_from_registry_command(&cmd_visible).as_deref(),
            Some(r"C:\Users\张三\Desktop\LanLink.exe")
        );
    }

    #[test]
    fn test_task_scheduler_xml_escaping_and_roundtrip() {
        let path = Path::new(r"C:\Tools\A & B\LanLink.exe");
        let xml = build_task_scheduler_xml(path, true, false, Some("S-1-5-21-100-200-1001"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<Arguments>--autostart --silent</Arguments>"));
        assert!(xml.contains("<UserId>S-1-5-21-100-200-1001</UserId>"));
        assert!(xml.contains("<Command>C:\\Tools\\A &amp; B\\LanLink.exe</Command>"));
        assert_eq!(
            parse_command_from_task_xml(&xml).as_deref(),
            Some(r"C:\Tools\A & B\LanLink.exe")
        );

        let xml_headless = build_task_scheduler_xml(path, true, true, Some("S-1-5-21-100-200-1001"));
        assert!(xml_headless.contains("<Arguments>--autostart --headless</Arguments>"));

        let utf16 = encode_utf16le_with_bom(&xml);
        assert_eq!(&utf16[..2], &[0xFF, 0xFE]);
    }

    #[test]
    fn test_parse_sid_from_whoami_csv() {
        let sample = "\"DESKTOP-TEST\\张三\",\"S-1-5-21-3623811015-3361044348-30300820-1013\"\r\n";
        assert_eq!(
            parse_sid_from_whoami_csv(sample).as_deref(),
            Some("S-1-5-21-3623811015-3361044348-30300820-1013")
        );
        assert_eq!(parse_sid_from_whoami_csv("invalid line"), None);
    }

    #[test]
    fn test_paths_match_windows() {
        assert!(paths_match_windows(
            r"C:\Tools\LanLink.exe",
            r"c:/tools/lanlink.exe"
        ));
        assert!(!paths_match_windows(
            r"C:\Tools\LanLink.exe",
            r"D:\Apps\LanLink.exe"
        ));
    }
}
