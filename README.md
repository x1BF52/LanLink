# LanLink — 通用局域网游戏联机工具

> **Rust Core (`EasyTier` 引擎) + Flutter Material Design 3 桌面端 + 单文件便携启动器**  
> 面向所有支持局域网联机（LAN）游戏的现代化桌面工具，并将 **文明 6（Civilization VI）** 专属搜房桥接解耦为独立可选插件。

---

## 核心特性（v0.5.1）

### 1. 无边框 Material Design 3 桌面体验
- **一体化无缝桌面壳层**：通顶 `NavigationRail` 侧栏、自定义 MD3 标题栏按钮，自动同步 Windows 深浅色原生边框与 6 套 Material You 种子色主题（支持浅色 / 深色 / 跟随系统及中英双语）。
- **动态「房间」实时面板**：仅在联机中自动出现并聚焦，顶部常驻房主虚拟 IP（一键复制）、游戏端口连通性测试器（TCP / UDP / TCP+UDP）、运行时长与流量统计；下方大视口展示可搜索、可按 P2P / 中继筛选的成员网格，信号健康态安静、异常态自动标红提醒。
- **系统托盘后台常驻 & 零残留退出**：联机中点右上角 `×` 可自动收进托盘继续打游戏不断线；未联机关闭或右键托盘「彻底退出」将清理 EasyTier、关闭虚拟网卡并释放全部文件句柄。
- **剪贴板自动识别邀请链接**：好友复制 `lanlink://v1/...` 链接后切回 LanLink 自动弹窗，一键同步房主模式、节点、避让后的虚拟网段及游戏预设。

### 2. 开箱即用的 EasyTier 组网与智能网络防坑
- **默认虚拟局域网（TUN）+ 一步原位 UAC 提权**：启动 TUN 房间时仅对后台 `lanlink-core.exe` 触发一次系统 UAC 授权，无需重启整个 GUI；也可随时切回 **免权限端口隧道（No-TUN）**（端口增删自动热重载）。
- **内置社区公益节点 & 自建 VPS / 订阅源**：开箱自带多个社区公共 EasyTier 节点，支持并发限流测速与一键同步动态节点，同时支持添加个人 VPS 或自定义节点订阅 URL。
- **真实 CIDR 自动避让冲突网段**：通过 Windows `GetIpAddrTable` 读取真实子网掩码（支持 `/8`、`/16`、`/24`），自动避开本机已占用的企业 VPN / ZeroTier / 路由器网段（`10.144.144.0/24` 冲突时自动步进 `10.145+` 或回落 `172.24.x` / `192.168.x`），房主与加入者自动跟随。
- **代理冲突检测与排障工具**：自动识别本机 Clash / FlClash / Mihomo 代理 TUN（`198.18.0.0/15` Fake-IP）、自动识别房间内双房主 IP 冲突并提供「一键切为加入者」、内置一键修复 Windows 防火墙（限定内网/虚拟网段入站）与实时滚动日志。

### 3. 通用游戏预设、外部 JSON 插件与广播转发
- **一键联动游戏预设**：内置 Minecraft Java / Bedrock、泰拉瑞亚、星露谷、幻兽帕鲁、饥荒、Factorio 等常见局域网游戏预设，开关即联动端口映射与局域网发现。
- **外部 JSON 插件扩展**：支持在 `%LOCALAPPDATA%\LanLink\plugins\*.json` 放入自定义游戏预设（首次启动自动生成 `example_game.json.sample` 模板，带 `schema_version` 校验与内建预设保护）。
- **双模局域网发现中继**：TUN 模式下支持 Minecraft Java (`4445`) 组播公告转发，并在开启对应游戏预设时按需启用 Bedrock (`19132`) / Source (`27015`) 有状态 UDP 查询-应答代理。
- **文明 6 可选协议插件**：默认关闭、零后台开销；开启后自动跟随动态避让后的真实房主虚拟 IP，托管 `62900` 搜房探测与 `62056` 会话桥接。

### 4. 单文件交付与本地安全边界
- **单文件便携版 `LanLink.exe`**：内置 Rust SFX 启动器（`launcher/`），发给好友只需一个文件；采用 Windows Named Mutex 防并发解压、精确窗口类单实例唤醒托盘、`.ready` 哈希完整性自愈及过期缓存自动清理。
- **本地 API 安全加固**：每次启动生成独立 256-bit 随机 `X-LanLink-Token` 鉴权 + 严格本机 Origin / WebSocket 防跨站校验；房间密码使用 `ChaCha20-Poly1305` 加密存储，支持串行原子写盘与损坏自动备份；EasyTier TOML 严格防注入，异常崩溃后自动清扫临时配置；Windows Job Object + 父进程看门狗保障无孤儿进程残留。

---

## 快速上手

1. 前往本仓库右侧 **[Releases](https://github.com/x1BF52/LanLink/releases)** 下载最新版 **`LanLink.exe`**（单文件便携版；如需绿色解压目录可下载 `LanLink-windows-x64.zip`）。
2. 双击 **`LanLink.exe`** 运行：
   - **我是房主**：在「联机」页点右下角 **「启动联机」**（首次 TUN 模式确认一次系统授权）→ 点 **「分享链接」** 发给好友 → 进游戏开局域网房间即可。
   - **我是好友**：复制房主发来的 `lanlink://v1/...` 链接 → 打开 LanLink 后弹窗点 **「立即连接」** → 进游戏填顶部显示的房主虚拟 IP 加入。

> 💡 **关于代理软件（Clash / v2rayN 等）**：若本机同时开启了代理的 TUN 模式且出现打洞失败/延迟偏高，建议在代理规则中将 `easytier-core.exe` 设为直连，或联机时临时关闭代理 TUN。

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
│       ├── lan_broadcast.rs      # 双模局域网发现中继 (组播公告 + 有状态 UDP 查询代理)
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
