#!/usr/bin/env bash
# The full green package for a Uplay v1.8 install, made on the Mac: what scripts/package_patch.ps1
# stages on Windows. Its contents are copied over the game folder.
#   always       the Ubisoft-signed v1.8 exes (dist/uplay原版v1.8文件备份), winmm.dll (ASI loader),
#                the five built binaries (the same files as the test drop), steam_api64.dll,
#                GRFSFIX_Assets\, crosscom.toml + steam_appid.txt + plugins\FutureSoldierFix.ini from
#                configs/ (the game folder's are this Mac's own), 使用说明.txt
#   --interwise  LG_Dat\ and the Simplified Chinese Language\ Oasis_English.inf (+ DLC2's with --dlc)
#   --english    the English package instead: configs/en/ (an English console, EnableInterwise =
#                false), the stock English Language\ Oasis_English.inf (so a game that had the Chinese
#                text gets English back), README.txt. Same binaries as the Chinese package, so the two
#                play online together. Not with --interwise.
#   --dlc        DLC\dlc1..3
# Output: GRFS_PC_Patch/dist/中文联机补丁-{无DLC,带DLC}/ with --interwise,
# GRFS-Online-Patch-EN-{NoDLC,WithDLC}/ with --english, else GRFS-PC-Fix-{Core,WithDLC}/,
# and the same zipped (unless --no-zip).
# Build first (build_all.sh): the binaries come from the build outputs.
#
# Usage:  GRFS_PC_Patch/scripts/mac/package_full.sh [--interwise | --english] [--dlc] [--no-zip]
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=env.sh
source "$here/env.sh"

interwise=0
english=0
dlc=0
zip=1
for arg in "$@"; do
    case "$arg" in
        --interwise) interwise=1 ;;
        --english) english=1 ;;
        --dlc) dlc=1 ;;
        --no-zip) zip=0 ;;
        *) echo "usage: $0 [--interwise | --english] [--dlc] [--no-zip]" >&2; exit 2 ;;
    esac
done
if [ "$interwise" = 1 ] && [ "$english" = 1 ]; then
    echo "--interwise (Chinese text) and --english don't go together" >&2
    exit 2
fi

if [ "$interwise" = 1 ]; then
    # The Chinese online patch, under the name it is handed out with (Dec 2026).
    if [ "$dlc" = 1 ]; then name="中文联机补丁-带DLC"; else name="中文联机补丁-无DLC"; fi
elif [ "$english" = 1 ]; then
    if [ "$dlc" = 1 ]; then name="GRFS-Online-Patch-EN-WithDLC"; else name="GRFS-Online-Patch-EN-NoDLC"; fi
else
    name="GRFS-PC-Fix-"
    if [ "$dlc" = 1 ]; then name+="WithDLC"; else name+="Core"; fi
fi

# The settings templates: configs/ (Chinese comments) or configs/en/ (English). The English ones must
# set what the Chinese ones set, apart from the language itself: crosscom.toml's language and the
# ini's EnableInterwise.
configs="$GRFS_REPO/configs"
if [ "$english" = 1 ]; then
    configs="$GRFS_REPO/configs/en"
    for f in crosscom.toml FutureSoldierFix.ini; do
        if ! python3 -I - "$GRFS_REPO/configs/$f" "$configs/$f" <<'PY'
import re, sys
def settings(path):
    out, section = [], ''
    for line in open(path, encoding='utf-8'):
        line = line.strip()
        if not line or line[0] in ';#':
            continue
        if line.startswith('['):
            section = line
            continue
        key, _, value = line.partition('=')
        key = key.strip()
        if key in ('language', 'EnableInterwise'):
            continue
        out.append((section, key, value.strip()))
    return out
zh, en = settings(sys.argv[1]), settings(sys.argv[2])
if zh != en:
    for a, b in zip(zh + [None] * len(en), en + [None] * len(zh)):
        if a != b:
            print(f'  first difference: {a} (Chinese) vs {b} (English)', file=sys.stderr)
            break
    sys.exit(1)
