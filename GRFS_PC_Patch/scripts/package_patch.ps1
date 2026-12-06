param(
    [string]$GameRoot = "D:\Tom Clancy's Ghost Recon Future Soldier",
    [string]$OutDir = "",
    [switch]$IncludeInterwise,
    [switch]$IncludeDlc,
    [string]$UplayVanillaDir = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "dist\GRFS-PC-AllInOne-Patch"
}
if ([string]::IsNullOrWhiteSpace($UplayVanillaDir)) {
    $UplayVanillaDir = Join-Path $RepoRoot "dist\uplay原版v1.8文件备份"
}

if (Test-Path -LiteralPath $OutDir) {
    Remove-Item -LiteralPath $OutDir -Recurse -Force
}
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $OutDir "plugins") -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $OutDir "GRFSFIX_Server") -Force | Out-Null

function Copy-StageFile {
    param([string]$Src, [string]$Dst)
    if (-not (Test-Path -LiteralPath $Src)) {
        throw "Required payload missing: $Src"
    }
    $parent = Split-Path -Parent $Dst
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    Copy-Item -LiteralPath $Src -Destination $Dst -Force
}

Write-Host "[1/3] Staging core ASI + Cross-Com + Steam SDR binaries..." -ForegroundColor Cyan
Copy-StageFile (Join-Path $GameRoot "winmm.dll")                 (Join-Path $OutDir "winmm.dll")
Copy-StageFile (Join-Path $GameRoot "ubiorbitapi_r2_loader.dll") (Join-Path $OutDir "ubiorbitapi_r2_loader.dll")
Copy-StageFile (Join-Path $GameRoot "uplay_r1_loader.dll")       (Join-Path $OutDir "uplay_r1_loader.dll")
Copy-StageFile (Join-Path $GameRoot "grfsfix_steam_bridge.exe")  (Join-Path $OutDir "grfsfix_steam_bridge.exe")
Copy-StageFile (Join-Path $GameRoot "steam_api64.dll")           (Join-Path $OutDir "steam_api64.dll")
Copy-StageFile (Join-Path $GameRoot "GRFSFIX_Server\crosscom-server.exe") (Join-Path $OutDir "GRFSFIX_Server\crosscom-server.exe")
Copy-StageFile (Join-Path $GameRoot "plugins\FutureSoldierFix.asi") (Join-Path $OutDir "plugins\FutureSoldierFix.asi")

$uiAssetsSrc = Join-Path $GameRoot "GRFSFIX_Assets"
if (-not (Test-Path -LiteralPath $uiAssetsSrc)) {
    throw "Required UI assets missing: $uiAssetsSrc (run scripts\prepare_ui_assets.py first)"
}
Copy-Item -LiteralPath $uiAssetsSrc -Destination (Join-Path $OutDir "GRFSFIX_Assets") -Recurse -Force

# Stage repo-managed configs (override with latest configs/)
Copy-StageFile (Join-Path $RepoRoot "configs\crosscom.toml")        (Join-Path $OutDir "crosscom.toml")
Copy-StageFile (Join-Path $RepoRoot "configs\steam_appid.txt")      (Join-Path $OutDir "steam_appid.txt")
Copy-StageFile (Join-Path $RepoRoot "configs\FutureSoldierFix.ini") (Join-Path $OutDir "plugins\FutureSoldierFix.ini")

Write-Host "[1b] Staging official Ubisoft-signed Uplay v1.8 executables (sole standard baseline)..." -ForegroundColor Cyan
foreach ($exeName in @("Future Soldier DX11.exe", "Future Soldier DX9.exe")) {
    $srcExe = Join-Path $UplayVanillaDir $exeName
    $dstExe = Join-Path $OutDir $exeName
    Copy-StageFile $srcExe $dstExe
    Unblock-File -LiteralPath $dstExe -ErrorAction SilentlyContinue
}

if ($IncludeInterwise) {
    Write-Host "[2/3] Staging Interwise Official Green Localization Pack (-IncludeInterwise)..." -ForegroundColor Cyan
    Copy-StageFile (Join-Path $GameRoot "LG_Dat\LG_Dat.dll")               (Join-Path $OutDir "LG_Dat\LG_Dat.dll")
    Copy-StageFile (Join-Path $GameRoot "LG_Dat\LG_Dat.d02")               (Join-Path $OutDir "LG_Dat\LG_Dat.d02")
    Copy-StageFile (Join-Path $GameRoot "LG_Dat\LG_Dat.d03")               (Join-Path $OutDir "LG_Dat\LG_Dat.d03")
    Copy-StageFile (Join-Path $GameRoot "Language\Oasis_English.inf")      (Join-Path $OutDir "Language\Oasis_English.inf")
    # DLC2's text only with the DLC: on its own it made a DLC\dlc2 folder with nothing else in it on PCs
    # without the DLC, and the game showed an error at start until the DLC was copied in (Dec 2026).
    if ($IncludeDlc) {
        Copy-StageFile (Join-Path $GameRoot "DLC\dlc2\Language\Oasis_English.inf") (Join-Path $OutDir "DLC\dlc2\Language\Oasis_English.inf")
    }
} else {
    Write-Host "[2/3] Skipping Interwise LG_Dat/Oasis assets (pass -IncludeInterwise to include)." -ForegroundColor DarkGray
}

