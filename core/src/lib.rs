pub mod adapters;
#[cfg(target_os = "android")]
mod android_jni;
pub mod api;
pub mod autostart;
pub mod backup;
pub mod config;
pub mod crypto;
pub mod easytier;
pub mod lan_broadcast;
pub mod models;
pub mod network;
pub mod poke;
pub mod process_guard;
pub mod state;
pub mod updater;
pub mod win_service;
#[cfg(windows)]
pub mod win_util;
pub mod wol;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use tokio::sync::Notify;
use tracing_subscriber::EnvFilter;

use crate::api::build_router;
use crate::process_guard::spawn_parent_watchdog;
use crate::state::AppState;

#[derive(Debug, Parser)]
#[command(name = "lanlink-core", version, about = "LanLink local core daemon")]
pub struct Cli {
    /// Local HTTP/WebSocket API port (always bound to 127.0.0.1 for security)
    #[arg(long, default_value_t = 17890)]
    pub port: u16,

    /// Directory to store encrypted config and temporary runtime files
    #[arg(long)]
    pub data_dir: Option<PathBuf>,

    /// Optional directory containing easytier-core & easytier-cli binaries
    #[arg(long)]
    pub easytier_dir: Option<PathBuf>,

    /// Parent GUI process ID; daemon automatically cleans up and exits when parent closes
    #[arg(long)]
    pub parent_pid: Option<u32>,

    /// Optional per-session authentication token required on all API/WS requests (except /health)
    #[arg(long)]
    pub auth_token: Option<String>,

    /// Optional one-shot file containing the per-session authentication token (read & deleted at startup
    /// so elevated launches never expose the token on the process command line)
    #[arg(long, hide = true)]
    pub auth_token_file: Option<PathBuf>,

    /// Allow unauthenticated local API access when manually running lanlink-core without --auth-token
    #[arg(long, default_value_t = false, hide = true)]
    pub allow_unauthenticated: bool,

    /// Optional path to the single-file LanLink.exe launcher (survives UAC elevation for self-update)
    #[arg(long)]
    pub launcher_exe: Option<PathBuf>,

    /// Run in headless detached mode (no parent GUI PID; writes runtime token file for GUI hot-attach)
    #[arg(long, default_value_t = false)]
    pub headless: bool,

    /// Automatically connect saved auto-start rooms once core server binds
    #[arg(long, default_value_t = false)]
    pub autostart: bool,

    /// Run as a native Windows Service managed by Windows Service Control Manager (SCM)
    #[arg(long, default_value_t = false)]
    pub service: bool,

    /// Internal elevated helper: wait for PID to exit, then start LanLinkService
    #[arg(long, hide = true)]
    pub helper_start_service: Option<u32>,

    /// Internal elevated helper: stop & delete LanLinkService after PID exits
    #[arg(long, hide = true)]
    pub helper_uninstall_service: Option<u32>,

    /// Elevated one-shot CLI: stop old LanLinkService, deploy THIS binary + sibling bin/ DLLs, and restart service
    #[arg(long, default_value_t = false, hide = true)]
    pub upgrade_service: bool,
}

pub fn default_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(appdata).join("LanLink");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".lanlink");
    }
    PathBuf::from(".lanlink-data")
}

async fn wait_for_external_ctrl_c() {
    // On Windows headless daemon launches (`windows_subsystem = "windows"`, `GetConsoleCP() == 0`),
    // `lanlink-core.exe` has no user console of its own — the only `CTRL_C_EVENT` it can ever receive
    // is an asynchronous echo from our own `AttachConsole`/`GenerateConsoleCtrlEvent` sent to
    // `easytier-core.exe`. Keep awaiting `tokio::signal::ctrl_c()` in an infinite loop so Tokio's
    // handler stays registered (preventing Windows' default terminate handler) without ever
    // shutting down `lanlink-core.exe` on a late echo.
    #[cfg(windows)]
    let started_with_console = unsafe { windows_sys::Win32::System::Console::GetConsoleCP() != 0 };
    #[cfg(not(windows))]
    let started_with_console = true;

    loop {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
        if started_with_console && !crate::easytier::is_sending_child_ctrl_c() {
            break;
        }
    }
}

