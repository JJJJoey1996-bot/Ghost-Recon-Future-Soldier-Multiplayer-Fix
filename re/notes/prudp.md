# The game's PRUDP stack (Quazal OSDK 1.3.14)

What the patch relies on in the game's own PRUDP code. Found on 2026-12-04 in the DX11 exe; the DX9
addresses were ported with `grfsre.py sig`. Every address, with its DX9 twin, is in `re/addresses.tsv`
(area `prudp`); `python3 re/grfsre.py name <va>` prints a row and `func <va>` shows the code with names.

## Packet (V0, what the game and the embedded crosscom-server speak)

| Bytes | Field |
| :--- | :--- |
| 0, 1 | source and destination vport. The game's sign-in connections use 0x3E/0x3F, the server 0x31 |
| 2 | `type \| flags << 3`. Types: SYN 0, CONNECT 1, DATA 2, DISCONNECT 3, PING 4. Flags: ACK 1, RELIABLE 2, NEED_ACK 4, HAS_SIZE 8 |
| 3 | session byte |
| 4..8 | signature, LE u32. The receiver expects `port << 16 \| ip` of the sender as it sees it (host order, OR-ed): 127.0.0.1:21031 gives 0x7F270001 |
| 8..10 | sequence, LE u16 |
| SYN, CONNECT | 4-byte connection signature |
| HAS_SIZE | LE u16 payload size |
| last | checksum: add up the LE u32 words of the whole-4-byte part, add that sum's 4 bytes to the key 0xE3, then add the leftover bytes (all mod 256). Code: `prudp_checksum` in `client/orbit/src/steam_sdr.rs` |

## Receive path

