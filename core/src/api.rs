use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tower_http::cors::{AllowOrigin, Any, CorsLayer};

use crate::config::decode_invite;
use crate::crypto::constant_time_eq;
use crate::models::{
    AddPortForwardRequest, ContinuousPingRequest, GenerateInviteRequest, InstallServiceRequest,
    NetworkMode, ParseInviteRequest, PortTestRequest, RelayNodeInput, RestartSessionRequest,
    RoomProfileInput, StartSessionRequest, ToggleAcceptRouteRequest, UpdateAutoStartRequest,
    UserSettings, WakeWolRequest, WolDevice, WsEvent,
};
use crate::network::test_remote_port;
use crate::state::AppState;

#[derive(Serialize)]
struct ApiError {
    error: String,
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<ApiError>) {
    (status, Json(ApiError { error: msg.into() }))
}

fn is_valid_local_port(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('0')
        && p.bytes().all(|b| b.is_ascii_digit())
        && p.parse::<u16>().is_ok()
}

/// Strictly validate whether a browser `Origin` header belongs to localhost/loopback.
/// Rejects prefix-bypass domains such as `http://localhost.evil.com` or `http://127.0.0.1.evil.com`.
pub fn is_allowed_local_origin(origin: &str) -> bool {
    let rest = if let Some(r) = origin.strip_prefix("http://") {
        r
    } else if let Some(r) = origin.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    if rest.is_empty() || rest.contains('/') || rest.contains('?') || rest.contains('#') {
        return false;
    }
    if let Some(after_bracket) = rest.strip_prefix('[') {
        let Some((host, port_part)) = after_bracket.split_once(']') else {
            return false;
        };
        if host != "::1" {
            return false;
        }
        if port_part.is_empty() {
            return true;
        }
        return port_part
            .strip_prefix(':')
            .is_some_and(is_valid_local_port);
    }
    let (host, port_opt) = match rest.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (rest, None),
    };
    if host != "localhost" && host != "127.0.0.1" {
        return false;
    }
    match port_opt {
        None => true,
        Some(p) => is_valid_local_port(p),
    }
}

/// Strict local `Host` header check (prevents browser DNS Rebinding attacks such as
/// `http://evil.com:17890` resolving to `127.0.0.1` and issuing same-origin requests without `Origin`).
fn is_allowed_local_host(host_header: &str) -> bool {
    let trimmed = host_header.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains('@')
        || trimmed.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return false;
    }
    is_allowed_local_origin(&format!("http://{trimmed}"))
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extract_query_token(query: Option<&str>) -> Option<String> {
    let q = query?;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "token" && !v.is_empty() {
                return Some(percent_decode(v));
            }
        }
    }
    None
}

/// Strictly parse an optional JSON request body:
/// empty/whitespace-only body yields `T::default()`, while malformed JSON returns HTTP 400
/// instead of silently falling back to defaults.
fn parse_optional_json<T: DeserializeOwned + Default>(body: &Bytes) -> Result<T, String> {
    if body.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(T::default());
    }
    serde_json::from_slice::<T>(body).map_err(|e| format!("请求体 JSON 格式错误: {e}"))
}

async fn local_security_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    // 0. Always enforce strict local Host whitelist when Host header is present (blocks DNS Rebinding!)
    {
        let headers = req.headers();
        if headers
            .get_all(axum::http::header::HOST)
            .iter()
            .nth(1)
            .is_some()
        {
            return err_resp(StatusCode::FORBIDDEN, "拒绝重复的 Host 请求头（疑似 DNS 重绑定）")
                .into_response();
        }
        if let Some(host_val) = headers.get(axum::http::header::HOST) {
            let allowed = host_val.to_str().is_ok_and(is_allowed_local_host);
            if !allowed {
                return err_resp(StatusCode::FORBIDDEN, "拒绝非法 Host 请求头（疑似 DNS 重绑定）")
                    .into_response();
            }
        }

        // 1. Always enforce strict Origin check when an Origin header is present (protects HTTP & WS!)
        if headers
            .get_all(axum::http::header::ORIGIN)
            .iter()
            .nth(1)
            .is_some()
        {
            return err_resp(StatusCode::FORBIDDEN, "拒绝重复的 Origin 请求头")
                .into_response();
        }
        if let Some(origin_val) = headers.get(axum::http::header::ORIGIN) {
            let allowed = origin_val
                .to_str()
                .is_ok_and(is_allowed_local_origin);
            if !allowed {
                return err_resp(StatusCode::FORBIDDEN, "拒绝来自非本机源的跨域请求").into_response();
            }
        }
    }

    // 2. Allow unauthenticated preflight & lightweight health probe (no secrets exposed)
    let path = req.uri().path();
    if req.method() == axum::http::Method::OPTIONS || path == "/api/v1/health" {
        return next.run(req).await;
    }

    // 3. Enforce per-session auth token when configured.
    //    Query-string `?token=` is accepted ONLY for WebSocket upgrade (`/api/v1/ws`) because
    //    browser/client WS handshakes may pass it in URL; all HTTP routes require `X-LanLink-Token`.
    if let Some(expected) = state.current_auth_token() {
        let header_token = req
            .headers()
            .get("x-lanlink-token")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let query_token = if path == "/api/v1/ws" {
            extract_query_token(req.uri().query())
        } else {
            None
        };
        let provided = header_token.or(query_token);
        let ok = provided.is_some_and(|p| constant_time_eq(p.as_bytes(), expected.as_bytes()));
        if !ok {
            return err_resp(StatusCode::UNAUTHORIZED, "缺少或无效的本地认证令牌").into_response();
        }
    }

    next.run(req).await
}

pub fn build_router(state: Arc<AppState>) -> Router {
    // Only allow strict localhost/loopback origins for browser requests (native Flutter sends no Origin).
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin: &HeaderValue, _| {
            origin.to_str().is_ok_and(is_allowed_local_origin)
        }))
        .allow_methods(Any)
        .allow_headers([
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderName::from_static("x-lanlink-token"),
        ]);

    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/shutdown", post(shutdown_daemon))
        .route("/api/v1/snapshot", get(get_snapshot))
        .route("/api/v1/logs/clear", post(clear_logs_handler))
        .route("/api/v1/rooms", post(create_room))
        .route("/api/v1/rooms/quick", post(create_quick_room))
        .route("/api/v1/rooms/start-active", post(start_active_room))
        .route("/api/v1/rooms/:id", put(update_room).delete(delete_room))
        .route("/api/v1/rooms/:id/wol-devices", put(update_room_wol_devices))
        .route("/api/v1/rooms/:id/select", post(select_room))
        .route(
            "/api/v1/rooms/:id/rotate-secret",
            post(rotate_room_secret),
        )
        .route("/api/v1/session/start", post(start_session))
        .route("/api/v1/session/restart", post(restart_session))
        .route("/api/v1/session/quick-host", post(start_quick_ephemeral_host))
        .route("/api/v1/session/save-current", post(save_current_session))
        .route("/api/v1/session/stop", post(stop_session))
        .route("/api/v1/session/focus", post(focus_session))
        .route("/api/v1/session/poke", post(poke_peer))
        .route("/api/v1/session/accept-route", post(toggle_accept_route_handler))
        .route("/api/v1/wol/wake", post(wake_wol_handler))
        .route("/api/v1/network/local-subnets", get(local_subnets_handler))
        .route("/api/v1/network/arp-neighbors", get(arp_neighbors_handler))
        .route("/api/v1/session/mode", post(switch_session_mode))
        .route("/api/v1/session/force-relay", post(set_session_force_relay_handler))
        .route("/api/v1/session/switch-to-client", post(switch_to_client))
        .route("/api/v1/invite/generate", post(generate_invite))
        .route("/api/v1/invite/parse", post(parse_invite))
        .route("/api/v1/relays", post(add_relay))
        .route("/api/v1/relays/ping-all", post(ping_all_relays))
        .route("/api/v1/relays/sync-public", post(sync_public_relays))
        .route("/api/v1/relays/:id", put(update_relay).delete(delete_relay))
        .route("/api/v1/relays/:id/ping", post(ping_relay))
        .route("/api/v1/relays/:id/toggle", post(toggle_relay))
        .route("/api/v1/games/presets", get(get_game_presets))
        .route("/api/v1/games/plugins-dir", get(get_plugins_dir))
        .route("/api/v1/games/presets/toggle", post(toggle_game_preset))
        .route("/api/v1/games/forwards", post(add_port_forward))
        .route("/api/v1/games/forwards/:id", delete(delete_port_forward))
        .route("/api/v1/games/broadcast/toggle", post(toggle_broadcast))
        .route("/api/v1/adapters/civ6/toggle", post(toggle_civ6))
        .route("/api/v1/adapters/civ6/probe", post(probe_civ6))
        .route("/api/v1/adapters/:id/toggle", post(toggle_generic_adapter))
        .route(
            "/api/v1/adapters/:id/action",
            post(run_generic_adapter_action),
        )
        .route("/api/v1/diagnostics/run", post(run_diagnostics_handler))
        .route(
            "/api/v1/diagnostics/fix-firewall",
            post(fix_firewall_handler),
        )
        .route("/api/v1/diagnostics/test-port", post(test_port_handler))
        .route("/api/v1/diagnostics/ping", post(continuous_ping_handler))
        .route("/api/v1/update/check", get(check_update_handler))
        .route("/api/v1/update/apply", post(apply_update_handler))
        .route("/api/v1/autostart", post(configure_autostart_handler))
        .route("/api/v1/autostart/run", post(run_autostart_handler))
        .route("/api/v1/service/install", post(install_service_handler))
        .route("/api/v1/service/uninstall", post(uninstall_service_handler))
        .route("/api/v1/backup/export", post(export_backup_handler))
        .route(
            "/api/v1/backup/import",
            post(import_backup_handler).layer(DefaultBodyLimit::max(512 * 1024)),
        )
        .route("/api/v1/settings", put(update_settings))
        .route("/api/v1/ws", get(ws_handler))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            local_security_middleware,
        ))
        .layer(cors)
        .with_state(state)
}

