#!/bin/sh
set -eu

DATA_DIR="${LANLINK_DATA_DIR:-/data}"
EASYTIER_DIR="${LANLINK_EASYTIER_DIR:-/usr/local/lib/lanlink/bin}"
mkdir -p "$DATA_DIR"
chmod 700 "$DATA_DIR" 2>/dev/null || true

is_true() {
  case "$(printf '%s' "${1:-}" | tr '[:upper:]' '[:lower:]')" in
    1|true|yes|on) return 0 ;;
    *) return 1 ;;
  esac
}

# Pass through explicit CLI arguments if user overrides `docker run ... lanlink <args>`
if [ "$#" -gt 0 ]; then
  exec lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" "$@"
fi

# ============================================================================
# Mode A: Private VPS Relay Server (`LANLINK_RELAY_SERVER=true`)
# ============================================================================
if is_true "${LANLINK_RELAY_SERVER:-false}"; then
  set -- relay-server start --foreground \
    --data-dir "$DATA_DIR" \
    --easytier-dir "$EASYTIER_DIR" \
    --port "${LANLINK_RELAY_PORT:-11010}"

  if [ -n "${LANLINK_RELAY_WHITELIST:-}" ]; then
    set -- "$@" --whitelist "$LANLINK_RELAY_WHITELIST"
  fi
  if is_true "${LANLINK_RELAY_PUBLIC:-false}"; then
    set -- "$@" --public
  fi
  if is_true "${LANLINK_RELAY_RPC_ONLY:-false}"; then
    set -- "$@" --rpc-only
  fi
  if [ -n "${LANLINK_RELAY_MBPS_LIMIT:-}" ]; then
    set -- "$@" --mbps-limit "$LANLINK_RELAY_MBPS_LIMIT"
  fi
  if is_true "${LANLINK_RELAY_KCP:-false}"; then
    set -- "$@" --kcp-relay
  fi
  if is_true "${LANLINK_RELAY_IPV6:-false}"; then
    set -- "$@" --ipv6
  fi
  if [ -n "${LANLINK_RELAY_HOST:-}" ]; then
    set -- "$@" --host "$LANLINK_RELAY_HOST"
  fi

  exec lanlink "$@"
fi

# ============================================================================
# Mode B: NAS / Home Server / Subnet Gateway / WoL Relay Daemon
# ============================================================================
# Only pass `--auto-reconnect` when the container is NOT declaratively managed by env vars;
# otherwise an older persisted room with stale subnet/WoL grants could briefly reconnect before
# this entrypoint reconciles and revokes them.
ENV_MANAGED_ROOM=0
if [ -n "${LANLINK_INVITE:-}" ] || [ -n "${LANLINK_ROOM_NAME:-}" ]; then
  ENV_MANAGED_ROOM=1
fi

echo "[LanLink Docker] Starting daemon (data_dir=$DATA_DIR, env_managed=$ENV_MANAGED_ROOM)..."
if [ "$ENV_MANAGED_ROOM" -eq 1 ]; then
  lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" daemon &
else
  lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" daemon --auto-reconnect &
fi
DAEMON_PID=$!

cleanup() {
  trap - TERM INT QUIT EXIT
  code="${1:-0}"
  echo "[LanLink Docker] Received stop signal, shutting down cleanly..."
  lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" stop --daemon >/dev/null 2>&1 || true
  kill -TERM "$DAEMON_PID" 2>/dev/null || true
  wait "$DAEMON_PID" 2>/dev/null || true
  exit "$code"
}
trap 'cleanup 0' TERM INT QUIT
trap 'cleanup $?' EXIT

# Wait until local daemon API responds (strict `--check` returns non-zero while daemon is booting)
READY=0
i=0
while [ "$i" -lt 20 ]; do
  if ! kill -0 "$DAEMON_PID" 2>/dev/null; then
    echo "[LanLink Docker] Daemon exited prematurely!" >&2
    exit 1
  fi
  if lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" status --check >/dev/null 2>&1; then
    READY=1
    break
  fi
  i=$((i + 1))
  sleep 1
done
if [ "$READY" -ne 1 ]; then
  echo "[LanLink Docker] Timed out waiting for daemon API readiness!" >&2
  cleanup 1
fi

# Auto-enable Pro mode when any Pro networking env var is configured
PRO_FLAG="${LANLINK_PRO_MODE:-}"
if [ -z "$PRO_FLAG" ] && {
  [ -n "${LANLINK_SHARE_SUBNETS:-}" ] ||
  [ -n "${LANLINK_ACCEPT_ROUTES:-}" ] ||
  is_true "${LANLINK_ALLOW_WOL_RELAY:-false}" ||
  [ -n "${LANLINK_LOCAL_VIRTUAL_IP:-}" ] ||
  is_true "${LANLINK_QUIC:-false}" ||
  is_true "${LANLINK_LATENCY_FIRST:-false}"
}; then
  PRO_FLAG="on"
