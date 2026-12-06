#include "stdafx.h"
#include "system_fixes.hpp"

#include <spdlog/spdlog.h>
#include <safetyhook.hpp>

#include <algorithm>
#include <atomic>
#include <cctype>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <string>

namespace SystemFixes
{
namespace
{
    int ReadMaxCpuCoresEarly(const std::filesystem::path& iniPath)
    {
        std::ifstream f(iniPath);
        if (!f.is_open())
            return -1;

        std::string line;
        bool inSystem = false;
        while (std::getline(f, line)) {
            auto l = line;
            l.erase(l.begin(), std::find_if(l.begin(), l.end(), [](unsigned char c) { return !std::isspace(c); }));
            if (l.empty() || l[0] == ';' || l[0] == '#')
                continue;
            if (l.front() == '[' && l.back() == ']') {
                std::string sec = l.substr(1, l.size() - 2);
                std::transform(sec.begin(), sec.end(), sec.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
                inSystem = (sec == "system");
                continue;
            }
            if (!inSystem)
                continue;
            auto semi = l.find(';');
            if (semi != std::string::npos)
                l.resize(semi);
            auto eq = l.find('=');
            if (eq == std::string::npos)
                continue;
            std::string k = l.substr(0, eq);
            std::string v = l.substr(eq + 1);
            auto trim = [](std::string& s) {
                s.erase(s.begin(), std::find_if(s.begin(), s.end(), [](unsigned char c) { return !std::isspace(c); }));
                s.erase(std::find_if(s.rbegin(), s.rend(), [](unsigned char c) { return !std::isspace(c); }).base(), s.end());
            };
            trim(k);
            trim(v);
            std::transform(k.begin(), k.end(), k.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
            if (k == "maxcpucores" || k == "max_cpu_cores") {
                try {
                    return std::stoi(v);
                } catch (...) {
                    return -1;
                }
            }
        }
        return -1;
    }

    using D3D11CreateDeviceAndSwapChainFn = HRESULT(WINAPI*)(
        void* pAdapter,
        int DriverType,
        HMODULE Software,
        UINT Flags,
        const int* pFeatureLevels,
        UINT FeatureLevels,
        UINT SDKVersion,
        const void* pSwapChainDesc,
        void** ppSwapChain,
        void** ppDevice,
        int* pFeatureLevel,
        void** ppImmediateContext
    );

    D3D11CreateDeviceAndSwapChainFn g_pfnD3D11CreateDeviceAndSwapChain = nullptr;
    SafetyHookInline g_hookD3D11CreateDevice{};

    std::string FormatBytes6(const void* addr)
    {
        if (!addr)
            return "<null>";
        MEMORY_BASIC_INFORMATION mbi{};
        if (VirtualQuery(addr, &mbi, sizeof(mbi)) != sizeof(mbi) || mbi.State != MEM_COMMIT)
            return "<unreadable>";
        DWORD prot = mbi.Protect & 0xFF;
        if (prot == PAGE_NOACCESS || prot == PAGE_EXECUTE)
            return "<noaccess>";
        const auto* b = reinterpret_cast<const uint8_t*>(addr);
        char buf[32] = {};
        std::snprintf(buf, sizeof(buf), "%02X %02X %02X %02X %02X %02X",
                      b[0], b[1], b[2], b[3], b[4], b[5]);
        return std::string(buf);
    }

    const void* GetVtableSlot(void* comObj, size_t slot)
    {
        if (!comObj)
            return nullptr;
        void** vtable = *reinterpret_cast<void***>(comObj);
        if (!vtable)
            return nullptr;
        return vtable[slot];
    }

    HRESULT WINAPI HookD3D11CreateDevice(
        void* pAdapter,
        int DriverType,
        HMODULE Software,
        UINT Flags,
        const int* pFeatureLevels,
        UINT FeatureLevels,
        UINT SDKVersion,
        void** ppDevice,
        int* pFeatureLevel,
        void** ppImmediateContext)
    {
        thread_local bool inForward = false;
        if (inForward || !g_pfnD3D11CreateDeviceAndSwapChain) {
            return g_hookD3D11CreateDevice.unsafe_stdcall<HRESULT>(
                pAdapter, DriverType, Software, Flags, pFeatureLevels, FeatureLevels,
                SDKVersion, ppDevice, pFeatureLevel, ppImmediateContext);
        }

        inForward = true;
        HRESULT hr = g_pfnD3D11CreateDeviceAndSwapChain(
            pAdapter, DriverType, Software, Flags, pFeatureLevels, FeatureLevels,
            SDKVersion, nullptr, nullptr, ppDevice, pFeatureLevel, ppImmediateContext);
        inForward = false;

        if (FAILED(hr)) {
            SPDLOG_WARN("Localization: D3D11CreateDeviceAndSwapChain forward failed (hr=0x{:08X}), falling back to original D3D11CreateDevice",
                        static_cast<uint32_t>(hr));
            return g_hookD3D11CreateDevice.unsafe_stdcall<HRESULT>(
                pAdapter, DriverType, Software, Flags, pFeatureLevels, FeatureLevels,
                SDKVersion, ppDevice, pFeatureLevel, ppImmediateContext);
        }

        static std::atomic<bool> loggedOnce{false};
        if (!loggedOnce.exchange(true, std::memory_order_acq_rel)) {
            void* dev = ppDevice ? *ppDevice : nullptr;
            void* ctx = ppImmediateContext ? *ppImmediateContext : nullptr;
            SPDLOG_INFO("Localization: HookD3D11CreateDevice -> D3D11CreateDeviceAndSwapChain succeeded (hr=0x{:08X}, dev={}, ctx={})",
                        static_cast<uint32_t>(hr), dev, ctx);
            if (dev) {
                SPDLOG_INFO("Localization: ID3D11Device::CreateTexture2D        [5]  bytes=[{}]", FormatBytes6(GetVtableSlot(dev, 5)));
                SPDLOG_INFO("Localization: ID3D11Device::CreateShaderResourceView [7] bytes=[{}]", FormatBytes6(GetVtableSlot(dev, 7)));
            }
            if (ctx) {
                SPDLOG_INFO("Localization: ID3D11DeviceContext::PSSetShaderResources  [8]  bytes=[{}]", FormatBytes6(GetVtableSlot(ctx, 8)));
                SPDLOG_INFO("Localization: ID3D11DeviceContext::Map                   [14] bytes=[{}]", FormatBytes6(GetVtableSlot(ctx, 14)));
                SPDLOG_INFO("Localization: ID3D11DeviceContext::Unmap                 [15] bytes=[{}]", FormatBytes6(GetVtableSlot(ctx, 15)));
                SPDLOG_INFO("Localization: ID3D11DeviceContext::CopySubresourceRegion [46] bytes=[{}]", FormatBytes6(GetVtableSlot(ctx, 46)));
                SPDLOG_INFO("Localization: ID3D11DeviceContext::CopyResource          [47] bytes=[{}]", FormatBytes6(GetVtableSlot(ctx, 47)));
                SPDLOG_INFO("Localization: ID3D11DeviceContext::UpdateSubresource     [48] bytes=[{}]", FormatBytes6(GetVtableSlot(ctx, 48)));
            }
        }
        return hr;
    }
} // namespace

void ApplyEarlyCpuAffinityFromIni(HMODULE thisModule)
{
    WCHAR modPath[MAX_PATH] = {};
    WCHAR exePath[MAX_PATH] = {};
    GetModuleFileNameW(thisModule, modPath, MAX_PATH);
    GetModuleFileNameW(nullptr, exePath, MAX_PATH);

    std::filesystem::path fixDir = std::filesystem::path(modPath).parent_path();
    std::filesystem::path exeDir = std::filesystem::path(exePath).parent_path();

    int maxCores = ReadMaxCpuCoresEarly(fixDir / "FutureSoldierFix.ini");
    if (maxCores < 0)
        maxCores = ReadMaxCpuCoresEarly(exeDir / "FutureSoldierFix.ini");
    if (maxCores < 0)
        maxCores = 4; // Default: 4 physical cores to prevent Yeti Engine livelock

    if (maxCores == 0 || maxCores >= 32)
        return;

    DWORD_PTR procMask = 0, sysMask = 0;
    if (!GetProcessAffinityMask(GetCurrentProcess(), &procMask, &sysMask))
        return;

    // Cores from those the process may already use: a user or launcher's own restriction stays.
    const DWORD_PTR avail = procMask & sysMask;
    DWORD_PTR chosen = 0;
    int count = 0;
    for (int bit = 0; bit < static_cast<int>(sizeof(DWORD_PTR) * 8) && count < maxCores; bit += 2) {
        DWORD_PTR m = static_cast<DWORD_PTR>(1) << bit;
        if (avail & m) {
            chosen |= m;
            ++count;
        }
    }
    if (count < maxCores) {
        for (int bit = 0; bit < static_cast<int>(sizeof(DWORD_PTR) * 8) && count < maxCores; ++bit) {
            DWORD_PTR m = static_cast<DWORD_PTR>(1) << bit;
            if ((avail & m) && !(chosen & m)) {
                chosen |= m;
                ++count;
            }
        }
    }
    if (chosen != 0 && chosen != procMask) {
        SetProcessAffinityMask(GetCurrentProcess(), chosen);
    }
}

void InitInterwiseLocalization(bool enable, bool isDx11, const std::filesystem::path& exeDir)
{
    if (!enable) {
        SPDLOG_INFO("Localization: EnableInterwise = false");
        return;
    }

    std::filesystem::path lgDllPath = exeDir / "LG_Dat" / "LG_Dat.dll";
    std::error_code ec;
    if (!std::filesystem::is_regular_file(lgDllPath, ec)) {
        SPDLOG_WARN("Localization: Interwise LG_Dat.dll not found at '{}'", lgDllPath.string());
        return;
    }

    FARPROC pCreateDev = nullptr;
    FARPROC pCreateDevSwap = nullptr;
    if (isDx11) {
        HMODULE hD3D11 = LoadLibraryW(L"d3d11.dll");
        if (hD3D11) {
            pCreateDev = GetProcAddress(hD3D11, "D3D11CreateDevice");
            pCreateDevSwap = GetProcAddress(hD3D11, "D3D11CreateDeviceAndSwapChain");
            SPDLOG_INFO("Localization: Pre-LG_Dat d3d11!D3D11CreateDeviceAndSwapChain ({}) bytes=[{}]",
                        reinterpret_cast<const void*>(pCreateDevSwap),
                        FormatBytes6(reinterpret_cast<const void*>(pCreateDevSwap)));
        } else {
            SPDLOG_WARN("Localization: LoadLibraryW(d3d11.dll) failed (err={})", GetLastError());
        }
    }

    HMODULE hLg = LoadLibraryW(lgDllPath.c_str());
    if (!hLg) {
        SPDLOG_ERROR("Localization: LoadLibraryW failed for '{}' (err={})", lgDllPath.string(), GetLastError());
        return;
    }
    SPDLOG_INFO("Localization: Interwise LG_Dat.dll loaded at handle=0x{:X}", reinterpret_cast<uintptr_t>(hLg));

    if (isDx11 && pCreateDev && pCreateDevSwap) {
        SPDLOG_INFO("Localization: Post-LG_Dat d3d11!D3D11CreateDeviceAndSwapChain ({}) bytes=[{}]",
                    reinterpret_cast<const void*>(pCreateDevSwap),
                    FormatBytes6(reinterpret_cast<const void*>(pCreateDevSwap)));

        g_pfnD3D11CreateDeviceAndSwapChain = reinterpret_cast<D3D11CreateDeviceAndSwapChainFn>(pCreateDevSwap);
        // Live only once stored: the detour calls the original through this global.
        g_hookD3D11CreateDevice = safetyhook::create_inline(
            reinterpret_cast<void*>(pCreateDev),
            &HookD3D11CreateDevice,
            safetyhook::InlineHook::StartDisabled);
        if (g_hookD3D11CreateDevice && !g_hookD3D11CreateDevice.enable()) {
            g_hookD3D11CreateDevice = {};
        }
        if (g_hookD3D11CreateDevice) {
            SPDLOG_INFO("Localization: Win10/11 DX11 bridge active (D3D11CreateDevice -> D3D11CreateDeviceAndSwapChain)");
        } else {
            SPDLOG_ERROR("Localization: Failed to inline-hook d3d11!D3D11CreateDevice at {}",
                         reinterpret_cast<const void*>(pCreateDev));
        }
    }
}

} // namespace SystemFixes