if ($IncludeDlc) {
    Write-Host "[3/3] Staging DLC1..DLC3 archives (-IncludeDlc)..." -ForegroundColor Cyan
    foreach ($dlc in @("dlc1", "dlc2", "dlc3")) {
        $srcDlc = Join-Path $GameRoot "DLC\$dlc"
        if (-not (Test-Path -LiteralPath $srcDlc)) {
            throw "DLC directory missing: $srcDlc"
        }
        $dstDlc = Join-Path $OutDir "DLC\$dlc"
        # Copy the folder's contents, not the folder: with -IncludeInterwise, DLC\dlc2 already exists
        # (its Language\Oasis_English.inf was staged above), and Copy-Item of a folder onto an existing
        # folder nests it (DLC\dlc2\dlc2\dlc2.big), which the game never loads.
        New-Item -ItemType Directory -Path $dstDlc -Force | Out-Null
        Get-ChildItem -LiteralPath $srcDlc -Force | Copy-Item -Destination $dstDlc -Recurse -Force
    }
    if (-not $IncludeInterwise) {
        $cleanDlc2Oasis = Join-Path $GameRoot "backup_english_oasis\DLC\dlc2\Language\Oasis_English.inf"
        if (Test-Path -LiteralPath $cleanDlc2Oasis) {
            Copy-StageFile $cleanDlc2Oasis (Join-Path $OutDir "DLC\dlc2\Language\Oasis_English.inf")
            Write-Host "      Restored stock English DLC\\dlc2\\Language\\Oasis_English.inf (no Interwise)" -ForegroundColor DarkCyan
        }
    }
} else {
    Write-Host "[3/3] Skipping DLC archives (pass -IncludeDlc to include)." -ForegroundColor DarkGray
}

$editionTitle = "GRFS PC v1.8 (Uplay 原版数字签名标准版) 绿色覆盖补丁使用说明"
$editionLine  = "   - 本包以官方原版数字签名 Future Soldier DX11.exe / DX9.exe (v1.8) 为唯一标准：支持免启动/Uplay/Steam 环境直接运行且彻底消除「无法验证发布者」安全警告弹窗。"
$locLine = if ($IncludeInterwise) {
    "   - 简体中文汉化与 2K 高清抗炫光字体（LG_Dat\、Language\ 及 DLC2 简中文本，已适配 Win10/11 DX11/DX9）"
} else {
    "   - 本包不含汉化（保留游戏原版语言，如已有官方繁中/英特卫版可自行叠加）"
}
$dlcLine = if ($IncludeDlc) {
    "   - 完整 DLC1 ~ DLC3 资源（北极打击 / 渡鸦打击 / 凯伯尔打击，覆盖后全解锁即可使用）"
} else {
    "   - 适用对象：游戏本机已有 DLC（未装汉化）的玩家；本包仅含核心补丁与汉化，不包含 DLC1~3 档案"
}
$extraUplayNote = @(
    "",
    "6. 过场动画一键跳过（含合作联机房主同步）& Uplay 原版主程序说明：",
    "   - 过场动画跳过：播放 Bink 过场动画或任务简报时，按 Space / Esc / Enter 或手柄 A / B / Start 即可直接跳过（无需长按或弹出确认窗口）；可在按 F5 ->「补丁设置」或 plugins\FutureSoldierFix.ini [Cutscene Skip] 中开关。",
    "   - 联机防异步同步（HostSync = true）：多人合作战役/游击战中默认由房主按键跳过并自动通过 Steam SDR / UDP 21091 广播同步，房主一跳过所有客房同步跳过（客房默认不单独抢跳，避免联机掉线或卡 Loading）。",
    "   - 若通过 Ubisoft Connect / Steam 启动时遇到叠加层冲突，可在 Ubisoft Connect 设置中关闭「游戏内叠加界面」。",
    "   - 本包保留 Cross-Com 兼容版 uplay_r1_loader.dll，防止 Orbit 被 Cross-Com 接管后官方 uplay_r1.DLL 空指针崩溃；FutureSoldierFix.asi 已在内存中自动绕过 -playoffline 离线限制并授权 DLC（不破坏官方主程序数字签名）。",
    "",
    "7. 联机模式三选一互斥与离线局域网 (LAN) 说明：",
    "   - 联机提供三种互斥模式（默认启用 Steam SDR 中继），可在按 F5 ->「服务器」页签三选一切换（写入 crosscom.toml 重启生效）：",
    "     (1) Steam SDR 中继：需要后台运行 Steam，支持好友加入与跨 NAT 房间热切；",
    "     (2) 离线局域网 (LAN)：完全无需 Steam，房主点击「切换并创建局域网服务器」并重启游戏即可在本机开服；其他同网段玩家直接在「服务器」页签或「联机大厅」点击「扫描局域网服务器」->「加入此局域网服务器」并重启，所有玩家即连接到同一局域网服务器并自动免注册互加好友（兼容 Radmin VPN / Hamachi / ZeroTier 等虚拟局域网：所有玩家加入同一虚拟网络后照常创建、扫描即可）；",
    "     (3) 公网社区服务器：直连公网社区自建服（例如 grfs-test.jdevwebb.net）。",
    "   - 局域网模式下若扫描不到服务器，请确认 Windows 防火墙放行 TCP 21080 与 UDP 21030-21039 / 2346 / 21089 / 21091。"
)

