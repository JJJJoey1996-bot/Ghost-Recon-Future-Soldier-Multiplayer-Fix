#include "stdafx.h"
#include "unlocks.hpp"
#include "gyro_aim.hpp"

#include <spdlog/spdlog.h>
#include <safetyhook.hpp>

#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <string>
#include <thread>

namespace Unlocks
{
namespace
{
    Options g_opts{};
    bool g_isDx11 = true;
    uintptr_t g_exeBase = 0;
    bool g_dlcPresent[4] = { false, false, false, false };

    std::mutex g_aiMutex;
    uintptr_t g_lastAiBase = 0;
    uintptr_t g_lastEnginePtr = 0;

    using GetConfigStringFn = const char*(__cdecl*)(const char* key, const char* defaultVal);
    using HasDlcFn = uint8_t(__cdecl*)(uint32_t dlcIdx);

    std::atomic<uintptr_t> g_origGetConfigString{0};
    std::atomic<uintptr_t> g_origHasDlc{0};

    SafetyHookInline g_hookLoadLibraryA{};
    SafetyHookInline g_hookLoadLibraryW{};
    SafetyHookInline g_hookLoadLibraryExA{};
    SafetyHookInline g_hookLoadLibraryExW{};

    bool IsReadableMemory(const void* addr, size_t size)
    {
        if (!addr || size == 0)
            return false;
        MEMORY_BASIC_INFORMATION mbi{};
        if (VirtualQuery(addr, &mbi, sizeof(mbi)) != sizeof(mbi))
            return false;
        if (mbi.State != MEM_COMMIT)
            return false;
        DWORD prot = mbi.Protect & 0xFF;
        if (prot == PAGE_NOACCESS || prot == PAGE_EXECUTE)
            return false;
        uintptr_t start = reinterpret_cast<uintptr_t>(addr);
        uintptr_t regionEnd = reinterpret_cast<uintptr_t>(mbi.BaseAddress) + mbi.RegionSize;
        return start + size <= regionEnd;
    }

    bool WriteProtected(uintptr_t addr, const void* data, size_t len)
    {
        auto* p = reinterpret_cast<uint8_t*>(addr);
        DWORD oldProt = 0;
        if (!VirtualProtect(p, len, PAGE_EXECUTE_READWRITE, &oldProt))
            return false;
        std::memcpy(p, data, len);
        FlushInstructionCache(GetCurrentProcess(), p, len);
        DWORD dummy = 0;
        VirtualProtect(p, len, oldProt, &dummy);
        return true;
    }

    bool VerifyAndPatch(uintptr_t addr, const uint8_t* expected, const uint8_t* patch, size_t len, const char* label)
    {
        if (!IsReadableMemory(reinterpret_cast<const void*>(addr), len))
            return false;
        auto* p = reinterpret_cast<const uint8_t*>(addr);
        if (std::memcmp(p, patch, len) == 0)
            return true;
        if (std::memcmp(p, expected, len) != 0) {
            SPDLOG_WARN("Unlocks: skip '{}' at 0x{:08X} (unexpected bytes)", label, addr);
            return false;
        }
        bool ok = WriteProtected(addr, patch, len);
        SPDLOG_INFO("Unlocks: patched '{}' at 0x{:08X} (ok={})", label, addr, ok);
        return ok;
    }

    const char* __cdecl HookGetConfigString(const char* key, const char* defaultVal)
    {
        if (key) {
            if (g_opts.unlockAllContent && _stricmp(key, "forceunlocks") == 0)
                return "everything";
            if (g_opts.bypassUplayPassport && _stricmp(key, "uplaypassport") == 0)
                return "true";
        }
        auto orig = reinterpret_cast<GetConfigStringFn>(g_origGetConfigString.load(std::memory_order_acquire));
        return orig ? orig(key, defaultVal) : defaultVal;
    }

    uint8_t __cdecl HookHasDlc(uint32_t dlcIdx)
    {
        if (g_opts.unlockAllDlc && dlcIdx >= 1 && dlcIdx <= 3 && g_dlcPresent[dlcIdx])
            return 1;
        auto orig = reinterpret_cast<HasDlcFn>(g_origHasDlc.load(std::memory_order_acquire));
        return orig ? orig(dlcIdx) : 0;
    }

