#include "stdafx.h"
#include "cutscene_skip.hpp"
#include "gyro_aim.hpp"

#include <winsock2.h>
#include <ws2tcpip.h>
#include <iphlpapi.h>

#include <spdlog/spdlog.h>
#include <safetyhook.hpp>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <string>
#include <vector>

namespace CutsceneSkip {
namespace {

using BinkDoFrameFn = int(__stdcall*)(void* hbink);
using BinkCloseFn   = void(__stdcall*)(void* hbink);
using BinkGotoFn    = void(__stdcall*)(void* hbink, uint32_t frame, int32_t flags);

enum class OnlineRole : uint8_t {
    SoloOrUnknown = 0,
    Host          = 1,
    Client        = 2,
};

struct TrackedMovie {
    void*     hbink     = nullptr;
    ULONGLONG startTick = 0;
    bool      wasDown   = false;
    bool      skipped   = false;
};

#pragma pack(push, 1)
struct SkipSyncPacket {
    char     magic[8]; // "GRFSSKIP"
    uint32_t senderId;
    uint32_t seq;
    uint32_t frames;
    uint32_t width;
};
#pragma pack(pop)
static_assert(sizeof(SkipSyncPacket) == 24, "SkipSyncPacket size mismatch");

struct PendingRemoteSkip {
    bool      valid    = false;
    ULONGLONG recvTick = 0;
    uint32_t  senderId = 0;
    uint32_t  seq      = 0;
    uint32_t  frames   = 0;
    uint32_t  width    = 0;
};

constexpr size_t    kMaxTrackedMovies   = 16;
constexpr ULONGLONG kStartGraceMs       = 350;
constexpr ULONGLONG kRemoteSkipTtlMs    = 4500;
constexpr uint16_t  kSkipSyncPort       = 21091;

// Where each v1.8 exe keeps its mode object: a function both exes share byte for byte but for the
// address, `mov ecx, [modeObject]; mov eax, [ecx]; mov edx, [eax+0x8c]` (DX11's is the one
// Cross-Com's lobby.rs checks), and the primary vtable of SES_cl_Manager_LHHM (RTTI), which the
// mode object has while online. The class is the same in both, so is the host flag's offset.
struct RoleProbe {
    const char* exe;
    uintptr_t   knownAt;
    uintptr_t   modeObjectPtr;
    uint32_t    onlineModeVtbl;
};
constexpr RoleProbe kRoleProbes[] = {
    { "DX11", 0x00B62400, 0x00FE9A88, 0x00DDCDC4 },
    { "DX9",  0x005572D0, 0x0149EE60, 0x011F1DB4 },
};
constexpr uintptr_t kIsHostOffset = 0x5;

std::atomic<bool>         g_enabled{ false };
std::atomic<bool>         g_hostSync{ true };
std::atomic<bool>         g_clientCanSkip{ false };
BinkGotoFn                g_binkGoto = nullptr;
SafetyHookInline          g_hookBinkDoFrame{};
SafetyHookInline          g_hookBinkClose{};
std::mutex                g_trackMutex;
std::vector<TrackedMovie> g_tracked;

std::mutex        g_syncMutex;
bool              g_wsaStarted      = false;
SOCKET            g_syncSock        = INVALID_SOCKET;
uint32_t          g_mySenderId      = 0;
std::atomic<uint32_t> g_skipSeq{ 1 };
PendingRemoteSkip g_lastRemote{};
PendingRemoteSkip g_consumedRemote{};

bool IsReadableRange(const void* addr, size_t size) {
    if (!addr || size == 0) {
        return false;
    }
    MEMORY_BASIC_INFORMATION mbi{};
    if (VirtualQuery(addr, &mbi, sizeof(mbi)) != sizeof(mbi) || mbi.State != MEM_COMMIT) {
        return false;
    }
    const DWORD prot = mbi.Protect & 0xFF;
    if (prot == PAGE_NOACCESS || prot == PAGE_EXECUTE) {
        return false;
    }
    const uintptr_t start = reinterpret_cast<uintptr_t>(addr);
    const uintptr_t regionEnd = reinterpret_cast<uintptr_t>(mbi.BaseAddress) + mbi.RegionSize;
    return start + size <= regionEnd;
}

const RoleProbe* FindRoleProbe() {
    for (const RoleProbe& p : kRoleProbes) {
        uint8_t expected[14] = { 0x8B, 0x0D, 0, 0, 0, 0, 0x8B, 0x01, 0x8B, 0x90, 0x8C, 0x00, 0x00, 0x00 };
        const uint32_t addr = static_cast<uint32_t>(p.modeObjectPtr);
        std::memcpy(expected + 2, &addr, sizeof(addr));
        const void* at = reinterpret_cast<const void*>(p.knownAt);
        if (IsReadableRange(at, sizeof(expected)) && std::memcmp(at, expected, sizeof(expected)) == 0) {
            SPDLOG_INFO("CutsceneSkip: co-op role read from the {} exe's mode object", p.exe);
            return &p;
        }
    }
    SPDLOG_WARN("CutsceneSkip: exe build not recognised: the co-op role is unknown, so this PC's skips aren't synced");
    return nullptr;
}

OnlineRole QueryOnlineRole() {
    static const RoleProbe* const s_probe = FindRoleProbe();
    if (!s_probe) {
        return OnlineRole::SoloOrUnknown;
    }

    const void* modePtrAddr = reinterpret_cast<const void*>(s_probe->modeObjectPtr);
    if (!IsReadableRange(modePtrAddr, sizeof(uint32_t))) {
        return OnlineRole::SoloOrUnknown;
    }
    const uintptr_t modeObj = static_cast<uintptr_t>(*reinterpret_cast<const uint32_t*>(modePtrAddr));
    if (!modeObj || !IsReadableRange(reinterpret_cast<const void*>(modeObj), 8)) {
        return OnlineRole::SoloOrUnknown;
    }
    const uint32_t vtbl = *reinterpret_cast<const uint32_t*>(modeObj);
    if (vtbl != s_probe->onlineModeVtbl) {
        return OnlineRole::SoloOrUnknown;
    }
    const uint8_t isHost = *reinterpret_cast<const uint8_t*>(modeObj + kIsHostOffset);
    return (isHost != 0) ? OnlineRole::Host : OnlineRole::Client;
}

// Not an address a LAN peer could reach this PC at: this host, link-local, multicast, or the
// 198.18.0.0/15 fake-IP range of Clash/mihomo/sing-box TUN adapters.
bool IsLanCandidate(uint32_t ip) {
    const uint8_t a = static_cast<uint8_t>(ip >> 24);
    const uint8_t b = static_cast<uint8_t>(ip >> 16);
    return a != 0 && a != 127 && a < 224 && !(a == 169 && b == 254) && !(a == 198 && (b & 0xFE) == 18);
}

// The directed broadcast address of each IPv4 network this PC is on (host byte order), sent to
// besides 255.255.255.255: Windows puts that out on one interface only, and with a proxy's TUN
// adapter up, that's the TUN. Read when needed, so a network joined later counts too.
std::vector<uint32_t> LanBroadcastTargets() {
    std::vector<uint32_t> out;
    std::vector<uint64_t> buf; // IP_ADAPTER_ADDRESSES wants 8-byte alignment
    ULONG size = 16 * 1024;
    ULONG rc = ERROR_BUFFER_OVERFLOW;
    for (int i = 0; i < 4 && rc == ERROR_BUFFER_OVERFLOW; ++i) {
        buf.resize((size + 7) / 8);
        rc = GetAdaptersAddresses(AF_INET, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER,
                                  nullptr, reinterpret_cast<IP_ADAPTER_ADDRESSES*>(buf.data()), &size);
    }
    if (rc != NO_ERROR) {
        return out;
    }
    for (auto* a = reinterpret_cast<const IP_ADAPTER_ADDRESSES*>(buf.data()); a; a = a->Next) {
        // Cross-Com's Steam SDR adapter is reached through 255.255.255.255, which it relays.
        if (a->OperStatus != IfOperStatusUp || a->IfType == IF_TYPE_SOFTWARE_LOOPBACK ||
            (a->AdapterName && std::strcmp(a->AdapterName, "GRFS-SDR") == 0))
        {
            continue;
        }
        for (auto* u = a->FirstUnicastAddress; u; u = u->Next) {
            const sockaddr* sa = u->Address.lpSockaddr;
            if (!sa || sa->sa_family != AF_INET) {
                continue;
            }
            const uint32_t ip = ntohl(reinterpret_cast<const sockaddr_in*>(sa)->sin_addr.s_addr);
            const unsigned prefix = u->OnLinkPrefixLength;
            if (!IsLanCandidate(ip) || prefix < 8 || prefix > 29) {
                continue;
            }
            const uint32_t mask = 0xFFFFFFFFu << (32 - prefix);
            const uint32_t bcast = (ip & mask) | ~mask;
            if (std::find(out.begin(), out.end(), bcast) == out.end()) {
                out.push_back(bcast);
            }
        }
    }
    return out;
}

std::string FormatTargets(const std::vector<uint32_t>& targets) {
    std::string out;
    for (uint32_t t : targets) {
        if (!out.empty()) {
            out += ", ";
        }
        out += std::to_string(t >> 24) + "." + std::to_string((t >> 16) & 0xFF) + "." +
               std::to_string((t >> 8) & 0xFF) + "." + std::to_string(t & 0xFF);
    }
    return out.empty() ? "none" : out;
}

void InitSyncSocket() {
    std::lock_guard<std::mutex> lock(g_syncMutex);
    if (g_syncSock != INVALID_SOCKET) {
        return;
    }
    WSADATA wsa{};
    if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) {
        SPDLOG_WARN("CutsceneSkip: WSAStartup failed (err={}); host sync disabled.", WSAGetLastError());
        return;
    }
    g_wsaStarted = true;
    g_mySenderId = GetCurrentProcessId() ^ GetTickCount();

