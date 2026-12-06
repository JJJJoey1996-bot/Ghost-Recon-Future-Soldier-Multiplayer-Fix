```yaml
schema: grfs-pc-patch-handoff/v1
project: Tom Clancy's Ghost Recon: Future Soldier (PC v1.8 SKIDROW / Uplay Offline)
repo_root: "D:\\Tom Clancy's Ghost Recon Future Soldier\\GRFS_PC_Patch"
repo_head_base: "fd4318f"
game_root: "D:\\Tom Clancy's Ghost Recon Future Soldier"
target_binary:
  primary: "Future Soldier DX11.exe"
  size_bytes: 12456864
  sha256_prefix: "84800f77cba54477"
  arch: "x86 (32-bit PE)"
  pe_characteristics: "0x0103"
  large_address_aware: false
upstream_bases:
  futuresoldierfix: "Lyall/FutureSoldierFix fork (extended with system_fixes + unlocks + steam_bridge)"
  cross_com_enhanced: "14620a63e139af3a05ccd6d21ac8c37f05de2b55 (Version 0.1.9-dev)"
  interwise_loc: "LG_Dat.dll (Detours DX9/DX11 Fire UI / Oasis font hook, v1.8 compatible)"
  steamworks_sdk: "v1.65 (AppID 480 Spacewar)"
hard_guardrails:
  - "NEVER modify D:\\GRFS-Recomp-Win\\ or D:\\幽灵行动未来战士重编译项目\\ (strictly read-only)"
  - "NEVER apply 4GB LargeAddressAware (LAA) patch to Future Soldier DX11.exe (must remain 0x0103)"
  - "NEVER force-commit binaries, archives, saves, or copyrighted assets (*.exe, *.dll, *.asi, *.big, *.d02, *.d03, *.inf, *.sav, *.zip)"
  - "PowerShell 5.1 shell: NEVER use `&&`; use `;` or `cmd /c \"...\"`, and quote/escape the apostrophe in `Tom Clancy's`"
```

# GRFS PC v1.8 All-in-One Patch — AI Engineering Handoff Specification

Canonical technical index for any AI agent taking over maintenance, debugging, rebuilding, or incremental patch packaging without modifying base game `Yeti.big*` archives or executables.

---

## 1. Workspace & Directory Ownership

| Directory / File | Role & Ownership | Sync / Mutability Rule |
| :--- | :--- | :--- |
| `D:\Tom Clancy's Ghost Recon Future Soldier\` | Live game installation & runtime deployment root | Deploy built payloads here for live testing; exclude runtime DB/logs from patch releases |
| `GRFS_PC_Patch\` | **Canonical Git source-of-truth** for patch code, diffs, configs, scripts, docs | Commit all source/script/patch changes here |
| `futuresoldierfix\` | Active CMake/MSVC C++23 build tree (`FutureSoldierFix.asi` x86 + `grfsfix_steam_bridge.exe` x64) | Must stay 1:1 synced with `GRFS_PC_Patch\src\futuresoldierfix\` |
| `cross-com-enhanced\` | Active Rust (`nightly-2025-10-15`) workspace at base `14620a6` + 13 dirty files (11M + 2A) | Export full diff via `git diff` into `GRFS_PC_Patch\patches\cross-com-enhanced.patch`; copy `steam_sdr.rs` & `cjk_ranges.rs` into `patches\` |
| `GRFSFIX_Server\` | Runtime working dir for embedded `crosscom-server.exe` (x64) | `crosscom-server.exe` compiled from `cross-com-enhanced` (`--target x86_64-pc-windows-msvc`) |
| `backup_english_oasis\` | Clean stock English `Language\Oasis_English.inf` + `DLC\dlc1..3\Language\Oasis_English.inf` | Read-only reference input for `convert_oasis_zhcn.py` |
| `backup_before_skidrow_v1.8\` | Pre-v1.8 backup snapshot | Read-only reference |
| `grfsfix_src\` | Superseded early prototype | Do not use or deploy |
| `D:\GRFS-Recomp-Win\thirdparty\steamworks_sdk\` | External Steamworks SDK v1.65 headers, `steam_api64.lib`, `steam_api64.dll` | **Read-only dependency** |
| `D:\幽灵行动未来战士重编译项目\英特卫汉化绿色包(含DLC)\英特卫汉化绿色包\` | Clean stock Interwise Traditional Chinese (`LG_Dat.dll`, `.d02`, `.d03`, `Oasis_English.inf`) | **Read-only source** for `convert_oasis_zhcn.py` and `build_hd_zhcn_fonts.py` |

---

## 2. Runtime Injection Architecture

Overlay drop-in model: stock `Future Soldier DX11.exe` (`x86`, untouched PE `0x0103`), `Future Soldier.exe`, and `Yeti.big*` remain intact on disk. Loading is purely DLL-proxy / IAT-driven:

```text
Future Soldier DX11.exe / Future Soldier.exe (x86)
  │
  ├──► winmm.dll (x86 Ultimate ASI Loader, 1333 exports)
  │      └──► plugins\FutureSoldierFix.asi (x86 C++23, SafetyHook + Zydis)
  │             ├── [DllMain] ApplyEarlyCpuAffinityFromIni() -> 4 physical cores (Yeti livelock fix)
  │             ├── Borderless, PauseOnFocusLoss=false, UncapFPS (60Hz unlock), UW Res/HUD, ADS Vignette
  │             ├── Interwise Bridge: LoadLibraryW(LG_Dat\LG_Dat.dll) + D3D11CreateDevice -> D3D11CreateDeviceAndSwapChain
  │             └── Unlocks: EXE HasDlc NOP + Mounted DLC slot auth + AICLASS_PC_F.dll 34 RVAs + pEngine hooks
  │
  └──► ubiorbitapi_r2_loader.dll + uplay_r1_loader.dll (x86 Rust, Cross-Com Enhanced + custom patches)
         ├── Orbit / Quazal protocol layer, GRFSFIX_Saves redirection, quick_match_min_players=2..12
         ├── ImGui DX9/DX11 F5 Overlay (`msyh.ttc`, cjk_ranges.rs 4511 codepoints, tactical sidebar 7 tabs)
         ├── DNS / host redirection (`getaddrinfo` / `gethostbyname` / `host_address` VIP prepend)
         └── steam_sdr.rs (WSAIoctl / connect / bind / 1MB UDP buf / GetAdaptersAddresses / GetAdaptersInfo detours)
               ├──► JobObject (Kill-On-Close): GRFSFIX_Server\crosscom-server.exe (x64, HTTP 21080, Auth 21030, Secure 21031, Relay 21032-21039)
               └──► JobObject (Kill-On-Close): grfsfix_steam_bridge.exe (x64, Steamworks v1.65 steam_api64.dll, AppID 480)