    void PatchUplayExeCompat()
    {
        if (g_exeBase == 0)
            return;

        if (g_isDx11) {
            // Official Ubisoft-signed v1.8 DX11 exe: bypass forced offline flag when -playoffline is passed
            const uint8_t offCtx[4] = { 0x85, 0xC0, 0x74, 0x07 };
            if (IsReadableMemory(reinterpret_cast<const void*>(g_exeBase + 0x82CEE9), 4) &&
                std::memcmp(reinterpret_cast<const void*>(g_exeBase + 0x82CEE9), offCtx, 4) == 0)
            {
                const uint8_t exp[7] = { 0xC6, 0x83, 0x5E, 0x06, 0x00, 0x00, 0x01 };
                const uint8_t pat[7] = { 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90 };
                VerifyAndPatch(g_exeBase + 0x82CEED, exp, pat, 7, "DX11 Uplay -playoffline bypass");
            }
            if (g_opts.unlockAllDlc) {
                const uint8_t dlcCtx[5] = { 0xEB, 0x04, 0xC6, 0x43, 0x01 };
                if (IsReadableMemory(reinterpret_cast<const void*>(g_exeBase + 0x826155), 5) &&
                    std::memcmp(reinterpret_cast<const void*>(g_exeBase + 0x826155), dlcCtx, 5) == 0)
                {
                    const uint8_t exp[1] = { 0x00 };
                    const uint8_t pat[1] = { 0x01 };
                    VerifyAndPatch(g_exeBase + 0x82615A, exp, pat, 1, "DX11 Uplay DLC auth fallback");
                }
            }
        } else {
            // Official Ubisoft-signed v1.8 DX9 exe: bypass forced offline flag when -playoffline is passed
            const uint8_t offCtx[4] = { 0x85, 0xC0, 0x74, 0x07 };
            if (IsReadableMemory(reinterpret_cast<const void*>(g_exeBase + 0x9BD2), 4) &&
                std::memcmp(reinterpret_cast<const void*>(g_exeBase + 0x9BD2), offCtx, 4) == 0)
            {
                const uint8_t exp[7] = { 0xC6, 0x87, 0x5E, 0x06, 0x00, 0x00, 0x01 };
                const uint8_t pat[7] = { 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90 };
                VerifyAndPatch(g_exeBase + 0x9BD6, exp, pat, 7, "DX9 Uplay -playoffline bypass");
            }
            if (g_opts.unlockAllDlc) {
                const uint8_t dlcCtx[5] = { 0xEB, 0x04, 0xC6, 0x43, 0x01 };
                if (IsReadableMemory(reinterpret_cast<const void*>(g_exeBase + 0x1E36A), 5) &&
                    std::memcmp(reinterpret_cast<const void*>(g_exeBase + 0x1E36A), dlcCtx, 5) == 0)
                {
                    const uint8_t exp[1] = { 0x00 };
                    const uint8_t pat[1] = { 0x01 };
                    VerifyAndPatch(g_exeBase + 0x1E36F, exp, pat, 1, "DX9 Uplay DLC auth fallback");
                }
            }
        }
    }

    void PatchExeHasDlc()
    {
        if (!g_opts.unlockAllDlc || g_exeBase == 0)
            return;
        if (g_isDx11) {
            const uint8_t ctx[4] = { 0x80, 0x7A, 0x09, 0x00 };
            if (IsReadableMemory(reinterpret_cast<const void*>(g_exeBase + 0x3C08B), 4) &&
                std::memcmp(reinterpret_cast<const void*>(g_exeBase + 0x3C08B), ctx, 4) == 0)
            {
                const uint8_t exp[2] = { 0x74, 0x02 };
                const uint8_t pat[2] = { 0x90, 0x90 };
                VerifyAndPatch(g_exeBase + 0x3C08F, exp, pat, 2, "DX11 HasDlc auth check");
            }
        } else {
            const uint8_t ctx[4] = { 0x80, 0x79, 0x09, 0x00 };
            if (IsReadableMemory(reinterpret_cast<const void*>(g_exeBase + 0x15800A), 4) &&
                std::memcmp(reinterpret_cast<const void*>(g_exeBase + 0x15800A), ctx, 4) == 0)
            {
                const uint8_t exp[2] = { 0x74, 0x02 };
                const uint8_t pat[2] = { 0x90, 0x90 };
                VerifyAndPatch(g_exeBase + 0x15800E, exp, pat, 2, "DX9 HasDlc auth check");
            }
        }
    }