    SOCKET s = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    if (s == INVALID_SOCKET) {
        SPDLOG_WARN("CutsceneSkip: UDP socket creation failed (err={}).", WSAGetLastError());
        return;
    }

    BOOL yes = TRUE;
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, reinterpret_cast<const char*>(&yes), sizeof(yes));
    setsockopt(s, SOL_SOCKET, SO_BROADCAST, reinterpret_cast<const char*>(&yes), sizeof(yes));
    u_long nonBlocking = 1;
    ioctlsocket(s, FIONBIO, &nonBlocking);

    sockaddr_in bindAddr{};
    bindAddr.sin_family = AF_INET;
    bindAddr.sin_port = htons(kSkipSyncPort);
    bindAddr.sin_addr.s_addr = INADDR_ANY;

    bool boundFixed = true;
    if (bind(s, reinterpret_cast<const sockaddr*>(&bindAddr), sizeof(bindAddr)) == SOCKET_ERROR) {
        boundFixed = false;
        bindAddr.sin_port = 0;
        if (bind(s, reinterpret_cast<const sockaddr*>(&bindAddr), sizeof(bindAddr)) == SOCKET_ERROR) {
            SPDLOG_WARN("CutsceneSkip: Sync UDP bind failed (err={}).", WSAGetLastError());
            closesocket(s);
            return;
        }
    }

