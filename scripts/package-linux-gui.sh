#!/usr/bin/env bash
# Package LanLink Linux x64 Desktop GUI into both:
#   1) dist/LanLink-linux-x64.tar.gz  (portable bundle for Debian/Ubuntu/Arch/Fedora/SteamOS)
#   2) dist/LanLink-linux-x64.deb     (native Debian 12/13 & Ubuntu 22.04/24.04 package with auto setcap)
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
for lic_file in \
  "LICENSE" \
  "THIRD_PARTY_NOTICES.md" \
  "licenses/LGPL-3.0.txt" \
  "licenses/GPL-3.0.txt" \
  "licenses/GPL-2.0.txt"; do
  if [ ! -f "${ROOT_DIR}/${lic_file}" ]; then
    echo "Error: missing required license file: ${ROOT_DIR}/${lic_file}" >&2
    exit 1
  fi
done
BUNDLE_DIR="${ROOT_DIR}/app/build/linux/x64/release/bundle"
if [ -z "${CORE_BIN:-}" ]; then
  if [ -f "${ROOT_DIR}/core/target/x86_64-unknown-linux-musl/release/lanlink-core" ]; then
    CORE_BIN="${ROOT_DIR}/core/target/x86_64-unknown-linux-musl/release/lanlink-core"
  else
    CORE_BIN="${ROOT_DIR}/core/target/release/lanlink-core"
  fi
fi
EASYTIER_DIR="${ROOT_DIR}/linux-bin"
ICON_PNG="${ROOT_DIR}/app/assets/app_icon.png"
DIST_DIR="${ROOT_DIR}/dist"

VERSION="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' "${ROOT_DIR}/core/Cargo.toml")"
if [ -z "$VERSION" ]; then
  echo "Error: could not parse version from core/Cargo.toml" >&2
  exit 1
fi

for req in "$BUNDLE_DIR/lanlink_app" "$CORE_BIN" "$EASYTIER_DIR/easytier-core" "$EASYTIER_DIR/easytier-cli" "$ICON_PNG"; do
  if [ ! -f "$req" ]; then
    echo "Error: missing required build artifact: $req" >&2
    exit 1
  fi
done

mkdir -p "$DIST_DIR"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

# ==================== 1. Portable Tarball (LanLink-linux-x64.tar.gz) ====================
PORTABLE_DIR="${WORK_DIR}/LanLink-linux-x64"
mkdir -p "${PORTABLE_DIR}/bin"

cp -a "${BUNDLE_DIR}/." "${PORTABLE_DIR}/"
cp -f "$CORE_BIN" "${PORTABLE_DIR}/lanlink-core"
cp -f "${EASYTIER_DIR}/easytier-core" "${PORTABLE_DIR}/bin/easytier-core"
cp -f "${EASYTIER_DIR}/easytier-cli" "${PORTABLE_DIR}/bin/easytier-cli"
cp -f "$ICON_PNG" "${PORTABLE_DIR}/lanlink.png"
cp -f "${ROOT_DIR}/LICENSE" "${ROOT_DIR}/THIRD_PARTY_NOTICES.md" "${PORTABLE_DIR}/"
if [ -d "${ROOT_DIR}/licenses" ]; then
  cp -a "${ROOT_DIR}/licenses" "${PORTABLE_DIR}/licenses"
fi
chmod 755 "${PORTABLE_DIR}/lanlink_app" "${PORTABLE_DIR}/lanlink-core" \
  "${PORTABLE_DIR}/bin/easytier-core" "${PORTABLE_DIR}/bin/easytier-cli"

# ==================== 1b. ELF ABI / GLIBC Floor Audit ====================
# Inspect every ELF binary and shared library in the bundle so the .deb libc6 dependency
# truthfully reflects the exact binary floor (and CI can enforce GLIBC <= 2.35 + static core).
DEB_MIN_GLIBC="$(python3 - "$PORTABLE_DIR" "${MAX_ALLOWED_GLIBC:-}" "${REQUIRE_STATIC_CORE:-0}" <<'PY'
import os, re, subprocess, sys

root = sys.argv[1]
max_allowed = sys.argv[2].strip()
require_static_core = sys.argv[3].strip() == "1"

def ver_tuple(v: str):
    return tuple(int(x) for x in v.split("."))

overall_max = (0, 0)
overall_str = "2.34"