PY
        then
            echo "configs/en/$f doesn't set what configs/$f sets: bring the English template in step" >&2
            exit 1
        fi
    done
fi
out="$GRFS_REPO/dist/$name"
game="$GRFS_GAME"
vanilla="$GRFS_REPO/dist/uplay原版v1.8文件备份"
rel_orbit="$CARGO_TARGET_DIR/i686-pc-windows-msvc/release"
rel_server="$CARGO_TARGET_DIR/x86_64-pc-windows-msvc/release"

# cp -c clones on APFS: the DLC's 2.5 GB take no space until one side changes. (It can't be
# combined with -X; the copies' extended attributes are cleared below.)
put() {  # put <source file> <path in the package>
    [ -f "$1" ] || { echo "missing $1" >&2; exit 1; }
    mkdir -p "$(dirname "$out/$2")"
    cp -c "$1" "$out/$2"
}
put_dir() {  # put_dir <source folder> <parent folder in the package>
    [ -d "$1" ] || { echo "missing $1" >&2; exit 1; }
    mkdir -p "$out/$2"
    cp -cR "$1" "$out/$2"
}

echo "== $name -> $out"
rm -rf "$out" "$out.zip"
mkdir -p "$out"

# The patch's addresses are for these exes.
put "$vanilla/Future Soldier DX11.exe" "Future Soldier DX11.exe"
put "$vanilla/Future Soldier DX9.exe" "Future Soldier DX9.exe"
put "$game/winmm.dll" "winmm.dll"
put "$game/steam_api64.dll" "steam_api64.dll"
put "$rel_orbit/ubiorbitapi_r2_loader.dll" "ubiorbitapi_r2_loader.dll"
put "$rel_orbit/uplay_r1_loader.dll" "uplay_r1_loader.dll"
put "$rel_server/crosscom-server.exe" "GRFSFIX_Server/crosscom-server.exe"
put "$GRFS_BUILD/asi_x86/FutureSoldierFix.asi" "plugins/FutureSoldierFix.asi"
put "$GRFS_BUILD/bridge_x64/grfsfix_steam_bridge.exe" "grfsfix_steam_bridge.exe"
put "$configs/crosscom.toml" "crosscom.toml"
put "$GRFS_REPO/configs/steam_appid.txt" "steam_appid.txt"
put "$configs/FutureSoldierFix.ini" "plugins/FutureSoldierFix.ini"
put_dir "$game/GRFSFIX_Assets" .
if [ "$english" = 1 ]; then
    # The stock English text: a game that had the Chinese package's text gets English back.
    put "$game/backup_english_oasis/Language/Oasis_English.inf" "Language/Oasis_English.inf"
fi

if [ "$dlc" = 1 ]; then
    for d in dlc1 dlc2 dlc3; do put_dir "$game/DLC/$d" DLC; done
    # The game folder's DLC2 text may be Chinese; without Interwise it's the stock English one.
    [ "$interwise" = 1 ] ||
        put "$game/backup_english_oasis/DLC/dlc2/Language/Oasis_English.inf" "DLC/dlc2/Language/Oasis_English.inf"
fi

# After the DLC, whose dlc2 folder brings the game folder's Oasis_English.inf along.
if [ "$interwise" = 1 ]; then
    for f in LG_Dat.dll LG_Dat.d02 LG_Dat.d03; do put "$game/LG_Dat/$f" "LG_Dat/$f"; done
    # DLC2's text only with the DLC. On its own it made a DLC\dlc2 folder holding nothing else on PCs
    # without the DLC, and those players got an error at start until they copied the DLC in (Dec 2026).
    texts="Language/Oasis_English.inf"
    if [ "$dlc" = 1 ]; then texts+=" DLC/dlc2/Language/Oasis_English.inf"; fi
    for f in $texts; do
        # This Mac keeps the Chinese text in backup_zhcn_oasis/ and plays the stock English one.
        src="$game/backup_zhcn_oasis/$f"
        [ -f "$src" ] || src="$game/$f"
        if cmp -s "$src" "$game/backup_english_oasis/$f"; then
            echo "$src is the stock English text, not the Chinese one" >&2
            exit 1
        fi
        put "$src" "$f"
    done
