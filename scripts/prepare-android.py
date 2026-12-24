#!/usr/bin/env python3
"""Prepare Flutter's generated Android project with LanLink's native Kotlin/JNI overlay,
Gradle configuration, launcher icons, and compiled arm64-v8a Rust native libraries."""

from __future__ import annotations

import argparse
import os
import re
import shutil
import struct
import subprocess
import sys
import zlib
from pathlib import Path


def _pure_python_resize_rgba_png(src_png: Path, dst_png: Path, target_px: int) -> bool:
    """Bilinear RGBA PNG resizer using only Python stdlib (zero Pillow/ImageMagick dependency)."""
    data = src_png.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        return False
    pos = 8
    w = h = bit_depth = color_type = 0
    idat = bytearray()
    while pos < len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        tag = data[pos + 4 : pos + 8]
        chunk_data = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if tag == b"IHDR":
            w, h, bit_depth, color_type, _, _, _ = struct.unpack(">IIBBBBB", chunk_data)
        elif tag == b"IDAT":
            idat.extend(chunk_data)
    if bit_depth != 8 or color_type != 6 or w <= 0 or h <= 0:
        return False

    raw = zlib.decompress(bytes(idat))
    bpp = 4
    stride = w * bpp
    rgba = bytearray(h * stride)
    prev_row = bytearray(stride)
    for y in range(h):
        ftype = raw[y * (stride + 1)]
        row_in = raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)]
        row_out = bytearray(stride)
        for i in range(stride):
            x = row_in[i]
            a = row_out[i - bpp] if i >= bpp else 0
            b = prev_row[i]
            c = prev_row[i - bpp] if i >= bpp else 0
            if ftype == 0:
                val = x
            elif ftype == 1:
                val = (x + a) & 0xFF
            elif ftype == 2:
                val = (x + b) & 0xFF
            elif ftype == 3:
                val = (x + ((a + b) >> 1)) & 0xFF
            elif ftype == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                val = (x + pr) & 0xFF
            else:
                return False
            row_out[i] = val
        rgba[y * stride : (y + 1) * stride] = row_out
        prev_row = row_out

    # Area/bilinear downsample with premultiplied alpha so edges stay crisp
    out = bytearray(target_px * target_px * 4)
    scale_x = w / target_px
    scale_y = h / target_px
    for ty in range(target_px):
        y0 = ty * scale_y
        y1 = (ty + 1) * scale_y
        iy0 = max(0, int(y0))
        iy1 = min(h, int(y1) + 1)
        for tx in range(target_px):
            x0 = tx * scale_x
            x1 = (tx + 1) * scale_x
            ix0 = max(0, int(x0))
            ix1 = min(w, int(x1) + 1)
            ar = ag = ab = aa = tw = 0.0
            for sy in range(iy0, iy1):
                wy = min(y1, sy + 1.0) - max(y0, float(sy))
                if wy <= 0.0:
                    continue
                row_off = sy * stride
                for sx in range(ix0, ix1):
                    wx = min(x1, sx + 1.0) - max(x0, float(sx))
                    if wx <= 0.0:
                        continue
                    wt = wx * wy
                    idx = row_off + sx * 4
                    a = rgba[idx + 3] / 255.0
                    ar += rgba[idx] * a * wt
                    ag += rgba[idx + 1] * a * wt
                    ab += rgba[idx + 2] * a * wt
                    aa += a * wt
                    tw += wt
            oi = (ty * target_px + tx) * 4
            if tw > 0.0 and aa > 1e-6:
                out[oi] = min(255, int(round(ar / aa)))
                out[oi + 1] = min(255, int(round(ag / aa)))
                out[oi + 2] = min(255, int(round(ab / aa)))
                out[oi + 3] = min(255, int(round((aa / tw) * 255.0)))

    def _chunk(tag: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)

    enc_raw = bytearray()
    out_stride = target_px * 4
    for y in range(target_px):
        enc_raw.append(0)
        enc_raw.extend(out[y * out_stride : (y + 1) * out_stride])
    ihdr = struct.pack(">IIBBBBB", target_px, target_px, 8, 6, 0, 0, 0)
    dst_png.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + _chunk(b"IHDR", ihdr)
        + _chunk(b"IDAT", zlib.compress(bytes(enc_raw), 9))
        + _chunk(b"IEND", b"")
    )
    return True


