use std::sync::Arc;
use tokio::sync::Notify;

#[cfg(windows)]
fn is_windows_pid_alive(target_pid: u32) -> Option<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) == 0 {
            CloseHandle(snap);
            return None;
        }
        let mut found = false;
        loop {
            if entry.th32ProcessID == target_pid {
                found = true;
                break;
            }
            if Process32NextW(snap, &mut entry) == 0 {
                break;
            }
        }
        CloseHandle(snap);
        Some(found)
    }
}

/// Spawns a watchdog that triggers `shutdown_notify` as soon as `parent_pid` exits.
/// This guarantees `lanlink-core.exe` (and its child `easytier-core.exe`) never lingers
/// after the GUI window is closed, preventing locked files when deleting or upgrading.
pub fn spawn_parent_watchdog(parent_pid: u32, shutdown_notify: Arc<Notify>) {
    if parent_pid == 0 {
        return;
    }

    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("parent-pid-watchdog".to_string())
            .spawn(move || {
                use windows_sys::Win32::Foundation::{
                    CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, FILETIME,
                };
                use windows_sys::Win32::System::Threading::{
                    GetCurrentProcess, GetProcessTimes, OpenProcess, WaitForSingleObject, INFINITE,
                    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                };
                fn ft_to_u64(ft: FILETIME) -> u64 {
                    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
                }
                unsafe {
                    let mut self_create: FILETIME = std::mem::zeroed();
                    let mut dummy1: FILETIME = std::mem::zeroed();
                    let mut dummy2: FILETIME = std::mem::zeroed();
                    let mut dummy3: FILETIME = std::mem::zeroed();
                    let self_created_at = if GetProcessTimes(
                        GetCurrentProcess(),
                        &mut self_create,
                        &mut dummy1,
                        &mut dummy2,
                        &mut dummy3,
                    ) != 0
                    {
                        Some(ft_to_u64(self_create))
                    } else {
                        None
                    };

                    let mut handle = OpenProcess(
                        PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                        0,
                        parent_pid,
                    );
                    let can_query_times = !handle.is_null();
                    if handle.is_null() {
                        handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, parent_pid);
                    }
                    if handle.is_null() {
                        let err = GetLastError();
                        if err != ERROR_INVALID_PARAMETER {
                            // Cross-privilege or transient OpenProcess error: fall back to ToolHelp PID
                            // polling instead of prematurely terminating while GUI is still alive.
                            tracing::warn!(
                                "OpenProcess(PROCESS_SYNCHRONIZE, pid={parent_pid}) failed (err={err}); falling back to PID polling"
                            );
                            let mut snapshot_failures: u8 = 0;
                            loop {
                                match is_windows_pid_alive(parent_pid) {
                                    Some(true) => {
                                        snapshot_failures = 0;
                                        std::thread::sleep(std::time::Duration::from_secs(1));
                                    }
                                    Some(false) => break,
                                    None => {
                                        snapshot_failures = snapshot_failures.saturating_add(1);
                                        if snapshot_failures >= 10 {
                                            break;
                                        }
                                        std::thread::sleep(std::time::Duration::from_secs(1));
                                    }
                                }
                            }
                        }
                        shutdown_notify.notify_one();
                        return;
                    }
                    // Guard against PID reuse: if the process holding `parent_pid` was created
                    // AFTER this daemon started, the original parent already exited.
                    if let Some(self_ts) = self_created_at.filter(|_| can_query_times) {
                        let mut p_create: FILETIME = std::mem::zeroed();
                        if GetProcessTimes(
                            handle,
                            &mut p_create,
                            &mut dummy1,
                            &mut dummy2,
                            &mut dummy3,
                        ) != 0
                            && ft_to_u64(p_create) > self_ts
                        {
                            CloseHandle(handle);
                            shutdown_notify.notify_one();
                            return;
                        }
                    }
                    let _ = WaitForSingleObject(handle, INFINITE);
                    CloseHandle(handle);
                    shutdown_notify.notify_one();
                }
            })
            .ok();
    }

    #[cfg(target_os = "linux")]
    {
        // Parse `(state, starttime)` from `/proc/<pid>/stat` (fields 3 and 22; field 2 `comm`
        // may contain spaces/parentheses so always anchor on the LAST `')'`).
        fn read_proc_state_and_starttime(pid: u32) -> Option<(char, u64)> {
            let raw = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let close_paren = raw.rfind(')')?;
            let rest = raw.get(close_paren + 2..)?;
            let mut fields = rest.split_ascii_whitespace();
            let state = fields.next()?.chars().next()?;
            // After `comm)`, `state` is field 3; field 22 (`starttime`) is 19 tokens later (index 18).
            let starttime = fields.nth(18)?.parse::<u64>().ok()?;
            Some((state, starttime))
        }

        let initial_starttime = read_proc_state_and_starttime(parent_pid).map(|(_, st)| st);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                let still_same_live_parent = match read_proc_state_and_starttime(parent_pid) {
                    Some((state, st)) => {
                        state != 'Z'
                            && state != 'X'
                            && initial_starttime.is_none_or(|init_st| init_st == st)
                    }
                    None => false,
                };
                if !still_same_live_parent {
                    shutdown_notify.notify_one();
                    break;
                }
            }
        });
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                let alive = unsafe { libc::kill(parent_pid as libc::pid_t, 0) == 0 }
                    || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
                if !alive {
                    shutdown_notify.notify_one();
                    break;
                }
            }
        });
    }
}

/// On Windows, wraps a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// Assigning child processes (like `easytier-core.exe`) to this Job guarantees
/// the Windows kernel terminates them immediately if `lanlink-core.exe` dies.
#[cfg(windows)]
pub struct ChildJobGuard {
    job: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for ChildJobGuard {}
#[cfg(windows)]
unsafe impl Sync for ChildJobGuard {}

#[cfg(windows)]
impl ChildJobGuard {
    pub fn new() -> Option<Self> {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                let err = GetLastError();
                tracing::warn!(
                    "CreateJobObjectW failed (err={err}); child cleanup will rely on explicit kill"
                );
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                let err = GetLastError();
                tracing::warn!("SetInformationJobObject failed (err={err})");
                CloseHandle(job);
                return None;
            }
            Some(Self { job })
        }
    }

    pub fn assign_pid(&self, pid: u32) {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
        };
        unsafe {
            let proc_handle = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if proc_handle.is_null() {
                let err = GetLastError();
                tracing::warn!("ChildJobGuard: OpenProcess(pid={pid}) failed (err={err})");
                return;
            }
            if AssignProcessToJobObject(self.job, proc_handle) == 0 {
                let err = GetLastError();
                tracing::warn!(
                    "ChildJobGuard: AssignProcessToJobObject(pid={pid}) failed (err={err})"
                );
            }
            CloseHandle(proc_handle);
        }
    }
}

#[cfg(windows)]
impl Drop for ChildJobGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        unsafe {
            if !self.job.is_null() {
                CloseHandle(self.job);
            }
        }
    }
}

#[cfg(not(windows))]
pub struct ChildJobGuard;

#[cfg(not(windows))]
impl ChildJobGuard {
    pub fn new() -> Option<Self> {
        Some(Self)
    }

    pub fn assign_pid(&self, _pid: u32) {}
}
