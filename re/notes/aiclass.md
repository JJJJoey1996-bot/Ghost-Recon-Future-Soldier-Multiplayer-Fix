# AICLASS_PC_F.dll & Game Directory Audit

Reverse-engineering notes for `AICLASS_PC_F.dll` (the compiled Yeti gameplay/AI/UI script module shared by both `Future Soldier DX11.exe` and `Future Soldier DX9.exe`) plus a file-level optimization audit of the PC v1.8 install.

## 1. `AICLASS_PC_F.dll` Overview & Index

- **Binary:** 8,270,752 bytes (7.89 MB), x86 PE DLL, preferred image base `0x10000000` (relocated at runtime; always record addresses as `AICLASS+0x<rva>`).
- **Sections:** `.text` 6.18 MB (`0x10001000`), `.rdata` 883 KB (`0x1062e000`), `.data` 422 KB (`0x1070b000`), `.reloc` 536 KB.
- **No MSVC RTTI:** compiled with `/GR-` (0 RTTI vtables). Instead, `.rdata` preserves **120 manager singleton registration strings** (`..\SRC\Managers\<File>.cppSingleton<Class>::s_Singleton`), each registered at static-init time via `push <name_str>; push <global_ptr>; mov esi, 0x107713f4; call 0x10001790`.
- **Generated dumps (`re/out/aiclass/`, git-ignored):**
  - `dis.txt` (75.0 MB, `llvm-objdump -d --no-show-raw-insn -M intel --section=.text`)
  - `dis.idx` (2,141,516 indexed instructions)
  - `strings.tsv` (33,987 strings)

## 2. Key Gameplay Manager Singletons (`AICLASS+RVA`)

| Singleton Global RVA | Manager Class | Role / Relevance |
| :--- | :--- | :--- |
| `AICLASS+0x77101c` | `AI_TeamMateManager` | Campaign 3-Ghost AI squadmates (`30K`, `Leader`, `Pepper`); 7 xrefs total: lifecycle at `0x10052f9a..0x10052fd3`, consumers at `0x1025c17c` & `0x1025f7dc`, static init at `0x105fc4d5` |
| `AICLASS+0x7710a8` | `cFactionManager` | Factions (`Faction_Ghost`, `Faction_Russian`, `Faction_Pakistan`), `AI_ARFactionSwitch`, `GAME_FactionRevive`; 72 xrefs, static init at `0x105fee30` |
| `AICLASS+0x7710c4` | `cHordePerksManager` | Guerrilla mode (internally named **`Horde`**): wave perks (Radar, Invisibility, Missile, Defense Turrets); debug key `Horde\_Debug\Fake number of players` (`0x1063ea6c`) |
| `AICLASS+0x771034` | `cAdversarialManager` | PVP (Adversarial) mode controller |
| `AICLASS+0x7710f4` | `cNMEManager` | Enemy (NME) AI manager |
| `AICLASS+0x76d794` | `cNPCFamilyManager` | NPC family/archetype registry |
| `AICLASS+0x7710f8` | `cNPCUnspawnManager` | NPC despawn/unspawn manager |
| `AICLASS+0x771014` | `AI_SpawningPosManager` | Spawn point selection |
| `AICLASS+0x7710ac` | `cFightManager` | Combat / engagement state manager |
| `AICLASS+0x77104c` | `cBalanceOfPower` | Dynamic difficulty / teammate focus-fire scaling |
| `AICLASS+0x770ffc` | `AI_NetworkManager` | Gameplay-layer network manager |
| `AICLASS+0x7710ec` | `cNetRulesManager` | Multiplayer match rules |
| `AICLASS+0x7710b0` | `cGamePhaseManager` | Match/mission phase state machine |
| `AICLASS+0x77107c` | `cDLCManager` | Gameplay-layer DLC checks |
| `AICLASS+0x77100c` | `AI_ProjectileManager` | Projectiles (`msb_GodMode` global at `AICLASS+0x76d71c`) |
| `AICLASS+0x771018` | `AI_StaticSpectatorCameraManager` | Spectator camera controller |

### `CharacterID` Enum (`AICLASS+0x5fe2`)
Registered at `0x10005fe2..0x1000605f`:
- `0 = Kozak`, `1 = 30K`, `2 = Leader`, `3 = Pepper` (player characters)
- `4 = 30K AI Teammate`, `5 = Leader AI Teammate`, `6 = Pepper AI Teammate`

## 3. Guerrilla (`Horde`) AI Teammates — Verified Findings

Unlike PVP maps (which likely lack baked AI navigation data), Guerrilla maps already contain full NavMesh, `NAV_cl_CoverObject`, `WAY_cl_Waypoint`, and `SKE_cl_AIController` wave spawners. Disassembly of `AI_TeamMateManager` and spawner strings resolves the two paths:

1. **Path A — Campaign `AI_TeamMateManager` (ruled out as a simple toggle):** `AI_TeamMateManager` (`AICLASS+0x77101c`, vtable `0x10641ad8`) is a map-placed Yeti World Object (GAO) constructed at `0x10052f9a` and destroyed at `0x10052fd3`, not a global mode flag. Its only helper (`0x10053020`, called from `0x1025c160` and `0x1025f7c0`) is a 6-slot action/budget counter (`[this+0x18..+0x2c]`). Campaign maps also carry explicit per-map teammate weapon/paint bank IDs (`0x106593ec`, `0x10659670`) and `FirstWeaponSpawner_TM` / `SecondWeaponSpawner_TM` (`0x10687e14`). Because Guerrilla `.big` maps do not place these GAOs, there is no 1-byte switch to turn on Kozak/30K/Leader/Pepper AI squadmates in Guerrilla.
2. **Path B — Repurpose Horde's own `AI_MultiSpawnerMilitary` / `AI_MultiSpawnerNPC` via `cFactionManager` (viable):** Every Guerrilla map already has `AI_MultiSpawnerMilitary` (`0x10673db4`), `AI_MultiSpawnerMilitaryArchetype` (`0x1068a4f0`), `AI_MultiSpawnerNPC` (`0x1068abe8`), and `SpawnerTeam` (`0x10687ddc`) loaded in memory. Next step in Windows live debugging: hook the military NPC spawn path, trigger 1–3 extra spawns (or convert a spawned soldier), switch its faction to `Faction_Ghost` (`0x106b1a28`, xrefs `0x10353b83` / `0x105a82a3`) via `cFactionManager` (`AICLASS+0x7710a8`), and exclude friendly spawns from the wave-remaining enemy count so waves still clear normally.

