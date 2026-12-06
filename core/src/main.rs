#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

#[tokio::main]
async fn main() {
    lanlink_core::run_cli_main().await;
}