```

---

## 3. Complete File Inventory

### 3.1 Deployed Runtime Artifacts (`D:\Tom Clancy's Ghost Recon Future Soldier\`)

| Deployed Path | Arch / Format | Size (Bytes) | SHA-256 Prefix / Notes | Tier |
| :--- | :--- | ---: | :--- | :--- |
| `winmm.dll` | x86 PE DLL | 8,874,248 | `05f1990645cc9485` (Ultimate ASI Loader) | Core |
| `plugins\FutureSoldierFix.asi` | x86 PE DLL | 1,077,248 | Built from `futuresoldierfix` VS2022 Release Win32 (34 `AICLASS_PC_F.dll` RVAs) | Core |
| `plugins\FutureSoldierFix.ini` | INI | 1,623 | Tracked template: `GRFS_PC_Patch\configs\FutureSoldierFix.ini` | Core |
| `ubiorbitapi_r2_loader.dll` | x86 PE DLL | 4,832,768 | `B61FA3F8...` (`crosscom-orbit` i686: Tactical F5 UI + Hot-Switch SDR + Friends/Co-op fixes) | Core |
| `uplay_r1_loader.dll` | x86 PE DLL | 81,408 | `9eb5a39a8955a260` (`crosscom-uplay` i686) | Core |
| `crosscom.toml` | TOML | 2,244 | Tracked template: `GRFS_PC_Patch\configs\crosscom.toml` (`username = "Ghost"`) | Core |
| `grfsfix_steam_bridge.exe` | x64 PE EXE | 253,952 | Steamworks v1.65 (`steam_bridge.cpp` x64, AppID 480 dual-key filter + ICE/SDR) | Core |
| `steam_api64.dll` | x64 PE DLL | 319,128 | `e6d9bafb9a41e42f` (Steamworks SDK v1.65 redist) | Core |
| `steam_appid.txt` | Text | 3 | `480` (`GRFS_PC_Patch\configs\steam_appid.txt`) | Core |
| `GRFSFIX_Server\crosscom-server.exe` | x64 PE EXE | 6,416,896 | `B90BB46C...` (`crosscom-server` x86_64: busy_timeout + friend direct join + NAT probe + `now_friends` push) | Core |
| `LG_Dat\LG_Dat.dll` | x86 PE DLL | 334,848 | Interwise localization renderer/loader | Interwise |
| `LG_Dat\LG_Dat.d02` | Uncomp. 32bpp TGA | 153,216,018 | `7600x5040` rebuilt 2K crisp regular bitmap atlas | Interwise |
| `LG_Dat\LG_Dat.d03` | Uncomp. 32bpp TGA | 185,391,378 | `8360x5544` rebuilt 2K anti-glare Fire UI SDF atlas | Interwise |
| `Language\Oasis_English.inf` | UTF-8 Oasis | 482,588 | Converted Simplified Chinese + `WAVE` preserved (8,644 entries) | Interwise |
| `DLC\dlc2\Language\Oasis_English.inf` | UTF-8 Oasis | 28,172 | Converted Simplified Chinese + `WAVE` preserved (402 entries) | Interwise |
| `DLC\dlc1\..`, `dlc2\..`, `dlc3\..` | Yeti `.big`/`.ini`/`.sndbig` | ~2.18 GB | `dlc1.big` (449MB), `dlc2.big` (627MB), `dlc3.big` (953MB), etc. (`dlc1`/`dlc3` `.inf` remain stock EN) | DLC |

