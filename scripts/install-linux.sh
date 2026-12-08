#!/usr/bin/env bash
# LanLink Linux 一键安装 / 更新 / 卸载脚本 (233boy 风格)
# 支持架构: x86_64 / arm64 (aarch64)  ·  静态 musl 零依赖，兼容主流 Linux / NAS / 树莓派 / 软路由
#
# 一键安装:
#   bash <(curl -fsSL https://raw.githubusercontent.com/x1BF52/LanLink/main/scripts/install-linux.sh)
# 国内加速:
#   bash <(curl -fsSL https://gh-proxy.com/https://raw.githubusercontent.com/x1BF52/LanLink/main/scripts/install-linux.sh)
# 指定版本 / 卸载:
#   bash <(curl -fsSL ...) --version v0.9.1
#   bash <(curl -fsSL ...) --uninstall

set -euo pipefail

REPO="x1BF52/LanLink"
SERVICE_NAME="lanlink"
ACTION="install"
REQ_VERSION=""
NO_SERVICE=0
KEEP_DATA=0

# --- ANSI Colors (auto-disabled if not a TTY or NO_COLOR is set) ---
if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
  C_RESET=$'\033[0m'
  C_BOLD=$'\033[1m'
  C_GREEN=$'\033[32m'
  C_CYAN=$'\033[36m'
  C_YELLOW=$'\033[33m'
  C_RED=$'\033[31m'
  C_GRAY=$'\033[90m'
else
  C_RESET="" C_BOLD="" C_GREEN="" C_CYAN="" C_YELLOW="" C_RED="" C_GRAY=""
fi

ok()   { printf '%s[OK]%s %s\n' "$C_GREEN" "$C_RESET" "$*"; }
info() { printf '%s[INFO]%s %s\n' "$C_CYAN" "$C_RESET" "$*"; }
warn() { printf '%s[WARN]%s %s\n' "$C_YELLOW" "$C_RESET" "$*"; }
err()  { printf '%s[ERR]%s %s\n' "$C_RED" "$C_RESET" "$*" >&2; }

usage() {
  cat <<'EOF'
LanLink Linux 安装/管理工具

用法:
  install-linux.sh [选项]

选项:
  --version <TAG>   安装指定 Release 标签（如 v0.9.1 或 v0.9.1-rc3）
  --update          更新到最新版本（保留全部房间配置）
  --uninstall       卸载 LanLink（可配 --keep-data 保留配置）
  --keep-data       卸载时保留配置目录
  --no-service      仅安装程序，不注册 systemd 服务
  -h, --help        显示本帮助

环境变量:
  LANLINK_MIRROR    自定义 GitHub 下载加速前缀，例如 https://gh-proxy.com/
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version|-v)
      REQ_VERSION="${2:-}"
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
if [[ "$(id -u)" -eq 0 ]]; then
  IS_ROOT=1
fi

if [[ "$IS_ROOT" -eq 1 ]]; then
  BIN_DIR="/usr/local/bin"
  LIB_DIR="/usr/local/lib/lanlink"
  DATA_DIR="/etc/lanlink"
  UNIT_FILE="/etc/systemd/system/${SERVICE_NAME}.service"
else
  BIN_DIR="${HOME}/.local/bin"
  LIB_DIR="${HOME}/.local/lib/lanlink"
  DATA_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/lanlink"
  UNIT_FILE=""
fi

has_systemd() {
  [[ "$IS_ROOT" -eq 1 && "$NO_SERVICE" -eq 0 && -d /run/systemd/system ]] && command -v systemctl >/dev/null 2>&1
}

