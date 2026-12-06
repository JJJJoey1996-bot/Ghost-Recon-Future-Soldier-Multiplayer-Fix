// Out-of-Process 64-bit Steam SDR Relay & Lobby Helper (`grfsfix_steam_bridge.exe`)
// Built against Steamworks SDK v1.65 (AppID 480 Spacewar + forced Valve SDR relays).
//
// Features:
// 1. Out-of-process isolation so Steam Input never hijacks Future Soldier controllers/mouse.
// 2. Valve SDR with ICE enabled (direct P2P where both ends allow it, else relayed) + auto-recovers
//    broken sessions on SessionFailed_t. Sessions, data and control messages only with members of
//    our lobby: Spacewar (480) is shared by every Steam user.
// 3. Channel 0 (`UnreliableNoNagle`): Real-time UDP tunnel for Quazal (21030-21039) & P2P (2346+).
//    Includes bi-directional per-(remoteSteamId, remoteSrcPort) local proxy sockets so remote
//    players' Quazal Auth/Secure/Relay traffic reaches the host's `crosscom-server.exe` and
//    replies route cleanly back over SDR!
// 4. Channel 1 (`Reliable`): OnlineConfig HTTP proxy + automatic friend account provisioning
//    on the Lobby Host's embedded `crosscom-server.exe`.
// 5. Smart Lobby Auto-Discovery (`--mode auto|host|join`) checking both Steam Friends'
//    `GetFriendGamePlayed()` and global `RequestLobbyList()` (`proto = "grfs-pc-sdr-2"`).

#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <mmsystem.h>
#include <share.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <deque>
#include <map>
#include <mutex>
#include <random>
#include <set>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#include "steam/steam_api.h"
#include "steam/isteamnetworkingmessages.h"
#include "steam/isteamnetworkingutils.h"

#pragma comment(lib, "ws2_32.lib")
#pragma comment(lib, "winmm.lib")

namespace {

constexpr const char* kAppTagKey = "grfs_app";
constexpr const char* kAppTagVal = "grfs_pc_fix_v2";
constexpr const char* kProtoTag = "grfs-pc-sdr-2";
constexpr int kSdrDataChannel = 0;
constexpr int kSdrCtrlChannel = 1;
constexpr uint16_t kLocalHttpPort = 21080;
constexpr uint16_t kQuazalMinPort = 21030;
constexpr uint16_t kQuazalMaxPort = 21039;
// The top bit of a GFSD frame's number: to or from 127.0.0.1 on the lobby host's machine. A joiner's
// game sent the packet to 127.0.0.1 (the host sends it on from that joiner's proxy), or the host's
// proxy took it from something on its machine (the joiner's game is to see it from 127.0.0.1).
constexpr uint16_t kViaHostLoopback = 0x8000;
// crosscom-server's longest password (accounts.rs MAX_PASSWORD_LEN).
constexpr size_t kMaxPasswordLen = 79;
// Accounts one lobby member may have made on this PC's crosscom-server.
constexpr size_t kMaxAccountsPerPeer = 4;
// Link beats (see WatchFlows): every player this bridge trades packets with gets a "GFSH" on the data
// channel this often, saying how long it is since this bridge last heard from that player.
constexpr auto kBeatEvery = std::chrono::milliseconds(500);
// Beats go on this long after the last game or sign-in packet either way.
constexpr auto kBeatKeep = std::chrono::seconds(60);
// Nothing from a beating player for this long while this PC sends to it, or its beat saying it has
// heard nothing from this PC for this long: the Steam link carries one way only.
constexpr long long kOneWayMs = 2500;
// A player's link is restarted at most once in this time: a second try, if the first new link also
// carries nothing, still comes inside the game's 10 s idle time-out.
constexpr auto kRestartGap = std::chrono::seconds(5);
// A beat's "heard ago" before anything was heard.
constexpr uint32_t kNeverHeard = 0xFFFFFFFFu;

enum class LobbyMode {
    Auto,
    Host,
    Join,
};

FILE* g_log = nullptr;
std::mutex g_logMtx;

void Log(const char* fmt, ...) {
    std::lock_guard<std::mutex> lk(g_logMtx);
    if (!g_log) return;
    va_list ap;
    va_start(ap, fmt);
    // Unix time, as crosscom.log has it, to put the two side by side.
    const long long ms = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::system_clock::now().time_since_epoch()).count();
    std::fprintf(g_log, "[STEAM-SDR %lu %lld.%03lld] ", static_cast<unsigned long>(GetCurrentProcessId()), ms / 1000, ms % 1000);
    std::vfprintf(g_log, fmt, ap);
    std::fprintf(g_log, "\n");
    std::fflush(g_log);
    va_end(ap);
}

std::string NormalizeModeTag(const std::string& raw) {
    if (_stricmp(raw.c_str(), "guerrilla") == 0) return "guerrilla";
    if (_stricmp(raw.c_str(), "pvp") == 0) return "pvp";
    return "coop";
}

void SteamIdToVip(uint64_t sid, uint8_t& outA, uint8_t& outB) {
    uint32_t h = uint32_t(sid ^ (sid >> 32));
    h ^= (h >> 16);
    h *= 0x85EBCA6Bu;
    h ^= (h >> 13);
    uint8_t a = uint8_t((h >> 8) & 0xFF);
    uint8_t b = uint8_t(h & 0xFF);
    if (a == 0) a = 1;
    if (a == 255) a = 254;
    if (b == 0) b = 1;
    if (b == 255) b = 254;
    outA = a;
    outB = b;
}

SOCKET g_ipcSock = INVALID_SOCKET;
sockaddr_in g_gameAddr = {};
bool g_hasGameAddr = false;
std::mutex g_ipcMtx;

uint64_t g_localSteamId = 0;
uint64_t g_currentLobby = 0;
std::atomic<uint64_t> g_lobbyOwner{0};
// This bridge's packet numbers (crosscom-server's answers to remote players), in 0x8000..0xFFFF:
// the game numbers its own below 0x8000, so a peer's duplicate filter never takes one for the other.
// Starts at random (main).
std::atomic<uint16_t> g_txSeq{1};
// The local crosscom-server's HTTP port (`--http-port`, the game's `server` setting).
uint16_t g_httpPort = kLocalHttpPort;
SteamAPICall_t g_pendingCreateLobby = k_uAPICallInvalid;
SteamAPICall_t g_pendingReqList = k_uAPICallInvalid;
SteamAPICall_t g_pendingJoinLobby = k_uAPICallInvalid;
uint64_t g_pendingJoinTarget = 0;  // the lobby g_pendingJoinLobby is entering

LobbyMode g_mode = LobbyMode::Auto;
uint64_t g_targetJoinLobby = 0;
bool g_autoHostTriggered = false;
bool g_relayReady = false;
bool g_manualControl = false;
bool g_manualSearchOnly = false;
std::string g_roomModeTag = "coop";
std::chrono::steady_clock::time_point g_startTime;

std::set<uint64_t> g_knownPeers;
// Everyone in g_currentLobby but us, as of the last SyncLobbyMembers.
std::set<uint64_t> g_lobbyMembers;
// Steam users heard from who aren't in our lobby: when last checked (Steam's member list is asked
// at most once a second per sender).
std::map<uint64_t, std::chrono::steady_clock::time_point> g_rejectedAt;
// The last packet numbers from each remote player bound for the local crosscom-server: small packets
// come twice, and the server gets one.
std::map<uint64_t, std::deque<uint16_t>> g_proxyRxSeqs;

struct PendingCtrlTx {
    uint64_t dstPeer;
    std::vector<uint8_t> payload;
};
std::mutex g_ctrlTxMtx;
std::vector<PendingCtrlTx> g_ctrlTxQueue;

std::mutex g_acctMtx;
std::set<std::string> g_provisionedAccounts;
std::string g_hostUsername;
std::set<std::string> g_lobbyUsernames;
std::set<std::pair<std::string, std::string>> g_friendedPairs;
// The accounts each lobby member had made here (kMaxAccountsPerPeer at most).
std::map<uint64_t, std::set<std::string>> g_peerAccounts;

// Bi-directional per-(remoteSteamId, remoteSrcPort) UDP proxy socket for local crosscom-server.exe
struct ServerProxySock {
    SOCKET sock = INVALID_SOCKET;
    uint64_t remotePeer = 0;
    uint16_t remoteSrcPort = 0;
    std::chrono::steady_clock::time_point lastActive;
};
std::map<std::pair<uint64_t, uint16_t>, ServerProxySock> g_serverProxies;

void SendToGame(const void* buf, int len) {
    std::lock_guard<std::mutex> lk(g_ipcMtx);
    if (g_ipcSock == INVALID_SOCKET || !g_hasGameAddr) return;
    sendto(g_ipcSock, reinterpret_cast<const char*>(buf), len, 0,
           reinterpret_cast<const sockaddr*>(&g_gameAddr), sizeof(g_gameAddr));
}

void SendHelloToGame() {
    if (!g_localSteamId) return;
    const char* persona = SteamFriends() ? SteamFriends()->GetPersonaName() : "Ghost";
    if (!persona) persona = "Ghost";
    size_t nlen = std::strlen(persona);
    if (nlen > 63) nlen = 63;

    uint8_t a = 1, b = 1;
    SteamIdToVip(g_localSteamId, a, b);

    std::vector<uint8_t> pkt(5 + 8 + 3 + nlen);
    std::memcpy(&pkt[0], "GFS1", 4);
    pkt[4] = 0x01; // HELLO
    std::memcpy(&pkt[5], &g_localSteamId, 8);
    pkt[13] = a;
    pkt[14] = b;
    pkt[15] = uint8_t(nlen);
    if (nlen > 0) std::memcpy(&pkt[16], persona, nlen);
    SendToGame(pkt.data(), int(pkt.size()));
}

void SendLobbyStatusToGame() {
    if (!g_localSteamId) return;
    uint64_t owner = g_lobbyOwner.load();
    uint8_t pkt[5 + 8 + 8 + 3];
    std::memcpy(&pkt[0], "GFS1", 4);
    pkt[4] = 0x09; // LOBBY_STATUS
    std::memcpy(&pkt[5], &g_currentLobby, 8);
    std::memcpy(&pkt[13], &owner, 8);
    pkt[21] = g_relayReady ? 1 : 0;
    pkt[22] = uint8_t(std::min<size_t>(g_knownPeers.size(), 255));
    pkt[23] = static_cast<uint8_t>(g_mode);
    SendToGame(pkt, sizeof(pkt));
}

std::string CurrentHostDisplayName() {
    {
        std::lock_guard<std::mutex> lk(g_acctMtx);
        if (!g_hostUsername.empty()) return g_hostUsername;
    }
    const char* persona = SteamFriends() ? SteamFriends()->GetPersonaName() : "Ghost";
    return (persona && *persona) ? std::string(persona) : std::string("Ghost");
}

void SendHostDiagToGame() {
    if (!g_localSteamId) return;
    std::string mode = g_roomModeTag;
    if (g_currentLobby != 0 && SteamMatchmaking()) {
        const char* m = SteamMatchmaking()->GetLobbyData(CSteamID(g_currentLobby), "mode");
        if (m && *m) mode = NormalizeModeTag(m);
    }

    int32_t pingMs = -1;
    uint8_t isIce = 0;
    uint64_t owner = g_lobbyOwner.load();
    if (owner != 0 && owner != g_localSteamId && SteamNetworkingMessages()) {
        SteamNetworkingIdentity id;
        id.Clear();
        id.SetSteamID64(owner);
        SteamNetConnectionInfo_t connInfo = {};
        SteamNetConnectionRealTimeStatus_t quickStatus = {};
        ESteamNetworkingConnectionState st =
            SteamNetworkingMessages()->GetSessionConnectionInfo(id, &connInfo, &quickStatus);
        if (st == k_ESteamNetworkingConnectionState_Connected) {
            // Linked: the game's DLL moves its sign-in to the host's server on this (0 until Steam
            // has measured a ping).
            pingMs = quickStatus.m_nPing >= 0 ? quickStatus.m_nPing : 0;
            isIce = ((connInfo.m_nFlags & k_nSteamNetworkConnectionInfoFlags_Relayed) == 0) ? 1 : 0;
        }
    }

    size_t mlen = std::min<size_t>(mode.size(), 32);
    std::vector<uint8_t> pkt(5 + 4 + 1 + 1 + mlen + 8);
    std::memcpy(&pkt[0], "GFS1", 4);
    pkt[4] = 0x0E; // HOST_DIAG
    std::memcpy(&pkt[5], &pingMs, 4);
    pkt[9] = isIce;
    pkt[10] = uint8_t(mlen);
    if (mlen > 0) std::memcpy(&pkt[11], mode.data(), mlen);
    std::memcpy(&pkt[11 + mlen], &owner, 8); // the owner the ping is about
    SendToGame(pkt.data(), int(pkt.size()));
}

