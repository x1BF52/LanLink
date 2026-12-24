//! Android JNI bridge (`liblanlink_core.so`) for running LanLink Core in-process inside
//! the Android Flutter app and connecting Android `VpnService` TUN file descriptors to
//! EasyTier (`libeasytier_ffi.so`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use jni::objects::{JClass, JString};
use jni::sys::{jint, jlong};
use jni::JNIEnv;
use tokio::sync::Notify;
use tracing_subscriber::EnvFilter;

use crate::state::AppState;

struct EmbeddedCoreHandle {
    generation: u64,
    port: u16,
    shutdown: Arc<Notify>,
    exit_done: Arc<(Mutex<bool>, Condvar)>,
    state: Arc<AppState>,
    runtime_handle: tokio::runtime::Handle,
}

static CORE_HANDLE: OnceLock<Mutex<Option<EmbeddedCoreHandle>>> = OnceLock::new();
static STOPPING_HANDLES: OnceLock<Mutex<Vec<Arc<(Mutex<bool>, Condvar)>>>> = OnceLock::new();
static CORE_LIFECYCLE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static CORE_GENERATION: AtomicU64 = AtomicU64::new(1);

const SESSION_STOP_TIMEOUT: Duration = Duration::from_millis(2500);

/// Process-wide singleflight state for EasyTier session stop tasks. `inflight` is owned by the
/// spawned task itself (cleared on completion, panic, or cancellation — NOT on JNI timeout),
/// so repeated JNI retries never pile up concurrent stop tasks on the 2-worker Tokio runtime.
struct SessionStopShared {
    inflight: bool,
    stop_all: bool,
    max_gen: u64,
}

static SESSION_STOP_SHARED: OnceLock<(Mutex<SessionStopShared>, Condvar)> = OnceLock::new();
static SESSION_STOP_INFLIGHT: AtomicBool = AtomicBool::new(false);

fn session_stop_shared() -> &'static (Mutex<SessionStopShared>, Condvar) {
    SESSION_STOP_SHARED.get_or_init(|| {
        (
            Mutex::new(SessionStopShared {
                inflight: false,
                stop_all: false,
                max_gen: 0,
            }),
            Condvar::new(),
        )
    })
}

struct SessionStopInflightGuard;

impl Drop for SessionStopInflightGuard {
    fn drop(&mut self) {
        let (lock, cvar) = session_stop_shared();
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.inflight = false;
        guard.stop_all = false;
        guard.max_gen = 0;
        cvar.notify_all();
        // Clear the atomic flag while still holding the shared lock (after `inflight = false`) so
        // `setTunFd` never observes atomic=false alongside guard.inflight=true, and a newly claimed
        // stop cannot have its `true` store overwritten after we release the lock.
        SESSION_STOP_INFLIGHT.store(false, Ordering::SeqCst);
    }
}

fn core_handle_mutex() -> &'static Mutex<Option<EmbeddedCoreHandle>> {
    CORE_HANDLE.get_or_init(|| Mutex::new(None))
}

fn stopping_handles_mutex() -> &'static Mutex<Vec<Arc<(Mutex<bool>, Condvar)>>> {
    STOPPING_HANDLES.get_or_init(|| Mutex::new(Vec::new()))
}

fn core_lifecycle_mutex() -> &'static Mutex<()> {
    CORE_LIFECYCLE_LOCK.get_or_init(|| Mutex::new(()))
}

fn drain_stopping_handles(timeout: Duration) -> bool {
    let pending = {
        let mut g = stopping_handles_mutex()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *g)
    };
    // Shared total deadline so draining N pending handles takes at most `timeout`, never `timeout * N`.
    let deadline = Instant::now() + timeout;
    let mut still_running = Vec::new();
    for done in pending {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !wait_for_exit(&done, remaining) {
            still_running.push(done);
        }
    }
    let all_done = still_running.is_empty();
    if !all_done {
        let mut g = stopping_handles_mutex()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        g.extend(still_running);
    }
    all_done
}

fn record_stopping_handle(done: Arc<(Mutex<bool>, Condvar)>) {
    let mut g = stopping_handles_mutex()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    g.push(done);
}