detect_arch() {
  local m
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

# Build candidate download URLs (respecting custom mirror + automatic CN mirror fallbacks)
download_with_mirrors() {
  local raw_url="$1"
  local dest="$2"
  local candidates=()
  if [[ -n "${LANLINK_MIRROR:-}" ]]; then
    local m="${LANLINK_MIRROR%/}"
    candidates+=("${m}/${raw_url}")
  fi
  candidates+=(
    "$raw_url"
    "https://gh-proxy.com/${raw_url}"
    "https://hk.gh-proxy.com/${raw_url}"
    "https://ghfast.top/${raw_url}"
  )

  for url in "${candidates[@]}"; do
    if command -v curl >/dev/null 2>&1; then
      if curl -fsSL --connect-timeout 8 --max-time 180 -o "$dest" "$url" 2>/dev/null; then
        if [[ -s "$dest" ]]; then
          return 0
        fi
      fi
    elif command -v wget >/dev/null 2>&1; then
      if wget -q --timeout=15 -O "$dest" "$url" 2>/dev/null; then
        if [[ -s "$dest" ]]; then
          return 0
        fi
      fi
    fi
  done
  return 1
}

fetch_api_json() {
  local api_url="$1"
  local out="$2"
  local candidates=("$api_url" "https://gh-proxy.com/${api_url}")
  for url in "${candidates[@]}"; do
    if command -v curl >/dev/null 2>&1; then
      if curl -fsSL --connect-timeout 8 --max-time 20 -H "Accept: application/vnd.github+json" -H "User-Agent: LanLink-Installer" -o "$out" "$url" 2>/dev/null; then
        if [[ -s "$out" ]]; then return 0; fi
      fi
    elif command -v wget >/dev/null 2>&1; then
      if wget -q --timeout=15 --header="Accept: application/vnd.github+json" -O "$out" "$url" 2>/dev/null; then
        if [[ -s "$out" ]]; then return 0; fi
      fi
    fi
  done
  return 1
}

resolve_release_tag() {
  local arch="$1"
  if [[ -n "$REQ_VERSION" ]]; then
    echo "$REQ_VERSION"
    return 0
  fi

  local tmp_json
  tmp_json="$(mktemp)"
  local want_asset="LanLink-cli-linux-${arch}.tar.gz"
  local tag=""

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
      # Lightweight grep fallback when python3 is absent (e.g. Alpine / minimal NAS)
      tag="$(grep -oE '"tag_name"[[:space:]]*:[[:space:]]*"[^"]+"' "$tmp_json" | head -n 1 | sed -E 's/.*"([^"]+)"$/\1/')"
    fi
  fi
  rm -f "$tmp_json"

  if [[ -z "$tag" ]]; then
    err "无法自动获取最新版本信息，请使用 --version <标签> 指定版本，或设置 LANLINK_MIRROR"
    exit 1
  fi
  echo "$tag"
}

verify_sha256() {
  local tar_path="$1"
  local sha_path="$2"
  local expected actual
  expected="$(awk '{print tolower($1)}' "$sha_path" | head -n 1)"
  if [[ ! "$expected" =~ ^[0-9a-f]{64}$ ]]; then
    err "SHA-256 校验文件格式无效"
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
  if [[ "$actual" != "$expected" ]]; then
    err "SHA-256 校验失败！预期: ${expected}，实际: ${actual}"
    return 1
  fi
  ok "SHA-256 完整性校验通过 (${actual:0:16}...)"
}