    g_syncSock = s;
    SPDLOG_INFO("CutsceneSkip: Host-Client sync UDP socket ready on port {} (fixed={}, subnet broadcasts: {})",
                boundFixed ? kSkipSyncPort : 0, boundFixed, FormatTargets(LanBroadcastTargets()));
}

void BroadcastHostSkip(uint32_t frames, uint32_t width) {
    const std::vector<uint32_t> targets = LanBroadcastTargets();
    std::lock_guard<std::mutex> lock(g_syncMutex);
    if (g_syncSock == INVALID_SOCKET) {
        return;
    }

    SkipSyncPacket pkt{};
    std::memcpy(pkt.magic, "GRFSSKIP", 8);
    pkt.senderId = g_mySenderId;
    pkt.seq      = g_skipSeq.fetch_add(1, std::memory_order_relaxed);
    pkt.frames   = frames;
    pkt.width    = width;

    sockaddr_in bcast{};
    bcast.sin_family = AF_INET;
    bcast.sin_port = htons(kSkipSyncPort);
    bcast.sin_addr.s_addr = htonl(INADDR_BROADCAST);

    for (int i = 0; i < 2; ++i) {
        sendto(g_syncSock, reinterpret_cast<const char*>(&pkt), sizeof(pkt), 0,
               reinterpret_cast<const sockaddr*>(&bcast), sizeof(bcast));
    }

    for (uint32_t target : targets) {
        sockaddr_in sub{};
        sub.sin_family = AF_INET;
        sub.sin_port = htons(kSkipSyncPort);
        sub.sin_addr.s_addr = htonl(target);
        for (int i = 0; i < 2; ++i) {
            sendto(g_syncSock, reinterpret_cast<const char*>(&pkt), sizeof(pkt), 0,
                   reinterpret_cast<const sockaddr*>(&sub), sizeof(sub));
        }
    }

    SPDLOG_INFO("CutsceneSkip: Broadcast Host skip sync (seq={}, frames={}, width={}, to 255.255.255.255, {})",
                pkt.seq, frames, width, FormatTargets(targets));
}

