# re/: Reverse-Engineering Results & Guide (Future Soldier PC v1.8)

This directory is the canonical reverse-engineering knowledge base for **Tom Clancy's Ghost Recon: Future Soldier (PC v1.8, Ubisoft-signed Uplay EXEs)**. Everything discovered about `Future Soldier DX11.exe`, `Future Soldier DX9.exe`, and `AICLASS_PC_F.dll` is indexed here so future sessions can query and build on it instead of re-deriving addresses from scratch.

Both game EXEs are 32-bit x86 PEs with image base `0x400000`. Players run `Future Soldier DX11.exe`; `Future Soldier DX9.exe` is ported where patches apply (the ASI scans both by byte pattern). `AICLASS_PC_F.dll` is shared by both EXEs (image base `0x10000000`, relocated at runtime, so its entries are recorded as `AICLASS+0x...` RVAs).

---

## 1. What We Have (Inventory)

### Tracked files (source of truth)

| Path | What it holds |
| :--- | :--- |
| `addresses.tsv` | Hand-maintained table of **210 known entries** across **19 areas** (`89` functions, `55` code sites, `19` constants, `14` struct fields, `16` globals, `17` vtables; **132** already DX9-ported or shared `AICLASS_PC_F.dll` RVAs). Also feeds `grfsre.py`'s inline disassembly annotations. |
| `grfsre.py` | Command-line query and signature tool over `llvm-objdump` disassembly, strings, imports, and MSVC RTTI dumps. |
| `notes/prudp.md` | Deep dive on the game's **Quazal OSDK 1.3.14 PRUDP** stack (V0 packet layout, checksum `0xE3`, receive/accept path, ticket check at `0x55c140`, endpoint states, faults, timers, resend pacing, and how `HonorServerDisconnect` + `PullTickForward` cut a sign-in in 10–16 ms). |
| `notes/online_waits.md` | Deep dive on all **online waits above PRUDP**: RMC call deadlines, login budget & `LoopbackConnectMs`, OnlineConfig, public-URL lookup, NAT traversal, QoS probes, **Lighthouse HM** match transport (silence limit `s+0x38`, handshake limit `s+0x28`, send-queue caps), host migration, tracking sign-in, and Hermes tasks. |
| `notes/patch_waits.md` | Pre-12th-pass audit of the patch's own waits (`orbit`, `steam_bridge`, `crosscom-server`) with measured Unix-timestamp timelines from test logs. Kept as a baseline reference for timelines and cleared waits. |
| `notes/aiclass.md` | Deep dive on `AICLASS_PC_F.dll` (120 manager singletons, `AI_TeamMateManager`, `cFactionManager`, `cHordePerksManager`, Guerrilla AI teammate leads), built-in native LAN (`RSGameFinder*`), and the full PC v1.8 game-directory optimization audit. |

### Generated dumps (`out/`, git-ignored, ~455 MB total)

Built from your own v1.8 game EXEs via `grfsre.py build --exe all` (plus `out/aiclass/` for `AICLASS_PC_F.dll`):

| File | DX11 (`out/dx11/`) | DX9 (`out/dx9/`) | AICLASS (`out/aiclass/`) | Format / Purpose |
| :--- | :--- | :--- | :--- | :--- |
| `dis.txt` | 118.9 MB | 182.2 MB | 75.0 MB | Full `.text` disassembly (`llvm-objdump`, Intel syntax). **Never read whole** — always query via index. |
| `dis.idx` | 24.5 MB | 41.0 MB | 2,141,516 insns | Binary VA → file-offset index used by `dis` and `func`. |
| `strings.tsv` | 45,885 rows | 49,747 rows | 33,987 rows | `va section kind string` (`a` = ASCII, `u` = UTF-16LE). |
| `imports.tsv` | 708 rows | 762 rows | `iat_va dll name` (`#N` = import by ordinal). |
| `rtti.tsv` | 1,725 vtables | 2,020 vtables | `class vtable nfuncs this_off col type_descriptor bases` (MSVC RTTI). |
| `vfuncs.tsv` | 6,090 entries | 9,088 entries | `func_va names` (`Class::vfN`), used to annotate `dis`/`func`. |

### Coverage by area in `addresses.tsv`