> **Runtime-generated files (DO NOT include in release zip):** `GRFSFIX_Server\crosscom-server.toml` (auto-written by `steam_sdr.rs`), `GRFSFIX_Server\crosscom.db`, `https-certificate.der`, `https-key.der`, `news.toml`, `server.log`, `logs\`, `FutureSoldierFix.log`, `FutureSoldierFix_Steam.log`, `crosscom.log`, `GRFSFIX_Saves\`.

### 3.2 Tracked Source & Patch Files (`GRFS_PC_Patch\` & `cross-com-enhanced\`)

#### C++ / Build Tree (`GRFS_PC_Patch\src\futuresoldierfix\` <-> `futuresoldierfix\`)
- `CMakeLists.txt` — C++23 static `/MT`, SafetyHook + Zydis + spdlog + inipp -> `FutureSoldierFix.asi`
- `src/dllmain.cpp` — Early affinity hook, config loader, UW resolution/HUD mid-hooks, borderless/FPS/ADS vignette patches, invokes `SystemFixes::InitInterwiseLocalization` and `Unlocks::Init`
- `src/system_fixes.hpp`, `src/system_fixes.cpp` — Early INI core affinity + DX11 Interwise bridge
- `src/unlocks.hpp`, `src/unlocks.cpp` — EXE/mounted DLC authorization + 34 `AICLASS_PC_F.dll` RVAs + `pEngine` hooks
- `src/helper.hpp`, `src/stdafx.h`, `src/resources/version.{h,rc}`, `FutureSoldierFix.ini`
- `src/steam_bridge/steam_bridge.cpp` — 1,253-line out-of-process x64 Steamworks v1.65 Spacewar SDR bridge (strict `grfs_app=grfs_pc_fix_v2` + `proto=grfs-pc-sdr-2` filter, mode tags `coop`/`guerrilla`/`pvp`, hot-switch host/join IPC `0x09..0x0E`, live ICE/SDR RTT diagnostics)

#### Rust Cross-Com Enhanced (`cross-com-enhanced\` dirty set -> `GRFS_PC_Patch\patches\cross-com-enhanced.patch`)
1. `client/common/src/config.rs` — Added `language` (`"zh-CN"`), `save_dir` (`Option<String>`), `auto_local_server` (`true`), `steam_relay` (`false` default, `true` in shipped `crosscom.toml`), `steam_lobby_mode` (`"auto"`), `is_zh()`, and `save_config` / `remove_toml_keys`.
2. `client/orbit/src/lib.rs` — Registered `mod steam_sdr;` and calls `steam_sdr::start(dir.clone(), config())` before `net::install()`.
3. `client/orbit/src/net.rs` — Redirects `onlineconfigservice.ubi.com` via `steam_sdr::redirect_online_config()` first; returns `WSAHOST_NOT_FOUND (11001)` for dead Ubisoft/Demonware hosts when `server` is configured.
4. `client/orbit/src/orbit.rs` — Custom `save_dir` resolution (`<game_dir>\GRFSFIX_Saves` when relative).
5. `client/orbit/src/peers.rs` — Calls `steam_sdr::try_tx` in `sendto`/`WSASendTo` and `steam_sdr::rewrite_rx_from` in `recvfrom`/`WSARecvFrom`/`WSAGetOverlappedResult`.
6. `client/orbit/src/host_address.rs` — Prepends `steam_sdr::local_vip()` (`10.78.x.y`) in hooked `gethostbyname` ahead of LAN/adapter IPs.
7. `client/orbit/src/steam_sdr.rs` — 1,452-line SDR transport, JobObject process supervisor (always spawns `crosscom-server.exe` when `steam_relay = true` for guest->host hot-switch + `grfsfix_steam_bridge.exe`), Smart OnlineConfig HTTP Router (`current_username()` live lookup), Detours on `connect`/`bind` (1 MB UDP buffers for port `2346`)/`WSAIoctl`/`GetAdaptersAddresses`/`GetAdaptersInfo`, `GFS1` `0x09..0x0E` lobby list/hot-switch/telemetry & race-free `last_prewarmed_host` `GFSC` host pre-warming (`clear_session_routing` preserves `vip_to_steam` across `0x09`). (Mirrored standalone at `GRFS_PC_Patch\patches\steam_sdr.rs`.)
8. `client/orbit/src/overlay/cjk_ranges.rs` — Static `CJK_GLYPH_RANGES: &[u32]` (`2,618` pairs, `4,511` codepoints: ASCII+Latin-1, Punctuation, Arrows, CJK Symbols, complete GB2312 Level-1 `3,755` hanzi + all UI characters incl. `浏`/`渲`). (Mirrored at `GRFS_PC_Patch\patches\cjk_ranges.rs`.)
9. `client/orbit/src/overlay/mod.rs` — Loads `C:\Windows\Fonts\msyh.ttc` via `FontGlyphRanges::from_slice(CJK_GLYPH_RANGES)` and exposes `pub(crate) fn refresh_server_info()`.
10. `client/orbit/src/overlay/ui.rs` — Tactical dark-slate `#0A0F14`/`#0D141B`/`#4FC3DC` sidebar F5 overlay (scoped `DrawListMut` borrows to prevent `imgui-rs` panic, 7 tabs, verified via headless `renders_all_tabs_without_panicking`):
    - `lobby_page` (`联机大厅`: filtered GRFS online player count + unified `刷新`, inline mode selector dropdown `战役合作`/`游击战`/`多人对抗` auto-syncing host metadata + `创建新房间` button on the room-list row, zero-restart `加入房间（不重启）`, live ICE vs SDR RTT ping, Quick Match / Squad min-players runtime override)
    - `server_page` (`服务器`: 1-click toggle Steam SDR vs `grfs-test.jdevwebb.net`, `steam_lobby_mode`, `peer_address` IPv4 override)
    - `account_page` (`账号`: editable ASCII username 1..32 `[a-zA-Z0-9_.-]`, 1-click sanitized Steam persona import)
    - `fix_page` (`补丁设置`: full `plugins\FutureSoldierFix.ini` GUI editor)
    - `news_page` (`公告`), `leaderboards_page` (`排行榜`), `help_page` (`帮助`)
11. `server/crosscom-server/src/accounts.rs` — Added SQLite `db.busy_timeout(5s)` in `Accounts::with` so concurrent CLI `add-account` never fails with `SQLITE_BUSY`.
12. `server/crosscom-server/src/friends.rs` — Added `Friends::force_befriend(a, b)`.
13. `server/crosscom-server/src/sessions.rs` & `game_session.rs` — Updated `search_sessions_with_participants` to allow querying mutual friends' sessions, and added `Sessions::join_with(pid, key, friend_of_member)` + `any_slot_free()` so mutual friends can directly `JoinSession` into private/friends-only Campaign Co-op & Guerrilla lobbies without needing an invitation.
14. `server/crosscom-server/src/nat.rs` — Extended `NatTraversal::probe` to allow mutual friends (`self.friends.are_friends(caller, other)`) to probe each other before `JoinSession`.
15. `server/crosscom-server/src/secure.rs` — Extended `SecureConnection::register_ex` to push real-time `notify::now_friends(pid, name)` events to already-online mutual friends so hosts see newly arrived Steam room peers immediately.
16. `server/crosscom-server/src/main.rs` — Added CLI subcommand `add-friend NAME_A NAME_B` and wired `friends`/`accounts` into `secure::new_protocol` and `nat::new_protocol`.