fi

# Apply global preferences
set -- --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" config
CFG_CHANGED=0
if [ -n "${LANLINK_NICKNAME:-}" ]; then
  set -- "$@" --nickname "$LANLINK_NICKNAME"
  CFG_CHANGED=1
fi
if [ -n "$PRO_FLAG" ]; then
  if is_true "$PRO_FLAG"; then
    set -- "$@" --pro-mode on
  else
    set -- "$@" --pro-mode off
  fi
  CFG_CHANGED=1
fi
if [ -n "${LANLINK_KCP:-}" ]; then
  if is_true "$LANLINK_KCP"; then set -- "$@" --kcp on; else set -- "$@" --kcp off; fi
  CFG_CHANGED=1
fi
if [ -n "${LANLINK_QUIC:-}" ]; then
  if is_true "$LANLINK_QUIC"; then set -- "$@" --quic on; else set -- "$@" --quic off; fi
  CFG_CHANGED=1
fi
if [ -n "${LANLINK_LATENCY_FIRST:-}" ]; then
  if is_true "$LANLINK_LATENCY_FIRST"; then set -- "$@" --latency-first on; else set -- "$@" --latency-first off; fi
  CFG_CHANGED=1
fi
if [ "$CFG_CHANGED" -eq 1 ]; then
  lanlink "$@"
fi

# Optional custom relay nodes (comma-separated URIs)
if [ -n "${LANLINK_CUSTOM_RELAYS:-}" ]; then
  OLD_IFS="$IFS"
  set -f
  IFS=','
  for uri in $LANLINK_CUSTOM_RELAYS; do
    IFS="$OLD_IFS"
    trimmed="$(printf '%s' "$uri" | tr -d '[:space:]')"
    if [ -n "$trimmed" ]; then
      case "$trimmed" in
        -*)
          echo "[LanLink Docker] ERROR: refusing option-like relay URI in LANLINK_CUSTOM_RELAYS: $trimmed" >&2
          cleanup 1
          ;;
      esac
      lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" config --add-relay "$trimmed" || true
    fi
  done
  IFS="$OLD_IFS"
  set +f
fi

# Mode selection (`tun` default, or `no-tun` for zero-capability containers)
MODE_ARG="${LANLINK_MODE:-tun}"

# Join via invite link OR deterministic host room.
# Pass secrets/invites via environment variables (not CLI argv) so host `ps` / `docker top`
# never exposes plaintext room secrets or invite credentials.
if [ -n "${LANLINK_INVITE:-}" ]; then
  export LANLINK_INVITE
  if [ -n "${LANLINK_ROOM_SECRET:-}" ]; then
    export LANLINK_ROOM_SECRET
  fi
  set -- --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" join --mode "$MODE_ARG"
  if [ -n "${LANLINK_ROOM_LABEL:-}" ]; then
    set -- "$@" --name "$LANLINK_ROOM_LABEL"
  fi
  if [ -n "${LANLINK_LOCAL_VIRTUAL_IP:-}" ]; then
    set -- "$@" --virtual-ip "$LANLINK_LOCAL_VIRTUAL_IP"
  fi
  if is_true "${LANLINK_NO_PUBLIC_RELAYS:-false}"; then
    set -- "$@" --no-public-relays
  fi
  if [ -n "${LANLINK_PEERS:-}" ]; then
    OLD_IFS="$IFS"
    set -f
    IFS=','
    for peer_uri in $LANLINK_PEERS; do
      IFS="$OLD_IFS"
      trimmed="$(printf '%s' "$peer_uri" | tr -d '[:space:]')"
      if [ -n "$trimmed" ]; then
        case "$trimmed" in
          -*)
            echo "[LanLink Docker] ERROR: refusing option-like peer URI in LANLINK_PEERS: $trimmed" >&2
            cleanup 1
            ;;
        esac
        set -- "$@" --peer "$trimmed"
      fi
    done
    IFS="$OLD_IFS"
    set +f
  fi
  lanlink "$@"
