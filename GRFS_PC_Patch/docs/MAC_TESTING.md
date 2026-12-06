# 在 Mac 上开发、编译，以及 Mac + Windows 联机测试

适用于 Apple Silicon Mac。开发环境全部放在游戏目录下的 `_MacDev/`（约 4 GB），想彻底删掉时直接删除这个文件夹即可，不影响游戏和补丁。

## 1. 一次性准备（已在这台 Mac 上做完）

```bash
GRFS_PC_Patch/scripts/mac/setup_macdev.sh
```

它会把以下内容装进 `_MacDev/`：Rust nightly-2025-10-15、LLVM 23（clang-cl / lld-link）、MSVC 运行库 + Windows SDK（通过 xwin 下载，会代为接受微软 VS 许可）、Steamworks 头文件、Wine Staging 11.21（含游戏所需的 32 位支持）及其 C 盘（`_MacDev/wineprefix`）、DXVK（DX11 版用）。已存在的步骤会自动跳过。

## 2. 在 Mac 上编译全部 Windows 文件

```bash
GRFS_PC_Patch/scripts/mac/build_all.sh --deploy --drop
```

- 编译 `ubiorbitapi_r2_loader.dll`、`uplay_r1_loader.dll`、`GRFSFIX_Server\crosscom-server.exe`、`plugins\FutureSoldierFix.asi`、`grfsfix_steam_bridge.exe`。
- `--deploy`：复制进本机游戏目录（第一次会把原来的 Windows 版备份到 `_MacDev/backup_deployed/`）。
- `--drop`：生成给 Windows 用的绿色覆盖补丁 `GRFS_PC_Patch/dist/GRFS-PC-Fix-TestDrop/`（同时打包成 `GRFS-PC-Fix-TestDrop.zip`）。把其中 `GameFolder` 文件夹里的全部内容复制到 Windows 游戏根目录并选择“替换”即可；只会替换 5 个程序文件，不动配置和存档。每次修完问题都会重新生成它，Windows 和 Mac 用的就是同一版本。
- 只编某一部分：`build_all.sh rust`、`build_all.sh asi`、`build_all.sh bridge`。
- 完整绿色安装包（给只装了 Uplay 原版游戏、还没打过补丁的电脑）：`GRFS_PC_Patch/scripts/mac/package_full.sh --interwise --dlc`。它会生成 `GRFS_PC_Patch/dist/GRFS-PC-Fix-ZHCN-WithDLC/` 和同名 zip，里面有 Uplay v1.8 签名版主程序、全部补丁文件、简体中文汉化和 DLC1~3。程序文件和测试覆盖补丁是同一版。不加 `--dlc` 则生成不带 DLC 的 `GRFS-PC-Fix-ZHCN-Core`。

## 3. 在 Mac 上运行游戏（Wine）

```bash
GRFS_PC_Patch/scripts/mac/run_game.sh          # DX9 版（Mac 测试就用这个）
GRFS_PC_Patch/scripts/mac/run_game.sh dx11     # DX11 版（走 DXVK；M 系列 Mac 上建不出 D3D11 设备，用不了）
GRFS_PC_Patch/scripts/mac/run_game.sh --stop   # 强制结束游戏和 Wine
```

