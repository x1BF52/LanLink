#!/bin/sh
# LanLink Linux / OpenWrt 一键安装 / 更新 / 卸载脚本 (233boy 风格 · 严格 POSIX sh 兼容)
# 支持架构: x86_64 / arm64 (aarch64)  ·  静态 musl 零依赖，兼容主流 Linux / NAS / 树莓派 / OpenWrt 软路由
#
# 一键安装（支持 bash 或 OpenWrt 默认 sh）:
#   sh -c "$(curl -fsSL https://raw.githubusercontent.com/x1BF52/LanLink/main/scripts/install-linux.sh)"
# 国内下载加速（仅用于下载已带 Ed25519 签名的发行包，脚本本身建议直连官方源或校验 SHA256SUMS）:
#   LANLINK_MIRROR=https://gh-proxy.org sh ./install-linux.sh
# 指定版本 / 卸载:
#   sh -c "$(curl -fsSL ...)" -- --version v0.9.7
#   sh -c "$(curl -fsSL ...)" -- --uninstall

set -eu

REPO="x1BF52/LanLink"
SERVICE_NAME="lanlink"
ACTION="install"
REQ_VERSION=""
EXPECTED_SHA256=""
NO_SERVICE=0
KEEP_DATA=0

# --- ANSI Colors (auto-disabled if not a TTY or NO_COLOR is set) ---
if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  ESC="$(printf '\033')"
  C_RESET="${ESC}[0m"
  C_BOLD="${ESC}[1m"
  C_GREEN="${ESC}[32m"
  C_CYAN="${ESC}[36m"
  C_YELLOW="${ESC}[33m"
  C_RED="${ESC}[31m"
  C_GRAY="${ESC}[90m"
else
  C_RESET="" C_BOLD="" C_GREEN="" C_CYAN="" C_YELLOW="" C_RED="" C_GRAY=""
fi

ok()   { printf '%s[OK]%s %s\n' "$C_GREEN" "$C_RESET" "$*"; }
info() { printf '%s[INFO]%s %s\n' "$C_CYAN" "$C_RESET" "$*"; }
warn() { printf '%s[WARN]%s %s\n' "$C_YELLOW" "$C_RESET" "$*"; }
err()  { printf '%s[ERR]%s %s\n' "$C_RED" "$C_RESET" "$*" >&2; }

usage() {
  cat <<'EOF'
LanLink Linux / OpenWrt 安装与管理工具

用法:
  install-linux.sh [选项]

选项:
  --version <TAG>   安装指定 Release 标签（如 v0.9.1 或 v0.9.1-rc7）
  --expected-sha256 强制校验安装包 SHA-256（由 lanlink update 验签后自动传入）
  --update          更新到最新版本（保留全部房间配置）
  --uninstall       卸载 LanLink（可配 --keep-data 保留配置）
  --keep-data       卸载时保留配置目录
  --no-service      仅安装程序，不注册 systemd / OpenWrt procd 服务
  -h, --help        显示本帮助

环境变量:
  LANLINK_MIRROR    自定义 GitHub 下载加速前缀，例如 https://gh-proxy.com/
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --version|-v)
      if [ $# -lt 2 ] || [ -z "${2:-}" ]; then
        err "选项 $1 需要提供版本号参数（例如 --version v0.9.1）"
        exit 1
      fi
      REQ_VERSION="$2"
      shift 2
      ;;
    --expected-sha256)
      if [ $# -lt 2 ] || [ -z "${2:-}" ]; then
        err "选项 $1 需要提供 64 位十六进制 SHA-256 摘要"
        exit 1
      fi
      EXPECTED_SHA256="$(printf '%s' "$2" | tr '[:upper:]' '[:lower:]')"
      case "$EXPECTED_SHA256" in
        *[!0-9a-f]*|"")
          err "--expected-sha256 格式无效"
          exit 1
          ;;
      esac
      if [ "${#EXPECTED_SHA256}" -ne 64 ]; then
        err "--expected-sha256 长度必须为 64 位十六进制字符"
        exit 1
      fi
      shift 2
      ;;
    --update|update)
      ACTION="install"
      shift
      ;;
    --uninstall|uninstall)
      ACTION="uninstall"
      shift
      ;;
    --keep-data)
      KEEP_DATA=1
      shift
      ;;
    --no-service)
      NO_SERVICE=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      err "未知参数: $1"
      usage
      exit 1
      ;;
  esac
done

IS_ROOT=0
if [ "$(id -u)" -eq 0 ]; then
  IS_ROOT=1
fi

if [ "$IS_ROOT" -eq 1 ]; then
  if [ -d /usr/local/bin ] || mkdir -p /usr/local/bin 2>/dev/null; then
    BIN_DIR="/usr/local/bin"
    LIB_DIR="/usr/local/lib/lanlink"
  else
    BIN_DIR="/usr/bin"
    LIB_DIR="/usr/lib/lanlink-cli"
  fi
  DATA_DIR="/etc/lanlink"
  UNIT_FILE="/etc/systemd/system/${SERVICE_NAME}.service"
  PROCD_INIT="/etc/init.d/${SERVICE_NAME}"
else
  BIN_DIR="${HOME}/.local/bin"
  LIB_DIR="${HOME}/.local/lib/lanlink"
  DATA_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/lanlink"
  UNIT_FILE=""
  PROCD_INIT=""
fi

has_systemd() {
  [ "$IS_ROOT" -eq 1 ] && [ "$NO_SERVICE" -eq 0 ] && [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1
}

has_procd() {
  [ "$IS_ROOT" -eq 1 ] && [ "$NO_SERVICE" -eq 0 ] && [ -x /sbin/procd ] && [ -f /etc/rc.common ]
}

install_exec() {
  # Atomic & portable replacement for coreutils `install -m 755` (avoids ETXTBSY on OpenWrt overlayfs)
  _src="$1"
  _dst="$2"
  _tmp="$(mktemp "${_dst}.new.XXXXXX")" || return 1
  if ! cp -f "$_src" "$_tmp" || ! chmod 755 "$_tmp" || ! mv -f "$_tmp" "$_dst"; then
    rm -f "$_tmp"
    return 1
  fi
}

detect_arch() {
  m="$(uname -m)"
  case "$m" in
    x86_64|amd64) echo "x86_64" ;;
    aarch64|arm64) echo "arm64" ;;
    *)
      err "暂不支持的 CPU 架构: ${m}（目前支持 x86_64 与 arm64）"
      exit 1
      ;;
  esac
}

