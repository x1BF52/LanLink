# LanLink — 通用局域网游戏联机工具

> **Rust Core (`EasyTier` 引擎) + Flutter Material Design 3 桌面端 + 单文件便携启动器**  
> 面向所有支持局域网联机（LAN）游戏的现代化桌面工具，并将 **文明 6（Civilization VI）** 专属搜房桥接解耦为独立可选插件。

---

## 核心特性（v0.7.1）

### 1. 极简玩家优先的 Material Design 3 桌面体验
- **首页「我要开房 / 加入好友」双主卡**：去除了首页冗余按钮与极客术语，未联机时左右两大入口一眼分清身份；点「加入好友」自动识别剪贴板里的邀请口令秒连，老玩家下方直接点「常用车队」一键复连。
- **一键复制聊天邀请口令 & 空房新手引导**：房间页一键复制带人话的微信/QQ 邀请消息（好友复制整条聊天记录打开软件即可自动进房），房间刚开等待队友时展示 2 步开黑引导卡，首位队友进房自动收起；队友进房/离房即时弹出提示与柔和提示音。
- **极简 3 秒新建车队**：默认只需填车队名字与身份，房间号/密码/自定义节点/虚拟 IP 等均折叠进「高级网络设置」。
- **一体化无缝桌面壳层 & 系统托盘**：通顶 `NavigationRail`、自定义 MD3 标题栏按钮、6 套 Material You 种子色、中英双语；联机中关闭窗口可自动收进托盘不断线，彻底退出零残留。

### 2. 开箱即用的 EasyTier 组网与智能网络防坑
- **默认虚拟局域网（TUN）+ 一步原位 UAC 提权**：启动 TUN 房间时仅对后台 `lanlink-core.exe` 触发一次系统 UAC 授权，无需重启整个 GUI；也可随时切回 **免权限端口隧道（No-TUN）**（端口增删自动热重载）。
- **内置社区公益节点 & 自建 VPS / 订阅源**：开箱自带多个社区公共 EasyTier 节点，支持并发限流测速与一键同步动态节点，同时支持添加个人 VPS 或自定义节点订阅 URL。
- **真实 CIDR 自动避让冲突网段**：通过 Windows `GetIpAddrTable` 读取真实子网掩码（支持 `/8`、`/16`、`/24`），自动避开本机已占用的企业 VPN / ZeroTier / 路由器网段（`10.144.144.0/24` 冲突时自动步进 `10.145+` 或回落 `172.24.x` / `192.168.x`），房主与加入者自动跟随。
- **代理冲突智能引导与排障工具**：自动识别本机 Clash / FlClash / Mihomo 代理 TUN（`198.18.0.0/15`），规则模式下通常可直接联机无需手改订阅文件；仅当成员持续走中继时在房间页提供一键复制 FlClash 覆写规则弹窗；另支持双房主 IP 冲突一键切为加入者、一键修复 Windows 防火墙与实时滚动日志。
- **内置国内加速镜像一键热更新**：启动时静默检测最新 GitHub Release，自动通过已实测可用的国内加速镜像（`gh-proxy.com` / `hk.gh-proxy.com` / `ghfast.top`）并回退 GitHub 直连，下载后校验 PE 文件头与完整性，自动覆盖当前 `LanLink.exe` 并无缝重启。

### 3. 通用游戏预设、外部 JSON 插件与广播转发
- **一键联动游戏预设**：内置 Minecraft Java / Bedrock、泰拉瑞亚、星露谷、幻兽帕鲁、饥荒、Factorio 等常见局域网游戏预设，开关即联动端口映射与局域网发现。
- **外部 JSON 插件扩展**：支持在 `%LOCALAPPDATA%\LanLink\plugins\*.json` 放入自定义游戏预设（首次启动自动生成 `example_game.json.sample` 模板，带 `schema_version` 校验与内建预设保护）。
- **Minecraft Java 随机端口自动识别 & 双模局域网发现中继**：TUN 模式下默认开启 UDP `4445` 智能嗅探，自动捕获房主「对局域网开放」生成的任意随机端口，并在队友本机拉起轻量 TCP 代理改写 `[AD]<port>[/AD]` 组播重新注入，**真正实现免填 IP/端口、进多人游戏直接刷出房一键加入**；同时在房间页实时展示已嗅探世界与一键复制直连地址，并在开启 Bedrock (`19132`) / Source (`27015`) 预设时按需启用有状态 UDP 查询代理。
- **文明 6 可选协议插件**：默认关闭、零后台开销；开启后自动跟随动态避让后的真实房主虚拟 IP，托管 `62900` 搜房探测与 `62056` 会话桥接。