def copy_tree(src: Path, dst: Path) -> None:
    for root, _, files in os.walk(src):
        rel = Path(root).relative_to(src)
        target_dir = dst / rel
        target_dir.mkdir(parents=True, exist_ok=True)
        for fname in files:
            shutil.copy2(Path(root) / fname, target_dir / fname)


def generate_launcher_icons(source_png: Path, res_dir: Path) -> None:
    if not source_png.is_file():
        raise FileNotFoundError(f"Required icon source not found: {source_png}")

    sizes = {
        "mipmap-mdpi": 48,
        "mipmap-hdpi": 72,
        "mipmap-xhdpi": 96,
        "mipmap-xxhdpi": 144,
        "mipmap-xxxhdpi": 192,
    }

    try:
        from PIL import Image  # type: ignore

        with Image.open(source_png) as img:
            rgba = img.convert("RGBA")
            for folder, px in sizes.items():
                out_dir = res_dir / folder
                out_dir.mkdir(parents=True, exist_ok=True)
                resized = rgba.resize((px, px), Image.Resampling.LANCZOS)
                resized.save(out_dir / "ic_launcher.png", format="PNG")
                resized.save(out_dir / "ic_launcher_round.png", format="PNG")
        print("Generated multi-DPI Android launcher icons via Pillow.")
        return
    except ImportError:
        pass

    convert_bin = shutil.which("convert") or shutil.which("magick")
    if convert_bin:
        for folder, px in sizes.items():
            out_dir = res_dir / folder
            out_dir.mkdir(parents=True, exist_ok=True)
            out_png = out_dir / "ic_launcher.png"
            subprocess.check_call(
                [convert_bin, str(source_png), "-resize", f"{px}x{px}", str(out_png)]
            )
            shutil.copy2(out_png, out_dir / "ic_launcher_round.png")
        print(f"Generated multi-DPI Android launcher icons via {convert_bin}.")
        return

    # Pure-Python stdlib area downsampler so every mipmap DPI gets exact dimensions even without Pillow
    all_resized = True
    for folder, px in sizes.items():
        out_dir = res_dir / folder
        out_dir.mkdir(parents=True, exist_ok=True)
        out_png = out_dir / "ic_launcher.png"
        if _pure_python_resize_rgba_png(source_png, out_png, px):
            shutil.copy2(out_png, out_dir / "ic_launcher_round.png")
        else:
            all_resized = False
            shutil.copy2(source_png, out_png)
            shutil.copy2(source_png, out_dir / "ic_launcher_round.png")
    if all_resized:
        print("Generated multi-DPI Android launcher icons via stdlib area downsampler.")
    else:
        print("Copied canonical icon PNG to Android mipmap folders.")