const char* LinkStateName(ESteamNetworkingConnectionState s) {
    switch (s) {
        case k_ESteamNetworkingConnectionState_None: return "no session";
        case k_ESteamNetworkingConnectionState_Connecting: return "connecting";
        case k_ESteamNetworkingConnectionState_FindingRoute: return "finding a route";
        case k_ESteamNetworkingConnectionState_Connected: return "connected";
        case k_ESteamNetworkingConnectionState_ClosedByPeer: return "closed by the other side";
        case k_ESteamNetworkingConnectionState_ProblemDetectedLocally: return "problem detected here";
        default: return "other";
    }
}

// What was last logged of each lobby member's link (see LogLinks).
struct LinkSeen {
    int state = -1;
    bool relayed = false;
    std::chrono::steady_clock::time_point logged{};
};
std::map<uint64_t, LinkSeen> g_links;

// Each lobby member's traffic on the data channel as this bridge sees it (see WatchFlows). Used by
// the main loop alone.
struct PeerFlow {
    std::chrono::steady_clock::time_point dataTx{};     // the last game or sign-in packet sent to it
    std::chrono::steady_clock::time_point dataRx{};     // the last one from it
    std::chrono::steady_clock::time_point anyRx{};      // the last packet or beat from it
    std::chrono::steady_clock::time_point beatTx{};
    std::chrono::steady_clock::time_point beatRx{};
    std::chrono::steady_clock::time_point restarted{};  // this bridge's last restart of the link
    uint32_t heardAgoMs = kNeverHeard;  // its last beat: since it last heard from this PC
    bool beats = false;                 // its bridge sends beats (Dec 2026 on)
    bool awaitingBack = false;          // restarted, and nothing heard from it since
    uint32_t refused = 0;               // packets for it Steam refused since the last note
    int refusedWith = 0;                // the last refusal's EResult
    std::chrono::steady_clock::time_point refusedLogged{};
};
std::map<uint64_t, PeerFlow> g_flows;

long long MsSince(std::chrono::steady_clock::time_point then, std::chrono::steady_clock::time_point now) {
    return std::chrono::duration_cast<std::chrono::milliseconds>(now - then).count();
}

// "direct (ICE)", or "relayed via hkg, the other side at tyo".
std::string RouteText(const SteamNetConnectionInfo_t& info) {
    if ((info.m_nFlags & k_nSteamNetworkConnectionInfoFlags_Relayed) == 0) return "direct (ICE)";
    return std::string("relayed via ") + SteamNetworkingPOPIDRender(info.m_idPOPRelay).c_str() +
           ", the other side at " + SteamNetworkingPOPIDRender(info.m_idPOPRemote).c_str();
}

// A share of packets that got through. Steam gives -1 when it has no figures yet (it printed as
// "-100%").
std::string Share(float quality) {
    if (quality < 0.0f) return "n/a";
    char buf[16];
    std::snprintf(buf, sizeof(buf), "%.0f%%", quality * 100.0f);
    return buf;
}

// `peer`'s link as Steam has it now, and in `text` for the log.
ESteamNetworkingConnectionState LinkNow(uint64_t peer, std::string* text) {
    SteamNetworkingIdentity id;
    id.Clear();
    id.SetSteamID64(peer);
    SteamNetConnectionInfo_t info = {};
    SteamNetConnectionRealTimeStatus_t st = {};
    const ESteamNetworkingConnectionState state = SteamNetworkingMessages()->GetSessionConnectionInfo(id, &info, &st);
    if (state != k_ESteamNetworkingConnectionState_Connected) {
        *text = LinkStateName(state);
        return state;
    }
    char buf[256];
    std::snprintf(buf, sizeof(buf), "%s, ping %d ms, packets through %s here / %s there, out %.1f KB/s, in %.1f KB/s, queued %d bytes",
                  RouteText(info).c_str(), st.m_nPing, Share(st.m_flConnectionQualityLocal).c_str(),
                  Share(st.m_flConnectionQualityRemote).c_str(), st.m_flOutBytesPerSec / 1024.0f,
                  st.m_flInBytesPerSec / 1024.0f, st.m_cbPendingUnreliable + st.m_cbPendingReliable);
    *text = buf;
    return state;
}

// Each lobby member's Steam link, logged when its state or route changes and every 30 s while
// connected: direct (ICE) or through Valve's relays, the ping and the share of packets that get
// through. Everything the games send each other and to the host's server crosses it, so a slow
// join is a slow link here (or many packets lost on it).
void LogLinks() {
    if (!SteamNetworkingMessages()) return;
    const auto now = std::chrono::steady_clock::now();
    for (uint64_t peer : g_lobbyMembers) {
        SteamNetworkingIdentity id;
        id.Clear();
        id.SetSteamID64(peer);
        SteamNetConnectionInfo_t info = {};
        SteamNetConnectionRealTimeStatus_t st = {};
        const ESteamNetworkingConnectionState state = SteamNetworkingMessages()->GetSessionConnectionInfo(id, &info, &st);
        const bool connected = state == k_ESteamNetworkingConnectionState_Connected;
        const bool relayed = (info.m_nFlags & k_nSteamNetworkConnectionInfoFlags_Relayed) != 0;
        LinkSeen& seen = g_links[peer];
        const bool changed = int(state) != seen.state || (connected && relayed != seen.relayed);
        if (!changed && !(connected && now - seen.logged >= std::chrono::seconds(30))) continue;
        seen.state = int(state);
        seen.relayed = relayed;
        seen.logged = now;
        if (!connected) {
            if (state == k_ESteamNetworkingConnectionState_ClosedByPeer ||
                state == k_ESteamNetworkingConnectionState_ProblemDetectedLocally) {
                Log("Steam SDR link to %016llX: %s (reason=%d: %s)", (unsigned long long)peer,
                    LinkStateName(state), info.m_eEndReason, info.m_szEndDebug);
            } else {
                Log("Steam SDR link to %016llX: %s", (unsigned long long)peer, LinkStateName(state));
            }
            continue;
        }
        Log("Steam SDR link to %016llX: connected, %s, ping %d ms, packets through %s here / %s there, "
            "out %.1f KB/s, in %.1f KB/s, queued %d bytes",
            (unsigned long long)peer, RouteText(info).c_str(), st.m_nPing,
            Share(st.m_flConnectionQualityLocal).c_str(), Share(st.m_flConnectionQualityRemote).c_str(),
            st.m_flOutBytesPerSec / 1024.0f, st.m_flInBytesPerSec / 1024.0f,
            st.m_cbPendingUnreliable + st.m_cbPendingReliable);
    }
    for (auto it = g_links.begin(); it != g_links.end();) {
        if (g_lobbyMembers.count(it->first) == 0) {
            it = g_links.erase(it);
        } else {
            ++it;
        }
    }
}

// Something came from `peer` on the data channel: a game or sign-in packet (`data`), or a beat.
void NoteHeard(uint64_t peer, bool data) {
    const auto now = std::chrono::steady_clock::now();
    PeerFlow& f = g_flows[peer];
    if (f.awaitingBack) {
        f.awaitingBack = false;
        std::string link;
        LinkNow(peer, &link);
        Log("Steam SDR link to %016llX carries again %lld ms after its restart: %s", (unsigned long long)peer,
            MsSince(f.restarted, now), link.c_str());
    }
    f.anyRx = now;
    if (data) f.dataRx = now;
}

// A beat from `peer`: ["GFSH"][u32 ms since it last heard from this PC, kNeverHeard if never].
void NoteBeat(uint64_t peer, const uint8_t* beat) {
    uint32_t heard = kNeverHeard;
    std::memcpy(&heard, beat + 4, 4);
    PeerFlow& f = g_flows[peer];
    if (!f.beats) {
        f.beats = true;
        Log("Steam SDR link to %016llX: its bridge sends link beats too, so a link that stops carrying one way is restarted",
            (unsigned long long)peer);
    }
    f.heardAgoMs = heard;
    f.beatRx = std::chrono::steady_clock::now();
    NoteHeard(peer, false);
}

// Steam keeps a link "connected" for about 16 s after it stops carrying one way. In Dec 2026 two
// co-op matches over Valve's Hong Kong relay (15 and 30 min in) lost every packet from the host while
// the joiner's still reached it; the joiner's game dropped the host after its 10 s idle time-out,
// and only then did Steam give the link up and make a new one through Tokyo (in about 2 s). So each
// bridge beats twice a second to every player it trades packets with, saying how long since it last
// heard from that player. When this PC sends to a player whose bridge beats and hears nothing from it
// for kOneWayMs, or its beat says it has heard nothing from this PC for as long, the link is closed
// here: the next packet opens a new one on a route that works now, inside the game's 10 s.
void WatchFlows() {
    if (!SteamNetworkingMessages()) return;
    using Clock = std::chrono::steady_clock;
    const auto now = Clock::now();
    const Clock::time_point never{};
    for (auto it = g_flows.begin(); it != g_flows.end();) {
        const uint64_t peer = it->first;
        PeerFlow& f = it->second;
        if (g_lobbyMembers.count(peer) == 0) {
            it = g_flows.erase(it);
            continue;
        }
        ++it;
        SteamNetworkingIdentity id;
        id.Clear();
        id.SetSteamID64(peer);

        const Clock::time_point lastData = std::max(f.dataTx, f.dataRx);
        if (lastData != never && now - lastData < kBeatKeep && now - f.beatTx >= kBeatEvery) {
            f.beatTx = now;
            const uint32_t heard = f.anyRx == never ? kNeverHeard
                                                    : uint32_t(std::min<long long>(MsSince(f.anyRx, now), kNeverHeard - 1));
            uint8_t beat[8];
            std::memcpy(beat, "GFSH", 4);
            std::memcpy(beat + 4, &heard, 4);
            SteamNetworkingMessages()->SendMessageToUser(
                id, beat, sizeof(beat), k_nSteamNetworkingSend_UnreliableNoNagle | k_nSteamNetworkingSend_AutoRestartBrokenSession,
                kSdrDataChannel);
        }

        if (f.refused > 0 && (f.refusedLogged == never || now - f.refusedLogged >= std::chrono::seconds(10))) {
            Log("Steam refused %u packet(s) for %016llX since the last note (EResult %d)", f.refused,
                (unsigned long long)peer, f.refusedWith);
            f.refused = 0;
            f.refusedLogged = now;
        }

        // Only while this PC sends to it, its bridge beats, and not just after a restart.
        if (!f.beats || f.dataTx == never || now - f.dataTx > std::chrono::seconds(2)) continue;
        if (f.restarted != never && now - f.restarted < kRestartGap) continue;
        const long long quietMs = f.anyRx == never ? 0 : MsSince(f.anyRx, now);
        const bool deaf = quietMs >= kOneWayMs;
        const bool unheard = now - f.beatRx < std::chrono::seconds(1) && f.heardAgoMs != kNeverHeard &&
                             f.heardAgoMs >= uint32_t(kOneWayMs);
        if (!deaf && !unheard) continue;
        // A link Steam doesn't have up is Steam's to mend (the next send restarts a broken one).
        std::string link;
        if (LinkNow(peer, &link) != k_ESteamNetworkingConnectionState_Connected) continue;
        if (deaf) {
            Log("Steam SDR link to %016llX: nothing from it for %.1f s while this PC sends to it, yet Steam has the link up "
                "(%s): restarting the link so Steam finds a route that works",
                (unsigned long long)peer, quietMs / 1000.0, link.c_str());
        } else {
            Log("Steam SDR link to %016llX: it has heard nothing from this PC for %.1f s, yet Steam has the link up "
                "(%s): restarting the link so Steam finds a route that works",
                (unsigned long long)peer, f.heardAgoMs / 1000.0, link.c_str());
        }
        SteamNetworkingMessages()->CloseSessionWithUser(id);
        f.restarted = now;
        f.awaitingBack = true;
    }
}