fn wait_for_exit(exit_done: &(Mutex<bool>, Condvar), timeout: Duration) -> bool {
    let (lock, cvar) = exit_done;
    match lock.lock() {
        Ok(guard) => match cvar.wait_timeout_while(guard, timeout, |done| !*done) {
            Ok((g, _)) => *g,
            Err(e) => *e.into_inner().0,
        },
        Err(e) => *e.into_inner(),
    }
}

fn mark_exited(exit_done: &(Mutex<bool>, Condvar)) {
    let (lock, cvar) = exit_done;
    if let Ok(mut done) = lock.lock() {
        *done = true;
        cvar.notify_all();
    }
}

fn jstring_to_string(env: &mut JNIEnv, s: &JString) -> Option<String> {
    if s.is_null() {
        return None;
    }
    env.get_string(s)
        .ok()
        .map(|js| js.to_string_lossy().into_owned())
}

/// Start the embedded LanLink Core HTTP/WS server on `127.0.0.1:<port>` inside a dedicated
/// background OS thread. Idempotent: if already running on the requested port, returns `0`.
///
/// Returns `0` on success, negative error code on failure.
#[no_mangle]
pub extern "system" fn Java_com_lanlink_app_LanLinkCoreJni_startCore(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    auth_token: JString,
    port: jint,
) -> jint {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        start_core_impl(&mut env, &data_dir, &auth_token, port)
    }))
    .unwrap_or(-99)
}

fn start_core_impl(
    env: &mut JNIEnv,
    data_dir: &JString,
    auth_token: &JString,
    port: jint,
) -> jint {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();

    let port_u16 = if port > 0 && port <= 65535 {
        port as u16
    } else {
        17890
    };

    let Some(data_dir_str) = jstring_to_string(env, data_dir) else {
        return -1;
    };
    let Some(auth_token_val) = jstring_to_string(env, auth_token)
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
    else {
        return -4;
    };
    let auth_token_opt = Some(auth_token_val);

    // Serialize startCore / stopCore end-to-end so concurrent JNI lifecycle calls cannot race
    // across `wait_for_exit` or `ready_rx.recv_timeout` and leave an orphan Tokio server running.
    let _lifecycle_guard = core_lifecycle_mutex()
        .lock()
        .unwrap_or_else(|e| e.into_inner());

    // Wait for any previously timed-out teardown to fully exit before spawning a fresh runtime,
    // so two runtimes never overlap on the process-global EasyTier Android FFI state.
    if !drain_stopping_handles(Duration::from_secs(3)) {
        tracing::error!("Refusing startCore: previous LanLink Core instance has not finished exiting");
        return -6;
    }

    let old_handle = {
        let mut guard = match core_handle_mutex().lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if let Some(existing) = guard.as_ref() {
            if existing.port == port_u16 {
                // Seamlessly rotate in-process auth token when Android recreates MainActivity / FlutterEngine
                // while keeping any active VpnService / EasyTier session alive without dropping the tunnel!
                // Never clear an existing non-empty token when an empty token is accidentally supplied.
                if auth_token_opt.is_some() {
                    existing.state.update_auth_token(auth_token_opt);
                }
                return 0;
            }
        }
        guard.take()
    };

    if let Some(old) = old_handle {
        // Use notify_one() (stores permit) instead of notify_waiters() so shutdown is never lost
        // if axum::serve has not yet polled shutdown_notify.notified().
        old.shutdown.notify_one();
        if !wait_for_exit(&old.exit_done, Duration::from_secs(3)) {
            record_stopping_handle(old.exit_done);
            tracing::error!("Previous LanLink Core did not exit within 3s; aborting startCore to prevent dual runtime overlap");
            return -6;
        }
    }

    // `_lifecycle_guard` is still held here, so no concurrent startCore/stopCore could have
    // repopulated `CORE_HANDLE` after the block above took any old handle.

    let my_gen = CORE_GENERATION.fetch_add(1, Ordering::SeqCst);
    let shutdown_notify = Arc::new(Notify::new());
    let shutdown_for_thread = shutdown_notify.clone();
    let exit_done = Arc::new((Mutex::new(false), Condvar::new()));
    let exit_done_for_thread = exit_done.clone();
    let (ready_tx, ready_rx) =
        std::sync::mpsc::channel::<Result<(Arc<AppState>, tokio::runtime::Handle), String>>();
    let data_path = PathBuf::from(data_dir_str);

    let spawn_res = std::thread::Builder::new()
        .name("lanlink-core".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .worker_threads(2)
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("Failed to build Tokio runtime: {e}")));
                    mark_exited(&exit_done_for_thread);
                    return;
                }
            };
            let rt_handle = rt.handle().clone();
            let (inner_tx, inner_rx) = std::sync::mpsc::channel::<Result<Arc<AppState>, String>>();
            let forward_handle = rt_handle.clone();
            std::thread::spawn(move || {
                if let Ok(res) = inner_rx.recv() {
                    let _ = ready_tx.send(res.map(|st| (st, forward_handle)));
                }
            });

            rt.block_on(async move {
                if let Err(e) = crate::run_core_server(
                    port_u16,
                    data_path,
                    None,
                    None,
                    auth_token_opt,
                    None,
                    shutdown_for_thread,
                    Some(inner_tx),
                    false,
                )
                .await
                {
                    tracing::error!("Embedded LanLink Core exited with error: {e}");
                }
            });

            let mut g = core_handle_mutex().lock().unwrap_or_else(|e| e.into_inner());
            if g.as_ref().is_some_and(|h| h.generation == my_gen) {
                *g = None;
            }
            mark_exited(&exit_done_for_thread);
        });

    if spawn_res.is_err() {
        return -2;
    }

    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok((state, runtime_handle))) => {
            let displaced = {
                let mut guard = match core_handle_mutex().lock() {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
                guard.replace(EmbeddedCoreHandle {
                    generation: my_gen,
                    port: port_u16,
                    shutdown: shutdown_notify,
                    exit_done,
                    state,
                    runtime_handle,
                })
            };
            if let Some(old) = displaced {
                old.shutdown.notify_one();
                let _ = wait_for_exit(&old.exit_done, Duration::from_secs(2));
            }
            0
        }
        Ok(Err(e)) => {
            tracing::error!("LanLink Core failed to start: {e}");
            let _ = wait_for_exit(&exit_done, Duration::from_secs(1));
            -3
        }
        Err(_) => {
            tracing::error!("Timed out waiting for embedded LanLink Core startup");
            shutdown_notify.notify_one();
            if !wait_for_exit(&exit_done, Duration::from_secs(3)) {
                record_stopping_handle(exit_done);
            }
            -5
        }
    }
}

