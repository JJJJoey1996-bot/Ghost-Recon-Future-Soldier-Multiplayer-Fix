```yaml
schema: grfs-pc-patch-agents/v2
project: "Tom Clancy's Ghost Recon: Future Soldier (PC v1.8)"
target_baseline:
  distribution: "Ubisoft-signed Uplay v1.8 EXEs (sole baseline)"
  exes:
    dx11: { name: "Future Soldier DX11.exe", bytes: 12456864, sha256_16: "15FE599468770CD3", pe_chars: "0x0103", laa: false }
    dx9:  { name: "Future Soldier DX9.exe",  bytes: 17473440, sha256_16: "5E5A65D2BD9DEE82", pe_chars: "0x0103", laa: false }
paths:
  game_root: "D:\\Tom Clancy's Ghost Recon Future Soldier"
  repo_root: "D:\\Tom Clancy's Ghost Recon Future Soldier\\GRFS_PC_Patch"
  cpp_root: "D:\\Tom Clancy's Ghost Recon Future Soldier\\GRFS_PC_Patch\\src\\futuresoldierfix"
  rust_root: "D:\\Tom Clancy's Ghost Recon Future Soldier\\cross-com-enhanced"
  mac_game_root: "/Volumes/TiPlus7100s/Tom Clancy's Ghost Recon Future Soldier"
  mac_devenv: "<game_root>/_MacDev (toolchains, Wine, build outputs; see section 8)"
  readonly_deps:
    steamworks_sdk: "D:\\GRFS-Recomp-Win\\thirdparty\\steamworks_sdk"
    interwise_src: "D:\\幽灵行动未来战士重编译项目\\英特卫汉化绿色包(含DLC)\\英特卫汉化绿色包"
toolchains:
  cpp: "CMake + VS2022 BuildTools (MSVC x86 for .asi, MSVC x64 for steam_bridge.exe)"
  rust: "nightly-2025-10-15 (i686-pc-windows-msvc for client DLLs, x86_64-pc-windows-msvc for crosscom-server)"
  shell: "Windows PowerShell 5.1"
hard_guardrails:
  - "NEVER modify D:\\GRFS-Recomp-Win\\ or D:\\幽灵行动未来战士重编译项目\\ (read-only)."
  - "NEVER force-commit binaries/assets (*.exe, *.dll, *.asi, *.big, *.d02, *.d03, *.inf, *.sav, *.zip, external/, build_*)."
  - "NEVER use `&&` in PowerShell 5.1; use `;`. Always double-quote paths containing `Tom Clancy's`."
  - "NEVER use PowerShell `>` redirection to write `cross-com-enhanced.patch` (writes UTF-16LE BOM); use `git diff --output=...`."
