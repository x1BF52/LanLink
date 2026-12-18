<div align="center">

<img src="assets/lanlink_logo.svg" width="96" height="96" alt="LanLink Logo" />

# LanLink

**轻量、免账号、开箱即用的跨平台虚拟局域网联机与异地组网工具**

[![Release](https://img.shields.io/github/v/release/x1BF52/LanLink?include_prereleases&style=flat-square&color=2563EB&label=Release)](https://github.com/x1BF52/LanLink/releases)
[![Platforms](https://img.shields.io/badge/Platforms-Windows%20%7C%20Android%20%7C%20Linux%20%7C%20OpenWrt-0EA5E9?style=flat-square)](#-快速下载)
[![Tech](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Flutter%20MD3-F97316?style=flat-square)](#-项目架构与本地构建)
[![Engine](https://img.shields.io/badge/Engine-EasyTier-10B981?style=flat-square)](https://github.com/EasyTier/EasyTier)
[![AI Co-Author](https://img.shields.io/badge/AI%20Co--Author-Gemini%204%20Neon-8E75B2?style=flat-square&logo=googlegemini&logoColor=white)](#-核心贡献与致谢)
[![License](https://img.shields.io/github/license/x1BF52/LanLink?style=flat-square&color=6366F1)](LICENSE)

[快速上手](#-三分钟上手) · [能做什么](#-它能帮你做什么) · [模式与特性](#-核心特性) · [Linux 与软路由](#-linux-与-nas-软路由部署) · [常见问题](#-常见问题) · [架构与构建](#-项目架构与本地构建)

</div>

---

**LanLink** 基于开源组网引擎 **EasyTier** 打造，使用 **Rust** 编写后台核心、**Flutter Material Design 3** 构建跨端界面，并提供静态无依赖的 **Linux / OpenWrt CLI**。

不需要注册账号、不需要配置复杂服务端——像发一条微信消息一样把口令发给朋友或另一台设备，几秒钟就能把分散在各地的电脑、手机、NAS 和路由器连进同一个安全加密的虚拟局域网。

> [!TIP]
> **严格保护本机上网，绝不劫持流量**：LanLink 默认绝不接管默认路由或系统 DNS，联机时刷网页、看视频、开代理都不会断网或变慢；在规则模式下可与 **Clash / FlClash / Mihomo** 等常见代理工具和平共存。

---

## ✨ 它能帮你做什么

| 场景 | 使用体验 |
|---|---|
| 🎮 **好友局域网联机** | 支持 **Minecraft、泰拉瑞亚、星露谷、幻兽帕鲁、饥荒、Factorio** 等局域网游戏；按房间可选开启 UDP 广播转发与 **文明 6（Civilization VI）** 搜房插件，打开游戏直接看到好友房间。 |
| 🖥️ **远程桌面 & 串流打游戏** | 成员列表一键调用 Windows 远程桌面（`mstsc.exe`），内置 **RDP / Sunshine / Moonlight / SSH / SMB** 预设，出门用笔记本或手机流畅连回家里主力机。 |
| 🏠 **无公网 IP 访问家里内网** | 开启**专业组网模式**后，可固定虚拟 IP、只暴露指定单台设备（`/32`）或整段家庭内网（`/24`），随时访问群晖 / 飞牛 NAS、软路由后台，还能用手机远程 **WoL 一键开机**。 |
| 🔀 **多房间同时在线互不串线** | Windows 端支持最多 **4 个独立房间并发多连**，自动分配互不冲突的虚拟网卡与网段——一边连公司/家里 NAS，一边和朋友开黑互不干扰。 |

---

## 📦 快速下载

前往 **[Releases 页面](https://github.com/x1BF52/LanLink/releases)** 下载对应平台的最新版本：

| 平台 | 推荐文件 | 亮点说明 |
|---|---|---|
| **Windows x64** | `LanLink.exe` *(单文件便携)*<br>`LanLink-windows-x64.zip` *(绿色解压)* | 双击即用，发给朋友只需一个文件；支持 4 房并发、Windows 系统服务开机自连与国内镜像加速热更新 |
| **Linux 桌面 (x64)** | `LanLink-linux-x64.deb` *(Debian / Ubuntu)*<br>`LanLink-linux-x64.tar.gz` *(通用便携)* | 原生 GTK3 + MD3 桌面端；内置静态 `musl` 核心，最低仅需 `glibc >= 2.35`（兼容 Ubuntu 22.04+ / Debian 12+ / SteamOS）；`.deb` 安装自动授权免密 TUN |
| **Android arm64** | `LanLink-android-arm64.apk` | 原生内嵌 Rust 核心；支持标准系统 VPN 虚拟局域网（无需 Root），也可切换 **免 VPN 模式** 与外部代理共存 |
| **Linux CLI / OpenWrt**<br>*(x86_64 & arm64)* | 一键脚本或 `LanLink-cli-linux-*.tar.gz` | 零依赖静态 `musl` 二进制，适配无头 Linux、群晖/飞牛 NAS、树莓派、VPS 与 OpenWrt 软路由 |

---

## 🚀 三分钟上手

### 🪟 Windows

1. 下载并双击 **`LanLink.exe`**（首次使用虚拟网卡模式确认一次管理员授权即可，无管理员权限也可切至免权限模式）。
2. **房主开房**：选择或新建房间 → 点击右下角 **「启动连接」** → 点击 **「复制邀请口令」** 发到微信 / QQ。
3. **好友加入**：复制整条邀请消息 → 打开 LanLink 会自动识别弹窗 → 点 **「立即加入」**，连上后直接复制对方虚拟 IP 进游戏或远程工具连接即可。

### 📱 Android

1. 安装 **`LanLink-android-arm64.apk`**。
2. 开房或复制邀请口令打开 App 即可一键加入；同意一次系统 VPN 授权即可互通（仅转发虚拟局域网流量）。
3. 如果手机同时开着其他 VPN 代理，可在房间设置里切到 **「免 VPN 模式」** 配合端口转发使用。

### 🐧 Linux 桌面版（GUI）

- **Debian 12 / 13、Ubuntu 22.04 / 24.04 及衍生版（推荐 `.deb`）**：自动补齐 GTK3 / Ayatana 托盘 / EGL 依赖并自动为 `easytier-core` 赋予 `CAP_NET_ADMIN` 能力，普通用户无需 `sudo` 即可直开 TUN：
  ```bash
  sudo apt install ./LanLink-linux-x64.deb
  lanlink-gui
  ```
- **其他发行版 / SteamOS（通用便携 `.tar.gz`）**：解压后直接运行 `./lanlink`；如需创建桌面图标或一次性授予免密 TUN 权限，运行 `./install-desktop.sh --grant-tun`（或首次开启 TUN 时在 GUI 内点击 **「一键授权 TUN」** 通过 `pkexec` 授权一次即可）。
- **与 Linux CLI 共存**：桌面版命令为 `lanlink-gui`（数据目录 `~/.local/share/lanlink`），CLI 命令为 `lanlink`（系统服务数据目录 `/etc/lanlink`），两者安装目录完全隔离互不覆盖。

### 🐧 Linux CLI / OpenWrt（一键安装）

脚本严格兼容 POSIX `sh`（支持 OpenWrt 默认环境），自动识别 `x86_64` / `arm64` 并注册 `systemd` 或 OpenWrt `procd` 后台服务：

```bash
# 官方源一键安装（内置官方 Ed25519 公钥自动校验 SHA256SUMS.sig，防镜像篡改）
sh -c "$(curl -fsSL https://raw.githubusercontent.com/x1BF52/LanLink/main/scripts/install-linux.sh)"

# 如直连 GitHub 超时，可指定国内加速镜像（安装脚本仍会强制用内置 Ed25519 公钥验签）：
# LANLINK_MIRROR=https://gh-proxy.com/ sh -c "$(curl -fsSL https://raw.githubusercontent.com/x1BF52/LanLink/main/scripts/install-linux.sh)"
```

安装完成后，任意目录输入 **`lanlink`**（系统服务用 `sudo lanlink`）即可打开交互管理面板，**退出面板或关闭 SSH 均不断线**。

---

## 🧩 核心特性

### 简洁联机 × 专业组网，按需切换

新手打开就能直接联机，不被满屏网络术语吓退；需要替代 ZeroTier / 搭建家庭异地组网时，在设置中一键开启 **「专业组网模式」** 即可解锁全部高阶能力（随时切回也不会丢失已保存的配置）。

| 能力维度 | 🎯 简洁联机（默认） | 🛠️ 专业组网（按需开启） |
|---|---|---|
| **基础组网** | 一键开房 / 口令加房 / 临时房间 / 多房并发 | 全部包含 + 固定本机静态虚拟 IP |
| **弱网优化** | 弱网加速（关闭 / KCP / QUIC）+ 延迟优先路由 | 全部包含 + 用户态协议栈 / 固定监听端口 |
| **内网与硬件** | 局域网广播转发 + 应用预设 + 端口连通性测试 | **LAN 子网路由**（`/32` 单机暴露 + 网段映射防冲突）+ **签名远程唤醒 (WoL)** |
| **后台常驻** | 系统托盘常驻（联机点 × 缩进托盘不断线） | **Windows 系统服务**（开机未登录桌面即自动连网） |

### 更多打磨细节

- 🎨 **清爽的 Material Design 3 界面**：6 套 Material You 主题色、护眼中性深浅双色、中英双语、90%~125% 全局缩放；桌面端与手机窄屏独立适配，高频操作一目了然。
- ⚡ **双栈穿透与社区节点测速**：默认启用 IPv4 + IPv6 双栈 P2P 打洞，打洞失败自动回退低延迟中继；内置并发测速并自动同步本仓库 [relays.json](relays.json) 公共节点，也支持随时添加私有节点。
- 🔐 **处处到位的安全设计**：
  - 本地房间密码与敏感配置使用 **ChaCha20-Poly1305** 加密保存，支持导出 **口令加密 `.llbak` 备份** 跨设备无痛迁移。
  - Windows 热更新与 Linux CLI `lanlink update` 均通过内置 **Ed25519 官方数字签名** 校验 `SHA256SUMS.sig`，走国内加速镜像同样防篡改、防降级；Linux 桌面版与 Android 在线检测新版后跳转官方 Release 页面下载升级。
  - 本地守护进程仅监听 `127.0.0.1`，严格校验 `Host`/`Origin` 与随机 256-bit Token；子网路由仅允许 RFC1918 私网段，杜绝误接管公网流量。
- 🔌 **按房间隔离的扩展能力**：局域网广播转发（支持 MC Java 随机端口重写）、端口转发规则、文明 6 搜房桥接均严格绑定到单个房间，且支持放入自定义 JSON 文件扩展应用预设。

---

## 🖥️ Linux 与 NAS 软路由部署

安装好 `lanlink` 后，既可以直接运行 `lanlink` 使用 1~9 编号彩色交互菜单，也能直接用快捷命令一行搞定：

```bash
sudo lanlink host                                    # 后台开房并打印微信/QQ 邀请口令
sudo lanlink join "lanlink://v1/你的邀请口令"          # 加入房间并自动开机自连
sudo lanlink status && sudo lanlink peers            # 查看虚拟 IP、NAT 类型、成员直连/延迟
sudo lanlink subnet --share 192.168.1.50/32 --map 10.200.1.50/32   # 仅分享家里单台 NAS
sudo lanlink wol --relay on                          # 开启签名 WoL 代发，支持手机远程开机
sudo lanlink relay-server start --whitelist "home-*" # 在 VPS 一键搭建防蹭流私有中继节点
sudo lanlink update                                  # 验签后平滑升级（保留全部房间配置）
```

<details>
<summary><b>📖 展开查看完整 Linux CLI 命令速查表</b></summary>

| 命令 | 别名 | 说明 |
|---|---|---|
| `lanlink` | `menu` | 打开交互管理面板（按 `0` 退出不断开后台连接） |
| `lanlink host` | `add`, `h` | 后台开房并输出邀请口令（支持 `--mode no-tun` / `--name` / `--new` / `--temp` / `-c` 多连） |
| `lanlink join "<口令>"` | `j` | 粘贴口令或整条分享消息加入，自动保存并开机自连 |
| `lanlink url` | `u`, `invite` | 重新打印当前房间的邀请口令与分享文案 |
| `lanlink status` | `s`, `info` | 查看后台服务、活跃房间、虚拟 IP、NAT 与在线人数 |
| `lanlink peers` | `p` | 表格展示在线成员（虚拟 IP、直连/中继、延迟、流量） |
| `lanlink rooms` | `ls`, `list` | 查看已保存房间列表与运行状态 |
| `lanlink start [序号]` | | 启动默认或指定已保存房间（加 `-c` 并发多连） |
| `lanlink stop` | | 断开全部房间（`--current` 仅断当前房；`--daemon` 停止守护进程） |
| `lanlink restart` | `r` | 重启活跃房间（加 `--daemon` 重启后台服务） |
| `lanlink subnet` | | 配置单机 `/32` 或局域网 `/24` 路由分享、网段映射与放行白名单 |
| `lanlink wol` | | 开关签名 WoL 代发、管理设备 MAC 或立即发送唤醒魔术包 |
| `lanlink relay-server` | `relay` | 在 VPS 一键管理私有 EasyTier 中继（`start` / `stop` / `status` / `url` / `log`） |
| `lanlink relays [ping\|sync]` | `node` | 查看公共节点 / 全节点并发测速 / 同步最新节点列表 |
| `lanlink backup [export\|import]` | | 导出或导入口令加密的跨设备配置备份 |
| `lanlink log [-n 30] [-f]` | `logs` | 查看或实时跟踪后台日志（`Ctrl+C` 不断线） |
| `lanlink update [TAG]` | `up` | Ed25519 验签平滑升级，保留全部配置 |
| `lanlink uninstall` | | 清理服务并卸载（可选 `--keep-data` 保留配置） |

</details>

<details>
<summary><b>🐳 展开查看 Docker Compose 部署（NAS 网关 / VPS 私有中继）</b></summary>

仓库内置开箱即用的 [docker-compose.yml](docker-compose.yml)，适配群晖、威联通、飞牛 fnOS、Unraid、TrueNAS 及普通 Linux：

```bash
# 1. 启动 NAS 异地组网网关（先在同目录 .env 配置 LANLINK_INVITE，或配置 LANLINK_ROOM_NAME + LANLINK_ROOM_SECRET；留空则会待机启动并支持 exec lanlink host）
docker compose up -d lanlink-nas

# 2. 启动 VPS 私有中继节点（纯 No-TUN、支持房间白名单 / 仅打洞模式 / 带宽限速）
docker compose --profile relay up -d lanlink-relay

# 3. 查看实时在线成员
docker compose exec lanlink-nas lanlink peers
```

详细环境变量说明请直接查看 [docker-compose.yml](docker-compose.yml)。

</details>

<details>
<summary><b>⚙️ 展开查看免 sudo 运行 TUN 与离线解压方式</b></summary>

**免 `sudo` 运行 TUN 模式**（仅授予 `easytier-core` 最小网卡权限）：

```bash
sudo setcap cap_net_admin+eip /usr/local/lib/lanlink/bin/easytier-core
lanlink host
```

**离线手动解压运行**：从 Releases 下载 `LanLink-cli-linux-<x86_64|arm64>.tar.gz` 后：

```bash
tar -xzf LanLink-cli-linux-x86_64.tar.gz
cd lanlink-cli-linux-x86_64
sudo ./lanlink                # 直接打开交互面板
# 或注册系统自启服务：
sudo sh ./install-linux.sh
```

</details>

---

## ❓ 常见问题

<details>
<summary><b>1. 电脑开着 Clash / FlClash / Mihomo 代理，能和 LanLink 一起用吗？</b></summary>

可以。在代理软件的**规则模式**下通常可以直接联机，LanLink 会自动识别代理虚拟网卡（`198.18.0.0/15`）并避开网段冲突。如果你发现连接一直走中继、无法直连，可以在房间页面的代理共存提示中一键复制分流/绕过规则贴入代理配置即可。

</details>

<details>
<summary><b>2. 为什么连上之后显示「中继」而不是「直连」，尤其是用手机流量时？</b></summary>

P2P 直连取决于双方宽带/移动网络的 NAT 类型。运营商蜂窝流量常见严格对称型 NAT（Symmetric CGNAT）或多出口地址池，容易导致 UDP 打洞失败并自动回退到中继节点保证连通。建议：
- 双方优先使用支持 **IPv6** 的宽带或开启蜂窝 IPv6；
- 在「节点」页测速并勾选离你延迟最低的公共节点，或用 `lanlink relay-server` 在自己的轻量云/VPS 上搭一个私有中继；
- 弱网丢包严重时在房间设置中开启 **弱网加速（KCP / QUIC）**。

</details>

<details>
<summary><b>3. 联机时玩局域网游戏搜不到房怎么办？</b></summary>

为了避免浪费端口，**局域网广播转发默认关闭**。请在对应房间的编辑弹窗（或「应用」页）中为该房间开启「局域网广播转发」，并勾选游戏对应的发现端口（例如 Minecraft Java 为 `4445`，文明 6 请直接启用房间内的「文明 6 插件」）。如果仍搜不到，也可以直接在游戏内通过「直连 IP」输入房主的虚拟 IP。

</details>

<details>
<summary><b>4. 换新电脑或手机时，怎么把保存的房间和节点迁移过去？</b></summary>

在桌面端 / 手机端「设置」页（或 Linux CLI 执行 `lanlink backup export`）设置一个迁移口令，导出加密备份文件 `.llbak`，在新设备上导入并输入相同口令即可完整恢复，无需明文暴露任何房间密码。

</details>

---

## 🛠️ 项目架构与本地构建

<details>
<summary><b>🔌 自定义外部应用插件（JSON 示例）</b></summary>

在「应用」页点击 **「打开插件目录」**（Windows：`%LOCALAPPDATA%\LanLink\plugins\`，Linux GUI：`~/.local/share/lanlink/plugins/`，Linux 非 root CLI：`~/.config/lanlink/plugins/`），放入任意 `.json` 文件后点击刷新即可生效：

```json
{
  "schema_version": 1,
  "id": "custom_rimworld",
  "name_zh": "环世界联机",
  "name_en": "RimWorld Multiplayer",
  "description_zh": "默认端口 UDP 30502",
  "description_en": "Default UDP 30502",
  "category": "coop",
  "ports": [
    { "protocol": "udp", "port": 30502, "label": "联机端口" }
  ]
}
```

</details>

<details>
<summary><b>📐 项目架构图与目录结构</b></summary>

```mermaid
flowchart LR
    UI["Flutter MD3 界面<br/>Windows / Linux / Android"] <-->|127.0.0.1 HTTP + WS<br/>256-bit Token| CORE["lanlink-core (Rust)<br/>房间状态 · 加密配置 · 广播 · WoL · 热更新"]
    CLI["lanlink CLI<br/>Linux / OpenWrt"] <-->|127.0.0.1 HTTP<br/>0600 daemon.json| CORE
    CORE <-->|子进程 / Android FFI| ET["EasyTier 组网引擎<br/>P2P 打洞 · KCP/QUIC · TUN/免权限"]
    ET <-->|加密虚拟局域网| PEER["远端好友 / 家里 NAS / 软路由"]
```

```text
.
├── core/                         # Rust 后台核心引擎 (守护进程 / Android cdylib / Linux CLI)
│   └── src/
│       ├── lib.rs                # 跨平台共享核心入口
│       ├── main.rs               # Windows/桌面无黑框守护进程与优雅停机
│       ├── android_jni.rs        # Android JNI 桥接与 VpnService TUN fd 交接
│       ├── api.rs                # Axum REST + WebSocket、本机 Host/Origin 校验与 Token 鉴权
│       ├── config.rs             # ChaCha20-Poly1305 加密存储、原子写盘与损坏备份
│       ├── crypto.rs             # 统一 HMAC-SHA256 与常量时间比对工具
│       ├── backup.rs             # PBKDF2 + ChaCha20-Poly1305 跨设备加密备份 (.llbak)
│       ├── easytier.rs           # EasyTier 强类型 TOML 配置生成、进程/FFI 管理与 Peer 采集
│       ├── network/              # CIDR 避让 / STUN·DoH / 端口测试 / Windows 防火墙子模块
│       ├── lan_broadcast.rs      # 按房间可选 UDP 广播中继、限频与 MC Java 随机端口代理
│       ├── wol.rs                # HMAC-SHA256 签名跨网远程唤醒 (Wake-on-LAN)
│       ├── win_service.rs        # Windows SCM 系统服务（开机未登录即自动组网）
│       ├── autostart.rs          # Windows 开机自启管理（任务计划 / 注册表）
│       ├── win_util.rs           # Windows 公共 Win32 工具 (System32 定位 / 无黑窗 / UTF-16)
│       ├── updater.rs            # 并发竞速镜像热更新 + SHA256SUMS & Ed25519 验签
│       ├── process_guard.rs      # Windows Job Object & 父进程看门狗
│       ├── state/                # 模块化状态管理 (mod / rooms / session/ / relays / games)
│       ├── adapters/             # 内建游戏/远程预设 + 外部 JSON 插件 + 文明 6 可选插件
│       └── bin/
│           ├── lanlink-cli/      # Linux / OpenWrt 交互菜单、无头 CLI 与私有中继模块化源码
│           └── lanlink-sign.rs   # Release 产物 Ed25519 签名与验签工具
├── app/                          # Flutter Material Design 3 跨端前端 (Windows + Linux + Android)
│   ├── android_overlay/          # Android Manifest / VpnService / MainActivity / 签名配置
│   └── lib/
│       ├── main.dart             # MD3 桌面/移动自适应壳层与托盘生命周期
│       ├── theme/                # MD3 主题色板与共享响应式断点 (breakpoints.dart)
│       ├── services/             # CoreClient / DesktopWindowService / AndroidBridge
│       ├── state/                # AppController 状态机与防回弹乐观更新
│       ├── widgets/              # 标题栏 / 房间弹窗 (room_dialogs/) / 端口测试 / WoL / 备份 / 更新
│       └── pages/                # 联机大厅 / 实时房间 (live_room/) / 应用 / 节点 / 设置 (settings/)
├── launcher/                     # Rust 单文件 SFX 启动器（缓存自愈 + 单实例互斥 -> LanLink.exe）
├── relays.json                   # 社区公共 EasyTier 节点清单（客户端自动同步）
├── docker-compose.yml            # NAS 组网网关 & VPS 私有中继 Docker 编排模板
├── scripts/                      # 跨平台打包 (Windows / Linux GUI .deb+.tar.gz) 与 Linux/OpenWrt 一键安装脚本
└── .github/workflows/
    ├── build-windows.yml         # 全平台 CI：Windows x64 + Linux GUI (.deb/.tar.gz) + Android arm64 + Linux CLI
    └── sign-relays.yml           # relays.json 自动 Ed25519 签名工作流
```

</details>

<details>
<summary><b>🔨 本地构建命令（Windows x64 / Linux GUI / Linux CLI）</b></summary>

**Windows x64（单文件 EXE + 绿色版 ZIP）** — 需要 Rust (`stable`)、Flutter (`stable`) 与 PowerShell：

```powershell
./scripts/build-windows.ps1
```

**Linux 桌面 GUI（`.deb` + `.tar.gz`）** — 需要 Rust (`stable` + `musl-tools`)、Flutter (`stable`)、GTK3/Ayatana 开发头文件：

```bash
cd core && CC_x86_64_unknown_linux_musl=musl-gcc cargo build --release --bin lanlink-core --target x86_64-unknown-linux-musl
cd ../app && flutter build linux --release
cd .. && REQUIRE_STATIC_CORE=1 MAX_ALLOWED_GLIBC=2.35 ./scripts/package-linux-gui.sh
```

**Linux CLI（静态 musl）** — 需要 Rust (`stable`) 与 `musl-tools`：

```bash
cd core
rustup target add x86_64-unknown-linux-musl   # ARM64 使用 aarch64-unknown-linux-musl
CC_x86_64_unknown_linux_musl=musl-gcc cargo build --release --bin lanlink-cli --target x86_64-unknown-linux-musl
```

</details>

---

## 🤝 核心贡献与致谢

<table>
  <tr>
    <td align="center" width="180">
      <a href="https://github.com/x1BF52">
        <img src="https://avatars.githubusercontent.com/u/75886413?v=4" width="64" height="64" alt="x1BF52" /><br />
        <sub><b>@x1BF52</b></sub>
      </a>
    </td>
    <td>
      <b>项目发起与产品主导</b><br />
      负责产品定位、需求拍板、交互与视觉审美把控，以及 Windows / Android / Linux 多端真机实测验收。
    </td>
  </tr>
  <tr>
    <td align="center" width="180">
      <img src="https://avatars.githubusercontent.com/in/956858?v=4" width="64" height="64" alt="Gemini 4 Neon" /><br />
      <sub><b>Gemini 4 Neon</b></sub>
    </td>
    <td>
      <b>核心 AI 联合开发者（Lead AI Engineer）</b><br />
      从 0 到 1 独立完成全仓架构设计与主体代码实现，涵盖 Rust 后台核心引擎、Flutter Material Design 3 跨端界面、Android JNI / VpnService、Linux &amp; OpenWrt 静态 CLI、全平台 CI 发布链路与多轮安全加固。
    </td>
  </tr>
</table>

### 开源致谢与协议

- 底层虚拟组网引擎基于开源项目 **[EasyTier](https://github.com/EasyTier/EasyTier)**（LGPL-3.0；Android 侧补丁与第三方开源声明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)）。
- 文明 6 局域网搜房与桥接思路脱胎并重构自 **[Civilization-VI-online-helper](https://github.com/GWNEVERFADE/Civilization-VI-online-helper)**。
- 本项目基于 **[MIT License](LICENSE)** 开源。