## 4. Built-In Native LAN (System Link, Mode 1) Completeness

The main EXE retains ~85–90% of the console System Link (LAN) stack, hidden from PC menus:
- **Mode switch (`0xa6fa40`, DX11):** called from AI API binding `0xb62ccf` (`AICLASS_PC_F.dll` can still invoke it). Mode `1` activates `REL_cl_Manager_LHHM` (`0xddcaac`, 13/17 unique vfuncs fully implemented) + `NET_cl_Manager_LHHM` + `SES_cl_Manager_LHHM`; mode `3` activates offline `REL_cl_Manager_Local` (`0xddca34`); online mode uses `REL_cl_Manager_Hermes` (`0xddcbdc`).
- **UDP LAN Discovery:** `Lighthouse::RSGameFinderClient` (`0xd2f080`) and `Lighthouse::RSGameFinderServer` (`0xd2f0a0`) are 100% intact (all 7 vfuncs each, 55–80+ insns, zero stubs).
- **`AICLASS_PC_F.dll` entry:** `JoinLANSession` (`0x103ed534`) queries peer count (`0xb62ae0`), peer version (`0xb62950` → `0xa5c510`), and local version `12` (`0xb62970`).
- **Caveat:** Native LAN still uses the exact same in-match **Lighthouse HM (UDP 2346)** transport as Cross-Com online mode, so restoring it bypasses Quazal/PRUDP login waits but does **not** fix mid-match relay stalls or Lighthouse timeouts on its own.

---

## 5. Game Directory & File Optimization Audit

Measured on the full PC v1.8 install (`~19 GB` excluding patch workspaces):

| Directory / File | Size | Findings & Optimization Potential |
| :--- | ---: | :--- |
| `Sound_Bin_PC/` | 5,877.3 MB | **Biggest disk savings (~3.50 GB):** ships 5 full voice packs (`English`, `French` 911 MB, `German` 905 MB, `Spanish` 848 MB, `Italian` 841 MB) plus `nonlocalized*` (1,491 MB). Removing the 4 unused European voice packs keeps English/Chinese installs 100% functional at ~2.37 GB. |
| `Video/` | 3,933.1 MB | 339 Bink `.bik` files (intros, briefings, cutscenes). Cutscenes are already skippable via `cutscene_skip.cpp`; optional repack/slim profile can stub intro videos (`skip_intro_videos`). |
| `Yeti.big`..`big3` + `DLC/` | ~8.4 GB | Core assets (~5.9 GB) + DLC1–3 (~2.5 GB). Keep intact; `IncompleteDlcGuard` (`0xc6ed53`) already prevents crashes from partial `DLC\` folders. |
| `LG_Dat/` | 323.2 MB | Uncompressed 32bpp 2K TGAs (`LG_Dat.d02` 146 MB, `LG_Dat.d03` 177 MB) loaded into 32-bit process RAM for Chinese text. Keep `EnableInterwise = false` on English installs or headless/Bot instances to save **~330 MB RAM per process**. |
| `Support/` + `pb/` + `pbsvc.exe` | 129.2 MB | Legacy redistributables (120.3 MB) and broken PunkBuster runtime (8.9 MB; already disabled by `[PunkBuster] Disable = true`). Safe to omit from portable/slim installs. |
| `YetiShadersPC2_DX11.{sat,sdf}` + `shaderlistPC_DX11.txt` | 8.8 MB | Precompiled DX11 shader cache. **Keep intact** — deleting forces runtime shader stutter. |
| Root dev leftovers | ~2.1 MB | `YetiPerforce.ini`, `WorldNamesList.txt` (0 B), `all_levels.txt`, `all_server.txt`, `config-dlc1.xml`, `config-tu2.xml`, `Ubiscope_BIgtool.exe`, `Ubiscope_BIg.dll`, `DejaDLL.Win32.dll` (legacy profiler). Unused at normal runtime. |

### High-Value Runtime Optimizations (Beyond Current Passes)
1. **32-bit LAA (`0x0123`) on `Future Soldier DX11.exe`:** already permitted by project rules; raises 32-bit VA ceiling from 2 GB to 4 GB on 64-bit Windows, preventing `0x0BADBAD0` OOM crashes when running `LG_Dat` + F5 overlay + DLC1–3.
2. **DX9 launch guard:** add a startup warning in `FutureSoldierFix.asi` when `Future Soldier DX9.exe` runs on Windows 7+ (caused by stale `default.cfg` or XP/Vista compatibility mode, which triggers 32-bit OOM).
3. **Network latency & stability leads:** check whether PRUDP's 10 ms socket wait (`0xe4c63c` / DX9 `0x13d13ec`) gates outbound sends; identify the remaining 11 probe-call timeouts (`notes/online_waits.md`); verify SDR vs. direct LAN/VPN in a controlled test to isolate Valve relay stalls from game-side freezes.
