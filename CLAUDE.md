# GRFS PC Patch — AI handoff (auto-loaded; keep it under ~100 lines)

Patch for Tom Clancy's Ghost Recon: Future Soldier PC v1.8 (Uplay-signed exes): display fixes, unlocks, Chinese text, and online play via an embedded Cross-Com server, reached through Steam SDR (AppID 480), LAN or Radmin/Hamachi.

## 0. Ground rules
- Target: Windows 10/11 PCs running `Future Soldier DX11.exe`. This Mac is the cross-build machine only: no Mac/Wine testing (paused since 2026-12-03); ignore Mac-only problems.
- Every fix round ends with a fresh hot patch (§4). Both test PCs overwrite with it. Build full install packages only when the user asks.
- Talk to the user in Simplified Chinese. Docs and code comments stay in English. The user's global rules apply: no tests, lint or re-reads unless asked; report in 1–3 sentences; never claim a check you didn't run.
- Hard guardrails are in the YAML header of `GRFS_PC_Patch/AGENTS.md`: never commit binaries, the `D:\` reference trees are read-only. Commit or push only when asked. LAA on the exes is allowed (the user lifted that rule on 2026-12-04). Since then the user wants the online flow modernised, not conservatively: cut the game's outdated waits and checks.

## 1. Keep the context small (earlier sessions here overflowed)
- Handle one reported problem per conversation. Once the fix and hot patch are done, update §6 and `GRFS_PC_Patch/docs/HISTORY.md`, then tell the user it's a good point to start a new conversation.
- Never read big files whole. Run `grep -n` first, then Read with offset/limit (≤150 lines). Large files: `client/orbit/src/overlay/ui.rs` (4.1k lines), `steam_sdr.rs` (2.1k), `server/.../sessions.rs` (1.7k), `steam_bridge.cpp` (1.6k), `peers.rs` (1.4k), host `server.log` (~100 KB).
- Never search this folder recursively: it holds GBs of game data. Search only `cross-com-enhanced/client`, `cross-com-enhanced/server` and `GRFS_PC_Patch/{src,scripts,configs}`.
- Read logs through the grep patterns in §5. Hand a wide code or log sweep to a subagent and keep only its conclusion.
- `GRFS_PC_Patch/AGENTS.md` is injected whenever a file under `GRFS_PC_Patch/` is touched. Keep it short: history goes to `docs/HISTORY.md`.
- Run builds in the background (a few minutes). Temp files go in `$TMPDIR`. The sandbox can write only to this folder, `$TMPDIR` and `/Volumes/TiPlus7100s/记录反馈`.

## 2. Layout (relative to this folder, the Mac copy of the game install)
| Path | What |
| :--- | :--- |
| `GRFS_PC_Patch/` | git repo (`161f491` + uncommitted work). C++ in `src/futuresoldierfix/` (`FutureSoldierFix.asi` x86; `src/steam_bridge/steam_bridge.cpp` → `grfsfix_steam_bridge.exe` x64), `scripts/` (`mac/*.sh` used here, `*.ps1` Windows-only), `configs/` (release templates), `patches/cross-com-enhanced.patch`, `AGENTS.md` (spec), `docs/HISTORY.md` (every fix pass), `docs/archive/` (superseded docs, don't read), `dist/` (outputs) |
| `cross-com-enhanced/` | git, upstream `14620a6` + ~30 uncommitted files (our Rust work). `client/orbit` → `ubiorbitapi_r2_loader.dll`; `client/uplay` → `uplay_r1_loader.dll`; `client/common` shared; `server/crosscom-server` → `GRFSFIX_Server/crosscom-server.exe` |
| `re/` | reverse-engineering results for the v1.8 exes and `AICLASS_PC_F.dll` (`README.md` guide, `grfsre.py` query tool, `addresses.tsv` 191 entries across 16 areas, `notes/`, git-ignored `out/` dumps). Mirrored from `GRFS_PC_Patch/re/` in the game install |
| `_MacDev/` | toolchains (Rust, LLVM, xwin, Wine) and `target/`. Don't edit |
| everything else | the game install; read-only reverse-engineering reference (`Future Soldier DX11.exe`, `AICLASS_PC_F.dll`). This copy has English text and `EnableInterwise = false` (Mac-only); the Chinese `.inf` files are in `backup_zhcn_oasis/` |
| `/Volumes/TiPlus7100s/记录反馈/房主/`, `客机端/` | the current report's logs (host / joiner). Earlier rounds are in `_已分析/<date>_<topic>/` |

## 3. Where things are
- SDR routing, address-echo rewrite, bridge/server supervisor, bind/adapter hooks: `cross-com-enhanced/client/orbit/src/steam_sdr.rs`
- Winsock send/recv hooks, packet splitting, per-peer tracker (`Peer ...` log lines): `client/orbit/src/peers.rs`
- Menu screens and kick reasons (`The game's menus went from screen X to Y for its reason N`): `client/orbit/src/lobby_join.rs`, `client/common/src/lobby_join.rs`
- F5 overlay: `client/orbit/src/overlay/ui.rs` (new Chinese text must be covered by `overlay/cjk_ranges.rs`). LAN mode: `client/orbit/src/lan.rs`. Config keys: `client/common/src/config.rs`
- Server (`server/crosscom-server/src/`): `main.rs` (address echo), `sessions.rs` (URLs handed out), `nat.rs` (probes), `relay.rs`, `announce.rs`, `game_session.rs`, `connections.rs`
- Steam bridge (lobbies, SDR sessions, server proxies, link-quality log): `GRFS_PC_Patch/src/futuresoldierfix/src/steam_bridge/steam_bridge.cpp`
- ASI (display, unlocks, gyro, cutscene skip): `GRFS_PC_Patch/src/futuresoldierfix/src/*.cpp`
- The SDR design in short: `GRFS_PC_Patch/AGENTS.md` §9
- The game exes' own code (PRUDP, RMC, login, Lighthouse, unlocks, DLC, AI bindings) and every address known in it: `re/` (`re/README.md` for what we have, lookup recipes, open leads, and patching workflow; `grfsre.py`, `addresses.tsv`, `notes/`); quick table in §7

## 4. Build and deliver (on this Mac)
- Build, deploy and make the hot patch: `GRFS_PC_Patch/scripts/mac/build_all.sh --deploy --drop` (in the background). Output: `GRFS_PC_Patch/dist/GRFS-PC-Fix-TestDrop.zip`. It overwrites 5 files: the two loader DLLs, `plugins/FutureSoldierFix.asi`, `grfsfix_steam_bridge.exe` and `GRFSFIX_Server/crosscom-server.exe`. Build a single part with `build_all.sh rust|asi|bridge`. The user sometimes renames old zips (e.g. `... patch2.zip`); each build writes `GRFS-PC-Fix-TestDrop.zip` again.
- After any change under `cross-com-enhanced/`, re-export the patch, unsandboxed because git takes a lock: `git -C cross-com-enhanced diff --output="$PWD/GRFS_PC_Patch/patches/cross-com-enhanced.patch"`. New files need `git add -N` first.
- Full green package, only on request: `GRFS_PC_Patch/scripts/mac/package_full.sh --interwise [--dlc]` → `dist/中文联机补丁-{无DLC,带DLC}` (+ `.zip`), last made 2026-12-04 from the 13th-pass build. The no-DLC one must never create a `DLC\` folder (§6). `--english [--dlc]` → `dist/GRFS-Online-Patch-EN-{NoDLC,WithDLC}`: same binaries, `configs/en/` (keep its settings equal to `configs/`; the script checks), English console and README, stock English text.
- Run unsandboxed: git commands that take `.git/*.lock`, Wine, and `ps` of other processes. Native Windows build steps are in AGENTS.md §6.

## 5. Reading a test report
- Files per PC: `crosscom.log` (orbit DLL), `FutureSoldierFix.log` (ASI), `FutureSoldierFix_Steam.log` (bridge; Unix-time stamps like `crosscom.log`). Host only: `GRFSFIX_Server/server.log` (from the 7th pass on, the run before is kept as `server.prev.log` if over a minute old). If a game restarted, also the earlier `logs/crosscom-*.log`.
- `crosscom.log`: `Peer ` (each P2P address: answered / quiet / messages), `menus went from screen` (kicks; reason 10 = "You have been kicked from the session"), `Steam SDR` (bridge ready, VIP, peers, `address echo`), `sign-in at` (the game's sign-in connections; `cut the game's sign-in` on a room switch), `panic|Overlay`.
- `FutureSoldierFix.log`: `Online:` (the game's network waits the ASI changed, 9 expected), `PunkBuster:`.
- Bridge log: `link to` (direct or relayed, ping, packets through), `session reset`, `Registered Steam peer`, `Relay Network`, `restarting the link|carries again|Steam networking|Steam refused` (14th pass).
- `server.log`: `asked for session`, `probes`, `AcceptInvitation|AddParticipants|LeaveSession`, `ended after`, `RegisterURLs`.
- Once a round is analysed, move its logs to `记录反馈/_已分析/<date>_<topic>/` and recreate empty `房主/` and `客机端/`.

## 6. Status (update at the end of every round)
- Passes 1–5 (2026-12-03) built the Steam SDR path; passes 6–12 (2026-12-04) answered reports 2–7 (a friend, Player_B, and the user's own PC + VM); the 13th was a request, the 14th and 15th (2026-12-05) answer report 8, and report 9 (same day) ran both with no drop. Each pass, what each report showed and the log lines each pass expected are in `GRFS_PC_Patch/docs/HISTORY.md`. The drop that basically worked: `dist/GRFS-PC-Fix-Baseline-Pass5 (patch2 原样备份).zip`.
- Learned so far (details in HISTORY):
  - Players must run `Future Soldier DX11.exe`: with the patch the 32-bit DX9 exe runs out of address space (the game's own stop, `mov [0], 0x0BADBAD0`). The launcher picks DX9 from `Documents\Ubisoft\Tom Clancy's Ghost Recon Future Soldier\default.cfg` or an XP/Vista compatibility mode.
  - "服务器已连接中断" (91092) means the game lost the match's host, not its sign-in server.
  - Joiners left 2–3.5 min into every co-op match while PunkBuster ran (broken on today's Windows). With its loads off (ASI `[PunkBuster] Disable = true`, 10th pass) report 8's matches ran 15–30 min, and one on a direct ICE link ran 32 min clean.
  - A relayed Steam link can stop carrying one way while Steam reports it connected, for about 16 s before Steam gives up on it; the game drops a peer silent for 10 s (Lighthouse idle). Both of report 8's drops were this, on Player_B's path through the Hong Kong relay. Since the 14th pass the bridges' link beats restart such a link after 2.5 s, and since the 15th the game waits 25 s for a silent player. The game itself also goes quiet: in report 9 the match host's game sent nothing for 8.7 s during a cutscene.
  - Every Steam link needs Steam's relay network, and Steam keeps the network it found at its start: after turning off a proxy's TUN adapter (198.18.0.1), restart Steam. A Windows Sandbox behind the PC's Hyper-V NAT never got the relay network.
  - The game ignores a server's DISCONNECT on its sign-ins; only the fault CONNECT (§7) ends one at once.
  - Any folder under `DLC\` without its `<name>.big` crashes the game at start ("Yeti / Fatal error"): the old no-DLC package left `DLC\dlc2\Language\` alone. The ASI now skips such folders (`IncompleteDlcGuard`).
  - Copy the host's `GRFSFIX_Server\server.log` before it restarts (the run before is kept as `server.prev.log` only if over a minute old).
- English package, 2026-12-05, built 03:59 Mac time. The TestDrop was rebuilt with it, but only the console's text changed. `dist/GRFS-Online-Patch-EN-{NoDLC,WithDLC}(.zip)`:
  - the console's EN / 中文 switch, with the English strings completed;
  - `configs/en/`, the stock English text, `README.txt`;
  - same binaries as the Chinese package, so the two play together.
  It is cross-built and hasn't run on Windows. Watch for Chinese text left in English mode and for the switch overlapping the sidebar title (HISTORY).
- 14th and 15th passes, in the TestDrop built 01:40 Mac time on 2026-12-05 (bridge + ASI; both PCs need it). The bridges send link beats (`GFSH` every 500 ms) and restart a Steam link that carries one way after 2.5 s (`WatchFlows`). The game drops a silent match player after 25 s instead of its own 10 s (`[Online] MatchIdleTimeoutMs`, Lighthouse idle; joins still time out at 10 s). Both ran in report 9 (the user's PC, 49 min with Player_B, no drop): `its bridge sends link beats too`, and `Online: the game set its match idle time-out to 10 s; … after 25 s` at every network start.
  - Untested: Steam never stalled or moved that link (hkg ↔ hkg throughout), so no restart was needed. A restart logs `… restarting the link …`, then `carries again N ms after its restart: <route>`.
  - Watch for `Steam refused N packet(s)`. Read a drop by what came before it:
    - no restart line: the gap wasn't in Steam's link, so look at orbit and the IPC;
    - 10–25 s of silence with the 25 s line logged: something above Lighthouse drops peers (HISTORY);
    - a long cutscene nobody skipped (report 9, HISTORY).
- 12th and 13th passes, in the TestDrops built 23:08 and 23:41 Mac time on 2026-12-04 and in the full packages. They ran on Windows in report 8 (both PCs) and report 9 (the user's): all their ASI lines, no `Online:` warning, Sleep(1) 1.5–1.9 ms, the campaign Gunsmith patched on every AICLASS load, PB off, the DLC guard (23:41 build). News, not looked into: on Player_B's PC the two room switches at start ended in `The game didn't take the cut of its sign-in at 127.0.0.1:21031`. The game logged the XOR'd session (239), then went on with the old one (181). The 12th cuts the game's own network waits (ASI `[Online]`), ends sign-ins on a room switch with a fault CONNECT as soon as the new host is linked, and shortens the bridge's, server's and quazal's waits. The 13th gives each change its own switch: a 1 ms timer (`HighResolutionTimer`), paced PRUDP resends (`ResendCapMs`, with `MaxResends = 0` fitted to the sign-in silence), a 5 s cap on 127.x sign-in connects (`LoopbackConnectMs`), shorter tracking waits (`FastTracking`), the old server dropped 2 s after a room switch (orbit; was up to 20 s), and the campaign Gunsmith unlocked (`[Unlocks]` `UnlockAllCampaignGear`, `ShowHiddenCampaignWeapons`, `UnlockAllCampaignCamo`). Its NAT and friends-gap readings changed nothing (HISTORY). Expected in the next logs:
  - `FutureSoldierFix.log`: 9 `Online:` lines and no `Online: changed N of the game's 9 network waits`, the resend one reading `resent at most 15 times (was 20), 10500-15000 ms in all, fitted to the sign-in silence time-out`; `Online: send n of an unanswered packet waits at least n x 100 ms and at most 1000 ms …`; `Online: the timer runs at 1 ms for this game: a Sleep(1) takes ~1-2 ms (was ~15.6 ms) …` (Windows 11 adds `kept while the window is hidden`; `Windows refused a 1 ms timer` would be news); `Online: a sign-in on 127.x (this PC's server, and every Steam SDR one) gives up connecting after 5000 ms …`; `Online: the tracking sign-in follows OnlineConfig within 1 s …`; on each AICLASS load, `Unlocks: patched 'AICLASS Campaign Gunsmith …'` for the weapon check, attachment, paint and weapon list; `DLC: a DLC folder without a usable archive is skipped instead of crashing the game at …` (plus `DLC: DLC\dlcN has no usable dlcN.big …` for an incomplete one); the two `PunkBuster: turned off its load at …` lines;
  - bridge log: `Valve SDR Relay Network status: up …` soon after start; `Linked to the room's host … ms after joining Steam Lobby …`; `Couldn't reach the room's host … in 10 s` (search) or `in 15 s` (F5/invite) `… hosting instead`; `Auto mode skips N room(s)` at start;
  - `crosscom.log` on a room switch: `… stay there until that server can be reached`, with `2 s at most`, then (at most 2 s later) `cut the game's sign-in at … (session N), so it signs in afresh`. The game's lost-connection screen should follow within a second or two, and going online again signs in on the new room's server. `The game didn't take the cut of its sign-in` means the fault CONNECT doesn't work as read. `Steam's relay network isn't up 25 s …` or `a proxy's virtual network adapter (TUN mode)` when that's the trouble;
  - host `server.log`: `Client … lost N packet(s) for good: telling it its connection is lost` when a game stops acknowledging.
  - Watch for drops the shorter waits might cause (sign-in silence 10 s, login 10 s, OnlineConfig 6 s, server calls 15 s): each is an `[Online]` ini key, and `FastTimeouts = false` brings back the game's own. To rule the 13th pass out: `HighResolutionTimer = false`, `ResendCapMs = 0` (then `MaxResends` falls back to 10), `LoopbackConnectMs = 0`, `FastTracking = false`.
- Still unconfirmed from earlier passes: host `server.log` `game has gone: taken out of N session(s)`, and inviting a friend who left a match without re-adding them (6th).
- Open: LAN switching without a restart (risky); the join lag (judge from the bridge's `link to` lines); a warning when the DX9 exe runs on Windows 7+; the Mac Wine crash (paused); HISTORY "Left for later".

## 7. Reverse-engineering results (`re/`, v1.8, image base 0x400000)
- **What we have (`re/`):** `addresses.tsv` (210 entries across 19 areas, 132 DX9-ported or `AICLASS_PC_F.dll` RVAs), `notes/prudp.md`, `notes/online_waits.md`, `notes/patch_waits.md`, `notes/aiclass.md` (AICLASS singletons, Guerrilla/Horde AI teammates, built-in LAN, game-file optimization audit), `grfsre.py`, and git-ignored disassembly/strings/imports/RTTI dumps in `re/out/{dx11,dx9,aiclass}/` (~455 MB; EXE dumps rebuilt with `grfsre.py build --exe all`). Read `re/README.md` first for the full area index, lookup recipes, open RE leads, and the ASI patching workflow.
- **How to query:** check `re/addresses.tsv` and `re/notes/` first; then run `python3 GRFS_PC_Patch/re/grfsre.py name|dis|func|xref|callers|str|rtti|vt|find|sig <arg> [--exe dx9|all]` (PE-reading commands expect the game EXEs in the parent game install). Never read `out/*/dis.txt` whole. Always record new findings back into `re/addresses.tsv` and `re/notes/`.

| What | DX11 | DX9 | Stock → patched |
| :--- | :--- | :--- | :--- |
| PRUDP `Dispatch`: silently drops a packet whose signature isn't the sender's (`port<<16 \| ip`) | 0x59e500 | 0xad9500 | |
| `AcceptConnect` / ticket check (`0x55c140`): refuses a server-side CONNECT without a valid ticket | 0x597c80; 0x55c140 | 0xad1ef0; 0xa27f90 | why fault CONNECT never reached `HandlePacket` (`0x59dc7d`) |
| `HandlePacket` DISCONNECT without ACK (`0x59deb8`); timer list `(re)schedule` (`0x5916e0`) | 0x59deb8; 0x5916e0 | 0xad8eb8; 0xaca880 | ASI `HonorServerDisconnect` (17th) + `PullTickForward` (18th): cuts sign-ins in 10–16 ms |
| `Fault` / `SetPendingFault` (`[ep+0xc0]`) / `Tick` (silence → `Fault(2)`, PING) | 0x59b610 / 0x59dba0 / 0x59e230 | 0xad6220 / 0xad8ba0 / 0xad9230 | |
| Connection lost → the layer above (a fault looks like a time-out) | 0x595fe0 | 0xacfaf0 | |
| `Resend`; its give-up `cmp edx,[eax+0x28]`; delay ≈ n×1.25×(srtt+4·rttvar) | 0x5a0700; 0x5a075f; 0x597740 | 0xadc0e0; 0xadc13f; 0xad19b0 | 20 → 35 sends for 30 s silence (`MaxResends = 0` fitted) |
| Resend wait stored (ASI mid-hook: ebp = ms, edi = packet, send count u16 at +0xdc); RTT sample ≥ 30 ms | 0x5978a0; 0x59b771 | 0xad1b10; 0xad6381 | n×100 ms ≤ wait ≤ 1 s (`ResendCapMs`) |
| PRUDP thread loop; its 10 ms socket wait (global, read at 0x59ed0a / 0xad9d0a) | 0x59ecb0; 0xe4c63c | 0xad9cb0; 0x13d13ec | a 15.6 ms tick unless `HighResolutionTimer` |
| OnlineConfig lookup (1 found, 2 not loaded, 3 no key); `punch_DetectUrls` wait (needs that key) | 0x55fbb0; 0xa5d110 | 0xa35850; ? | never waits: no such key |
| NAT engine: probe one URL (only with RVCID); `PrepareNATTraversal` step, its probe wait global | 0x5a27e0; 0x5a35b0, 0xe4c648 | 0xadee20; 0xadfe70, 0x13d13f8 | 5000 ms, sign-ins never reach it |
| Login: one try per URL (routing off at 0x56beb6, so `TryConnectViaRouting` 0x5a45e0 never runs); the try's ms loaded in `TryCurrentURL` | 0x56beb6; 0x59f3c0 | 0xa4d176; 0xadac00 | 127.x capped at 5 s (`LoopbackConnectMs`, mid-hook +6) |
| Tracking: no-URL back-off cap (`cmp` in the monitor tick); wait after a failure (`Tracking` ctor); its login's `push 40000` | 0x5a81a4; 0x5a83b9; 0x5a6256 | 0xaea8c4; 0xaeab39; 0xae5c06 | 32 → 1 s; 60 → 10 s; 40 → 10 s (`FastTracking`) |
| DLC scan: folder test (ASI `IncompleteDlcGuard` mid-hook); unchecked open of `<name>.big` (the crash) | 0xc6ed53; 0xc2acbe | 0x43c980; 0x4152db | incomplete folders skipped |
| AICLASS_PC_F.dll RVAs, campaign Gunsmith: weapon check; paint / attachment lock flags; weapon carousel | 0x4058A5; 0x404D60 / 0x404D92; 0x2E420 | (same DLL) | `[Unlocks]` campaign gear keys |
| Sign-in stream silence / keep-alive pushes (`StreamManager` ctor 0x56bdd0 / 0xa4d090) | 0x56be28 / 0x56be4b | 0xa4d0e8 / 0xa4d10b | 60 → 30 s (`SignInSilenceMs`, ≥ `MatchIdleTimeoutMs` + 5 s), 10 → 2 s |
| `SetSilenceTimeout` / `SetKeepAlive`; defaults (20 resends, 5 s, 1 s; P2P keeps them) | 0x5721e0 / 0x5721b0; 0xcfc4b0 | 0xa64500 / 0xa644c0; 0x1155d10 | |
| RMC prepare-call (hooked) / `MakeDeadline` (cdecl; deadline u64 at CallContext+0x68) | 0x56bc60 / 0x577ea0 | 0xa4ce70 / 0xa80b50 | none → 15 s (`CallTimeoutMs`) |
| Login budget `mov [esi+0x8c], 30000`; OnlineConfig time-out global | 0x56558a; 0xe43eec | 0xa40c6a; 0x13c887c | 30 → 10 s; 30 → 6 s |
| QoS probes `push 5000` (×3); public-address tries / spacing | 0x907ee8…; 0x59d417 / 0x59d428 | 0x1034f28…; 0xad8417 / 0xad8428 | 5 → 3 s; 10×250 → 5×200 ms |
| Lighthouse P2P: established-link silence `s+0x38` (`0x5e6575`), handshake `s+0x28` (`0x5ef28c`), send-queue caps (`0xa64026`); host-migration `cmp eax, 10000` | 0x5e6575; 0x5ef28c; 0xa64026; 0xa42799 | 0xb51b75; 0xb5b89c; 0x748628; 0x775b57 | silence 10 → 25 s (`MatchIdleTimeoutMs`, 16th); queue caps scaled (`RaiseMatchBacklog`, 21st); handshake & migration 10 s, left alone |