    void AuthorizeMountedDlcs(uint32_t& authorizedMask)
    {
        if (!g_opts.unlockAllDlc || g_exeBase == 0)
            return;
        uintptr_t mgrPtrAddr = g_isDx11 ? (g_exeBase + 0xBE9308) : (g_exeBase + 0x106E6C8);
        if (!IsReadableMemory(reinterpret_cast<const void*>(mgrPtrAddr), sizeof(uintptr_t)))
            return;
        uintptr_t mgr = *reinterpret_cast<const uintptr_t*>(mgrPtrAddr);
        if (mgr == 0 || !IsReadableMemory(reinterpret_cast<const void*>(mgr + 0x19200), sizeof(uint32_t)))
            return;

        uint32_t count = *reinterpret_cast<const uint32_t*>(mgr + 0x19200);
        if (count == 0 || count > 32)
            return;

        for (uint32_t i = 0; i < count; ++i) {
            uintptr_t entry = mgr + 0x2CC + static_cast<size_t>(i) * 0x324;
            if (!IsReadableMemory(reinterpret_cast<const void*>(entry), 0x10))
                break;
            uint32_t err = *reinterpret_cast<const uint32_t*>(entry + 0x4);
            uint16_t dlcId = *reinterpret_cast<const uint16_t*>(entry + 0x2);
            if (err == 0) {
                auto* authPtr = reinterpret_cast<uint8_t*>(entry + 0x9);
                if (*authPtr == 0)
                    *authPtr = 1;
                uint32_t bit = 1u << (i & 31);
                if ((authorizedMask & bit) == 0) {
                    authorizedMask |= bit;
                    SPDLOG_INFO("Unlocks: authorized mounted DLC slot={} dlcId={}", i, dlcId);
                }
            }
        }
    }

