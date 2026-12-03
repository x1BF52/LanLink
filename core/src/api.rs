use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tower_http::cors::{Any, CorsLayer};

use crate::adapters::presets::builtin_game_presets;
use crate::config::decode_invite;
use crate::models::{
    AddPortForwardRequest, GenerateInviteRequest, ParseInviteRequest, RelayNodeInput,
    StartSessionRequest, UserSettings, WsEvent,
};
use crate::state::AppState;

#[derive(Serialize)]
struct ApiError {
    error: String,
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<ApiError>) {
    (status, Json(ApiError { error: msg.into() }))
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/snapshot", get(get_snapshot))
        .route("/api/v1/session/start", post(start_session))
        .route("/api/v1/session/stop", post(stop_session))
        .route("/api/v1/invite/generate", post(generate_invite))
        .route("/api/v1/invite/parse", post(parse_invite))
        .route("/api/v1/relays", post(add_relay))
        .route("/api/v1/relays/:id", delete(delete_relay))
        .route("/api/v1/relays/:id/ping", post(ping_relay))
        .route("/api/v1/games/presets", get(get_game_presets))
        .route("/api/v1/games/forwards", post(add_port_forward))
        .route("/api/v1/games/forwards/:id", delete(delete_port_forward))
        .route("/api/v1/games/broadcast/toggle", post(toggle_broadcast))
        .route("/api/v1/adapters/civ6/toggle", post(toggle_civ6))
        .route("/api/v1/adapters/civ6/probe", post(probe_civ6))
        .route("/api/v1/diagnostics/run", post(run_diagnostics_handler))
        .route("/api/v1/settings", put(update_settings))
        .route("/api/v1/ws", get(ws_handler))
        .layer(cors)
        .with_state(state)
}

async fn health() -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "ok",
        "service": "lanlink-core",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn get_snapshot(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.snapshot().await)
}

async fn start_session(
    State(state): State<Arc<AppState>>,
    Json(req): Json<StartSessionRequest>,
) -> impl IntoResponse {
    match state.start_session(req).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn stop_session(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    state.stop_session().await;
    Json(serde_json::json!({"ok": true}))
}

async fn generate_invite(
    State(state): State<Arc<AppState>>,
    Json(req): Json<GenerateInviteRequest>,
) -> impl IntoResponse {
    match state.generate_invite(req).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn parse_invite(Json(req): Json<ParseInviteRequest>) -> impl IntoResponse {
    match decode_invite(&req.invite_code) {
        Ok(payload) => (StatusCode::OK, Json(payload)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn add_relay(
    State(state): State<Arc<AppState>>,
    Json(input): Json<RelayNodeInput>,
) -> impl IntoResponse {
    match state.add_relay(input).await {
        Ok(node) => (StatusCode::OK, Json(node)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn delete_relay(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match state.remove_relay(&id).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn ping_relay(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match state.ping_relay(&id).await {
        Ok(node) => (StatusCode::OK, Json(node)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn get_game_presets() -> impl IntoResponse {
    Json(builtin_game_presets())
}

async fn add_port_forward(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AddPortForwardRequest>,
) -> impl IntoResponse {
    match state.add_port_forward(req).await {
        Ok(rule) => (StatusCode::OK, Json(rule)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn delete_port_forward(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match state.remove_port_forward(&id).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct ToggleBroadcastRequest {
    enable: bool,
    ports: Option<Vec<u16>>,
}

async fn toggle_broadcast(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ToggleBroadcastRequest>,
) -> impl IntoResponse {
    state.toggle_broadcast_relay(req.enable, req.ports).await;
    Json(serde_json::json!({"ok": true}))
}

#[derive(Deserialize)]
struct ToggleCiv6Request {
    enable: bool,
    target_host_ip: Option<String>,
}

async fn toggle_civ6(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ToggleCiv6Request>,
) -> impl IntoResponse {
    match state
        .toggle_civ6_addon(req.enable, req.target_host_ip)
        .await
    {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct ProbeCiv6Request {
    target_host_ip: Option<String>,
}

async fn probe_civ6(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ProbeCiv6Request>,
) -> impl IntoResponse {
    match state.probe_civ6(req.target_host_ip).await {
        Ok(msg) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "message": msg})),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn run_diagnostics_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let report = state.refresh_diagnostics().await;
    Json(report)
}

async fn update_settings(
    State(state): State<Arc<AppState>>,
    Json(settings): Json<UserSettings>,
) -> impl IntoResponse {
    match state.update_settings(settings).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(mut socket: WebSocket, state: Arc<AppState>) {
    // Push full initial snapshot immediately on connect
    let initial = WsEvent::Snapshot {
        data: Box::new(state.snapshot().await),
    };
    if let Ok(text) = serde_json::to_string(&initial) {
        if socket.send(Message::Text(text)).await.is_err() {
            return;
        }
    }

    let mut rx = state.ws_tx.subscribe();
    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(event) => {
                        if let Ok(text) = serde_json::to_string(&event) {
                            if socket.send(Message::Text(text)).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let snap = WsEvent::Snapshot {
                            data: Box::new(state.snapshot().await),
                        };
                        if let Ok(text) = serde_json::to_string(&snap) {
                            let _ = socket.send(Message::Text(text)).await;
                        }
                    }
                    Err(_) => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(p))) => {
                        let _ = socket.send(Message::Pong(p)).await;
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AddPortForwardRequest, PortProtocol};

    #[tokio::test]
    async fn test_app_state_relay_forward_and_civ6_lifecycle() {
        let dir = std::env::temp_dir().join(format!("lanlink_api_test_{}", uuid::Uuid::new_v4()));
        let state = AppState::new(dir.clone(), None).unwrap();

        // 1. Add and remove a relay node
        let relay = state
            .add_relay(RelayNodeInput {
                name: "My VPS".into(),
                uri: "vps.example.com".into(),
                notes: "Tokyo".into(),
            })
            .await
            .unwrap();
        assert_eq!(relay.uri, "tcp://vps.example.com:11010");
        assert_eq!(state.snapshot().await.relays.len(), 1);

        // 2. Add a generic game port forward (Minecraft)
        let rule = state
            .add_port_forward(AddPortForwardRequest {
                name: "Minecraft".into(),
                protocol: PortProtocol::Tcp,
                local_port: 25565,
                remote_port: 25565,
                preset_id: Some("minecraft_java".into()),
            })
            .await
            .unwrap();
        assert_eq!(rule.remote_port, 25565);
        assert_eq!(state.snapshot().await.port_forwards.len(), 1);

        // 3. Civ VI add-on is disabled by default and can be toggled cleanly
        assert!(!state.snapshot().await.civ6.enabled);
        state
            .toggle_civ6_addon(true, Some("10.144.144.1".into()))
            .await
            .unwrap();
        assert!(state.snapshot().await.civ6.enabled);
        state.toggle_civ6_addon(false, None).await.unwrap();
        assert!(!state.snapshot().await.civ6.enabled);

        // 4. Clean up
        state.remove_relay(&relay.id).await.unwrap();
        state.remove_port_forward(&rule.id).await.unwrap();
        assert!(state.snapshot().await.relays.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
