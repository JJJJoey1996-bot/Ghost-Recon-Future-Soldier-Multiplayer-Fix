# Tom Clancy's Ghost Recon: Future Soldier (PC v1.8 离线版) 现代化修复、汉化、全解锁与联机交接文档

本目录已完成面向 PC v1.8 离线整合版的分层注入改造，整合了 **英特卫简中化（`convert_oasis_zhcn.py` + 游击战保留英文 `WAVE`） + Win10/11 DX11 桥接与 2K 清晰抗炫光重绘字库 (`LG_Dat.d02`/`d03`) + 全 DLC 与多人 Gunsmith 全 28 处注入点解锁 + Cross-Com Enhanced 社区服务器（含 F5 面板“双联机模式一键切换”与“补丁设置”页签） + 增量 Steam SDR 中继 (`AppID 480`)**，并已将所有源码、补丁与脚本沉淀至独立 Git 仓库 `GRFS_PC_Patch/`。

---

## 1. 架构常见问题解答：本补丁是否自带服务器？如何切换？

- **原本开源项目（Cross-Com Enhanced）的定位**：主打公网测试社区服（`grfs-test.jdevwebb.net`）及独立自托管 `crosscom-server.exe`。
- **本整合补丁的现状**：**既随包自带本地服务端，也完全支持直连公网社区服**！
  - 游戏目录内自带 64 位 `GRFSFIX_Server\crosscom-server.exe`（v0.1.8 + `add-friend` 子命令）。当配置为本地服务端 + `steam_relay = true` 时，启动游戏会自动在 Kill-On-Close Job Object 下拉起 `crosscom-server.exe` 与 `grfsfix_steam_bridge.exe`（AppID 480），无需手工架设即可和 Steam 好友通过 Valve SDR 中继联机：
    - 好友连入同一 Steam Spacewar 大厅后，房主端自动替其注册账号，并自动调用 `crosscom-server add-friend` 将**房主与同大厅成员互加为 Cross-Com 双向好友**（同时启用 `timeBeginPeriod(1)` 高精度时钟、ICE P2P 直连优先 + Valve SDR 中继自动回退、`<=256B` 智能双发去重）。
  - **在游戏内按 `F5` 打开 Cross-Com 设置面板**：已扩展加载完整 **GB2312 一级汉字（3,755 字）+ 全量标点/UI 符号**（`cjk_ranges.rs`），彻底消除 `账号`、`诱饵`、`栅栏` 等 `?` 缺字；
    - **`服务器`** 页签底部支持一键切换 **Steam SDR 中继模式** vs **公网社区服直连**，并可直接切换 **Steam 大厅策略**（`auto` / `host` / `join`）与指定多网卡直连 IP（`peer_address`）。
    - **`账号`** 页签支持直接在 F5 面板内**修改 ASCII 用户名**或**一键导入合规化 Steam 昵称**（1~32 位 `a-zA-Z0-9_-.`）。
  - **新增 `补丁设置`（第 7 页签）**：已将 `plugins\FutureSoldierFix.ini` 的所有设置（帧率上限解锁、无边框全屏、失焦暂停、超宽屏分辨率/HUD 修复、举枪去暗角、跳过开场动画、CPU 核心限制、英特卫汉化、全 DLC、全内容、全主线战役章节选关、Uplay Passport 绕过）全部集成进 `F5` 菜单，保存后重启游戏生效（保留原版 EXE 未打 4GB LAA）。
- **游击战 / 战役合作如何联机搜索与邀请**：
  - 游戏原版机制中，**战役合作与游击战没有公开随机匹配**，只能邀请好友；**公开匹配搜索（快速匹配）**仅适用于对抗多人模式（Cross-Com 已将开局最低人数从 8 人放宽到 2 人）。
  - **推荐方案（公网社区服 `grfs-test.jdevwebb.net`）**：双方在 F5 → `服务器` 切为公网社区服并在 `账号` 各自起名，**无需 Steam 邀请**，直接在游戏主界面下方点 **`我的好友` → 搜索对方 Cross-Com 用户名加好友**，即可在游击战 / 战役合作大厅直接邀请加入；对抗模式也可直接快速匹配搜到彼此。
  - **Steam SDR 中继模式**：房主先开游戏（自动创建 Spacewar 大厅并启动内置 `crosscom-server.exe`），好友随后启动游戏或右键 Steam 好友「加入游戏」连入房主内置服；连入后**游戏内仍需通过 `我的好友` 互加对方 Cross-Com 用户名并从大厅发出邀请**，才能进入游击战 / 战役合作（对抗模式可直接匹配搜到）。

