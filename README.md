# Ghost Recon: Future Soldier — Multiplayer & PC Fix Patch

<p align="center">
  <strong>English</strong> | <a href="README.zh-CN.md">简体中文</a>
</p>

An all-in-one **Multiplayer & PC Fix Patch** for **Tom Clancy's Ghost Recon: Future Soldier (GRFS)** on PC (v1.8).

This project integrates, modifies, and heavily optimizes three foundational community projects — [**Cross-Com Enhanced**](https://github.com/JDevWebb/cross-com-enhanced), [**FutureSoldierFix**](https://codeberg.org/Lyall/FutureSoldierFix), and [**Gyro4All**](https://github.com/gfgerard/Gyro4All) — into a single drop-in package that restores seamless online co-op/multiplayer via **Steam Datagram Relay (SDR)**, removes Uplay launcher dependency, enables **4GB LAA memory support**, unlocks framerate and content, and adds native gyro aiming and a real-time in-game overlay UI.

---

## Key Features

### 1. Overhauled Online Multiplayer (Steam SDR Relay + Real-Time Overlay UI)
- **Built on Cross-Com Enhanced with major network optimizations:** The original game's netcode suffers from strict NAT/port forwarding issues, incompatible network types, and latency-induced connection failures.
- **Steam Datagram Relay (SDR) Transport (Zero Ban Risk):** By combining the embedded Cross-Com server with **Steam Datagram Relay** (using Valve's Steamworks developer testing interface, AppID `480`), players connect over Valve's relay network without port forwarding, VPNs, or NAT headaches. Because this uses Steam's official developer testing interface, **there is no VAC or Steam account ban risk**.
- **Real-Time In-Game Console (`F5`) with Direct Join & Invite:** The original game refreshes player status statically (only updating when a network action is triggered), which frequently breaks friend invites or hides the Invite button altogether. This patch adds a **brand-new `F5` Cross-Com Console** that reads real-time in-game status and provides working **Join** and **Invite** buttons, alongside **Offline LAN** and **Public Community Server** modes.

### 2. No Uplay Launcher Required
- Decouples the game from the outdated Uplay launcher experience.
- Works with **any PC version** (Steam or Uplay/Ubisoft Connect) and launches directly.

### 3. 4GB Large Address Aware (LAA) Executable Patch
- The original 32-bit game is restricted to 2GB of RAM, which easily causes out-of-memory crashes when running with modern fixes and overlays.
- Both executables (`Future Soldier DX11.exe` and `Future Soldier DX9.exe`) have been patched to support **4GB of memory**.
- > **Antivirus False Positive Warning:** Because the executables are modified and DLL/ASI hooks are used, Windows Defender or third-party antivirus software may flag or quarantine files. If the game fails to launch or features are missing, please check the [**Complete Patch File List**](#complete-patch-file-list) below to confirm no files were removed.

### 4. Performance, Gameplay & Controller Enhancements
- **Built-in Framerate Unlock:** Unlocks the original framerate cap (along with borderless window and ultrawide support from FutureSoldierFix).
  - *Note:* Because the game engine is old, unlocking the framerate can occasionally trigger legacy engine bugs. If you experience physics/script glitches or instability, try launching via **DirectX 9** (`Future Soldier DX9.exe`), lowering resolution / disabling graphics effects, or enabling **V-Sync**.
- **Campaign Level Unlock & DLC Unlock:** Unlocks campaign/Guerrilla content and DLC flags.
  - > **⚠️ Important DLC Notice:** If you do **not** have the actual DLC files installed, selecting DLC maps/content in-game may cause an **infinite loading screen**. *(Further information regarding the delisted DLCs will be added in a future update.)*
- **Native Gyro Aiming & Enhanced Thumbstick Controls:** Adds world-space gyro aiming (referencing Gyro4All) and overhauls default controller stick handling so you can customize deadzones and stick behavior.
- **One-Key Intro & Cutscene Skip:** Skip startup intros and in-game cutscenes with a single key (synchronized with the co-op host so everyone skips together).

---

## Preview Screenshots

### Online Lobby Browser (Host View)
Press **`F5`** in-game to open the Cross-Com Console. Displays live online player/room counts, active Steam SDR Relay status, a **Create Room** button, customizable max player limits, and a one-click **English / 中文** UI toggle.

![Online Lobby Browser - Host View](screenshots/01_lobby_browser_host.png)

### Server & Steam SDR Relay Status
Inspect the embedded local Cross-Com server (`127.0.0.1:21080`) and **Valve Steam SDR Relay** transport status (`Enabled (AppID 480)`, `Valve SDR Ready`, assigned virtual IP) in real time.

![Server and Steam SDR Relay Status](screenshots/02_server_steam_sdr_status.png)

### Multiplayer Mode Switcher (Steam SDR / Offline LAN / Community Server)
Switch cleanly between three multiplayer modes:
1. **Steam SDR Relay (Default):** Zero-config online play via embedded server + Valve SDR.
2. **Offline LAN (No Steam):** Host or auto-scan LAN servers, or connect directly via Manual IP.
3. **Public Community Server:** Connect to a hosted Cross-Com server (e.g., `grfs-test.jdevwebb.net`) or custom peer address.

![Multiplayer Mode Switcher](screenshots/03_server_mode_switcher.png)

### Real-Time Player Status & Direct Join / Invite
Live polling of players on the current server (e.g., `CUSTOM LOBBY 1/4`, `ONLINE`) with active **Join** and **Invite** buttons and direct `ICE Direct` latency readout — fixing the original game's static-refresh invite bug.

![Real-Time Player Status and Direct Join](screenshots/04_lobby_realtime_join_invite.png)

### In-Game Co-op Gameplay (Guerrilla Mode)
Smooth online co-op gameplay running in Guerrilla mode (`Wave 01/50`) with teammates connected over the patch.

![In-Game Co-op Gameplay](screenshots/05_ingame_coop_guerrilla.png)

### In-Game `F5` Overlay During Active Match
Toggle the `F5` console at any time during a match to check live room state (`Host [IN MATCH]`, `ICE Direct 0 ms`, connected players) without leaving gameplay.

![In-Game F5 Overlay During Match](screenshots/06_ingame_overlay_status.png)

---

## Installation & Usage

### Installation
1. Go to the [**Releases**](../../releases) page and download **`GRFSv261206patch-4GB-EN-NoDLC.zip`**.
2. Extract the archive and copy **all files and folders** directly into your *Tom Clancy's Ghost Recon: Future Soldier* root installation directory.
3. When prompted to overwrite existing files, select **Replace All**.
4. Make sure Steam is running (if using the default **Steam SDR Relay** mode), then launch the game directly via `Future Soldier DX11.exe` (or `Future Soldier DX9.exe` if you encounter DX11 engine issues).

### How to Use (`F5` Multiplayer Console)
- **Open the Console:** Once in-game, press **`F5`** to open the Cross-Com server browser and console interface.
- **Steam SDR Relay (Default):** In the **Lobby** tab, you can see rooms hosted by currently online players. By default, the patch automatically joins an open room — and if no room is available, it automatically creates one for you.
- **If the Host Leaves:** If you joined another player's room and that host closes their game, you will be disconnected. Simply create your own server/room or join another player's active room directly inside the **`F5`** menu.
- **Switching Network Modes:** In the **Server** tab, you can also switch between **Steam SDR Relay**, the original **Public Community Server**, and **Offline LAN** mode (no Steam required — host clicks *Create LAN Server*, others click *Scan LAN Servers → Join LAN Server*).

---

## Complete Patch File List

Use this file list (`GRFSv261206patch-4GB-EN-NoDLC.zip`, 27 files) to verify your installation if you suspect antivirus software quarantined or deleted any files:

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

## Disclaimer & Known Limitations

- Although extensive work has been done to optimize the networking, memory stability, and quality-of-life features, **the original game's multiplayer netcode and PC port quality are inherently poor**. As a result, **unexpected bugs, desyncs, or engine quirks may still occur**.
- This repository contains **no copyrighted game files** (no Ubisoft game archives or DLC packages); you must own a copy of the game.

---

## Open-Source Credits & Acknowledgements

This patch builds upon the hard work of the following three foundational open-source projects:

| Project | Author | Link | Contribution to This Patch |
| :--- | :--- | :--- | :--- |
| **Cross-Com Enhanced** | JDevWebb | https://github.com/JDevWebb/cross-com-enhanced | Core foundation for the self-hosted server, LAN, and online multiplayer (`upstream 14620a6` + Steam SDR & UI overhaul) |
| **FutureSoldierFix** | Lyall | https://codeberg.org/Lyall/FutureSoldierFix | Frame-rate unlock, borderless window, ultrawide, and core PC fixes |
| **Gyro4All** | gfgerard | https://github.com/gfgerard/Gyro4All | World-space gyro solving reference for this patch's native gyro aiming |

---

## Repository Layout & Building from Source

| Path | Description |
| :--- | :--- |
| `GRFS_PC_Patch/src/futuresoldierfix/` | `FutureSoldierFix.asi` (x86): display, unlocks, gyro aim, cutscene skip, network wait fixes; `src/steam_bridge/steam_bridge.cpp` → `grfsfix_steam_bridge.exe` (x64): Steam lobbies & SDR proxies |
| `cross-com-enhanced/` | Modified [Cross-Com Enhanced](https://github.com/JDevWebb/cross-com-enhanced) (from `14620a6`): `ubiorbitapi_r2_loader.dll`, `uplay_r1_loader.dll`, `crosscom-server.exe` |
| `GRFS_PC_Patch/patches/cross-com-enhanced.patch` | Complete diff of this project's changes against upstream `14620a6` |
| `GRFS_PC_Patch/configs/` | Release configuration files (`crosscom.toml`, `FutureSoldierFix.ini`, `steam_appid.txt`) |
| `GRFS_PC_Patch/scripts/` | Cross-build (`mac/`) and Windows packaging (`*.ps1`) scripts |
| `re/` | Reverse-engineering notes, address tables (`addresses.tsv`), and helper tools (`grfsre.py`) |
| `screenshots/` | In-game preview screenshots used in this README |

For full build instructions (macOS Apple Silicon cross-build and Windows build), see [`CLAUDE.md`](CLAUDE.md) and [`GRFS_PC_Patch/AGENTS.md`](GRFS_PC_Patch/AGENTS.md).

---

## Licenses

This repository combines code from multiple sources, each retaining its original license terms:

- `GRFS_PC_Patch/src/futuresoldierfix/`: **FutureSoldierFix** — MIT License, copyright Lyall (see `LICENSE` inside that folder).
- `cross-com-enhanced/`: See [`cross-com-enhanced/LICENSE.md`](cross-com-enhanced/LICENSE.md). Cross-Com Enhanced's own work is under the MIT License; upstream code from [5th Echelon](https://github.com/unixoide/5th-echelon) (`quazal/`, `tools/quazal-tools/`) currently has no license chosen, so its authors retain all rights.
- **Gyro4All** reference: MIT / original author terms ([gfgerard/Gyro4All](https://github.com/gfgerard/Gyro4All)).
- Vendored and third-party libraries keep their own licenses: `hudhook` (MIT), `MinHook` (BSD), `IBM Plex` & `Source Han Sans` fonts (OFL), `inipp` (MIT), `safetyhook` (BSL-1.0), `spdlog` (MIT), `Zydis`/`Zycore` (MIT), `Ultimate ASI Loader` (`winmm.dll`, MIT), and Valve's `steam_api64.dll`.
- *Tom Clancy's Ghost Recon: Future Soldier* and its names/trademarks belong to Ubisoft Entertainment. This project is not affiliated with or endorsed by Ubisoft.