do_uninstall() {
  printf '\n%s============================================================%s\n' "$C_CYAN" "$C_RESET"
  printf '%s  卸载 LanLink Linux CLI%s\n' "$C_BOLD" "$C_RESET"
  printf '%s============================================================%s\n' "$C_CYAN" "$C_RESET"

  if [[ -x "${BIN_DIR}/lanlink" ]]; then
    "${BIN_DIR}/lanlink" stop --daemon >/dev/null 2>&1 || true
  fi
  if has_systemd && [[ -f "$UNIT_FILE" ]]; then
    info "停止并移除 systemd 服务 (${SERVICE_NAME}.service)..."
    systemctl disable --now "${SERVICE_NAME}" >/dev/null 2>&1 || true
    rm -f "$UNIT_FILE"
    systemctl daemon-reload >/dev/null 2>&1 || true
  fi

  rm -f "${BIN_DIR}/lanlink" "${BIN_DIR}/lanlink-cli"
  rm -rf "$LIB_DIR"

  if [[ "$KEEP_DATA" -eq 0 && -d "$DATA_DIR" ]]; then
    if [[ -t 0 ]]; then
      printf '是否同时删除配置与房间数据目录 %s ? [y/N]: ' "$DATA_DIR"
      read -r ans || ans=""
      if [[ "$ans" =~ ^[Yy]$ ]]; then
        rm -rf "$DATA_DIR"
        ok "已删除配置目录: $DATA_DIR"
      else
        info "已保留配置目录: $DATA_DIR"
      fi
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

  local arch tag tar_name base_url tmp_dir
  arch="$(detect_arch)"
  printf '\n%s============================================================%s\n' "$C_CYAN" "$C_RESET"
  printf '%s  LanLink Linux 一键安装程序 (架构: %s · %s)%s\n' "$C_BOLD" "$arch" "$([[ "$IS_ROOT" -eq 1 ]] && echo "系统级/systemd" || echo "用户级/免Root")" "$C_RESET"
  printf '%s============================================================%s\n' "$C_CYAN" "$C_RESET"

  info "正在检测最新可用版本..."
  tag="$(resolve_release_tag "$arch")"
  ok "目标版本: ${tag}"

  tar_name="LanLink-cli-linux-${arch}.tar.gz"
  base_url="https://github.com/${REPO}/releases/download/${tag}"
  tmp_dir="$(mktemp -d)"
  trap 'rm -rf "${tmp_dir:-}"' EXIT

  info "正在下载 ${tar_name}（自动支持国内加速镜像回退）..."
  if ! download_with_mirrors "${base_url}/${tar_name}" "${tmp_dir}/${tar_name}"; then
    err "下载 ${tar_name} 失败，请检查网络或设置 LANLINK_MIRROR"
    exit 1
  fi
  if ! download_with_mirrors "${base_url}/${tar_name}.sha256" "${tmp_dir}/${tar_name}.sha256"; then
    err "下载校验文件 ${tar_name}.sha256 失败"
    exit 1
  fi

  verify_sha256 "${tmp_dir}/${tar_name}" "${tmp_dir}/${tar_name}.sha256"

  info "正在解压并安装..."
  if tar -tzf "${tmp_dir}/${tar_name}" | grep -qE '(^/|^\.\./|/\.\./|/\.\.$)'; then
    err "压缩包包含非法路径，已拒绝解压"
    exit 1
  fi
  tar -xzf "${tmp_dir}/${tar_name}" -C "$tmp_dir"
  local extracted="${tmp_dir}/lanlink-cli-linux-${arch}"
  local src_bin=""
  if [[ -f "${extracted}/lanlink" ]]; then
    src_bin="${extracted}/lanlink"
  elif [[ -f "${extracted}/lanlink-cli" ]]; then
    src_bin="${extracted}/lanlink-cli"
  else
    err "压缩包内未找到 lanlink 可执行文件"
    exit 1
  fi

  # Gracefully stop running daemon before replacing binaries (preserve autostart_rooms.json!)
  if has_systemd && systemctl is-active --quiet "${SERVICE_NAME}" 2>/dev/null; then
    info "正在停止旧版后台服务以执行平滑升级..."
    systemctl stop "${SERVICE_NAME}" || true
  elif [[ -x "${BIN_DIR}/lanlink" ]]; then
    "${BIN_DIR}/lanlink" stop --daemon >/dev/null 2>&1 || true
  fi

  mkdir -p "$BIN_DIR" "${LIB_DIR}/bin" "$DATA_DIR"
  chmod 700 "$DATA_DIR" 2>/dev/null || true

  install -m 755 "$src_bin" "${BIN_DIR}/lanlink"
  ln -sf "${BIN_DIR}/lanlink" "${BIN_DIR}/lanlink-cli"
  install -m 755 "${extracted}/bin/easytier-core" "${LIB_DIR}/bin/easytier-core"
  install -m 755 "${extracted}/bin/easytier-cli" "${LIB_DIR}/bin/easytier-cli"

  # Cache a local copy of this installer for instant offline uninstall
  if [[ -f "${extracted}/install-linux.sh" ]]; then
    install -m 755 "${extracted}/install-linux.sh" "${LIB_DIR}/install-linux.sh"
  elif [[ -f "$0" && "$0" != /dev/fd/* && "$0" != /proc/self/fd/* ]]; then
    cp -f "$0" "${LIB_DIR}/install-linux.sh" 2>/dev/null || true
    chmod 755 "${LIB_DIR}/install-linux.sh" 2>/dev/null || true
  fi

  if has_systemd; then
    info "正在配置并启动 systemd 后台常驻服务 (${SERVICE_NAME}.service)..."
    cat > "$UNIT_FILE" <<EOF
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
    systemctl daemon-reload
    systemctl enable --now "${SERVICE_NAME}"
    ok "systemd 后台服务已启动并设为开机自启"
  else
    if [[ "$IS_ROOT" -eq 0 ]]; then
      warn "当前为普通用户安装：TUN 模式需要 root/CAP_NET_ADMIN，免权限隧道 (No-TUN) 可直接后台常驻运行。"
      case ":${PATH}:" in
        *":${BIN_DIR}:"*) ;;
        *)
          warn "请将 ${BIN_DIR} 加入 PATH：echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.bashrc && source ~/.bashrc"
          ;;
      esac
    else
      info "未检测到 systemd，后续执行 lanlink 时将自动在后台拉起常驻守护进程。"
    fi
  fi

  printf '\n%s============================================================%s\n' "$C_GREEN" "$C_RESET"
  printf '%s  🎉 LanLink %s 安装完成！%s\n' "$C_BOLD" "$tag" "$C_RESET"
  printf '%s============================================================%s\n' "$C_GREEN" "$C_RESET"
  printf '  直接输入 %slanlink%s 打开管理面板（关闭 SSH 不断线）\n\n' "$C_CYAN" "$C_RESET"
  printf '  %s常用快捷命令（233boy 风格）:%s\n' "$C_BOLD" "$C_RESET"
  printf '    %slanlink%s                 打开交互管理面板\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink host%s            后台一键开房并打印邀请口令\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink join <口令>%s      粘贴口令加入（自动保存+开机自连）\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink url%s             查看当前房间邀请口令\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink status%s          查看运行状态、虚拟 IP 与在线成员\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink peers%s           查看成员直连/中继延迟\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink log%s             查看运行日志\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink update%s          一键在线更新\n' "$C_CYAN" "$C_RESET"
  printf '    %slanlink uninstall%s       一键卸载\n' "$C_CYAN" "$C_RESET"
  printf '%s============================================================%s\n\n' "$C_GRAY" "$C_RESET"
}

if [[ "$ACTION" == "uninstall" ]]; then
  do_uninstall
else
  do_install
fi