---

## 2. 分层架构与核心文件清单

```text
Future Soldier DX11.exe / Future Soldier.exe (x86)
  ├── winmm.dll (Ultimate ASI Loader x86, 1333 exports)
  │     └── plugins/FutureSoldierFix.asi
  │           ├── 系统与显示修复 (DllMain 4 核亲和、超宽屏、帧率解锁、无边框、去暗角)
  │           ├── 英特卫汉化 + DX11 Win10/11 桥接 (LG_Dat\LG_Dat.dll；
  │           │     D3D11CreateDevice -> D3D11CreateDeviceAndSwapChain)
  │           └── 全 DLC 与全内容解锁 (HasDlc、DLC1-3、AICLASS_PC_F.dll 全 28 处注入点)
  └── ubiorbitapi_r2_loader.dll + uplay_r1_loader.dll (Cross-Com Enhanced 适配版 x86)
        ├── 社区服务器协议层 (Orbit/Quazal/OnlineConfig、GRFSFIX_Saves 存档路径、人数门槛放宽)
        ├── 简体中文 F5 Overlay UI (msyh.ttc、双联机模式一键切换、FutureSoldierFix 补丁设置页签)
        └── steam_sdr.rs 增量中继挂钩 (WSAIoctl / connect / bind / 虚拟网卡注入)
              ├── 进程托管 1 (Job Object): GRFSFIX_Server/crosscom-server.exe (x64, v0.1.8)
              └── 进程托管 2 (Job Object): grfsfix_steam_bridge.exe (x64, steam_api64.dll AppID 480)
```

---

## 3. 简体中文、WAVE 原文保留与 2K 抗炫光字库改造

1. **繁转简 + 术语本地化 + 保留游击战 `WAVE`**（`GRFS_PC_Patch\scripts\convert_oasis_zhcn.py`）：
   - 先从英文原版 `backup_english_oasis/` 对齐，再将英特卫繁体文本（主包 `8,644` 条 + `DLC2` `402` 条）转换为大陆简体中文术语，且全程保留 `[A406]` / `{0}` / `<br>` 及原始转义字节，验证 `non_gbk_dropped={}`（零漏字）。
   - 游击战所有涉及敌方“波次/攻势”的条目（如 `WAVE`、`团队 WAVE 得分`、`WAVE 已完成`、`WAVE STREAKS`、`重新开始上一 WAVE`、`// 选择 WAVE`、`跳过 WAVE 间歇` 等 `38+2` 条）统一保留英文 `WAVE`，同时保持 `波兰语`、`波浪` 等非游击战词汇不变。
2. **2K 清晰度 + 抗炫光字库重绘**（`GRFS_PC_Patch\scripts\build_hd_zhcn_fonts.py`）：
   - 按 `LG_Dat.dll` 反汇编验证的 `190×126` GBK 网格 + 第 `41` 行（`0xAA`）第 `96..189` 列 ASCII 映射槽位：
   - **`LG_Dat\LG_Dat.d02`**：升级为 **`7600×5040`（`40×40`/格）**，使用微软雅黑常规体 `msyh.ttc` 4 倍超采样（`160×160 -> 40×40`，`size=118/106`、线性 `gamma=1.0`），兼顾 2K 锐利边缘与宽松字距。
   - **`LG_Dat\LG_Dat.d03`**：维持 `8360×5544`（`44×44`/格，零额外内存开销），同样改用 **微软雅黑常规体 `msyh.ttc`**（`4×` 超采样 `176×176 -> 44×44`，`size=116/104`），按 Fire UI 实机着色器精确标定 SDF 曲线（笔画零点 `alpha=112`、峰值 `alpha=162`、`rgb=alpha+19`、外扩收紧），彻底消除粗体发胖粘连与菜单炫光，达到英文原版级 2K 清脆观感。