    void PatchAiClass(uintptr_t aiBase)
    {
        std::lock_guard<std::mutex> lk(g_aiMutex);

        // Note: We intentionally do NOT touch late_signin (0x9815F), quick_match,
        // or squad_minimum here — those are managed by Cross-Com Enhanced.
        bool needPatch = (g_lastAiBase != aiBase);
        if (!needPatch && (g_opts.unlockAllContent || g_opts.unlockAllDlc)) {
            if (IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0xA9B9B), 1) &&
                *reinterpret_cast<const uint8_t*>(aiBase + 0xA9B9B) != 0x90)
            {
                needPatch = true;
            }
        }
        if (!needPatch && g_opts.bypassUplayPassport) {
            if (IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0xABE00), 1) &&
                *reinterpret_cast<const uint8_t*>(aiBase + 0xABE00) != 0xB0)
            {
                needPatch = true;
            }
        }
        if (!needPatch && g_opts.unlockAllCampaignMissions) {
            if ((IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0x4342E1), 1) &&
                 *reinterpret_cast<const uint8_t*>(aiBase + 0x4342E1) != 0xEB) ||
                (IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0x0E5A69), 1) &&
                 *reinterpret_cast<const uint8_t*>(aiBase + 0x0E5A69) != 0xB1))
            {
                needPatch = true;
            }
        }
        if (!needPatch && g_opts.unlockAllCampaignGear) {
            if ((IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0x4058A5), 1) &&
                 *reinterpret_cast<const uint8_t*>(aiBase + 0x4058A5) != 0xEB) ||
                (IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0x404D98), 1) &&
                 *reinterpret_cast<const uint8_t*>(aiBase + 0x404D98) != 0x01) ||
                (g_opts.unlockAllCampaignCamo &&
                 IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0x404D66), 1) &&
                 *reinterpret_cast<const uint8_t*>(aiBase + 0x404D66) != 0x01) ||
                (g_opts.showHiddenCampaignWeapons &&
                 IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0x02E420), 1) &&
                 *reinterpret_cast<const uint8_t*>(aiBase + 0x02E420) != 0xB3))
            {
                needPatch = true;
            }
        }

        if (needPatch) {
            g_lastAiBase = aiBase;
            g_lastEnginePtr = 0;
            SPDLOG_INFO("Unlocks: patching AICLASS_PC_F.dll at 0x{:08X}", aiBase);

            if (g_opts.unlockAllContent || g_opts.unlockAllDlc) {
                const uint8_t expLoop[2] = { 0x74, 0x0A };
                const uint8_t nop2[2]    = { 0x90, 0x90 };
                VerifyAndPatch(aiBase + 0xA9B9B, expLoop, nop2, 2, "AICLASS Deluxe loop");

                if (g_dlcPresent[1]) {
                    const uint8_t expDlc1[2] = { 0x74, 0x0B };
                    VerifyAndPatch(aiBase + 0xA9BC1, expDlc1, nop2, 2, "AICLASS DLC1 grant");
                }

                const uint8_t expGate1[6] = { 0x0F, 0x84, 0x69, 0x01, 0x00, 0x00 };
                const uint8_t nop6[6]     = { 0x90, 0x90, 0x90, 0x90, 0x90, 0x90 };
                VerifyAndPatch(aiBase + 0xA9EBC, expGate1, nop6, 6, "AICLASS Deluxe/Guerrilla maps gate 1");

                const uint8_t expGate2[2] = { 0x74, 0x16 };
                VerifyAndPatch(aiBase + 0xA9EC9, expGate2, nop2, 2, "AICLASS Deluxe/Guerrilla maps gate 2");

                // Force-unlocks ("everything") full suite ported to PC AICLASS_PC_F.dll:
                const uint8_t expForceAll[2] = { 0x74, 0x06 };
                VerifyAndPatch(aiBase + 0xAA71C, expForceAll, nop2, 2, "AICLASS forceunlocks everything");

                const uint8_t retTrue[6] = { 0xB8, 0x01, 0x00, 0x00, 0x00, 0xC3 }; // mov eax, 1; ret
                const uint8_t expPaintLeaf[6] = { 0x8B, 0x51, 0x14, 0x33, 0xC0, 0x56 };
                VerifyAndPatch(aiBase + 0x47C8A0, expPaintLeaf, retTrue, 6, "AICLASS Paint/Gear unlock leaf");

                const uint8_t expWeaponLeaf[6] = { 0x8B, 0x51, 0x24, 0x33, 0xC0, 0x56 };
                VerifyAndPatch(aiBase + 0x47CBB0, expWeaponLeaf, retTrue, 6, "AICLASS Weapon unlock leaf");

                const uint8_t expBitmaskLeaf[6] = { 0xB8, 0x01, 0x00, 0x00, 0x00, 0x33 };
                VerifyAndPatch(aiBase + 0x47CE50, expBitmaskLeaf, retTrue, 6, "AICLASS Bitmask unlock leaf");

                const uint8_t expCentralDisp[6] = { 0x56, 0x49, 0x57, 0x8B, 0xF8, 0x8B };
                VerifyAndPatch(aiBase + 0x47D1E0, expCentralDisp, retTrue, 6, "AICLASS Central unlock dispatcher");

                const uint8_t expGuerrillaQuery[6] = { 0x8B, 0x4A, 0x20, 0x33, 0xC0, 0x56 };
                VerifyAndPatch(aiBase + 0x4238F0, expGuerrillaQuery, retTrue, 6, "AICLASS Guerrilla map/wave query");

                const uint8_t expGFilter1[2] = { 0x74, 0x08 };
                const uint8_t patGFilter1[2] = { 0xEB, 0x26 };
                VerifyAndPatch(aiBase + 0x420FD8, expGFilter1, patGFilter1, 2, "AICLASS Guerrilla DLC filter 1");

                const uint8_t expGFilter2[2] = { 0x75, 0x1E };
                const uint8_t patGFilter2[2] = { 0xEB, 0x1E };
                VerifyAndPatch(aiBase + 0x420FE0, expGFilter2, patGFilter2, 2, "AICLASS Guerrilla DLC filter 2");

                const uint8_t expModeLock1[6] = { 0x0F, 0x85, 0x53, 0x03, 0x00, 0x00 };
                const uint8_t patModeLock1[6] = { 0xE9, 0x54, 0x03, 0x00, 0x00, 0x90 };
                VerifyAndPatch(aiBase + 0x444320, expModeLock1, patModeLock1, 6, "AICLASS Mode/Level access lock 1");

                const uint8_t expModeLock2[2] = { 0x75, 0x7E };
                const uint8_t patModeLock2[2] = { 0xEB, 0x7E };
                VerifyAndPatch(aiBase + 0x446587, expModeLock2, patModeLock2, 2, "AICLASS Mode/Level access lock 2");

                // Multiplayer Gunsmith attachments, weapons, paints & loadout progression bypass:
                const uint8_t expMpAttach[2] = { 0x74, 0x7D };
                const uint8_t patMpAttach[2] = { 0xEB, 0x7D };
                VerifyAndPatch(aiBase + 0x402F3A, expMpAttach, patMpAttach, 2, "AICLASS MP Gunsmith item/attachment unlock");

                const uint8_t expMpBadge12[3] = { 0x0F, 0x94, 0xC1 };
                const uint8_t patMpBadge12[3] = { 0x30, 0xC9, 0x90 }; // xor cl, cl; nop
                VerifyAndPatch(aiBase + 0x402FF6, expMpBadge12, patMpBadge12, 3, "AICLASS MP Gunsmith lock badge 1");
                VerifyAndPatch(aiBase + 0x403005, expMpBadge12, patMpBadge12, 3, "AICLASS MP Gunsmith lock badge 2");

                const uint8_t expMpBadge3[3] = { 0x0F, 0x94, 0xC2 };
                const uint8_t patMpBadge3[3] = { 0x30, 0xD2, 0x90 }; // xor dl, dl; nop
                VerifyAndPatch(aiBase + 0x40302D, expMpBadge3, patMpBadge3, 3, "AICLASS MP Gunsmith lock badge 3");

                const uint8_t expMpLvlFallback[2] = { 0x7E, 0x11 };
                const uint8_t patMpLvlFallback[2] = { 0xEB, 0x11 };
                VerifyAndPatch(aiBase + 0x4030B1, expMpLvlFallback, patMpLvlFallback, 2, "AICLASS MP Gunsmith level-lock fallback");

                const uint8_t expMpWepList[2] = { 0x74, 0x08 };
                const uint8_t patMpWepList[2] = { 0xEB, 0x08 };
                VerifyAndPatch(aiBase + 0x402C8B, expMpWepList, patMpWepList, 2, "AICLASS MP Gunsmith weapon list unlock");

                const uint8_t expMpEquipChk[2] = { 0x75, 0x7B };
                VerifyAndPatch(aiBase + 0x403196, expMpEquipChk, nop2, 2, "AICLASS MP Gunsmith equip check");

                const uint8_t expMpWepSel[2] = { 0x75, 0x03 };
                VerifyAndPatch(aiBase + 0x4035C2, expMpWepSel, nop2, 2, "AICLASS MP Gunsmith weapon select");

                const uint8_t expMpPaint[2] = { 0x74, 0x05 };
                const uint8_t patMpPaint[2] = { 0xEB, 0x05 };
                VerifyAndPatch(aiBase + 0x403780, expMpPaint, patMpPaint, 2, "AICLASS MP Gunsmith paint/skin equip");

                const uint8_t expMpLoadout[2] = { 0x74, 0x0E };
                const uint8_t patMpLoadout[2] = { 0xEB, 0x0E };
                VerifyAndPatch(aiBase + 0x3FDC55, expMpLoadout, patMpLoadout, 2, "AICLASS MP Loadout slot unlock");
                VerifyAndPatch(aiBase + 0x45A40A, expMpLoadout, patMpLoadout, 2, "AICLASS MP equipment/attachment lock 1");

                const uint8_t expMpEquip2[2] = { 0x74, 0x12 };
                const uint8_t patMpEquip2[2] = { 0xEB, 0x12 };
                VerifyAndPatch(aiBase + 0x45BA3F, expMpEquip2, patMpEquip2, 2, "AICLASS MP loadout/equipment equip 2");

                const uint8_t expMpProg3[2] = { 0x74, 0x60 };
                const uint8_t patMpProg3[2] = { 0xEB, 0x60 };
                VerifyAndPatch(aiBase + 0x45F663, expMpProg3, patMpProg3, 2, "AICLASS MP progression lock 3");

                uint32_t unlockFlag = 1;
                uint32_t levelCap = 80;
                if (IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0x76D76C), 4))
                    WriteProtected(aiBase + 0x76D76C, &unlockFlag, sizeof(unlockFlag));
                if (IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0x7255BC), 4))
                    WriteProtected(aiBase + 0x7255BC, &levelCap, sizeof(levelCap));
            }

            if (g_opts.unlockAllCampaignMissions) {
                const uint8_t expCampList[3] = { 0x0F, 0x97, 0xC1 }; // seta cl
                const uint8_t patCampList[3] = { 0xB1, 0x01, 0x90 }; // mov cl, 1; nop
                VerifyAndPatch(aiBase + 0x0E5A69, expCampList, patCampList, 3, "AICLASS Campaign mission list builder (1..12)");

                const uint8_t expCampHelper[3] = { 0x0F, 0x97, 0xC0 }; // seta al
                const uint8_t patCampHelper[3] = { 0xB0, 0x01, 0x90 }; // mov al, 1; nop
                VerifyAndPatch(aiBase + 0x00E572, expCampHelper, patCampHelper, 3, "AICLASS Campaign mission unlocked helper");

                const uint8_t expCampClick[2] = { 0x74, 0x07 };
                const uint8_t patCampClick[2] = { 0xEB, 0x07 };
                VerifyAndPatch(aiBase + 0x4342E1, expCampClick, patCampClick, 2, "AICLASS Campaign mission select clickable 2..12");

                const uint8_t expCampCard[2] = { 0x75, 0x39 };
                const uint8_t patCampCard[2] = { 0xEB, 0x39 };
                VerifyAndPatch(aiBase + 0x435D2A, expCampCard, patCampCard, 2, "AICLASS Campaign mission select card unlocked");

                const uint8_t expCampIsUnl[2] = { 0x76, 0x05 };
                const uint8_t nop2Camp[2]     = { 0x90, 0x90 };
                VerifyAndPatch(aiBase + 0x0100B0, expCampIsUnl, nop2Camp, 2, "AICLASS Campaign IsMissionUnlocked bypass");

                const uint8_t expCampM1[2] = { 0x75, 0x17 };
                const uint8_t patCampM1[2] = { 0xEB, 0x17 };
                VerifyAndPatch(aiBase + 0x430FFA, expCampM1, patCampM1, 2, "AICLASS Campaign mission-1 lock popup bypass");
            }

            // Campaign Gunsmith (its own class, vtable RVA 0x6C9940; the multiplayer one is 0x6C9728 and is
            // left alone). Campaign gear is unlocked by membership in lists that 0x3E9E0 rebuilds from the save
            // (defaults, finished missions, beaten challenges, owned offers) in the singleton at RVA 0x771000:
            // weapon IDs at +0x1C/+0x20, attachment types at +0x3C/+0x40, paint IDs at +0x4C/+0x50 (bytes).
            // Nothing is written to the lists.
            if (g_opts.unlockAllCampaignGear) {
                // 0x405880 IsCampaignWeaponUnlocked(eax = weapon param ID): looks the param up, then searches
                // the weapon list for its ID. Jump straight to its "found" (mov al, 1) once the param exists.
                // Selecting (vtable slot 28) and equipping (slot 23) a weapon both ask this function.
                const uint8_t expCampWeapon[6] = { 0x8B, 0x70, 0x08, 0x8B, 0x4A, 0x1C }; // mov esi, [eax+8]; mov ecx, [edx+0x1C]
                const uint8_t patCampWeapon[6] = { 0xEB, 0x1D, 0x90, 0x8B, 0x4A, 0x1C }; // jmp 0x4058C4; nop
                VerifyAndPatch(aiBase + 0x4058A5, expCampWeapon, patCampWeapon, 6, "AICLASS Campaign Gunsmith weapon unlocked check");

                // 0x404D40 (slot 22) sets an item's unlocked flags (+0x85, +0x86) to 0 and back to 1 only if it
                // is in its list: a paint (item+0 == the weapon's paint slot) by ID (+0x80) in the paint list, an
                // attachment by type (+0x28) in the attachment list. +0x84 (lock badge) = !+0x85. The Gunsmith's
                // click handler (0x4114C5) equips an item when +0x86 is set and reports it locked when +0x85 is 0.
                // Start both flags at 1 in each branch: the same bytes at 0x404D60 (paint) and 0x404D92 (attachment).
                const uint8_t expCampItem[14] = { 0xC6, 0x86, 0x85, 0x00, 0x00, 0x00, 0x00,   // mov byte [esi+0x85], 0
                                                  0xC6, 0x86, 0x86, 0x00, 0x00, 0x00, 0x00 }; // mov byte [esi+0x86], 0
                const uint8_t patCampItem[14] = { 0xC6, 0x86, 0x85, 0x00, 0x00, 0x00, 0x01,   // mov byte [esi+0x85], 1
                                                  0xC6, 0x86, 0x86, 0x00, 0x00, 0x00, 0x01 }; // mov byte [esi+0x86], 1
                VerifyAndPatch(aiBase + 0x404D92, expCampItem, patCampItem, 14, "AICLASS Campaign Gunsmith attachment lock state");
                // Its own switch: it also lifts the Ghost/Bodark filter for camo (applied only while
                // [0x770FF4] is null, which the campaign Gunsmith never is), so camo meant for the other side
                // or for multiplayer may show up too.
                if (g_opts.unlockAllCampaignCamo) {
                    VerifyAndPatch(aiBase + 0x404D60, expCampItem, patCampItem, 14, "AICLASS Campaign Gunsmith paint lock state");
                } else {
                    SPDLOG_INFO("Unlocks: skipped 'AICLASS Campaign Gunsmith paint lock state' at 0x{:08X} "
                                "(UnlockAllCampaignCamo = false)", aiBase + 0x404D60);
                }

                // 0x2E270 builds the weapon carousel from the campaign roster (RVA 0x7288D0) with its own inline
                // search of the weapon list (bl = found) and leaves out locked weapons flagged
                // HiddenWhenLockedInCampaign (+0x3D). Start bl at 1 so it agrees with the check above.
                // Its own switch: these are weapons the game never shows before they're earned.
                if (g_opts.showHiddenCampaignWeapons) {
                    const uint8_t expCampWepList[6] = { 0x32, 0xDB, 0x85, 0xC9, 0x7E, 0x24 }; // xor bl, bl; test ecx, ecx; jle
                    const uint8_t patCampWepList[6] = { 0xB3, 0x01, 0x85, 0xC9, 0x7E, 0x24 }; // mov bl, 1
                    VerifyAndPatch(aiBase + 0x02E420, expCampWepList, patCampWepList, 6, "AICLASS Campaign Gunsmith weapon list (hidden when locked)");
                } else {
                    SPDLOG_INFO("Unlocks: skipped 'AICLASS Campaign Gunsmith weapon list (hidden when locked)' at 0x{:08X} "
                                "(ShowHiddenCampaignWeapons = false)", aiBase + 0x02E420);
                }
            }

            if (g_opts.bypassUplayPassport) {
                const uint8_t expPass[3] = { 0x51, 0xA1, 0x04 };
                const uint8_t patPass[3] = { 0xB0, 0x01, 0xC3 };
                VerifyAndPatch(aiBase + 0xABE00, expPass, patPass, 3, "AICLASS UplayPassport bypass");
            }
        }

        GyroAim::OnAiClassLoaded(aiBase);

        if (IsReadableMemory(reinterpret_cast<const void*>(aiBase + 0x75CC04), sizeof(uintptr_t))) {
            uintptr_t enginePtr = *reinterpret_cast<const uintptr_t*>(aiBase + 0x75CC04);
            if (enginePtr != 0 &&
                IsReadableMemory(reinterpret_cast<const void*>(enginePtr + 0x1044), sizeof(uintptr_t)) &&
                IsReadableMemory(reinterpret_cast<const void*>(enginePtr + 0x2DA8), sizeof(uintptr_t)))
            {
                uintptr_t getCfgSlot = enginePtr + 0x1044;
                uintptr_t curGetCfg = *reinterpret_cast<const uintptr_t*>(getCfgSlot);
                uintptr_t myGetCfg = reinterpret_cast<uintptr_t>(&HookGetConfigString);
                bool changed = false;
                if (curGetCfg != 0 && curGetCfg != myGetCfg) {
                    g_origGetConfigString.store(curGetCfg, std::memory_order_release);
                    WriteProtected(getCfgSlot, &myGetCfg, sizeof(myGetCfg));
                    changed = true;
                }

                uintptr_t hasDlcSlot = enginePtr + 0x2DA8;
                uintptr_t curHasDlc = *reinterpret_cast<const uintptr_t*>(hasDlcSlot);
                uintptr_t myHasDlc = reinterpret_cast<uintptr_t>(&HookHasDlc);
                if (curHasDlc != 0 && curHasDlc != myHasDlc) {
                    g_origHasDlc.store(curHasDlc, std::memory_order_release);
                    WriteProtected(hasDlcSlot, &myHasDlc, sizeof(myHasDlc));
                    changed = true;
                }

                if (changed || g_lastEnginePtr != enginePtr) {
                    g_lastEnginePtr = enginePtr;
                    if (changed) {
                        SPDLOG_INFO("Unlocks: hooked pEngine=0x{:08X} callbacks (GetConfigString=0x{:08X}, HasDlc=0x{:08X})",
                                    enginePtr, curGetCfg, curHasDlc);
                    }
                }
            }
        }
    }

    void CheckAndPatchAiClass()
    {
        // A reference for the whole pass: the game unloads and reloads AICLASS often, and an
        // unload between PatchAiClass's checks and the reads and writes they guard would fault
        // (or spin forever, on a page SafetyHook once trapped). Taken outside g_aiMutex: Wine
        // takes the loader lock here, and a LoadLibrary made inside a DllMain holds that lock
        // while its hook below waits for g_aiMutex.
        HMODULE aiMod = nullptr;
        if (!GetModuleHandleExW(0, L"AICLASS_PC_F.dll", &aiMod)) {
            std::lock_guard<std::mutex> lk(g_aiMutex);
            g_lastAiBase = 0;
            g_lastEnginePtr = 0;
            return;
        }
        PatchAiClass(reinterpret_cast<uintptr_t>(aiMod));
        FreeLibrary(aiMod);
    }

    HMODULE WINAPI HookLoadLibraryA(LPCSTR lpLibFileName)
    {
        HMODULE h = g_hookLoadLibraryA.unsafe_stdcall<HMODULE>(lpLibFileName);
        if (h) CheckAndPatchAiClass();
        return h;
    }

    HMODULE WINAPI HookLoadLibraryW(LPCWSTR lpLibFileName)
    {
        HMODULE h = g_hookLoadLibraryW.unsafe_stdcall<HMODULE>(lpLibFileName);
        if (h) CheckAndPatchAiClass();
        return h;
    }

    HMODULE WINAPI HookLoadLibraryExA(LPCSTR lpLibFileName, HANDLE hFile, DWORD dwFlags)
    {
        HMODULE h = g_hookLoadLibraryExA.unsafe_stdcall<HMODULE>(lpLibFileName, hFile, dwFlags);
        if (h) CheckAndPatchAiClass();
        return h;
    }

    HMODULE WINAPI HookLoadLibraryExW(LPCWSTR lpLibFileName, HANDLE hFile, DWORD dwFlags)
    {
        HMODULE h = g_hookLoadLibraryExW.unsafe_stdcall<HMODULE>(lpLibFileName, hFile, dwFlags);
        if (h) CheckAndPatchAiClass();
        return h;
    }
} // namespace