elif [ -n "${LANLINK_ROOM_NAME:-}" ]; then
  if [ -z "${LANLINK_ROOM_SECRET:-}" ]; then
    echo "[LanLink Docker] ERROR: LANLINK_ROOM_SECRET is required when LANLINK_ROOM_NAME is set." >&2
    cleanup 1
  fi
  export LANLINK_ROOM_SECRET
  set -- --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" host \
    --mode "$MODE_ARG" \
    --room-name "$LANLINK_ROOM_NAME" \
    --no-invite
  if [ -n "${LANLINK_ROOM_LABEL:-}" ]; then
    set -- "$@" --name "$LANLINK_ROOM_LABEL"
  fi
  if [ -n "${LANLINK_LOCAL_VIRTUAL_IP:-}" ]; then
    set -- "$@" --virtual-ip "$LANLINK_LOCAL_VIRTUAL_IP"
  fi
  if is_true "${LANLINK_NO_PUBLIC_RELAYS:-false}"; then
    set -- "$@" --no-public-relays
  fi
  if [ -n "${LANLINK_PEERS:-}" ]; then
    OLD_IFS="$IFS"
    set -f
    IFS=','
    for peer_uri in $LANLINK_PEERS; do
      IFS="$OLD_IFS"
      trimmed="$(printf '%s' "$peer_uri" | tr -d '[:space:]')"
      if [ -n "$trimmed" ]; then
        case "$trimmed" in
          -*)
            echo "[LanLink Docker] ERROR: refusing option-like peer URI in LANLINK_PEERS: $trimmed" >&2
            cleanup 1
            ;;
        esac
        set -- "$@" --peer "$trimmed"
      fi
    done
    IFS="$OLD_IFS"
    set +f
  fi
  lanlink "$@"
elif [ -n "${LANLINK_ROOM_SECRET:-}" ]; then
  echo "[LanLink Docker] ERROR: LANLINK_ROOM_SECRET is set, but LANLINK_ROOM_NAME is empty (v0.9.5 removed the hardcoded default room name). Set LANLINK_ROOM_NAME explicitly or use LANLINK_INVITE." >&2
  cleanup 1
fi

# Reconcile subnet / single-device (/32) gateway rules declaratively when container manages a room:
# clearing both env vars on restart revokes previously persisted subnet/route authorizations.
# Fail closed if revocation fails so the container never runs with stale subnet/WoL grants.
if [ -n "${LANLINK_INVITE:-}" ] || [ -n "${LANLINK_ROOM_NAME:-}" ]; then
  if ! lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" subnet --clear >/dev/null; then
    echo "[LanLink Docker] ERROR: Failed to clear previous subnet/route rules; aborting to prevent stale exposure." >&2
    cleanup 1
  fi
  if [ -n "${LANLINK_SHARE_SUBNETS:-}" ]; then
    OLD_IFS="$IFS"
    set -f
    IFS=','
    for entry in $LANLINK_SHARE_SUBNETS; do
      IFS="$OLD_IFS"
      trimmed="$(printf '%s' "$entry" | tr -d '[:space:]')"
      [ -z "$trimmed" ] && continue
      case "$trimmed" in
        -*)
          echo "[LanLink Docker] ERROR: refusing option-like subnet rule in LANLINK_SHARE_SUBNETS: $trimmed" >&2
          cleanup 1
          ;;
        *=*)
          src="${trimmed%%=*}"
          dst="${trimmed#*=}"
          case "$dst" in
            -*)
              echo "[LanLink Docker] ERROR: refusing option-like subnet mapping target in LANLINK_SHARE_SUBNETS: $trimmed" >&2
              cleanup 1
              ;;
          esac
          lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" subnet --share "$src" --map "$dst"
          ;;
        *)
          lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" subnet --share "$trimmed"
          ;;
      esac
    done
    IFS="$OLD_IFS"
    set +f
  fi
  if [ -n "${LANLINK_ACCEPT_ROUTES:-}" ]; then
    OLD_IFS="$IFS"
    set -f
    IFS=','
    for cidr in $LANLINK_ACCEPT_ROUTES; do
      IFS="$OLD_IFS"
      trimmed="$(printf '%s' "$cidr" | tr -d '[:space:]')"
      [ -z "$trimmed" ] && continue
      case "$trimmed" in
        -*)
          echo "[LanLink Docker] ERROR: refusing option-like CIDR in LANLINK_ACCEPT_ROUTES: $trimmed" >&2
          cleanup 1
          ;;
      esac
      lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" subnet --accept "$trimmed"
    done
    IFS="$OLD_IFS"
    set +f
  fi

  # Reconcile signed WoL relay listener declaratively (false revokes any previously enabled relay)
  if is_true "${LANLINK_ALLOW_WOL_RELAY:-false}"; then
    lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" wol --relay on
  else
    if ! lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" wol --relay off >/dev/null; then
      echo "[LanLink Docker] ERROR: Failed to revoke previous WoL relay grant; aborting." >&2
      cleanup 1
    fi
  fi
fi

lanlink --data-dir "$DATA_DIR" --easytier-dir "$EASYTIER_DIR" status || true

# Foreground daemon already streams tracing logs directly to container stdout/stderr.
EXIT_CODE=0
wait "$DAEMON_PID" || EXIT_CODE=$?
exit "$EXIT_CODE"