| Area | Rows | What is mapped | Deep notes |
| :--- | ---: | :--- | :--- |
| `prudp` | 87 | `PRUDPStream::Dispatch`, `HandlePacket`, `AcceptConnect`, `ConnectionManager` ticket check, `Fault`, `Tick`, timer list `(re)schedule`, `Resend`, RTT estimator, Winsock loop, endpoint struct fields | `notes/prudp.md` |
| `nat` | 18 | `NATTraversalEngine`, `PrepareNATTraversal`, `JobGetPublicURL`, `JobWaitForProbes`, `punch_DetectUrls`, `RVCID` handling | `notes/online_waits.md` |
| `login` | 15 | `BackEndServices` login budget, `ConnectionManager` ctor (routing off), `JobConnectEndPoint`, `TryCurrentURL` (`LoopbackConnectMs`), `StationURL` parser | `notes/online_waits.md` |
| `lighthouse` | 22 | Match transport (`NET_Manager_LHHM`, `RSServer`, `RSClient`, `RSRNPMultiplexer`, `RSGameFinderClient/Server`, `NET_cl_Server_LHHM/Local`, `SES_cl_Manager_LHHM/Local`, `REL_cl_Manager`, mode switch `0xa6fa40`): silence check `s+0x38`, handshake `s+0x28`, reliable limit `64`, send-queue byte caps, peer version blob | `notes/online_waits.md`, `notes/aiclass.md` |
| `ai` | 10 | EXE → `AICLASS_PC_F.dll` AI API binding table (`0xbb006b`), network version (`12`), `AI_TeamMateManager`, `cFactionManager`, `cHordePerksManager`, `cAdversarialManager`, `cNMEManager`, `CharacterID` enum | `notes/aiclass.md` |
| `unlocks` | 10 | `AICLASS_PC_F.dll` campaign unlock singleton/builder, Campaign Gunsmith vtable, weapon/attachment/paint lock checks, carousel builder | `addresses.tsv` + `src/unlocks.cpp` |
| `tracking` | 9 | `Quazal::Tracking` ctor, `JobTrackingMonitor` backoff & tick, anonymous principal `4369` login | `notes/online_waits.md` |
| `rmc` | 7 | RMC prepare-call hook (`CallTimeoutMs`), `MakeDeadline`, `CallContext+0x68`, `CheckExpiredCalls` | `notes/online_waits.md` |
| `hermes` | 7 | Hermes task timeout (off), `TaskRDV2_LeaveSession`, `WaitForStreamManagerTermination`, `Sleep(1)` loops, `TaskComposite_RetrieveFriendList` | `notes/online_waits.md` |
| `dlc` | 5 | `BIG_cl_DLCEnumerator` (`IncompleteDlcGuard`), unchecked `<name>.big` open crash, Yeti crash handler | `addresses.tsv` + `docs/HISTORY.md` |
| `config` | 4 | OnlineConfig timeout global, `OnlineConfig` key lookup (`SandboxUrl`, `TrackingSandboxURL`, `punch_DetectUrls`) | `notes/online_waits.md` |
| `qos` | 4 | `ProbeURLs`, `TaskRDV2_QoS`, `TaskRDV2_QoSForPeers`, `GetPreferredURL` probe timeouts | `notes/online_waits.md` |
| `pb` | 2 | PunkBuster server (`pbsv.dll`) and client (`pbcl.dll`) enable/load sites | `docs/HISTORY.md` (10th pass) |
| `migration` | 2 | New-host wait (`10000 ms`) and `4000 ms` timer | `notes/online_waits.md` |
| `session` | 2 | Session upkeep (`10 s / 5 s`), game invite message & `sendGameInvite` | `notes/online_waits.md` |
| `input` | 2 | `INP_cl_SimulatedInputManager<INP_cl_InputManager_PC>` (6 simulated input slots at `+0x118`, `vf3` axis/input writer) | `addresses.tsv` |
| `nav` | 2 | `nav::TaskPathFind`, `NAV_cl_CoverObject`, `WAY_cl_Waypoint`, `SKE_cl_AIController` | `addresses.tsv` |
| `physics` | 1 | `moQueryRayCast` native raycast query | `addresses.tsv` |
| `misc` | 1 | Once-init spin lock `Sleep(1000)` | `addresses.tsv` |

---

## 2. How to Find What You Need

### Running `grfsre.py`

> **Path note:** `grfsre.py` resolves the game install folder as `Path(__file__).resolve().parent.parent.parent` (for `Future Soldier DX11.exe`, `Future Soldier DX9.exe`, and `_MacDev/llvm/bin/llvm-objdump`). Commands that inspect raw PE bytes (`build`, `sections`, `bytes`, `vt`, `find`, `sig`) expect to run from `<game_install>/GRFS_PC_Patch/re/grfsre.py`. In a standalone repo checkout without game EXEs, you can still search `addresses.tsv`, `notes/*.md`, and `out/{dx11,dx9}/*.tsv` directly with `grep`/`rg`.

In zsh, define a helper function (not a variable):

