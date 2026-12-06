<!-- Snapshot, 2026-12-04: a read-only sweep of the patch's own waits (orbit DLL, bridge, server), made on
the 11th-pass source with report 7's logs. The 12th pass acted on most of it; what changed and what was left
alone is in docs/HISTORY.md "Twelfth pass". Line numbers and the /tmp log paths below are as of that day
(the logs were extracted from report 7's zips and are not kept). Kept for its timelines (section 2) and for the
waits it checked and cleared. -->

# GRFS waits sweep (read-only; nothing edited, built or run)

Path aliases used below
- CC = /Volumes/TiPlus7100s/Tom Clancy's Ghost Recon Future Soldier/cross-com-enhanced
- BR = /Volumes/TiPlus7100s/Tom Clancy's Ghost Recon Future Soldier/GRFS_PC_Patch/src/futuresoldierfix/src/steam_bridge/steam_bridge.cpp
- Logs: /tmp/claude-501/grfs_r7/{pc,vm}/gamedir_logs/

Caveats
- The r7 logs come from the 10th-pass build. The source tree is the 11th pass. Not exercised by the logs: pin_sign_in
  (CC/client/orbit/src/steam_sdr.rs:1183), the 30 s F5 unreachable-room leave (BR:499), WatchRelayNetwork.
- Clocks: crosscom/bridge logs are Unix time; server.log is local time UTC+8 (unix = 1796400000 + seconds since local
  midnight Dec 5); VM clock is ahead of the PC by about 0.12-0.17 s.
- VM server.log lines are 10-25 ms apart even inside one RMC call (PC: 1-2 ms; 'Looking for protocol' -> 'Calling' is a hash
  lookup). That is VM/log-writer cost, not server latency: do not read the VM's "1.1-1.3 s sign-in" as server delay. On the PC
  a local sign-in is 31 RMC calls in about 1.5 s with 12 of them inside 30 ms (the game pipelines); the 0.59 s hole after
  UbiFriends.GetRelationshipsList (01:06:56.761 -> 57.350) is the game's own pacing (handler social.rs:456 returns at once).

## 1. Waits, most impactful first

### 1. F5 / host change while signed in on another host: the game keeps a dead login 32-57 s
- CC/client/orbit/src/steam_sdr.rs:1830 IPC loop `next_check = now + 500 ms` (notices server_target() change, runs end_sign_ins L1365-1436,
  watch_ended L1441-1488, relay_watch, bridge health); :1062 ENDED_RETRY 4 s; :1060 ENDED_WATCH 60 s; :1058 SIGN_IN_FRESH 180 s.
- Path: every switch from room A (signed in on A's server) to room B. Failure of our "close" (the game ignores the forged DISCONNECT).
- Measured (details in section 2): PC F5 -> "didn't take" +8.6 s; its link to the host was down, so the game's own lost-connection came at +57 s.
  Earlier working-link run: "didn't take" +12.4 s, game's own lost-connection screen +32.4 s.
  VM: hot-switch 205.069 -> told closed 205.516 -> 'didn't take' 215.756/216.768 -> lost-connection 298.180 (link to host was down).
- Recommend: tick 500 -> 100 ms (saves <= 0.4 s, free). ENDED_RETRY 4 -> 1.5 s only helps if the game ever honours a second
  DISCONNECT; the logs say it does not (second tell at +4.1 s, 'didn't take' 4.1 s later), so do not expect seconds from timers.
  The 20-48 s is the game's own time-out. Real fix is structural. The 11th-pass pin_sign_in (L1183) covers own-server -> room only;
  its doc says a login opened on ANOTHER host's server "follows the room as before", i.e. room A -> room B still hangs.
  Candidates: make the forged DISCONNECT valid for the game (key/session/connection id), or keep the old login routed to the old
  host until the game itself signs out.
- Risk: none for the tick.

### 2. Unreachable / stale room kept as the room: 20 s (search) and 30 s (F5, invite)
- BR:498 kHostReachTimeout 20 s, BR:499 kHostReachTimeoutManual 30 s, BR:561-601 LeaveUnreachableRoom, checked from the 2 s sync
  (BR:1741-1750); BR:500 kUnreachableMemory 30 min (a room left on time-out is not auto-joined again for 30 min; F5 can).
- Path: failure only (host quit but lobby lingers, or SDR route never comes up). While it runs, route_tx sends the game's packets
  for 127.0.0.1:21030-39 to the dead host, so the game's sign-in goes nowhere.
- Measured: PC start (run at 1796403988): DLL load -> sign-in 28 s instead of 17 s. Lobby joined 992.86; bridge left the room at
  1014.485 (21.6 s incl. 2 s tick); sign-in 1016.149 (+1.7 s). PC run 170343 the same (config lookups 831.4/840.5 failed; sign-in
  843.9-849.5). VM run: bridge READY 179.240, dead room joined 180.420, sign-in 201.832 (28.8 s after the log's first line, 173.0).
- Healthy links for comparison: SDR session accepted 2.6 s after lobby join, config answered 4.1 s after join, direct ICE 5.5 s
  (PC joiner run 162702); report 3: every link up in 1-4 s. Steam gives its first 5003 'timed out' about 10 s after an attempt.
- Recommend: 8 s (search) and 12 s (F5/invite). Aggressive: 5 s / 8 s, but then cut kUnreachableMemory to 5 min so a false positive
  is cheap. Also leave on the first 5003 reset if it comes earlier. Better: do not route the game to a host whose link is not up
  (see recommendation A at the end).
- Risk: cold links on bad NATs can need 5-8 s; a false leave makes the player host alone (auto mode) and blacklists the room.

### 3. OnlineConfig asked from the lobby host: 3.5 s deadline, twice per start
- CC/client/orbit/src/steam_sdr.rs:930 `Instant::now() + 3500 ms` (15 ms polling) in handle_smart_http_client (L904-984); warn at L950
  ("sent no OnlineConfig in 3.5 s; asking the configured server instead"); :965 up to 3500 ms waiting for LOCAL_SERVER_RUNNING;
  :972 upstream read timeout 1500 ms; client sockets 2 s.
- Path: failure only (dead host / link down). Seen 7 times in the r7 logs, two per start (3.6 + 3.8 s; once 6.0 s). These overlap with
  item 2 today, so they are the next limiter once item 2 is shortened.
- Healthy path: cold first fetch 2.1 s (SDR session set-up dominates); second fetch on a direct 0 ms link 0.83 s (about 0.6 s of that
  is unexplained, the server answers at once: needs timestamps in bridge/DLL); local-only lookup -> handler 0.13-0.16 s.
- Recommend: if the bridge has not reported the host link as up (0x0E link ping / 0x09 status), answer from the local fallback at
  once (0 s); if up, deadline 2 s. Keep the answer of the room-join pre-warm (CC/.../steam_sdr.rs:522 prewarm_remote_host sends the
  request and drops the reply "because it isn't waited for"): a kept reply makes the later lookup instant (saves 0.8-2.1 s).
- Risk: below 2.5 s without the link gate a cold first fetch (2.1 s) gets cut off.

### 4. PRUDP server -> game resend interval (flagged)
- CC/quazal/src/prudp.rs:39 RESEND_AFTER 500 ms, doubling per try; :37 RESEND_TICK 200 ms (also the recv timeout, :706);
  resend_unacked L1084-1118: waits 0.5, 1.0, 2.0, 4.0, 8.0 s (resends at +0.5, +1.5, +3.5, +7.5 s).
- Path: normal flow whenever a reliable packet (call reply, push) is lost: each loss stalls that stream >= 0.5 s, a second loss
  1.5 s, a third 3.5 s. Report 2's joiner got 81 % of the host's packets just before it dropped.
- Recommend: first resend 300 ms, backoff capped at 1 s (0.3, 0.6, 1, 1, 1, ...). Faster recovery from burst loss than doubling.
- Risk: spurious resends when RTT > 300 ms (SDR relay 121-183 ms is fine); duplicates are small and de-duplicated.

### 5. PRUDP give-up count (flagged)
- prudp.rs:41 RESEND_TRIES 4. Gives up at about 15.5 s after the first send (the comment says 0.5+1+2+4 s, but the code also waits the
  final 8 s window: `now - p.sent < RESEND_AFTER * 2^tries`). Then `warn!("Client {addr} never acknowledged packet {seq}; giving up")`,
  calls unacked_handler only if `ci.last_seen > p.first`, and KEEPS the connection.
- Path: failure only. Dropping a sequenced reliable packet and keeping the connection leaves that stream stalled for good (likely;
  report 2's suspect, never confirmed because the server.log was gone). The player sees a hang until the 60 s expiry.
- Recommend: give up at about 6 s total (7 tries with the capped backoff above, or tries = 3 on the current doubling = 7.5 s) and,
  on give-up of a signed-in connection, treat it as lost (same path as expiry) instead of keeping a stalled stream.
- Risk: a burst loss longer than 6 s kicks the player instead of leaving a zombie that cannot recover anyway.

### 6. PRUDP client expiry (flagged)
- prudp.rs:35 SESSION_TIMEOUT 60 s (clear_clients L1546-1564, swept at least every 1 s, L718). Expiry -> expired/stale handlers ->
  main.rs:595-608 `gone` -> CC/server/crosscom-server/src/connections.rs:414-421 `gone` -> sessions.rs:837 `connection_lost` (takes the
  player out of sessions it joined but does not host). Never-signed-in connections: :99 SILENT_TIMEOUT 10 s when it has handled nothing,
  :85 ANONYMOUS_LIFETIME 120 s. A clean DISCONNECT (prudp.rs:835-851) removes at once.
- Path: a player or host that vanishes without DISCONNECT (crash, alt-F4, network loss, power) is "there" for 60 s as far as the roster,
  friends' "in a match" state and the host's participant list go (the 6th pass says the same: "about a minute after a player quits").
- Recommend: 30 s (three missed 10 s game pings). Do not go under 25 s.
- Risk: level loads that stall the game's network thread for more than 30 s on slow disks would drop the player; mitigate by also
  counting any packet from the address as activity (quazal/src/lib.rs seen()/heard()), which it may already do.

### 7. A dead host's session is still offered in searches for 60 s
- CC/server/crosscom-server/src/game_session.rs:52 OFFERED_WHILE_HEARD 60 s (heard_lately L56, used L391 in search).
- Path: failure only (host crashed). Joiners keep finding and joining a dead session until it ages out.
- Recommend: 20 s (the host's session updates arrive about every 2 s, its ping every 10 s). Risk: low (hides from search, deletes nothing).

### 8. A refused host take-over cannot ask again for 60 s
- CC/server/crosscom-server/src/sessions.rs:32 RETRY_AFTER 60 s (take_over L887-908; game_session.rs:309-336 migrate_session).
  game_session.rs:41 GONE_AFTER 8 s decides "host gone"; the game's players ask about 10 s after losing the host.
- Path: failure only (host dies). If the first ask comes before GONE_AFTER has passed, the refused player waits 60 s for the next try.
- Recommend: RETRY_AFTER 15 s (the abuse limit stays: each refused ask costs 15 s and MAX_PARTICIPANTS caps the refused list).
  GONE_AFTER 8 s is fine; 6 s possible. Risk: low.

### 9. Bridge first-start delay 3 s
- CC/client/orbit/src/steam_sdr.rs:65 BRIDGE_FIRST_DELAY 3 s (slept at :1762). Why: the launcher process lives about 1.5 s and then
  the real game starts; a bridge spawned from the first process would sign in to Steam and make a lobby only to be killed.
- Path: normal, every start; hidden behind the game's intro videos, visible with skip_intro_videos (PC config): run 170343 had only a
  0.46 s margin between bridge-ready and the game's first config lookup.
- Measured: relaunch 598.722 -> bridge spawn 601.846 -> READY 603.325 (+1.5 s) -> lobby hosted 604.188.
- Recommend: 2.2 s (first process lived 1.6 s). To go lower the DLL needs a positive "this is the real game" signal, not a timer.
- Risk: under about 1.7 s an orphan bridge/lobby from the launcher process appears.

### 10. Address echo held until the bridge has a virtual IP: 20 s
- steam_sdr.rs:201 ECHO_WAITS_FOR_VIP 20 s (echo_answer L2087: answers one zero byte, which the game drops and asks again).
- Path: failure only (Steam not running / bridge down). Normal: VIP arrives with bridge READY, about 5-6 s after start.
- Recommend: 10 s. Risk: if the echo passes unrewritten the game hands out 127.0.0.1 addresses and a joiner is kicked within seconds
  (Dec 2026 note at L2078), so do not go under bridge delay + READY + margin (about 7 s).

### 11. Host-side account provisioning in the bridge
- BR:891 and BR:936 `WaitForSingleObject(pi.hProcess, 3000)` (EnsureLocalMutualFriend L867-897, EnsureLocalFriendAccount L899-956 spawn
  `crosscom-server.exe add-friend|add-account`); BR:1011-1047 HandleRemoteConfigReqAsync up to 5 tries x Sleep(600) (L1024);
  FetchLocalOnlineConfig L961 sockets 2000 ms.
- Path: normal on the host when a new joiner appears (children took 0.06 s in the log, 632.268/632.327); worst case 3 s + 3 s + 3 s
  of retries, longer than the joiner's own 3.5 s deadline, so the joiner has already given up.
- Recommend: answer the OnlineConfig first, provision on a worker; child wait 1 s; retries 5 x 300 ms. Risk: low.

### 12. Bridge supervision
- steam_sdr.rs:68 BRIDGE_FIRST_HELLO 30 s, :69 BRIDGE_SILENCE 10 s (bridge says HELLO every 2 s), :72-73 BRIDGE_RESTART_MIN 2 s /
  MAX 30 s (doubling, L1876-1877), :702 stop_child 3 s.
- Path: failure only. A crash loop or Steam started late climbs to 30 s between tries.
- Recommend: RESTART_MAX 8-10 s, SILENCE 6 s. Risk: more spawn attempts while Steam is down (cheap, exits at once).

### 13. Room list freshness
- BR:1751-1757 join-mode search retry every 8 s without a lobby, background list refresh every 15 s; CC/client/orbit/src/overlay/ui.rs:784
  auto refresh every 12 s while F5 is open (:716 refresh on open); overlay/mod.rs:43 START_DELAY 10 s (F5 not usable for the first 10 s),
  POLL_EVERY 20 s.
- Path: normal. A room created while F5 is open shows up after up to 12 s; a search that found nothing retries after 8 s.
- Recommend: search retry 3 s, overlay refresh 4 s, bridge refresh 5 s, START_DELAY 3 s. Risk: more Steam lobby-list requests.

### 14. Same-address handshake take-over: 20 s
- prudp.rs:113 TAKE_OVER_AFTER 20 s (quiet_signature L1189, takes_over L1203), :110 REPEAT_WINDOW 5 s, :55 MAX_CONNECTIONS_PER_ACCOUNT 4
  (limit_connections_of L1437: ends the oldest, no wait).
- Path: failure only: a restarted game from the same address, when all four signature generations of that address are in use, cannot
  take one until the old connection has been quiet 20 s.
- Recommend: 15 s (a live game pings every 10 s, so go no lower). Risk: stealing a live connection's signature below 12 s.

### 15. Friends presence push throttle
- game_session.rs:66 FRIENDS_TOLD_EVERY 15 s (tell_friends L209-227; after leave L349, delete L304).
- Path: normal. A friend's "in a match" state can stay stale up to 15 s after the player leaves.
- Recommend: 5 s. Risk: CLAUDE.md section 6 says extra now_friends pushes might cause pop-ups; watch for them.

### 16. Sign-in limiters
- CC/server/crosscom-server/src/ticket.rs:60 per address burst 60, 1/s; :61 per account burst 10, refill 1 per 30 s (login_ex L195-262
  answers AccessDenied when empty; tracking pid exempt from the account bucket). rate_limit.rs failed sign-ins: 15 min window,
  10 per address, 10 per name; every joiner on a host arrives from 127.0.0.1 through the bridge proxy, so they share one address key.
- Path: failure/stress only (rapid online/offline or switch cycles). Not seen in the r7 logs (the only AccessDenied there is the second
  of three duplicate LeaveSession calls, server.prev.log:304, harmless).
- Recommend: account burst 30, refill 1 per 5 s; exempt loopback and 10.78.x.y from the failed-sign-in lockout. Risk: low.

### 17. Server supervisor (steam_sdr.rs:755-898)
- mutex 15 s (:755), port-free wait 6 s polled 150 ms (:768-778), 8 attempts, 500 ms sleeps (:787, :882, :886), READY deadline 10 s polled
  100 ms (:846-865), keep_last_server_log 60 s (:898).
- Path: normal start READY in 0.3 s (597.625 -> 597.933); the server also starts twice (launcher process, then the game) which costs about
  0.9 s but is hidden. Failure/restart path pays the port wait and 500 ms sleeps.
- Recommend: sleeps 200 ms, port poll 50 ms. Low value.

### 18. Small and normal-path
- BR:1735-1740 auto-host fallback g_startTime + 2500 ms (observed lobby created 0.47 s after READY because the search answered first).
- steam_sdr.rs:635-651 redirect_online_config up to 25 x 20 ms (0.5 s). lan.rs:20-21 BEACON_INTERVAL 1.5 s, HOST_TTL 7 s (LAN mode only;
  4-5 s and 1 s would feel faster). late_signin.rs:25 TICK 1 s; quick_match.rs TICK 1 s; lobby.rs:265 1 s tick.

### Checked and not a player wait
- peers.rs NO_ANSWER 10 s, QUIET 8 s, FORGET 60 s, STOPPED 3 s, HELLO_AGAIN 20 s: log lines only. lobby_join.rs: logging only (TICK 50 ms).
- announce.rs WAIT 1500 ms / AGAIN_AFTER 120 s: async NAT probe; measured probes finish in 0.1 s. connections.rs timers: statistics only.
- check_host.rs 5 s/3 s: launcher check. relay.rs (PEER_HOLDS 10 min, AFTER_FAILED_JOIN 2 h, OWNER_IDLE 2 min, HELLO_HOLDS 2 min): not on the SDR path.
- online_config.rs REQUEST_DEADLINE 5 s: replies at once (Connection: close). tls.rs IDLE 30 s. split.rs HOLD 2 s. logs.rs 30 s (send_logs = false).
- client/net (keep.rs, check.rs, portmap.rs): background UPnP; log says port forward not needed for 127.0.0.1.
- Bridge: link log every 30 s, IsLobbyMember re-check 1 s (BR:438), relay hint 20 s (BR:637), proxy idle close 120 s (BR:829).

## 2. Timelines (unix seconds; + is elapsed)

Going online, happy path (VM host, run 162637)
- DLL load 1796401597.079; server READY +0.85 s (597.933); game relaunched +1.64 s (598.722, server started again, READY 599.541);
  bridge spawned 601.846 (BRIDGE_FIRST_DELAY 3 s after the relaunch); bridge READY 603.325; no room found -> lobby created 603.798, hosted 604.188
  (+7.1 s); game's "Signing in" 609.441 (+12.3 s, the game's own pacing); sign-in on 21030/21031 614.277-614.671 (+17.2-17.6 s, all four
  connections in 0.4 s). Of the 17 s, ours: about 3 s delay + 1.5 s bridge + 0.5 s lobby; the rest is the game.
- Joiner (PC run 162702): relaunch 624.080; bridge READY 627.553; lobby joined 628.078 (0.25 s) and pre-warm sent; host "no session" 629.40 ->
  accepted 630.675 -> route 631.55 -> direct ICE 633.55; lookup 630.112 -> "Resolved OnlineConfig via Steam Lobby Host" 632.206 (2.1 s;
  host spawned add-friend/add-account 632.268/632.327); second fetch 643.083 -> 643.910 (0.83 s); sign-in 648.722; then 1.3 s of calls.

Going online into a dead room (PC, run at 1796403988)
- Relaunch 988.925; bridge READY 992.458; dead room joined 992.86; lookup 995.803 -> no answer 999.436 (3.6 s); lookup 1003.346 -> no
  answer 1007.159 (3.8 s); SDR attempts "connecting" -> 5003 every ~10 s; bridge leaves 1014.485 ("Couldn't reach the room's host in 20 s"
  ... hosting instead); sign-in 1016.149. About 28 s after DLL load, against 17 s.
- PC run 170343: lookups 827.782 -> 831.416 and 834.443 -> 840.458 (6.0 s) fail; sign-in 843.9-849.5. VM current run: bridge READY 179.240,
  dead room 180.420, lookups 186.044 -> 189.682 and 193.005 -> 196.622 fail, sign-in 201.832 (28.8 s); at 201.958 end_sign_ins closed the
  sign-in just opened (fixed in the 11th pass).

F5 room switch
- PC current run: menus up 1017.374; F5 "Hot-switching" 1018.505; bridge in the new lobby 1018.755 (+0.25 s); "room's server changed ...
  told the game its sign-in is closed" 1018.911 (+0.4 s, within the 500 ms tick); peer linked 1020.485 (+2.0 s); "still sends ... told it
  again" 1023.009 (+4.5 s, ENDED_RETRY); "didn't take" 1027.093; session 126 told again 1036.306, "didn't take" 1046.598; user retried going
  online 1057.024 -> no answer 1060.640 (link to host down); game's own lost-connection "screen 35 to 0 reason 3" 1075.826 (+57 s), again
  1096.189; the user then hot-switched to hosting 1102.573 -> lobby hosted 1102.763 (0.19 s) -> sign-in 1107.848.
- Earlier working-link run (145427): F5 1796397011.804 -> server changed 012.410 (+0.6 s) -> "didn't take" 024.230 (+12.4 s) -> game's own
  lost-connection 044.185 (+32.4 s) -> config resolved in 0.27 s (050.384) -> sign-in on the new host 050.833.
- VM: hot-switch 205.069 -> peer linked 205.464 -> server changed 205.516 -> "didn't take" 215.756/216.768 -> lookup 279.372 -> no answer
  282.987 -> lost-connection 298.180.
- So F5 -> online in the new room is about 33-40 s on a working link (0.4-2 s of machinery, the rest is the game's stale login) against
  an ideal of 3-4 s.

Invite / join (VM host, working link, server.prev.log 00:27:45-49)
- SendInvitation 00:27:45.645 -> joiner's GetInvitationsReceived +68 ms -> the joiner clicked (human) -> "asked for session" 48.859 -> NAT
  probes 48.920-49.018 (0.1 s) -> AcceptInvitation 49.457 -> host AddParticipants 49.618 and 49.844. About 1 s of protocol time after the click.

Leaving a session
- Three LeaveSession calls in 0.14 s (00:28:02.825 / .895 / .962; the second returns AccessDenied, a harmless duplicate), then the
  tell_friends pushes. Later 00:30:40.934-41.153. Nothing waits on our side. Player-gone and host-gone cases are not in these logs: analysed from code only.

## 3. Recommendations in order of gain per effort
A. Do not route the game to a host whose link is not up. Gate the `current` server in pin_sign_in / route_tx on the bridge's link-up
   report (0x0E / 0x09), and after a config time-out keep that sign-in on the own server. Removes the dead-room cost (about 11 s per bad
   start) without any timer being short enough to hurt. Then shorten: item 3 to 2 s with link, 0 s without; item 2 to 8 s / 12 s.
B. F5 between hosts: tick to 100 ms now; the 32-57 s needs the structural fix (item 1). Biggest single wait the user feels.
C. PRUDP: capped-backoff resend (300 ms, cap 1 s), give up at about 6 s and treat as lost, SESSION_TIMEOUT 30 s (items 4-6).
D. Host gone: OFFERED_WHILE_HEARD 20 s, RETRY_AFTER 15 s (items 7-8).
E. Keep the pre-warm OnlineConfig answer; BRIDGE_FIRST_DELAY 2.2 s; ECHO_WAITS_FOR_VIP 10 s; bridge restart max 10 s (items 3, 9, 10, 12).
F. Host provisioning off the config path; room list refresh 4-5 s; sign-in limiter relief (items 11, 13, 16).

Unknown / needs data
- About 0.6 s of every OnlineConfig fetch over SDR on a direct link is unexplained: add timestamps at bridge receive, local server answer
  and DLL deliver.
- Whether a genuine server DISCONNECT (not our forged one) is honoured by the game: worth one test, it decides whether a short
  give-up that closes the connection (item 5) also fixes the F5 hang.