/// Start the embedded local HTTP/WebSocket API server (shared between desktop CLI and Android JNI).
#[allow(clippy::too_many_arguments)]
pub async fn run_core_server(
    port: u16,
    data_dir: PathBuf,
    easytier_dir: Option<PathBuf>,
    parent_pid: Option<u32>,
    auth_token: Option<String>,
    launcher_exe: Option<PathBuf>,
    shutdown_notify: Arc<Notify>,
    ready_tx: Option<std::sync::mpsc::Sender<Result<Arc<AppState>, String>>>,
    enable_ctrl_c: bool,
) -> Result<(), String> {
    run_core_server_with_mode(
        port,
        data_dir,
        easytier_dir,
        parent_pid,
        auth_token,
        launcher_exe,
        "managed".to_string(),
        shutdown_notify,
        ready_tx,
        enable_ctrl_c,
    )
    .await
}

/// Extended server entry point supporting `"managed"`, `"headless"`, and `"service"` run modes.
#[allow(clippy::too_many_arguments)]
pub async fn run_core_server_with_mode(
    port: u16,
    data_dir: PathBuf,
    easytier_dir: Option<PathBuf>,
    parent_pid: Option<u32>,
    auth_token: Option<String>,
    launcher_exe: Option<PathBuf>,
    run_mode: String,
    shutdown_notify: Arc<Notify>,
    ready_tx: Option<std::sync::mpsc::Sender<Result<Arc<AppState>, String>>>,
    enable_ctrl_c: bool,
) -> Result<(), String> {
    if let Some(ppid) = parent_pid {
        spawn_parent_watchdog(ppid, shutdown_notify.clone());
    }

    let state = match AppState::new_with_mode(
        data_dir.clone(),
        easytier_dir,
        shutdown_notify.clone(),
        auth_token,
        parent_pid,
        launcher_exe,
        port,
        run_mode,
    ) {
        Ok(s) => s,
        Err(e) => {
            if let Some(tx) = ready_tx {
                let _ = tx.send(Err(e.clone()));
            }
            return Err(e);
        }
    };

    // Run initial non-blocking environment check, auto-sync GitHub relays.json + ping, & silent update check in background
    let init_state = state.clone();
    tokio::spawn(async move {
        init_state.refresh_diagnostics().await;
        if let Err(e) = init_state.sync_public_relays().await {
            tracing::warn!("initial relay sync skipped: {e}");
            init_state.ping_all_relays().await;
        }
        let _ = init_state.check_update().await;
    });

    let router = build_router(state.clone());
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    tracing::info!(
        "LanLink Core v{} listening on http://{addr} (data_dir={})",
        env!("CARGO_PKG_VERSION"),
        data_dir.display()
    );

    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            let msg = format!("Failed to bind {addr}: {e}");
            if let Some(tx) = ready_tx {
                let _ = tx.send(Err(msg.clone()));
            }
            return Err(msg);
        }
    };

    if let Some(tx) = ready_tx {
        let _ = tx.send(Ok(state.clone()));
    }

    let shutdown_state = state.clone();
    let res = axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            if enable_ctrl_c {
                tokio::select! {
                    _ = wait_for_external_ctrl_c() => {}
                    _ = shutdown_notify.notified() => {}
                }
            } else {
                shutdown_notify.notified().await;
            }
            tracing::info!("Shutting down LanLink Core and cleaning up EasyTier...");
            shutdown_state.mark_shutting_down();
            #[cfg(not(target_os = "android"))]
            let watchdog = tokio::spawn(async {
                tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                std::process::exit(0);
            });
            shutdown_state.stop_all_sessions().await;
            #[cfg(not(target_os = "android"))]
            watchdog.abort();
        })
        .await;

    res.map_err(|e| format!("Axum server exited with error: {e}"))
}