```bash
R() { python3 GRFS_PC_Patch/re/grfsre.py "$@"; }
```

Default target is `--exe dx11`; pass `--exe dx9` or `--exe all` as needed. Addresses are hex VAs (`0x` optional).

| Command | What it does |
| :--- | :--- |
| `build [--force] [--exe all]` | Generates `out/<exe>/` (`dis.txt`, `dis.idx`, `strings.tsv`, `imports.tsv`, `rtti.tsv`, `vfuncs.tsv`). Takes a few minutes on macOS using `_MacDev/llvm/bin/llvm-objdump`. |
| `sections` | Prints PE section table, image base, characteristics, and LAA flag. |
| `name VA` | Shows everything known about `VA` (`addresses.tsv`, RTTI, strings, imports). |
| `dis VA [-n N]` | Prints `N` (default 40) instructions from `VA`, annotated with `addresses.tsv` names, imports, strings, and vfuncs. |
| `func VA` | Disassembles one function from `VA` to its terminating `ret`. |
| `xref VA [-n N]` | Lists `.text` instructions mentioning `VA` (immediates, globals, calls, jumps). |
| `callers VA [-n N]` | Lists `call`/`jmp` sites targeting `VA`. |
| `str REGEX [--xref]` | Searches `strings.tsv` (ASCII & UTF-16) and optionally lists code references. |
| `rtti REGEX` | Searches MSVC RTTI classes (`vtable`, func count, `this` offset, base classes). |
| `vt VA [-n N]` | Dumps a vtable's function pointers and first instruction per slot. |
| `bytes VA [-n N]` | Dumps raw bytes at `VA`. |
| `find "8B 0D ?? ??"` | Searches `.text` for a hex pattern with `??` wildcards across EXEs. |
| `sig VA [-n N]` | Builds a wildcarded byte pattern for `N` instructions at `VA` and tests matches in both DX11 and DX9. |

### Lookup recipes ("How do I find X?")

1. **Check existing results first:** `grep -i <keyword> re/addresses.tsv re/notes/*.md` before running any disassembly.
2. **Start from an error message, log line, or INI/config key:**
   ```bash
   R str "PB Error|OnlineConfig|punch_" --xref
   R func <caller_va>
   ```
3. **Start from a subsystem or C++ class name:**
   ```bash
   R rtti "PRUDP|Lighthouse|RSClient|ConnectionManager|DLCEnumerator"
   R vt <vtable_va>
   ```
4. **Trace a known global or function up/down the call stack:**
   ```bash
   R name 0x59e500
   R callers 0x59e500
   R xref 0xee71d8
   ```
5. **Port a DX11 address to DX9:**
   ```bash
   R sig <dx11_va> -n 12 --exe all
   ```
   Adjust `-n` until the pattern matches **once** in DX11 and **once** in DX9 (or the exact expected count).
6. **Investigate `AICLASS_PC_F.dll`:**
   - `grfsre.py` indexes the two main EXEs, not `AICLASS_PC_F.dll`.
   - EXE ↔ AICLASS bindings are registered as `{u16 id, u32 func}` pairs at `0xbb006b` (DX11); in `AICLASS_PC_F.dll`, `[api + id*4]` calls that EXE binding.
   - All verified AICLASS RVAs live in `addresses.tsv` (area `unlocks`) and `GRFS_PC_Patch/src/futuresoldierfix/src/unlocks.cpp`.

---

## 3. What You Can Do With It

### Proven capabilities already built on `re/`