fi
find "$out" -name .DS_Store -delete
# No quarantine/Finder attributes: a copy to an exFAT stick would carry them as ._ files.
xattr -cr "$out" 2>/dev/null || true

# The file hashes both readmes end with, to compare the patch with another PC's.
file_hashes() {
    for f in "Future Soldier DX11.exe" "Future Soldier DX9.exe" winmm.dll ubiorbitapi_r2_loader.dll \
        uplay_r1_loader.dll grfsfix_steam_bridge.exe steam_api64.dll GRFSFIX_Server/crosscom-server.exe \
        plugins/FutureSoldierFix.asi; do
        printf '  %s  %s\n' "$(shasum -a 256 "$out/$f" | cut -c1-16 | tr 'a-f' 'A-F')" "$(printf '%s' "$f" | tr '/' '\\')"
    done
}

if [ "$english" = 1 ]; then
    # README.txt: the English package's own (package_patch.ps1 makes no English package). It follows
    # 使用说明.txt below: keep the two in step. UTF-8 without BOM, CRLF.
    if [ "$dlc" = 1 ]; then
        dlc_line="   - The full DLC1-DLC3 content (Arctic Strike / Raven Strike / Khyber Strike), unlocked once copied in, with DLC2's stock English text."
    else
        dlc_line="   - For players without the DLC (the game runs fine without it). This package has no DLC1-3 archives and makes no DLC folder; the WithDLC package adds them."
    fi
    {
        printf '%s\n' "GRFS PC v1.8 (Uplay-signed exes) online patch, English" \
            "================================================================" \
            "Built: $(date '+%Y-%m-%d %H:%M') (cross-built on a Mac)" \
            "" \
            "0. What's in this package:" \
            "   - The official Ubisoft-signed Future Soldier DX11.exe / DX9.exe (v1.8): they run without a launcher, from Uplay or from Steam, with no \"publisher could not be verified\" warning." \
            "   - Online play (Steam AppID 480 SDR relay + a built-in Cross-Com server), campaign unlocks and system fixes." \
            "   - In English: the game's own English text (Language\\Oasis_English.inf is the stock one) and an English F5 console. Nothing Chinese is installed." \
            "   - Plays online with players on the Chinese package: the program files are the same, only the language differs." \
            "$dlc_line"
        cat <<'EOF'

1. Installing (copy over, nothing to repack):
   Copy everything in this folder over the game folder (where Future Soldier DX11.exe is), replacing files.
   - Upgrading and keeping your saves: they are in GRFSFIX_Saves\<account name>\ in the game folder. This package has no such folder, so copying over leaves them alone.
     If you changed your name, don't copy over your crosscom.toml: your account name is in it. Copied over, it is back to Ghost, the game reads Ghost's save folder, and your saves seem gone
     (if that happened, set your old name again in F5 > ACCOUNT). plugins\FutureSoldierFix.ini holds the patch's settings: keep yours to keep your tweaks; new settings use their recommended values.
   - Coming from the Chinese package: delete the LG_Dat folder in the game folder (or set EnableInterwise = false in plugins\FutureSoldierFix.ini), so the Chinese text engine stops loading.

2. First start (important):
   - Start Future Soldier DX11.exe. (With the patch the 32-bit DX9 exe runs out of memory.)
   - The default account is Ghost (crosscom.toml). So that names don't clash online, press F5 in the main menu, go to ACCOUNT and pick a unique name
     (letters, digits, - _ .), or use Import Steam Name.
   - Keep the Steam client running in the background: the relay uses Steam AppID 480 (Spacewar).
   - The console's language: the EN / 中文 switch at its top left, or language in crosscom.toml ("en" or "zh-CN").

3. Rooms without restarting, and unlocks:
   - F5 > LOBBY: see the GRFS players online, refresh, create a room for a mode, or join someone's room (no restart needed).
   - Unlocked: every campaign mission in mission select, the campaign Gunsmith's weapons, attachments and paints, every Guerrilla map and attachment, and the Uplay Passport check.
     Saves are kept apart in GRFSFIX_Saves\ in the game folder.

4. Native gyro aiming (Gyro4All / Steam Controller 2026):
   - F5 > GYRO: gyro aiming on the game's own camera (no mouse emulation, no flickering keyboard/mouse prompts).
   - Made for the Steam Controller 2026 (Triton): by default touch the right stick or right trackpad to aim with it (aiming with LT turns it on too).
     Player Space, tightening and smoothing change live, and recalibrating takes 0.5 s.
   - Also works with PlayStation DualSense / DualShock 4. Without Steam Input, the SC 2026 gets its own XInput and rumble bridge.

5. No admin rights; borderless window:
   - The game (asInvoker) and every part of the patch (winmm.dll / FutureSoldierFix.asi / Cross-Com / Steam bridge) run without administrator rights.
   - If the first start of a downloaded copy shows "Open File - Security Warning / The publisher could not be verified", that is Windows' Zone.Identifier mark on downloaded files:
     untick "Always ask before opening this file" and run it once, or right-click the exe > Properties > tick "Unblock".
   - Borderless fullscreen uses the desktop's native resolution by default (so the UI and text aren't cut off); change it in plugins\FutureSoldierFix.ini.