bool PollRemoteHostSkip(uint32_t frames, uint32_t width) {
    std::lock_guard<std::mutex> lock(g_syncMutex);
    if (g_syncSock == INVALID_SOCKET) {
        return false;
    }

    const ULONGLONG now = GetTickCount64();
    for (int i = 0; i < 16; ++i) {
        SkipSyncPacket pkt{};
        sockaddr_in from{};
        int fromLen = sizeof(from);
        int rc = recvfrom(g_syncSock, reinterpret_cast<char*>(&pkt), sizeof(pkt), 0,
                          reinterpret_cast<sockaddr*>(&from), &fromLen);
        if (rc <= 0) {
            break;
        }
        if (rc != static_cast<int>(sizeof(SkipSyncPacket))) {
            continue;
        }
        if (std::memcmp(pkt.magic, "GRFSSKIP", 8) != 0 || pkt.senderId == g_mySenderId) {
            continue;
        }
        if (g_consumedRemote.valid && g_consumedRemote.senderId == pkt.senderId && g_consumedRemote.seq == pkt.seq) {
            continue;
        }
        g_lastRemote.valid    = true;
        g_lastRemote.recvTick = now;
        g_lastRemote.senderId = pkt.senderId;
        g_lastRemote.seq      = pkt.seq;
        g_lastRemote.frames   = pkt.frames;
        g_lastRemote.width    = pkt.width;
    }

    if (!g_lastRemote.valid) {
        return false;
    }
    if ((now - g_lastRemote.recvTick) > kRemoteSkipTtlMs) {
        g_lastRemote.valid = false;
        return false;
    }
    if (width != g_lastRemote.width) {
        return false;
    }
    if (g_lastRemote.frames != 0) {
        int diff = static_cast<int>(frames) - static_cast<int>(g_lastRemote.frames);
        if (std::abs(diff) > 30) {
            return false;
        }
    }

    g_consumedRemote = g_lastRemote;
    g_lastRemote.valid = false;
    return true;
}