require_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    err "缺少必需工具: $1，请先安装后重试"
    exit 1
  fi
}

fetch_url() {
  _url="$1"
  _dest="$2"
  _is_api="${3:-0}"
  if command -v curl >/dev/null 2>&1; then
    if [ "$_is_api" -eq 1 ]; then
      curl -fsSL --proto '=https' --tlsv1.2 --connect-timeout 8 --max-time 20 -H "Accept: application/vnd.github+json" -H "User-Agent: LanLink-Installer" -o "$_dest" "$_url" 2>/dev/null && [ -s "$_dest" ]
    else
      curl -fsSL --proto '=https' --tlsv1.2 --connect-timeout 8 --max-time 180 -o "$_dest" "$_url" 2>/dev/null && [ -s "$_dest" ]
    fi
  elif command -v wget >/dev/null 2>&1; then
    _wget_tls=""
    if wget --help 2>&1 | grep -q -- '--secure-protocol'; then
      _wget_tls="--secure-protocol=TLSv1_2"
    fi
    if [ "$_is_api" -eq 1 ]; then
      # shellcheck disable=SC2086
      wget -q $_wget_tls -T 15 -O "$_dest" "$_url" 2>/dev/null && [ -s "$_dest" ]
    else
      # shellcheck disable=SC2086
      wget -q $_wget_tls -T 20 -O "$_dest" "$_url" 2>/dev/null && [ -s "$_dest" ]
    fi
  else
    return 1
  fi
}

# Build candidate download URLs (respecting custom mirror + automatic CN mirror fallbacks)
download_with_mirrors() {
  _raw_url="$1"
  _out_dest="$2"
  if [ -n "${LANLINK_MIRROR:-}" ]; then
    _m="${LANLINK_MIRROR%/}"
    if fetch_url "${_m}/${_raw_url}" "$_out_dest" 0; then
      return 0
    fi
  fi
  for _cand in \
    "https://gh-proxy.org/${_raw_url}" \
    "https://hk.gh-proxy.com/${_raw_url}" \
    "https://cdn.gh-proxy.org/${_raw_url}" \
    "https://gh-proxy.com/${_raw_url}" \
    "$_raw_url"
  do
    if fetch_url "$_cand" "$_out_dest" 0; then
      return 0
    fi
  done
  return 1
}

fetch_api_json() {
  api_url="$1"
  out="$2"
  if [ -n "${LANLINK_MIRROR:-}" ]; then
    m="${LANLINK_MIRROR%/}"
    if fetch_url "${m}/${api_url}" "$out" 1; then
      return 0
    fi
  fi
  for url in "https://gh-proxy.org/${api_url}" "https://gh-proxy.com/${api_url}" "$api_url"; do
    if fetch_url "$url" "$out" 1; then
      return 0
    fi
  done
  return 1
}

resolve_release_tag() {
  arch="$1"
  if [ -n "$REQ_VERSION" ]; then
    echo "$REQ_VERSION"
    return 0
  fi

  tmp_json="$(mktemp)"
  want_asset="LanLink-cli-linux-${arch}.tar.gz"
  tag=""

  # Prefer latest stable release that actually contains Linux CLI; fall back to newest release with Linux CLI
  if fetch_api_json "https://api.github.com/repos/${REPO}/releases?per_page=10" "$tmp_json"; then
    if command -v python3 >/dev/null 2>&1; then
      tag="$(python3 - "$tmp_json" "$want_asset" <<'PY'
import json, sys
rels = json.load(open(sys.argv[1], encoding="utf-8"))
want = sys.argv[2]
stable = [r for r in rels if not r.get("draft") and not r.get("prerelease") and any(a.get("name") == want for a in r.get("assets", []))]
any_ok = [r for r in rels if not r.get("draft") and any(a.get("name") == want for a in r.get("assets", []))]
picked = stable[0] if stable else (any_ok[0] if any_ok else None)
if picked:
    print(picked.get("tag_name", ""))
PY
      )"
    else
      # Lightweight grep/sed fallback when python3 is absent (OpenWrt / Alpine / minimal NAS):
      # strictly use /releases/latest so draft/prerelease tags are never picked accidentally.
      tmp_latest="$(mktemp)"
      if fetch_api_json "https://api.github.com/repos/${REPO}/releases/latest" "$tmp_latest"; then
        tag="$(grep -o '"tag_name"[[:space:]]*:[[:space:]]*"[^"]*"' "$tmp_latest" | head -n 1 | sed 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)"/\1/')"
      fi
      rm -f "$tmp_latest"
    fi
  fi
  rm -f "$tmp_json"

  if [ -z "$tag" ]; then
    err "无法自动获取最新版本信息，请使用 --version <标签> 指定版本，或设置 LANLINK_MIRROR"
    exit 1
  fi
  echo "$tag"
}

# Official LanLink release Ed25519 verifying key (matches core/src/updater.rs)
LANLINK_RELEASE_PUBKEY_B64="WqFhBkXfu11ct/wBtbbsUWn8yqPq74J2SrhkSvtOCuQ="
LANLINK_RELEASE_PUBKEY_SPKI_B64="MCowBQYDK2VwAyEAWqFhBkXfu11ct/wBtbbsUWn8yqPq74J2SrhkSvtOCuQ="

sha256_of_file() {
  _path="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$_path" | awk '{print tolower($1)}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$_path" | awk '{print tolower($1)}'
  elif command -v python3 >/dev/null 2>&1; then
    python3 -c 'import hashlib,sys; h=hashlib.sha256(); f=open(sys.argv[1],"rb"); [h.update(c) for c in iter(lambda:f.read(65536),b"")]; f.close(); print(h.hexdigest())' "$_path"
  else
    return 1
  fi
}