```

# GRFS PC Patch — AI Engineering Specification

## 1. Directory Ownership & Mutability

| Path | Role | Mutability / Sync |
| :--- | :--- | :--- |
| `GRFS_PC_Patch\` | Canonical Git repo (source-of-truth for C++, configs, scripts, unified Rust patch, docs) | Tracked in Git (`repo_root`) |
| `GRFS_PC_Patch\src\futuresoldierfix\` | Single-directory C++ tree (`FutureSoldierFix.asi` x86 + `grfsfix_steam_bridge.exe` x64) | Build directly here (`build_x86/`, `build_x64/`, `external/` gitignored) |
| `cross-com-enhanced\` | Active Rust workspace (`HEAD` `14620a6` + 30 dirty/added files) | Export unified diff via `git diff --output=...\patches\cross-com-enhanced.patch` |
| `D:\Tom Clancy's Ghost Recon Future Soldier\` | Live game install & runtime deployment root | Deploy built payloads here; exclude runtime DB/logs/certs from releases |
| `backup_english_oasis\` | Clean stock EN `Language\Oasis_English.inf` + `DLC\dlc2\Language\Oasis_English.inf` | Read-only input for `convert_oasis_zhcn.py` & `package_vanilla_backup.ps1` |
| `GRFS_PC_Patch\dist\` | Staged portable packages (`GRFS-PC-Fix-ZHCN-Core`, `GRFS-PC-Fix-ZHCN-WithDLC`, `GRFS-PC-Vanilla-Backup`, vanilla backups) | Gitignored output |
| `GRFS_PC_Patch\re\` (mirrored as top-level `re/` in the GitHub repo) | Reverse-engineering knowledge base for the v1.8 EXEs and `AICLASS_PC_F.dll`: `README.md` (full inventory, lookup recipes, open leads, patching workflow), `grfsre.py` (query/sig tool), `addresses.tsv` (191 entries across 16 areas), `notes/` (`prudp.md`, `online_waits.md`, `patch_waits.md`) | Tracked; `re/out/` (disassembly, strings, imports, RTTI dumps, ~370 MB) gitignored, remade by `grfsre.py build --exe all` |

## 2. Runtime Injection Architecture

```text
Future Soldier DX11.exe / Future Soldier DX9.exe (x86, Ubisoft-signed 0x0103)
  ├── winmm.dll (x86 Ultimate ASI Loader, 1333 exports)
  │     └── plugins\FutureSoldierFix.asi (x86 C++23, SafetyHook + Zydis)
  │           ├── dllmain.cpp: Borderless, PauseOnFocusLoss, UncapFPS, UW Res/HUD, ADS Vignette
  │           ├── system_fixes.cpp: Early CPU affinity (DllMain), Win10/11 DX11 Interwise bridge -> LG_Dat\LG_Dat.dll
  │           ├── unlocks.cpp: EXE HasDlc NOP, mounted DLC auth, AICLASS_PC_F.dll 34 RVAs + pEngine hooks
  │           ├── gyro_aim.cpp: Gyro4All native Yeti camera injection + SC2026 Triton HID/XInput bridge (IPC)
  │           └── cutscene_skip.cpp: Instant Bink/briefing skip + HostSync broadcast (UDP 21091 / SDR)
  └── ubiorbitapi_r2_loader.dll + uplay_r1_loader.dll (x86 Rust, Cross-Com Enhanced + patches)
        ├── Orbit/Quazal layer, GRFSFIX_Saves redirection, quick_match_min_players=2..12
        ├── F5 Overlay (hudhook DX11/DX9, SourceHanSansCN-Heavy.ttf + cjk_ranges.rs, 7 tabs, 5 sidebar BMPs)
        ├── lan.rs (UDP 21089 LAN discovery/auto-host) + net.rs (DNS redirect/block) + peers.rs + host_address.rs
        └── steam_sdr.rs (WSAIoctl/connect/bind 1MB UDP buf/GetAdaptersAddresses/Info detours)
              ├── JobObject (Kill-On-Close): GRFSFIX_Server\crosscom-server.exe (x64, HTTP 21080, Auth 21030, Secure 21031, Relay 21032-21039)
              └── JobObject (Kill-On-Close): grfsfix_steam_bridge.exe (x64, Steamworks v1.65 steam_api64.dll, AppID 480)
