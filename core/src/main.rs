#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adapters;
mod api;
mod config;
mod easytier;
mod lan_broadcast;
mod models;
mod network;
mod process_guard;
mod state;
mod updater;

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
struct Cli {
    /// Local HTTP/WebSocket API port (always bound to 127.0.0.1 for security)
    #[arg(long, default_value_t = 17890)]
    port: u16,

    /// Directory to store encrypted config and temporary runtime files
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// Optional directory containing easytier-core & easytier-cli binaries
    #[arg(long)]
    easytier_dir: Option<PathBuf>,

    /// Parent GUI process ID; daemon automatically cleans up and exits when parent closes
    #[arg(long)]
    parent_pid: Option<u32>,

    /// Optional per-session authentication token required on all API/WS requests (except /health)
    #[arg(long)]
    auth_token: Option<String>,

    /// Optional path to the single-file LanLink.exe launcher (survives UAC elevation for self-update)
    #[arg(long)]
    launcher_exe: Option<PathBuf>,
}

fn default_data_dir() -> PathBuf {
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

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let data_dir = cli.data_dir.unwrap_or_else(default_data_dir);
    let shutdown_notify = Arc::new(Notify::new());

    if let Some(ppid) = cli.parent_pid {
        spawn_parent_watchdog(ppid, shutdown_notify.clone());
    }

    let state = match AppState::new_with_options(
        data_dir.clone(),
        cli.easytier_dir,
        shutdown_notify.clone(),
        cli.auth_token,
        cli.parent_pid,
        cli.launcher_exe,
        cli.port,
    ) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Fatal: {e}");
            std::process::exit(1);
        }
    };

    // Run initial non-blocking environment check, public relay latency probe & silent update check in background
    let init_state = state.clone();
    tokio::spawn(async move {
        init_state.refresh_diagnostics().await;
        init_state.ping_all_relays().await;
        let _ = init_state.check_update().await;
    });

    let router = build_router(state.clone());
    let addr = SocketAddr::from(([127, 0, 0, 1], cli.port));
    tracing::info!(
        "LanLink Core v{} listening on http://{addr} (data_dir={})",
        env!("CARGO_PKG_VERSION"),
        data_dir.display()
    );

    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Failed to bind {addr}: {e}");
            std::process::exit(1);
        }
    };

    let shutdown_state = state.clone();
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = wait_for_external_ctrl_c() => {}
                _ = shutdown_notify.notified() => {}
            }
            tracing::info!("Shutting down LanLink Core and cleaning up EasyTier...");
            // Signal any in-flight start_session verification loop to abort immediately.
            shutdown_state.mark_shutting_down();
            // Spawn hard-exit watchdog BEFORE stop_session() so an in-flight operation
            // or a hung WebSocket can never wedge daemon exit (15s covers worst-case stop + cleanup).
            let watchdog = tokio::spawn(async {
                tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                std::process::exit(0);
            });
            shutdown_state.stop_session().await;
            watchdog.abort();
        })
        .await
        .expect("Axum server exited with error");
}