#### Scripts & Templates (`GRFS_PC_Patch\`)
- `scripts/convert_oasis_zhcn.py` — TW -> CN converter + Guerrilla `WAVE` preservation
- `scripts/build_hd_zhcn_fonts.py` — Rebuilds 2K `LG_Dat.d02` & `LG_Dat.d03`
- `scripts/package_patch.ps1` — 3-tier overlay drop-in packager
- `configs/{crosscom.toml, FutureSoldierFix.ini, steam_appid.txt}`

---

## 4. Technical Mechanisms & Exact Implementation Details

### 4.1 Early Affinity & Display Fixes (`FutureSoldierFix.asi`)
- **`ApplyEarlyCpuAffinityFromIni()` (`system_fixes.cpp`)**: Executes synchronously inside `DllMain` before Yeti initializes worker threads. Reads `[System] MaxCpuCores` (default `4`), sets `SetProcessAffinityMask` stepping by `+2` across `sysMask` bits to select physical cores rather than HT sibling pairs, preventing Yeti Engine multi-core livelock/hang.
- **Display & Camera (`dllmain.cpp`)**: Pattern-scans `Future Soldier DX11.exe` / `DX9.exe` for Borderless (`SW_SHOW` `0x05` -> `SW_SHOWMAXIMIZED` `0x03`, removes `WS_EX_TOPMOST`), `PauseOnFocusLoss`, FPS/60Hz uncap, Ultrawide resolution/HUD offset (`ctx.esi + 0xA69C` DX11 / `+0x10` DX9), and ADS vignette removal.

### 4.2 Win10/11 DX11 Interwise Bridge (`system_fixes.cpp`)
- **Root Cause Solved**: Stock `LG_Dat\LG_Dat.dll` only detours `d3d11!D3D11CreateDeviceAndSwapChain`. On Win10/11, `Future Soldier DX11.exe` calls `D3D11CreateDevice` which invokes internal `D3D11CoreCreateDevice` directly without passing through `D3D11CreateDeviceAndSwapChain`, bypassing all 8 `LG_Dat.dll` vtable hooks (causing missing text/garbled glyphs). Also avoids modifying `binkw32.dll`.
- **Bridge Mechanism**:
  1. `LoadLibraryW("d3d11.dll")` resolves `D3D11CreateDevice` & `D3D11CreateDeviceAndSwapChain`.
  2. `LoadLibraryW(exeDir / "LG_Dat" / "LG_Dat.dll")` lets Interwise apply its Detours hook on `D3D11CreateDeviceAndSwapChain`.
  3. `safetyhook::create_inline` hooks `D3D11CreateDevice` -> `HookD3D11CreateDevice`, which uses a `thread_local bool inForward` guard to call `D3D11CreateDeviceAndSwapChain(..., pSwapChainDesc=nullptr, ppSwapChain=nullptr, ppDevice, pFeatureLevel, ppImmediateContext)`.
  4. On first call, verifies `E9` jmp bytes on `ID3D11Device` vtable slots `[5, 7]` (`CreateTexture2D`, `CreateShaderResourceView`) and `ID3D11DeviceContext` `[8, 14, 15, 46, 47, 48]` (`PSSetShaderResources`, `Map`, `Unmap`, `CopySubresourceRegion`, `CopyResource`, `UpdateSubresource`).

### 4.3 Simplified Chinese & 2K Anti-Glare Font Pipeline
- **`convert_oasis_zhcn.py`**:
  - Inputs: clean EN `backup_english_oasis\...` + clean Interwise TW `...\Language\Oasis_English.inf` and `...\DLC\dlc2\Language\Oasis_English.inf`.
  - Applies longest-match `GLOSSARY_TW_TO_CN`, protects `[tag]`, `{N}`, `<tag>` and `surrogateescape` control bytes, runs Win32 `LCMapStringW(LCID_ZH_CN=0x0804, LCMAP_SIMPLIFIED_CHINESE=0x02000000)`.
  - Preserves English `WAVE` across Guerrilla strings (`replace_wave_terms` + `EXPLICIT_OVERRIDES` where stock EN mentions `"wave"`), excluding `NON_GUERRILLA_KEEP_IDS`.
  - Validates every output char encodes cleanly to `gbk` (`non_gbk_dropped={}`).
- **`build_hd_zhcn_fonts.py`**:
  - Atlas geometry verified from `LG_Dat.dll`: uncompressed bottom-up 32bpp BGRA TGA (`descriptor = 0x08`), `190 cols x 126 rows`.
  - GBK slot mapping: `row = b1 - 0x81`, `col = b2 - 0x40 - (1 if b2 >= 0x80 else 0)` (handles `0x7F` gap when `col >= 0x3F`). Halfwidth ASCII `0x21..0x7E` mapped at `row = 41 (0xAA)`, `col = 96 + (cp - 0x21)`.
  - Uses `C:\Windows\Fonts\msyh.ttc` **Regular** (not Bold, preventing stroke bloating & Fire UI bloom):
    - `LG_Dat.d02`: `7600x5040` (`40x40`/cell), 4x supersampled `160x160` Lanczos downsample, `size=118` CJK / `106` ASCII, linear alpha (`gamma=1.0`), `RGB=(255,255,255)`. Preserves original obscure fallback symbols via Lanczos resize of stock `LG_Dat.d02`.
    - `LG_Dat.d03`: `8360x5544` (`44x44`/cell), 4x supersampled `176x176` binary mask -> `scipy.ndimage.distance_transform_edt` -> `44x44` mean signed distance. Fire UI anti-glare curve: `sd >= 0 => clip(112 + sd*75, 112, 162)`, `sd < 0 => clip(112 + sd*54, 0, 112)`, 2px border zeroed, `rgb = clip(alpha + 19, 0, 181)` when `alpha > 0`.

