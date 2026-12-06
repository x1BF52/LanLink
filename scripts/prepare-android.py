#!/usr/bin/env python3
"""Prepare Flutter's generated Android project with LanLink's native Kotlin/JNI overlay,
Gradle configuration, launcher icons, and compiled arm64-v8a Rust native libraries."""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path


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

    # Fallback: copy the PNG directly into each mipmap directory
    for folder in sizes:
        out_dir = res_dir / folder
        out_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source_png, out_dir / "ic_launcher.png")
        shutil.copy2(source_png, out_dir / "ic_launcher_round.png")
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

    # 5. Wire deterministic release signingConfig from LANLINK_ANDROID_KEYSTORE when present
    if "LANLINK_ANDROID_KEYSTORE" not in text:
        if is_kts:
            signing_block = (
                "\n    signingConfigs {\n"
                '        create("release") {\n'
                '            val ksPath = System.getenv("LANLINK_ANDROID_KEYSTORE")\n'
                '            if (!ksPath.isNullOrBlank()) {\n'
                '                storeFile = file(ksPath)\n'
                '                storeType = "PKCS12"\n'
                '                storePassword = System.getenv("LANLINK_ANDROID_KEY_PASS") ?: ""\n'
                '                keyAlias = System.getenv("LANLINK_ANDROID_KEY_ALIAS") ?: "lanlink"\n'
                '                keyPassword = System.getenv("LANLINK_ANDROID_KEY_PASS") ?: ""\n'
                "            }\n"
                "        }\n"
                "    }\n"
            )
            text = re.sub(r'(android\s*\{)', r'\1' + signing_block, text, count=1)
            text = re.sub(
                r'signingConfig\s*=\s*signingConfigs\.getByName\("debug"\)',
                'signingConfig = if (!System.getenv("LANLINK_ANDROID_KEYSTORE").isNullOrBlank()) '
                'signingConfigs.getByName("release") else signingConfigs.getByName("debug")',
                text,
            )
        else:
            signing_block = (
                "\n    signingConfigs {\n"
                "        release {\n"
                '            def ksPath = System.getenv("LANLINK_ANDROID_KEYSTORE")\n'
                "            if (ksPath != null && !ksPath.trim().isEmpty()) {\n"
                "                storeFile file(ksPath)\n"
                '                storeType "PKCS12"\n'
                '                storePassword System.getenv("LANLINK_ANDROID_KEY_PASS") ?: ""\n'
                '                keyAlias System.getenv("LANLINK_ANDROID_KEY_ALIAS") ?: "lanlink"\n'
                '                keyPassword System.getenv("LANLINK_ANDROID_KEY_PASS") ?: ""\n'
                "            }\n"
                "        }\n"
                "    }\n"
            )
            text = re.sub(r'(android\s*\{)', r'\1' + signing_block, text, count=1)
            text = re.sub(
                r'signingConfig\s+signingConfigs\.debug',
                'signingConfig (System.getenv("LANLINK_ANDROID_KEYSTORE") ? signingConfigs.release : signingConfigs.debug)',
                text,
            )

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

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
