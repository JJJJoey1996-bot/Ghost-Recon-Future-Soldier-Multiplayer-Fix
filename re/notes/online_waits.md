# The game's own online waits (above PRUDP)

A read-only sweep of the exe on 2026-12-04 (DX11 first, DX9 ported). Rows are in `re/addresses.tsv`
(areas `rmc`, `login`, `config`, `nat`, `qos`, `hermes`, `lighthouse`, `migration`, `session`). The PRUDP
layer under all of this is in `prudp.md`. "ASI" below means `src/futuresoldierfix/src/dllmain.cpp`
`OnlineWaits()`, switched by `[Online] FastTimeouts` in `FutureSoldierFix.ini`.

## Layout facts worth knowing first

- There is no Net-Z. Matches run on "Lighthouse HM" (classes RSNetwork, RSServer, RSClient, RSConnection,
  RSRNPMultiplexer; code around 0x5df000-0x5ed000) over the Ubisoft UDP transport, port 2346. Sign-in,
  OnlineConfig, friends and match-making are Quazal RMC calls on the sign-in stream (PRUDP).
- DX9 data addresses: `.rdata` VA = file offset + 0x401400, `.data` VA = file offset + 0x401C00
  (DX11: `grfsre.py sections`).

## What the ASI shortens (12th pass)

| Wait | Stock | Where (DX11 / DX9) | Byte pattern (patched part) | ASI key, default |
| :--- | :--- | :--- | :--- | :--- |
| RMC call deadline | none (a call waits forever unless `CallContext+0x68` is set) | prepare-call 0x56bc60 / 0xa4ce70 | `51 56 8B 74 24 10 8B CE E8 ?? ?? ?? ?? 84 C0 75 03 5E 59 C3` (inline hook) | `CallTimeoutMs` 15000 |
| Login budget | 30000 ms, all of it for the one try per URL | `mov [esi+0x8c]` 0x56558a / 0xa40c6a | `C7 86 8C 00 00 00 30 75 00 00` (value at +6) | `LoginTimeoutMs` 10000 |
| OnlineConfig fetch | 30000 ms (a global) | global 0xe43eec / 0x13c887c, read at 0x55cd9a / 0xa2b39a | `89 86 F8 01 00 00 8B 15 ?? ?? ?? ?? 52 8D 44 24 10 50 E8` (global = u32 at +8) | `ConfigTimeoutMs` 6000 |
| Public-URL lookup | 10 tries, 250 ms apart | 0x59d417 / 0xad8417 and 0x59d428 / 0xad8428 | `83 F8 0A 73 1E 8B 4E 44 40 89 46 4C` (+2); `C7 46 20 01 00 00 00 C7 46 24 FA 00 00 00` (+10) | fixed: 5 tries, 200 ms |
| QoS probes | 5000 ms | 0x907ee8, 0x908710, 0x908a41 / 0x1034f28, 0x10357e0, 0x1035b11 | `6A 02 68 88 13 00 00` (value at +3, 3 matches) | `QosTimeoutMs` 3000 |