/// Attach Android `VpnService` TUN file descriptor to the active EasyTier network instance.
/// Returns `0` on success, `-1` if core is not running / is starting or stopping / a session stop
/// is in flight (caller retries shortly), `-2` if the EasyTier FFI call failed.
#[no_mangle]
pub extern "system" fn Java_com_lanlink_app_LanLinkCoreJni_setTunFd(
    _env: JNIEnv,
    _class: JClass,
    fd: jint,
) -> jint {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        if fd < 0 {
            return -1;
        }
        if SESSION_STOP_INFLIGHT.load(Ordering::SeqCst) {
            return -1;
        }
        // Non-blocking lifecycle gate: `stopCore` holds `core_lifecycle_mutex` across its multi-second
        // `wait_for_exit`, so `try_lock` returns `-1` immediately while Core is stopping (or starting)
        // instead of blocking the caller or risking an AB-BA deadlock. Lock order is always
        // `core_lifecycle_mutex` -> `core_handle_mutex` (and `core_handle_mutex` is released before FFI).
        let _lifecycle_guard = match core_lifecycle_mutex().try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return -1,
        };
        let (st, rt) = {
            let guard = core_handle_mutex()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some(handle) => (handle.state.clone(), handle.runtime_handle.clone()),
                None => return -1,
            }
        };
        if SESSION_STOP_INFLIGHT.load(Ordering::SeqCst) {
            return -1;
        }
        let res =
            crate::easytier::android_ffi::set_tun_fd(crate::easytier::EASYTIER_INSTANCE_NAME, fd);
        {
            let msg = match &res {
                Ok(()) => format!("Android VpnService TUN 网卡已绑定 (fd={fd})"),
                Err(e) => format!("Android VpnService TUN 绑定失败 (fd={fd}): {e}"),
            };
            let lvl = if res.is_ok() { "info" } else { "error" };
            rt.spawn(async move {
                st.append_log(lvl, "android-vpn", msg).await;
            });
        }
        if res.is_ok() { 0 } else { -2 }
    }))
    .unwrap_or(-99)
}