def patch_app_gradle(app_dir: Path, ndk_version: str | None) -> None:
    gradle_kts = app_dir / "android" / "app" / "build.gradle.kts"
    gradle_groovy = app_dir / "android" / "app" / "build.gradle"
    target = gradle_kts if gradle_kts.is_file() else gradle_groovy
    if not target.is_file():
        raise FileNotFoundError(f"Could not find build.gradle(.kts) under {app_dir / 'android' / 'app'}")

    is_kts = target.suffix == ".kts"
    text = target.read_text(encoding="utf-8")

    # 1. Namespace & applicationId -> com.lanlink.app
    text = re.sub(r'namespace\s*=\s*"[^"]+"', 'namespace = "com.lanlink.app"', text)
    text = re.sub(r'namespace\s+"[^"]+"', 'namespace "com.lanlink.app"', text)
    text = re.sub(r'applicationId\s*=\s*"[^"]+"', 'applicationId = "com.lanlink.app"', text)
    text = re.sub(r'applicationId\s+"[^"]+"', 'applicationId "com.lanlink.app"', text)

    # 2. Enforce minSdk = 24 (required by libc::getifaddrs & modern VpnService APIs)
    text = re.sub(r'minSdk\s*=\s*flutter\.minSdkVersion', 'minSdk = 24', text)
    text = re.sub(r'minSdkVersion\s+flutter\.minSdkVersion', 'minSdkVersion 24', text)
    text = re.sub(r'minSdk\s+flutter\.minSdkVersion', 'minSdk 24', text)

    # 3. Pin NDK version if provided so Gradle matches cargo-ndk NDK without extra download
    if ndk_version:
        if is_kts:
            text = re.sub(
                r'ndkVersion\s*=\s*flutter\.ndkVersion',
                f'ndkVersion = "{ndk_version}"',
                text,
            )
        else:
            text = re.sub(
                r'ndkVersion\s+flutter\.ndkVersion',
                f'ndkVersion "{ndk_version}"',
                text,
            )

    # 4. Ensure release buildType loads proguard-rules.pro (protects JNI methods from R8)
    if "proguard-rules.pro" not in text:
        if is_kts:
            proguard_line = (
                '            proguardFiles(\n'
                '                getDefaultProguardFile("proguard-android-optimize.txt"),\n'
                '                "proguard-rules.pro"\n'
                '            )\n'
            )
            text = re.sub(
                r'((?:getByName\("release"\)|release)\s*\{)',
                r'\1\n' + proguard_line,
                text,
                count=1,
            )
        else:
            proguard_line = (
                '            proguardFiles getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro"\n'
            )
            text = re.sub(
                r'(release\s*\{)',
                r'\1\n' + proguard_line,
                text,
                count=1,
            )

    # 5. Wire deterministic release signingConfig from LANLINK_ANDROID_KEYSTORE when present.
    # Fail closed on CI (CI=true) release builds without a release keystore instead of silently
    # falling back to debug signing, unless this is an explicit debug build or an explicit opt-out
    # (e.g. CI external apksigner re-signing pipeline via lanlinkAllowDebugSigning=true).
    if "LANLINK_ANDROID_KEYSTORE" not in text:
        if is_kts:
            signing_block = (
                "\n    val lanlinkKsPath = System.getenv(\"LANLINK_ANDROID_KEYSTORE\")?.trim()\n"
                "    signingConfigs {\n"
                '        create("release") {\n'
                '            if (!lanlinkKsPath.isNullOrEmpty()) {\n'
                '                storeFile = file(lanlinkKsPath)\n'
                '                storeType = "PKCS12"\n'
                '                storePassword = System.getenv("LANLINK_ANDROID_KEY_PASS") ?: ""\n'
                '                keyAlias = System.getenv("LANLINK_ANDROID_KEY_ALIAS") ?: "lanlink"\n'
                '                keyPassword = System.getenv("LANLINK_ANDROID_KEY_PASS") ?: ""\n'
                "            }\n"
                "        }\n"
                "    }\n"
            )
            text = re.sub(r'(android\s*\{)', r'\1' + signing_block, text, count=1)
            release_signing_expr = (
                "signingConfig = run {\n"
                '    val isCi = System.getenv("CI")?.trim()?.equals("true", ignoreCase = true) == true\n'
                "    val lanlinkTasks = project.gradle.startParameter.taskNames\n"
                '    val isExplicitDebugBuild = lanlinkTasks.isNotEmpty() && lanlinkTasks.all { it.lowercase().contains("debug") }\n'
                '    val allowDebugSigning = project.findProperty("lanlinkAllowDebugSigning")?.toString() == "true" ||\n'
                '        System.getenv("LANLINK_ALLOW_DEBUG_SIGNING")?.trim()?.equals("true", ignoreCase = true) == true\n'
                "    when {\n"
                '        !lanlinkKsPath.isNullOrEmpty() -> signingConfigs.getByName("release")\n'
                "        isCi && !isExplicitDebugBuild && !allowDebugSigning ->\n"
                '            throw org.gradle.api.GradleException("LANLINK_ANDROID_KEYSTORE is empty on CI (CI=true) for a non-debug build; refusing silent debug signing fallback")\n'
                "        else -> {\n"
                "            if (isCi) {\n"
                '                logger.warn("Using debug signing on CI due to explicit debug build task or lanlinkAllowDebugSigning opt-out.")\n'
                "            }\n"
                '            signingConfigs.getByName("debug")\n'
                "        }\n"
                "    }\n"
                "}"
            )
            text, sub_count = re.subn(
                r'signingConfig\s*=\s*signingConfigs\.getByName\("debug"\)',
                lambda _: release_signing_expr,
                text,
            )
            if sub_count == 0:
                raise RuntimeError("Failed to patch release signingConfig in build.gradle.kts")
        else:
            signing_block = (
                "\n    def lanlinkKsPath = System.getenv(\"LANLINK_ANDROID_KEYSTORE\")?.trim()\n"
                "    signingConfigs {\n"
                "        release {\n"
                '            if (lanlinkKsPath != null && !lanlinkKsPath.isEmpty()) {\n'
                "                storeFile file(lanlinkKsPath)\n"
                '                storeType "PKCS12"\n'
                '                storePassword System.getenv("LANLINK_ANDROID_KEY_PASS") ?: ""\n'
                '                keyAlias System.getenv("LANLINK_ANDROID_KEY_ALIAS") ?: "lanlink"\n'
                '                keyPassword System.getenv("LANLINK_ANDROID_KEY_PASS") ?: ""\n'
                "            }\n"
                "        }\n"
                "    }\n"
            )
            text = re.sub(r'(android\s*\{)', r'\1' + signing_block, text, count=1)
            release_signing_expr = (
                "signingConfig(({ ->\n"
                '                def isCi = System.getenv("CI")?.trim()?.equalsIgnoreCase("true") == true\n'
                "                def lanlinkTasks = project.gradle.startParameter.taskNames\n"
                '                def isExplicitDebugBuild = !lanlinkTasks.isEmpty() && lanlinkTasks.every { t -> t.toLowerCase().contains("debug") }\n'
                '                def allowDebugSigning = project.findProperty("lanlinkAllowDebugSigning")?.toString() == "true" ||\n'
                '                    System.getenv("LANLINK_ALLOW_DEBUG_SIGNING")?.trim()?.equalsIgnoreCase("true") == true\n'
                '                if (lanlinkKsPath != null && !lanlinkKsPath.isEmpty()) {\n'
                "                    return signingConfigs.release\n"
                "                }\n"
                "                if (isCi && !isExplicitDebugBuild && !allowDebugSigning) {\n"
                '                    throw new org.gradle.api.GradleException("LANLINK_ANDROID_KEYSTORE is empty on CI (CI=true) for a non-debug build; refusing silent debug signing fallback")\n'
                "                }\n"
                "                if (isCi) {\n"
                '                    logger.warn("Using debug signing on CI due to explicit debug build task or lanlinkAllowDebugSigning opt-out.")\n'
                "                }\n"
                "                return signingConfigs.debug\n"
                "            }.call()))"
            )
            text, sub_count = re.subn(
                r'signingConfig\s+signingConfigs\.debug',
                lambda _: release_signing_expr,
                text,
            )
            if sub_count == 0:
                raise RuntimeError("Failed to patch release signingConfig in build.gradle")

    # 6. Compress native .so libraries inside the APK (cuts download size ~40MB -> ~18MB)
    if "useLegacyPackaging" not in text:
        if is_kts:
            packaging_block = (
                "\n    packaging {\n"
                "        jniLibs {\n"
                "            useLegacyPackaging = true\n"
                "        }\n"
                "    }\n"
            )
        else:
            packaging_block = (
                "\n    packaging {\n"
                "        jniLibs {\n"
                "            useLegacyPackaging true\n"
                "        }\n"
                "    }\n"
            )
        text = re.sub(
            r'(android\s*\{)',
            r'\1' + packaging_block,
            text,
            count=1,
        )

    target.write_text(text, encoding="utf-8")
    print(f"Patched {target}")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--app-dir", required=True, type=Path)
    parser.add_argument("--icon", required=True, type=Path)
    parser.add_argument("--ndk-version", default=None)
    parser.add_argument("--so", action="append", default=[], help="Native arm64-v8a .so file to copy into jniLibs")
    args = parser.parse_args()

    app_dir: Path = args.app_dir.resolve()
    android_dir = app_dir / "android"
    overlay_dir = app_dir / "android_overlay"

    if not android_dir.is_dir():
        print(f"Error: {android_dir} does not exist. Run `flutter create --platforms=android` first.", file=sys.stderr)
        return 1

    # Remove default generated MainActivity under com.lanlink.lanlink_app to avoid duplicate class
    stale_pkg_dirs = [
        android_dir / "app" / "src" / "main" / "kotlin" / "com" / "lanlink" / "lanlink_app",
        android_dir / "app" / "src" / "main" / "java" / "com" / "lanlink" / "lanlink_app",
    ]
    for d in stale_pkg_dirs:
        if d.exists():
            shutil.rmtree(d)
            print(f"Removed boilerplate activity dir: {d}")

    # Apply version-controlled overlay (AndroidManifest.xml, Kotlin sources, icons, proguard-rules.pro)
    copy_tree(overlay_dir, android_dir)
    print(f"Applied Android overlay from {overlay_dir}")

    # Patch build.gradle(.kts)
    patch_app_gradle(app_dir, args.ndk_version)

    # Generate multi-DPI mipmap icons
    generate_launcher_icons(args.icon.resolve(), android_dir / "app" / "src" / "main" / "res")

    # Copy compiled native arm64-v8a .so libraries into jniLibs
    if args.so:
        jni_dir = android_dir / "app" / "src" / "main" / "jniLibs" / "arm64-v8a"
        jni_dir.mkdir(parents=True, exist_ok=True)
        for so_str in args.so:
            so_path = Path(so_str).resolve()
            if not so_path.is_file():
                print(f"Error: missing native library {so_path}", file=sys.stderr)
                return 1
            dst = jni_dir / so_path.name
            shutil.copy2(so_path, dst)
            print(f"Bundled native lib: {dst} ({dst.stat().st_size} bytes)")

    # Bundle LICENSE, THIRD_PARTY_NOTICES.md & full GNU license texts inside APK assets/licenses/
    repo_root = app_dir.parent
    notices_dir = android_dir / "app" / "src" / "main" / "assets" / "licenses"
    notices_dir.mkdir(parents=True, exist_ok=True)
    for notice_name in ("LICENSE", "THIRD_PARTY_NOTICES.md"):
        src_notice = repo_root / notice_name
        if src_notice.is_file():
            shutil.copy2(src_notice, notices_dir / notice_name)
            print(f"Bundled license notice into APK assets: {notices_dir / notice_name}")
    full_licenses_dir = repo_root / "licenses"
    if full_licenses_dir.is_dir():
        for lic_file in sorted(full_licenses_dir.glob("*.txt")):
            shutil.copy2(lic_file, notices_dir / lic_file.name)
            print(f"Bundled full license text into APK assets: {notices_dir / lic_file.name}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