### 4.4 DLC, All-Content, MP Gunsmith & Campaign Unlocks (`unlocks.cpp`)
Note: `AICLASS_PC_F.dll` unloads/reloads on mode switches. `Unlocks::Init` installs `LoadLibrary{A,W,ExA,ExW}` inline hooks + a background polling thread (`120ms` initial / `400ms` steady) comparing `g_lastAiBase` and canary bytes (`+0xA9B9B`, `+0xABE00`, `+0x4342E1`, `+0x0E5A69`) to re-patch automatically.

- **EXE & Mounted DLC (`UnlockAllDlc`)**:
  - `DX11 +0x3C08F`: `74 02` -> `90 90` (after context `80 7A 09 00`)
  - `DX9 +0x15800E`: `74 02` -> `90 90` (after context `80 79 09 00`)
  - `AuthorizeMountedDlcs`: reads mgr at `DX11 exeBase+0xBE9308` / `DX9 +0x106E6C8`, count `mgr+0x19200` (`<=32`), for each `entry = mgr + 0x2CC + i*0x324` with `err == 0`, sets `*(uint8_t*)(entry+0x9) = 1`.
- **`pEngine` Callback Table (`AICLASS_PC_F.dll + 0x75CC04`)**:
  - Slot `+0x1044` -> `HookGetConfigString` (`forceunlocks` -> `"everything"`, `uplaypassport` -> `"true"`)
  - Slot `+0x2DA8` -> `HookHasDlc` (returns `1` for present `DLC1..3`)
- **Explicit Exclusion**: Do NOT patch `0x9815F` (`late_signin`), `quick_match`, or `squad_minimum` in `FutureSoldierFix` — those are owned by Cross-Com.

#### All 34 `AICLASS_PC_F.dll` RVAs Verified in `unlocks.cpp`

| Category | RVA | Bytes (Expected -> Patched) | Effect |
| :--- | :--- | :--- | :--- |
| Global/DLC | `0xA9B9B` | `74 0A` -> `90 90` | Deluxe edition loop |
| Global/DLC | `0xA9BC1` | `74 0B` -> `90 90` | DLC1 grant (guarded by `g_dlcPresent[1]`) |
| Global/DLC | `0xA9EBC` | `0F 84 69 01 00 00` -> `90*6` | Deluxe/Guerrilla maps gate 1 |
| Global/DLC | `0xA9EC9` | `74 16` -> `90 90` | Deluxe/Guerrilla maps gate 2 |
| Global/DLC | `0xAA71C` | `74 06` -> `90 90` | `forceunlocks` = `"everything"` check |
| Global/DLC | `0x47C8A0` | `8B 51 14 33 C0 56` -> `B8 01 00 00 00 C3` | Paint/Gear unlock leaf (`return 1`) |
| Global/DLC | `0x47CBB0` | `8B 51 24 33 C0 56` -> `B8 01 00 00 00 C3` | Weapon unlock leaf (`return 1`) |
| Global/DLC | `0x47CE50` | `B8 01 00 00 00 33` -> `B8 01 00 00 00 C3` | 64-bit bitmask unlock leaf (`return 1`) |
| Global/DLC | `0x47D1E0` | `56 49 57 8B F8 8B` -> `B8 01 00 00 00 C3` | Central unlock dispatcher (`return 1`) |
| Guerrilla | `0x4238F0` | `8B 4A 20 33 C0 56` -> `B8 01 00 00 00 C3` | Guerrilla map & 50-WAVE query (`return 1`) |
| Guerrilla | `0x420FD8` | `74 08` -> `EB 26` | Guerrilla DLC filter 1 |
| Guerrilla | `0x420FE0` | `75 1E` -> `EB 1E` | Guerrilla DLC filter 2 |
| Mode Lock | `0x444320` | `0F 85 53 03 00 00` -> `E9 54 03 00 00 90` | Mode/Level access lock 1 |
| Mode Lock | `0x446587` | `75 7E` -> `EB 7E` | Mode/Level access lock 2 |
| Passport | `0xABE00` | `51 A1 04` -> `B0 01 C3` | Bypass Uplay Passport (`return 1`) |
| Data Globals | `0x76D76C` / `0x7255BC` | u32 `1` / u32 `80` | Unlock flag = 1, Offline Level Cap = 80 |
| MP Gunsmith | `0x402F3A` | `74 7D` -> `EB 7D` | Bypass "Unlocked at Level X" item/attachment lock |
| MP Gunsmith | `0x402FF6`, `0x403005` | `0F 94 C1` -> `30 C9 90` | Clear lock badge flags 1 & 2 (`xor cl, cl`) |
| MP Gunsmith | `0x40302D` | `0F 94 C2` -> `30 D2 90` | Clear lock badge flag 3 (`xor dl, dl`) |
| MP Gunsmith | `0x4030B1` | `7E 11` -> `EB 11` | Level-lock fallback bypass |
| MP Gunsmith | `0x402C8B` | `74 08` -> `EB 08` | MP weapon list unlock |
| MP Gunsmith | `0x403196` | `75 7B` -> `90 90` | MP attachment equip check |
| MP Gunsmith | `0x4035C2` | `75 03` -> `90 90` | MP weapon select |
| MP Gunsmith | `0x403780` | `74 05` -> `EB 05` | MP paint/camo equip |
| MP Loadout | `0x3FDC55`, `0x45A40A` | `74 0E` -> `EB 0E` | MP Loadout slot & equipment/attachment lock 1 |
| MP Loadout | `0x45BA3F` | `74 12` -> `EB 12` | MP loadout/equipment equip 2 |
| MP Loadout | `0x45F663` | `74 60` -> `EB 60` | MP progression lock 3 |
| Campaign | `0x0E5A69` | `0F 97 C1` -> `B1 01 90` | **Root fix**: Mission list builder (`0x100E5700`, `seta cl` -> `mov cl, 1`) includes missions 1..12 even on fresh save |
| Campaign | `0x00E572` | `0F 97 C0` -> `B0 01 90` | **Root fix**: `HasUnlockedCurrentMission` helper (`0x1000E560`, `seta al` -> `mov al, 1`) |
| Campaign | `0x4342E1` | `74 07` -> `EB 07` | Mission select list 2..12 clickable |
| Campaign | `0x435D2A` | `75 39` -> `EB 39` | Mission cards shown unlocked (preserves completion ticks) |
| Campaign | `0x0100B0` | `76 05` -> `90 90` | `IsMissionUnlocked` bypass |
| Campaign | `0x430FFA` | `75 17` -> `EB 17` | Mission-1 lock popup bypass |

