# Third-Party Notices & Open-Source Licenses

LanLink itself is licensed under the **MIT License** (see [LICENSE](./LICENSE)).

LanLink bundles or dynamically loads third-party open-source components governed by their respective licenses:

---

## EasyTier (`v2.6.4`)

- **Upstream Repository**: https://github.com/EasyTier/EasyTier
- **Pinned Version / Tag**: `v2.6.4`
- **License**: GNU Lesser General Public License v3.0 (LGPL-3.0) — complete texts bundled at [`licenses/LGPL-3.0.txt`](./licenses/LGPL-3.0.txt) and [`licenses/GPL-3.0.txt`](./licenses/GPL-3.0.txt)
- **Usage**:
  - **Windows / Linux Desktop / Linux CLI / Docker**: Invoked as unmodified upstream release binaries (`easytier-core` / `easytier-cli`) in separate processes.
  - **Android (`arm64-v8a`)**: Dynamically loaded as `libeasytier_ffi.so`, built from EasyTier `v2.6.4` with two minimal Android-compatibility patches maintained in this repository.

### Modifications Applied to EasyTier `v2.6.4` (Android Build Only)

The complete unified diff applied during the Android CI build is shipped in this repository at:

- [`patches/easytier-v2.6.4-android.patch`](./patches/easytier-v2.6.4-android.patch)

Summary of changes:
1. `easytier/src/tunnel/common.rs`: Skip `SO_BINDTODEVICE` for loopback addresses (`127.0.0.1` / `::1`) so Android No-TUN loopback port forwarding does not fail with `EPERM`.
2. `easytier/src/instance_manager.rs`: Surface `instance.get_latest_error_msg()` in `collect_network_infos()` when a network instance fails before its RPC service starts.

### Rebuilding `libeasytier_ffi.so` from Corresponding Source

In accordance with LGPL-3.0, you may inspect, modify, and rebuild `libeasytier_ffi.so` from the upstream `v2.6.4` source and the patch above:

```bash
git clone --depth 1 --branch v2.6.4 https://github.com/EasyTier/EasyTier.git easytier-src
git -C easytier-src apply /path/to/LanLink/patches/easytier-v2.6.4-android.patch
cd easytier-src/easytier-contrib/easytier-ffi
rustup target add aarch64-linux-android
cargo ndk -t arm64-v8a -p 24 build --release
```

The resulting shared library (`target/aarch64-linux-android/release/libeasytier_ffi.so`) can replace the `libeasytier_ffi.so` packaged in the Android APK.

---

## Other Components

- **Wintun** (`wintun.dll`, bundled inside upstream EasyTier Windows release): GPL-2.0-only with prebuilt driver redistribution from WireGuard / EasyTier (complete text bundled at [`licenses/GPL-2.0.txt`](./licenses/GPL-2.0.txt)).
- **Flutter & Dart packages**: BSD-3-Clause / MIT / Apache-2.0 (see `app/pubspec.yaml`).
- **Rust crates**: MIT / Apache-2.0 / BSD (see `core/Cargo.toml` and `launcher/Cargo.toml`).
