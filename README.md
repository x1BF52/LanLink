# LanLink v0.2 — 通用局域网游戏联机工具（FlClash 风格 MD3 + Rust + EasyTier）

由 `Civilization-VI-online-helper` 全面重构而来：**面向所有局域网游戏的通用联机工具**，并将**文明 6（Civilization VI）**解耦为独立可选的游戏增强模块。

---

## 核心特性

- **FlClash 0.8.x 风格 Material Design 3 桌面体验**
  - **Bento 卡片仪表盘** + 右下角单一视觉重心 **主控悬浮按钮（FAB）**，彻底告别冗长填表。
  - **房间配置集（Rooms）**：像 FlClash 管理配置一样保存多张房间卡片，支持一键随机建房、粘贴 `lanlink://v1/...` 邀请码一键秒连。
  - 原生 MD3 `ColorScheme.fromSeed`（6 套 Material You 种子色 + 浅色/深色/自动 + 中英双语）。
- **开箱即用的统一 EasyTier 组网引擎**
  - **内置 4 个已实测握手可用的社区公益 EasyTier 节点**（支持一键全部测速与同步最新社区动态节点），零 VPS 配置也能直接和好友联机；同时支持添加自己的自建 VPS 中继。
  - 默认全程 **端到端加密** + **KCP 弱网加速代理**，自动尝试 IPv6 / IPv4 P2P 直连打洞，严格 NAT 下平滑走中继。
  - 双模式支持：**虚拟局域网（TUN）**（支持顶部一键 UAC 管理员重启）与 **免权限端口隧道（No-TUN）**（端口与文明 6 开关均支持自动热重载）。
- **文明 6（Civilization VI）可选增强模块**
  - 默认关闭、零后台开销；在仪表盘或「游戏」页一键开启，自动托管 `62900` 房间发现与 `62056` 会话桥接，支持一键 `62900` 探房。
- **单文件便携版 `LanLink.exe` & 零残留退出**
  - 内置 Rust 便携启动器（`launcher/`）：发给好友只需单个 `LanLink.exe`，首次运行自动释放到 `%LOCALAPPDATA%\LanLink\runtime\`，第二次起秒开。
  - 后台 `lanlink-core.exe` 全程无黑框，通过 Windows 父进程守护 + Job Object 保证关闭窗口后所有后台进程与文件句柄瞬间释放，随时可移动/删除源文件。

---

## 项目架构

```text
project/
├── core/                         # Rust 高性能后台核心引擎 (lanlink-core)
│   └── src/
│       ├── main.rs               # 无黑框守护进程 + 父进程 PID 守护
│       ├── process_guard.rs      # Windows Job Object & 父进程退出自动清理
│       ├── api.rs                # Axum REST + WebSocket 实时事件推送
│       ├── easytier.rs           # EasyTier TOML 配置、--rpc-portal 与 JSON 采集
│       ├── lan_broadcast.rs      # 通用局域网广播/组播转发器 (MC 4445/19132 等)
│       ├── config.rs             # ChaCha20-Poly1305 加密存储、房间配置与内置公益节点
│       └── adapters/civ6/        # 独立可选的文明 6 专属模块 (detector.rs + bridge.rs)
├── app/                          # Flutter Material Design 3 桌面前端
│   └── lib/
│       ├── main.dart             # FlClash 风格紧凑导航壳层 + 主控 FAB
│       ├── widgets/              # CommonCard / TonalBadge / 房间与邀请码弹窗
│       └── pages/                # 仪表盘 / 房间 / 游戏 / 节点 / 设置
├── launcher/                     # Rust 单文件便携启动壳 (产出单文件 LanLink.exe)
├── scripts/
│   ├── download-easytier.ps1     # 自动下载官方 EasyTier 全量 EXE + DLL (含 Packet.dll)
│   └── build-windows.ps1         # Windows 一键构建单文件 EXE 与 ZIP
└── .github/workflows/
    └── build-windows.yml         # GitHub Actions 云端自动构建发布
```

---

## 小白快速上手

1. 打开 GitHub 页面的 **Actions → Build Windows Release**，点进最新绿色构建。
2. 在页面下方 **Artifacts** 直接下载 **`LanLink-windows-x64-single-exe`**（单个 **`LanLink.exe`**，也可下载完整解压版 `LanLink-windows-x64-zip`）。
3. 双击 **`LanLink.exe`** 即可使用：
   - **房主**：直接点右下角 **「启动联机」** → 点 **「分享邀请码」** 发给好友。
   - **好友**：点右上角扫码图标粘贴邀请码 → 点 **「保存并立即连接」** 一键开玩！
