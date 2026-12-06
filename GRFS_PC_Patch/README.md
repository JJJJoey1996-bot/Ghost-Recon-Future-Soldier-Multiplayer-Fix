# GRFS PC All-in-One Patch (`DLC + 汉化 + 联机注入补丁`)

针对 *Tom Clancy's Ghost Recon: Future Soldier* (PC v1.8 离线版) 的综合现代化注入补丁源码与打包仓库，整合了三大核心能力：

1. **英特卫官方绿色汉化 + Win10/11 DX11 完美启动修复**
   - 直接加载 `LG_Dat\LG_Dat.dll`（无需魔改 `binkw32.dll`）。
   - 修复 Win10/11 下 `d3d11.dll` 拆分为 `D3D11CreateDevice` 与 `D3D11CreateDeviceAndSwapChain` 导致 `LG_Dat.dll` Hook 失效（无字/乱码）的根因：由 `FutureSoldierFix.asi` 拦截 `D3D11CreateDevice` 并安全桥接至已被 `LG_Dat.dll` Detours 劫持的 `D3D11CreateDeviceAndSwapChain`，经实机验证 `ID3D11Device` / `ID3D11DeviceContext` 关键渲染槽位均已成功注入。
2. **全 DLC (`DLC1-3`) 与全隐藏/锁定内容解锁**
   - 通过 `FutureSoldierFix.asi` 实现主程序 `HasDlc` 校验跳过、挂载 DLC 自动授权，以及面向 `AICLASS_PC_F.dll` 的全内容解锁补丁（`forceunlocks everything`、Gunsmith 武器/配件/涂装全解锁、64-bit 位掩码奖励解锁、游击战全地图与 50 波次解锁、`DLC1/2/3` 过滤器绕过、模式与等级限制解锁、Uplay Passport 绕过、等级上限 `80`）。
3. **Cross-Com Enhanced 离线/局域网/Steam SDR 联机 + 简体中文 `F5` UI + 过场一键跳过同步**
   - 保持对 [JDevWebb/cross-com-enhanced](https://github.com/JDevWebb/cross-com-enhanced) 社区服务器协议与客户端 DLL（`ubiorbitapi_r2_loader.dll` / `uplay_r1_loader.dll`）的完全兼容，同时支持 Steam AppID 480 SDR 中继（`grfsfix_steam_bridge.exe`）、**零配置离线局域网联机 (LAN UDP `21089` 自动发现 + 自动注册互加好友)** 与公网社区服一键切换。
   - **过场动画一键跳过与联机同步**：按 `Space` / `Esc` / `Enter` 或手柄 `A` / `B` / `Start` 直接跳过 Bink 过场与简报；多人合作时默认由房主跳过并广播同步（UDP `21091` / Steam SDR）让全部客房同步跳过。
   - **官方 Uplay v1.8 数字签名标准主程序**：所有补丁发行包均内置 `Ubisoft Entertainment SA` 原版数字签名 `Future Soldier DX11.exe` / `DX9.exe`（零系统安全警告弹窗，通过 `FutureSoldierFix.asi` 内存补丁兼容离线与全 DLC），`F5` 控制台明确区分 **Steam SDR 中继 / 离线局域网 (LAN) / 公网社区服** 三种互斥模式。

---

## 仓库目录结构

- `src/futuresoldierfix/`：`FutureSoldierFix.asi` (x86) 与 `grfsfix_steam_bridge.exe` (x64) 单一源码与编译目录
- `patches/cross-com-enhanced.patch`：基于上游 `cross-com-enhanced` commit `14620a6` (`Version 0.1.9-dev`) 的统一完整补丁（含 `steam_sdr.rs`、`lan.rs`、`cjk_ranges.rs`、`gyro_ipc.rs`、`hudhook` 等全部改动）
- `configs/`：`crosscom.toml`、`FutureSoldierFix.ini`、`steam_appid.txt` 默认配置模板
- `scripts/`：`package_patch.ps1`、`package_vanilla_backup.ps1`、`prepare_ui_assets.py`、`convert_oasis_zhcn.py`、`build_hd_zhcn_fonts.py`
- `AGENTS.md`：面向 AI 的结构化工程交接与编译打包规范

---

## 快速打包发布包

```powershell
# 打包标准核心补丁 + 英特卫官方绿色汉化文件 -> dist\GRFS-PC-Fix-ZHCN-Core（含官方 Uplay 数字签名主程序）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1 -IncludeInterwise -OutDir dist\GRFS-PC-Fix-ZHCN-Core

# 打包标准完整补丁 + 英特卫汉化 + DLC1..3 资源包 -> dist\GRFS-PC-Fix-ZHCN-WithDLC（含官方 Uplay 数字签名主程序）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1 -IncludeInterwise -IncludeDlc -OutDir dist\GRFS-PC-Fix-ZHCN-WithDLC
```

> 本仓库仅追踪源码、补丁与配置脚本；`.gitignore` 已隔离所有编译产物、第三方二进制、DLC 与汉化资产大文件。详细工程规格见 [AGENTS.md](AGENTS.md)。