$readmeLines = @(
    $editionTitle,
    "================================================================",
    "",
    "0. 本包内含：",
    $editionLine,
    "   - 核心联机（Steam AppID 480 SDR 中继 + 内置 Cross-Com 服务）、战役全解锁与系统修复",
    $locLine,
    $dlcLine,
    "",
    "1. 安装方式（直接覆盖，无需重打包）：",
    "   将本文件夹内的全部文件与子目录直接复制、覆盖到游戏根目录（与 Future Soldier DX11.exe 同级）。",
    "",
    "2. 首次启动设置（重要）：",
    "   - 本补丁默认账号为 Ghost（crosscom.toml），为避免多人联机重名冲突，",
    "     进入游戏主菜单后请按 F5 打开控制台 -> 进入「账号」页签改为你的唯一英文/数字昵称，或一键导入 Steam 昵称。",
    "   - 需要 Steam 客户端保持在后台运行（使用 AppID 480 Spacewar SDR 加密中继）。",
    "",
    "3. 联机热切换与解锁特性：",
    "   - 按 F5 打开「联机大厅」，支持实时查看过滤后的 GRFS 在线人数、刷新、选模式标签创建新房间或直接加入别人房间（均无需重启游戏）。",
    "   - 已内置战役全章节选关解锁、全游击战/武器配件解锁，以及 Uplay Passport 绕过；存档隔离保存在游戏目录 GRFSFIX_Saves\。",
    "",
    "4. 原生陀螺仪瞄准（Gyro4All / Steam Controller 2026）：",
    "   - 按 F5 -> 进入「陀螺仪」页签，支持原汁原味的 Yeti 摄像机级视角陀螺仪注入（无鼠标模拟、不闪烁键鼠图标）。",
    "   - 专为 Steam Controller 2026 (Triton) 适配：默认触摸右摇杆或右触控板激活（按住 LT 举枪亦强制激活），支持重力 Player Space / 紧致 / 滤波实时零重启调节与 0.5 秒一键校零偏。",
    "   - 亦兼容 PlayStation DualSense / DualShock 4；若未开启 Steam Input，自带 SC2026 XInput + 震动桥接。",
    "",
    "5. 绿色免提权启动与无边框分辨率说明：",
    "   - 本游戏（asInvoker）及补丁全部组件（winmm.dll / FutureSoldierFix.asi / Cross-Com / Steam 桥接）均无需管理员权限。",
    "   - 若从网络下载解压后首次运行主程序弹出「打开文件 - 安全警告 / 无法验证发布者」，仅为 Windows 对网络下载文件附加的 Zone.Identifier 标记所致：",
    "     取消勾选「打开此文件前总是询问(W)」运行一次，或右键主程序 -> 属性 -> 勾选「解除锁定」即可永久消除。",
    "   - 无边框全屏默认强制锁定桌面原生分辨率（确保 UI 与文字完整不裁切；如需关闭可在 plugins\FutureSoldierFix.ini 中调整）。"
) + $extraUplayNote
[System.IO.File]::WriteAllLines((Join-Path $OutDir "使用说明.txt"), $readmeLines, [System.Text.UTF8Encoding]::new($false))

Write-Host ""
Write-Host "Packaged successfully to: $OutDir" -ForegroundColor Green
$allFiles = Get-ChildItem -LiteralPath $OutDir -Recurse -File
$totalBytes = ($allFiles | Measure-Object -Property Length -Sum).Sum
Write-Host ("Total files: {0}, Total size: {1:N2} MB ({2} bytes)" -f $allFiles.Count, ($totalBytes / 1MB), $totalBytes) -ForegroundColor Green
