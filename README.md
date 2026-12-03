# LanLink — 通用局域网游戏联机工具（Material Design 3 + Rust + EasyTier）

由 `Civilization-VI-online-helper` 全面重构而来：**面向所有局域网游戏的通用联机工具**，并将**文明 6（Civilization VI）**解耦为独立可选的游戏增强模块。

---

## 核心特性

- **统一 EasyTier 组网引擎**
  - 默认全程 **端到端加密**，自动尝试 **IPv6 / IPv4 P2P 直连打洞**，严格 NAT 下无缝切换至你的自建 VPS 中继。
  - 支持 **KCP 弱网加速代理**，显著缓解丢包卡顿与联机不同步。
  - 通过 EasyTier 官方 RPC（`easytier-cli -o json peer`）实时读取延迟、丢包、直连/中继状态，不再依赖解析英文日志。
- **双模式通吃各类局域网游戏**
  - **虚拟局域网模式（TUN，默认）**：为房间内所有玩家分配 `10.144.144.x/24` 局域网 IP，通吃 Minecraft、泰拉瑞亚、星露谷物语、幻兽帕鲁、异星工厂、求生之路2、CS 等绝大多数局域网游戏；内置通用广播转发（如 Minecraft 4445/19132）。
  - **免权限端口隧道模式（No-TUN）**：无需管理员权限与虚拟网卡驱动，一键应用常用游戏端口模板或自定义端口映射即可联机。
- **文明 6（Civilization VI）可选增强模块**
  - 默认关闭、零后台开销；仅在玩文明 6 时于「游戏增强」页一键开启。
  - **TUN 模式**：自动监测文明 6 进程与临时高位 UDP 端口，定向向房主 `62900` 补发 `8d e8 fc 70` 房间发现包，大厅直接刷出房间。
  - **免权限 No-TUN 模式**：通过 EasyTier 映射的 `38669` 隧道与本地 `127.0.127.1` 假房主桥接，完整代理 `62900` 发现与 `62056` 会话流量，免管理员、免注入游戏进程。
- **全新 Flutter Material Design 3 桌面 UI**
  - 原生 MD3 `ColorScheme.fromSeed`（6 套 Material You 种子色主题 + 浅色/深色/跟随系统 + 中英双语）。
  - 自适应桌面导航（宽屏侧边展开导航轨 / 中屏导航轨 / 窄屏底部导航栏）。
  - 安全持久化配置（房间口令使用 ChaCha20-Poly1305 加密存储，分享 `lanlink://v1/...` 邀请码时默认不包含房间密码，防群聊泄密）。

---

## 项目架构

```text
project/
├── core/                         # Rust 高性能后台核心引擎 (lanlink-core)
│   ├── src/
│   │   ├── main.rs               # 仅监听 127.0.0.1:17890 的本地守护进程
│   │   ├── api.rs                # Axum REST + WebSocket 实时事件推送
│   │   ├── easytier.rs           # EasyTier TOML 配置生成、进程托管与 RPC JSON 采集
│   │   ├── lan_broadcast.rs      # 通用局域网广播/组播转发器 (MC 4445/19132 等)
│   │   ├── config.rs             # ChaCha20-Poly1305 加密存储 & lanlink://v1/ 邀请码
│   │   ├── network.rs            # STUN NAT 检测、公网 IPv6 探测、管理员权限检查
│   │   └── adapters/
│   │       ├── presets.rs        # 通用游戏预设目录
│   │       └── civ6/             # 独立可选的文明 6 专属模块 (detector.rs + bridge.rs)
├── app/                          # Flutter Material Design 3 桌面前端
│   ├── lib/
│   │   ├── main.dart             # 自适应 MD3 导航壳层
│   │   ├── theme/md3_theme.dart  # MD3 Seed Color 动态色板与控件样式
│   │   ├── services/             # 自动拉起 lanlink-core.exe + REST/WebSocket 客户端
│   │   └── pages/                # 联机大厅 / 游戏增强 / 中继节点 / 诊断与设置
├── scripts/
│   ├── download-easytier.ps1     # 自动下载官方 EasyTier Windows 二进制
│   └── build-windows.ps1         # Windows 一键本地打包绿色版 ZIP
└── docs/
    └── ci-build-windows.yml      # GitHub Actions 云端自动编译发布 Windows 模板
```

---

## 小白快速上手（无需本地配环境）

1. 在 GitHub 仓库网页上启用云端自动编译：点击 **Add file → Create new file**，路径填 `.github/workflows/build-windows.yml`，把 [docs/ci-build-windows.yml](docs/ci-build-windows.yml) 的内容完整粘贴进去并提交（因本地推送 Token 仅含 `repo` 权限不含 `workflow` 权限，首次需在网页上创建该文件）。
2. 打开 GitHub 页面的 **Actions → Build Windows Release → Run workflow**（或推送 `v0.1.0` 标签自动发布 Release）。
3. 下载编译好的 **`LanLink-windows-x64.zip`** 并解压，双击 **`lanlink_app.exe`** 即可使用（若要使用虚拟局域网 TUN 模式，请右键“以管理员身份运行”）。

### 30 秒自建 EasyTier 中继（可选）

如果你和好友均处于严格 NAT 导致无法直连，在任意带公网 IP 的 Linux 云服务器（放行 TCP/UDP `11010`）执行：

```bash
docker run -d --name easytier --restart always --network host \
  easytier/easytier:latest --no-tun \
  -l tcp://0.0.0.0:11010 -l udp://0.0.0.0:11010
```

然后在软件「中继节点」页添加 `tcp://你的服务器IP:11010` 即可。

---

## 本地开发与测试

### 运行 Rust 核心单元测试
```bash
cd core
cargo test
cargo clippy --all-targets -- -D warnings
```

### Windows 一键本地构建
需安装 [Rust](https://rustup.rs/) 与 [Flutter Desktop for Windows](https://docs.flutter.dev/get-started/install/windows/desktop)：
```powershell
.\scripts\build-windows.ps1
```
产物将生成在 `dist\LanLink-windows-x64.zip`。
