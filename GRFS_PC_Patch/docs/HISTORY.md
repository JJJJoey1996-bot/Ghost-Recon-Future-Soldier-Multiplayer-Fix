# GRFS PC Patch — fix history (AI notes)

Moved out of `AGENTS.md` (its old section 9) on 2026-12-03 so the auto-loaded spec stays small. Oldest first. Each fix round appends at most ~10 lines: what the report showed, the cause, what changed, what is still unverified.

## 2026-12-03, Mac session (review round + five Steam SDR passes)

Fixed (cross-built on the Mac, smoke-tested under Wine DX9, not yet run on Windows):
- `lan.rs`: the LAN IP skips proxy TUN fake IPs (`198.18.0.0/15`) and falls back to the best adapter from `GetAdaptersAddresses` (has a gateway, private, 192.168 > 10 > 172.16); detection runs on the discovery thread, not in `DllMain`; beacons carry a per-process tag so a PC knows its own; Winsock is started before the raw socket.
- `steam_sdr.rs`: embedded-server supervisors serialised by the mutex `Local\GRFSFIX_LocalServer` (the game relaunches itself), 10 s READY wait, kill without blocking, `local_vip()` lock-free.
- Overlay: settings files rewritten in their own encoding (UTF-8 with or without BOM, or byte for byte when not UTF-8) through a temp file and a rename, where a non-UTF-8 file read as empty and was rewritten with only the changed keys; TOML strings escaped (`toml_str`); LAN Join refuses a host with the saved username; a caught panic releases the imgui cursor and the Triton input mask; the buffered Triton key filter drops presses only (a dropped release left keys held); firewall hint lists UDP 21091.
- hudhook: see `vendor/hudhook/PATCHES.md`.
- ASI: HID slots no longer move with reads in flight (heap corruption when a controller was plugged in) and are freed only after the cancelled read completes; AICLASS is referenced (`GetModuleHandleExW`) while it's read or patched; inline hooks (`LoadLibrary*`, `D3D11CreateDevice`, Bink) are enabled only once stored in their globals; `DLL_PROCESS_DETACH` at process exit does nothing; spdlog sink `_mt`; CPU affinity chosen within the process's own mask; INI booleans parsed as the overlay does; config/log names from the `FIX_NAME` literal (clang-cl initialised the inline `sFixName` after them).
- Cutscene sync: the co-op role is read in the DX9 exe too (same function at `0x5572D0`, mode object `0x0149EE60`, `SES_cl_Manager_LHHM` vtable `0x011F1DB4`); a skip goes to `255.255.255.255` and to each adapter's subnet broadcast (not the TUN, not `GRFS-SDR`), read at send time.
- Steam bridge: log appended and shared, lines prefixed with the PID; no friend account provisioned for a name or password a command line can't carry.