```

## 3. Deployed Runtime Artifacts (`game_root`)

| Path | Arch / Type | Bytes | SHA-256 Prefix | Notes |
| :--- | :--- | ---: | :--- | :--- |
| `Future Soldier DX11.exe` | x86 PE EXE | 12,456,864 | `15FE599468770CD3` | Official Uplay v1.8 signed (`0x0103`) |
| `Future Soldier DX9.exe` | x86 PE EXE | 17,473,440 | `5E5A65D2BD9DEE82` | Official Uplay v1.8 signed (`0x0103`) |
| `winmm.dll` | x86 PE DLL | 8,874,248 | `05F1990645CC9485` | Ultimate ASI Loader |
| `plugins\FutureSoldierFix.asi` | x86 PE DLL | 1,169,920 | `F3A93C272EA12F12` | Built from `GRFS_PC_Patch\src\futuresoldierfix` |
| `plugins\FutureSoldierFix.ini` | INI | 4,183 | `0C60441E3531FB2D` | Canonical template: `GRFS_PC_Patch\configs\FutureSoldierFix.ini` |
| `ubiorbitapi_r2_loader.dll` | x86 PE DLL | 4,894,720 | `7AD35488FC379DE1` | `crosscom-orbit` i686 |
| `uplay_r1_loader.dll` | x86 PE DLL | 81,408 | `9EB5A39A8955A260` | `crosscom-uplay` i686 |
| `crosscom.toml` | TOML | 2,244 | `94E0BF12C0FE98C1` | Canonical template: `GRFS_PC_Patch\configs\crosscom.toml` |
| `grfsfix_steam_bridge.exe` | x64 PE EXE | 253,952 | `C1885A9A1E3D96E2` | Built from `src/steam_bridge/steam_bridge.cpp` |
| `steam_api64.dll` | x64 PE DLL | 319,128 | `E6D9BAFB9A41E42F` | Steamworks SDK v1.65 redist |
| `steam_appid.txt` | Text | 3 | `DDFE0E8D462AF661` | `480` (`configs\steam_appid.txt`) |
| `GRFSFIX_Server\crosscom-server.exe` | x64 PE EXE | 6,425,088 | `2B9F92B208401822` | `crosscom-server` x86_64 |
| `GRFSFIX_Assets\fonts\SourceHanSansCN-Heavy.ttf` | TTF | 7,407,192 | — | Subsetted static Heavy UI font |
| `GRFSFIX_Assets\banners\sidebar_{0..4}.bmp` | 32bpp BGRA BMP | 806,454 ea | — | 280x720 portrait sidebar artwork |
| `LG_Dat\LG_Dat.dll` | x86 PE DLL | 334,848 | `F67F63C0B6955E8D` | Interwise Fire UI font hook |
| `LG_Dat\LG_Dat.d02` | Uncomp. 32bpp TGA | 153,216,018 | `363F02BAE8F5B94F` | 7600x5040 2K regular atlas |
| `LG_Dat\LG_Dat.d03` | Uncomp. 32bpp TGA | 185,391,378 | `168710A12EFDBF11` | 8360x5544 2K anti-glare SDF atlas |
| `Language\Oasis_English.inf` | UTF-8 Oasis | 482,588 | `C47CF239826BC280` | Simplified Chinese + `WAVE` preserved |
| `DLC\dlc2\Language\Oasis_English.inf` | UTF-8 Oasis | 28,172 | `0A9FBEC76BD246E0` | Simplified Chinese + `WAVE` preserved |
| `DLC\dlc1..3\` | Yeti `.big`/`.ini`/`.sndbig` | ~2.18 GB | — | Official DLC1-3 (`dlc1`/`dlc3` `.inf` EN) |

**Runtime-generated (exclude from packaged releases):** `GRFSFIX_Server\crosscom-server.toml`, `crosscom.db`, `https-certificate.der`, `https-key.der`, `news.toml`, `server.log`, `logs\`, `FutureSoldierFix*.log`, `crosscom.log`, `GRFSFIX_Saves\`.

## 4. Source Module Index

### 4.1 C++ (`GRFS_PC_Patch\src\futuresoldierfix\`)
- `CMakeLists.txt` — C++23 static `/MT`, links `zycore` + `zydis` + `safetyhook` + `user32 hid setupapi ws2_32 iphlpapi` -> `FutureSoldierFix.asi`. (`external/` untracked; contains `inipp`, `safetyhook`, `spdlog`, `zydis`).
- `src/dllmain.cpp` — Config loader, early affinity trigger, borderless (`SW_SHOW` -> `SW_SHOWMAXIMIZED`), FPS/60Hz uncap, UW resolution/HUD mid-hooks, ADS vignette, initializes `SystemFixes`, `Unlocks`, `GyroAim`, `CutsceneSkip`. `OnlineWaits()`: `[Online]` network time-outs (sign-in silence/keep-alive, resends, login, OnlineConfig, QoS) + RMC call deadline hook (12th pass; addresses in `re/addresses.tsv`). `ResendPacing()`, `HighResolutionTimer()`, `LoopbackConnect()`, `TrackingWaits()`: 13th pass, each its own `[Online]` key. `IncompleteDlcGuard()`: the game skips a `DLC\` folder without a usable archive instead of crashing (no switch).
- `src/system_fixes.{hpp,cpp}` — Synchronous `DllMain` `SetProcessAffinityMask` (`MaxCpuCores`, physical cores step +2) + Win10/11 DX11 Interwise bridge (`D3D11CreateDevice` -> `D3D11CreateDeviceAndSwapChain`).
- `src/unlocks.{hpp,cpp}` — EXE `HasDlc` + mounted DLC auth + `AICLASS_PC_F.dll` reload watcher (`LoadLibrary*` hooks + polling thread) applying 34 RVAs, plus 4 for the campaign Gunsmith (13th pass: `UnlockAllCampaignGear`, `ShowHiddenCampaignWeapons`, `UnlockAllCampaignCamo`), + `pEngine` vtable hooks.
- `src/gyro_aim.{hpp,cpp}` — Gyro4All camera-space gyro injection + SC2026 Triton HID/XInput bridge + shared-memory/IPC live tuning with overlay.
- `src/cutscene_skip.{hpp,cpp}` — Instant Bink/briefing skip + co-op HostSync UDP `21091` / SDR broadcast.
- `src/steam_bridge/steam_bridge.cpp` — x64 out-of-process Steamworks v1.65 Spacewar (`480`) SDR bridge (`GFS1` UDP opcodes `0x09..0x0F`, `GFSD`/`GFSC`/`GFSR` channels, `GFSH` link beats that restart a one-way Steam link, `grfs_app=grfs_pc_fix_v2` + `proto=grfs-pc-sdr-2` filter).

### 4.2 Rust (`cross-com-enhanced\` -> unified `GRFS_PC_Patch\patches\cross-com-enhanced.patch`, 30 files)
- `client/common/src/config.rs` — `language` (`"zh-CN"`), `save_dir`, `auto_local_server`, `steam_relay`, `steam_lobby_mode`, `is_zh()`, `save_config`/`remove_toml_keys`.
- `client/orbit/src/{lib.rs, net.rs, orbit.rs, peers.rs, host_address.rs}` — Transport/hook wiring, `GRFSFIX_Saves` resolution, `onlineconfigservice.ubi.com` routing, `10.78.x.y` VIP injection.
- `client/orbit/src/steam_sdr.rs` — SDR transport, Kill-On-Close JobObject supervisor (`crosscom-server.exe` + `grfsfix_steam_bridge.exe`), Smart OnlineConfig HTTP router, `connect`/`bind` (1 MB UDP buf)/`WSAIoctl`/`GetAdapters*` detours, `GFS1` `0x09..0x0E`, `last_prewarmed_host` `GFSC`.
- `client/orbit/src/lan.rs` — Zero-config LAN UDP `21089` discovery/broadcast + host/join mode wiring.
- `client/orbit/src/overlay/{mod.rs, ui.rs, input.rs, cjk_ranges.rs, gyro_ipc.rs}` — Loads `GRFSFIX_Assets\fonts\SourceHanSansCN-Heavy.ttf` (with `msyh.ttc` fallback) + `CJK_GLYPH_RANGES` (`4,511` codepoints), 7-tab F5 tactical UI (`Lobby`, `Server`, `Account`, `Fix`, `Gyro`, `News`, `Help`), `GRFSFIX_Assets\banners\sidebar_{0..4}.bmp`, Triton scancode suppression, Gyro4All live IPC.
- `server/crosscom-server/src/{accounts.rs, config.rs, friends.rs, game_session.rs, main.rs, nat.rs, secure.rs, sessions.rs, ticket.rs}` — SQLite 5s `busy_timeout`, `add-friend` CLI (`force_befriend`), mutual-friend private session `join_with` + `nat.rs` probe + `secure.rs::register_ex` `now_friends` push.
- `vendor/hudhook/{PATCHES.md, src/hooks/dx11.rs, src/util.rs, src/renderer/{input.rs, backend/dx11.rs, backend/dx9.rs}}` — DX11 fallback dummy-device `check()`, empty-frame skip, full `StateBackup` (RTV/GS/HS/DS/viewport/scissor; the compute shader is left bound), no-panic paths (`WM_CHAR` surrogates, stale texture ids, shader compile errors), `GetDeviceRemovedReason` logging, and selective TTF `ConfigData` `igMemFree` (preserving `CustomRects` / `PackIdMouseCursors` for `io.mouse_draw_cursor = true`) + `clear_tex_data()`.

### 4.3 Configs & Scripts (`GRFS_PC_Patch\`)
- `configs/{FutureSoldierFix.ini, crosscom.toml, steam_appid.txt}` — Canonical release config templates (`crosscom.toml` defaults `username = "Ghost"`). `configs/en/` holds the English package's two (English comments, `language = "en"`, `EnableInterwise = false`); every other setting must match `configs/`, which `package_full.sh --english` checks. A new setting goes in both.
- The overlay's language: `crate::zh()` (orbit `lib.rs`) starts as `language` and the console's top-left EN / 中文 switch changes it at once (saved to `crosscom.toml`). Display only: nothing on the wire depends on it, so Chinese and English packages play together. New user-facing text needs both languages (`if zh { … } else { … }`, `crate::zh()` outside the overlay).
- `scripts/package_patch.ps1` — Stages Core / `-IncludeInterwise` / `-IncludeDlc` drop-ins using `dist\uplay原版v1.8文件备份\` EXEs; excludes runtime files.
- `scripts/package_vanilla_backup.ps1` — Stages `dist\GRFS-PC-Vanilla-Backup` restore pack.
- `scripts/prepare_ui_assets.py` — Generates `GRFSFIX_Assets\{fonts/SourceHanSansCN-Heavy.ttf, banners/sidebar_{0..4}.bmp}` from `img.jpg` and `*.avif`.
- `scripts/{convert_oasis_zhcn.py, build_hd_zhcn_fonts.py}` — TW->CN Oasis converter (`WAVE` preserved) and 2K `LG_Dat.d02`/`.d03` TGA builder.

## 5. Technical Invariants

1. **DX11 Interwise Bridge**: `system_fixes.cpp` loads `LG_Dat\LG_Dat.dll` then forwards `D3D11CreateDevice` -> `D3D11CreateDeviceAndSwapChain` under `thread_local bool inForward`, verifying `E9` jmp hooks on `ID3D11Device[5,7]` and `ID3D11DeviceContext[8,14,15,46,47,48]`.
2. **Font Atlas & Mouse Cursor (`imgui-draw.cpp:2238`)**: `hudhook` `dx11.rs` / `dx9.rs` MUST NOT call `fonts.clear_input_data()` (it clears `CustomRects` and sets `PackIdMouseCursors = -1`, triggering `IM_ASSERT(PackIdMouseCursors != -1)` when `io.mouse_draw_cursor = true`). Free owned `ConfigData[i].FontData` via `imgui::sys::igMemFree` + null pointer, then call `fonts.clear_tex_data()`.
3. **CJK Ranges**: Any new Simplified Chinese string in `overlay/ui.rs` must have all codepoints covered by `cjk_ranges.rs` (`HEADING_GLYPH_RANGES` / `CJK_GLYPH_RANGES`).
4. **34 `AICLASS_PC_F.dll` RVAs (`unlocks.cpp`)**: Do NOT patch `0x9815F` (`late_signin`), `quick_match`, or `squad_minimum` in `FutureSoldierFix.asi`; Cross-Com owns those.

## 6. Build, Sync & Package Playbook (PowerShell 5.1)

```powershell
$Game = "D:\Tom Clancy's Ghost Recon Future Soldier"
$Repo = "$Game\GRFS_PC_Patch"
$Fsf  = "$Repo\src\futuresoldierfix"