bool IsGameForeground() {
    HWND fg = GetForegroundWindow();
    if (!fg) {
        return false;
    }
    DWORD fgPid = 0;
    GetWindowThreadProcessId(fg, &fgPid);
    return fgPid == GetCurrentProcessId();
}

bool IsSkipInputDown() {
    if (!IsGameForeground() || GyroAim::IsOverlayOpen()) {
        return false;
    }
    if ((GetAsyncKeyState(VK_SPACE) & 0x8000) != 0 ||
        (GetAsyncKeyState(VK_ESCAPE) & 0x8000) != 0 ||
        (GetAsyncKeyState(VK_RETURN) & 0x8000) != 0)
    {
        return true;
    }
    return GyroAim::IsSkipButtonDown();
}

bool ReadBinkHeader(void* hbink, uint32_t& width, uint32_t& height, uint32_t& frames, uint32_t& frameNum) {
    if (!IsReadableRange(hbink, 16)) {
        return false;
    }
    const auto* fields = reinterpret_cast<const uint32_t*>(hbink);
    width    = fields[0];
    height   = fields[1];
    frames   = fields[2];
    frameNum = fields[3];
    return true;
}

int __stdcall HookBinkDoFrame(void* hbink) {
    if (g_enabled.load(std::memory_order_acquire) && hbink && g_binkGoto) {
        uint32_t width = 0, height = 0, frames = 0, frameNum = 0;
        if (ReadBinkHeader(hbink, width, height, frames, frameNum) &&
            width >= 1024 && height >= 576 && frames >= 180)
        {
            const OnlineRole role = QueryOnlineRole();
            const bool hostSync = g_hostSync.load(std::memory_order_acquire);
            const bool clientCanSkip = g_clientCanSkip.load(std::memory_order_acquire);
            const bool allowLocalKey = (role != OnlineRole::Client) || clientCanSkip;

            bool localSkip = false;
            bool syncSkip  = false;
            const bool nowDown = allowLocalKey ? IsSkipInputDown() : false;
            const ULONGLONG nowTick = GetTickCount64();

            if (hostSync && role != OnlineRole::Host && frameNum < frames - 2) {
                syncSkip = PollRemoteHostSkip(frames, width);
            }

            {
                std::lock_guard<std::mutex> lock(g_trackMutex);
                auto it = std::find_if(g_tracked.begin(), g_tracked.end(), [hbink](const TrackedMovie& m) {
                    return m.hbink == hbink;
                });
                if (it == g_tracked.end()) {
                    if (g_tracked.size() >= kMaxTrackedMovies) {
                        g_tracked.erase(g_tracked.begin());
                    }
                    g_tracked.push_back(TrackedMovie{ hbink, nowTick, nowDown, false });
                    it = g_tracked.end() - 1;
                }
                if (!it->skipped && frameNum < frames - 2) {
                    if (syncSkip) {
                        it->skipped = true;
                    } else if (allowLocalKey && (nowTick - it->startTick) >= kStartGraceMs && nowDown && !it->wasDown) {
                        it->skipped = true;
                        localSkip = true;
                    }
                }
                it->wasDown = nowDown;
            }

            if (syncSkip) {
                g_binkGoto(hbink, frames, 0);
                SPDLOG_INFO("CutsceneSkip: Auto-skipped Bink cutscene via Host sync ({}x{}, frame {} -> {})",
                            width, height, frameNum, frames);
            } else if (localSkip) {
                g_binkGoto(hbink, frames, 0);
                SPDLOG_INFO("CutsceneSkip: Skipped Bink cutscene ({}x{}, frame {} -> {}, role={})",
                            width, height, frameNum, frames, static_cast<int>(role));
                if (hostSync && role == OnlineRole::Host) {
                    BroadcastHostSkip(frames, width);
                }
            }
        }
    }
    return g_hookBinkDoFrame.unsafe_stdcall<int>(hbink);
}