# Verify SHA256SUMS against SHA256SUMS.sig using the embedded Ed25519 public key.
# Return codes:
#   0 = Ed25519 signature verified
#   1 = signature invalid / malformed (HARD FAIL)
#   2 = neither Ed25519-capable openssl nor python3 available on this host
verify_ed25519_manifest() {
  _manifest_path="$1"
  _sig_path="$2"
  _work_dir="$3"

  _manifest_sha="$(sha256_of_file "$_manifest_path" 2>/dev/null || true)"
  if [ "${#_manifest_sha}" -ne 64 ]; then
    err "无法计算 SHA256SUMS 摘要以验证 Ed25519 签名"
    return 1
  fi

  _sig_raw="$(tr -d ' \t\r\n' < "$_sig_path" 2>/dev/null || true)"
  case "$_sig_raw" in
    v1:*) _sig_b64="${_sig_raw#v1:}" ;;
    *) _sig_b64="$_sig_raw" ;;
  esac
  if [ -z "$_sig_b64" ]; then
    err "SHA256SUMS.sig 为空或格式无效"
    return 1
  fi

  # Method 1: OpenSSL 1.1.1+ / 3.x (supports Ed25519 pkeyutl -verify -rawin)
  if command -v openssl >/dev/null 2>&1; then
    _pub_pem="${_work_dir}/lanlink_release_pub.pem"
    # Always start printf format with '%s' so dash (/bin/sh on Debian/Ubuntu) never treats '-----' as an option!
    printf '%s\n%s\n%s\n' \
      '-----BEGIN PUBLIC KEY-----' \
      "$LANLINK_RELEASE_PUBKEY_SPKI_B64" \
      '-----END PUBLIC KEY-----' > "$_pub_pem"
    if openssl pkey -pubin -in "$_pub_pem" -noout >/dev/null 2>&1 && \
       openssl pkeyutl -help 2>&1 | grep -q -- '-rawin'; then
      _msg_file="${_work_dir}/lanlink_sig_msg.bin"
      _sig_bin="${_work_dir}/lanlink_sig_raw.bin"
      printf 'LanLink-Release-v1\n%s' "$_manifest_sha" > "$_msg_file"
      if printf '%s' "$_sig_b64" | openssl base64 -d -A > "$_sig_bin" 2>/dev/null; then
        _sig_size="$(wc -c < "$_sig_bin" | tr -d '[:space:]')"
        if [ "$_sig_size" = "64" ] && \
           openssl pkeyutl -verify -pubin -inkey "$_pub_pem" -rawin \
             -in "$_msg_file" -sigfile "$_sig_bin" >/dev/null 2>&1; then
          ok "官方 Ed25519 数字签名校验通过 (OpenSSL)"
          return 0
        fi
      fi
      err "官方 Ed25519 数字签名校验失败（SHA256SUMS.sig 无效或被篡改），已拒绝安装！"
      return 1
    fi
  fi

  # Method 2: Pure Python 3 stdlib RFC 8032 Ed25519 verifier (zero external packages)
  if command -v python3 >/dev/null 2>&1; then
    if python3 - "$LANLINK_RELEASE_PUBKEY_B64" "$_manifest_sha" "$_sig_b64" <<'PY'
import base64, hashlib, sys
pub = base64.b64decode(sys.argv[1])
msg = b"LanLink-Release-v1\n" + sys.argv[2].encode("ascii")
try:
    sig = base64.b64decode(sys.argv[3], validate=True)
except Exception:
    sys.exit(1)
if len(pub) != 32 or len(sig) != 64:
    sys.exit(1)
p = (1 << 255) - 19
L = (1 << 252) + 27742317777372353535851937790883648493
d = (-121665 * pow(121666, p - 2, p)) % p
I = pow(2, (p - 1) // 4, p)
def xrecover(y):
    xx = (y * y - 1) * pow(d * y * y + 1, p - 2, p) % p
    x = pow(xx, (p + 3) // 8, p)
    if (x * x - xx) % p != 0:
        x = (x * I) % p
    if (x * x - xx) % p != 0:
        return None
    if x & 1:
        x = p - x
    return x
def decode_point(b):
    n = int.from_bytes(b, "little")
    y = n & ((1 << 255) - 1)
    if y >= p:
        return None
    sign = n >> 255
    x = xrecover(y)
    if x is None or (x == 0 and sign):
        return None
    if (x & 1) != sign:
        x = p - x
    return (x, y, 1, (x * y) % p)
def add(P, Q):
    x1, y1, z1, t1 = P
    x2, y2, z2, t2 = Q
    A = (y1 - x1) * (y2 - x2) % p
    B = (y1 + x1) * (y2 + x2) % p
    C = 2 * d * t1 * t2 % p
    D = 2 * z1 * z2 % p
    E = (B - A) % p
    F = (D - C) % p
    G = (D + C) % p
    H = (B + A) % p
    return (E * F % p, G * H % p, F * G % p, E * H % p)
def scalarmult(P, e):
    Q = (0, 1, 1, 0)
    while e > 0:
        if e & 1:
            Q = add(Q, P)
        P = add(P, P)
        e >>= 1
    return Q
def eq(P, Q):
    return (P[0] * Q[2] - Q[0] * P[2]) % p == 0 and (P[1] * Q[2] - Q[1] * P[2]) % p == 0
By = 4 * pow(5, p - 2, p) % p
Bx = xrecover(By)
if Bx & 1:
    Bx = p - Bx
B = (Bx, By, 1, Bx * By % p)
A = decode_point(pub)
R = decode_point(sig[:32])
S = int.from_bytes(sig[32:], "little")
if A is None or R is None or S >= L:
    sys.exit(1)
h = int.from_bytes(hashlib.sha512(sig[:32] + pub + msg).digest(), "little") % L
sys.exit(0 if eq(scalarmult(B, S), add(R, scalarmult(A, h))) else 1)
PY
    then
      ok "官方 Ed25519 数字签名校验通过 (Python3)"
      return 0
    else
      err "官方 Ed25519 数字签名校验失败（SHA256SUMS.sig 无效或被篡改），已拒绝安装！"
      return 1
    fi
  fi

  return 2
}

verify_sha256_value() {
  tar_path="$1"
  expected="$2"
  case "$expected" in
    *[!0-9a-f]*|"")
      err "SHA-256 校验值格式无效"
      return 1
      ;;
  esac
  if [ "${#expected}" -ne 64 ]; then
    err "SHA-256 校验值长度无效"
    return 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$tar_path" | awk '{print tolower($1)}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$tar_path" | awk '{print tolower($1)}')"
  else
    err "缺少 sha256sum / shasum，无法校验安装包完整性"
    return 1
  fi
  if [ "$actual" != "$expected" ]; then
    err "SHA-256 校验失败！预期: ${expected}，实际: ${actual}"
    return 1
  fi
  short_hash="$(printf '%s' "$actual" | cut -c1-16)"
  ok "SHA-256 完整性校验通过 (${short_hash}...)"
}