// Steam's own networking messages (route changes, time-outs, problems it detects), at most 60 a
// minute. Steam calls this from its own threads, holding its locks: no Steamworks calls here, and
// Log takes its own lock.
void SteamNetDebugOutput(ESteamNetworkingSocketsDebugOutputType type, const char* msg) {
    static std::mutex mtx;
    static std::chrono::steady_clock::time_point windowStart{};
    static int inWindow = 0;
    static int skipped = 0;
    int skippedBefore = 0;
    {
        std::lock_guard<std::mutex> lk(mtx);
        const auto now = std::chrono::steady_clock::now();
        if (now - windowStart >= std::chrono::minutes(1)) {
            windowStart = now;
            inWindow = 0;
            skippedBefore = skipped;
            skipped = 0;
        }
        if (++inWindow > 60) {
            ++skipped;
            return;
        }
    }
    if (skippedBefore > 0) Log("Steam networking: %d message(s) left out in the minute before", skippedBefore);
    const char* level = type <= k_ESteamNetworkingSocketsDebugOutputType_Error       ? "error"
                        : type == k_ESteamNetworkingSocketsDebugOutputType_Important ? "important"
                        : type == k_ESteamNetworkingSocketsDebugOutputType_Warning   ? "warning"
                                                                                     : "note";
    std::string line(msg ? msg : "");
    while (!line.empty() && (line.back() == '\n' || line.back() == '\r')) line.pop_back();
    Log("Steam networking %s: %s", level, line.c_str());
}

void CloseAllServerProxies() {
    for (auto& [k, ps] : g_serverProxies) {
        closesocket(ps.sock);
    }
    g_serverProxies.clear();
}

void NotifyPeerToGame(uint64_t peerId, bool isHost) {
    if (peerId == 0 || peerId == g_localSteamId) return;
    uint8_t a = 1, b = 2;
    SteamIdToVip(peerId, a, b);
    uint8_t pkt[5 + 8 + 3];
    std::memcpy(&pkt[0], "GFS1", 4);
    pkt[4] = 0x02; // PEER_ADD
    std::memcpy(&pkt[5], &peerId, 8);
    pkt[13] = a;
    pkt[14] = b;
    pkt[15] = isHost ? 1 : 0;
    SendToGame(pkt, sizeof(pkt));

    if (isHost) {
        g_lobbyOwner.store(peerId);
    }
    if (g_knownPeers.insert(peerId).second) {
        Log("Registered Steam peer %016llX -> virtual IP 10.78.%u.%u (isHost=%d)",
            (unsigned long long)peerId, unsigned(a), unsigned(b), isHost ? 1 : 0);
    }
}

void SyncLobbyMembers(uint64_t lobbyId) {
    if (!lobbyId || !SteamMatchmaking()) return;
    CSteamID lid(lobbyId);
    uint64_t prevOwner = g_lobbyOwner.load();
    uint64_t owner = SteamMatchmaking()->GetLobbyOwner(lid).ConvertToUint64();
    if (owner) {
        g_lobbyOwner.store(owner);
        if (prevOwner != 0 && prevOwner != owner) {
            CloseAllServerProxies();
            Log("Lobby owner migrated %016llX -> %016llX",
                (unsigned long long)prevOwner, (unsigned long long)owner);
            if (owner == g_localSteamId) {
                std::string hostName = CurrentHostDisplayName();
                SteamMatchmaking()->SetLobbyData(lid, kAppTagKey, kAppTagVal);
                SteamMatchmaking()->SetLobbyData(lid, "proto", kProtoTag);
                SteamMatchmaking()->SetLobbyData(lid, "mode", g_roomModeTag.c_str());
                SteamMatchmaking()->SetLobbyData(lid, "host_name", hostName.c_str());
                SteamMatchmaking()->SetLobbyData(lid, "ver", "1.8");
            }
        }
    }
    std::set<uint64_t> members;
    int count = SteamMatchmaking()->GetNumLobbyMembers(lid);
    for (int i = 0; i < count; ++i) {
        uint64_t member = SteamMatchmaking()->GetLobbyMemberByIndex(lid, i).ConvertToUint64();
        if (member && member != g_localSteamId) {
            members.insert(member);
            NotifyPeerToGame(member, member == owner);
        }
    }
    // Players who left get no more broadcasts, and what they send is dropped from now on.
    for (auto it = g_knownPeers.begin(); it != g_knownPeers.end();) {
        if (members.count(*it) == 0) {
            Log("Steam peer %016llX left the lobby", (unsigned long long)*it);
            g_proxyRxSeqs.erase(*it);
            it = g_knownPeers.erase(it);
        } else {
            ++it;
        }
    }
    g_lobbyMembers.swap(members);
    SendLobbyStatusToGame();
    SendHostDiagToGame();
}

// Leaving a lobby: nothing of its players is kept.
void ForgetLobbyPeers() {
    CloseAllServerProxies();
    g_knownPeers.clear();
    g_lobbyMembers.clear();
    g_proxyRxSeqs.clear();
}

// Whether `sid` is in our lobby. Only lobby members get a session, have their packets delivered, or
// use the control channel: Spacewar (480) is shared by every Steam user, any of whom could otherwise
// send this bridge packets for the game, OnlineConfig answers, or accounts to create.
bool IsLobbyMember(uint64_t sid) {
    if (sid == 0 || sid == g_localSteamId || g_currentLobby == 0) return false;
    if (g_lobbyMembers.count(sid)) return true;
    // A player who just joined can be heard from before LobbyChatUpdate_t: Steam's member list is
    // asked, at most once a second per sender.
    auto now = std::chrono::steady_clock::now();
    auto rej = g_rejectedAt.find(sid);
    const bool firstTime = rej == g_rejectedAt.end();
    if (!firstTime && now - rej->second < std::chrono::seconds(1)) return false;
    if (SteamMatchmaking()) {
        CSteamID lid(g_currentLobby);
        int n = SteamMatchmaking()->GetNumLobbyMembers(lid);
        for (int i = 0; i < n; ++i) {
            if (SteamMatchmaking()->GetLobbyMemberByIndex(lid, i).ConvertToUint64() == sid) {
                g_rejectedAt.erase(sid);
                SyncLobbyMembers(g_currentLobby);
                return true;
            }
        }
    }
    if (firstTime) {
        Log("Ignoring Steam user %016llX: not in our lobby", (unsigned long long)sid);
        if (g_rejectedAt.size() >= 256) g_rejectedAt.clear();
    }
    g_rejectedAt[sid] = now;
    return false;
}

// Whether `seq` from `peer` came already (its second copy) on the way to crosscom-server.
bool SeenRecently(uint64_t peer, uint16_t seq) {
    auto& ring = g_proxyRxSeqs[peer];
    if (std::find(ring.begin(), ring.end(), seq) != ring.end()) return true;
    if (ring.size() >= 64) ring.pop_front();
    ring.push_back(seq);
    return false;
}

// Whether lobby member `peer` may have account `user` on this PC's crosscom-server: its own few,
// not one for every name it can make up.
bool AllowAccountFor(uint64_t peer, const std::string& user) {
    std::lock_guard<std::mutex> lk(g_acctMtx);
    auto& names = g_peerAccounts[peer];
    if (names.count(user)) return true;
    if (names.size() >= kMaxAccountsPerPeer) return false;
    names.insert(user);
    return true;
}

void StartHostLobby() {
    if (g_currentLobby != 0 || g_pendingCreateLobby != k_uAPICallInvalid || !SteamMatchmaking()) return;
    g_pendingCreateLobby = SteamMatchmaking()->CreateLobby(k_ELobbyTypePublic, 16);
    Log("Creating Steam SDR Lobby (max=16, mode=%s)...", g_roomModeTag.c_str());
}

// Lobbies whose host has this PC's account name. This PC's game would sign in on the host's server
// as the host's own account there (every new install is "Ghost" / "offline"): one player for two
// games.
std::set<uint64_t> g_sameNameLobbies;

// A room auto mode joined from the lobby search (see LeaveUnreachableRoom).
uint64_t g_searchJoinPending = 0;
// A room this PC entered as a member, until its host's link is up (see LeaveUnreachableRoom).
uint64_t g_awaitHostLobby = 0;
bool g_awaitHostFromSearch = false;
std::chrono::steady_clock::time_point g_awaitHostSince{};
// Rooms left because their host couldn't be reached while this PC's own Steam network worked: the
// search doesn't join them again for kUnreachableMemory, across restarts of the game (F5 still can).
std::map<uint64_t, long long> g_unreachableLobbies; // lobby -> unix time it was left
constexpr auto kHostReachTimeout = std::chrono::seconds(10);       // a room the search joined
constexpr auto kHostReachTimeoutManual = std::chrono::seconds(15); // F5, a friend's invite
constexpr long long kUnreachableMemory = 30 * 60;                  // seconds
bool g_relayCurrent = false; // Steam's relay network is up here (see WatchRelayNetwork)

std::wstring UnreachableRoomsPath() {
    wchar_t exe[MAX_PATH] = {};
    DWORD n = GetModuleFileNameW(nullptr, exe, MAX_PATH);
    std::wstring dir(exe, n);
    size_t slash = dir.find_last_of(L"\\/");
    dir = slash == std::wstring::npos ? std::wstring(L".") : dir.substr(0, slash);
    return dir + L"\\GRFSFIX_unreachable_rooms.txt";
}

// Rooms left as unreachable in the last kUnreachableMemory, kept by an earlier run.
void LoadUnreachableRooms() {
    FILE* f = _wfopen(UnreachableRoomsPath().c_str(), L"r");
    if (!f) return;
    const long long now = (long long)std::time(nullptr);
    unsigned long long lobby = 0;
    long long at = 0;
    while (std::fscanf(f, "%llx %lld", &lobby, &at) == 2) {
        if (lobby != 0 && now - at >= 0 && now - at < kUnreachableMemory) g_unreachableLobbies[lobby] = at;
    }
    std::fclose(f);
    if (!g_unreachableLobbies.empty()) {
        Log("Auto mode skips %zu room(s) whose host couldn't be reached in the last %lld min (F5 can still join them)",
            g_unreachableLobbies.size(), kUnreachableMemory / 60);
    }
}

void SaveUnreachableRooms() {
    FILE* f = _wfopen(UnreachableRoomsPath().c_str(), L"w");
    if (!f) return;
    for (const auto& [lobby, at] : g_unreachableLobbies) std::fprintf(f, "%016llX %lld\n", (unsigned long long)lobby, at);
    std::fclose(f);
}

bool IsUnreachableRoom(uint64_t lobby) {
    auto it = g_unreachableLobbies.find(lobby);
    return it != g_unreachableLobbies.end() && (long long)std::time(nullptr) - it->second < kUnreachableMemory;
}

// Tells the game a room was left because its host couldn't be reached (GFS1 0x10: the lobby, its
// host, the seconds waited, whether this PC's own relay network was up, whether this PC hosts now).
void SendHostUnreachableToGame(uint64_t lobby, uint64_t owner, int secs, bool hostingNow) {
    uint8_t pkt[5 + 8 + 8 + 3];
    std::memcpy(&pkt[0], "GFS1", 4);
    pkt[4] = 0x10; // HOST_UNREACHABLE
    std::memcpy(&pkt[5], &lobby, 8);
    std::memcpy(&pkt[13], &owner, 8);
    pkt[21] = uint8_t(std::min(secs, 255));
    pkt[22] = g_relayCurrent ? 1 : 0;
    pkt[23] = hostingNow ? 1 : 0;
    SendToGame(pkt, sizeof(pkt));
}