/// Synchronous CLI entrypoint used by `lanlink-core` binary so `--service` can invoke
/// Windows `StartServiceCtrlDispatcherW` directly on the main thread before Tokio boots.
pub fn run_cli_main_sync() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();

    let cli = Cli::parse();

    if let Some(pid) = cli.helper_start_service {
        if let Err(e) = win_service::run_helper_start_service(pid) {
            eprintln!("helper-start-service error: {e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(pid) = cli.helper_uninstall_service {
        if let Err(e) = win_service::run_helper_uninstall_service(pid) {
            eprintln!("helper-uninstall-service error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let data_dir = cli.data_dir.clone().unwrap_or_else(default_data_dir);

    if cli.upgrade_service {
        if let Err(e) = win_service::run_upgrade_service_cli(&data_dir, cli.easytier_dir.as_deref())
        {
            eprintln!("upgrade-service error: {e}");
            std::process::exit(1);
        }
        return;
    }

    if cli.service {
        if let Err(e) = win_service::run_windows_service_dispatcher(
            cli.port,
            data_dir,
            cli.easytier_dir,
        ) {
            eprintln!("Fatal service error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");
    rt.block_on(run_cli_async(cli, data_dir));
}

async fn run_cli_async(cli: Cli, data_dir: PathBuf) {
    let shutdown_notify = Arc::new(Notify::new());
    let run_mode = if cli.headless {
        "headless".to_string()
    } else {
        "managed".to_string()
    };

    let auth_token_from_file = cli.auth_token_file.as_ref().and_then(|path| {
        let raw = std::fs::read_to_string(path);
        let _ = std::fs::remove_file(path);
        match raw {
            Ok(s) => {
                let trimmed = s.trim().to_string();
                if trimmed.is_empty() {
                    tracing::warn!("--auth-token-file 内容为空，已忽略并删除临时令牌文件");
                    None
                } else {
                    Some(trimmed)
                }
            }
            Err(e) => {
                tracing::warn!("读取 --auth-token-file 失败: {e}");
                None
            }
        }
    });

    let cli_auth_token = cli
        .auth_token
        .filter(|t| !t.trim().is_empty())
        .or(auth_token_from_file)
        .or_else(|| {
            std::env::var("LANLINK_AUTH_TOKEN")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });

    let (auth_token, headless_tok_path) = if cli.headless {
        let tok_path = win_service::headless_token_path(&data_dir);
        let tok = cli_auth_token.unwrap_or_else(win_service::generate_runtime_token);
        let owner_sid = win_service::current_user_sid();
        if let Err(e) = win_service::write_runtime_token_file(&tok_path, &tok, owner_sid.as_deref())
        {
            eprintln!("Fatal: {e}");
            std::process::exit(1);
        }
        (Some(tok), Some(tok_path))
    } else if let Some(tok) = cli_auth_token {
        (Some(tok), None)
    } else if cli.allow_unauthenticated {
        (None, None)
    } else {
        let tok = win_service::generate_runtime_token();
        tracing::info!(
            "未提供 --auth-token，已自动生成随机运行时鉴权令牌以保护本机 API（如需关闭鉴权请显式传入 --allow-unauthenticated）"
        );
        (Some(tok), None)
    };

    let (ready_tx, ready_rx) =
        std::sync::mpsc::channel::<Result<Arc<AppState>, String>>();
    if cli.autostart {
        tokio::spawn(async move {
            if let Ok(Ok(Ok(state))) =
                tokio::task::spawn_blocking(move || ready_rx.recv()).await
            {
                let _ = state.run_autostart_rooms().await;
            }
        });
    } else {
        drop(ready_rx);
    }

    let res = run_core_server_with_mode(
        cli.port,
        data_dir,
        cli.easytier_dir,
        if cli.headless { None } else { cli.parent_pid },
        auth_token,
        cli.launcher_exe,
        run_mode,
        shutdown_notify,
        if cli.autostart { Some(ready_tx) } else { None },
        true,
    )
    .await;

    if let Some(tok_path) = headless_tok_path {
        let _ = std::fs::remove_file(tok_path);
    }

    if let Err(e) = res {
        eprintln!("Fatal: {e}");
        std::process::exit(1);
    }
}

pub async fn run_cli_main() {
    let cli = Cli::parse();
    let data_dir = cli.data_dir.clone().unwrap_or_else(default_data_dir);
    run_cli_async(cli, data_dir).await;
}