verify_sha256() {
  tar_path="$1"
  sha_path="$2"
  target_name="${3:-}"
  expected_tag="${4:-}"
  if [ -n "$expected_tag" ]; then
    signed_tag="$(awk '/^#[[:space:]]*lanlink-release-tag:/ { sub(/^#[[:space:]]*lanlink-release-tag:[[:space:]]*/, ""); gsub(/[[:space:]]+$/, ""); print; exit }' "$sha_path")"
    case "$sha_path" in
      */SHA256SUMS|SHA256SUMS)
        if [ -z "$signed_tag" ] || [ "$signed_tag" != "$expected_tag" ]; then
          err "SHA256SUMS 缺少或版本标签 (${signed_tag:-空}) 与目标版本 (${expected_tag}) 不一致，已拒绝安装"
          return 1
        fi
        ;;
      *)
        if [ -n "$signed_tag" ] && [ "$signed_tag" != "$expected_tag" ]; then
          err "校验清单版本标签 (${signed_tag}) 与目标版本 (${expected_tag}) 不一致，已拒绝安装"
          return 1
        fi
        ;;
    esac
  fi
  expected=""
  if [ -n "$target_name" ]; then
    expected="$(awk -v target="$target_name" '
      /^[[:space:]]*#/ { next }
      NF >= 2 {
        f = $2
        sub(/^\*/, "", f)
        sub(/^\.\//, "", f)
        if (f == target) { print tolower($1); exit }
      }
    ' "$sha_path")"
  fi
  if [ -z "$expected" ]; then
    case "$sha_path" in
      */SHA256SUMS|SHA256SUMS)
        err "SHA256SUMS 中未找到 ${target_name} 的校验条目"
        return 1
        ;;
      *)
        expected="$(awk '!/^[[:space:]]*#/ && NF >= 1 { print tolower($1); exit }' "$sha_path")"
        ;;
    esac
  fi
  verify_sha256_value "$tar_path" "$expected"
}

do_uninstall() {
  printf '\n%s============================================================%s\n' "$C_CYAN" "$C_RESET"
  printf '%s  卸载 LanLink Linux / OpenWrt CLI%s\n' "$C_BOLD" "$C_RESET"
  printf '%s============================================================%s\n' "$C_CYAN" "$C_RESET"

  if [ -x "${BIN_DIR}/lanlink" ]; then
    "${BIN_DIR}/lanlink" stop --daemon >/dev/null 2>&1 || true
  fi
  if has_systemd && [ -f "$UNIT_FILE" ]; then
    info "停止并移除 systemd 服务 (${SERVICE_NAME}.service)..."
    systemctl disable --now "${SERVICE_NAME}" >/dev/null 2>&1 || true
    rm -f "$UNIT_FILE"
    systemctl daemon-reload >/dev/null 2>&1 || true
  fi
  if has_systemd && [ -f "/etc/systemd/system/lanlink-relay.service" ]; then
    info "停止并移除私有中继 systemd 服务 (lanlink-relay.service)..."
    systemctl disable --now "lanlink-relay" >/dev/null 2>&1 || true
    rm -f "/etc/systemd/system/lanlink-relay.service"
    systemctl daemon-reload >/dev/null 2>&1 || true
  fi
  if [ -n "${PROCD_INIT:-}" ] && [ -f "$PROCD_INIT" ]; then
    info "停止并移除 OpenWrt procd 服务 (${PROCD_INIT})..."
    "$PROCD_INIT" stop >/dev/null 2>&1 || true
    "$PROCD_INIT" disable >/dev/null 2>&1 || true
    rm -f "$PROCD_INIT"
  fi
  if [ -f "/etc/init.d/lanlink-relay" ]; then
    info "停止并移除 OpenWrt 私有中继服务 (/etc/init.d/lanlink-relay)..."
    "/etc/init.d/lanlink-relay" stop >/dev/null 2>&1 || true
    "/etc/init.d/lanlink-relay" disable >/dev/null 2>&1 || true
    rm -f "/etc/init.d/lanlink-relay"
  fi

  rm -f "${BIN_DIR}/lanlink" "${BIN_DIR}/lanlink-cli"
  rm -rf "$LIB_DIR"

  if [ "$KEEP_DATA" -eq 0 ] && [ -d "$DATA_DIR" ]; then
    if [ -t 0 ]; then
      printf '是否同时删除配置与房间数据目录 %s ? [y/N]: ' "$DATA_DIR"
      read -r ans || ans=""
      case "$ans" in
        [Yy]*)
          rm -rf "$DATA_DIR"
          ok "已删除配置目录: $DATA_DIR"
          ;;
        *)
          info "已保留配置目录: $DATA_DIR"
          ;;
      esac
    else
      info "非交互卸载默认保留配置目录: $DATA_DIR"
    fi
  fi

  ok "LanLink 已卸载完成。"
}