# 1. Build & deploy FutureSoldierFix.asi (x86)
cmake -S $Fsf -B "$Fsf\build_x86" -G "Visual Studio 17 2022" -A Win32
cmake --build "$Fsf\build_x86" --config Release
Copy-Item "$Fsf\build_x86\Release\FutureSoldierFix.asi" "$Game\plugins\FutureSoldierFix.asi" -Force

# 2. Build & deploy grfsfix_steam_bridge.exe (x64)
$Sdk = "D:\GRFS-Recomp-Win\thirdparty\steamworks_sdk"
$VsInstall = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
$VsDev = Join-Path $VsInstall "VC\Auxiliary\Build\vcvars64.bat"
New-Item -ItemType Directory -Path "$Fsf\build_x64" -Force | Out-Null
cmd /c "call `"$VsDev`" && cl /nologo /O2 /EHsc /std:c++20 /MT /I `"$Sdk\public`" `"$Fsf\src\steam_bridge\steam_bridge.cpp`" /Fe:`"$Game\grfsfix_steam_bridge.exe`" /Fo:`"$Fsf\build_x64\steam_bridge.obj`" /link `"$Sdk\redistributable_bin\win64\steam_api64.lib`" ws2_32.lib winmm.lib advapi32.lib"

# 3. Test, build & deploy Cross-Com Client DLLs (i686) & Server EXE (x64)
Set-Location "$Game\cross-com-enhanced"
cargo test --lib --target i686-pc-windows-msvc -p crosscom-orbit overlay::ui::tests
cargo build --release --target i686-pc-windows-msvc -p crosscom-orbit -p crosscom-uplay
Copy-Item "target\i686-pc-windows-msvc\release\ubiorbitapi_r2_loader.dll" "$Game\ubiorbitapi_r2_loader.dll" -Force
Copy-Item "target\i686-pc-windows-msvc\release\uplay_r1_loader.dll" "$Game\uplay_r1_loader.dll" -Force
cargo build --release --target x86_64-pc-windows-msvc -p crosscom-server
Copy-Item "target\x86_64-pc-windows-msvc\release\crosscom-server.exe" "$Game\GRFSFIX_Server\crosscom-server.exe" -Force