print("=== Linux GUI ELF Symbol Version Audit ===", file=sys.stderr)
for dirpath, _, filenames in os.walk(root):
    for fn in sorted(filenames):
        p = os.path.join(dirpath, fn)
        if not os.path.isfile(p) or os.path.islink(p):
            continue
        with open(p, "rb") as f:
            if f.read(4) != b"\x7fELF":
                continue
        rel = os.path.relpath(p, root)
        out_v = subprocess.check_output(["readelf", "-V", p], text=True, stderr=subprocess.DEVNULL)
        glibcs = sorted(set(re.findall(r"GLIBC_([0-9.]+)", out_v)), key=ver_tuple)
        glibcxxs = sorted(set(re.findall(r"GLIBCXX_([0-9.]+)", out_v)), key=ver_tuple)
        max_g = glibcs[-1] if glibcs else "STATIC"
        max_cxx = glibcxxs[-1] if glibcxxs else "-"
        print(f"  {rel:42s} | GLIBC={max_g:8s} | GLIBCXX={max_cxx}", file=sys.stderr)
        if rel == "lanlink-core" and require_static_core and glibcs:
            raise SystemExit(f"ERROR: lanlink-core must be statically linked (musl), found GLIBC_{max_g}")
        if glibcs:
            vt = ver_tuple(max_g)
            if vt > overall_max:
                overall_max = vt
                overall_str = max_g
            if max_allowed and vt > ver_tuple(max_allowed):
                raise SystemExit(
                    f"ERROR: {rel} requires GLIBC_{max_g}, exceeding MAX_ALLOWED_GLIBC={max_allowed}"
                )

print(f"Computed package GLIBC floor: {overall_str}", file=sys.stderr)
print(overall_str)
PY
)"
if [ -z "$DEB_MIN_GLIBC" ]; then
  echo "Error: failed to determine package GLIBC floor" >&2
  exit 1
fi

cat > "${PORTABLE_DIR}/lanlink" <<'EOF'
#!/usr/bin/env sh
set -eu
SCRIPT="$0"
if command -v readlink >/dev/null 2>&1; then
  SCRIPT="$(readlink -f -- "$SCRIPT" 2>/dev/null || printf '%s' "$SCRIPT")"
fi
SELF_DIR="$(CDPATH= cd -- "$(dirname -- "$SCRIPT")" && pwd)"
export LD_LIBRARY_PATH="${SELF_DIR}/lib${LD_LIBRARY_PATH:+:${LD_LIBRARY_PATH}}"
exec "${SELF_DIR}/lanlink_app" "$@"
EOF
chmod 755 "${PORTABLE_DIR}/lanlink"

cat > "${PORTABLE_DIR}/install-desktop.sh" <<'EOF'
#!/usr/bin/env sh
# Optional helper for portable tarball users:
#   1) Creates a user desktop menu entry (~/.local/share/applications/lanlink.desktop)
#   2) Optionally grants CAP_NET_ADMIN to bin/easytier-core so TUN mode works without root
set -eu
SCRIPT="$0"
if command -v readlink >/dev/null 2>&1; then
  SCRIPT="$(readlink -f -- "$SCRIPT" 2>/dev/null || printf '%s' "$SCRIPT")"
fi
SELF_DIR="$(CDPATH= cd -- "$(dirname -- "$SCRIPT")" && pwd)"
BASE_DATA_DIR="${XDG_DATA_HOME:-}"
if [ -z "$BASE_DATA_DIR" ]; then
  if [ -z "${HOME:-}" ]; then
    echo "Error: HOME is not set" >&2
    exit 1
  fi
  BASE_DATA_DIR="${HOME}/.local/share"