do_install() {
  require_cmd tar
  if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
    err "请先安装 curl 或 wget"
    exit 1
  fi

  arch="$(detect_arch)"
  mode_label="用户级/免Root"
  if has_systemd; then
    mode_label="系统级/systemd"
  elif has_procd; then
    mode_label="OpenWrt/procd"
  elif [ "$IS_ROOT" -eq 1 ]; then
    mode_label="系统级/后台常驻"
  fi

  printf '\n%s============================================================%s\n' "$C_CYAN" "$C_RESET"
  printf '%s  LanLink Linux 一键安装程序 (架构: %s · %s)%s\n' "$C_BOLD" "$arch" "$mode_label" "$C_RESET"
  printf '%s============================================================%s\n' "$C_CYAN" "$C_RESET"

  info "正在检测最新可用版本..."
  tag="$(resolve_release_tag "$arch")"
  ok "目标版本: ${tag}"

  # Anti-downgrade guard: when upgrading automatically (without explicit --version), refuse if a
  # stale mirror returns an older SemVer (including prerelease downgrade like 0.9.8 -> 0.9.8-rc1)
  # than the already-installed lanlink binary.
  if [ -z "$REQ_VERSION" ] && [ -x "${BIN_DIR}/lanlink" ]; then
    cur_ver="$("${BIN_DIR}/lanlink" --version 2>/dev/null | awk '{for(i=1;i<=NF;i++) if($i ~ /^v?[0-9]+\.[0-9]+\.[0-9]+/) { sub(/^v/, "", $i); print $i; exit }}' || true)"
    new_ver_full="$(printf '%s' "$tag" | sed 's/^v//')"
    if [ -n "$cur_ver" ] && [ -n "$new_ver_full" ]; then
      if awk -v a="$new_ver_full" -v b="$cur_ver" '
        BEGIN {
          apre = ""; bpre = "";
          if (index(a, "-") > 0) { apre = substr(a, index(a, "-") + 1); a = substr(a, 1, index(a, "-") - 1); }
          if (index(b, "-") > 0) { bpre = substr(b, index(b, "-") + 1); b = substr(b, 1, index(b, "-") - 1); }
          split(a, av, "."); split(b, bv, ".");
          for (i = 1; i <= 3; i++) {
            ai = av[i] + 0; bi = bv[i] + 0;
            if (ai < bi) exit 0;
            if (ai > bi) exit 1;
          }
          # Same major.minor.patch: prerelease < stable
          if (apre != "" && bpre == "") exit 0;
          if (apre == "" && bpre != "") exit 1;
          if (apre != "" && bpre != "") {
            # Compare dot-separated or alpha+numeric prerelease identifiers numerically (e.g. rc9 < rc10)
            na = split(apre, ap, "."); nb = split(bpre, bp, ".");
            nmax = (na > nb) ? na : nb;
            for (i = 1; i <= nmax; i++) {
              if (i > na) exit 0;
              if (i > nb) exit 1;
              xa = ap[i]; xb = bp[i];
              if (xa == xb) continue;
              if (xa ~ /^[0-9]+$/ && xb ~ /^[0-9]+$/) {
                if ((xa + 0) < (xb + 0)) exit 0;
                if ((xa + 0) > (xb + 0)) exit 1;
              } else {
                # Split optional alpha prefix + numeric suffix (e.g. rc10 vs rc9)
                pa = xa; sub(/[0-9]+$/, "", pa); sa = substr(xa, length(pa) + 1);
                pb = xb; sub(/[0-9]+$/, "", pb); sb = substr(xb, length(pb) + 1);
                if (pa == pb && sa != "" && sb != "") {
                  if ((sa + 0) < (sb + 0)) exit 0;
                  if ((sa + 0) > (sb + 0)) exit 1;
                } else {
                  if (xa < xb) exit 0;
                  if (xa > xb) exit 1;
                }
              }
            }
          }
          exit 1;
        }'; then
        err "检测到目标版本 (${tag}) 低于当前已安装版本 (v${cur_ver})，疑似镜像缓存过期，已拒绝降级！如确需回退请显式传 --version ${tag}"
        exit 1
      fi
    fi
  fi

  tar_name="LanLink-cli-linux-${arch}.tar.gz"
  base_url="https://github.com/${REPO}/releases/download/${tag}"
  tmp_dir="$(mktemp -d)"
  lock_dir="${DATA_DIR}/.install.lock"
  mkdir -p "$DATA_DIR"
  if ! mkdir "$lock_dir" 2>/dev/null; then
    stale_pid=""
    if [ -f "${lock_dir}/pid" ]; then
      stale_pid="$(cat "${lock_dir}/pid" 2>/dev/null || true)"
    else
      # Give a concurrent installer that just created the lock directory a moment to write its PID.
      sleep 1
      if [ -f "${lock_dir}/pid" ]; then
        stale_pid="$(cat "${lock_dir}/pid" 2>/dev/null || true)"
      fi
    fi
    is_stale=0
    case "$stale_pid" in
      ''|*[!0-9]*) is_stale=1 ;;
      *)
        if ! kill -0 "$stale_pid" 2>/dev/null; then
          is_stale=1
        fi
        ;;
    esac
    if [ "$is_stale" -eq 1 ]; then
      # Atomically claim the stale lock via mv so two concurrent callers can never delete each other's new lock.
      stale_claimed="${lock_dir}.stale.$$"
      if mv "$lock_dir" "$stale_claimed" 2>/dev/null; then
        warn "检测到残留的安装锁（PID ${stale_pid:-空}），正在自动清理并重试..."
        rm -rf "$stale_claimed"
      fi
      if ! mkdir "$lock_dir" 2>/dev/null; then
        rm -rf "$tmp_dir"
        err "检测到另一个 LanLink 安装/升级进程正在运行（锁目录：${lock_dir}），请稍候重试"
        exit 1
      fi
    else
      rm -rf "$tmp_dir"
      err "检测到另一个 LanLink 安装/升级进程正在运行（锁目录：${lock_dir}），请稍候重试"
      exit 1
    fi
  fi
  trap 'rm -rf "${tmp_dir:-}" "${lock_dir:-}"' EXIT
  if ! printf '%s\n' "$$" > "${lock_dir}/pid" 2>/dev/null; then
    err "无法写入安装锁 PID 文件：${lock_dir}/pid"
    exit 1
  fi

  info "正在下载 ${tar_name}（自动支持国内加速镜像回退）..."
  if ! download_with_mirrors "${base_url}/${tar_name}" "${tmp_dir}/${tar_name}"; then
    err "下载 ${tar_name} 失败，请检查网络或设置 LANLINK_MIRROR"
    exit 1
  fi
  if [ -n "$EXPECTED_SHA256" ]; then
    verify_sha256_value "${tmp_dir}/${tar_name}" "$EXPECTED_SHA256"
  else
    sha_file="${tmp_dir}/SHA256SUMS"
    sig_file="${tmp_dir}/SHA256SUMS.sig"
    if ! download_with_mirrors "${base_url}/SHA256SUMS" "$sha_file"; then
      err "下载统一校验清单 SHA256SUMS 失败，已拒绝安装（避免无版本标签回退）"
      exit 1
    fi
    if download_with_mirrors "${base_url}/SHA256SUMS.sig" "$sig_file"; then
      verify_rc=0
      verify_ed25519_manifest "$sha_file" "$sig_file" "$tmp_dir" || verify_rc=$?
      if [ "$verify_rc" -eq 1 ]; then
        exit 1
      elif [ "$verify_rc" -eq 2 ]; then
        # Host lacks both Ed25519-capable OpenSSL and Python3 (e.g. minimal BusyBox OpenWrt):
        # refuse untrusted third-party mirrors and require direct HTTPS fetch of SHA256SUMS from github.com.
        warn "本机未安装支持 Ed25519 的 openssl 或 python3，无法离线验签 SHA256SUMS.sig。"
        if [ -n "${LANLINK_MIRROR:-}" ]; then
          err "无 Ed25519 验签工具时禁止信任自定义镜像 LANLINK_MIRROR，请先安装 openssl-util 或 python3 后重试"
          exit 1
        fi
        info "正在强制直连 GitHub 官方 HTTPS 获取 SHA256SUMS 以保证完整性..."
        if ! fetch_url "${base_url}/SHA256SUMS" "$sha_file" 0; then
          err "无法直连 GitHub 官方校验清单且缺少 Ed25519 验签工具，已拒绝信任第三方镜像并中止安装"
          exit 1
        fi
      fi
    else
      err "下载官方签名文件 SHA256SUMS.sig 失败，已拒绝安装以防镜像篡改"
      exit 1
    fi

    verify_sha256 "${tmp_dir}/${tar_name}" "$sha_file" "$tar_name" "$tag"
  fi

  info "正在解压并安装..."
  if ! tar -tzf "${tmp_dir}/${tar_name}" > "${tmp_dir}/tar.list"; then
    err "压缩包已损坏，无法读取目录列表"
    exit 1
  fi
  if grep -qE '(^/|^\.\.$|^\.\./|/\.\./|/\.\.$)' "${tmp_dir}/tar.list"; then
    err "压缩包包含非法路径，已拒绝解压"
    exit 1
  fi
  if ! tar -tvzf "${tmp_dir}/${tar_name}" > "${tmp_dir}/tar.verbose"; then
    err "压缩包已损坏，无法读取详细目录列表"
    exit 1
  fi
  pkg_dir_name="lanlink-cli-linux-${arch}"
  if ! awk -v pkgdir="$pkg_dir_name" '
    /^[hcbps]/ { exit 2 }
    /^l/ {
      # Normalize spacing around "->" to handle both GNU tar ("a -> b") and BusyBox tar ("a->b")
      line = $0
      gsub(/[[:space:]]*->[[:space:]]*/, " -> ", line)
      if (line !~ ("(^|[[:space:]])(\\.\\/)?" pkgdir "\\/lanlink-cli -> lanlink$")) {
        exit 2
      }
    }
  ' "${tmp_dir}/tar.verbose"; then
    err "压缩包包含非法链接或设备节点条目（仅允许 lanlink-cli -> lanlink 软链），已拒绝解压"
    exit 1
  fi
  tar -xzf "${tmp_dir}/${tar_name}" -C "$tmp_dir"
  extracted="${tmp_dir}/lanlink-cli-linux-${arch}"
  src_bin=""
  if [ -f "${extracted}/lanlink" ]; then
    src_bin="${extracted}/lanlink"
  elif [ -f "${extracted}/lanlink-cli" ]; then
    src_bin="${extracted}/lanlink-cli"
  else
    err "压缩包内未找到 lanlink 可执行文件"
    exit 1
  fi
  if [ ! -f "${extracted}/bin/easytier-core" ] || [ ! -f "${extracted}/bin/easytier-cli" ]; then
    err "压缩包内缺少 bin/easytier-core 或 bin/easytier-cli，已中止安装（旧服务未受影响）"
    exit 1
  fi

  # Gracefully stop running daemon before replacing binaries (preserve autostart_rooms.json!)
  # Record previous service state so we can roll back and restart on failure
  was_systemd_active=0
  was_procd_active=0

  rollback_binaries() {
    warn "安装新版本二进制失败，正在回滚旧版本并恢复服务..."
    for _rollback_target in "${BIN_DIR}/lanlink" "${LIB_DIR}/bin/easytier-core" "${LIB_DIR}/bin/easytier-cli"; do
      rm -f "${_rollback_target}.new" || true
      if [ -f "${_rollback_target}.bak" ]; then
        mv -f "${_rollback_target}.bak" "${_rollback_target}" 2>/dev/null || true
      elif [ -f "${_rollback_target}.absent" ]; then
        rm -f "${_rollback_target}" || true
        rm -f "${_rollback_target}.absent" || true
      fi
    done
    if [ "$was_systemd_active" -eq 1 ]; then
      systemctl start "${SERVICE_NAME}" >/dev/null 2>&1 || true
    fi
    if [ "$was_procd_active" -eq 1 ] && [ -n "${PROCD_INIT:-}" ] && [ -f "$PROCD_INIT" ]; then
      "$PROCD_INIT" start >/dev/null 2>&1 || true
    fi
  }

  stage_binary() {
    _stage_src="$1"
    _stage_dst="$2"
    cp -f "$_stage_src" "$_stage_dst" 2>/dev/null || return 1
    chmod 0755 "$_stage_dst" 2>/dev/null || return 1
  }

  commit_binary() {
    _commit_dst="$1"
    if [ -e "$_commit_dst" ] || [ -L "$_commit_dst" ]; then
      mv -f "$_commit_dst" "${_commit_dst}.bak" 2>/dev/null || return 1
    else
      : > "${_commit_dst}.absent" 2>/dev/null || return 1
    fi
    mv -f "${_commit_dst}.new" "$_commit_dst" 2>/dev/null || return 1
  }

  if has_systemd && systemctl is-active --quiet "${SERVICE_NAME}" 2>/dev/null; then
    was_systemd_active=1
    info "正在停止旧版 systemd 服务以执行平滑升级..."
    systemctl stop "${SERVICE_NAME}" || true
  elif has_procd && [ -f "$PROCD_INIT" ]; then
    if pidof lanlink >/dev/null 2>&1 || "$PROCD_INIT" running >/dev/null 2>&1; then
      was_procd_active=1
      info "正在停止旧版 OpenWrt procd 服务以执行平滑升级..."
    fi
    "$PROCD_INIT" stop >/dev/null 2>&1 || true
  elif [ -x "${BIN_DIR}/lanlink" ]; then
    "${BIN_DIR}/lanlink" stop --daemon >/dev/null 2>&1 || true
  fi

  mkdir -p "$BIN_DIR" "${LIB_DIR}/bin" "$DATA_DIR"
  chmod 700 "$DATA_DIR" 2>/dev/null || true
  rm -f "${BIN_DIR}/lanlink.bak" "${BIN_DIR}/lanlink.absent" "${LIB_DIR}/bin/easytier-core.bak" "${LIB_DIR}/bin/easytier-core.absent" "${LIB_DIR}/bin/easytier-cli.bak" "${LIB_DIR}/bin/easytier-cli.absent"

  if ! stage_binary "$src_bin" "${BIN_DIR}/lanlink.new" ||
     ! stage_binary "${extracted}/bin/easytier-core" "${LIB_DIR}/bin/easytier-core.new" ||
     ! stage_binary "${extracted}/bin/easytier-cli" "${LIB_DIR}/bin/easytier-cli.new"; then
    rollback_binaries
    exit 1
  fi

  if ! commit_binary "${BIN_DIR}/lanlink" ||
     ! commit_binary "${LIB_DIR}/bin/easytier-core" ||
     ! commit_binary "${LIB_DIR}/bin/easytier-cli"; then
    rollback_binaries
    exit 1
  fi

  if ! ln -sf "${BIN_DIR}/lanlink" "${BIN_DIR}/lanlink-cli"; then
    rollback_binaries
    exit 1
  fi

  # Preserve bundled MIT license, third-party notices, and full GNU license texts alongside installed binaries
  for _notice in LICENSE THIRD_PARTY_NOTICES.md; do
    if [ -f "${extracted}/${_notice}" ]; then
      cp -f "${extracted}/${_notice}" "${LIB_DIR}/${_notice}" 2>/dev/null || true
    fi
  done
  if [ -d "${extracted}/licenses" ]; then
    rm -rf "${LIB_DIR}/licenses" 2>/dev/null || true
    cp -a "${extracted}/licenses" "${LIB_DIR}/licenses" 2>/dev/null || true
  fi

  # Cache a local copy of this installer for instant offline uninstall
  if [ -f "${extracted}/install-linux.sh" ]; then
    install_exec "${extracted}/install-linux.sh" "${LIB_DIR}/install-linux.sh" || true
  elif [ -f "$0" ]; then
    case "$0" in
      /dev/fd/*|/proc/self/fd/*) ;;
      *)
        cp -f "$0" "${LIB_DIR}/install-linux.sh" 2>/dev/null || true
        chmod 755 "${LIB_DIR}/install-linux.sh" 2>/dev/null || true
        ;;
    esac
  fi

  if has_systemd; then
    info "正在配置并启动 systemd 后台常驻服务 (${SERVICE_NAME}.service)..."
    unit_existed=0
    if [ -f "$UNIT_FILE" ]; then
      unit_existed=1
      cp -f "$UNIT_FILE" "${UNIT_FILE}.bak" 2>/dev/null || true
    fi
    if ! cat > "$UNIT_FILE" <<EOF
[Unit]
Description=LanLink Virtual LAN Daemon
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart="${BIN_DIR}/lanlink" daemon --data-dir "${DATA_DIR}" --easytier-dir "${LIB_DIR}/bin" --auto-reconnect
Restart=on-failure
RestartSec=3
LimitNOFILE=65536
PrivateTmp=true
NoNewPrivileges=true

[Install]
WantedBy=multi-user.target
EOF
    then
      if [ "$unit_existed" -eq 1 ]; then
        [ -f "${UNIT_FILE}.bak" ] && mv -f "${UNIT_FILE}.bak" "$UNIT_FILE" 2>/dev/null || true
      else
        rm -f "$UNIT_FILE" "${UNIT_FILE}.bak" 2>/dev/null || true
      fi
      rollback_binaries
      exit 1
    fi
    if ! systemctl daemon-reload || ! systemctl enable --now "${SERVICE_NAME}"; then
      warn "新版 systemd 服务启动失败，正在自动回滚旧版..."
      if [ "$unit_existed" -eq 1 ]; then
        [ -f "${UNIT_FILE}.bak" ] && mv -f "${UNIT_FILE}.bak" "$UNIT_FILE" 2>/dev/null || true
      else
        systemctl disable "${SERVICE_NAME}" >/dev/null 2>&1 || true
        rm -f "$UNIT_FILE" "${UNIT_FILE}.bak" 2>/dev/null || true
      fi
      systemctl daemon-reload >/dev/null 2>&1 || true
      rollback_binaries
      exit 1
    fi
    _ready=0
    _i=0
    while [ "$_i" -lt 12 ]; do
      if "${BIN_DIR}/lanlink" --data-dir "$DATA_DIR" --easytier-dir "${LIB_DIR}/bin" status --check >/dev/null 2>&1; then
        _ready=1
        break
      fi
      _i=$((_i + 1))
      sleep 1
    done
    if [ "$_ready" -ne 1 ]; then
      warn "新版 systemd 守护进程未通过健康检查 (status --check)，正在自动回滚旧版..."
      systemctl stop "${SERVICE_NAME}" >/dev/null 2>&1 || true
      if [ "$unit_existed" -eq 1 ]; then
        [ -f "${UNIT_FILE}.bak" ] && mv -f "${UNIT_FILE}.bak" "$UNIT_FILE" 2>/dev/null || true
      else
        systemctl disable "${SERVICE_NAME}" >/dev/null 2>&1 || true
        rm -f "$UNIT_FILE" "${UNIT_FILE}.bak" 2>/dev/null || true
      fi
      systemctl daemon-reload >/dev/null 2>&1 || true
      rollback_binaries
      exit 1
    fi
    rm -f "${UNIT_FILE}.bak"
    ok "systemd 后台服务已启动并通过健康检查（开机自启已开启）"
  elif has_procd; then
    info "检测到 OpenWrt 环境，正在配置并启动 procd 常驻服务 (${PROCD_INIT})..."
    procd_existed=0
    if [ -f "$PROCD_INIT" ]; then
      procd_existed=1
      cp -f "$PROCD_INIT" "${PROCD_INIT}.bak" 2>/dev/null || true
    fi
    if ! cat > "$PROCD_INIT" <<EOF
#!/bin/sh /etc/rc.common

START=99
STOP=15
USE_PROCD=1

start_service() {
  mkdir -p "${DATA_DIR}"
  chmod 700 "${DATA_DIR}" 2>/dev/null || true
  procd_open_instance
  procd_set_param command "${BIN_DIR}/lanlink" daemon --data-dir "${DATA_DIR}" --easytier-dir "${LIB_DIR}/bin" --auto-reconnect
  procd_set_param respawn 3600 5 5
  procd_set_param stdout 1
  procd_set_param stderr 1
  procd_set_param limits nofile="65536 65536"
  procd_close_instance
}

reload_service() {
  stop
  start
}

service_triggers() {
  procd_add_reload_trigger "network"
}
EOF
    then
      if [ "$procd_existed" -eq 1 ]; then
        [ -f "${PROCD_INIT}.bak" ] && mv -f "${PROCD_INIT}.bak" "$PROCD_INIT" 2>/dev/null || true
      else
        rm -f "$PROCD_INIT" "${PROCD_INIT}.bak" 2>/dev/null || true
      fi
      rollback_binaries
      exit 1
    fi
    if ! chmod 755 "$PROCD_INIT" || ! "$PROCD_INIT" enable || ! "$PROCD_INIT" start; then
      warn "新版 OpenWrt procd 服务启动失败，正在自动回滚旧版..."
      if [ "$procd_existed" -eq 1 ]; then
        [ -f "${PROCD_INIT}.bak" ] && mv -f "${PROCD_INIT}.bak" "$PROCD_INIT" 2>/dev/null || true
      else
        "$PROCD_INIT" disable >/dev/null 2>&1 || true
        rm -f "$PROCD_INIT" "${PROCD_INIT}.bak" 2>/dev/null || true
      fi
      rollback_binaries
      exit 1
    fi
    _ready=0
    _i=0
    while [ "$_i" -lt 12 ]; do
      if "${BIN_DIR}/lanlink" --data-dir "$DATA_DIR" --easytier-dir "${LIB_DIR}/bin" status --check >/dev/null 2>&1; then
        _ready=1
        break
      fi
      _i=$((_i + 1))
      sleep 1
    done
    if [ "$_ready" -ne 1 ]; then
      warn "新版 OpenWrt procd 守护进程未通过健康检查 (status --check)，正在自动回滚旧版..."
      "$PROCD_INIT" stop >/dev/null 2>&1 || true
      if [ "$procd_existed" -eq 1 ]; then
        [ -f "${PROCD_INIT}.bak" ] && mv -f "${PROCD_INIT}.bak" "$PROCD_INIT" 2>/dev/null || true
      else
        "$PROCD_INIT" disable >/dev/null 2>&1 || true
        rm -f "$PROCD_INIT" "${PROCD_INIT}.bak" 2>/dev/null || true
      fi
      rollback_binaries
      exit 1
    fi
    rm -f "${PROCD_INIT}.bak"
    ok "OpenWrt procd 后台服务已启动并通过健康检查（开机自启已开启）"
    if [ ! -e /dev/net/tun ]; then
      warn "未检测到 /dev/net/tun 虚拟网卡设备；如需启用 TUN 子网网关请先安装：opkg update && opkg install kmod-tun"
    fi
  else
    if [ "$IS_ROOT" -eq 0 ]; then
      warn "当前为普通用户安装：TUN 模式需要 root/CAP_NET_ADMIN，免权限隧道 (No-TUN) 可直接后台常驻运行。"
      case ":${PATH}:" in
        *":${BIN_DIR}:"*) ;;
        *)
          warn "请将 ${BIN_DIR} 加入 PATH：echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.bashrc && source ~/.bashrc"
          ;;
      esac
    else
      info "未检测到 systemd / procd，后续执行 lanlink 时将自动在后台拉起常驻守护进程。"
    fi
  fi

  # Remove rollback backups ONLY after binaries and service manager startup have succeeded.
  rm -f "${BIN_DIR}/lanlink.bak" "${BIN_DIR}/lanlink.absent" "${LIB_DIR}/bin/easytier-core.bak" "${LIB_DIR}/bin/easytier-core.absent" "${LIB_DIR}/bin/easytier-cli.bak" "${LIB_DIR}/bin/easytier-cli.absent"

  printf '\n%s============================================================%s\n' "$C_GREEN" "$C_RESET"
  printf '%s  🎉 LanLink %s 安装完成！%s\n' "$C_BOLD" "$tag" "$C_RESET"
  printf '%s============================================================%s\n' "$C_GREEN" "$C_RESET"
  printf '  直接输入 %slanlink%s 打开管理面板（关闭 SSH 不断线）\n\n' "$C_CYAN" "$C_RESET"
  printf '  %s常用快捷命令（233boy 风格）:%s\n' "$C_BOLD" "$C_RESET"
  printf '    %slanlink%s                 打开交互管理面板\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink host%s            后台一键开房并打印邀请口令\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink join <口令>%s      粘贴口令加入（自动保存+开机自连）\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink subnet%s          配置局域网子网路由网关（支持防冲突映射）\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink wol%s             开启 WoL 签名远程唤醒代发 / 一键唤醒主机\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink url%s             查看当前房间邀请口令\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink status%s          查看运行状态、虚拟 IP 与在线成员\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink peers%s           查看成员直连/中继延迟\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink log%s             查看运行日志\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink update%s          一键在线更新\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink uninstall%s       一键卸载\n' "$C_CYAN" "$C_RESET"
  printf '%s============================================================%s\n\n' "$C_GRAY" "$C_RESET"
}

if [ "$ACTION" = "uninstall" ]; then
  do_uninstall
else
  do_install
fi