/// Singleflight wrapper around EasyTier session stop.
/// - If no stop is in flight, claims the slot and spawns ONE task on Core's Tokio runtime.
/// - If an equal/broader stop is already in flight, waits briefly on a Condvar for it to finish
///   (or returns `-3` on timeout) WITHOUT spawning another task.
/// - If a narrower stop is in flight (e.g. `stopSessionIfGen(5)` vs `stopSession`), returns `-3`
///   immediately so the caller's reaper retries later without convoying `session_op_lock`.
fn run_session_stop(is_all: bool, max_gen: u64) -> jint {
    let (lock, cvar) = session_stop_shared();
    let deadline = Instant::now() + SESSION_STOP_TIMEOUT;
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());

    if guard.inflight {
        let covered = guard.stop_all || (!is_all && guard.max_gen >= max_gen);
        if !covered {
            return -3;
        }
        loop {
            if !guard.inflight {
                return 0;
            }
            let now = Instant::now();
            if now >= deadline {
                return -3;
            }
            let remaining = deadline.saturating_duration_since(now);
            match cvar.wait_timeout(guard, remaining) {
                Ok((g, timeout_res)) => {
                    guard = g;
                    if timeout_res.timed_out() && guard.inflight {
                        return -3;
                    }
                }
                Err(e) => {
                    let (g, timeout_res) = e.into_inner();
                    guard = g;
                    if timeout_res.timed_out() && guard.inflight {
                        return -3;
                    }
                }
            }
        }
    }

    SESSION_STOP_INFLIGHT.store(true, Ordering::SeqCst);
    guard.inflight = true;
    guard.stop_all = is_all;
    guard.max_gen = max_gen;
    drop(guard);

    let maybe = {
        let g = core_handle_mutex()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        g.as_ref().map(|h| (h.state.clone(), h.runtime_handle.clone()))
    };
    let Some((st, rt)) = maybe else {
        let _guard = SessionStopInflightGuard;
        return -1;
    };

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    rt.spawn(async move {
        // Keep inflight set even if JNI caller times out; clear it only when the actual
        // EasyTier stop finishes (or if the task is cancelled/panics via Drop).
        let inflight_guard = SessionStopInflightGuard;
        if is_all {
            st.stop_all_sessions().await;
        } else {
            st.stop_sessions_up_to_generation(max_gen).await;
        }
        drop(inflight_guard);
        let _ = done_tx.send(());
    });

    match done_rx.recv_timeout(SESSION_STOP_TIMEOUT) {
        Ok(()) => 0,
        Err(_) => -3,
    }
}

/// Trigger a clean EasyTier session stop (called when user taps Disconnect in notification
/// or Android revokes VpnService permission). Waits up to 2.5s for EasyTier FFI to stop
/// BEFORE returning to Kotlin so `LanLinkVpnService` never closes the TUN fd mid-read.
/// Returns `0` on clean stop, `-1` if core not running, `-3` if teardown timed out.
#[no_mangle]
pub extern "system" fn Java_com_lanlink_app_LanLinkCoreJni_stopSession(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_session_stop(true, 0)
    }))
    .unwrap_or(-99)
}

/// Generational session stop: stops ONLY active sessions whose monotonic `gen <= expected_gen`
/// (if `expected_gen > 0`), preventing an older destroyed `LanLinkVpnService` instance from
/// tearing down a newly started session.
/// Returns `0` on clean stop/skip, `-1` if core not running, `-3` if teardown timed out.
#[no_mangle]
pub extern "system" fn Java_com_lanlink_app_LanLinkCoreJni_stopSessionIfGen(
    _env: JNIEnv,
    _class: JClass,
    expected_gen: jlong,
) -> jint {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        if expected_gen <= 0 {
            return 0;
        }
        run_session_stop(false, expected_gen as u64)
    }))
    .unwrap_or(-99)
}

/// Request graceful shutdown of the embedded LanLink Core server.
#[no_mangle]
pub extern "system" fn Java_com_lanlink_app_LanLinkCoreJni_stopCore(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _lifecycle_guard = core_lifecycle_mutex()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let taken = core_handle_mutex()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(handle) = taken {
            handle.shutdown.notify_one();
            if wait_for_exit(&handle.exit_done, Duration::from_secs(3)) {
                0
            } else {
                record_stopping_handle(handle.exit_done);
                -2
            }
        } else {
            0
        }
    }))
    .unwrap_or(-99)
}