// A room's host Steam can't link this PC to leaves the game signing in on nothing: each try of the
// game's ends in a time-out ("screen 35 to 0 for its reason 3" every 15-20 s), for good. A player's
// game sat 75 s on "Timed out attempting to connect" until that host left, and two PCs F5-joined each
// other's rooms for minutes with no link (Dec 2026). So a room entered any way (search, F5, invite)
// whose host's link isn't up after kHostReachTimeout (search) or kHostReachTimeoutManual is left,
// the game is told why, and this PC hosts instead, so the game signs in on its own server at once.
void LeaveUnreachableRoom() {
    if (g_awaitHostLobby == 0) return;
    const uint64_t owner = g_lobbyOwner.load();
    if (g_currentLobby != g_awaitHostLobby || owner == g_localSteamId) {
        g_awaitHostLobby = 0;
        return;
    }
    if (owner != 0 && SteamNetworkingMessages()) {
        SteamNetworkingIdentity id;
        id.Clear();
        id.SetSteamID64(owner);
        SteamNetConnectionInfo_t info = {};
        SteamNetConnectionRealTimeStatus_t st = {};
        if (SteamNetworkingMessages()->GetSessionConnectionInfo(id, &info, &st) == k_ESteamNetworkingConnectionState_Connected) {
            const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - g_awaitHostSince).count();
            Log("Linked to the room's host %016llX %lld ms after joining Steam Lobby %016llX (%s)", (unsigned long long)owner,
                (long long)ms, (unsigned long long)g_currentLobby,
                (info.m_nFlags & k_nSteamNetworkConnectionInfoFlags_Relayed) ? "relayed" : "direct");
            g_awaitHostLobby = 0;
            // At once rather than on the next 2 s tick: the game's DLL then moves the game's
            // sign-in to the host's server.
            SendHostDiagToGame();
            return;
        }
    }
    const auto timeout = g_awaitHostFromSearch ? kHostReachTimeout : kHostReachTimeoutManual;
    if (std::chrono::steady_clock::now() - g_awaitHostSince < timeout) return;
    const uint64_t lobby = g_currentLobby;
    Log("Couldn't reach the room's host %016llX in %d s: left Steam Lobby %016llX, hosting instead%s",
        (unsigned long long)owner, int(timeout.count()), (unsigned long long)lobby,
        g_relayCurrent ? "" : " (this PC's own Steam relay network isn't up either: see the Relay Network lines)");
    // A host this PC couldn't reach while its own Steam network worked is likely out of reach for
    // a while: remembered. With this PC's own network down, nothing is learnt about that host.
    if (g_relayCurrent) {
        g_unreachableLobbies[lobby] = (long long)std::time(nullptr);
        SaveUnreachableRooms();
    }
    g_awaitHostLobby = 0;
    if (SteamMatchmaking()) SteamMatchmaking()->LeaveLobby(CSteamID(lobby));
    g_currentLobby = 0;
    g_lobbyOwner.store(0);
    ForgetLobbyPeers();
    SendLobbyStatusToGame();
    SendHostDiagToGame();
    g_autoHostTriggered = true;
    StartHostLobby();
    SendHostUnreachableToGame(lobby, owner, int(timeout.count()), true);
}

const char* AvailName(ESteamNetworkingAvailability a) {
    switch (a) {
        case k_ESteamNetworkingAvailability_CannotTry: return "can't try";
        case k_ESteamNetworkingAvailability_Failed: return "failed";
        case k_ESteamNetworkingAvailability_Previously: return "lost";
        case k_ESteamNetworkingAvailability_Retrying: return "retrying";
        case k_ESteamNetworkingAvailability_NeverTried: return "not tried";
        case k_ESteamNetworkingAvailability_Waiting: return "waiting";
        case k_ESteamNetworkingAvailability_Attempting: return "attempting";
        case k_ESteamNetworkingAvailability_Current: return "up";
        default: return "unknown";
    }
}

// Steam's relay network on this PC: every P2P link Steam makes (even a direct one on a LAN) needs
// it, since a link's set-up asks for this PC's place among the relays. A Windows Sandbox behind a
// PC whose proxy had a TUN adapter on never got it in 10 minutes, and no link to anyone came up
// ("Timed out attempting to connect", the other side never asked; Dec 2026). Logged when it
// changes, with a hint once if it isn't up 20 s after start.
void WatchRelayNetwork() {
    static int lastAvail = 1000, lastConfig = 1000, lastRelay = 1000;
    static bool hinted = false;
    if (!SteamNetworkingUtils()) return;
    SteamRelayNetworkStatus_t st = {};
    SteamNetworkingUtils()->GetRelayNetworkStatus(&st);
    g_relayCurrent = st.m_eAvail == k_ESteamNetworkingAvailability_Current;
    g_relayReady = g_relayCurrent; // what the game's overlay shows (sent every 2 s)
    if (int(st.m_eAvail) != lastAvail || int(st.m_eAvailNetworkConfig) != lastConfig || int(st.m_eAvailAnyRelay) != lastRelay) {
        lastAvail = int(st.m_eAvail);
        lastConfig = int(st.m_eAvailNetworkConfig);
        lastRelay = int(st.m_eAvailAnyRelay);
        Log("Valve SDR Relay Network status: %s (network config %s, any relay %s): %s", AvailName(st.m_eAvail),
            AvailName(st.m_eAvailNetworkConfig), AvailName(st.m_eAvailAnyRelay), st.m_debugMsg);
    }
    if (!g_relayCurrent && !hinted && std::chrono::steady_clock::now() - g_startTime > std::chrono::seconds(20)) {
        hinted = true;
        Log("Valve SDR Relay Network still isn't up 20 s after start: Steam can't link this PC to anyone. "
            "Usual causes: a proxy/VPN/accelerator in TUN mode (on this PC, or on the PC a VM or Windows Sandbox "
            "goes out through), a firewall blocking UDP, or Steam itself needing a restart after the network changed");
    }
}

// Whether a lobby host named `hostName` has this PC's account name (crosscom-server's names ignore
// ASCII case).
bool IsOwnAccountName(const char* hostName) {
    if (!hostName || !*hostName) return false;
    std::lock_guard<std::mutex> lk(g_acctMtx);
    return !g_hostUsername.empty() && _stricmp(hostName, g_hostUsername.c_str()) == 0;
}

// Logs that `lobby` isn't joined for its host's name and tells the game (GFS1 0x0F: the lobby, then
// the name), once per lobby.
void RefuseSameNameLobby(uint64_t lobby, const char* hostName) {
    if (!g_sameNameLobbies.insert(lobby).second) return;
    std::string name = hostName ? hostName : "";
    if (name.size() > 32) name.resize(32);
    Log("Not joining Steam SDR Lobby %016llX: its host is named '%s', as this PC's account is "
        "(one of the two has to change it, F5 -> Account, and restart the game)",
        (unsigned long long)lobby, name.c_str());
    std::vector<uint8_t> pkt(5 + 8 + 1 + name.size());
    std::memcpy(&pkt[0], "GFS1", 4);
    pkt[4] = 0x0F; // SAME_NAME_HOST
    std::memcpy(&pkt[5], &lobby, 8);
    pkt[13] = uint8_t(name.size());
    if (!name.empty()) std::memcpy(&pkt[14], name.data(), name.size());
    SendToGame(pkt.data(), int(pkt.size()));
}

// Whether `lobby`, someone else's, has a host with this PC's account name (from the lobby's data,
// which a lobby not listed or entered yet may not have).
bool HostHasOwnName(CSteamID lobby) {
    if (!SteamMatchmaking()) return false;
    if (SteamMatchmaking()->GetLobbyOwner(lobby).ConvertToUint64() == g_localSteamId) return false;
    return IsOwnAccountName(SteamMatchmaking()->GetLobbyData(lobby, "host_name"));
}

void JoinTargetLobby(CSteamID lobbyId, const char* reason) {
    if (!SteamMatchmaking() || !lobbyId.IsValid()) return;
    uint64_t lidVal = lobbyId.ConvertToUint64();
    if (lidVal == 0 || lidVal == g_currentLobby || g_pendingJoinLobby != k_uAPICallInvalid) return;
    if (g_sameNameLobbies.count(lidVal) || HostHasOwnName(lobbyId)) {
        RefuseSameNameLobby(lidVal, SteamMatchmaking()->GetLobbyData(lobbyId, "host_name"));
        return;
    }
    if (g_currentLobby != 0) {
        SteamMatchmaking()->LeaveLobby(CSteamID(g_currentLobby));
        g_currentLobby = 0;
        g_lobbyOwner.store(0);
        ForgetLobbyPeers();
    }
    g_pendingJoinLobby = SteamMatchmaking()->JoinLobby(lobbyId);
    g_pendingJoinTarget = lidVal;
    Log("Joining Steam Lobby %016llX (%s)...", (unsigned long long)lidVal, reason);
}

bool IsVerifiedGrfsLobby(CSteamID lid) {
    if (!SteamMatchmaking() || !lid.IsValid()) return false;
    const char* app = SteamMatchmaking()->GetLobbyData(lid, kAppTagKey);
    const char* proto = SteamMatchmaking()->GetLobbyData(lid, "proto");
    return app && std::strcmp(app, kAppTagVal) == 0 && proto && std::strcmp(proto, kProtoTag) == 0;
}

bool TryFindFriendLobby() {
    if (!SteamFriends() || !SteamMatchmaking() || g_manualControl) return false;
    int n = SteamFriends()->GetFriendCount(k_EFriendFlagImmediate);
    for (int i = 0; i < n; ++i) {
        CSteamID fid = SteamFriends()->GetFriendByIndex(i, k_EFriendFlagImmediate);
        FriendGameInfo_t gi{};
        if (SteamFriends()->GetFriendGamePlayed(fid, &gi)) {
            if (gi.m_gameID.AppID() == 480 && gi.m_steamIDLobby.IsValid()) {
                uint64_t owner = fid.ConvertToUint64();
                if (owner != g_localSteamId) {
                    if (IsVerifiedGrfsLobby(gi.m_steamIDLobby)) {
                        const char* fname = SteamFriends()->GetFriendPersonaName(fid);
                        Log("Found Steam Friend '%s' in verified GRFS lobby %016llX",
                            fname ? fname : "Friend",
                            (unsigned long long)gi.m_steamIDLobby.ConvertToUint64());
                        JoinTargetLobby(gi.m_steamIDLobby, "friend-in-game");
                        return true;
                    } else {
                        SteamMatchmaking()->RequestLobbyData(gi.m_steamIDLobby);
                    }
                }
            }
        }
    }
    return false;
}

void StartSearchLobbies(bool manualOnly = false) {
    if (g_pendingReqList != k_uAPICallInvalid || !SteamMatchmaking()) return;
    g_manualSearchOnly = manualOnly;
    SteamMatchmaking()->AddRequestLobbyListStringFilter(kAppTagKey, kAppTagVal, k_ELobbyComparisonEqual);
    SteamMatchmaking()->AddRequestLobbyListStringFilter("proto", kProtoTag, k_ELobbyComparisonEqual);
    SteamMatchmaking()->AddRequestLobbyListDistanceFilter(k_ELobbyDistanceFilterWorldwide);
    SteamMatchmaking()->AddRequestLobbyListResultCountFilter(50);
    g_pendingReqList = SteamMatchmaking()->RequestLobbyList();
}

void SendSdrDataPacket(uint64_t dstPeer, const uint8_t* wire, uint32_t wireLen) {
    if (!SteamNetworkingMessages() || wireLen == 0) return;
    const int flags = k_nSteamNetworkingSend_UnreliableNoNagle | k_nSteamNetworkingSend_AutoRestartBrokenSession;
    const auto now = std::chrono::steady_clock::now();
    // Each send is noted for WatchFlows, with Steam's refusals.
    const auto sendTo = [&](uint64_t peer) {
        SteamNetworkingIdentity id;
        id.Clear();
        id.SetSteamID64(peer);
        const EResult r = SteamNetworkingMessages()->SendMessageToUser(id, wire, wireLen, flags, kSdrDataChannel);
        PeerFlow& f = g_flows[peer];
        f.dataTx = now;
        if (r != k_EResultOK) {
            ++f.refused;
            f.refusedWith = int(r);
        }
    };

    if (dstPeer != 0) {
        sendTo(dstPeer);
    } else {
        for (uint64_t peer : g_knownPeers) {
            if (peer != g_localSteamId) sendTo(peer);
        }
    }
}

void ForwardToLocalServerProxy(uint64_t srcPeer, uint16_t remoteSport, uint16_t serverDport,
                               const uint8_t* payload, int payloadLen) {
    if (payloadLen <= 0 || remoteSport == 0) return;
    auto key = std::make_pair(srcPeer, remoteSport);
    auto now = std::chrono::steady_clock::now();

    auto it = g_serverProxies.find(key);
    if (it == g_serverProxies.end()) {
        SOCKET s = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
        if (s == INVALID_SOCKET) return;
        u_long nonblock = 1;
        ioctlsocket(s, FIONBIO, &nonblock);
        sockaddr_in local = {};
        local.sin_family = AF_INET;
        local.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        local.sin_port = 0;
        if (bind(s, reinterpret_cast<const sockaddr*>(&local), sizeof(local)) != 0) {
            closesocket(s);
            return;
        }
        auto [inserted, ok] = g_serverProxies.emplace(
            key, ServerProxySock{s, srcPeer, remoteSport, now});
        it = inserted;
        Log("Opened Quazal server UDP proxy for peer %016llX:%u -> local crosscom-server",
            (unsigned long long)srcPeer, unsigned(remoteSport));
    } else {
        it->second.lastActive = now;
    }

    sockaddr_in dst = {};
    dst.sin_family = AF_INET;
    dst.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    dst.sin_port = htons(serverDport);
    sendto(it->second.sock, reinterpret_cast<const char*>(payload), payloadLen, 0,
           reinterpret_cast<const sockaddr*>(&dst), sizeof(dst));
}

