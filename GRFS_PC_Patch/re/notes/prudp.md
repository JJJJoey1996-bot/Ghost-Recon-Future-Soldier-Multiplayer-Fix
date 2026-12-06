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
  DISCONNECT); CONNECT goes to `AcceptConnect` 0x597c80, which returns the existing connection.
- `HandlePacket` 0x59dbd0 compares the session byte with `[ep+0xf0]` (taken from the first CONNECT or
  CONNECT-ACK while it is 0). A mismatch drops the packet, except a **CONNECT without ACK, which faults the
  connection** (`Fault(0)` at 0x59dc7d). NEED_ACK is answered with an ACK.
- A DISCONNECT with ACK moves state 3 to 0 or 6 to 4. A **DISCONNECT without ACK is passed up only when
  `[ep+0xbc]` is set**, which happens only for an incoming CONNECT (0x59e07d). Every sign-in is a connection
  the game opened, so it ignores the server's DISCONNECT on all of them.

## Losing a connection

- `Fault` 0x59b610 puts the connection in state 4 and cancels its ping (a listener may veto).
  `SetPendingFault` 0x59dba0 stores a reason in `[ep+0xc0]` for the next `Tick`.
- `Tick` 0x59e230: applies a pending fault (0x59e242), faults with reason 2 after the silence time-out
  (0x59e26c), sends a PING after the keep-alive interval (0x59e2da).
- `ClientStreamManager` forwards both fault and disconnect to `ClientProtocolRequestBroker` (0x5624d0,
  0x562470), and both call 0x595fe0 with the reason ignored: to the game a fault and a time-out are the same
  thing, the "lost connection" screen and a fresh sign-in from the online menu.
- Winsock: a failed receive (WSAECONNRESET 10054 included) drops only that buffer (0x59ea54), and
  SIO_UDP_CONNRESET is never turned off. An ICMP "port unreachable" never ends a connection.

## Timers

| What | Stock | Where | Patched (12th pass) |
| :--- | :--- | :--- | :--- |
| Default max resends / silence / keep-alive (P2P streams keep these) | 20 / 5000 ms / 1000 ms | static init 0xcfc4b0 | no |
| Sign-in stream (type 3) silence time-out | 60000 ms | push at 0x56be28 (DX9 0xa4d0e8) | ASI `[Online] SignInSilenceMs` 10000 |
| Sign-in stream keep-alive | 10000 ms | push at 0x56be4b (DX9 0xa4d10b) | ASI `SignInKeepAliveMs` 2000 |
| Resend give-up | the type's max resends, 20 (sends in all, the first included) | `cmp edx,[eax+0x28]` at 0x5a075f (DX9 0xadc13f) | ASI `MaxResends` (`cmp edx, imm8`): 10 in the 12th pass; 0 (13th) = fitted to the sign-in silence when resends are paced, 15 for 10 s |
| Resend delay | send n waits n x 1.25 x (srtt + 4 rttvar), no cap | 0x597740, stored at 0x5978a0 (DX9 0xad19b0, 0xad1b10) | ASI `ResendCapMs` 1000 (13th pass): at least n x 100 ms, at most 1000 ms |

The resend base comes from Jacobson's estimator (0x5724a0: `[ep+0xc4]` = 8 x srtt, `[ep+0xc8]` = 4 x rttvar),
fed only by ACKs of packets sent once, each sample at least 30 ms (0x59b771: 15 ms or less counts as 30, more gets
15 added); srtt starts at 250 ms. Stock, 10 sends then took about 2 s on a 30 ms link and 21 s on a 300 ms one,
with gaps of several seconds late in a burst of loss. Paced (13th pass), 15 sends take 10.5-15 s on any link and
no gap exceeds 1 s. All of this runs on the PRUDP thread (0x59ecb0), which waits for sockets 10 ms at a time
(0xe4c63c): a 15.6 ms tick unless the timer is raised (ASI `HighResolutionTimer`).

The silence check runs on the keep-alive tick, so stock the game noticed a dead sign-in server only after
60-70 s, and a reliable packet nobody acknowledged held the stream 20-48 s before the fault.

## How the patch ends a sign-in on purpose

`v0_fault_connect` + `v0_disconnect` in `steam_sdr.rs` (`cut_sign_in`), and quazal's `send_disconnect` on the
server side, send a CONNECT without ACK on the session byte XOR 0x5A, then the usual DISCONNECT. The game takes
the CONNECT as `Fault(0)` and drops the connection at once. When the server's session byte is 0 the game hasn't
stored one: the CONNECT then carries 0, the game adopts it and marks the connection as opened by the server, so
the DISCONNECT after it is passed up. Nothing of this has run on Windows yet (as of 2026-12-04); the orbit logs
`didn't take the cut of its sign-in` when the game keeps sending after a cut.