- **Modernize online timeouts & responsiveness (`[Online]` in `FutureSoldierFix.ini`):** shorten sign-in keep-alive, login budget, OnlineConfig timeout, public-URL lookup, QoS probes, tracking backoff, and RMC call deadlines; pace PRUDP resends (`ResendCapMs`); cap 127.x loopback connects (`LoopbackConnectMs`); raise Windows timer resolution (`HighResolutionTimer`).
- **Make room switches & disconnects instant:** hook `PRUDPEndPoint::HandlePacket` DISCONNECT-without-ACK (`0x59deb8`) via `HonorServerDisconnect` and reschedule the keep-alive PING via `PullTickForward` (`0x5916e0`) so the game drops a stale sign-in in 10–16 ms instead of hanging 60–70 s.
- **Prevent mid-match drops over relayed links:** raise Lighthouse's established-link silence limit (`s+0x38` at `0x5e6575`, `MatchIdleTimeoutMs`) and scale its send-queue byte caps (`0xa64026`, `RaiseMatchBacklog`) without touching the 10 s join handshake (`s+0x28`).
- **Unlock game content cleanly without touching save files:** patch `AICLASS_PC_F.dll` campaign/MP/Guerrilla unlock checks (`unlocks.cpp`) and re-apply automatically on every `AICLASS_PC_F.dll` reload.
- **Eliminate stock-game crashes & broken legacy middleware:** disable PunkBuster DLL loads (`[PunkBuster] Disable`) and guard incomplete `DLC\` folders (`IncompleteDlcGuard` at `0xc6ed53`).
- **Diagnose player logs with certainty:** map symptoms in `crosscom.log`, `FutureSoldierFix.log`, `FutureSoldierFix_Steam.log`, and `server.log` directly to the game's exact PRUDP/Lighthouse state transitions instead of guessing.

### Open reverse-engineering leads (next targets)

- **Unported DX9 rows:** 65 rows in `addresses.tsv` still have `?` in the `dx9` column; most can be ported in seconds with `grfsre.py sig`.
- **PRUDP 10 ms socket wait (`0xe4c63c` / DX9 `0x13d13ec`):** check whether outbound packets flush only from the PRUDP thread loop (`0x59ecb0`); if so, lowering it could cut per-call send latency.
- **Unidentified probe-call timeouts:** 11 sites listed in `notes/online_waits.md` (`0xa432e7` through `0xa64641`).
- **Host migration & session upkeep:** purpose of the `4000 ms` migration timer (`2B 86 08 35 00 00 3D A0 0F 00 00 76`) and the `10 s / 5 s` upkeep calls (`0xa55240` / `0xa56b00`).
- **Lighthouse close → `LeaveSession` chain:** trace how a closed Lighthouse slot (`0x5e7290` / `0x5efce0`) triggers `NET_cl_HermesWrapperImpl::vf27` (`0xa4c5b0`).

---

## 4. How You Should Work (Workflow & Conventions)

### Turning an RE finding into an ASI patch

1. **Locate & verify behavior** in DX11 using `grfsre.py` (`str`/`rtti`/`func`/`xref`). Confirm all callers, edge cases, and whether game data or scripts can overwrite the value at runtime.
2. **Generate a unique dual-EXE signature:** run `grfsre.py sig <dx11_va> -n 12 --exe all` until the pattern matches cleanly in both `DX11` and `DX9` (verify with `grfsre.py find`). For mid-hooks, verify no branch jumps into the relocated bytes.
3. **Implement safely in `GRFS_PC_Patch/src/futuresoldierfix/src/`:**
   - Scan with `Memory::PatternScan` (or `PatternScanAll`), verify the stock bytes before modifying, and patch with `Memory::PatchBytes` or a SafetyHook inline/mid-hook (`OnlineWaits()` and `PunkBuster()` in `dllmain.cpp` are the templates).
   - Add an INI toggle/value in **both** `GRFS_PC_Patch/configs/FutureSoldierFix.ini` and `GRFS_PC_Patch/configs/en/FutureSoldierFix.ini` (they must stay in sync for `package_full.sh --english`).
   - Emit one clear log line per applied change in `FutureSoldierFix.log`, plus a warning if the scan count is unexpected.
4. **Record what you learned:**
   - Add or update rows in `re/addresses.tsv` (include the byte pattern and pass number in `note`).
   - Update `re/notes/prudp.md` or `re/notes/online_waits.md` if the finding changes how a subsystem is understood.
   - Update the summary table in `CLAUDE.md` §7 and append the pass summary to `GRFS_PC_Patch/docs/HISTORY.md`.

### `addresses.tsv` conventions

- Tab-separated columns: `area`, `name`, `kind`, `dx11`, `dx9`, `value`, `note`. Comment lines start with `#`.
- `kind` values: `func` (function start), `code` (instruction inside a function), `const` (immediate constant; `value` holds stock value), `vtable`, `data` (global), `field` (struct offset; `dx11` holds `+0x..`, `dx9` empty).
- `dx9` = `?` means not ported yet. For `AICLASS_PC_F.dll`, put `AICLASS+0x<rva>` in both `dx11` and `dx9`.
- Keep **one row per address** — the `name` column is printed verbatim by `dis` and `func` after `;`.
- Record partial findings too (mark as `"inferred"` or `"purpose not determined"` rather than losing them).

### Guardrails

- **Never read `out/*/dis.txt` whole** (119–182 MB); always use `grfsre.py dis/func/xref/callers`.
- **Never commit `re/out/` or game binaries** (`*.exe`, `*.dll`, `*.big`).
- **Keep mirrors in sync:** if you update `addresses.tsv` or `notes/` in the game install's `GRFS_PC_Patch/re/`, sync them to this repository's `re/` (and vice versa).
