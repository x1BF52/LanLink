mod adapters;
mod api;
mod config;
mod easytier;
mod lan_broadcast;
mod models;
mod network;
mod state;

use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;
use tracing_subscriber::EnvFilter;

use crate::api::build_router;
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

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let data_dir = cli.data_dir.unwrap_or_else(default_data_dir);

    let state = match AppState::new(data_dir.clone(), cli.easytier_dir) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Fatal: {e}");
            std::process::exit(1);
        }
    };

    // Run initial non-blocking environment check in background
    let init_state = state.clone();
    tokio::spawn(async move {
        init_state.refresh_diagnostics().await;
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
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("Shutting down LanLink Core and cleaning up EasyTier...");
            shutdown_state.stop_session().await;
        })
        .await
        .expect("Axum server exited with error");
}