### 4. 单文件交付与本地安全边界
- **单文件便携版 `LanLink.exe`**：内置 Rust SFX 启动器（`launcher/`），发给好友只需一个文件；采用 Windows Named Mutex 防并发解压、精确窗口类单实例唤醒托盘、`.ready` 哈希完整性自愈及过期缓存自动清理。
- **本地 API 安全加固**：每次启动生成独立 256-bit 随机 `X-LanLink-Token` 鉴权 + 严格本机 Origin / WebSocket 防跨站校验；房间密码使用 `ChaCha20-Poly1305` 加密存储，支持串行原子写盘与损坏自动备份；EasyTier TOML 严格防注入，异常崩溃后自动清扫临时配置；Windows Job Object + 父进程看门狗保障无孤儿进程残留。

---

## 快速上手

1. 前往本仓库右侧 **[Releases](https://github.com/x1BF52/LanLink/releases)** 下载最新版 **`LanLink.exe`**（单文件便携版；如需绿色解压目录可下载 `LanLink-windows-x64.zip`）。
2. 双击 **`LanLink.exe`** 运行：
   - **我是房主**：在首页左卡点 **「一键开房」**（首次 TUN 模式确认一次系统授权）→ 点 **「复制邀请口令」** 粘贴发到微信/QQ 群 → 进游戏开局域网房间即可。
   - **我是好友**：复制房主发来的整条邀请消息 → 打开 LanLink 自动弹窗点 **「立即连接」**（或点首页右卡 **「粘贴口令加入」**）→ MC Java 自动刷房直进，其他游戏填顶部房主 IP 加入。

> 💡 **关于代理软件（FlClash / Clash Verge 等）**：规则模式下通常无需做任何修改即可正常联机（不需要手动改机场 YAML 订阅文件）；若出现队友持续显示「中继」或延迟异常，可点击软件内置的「共存指南」一键复制 2 行覆写规则或临时关闭代理 TUN。

---

## 外部游戏插件示例

在「游戏」页点击「打开插件目录」（位于 `%LOCALAPPDATA%\LanLink\plugins\`），新建任意 `.json` 文件（如 `my_game.json`）后点击刷新即可生效：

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
├── core/                         # Rust 后台核心引擎 (lanlink-core)
│   └── src/
│       ├── main.rs               # 无黑框守护进程、CLI 参数与优雅停机兜底
│       ├── api.rs                # Axum REST + WebSocket、严格本机 Origin 与 Token 鉴权
│       ├── config.rs             # ChaCha20-Poly1305 加密存储、串行原子写盘与损坏备份
│       ├── easytier.rs           # EasyTier TOML 防注入生成、进程管理与 JSON Peer 采集
│       ├── network.rs            # 真实 CIDR 避让、异步 STUN、私网端口测试与防火墙修复
│       ├── lan_broadcast.rs      # 智能 MC Java 随机端口代理 + 有状态 UDP 查询发现中继
│       ├── updater.rs            # 国内镜像自动降级检查更新 + PE/长度校验 + 无缝替换重启
│       ├── process_guard.rs      # Windows Job Object & 父进程看门狗
│       ├── state/                # 模块化状态管理 (mod / rooms / session / relays / games)
│       └── adapters/
│           ├── presets.rs        # 内建游戏预设 + 外部 JSON 插件加载与校验
│           └── civ6/             # 独立可选的文明 6 协议插件 (detector / bridge)
├── app/                          # Flutter Material Design 3 桌面前端
│   └── lib/
│       ├── main.dart             # 无边框 MD3 壳层、ThemeData 缓存与托盘生命周期
│       ├── services/             # CoreClient (鉴权/提权/WS) & DesktopWindowService (托盘/窗口)
│       ├── state/                # AppController 状态机与乐观更新回滚
│       ├── widgets/              # 标题栏 / 房间与邀请弹窗 / 端口测试弹窗 / 提权助手 / 动效
│       └── pages/                # 联机大厅 / 动态房间页 / 游戏与插件 / 节点 / 设置
├── launcher/                     # Rust 单文件 SFX 启动器 (Named Mutex + 缓存自愈 -> LanLink.exe)
├── scripts/
│   ├── download-easytier.ps1     # 拉取官方 EasyTier Windows 二进制与运行库 DLL
│   └── build-windows.ps1         # 本地一键构建单文件 EXE 与便携版 ZIP
└── .github/workflows/
    └── build-windows.yml         # GitHub Actions 自动测试、构建与 Tag Release 发布
```

---

## 本地构建（Windows x64）

环境要求：Rust (`stable`) + Flutter (`stable`, Windows desktop) + PowerShell。

```powershell
# 一键拉取 EasyTier、跑完 Rust/Flutter 测试与分析，并产出 dist\LanLink.exe 与 dist\LanLink-windows-x64.zip
./scripts/build-windows.ps1
```

---

## 致谢

- 底层组网引擎基于开源项目 **[EasyTier](https://github.com/EasyTier/EasyTier)**。
- 文明 6 局域网搜房与桥接思路脱胎并重构自 **[Civilization-VI-online-helper](https://github.com/GWNEVERFADE/Civilization-VI-online-helper)**。
