param(
    [string]$GameRoot = "D:\Tom Clancy's Ghost Recon Future Soldier",
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "dist\GRFS-PC-Vanilla-Backup"
}

if (Test-Path -LiteralPath $OutDir) {
    Remove-Item -LiteralPath $OutDir -Recurse -Force
}
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null

$mappings = @(
    @{
        Rel  = "ubiorbitapi_r2_loader.dll"
        Src  = Join-Path $RepoRoot "dist\uplay原版v1.8文件备份\ubiorbitapi_r2_loader.dll"
        Desc = "Ubisoft 原版 Orbit R2 加载器 (官方数字签名)"
    },
    @{
        Rel  = "uplay_r1_loader.dll"
        Src  = Join-Path $RepoRoot "dist\uplay原版v1.8文件备份\uplay_r1_loader.dll"
        Desc = "Ubisoft 原版 Uplay R1 加载器 (官方数字签名)"
    },
    @{
        Rel  = "Language\Oasis_English.inf"
        Src  = Join-Path $GameRoot "backup_english_oasis\Language\Oasis_English.inf"
        Desc = "原版英文主文本包"
    },
    @{
        # In its own folder: copied in on a PC without the DLC, it makes DLC\dlc2 hold only this file,
        # and the game crashes at start (an incomplete DLC folder; Dec 2026).
        Rel  = "仅限已装DLC的玩家复制\DLC\dlc2\Language\Oasis_English.inf"
        Src  = Join-Path $GameRoot "backup_english_oasis\DLC\dlc2\Language\Oasis_English.inf"
        Desc = "原版 DLC2 (渡鸦打击) 英文文本包：只有装了 DLC 的玩家才把此文件夹里的 DLC 文件夹复制到游戏根目录，没有 DLC 的玩家复制后游戏会启动即崩溃"
    }
)

$manifestLines = @()
Write-Host "[1/2] Staging vanilla game files overwritten by the green patch..." -ForegroundColor Cyan
foreach ($item in $mappings) {
    if (-not (Test-Path -LiteralPath $item.Src)) {
        throw "Required vanilla backup source missing: $($item.Src)"
    }
    $dst = Join-Path $OutDir $item.Rel
    $parent = Split-Path -Parent $dst
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    Copy-Item -LiteralPath $item.Src -Destination $dst -Force
    Unblock-File -LiteralPath $dst -ErrorAction SilentlyContinue

    $srcHash = (Get-FileHash -LiteralPath $item.Src -Algorithm SHA256).Hash
    $dstHash = (Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash
    if ($srcHash -ne $dstHash) {
        throw "Hash mismatch after copy for $($item.Rel): $srcHash != $dstHash"
    }
    $size = (Get-Item -LiteralPath $dst).Length
    Write-Host ("   OK: {0} ({1} bytes, SHA256={2})" -f $item.Rel, $size, $dstHash.Substring(0, 16)) -ForegroundColor Green
    $manifestLines += ("   - {0}`r`n     说明: {1}`r`n     大小: {2} 字节 | SHA-256: {3}" -f $item.Rel, $item.Desc, $size, $dstHash)
}

Write-Host "[2/2] Writing restore guide (还原说明.txt)..." -ForegroundColor Cyan
$readmeLines = @(
    "GRFS PC v1.8 原版覆盖文件备份与还原说明",
    "========================================",
    "",
    "本备份包包含所有会被「GRFS 绿色汉化联机补丁包」(Core / WithDLC) 覆盖替换的",
    "原版游戏文件，目录结构与游戏根目录（Future Soldier DX11.exe 同级）完全一致。",
    "",
    "1. 被补丁包覆盖的原版文件清单（共 4 个）：",
    $manifestLines,
    "",
    "   说明：WithDLC 大容量补丁包中的 DLC\dlc1\、DLC\dlc2\、DLC\dlc3\ 主体档案",
    "   本身即原版未修改的官方 DLC 资源文件；其中唯一被汉化覆盖的文件是上面已备份的",
    "   DLC\dlc2\Language\Oasis_English.inf。",
    "",
    "2. 补丁包纯新增的文件与目录（原版游戏根目录原本没有，完全卸载补丁时可删除）：",
    "   - winmm.dll",
    "   - plugins\（含 FutureSoldierFix.asi / FutureSoldierFix.ini / 日志）",
    "   - LG_Dat\（含 LG_Dat.dll / LG_Dat.d02 / LG_Dat.d03）",
    "   - GRFSFIX_Server\（含 crosscom-server.exe 及其运行时生成的数据库/证书/日志）",
    "   - GRFSFIX_Assets\（F5 面板字体与侧栏图片）",
    "   - GRFSFIX_Saves\（补丁独立存档目录，删除前请先备份存档）",
    "   - crosscom.toml",
    "   - grfsfix_steam_bridge.exe",
    "   - steam_api64.dll",
    "   - steam_appid.txt",
    "   - 使用说明.txt",
    "",
    "3. 如何还原到纯净原版：",
    "   (1) 将本文件夹内的 4 个原版文件（保持子目录结构）直接复制、覆盖回游戏根目录。",
    "   (2) 若希望彻底移除补丁插件与汉化/联机模块，删除第 2 节列出的纯新增文件与目录。",
    "",
    "4. 存档安全提示：",
    "   - 补丁联机与全解锁运行时使用独立隔离的存档目录 GRFSFIX_Saves\，不会覆盖或损坏游戏原版存档。"
)
[System.IO.File]::WriteAllLines((Join-Path $OutDir "还原说明.txt"), $readmeLines, [System.Text.UTF8Encoding]::new($false))

Write-Host ""
Write-Host "Vanilla backup packaged successfully to: $OutDir" -ForegroundColor Green
$allFiles = Get-ChildItem -LiteralPath $OutDir -Recurse -File
$totalBytes = ($allFiles | Measure-Object -Property Length -Sum).Sum
Write-Host ("Total files: {0}, Total size: {1:N2} MB ({2} bytes)" -f $allFiles.Count, ($totalBytes / 1MB), $totalBytes) -ForegroundColor Green