Steam SDR transport, fixed in a second pass (cross-built only: needs two Windows PCs running Steam to test):
- The game sends with overlapped `WSASendTo` (DX11 `0x5739EB`, DX9 `0xA7101B`; an event, no completion routine, polled with `WSAGetOverlappedResult`), so SDR never carried its traffic. `peers.rs` now routes every send through `route_tx` too; an overlapped send that went to the bridge completes the game's OVERLAPPED by sending a constant 5-byte `GFS1` no-op from the game's socket to the bridge, so no buffer has to outlive the call.
- Game peer ports `2346..=2361` (Windows played on 2347). Sockets are made non-inheritable on `bind` (`SetHandleInformation`), so a child process can't keep the port after the game closes it; `SIO_UDP_CONNRESET`/`NETRESET` are off on game peer sockets.
- Received frames: one loopback inject socket per sender (64 at most), the source rewritten statelessly in `recvfrom`/`WSARecvFrom`/`WSAGetOverlappedResult`; injected only to game peer ports, 21091 or ports the game has sent from; deduped per sender. The module's own IPC skips the hooks (thread-local flag).
- Bridge supervised: restarted when it exits or goes quiet (30 s before its first HELLO, 10 s after), backoff 2 s doubling to 30 s; a restart rejoins the lobby (hosts again if it owned it). One shared Kill-On-Close job.
- On a joiner, loopback from a game peer socket to the host's server ports goes to the host's machine (see the fourth pass); to anything else it's dropped (see the fifth pass). Sequence numbers: the game's in the low half, the bridge's proxy in the high half, both seeded randomly. The username is the one the game started with (a name saved in the overlay applies after a restart). HTTP replies are kept only while their request waits; the bridge gets `--http-port`. Adapter hooks, the HTTP router and seeding run on the SDR thread, not in `DllMain`.
- `steam_bridge.cpp`: P2P sessions, data and control only with lobby members (Steam's member list, cached, a stranger re-checked once a second at most); departed members forgotten; OnlineConfig requests served only while hosting, 4 accounts per member at most, and answers taken only from the lobby owner; a failed local OnlineConfig fetch sends nothing; passwords up to 79 bytes; stale `LobbyCreated`/`LobbyEnter` results left (not the lobby a double-clicked Join is entering); PEER_ADD only for new peers; proxy traffic deduped. ICE stays on (Steam may share IPs with lobby members).
- Not done: waking the bridge's poll loop with `WSAEventSelect` (risk of a busy spin for little gain).

Third pass (cross-built only, not yet run on Windows):
- Radmin VPN / Hamachi LAN play. Their addresses (`26.0.0.0/8`, `25.0.0.0/8`) are public ones, so a launcher-hosted LAN server (`public_address = "127.0.0.1"`, `answer_as_reached`) answered such a client with `127.0.0.1` for its sign-in and secure servers and never LAN-auto-registered it. `here.rs`: a client in one of those blocks is a LAN player when this machine's own address towards it is in the same block (`on_lan_vpn`, `is_lan_player`; any other route means a real internet host there). It is given the server at this machine's VPN address, auto-registered and befriended (`ticket.rs`), and given the host's own game (which the server sees on `127.0.0.1`) at that VPN address first (`Sessions::urls_seen_from`; the host's game announces its LAN adapter's). `lan.rs`: probes and beacons also go to each adapter's directed broadcast (`26.255.255.255` on Radmin; adapters re-read every 10 s), and a Hamachi `25.x` server counts as a LAN one.
- Right stick speed (F5) had no effect for the Windows tester. Likely cause: the game isn't started from Steam, so Steam (running for SDR) puts the Triton on its desktop configuration, which turns the right stick into mouse movement; the camera ran that as mouse input at the game's own mouse speed, and XInput carried no stick for the replacement to turn with. The stick is now read from the controller's own HID report while it streams (else from XInput), and mouse input in a camera update with the stick held past 0.20 (or the deadzone) is replaced by the stick's turn, as the stick branch always did; gyro deltas are untouched. Every 10 s of stick use logs `[Gyro] Right stick, last 10 s: ...` (updates taken as mouse input, the game's turn vs the settings'): if none were mouse input and it's still too fast, look elsewhere.
- F5 gyro Reset applies the built-in defaults, not the INI's: intended.

Fourth pass, after the first two-PC SDR test (cross-built only, not yet run on Windows):
- The test: the joiner was in the host's lobby, accepted an invite, and was dropped about 9 s after the two games started connecting (`The game's menus went from screen 13 to 0 for its reason 10`), in a custom match too. The two games' 10.78.x.y addresses carried traffic both ways the whole time. The host's server sees every player at `127.0.0.1` (its own game directly, joiners at their bridge proxy's port), so it hands out `127.0.0.1` URLs. The host's game probed the joiner only at `127.0.0.1:<proxy port>`; the proxy delivered the probes, but the joiner's answers went back from its 10.78.x.y address, never from the address probed. The joiner's probes to `127.0.0.1:2346` were dropped. The host's `GRFSFIX_Server\server.log` (registered URLs) wasn't in the report: ask for it with SDR join problems.
- Now every `127.0.0.1` address the host's server hands out reaches its player. A joiner's game sends to `127.0.0.1` from a peer socket: the frame goes to the host with the top bit of its number set (`VIA_HOST_LOOPBACK` / `kViaHostLoopback`, `0x8000`). The host's bridge sends it from that joiner's proxy to `127.0.0.1:dport` on its machine, where the host's game, a server socket or another joiner's proxy is. The proxy's packets (top bit set) reach the joiner's game from `127.0.0.1:sport`, except replies from server ports 2103x: those come from wherever the game sent (`remote_srv_ports`; the sign-in goes to the host's 10.78.x.y). The host's game and the joiner's game now reach each other at both the `127.0.0.1` address and the 10.78.x.y address, and the server's reachability probe (`announce.rs`) gets its answer.
- Default names: every new install is `Ghost` / `offline`. Before renaming, the host's own game had made `Ghost` on its server and LAN-befriended it, so the renamed host saw `Ghost` in its friends list; the joiner signed in there as that old account (same password), with its own PID, which is harmless. Two players *both* named `Ghost` would be one account on the host's server. The bridge won't join a lobby whose `host_name` equals this PC's account name (ASCII case ignored, as crosscom-server does): it checks before joining, again on `LobbyEnter` (a friend's invite), and auto mode skips the lobby and hosts instead. It tells the game with `GFS1 0x0F` (lobby, host name), and the overlay's lobby tab shows why for 25 s.

Fifth pass, after the second two-PC SDR test (cross-built only, not yet run on Windows):
- The test: the joiner accepted the host's invite and was kicked ("You have been kicked from the session", string 116124, menu reason 10) about 10 s after the games started probing; joining felt laggy. Both `crosscom.log`s show the games reaching each other at two addresses at once, each with traffic: the host's game at the joiner's `10.78.x.y:2346` and at `127.0.0.1:<proxy port>`, the joiner's at the host's `10.78.x.y:2346` and at `127.0.0.1:2346`. The host's server sees every player at `127.0.0.1` and answers each game's address echo with that, so each game gave out a `127.0.0.1` address as its public URL beside its 10.78.x.y private one. The joiner probed both of the host's, the host probed the joiner's `127.0.0.1` one, and since the fourth pass both ways worked. In `AICLASS_PC_F.dll` the menu reason setter is `0x10452d20` (reason in `eax`); reason 10 is set at `0x1046fced`, `0x104714ce` and `0x10476595`, on events `0x51`/`0x34` when `[[0x1075cc04]+0x1640](0)` returns 5 or 3 (the exe function behind that slot wasn't identified).
- Every game is now told it's seen at its own 10.78.x.y. `steam_sdr::echo_answer`, called from `peers.rs` `rewrite` on every receive, rewrites an address echo answer (`<payload>udp:/address=IP;port=PORT\0`, from a server port at `127.0.0.1` or a 10.78.x.y, into a game peer socket) to this PC's virtual IP and the socket's own port. An answer naming a server port (the relay's URL) is left alone. Until the bridge's HELLO gives the VIP (at most 20 s after SDR started), the answer becomes one zero byte, which the game drops; it then asks again. The games register and probe only 10.78.x.y addresses, which `nat.rs` `may_probe` allows for players the server sees at one address.
- On a joiner, loopback from a game peer socket to anything but the host's server ports (2103x) is dropped again (`Route::Drop`, completed like a bridge send). Frames from the host's proxy (top bit) from other ports are dropped too, so a `127.0.0.1` address handed out anyway can't open a second way. Server ports keep the fourth pass's routing.
- No server change. The server's own reachability probe (`announce.rs`) of a 10.78.x.y address fails because the server process isn't hooked. That only matters without the relay, and the embedded server always has one.
- Bridge log lines carry Unix time, as `crosscom.log` does. Each lobby member's link is logged on a state or route change and every 30 s while connected: direct (ICE) or relayed (via which POP), ping, the share of packets that get through, and rates. The host's `Valve SDR Relay Network CURRENT` line said `0 ok+` relays, and the joiner's first session to the host timed out (`5003`). The link lines will show whether the lag is the link.
- For SDR reports, ask for both PCs' `crosscom.log` and `FutureSoldierFix_Steam.log` and the host's `GRFSFIX_Server\server.log`. If a game was restarted, also ask for its earlier `logs\crosscom-*.log`: the joiner's first attempt in this test ended about 2 s into its connection, and that log wasn't in the report.

Sixth pass, low-risk changes only (the user reported the fifth pass basically works; cross-built, not yet run on Windows):
- Asked: a friend shown "in a match" can't be invited for a long time (removing and re-adding the friend fixed it); hot-switching rooms waits long before the game says it's disconnected and asks to sign in again; whether LAN needs a restart.
- Cause of the first: friend events were pushed only for requests, acceptance and at sign-in (`secure::register_ex`). A player whose game went away without leaving stayed in its sessions until it signed in again (`signed_in_afresh`), and an invitation to it was refused as "already in" while the game was told it went.
- Server: `Sessions::connection_lost` (called from `connections::gone`, i.e. when a game's last secure connection closes or times out after the 60 s `SESSION_TIMEOUT`) takes it out of the sessions it joined but doesn't host; hosted ones stay for host migration. `GameSessions::tell_friends` pushes that sign-in `now_friends` event to the player's online friends after LeaveSession, AbandonSession, RemoveParticipants (each player taken out) and DeleteSession (each player), each pair at most once per 15 s. The game's text has no "is now your friend" message, so it should only reload its friends list (unverified).
- Overlay: a Lobby page footer with the QQ group (未来战士联机群+帮助群, QQ群609074992) and a copy button. The copy goes straight to the Win32 clipboard (`copy_text`; `windows-sys` feature `Win32_System_DataExchange`), with the result shown for 6 s. Its glyphs are all in `cjk_ranges.rs`.
- Bridge: link lines print `n/a` for a share Steam has no figures for yet (it gives -1, which printed as `-100%`).
- Not done (risk of a stuck or crashed game, or little gain): a PRUDP DISCONNECT injected on hot switch (the wait is the game's own PRUDP timeout; the new server drops the old connection's packets), auto-confirming the sign-in prompt, caching OnlineConfig (saves one SDR round trip), LAN switching without a restart (the server target, embedded server and LAN role are read once in `steam_sdr::start`/`lan::start`).
- Delivered: the TestDrop, and full packages `dist/GRFS-PC-Fix-ZHCN-Core.zip` and `dist/GRFS-PC-Fix-ZHCN-WithDLC.zip`. The fifth pass's drop is kept as `dist/GRFS-PC-Fix-Baseline-Pass5 (patch2 原样备份).zip`.

## 2026-12-04, Mac session (a friend's reports; seventh pass)

- DX9 crash on a friend's Steam install (Win10, MX450 Optimus laptop; logs in `/Volumes/TiPlus7100s/报错记录/`), always after the title screen. It ran `Future Soldier DX9.exe`: the DX11 exe hands over to the launcher, which picks DX9 only from `Documents\Ubisoft\Tom Clancy's Ghost Recon Future Soldier\default.cfg` or an XP/Vista compatibility mode (its DX11 check is just `GetVersionExW`). The crash is the game's own out-of-memory stop (`mov [0], 0x0BADBAD0` at DX9.exe+0x27436, eax=edx=-1): its dlmalloc heap couldn't `VirtualAlloc` ~3 MB in the 32-bit address space, which the 0-byte `.dmp` files fit. Vanilla DX9 ran there, so the patch's extra load (LG_Dat, F5 overlay, all DLC) tips DX9 over; DX11 has the room. Switching him to DX11 fixed it (user confirmed); no code change. Possible follow-up: warn when the DX9 exe runs on Windows 7+.
- Report 2 (a joiner left the match after 2 min 39 s, "服务器已连接中断"): first read as his game's link to the host's crosscom-server breaking. Corrected by report 5: that message (91092, "Connection to server lost") is how the game reports losing the match's host, and the drop fits report 5's fixed timer. The host restarted before the server log was copied, and the restart recreated it.
- Report 3 (a joiner on a campus network never got online on the host's server; every SDR link was fine). Two faults:
  - The bridge never joined a room it found: `GetLobbyOwner` is nil for a lobby this PC isn't in, and the search loop required an owner. So auto mode always hosted, and joiners had to hot-switch.
  - A hot switch strands the game's live sign-in. The game signs in at start; after the switch that connection's packets reach the new server, which drops a connection it doesn't know without answering. The game kept retrying on it (`screen 35 to 0 for its reason 3` every 4 s) instead of signing in again.

Seventh pass. The user asked to fix the bug, make an F5 switch take effect at once, and allow for a server that isn't ready yet. Cross-built, not yet run on Windows.
- Bridge, search loop: it takes a listed room whose owner reads 0. A room this PC owns or is already in is still skipped, and a host with this PC's own name is still refused.
- Bridge, `HandleRemoteConfigReqAsync`: it asks the local server for OnlineConfig up to 5 times, 0.6 s apart, which fits in the joiner's 3.5 s wait. It logs `came on try N` or `after N tries`.
  - The bridge's server proxy already survives a server that isn't listening yet: `recvfrom` errors only end that poll, and the game resends its handshake.
- Orbit, learning sign-ins: `note_server_rx` is called from the three receive hooks in `peers.rs`. From the server's own packets it learns each sign-in connection (127.0.0.1 or 10.78.x.y, ports 21030/21031): its ports, session, the game's signature and the last reliable sequence.
  - Only packets that pass the PRUDP V0 checksum with the GRFS key byte 0xE3 are used.
  - If 21 of the server's packets fail the check and none passed, it warns once.
- Orbit, closing them on a switch: the listener loop checks `server_target` every 0.5 s (0 = this PC's server, else the host's Steam ID).
  - When the target changes, `end_sign_ins` injects the DISCONNECT the old server itself would send (`send_disconnect`: HasSize, sequence = last + 1) for every sign-in seen in the last 3 min.
  - It logs `The room's server changed from …` and shows a 25 s overlay notice.
  - This covers F5 joins, hosting a room and lobby owner changes, such as the owner restarting. A joiner's own server config also routes to the host, so the fresh sign-in lands on the room's server either way.
- Orbit, fallback (`watch_ended`): if the game still sends data or pings to that port 4 s later with no new handshake, the DISCONNECT is sent again with Reliable|NeedAck. If that's ignored too, a warning and an overlay notice ask the player to go back to the main menu, or restart.
- Orbit, server log: starting the embedded server keeps the last run's log as `GRFSFIX_Server\server.prev.log` if it is over a minute old. The game starts itself twice, so a younger log belongs to this run.
- Not done:
  - a router wait at start for the bridge's first lobby (a sign-in to this PC's own server is now closed when the room is joined);
  - closing sign-ins when this PC's own server restarts;
  - LAN switching without a restart.

Report 4, on the seventh pass. Two real PCs (host Player_A, joiner Player_B) could hardly connect either way; the host's VM, a third Steam account on the same PC, joined at once. Logs in `/Volumes/TiPlus7100s/报错记录/`; the joiner's are in a `.rar`.
- Player_B: his `crosscom.toml` had 6 lines and no `password` or `cd_key`.
  - The keys came in the order of his F5 saves: name, startup policy, SDR mode, intro videos. `update_toml_values` keeps every line it doesn't change, so the file had been missing and the overlay made it anew.
  - The orbit's defaults for both were empty, so the game never started its account sign-in.
  - Each of his attempts (22:14:24, 22:15:11, 22:15:58, 22:25:38) reached the host's server with only the anonymous tracking connection: pid 4369, `Register`, `TrackingProtocol3.GetConfiguration`. There was never a `"Player_B" signed in`, and his menus went from connecting back to the main menu every 4 s.
  - The VM's sign-in shows both connections, account and tracking, at once.
  - The seventh pass's auto-join worked: he was in the host's room 4 s after start.
- Host at 22:07: its auto mode joined his room, but Steam never linked the two PCs (`5003 Timed out attempting to connect` for 75 s). Its game's sign-in, sent to his server, got nowhere until he left the room, and then the room fell back to the host. Before the seventh pass, auto mode never joined a room, so it never got stuck this way.
- Links: earlier runs went through ord/dfw to tyo at 556–725 ms. At 22:15 the link was hkg to hkg at 132–205 ms, though his took 9 s to come up.
- Seventh-pass faults seen:
  - The game keeps two connections to each sign-in server on one socket, with one signature. The sign-in table, keyed by socket and server, swapped between them, logging a line every 5 s for each, and a switch would close only one.
  - Tom's tracking connection ignored the injected DISCONNECT. His account connection never existed, so the DISCONNECT is still untested on one.

Eighth pass. Cross-built, not yet run on Windows.
- Orbit, `lib.rs` `offline_login_if_missing`: an empty `password` or `cd_key` becomes the patch's `offline` / `GRFS-OFFL-INE0-0000`, with a warning in `crosscom.log`.
  - It applies to the orbit's whole config, including the password its bridge hands the host, which makes the account there.
  - The bridge's `EnsureLocalFriendAccount` skips an empty password, so no account was ever made without one.
- Orbit, `steam_sdr.rs`: sign-ins are keyed by socket, server and the game's port in them (`its port XX` in the log line). The watch after a close counts only packets from that port.
- Bridge, `LeaveUnreachableRoom`: a room that auto or join mode entered from the lobby search is checked every 2 s.
  - If its host's Steam link isn't connected 20 s after entering, the bridge leaves the room and remembers it (the search won't join it again; F5 still can). Auto mode then hosts instead.
  - Log line: `Couldn't reach the room's host … left Steam Lobby …`.

Report 5, on the eighth pass (logs in `/Volumes/TiPlus7100s/报错记录/`: `主机端` is Player_A, `玩家2` has Player_B's server log and a `.rar` with his client logs). Each could join the other's room and invite, but every co-op match (Guerrilla; campaign co-op too, the user says) ended for the joiner within 5 minutes, whoever hosted.
- Not the network. The SDR link held (hkg relay, 132–156 ms, 98–100% through). Every P2P message arrived: 4021/4021 and 3915/3915 in match 1, 3070/3070 and 2647/2647 in match 2, with steady traffic to the end. The server answered every call and pushed nothing during play.
- A fixed timer. The joiner's own game left (LeaveSession ×3, then FPSCLIENT_STOP; the host only followed with RemoveParticipants) 167.09 s and 167.02 s after its AcceptInvitation, and 167.79 s and 167.78 s after its RequestProbeInitiationExt. The joiner was the user in match 1 and Tom in match 2. Its P2P messages stopped 0.2 s before the host's. Earlier counts from match start (110–158 s) varied only with time spent in the lobby.
- Likely cause (not confirmed by PunkBuster's own logs yet): PunkBuster.
  - Every match runs it: `pbcl.dll` in each game, `pbsv.dll` in the host's. Its home is `%APPDATA%\Ubisoft\Tom Clancy's Ghost Recon Future Soldier\pb\`, with logs in `svlogs\*.log` (server) and `pbcl.log`.
  - Its GUID comes from the game's CD key (`pbcl.dll`: `Current CdKey=%s -> GUID=%s`; the exe formats a 16-byte hash for it at 0xA5E3E0), and `pbsv.dll` kicks for `Duplicate GUID/CDKEY` (`(DUPGUID)`; `pb_sv_GuidRelax` bit 4 relaxes that).
  - Both PCs and the VM signed in with the template's `GRFS-OFFL-INE0-0000` (Tom's through the eighth pass's fill-in), plus the same release and packs, so both games had the same key. Upstream players enter their own (`crosscom.example.toml`: `your-cd-key`).
  - The host's PB server doesn't kick its own player, so only joiners went.
  - Other PB kicks that fit the timing just as well: no GUID (its master servers are gone), COMFAIL (PnkBstrA/B services missing), or a memory check catching the ASI's patches. The host's `svlogs` line names the reason.

Ninth pass. Cross-built (TestDrop 11:20 Mac time), not yet run on Windows.
- Orbit, `lib.rs` `own_cd_key_if_shared`: a `cd_key` of `GRFS-OFFL-INE0-0000` (including the eighth pass's fill-in) becomes `GRFS-XXXX-XXXX-XXXX`, an FNV-1a hash of the account name, `COMPUTERNAME` and `USERNAME`.
  - It's the same every run and different between players. A key of the player's own is kept.
  - It's logged once: `has the patch's shared CD key: this game signs in with its own, …`.
  - The server reads only the `;client=` and `;packs=` the orbit adds, so nothing else changes.
- Orbit, `lobby_join.rs`: the first menu state after each AI-library load is logged at info level when its reason isn't 0 (`The game's menus came up on screen X with its reason N`), so a match that ends can say why.
- If joiners still drop at 2 min 47 s: read the host's `svlogs` for the kick reason. Possible next steps: `pb_sv_GuidRelax 7` in the host's PB config, or turning PunkBuster off (the exe has `set_sv_punkbuster` / `set_cl_punkbuster`).

Report 6, on the ninth pass (two zips in `/Volumes/TiPlus7100s/报错记录/`: `GRFS_2min47s掉线排查日志_主机端_20261205.zip` from the user's PC, `GRFS_测试日志_XXXXXXXX-XXXX-X_20261205_004429.zip` from a VM on that PC). Joiners still dropped, so the shared key wasn't the cause.
- The own keys took: `GRFS-5541-FBB6-8167` on the PC, `GRFS-DD31-2CFF-6989` in the VM.
- Still not the network: the 00:27 match between the PC and the VM ran on a direct ICE link (0 ms, 100% through), and its joiner still left 2 min 51 s in. Its menus came up on screen 15 with reason 14, which also shows at start-up, so it says nothing.
- Not a fixed timer after all: first P2P contact to the joiner's stop took 146–212 s over the six matches seen (109–146 s from match start; the VM's 136 s after its second AcceptInvitation).
- PunkBuster is broken on these PCs. `pbcl.log`: `Service Communication Failure: PnkBstrB.exe heartbeats stopped`. PnkBstrA runs; PnkBstrB wasn't installed when the logs were taken (sc 1060), which is normal after the game exits (PB installs it only while a game runs). `PnkBstrK.sys` (`%LOCALAPPDATA%\PunkBuster\GRFS\pb\`) dates from 2012–13 and may be blocked by Win11's memory integrity. Both `svlogs` folders are empty, so PB's own kick reason is still unseen.
- Others report the same PB kicks every few minutes on today's Windows: https://steamcommunity.com/app/212630/discussions/0/810921273843445816 (this game), https://www.q-gin.info/battlefield-3-ecco-come-risolvere-il-problema-punkbuster/ and https://forums.anandtech.com/threads/battlefield-3-kicked-by-punkbuster.2212417/post-32705641 (BF3).
- The exe's PB glue (DX11): the server's enable function at 0x4792B0 loads `pbsv.dll` at 0x479418, the client's at 0x479880 loads `pbcl.dll` at 0x4799DD (DX9: 0x76C070 and 0x76A73B), both through `call [LoadLibraryA]`. A failed load returns `PB Error: Server/Client DLL Load Failure` and every caller then skips PB, the same as with the DLL missing.

Tenth pass. Cross-built (TestDrop 11:57 Mac time), not yet run on Windows.
- ASI, `dllmain.cpp` `PunkBuster()`, right after the INI is read. New key `[PunkBuster] Disable`, default true, so the hot patch needs no INI change (the template has it).
  - It finds each `push eax; call [LoadLibraryA]` whose failure path names `PB Error: … DLL Load Failure` (pattern `50 FF 15 ?? ?? ?? ?? 89 46 08 3B C3 75 ?? 5F 5E B8 imm32`: two hits in each exe) and makes the call `pop eax; xor eax, eax`. pbsv.dll and pbcl.dll then never load and the game takes PB as off.
  - Log (`FutureSoldierFix.log`): `PunkBuster: turned off its load at … (PB Error: Server DLL Load Failure)`, and the same for Client. Warnings if it finds other than 2, or if a PB DLL had already loaded.
  - Every player in a match needs it: a host still running PB may kick a joiner without it.
- Orbit, `lib.rs`: the own-key comment and log line no longer blame a shared key; the keys stay as harmless.
- If joiners still drop with PB off: look at what the joiner's game does in the ~10 s before its LeaveSession (its last server calls, orbit API calls in `crosscom.log`), and at the Ubisoft checks the game makes during play.

Report 7, on the tenth pass (two zips at the root of `/Volumes/TiPlus7100s/`: `GRFS_测试日志_DESKTOP-XXXXXXX_20261205_011209.zip` from the user's PC, `GRFS_测试日志_XXXXXXXX-XXXX-X_20261205_011200.zip` from a Windows Sandbox on it). Neither could get online on the other's server, whoever hosted, and getting back to the main menu was slow.
- The tenth pass loaded on both (two `PunkBuster: turned off its load at …` lines each). No match was played, so PB being off is still untested.
- Not the password or CD key: each game signed in on its own server.
- No Steam link ever came up between the two (17:0x UTC, 01:0x on the PC): every try ended in 5003 `Timed out attempting to connect`, and neither bridge saw the other ask for a session.
  - The Sandbox, behind the PC's Hyper-V NAT (172.23.112.1), never got Steam's relay network in 10+ minutes, and every Steam P2P link needs it.
  - The PC's game still listed the proxy's TUN adapter 198.18.0.1 at its 17:03 and 17:06 starts.
  - Steam keeps the network it found at its start: after turning a proxy's TUN off, restart Steam on the PC and in the Sandbox (or restart the Sandbox).
- Auto mode joined Player_B's old room (owner 0x01100001XXXXXXXX, unreachable) at every start and lost 20 s each time before hosting. The eighth pass remembered such rooms only for one bridge run.
- Slow way out: a room change sent the game's live sign-in on this PC's server on to the new host's server, which drops packets it doesn't know. The game ignored the injected DISCONNECT (`didn't take its sign-in … as closed`), so each of its menu calls, backing out included, hung until its own time-outs (20–48 s).
- Bugs:
  - `end_sign_ins` also closed a sign-in the game had just opened on the new server (the VM at 201.958 s).
  - Lobby status 0x09 kept a departed room's host as `host_steam_id`, so the game's packets still went there.
- The game's own Ubisoft steps aren't what's slow. On a working link (the 00:27 run, the VM's `server.prev.log`), an invite took under 1 s of protocol time to join and a sign-in about 1.5 s. Every wait came from the patch's routing and time-outs, so nothing of the game's was cut.
- The PC's exe has LAA set (`FutureSoldierFix.log`), against the no-LAA rule: some other tool patched that copy.

Eleventh pass. Cross-built (TestDrop 12:51 Mac time), not yet run on Windows.
- Bridge, `steam_bridge.cpp`:
  - `WatchRelayNetwork()`, every 2 s:
    - It logs `Valve SDR Relay Network status: <state> (network config …, any relay …): <Steam's message>` on each change.
    - Once, 20 s after start, it logs `… still isn't up 20 s after start …` with the usual causes.
    - The relay state sent to the overlay follows it. It used to be set once and never cleared.
  - Any joined room (search, F5 or invite) whose owner isn't linked after 20 s (search) or 30 s (F5, invite) is left. The bridge then hosts at once (`Couldn't reach the room's host … hosting instead`) and tells the orbit (GFS1 0x10: lobby, owner, seconds, relay up, hosting).
  - While the relay is up, such a room is kept for 30 minutes in `GRFSFIX_unreachable_rooms.txt` beside the bridge, and auto mode skips it (`Auto mode skips N room(s) …` at start). With the relay down this PC reaches no one, so nothing is noted about the room.
- Orbit, `steam_sdr.rs`:
  - `pin_sign_in` keeps each sign-in on the server it was opened on. A handshake to 127.0.0.1:21030/21031 notes whose server it went to (per socket, port and the game's PRUDP port; 16 kept).
    - A connection opened on this PC's own server stays there after a room change, so the game's menus keep working. Its next going-online opens a new connection on the room's server.
    - One opened on another host's server still follows the room: that host's bridge takes nothing from a PC outside its room.
  - `end_sign_ins` leaves alone a sign-in opened on the new server, and still sends its DISCONNECT to the others.
    - A sign-in kept on this PC's server ends in an info line (`keeps its sign-in … on this PC's server`) instead of the `didn't take` warning and its overlay nag.
    - The notice then says to go back to the main menu and online again.
  - 0x09: leaving a room (lobby 0) that a remote host owned clears the session routing and the host.
  - 0x10: an overlay notice when the bridge left an unreachable room, worded by whether the relay is up.
  - `relay_watch()`, once 25 s after the bridge started without the relay: warns `Steam's relay network isn't up 25 s after the bridge started …` and shows an overlay notice.
- Orbit, `host_address.rs`: an address in 198.18.0.0/15 (a proxy's TUN) among the game's own gives `This PC has the address …, a proxy's virtual network adapter (TUN mode) …`, and the overlay shows it.
- Overlay, `ui.rs`:
  - The Steam relay shows as unavailable (不可用, red) after 25 s without it.
  - The transport row gives the fix.
  - A TUN adapter gets its own row and a note in the summary.

Twelfth pass. Cross-built (TestDrop 13:34 Mac time), not yet run on Windows. The user lifted the no-LAA rule and asked to stop being conservative: cut every outdated wait that makes switching rooms, leaving, reconnecting and signing in slow, first of all the long wait after a room switch before the game notices it is cut off and signs in on the new room's server.
- What the exe does (read-only sweeps; addresses and notes now in `re/`, short table in `CLAUDE.md` §7):
  - The game ignores a server's DISCONNECT on every connection it opened itself, sign-ins included (only a connection the other side opened takes one). A CONNECT without ACK on a session byte other than the connection's faults it at once (`Fault(0)`, DX11 0x59dc7d), and the layer above treats a fault exactly like its own time-out: the lost-connection screen, then a fresh sign-in from the online menu.
  - The stock waits behind the slowness: the sign-in stream counts a server gone after 60 s of silence, checked on its 10 s keep-alive (60-70 s); a reliable packet nobody acknowledges holds the stream for 20 resends (20-48 s); RMC calls have no deadline of their own; login 30 s; OnlineConfig 30 s; public-address lookup 10 x 250 ms; QoS probes 5 s.
  - There is no Net-Z: matches run on Lighthouse HM over UDP 2346 with 10 s connect and idle time-outs, and a new host after a migration waits up to 10 s for the others.
- ASI, `OnlineWaits()` in `dllmain.cpp`, ini section `[Online]` (`FastTimeouts = true`; false leaves the game's own waits): sign-in silence 10 s (`SignInSilenceMs`), keep-alive 2 s (`SignInKeepAliveMs`), at most 10 resends (`MaxResends`), login 10 s (`LoginTimeoutMs`), OnlineConfig 6 s (`ConfigTimeoutMs`), public-address lookup 5 x 200 ms, QoS 3 s (`QosTimeoutMs`), and an inline hook on the RMC prepare-call that gives each call without a deadline `CallTimeoutMs` (15 s) through the game's own `MakeDeadline`. Every site is found by byte pattern; each pattern matches once in each exe (QoS three times), checked with `re/grfsre.py find`. Each change logs an `Online:` line; fewer than 9 logs a warning.
- Orbit, `steam_sdr.rs`:
  - A room switch cuts sign-ins with `cut_sign_in`: a fault CONNECT (session byte XOR 0x5A; a 0 byte stays 0, after which the game takes the DISCONNECT), then the DISCONNECT. A sign-in already on the new room's server is kept. One on another remote server is cut at once. One on this PC's own server stays until the bridge reports the new host linked (HOST_DIAG now carries the owner: `linked_host`), at most 20 s (`LOCAL_CUT_WAIT_MAX`), so the game signs in again straight on the new host. If the bridge gives up on the room, the target falls back to 0 and nothing more is cut.
  - `watch_ended` sends the cut again and warns `didn't take the cut of its sign-in` when the game keeps sending on a cut sign-in.
  - OnlineConfig from the host is asked only once the host is linked and the prewarm hasn't already provisioned it, with a 2 s deadline (was 3.5 s). Bridge restart back-off at most 10 s (30), address echo waits at most 10 s for the virtual IP (20).
- Bridge, `steam_bridge.cpp`: HOST_DIAG includes the owner's Steam ID and goes out the moment the link to the host comes up (`Linked to the room's host … ms after joining Steam Lobby …`). A room whose host isn't reached is left after 10 s from a search or 15 s from F5/invite (was 20/30), checked every 250 ms. Join mode searches every 3 s (8), the room list refreshes every 5 s (15).
- quazal, `quazal/src/prudp.rs` (server side): session expiry 30 s (60); resend tick 100 ms, first resend after 300 ms, doubling to at most 1 s, 6 tries (4 tries from 500 ms); same-address take-over after 10 s (20). A client that lost packets for good is told its connection is lost (`send_disconnect`, which now sends the fault CONNECT first) instead of being kept on a stalled stream.
- Server: a dead host's session leaves searches after 20 s (60); a refused host take-over can ask again after 15 s (60); sign-ins per account a burst of 30, then one per 5 s (10, one per 30 s); loopback and 10.78.x.y addresses, shared by every SDR peer, are no longer throttled for failed sign-ins.
- Left alone on purpose: Lighthouse's 10 s connect/idle time-outs (6 s would drop players during level loads, and game data can set them), the host-migration wait (it ends early once everyone is back), NAT discovery's 2 s retry (background), the bridge's first-start delay and silence check, the friends push throttle.
- New RE kit, `re/`: `grfsre.py` (query tool on llvm-objdump dumps: dis, func, xref, callers, str, rtti, vt, find, sig, name), `addresses.tsv` (about 110 rows, DX11 and DX9), `notes/prudp.md`, `notes/online_waits.md`, `notes/patch_waits.md`; the dumps (`re/out/`, about 400 MB) are git-ignored and remade by `grfsre.py build --exe all`.
- Expected in the next logs: `CLAUDE.md` §6.

Thirteenth pass. Cross-built (TestDrop 23:08 Mac time), not yet run on Windows, like the 12th. Asked for: a 1 ms timer, NAT traversal over SDR, the login's "second technique", resend pacing, the tracking sign-in, and the 0.59 s gap after the friends list. Mid-pass the user added three more:
- drop the old server about 2 s after a room switch, and fail a party quickly when the new server isn't reached;
- unlock the campaign's weapons and attachments;
- apply every read change instead of leaving it alone.
Each change has its own switch, so the next logs can tell it from the 12th pass.
- ASI, `dllmain.cpp`. Each `[Online]` key below has its own switch and isn't tied to `FastTimeouts`:
  - `HighResolutionTimer()` (`HighResolutionTimer = true`). The exe never calls `timeBeginPeriod`: the folder's `winmm.dll` is the ASI loader, and binkw32 raises the timer only while a video plays. Since Windows 10 2004 the timer resolution is per process, so each `Sleep(1)` and each 10 ms socket wait of the PRUDP thread lasted a 15.6 ms tick.
    - Now 1 ms. It is logged with `NtQueryTimerResolution` and a measured `Sleep(1)`, before and after.
    - Windows 11 is told to keep it while the window is hidden (`ProcessPowerThrottling`, `IGNORE_TIMER_RESOLUTION`).
  - `ResendPacing()` (`ResendCapMs = 1000`). A mid-hook where the resend wait is stored (0x5978a0 / 0xad1b10) makes send n wait at least n x 100 ms and at most 1 s. Stock it was n x 1.25 x (srtt + 4 rttvar) with no cap, and RTT samples are at least 30 ms.
    - `MaxResends = 0`, the new default, fits the number of sends to the sign-in silence: 15 sends, 10.5-15 s.
    - This also removes a 12th-pass trap: 10 resends at loopback's ~40 ms gave up on this PC's own server after about 2 s without an ACK.
  - `LoopbackConnect()` (`LoopbackConnectMs = 5000`). The login makes one try per URL, and that try gets the whole login time-out. Routing is never on: the StreamManager builds its only ConnectionManager with it off (0x56beb6).
    - A mid-hook at TryCurrentURL+6 (0x59f3c6 / 0xadac06) caps the try at 5 s for a 127.x URL. That covers this PC's server and every Steam SDR sign-in.
    - So a dead server, or a new room whose link isn't up yet, is reported after about 5-6 s instead of 10-11 s.
    - The premise "skip `PrepareNATTraversal`, the second technique" was wrong. `PrepareNATTraversal` is a step for peer URLs (RVCID), and the real second technique, `TryConnectViaRouting`, never runs. The earlier reading "URLs x 2 tries, 15 s each" was wrong too; `re/` is corrected.
  - `TrackingWaits()` (`FastTracking = true`). The tracking sign-in (principal 4369) is kept, because the server logs matches from its tags; nothing the player waits on depends on it. Its waits are shortened:
    - the back-off while it has no URL stops at 1 s (was up to 32 s);
    - a failed try is retried after 10 s (was 60 s);
    - its login call gives up after 10 s (was 40 s).
- Orbit, `steam_sdr.rs`: `LOCAL_CUT_WAIT_MAX` went from 20 s to 2 s.
  - Before, after a room switch, a sign-in on this PC's own server was kept until the new host was linked, up to 20 s. A player who created a party in that time worked on the old server, sat through long loads, then lost it.
  - Now it is cut about 2 s after the switch. A re-sign-in made before the new host's link is up waits for it, up to `LoopbackConnectMs`.
  - Sign-ins on a remote old server were already cut at once.
  - The 10 s sign-in silence (`SignInSilenceMs`) stays as it is. It is the fallback for a server that disappears without a switch; at 2 s, any relay hiccup would sign players out.
- ASI, `unlocks.cpp`, `[Unlocks]`. The patches are AICLASS `VerifyAndPatch` calls, applied again on each reload. The campaign Gunsmith is its own class (vtable RVA 0x6C9940; multiplayer's is 0x6C9728). Its unlocks are lists rebuilt from mission rewards, challenges and offers (0x3E9E0, singleton 0x771000), not bits in the save.
  - `UnlockAllCampaignGear`:
    - the weapon check at 0x405880, which both select and equip use, answers "found" once the weapon's param exists (0x4058A5);
    - attachments start unlocked and equippable in 0x404D40 (patch at 0x404D92).
  - `ShowHiddenCampaignWeapons`: the carousel (0x2E270) also lists weapons that are hidden until earned (0x2E420), mostly DLC and reward weapons.
  - `UnlockAllCampaignCamo`: camo is unlocked the same way (0x404D60). It also lifts the Ghost/Bodark camo filter.
  - Nothing is written to saves. Multiplayer is unchanged: these functions exist only in the campaign class. Gadgets (items) are left alone.
- Read and left alone (`re/notes/online_waits.md`, "Read in the 13th pass"):
  - `punch_DetectUrls` never waits: OnlineConfig has no such key.
  - The public-address lookup gives the URL the game registers. Risk: without the bridge's virtual IP it fails after about 1 s, and what gets registered then wasn't read.
  - QoS and preferred-URL probes end at the first answer.
  - NAT probes cross within the same millisecond.
  - The 0.59 s after `GetRelationshipsList` is not a timer: it was 0.09-0.10 s in another report. The friends task starts each step on its next run.
- Full packages, made after the user's test of this drop found no problems: `package_full.sh --interwise [--dlc]` now names them `中文联机补丁-无DLC` / `中文联机补丁-带DLC`.
  - The cause of the no-DLC players' start-up error: any folder under `DLC\` without its `<name>.big` crashes the game.
    - The game lists `DLC\*` (`BIG_cl_DLCEnumerator`, 0xc6ec60) and opens `DLC\<name>\<name>.big` without checking the result. Its DLC-scan thread then reads a null `BIG::File` header (0xc2acbe), and the game's crash handler shows "Yeti / Fatal error. Generate minidump?".
    - The old no-DLC package shipped DLC2's Chinese text, which on a PC without the DLC left `DLC\dlc2` holding only `Language\`.
  - The fix:
    - The no-DLC package no longer ships that text, in `package_full.sh` and `package_patch.ps1` (whose readme text wasn't updated).
    - `package_vanilla_backup.ps1` puts DLC2's English text in a folder for DLC owners only.
    - ASI `IncompleteDlcGuard()`, with no switch since it fixes a stock-game crash: a mid-hook at the scan's directory test (0xc6ed53 / 0x43c980) clears the directory bit of a folder whose archive the game couldn't open (missing, 0x100 bytes or less, not "YBIG" version 1). So players who still have such a folder start normally.
  - The usage notes now tell players updating from an old patch two things. Saves live in `GRFSFIX_Saves\<account>\`, which no package contains. The account name lives in `crosscom.toml`: overwriting it brings back `Ghost`, and with it another save folder.
- Expected in the next logs: `CLAUDE.md` §6.

## 2026-12-05, Mac session (report 8; fourteenth pass)

Report 8 (two co-op matches on the 13th-pass drop, 05:13-06:01 UTC, Player_B's Windows 10 PC hosting the match and the Steam lobby, the user's PC `Player_A` joining over Valve's Hong Kong relay). The 2-3.5 min drops are gone (PunkBuster off), but the joiner left again 29.5 min into the first match and 15.4 min into the second.
- Both drops look the same in both `crosscom.log`s ("messages stopped" lines, whose per-second figures line up between the two PCs):
  - the host's game kept sending about 60 packets a second and kept receiving the joiner's;
  - the joiner received nothing from about 10 s before its game stopped sending: Lighthouse's 10 s idle time-out dropped the host.
  - So the host-to-joiner direction stopped carrying, and the game's own drop followed. No hidden longer check: the game did exactly what a 10 s silence makes it do.
- The bridges saw nothing wrong. Their link lines every 30 s before each drop: connected, relayed via hkg on both sides, 115-160 ms, 95-100% through, nothing queued. No `session reset`. About 16-17 s into the silence the Steam session ended without a failure callback ("no session" on both sides in match 2). A new one came up within about 2 s with the host's side on the Tokyo relay (`hkg>tyo`), and 30 s later it was back on hkg. So Steam itself only gave up on the link after the game had.
- Player_B's network is the weak side. His relay pings: 0 great, 0 good, 1 ok (the user's: 1 great, 2 good, 5 ok), and his first two joins this run timed out.
- The same patch held a 32 min co-op match earlier that day between the user and the VM on a direct ICE link (04:15-04:47 UTC, no drop). The orbit/bridge code path is the same for direct and relayed links, so the cause is the relayed route, not the patch's packet path.
- Bridge, `steam_bridge.cpp` (`WatchFlows`), with no switch: link beats and a restart of a link that carries one way.
  - Every player the bridge traded game or sign-in packets with in the last 60 s gets a `GFSH` on channel 0 every 500 ms (unreliable, 8 bytes). It carries how long since this bridge last heard from that player. Bridges before this pass drop `GFSH`, and a player whose bridge doesn't beat is never restarted.
  - The bridge closes the Steam session when this PC is sending to a beating player and either:
    - nothing (packet or beat) came from it for 2.5 s; or
    - its fresh beat says it has heard nothing from this PC for 2.5 s.
  - It does so only while Steam reports the link connected, and at most every 5 s per player. The next packet opens a new session, and Steam picks the route that works now: after the real drops this took about 2 s, so even a second try fits inside the game's 10 s.
  - Both PCs act on their own, the deaf side on the silence and the sending side on the beats.
  - Logs:
    - `its bridge sends link beats too` once per player;
    - `nothing from it for N s while this PC sends to it, yet Steam has the link up (…): restarting the link`, or `it has heard nothing from this PC for N s …`;
    - `carries again N ms after its restart: <route>`;
    - `Steam refused N packet(s) for … (EResult n)` (send results weren't checked before).
  - Steam's own networking messages go into the bridge log (`SetDebugOutputFunction`, "Msg" level as Valve recommends for end users, at most 60 a minute): `Steam networking note|warning|…: …`.
- Not changed: Lighthouse's 10 s idle time-out. If restarts work, the silence ends in about 5 s. If drops go on with restart lines in the log, a longer idle time (`g_ms`, `re/notes/online_waits.md`) is the next lever. Its cost: a player who really left holds the others 20-30 s. (The fifteenth pass, below, pulled that lever at once.)
- Expected in the next logs: `CLAUDE.md` §6.

## 2026-12-05, Mac session (fifteenth pass: the match's idle time-out)

The user asked for more margin against the same drops, and passed on another AI's review of the fourteenth pass. What that review got right and wrong, checked against the code and `re/`:
- Right: Steam takes about 16 s to give up on a relayed link that stopped carrying, while the game waits 10 s; ending the session (`CloseSessionWithUser`) and sending again opens a new one; a longer game-side tolerance on top of that is the usual belt and braces.
- Wrong: the 10 s isn't one of our earlier passes. It is the game's own Lighthouse idle time-out (`g_ms` = 10000). The 12th pass's 10 s values are for the sign-in streams (PRUDP to the Cross-Com server), and a match doesn't run on PRUDP at all (Lighthouse HM, UDP 2346). So "raise PRUDP stream type 1 to 25 s" doesn't apply; Lighthouse's idle field does. ICE was already on for every peer (`P2P_Transport_ICE_Enable_All`, global): Player_B's links were relayed because Steam found no direct path, not because ICE was off. Restarts can't storm: there is at most one per player every 5 s, and only while Steam reports the link up.

The change (ASI, both PCs need it): `[Online] MatchIdleTimeoutMs` (default 25000; 5000-60000, whole seconds; 0 = the game's 10 s).
- How the game applies it: `NET_Manager_LHHM`'s apply (DX11 0xa633e0, DX9 0x747650) writes settings+0x28 = g_ms / 1000 (the idle seconds, checked at 0x5ef28c) and +0x38 = g_ms (the connect time-out, 0x5e657e). It runs when the manager starts and whenever g_ms is set (all three setters tail-call it through the vtable).
- The hook: a mid-hook on `mov [eax+0x28], edx` raises edx to the configured seconds, never lowering a longer value that game data sets. Its pattern `8B 81 30 0E 00 00 C1 EA 06 89 50 28 8B 91 30 0E 00 00` matches once in each exe (+9 is the hook).
- What changes for players: joins still fail after 10 s. A player whose game dies without leaving is dropped after 25 s instead of 10 s, while a normal leave is still seen at once. With the bridge's restarts at 2.5 s and then every 5 s, a stalled link gets about four tries before the game gives up, and Steam's own new link (about 16 s plus 2 s) fits too.
- Logs (`FutureSoldierFix.log`): `Online: a match player this PC hears nothing from is dropped after 25 s (was 10 s) …` at start. Then `Online: the game set its match idle time-out to 10 s; a silent match player is dropped after 25 s` when the game starts its network manager (first 4 times only; a value other than 10 s means game data changed g_ms).
- Not checked: whether anything above Lighthouse drops a peer silent for 10-25 s (the session upkeep every 10 s / 5 s at 0xa55240 / 0xa56b00 is unexplained). A drop 10-25 s into a silence with the 25 s line logged would point there.
- No bridge change: the bridge in this drop is the fourteenth pass's.

## 2026-12-05, Mac session (report 9: the 14th and 15th passes on Windows; no change)

Report 9 holds the user's PC only (`GRFS_测试日志_DESKTOP-XXXXXXX_20261205_162545.zip`). It covers one co-op session with Player_B, 15:36-16:24 Beijing time. The user's PC hosted the Steam lobby and the sign-in server; Player_B hosted the match. Nothing dropped. The session ended when the match's host left: messages went both ways until the last second, then the user's game called `LeaveSession`. There are no warnings or errors in the ASI, orbit or server logs.
- The 15th pass ran. The log has `Online: a match player … dropped after 25 s` at start, and the hook raised the game's 10 s to 25 s at each of the 4 network starts. Every other `Online:` line is there, with no warning.
- The 14th pass ran on both bridges: the log has `its bridge sends link beats too` for Player_B. There are no `restarting the link`, `session reset` or `Steam refused` lines.
- Steam never moved the route. The link stayed `relayed via hkg, the other side at hkg` for all 49 min, at a ping of 118-171 ms (median 123). Packets through were 98-100 % here and 92-100 % there. So neither pass met a relay stall or move this time.
- The one silence came from the games, during a cutscene.
  - At 15:45:06.7 Player_B's game stopped sending anything at all, for 8.7 s. The user's game stopped sending messages 5.3 s later.
  - At 15:45:15 the ASI's cutscene host sync skipped a Bink cutscene (1040x600, frame 242 -> 1323) after Player_B skipped it. Traffic came back at once, with a burst (in 8.9 KB/s).
  - The bridges' beats kept arriving the whole time, so `WatchFlows` rightly left the link alone.
  - Under the game's own 10 s this was 1.3 s short of a drop; the 25 s left 16 s.
- Not known: why the host's game went fully silent (the cutscene itself, or a load behind it), and whether it would stay silent through a cutscene nobody skips (1323 frames, about 44 s at 30 fps, is longer than 25 s). Worth watching: a drop shortly after a long unskipped cutscene.
- The earlier `logs/crosscom-*.log` files in the zip (05:06-05:13 UTC) are report 8's runs.

## 2026-12-05, Mac session (the English package; no network change)

The user asked for an English package that plays online with the Chinese one, which many players already use. It should be English by default, carry none of the Chinese text, have an English console, and use the Steam SDR relay by default.

**Why the two packages stay compatible.** Both packages carry the same five binaries. The language changes only what a PC shows: the console's text, the game's text file and the ini comments. Nothing sent to other players, the server or Steam depends on it; lobby data carries mode keys such as `coop`, never their labels.

**The console.** It was already bilingual (`crosscom.toml` `language`, `Config::is_zh`, `if zh { … } else { … }` pairs). Some strings were Chinese only:
- 8 notices in `steam_sdr.rs`: the relay network isn't up, the room switches, the same-name refusal, the fallback to hosting;
- 9 "保存失败" errors (now `save_failed`);
- the "人" in the lobby and LAN rows, the CPU buttons' "核", the ICE/SDR link line, the credits' descriptions, the news "(无标题)" and the Fix page's "无法定位游戏目录".

A read-only review of about 330 pairs then found English that said less than the Chinese. All of it is fixed:
- the bottom bar (and its LAN case);
- the NAT advice and its toasts;
- the LAN steps and the virtual-LAN note;
- the peer-address message;
- Interwise, which didn't say Chinese;
- the stick curves (powers, not multipliers);
- the missing restart notes;
- the log list;
- "1 new news" and "Cap 80".

**New: a language switch.** `crate::zh()` (orbit `lib.rs`) starts from `language`. An EN / 中文 switch at the right end of the console's title row changes it at once and saves it to `crosscom.toml` (`update_toml_values` adds the key if a player's file lacks it).
- The overlay's `zh` field follows the switch, `mod.rs` reads it each poll round, and the `steam_sdr.rs` notices read it when they are raised. A message already on screen keeps its language.
- The switch's tooltip glyphs are in `CJK_GLYPH_RANGES`.

**Configs.** `configs/en/crosscom.toml` sets `language = "en"`; `configs/en/FutureSoldierFix.ini` has English comments and `EnableInterwise = false`. `package_full.sh --english` refuses to package if their settings differ from `configs/` apart from those two keys, so a new setting must go in both.

**The package.** `package_full.sh --english [--dlc]` → `dist/GRFS-Online-Patch-EN-{NoDLC,WithDLC}`.
- It ships the stock English `Language\Oasis_English.inf` (from `backup_english_oasis\`), so a game that had the Chinese text gets English back. It carries no `LG_Dat\`.
- It writes an English `README.txt`. That README tells players coming from the Chinese package to delete `LG_Dat\` or set `EnableInterwise = false`, since a kept ini would still load it.
- The DX9 warning is in the README too.
- `package_patch.ps1` (Windows) makes no English package.

**Built** 03:59 Mac time: the TestDrop, with all five binaries, deployed here. Its only change is the console's text and its switch, so Chinese players can take it as a hot patch or leave it. The first English package was made at 04:00: `GRFS-Online-Patch-EN-NoDLC.zip`, 31 MB, 20 files. `GRFS-Online-Patch-EN-WithDLC.zip` followed at 04:02 (2.6 GB, 182 files, DLC2's text the stock English one). The sidebar banners are game art with no text, so both packages share them.

**Not checked.**
- Nothing has run on Windows: it is all cross-built.
- Whether the switch clears the "CROSS-COM // GRFS" title at every UI scale: it sits at the sidebar's right edge, about 18 px clear at scale 1.
- The other Rust files (`lan.rs`, `lobby_join.rs` and the rest) have no Chinese text, so they weren't touched.

Left for later:
- Unlocks: several AICLASS patches don't check `g_dlcPresent` (the Guerrilla map/wave query, Guerrilla DLC filters 1 and 2, the Deluxe/Guerrilla map gates), so they may list DLC maps a player doesn't have.
- Overlay: clipboard; the Triton key filter also sees the mouse device (`DIMOFS_BUTTON2/3` equal `DIK_BACK`/`DIK_TAB`); `WM_KEYUP` filtering; DX9 `Reset` caching.
- ASI: unchecked AICLASS data writes and an endless re-patch pass on AICLASS builds other than v1.8; the gyro shared-memory name isn't per process; the Triton controller isn't put back in lizard mode at exit (never was: the worker is dead by then).
- Server: players on the LAN and on Radmin/Hamachi in one session (each side sees the other's own address; nothing relays between them); `now_friends` pushed once per pair; friend-shortcut privacy; a game going offline isn't pushed to its friends (the PRUDP expiry handler has no registry or socket to push with).
- LAN (risky, needs two-PC tests across menus): switching without a restart (only within LAN mode, never SDR <-> LAN). Ending the old server connection on a hot switch was done in the seventh pass.