# 4. Export unified Rust diff (track any new files with `git add -N` first)
git -C "$Game\cross-com-enhanced" diff --output="$Repo\patches\cross-com-enhanced.patch"

# 5. Package portable drop-in releases
Set-Location $Repo
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1 -IncludeInterwise -OutDir "$Repo\dist\GRFS-PC-Fix-ZHCN-Core"
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1 -IncludeInterwise -IncludeDlc -OutDir "$Repo\dist\GRFS-PC-Fix-ZHCN-WithDLC"
```

## 7. Verification Checklist & Known Pitfalls

| Check | Command / Target | Pass Criteria |
| :--- | :--- | :--- |
| PE Integrity | `Future Soldier DX11.exe` / `DX9.exe` | `Characteristics == 0x0103` as shipped; LAA (`0x0123`) is allowed since 2026-12-04 (the user lifted the old no-LAA rule) |
| ImGui Overlay Test | `cargo test --lib --target i686-pc-windows-msvc -p crosscom-orbit overlay::ui::tests` | All 5 tests pass (`mouse_draw_cursor=true`, `PackIdMouseCursors != -1`) |
| Steam Bridge Self-Test | `& "$Game\grfsfix_steam_bridge.exe" --selftest` | Exit `0`; `SelfTest OK: Valve SDR Relay Network CURRENT` |
| DX11 Live Smoke Test | Launch `Future Soldier DX11.exe` ~16s (`UseShellExecute=$false`) | `FutureSoldierFix.log`: 34/34 RVA `ok=true`, 8 `LG_Dat` `E9` hooks; `crosscom.log`: `Overlay drawing at WxH` |
| Repo Cleanliness | `git -C "$Repo" status -s` | No binaries, `external/`, `build_*`, or `dist/` tracked |

**Pitfalls:**
- `crosscom-orbit` test `overlay::tests::says_why_a_search_found_nothing` fails on default `zh-CN` config (expects English string); run `overlay::ui::tests` for UI regression.
- `crosscom-server` test `here::tests::each_client_reaches_the_server_its_own_way` fails if Clash TUN is active.
- Always keep `configs\FutureSoldierFix.ini` as the sole INI template; do not re-create `src\futuresoldierfix\FutureSoldierFix.ini`.

## 8. macOS Development (Apple Silicon) — cross-build + Wine test bed

Development moved to a Mac (Dec 2026). Everything Mac-specific lives in `<game>/_MacDev` (≈4 GB, delete it to remove all of it) and is driven by `scripts/mac/`:

| Script | Does |
| :--- | :--- |
| `scripts/mac/setup_macdev.sh [rust llvm msvc steamworks wine dxvk]` | One-time setup into `_MacDev`: Rust `nightly-2025-10-15` (own `RUSTUP_HOME`/`CARGO_HOME`), LLVM 23 (`clang-cl`, `lld-link`, `llvm-lib`, `llvm-rc`, `llvm-dlltool`), MSVC CRT + Windows SDK via `xwin` (accepts Microsoft's VS license), Steamworks headers (from the `steamworks-sys` crate), Wine Staging 11.21 (Gcenx, WoW64) + prefix, DXVK-macOS for the DX11 exe. |
| `source scripts/mac/env.sh` | Sets the toolchain env (`CC_/CXX_/AR_/CFLAGS_<triple>`, `CARGO_TARGET_<TRIPLE>_LINKER=lld-link`, `-Lnative` xwin paths, `CARGO_TARGET_DIR=_MacDev/target`, Wine `WINEPREFIX`, Wine as cargo test runner). All flags go through the space-free symlink `$TMPDIR/grfs_macdev` because the game path has spaces. |
| `scripts/mac/build_all.sh [--deploy] [--drop] [rust] [asi] [bridge]` | Builds `ubiorbitapi_r2_loader.dll` + `uplay_r1_loader.dll` (i686), `crosscom-server.exe` (x86_64), `FutureSoldierFix.asi` (CMake + `scripts/mac/clang-cl-x86.cmake`), `grfsfix_steam_bridge.exe` (x64; import lib generated from the shipped `steam_api64.dll`). Runs `scripts/check-exports.py`. `--deploy` copies into the game folder and keeps a one-time copy of the previous binaries in `_MacDev/backup_deployed/`. `--drop` stages all five + config templates in `dist/GRFS-PC-Fix-TestDrop/` (+ zip): the green overwrite patch for the Windows test PC, made after every fix. |
| `scripts/mac/package_full.sh [--interwise \| --english] [--dlc] [--no-zip]` | The full green package for a Uplay v1.8 install, as `package_patch.ps1` stages it: the signed v1.8 exes from `dist/uplay原版v1.8文件备份/`, `winmm.dll`, the five built binaries, `steam_api64.dll`, `GRFSFIX_Assets\`, the `configs/` templates. `--interwise` adds `LG_Dat\` and the Chinese `Oasis_English.inf` files (from `<game>/backup_zhcn_oasis/` when present, since this Mac plays the stock English text; it refuses the stock English file). `--english` (not with `--interwise`) takes `configs/en/`, adds the stock English `Language\Oasis_English.inf` from `backup_english_oasis\` and writes an English `README.txt` instead. `--dlc` adds `DLC\dlc1..3`. Output: `dist/中文联机补丁-{无DLC,带DLC}/`, `dist/GRFS-Online-Patch-EN-{NoDLC,WithDLC}/` or `dist/GRFS-PC-Fix-{Core,WithDLC}/` (APFS clones) + zip. Its `使用说明.txt` text is a copy of `package_patch.ps1`'s: change both; `README.txt` follows it (the ps1 makes no English package). |
| `scripts/mac/run_game.sh [dx9\|dx11\|--stop]` | Starts the game's launcher `Future Soldier.exe` under the portable Wine. DX9 (default; the Mac test path, Wine's own D3D9): Wine reports Windows XP to the launcher alone (`HKCU\Software\Wine\AppDefaults\Future Soldier.exe` `Version=winxp`), so it starts `Future Soldier DX9.exe -no_dx11`; wined3d's CSMT is off for it (`HKCU\Software\Wine\Direct3D` `csmt=0`, see the notes). DX11: DXVK-macOS, fails on an M-series Mac (`D3D11CoreCreateDevice: Failed to create D3D11 device`). A game still running in the prefix is ended first (`wineserver -k`, then `-w`). Wine log: `_MacDev/logs/wine-game.log`. |

Notes:
- Windows stays the primary platform: fixes are made and judged for Windows (the testers run the DX11 exe). Since 2026-12-03 the Mac is the cross-build machine only: no Wine testing, Mac-only problems are ignored. The Wine notes below are kept for when that changes.
- Launcher DX choice (`Future Soldier.exe`, Yeti `Launcher.pdb`): started directly, either game exe hands over to the launcher; the launcher picks DX11 whenever `GetVersionExW` says Windows 7+ (or Vista SP2+) unless the game's settings say dx9, and passes `-no_dx11` to the DX9 exe when it thinks DX11 is unsupported. Under Wine (reported as Windows 10) the DX9 exe therefore relaunched as DX11, hence the per-app XP version for the launcher only.
- DXMT does not work with the Gcenx Wine build (its `winemac.so` lacks the `macdrv_functions` export DXMT needs); wined3d alone tops out at D3D11 feature level 10_1 on macOS, hence DXVK for the DX11 exe.
- Mac builds use clang-cl/lld-link instead of MSVC: export sets of the client DLLs are identical to the MSVC builds (31 + 7 exports). Keep `src/resources/version.rc` UTF-8 with `#pragma code_page(65001)` (llvm-rc cannot read UTF-16 `.rc`).
- Asset generators stay Windows-only: `convert_oasis_zhcn.py` calls Win32 `LCMapStringW`, `build_hd_zhcn_fonts.py` needs `C:\Windows\Fonts\msyh.ttc`. Their outputs are already deployed; rerun them on Windows if the source text/fonts change. `package_patch.ps1` / `package_vanilla_backup.ps1` are Windows PowerShell; on the Mac, `build_all.sh --drop` stages a binaries-only test drop.
- `cross-com-enhanced` working tree uses LF (the index always did; the Windows checkout had CRLF via `core.autocrlf=true`). Export the patch exactly as in section 6 step 4.
- A sandboxed agent shell blocks: writing files named `.gitmodules` (cargo unpacking some crates), macOS TLS trust evaluation (rustup/xwin: `OSStatus -26276`; rustup works with `RUSTUP_USE_CURL=1`), `/tmp/.wine-<uid>` (wineserver), and `.git/*.lock`. Run those steps unsandboxed.
- LAN test between this Mac and a Windows PC: give each a different `username` in `crosscom.toml`; the Mac hosts (its `crosscom.toml` has `steam_relay = false`, `server = "127.0.0.1:21080"`, `auto_local_server = true`; its F5 overlay may not come up, see below), the Windows PC joins via F5 LAN scan (or `server = "<Mac LAN IP>:21080"`). SDR mode on the Mac would need the Windows Steam client inside the Wine prefix. Radmin VPN has no macOS client; Hamachi has one and takes the same code path.
- Mac DX9 under Wine (Dec 2026): about half the starts hung before the menu. A native `memmove` (Rosetta) faults in Wine's OpenGL calls now and then (`nested exception on signal stack`); with CSMT on, the dead thread held `wined3d_cs` (`RtlpWaitForCriticalSection ... wined3d_cs`). `run_game.sh` turns CSMT off (2 of 2 starts signed in). With Interwise on, 0 of 2 starts signed in (each stopped after `LG_Dat.dll` loaded), so the Mac's own `plugins/FutureSoldierFix.ini` has `EnableInterwise = false`, and its `Language\` and `DLC\dlc2\Language\` `Oasis_English.inf` are the stock English ones (without LG_Dat the game can't draw Chinese). The Chinese ones are in `<game>/backup_zhcn_oasis/`: copy them back before this folder serves as a Windows install. The overlay logs `Overlay: hooking Dx9` but may not finish. `allocate_virtual_memory out of memory ... size 82001000` shows in every start, signed in or not. A start that once looked fine had no ASI at all (the INI name came out as `.ini` and the ASI unloaded itself): read `FutureSoldierFix.log` before trusting a Mac result.
- A source restored with `cp -p` keeps its old mtime, so the build skips it (a temporary bisect switch stayed in a deployed ASI that way): `touch` restored sources.


## 9. Current state — fix history in `docs/HISTORY.md`

- Work since `161f491` (this repo) and `14620a6` (`cross-com-enhanced`, exported as `patches/cross-com-enhanced.patch`) is uncommitted, cross-built on the Mac, and tested only by the Windows testers' SDR runs. Commit only when the user asks.
- Steam SDR design (five passes, see `docs/HISTORY.md`):
  - Per PC: the game's Winsock calls (hooked in `peers.rs`, routed by `steam_sdr::route_tx`) ↔ UDP IPC (`GFS1` opcodes) ↔ `grfsfix_steam_bridge.exe` ↔ `ISteamNetworkingMessages` (channel 0 unreliable data `GFSD`, channel 1 reliable control) ↔ the other PCs' bridges. Each PC's virtual IP `10.78.x.y` is derived from its SteamID (`SteamIdToVip`).
  - The lobby host runs the embedded `crosscom-server.exe`. Joiners' server traffic (to `127.0.0.1:2103x` or the host's VIP) reaches it through the host bridge's per-(peer, source port) UDP proxies, so the server sees every player at `127.0.0.1`.
  - Game-to-game traffic goes VIP↔VIP only. `steam_sdr::echo_answer` rewrites the server's address echo to this PC's VIP and port. On a joiner, loopback peer-to-peer sends to anything but 2103x are dropped (`Route::Drop`), and proxy frames (seq top bit `0x8000`) from other ports are dropped too.
  - Small frames (≤256 bytes) are sent twice and deduplicated per sender (orbit `dedup_rings`, bridge `SeenRecently`).
- Open: the fifth pass (kick right after accepting an invite) and the join lag wait for a Windows two-PC test; see the end of `docs/HISTORY.md`, which also has "Left for later".