- 脚本和 Windows 一样启动游戏自带的启动器 `Future Soldier.exe`。启动器只要发现系统是 Windows 7 及以上就会改用 DX11 版，所以 DX9 模式会让 Wine 只对启动器谎报 Windows XP，它就会打开 `Future Soldier DX9.exe`（游戏本身仍然认为是 Windows 10）。
- 项目以 Windows 版为主：Windows 电脑用 DX11 启动，Mac 只用 DX9 做联机测试的另一台机器。Wine 下特有、又不影响测试的小问题先不处理。
- 终端打印出 `pid` 后脚本就结束了，游戏窗口要再等十几秒才出现。每次启动前，脚本会先结束上一次还没退出的游戏。
- 以前大约一半的启动看不到画面：Apple Silicon 上 Wine 的 OpenGL 偶尔触发一次 Rosetta 内存拷贝异常；wined3d 的多线程命令流（CSMT）开着时，出事的线程一直占着锁，游戏就卡在菜单之前。脚本现在会关掉 CSMT。
- Mac 端关掉了英特卫汉化，因为在 Wine 下开着它游戏进不了菜单。Mac 的 `plugins/FutureSoldierFix.ini` 里设成了 `EnableInterwise = false`，游戏文字也换回了英文原版（没有汉化字体时中文显示不出来）。中文文件备份在游戏根目录的 `backup_zhcn_oasis/`。Windows 端和补丁都不受影响。要恢复中文（比如把这个游戏目录拿回 Windows 用），在游戏根目录执行下面两条，再把 `EnableInterwise` 改回 `true`：
  ```bash
  cp backup_zhcn_oasis/Language/Oasis_English.inf Language/
  ```
  ```bash
  cp backup_zhcn_oasis/DLC/dlc2/Language/Oasis_English.inf DLC/dlc2/Language/
  ```
- 补丁面板（F5）在 Wine 下可能打不开（已知问题，不影响测试），所以联机测试让 Mac 当房主，Mac 端不需要用 F5。

- Mac 键盘上 F5（打开补丁面板）通常要按 `fn + F5`。
- 第一次启动时如果 macOS 问「是否允许 wine 接受传入网络连接」，选「允许」，否则局域网联机收不到包。
- Mac 上没有 Windows 版 Steam，所以 Mac 端请用 **局域网 (LAN) 模式**，不要用 Steam SDR 模式。

## 4. Mac + Windows 局域网联机测试

1. 两台机器的用户名必须不同：Mac 直接改游戏目录下 `crosscom.toml` 的 `username`；Windows 可以按 F5 →「账号」改名。
2. Mac 当房主：Mac 的 `crosscom.toml` 已经是房主设置（`steam_relay = false`、`server = "127.0.0.1:21080"`、`auto_local_server = true`），用 `run_game.sh` 启动即可。（换成 Windows 当房主时：F5 →「服务器」→ 切换为局域网服务器，重启游戏。）
3. Windows 加入：F5 →「联机大厅」或「服务器」→「扫描局域网」→ 加入 Mac，重启游戏。也可以手动把 Windows 的 `crosscom.toml` 的 `server` 改为 Mac 的内网 IP（Mac 的「系统设置 → 网络」里能看到），例如 `"192.168.1.2:21080"`。
4. 防火墙：Mac 当房主时，macOS 如果询问是否允许 wine 接受传入网络连接，选「允许」。Windows 当房主时要放行 TCP 21080，UDP 21030-21039 / 2346 / 21089 / 21091。
5. 进游戏后在「我的好友」里能看到对方（局域网模式会自动互加好友），然后邀请进入战役合作 / 游击战，或者开自定义对抗。
6. 出问题时把两边的 `crosscom.log`、`FutureSoldierFix.log`、`GRFSFIX_Server\server.log` 发给 AI 分析；Mac 端 Wine 自身的输出在 `_MacDev/logs/wine-game.log`。右摇杆转得还是太快时，用摇杆转动视角十几秒，再把 Windows 的 `FutureSoldierFix.log` 里以 `[Gyro] Right stick, last 10 s` 开头的几行一起发来。

## 5. Radmin VPN / Hamachi 虚拟局域网

- 做法和真实局域网一样：所有玩家先加入同一个虚拟网络；房主切换为局域网服务器并重启游戏；其他人「扫描局域网」→ 加入。扫不到时，把 `server` 手动设为房主的虚拟网 IP 加 `:21080`（Radmin 的地址是 `26.x.x.x`，Hamachi 的是 `25.x.x.x`）。
- Radmin VPN 只有 Windows 版，测 Radmin 需要两台 Windows 电脑。这台 Mac 可以用 Hamachi（有 macOS 版）和 Windows 测，两者走同一套逻辑。
- 同一局里不要混用真实局域网和虚拟网的玩家：两边看到的都是对方自己的地址，中间没有转发。
- 这一部分还没在真实的 Radmin / Hamachi 网络上测过。