### 4.5 Steam SDR Relay & Local Server Architecture (`steam_sdr.rs` + `steam_bridge.cpp`)
- **Process Isolation**: `grfsfix_steam_bridge.exe` runs as an external x64 process (AppID `480`) attached via Windows Kill-On-Close Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`). Keeps Steam Input overlay out of the x86 game process so native mouse/controller input is uncorrupted.
- **IPC Control (`GFS1` UDP on loopback)** between `ubiorbitapi_r2_loader.dll` and `grfsfix_steam_bridge.exe`:
  - `--game-port <u16> --parent-pid <pid> --mode <auto|host|join> --host-user <name>` (passes host's `crosscom.toml` username).
  - Hot-switch & Telemetry opcodes:
    - `0x09`: `CMD_REFRESH_LOBBIES` (client -> bridge) / `LOBBY_STATUS` (bridge -> client)
    - `0x0A`: `LOBBY_LIST` (bridge -> client: deduplicated GRFS room list + exact `totalOnlinePlayers`)
    - `0x0B`: `CMD_HOST_LOBBY` (create/host new Steam SDR lobby in-game without restarting)
    - `0x0C`: `CMD_JOIN_LOBBY` (join specific `lobbyId` via Steam SDR without restarting)
    - `0x0D`: `CMD_SET_MODE_TAG` (update `mode` metadata: `coop` | `guerrilla` | `pvp`)
    - `0x0E`: `HOST_DIAG` (live `GetSessionConnectionInfo` RTT `m_nPing` ms + `k_nSteamNetworkConnectionInfoFlags_Relayed` ICE vs Valve SDR indicator)
- **Strict AppID 480 Isolation Filter**: Both server-side (`StartSearchLobbies()` `Worldwide`, limit `50`) and client-side (`IsVerifiedGrfsLobby()` & `TryFindFriendLobby()`) enforce dual-key matching: `grfs_app = "grfs_pc_fix_v2"` AND `proto = "grfs-pc-sdr-2"` (plus `ver = "1.8"`, `mode`, `host_name`), guaranteeing zero contamination from unrelated Spacewar AppID 480 titles.
- **Virtual Interface Injection & Socket Boost**: `SteamIdToVip(steamId)` deterministically maps each SteamID64 to `10.78.<A>.<B>` (`255.255.0.0`). `steam_sdr.rs` prepends synthetic adapter `GRFS-SDR` in `WSAIoctl(SIO_GET_INTERFACE_LIST)`, `GetAdaptersAddresses`, `GetAdaptersInfo`, and `host_address.rs` (`gethostbyname`). Unconditional `bind_detour` maps binds on local `10.78.x.y` -> `0.0.0.0` AND calls `boost_game_udp_buffers()` (`SO_RCVBUF` / `SO_SNDBUF` = `1 MB`) for P2P port `2346` (`GAME_PEER_PORT`).
- **Always-On Local Server for Zero-Restart Guest -> Host Switching**: When `steam_relay = true`, `start_local` always ensures `GRFSFIX_Server\crosscom-server.exe` runs locally so any client can promote themselves to a Steam SDR room host live via F5 `创建新房间`. Both `0x02` (`PEER_ADD`) and `0x09` (`LOBBY_STATUS`) track `last_prewarmed_host` and clear session routing via `clear_session_routing` (preserving `vip_to_steam` across `0x09`) so proactive background `GFSC` pre-warming never races or silently skips. Combined with `sessions.rs::join_with`, `nat.rs` friend-probing, and `secure.rs::register_ex` `now_friends` notification push, Steam lobby peers become instant mutual friends and can join private Co-op / Guerrilla lobbies directly without manual in-game friend requests or invitations.
- **Quazal & P2P Tunneling (Channel 0 `UnreliableNoNagle`, `k_nSteamNetworkingSend_AutoRestartBrokenSession`)**:
  - `GFSD` 10-byte wire header: `"GFSD" + u16 seq + u16 sport + u16 dport + payload`.
  - Low-latency tuning: `timeBeginPeriod(1)` for 1ms sleep granularity, `k_nSteamNetworkingConfig_P2P_Transport_ICE_Enable_All` (direct ICE P2P with Valve SDR relay fallback), smart duplicate-send only for small control/keepalive frames (`payload.len() <= 256`).
  - Bidirectional host server proxy: Quazal packets to `21030..21039` arriving at the lobby host bridge spawn per-`(remoteSteamId, remoteSrcPort)` loopback sockets (`ForwardToLocalServerProxy` / `PollLocalServerProxies`) forwarding to `127.0.0.1:21030..21039` (`crosscom-server.exe`) and rewriting replies back over SDR; remote `rewrite_rx_from` restores source as `127.0.0.1` for Quazal replies and `10.78.x.y` for P2P peers.
- **Channel 1 (`Reliable`) OnlineConfig & Auto-Friending (`GFSC`/`GFSR`)**:
  - Local Smart HTTP Router intercepts `127.0.0.1:80` / `onlineconfigservice.ubi.com`.
  - Joining clients send `GFSC` `(reqId, username, password, path)` to Lobby Host.
  - Host `HandleRemoteConfigReqAsync` calls `EnsureLocalFriendAccount(user, pass)`:
    1. Provisions account via `crosscom-server.exe --config crosscom-server.toml add-account USER PASS`.
    2. Calls `EnsureLocalMutualFriend(other, user)` for `--host-user` and all tracked lobby usernames -> `crosscom-server.exe --config crosscom-server.toml add-friend A B` (invoking `Friends::force_befriend` for idempotent bidirectional `state=1` friendship in `crosscom.db`).
    3. Fetches local `OnlineConfigService` JSON on port `21080`, rewrites `127.0.0.1` -> host's `10.78.x.y` VIP, and returns `GFSR` to guest.

---

## 5. Build, Sync & Incremental Patch Packaging Playbook

All shell commands assume **PowerShell 5.1** (use `;`, never `&&`).

### 5.1 Rebuild Binaries & Deploy to Live Game Folder

```powershell
$Game = "D:\Tom Clancy's Ghost Recon Future Soldier"