void PollLocalServerProxies() {
    if (g_serverProxies.empty()) return;
    auto now = std::chrono::steady_clock::now();
    uint8_t rxBuf[4096];

    for (auto it = g_serverProxies.begin(); it != g_serverProxies.end();) {
        ServerProxySock& ps = it->second;
        for (int burst = 0; burst < 16; ++burst) {
            sockaddr_in from = {};
            int fromLen = sizeof(from);
            int r = recvfrom(ps.sock, reinterpret_cast<char*>(rxBuf), sizeof(rxBuf), 0,
                             reinterpret_cast<sockaddr*>(&from), &fromLen);
            if (r <= 0) break;
            ps.lastActive = now;
            uint16_t srvPort = ntohs(from.sin_port);
            uint16_t seq = uint16_t(kViaHostLoopback | (g_txSeq.fetch_add(1, std::memory_order_relaxed) & 0x7FFFu));

            // GFSD wire: ["GFSD"][u16 seq][u16 sport][u16 dport][payload...]
            std::vector<uint8_t> wire(10 + size_t(r));
            std::memcpy(&wire[0], "GFSD", 4);
            std::memcpy(&wire[4], &seq, 2);
            std::memcpy(&wire[6], &srvPort, 2);
            std::memcpy(&wire[8], &ps.remoteSrcPort, 2);
            std::memcpy(&wire[10], rxBuf, size_t(r));
            SendSdrDataPacket(ps.remotePeer, wire.data(), uint32_t(wire.size()));
            if (r <= 256) {
                SendSdrDataPacket(ps.remotePeer, wire.data(), uint32_t(wire.size()));
            }
        }
        if (now - ps.lastActive > std::chrono::seconds(120)) {
            closesocket(ps.sock);
            it = g_serverProxies.erase(it);
        } else {
            ++it;
        }
    }
}

void QueueCtrlMessage(uint64_t dstPeer, std::vector<uint8_t>&& payload) {
    std::lock_guard<std::mutex> lk(g_ctrlTxMtx);
    g_ctrlTxQueue.push_back(PendingCtrlTx{dstPeer, std::move(payload)});
}

void FlushCtrlQueue() {
    std::vector<PendingCtrlTx> batch;
    {
        std::lock_guard<std::mutex> lk(g_ctrlTxMtx);
        if (g_ctrlTxQueue.empty()) return;
        batch.swap(g_ctrlTxQueue);
    }
    if (!SteamNetworkingMessages()) return;
    const int flags = k_nSteamNetworkingSend_Reliable | k_nSteamNetworkingSend_AutoRestartBrokenSession;
    for (const auto& item : batch) {
        if (item.dstPeer == 0) continue;
        SteamNetworkingIdentity id;
        id.Clear();
        id.SetSteamID64(item.dstPeer);
        SteamNetworkingMessages()->SendMessageToUser(
            id, item.payload.data(), uint32_t(item.payload.size()), flags, kSdrCtrlChannel);
    }
}

bool IsSafeTokenChar(char c) {
    return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
           (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '.';
}

void EnsureLocalMutualFriend(const std::string& userA, const std::string& userB) {
    if (userA.empty() || userB.empty() || userA == userB) return;
    if (userA.size() > 32 || userB.size() > 32) return;
    for (char c : userA) {
        if (!IsSafeTokenChar(c)) return;
    }
    for (char c : userB) {
        if (!IsSafeTokenChar(c)) return;
    }
    auto pairKey = (userA < userB) ? std::make_pair(userA, userB) : std::make_pair(userB, userA);
    {
        std::lock_guard<std::mutex> lk(g_acctMtx);
        if (!g_friendedPairs.insert(pairKey).second) return;
    }

    std::string cmdLine = "\"GRFSFIX_Server\\crosscom-server.exe\" --config crosscom-server.toml add-friend \"" +
                          userA + "\" \"" + userB + "\"";
    STARTUPINFOA si = {};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi = {};
    std::vector<char> mutableCmd(cmdLine.begin(), cmdLine.end());
    mutableCmd.push_back('\0');
    if (CreateProcessA(nullptr, mutableCmd.data(), nullptr, nullptr, FALSE,
                       CREATE_NO_WINDOW, nullptr, "GRFSFIX_Server", &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 3000);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        Log("Auto-friended Steam lobby players '%s' <-> '%s' on local crosscom-server",
            userA.c_str(), userB.c_str());
    }
}

void EnsureLocalFriendAccount(const std::string& user, const std::string& pass) {
    if (user.empty() || user.size() > 32 || pass.empty()) return;
    // A name starting with '-' would read as one of crosscom-server's options.
    if (user.front() == '-') return;
    for (char c : user) {
        if (!IsSafeTokenChar(c)) return;
    }
    if (pass.size() > kMaxPasswordLen) {
        Log("Not provisioning '%s': its password is longer than crosscom-server takes (%zu > %zu)",
            user.c_str(), pass.size(), kMaxPasswordLen);
        return;
    }
    // Both go on crosscom-server's command line in quotes: a quote or a backslash in the password a
    // peer sent would end the quoting and add arguments of its choosing (a second --config, say).
    for (unsigned char c : pass) {
        if (c == '"' || c == '\\' || c < 0x20 || c == 0x7f) {
            Log("Not provisioning '%s': its password has characters a command line can't carry", user.c_str());
            return;
        }
    }
    bool needAccount = false;
    {
        std::string key = user + "\n" + pass;
        std::lock_guard<std::mutex> lk(g_acctMtx);
        needAccount = g_provisionedAccounts.insert(key).second;
    }

    if (needAccount) {
        std::string cmdLine = "\"GRFSFIX_Server\\crosscom-server.exe\" --config crosscom-server.toml add-account \"" +
                              user + "\" \"" + pass + "\"";
        STARTUPINFOA si = {};
        si.cb = sizeof(si);
        PROCESS_INFORMATION pi = {};
        std::vector<char> mutableCmd(cmdLine.begin(), cmdLine.end());
        mutableCmd.push_back('\0');
        if (CreateProcessA(nullptr, mutableCmd.data(), nullptr, nullptr, FALSE,
                           CREATE_NO_WINDOW, nullptr, "GRFSFIX_Server", &si, &pi)) {
            WaitForSingleObject(pi.hProcess, 3000);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            Log("Provisioned Steam friend account '%s' on local crosscom-server", user.c_str());
        }
    }

    std::vector<std::string> peersToFriend;
    {
        std::lock_guard<std::mutex> lk(g_acctMtx);
        for (const auto& existing : g_lobbyUsernames) {
            if (existing != user) {
                peersToFriend.push_back(existing);
            }
        }
        g_lobbyUsernames.insert(user);
    }
    for (const auto& other : peersToFriend) {
        EnsureLocalMutualFriend(other, user);
    }
}

// The local crosscom-server's OnlineConfig at `path`, its 127.0.0.1 addresses made this host's
// virtual IP; "" when the server didn't give one (not running, an error): no answer is sent then, and
// the joiner falls back after its wait instead of signing in with an empty config.
std::string FetchLocalOnlineConfig(const std::string& path, const std::string& hostVipStr) {
    SOCKET s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (s == INVALID_SOCKET) return "";
    DWORD tv = 2000;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, reinterpret_cast<const char*>(&tv), sizeof(tv));
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, reinterpret_cast<const char*>(&tv), sizeof(tv));

    sockaddr_in sa = {};
    sa.sin_family = AF_INET;
    sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    sa.sin_port = htons(g_httpPort);
    if (connect(s, reinterpret_cast<const sockaddr*>(&sa), sizeof(sa)) != 0) {
        closesocket(s);
        Log("OnlineConfig: no crosscom-server on 127.0.0.1:%u (error %d)", unsigned(g_httpPort), WSAGetLastError());
        return "";
    }

    std::string req = "GET " + path + " HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    send(s, req.data(), int(req.size()), 0);

    std::string raw;
    char buf[2048];
    for (;;) {
        int n = recv(s, buf, sizeof(buf), 0);
        if (n <= 0) break;
        raw.append(buf, size_t(n));
        if (raw.size() > 65536) break;
    }
    closesocket(s);

    // "HTTP/1.x 200 ..." only.
    if (raw.size() < 12 || raw.compare(0, 7, "HTTP/1.") != 0 || raw.compare(8, 4, " 200") != 0) {
        Log("OnlineConfig: crosscom-server answered %s", raw.empty() ? "nothing" : raw.substr(0, raw.find("\r\n")).c_str());
        return "";
    }
    size_t bodyPos = raw.find("\r\n\r\n");
    if (bodyPos == std::string::npos) return "";
    std::string body = raw.substr(bodyPos + 4);
    if (body.empty()) return "";

    // Rewrite 127.0.0.1 -> Host's Steam SDR Virtual IP (10.78.A.B)
    const std::string needle = "127.0.0.1";
    size_t pos = 0;
    while ((pos = body.find(needle, pos)) != std::string::npos) {
        body.replace(pos, needle.size(), hostVipStr);
        pos += hostVipStr.size();
    }
    return body;
}

void HandleRemoteConfigReqAsync(uint64_t srcPeer, uint32_t reqId, std::string user, std::string pass, std::string path) {
    uint8_t myA = 1, myB = 1;
    SteamIdToVip(g_localSteamId, myA, myB);
    char vipBuf[32];
    std::snprintf(vipBuf, sizeof(vipBuf), "10.78.%u.%u", unsigned(myA), unsigned(myB));

    std::thread([srcPeer, reqId, u = std::move(user), p = std::move(pass), pt = std::move(path), hostVip = std::string(vipBuf)]() {
        EnsureLocalFriendAccount(u, p);
        // A server just started, or started again, may not answer yet: asked again for ~2.5 s,
        // within the joiner's 3.5 s wait, before leaving the joiner to fall back.
        std::string jsonBody = FetchLocalOnlineConfig(pt, hostVip);
        int tries = 1;
        for (; jsonBody.empty() && tries < 5; ++tries) {
            Sleep(600);
            jsonBody = FetchLocalOnlineConfig(pt, hostVip);
        }
        if (jsonBody.empty()) {
            Log("No OnlineConfig for peer %016llX (user='%s') after %d tries; not answering, it falls back",
                (unsigned long long)srcPeer, u.c_str(), tries);
            return;
        }
        if (tries > 1) {
            Log("OnlineConfig for peer %016llX came on try %d (the server wasn't answering yet)",
                (unsigned long long)srcPeer, tries);
        }

        std::vector<uint8_t> resp(8 + jsonBody.size());
        std::memcpy(&resp[0], "GFSR", 4);
        std::memcpy(&resp[4], &reqId, 4);
        if (!jsonBody.empty()) {
            std::memcpy(&resp[8], jsonBody.data(), jsonBody.size());
        }
        QueueCtrlMessage(srcPeer, std::move(resp));
        Log("Served OnlineConfig over Steam SDR to peer %016llX (user='%s', bytes=%zu)",
            (unsigned long long)srcPeer, u.c_str(), jsonBody.size());
    }).detach();
}

} // namespace