#[derive(Deserialize, Default)]
struct HealthQuery {
    challenge: Option<String>,
}

pub fn compute_core_identity_proof(token: &str, boot_nonce: &str, challenge: &str) -> String {
    let msg = format!("LanLink-Core-Identity-v1\n{boot_nonce}\n{challenge}");
    hex::encode(crate::crypto::hmac_sha256(token.as_bytes(), msg.as_bytes()))
}

async fn health(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HealthQuery>,
) -> impl IntoResponse {
    let current_token = state.current_auth_token();
    let auth_required = current_token.is_some();
    // On Android loopback is shared across apps; omit process metadata from the unauthenticated health probe.
    #[cfg(target_os = "android")]
    {
        let _ = query;
        Json(serde_json::json!({
            "status": "ok",
            "service": "lanlink-core",
            "version": env!("CARGO_PKG_VERSION"),
            "is_elevated_admin": false,
            "auth_required": auth_required,
        }))
    }
    #[cfg(not(target_os = "android"))]
    {
        let auth_proof = match (current_token.as_deref(), query.challenge.as_deref()) {
            (Some(tok), Some(ch))
                if (16..=64).contains(&ch.len())
                    && ch.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                Some(compute_core_identity_proof(tok, &state.boot_nonce, ch))
            }
            _ => None,
        };
        let mut body = serde_json::json!({
            "status": "ok",
            "service": "lanlink-core",
            "version": env!("CARGO_PKG_VERSION"),
            "is_elevated_admin": crate::network::is_elevated_admin(),
            "boot_nonce": state.boot_nonce,
            "pid": std::process::id(),
            "parent_pid": state.parent_pid,
            "auth_required": auth_required,
            "run_mode": state.run_mode,
        });
        if let Some(proof) = auth_proof {
            if let Some(obj) = body.as_object_mut() {
                obj.insert("auth_proof".to_string(), serde_json::Value::String(proof));
            }
        }
        Json(body)
    }
}

async fn shutdown_daemon(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    // Graceful shutdown hook in main.rs performs the single clean stop_session().
    state.request_shutdown();
    Json(serde_json::json!({"ok": true}))
}

async fn get_snapshot(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.snapshot().await)
}

async fn clear_logs_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    state.clear_logs().await;
    Json(serde_json::json!({"ok": true}))
}