# 1. FutureSoldierFix.asi (x86 CMake + VS2022)
cmake --build "$Game\futuresoldierfix\build_x86" --config Release
Copy-Item "$Game\futuresoldierfix\build_x86\Release\FutureSoldierFix.asi" "$Game\plugins\FutureSoldierFix.asi" -Force

# 2. grfsfix_steam_bridge.exe (x64 MSVC via vcvars64 + Steamworks v1.65; resolves BuildTools or Community via vswhere)
$Sdk = "D:\GRFS-Recomp-Win\thirdparty\steamworks_sdk"
$VsInstall = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
$VsDev = Join-Path $VsInstall "VC\Auxiliary\Build\vcvars64.bat"
cmd /c "call `"$VsDev`" && cl /nologo /O2 /EHsc /std:c++20 /MT /I `"$Sdk\public`" `"$Game\futuresoldierfix\src\steam_bridge\steam_bridge.cpp`" /Fe:`"$Game\grfsfix_steam_bridge.exe`" /Fo:`"$Game\futuresoldierfix\build_x64\steam_bridge.obj`" /link `"$Sdk\redistributable_bin\win64\steam_api64.lib`" ws2_32.lib winmm.lib advapi32.lib"

# 3. Cross-Com Client DLLs (x86 Rust nightly-2025-10-15)
Set-Location "$Game\cross-com-enhanced"
cargo build --release --target i686-pc-windows-msvc -p crosscom-orbit -p crosscom-uplay
Copy-Item "target\i686-pc-windows-msvc\release\ubiorbitapi_r2_loader.dll" "$Game\ubiorbitapi_r2_loader.dll" -Force
Copy-Item "target\i686-pc-windows-msvc\release\uplay_r1_loader.dll" "$Game\uplay_r1_loader.dll" -Force

# 4. Cross-Com Server EXE (x64 Rust)
cargo build --release --target x86_64-pc-windows-msvc -p crosscom-server
Copy-Item "target\x86_64-pc-windows-msvc\release\crosscom-server.exe" "$Game\GRFSFIX_Server\crosscom-server.exe" -Force
```

### 5.2 Regenerate Localization & Font Assets (Only When Text/UI Changes)

```powershell
$Repo = "D:\Tom Clancy's Ghost Recon Future Soldier\GRFS_PC_Patch"
python "$Repo\scripts\convert_oasis_zhcn.py"
python "$Repo\scripts\build_hd_zhcn_fonts.py"   # Requires pillow, numpy, scipy; writes LG_Dat.d02 & d03 (~30s)
```
> When adding new Simplified Chinese strings to `overlay\ui.rs`, verify every character is present in `CJK_GLYPH_RANGES` (`client\orbit\src\overlay\cjk_ranges.rs`) to avoid `?` glyphs, then sync to `GRFS_PC_Patch\patches\cjk_ranges.rs`.

### 5.3 Sync Live Workspaces Back to `GRFS_PC_Patch` Git Repo

```powershell
$Game = "D:\Tom Clancy's Ghost Recon Future Soldier"
$Repo = "$Game\GRFS_PC_Patch"

# Export cross-com-enhanced tracked diff + new untracked files
git -C "$Game\cross-com-enhanced" diff > "$Repo\patches\cross-com-enhanced.patch"
Copy-Item "$Game\cross-com-enhanced\client\orbit\src\steam_sdr.rs" "$Repo\patches\steam_sdr.rs" -Force
Copy-Item "$Game\cross-com-enhanced\client\orbit\src\overlay\cjk_ranges.rs" "$Repo\patches\cjk_ranges.rs" -Force

# Mirror futuresoldierfix source tree
Copy-Item "$Game\futuresoldierfix\src\*" "$Repo\src\futuresoldierfix\src\" -Recurse -Force
Copy-Item "$Game\futuresoldierfix\FutureSoldierFix.ini" "$Repo\src\futuresoldierfix\FutureSoldierFix.ini" -Force
```

### 5.4 Package Standalone Incremental Patches (Without Repacking Base Game)

Because the entire patch uses DLL interception (`winmm.dll`, `ubiorbitapi_r2_loader.dll`, `uplay_r1_loader.dll`) + loose filesystem overrides (`LG_Dat\`, `Language\`, `DLC\`), **base archives (`Yeti.big*`, `Future Soldier DX11.exe`) never need extraction or repacking**. Use `scripts\package_patch.ps1` to assemble clean drop-in folders for end users:

```powershell
$Repo = "D:\Tom Clancy's Ghost Recon Future Soldier\GRFS_PC_Patch"
Set-Location $Repo

