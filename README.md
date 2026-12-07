# LanLink — 通用局域网组网与联机工具

> **Rust Core (`EasyTier` 引擎) + Flutter Material Design 3 跨端界面 + 静态 Linux CLI**  
> 轻量、无账号、开箱即用的虚拟局域网联机工具，覆盖 **局域网游戏联机**、**远程桌面 (RDP)**、**Sunshine / Moonlight 串流**、**SSH** 与 **SMB 文件共享**，支持 **Windows x64 / Android arm64 / Linux CLI (x86_64 & arm64)** 三端互通，并将 **文明 6（Civilization VI）** 专属搜房桥接解耦为按房间可选插件。

---

## 平台交付物（Releases）

前往本仓库 **[Releases](https://github.com/x1BF52/LanLink/releases)** 按平台下载对应产物：

| 平台 | 推荐安装包 | 说明 |
|---|---|---|
| **Windows x64** | `LanLink.exe`（或 `LanLink-windows-x64.zip`） | 单文件便携版，自带 Rust SFX 启动器与 Ed25519 官方签名；支持最多 **4 个房间并发多连** 与成员一键拉起 `mstsc.exe` 远程桌面 |
| **Android arm64** | `LanLink-android-arm64.apk` | 原生内嵌 `liblanlink_core.so` + `libeasytier_ffi.so`，支持系统 `VpnService` 虚拟局域网与**免 VPN** 模式（受系统单 VPN 限制为单房连接） |
| **Linux x86_64** | `LanLink-cli-linux-x86_64.tar.gz` | 零依赖静态 `musl` 二进制，内置 `easytier-core` / `easytier-cli`，适用主流发行版、VPS 与 x86 NAS |
| **Linux arm64** | `LanLink-cli-linux-arm64.tar.gz` | 零依赖静态 `musl` 二进制，适用树莓派、ARM 软路由、开发板与 ARM NAS |

---

## 核心特性（v0.9.1）

### 1. Material Design 3 跨端界面 & 多房间并发
- **桌面端一体化壳层**：74px 对称左侧导航栏 + 56px 无缝顶栏 + 系统托盘常驻（联机中点 × 自动缩进托盘不断线，未联机直接安全退出）；支持 6 套 Material You 种子色、深浅主题、中英双语、90%~125% 全局缩放与一键重置窗口尺寸。
- **桌面端多房间并发多连（最多 4 房）**：同时连入多个独立虚拟局域网（自动分配独立虚拟网卡 `LanLink` / `LanLink-2`… 与互不冲突的 `/24` 网段），实时房间顶栏支持多房切换与单房断开，首页实时概览卡片列出全部运行中房间。
- **右下角胶囊启停 & 一键口令加房**：统一右下角「启动连接 / 正在连接 / 断开连接 / 断开当前」胶囊按钮；复制整条微信/QQ 邀请消息打开 App 即可自动识别弹窗进房，支持临时房间（不占常用列表）及随时收藏。
- **Android 原生适配**：透明边到边状态栏/导航栏、底部导航栏、实时更新 VPN 前台通知、外部代理 VPN（Clash 等）检测提醒。

### 2. 智能组网与宿主网络保护
- **严格隔离宿主上网流量**：绝不劫持默认路由或系统 DNS（`routes = []`、`enable_exit_node = false`、`accept_dns = false`），联机绝不断网。
- **TUN 虚拟局域网 + 免权限 / 免 VPN 降级**：Windows 仅对后台引擎触发一次 UAC 授权，无管理员权限可一键降级免权限隧道；Android 使用标准系统 `VpnService` 授权（无需 Root），也可切换免 VPN 模式。
- **自动防火墙放行 & 真实 CIDR 网段避让**：Windows TUN 模式下自动将虚拟网卡设为专用网络、降低路由优先级（Metric 200）并仅放行当前加密虚拟 `/24` 网段内互通与 Ping；自动读取真实子网掩码避开企业 VPN / ZeroTier / 路由器网段。
- **社区节点自动同步与并发测速**：内置并发测速并自动从本仓库 `relays.json` 同步最新社区公共节点，也支持添加个人自建 EasyTier 节点（应用内附带一行 Docker 防蹭流部署命令）。
- **代理共存引导**：自动识别 FlClash / Clash / Mihomo 代理 TUN（`198.18.0.0/15`），规则模式下通常可直接联机；持续中继时在房间页提供一键复制覆写规则指南。
- **Ed25519 签名 + SHA-256 校验加速热更新**：Windows 端内置并发竞速镜像更新，下载后强制校验 PE 头、SHA-256 与 Ed25519 官方签名，无缝替换并重启。

### 3. 应用预设、按房间广播转发与可选协议插件
- **「应用」页统一管理游戏与远程工具**：支持 `全部 / 游戏 / 远程工具` 分类筛选，内置 **Windows 远程桌面 (RDP 3389)**、**Sunshine / Moonlight 串流**、**SSH (22)**、**SMB 文件共享 (445)** 以及 Minecraft Java / Bedrock、泰拉瑞亚、星露谷、幻兽帕鲁、饥荒、Factorio 等预设；支持在 `plugins/*.json` 扩展外部 JSON 预设。
- **按房间独立配置的局域网广播转发（默认关闭）**：广播转发绑定在单个房间上（建房/编辑弹窗或「应用」页均可配置，Windows / Android / Linux 均可用），默认关闭以避免远程桌面房间浪费端口或多连冲突；可自由勾选常见发现端口（`MC Java 4445` / `MC 基岩 19132` / `Source 27015`）或自定义增删 UDP 端口；支持 Minecraft Java 随机端口自动嗅探代理，免填 IP 进多人游戏直接刷房。
- **文明 6 可选协议插件（按房间独立生效）**：默认关闭、零后台开销；仅在勾选该插件的房间连接时自动生效，托管 `62900` 搜房探测与 `62056` 会话桥接，多连切房互不干扰。

---

## 快速上手（Windows / Android）

### Windows x64
1. 下载 **`LanLink.exe`** 双击运行（单文件便携，发给好友只需这一个文件）。
2. **开房**：选中或新建房间 → 点右下角 **「启动连接」**（首次 TUN 模式确认一次 UAC）→ 点 **「复制邀请口令」** 发给好友。
3. **加入**：复制好友发来的整条邀请消息 → 打开 LanLink 自动弹窗点 **「立即加入」**；需要同时连多个房间时，直接点击首页其他房间卡片或房间页顶栏 **「+ 多连」**。
4. **远程桌面**：成员卡片右侧点击电脑图标即可直接调用系统 `mstsc.exe` 连接对方虚拟 IP。

### Android arm64
1. 下载安装 **`LanLink-android-arm64.apk`**。
2. 开房或复制好友邀请口令后打开 App 加入；首次 TUN 连接同意系统 VPN 授权即可（仅路由虚拟局域网段，不影响正常上网），若手机已开启其他 VPN 可切为 **免 VPN 模式**。

---

## Linux CLI 使用指南（x86_64 / arm64）

`lanlink`（兼容命令 `lanlink-cli`）是为 **Linux 桌面、云服务器、家庭 NAS、树莓派与软路由** 设计的 **233boy 风格管理脚本 + 后台常驻守护进程**，与 Windows / Android 端共享完全一致的 `lanlink://v1/...` 邀请口令、加密配置与公共节点体系，且为 **静态 `musl` 编译、零动态库依赖**（Debian / Ubuntu / Arch / Fedora / Rocky / openSUSE / Alpine 均可直接运行）。

- **关闭 SSH 不断线**：内置 `systemd`（或无 systemd 时的 `setsid` 脱离终端后台进程），退出交互面板或断开 SSH 连接，虚拟局域网保持 24 小时在线。
- **服务器重启自动重连**：自动记录重启前在线的已保存房间，开机后 `lanlink.service` 自动拉起并恢复联机。
- **纯 Rust 零依赖 & 严格本机鉴权**：后台守护进程仅监听 `127.0.0.1`，使用随机 256-bit `X-LanLink-Token`（`0600` 权限 `daemon.json`）通信。

### 1. 一键安装（推荐，233boy 风格）

自动识别 `x86_64` / `arm64`、自动尝试国内加速镜像并严格校验 `SHA-256`，安装全局 `lanlink` 命令并自动配置 `systemd` 开机自启服务：

```bash
# 官方源一键安装（root 自动配置 systemd；普通用户自动安装到 ~/.local/bin）
bash <(curl -fsSL https://raw.githubusercontent.com/x1BF52/LanLink/main/scripts/install-linux.sh)

# 国内服务器 / VPS 加速一键安装
bash <(curl -fsSL https://gh-proxy.com/https://raw.githubusercontent.com/x1BF52/LanLink/main/scripts/install-linux.sh)
```

> 指定版本安装（例如测试版 `v0.9.1-rc3`）：
> ```bash
> bash <(curl -fsSL https://gh-proxy.com/https://raw.githubusercontent.com/x1BF52/LanLink/main/scripts/install-linux.sh) --version v0.9.1-rc3
> ```

安装完成后，任意目录直接输入 **`lanlink`**（系统级服务请用 `sudo lanlink`）即可打开管理面板！

### 2. 常用快捷命令（类 `sb` / `xray` 风格）

| 命令 | 别名 | 说明 |
|---|---|---|
| `lanlink` | `lanlink menu` | 打开彩色 1~9 交互管理面板（按 `0` 退出面板**不断开后台联机**） |
| `lanlink host` | `add`, `h` | 后台一键开房并直接输出邀请口令与微信/QQ 分享文案（支持 `--mode no-tun` / `--name` / `--new` / `--temp` / `-c` 多连） |
| `lanlink join "<口令>"` | `j` | 粘贴邀请口令或整条微信/QQ 邀请消息加入，自动保存并开机自连（支持 `--mode` / `--secret` / `-c`） |
| `lanlink url` | `u`, `invite` | 立即打印当前房间的邀请口令与分享文案 |
| `lanlink status` | `s`, `info` | 彩色状态卡片：后台服务状态、活跃房间、本机/房主虚拟 IP、NAT 与人数 |
| `lanlink peers` | `p` | 表格查看在线成员（昵称、虚拟 IP、P2P 直连/中继、协议、延迟、流量） |
| `lanlink rooms` | `ls`, `list` | 列出已保存的常用房间与运行状态 |
| `lanlink start [序号]` | | 启动默认房间或指定序号/名称的已保存房间（加 `-c` 并发多连） |
| `lanlink stop` | | 断开全部房间（加 `--current` 仅断当前房；加 `--daemon` 连同后台服务一起停止） |
| `lanlink restart` | `r` | 重启当前活跃房间（加 `--daemon` 重启后台守护进程） |
| `lanlink relays [ping\|sync]` | `node` | 查看公共节点 / 全节点并发测速 / 从 GitHub 同步最新社区节点 |
| `lanlink log [-n 30] [-f]` | `logs` | 查看最近运行日志，加 `-f` 实时跟踪（`Ctrl+C` 仅退出查看，不断线） |
| `lanlink update [TAG]` | `up` | 一键在线平滑升级（自动 SHA-256 校验，保留全部房间配置） |
| `lanlink uninstall` | | 一键卸载（自动停止并清理服务，可选 `--keep-data` 保留配置） |

常用示例：

```bash
# 1) 后台一键开房并打印邀请口令（关闭 SSH 不断线，开机自动恢复）
sudo lanlink host

# 2) 让家里的 NAS / 服务器直接加入你从 Windows/Android 生成的固定房间口令
sudo lanlink join "lanlink://v1/你的邀请口令"

# 3) 随时查看虚拟 IP 与在线成员延迟
sudo lanlink status
sudo lanlink peers

# 4) 无 root 权限运行免权限端口隧道 (No-TUN)
lanlink host --mode no-tun

# 5) 实时看后台日志 / 在线更新 / 卸载
sudo lanlink log -f
sudo lanlink update
sudo lanlink uninstall
```

### 3. 免 `sudo` 使用 TUN 模式（可选）

如果不想每次执行 `sudo`，可仅给 `easytier-core` 授予创建 TUN 网卡所需的最小能力 `CAP_NET_ADMIN`：

```bash
sudo setcap cap_net_admin+eip /usr/local/lib/lanlink/bin/easytier-core
# 之后普通用户即可直接跑 TUN 模式：
lanlink host
```

> 请确保内核已加载 TUN 模块（`/dev/net/tun` 存在；Docker 容器需挂载 `--device /dev/net/tun --cap-add NET_ADMIN`）。

### 4. 手动离线解压运行（无需安装脚本）

如果离线环境需要手动部署，直接从 **[Releases](https://github.com/x1BF52/LanLink/releases)** 下载对应架构的 `LanLink-cli-linux-<x86_64|arm64>.tar.gz`：

```bash
tar -xzf LanLink-cli-linux-x86_64.tar.gz
cd lanlink-cli-linux-x86_64
sudo ./lanlink                 # 直接打开交互面板（自动拉起后台常驻进程）
# 或直接用包内自带的安装脚本注册 systemd：
sudo bash ./install-linux.sh
```

> 兼容提示：旧版前台挂机参数 `sudo lanlink --host` / `sudo lanlink --join "<口令>"` 仍完整保留（按 `Ctrl+C` 断开退出）。

---

## 外部应用插件示例

在「应用」页点击「打开插件目录」（Windows 位于 `%LOCALAPPDATA%\LanLink\plugins\`，Linux 位于 `~/.config/lanlink/plugins/`），新建任意 `.json` 文件（如 `my_app.json`）后点击刷新即可生效：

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

---

## 项目架构

```text
.
├── core/                         # Rust 后台核心引擎 (lanlink-core / cdylib / CLI)
│   └── src/
│       ├── lib.rs                # 公共库入口（供桌面守护进程、Android JNI 与 Linux CLI 共享）
│       ├── main.rs               # Windows/桌面无黑框守护进程与优雅停机
│       ├── android_jni.rs        # Android JNI 桥接与 VpnService TUN fd 交接
│       ├── api.rs                # Axum REST + WebSocket、严格本机 Origin 与 256-bit Token 鉴权
│       ├── config.rs             # ChaCha20-Poly1305 加密存储、串行原子写盘与损坏备份
│       ├── easytier.rs           # EasyTier TOML 防注入生成、进程/FFI 管理与 Peer 采集
│       ├── network.rs            # 真实 CIDR 避让、异步 STUN、私网端口测试与防火墙修复
│       ├── lan_broadcast.rs      # 按房间可选 UDP 广播中继 + MC Java 随机端口代理
│       ├── updater.rs            # 并发竞速国内镜像热更新 + SHA-256 & Ed25519 签名校验
│       ├── process_guard.rs      # Windows Job Object & 父进程看门狗
│       ├── state/                # 模块化状态管理 (mod / rooms / session / relays / games)
│       ├── adapters/             # 内建游戏/远程预设 + 外部 JSON 插件 + 文明 6 可选插件
│       └── bin/
│           ├── lanlink-cli.rs    # Linux / 跨平台交互菜单 + 无头模式 CLI
│           └── lanlink-sign.rs   # Release 产物 Ed25519 签名工具
├── app/                          # Flutter Material Design 3 跨端前端 (Windows + Android)
│   ├── android_overlay/          # Android Manifest / VpnService / MainActivity / Release 签名配置
│   └── lib/
│       ├── main.dart             # MD3 桌面/移动自适应壳层、ThemeData 缓存与托盘生命周期
│       ├── services/             # CoreClient / DesktopWindowService / AndroidBridge
│       ├── state/                # AppController 状态机与 0ms 乐观开关
│       ├── widgets/              # 标题栏 / 房间与邀请弹窗 / 端口测试 / 提权助手 / 更新弹窗
│       └── pages/                # 联机大厅 / 动态房间页 / 应用与端口 / 节点 / 设置
├── launcher/                     # Rust 单文件 SFX 启动器 (Named Mutex + 缓存自愈 -> LanLink.exe)
├── relays.json                   # 社区公共 EasyTier 节点列表（客户端自动同步）
├── scripts/                      # Windows / Android 打包与构建脚本
└── .github/workflows/
    └── build-windows.yml         # 全平台 CI：Windows x64 + Android arm64 + Linux CLI (x86_64/arm64)
```

---

## 本地构建

### Windows x64（单文件 EXE + 绿色版 ZIP）
环境要求：Rust (`stable`) + Flutter (`stable`, Windows desktop) + PowerShell。

```powershell
./scripts/build-windows.ps1
```

### Linux CLI（静态 musl）
环境要求：Rust (`stable`) + `musl-tools`。

```bash
cd core
rustup target add x86_64-unknown-linux-musl   # ARM64 用 aarch64-unknown-linux-musl
CC_x86_64_unknown_linux_musl=musl-gcc cargo build --release --bin lanlink-cli --target x86_64-unknown-linux-musl
```

---

## 致谢

- 底层组网引擎基于开源项目 **[EasyTier](https://github.com/EasyTier/EasyTier)**。
- 文明 6 局域网搜房与桥接思路脱胎并重构自 **[Civilization-VI-online-helper](https://github.com/GWNEVERFADE/Civilization-VI-online-helper)**。
