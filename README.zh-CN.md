# 幽灵行动：未来战士（GRFS）多人联机与 PC 综合修复补丁

<p align="center">
  <a href="README.md">English</a> | <strong>简体中文</strong>
</p>

这是一个针对 PC 版 **《汤姆·克兰西：幽灵行动 4 未来战士》（Tom Clancy's Ghost Recon: Future Soldier, v1.8）** 的**一站式综合修复与联机优化补丁**。

本项目以 [**Cross-Com Enhanced**](https://github.com/JDevWebb/cross-com-enhanced)、[**FutureSoldierFix**](https://codeberg.org/Lyall/FutureSoldierFix) 和 [**Gyro4All**](https://github.com/gfgerard/Gyro4All) 三个开源项目为创作基础，进行了整合修改，并针对**联机功能与底层网络代码做了大幅优化**。补丁通过 **Steam 中继（Steam Datagram Relay）** 彻底解决了原版联机难连的问题，解除 Uplay 启动绑定，提供 **4GB 大内存支持**，并内置帧率解锁、关卡/DLC 解锁、陀螺仪瞄准、摇杆死区自定义、一键跳过过场动画以及全新的实时联机控制面板。

---

## 核心特性

### 1. 深度优化的联机功能（Steam 中继 + 全新实时界面）
- **基于 Cross-Com Enhanced 深度重构：** 原版游戏存在各种奇怪的网络限制，极易因联机端口、不同网络类型（NAT）或网络延迟导致连接失败。
- **Steam 中继（SDR）联机，零封号风险：** 本补丁将原有联机服务端与 **Steam 中继（Steam Datagram Relay，使用 Steam 开发者用于测试联机功能的接口 AppID `480`）** 相结合，基本排除了所有端口和网络类型导致的联机异常，无需折腾端口映射或虚拟局域网，且**不存在任何封号风险**。
- **全新 `F5` 实时控制台（支持主动加入与邀请）：** 原版游戏的玩家状态采用**静态刷新机制**（只有在触发网络功能时才会刷新），导致经常无法邀请玩家、甚至无法正常出现邀请按钮。本补丁创建了全新的游戏内控制台界面，直接调取游戏内的**实时玩家状态**，新增了**主动加入（Join）**与**邀请（Invite）**功能，并同时支持 **Steam 中继 / 纯局域网（无需 Steam）/ 社区公共服务器** 三种模式切换。

### 2. 脱离 Uplay 绑定，全版本直接启动
- 针对原版糟糕的 Uplay 启动体验做了专门处理，**不再绑定 Uplay 进行启动**。
- 适用于**任何版本**（Steam 版或 Uplay 版均可直接启动游玩）。

### 3. 4GB 大内存支持与杀软误报说明
- 由于本补丁集成了较多功能，原版 32 位游戏的 **2GB 内存上限**极易导致游戏崩溃。因此本项目对游戏启动程序（`Future Soldier DX11.exe` 和 `Future Soldier DX9.exe`）进行了修改，使其支持 **4GB 大内存（LAA）**。
- > **⚠️ 杀毒软件误杀提示：** 由于修改了游戏主程序并包含插件注入组件，**可能会引起杀毒软件（如 Windows Defender）的误杀或隔离**。如果遇到无法启动或功能缺失，请对照下方的[**完整补丁文件列表**](#完整补丁文件列表)核对是否缺少文件。

### 4. 画面、解锁与操控增强
- **内置帧率解锁：** 解除原版帧率限制（并集成无边框窗口、超宽屏等修复）。
  - *提示：* 帧率解锁可能会触发游戏原本自带的一些老旧引擎 Bug。如遇异常，建议尝试使用 **强制 DX9 启动**（运行 `Future Soldier DX9.exe`），或者关闭所有特效、降低分辨率、开启垂直同步（属于游戏引擎过老导致的问题）。
- **关卡解锁 & DLC 解锁：** 支持解锁战役/游击战关卡与 DLC 内容。
  - > **⚠️ DLC 重要备注：** 如果你的游戏本体中**没有安装 DLC 文件**，在游戏内选择了 DLC 内容可能会出现**无限载入**的情况。（关于停售 DLC 的相关说明，会在后续补充。）
- **原生陀螺仪瞄准 & 手柄摇杆增强：** 参考 Gyro4All 添加了陀螺仪瞄准支持，并修改了游戏默认的摇杆支持逻辑，支持自定义调节摇杆死区与功能。
- **一键跳过开场与过场动画：** 支持一键跳过开场动画和游戏内过场动画（合作模式下与房主同步跳过）。

---

## 预览截图

### 在线房间浏览器（房主视角）
游戏中按 **`F5`** 即可呼出 Cross-Com 控制台。支持实时查看在线人数与房间数、一键创建房间（Create Room）、自定义最大玩家数，以及左上角一键切换 **中文 / English** 界面。

![在线房间浏览器 - 房主视角](screenshots/01_lobby_browser_host.png)

### 服务器与 Steam 中继状态
实时查看内置本地服务器（`127.0.0.1:21080`）与 **Steam SDR 中继**运行状态（`Enabled (AppID 480)`、`Valve SDR Ready`、虚拟 IP 分配）。

![服务器与 Steam 中继状态](screenshots/02_server_steam_sdr_status.png)

### 三种联机模式自由切换
在 `SERVER` 标签页中支持三种联机模式切换：
1. **Steam 中继模式（默认）：** 内置服务端 + Valve SDR 中继，免配置直连。
2. **离线局域网模式（无需 Steam）：** 支持创建局域网服务器、自动扫描局域网房间或手动输入 IP 加入。
3. **社区公共服务器模式：** 连接社区公开服（如 `grfs-test.jdevwebb.net`）或自定义地址。

![三种联机模式切换](screenshots/03_server_mode_switcher.png)

### 实时玩家状态与主动加入 / 邀请
在游戏主界面呼出 `F5` 控制台，实时显示当前服务器上的玩家状态（例如 `CUSTOM LOBBY 1/4`、`ONLINE`）与延迟（`ICE Direct 0 ms`），直接提供可用的 **Join（加入）** 与 **Invite（邀请）** 按钮，彻底解决原版静态刷新导致无法邀请的问题。

![实时玩家状态与主动加入](screenshots/04_lobby_realtime_join_invite.png)

### 游戏内实机联机画面（游击战合作模式）
实机测试游击战模式（Wave 01/50）与队友联机流畅游玩。

![游戏内实机联机画面](screenshots/05_ingame_coop_guerrilla.png)

### 对局中随时呼出 `F5` 控制台
在游戏对局过程中可随时按 `F5` 查看当前房间与队友实时状态（`Host [IN MATCH]`、`ICE Direct 0 ms`），无需退出当前对局。

![对局中呼出 F5 控制台](screenshots/06_ingame_overlay_status.png)

---

## 安装与使用说明

### 安装方法
1. 前往本仓库的 [**Releases（发行版）**](../../releases) 页面，下载 **`GRFSv261206patch-4GB-EN-NoDLC.zip`**。
2. 解压压缩包，将里面的**所有文件和文件夹直接粘贴到游戏根目录**下。
3. 当系统提示是否替换现有文件时，选择**全部替换**即可。
4. 如使用默认的 **Steam 中继**联机，请确保已登录并运行 Steam 客户端；随后直接运行 `Future Soldier DX11.exe` 启动游戏（如遇 DX11 引擎 Bug 可改用 `Future Soldier DX9.exe`）。

### 使用说明（`F5` 联机控制台）
- **呼出界面：** 进入游戏后按 **`F5`** 按键，即可启动 Cross-Com 服务器浏览与控制台界面。
- **默认 Steam 中继模式：** 在大厅（Lobby）中可以看到当前在线玩家创建的房间。补丁**默认会自动加入一个已开启的房间**；如果当前没有可用房间，它会**自动为你创建一个新房间**。
- **房主退出时的处理：** 如果你加入了别人创建的房间，当对方关闭游戏时，你会断开连接。此时直接在 **`F5`** 菜单中点击创建自己的服务器/房间，或者加入其他在线玩家的新房间即可。
- **切换其他联机模式：** 在 `Server`（服务器与网络设置）标签页中，还可以自由切换回该项目原本的**社区公共服**或**局域网连接（LAN）**模式。

---

## 完整补丁文件列表

以下是发行补丁包（`GRFSv261206patch-4GB-EN-NoDLC.zip`，共 27 个文件）的完整目录清单。如果怀疑被杀毒软件误杀，请核对游戏根目录是否缺少以下任意文件：

```text
Future Soldier DX11.exe
Future Soldier DX9.exe
README.txt
crosscom.toml
grfsfix_steam_bridge.exe
steam_api64.dll
steam_appid.txt
ubiorbitapi_r2_loader.dll
uplay_r1_loader.dll
winmm.dll
GRFSFIX_Assets/
├── Text/
│   ├── en/
│   │   ├── Oasis_English.inf
│   │   └── dlc2/
│   │       └── Oasis_English.inf
│   └── zh-CN/
│       ├── Oasis_English.inf
│       └── dlc2/
│           └── Oasis_English.inf
├── banners/
│   ├── sidebar_0.bmp
│   ├── sidebar_1.bmp
│   ├── sidebar_2.bmp
│   ├── sidebar_3.bmp
│   └── sidebar_4.bmp
└── fonts/
    └── SourceHanSansCN-Heavy.ttf
GRFSFIX_Server/
└── crosscom-server.exe
LG_Dat/
├── LG_Dat.d02
├── LG_Dat.d03
└── LG_Dat.dll
Language/
└── Oasis_English.inf
plugins/
├── FutureSoldierFix.asi
└── FutureSoldierFix.ini
```

---

## 免责声明与已知局限

- **请知悉：** 虽然本项目在联机网络、内存稳定性与交互体验上做了大量优化工作，但**游戏本身的联机代码质量与 PC 移植效果较差，因此游玩过程中可能依然会出现各种不可预见的 Bug**。
- 本仓库不包含任何育碧版权游戏本体文件或 DLC 资源包，请自行准备正版游戏文件。

---

## 开源致谢（项目来源）

本项目基于以下三个优秀的开源项目作为基础进行整合与二次开发，特此致谢：

| 项目名称 | 原作者 | 项目地址 | 在本补丁中的作用 |
| :--- | :--- | :--- | :--- |
| **Cross-Com Enhanced** | JDevWebb | https://github.com/JDevWebb/cross-com-enhanced | 自建服务器、局域网及社区联机的核心基础（基于 `14620a6` 并深度改造 Steam SDR 与 UI） |
| **FutureSoldierFix** | Lyall | https://codeberg.org/Lyall/FutureSoldierFix | 帧率解锁、无边框窗口、超宽屏及基础 PC 修复 |
| **Gyro4All** | gfgerard | https://github.com/gfgerard/Gyro4All | 世界空间陀螺仪解算方案参考，用于实现本补丁的原生陀螺仪瞄准 |

---

## 许可证说明

本仓库整合了多个开源来源的代码，各部分分别保留其原始许可证：

- `GRFS_PC_Patch/src/futuresoldierfix/`：FutureSoldierFix，MIT 许可证（版权归 Lyall）。
- `cross-com-enhanced/`：详见 [`cross-com-enhanced/LICENSE.md`](cross-com-enhanced/LICENSE.md)。Cross-Com Enhanced 原创部分为 MIT 许可证；其引用的上游 [5th Echelon](https://github.com/unixoide/5th-echelon)（`quazal/`、`tools/quazal-tools/`）目前尚未选择开源许可证，版权归原作者所有。
- 第三方依赖库及字体分别遵循各自原始许可证（MIT / BSD / OFL / BSL-1.0）。
- *Tom Clancy's Ghost Recon: Future Soldier* 及相关商标归 Ubisoft Entertainment 所有，本项目与育碧官方无任何关联。