---

## 4. 全 DLC、全主线战役选关与多人 Gunsmith 全配件解锁（32 处注入点）

在 `futuresoldierfix\src\unlocks.cpp` 针对 `AICLASS_PC_F.dll` 共实现 **32 处校验补丁**（实机日志全部输出 `ok=true`）：
- **全局与模式/游击战（15 处）**：`0xA9B9B`（Deluxe 循环）、`0xA9BC1`（DLC1 授权）、`0xA9EBC` / `0xA9EC9`（豪华/游击战地图门控）、`0xAA71C`（`forceunlocks everything`）、`0x47C8A0` / `0x47CBB0` / `0x47CE50` / `0x47D1E0`（全武器/配件/涂装/64-bit 位掩码与中央分派器）、`0x4238F0` + `0x420FD8` / `0x420FE0`（游击战全地图与 50 WAVE）、`0x444320` / `0x446587`（模式/关卡访问限制）、`0xABE00`（Uplay Passport 绕过）+ `0x7255BC=80`（等级上限 80）。
- **多人模式 Gunsmith 全配件/等级锁/配装（13 处）**：`0x402F3A`（绕过 `等級X時解鎖` 锁定判断）、`0x402FF6` / `0x403005` / `0x40302D`（清除锁图标标记）、`0x4030B1`（等级回退锁定）、`0x402C8B` / `0x403196` / `0x4035C2` / `0x403780`（多人武器列表、配件装备、武器选用、涂装/迷彩解锁）、`0x3FDC55` / `0x45A40A` / `0x45BA3F` / `0x45F663`（多人配装槽位与装备进度锁）。
- **主线战役全章节选关内存解锁（4 处新增，独立开关 `UnlockAllCampaignMissions = true`）**：`0x4342E1`（`2..12` 关选关列表按钮可点击）、`0x435D2A`（任务卡片解锁显示，不改个人通关勾号）、`0x0100B0`（`IsMissionUnlocked` 返回放行）与 `0x430FFA`（首关提示拦截绕过）。

---

## 5. Git 仓库与源码打包/重编译

补丁工程 Git 仓库位于 **`D:\Tom Clancy's Ghost Recon Future Soldier\GRFS_PC_Patch\`**：

- 打包发布包：
  ```powershell
  Set-Location "D:\Tom Clancy's Ghost Recon Future Soldier\GRFS_PC_Patch"
  # 核心注入补丁
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1
  # 含简体中文英特卫与 2K 抗炫光字库
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1 -IncludeInterwise
  # 含英特卫汉化 + DLC1..3 完整合并包
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1 -IncludeInterwise -IncludeDlc
  ```
- 重编译 `FutureSoldierFix.asi`（x86 Release）：
  ```powershell
  cmake --build "D:\Tom Clancy's Ghost Recon Future Soldier\futuresoldierfix\build_x86" --config Release
  Copy-Item "D:\Tom Clancy's Ghost Recon Future Soldier\futuresoldierfix\build_x86\Release\FutureSoldierFix.asi" "D:\Tom Clancy's Ghost Recon Future Soldier\plugins\FutureSoldierFix.asi" -Force
  ```
- 重编译 Cross-Com 客户端 DLL（x86 Rust `nightly-2025-10-15`）：
  ```powershell
  Set-Location "D:\Tom Clancy's Ghost Recon Future Soldier\cross-com-enhanced"
  cargo build --release --target i686-pc-windows-msvc -p crosscom-orbit -p crosscom-uplay
  Copy-Item "target\i686-pc-windows-msvc\release\ubiorbitapi_r2_loader.dll" "D:\Tom Clancy's Ghost Recon Future Soldier\ubiorbitapi_r2_loader.dll" -Force
  Copy-Item "target\i686-pc-windows-msvc\release\uplay_r1_loader.dll" "D:\Tom Clancy's Ghost Recon Future Soldier\uplay_r1_loader.dll" -Force
  ```
