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

`lanlink-cli` 是为 **Linux 桌面、云服务器、家庭 NAS、树莓派与软路由** 设计的轻量命令行客户端，与 Windows / Android 端共享完全一致的 `lanlink://v1/...` 邀请口令、加密配置与公共节点体系，且为 **静态 `musl` 编译、零动态库依赖**（Debian / Ubuntu / Arch / Fedora / Rocky / openSUSE / Alpine 均可直接运行）。

### 1. 下载与解压

```bash
# 查看本机架构（x86_64 或 aarch64）
uname -m

# 以 x86_64 为例（ARM64 请将 x86_64 替换为 arm64）
tar -xzf LanLink-cli-linux-x86_64.tar.gz
cd lanlink-cli-linux-x86_64
```

解压目录结构：
```text
lanlink-cli-linux-x86_64/
├── lanlink-cli            # LanLink 命令行主程序（静态链接）
├── README-LINUX.txt       # 简要速查说明
└── bin/
    ├── easytier-core      # 配套 EasyTier 核心引擎
    └── easytier-cli       # 配套 EasyTier RPC 查询工具
```

> 可选：安装到系统路径以便在任意目录直接执行 `lanlink-cli`：
> ```bash
> sudo install -Dm755 lanlink-cli /usr/local/bin/lanlink-cli
> sudo install -Dm755 bin/easytier-core /usr/local/bin/easytier-core
> sudo install -Dm755 bin/easytier-cli /usr/local/bin/easytier-cli
> ```

### 2. 交互式菜单模式（推荐日常使用）

直接运行程序即可进入 1~7 数字交互菜单：

```bash
# 虚拟局域网 (TUN) 模式需要 root 或 CAP_NET_ADMIN 权限：
sudo ./lanlink-cli

# 如果只想用免权限端口隧道 (No-TUN)，普通用户即可直接启动：
./lanlink-cli
```

主菜单功能一览：
- **`1. 快速开房 / 启动默认房间`**：一键启动默认房间或新建临时房间（支持多连或替换当前房间）
- **`2. 粘贴邀请口令加入`**：直接整条粘贴 Windows/Android 好友发来的微信/QQ 邀请消息，自动提取口令并加入
- **`3. 常用房间管理`**：查看已保存房间、新建房间、按序号启动（支持并发多连）或删除
- **`4. 当前房间与成员`**：查看在线成员 IP/路由方式/延迟、生成并打印邀请口令、多连切换焦点房间、断开当前或全部房间
- **`5. 连接模式与端口转发`**：切换 TUN / 免权限模式、开关常用应用预设、添加/删除自定义端口转发规则、开关当前房间广播转发
- **`6. 公共节点与测速同步`**：全节点测速、从 GitHub `relays.json` 同步社区公共节点、启停指定节点
- **`7. 修改昵称 & 最近日志`**：自定义联机昵称、查看最近 20 条运行日志
- **`0. 断开全部并退出`**（或按 `Ctrl+C`，会自动优雅清理全部 EasyTier 子进程与虚拟网卡）

### 3. 非交互 / 无头快捷模式（服务器 / NAS / 脚本挂机）

适合在无交互终端、SSH 后台或 `systemd` 中一键建房或加入房间：

```bash
# 1) 以 TUN 模式一键开临时房并打印邀请口令（Ctrl+C 安全退出）
sudo ./lanlink-cli --host

# 2) 无 root 权限时，以免权限端口隧道模式开房
./lanlink-cli --host --mode no-tun

# 3) 粘贴邀请口令直接加入（整条带中文的聊天邀请文本也可以）
sudo ./lanlink-cli --join "lanlink://v1/..."

# 4) 覆盖邀请推荐模式，强制以无 root 的免权限模式加入
./lanlink-cli --join "lanlink://v1/..." --mode no-tun

# 5) 加入不含密码的邀请口令时，通过 --secret 手动传入房间密码
sudo ./lanlink-cli --join "lanlink://v1/..." --secret "my-room-password"

# 6) 指定独立配置目录（方便单机跑多套隔离配置）
sudo ./lanlink-cli --data-dir /var/lib/lanlink --host
```

全部命令行参数：

| 参数 | 说明 |
|---|---|
| `--host` | 非交互模式：启动临时房主并打印房间号、本机虚拟 IP 与邀请口令（与 `--join` 互斥） |
| `--join <INVITE>` | 非交互模式：解析并加入指定邀请口令或整条邀请文本（与 `--host` 互斥） |
| `--mode <tun\|no-tun>` | 指定网络模式（`--host` 默认 `tun`；`--join` 指定时可覆盖邀请口令的推荐模式） |
| `--secret <PASSWORD>` | `--join` 加入不含密码的口令时，手动提供房间密码 |
| `--data-dir <PATH>` | 自定义配置与加密存储目录（默认 `$XDG_CONFIG_HOME/lanlink` 或 `~/.config/lanlink`） |
| `--easytier-dir <PATH>` | 自定义 `easytier-core` / `easytier-cli` 所在目录（默认自动探测程序同目录、`bin/` 与 `PATH`） |

### 4. 免 `sudo` 使用 TUN 模式（可选）

如果不想每次执行 `sudo`，可仅给 `easytier-core` 授予创建 TUN 网卡所需的最小能力 `CAP_NET_ADMIN`：

```bash
sudo setcap cap_net_admin+eip /usr/local/bin/easytier-core
# 之后普通用户即可直接跑 TUN 模式：
lanlink-cli --host
```

> 请确保内核已加载 TUN 模块（`/dev/net/tun` 存在；部分精简容器需挂载 `--device /dev/net/tun --cap-add NET_ADMIN`）。

### 5. 配置为 `systemd` 后台常驻服务（NAS / 家庭服务器示例）

例如让家里的 Linux NAS / 服务器开机自动连入你的专属房间（把邀请口令替换为你从 Windows/Android 生成的固定房间口令）：

```ini
# /etc/systemd/system/lanlink.service
[Unit]
Description=LanLink Virtual LAN Client
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=/usr/local/bin/lanlink-cli --data-dir /var/lib/lanlink --join "lanlink://v1/你的邀请口令"
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
```

启用并查看状态：

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now lanlink
sudo journalctl -u lanlink -f
```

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