fi
APPS_DIR="${BASE_DATA_DIR}/applications"
mkdir -p "$APPS_DIR"
SELF_EXEC_ESC="$(printf '%s' "$SELF_DIR" | sed 's/[\\"`$]/\\&/g')"
cat > "${APPS_DIR}/lanlink.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=LanLink
Comment=Lightweight Universal LAN Multiplayer & Virtual Networking
Exec="${SELF_EXEC_ESC}/lanlink"
Icon=${SELF_DIR}/lanlink.png
Terminal=false
Categories=Network;Game;
StartupWMClass=lanlink_app
DESKTOP
echo "已创建桌面快捷方式: ${APPS_DIR}/lanlink.desktop"

if [ "${1:-}" = "--grant-tun" ]; then
  SETCAP_BIN="$(command -v setcap 2>/dev/null || true)"
  if [ -z "$SETCAP_BIN" ]; then
    for cand in /usr/sbin/setcap /sbin/setcap /usr/bin/setcap; do
      if [ -x "$cand" ]; then SETCAP_BIN="$cand"; break; fi
    done
  fi
  if [ -z "$SETCAP_BIN" ]; then
    echo "未找到 setcap（Debian/Ubuntu 请先安装: sudo apt install libcap2-bin）" >&2
    exit 1
  fi
  TARGET_BIN="${SELF_DIR}/bin/easytier-core"
  if [ -L "$TARGET_BIN" ] || [ ! -f "$TARGET_BIN" ]; then
    echo "目标文件不存在或为符号链接，已拒绝授予权限: ${TARGET_BIN}" >&2
    exit 1
  fi
  sudo chmod go-w "$TARGET_BIN"
  sudo "$SETCAP_BIN" cap_net_admin=ep "$TARGET_BIN"
  echo "已为 ${TARGET_BIN} 授予 TUN 权限，今后可直接开启 TUN 无需 root。"
fi
EOF
chmod 755 "${PORTABLE_DIR}/install-desktop.sh"

tar -czf "${DIST_DIR}/LanLink-linux-x64.tar.gz" -C "$WORK_DIR" "LanLink-linux-x64"
echo "Packaged ${DIST_DIR}/LanLink-linux-x64.tar.gz"

# ==================== 2. Native Debian/Ubuntu Package (LanLink-linux-x64.deb) ====================
DEB_ROOT="${WORK_DIR}/deb-pkg"
INSTALL_LIB="${DEB_ROOT}/usr/lib/lanlink"
mkdir -p \
  "${DEB_ROOT}/DEBIAN" \
  "${INSTALL_LIB}/bin" \
  "${DEB_ROOT}/usr/bin" \
  "${DEB_ROOT}/usr/share/applications" \
  "${DEB_ROOT}/usr/share/doc/lanlink-gui" \
  "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps"

cp -a "${PORTABLE_DIR}/." "${INSTALL_LIB}/"
rm -f "${INSTALL_LIB}/install-desktop.sh"
ln -s "/usr/lib/lanlink/lanlink" "${DEB_ROOT}/usr/bin/lanlink-gui"
cp -f "$ICON_PNG" "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps/lanlink.png"
{
  cat "${ROOT_DIR}/LICENSE"
  printf '\n\n---\n\n'
  cat "${ROOT_DIR}/THIRD_PARTY_NOTICES.md"
} > "${DEB_ROOT}/usr/share/doc/lanlink-gui/copyright"
if [ -d "${ROOT_DIR}/licenses" ]; then
  cp -a "${ROOT_DIR}/licenses" "${DEB_ROOT}/usr/share/doc/lanlink-gui/licenses"
fi

cat > "${DEB_ROOT}/usr/share/applications/lanlink.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=LanLink
GenericName=Virtual LAN Networking
Comment=Lightweight Universal LAN Multiplayer & Virtual Networking
Exec=/usr/bin/lanlink-gui
Icon=lanlink
Terminal=false
Categories=Network;Game;
StartupWMClass=lanlink_app
EOF

INSTALLED_KB="$(du -sk "${DEB_ROOT}/usr" | awk '{print $1}')"

cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: lanlink-gui
Version: ${VERSION}
Section: net
Priority: optional
Architecture: amd64
Installed-Size: ${INSTALLED_KB}
Depends: libc6 (>= ${DEB_MIN_GLIBC}), libgtk-3-0t64 | libgtk-3-0, libglib2.0-0t64 | libglib2.0-0, libayatana-appindicator3-1, libepoxy0, libegl1, libgles2, libgl1, libstdc++6, libcap2-bin
Recommends: pkexec | policykit-1
Suggests: fonts-noto-cjk | fonts-wqy-zenhei
Maintainer: LanLink <x1BF52@users.noreply.github.com>
Homepage: https://github.com/x1BF52/LanLink
Description: LanLink Desktop GUI — Lightweight Universal LAN Networking Tool
 Universal decentralized virtual LAN & multiplayer helper powered by EasyTier
 with Material Design 3 UI, TUN & No-TUN modes, and per-room isolation.
EOF

cat > "${DEB_ROOT}/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
SETCAP_BIN=""
for cand in /usr/sbin/setcap /sbin/setcap /usr/bin/setcap; do
  if [ -x "$cand" ]; then
    SETCAP_BIN="$cand"
    break
  fi
done
TARGET_BIN="/usr/lib/lanlink/bin/easytier-core"
if [ -n "$SETCAP_BIN" ] && [ ! -L "$TARGET_BIN" ] && [ -f "$TARGET_BIN" ]; then
  if chmod go-w "$TARGET_BIN" && "$SETCAP_BIN" cap_net_admin=ep "$TARGET_BIN"; then
    :
  else
    echo "lanlink-gui: warning: setcap failed; TUN mode will prompt via pkexec on first use." >&2
  fi
else
  echo "lanlink-gui: note: setcap skipped (setcap not found or target missing/symlink)." >&2
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
exit 0
EOF
chmod 755 "${DEB_ROOT}/DEBIAN/postinst"

cat > "${DEB_ROOT}/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
case "${1:-}" in
  remove|purge|upgrade|disappear)
    if command -v update-desktop-database >/dev/null 2>&1; then
      update-desktop-database -q /usr/share/applications || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
      gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
    fi
    ;;
esac
exit 0
EOF
chmod 755 "${DEB_ROOT}/DEBIAN/postrm"

dpkg-deb --root-owner-group --build "$DEB_ROOT" "${DIST_DIR}/LanLink-linux-x64.deb"
echo "Packaged ${DIST_DIR}/LanLink-linux-x64.deb"
dpkg-deb --info "${DIST_DIR}/LanLink-linux-x64.deb"