void __stdcall HookBinkClose(void* hbink) {
    if (hbink) {
        std::lock_guard<std::mutex> lock(g_trackMutex);
        g_tracked.erase(
            std::remove_if(g_tracked.begin(), g_tracked.end(), [hbink](const TrackedMovie& m) {
                return m.hbink == hbink;
            }),
            g_tracked.end());
    }
    g_hookBinkClose.unsafe_stdcall<void>(hbink);
}

} // namespace

void Init(bool enabled, bool hostSync, bool clientCanSkipInCoop) {
    g_enabled.store(enabled, std::memory_order_release);
    g_hostSync.store(hostSync, std::memory_order_release);
    g_clientCanSkip.store(clientCanSkipInCoop, std::memory_order_release);
    if (!enabled) {
        SPDLOG_INFO("CutsceneSkip: Disabled by config.");
        return;
    }

    HMODULE hBink = GetModuleHandleA("binkw32.dll");
    if (!hBink) {
        hBink = LoadLibraryA("binkw32.dll");
    }
    if (!hBink) {
        SPDLOG_WARN("CutsceneSkip: binkw32.dll not loaded; cutscene key-skip unavailable.");
        return;
    }

    FARPROC pDoFrame = GetProcAddress(hBink, "_BinkDoFrame@4");
    FARPROC pClose   = GetProcAddress(hBink, "_BinkClose@4");
    FARPROC pGoto    = GetProcAddress(hBink, "_BinkGoto@12");

    if (!pDoFrame || !pClose || !pGoto) {
        SPDLOG_WARN("CutsceneSkip: Missing Bink exports (DoFrame={}, Close={}, Goto={}).",
                    reinterpret_cast<const void*>(pDoFrame),
                    reinterpret_cast<const void*>(pClose),
                    reinterpret_cast<const void*>(pGoto));
        return;
    }

    g_binkGoto = reinterpret_cast<BinkGotoFn>(pGoto);
    // Each hook goes live only once it's stored: the detours call the originals through these
    // globals, and the intro videos may be playing on the game's thread right now.
    g_hookBinkDoFrame = safetyhook::create_inline(reinterpret_cast<void*>(pDoFrame), &HookBinkDoFrame,
                                                  safetyhook::InlineHook::StartDisabled);
    g_hookBinkClose   = safetyhook::create_inline(reinterpret_cast<void*>(pClose), &HookBinkClose,
                                                  safetyhook::InlineHook::StartDisabled);
    if (g_hookBinkDoFrame && !g_hookBinkDoFrame.enable()) {
        g_hookBinkDoFrame = {};
    }
    if (g_hookBinkClose && !g_hookBinkClose.enable()) {
        g_hookBinkClose = {};
    }

    SPDLOG_INFO("CutsceneSkip: Hooks attached (BinkDoFrame={} [{}], BinkClose={} [{}], BinkGoto={}, hostSync={}, clientCanSkip={})",
                reinterpret_cast<const void*>(pDoFrame), static_cast<bool>(g_hookBinkDoFrame),
                reinterpret_cast<const void*>(pClose), static_cast<bool>(g_hookBinkClose),
                reinterpret_cast<const void*>(pGoto), hostSync, clientCanSkipInCoop);

    if (hostSync) {
        InitSyncSocket();
    }
}

void Shutdown() {
    g_enabled.store(false, std::memory_order_release);
    g_hookBinkDoFrame = {};
    g_hookBinkClose = {};
    {
        std::lock_guard<std::mutex> lock(g_trackMutex);
        g_tracked.clear();
    }
    std::lock_guard<std::mutex> slock(g_syncMutex);
    if (g_syncSock != INVALID_SOCKET) {
        closesocket(g_syncSock);
        g_syncSock = INVALID_SOCKET;
    }
    if (g_wsaStarted) {
        WSACleanup();
        g_wsaStarted = false;
    }
}

} // namespace CutsceneSkip