6. Cutscene skip (synced with the co-op host) and the official exes:
   - Skip a Bink cutscene or mission briefing with Space / Esc / Enter or the controller's A / B / Start (no hold, no confirmation). Switch it in F5 > PATCH or in plugins\FutureSoldierFix.ini [Cutscene Skip].
   - HostSync = true: in co-op the host's skip goes out over Steam SDR / UDP 21091 and every other player's game skips too
     (the others don't skip on their own by default, which avoids drops and stuck loading screens).
   - If Ubisoft Connect's overlay conflicts with the game, turn off its in-game overlay in Ubisoft Connect's settings.
   - The package keeps a Cross-Com uplay_r1_loader.dll so Ubisoft's uplay_r1.dll doesn't crash once Cross-Com takes over Orbit;
     FutureSoldierFix.asi lifts the -playoffline limit and authorizes the DLC in memory (the official exes' signatures stay intact).

7. Three online modes, one at a time, and LAN:
   - The Steam SDR relay is the default. Switch modes in F5 > SERVER (saved to crosscom.toml; restart the game to apply):
     (1) Steam SDR relay: needs Steam running in the background; Steam friends can join, rooms switch without a restart, and it gets through NATs.
     (2) LAN: no Steam needed. The host clicks Create LAN Server and restarts the game to run the server on that PC; the other players on the same network click
         Scan LAN Servers > Join LAN Server (in SERVER or LOBBY) and restart. Everyone then signs in to the same server and becomes friends automatically.
         Works over Radmin VPN / Hamachi / ZeroTier too: everyone joins the same virtual network, then hosts and scans as usual.
     (3) Public community server: straight to a public self-hosted server (e.g. grfs-test.jdevwebb.net).
   - If a LAN scan finds nothing, check that Windows Firewall allows TCP 21080 and UDP 21030-21039 / 2346 / 21089 / 21091.

File check (first 16 hex digits of SHA-256, to compare the patch version with another PC):
EOF
        file_hashes
    } | perl -pe 's/\n/\r\n/' > "$out/README.txt"
else
# 使用说明.txt: the text package_patch.ps1 writes (keep the two in step), plus the build time and
# the hashes to compare with another PC. UTF-8 without BOM, CRLF.
if [ "$interwise" = 1 ]; then
    if [ "$dlc" = 1 ]; then dlc2_text=" 及 DLC2 简中文本"; else dlc2_text=""; fi
    loc_line="   - 简体中文汉化与 2K 高清抗炫光字体（LG_Dat\\、Language\\${dlc2_text}，已适配 Win10/11 DX11/DX9）"
else
    loc_line="   - 本包不含汉化（保留游戏原版语言，如已有官方繁中/英特卫版可自行叠加）"
fi
if [ "$dlc" = 1 ]; then
    dlc_line="   - 完整 DLC1 ~ DLC3 资源（北极打击 / 渡鸦打击 / 凯伯尔打击，覆盖后全解锁即可使用）"
else
    dlc_line="   - 适用对象：没有 DLC、也不想装 DLC 的玩家（不装 DLC 可直接游玩）。本包不含 DLC1~3 档案，也不会建 DLC 文件夹；已有 DLC、想要 DLC2 中文文本的玩家请用「带DLC」版"
fi
{
    printf '%s\n' "GRFS PC v1.8 (Uplay 原版数字签名标准版) 绿色覆盖补丁使用说明" \
        "================================================================" \
        "补丁编译时间：$(date '+%Y-%m-%d %H:%M')（在 Mac 上交叉编译）" \
        "" \
        "0. 本包内含：" \
        "   - 本包以官方原版数字签名 Future Soldier DX11.exe / DX9.exe (v1.8) 为唯一标准：支持免启动/Uplay/Steam 环境直接运行且彻底消除「无法验证发布者」安全警告弹窗。" \
        "   - 核心联机（Steam AppID 480 SDR 中继 + 内置 Cross-Com 服务）、战役全解锁与系统修复" \
        "$loc_line" \
        "$dlc_line"
    cat <<'EOF'

1. 安装方式（直接覆盖，无需重打包）：
   将本文件夹内的全部文件与子目录直接复制、覆盖到游戏根目录（与 Future Soldier DX11.exe 同级）。
   - 从旧版补丁升级、想保留存档：存档在游戏目录 GRFSFIX_Saves\<账号名>\，补丁包里没有这个文件夹，覆盖不会动到存档。
     改过昵称的玩家请不要覆盖 crosscom.toml（账号名写在里面，覆盖后会变回 Ghost，游戏就去读 Ghost 的存档文件夹，看起来像存档没了；
     若已覆盖，按 F5 ->「账号」改回原来的昵称即可找回）。plugins\FutureSoldierFix.ini 是补丁设置，不覆盖可保留你调过的设置，新增选项按推荐值生效。

2. 首次启动设置（重要）：
   - 本补丁默认账号为 Ghost（crosscom.toml），为避免多人联机重名冲突，
     进入游戏主菜单后请按 F5 打开控制台 -> 进入「账号」页签改为你的唯一英文/数字昵称，或一键导入 Steam 昵称。
   - 需要 Steam 客户端保持在后台运行（使用 AppID 480 Spacewar SDR 加密中继）。

3. 联机热切换与解锁特性：
   - 按 F5 打开「联机大厅」，支持实时查看过滤后的 GRFS 在线人数、刷新、选模式标签创建新房间或直接加入别人房间（均无需重启游戏）。
   - 已内置战役全章节选关解锁、战役枪匠武器/配件/迷彩解锁、全游击战/武器配件解锁，以及 Uplay Passport 绕过；存档隔离保存在游戏目录 GRFSFIX_Saves\。

4. 原生陀螺仪瞄准（Gyro4All / Steam Controller 2026）：
   - 按 F5 -> 进入「陀螺仪」页签，支持原汁原味的 Yeti 摄像机级视角陀螺仪注入（无鼠标模拟、不闪烁键鼠图标）。
   - 专为 Steam Controller 2026 (Triton) 适配：默认触摸右摇杆或右触控板激活（按住 LT 举枪亦强制激活），支持重力 Player Space / 紧致 / 滤波实时零重启调节与 0.5 秒一键校零偏。
   - 亦兼容 PlayStation DualSense / DualShock 4；若未开启 Steam Input，自带 SC2026 XInput + 震动桥接。

5. 绿色免提权启动与无边框分辨率说明：
   - 本游戏（asInvoker）及补丁全部组件（winmm.dll / FutureSoldierFix.asi / Cross-Com / Steam 桥接）均无需管理员权限。
   - 若从网络下载解压后首次运行主程序弹出「打开文件 - 安全警告 / 无法验证发布者」，仅为 Windows 对网络下载文件附加的 Zone.Identifier 标记所致：
     取消勾选「打开此文件前总是询问(W)」运行一次，或右键主程序 -> 属性 -> 勾选「解除锁定」即可永久消除。
   - 无边框全屏默认强制锁定桌面原生分辨率（确保 UI 与文字完整不裁切；如需关闭可在 plugins\FutureSoldierFix.ini 中调整）。

6. 过场动画一键跳过（含合作联机房主同步）& Uplay 原版主程序说明：
   - 过场动画跳过：播放 Bink 过场动画或任务简报时，按 Space / Esc / Enter 或手柄 A / B / Start 即可直接跳过（无需长按或弹出确认窗口）；可在按 F5 ->「补丁设置」或 plugins\FutureSoldierFix.ini [Cutscene Skip] 中开关。
   - 联机防异步同步（HostSync = true）：多人合作战役/游击战中默认由房主按键跳过并自动通过 Steam SDR / UDP 21091 广播同步，房主一跳过所有客房同步跳过（客房默认不单独抢跳，避免联机掉线或卡 Loading）。
   - 若通过 Ubisoft Connect / Steam 启动时遇到叠加层冲突，可在 Ubisoft Connect 设置中关闭「游戏内叠加界面」。
   - 本包保留 Cross-Com 兼容版 uplay_r1_loader.dll，防止 Orbit 被 Cross-Com 接管后官方 uplay_r1.DLL 空指针崩溃；FutureSoldierFix.asi 已在内存中自动绕过 -playoffline 离线限制并授权 DLC（不破坏官方主程序数字签名）。

7. 联机模式三选一互斥与离线局域网 (LAN) 说明：
   - 联机提供三种互斥模式（默认启用 Steam SDR 中继），可在按 F5 ->「服务器」页签三选一切换（写入 crosscom.toml 重启生效）：
     (1) Steam SDR 中继：需要后台运行 Steam，支持好友加入与跨 NAT 房间热切；
     (2) 离线局域网 (LAN)：完全无需 Steam，房主点击「切换并创建局域网服务器」并重启游戏即可在本机开服；其他同网段玩家直接在「服务器」页签或「联机大厅」点击「扫描局域网服务器」->「加入此局域网服务器」并重启，所有玩家即连接到同一局域网服务器并自动免注册互加好友（兼容 Radmin VPN / Hamachi / ZeroTier 等虚拟局域网：所有玩家加入同一虚拟网络后照常创建、扫描即可）；
     (3) 公网社区服务器：直连公网社区自建服（例如 grfs-test.jdevwebb.net）。
   - 局域网模式下若扫描不到服务器，请确认 Windows 防火墙放行 TCP 21080 与 UDP 21030-21039 / 2346 / 21089 / 21091。

文件校验（SHA-256 前 16 位，可与另一台电脑核对补丁版本是否一致）：
EOF
    file_hashes
} | perl -pe 's/\n/\r\n/' > "$out/使用说明.txt"
fi

count=$(find "$out" -type f | wc -l | tr -d ' ')
echo "   $count files, $(du -sh "$out" | cut -f1) (apparent size; APFS clones share their blocks)"

if [ "$zip" = 1 ]; then
    # Python's zipfile: no __MACOSX entries, UTF-8-flagged names; the game's archives are stored
    # as they are (already packed), the rest deflated.
    (cd "$GRFS_REPO/dist" && python3 -I -c 'import pathlib, sys, zipfile
root = pathlib.Path(sys.argv[1])
stored = {".big", ".sndbig", ".bik"}
with zipfile.ZipFile(sys.argv[2], "w", zipfile.ZIP_DEFLATED) as z:
    for p in sorted(root.rglob("*")):
        if p.is_file() and p.name != ".DS_Store":
            kind = zipfile.ZIP_STORED if p.suffix.lower() in stored else zipfile.ZIP_DEFLATED
            z.write(p, p.as_posix(), compress_type=kind)' "$name" "$name.zip")
    echo "   $name.zip: $(du -h "$out.zip" | cut -f1)"
fi
echo "done."