Plus the PRUDP ones in `prudp.md` (`SignInSilenceMs`, `SignInKeepAliveMs`, `MaxResends`). The ASI finds
`MakeDeadline(Time* out, int ms)` (cdecl; 0x577ea0 / 0xa80b50) through the call after
`68 40 9C 00 00 50 E8` (the tracking re-login's 40000 ms) and logs one `Online:` line per change, warning
when it made fewer than 9.

## RMC calls

- `CheckExpiredCalls` runs every 100 ms (0x59cd8e) and fails a call with Core::Timeout 0x8001000b only when
  its deadline (u64 at CallContext+0x68) is set (0x595f26-0x595fa3).
- Only two places ever set one: the tracking re-login (0x5a6240, 40000 ms, backing off from 250 ms to 60 s)
  and TicketManager (0x565f60; its ctor also makes a 30000 ms deadline at 0x565183, purpose unknown). Every
  other call (278 callers of prepare-call) had none: on a server that stopped answering it waited until the
  PRUDP connection itself was declared lost (60-70 s stock). The hook gives each such call `CallTimeoutMs`.

## Login and OnlineConfig

- `JobConnectEndPoint` splits the login budget (0x5a4a4d-0x5a4a75): (deadline - now) / (URLs x techniques),
  worked out once. There is one technique (routing is off, 0x56beb6), so with one URL the one try gets all of
  it: 30 s stock, 10 s now. A failed connect ends the login job (no retry). Don't NOP the divide `0F AF FD 83
  C4 08 33 D2 F7 F7 5F 89 86 90 00 00 00` (0x5a4a6a / 0xae147a). Read wrong as "URLs x 2" until the 13th pass. `JobConnectSecureEndPoint` reads the same +0x8c (0x55c800, inferred).
- OnlineConfig: the only reader of the global is the `JobPopulateConfig` ctor (0x55cda0); the time-out fires
  at 0x566b80. The exe looks up just one key, `SandboxUrl` (string 0xd202d4, initializer 0xcfb7a0).

## NAT, public address, QoS

- `JobGetPublicURL` step 0x59d370 (the 10 x 250 ms above). `JobWaitForProbes` 0x59d480 polls every 50 ms
  (0x59d5cc / 0xad85cc); its deadline comes from the caller.
- A QoS time-out is tolerated (0x9087e1), so a shorter one costs nothing but a missing ping figure.
- NAT discovery retries every 2000 ms (0xa64627 / 0x74930d) in the background: left alone.
- Probe-call time-outs not yet identified: 0xa432e7, 0xa4cc34, 0xa4d11e, 0xa54680, 0xa576a4, 0xa61b4c,
  0xa63b67, 0xa6446c, 0xa6452e, 0xa64598, 0xa64641.

## Lighthouse (match transport): the silence limit raised (16th pass), the rest left alone

Read again in the 16th pass (2026-12-05), after report 10. The 15th pass had `+0x28` and `+0x38` swapped:
it raised the handshake limit, and the silence limit that drops a quiet player stayed at 10 s.

- Settings ctor 0x5dafc0 / 0xb46740, pattern `55 8B EC 51 89 4D FC B8 00 04 00 00 8B 4D FC 66 89 41 04 8B 55
  FC C7 42 10 96 00 00 00`. Defaults: +0x1c = 1000 (handshake resend), +0x20 = 10000, +0x28 = 5, +0x38 = 30000.
- `NET_Manager_LHHM` 0xa63f80 applies them (0xa633e0 / 0x747650): s+0x38 = g_ms, s+0x28 = g_ms / 1000,
  s+0x14 = 2, with g_ms = 10000 at 0xee71d8 / 0x13b9218. Only the apply reads g_ms (0xa633e1). Apply patterns:
  DX11 `56 8B 35 ?? ?? ?? ?? B8 D3 4D 62 10 F7 E6 8B 81 ?? ?? ?? ?? C1 EA 06 89`, DX9 `B8 D3 4D 62 10 F7 25
  ?? ?? ?? ?? 8B 81 30 0E 00 00 C1 EA 06 89 50 28`.
- g_ms setters: DX11 0xb68aa0 (script native 0x6ca, registered at 0xbabd05), 0xa56120
  (SES_cl_Manager_LHHM slot 7), 0xc53600; DX9 0x73d180, 0x73d2d0. Setter pattern `8B 0D ?? ?? ?? ?? 8B 44
  24 04 A3 ?? ?? ?? ?? 85 C9 74 ?? 8B 11 8B 42 38 FF E0` (global = u32 at +11). Each tail-calls the apply,
  so game data may change both limits.
- The multiplexer reaches the same settings object (`Mux+4`, set at 0x5df066 -> 0x5e5584). There is one
  Win32NetworkInfo, created at 0xa6400b.
- **Silence limit, s+0x38 (ms).** The multiplexer tick 0x5e64d0 closes an established slot (state 2, flags & 2,
  not flags & 1) when `GetTickCount() - lastRecv >= s+0x38`: 0x5e6575-0x5e65ff / 0xb51b75, then 0x5e7290
  (state 0x100, timed out).
  - lastRecv is slot+0xc0 (`Mux+0x1192c + i*0xc8`). Every message taken in refreshes it (0x5ee57a, 0x5ee476).
  - The check is in ms, not 1 s steps. It covers the joiner's slot for the host and the host's slot for each
    joiner (peer addresses are built with flags 2 at 0xa5349e, 0x476d84).
  - It was read as a "connect time-out" until the 16th pass.
- **Handshake limit, s+0x28 (s).**
  - 0x5ef28c / 0xb5b89c times only slots in states 8/0x10: `_time64 - slot+0xb8 >= s+0x28`. slot+0xb8 is
    set once, at the first packet (0x5eeba1) or the join (0x5efe03).
  - RSClient::Update 0x5e3880 waits as long for the host to accept a join (0x5e396f / 0xb4ebaf).
- State table 0xd2f3b8, mapping 0x5e0b70: 4 pending, 8 / 0x10 handshake, 2 established; 0x20 dropped, 0x80
  closed by the peer, 0x100 timed out. A normal leave sends close packets (types 5 and 7), which end the slot
  at once.
- ASI `[Online] MatchIdleTimeoutMs` (default 25000, 5000-60000 ms; 0 = off), 16th pass: a mid-hook after
  the silence check's `mov eax, [edx+0x38]`.
  - Pattern `8B 8D EC FE FF FF 8B 51 04 8B 42 38 89 45 BC`, +12: one match in each exe, and nothing jumps
    into the 6 relocated bytes.
  - It raises eax and never lowers a longer value. The handshake and join limits keep the game's 10 s.
- Next limits to watch:
  - 64 or more unacknowledged reliable messages to a peer, plus one more send refused, set the slot's drop
    flag (+0xb1). The next group tick (0x5ef1d9) drops the peer at once: `cmp eax, 0x40` at 0x5e77c1 /
    0xb52de1. A long stall could hit this before 25 s. 0x5ed5cc refuses sends at the same 64, so it likely
    bounds a buffer: leave it.
  - An idle established link seems to send an ACK only every s+0x20 = 10000 ms (0x5edb02, inferred).
- Nothing else found above the transport reacts to about 10 s of host silence.
  - The other 10000 constants: 0xa4279f host migration, 0xa53c6c a 16-entry counter's expiry, 0xa58e2b
    upkeep, 0xa6bace a Hermes retry, 0xa66b21 an event ID, 0xa6c9ed / 0xa6ccf1 unrelated, 0x5defb5 a port-bind
    loop.
  - The in-match LeaveSession goes through `NET_cl_HermesWrapperImpl::vf27` (0xa4c5b0). The chain from the
    slot's close to it isn't traced.

## Host migration: left alone

- The new host waits up to 10000 ms for the others (0xa42780; `cmp eax, 0x2710` at 0xa42799 / 0x775b57,
  pattern `2B 85 00 35 00 00 3D 10 27 00 00 76`, value at +7) and finishes at once when all have returned.
- A 4000 ms timer, pattern `2B 86 08 35 00 00 3D A0 0F 00 00 76` (3 matches): leave it.
- Upkeep calls 0xa55240 / 0xa56b00 (from 0xa58e2b / 0xa58e79; DX9 0x763dea / 0x763e2a), every 10 s / 5 s:
  purpose not determined.

## Hermes tasks, leaving, logout

- The Hermes task time-out ("task cancelled because timeout after %d seconds", logged at 0x8b5664) is
  effectively off: its setter 0x902540 is reached only from SimpleTaskSpawner 0x9023a0. The task loop sleeps
  1 ms (0x8c1f90).
- `TaskRDV2_LeaveSession` (0x9043a0, 0x904420, 0x904570) has no time-out of its own and counts 0x8012000a as
  success; it ends when its RMC call does, which the call deadline now bounds.
- Logout: `WaitForStreamManagerTermination` 0x563dd0 polls every 50 ms with no time-out (0x563dde /
  0xa3f2ce); it ends when the PRUDP connections close.

## Read in the 13th pass (2026-12-04)

Rows in `re/addresses.tsv` (areas `nat`, `qos`, `login`, `tracking`, `hermes`, `prudp`).

- Timer: the exe never calls `timeBeginPeriod` (binkw32 does, only while a video plays), so since Windows 10 2004
  every wait in its network code lasts at least a 15.6 ms tick: the PRUDP thread's 10 ms socket wait (0x59ed0a,
  global 0xe4c63c; it runs resends, pings and the call expiry), the probe poll (50 ms), Hermes' wait-for-task loop
  (0x8b5330, Sleep(1)) and thread joins (0x8c1f60; the "task loop" at 0x8c1f90 noted before is this join). ASI
  `HighResolutionTimer`: `timeBeginPeriod(1)`, and on Windows 11 the opt-out from the timer throttling of a hidden
  window.
- `punch_DetectUrls` (0xa5d110): its 5 s Sleep(100) loop runs only when the OnlineConfig key `punch_DetectUrls`
  lists 2 or more URLs (lookup 0x55fbb0 must return 1). The server's OnlineConfig has no such key: it returns at
  once. Nothing to cut.
- Public-address lookup (`JobGetPublicURL`): its answer is the public station URL the game registers and other games
  reach it at, so it can't be skipped; it ends at the first answer, which the orbit rewrites to the virtual IP. Left
  at the 12th pass's 5 x 200 ms. While the bridge has no virtual IP yet the orbit drops the answers, and the lookup
  then fails after about 1 s (error 0x80010004); what the game registers after that wasn't read.
- QoS and the preferred URL: the Hermes tasks call `ProbeURLs(context, urls, ms, tries)` (0x599b30) with 5000 ms
  (now `QosTimeoutMs`) and 2 tries. `JobWaitForProbes` ends at the first answer (0x59d508); a time-out is tolerated.
  The result is the ping column and the URL the game connects to. With a peer's URLs (they carry RVCID) the NAT
  engine also asks the server for `RequestProbeInitiationExt`, and the server has the other game probe back. In the
  report logs both games' probes cross within the same millisecond; the joiner's `AcceptInvitation` follows about
  0.5 s after the request on the VM's server. Skipping the initiation saves nothing on a working link, and answering
  at once would pick a URL unchecked: left alone.
- NAT traversal engine (vtable 0xd29708): slot 1 (0x590130) takes a URL list, slot 2 (0x5a27e0) probes only a URL
  with RVCID. `JobConnectEndPoint::PrepareNATTraversal` (step 0x5a35b0) runs for a URL that isn't taken as local
  (0x596b70) while trying directly; if probes started, it waits for them up to 5000 ms (0xe4c648) in GetPreferredURL.
  Sign-in URLs have no RVCID, so a sign-in never waits there.
- Login techniques: `JobConnectEndPoint` (ctor 0x5a4810) knows two, `TryDirectConnect` (0x5a44d0) and
  `TryConnectViaRouting` (0x5a45e0), switched by its ConnectionManager's +0xd4 / +0xd5 ([job+0x84], ctor 0x599850).
  The game builds one ConnectionManager, with routing off (StreamManager, `push 0; push 1; push 2` at 0x56beb6 /
  0xa4d176), so only the direct try runs and it gets the whole login budget (10 s). `PrepareNATTraversal` is
  neither. The try's ms are loaded at 0x59f3c0 / 0xadac00 and passed to the CONNECT; Resend gives up at the first
  resend past that deadline. ASI `LoopbackConnectMs` (5000) caps the try for a 127.x URL (this PC's server and
  every Steam SDR sign-in): a server that isn't up is reported after about 5-6 s instead of 10-11 s.
- Tracking: `JobTrackingMonitor` (tick 0x5a8190) signs the anonymous principal 4369 in on its own connections
  (0x5a6240) once OnlineConfig gives it a URL (`TrackingSandboxURL`, else `SandboxUrl`; 0x5a7f70). Until then its
  tick doubles from 250 ms up to 32 s, which is why a joiner's tracking sign-in came 6.6 s after its account sign-in
  (report of 2026-12-05 00:27). The account sign-in never waits on it: its calls run alongside, and the online menu
  loaded about 0.7 s after going online whether tracking had signed in or not. Its `SendTags` (GAME_START, ...) are
  what the server logs of a match, so it is kept, with shorter waits (ASI `FastTracking`): the no-URL back-off
  stops at 1 s (cmp at 0x5a81a4 / 0xaea8c4), a failed try waits 10 s (60 s, `Quazal::Tracking` ctor 0x5a83b9 /
  0xaeab39) and its login call 10 s (40 s, 0x5a6256 / 0xae5c06).
- The 0.59 s after `UbiFriends.GetRelationshipsList` (`patch_waits.md`): `TaskComposite_RetrieveFriendList`
  (0x8cc270) starts each step (friends, Ubi friends, blacklist = `GetDetailedList`) from its next `opRunning`, with
  no timer of its own; the same gap was 0.09-0.10 s on both games in the 2026-12-05 report. Not a fixed wait.
- Resend pacing: `prudp.md` (ASI `ResendCapMs`).

## Candidates left

- The PRUDP thread's 10 ms socket wait (0xe4c63c, DX9 0x13d13ec): if sends go out only from its loop, a shorter wait
  would cut each call's send latency. Not read yet.
- Not identified yet: the 11 probe-call time-outs listed above, host migration's 4000 ms timer, and the 10 s / 5 s
  session upkeep calls.