- `Dispatch` 0x59e500 checks the signature against the sender's address and drops types 1-4 that don't
  match, without a word (a packet a server sends on someone else's sign-in just vanishes). Then it switches
  on the type: DATA and DISCONNECT look up the connection (faulted ones drop it; states 5 and 6 take only
  DISCONNECT). A CONNECT with ACK looks it up too. A **CONNECT without ACK goes to `AcceptConnect` 0x597c80**:
  `GetOrCreateEndPoint` 0x597a10 finds the existing connection (or makes one), then the stream's acceptor has
  to agree. That is the `ConnectionManager` (`[stream+8]`, set by `RegisterStream` 0x5880d0), and its
  `AcceptConnection` 0x58b960 takes it only with `[cm+0xa8]` = 1 (BackEndServices opens with flags 1) and when
  its callback agrees (0x588120). BackEndServices sets that callback (0x5660bd → 0x56b590 → 0x571da0:
  `[cm+0xa0]` = 0x55cf50), which calls 0x55c140: **no payload, or no valid ticket in it, and the CONNECT is
  refused** (`ReleaseEndPoint` 0x597b80, which leaves a connection still in use alone; the packet is dropped).
  So no CONNECT from a server's side ever reaches a live sign-in (found in the 17th pass, Dec 2026).
- `HandlePacket` 0x59dbd0 compares the session byte with `[ep+0xf0]` (taken from the first CONNECT or
  CONNECT-ACK while it is 0). A mismatch drops the packet, except a CONNECT without ACK, which faults the
  connection (`Fault(0)` at 0x59dc7d), but per the point above one only gets here if the acceptor took it.
  NEED_ACK is answered with an ACK. Then it switches on the type (jump table 0x59e218: SYN 0x59df53, CONNECT
  0x59e026, DATA 0x59dd7b, DISCONNECT 0x59de6c, PING 0x59e097).
- A DISCONNECT with ACK moves state 3 to 0 or 6 to 4. A DISCONNECT without ACK (0x59deb8; DX9 0xad8eb8)
  reads a flag from the payload on a stream of type 1 only, then (0x59df15) passes the close up to the
  connection's handler only when **`[ep+0xbc]` is set**, which happens only for an incoming CONNECT
  (0x59e07d), and calls `ReleaseEndPoint`, which leaves a connection still in use alone. Every sign-in is a
  connection the game opened, so stock it ignores the server's DISCONNECT on all of them. The ASI's
  `[Online] HonorServerDisconnect` (17th pass) hooks 0x59deb8: see the last section.
- Endpoint states (`[ep+0xb8]`, vfuncs +0x0 to +0x18 test 0, 1, 3, 4, 5, 6, 2): 0 closed, 1 connecting,
  2 connected, 3 closing, 4 faulted; 5 and 6 are closing states that take only a DISCONNECT. `[ep+0xbc]` =
  opened by the other side (vf+0x1c reads it, +0x40 sets it, +0x44 clears it).

## Losing a connection

- `Fault` 0x59b610: on a connected connection (state 2) or one the other side opened, it puts it in state 4
  (its handler's vf+0x10 may veto; `StreamManager`'s never does), tells the handler (vf+0x8, the reason),
  clears `[ep+0xbc]` and releases it; a connecting or closing one (1 or 3) just goes to state 0.
  `SetPendingFault` 0x59dba0 (vf+0x6c) stores a reason in `[ep+0xc0]` for the next `Tick`; the resend give-up
  uses it on a connected connection (0x5a07e0: reason 2). Nothing clears `[ep+0xc0]` but the endpoint's
  constructor; a second `Fault` on a faulted connection does nothing.
- `Tick` 0x59e230: applies a pending fault (0x59e242), faults with reason 2 after the silence time-out
  (0x59e26c), sends a PING after the keep-alive interval (0x59e2da). It runs only from `Resend` of the
  endpoint's keep-alive PING packet (`[ep+0xa4]`, 0x5a0711), so once per keep-alive interval, and ends by
  rescheduling that packet (0x59e360). The stream's timer list (`[ep+4]+0x14`) is a deadline-ordered map;
  0x5916e0 (DX9 0xaca880; thiscall list, packet) (re)schedules a packet at now + `[packet+0xc0]` ms (packets
  with flag 0x20 at +0x12 carry that timer), replacing its entry; 0x591870 removes one and releases it.
  Every send schedules its resend through 0x5916e0 too (0x5978ad), from any thread, under the stack's lock.
- `ClientStreamManager` forwards both fault and disconnect to `ClientProtocolRequestBroker` (0x5624d0,
  0x562470), and both call 0x595fe0 with the reason ignored: to the game a fault and a time-out are the same
  thing, the "lost connection" screen and a fresh sign-in from the online menu.
- Winsock: a failed receive (WSAECONNRESET 10054 included) drops only that buffer (0x59ea54), and
  SIO_UDP_CONNRESET is never turned off. An ICMP "port unreachable" never ends a connection.

## Timers

| What | Stock | Where | Patched (12th pass) |
| :--- | :--- | :--- | :--- |
| Default max resends / silence / keep-alive (P2P streams keep these) | 20 / 5000 ms / 1000 ms | static init 0xcfc4b0 | no |
| Sign-in stream (type 3) silence time-out | 60000 ms | push at 0x56be28 (DX9 0xa4d0e8) | ASI `[Online] SignInSilenceMs` 30000 (16th pass; 10000 in the 12th-15th), never under `MatchIdleTimeoutMs` + 5 s |
| Sign-in stream keep-alive | 10000 ms | push at 0x56be4b (DX9 0xa4d10b) | ASI `SignInKeepAliveMs` 2000 |
| Resend give-up | the type's max resends, 20 (sends in all, the first included) | `cmp edx,[eax+0x28]` at 0x5a075f (DX9 0xadc13f) | ASI `MaxResends` (`cmp edx, imm8`): 10 in the 12th pass; 0 (13th) = fitted to the sign-in silence when resends are paced, 15 for 10 s, 35 for 30 s (16th) |
| Resend delay | send n waits n x 1.25 x (srtt + 4 rttvar), no cap | 0x597740, stored at 0x5978a0 (DX9 0xad19b0, 0xad1b10) | ASI `ResendCapMs` 1000 (13th pass): at least n x 100 ms, at most 1000 ms |

The resend base comes from Jacobson's estimator (0x5724a0: `[ep+0xc4]` = 8 x srtt, `[ep+0xc8]` = 4 x rttvar),
fed only by ACKs of packets sent once, each sample at least 30 ms (0x59b771: 15 ms or less counts as 30, more gets
15 added); srtt starts at 250 ms. Stock, 10 sends then took about 2 s on a 30 ms link and 21 s on a 300 ms one,
with gaps of several seconds late in a burst of loss. Paced (13th pass), 15 sends take 10.5-15 s on any link and
no gap exceeds 1 s. All of this runs on the PRUDP thread (0x59ecb0), which waits for sockets 10 ms at a time
(0xe4c63c): a 15.6 ms tick unless the timer is raised (ASI `HighResolutionTimer`).

The silence check runs on the keep-alive tick, so stock the game noticed a dead sign-in server only after
60-70 s, and a reliable packet nobody acknowledged held the stream 20-48 s before the fault.

What the silence counts (read in the 16th pass): `HandlePacket` stamps the time of every packet it takes in
(`[ep+0xd8]`, 64-bit, at 0x59dd4a), and `Tick` faults with reason 2 once now minus that stamp exceeds the
silence time-out (0x59e26c-0x59e291), before it sends its PING. The server only answers the game's pings, so a
game that froze hears nothing for as long as it was frozen, and its first tick afterwards ends the sign-in if
the freeze outlasted the time-out. In report 10 (Dec 2026) the match host's game froze 12.4 s and signed in
again afterwards, under the 12th pass's 10 s. Hence the 16th pass's floor: never under the match's silence
limit (`MatchIdleTimeoutMs`) plus 5 s.

## How the patch ends a sign-in on purpose

Orbit's `cut_sign_in` (`steam_sdr.rs`, on a room switch) and quazal's `send_disconnect` (the server gave up
resending to a client still talking, the account signed in from another address, too many connections on one
account) send the server's DISCONNECT without ACK on the connection's own session byte.

The game on its own ignores it (see the receive path). The ASI's `[Online] HonorServerDisconnect` (17th pass,
`ServerDisconnect()` in `dllmain.cpp`) mid-hooks the start of that branch (DX11 0x59deb8, DX9 0xad8eb8; pattern
`8B 46 04 83 78 04 01 75 54 8B 4D 24 51 8D 4C 24 2C`, once in each exe). There esi is the endpoint and ebp the
packet, whose session byte has matched. A connected endpoint (state 2) the game opened (`[ep+0xbc]` = 0) with
no pending fault gets `[ep+0xc0]` = 2, what `SetPendingFault(2, false)` does and what the resend give-up sets.
The next `Tick`, on the same PRUDP thread, calls `Fault(2)`, the path of the game's own time-out: the "lost
connection" screen, then a fresh sign-in from the online menu. It logs `Online: the server at … closed this
game's sign-in (session N) …` (32 times at most). Tick comes with the keep-alive timer, so in the 17th pass the
fault waited up to `SignInKeepAliveMs` (2 s); since the 18th the hook also reschedules the endpoint's PING
packet with 0x5916e0, its wait set to 0 for that call (`PullTickForward`), so Tick and the fault run on the
PRUDP thread's next loop, 10-16 ms on.

Until the 17th pass both also sent, first, a CONNECT without ACK on the session byte XOR 0x5A, meant to reach
`Fault(0)` at 0x59dc7d. It never did: BackEndServices' acceptor refuses a CONNECT without a ticket before
`HandlePacket` sees it (receive path above). Orbit logged `didn't take the cut of its sign-in` in reports 8 and
10, and the game kept the old sign-in (in report 10 it went on working on this PC's server). Orbit also learnt
that CONNECT's XOR'd session as the sign-in's for a moment (`The game's sign-in at … session 176` right after a
cut).