# Tier 1: Core Patch only (~21 MB raw: ASI + Cross-Com + Steam SDR Bridge + clean configs)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1 -OutDir "$Repo\dist\GRFS-Patch-Core"

# Tier 2: Core + Simplified Chinese Oasis (Main + DLC2) + 2K Regular/SDF Fonts (~360 MB raw; TGAs compress heavily with 7z/zip)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1 -IncludeInterwise -OutDir "$Repo\dist\GRFS-Patch-Core-ZHCN"

# Tier 3: Full Standalone Overlay (Core + ZH-CN + DLC1..3) (~2.5 GB raw)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package_patch.ps1 -IncludeInterwise -IncludeDlc -OutDir "$Repo\dist\GRFS-Patch-AllInOne"

# Archive example (Zip; use 7z LZMA2 -mx=7 for best compression of uncompressed .d02/.d03 TGAs)
Compress-Archive -Path "$Repo\dist\GRFS-Patch-Core\*" -DestinationPath "$Repo\dist\GRFS-Patch-Core.zip" -Force
```

**Pre-release sanitization notes**:
1. `GRFS_PC_Patch\configs\crosscom.toml` is pre-sanitized to `username = "Ghost"` (prompt players to rename in `F5 -> 账号` after first launch to avoid collisions).
2. `package_patch.ps1` intentionally skips `GRFSFIX_Server\crosscom.db`, `crosscom-server.toml`, `*.der`, and logs because `steam_sdr.rs::spawn_local_crosscom_server` generates `crosscom-server.toml`, `news.toml`, and `crosscom.db` automatically on first run (and `crosscom-server.exe` generates TLS certs on demand). When `-IncludeDlc` is passed without `-IncludeInterwise`, it automatically restores stock English `DLC\dlc2\Language\Oasis_English.inf`.
3. If an end user only wants **public server (`grfs-test.jdevwebb.net`)**, they just flip the toggle in `F5 -> 服务器` (`server = "grfs-test.jdevwebb.net"`, `steam_relay = false`); zero local server or Steamworks processes are spawned.

---

## 6. Verification Checklist & Known Pitfalls

| Check | Command / Inspection | Expected Pass Signal |
| :--- | :--- | :--- |
| PE Header Integrity | Python struct read of `Future Soldier DX11.exe` offset `pe+22` | `Characteristics == 0x0103`, `LAA == False` |
| Steam Bridge Self-Test | `& "D:\Tom Clancy's Ghost Recon Future Soldier\grfsfix_steam_bridge.exe" --selftest` (with Steam running) | Exit code `0`; `FutureSoldierFix_Steam.log` prints `SelfTest OK: Valve SDR Relay Network CURRENT` |
| Cross-Com Friend CLI | `.\crosscom-server.exe --config crosscom-server.toml add-friend A B` | Exit code `0`; bidirectional `state=1` rows in `friends` table of `crosscom.db` |
| DX11 Live Smoke Test | Launch `Future Soldier DX11.exe` ~16s (via `ProcessStartInfo` with `UseShellExecute = $false`), inspect logs | `FutureSoldierFix.log`: all 34 `AICLASS_PC_F.dll` sites `ok=true` (0 `ok=false`), 8 `LG_Dat.dll` DX11 vtable slots start with `E9`; `crosscom.log`: `Overlay drawing at WxH`; `FutureSoldierFix_Steam.log`: `Hosted Steam SDR Lobby` + `verified GRFS rooms` |
| Repo Cleanliness | `git -C "D:\Tom Clancy's Ghost Recon Future Soldier\GRFS_PC_Patch" status` | Clean working tree, no large assets or binaries tracked |

### Known Pitfalls
1. **No `&&` in Windows PowerShell 5.1**: Multi-command chains must use `;` or invoke `cmd /c`.
2. **Spaces & Apostrophe in Path**: Always double-quote `"D:\Tom Clancy's Ghost Recon Future Soldier\..."` in PowerShell, and escape `'` when embedding inside Python `-c "..."` strings (e.g. `'D:\Tom Clancy' + chr(39) + 's ...'`).
3. **Do NOT run `xmake` without checking**: `CMakeLists.txt` (`futuresoldierfix\build_x86`) is the active verified build system for `FutureSoldierFix.asi`.
4. **ImGui Glyph Atlas Size (x86)**: Never feed unfiltered full CJK `0x4E00..0x9FFF` (`20,902` glyphs) at 16px+ into ImGui without atlas tuning; keep using curated `cjk_ranges.rs` (`4,511` codepoints) to prevent atlas overflow or missing `?` glyphs.
5. **Dual-repo Sync Drift**: Editing files inside `futuresoldierfix\` or `cross-com-enhanced\` does NOT automatically update `GRFS_PC_Patch\` — always run the sync commands in §5.3 before committing.
6. **VS2022 `vcvars64.bat` Path on This Host**: Installed under `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat` (not `Community`); always resolve via `vswhere.exe`.
7. **Two-Player Co-op / Guerrilla Verification Status**: Verified via unit tests (`crosscom-server`: 218 passed skipping Clash-TUN-affected `here::tests::each_client_reaches_the_server_its_own_way`; `crosscom-orbit::overlay::ui::tests`: 2 passed): race-free `0x02`/`0x09` `GFSC` host pre-warming + live `current_username()`, `accounts.rs` 5s `busy_timeout`, `sessions.rs::join_with` direct friend join on private/friends-only sessions, `nat.rs` mutual-friend NAT probe allowance, and `secure.rs::register_ex` real-time `now_friends` push. Two-player real internet session test pending user multi-PC verification.