void Init(const Options& opts, bool isDx11, HMODULE exeModule, const std::filesystem::path& exeDir)
{
    g_opts = opts;
    g_isDx11 = isDx11;
    g_exeBase = reinterpret_cast<uintptr_t>(exeModule);

    std::error_code ec;
    for (int i = 1; i <= 3; ++i) {
        auto big = exeDir / "DLC" / ("dlc" + std::to_string(i)) / ("dlc" + std::to_string(i) + ".big");
        auto sz = std::filesystem::file_size(big, ec);
        g_dlcPresent[i] = (!ec && sz > (1ull << 20));
    }

    SPDLOG_INFO("Unlocks: dlc=[{},{},{}] unlockDlc={} unlockContent={} unlockCampaign={} unlockCampaignGear={} "
                "showHiddenCampaignWeapons={} unlockCampaignCamo={} bypassPassport={}",
                g_dlcPresent[1], g_dlcPresent[2], g_dlcPresent[3],
                g_opts.unlockAllDlc, g_opts.unlockAllContent, g_opts.unlockAllCampaignMissions,
                g_opts.unlockAllCampaignGear, g_opts.showHiddenCampaignWeapons, g_opts.unlockAllCampaignCamo,
                g_opts.bypassUplayPassport);

    PatchUplayExeCompat();
    PatchExeHasDlc();

    if (g_opts.unlockAllDlc || g_opts.unlockAllContent || g_opts.unlockAllCampaignMissions ||
        g_opts.unlockAllCampaignGear || g_opts.bypassUplayPassport) {
        if (HMODULE k32 = GetModuleHandleA("kernel32.dll")) {
            // Each hook goes live only once it's stored: the detours call the original through
            // these globals, and another thread's LoadLibrary may come in between.
            auto hook = [k32](SafetyHookInline& slot, const char* name, auto detour) {
                if (auto p = GetProcAddress(k32, name)) {
                    slot = safetyhook::create_inline(p, detour, safetyhook::InlineHook::StartDisabled);
                    if (slot && !slot.enable())
                        slot = {};
                }
            };
            hook(g_hookLoadLibraryA, "LoadLibraryA", &HookLoadLibraryA);
            hook(g_hookLoadLibraryW, "LoadLibraryW", &HookLoadLibraryW);
            hook(g_hookLoadLibraryExA, "LoadLibraryExA", &HookLoadLibraryExA);
            hook(g_hookLoadLibraryExW, "LoadLibraryExW", &HookLoadLibraryExW);
        }

        std::thread([]() {
            uint32_t authorizedMask = 0;
            uint64_t ticks = 0;
            for (;;) {
                AuthorizeMountedDlcs(authorizedMask);
                CheckAndPatchAiClass();
                ++ticks;
                std::this_thread::sleep_for(std::chrono::milliseconds(ticks < 250 ? 120 : 400));
            }
        }).detach();
    }
}

} // namespace Unlocks