async fn create_room(
    State(state): State<Arc<AppState>>,
    Json(input): Json<RoomProfileInput>,
) -> impl IntoResponse {
    match state.upsert_room(None, input).await {
        Ok(room) => (StatusCode::OK, Json(room)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct QuickRoomRequest {
    label: Option<String>,
    mode: Option<NetworkMode>,
}

async fn create_quick_room(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> impl IntoResponse {
    let req = match parse_optional_json::<QuickRoomRequest>(&body) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    };
    match state.create_random_room(req.label, req.mode).await {
        Ok(room) => (StatusCode::OK, Json(room)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn update_room(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(input): Json<RoomProfileInput>,
) -> impl IntoResponse {
    match state.upsert_room(Some(id), input).await {
        Ok(room) => (StatusCode::OK, Json(room)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct UpdateRoomWolDevicesRequest {
    wol_devices: Vec<WolDevice>,
}

async fn update_room_wol_devices(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<UpdateRoomWolDevicesRequest>,
) -> impl IntoResponse {
    match state.update_room_wol_devices(&id, req.wol_devices).await {
        Ok(room) => (StatusCode::OK, Json(room)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn delete_room(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match state.delete_room(&id).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn select_room(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match state.select_room(&id).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn rotate_room_secret(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let res = tokio::spawn(async move { state.rotate_room_secret(&id).await })
        .await
        .unwrap_or_else(|_| Err("重置房间密钥任务意外中断".to_string()));
    match res {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct StartActiveRoomRequest {
    room_id: Option<String>,
    #[serde(default)]
    concurrent: bool,
}

async fn start_active_room(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> impl IntoResponse {
    let req = match parse_optional_json::<StartActiveRoomRequest>(&body) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    };
    let room_id = req.room_id;
    let concurrent = req.concurrent;
    // Run inside a detached task so an HTTP client disconnect can never cancel EasyTier start/cleanup mid-await.
    let res = tokio::spawn(async move {
        state
            .start_active_room(room_id.as_deref(), concurrent)
            .await
    })
    .await
    .unwrap_or_else(|e| Err(format!("启动任务异常: {e}")));
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn start_session(
    State(state): State<Arc<AppState>>,
    Json(req): Json<StartSessionRequest>,
) -> impl IntoResponse {
    let res = tokio::spawn(async move { state.start_session(req).await })
        .await
        .unwrap_or_else(|e| Err(format!("启动任务异常: {e}")));
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct QuickHostSessionRequest {
    mode: Option<NetworkMode>,
    #[serde(default)]
    concurrent: bool,
}

async fn start_quick_ephemeral_host(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> impl IntoResponse {
    let req = match parse_optional_json::<QuickHostSessionRequest>(&body) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    };
    let mode = req.mode;
    let concurrent = req.concurrent;
    let res = tokio::spawn(async move { state.start_quick_ephemeral_host(mode, concurrent).await })
        .await
        .unwrap_or_else(|e| Err(format!("启动任务异常: {e}")));
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct SaveCurrentSessionRequest {
    label: Option<String>,
    session_id: Option<String>,
}

async fn save_current_session(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> impl IntoResponse {
    let req = match parse_optional_json::<SaveCurrentSessionRequest>(&body) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    };
    match state
        .save_current_session_as_room(req.label, req.session_id.as_deref())
        .await
    {
        Ok(room) => (StatusCode::OK, Json(room)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct StopSessionRequest {
    session_id: Option<String>,
    #[serde(default)]
    all: bool,
    #[serde(default)]
    expected_generation: Option<u64>,
}

async fn stop_session(State(state): State<Arc<AppState>>, body: Bytes) -> impl IntoResponse {
    let req = match parse_optional_json::<StopSessionRequest>(&body) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    };
    let session_id = req.session_id;
    let all = req.all;
    let expected_generation = req.expected_generation;
    // Shield stop_session() from HTTP client cancellation so Wintun & firewall cleanup always completes.
    let _ = tokio::spawn(async move {
        state
            .stop_session_by_id_if_gen(session_id.as_deref(), all, expected_generation)
            .await;
    })
    .await;
    (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response()
}

#[derive(Deserialize)]
struct FocusSessionRequest {
    session_id: String,
}

async fn focus_session(
    State(state): State<Arc<AppState>>,
    Json(req): Json<FocusSessionRequest>,
) -> impl IntoResponse {
    match state.focus_session(&req.session_id).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn poke_peer(
    State(state): State<Arc<AppState>>,
    Json(req): Json<crate::models::PokePeerRequest>,
) -> impl IntoResponse {
    match state.poke_peer(req).await {
        Ok(target_name) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "target": target_name})),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn set_session_force_relay_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<crate::models::ForceRelayRequest>,
) -> impl IntoResponse {
    let force_relay = req.force_relay;
    let session_id = req.session_id;
    let res = tokio::spawn(async move {
        state
            .set_session_force_relay(force_relay, session_id.as_deref(), None)
            .await
    })
    .await
    .unwrap_or_else(|e| Err(format!("切换稳定中继任务异常: {e}")));
    match res {
        Ok(()) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "force_relay": req.force_relay})),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn restart_session(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RestartSessionRequest>,
) -> impl IntoResponse {
    let sid = req.session_id;
    let expected_gen = req.expected_generation;
    let res = tokio::spawn(async move { state.restart_session(&sid, expected_gen).await })
        .await
        .unwrap_or_else(|e| Err(format!("重连会话任务异常: {e}")));
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn wake_wol_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<WakeWolRequest>,
) -> impl IntoResponse {
    match state.wake_wol_device(req).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn local_subnets_handler() -> impl IntoResponse {
    let cidrs = tokio::task::spawn_blocking(crate::network::detect_physical_private_lan_cidrs)
        .await
        .unwrap_or_default();
    Json(serde_json::json!({ "subnets": cidrs }))
}

async fn arp_neighbors_handler() -> impl IntoResponse {
    let neighbors = tokio::task::spawn_blocking(crate::network::detect_arp_neighbors)
        .await
        .unwrap_or_default();
    Json(serde_json::json!({ "neighbors": neighbors }))
}

async fn toggle_accept_route_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ToggleAcceptRouteRequest>,
) -> impl IntoResponse {
    let res = tokio::spawn(async move { state.toggle_accept_route(req).await })
        .await
        .unwrap_or_else(|e| Err(format!("切换远端网段任务异常: {e}")));
    match res {
        Ok(routes) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "accept_routes": routes })),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn continuous_ping_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ContinuousPingRequest>,
) -> impl IntoResponse {
    let report = state.ping_target(req).await;
    Json(report)
}

async fn export_backup_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<crate::backup::ExportBackupRequest>,
) -> impl IntoResponse {
    match state.export_encrypted_backup(req.passphrase).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn import_backup_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<crate::backup::ImportBackupRequest>,
) -> impl IntoResponse {
    match state.import_encrypted_backup(req).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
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

async fn update_relay(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(input): Json<RelayNodeInput>,
) -> impl IntoResponse {
    match state.update_relay(&id, input).await {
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

async fn ping_all_relays(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let list = state.ping_all_relays().await;
    Json(list)
}

async fn sync_public_relays(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.sync_public_relays().await {
        Ok(list) => (StatusCode::OK, Json(list)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn get_game_presets(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let presets = tokio::task::spawn_blocking(move || state.all_game_presets())
        .await
        .unwrap_or_default();
    Json(presets)
}

async fn get_plugins_dir(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let dir = state.ensure_plugins_dir();
    Json(serde_json::json!({ "path": dir.display().to_string() }))
}

async fn switch_to_client(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> impl IntoResponse {
    let req = match parse_optional_json::<StopSessionRequest>(&body) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    };
    let session_id = req.session_id;
    let res = tokio::spawn(async move {
        state
            .switch_active_role_to_client(session_id.as_deref())
            .await
    })
    .await
    .unwrap_or_else(|e| Err(format!("切换角色任务异常: {e}")));
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn add_port_forward(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AddPortForwardRequest>,
) -> impl IntoResponse {
    let res = tokio::spawn(async move { state.add_port_forward(req).await })
        .await
        .unwrap_or_else(|e| Err(format!("添加端口转发任务异常: {e}")));
    match res {
        Ok(rule) => (StatusCode::OK, Json(rule)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct SwitchModeRequest {
    mode: NetworkMode,
    session_id: Option<String>,
}

async fn switch_session_mode(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SwitchModeRequest>,
) -> impl IntoResponse {
    let mode = req.mode;
    let session_id = req.session_id;
    let res = tokio::spawn(async move {
        state
            .switch_network_mode(mode, session_id.as_deref())
            .await
    })
    .await
    .unwrap_or_else(|e| Err(format!("切换模式任务异常: {e}")));
    match res {
        Ok(restarted) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "restarted": restarted})),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct TogglePresetRequest {
    preset_id: String,
    enable: bool,
    #[serde(default)]
    room_id: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
}

async fn toggle_game_preset(
    State(state): State<Arc<AppState>>,
    Json(req): Json<TogglePresetRequest>,
) -> impl IntoResponse {
    let res = tokio::spawn(async move {
        state
            .toggle_game_preset_for_target(
                &req.preset_id,
                req.enable,
                req.room_id.as_deref(),
                req.session_id.as_deref(),
            )
            .await
    })
    .await
    .unwrap_or_else(|e| Err(format!("切换游戏预设任务异常: {e}")));
    match res {
        Ok(changed) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "changed": changed})),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct ToggleRelayRequest {
    enabled: bool,
}

async fn toggle_relay(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<ToggleRelayRequest>,
) -> impl IntoResponse {
    match state.toggle_relay_enabled(&id, req.enabled).await {
        Ok(node) => (StatusCode::OK, Json(node)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn delete_port_forward(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let res = tokio::spawn(async move { state.remove_port_forward(&id).await })
        .await
        .unwrap_or_else(|e| Err(format!("删除端口转发任务异常: {e}")));
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct ToggleBroadcastRequest {
    enable: bool,
    ports: Option<Vec<u16>>,
    session_id: Option<String>,
}

async fn toggle_broadcast(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ToggleBroadcastRequest>,
) -> impl IntoResponse {
    // Detach from HTTP request cancellation so persistence + relay owner transitions finish atomically.
    let res = tokio::spawn(async move {
        state
            .toggle_broadcast_relay(req.enable, req.ports, req.session_id.as_deref())
            .await
    })
    .await
    .unwrap_or_else(|e| Err(format!("切换广播转发任务异常: {e}")));
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct ToggleCiv6Request {
    enable: bool,
    target_host_ip: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
}

async fn toggle_civ6(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ToggleCiv6Request>,
) -> impl IntoResponse {
    let res = tokio::spawn(async move {
        state
            .toggle_civ6_addon(req.enable, req.target_host_ip, req.session_id.as_deref())
            .await
    })
    .await
    .unwrap_or_else(|e| Err(format!("切换 Civ6 适配器任务异常: {e}")));
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct ProbeCiv6Request {
    target_host_ip: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
}

async fn probe_civ6(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ProbeCiv6Request>,
) -> impl IntoResponse {
    match state
        .probe_civ6(req.target_host_ip, req.session_id.as_deref())
        .await
    {
        Ok(msg) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "message": msg})),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn toggle_generic_adapter(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<ToggleCiv6Request>,
) -> impl IntoResponse {
    let res = tokio::spawn(async move {
        state
            .toggle_adapter(&id, req.enable, req.target_host_ip, req.session_id.as_deref())
            .await
    })
    .await
    .unwrap_or_else(|e| Err(format!("切换适配器任务异常: {e}")));
    match res {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct AdapterActionRequest {
    action: String,
    target_host_ip: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
}

async fn run_generic_adapter_action(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<AdapterActionRequest>,
) -> impl IntoResponse {
    match state
        .run_adapter_action(&id, &req.action, req.target_host_ip, req.session_id.as_deref())
        .await
    {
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

async fn fix_firewall_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.fix_firewall().await {
        Ok(msg) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "message": msg})),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn test_port_handler(Json(req): Json<PortTestRequest>) -> impl IntoResponse {
    let resp = test_remote_port(&req.target_ip, req.port, req.protocol).await;
    Json(resp)
}

async fn check_update_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.check_update().await {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e).into_response(),
    }
}

async fn apply_update_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    // Run the entire update + lock + post-update shutdown scheduling inside an independent
    // spawned task so an HTTP client disconnect can NEVER prematurely release `update_op_lock`
    // or drop the restart shutdown trigger while `spawn_blocking` is still writing/committing.
    let st = state.clone();
    let handle = tokio::spawn(async move {
        let res = st.apply_update().await;
        if let Ok(ref ok_res) = res {
            if ok_res.will_restart {
                let st_shut = st.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                    st_shut.request_shutdown();
                });
            }
        }
        res
    });
    match handle.await {
        Ok(Ok(res)) => (StatusCode::OK, Json(res)).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_GATEWAY, e).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("更新任务异常: {e}")).into_response(),
    }
}

async fn configure_autostart_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<UpdateAutoStartRequest>,
) -> impl IntoResponse {
    // Detach from HTTP cancellation so OS autostart mutation and config.json stay consistent.
    let res = tokio::spawn(async move { state.configure_autostart(req).await })
        .await
        .unwrap_or_else(|e| Err(format!("配置开机自启任务异常: {e}")));
    match res {
        Ok(status) => (StatusCode::OK, Json(status)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn run_autostart_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.run_autostart_rooms().await {
        Ok(started) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "scheduled_rooms": started})),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn install_service_handler(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> impl IntoResponse {
    let req = match parse_optional_json::<InstallServiceRequest>(&body) {
        Ok(r) => r,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    };
    // Detach from HTTP cancellation AND schedule handoff shutdown inside the spawned task so
    // an HTTP client timeout never leaves the old managed core squatting on port 17890!
    let res = tokio::spawn(async move {
        let out = state.install_windows_service(req).await;
        if let Ok((true, _)) = &out {
            let st = state.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                st.request_shutdown();
            });
        }
        out
    })
    .await
    .unwrap_or_else(|e| Err(format!("安装后台服务任务异常: {e}")));
    match res {
        Ok((needs_handoff, message)) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "needs_handoff": needs_handoff,
                "message": message,
            })),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn uninstall_service_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let res = tokio::spawn(async move {
        let out = state.uninstall_windows_service().await;
        if let Ok((true, _)) = &out {
            let st = state.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                st.request_shutdown();
            });
        }
        out
    })
    .await
    .unwrap_or_else(|e| Err(format!("卸载后台服务任务异常: {e}")));
    match res {
        Ok((needs_handoff, message)) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "needs_handoff": needs_handoff,
                "message": message,
            })),
        )
            .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e).into_response(),
    }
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

const MAX_WS_CONNECTIONS: usize = 16;

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> impl IntoResponse {
    use std::sync::atomic::Ordering;
    let prev = state.ws_connections.fetch_add(1, Ordering::AcqRel);
    if prev >= MAX_WS_CONNECTIONS {
        state.ws_connections.fetch_sub(1, Ordering::AcqRel);
        return err_resp(StatusCode::TOO_MANY_REQUESTS, "本地 WebSocket 连接数已达上限")
            .into_response();
    }
    // Construct the guard BEFORE upgrade so even if the handshake fails and the
    // on_upgrade callback future is dropped without running, Drop decrements the counter.
    let guard = WsConnGuard(Arc::clone(&state));
    ws.max_message_size(64 * 1024)
        .max_frame_size(64 * 1024)
        .on_upgrade(move |socket| handle_ws(socket, state, guard))
        .into_response()
}

struct WsConnGuard(Arc<AppState>);
impl Drop for WsConnGuard {
    fn drop(&mut self) {
        self.0
            .ws_connections
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

async fn handle_ws(mut socket: WebSocket, state: Arc<AppState>, _conn_guard: WsConnGuard) {
    let send_timeout = std::time::Duration::from_secs(10);
    // Subscribe BEFORE snapshotting so no state broadcast between initial frame and loop is lost
    let mut rx = state.ws_tx.subscribe();
    let initial = WsEvent::Snapshot {
        data: Box::new(state.snapshot().await),
    };
    if let Ok(text) = serde_json::to_string(&initial) {
        if tokio::time::timeout(send_timeout, socket.send(Message::Text(text)))
            .await
            .map_or(true, |r| r.is_err())
        {
            return;
        }
    }

    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(event) => {
                        if let Ok(text) = serde_json::to_string(&event) {
                            if tokio::time::timeout(send_timeout, socket.send(Message::Text(text)))
                                .await
                                .map_or(true, |r| r.is_err())
                            {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Drain queued backlog before taking a fresh snapshot so older events are not replayed
                        while rx.try_recv().is_ok() {}
                        let snap = WsEvent::Snapshot {
                            data: Box::new(state.snapshot().await),
                        };
                        if let Ok(text) = serde_json::to_string(&snap) {
                            if tokio::time::timeout(send_timeout, socket.send(Message::Text(text)))
                                .await
                                .map_or(true, |r| r.is_err())
                            {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(p))) => {
                        if tokio::time::timeout(send_timeout, socket.send(Message::Pong(p)))
                            .await
                            .map_or(true, |r| r.is_err())
                        {
                            break;
                        }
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
    use tokio::sync::Notify;

    #[tokio::test]
    async fn test_app_state_rooms_relays_forwards_and_civ6_lifecycle() {
        let dir = std::env::temp_dir().join(format!("lanlink_api_test_{}", uuid::Uuid::new_v4()));
        let state = AppState::new(dir.clone(), None, Arc::new(Notify::new())).unwrap();

        // 0. Built-in public relays & starter room pre-seeded
        let init_snap = state.snapshot().await;
        assert!(init_snap.relays.len() >= 4);
        assert_eq!(init_snap.rooms.len(), 1);
        assert!(init_snap.active_room_id.is_some());

        // 1. Quick random room creation
        let quick = state
            .create_random_room(Some("周五开黑".into()), Some(NetworkMode::NoTun))
            .await
            .unwrap();
        assert_eq!(quick.label, "周五开黑");
        assert_eq!(state.snapshot().await.rooms.len(), 2);

        // 2. Add, toggle, and remove a custom relay node
        let relay = state
            .add_relay(RelayNodeInput {
                name: "My Node".into(),
                uri: "node.example.com".into(),
                notes: "Tokyo".into(),
            })
            .await
            .unwrap();
        assert_eq!(relay.uri, "tcp://node.example.com:11010");
        assert!(!relay.is_public);
        assert!(relay.enabled);
        let toggled = state.toggle_relay_enabled(&relay.id, false).await.unwrap();
        assert!(!toggled.enabled);

        // 3. Add a generic game port forward (Minecraft) — scoped to active room
        let rule = state
            .add_port_forward(AddPortForwardRequest {
                name: "Minecraft".into(),
                protocol: PortProtocol::Tcp,
                local_port: 25565,
                remote_port: 25565,
                preset_id: Some("minecraft_java".into()),
                room_id: None,
                remote_ip: None,
            })
            .await
            .unwrap();
        assert_eq!(rule.remote_port, 25565);
        assert_eq!(rule.room_id.as_deref(), Some(quick.id.as_str()));

        // 3b. Verify strict per-room port-forward & preset isolation across rooms
        let room_b = state
            .create_random_room(Some("Room B".into()), None)
            .await
            .unwrap();
        // Switching to Room B must NOT inherit Room A's Minecraft rule
        assert!(state.snapshot().await.port_forwards.is_empty());
        // Room B can independently bind the same local port 25565 without conflicting with Room A
        let rule_b = state
            .add_port_forward(AddPortForwardRequest {
                name: "Room B Custom".into(),
                protocol: PortProtocol::Tcp,
                local_port: 25565,
                remote_port: 25565,
                preset_id: None,
                room_id: None,
                remote_ip: Some("10.144.144.10".into()),
            })
            .await
            .unwrap();
        assert_eq!(rule_b.room_id.as_deref(), Some(room_b.id.as_str()));
        assert_eq!(state.snapshot().await.port_forwards.len(), 1);
        // Deleting Room B cleans up Room B's rules and leaves Room A's rule intact
        state.select_room(&quick.id).await.unwrap();
        assert_eq!(state.snapshot().await.port_forwards.len(), 1);
        assert_eq!(state.snapshot().await.port_forwards[0].id, rule.id);
        state.delete_room(&room_b.id).await.unwrap();
        assert!(!state
            .persisted
            .read()
            .await
            .port_forwards
            .iter()
            .any(|r| r.id == rule_b.id));

        // 4. Toggle game preset atomically & verify invite packs active presets + broadcast relay
        assert!(state.toggle_game_preset("terraria", true).await.unwrap());
        let inv = state
            .generate_invite(GenerateInviteRequest {
                include_secret: true,
                include_relays: true,
                room_id: None,
            })
            .await
            .unwrap();
        assert!(inv.payload.game_presets.contains(&"terraria".to_string()));
        assert!(state.toggle_game_preset("terraria", false).await.unwrap());
        assert!(!state
            .snapshot()
            .await
            .port_forwards
            .iter()
            .any(|r| r.preset_id.as_deref() == Some("terraria")));

        // 5. Switch network mode persists to active room
        let restarted = state.switch_network_mode(NetworkMode::Tun, None).await.unwrap();
        assert!(!restarted);
        assert_eq!(
            state.snapshot().await.settings.preferred_mode,
            NetworkMode::Tun
        );

        // 6. Civ VI add-on is per-room, disabled by default, persists on active room only (no global idle bind)
        assert!(!state.snapshot().await.civ6.enabled);
        let active_room_id_for_civ6 = state.snapshot().await.active_room_id.clone().unwrap();
        state
            .toggle_civ6_addon(true, Some("10.144.144.1".into()), None)
            .await
            .unwrap();
        {
            let snap = state.snapshot().await;
            assert!(!snap.civ6.enabled, "idle room toggle should not start global Civ6 bridge");
            let active_room = snap
                .rooms
                .iter()
                .find(|r| r.id == active_room_id_for_civ6)
                .unwrap();
            assert!(active_room.civ6_addon);
            assert!(snap
                .rooms
                .iter()
                .filter(|r| r.id != active_room_id_for_civ6)
                .all(|r| !r.civ6_addon));
        }
        state.toggle_civ6_addon(false, None, None).await.unwrap();
        assert!(
            !state
                .snapshot()
                .await
                .rooms
                .iter()
                .find(|r| r.id == active_room_id_for_civ6)
                .unwrap()
                .civ6_addon
        );

        // 7. Editing a non-active room must NOT hijack active_room_id
        let active_before = state.snapshot().await.active_room_id.clone();
        let other_id = state
            .snapshot()
            .await
            .rooms
            .iter()
            .find(|r| Some(r.id.as_str()) != active_before.as_deref())
            .unwrap()
            .id
            .clone();
        state
            .upsert_room(
                Some(other_id.clone()),
                RoomProfileInput {
                    label: "后台编辑测试".into(),
                    role: crate::models::RoomRole::Host,
                    mode: NetworkMode::Tun,
                    room_name: "bg-room".into(),
                    room_secret: "bg-pass".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: true,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: None,
                    local_virtual_ip: None,
                    proxy_networks: Vec::new(),
                    accept_routes: Vec::new(),
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .unwrap();
        assert_eq!(state.snapshot().await.active_room_id, active_before);

        // 8. Broadcast relay defaults to OFF per room and refuses to enable in No-TUN mode
        assert!(!state.snapshot().await.settings.broadcast_relay_enabled);
        assert!(!state.snapshot().await.broadcast_relay.enabled);
        state
            .switch_network_mode(NetworkMode::NoTun, None)
            .await
            .unwrap();
        assert!(state.toggle_broadcast_relay(true, None, None).await.is_err());

        // 8b. Remote desktop / streaming presets are registered
        let all_presets = state.all_game_presets();
        assert!(all_presets.iter().any(|p| p.id == "windows_rdp"));
        assert!(all_presets.iter().any(|p| p.id == "sunshine_moonlight"));
        assert!(all_presets.iter().any(|p| p.id == "ssh_remote"));
        assert!(all_presets.iter().any(|p| p.id == "smb_share"));

        // 8c. Per-room pinned static local_virtual_ip validation
        assert!(state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "Bad Public IP".into(),
                    role: crate::models::RoomRole::Client,
                    mode: NetworkMode::Tun,
                    room_name: "vip-test".into(),
                    room_secret: "vip-secret".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: true,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: Some("10.144.144.1".into()),
                    local_virtual_ip: Some("8.8.8.8".into()),
                    proxy_networks: Vec::new(),
                    accept_routes: Vec::new(),
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .is_err());
        assert!(state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "Wrong Subnet".into(),
                    role: crate::models::RoomRole::Client,
                    mode: NetworkMode::Tun,
                    room_name: "vip-test".into(),
                    room_secret: "vip-secret".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: true,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: Some("10.144.144.1".into()),
                    local_virtual_ip: Some("10.144.145.10".into()),
                    proxy_networks: Vec::new(),
                    accept_routes: Vec::new(),
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .is_err());
        let pinned = state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "Home RDP".into(),
                    role: crate::models::RoomRole::Client,
                    mode: NetworkMode::Tun,
                    room_name: "vip-test".into(),
                    room_secret: "vip-secret".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: true,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: Some("10.144.144.1".into()),
                    local_virtual_ip: Some("10.144.144.10".into()),
                    proxy_networks: vec![
                        crate::models::ProxyNetworkRule {
                            cidr: "192.168.1.9/24".into(),
                            mapped_cidr: Some("10.200.1.77/24".into()),
                        },
                        crate::models::ProxyNetworkRule {
                            cidr: "192.168.2.50".into(),
                            mapped_cidr: Some("10.200.2.50/32".into()),
                        },
                    ],
                    accept_routes: vec!["10.200.2.5/24".into(), "10.200.3.10".into()],
                    allow_wol_relay: true,
                    wol_whitelist_only: true,
                    wol_devices: vec![crate::models::WolDevice {
                        id: String::new(),
                        name: "书房主机".into(),
                        mac: "aa-bb-cc-dd-ee-ff".into(),
                        relay_ip: Some("10.144.144.1".into()),
                    }],
                },
            )
            .await
            .unwrap();
        assert_eq!(pinned.local_virtual_ip.as_deref(), Some("10.144.144.10"));
        assert_eq!(pinned.proxy_networks[0].cidr, "192.168.1.0/24");
        assert_eq!(
            pinned.proxy_networks[0].mapped_cidr.as_deref(),
            Some("10.200.1.0/24")
        );
        assert_eq!(pinned.proxy_networks[1].cidr, "192.168.2.50/32");
        assert_eq!(
            pinned.proxy_networks[1].mapped_cidr.as_deref(),
            Some("10.200.2.50/32")
        );
        assert_eq!(
            pinned.accept_routes,
            vec!["10.200.2.0/24", "10.200.3.10/32"]
        );
        assert!(pinned.allow_wol_relay);
        assert!(pinned.wol_whitelist_only);
        assert_eq!(pinned.wol_devices[0].mac, "AA:BB:CC:DD:EE:FF");
        // Reject unsafe 0.0.0.0/0 accept_routes and mismatched mapped_cidr prefix
        assert!(state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "Bad Route".into(),
                    role: crate::models::RoomRole::Client,
                    mode: NetworkMode::Tun,
                    room_name: "vip-test2".into(),
                    room_secret: "vip-secret".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: true,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: Some("10.144.144.1".into()),
                    local_virtual_ip: None,
                    proxy_networks: Vec::new(),
                    accept_routes: vec!["0.0.0.0/0".into()],
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .is_err());
        assert!(state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "Bad Map Prefix".into(),
                    role: crate::models::RoomRole::Host,
                    mode: NetworkMode::Tun,
                    room_name: "vip-test3".into(),
                    room_secret: "vip-secret".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: true,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: Some("10.144.144.1".into()),
                    local_virtual_ip: None,
                    proxy_networks: vec![crate::models::ProxyNetworkRule {
                        cidr: "192.168.1.0/24".into(),
                        mapped_cidr: Some("10.200.0.0/16".into()),
                    }],
                    accept_routes: Vec::new(),
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .is_err());
        state.delete_room(&pinned.id).await.unwrap();

        // 9. Clean up
        state.remove_relay(&relay.id).await.unwrap();
        state.remove_port_forward(&rule.id).await.unwrap();
        state.delete_room(&quick.id).await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_rotate_room_secret_updates_secret_and_invite() {
        let dir = std::env::temp_dir().join(format!("lanlink_rotate_test_{}", uuid::Uuid::new_v4()));
        let state = AppState::new(dir.clone(), None, Arc::new(Notify::new())).unwrap();
        let room = state
            .create_random_room(Some("重置密钥测试".into()), None)
            .await
            .unwrap();

        let old_inv = state
            .generate_invite(GenerateInviteRequest {
                include_secret: true,
                include_relays: true,
                room_id: Some(room.id.clone()),
            })
            .await
            .unwrap();
        let old_secret = decode_invite(&old_inv.invite_code)
            .unwrap()
            .room_secret
            .expect("旧邀请码应包含密码");

        let rotated = state.rotate_room_secret(&room.id).await.unwrap();
        assert!(!rotated.reloaded);
        let new_secret = decode_invite(&rotated.invite_code)
            .unwrap()
            .room_secret
            .expect("新邀请码应包含密码");
        assert!(!new_secret.is_empty());
        assert_ne!(new_secret, old_secret);

        assert!(state.rotate_room_secret("unknown-room-id").await.is_err());

        let latest_inv = state
            .generate_invite(GenerateInviteRequest {
                include_secret: true,
                include_relays: true,
                room_id: Some(room.id.clone()),
            })
            .await
            .unwrap();
        let latest_secret = decode_invite(&latest_inv.invite_code)
            .unwrap()
            .room_secret
            .expect("重新生成的邀请码应包含密码");
        assert_eq!(latest_secret, new_secret);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_strict_local_origin_validation() {
        assert!(is_allowed_local_origin("http://localhost"));
        assert!(is_allowed_local_origin("http://localhost:8080"));
        assert!(is_allowed_local_origin("https://127.0.0.1:17890"));
        assert!(is_allowed_local_origin("http://[::1]:17890"));
        assert!(is_allowed_local_origin("http://[::1]"));

        // Must reject prefix-bypass & remote domains
        assert!(!is_allowed_local_origin("http://localhost.evil.com"));
        assert!(!is_allowed_local_origin("http://127.0.0.1.evil.com:80"));
        assert!(!is_allowed_local_origin("https://evil.com"));
        assert!(!is_allowed_local_origin("http://localhost:0"));
        assert!(!is_allowed_local_origin("http://localhost/path"));
        assert!(!is_allowed_local_origin("file://localhost"));
        assert!(constant_time_eq(b"abc123", b"abc123"));
        assert!(!constant_time_eq(b"abc123", b"abc124"));
        assert!(!constant_time_eq(b"abc", b"abc1"));
        assert_eq!(
            extract_query_token(Some("foo=1&token=xyz999&bar=2")).as_deref(),
            Some("xyz999")
        );
        assert_eq!(
            extract_query_token(Some("token=abc%2B123%3D")).as_deref(),
            Some("abc+123=")
        );
        assert!(parse_optional_json::<QuickHostSessionRequest>(&Bytes::new()).is_ok());
        assert!(parse_optional_json::<QuickHostSessionRequest>(&Bytes::from_static(b"   ")).is_ok());
        assert!(parse_optional_json::<QuickHostSessionRequest>(&Bytes::from_static(
            br#"{"mode":"banana"}"#
        ))
        .is_err());
        assert!(parse_optional_json::<QuickRoomRequest>(&Bytes::from_static(b"{broken")).is_err());
        assert_eq!(extract_query_token(Some("token=")), None);
    }

    #[tokio::test]
    async fn test_mode_role_switch_and_multi_session_conflict_guards() {
        let dir = std::env::temp_dir().join(format!("lanlink-deadlock-{}", uuid::Uuid::new_v4()));
        let notify = Arc::new(Notify::new());
        let state = AppState::new(dir.clone(), None, notify).expect("init AppState");

        let mk_slot = |sid: &str, room: &str, host_vip: &str, mode: NetworkMode| {
            let req = StartSessionRequest {
                role: crate::models::RoomRole::Host,
                nickname: "Tester".into(),
                room_name: room.into(),
                room_secret: "secret123".into(),
                mode,
                peer_uris: Vec::new(),
                enable_kcp: true,
                virtual_ip_override: None,
                host_virtual_ip_override: Some(host_vip.into()),
                broadcast_relay: false,
                broadcast_ports: Vec::new(),
                civ6_addon: false,
                concurrent: false,
                room_id: None,
                label: Some(room.into()),
                game_presets: Vec::new(),
                use_public_relays: None,
                custom_port_forwards: Vec::new(),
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
            };
            Arc::new(crate::state::SessionSlot {
                session_id: sid.into(),
                room_id: None,
                label: room.into(),
                dev_name: "LanLink".into(),
                gen: 1,
                is_ephemeral: true,
                seen_expected_host: std::sync::atomic::AtomicBool::new(false),
                udp_p2p_loss_streak: std::sync::atomic::AtomicU8::new(0),
                auto_relay_fallback_triggered: std::sync::atomic::AtomicBool::new(false),
                fw_subnet_cidr: tokio::sync::RwLock::new(None),
                traffic_tracker: tokio::sync::RwLock::new(Default::default()),
                info: tokio::sync::RwLock::new(crate::models::ActiveSessionInfo {
                    session_id: sid.into(),
                    label: room.into(),
                    dev_name: "LanLink".into(),
                    status: crate::models::SessionStatus::Connected,
                    mode,
                    role: crate::models::RoomRole::Host,
                    room_name: room.into(),
                    virtual_ip: host_vip.into(),
                    host_virtual_ip: host_vip.into(),
                    ..Default::default()
                }),
                room_secret: tokio::sync::RwLock::new(Some("secret123".into())),
                last_req: tokio::sync::RwLock::new(req),
                peers: tokio::sync::RwLock::new(Vec::new()),
                peer_vips_shared: Arc::new(tokio::sync::RwLock::new(Vec::new())),
                runner: tokio::sync::Mutex::new(None),
                poller_task: tokio::sync::Mutex::new(None),
                poke_listener: tokio::sync::Mutex::new(None),
                wol_listener: tokio::sync::Mutex::new(None),
                civ6_notun_tunnel_port: tokio::sync::RwLock::new(None),
                civ6_notun_applied_target: tokio::sync::RwLock::new(None),
                bound_notun_ports: tokio::sync::RwLock::new(Vec::new()),
                ephemeral_port_forwards: tokio::sync::RwLock::new(Vec::new()),
            })
        };

        // 1. Seed a live TUN slot on 10.144.88.1
        state
            .sessions
            .write()
            .await
            .push(mk_slot("s1", "room-alpha", "10.144.88.1", NetworkMode::Tun));
        *state.focused_session_id.write().await = Some("s1".into());

        // 2. Duplicate concurrent room_name must be rejected cleanly
        let dup_err = state
            .start_session(StartSessionRequest {
                role: crate::models::RoomRole::Client,
                nickname: "Tester".into(),
                room_name: "room-alpha".into(),
                room_secret: "secret123".into(),
                mode: NetworkMode::Tun,
                peer_uris: Vec::new(),
                enable_kcp: true,
                virtual_ip_override: None,
                host_virtual_ip_override: Some("10.144.88.1".into()),
                broadcast_relay: false,
                broadcast_ports: Vec::new(),
                civ6_addon: false,
                concurrent: true,
                room_id: None,
                label: Some("dup".into()),
                game_presets: Vec::new(),
                use_public_relays: None,
                custom_port_forwards: Vec::new(),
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
            })
            .await
            .unwrap_err();
        assert!(dup_err.contains("已在连接中"), "got: {dup_err}");

        // 3. Concurrent TUN Client on colliding /24 subnet must be rejected cleanly
        let subnet_err = state
            .start_session(StartSessionRequest {
                role: crate::models::RoomRole::Client,
                nickname: "Tester".into(),
                room_name: "room-beta".into(),
                room_secret: "secret123".into(),
                mode: NetworkMode::Tun,
                peer_uris: Vec::new(),
                enable_kcp: true,
                virtual_ip_override: None,
                host_virtual_ip_override: Some("10.144.88.1".into()),
                broadcast_relay: false,
                broadcast_ports: Vec::new(),
                civ6_addon: false,
                concurrent: true,
                room_id: None,
                label: Some("beta".into()),
                game_presets: Vec::new(),
                use_public_relays: None,
                custom_port_forwards: Vec::new(),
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
            })
            .await
            .unwrap_err();
        assert!(subnet_err.contains("冲突"), "got: {subnet_err}");

        // 4. Mode switch & role switch must never deadlock
        let res_mode = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            state.switch_network_mode(NetworkMode::NoTun, None),
        )
        .await;
        assert!(
            res_mode.is_ok(),
            "switch_network_mode must never deadlock"
        );

        state
            .sessions
            .write()
            .await
            .push(mk_slot("s2", "deadlock-room", "10.144.99.1", NetworkMode::NoTun));
        *state.focused_session_id.write().await = Some("s2".into());
        let res_role = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            state.switch_active_role_to_client(None),
        )
        .await;
        assert!(
            res_role.is_ok(),
            "switch_active_role_to_client must never deadlock"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_encrypted_backup_cross_device_migration() {
        let dir_a = std::env::temp_dir().join(format!("lanlink-bak-a-{}", uuid::Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("lanlink-bak-b-{}", uuid::Uuid::new_v4()));
        let state_a =
            AppState::new(dir_a.clone(), None, Arc::new(tokio::sync::Notify::new())).unwrap();
        let state_b =
            AppState::new(dir_b.clone(), None, Arc::new(tokio::sync::Notify::new())).unwrap();

        let room_a = state_a
            .create_random_room(Some("家里书房".into()), None)
            .await
            .unwrap();
        let _relay_a = state_a
            .add_relay(RelayNodeInput {
                name: "自建 VPS".into(),
                uri: "tcp://1.2.3.4:11010".into(),
                notes: "tokyo".into(),
            })
            .await
            .unwrap();
        let _pf_a = state_a
            .add_port_forward(AddPortForwardRequest {
                name: "NAS SSH".into(),
                protocol: PortProtocol::Tcp,
                local_port: 2222,
                remote_port: 22,
                preset_id: None,
                room_id: Some(room_a.id.clone()),
                remote_ip: Some("10.144.144.20".into()),
            })
            .await
            .unwrap();

        let exported = state_a
            .export_encrypted_backup("super-secret-pass".into())
            .await
            .unwrap();
        assert!(exported.blob.starts_with("LLBAK1:"));
        assert!(exported.rooms_count >= 1);
        assert_eq!(exported.custom_relays_count, 1);
        assert_eq!(exported.port_forwards_count, 1);

        // Wrong passphrase must fail cleanly on device B
        assert!(state_b
            .import_encrypted_backup(crate::backup::ImportBackupRequest {
                passphrase: "wrong-passphrase".into(),
                blob: exported.blob.clone(),
                mode: "merge".into(),
                apply_settings: false,
            })
            .await
            .is_err());

        // Merge import into device B (different secret.key!)
        let merged = state_b
            .import_encrypted_backup(crate::backup::ImportBackupRequest {
                passphrase: "super-secret-pass".into(),
                blob: exported.blob.clone(),
                mode: "merge".into(),
                apply_settings: false,
            })
            .await
            .unwrap();
        assert_eq!(merged.imported_rooms, exported.rooms_count);
        assert_eq!(merged.imported_relays, 1);
        assert_eq!(merged.imported_forwards, 1);
        assert!(!merged.settings_applied);

        // Second merge import must deduplicate cleanly (0 new rooms/relays/forwards)
        let merged_again = state_b
            .import_encrypted_backup(crate::backup::ImportBackupRequest {
                passphrase: "super-secret-pass".into(),
                blob: exported.blob.clone(),
                mode: "merge".into(),
                apply_settings: false,
            })
            .await
            .unwrap();
        assert_eq!(merged_again.imported_rooms, 0);
        assert_eq!(merged_again.skipped_rooms, exported.rooms_count);
        assert_eq!(merged_again.imported_relays, 0);
        assert_eq!(merged_again.imported_forwards, 0);

        // Verify decrypted room secret survived cross-device migration intact
        let snap_b = state_b.snapshot().await;
        let migrated_room = snap_b
            .rooms
            .iter()
            .find(|r| r.room_name == room_a.room_name)
            .expect("migrated room present");
        assert_eq!(migrated_room.room_secret, room_a.room_secret);

        let _ = std::fs::remove_dir_all(dir_a);
        let _ = std::fs::remove_dir_all(dir_b);
    }

    #[tokio::test]
    async fn test_v094_security_and_isolation_hardening() {
        let dir = std::env::temp_dir().join(format!("lanlink-v094-{}", uuid::Uuid::new_v4()));
        let notify = Arc::new(Notify::new());
        let state = AppState::new(dir.clone(), None, notify).expect("init AppState");

        // 1. Full /24 CIDR overlap rejection (partial /25 inside default 10.144.144.0/24 must fail!)
        let overlap_proxy_err = state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "CIDR Overlap".into(),
                    role: crate::models::RoomRole::Host,
                    mode: NetworkMode::Tun,
                    room_name: "cidr-test".into(),
                    room_secret: "secret-123".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: false,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: Some("10.144.144.1".into()),
                    local_virtual_ip: None,
                    proxy_networks: vec![crate::models::ProxyNetworkRule {
                        cidr: "10.144.144.128/25".into(),
                        mapped_cidr: None,
                    }],
                    accept_routes: Vec::new(),
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .unwrap_err();
        assert!(overlap_proxy_err.contains("冲突"), "got: {overlap_proxy_err}");

        let overlap_accept_err = state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "Accept Overlap".into(),
                    role: crate::models::RoomRole::Client,
                    mode: NetworkMode::Tun,
                    room_name: "cidr-accept".into(),
                    room_secret: "secret-123".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: false,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: None, // defaults to 10.144.144.1 (/24)
                    local_virtual_ip: None,
                    proxy_networks: Vec::new(),
                    accept_routes: vec!["10.144.144.200/32".into()],
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .unwrap_err();
        assert!(overlap_accept_err.contains("冲突"), "got: {overlap_accept_err}");

        // 2. Backup export + overwrite import preserves up to 16 broadcast ports AND clears auto_start_room_ids
        let many_ports: Vec<u16> = vec![
            4445, 6112, 7777, 19132, 19133, 25565, 27015, 27036, 30001, 30002, 30003, 30004,
        ];
        let saved = state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "Many Ports".into(),
                    role: crate::models::RoomRole::Host,
                    mode: NetworkMode::Tun,
                    room_name: "many-ports-room".into(),
                    room_secret: "secret-abc".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: false,
                    civ6_addon: false,
                    broadcast_relay: true,
                    broadcast_ports: many_ports.clone(),
                    game_presets: Vec::new(),
                    host_virtual_ip: Some("10.144.150.1".into()),
                    local_virtual_ip: None,
                    proxy_networks: Vec::new(),
                    accept_routes: Vec::new(),
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .unwrap();
        assert_eq!(saved.broadcast_ports.len(), many_ports.len());

        // Seed an autostart room on device, then do replace import -> autostart list MUST be cleared
        state
            .mutate_persisted(|cfg| {
                cfg.settings.auto_start_room_ids = vec![saved.id.clone()];
                Ok(())
            })
            .await
            .unwrap();
        let exported = state
            .export_encrypted_backup("passphrase-123".into())
            .await
            .unwrap();
        state
            .import_encrypted_backup(crate::backup::ImportBackupRequest {
                passphrase: "passphrase-123".into(),
                blob: exported.blob,
                mode: "replace".into(),
                apply_settings: true,
            })
            .await
            .unwrap();
        let snap = state.snapshot().await;
        assert!(
            snap.settings.auto_start_room_ids.is_empty(),
            "replace import must clear auto_start_room_ids"
        );
        let restored = snap
            .rooms
            .iter()
            .find(|r| r.room_name == "many-ports-room")
            .expect("restored room present");
        assert_eq!(restored.broadcast_ports.len(), many_ports.len());

        // 3. Offline preset broadcast toggle on Room B must NEVER mutate Room A's broadcast settings.
        let room_a = state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "Room A".into(),
                    role: crate::models::RoomRole::Host,
                    mode: NetworkMode::Tun,
                    room_name: "iso-room-a".into(),
                    room_secret: "secret-a".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: false,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: Some("10.144.151.1".into()),
                    local_virtual_ip: None,
                    proxy_networks: Vec::new(),
                    accept_routes: Vec::new(),
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .unwrap();
        let room_b = state
            .upsert_room(
                None,
                RoomProfileInput {
                    label: "Room B".into(),
                    role: crate::models::RoomRole::Host,
                    mode: NetworkMode::Tun,
                    room_name: "iso-room-b".into(),
                    room_secret: "secret-b".into(),
                    peer_uris: Vec::new(),
                    use_public_relays: false,
                    civ6_addon: false,
                    broadcast_relay: false,
                    broadcast_ports: Vec::new(),
                    game_presets: Vec::new(),
                    host_virtual_ip: Some("10.144.152.1".into()),
                    local_virtual_ip: None,
                    proxy_networks: Vec::new(),
                    accept_routes: Vec::new(),
                    allow_wol_relay: false,
                    wol_whitelist_only: false,
                    wol_devices: Vec::new(),
                },
            )
            .await
            .unwrap();
        state.select_room(&room_a.id).await.unwrap();
        // Enable Minecraft Java preset (broadcast port 4445) explicitly on Room B while Room A is active
        let _ = state
            .toggle_game_preset_for_room("minecraft_java", true, Some(&room_b.id))
            .await
            .unwrap();
        let snap_iso = state.snapshot().await;
        let a_after = snap_iso.rooms.iter().find(|r| r.id == room_a.id).unwrap();
        let b_after = snap_iso.rooms.iter().find(|r| r.id == room_b.id).unwrap();
        assert!(!a_after.broadcast_relay, "Room A broadcast must stay untouched");
        assert!(b_after.broadcast_relay && b_after.broadcast_ports.contains(&4445));

        // 4. EasyTier TOML generation must filter out any /24-overlapping accept_routes & proxy_networks
        let toml_out = crate::easytier::build_easytier_toml(
            &StartSessionRequest {
                role: crate::models::RoomRole::Host,
                nickname: "Host".into(),
                room_name: "toml-guard".into(),
                room_secret: "secret-toml".into(),
                mode: NetworkMode::Tun,
                peer_uris: Vec::new(),
                enable_kcp: false,
                virtual_ip_override: None,
                host_virtual_ip_override: None,
                broadcast_relay: false,
                broadcast_ports: Vec::new(),
                civ6_addon: false,
                concurrent: false,
                room_id: None,
                label: None,
                game_presets: Vec::new(),
                use_public_relays: Some(false),
                custom_port_forwards: Vec::new(),
                proxy_networks: vec![
                    crate::models::ProxyNetworkRule {
                        cidr: "10.144.144.128/25".into(),
                        mapped_cidr: None,
                    },
                    crate::models::ProxyNetworkRule {
                        cidr: "192.168.50.0/24".into(),
                        mapped_cidr: Some("10.144.144.0/24".into()),
                    },
                ],
                accept_routes: vec!["10.144.144.128/25".into(), "10.200.5.0/24".into()],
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
            },
            "10.144.144.1",
            "10.144.144.1",
            15888,
            &[],
            None,
            "LanLink",
        );
        assert!(
            !toml_out.contains("10.144.144.128/25"),
            "TOML must strip /25 overlapping virtual /24"
        );
        assert!(
            !toml_out.contains("10.144.144.0/24"),
            "TOML must strip mapped_cidr overlapping virtual /24"
        );
        assert!(toml_out.contains("10.200.5.0/24"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_v099_core_identity_proof_and_atomic_wol_devices() {
        let proof1 = compute_core_identity_proof("secret-tok", "boot-1", "0123456789abcdef");
        let proof2 = compute_core_identity_proof("secret-tok", "boot-1", "0123456789abcdef");
        let proof_bad = compute_core_identity_proof("wrong-tok", "boot-1", "0123456789abcdef");
        assert_eq!(proof1.len(), 64);
        assert_eq!(proof1, proof2);
        assert_ne!(proof1, proof_bad);

        let dir = std::env::temp_dir().join(format!("lanlink_wol_atomic_{}", uuid::Uuid::new_v4()));
        let state = AppState::new(dir.clone(), None, Arc::new(tokio::sync::Notify::new()))
            .expect("init AppState");
        let room_id = state
            .persisted
            .read()
            .await
            .rooms
            .first()
            .expect("default room")
            .id
            .clone();
        // Set allow_wol_relay = true and wol_whitelist_only = true on persisted room
        state
            .mutate_persisted(|cfg| {
                let r = cfg.rooms.iter_mut().find(|r| r.id == room_id).unwrap();
                r.allow_wol_relay = true;
                r.wol_whitelist_only = true;
                Ok(())
            })
            .await
            .unwrap();
        let before_secret = state
            .store
            .decrypt_secret(&state.persisted.read().await.rooms[0].encrypted_secret)
            .unwrap();

        let updated = state
            .update_room_wol_devices(
                &room_id,
                vec![WolDevice {
                    id: String::new(),
                    name: "NAS".into(),
                    mac: "aa-bb-cc-dd-ee-ff".into(),
                    relay_ip: Some("10.144.144.1".into()),
                }],
            )
            .await
            .expect("atomic update_room_wol_devices");
        assert_eq!(updated.wol_devices.len(), 1);
        assert_eq!(updated.wol_devices[0].mac, "AA:BB:CC:DD:EE:FF");
        assert!(updated.allow_wol_relay);
        assert!(updated.wol_whitelist_only);
        assert_eq!(updated.room_secret, before_secret);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_civ6_invalid_target_rejected_and_probe_owner_isolated() {
        let dir = std::env::temp_dir().join(format!("lanlink_civ6_guard_{}", uuid::Uuid::new_v4()));
        let state = AppState::new(dir.clone(), None, Arc::new(tokio::sync::Notify::new())).unwrap();

        // 1. Invalid / non-RFC1918 target_host_ip must fail fast without mutating persisted state
        let err_bad = state
            .toggle_civ6_addon(true, Some("not-an-ip".into()), None)
            .await
            .unwrap_err();
        assert!(err_bad.contains("格式无效"), "got: {err_bad}");
        let err_pub = state
            .toggle_civ6_addon(true, Some("8.8.8.8".into()), None)
            .await
            .unwrap_err();
        assert!(err_pub.contains("RFC1918"), "got: {err_pub}");
        assert!(
            !state.persisted.read().await.rooms[0].civ6_addon,
            "invalid target must not persist civ6_addon=true"
        );

        // 2. Effective broadcast ports must strip Civ6 service ports when Civ6 is active
        let filtered = crate::state::effective_broadcast_ports_for_room(
            &[4445, 62900, 62901, 62902, 62903, 62056, 27015],
            17890,
            true,
        );
        assert_eq!(filtered, vec![4445, 27015]);
        let unfiltered = crate::state::effective_broadcast_ports_for_room(
            &[4445, 62900, 27015],
            17890,
            false,
        );
        assert_eq!(unfiltered, vec![4445, 62900, 27015]);

        // 3. No-TUN Client room that does NOT own Civ6 bridge (or has stale generation) must reject probe
        let ctx = crate::adapters::civ6::Civ6ProbeContext {
            enabled: true,
            owner_session_id: Some("sess-other".into()),
            owner_session_gen: Some(2),
            active_mode: Some(NetworkMode::NoTun),
            active_role: Some(crate::models::RoomRole::Client),
            active_local_vip: Some("10.144.144.2".parse().unwrap()),
            active_notun_tunnel_port: Some(41234),
            target_host_ip: "10.144.144.1".into(),
        };
        let err_owner = crate::adapters::civ6::Civ6AddonManager::probe_with_context(
            &ctx,
            None,
            Some("10.144.145.2".parse().unwrap()),
            Some(NetworkMode::NoTun),
            Some(crate::models::RoomRole::Client),
            Some("sess-mine"),
            Some(2),
        )
        .await
        .unwrap_err();
        assert!(
            err_owner.contains("尚未接管"),
            "must reject cross-session No-TUN probe, got: {err_owner}"
        );
        // Same session_id but mismatched generation (in-place hot reload race) must also be rejected
        let err_gen = crate::adapters::civ6::Civ6AddonManager::probe_with_context(
            &ctx,
            None,
            Some("10.144.144.2".parse().unwrap()),
            Some(NetworkMode::NoTun),
            Some(crate::models::RoomRole::Client),
            Some("sess-other"),
            Some(1),
        )
        .await
        .unwrap_err();
        assert!(
            err_gen.contains("尚未接管"),
            "must reject cross-generation No-TUN probe, got: {err_gen}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_civ6_b1_b3_b4_state_consistency_guards() {
        let dir = std::env::temp_dir().join(format!("lanlink_civ6_b134_{}", uuid::Uuid::new_v4()));
        let state = AppState::new(dir.clone(), None, Arc::new(tokio::sync::Notify::new())).unwrap();
        let room_id = state.persisted.read().await.rooms[0].id.clone();

        // B4: Poller minimal delta adjustments MUST preserve concurrent Civ6/broadcast toggles.
        let mut req = StartSessionRequest {
            role: crate::models::RoomRole::Client,
            nickname: "Player1".into(),
            room_name: "civ6-room".into(),
            room_secret: "secret123".into(),
            mode: NetworkMode::Tun,
            peer_uris: Vec::new(),
            enable_kcp: false,
            virtual_ip_override: None,
            host_virtual_ip_override: Some("10.144.144.1".into()),
            broadcast_relay: true,
            broadcast_ports: vec![4445],
            civ6_addon: true,
            concurrent: false,
            room_id: Some(room_id.clone()),
            label: Some("civ6-room".into()),
            game_presets: Vec::new(),
            use_public_relays: Some(false),
            custom_port_forwards: Vec::new(),
            proxy_networks: Vec::new(),
            accept_routes: Vec::new(),
            allow_wol_relay: false,
            wol_allowed_macs: None,
            enable_quic_proxy: false,
            latency_first: true,
            use_smoltcp: false,
            listen_port: None,
            mtu: None,
            force_relay: false,
            disable_auto_relay_fallback: false,
            auto_virtual_ip: Some("10.144.144.8".into()),
            civ6_host_ip_override: Some("10.144.144.9".into()),
        };
        crate::state::session::lifecycle::apply_session_auto_adjustment(
            &mut req,
            crate::state::session::lifecycle::SessionAutoAdjustment::SyncHostVip(
                "10.144.200.1".into(),
            ),
        );
        assert_eq!(req.host_virtual_ip_override.as_deref(), Some("10.144.200.1"));
        assert_eq!(req.auto_virtual_ip, None);
        assert!(req.civ6_addon);
        assert_eq!(req.civ6_host_ip_override.as_deref(), Some("10.144.144.9"));
        assert!(req.broadcast_relay);

        crate::state::session::lifecycle::apply_session_auto_adjustment(
            &mut req,
            crate::state::session::lifecycle::SessionAutoAdjustment::AvoidClientVipConflict(
                "10.144.200.7".into(),
            ),
        );
        assert_eq!(req.auto_virtual_ip.as_deref(), Some("10.144.200.7"));
        assert!(req.civ6_addon);
        assert_eq!(req.civ6_host_ip_override.as_deref(), Some("10.144.144.9"));

        // B3: When all requested broadcast ports are filtered out by active Civ6,
        // `toggle_broadcast_relay` MUST return Err without mutating `persisted` or `slot.last_req`.
        let mut tun_req = req.clone();
        tun_req.broadcast_relay = false;
        tun_req.broadcast_ports = Vec::new();
        let tun_slot = Arc::new(crate::state::SessionSlot {
            session_id: "sess-tun-b3".into(),
            room_id: Some(room_id.clone()),
            label: "room-b3".into(),
            dev_name: "LanLink".into(),
            gen: 1,
            is_ephemeral: false,
            seen_expected_host: std::sync::atomic::AtomicBool::new(true),
            udp_p2p_loss_streak: std::sync::atomic::AtomicU8::new(0),
            auto_relay_fallback_triggered: std::sync::atomic::AtomicBool::new(false),
            fw_subnet_cidr: tokio::sync::RwLock::new(None),
            traffic_tracker: tokio::sync::RwLock::new(Default::default()),
            info: tokio::sync::RwLock::new(crate::models::ActiveSessionInfo {
                session_id: "sess-tun-b3".into(),
                room_id: Some(room_id.clone()),
                label: "room-b3".into(),
                dev_name: "LanLink".into(),
                status: crate::models::SessionStatus::Connected,
                mode: NetworkMode::Tun,
                role: crate::models::RoomRole::Host,
                room_name: "civ6-room".into(),
                virtual_ip: "10.144.144.1".into(),
                host_virtual_ip: "10.144.144.1".into(),
                civ6_addon: true,
                ..Default::default()
            }),
            room_secret: tokio::sync::RwLock::new(Some("secret123".into())),
            last_req: tokio::sync::RwLock::new(tun_req),
            peers: tokio::sync::RwLock::new(Vec::new()),
            peer_vips_shared: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            runner: tokio::sync::Mutex::new(None),
            poller_task: tokio::sync::Mutex::new(None),
            poke_listener: tokio::sync::Mutex::new(None),
            wol_listener: tokio::sync::Mutex::new(None),
            civ6_notun_tunnel_port: tokio::sync::RwLock::new(None),
            civ6_notun_applied_target: tokio::sync::RwLock::new(None),
            bound_notun_ports: tokio::sync::RwLock::new(Vec::new()),
            ephemeral_port_forwards: tokio::sync::RwLock::new(Vec::new()),
        });
        state.sessions.write().await.push(Arc::clone(&tun_slot));
        let b3_err = state
            .toggle_broadcast_relay(true, Some(vec![62900, 62901]), Some("sess-tun-b3"))
            .await
            .unwrap_err();
        assert!(b3_err.contains("62900-62903"), "got: {b3_err}");
        assert!(
            !state.persisted.read().await.rooms[0].broadcast_relay,
            "B3: failed broadcast toggle must not persist broadcast_relay=true"
        );
        assert!(
            !tun_slot.last_req.read().await.broadcast_relay,
            "B3: failed broadcast toggle must not mutate slot.last_req.broadcast_relay"
        );

        // B1: Disabling No-TUN Client Civ6 when tunnel-cleanup hot-reload fails MUST return Err
        // rather than swallowing the error and falsely reporting success.
        let mut notun_req = req.clone();
        notun_req.mode = NetworkMode::NoTun;
        notun_req.role = crate::models::RoomRole::Client;
        let notun_slot = Arc::new(crate::state::SessionSlot {
            session_id: "sess-notun-b1".into(),
            room_id: Some(room_id.clone()),
            label: "room-b1".into(),
            dev_name: "LanLink".into(),
            gen: 2,
            is_ephemeral: false,
            seen_expected_host: std::sync::atomic::AtomicBool::new(true),
            udp_p2p_loss_streak: std::sync::atomic::AtomicU8::new(0),
            auto_relay_fallback_triggered: std::sync::atomic::AtomicBool::new(false),
            fw_subnet_cidr: tokio::sync::RwLock::new(None),
            traffic_tracker: tokio::sync::RwLock::new(Default::default()),
            info: tokio::sync::RwLock::new(crate::models::ActiveSessionInfo {
                session_id: "sess-notun-b1".into(),
                room_id: Some(room_id.clone()),
                label: "room-b1".into(),
                dev_name: "LanLink".into(),
                status: crate::models::SessionStatus::Connected,
                mode: NetworkMode::NoTun,
                role: crate::models::RoomRole::Client,
                room_name: "civ6-room".into(),
                virtual_ip: "10.144.144.2".into(),
                host_virtual_ip: "10.144.144.1".into(),
                civ6_addon: true,
                ..Default::default()
            }),
            room_secret: tokio::sync::RwLock::new(Some("secret123".into())),
            last_req: tokio::sync::RwLock::new(notun_req),
            peers: tokio::sync::RwLock::new(Vec::new()),
            peer_vips_shared: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            runner: tokio::sync::Mutex::new(None),
            poller_task: tokio::sync::Mutex::new(None),
            poke_listener: tokio::sync::Mutex::new(None),
            wol_listener: tokio::sync::Mutex::new(None),
            civ6_notun_tunnel_port: tokio::sync::RwLock::new(Some(41234)),
            civ6_notun_applied_target: tokio::sync::RwLock::new(Some("10.144.144.1".into())),
            bound_notun_ports: tokio::sync::RwLock::new(Vec::new()),
            ephemeral_port_forwards: tokio::sync::RwLock::new(Vec::new()),
        });
        state.sessions.write().await.push(Arc::clone(&notun_slot));
        let b1_err = state
            .toggle_civ6_addon(false, None, Some("sess-notun-b1"))
            .await
            .unwrap_err();
        assert!(
            b1_err.contains("回收免权限隧道映射失败"),
            "B1: failed disable reload must surface error, got: {b1_err}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}