int main(int argc, char** argv) {
    uint16_t gamePort = 0;
    DWORD parentPid = 0;
    bool selfTest = false;

    for (int i = 1; i < argc; ++i) {
        if (std::strcmp(argv[i], "--game-port") == 0 && i + 1 < argc) {
            gamePort = uint16_t(std::atoi(argv[++i]));
        } else if (std::strcmp(argv[i], "--parent-pid") == 0 && i + 1 < argc) {
            parentPid = DWORD(std::strtoul(argv[++i], nullptr, 10));
        } else if (std::strcmp(argv[i], "--host") == 0) {
            g_mode = LobbyMode::Host;
        } else if (std::strcmp(argv[i], "--mode") == 0 && i + 1 < argc) {
            const char* m = argv[++i];
            if (_stricmp(m, "host") == 0) g_mode = LobbyMode::Host;
            else if (_stricmp(m, "join") == 0) g_mode = LobbyMode::Join;
            else g_mode = LobbyMode::Auto;
        } else if (std::strcmp(argv[i], "--join") == 0 && i + 1 < argc) {
            g_targetJoinLobby = std::strtoull(argv[++i], nullptr, 10);
            g_mode = LobbyMode::Join;
        } else if (std::strcmp(argv[i], "--http-port") == 0 && i + 1 < argc) {
            unsigned long port = std::strtoul(argv[++i], nullptr, 10);
            if (port > 0 && port <= 65535) g_httpPort = uint16_t(port);
        } else if (std::strcmp(argv[i], "--room-mode") == 0 && i + 1 < argc) {
            g_roomModeTag = NormalizeModeTag(argv[++i]);
        } else if (std::strcmp(argv[i], "--host-user") == 0 && i + 1 < argc) {
            std::string hu = argv[++i];
            if (!hu.empty() && hu.size() <= 32) {
                bool ok = true;
                for (char c : hu) {
                    if (!IsSafeTokenChar(c)) { ok = false; break; }
                }
                if (ok) {
                    std::lock_guard<std::mutex> lk(g_acctMtx);
                    g_hostUsername = hu;
                    g_lobbyUsernames.insert(hu);
                }
            }
        } else if (std::strcmp(argv[i], "--selftest") == 0) {
            selfTest = true;
        }
    }

    wchar_t exePath[MAX_PATH] = {};
    GetModuleFileNameW(nullptr, exePath, MAX_PATH);
    std::wstring exeDir(exePath);
    size_t slash = exeDir.find_last_of(L"\\/");
    if (slash != std::wstring::npos) {
        exeDir.resize(slash);
        SetCurrentDirectoryW(exeDir.c_str());
    }

    if (GetFileAttributesW(L"steam_appid.txt") == INVALID_FILE_ATTRIBUTES) {
        FILE* af = nullptr;
        if (_wfopen_s(&af, L"steam_appid.txt", L"wb") == 0 && af) {
            std::fwrite("480\n", 1, 4, af);
            std::fclose(af);
        }
    }
    _putenv_s("SteamAppId", "480");
    _putenv_s("SteamGameId", "480");

    // Shared and appended: the game starts the bridge twice (it relaunches itself through the
    // launcher), and _wfopen_s's exclusive open left the long-lived second bridge with no log.
    {
        WIN32_FILE_ATTRIBUTE_DATA fa = {};
        const bool big = GetFileAttributesExW(L"FutureSoldierFix_Steam.log", GetFileExInfoStandard, &fa) &&
                         (fa.nFileSizeHigh != 0 || fa.nFileSizeLow > 1024 * 1024);
        g_log = _wfsopen(L"FutureSoldierFix_Steam.log", big ? L"w" : L"a", _SH_DENYNO);
    }
    Log("grfsfix_steam_bridge starting (gamePort=%u, parentPid=%lu, mode=%d, room=%s, join=%016llX, httpPort=%u, hostUser='%s', selfTest=%d)",
        unsigned(gamePort), (unsigned long)parentPid, static_cast<int>(g_mode), g_roomModeTag.c_str(),
        (unsigned long long)g_targetJoinLobby, unsigned(g_httpPort), g_hostUsername.c_str(), selfTest ? 1 : 0);
    {
        // A fresh start for this bridge's packet numbers: a peer's duplicate filter may still hold
        // the last bridge's.
        std::random_device rd;
        g_txSeq.store(uint16_t(rd()));
    }

    WSADATA wsa = {};
    WSAStartup(MAKEWORD(2, 2), &wsa);

    if (gamePort != 0) {
        g_ipcSock = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
        u_long nonblock = 1;
        ioctlsocket(g_ipcSock, FIONBIO, &nonblock);

        sockaddr_in local = {};
        local.sin_family = AF_INET;
        local.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        local.sin_port = 0;
        bind(g_ipcSock, reinterpret_cast<const sockaddr*>(&local), sizeof(local));

        g_gameAddr.sin_family = AF_INET;
        g_gameAddr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        g_gameAddr.sin_port = htons(gamePort);
        g_hasGameAddr = true;
    }

    SetEnvironmentVariableW(L"SteamAppId", L"480");
    SetEnvironmentVariableW(L"SteamGameId", L"480");

    SteamErrMsg errMsg = {};
    if (SteamAPI_InitFlat(&errMsg) != k_ESteamAPIInitResult_OK) {
        Log("SteamAPI_InitFlat failed: %s (Steam client not running or unavailable)", errMsg);
        if (g_log) std::fclose(g_log);
        return 2;
    }

    SteamAPI_ManualDispatch_Init();
    HSteamPipe pipe = SteamAPI_GetHSteamPipe();

    if (SteamNetworkingUtils()) {
        SteamNetworkingUtils()->InitRelayNetworkAccess();
        int32_t enableIce = k_nSteamNetworkingConfig_P2P_Transport_ICE_Enable_All;
        SteamNetworkingUtils()->SetConfigValue(
            k_ESteamNetworkingConfig_P2P_Transport_ICE_Enable,
            k_ESteamNetworkingConfig_Global,
            0,
            k_ESteamNetworkingConfig_Int32,
            &enableIce
        );
        Log("ICE direct P2P enabled with Valve SDR relay fallback");
        // Steam's own account of its links (what it sees when one fails, or changes route) in this
        // log; "note" level is what Valve recommends for end users.
        SteamNetworkingUtils()->SetDebugOutputFunction(k_ESteamNetworkingSocketsDebugOutputType_Msg, SteamNetDebugOutput);
    }

    g_localSteamId = SteamUser() ? SteamUser()->GetSteamID().ConvertToUint64() : 0;
    const char* persona = SteamFriends() ? SteamFriends()->GetPersonaName() : "Ghost";
    uint8_t myA = 0, myB = 0;
    SteamIdToVip(g_localSteamId, myA, myB);
    Log("Connected to Steam as '%s' (SteamID=%016llX, VirtualIP=10.78.%u.%u, AppID=480)",
        persona ? persona : "", (unsigned long long)g_localSteamId, unsigned(myA), unsigned(myB));
    LoadUnreachableRooms();

    if (SteamApps()) {
        char launchParam[256] = {};
        if (SteamApps()->GetLaunchCommandLine(launchParam, sizeof(launchParam)) > 0) {
            const char* p = std::strstr(launchParam, "+grfs_lobby ");
            if (p) {
                uint64_t parsedLobby = std::strtoull(p + 12, nullptr, 10);
                if (parsedLobby != 0) {
                    g_targetJoinLobby = parsedLobby;
                    g_mode = LobbyMode::Join;
                }
            }
        }
    }

    SendHelloToGame();

    if (selfTest) {
        for (int i = 0; i < 20; ++i) {
            SteamAPI_ManualDispatch_RunFrame(pipe);
            CallbackMsg_t cb;
            while (SteamAPI_ManualDispatch_GetNextCallback(pipe, &cb)) {
                SteamAPI_ManualDispatch_FreeLastCallback(pipe);
            }
            SteamRelayNetworkStatus_t st = {};
            if (SteamNetworkingUtils()) {
                SteamNetworkingUtils()->GetRelayNetworkStatus(&st);
                if (st.m_eAvail == k_ESteamNetworkingAvailability_Current) {
                    g_relayReady = true;
                    Log("SelfTest OK: Valve SDR Relay Network CURRENT (%s)", st.m_debugMsg);
                    break;
                }
            }
            Sleep(100);
        }
        SteamAPI_Shutdown();
        Log("SelfTest complete, shutting down cleanly.");
        if (g_log) std::fclose(g_log);
        return 0;
    }

    HANDLE hParent = parentPid ? OpenProcess(SYNCHRONIZE, FALSE, parentPid) : nullptr;
    g_startTime = std::chrono::steady_clock::now();

    if (g_targetJoinLobby != 0 && SteamMatchmaking()) {
        JoinTargetLobby(CSteamID(g_targetJoinLobby), "launch-param");
    } else if (g_mode == LobbyMode::Host) {
        g_autoHostTriggered = true;
        StartHostLobby();
    } else {
        if (!TryFindFriendLobby()) {
            StartSearchLobbies();
        }
    }

    std::vector<SteamNetworkingMessage_t*> rxMsgs(64);
    // Room for any datagram: a game packet over 4 KB (it's sent whole over SDR) was lost here.
    static uint8_t ipcBuf[65536];
    auto lastSync = std::chrono::steady_clock::now();
    auto lastSearch = std::chrono::steady_clock::now();
    auto lastHostCheck = std::chrono::steady_clock::now();
    bool loggedSdrReady = false;

    timeBeginPeriod(1);

    for (;;) {
        if (hParent && WaitForSingleObject(hParent, 0) == WAIT_OBJECT_0) {
            Log("Parent game process exited; shutting down Steam SDR bridge.");
            break;
        }

        // 1. Drain IPC commands/packets from game process
        if (g_ipcSock != INVALID_SOCKET) {
            for (int burst = 0; burst < 64; ++burst) {
                sockaddr_in from = {};
                int fromLen = sizeof(from);
                int r = recvfrom(g_ipcSock, reinterpret_cast<char*>(ipcBuf), sizeof(ipcBuf), 0,
                                 reinterpret_cast<sockaddr*>(&from), &fromLen);
                if (r <= 0) break;
                if (r >= 5 && std::memcmp(ipcBuf, "GFS1", 4) == 0) {
                    uint8_t cmd = ipcBuf[4];
                    if (cmd == 0x01) {
                        {
                            std::lock_guard<std::mutex> lk(g_ipcMtx);
                            g_gameAddr = from;
                            g_hasGameAddr = true;
                        }
                        SendHelloToGame();
                        SendLobbyStatusToGame();
                        SendHostDiagToGame();
                    } else if (cmd == 0x03 && r >= 5 + 8 + 6) {
                        uint64_t dstPeer = 0;
                        std::memcpy(&dstPeer, &ipcBuf[5], 8);
                        uint32_t bodyLen = uint32_t(r - 13);
                        std::vector<uint8_t> sdrWire(4 + bodyLen);
                        std::memcpy(&sdrWire[0], "GFSD", 4);
                        std::memcpy(&sdrWire[4], &ipcBuf[13], bodyLen);
                        SendSdrDataPacket(dstPeer, sdrWire.data(), uint32_t(sdrWire.size()));
                    } else if (cmd == 0x05) {
                        g_mode = LobbyMode::Host;
                        g_autoHostTriggered = true;
                        StartHostLobby();
                    } else if (cmd == 0x06) {
                        if (!TryFindFriendLobby()) StartSearchLobbies(false);
                    } else if (cmd == 0x07 && r >= 5 + 8 + 4 + 4) {
                        // The account (and password) go to the lobby's host as Steam has it now, not
                        // to whoever the game last took for the host.
                        uint64_t hostSid = g_lobbyOwner.load();
                        if (hostSid != 0 && hostSid != g_localSteamId && IsLobbyMember(hostSid)) {
                            uint32_t restLen = uint32_t(r - 13);
                            std::vector<uint8_t> wire(4 + restLen);
                            std::memcpy(&wire[0], "GFSC", 4);
                            std::memcpy(&wire[4], &ipcBuf[13], restLen);
                            QueueCtrlMessage(hostSid, std::move(wire));
                        }
                    } else if (cmd == 0x09) {
                        StartSearchLobbies(true);
                    } else if (cmd == 0x0B && r >= 6) {
                        size_t pos = 5;
                        uint8_t mlen = ipcBuf[pos++];
                        if (pos + mlen + 1 <= size_t(r)) {
                            std::string m(reinterpret_cast<const char*>(&ipcBuf[pos]), mlen);
                            pos += mlen;
                            uint8_t ulen = ipcBuf[pos++];
                            if (pos + ulen <= size_t(r)) {
                                std::string hu(reinterpret_cast<const char*>(&ipcBuf[pos]), ulen);
                                if (!hu.empty() && hu.size() <= 32) {
                                    bool ok = true;
                                    for (char c : hu) {
                                        if (!IsSafeTokenChar(c)) { ok = false; break; }
                                    }
                                    if (ok) {
                                        std::lock_guard<std::mutex> lk(g_acctMtx);
                                        g_hostUsername = hu;
                                        g_lobbyUsernames.insert(hu);
                                    }
                                }
                            }
                            g_roomModeTag = NormalizeModeTag(m);
                            g_manualControl = true;
                            g_mode = LobbyMode::Host;
                            g_autoHostTriggered = true;
                            if (g_currentLobby != 0 && SteamMatchmaking()) {
                                SteamMatchmaking()->LeaveLobby(CSteamID(g_currentLobby));
                                g_currentLobby = 0;
                                g_lobbyOwner.store(0);
                            }
                            g_pendingJoinLobby = k_uAPICallInvalid;
                            g_pendingCreateLobby = k_uAPICallInvalid;
                            ForgetLobbyPeers();
                            StartHostLobby();
                            SendLobbyStatusToGame();
                            SendHostDiagToGame();
                        }
                    } else if (cmd == 0x0C && r >= 13) {
                        uint64_t targetLobby = 0;
                        std::memcpy(&targetLobby, &ipcBuf[5], 8);
                        if (targetLobby != 0) {
                            g_manualControl = true;
                            g_mode = LobbyMode::Join;
                            if (g_currentLobby != 0 && g_currentLobby != targetLobby && SteamMatchmaking()) {
                                SteamMatchmaking()->LeaveLobby(CSteamID(g_currentLobby));
                                g_currentLobby = 0;
                                g_lobbyOwner.store(0);
                            }
                            ForgetLobbyPeers();
                            g_pendingJoinLobby = k_uAPICallInvalid;
                            JoinTargetLobby(CSteamID(targetLobby), "ui-join");
                            SendLobbyStatusToGame();
                            SendHostDiagToGame();
                        }
                    } else if (cmd == 0x0D && r >= 6) {
                        uint8_t mlen = ipcBuf[5];
                        if (6 + mlen <= r) {
                            std::string m(reinterpret_cast<const char*>(&ipcBuf[6]), mlen);
                            g_roomModeTag = NormalizeModeTag(m);
                            if (g_currentLobby != 0 && g_lobbyOwner.load() == g_localSteamId && SteamMatchmaking()) {
                                SteamMatchmaking()->SetLobbyData(CSteamID(g_currentLobby), "mode", g_roomModeTag.c_str());
                                Log("Updated current Steam Lobby mode tag -> '%s'", g_roomModeTag.c_str());
                            }
                            SendHostDiagToGame();
                            StartSearchLobbies(true);
                        }
                    }
                }
            }
        }

        FlushCtrlQueue();
        PollLocalServerProxies();

        // 2. Pump Steam callbacks
        SteamAPI_ManualDispatch_RunFrame(pipe);
        CallbackMsg_t cb;
        while (SteamAPI_ManualDispatch_GetNextCallback(pipe, &cb)) {
            if (cb.m_iCallback == SteamAPICallCompleted_t::k_iCallback) {
                const auto* done = reinterpret_cast<const SteamAPICallCompleted_t*>(cb.m_pubParam);
                std::vector<uint8_t> res(done->m_cubParam);
                bool failed = false;
                if (SteamAPI_ManualDispatch_GetAPICallResult(
                        pipe, done->m_hAsyncCall, res.data(), int(res.size()), done->m_iCallback, &failed) && !failed) {
                    // A lobby made or entered by a call given up on (the UI switched rooms while it
                    // was under way): Steam has us in it all the same, and its owner would keep us
                    // as a member and broadcasting to us. Left at once.
                    uint64_t stale = 0;
                    if (done->m_iCallback == LobbyCreated_t::k_iCallback && done->m_hAsyncCall != g_pendingCreateLobby &&
                        res.size() >= sizeof(LobbyCreated_t)) {
                        const auto* lc = reinterpret_cast<const LobbyCreated_t*>(res.data());
                        if (lc->m_eResult == k_EResultOK) stale = lc->m_ulSteamIDLobby;
                    } else if (done->m_iCallback == LobbyEnter_t::k_iCallback && done->m_hAsyncCall != g_pendingJoinLobby &&
                               res.size() >= sizeof(LobbyEnter_t)) {
                        const auto* le = reinterpret_cast<const LobbyEnter_t*>(res.data());
                        if (le->m_EChatRoomEnterResponse == k_EChatRoomEnterResponseSuccess) stale = le->m_ulSteamIDLobby;
                    }
                    // (Not the lobby a join under way is entering: a double-clicked Join asks twice.)
                    const bool beingJoined = g_pendingJoinLobby != k_uAPICallInvalid && stale == g_pendingJoinTarget;
                    if (stale != 0 && stale != g_currentLobby && !beingJoined && SteamMatchmaking()) {
                        SteamMatchmaking()->LeaveLobby(CSteamID(stale));
                        Log("Left Steam Lobby %016llX: a room switch had given up on it", (unsigned long long)stale);
                    }
                    if (done->m_hAsyncCall == g_pendingCreateLobby && res.size() >= sizeof(LobbyCreated_t)) {
                        g_pendingCreateLobby = k_uAPICallInvalid;
                        const auto* lc = reinterpret_cast<const LobbyCreated_t*>(res.data());
                        if (lc->m_eResult == k_EResultOK) {
                            g_currentLobby = lc->m_ulSteamIDLobby;
                            g_lobbyOwner.store(g_localSteamId);
                            CSteamID lid(g_currentLobby);
                            std::string hostName = CurrentHostDisplayName();
                            SteamMatchmaking()->SetLobbyData(lid, kAppTagKey, kAppTagVal);
                            SteamMatchmaking()->SetLobbyData(lid, "proto", kProtoTag);
                            SteamMatchmaking()->SetLobbyData(lid, "mode", g_roomModeTag.c_str());
                            SteamMatchmaking()->SetLobbyData(lid, "host_name", hostName.c_str());
                            SteamMatchmaking()->SetLobbyData(lid, "ver", "1.8");
                            char connectStr[64];
                            std::snprintf(connectStr, sizeof(connectStr), "+grfs_lobby %llu", (unsigned long long)g_currentLobby);
                            if (SteamFriends()) {
                                SteamFriends()->SetRichPresence("status", "Ghost Recon: Future Soldier (Steam SDR)");
                                SteamFriends()->SetRichPresence("connect", connectStr);
                            }
                            Log("Hosted Steam SDR Lobby %016llX (mode=%s, host='%s')",
                                (unsigned long long)g_currentLobby, g_roomModeTag.c_str(), hostName.c_str());
                            SendLobbyStatusToGame();
                            SendHostDiagToGame();
                            StartSearchLobbies(true);
                        }
                    } else if (done->m_hAsyncCall == g_pendingReqList && res.size() >= sizeof(LobbyMatchList_t)) {
                        g_pendingReqList = k_uAPICallInvalid;
                        bool manualOnly = g_manualSearchOnly;
                        g_manualSearchOnly = false;
                        const auto* ml = reinterpret_cast<const LobbyMatchList_t*>(res.data());

                        struct RoomInfo {
                            uint64_t lobbyId;
                            uint64_t ownerSid;
                            uint8_t members;
                            uint8_t maxMembers;
                            std::string mode;
                            std::string hostName;
                        };
                        std::vector<RoomInfo> rooms;
                        std::set<uint64_t> seenLobbies;
                        uint32_t totalPlayers = 0;
                        CSteamID firstRemoteLobby;
                        // The first whose host has this PC's name: not joined (see HostHasOwnName).
                        CSteamID sameNameLobby;

                        for (uint32_t i = 0; i < ml->m_nLobbiesMatching; ++i) {
                            CSteamID lid = SteamMatchmaking()->GetLobbyByIndex(int(i));
                            if (!IsVerifiedGrfsLobby(lid)) continue;
                            uint64_t lidVal = lid.ConvertToUint64();
                            if (!seenLobbies.insert(lidVal).second) continue;
                            int mem = SteamMatchmaking()->GetNumLobbyMembers(lid);
                            if (mem <= 0) continue;
                            uint64_t owner = SteamMatchmaking()->GetLobbyOwner(lid).ConvertToUint64();
                            int maxMem = SteamMatchmaking()->GetLobbyMemberLimit(lid);
                            if (maxMem <= 0) maxMem = 16;
                            const char* mTag = SteamMatchmaking()->GetLobbyData(lid, "mode");
                            const char* hName = SteamMatchmaking()->GetLobbyData(lid, "host_name");
                            std::string modeStr = NormalizeModeTag(mTag ? mTag : "coop");
                            std::string hostStr = (hName && *hName) ? std::string(hName) : std::string("Ghost");
                            totalPlayers += uint32_t(mem);
                            if (rooms.size() < 24) {
                                rooms.push_back(RoomInfo{
                                    lidVal,
                                    owner,
                                    uint8_t(std::min(mem, 255)),
                                    uint8_t(std::min(maxMem, 255)),
                                    std::move(modeStr),
                                    std::move(hostStr),
                                });
                            }
                            // Steam names a lobby's owner to its members only ("you must be a
                            // member of the lobby", isteammatchmaking.h): a listed room this PC isn't
                            // in reads as owner 0. Requiring an owner skipped every room found, so
                            // auto mode always hosted and joiners had to hot-switch (Dec 2026).
                            if (!firstRemoteLobby.IsValid() && owner != g_localSteamId && lidVal != g_currentLobby &&
                                !IsUnreachableRoom(lidVal)) {
                                if (g_sameNameLobbies.count(lidVal) || IsOwnAccountName(hName)) {
                                    if (!sameNameLobby.IsValid()) sameNameLobby = lid;
                                } else {
                                    firstRemoteLobby = lid;
                                }
                            }
                        }

                        if (g_currentLobby != 0 && seenLobbies.insert(g_currentLobby).second) {
                            CSteamID cur(g_currentLobby);
                            int mem = std::max(1, SteamMatchmaking()->GetNumLobbyMembers(cur));
                            int maxMem = SteamMatchmaking()->GetLobbyMemberLimit(cur);
                            if (maxMem <= 0) maxMem = 16;
                            const char* mTag = SteamMatchmaking()->GetLobbyData(cur, "mode");
                            const char* hName = SteamMatchmaking()->GetLobbyData(cur, "host_name");
                            uint64_t owner = SteamMatchmaking()->GetLobbyOwner(cur).ConvertToUint64();
                            if (owner == 0) owner = g_lobbyOwner.load();
                            std::string modeStr = NormalizeModeTag((mTag && *mTag) ? mTag : g_roomModeTag.c_str());
                            std::string hostStr = (hName && *hName) ? std::string(hName) : CurrentHostDisplayName();
                            totalPlayers += uint32_t(mem);
                            if (rooms.size() < 24) {
                                rooms.insert(rooms.begin(), RoomInfo{
                                    g_currentLobby,
                                    owner,
                                    uint8_t(std::min(mem, 255)),
                                    uint8_t(std::min(maxMem, 255)),
                                    std::move(modeStr),
                                    std::move(hostStr),
                                });
                            }
                        }

                        std::vector<uint8_t> pkt;
                        pkt.reserve(64 + rooms.size() * 48);
                        pkt.insert(pkt.end(), {'G', 'F', 'S', '1', 0x0A});
                        uint16_t tot16 = uint16_t(std::min<uint32_t>(totalPlayers, 65535));
                        uint8_t totBytes[2];
                        std::memcpy(totBytes, &tot16, 2);
                        pkt.push_back(totBytes[0]);
                        pkt.push_back(totBytes[1]);
                        pkt.push_back(uint8_t(rooms.size()));
                        for (const auto& rm : rooms) {
                            uint8_t u64b[8];
                            std::memcpy(u64b, &rm.lobbyId, 8);
                            pkt.insert(pkt.end(), u64b, u64b + 8);
                            std::memcpy(u64b, &rm.ownerSid, 8);
                            pkt.insert(pkt.end(), u64b, u64b + 8);
                            pkt.push_back(rm.members);
                            pkt.push_back(rm.maxMembers);
                            uint8_t mlen = uint8_t(std::min<size_t>(rm.mode.size(), 16));
                            pkt.push_back(mlen);
                            pkt.insert(pkt.end(), rm.mode.data(), rm.mode.data() + mlen);
                            uint8_t hlen = uint8_t(std::min<size_t>(rm.hostName.size(), 32));
                            pkt.push_back(hlen);
                            pkt.insert(pkt.end(), rm.hostName.data(), rm.hostName.data() + hlen);
                        }
                        SendToGame(pkt.data(), int(pkt.size()));

                        Log("Steam Lobby search: raw=%u, verified GRFS rooms=%zu, onlinePlayers=%u",
                            ml->m_nLobbiesMatching, rooms.size(), unsigned(tot16));

                        if (!manualOnly && !g_manualControl &&
                            g_currentLobby == 0 && g_pendingJoinLobby == k_uAPICallInvalid &&
                            (g_mode == LobbyMode::Auto || g_mode == LobbyMode::Join)) {
                            if (!firstRemoteLobby.IsValid() && sameNameLobby.IsValid()) {
                                // Said once per lobby; auto mode hosts instead.
                                RefuseSameNameLobby(sameNameLobby.ConvertToUint64(),
                                                    SteamMatchmaking()->GetLobbyData(sameNameLobby, "host_name"));
                            }
                            if (firstRemoteLobby.IsValid()) {
                                g_searchJoinPending = firstRemoteLobby.ConvertToUint64();
                                JoinTargetLobby(firstRemoteLobby, "lobby-search");
                            } else if (g_mode == LobbyMode::Auto && !g_autoHostTriggered) {
                                g_autoHostTriggered = true;
                                StartHostLobby();
                            }
                        }
                    } else if (done->m_hAsyncCall == g_pendingJoinLobby && res.size() >= sizeof(LobbyEnter_t)) {
                        g_pendingJoinLobby = k_uAPICallInvalid;
                        const auto* le = reinterpret_cast<const LobbyEnter_t*>(res.data());
                        const bool fromSearch = g_searchJoinPending != 0 && g_searchJoinPending == le->m_ulSteamIDLobby;
                        g_searchJoinPending = 0;
                        if (le->m_EChatRoomEnterResponse == k_EChatRoomEnterResponseSuccess) {
                            g_currentLobby = le->m_ulSteamIDLobby;
                            Log("Entered Steam SDR Lobby %016llX (resp=%u)",
                                (unsigned long long)g_currentLobby, le->m_EChatRoomEnterResponse);
                            // A lobby joined before its data was known (a friend's invite): its
                            // host's name is checked now, before this PC's game signs in there.
                            CSteamID entered(g_currentLobby);
                            if (HostHasOwnName(entered)) {
                                RefuseSameNameLobby(g_currentLobby, SteamMatchmaking()->GetLobbyData(entered, "host_name"));
                                SteamMatchmaking()->LeaveLobby(entered);
                                g_currentLobby = 0;
                                g_lobbyOwner.store(0);
                                ForgetLobbyPeers();
                                SendLobbyStatusToGame();
                                SendHostDiagToGame();
                            } else {
                                SyncLobbyMembers(g_currentLobby);
                                StartSearchLobbies(true);
                                // Watched until its host's link is up, however it was joined
                                // (see LeaveUnreachableRoom).
                                g_awaitHostLobby = g_currentLobby;
                                g_awaitHostFromSearch = fromSearch;
                                g_awaitHostSince = std::chrono::steady_clock::now();
                            }
                        } else {
                            Log("Failed to enter Steam SDR Lobby (resp=%u)", le->m_EChatRoomEnterResponse);
                        }
                    }
                }
            } else if (cb.m_iCallback == SteamNetworkingMessagesSessionRequest_t::k_iCallback) {
                const auto* req = reinterpret_cast<const SteamNetworkingMessagesSessionRequest_t*>(cb.m_pubParam);
                uint64_t peer = req->m_identityRemote.GetSteamID64();
                // Anyone else's request is left to time out (a member heard from too early tries
                // again, and our own first send to it accepts it too).
                if (IsLobbyMember(peer)) {
                    SteamNetworkingMessages()->AcceptSessionWithUser(req->m_identityRemote);
                    if (g_knownPeers.count(peer) == 0) NotifyPeerToGame(peer, peer == g_lobbyOwner.load());
                    Log("Accepted incoming Steam SDR session from %016llX", (unsigned long long)peer);
                }
            } else if (cb.m_iCallback == SteamNetworkingMessagesSessionFailed_t::k_iCallback) {
                const auto* fail = reinterpret_cast<const SteamNetworkingMessagesSessionFailed_t*>(cb.m_pubParam);
                if (SteamNetworkingMessages()) {
                    SteamNetworkingMessages()->CloseSessionWithUser(fail->m_info.m_identityRemote);
                }
                Log("Steam SDR session reset for %016llX (reason=%d: %s)",
                    (unsigned long long)fail->m_info.m_identityRemote.GetSteamID64(),
                    fail->m_info.m_eEndReason, fail->m_info.m_szEndDebug);
            } else if (cb.m_iCallback == GameLobbyJoinRequested_t::k_iCallback) {
                const auto* j = reinterpret_cast<const GameLobbyJoinRequested_t*>(cb.m_pubParam);
                Log("Steam Friend 'Join Game' accepted -> lobby %016llX",
                    (unsigned long long)j->m_steamIDLobby.ConvertToUint64());
                JoinTargetLobby(j->m_steamIDLobby, "friend-invite");
            } else if (cb.m_iCallback == LobbyChatUpdate_t::k_iCallback) {
                if (g_currentLobby) SyncLobbyMembers(g_currentLobby);
            }
            SteamAPI_ManualDispatch_FreeLastCallback(pipe);
        }

        // 3. Receive SDR real-time UDP packets (Channel 0) & reliable control messages (Channel 1)
        if (SteamNetworkingMessages()) {
            for (;;) {
                int n = SteamNetworkingMessages()->ReceiveMessagesOnChannel(kSdrDataChannel, rxMsgs.data(), int(rxMsgs.size()));
                if (n <= 0) break;
                for (int i = 0; i < n; ++i) {
                    SteamNetworkingMessage_t* m = rxMsgs[i];
                    uint64_t srcPeer = m->m_identityPeer.GetSteamID64();
                    const auto* data = static_cast<const uint8_t*>(m->GetData());
                    int sz = m->GetSize();
                    if (sz >= 8 && std::memcmp(data, "GFSH", 4) == 0) {
                        // A link beat (see WatchFlows); bridges before Dec 2026 drop these.
                        if (IsLobbyMember(srcPeer)) NoteBeat(srcPeer, data);
                    } else if (sz > 10 && std::memcmp(data, "GFSD", 4) == 0 && IsLobbyMember(srcPeer)) {
                        NoteHeard(srcPeer, true);
                        uint16_t seq = 0, sport = 0, dport = 0;
                        std::memcpy(&seq, &data[4], 2);
                        std::memcpy(&sport, &data[6], 2);
                        std::memcpy(&dport, &data[8], 2);
                        if (g_knownPeers.count(srcPeer) == 0) NotifyPeerToGame(srcPeer, srcPeer == g_lobbyOwner.load());

                        // For the local crosscom-server's Quazal ports (21030..21039), and anything a
                        // joiner's game sent to 127.0.0.1 (the top bit of its number: this machine,
                        // where the server sees every player, this PC's game directly and the others
                        // at their proxies): sent from the joiner's bi-directional proxy, so the
                        // answers go back to it, from the address its game sent to.
                        const uint64_t owner = g_lobbyOwner.load();
                        const bool quazal = dport >= kQuazalMinPort && dport <= kQuazalMaxPort;
                        const bool toLoopback = (seq & kViaHostLoopback) != 0;
                        if ((quazal && (owner == 0 || owner == g_localSteamId)) ||
                            (toLoopback && owner == g_localSteamId)) {
                            if (!SeenRecently(srcPeer, seq)) {
                                ForwardToLocalServerProxy(srcPeer, sport, dport, data + 10, sz - 10);
                            }
                        } else {
                            uint8_t srcA = 1, srcB = 2;
                            SteamIdToVip(srcPeer, srcA, srcB);
                            uint32_t bodyLen = uint32_t(sz - 4);
                            std::vector<uint8_t> out(5 + 8 + 2 + bodyLen);
                            std::memcpy(&out[0], "GFS1", 4);
                            out[4] = 0x04; // DATA_RX
                            std::memcpy(&out[5], &srcPeer, 8);
                            out[13] = srcA;
                            out[14] = srcB;
                            std::memcpy(&out[15], data + 4, bodyLen);
                            SendToGame(out.data(), int(out.size()));
                        }
                    }
                    m->Release();
                }
            }

            for (;;) {
                int n = SteamNetworkingMessages()->ReceiveMessagesOnChannel(kSdrCtrlChannel, rxMsgs.data(), int(rxMsgs.size()));
                if (n <= 0) break;
                for (int i = 0; i < n; ++i) {
                    SteamNetworkingMessage_t* m = rxMsgs[i];
                    uint64_t srcPeer = m->m_identityPeer.GetSteamID64();
                    const auto* data = static_cast<const uint8_t*>(m->GetData());
                    int sz = m->GetSize();
                    // OnlineConfig requests: served by the lobby's host alone, to its lobby's players
                    // (each making a few accounts here at most).
                    const bool hosting = g_lobbyOwner.load() == g_localSteamId;
                    if (sz >= 12 && std::memcmp(data, "GFSC", 4) == 0 && hosting && IsLobbyMember(srcPeer)) {
                        uint32_t reqId = 0;
                        std::memcpy(&reqId, &data[4], 4);
                        size_t pos = 8;
                        if (pos < size_t(sz)) {
                            uint8_t ulen = data[pos++];
                            if (pos + ulen + 1 <= size_t(sz)) {
                                std::string user(reinterpret_cast<const char*>(&data[pos]), ulen);
                                pos += ulen;
                                uint8_t plen = data[pos++];
                                if (pos + plen + 2 <= size_t(sz)) {
                                    std::string pass(reinterpret_cast<const char*>(&data[pos]), plen);
                                    pos += plen;
                                    uint16_t pathLen = 0;
                                    std::memcpy(&pathLen, &data[pos], 2);
                                    pos += 2;
                                    if (pos + pathLen <= size_t(sz)) {
                                        std::string path(reinterpret_cast<const char*>(&data[pos]), pathLen);
                                        if (AllowAccountFor(srcPeer, user)) {
                                            HandleRemoteConfigReqAsync(srcPeer, reqId, std::move(user), std::move(pass), std::move(path));
                                        } else {
                                            Log("Not serving peer %016llX another account (it has %zu here already)",
                                                (unsigned long long)srcPeer, kMaxAccountsPerPeer);
                                        }
                                    }
                                }
                            }
                        }
                    } else if (sz >= 8 && std::memcmp(data, "GFSR", 4) == 0 && srcPeer != 0 &&
                               srcPeer != g_localSteamId && srcPeer == g_lobbyOwner.load()) {
                        // Answers from the lobby's host alone: one from anyone else could point the
                        // game at a server of its choosing.
                        uint32_t bodyLen = uint32_t(sz - 4);
                        std::vector<uint8_t> out(5 + bodyLen);
                        std::memcpy(&out[0], "GFS1", 4);
                        out[4] = 0x08; // REMOTE_ONLINE_CONFIG_RESP
                        std::memcpy(&out[5], &data[4], bodyLen);
                        SendToGame(out.data(), int(out.size()));
                    }
                    m->Release();
                }
            }
        }

        // 4. Periodic SDR status check, auto-host fallback & lobby sync
        auto now = std::chrono::steady_clock::now();
        if (!loggedSdrReady && SteamNetworkingUtils()) {
            SteamRelayNetworkStatus_t st = {};
            SteamNetworkingUtils()->GetRelayNetworkStatus(&st);
            if (st.m_eAvail == k_ESteamNetworkingAvailability_Current) {
                loggedSdrReady = true;
                g_relayReady = true;
                Log("Valve SDR Relay Network CURRENT (%s)", st.m_debugMsg);
                SendLobbyStatusToGame();
            }
        }
        if (!g_manualControl && g_mode == LobbyMode::Auto && !g_autoHostTriggered &&
            g_currentLobby == 0 && g_pendingJoinLobby == k_uAPICallInvalid &&
            now - g_startTime > std::chrono::milliseconds(2500)) {
            g_autoHostTriggered = true;
            StartHostLobby();
        }
        if (now - lastSync > std::chrono::seconds(2)) {
            lastSync = now;
            if (g_currentLobby) SyncLobbyMembers(g_currentLobby);
            SendHelloToGame();
            SendLobbyStatusToGame();
            SendHostDiagToGame();
            LogLinks();
            WatchRelayNetwork();
        }
        if (now - lastHostCheck > std::chrono::milliseconds(250)) {
            lastHostCheck = now;
            LeaveUnreachableRoom();
            WatchFlows();
        }
        if (!g_manualControl && g_mode == LobbyMode::Join && g_currentLobby == 0 && now - lastSearch > std::chrono::seconds(3)) {
            lastSearch = now;
            if (!TryFindFriendLobby()) StartSearchLobbies(false);
        } else if (now - lastSearch > std::chrono::seconds(5)) {
            lastSearch = now;
            StartSearchLobbies(true);
        }

        Sleep(1);
    }

    timeEndPeriod(1);

    for (auto& [k, ps] : g_serverProxies) {
        closesocket(ps.sock);
    }
    g_serverProxies.clear();

    if (g_currentLobby && SteamMatchmaking()) {
        SteamMatchmaking()->LeaveLobby(CSteamID(g_currentLobby));
    }
    if (hParent) CloseHandle(hParent);
    SteamAPI_Shutdown();
    if (g_ipcSock != INVALID_SOCKET) closesocket(g_ipcSock);
    WSACleanup();
    if (g_log) std::fclose(g_log);
    return 0;
}
