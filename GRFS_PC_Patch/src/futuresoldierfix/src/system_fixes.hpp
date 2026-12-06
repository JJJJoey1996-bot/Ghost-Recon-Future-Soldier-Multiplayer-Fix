#pragma once

#include <filesystem>
#include <windows.h>

namespace SystemFixes
{
    // Read [System] MaxCpuCores directly from INI and pin process to N physical cores
    // early in DllMain to prevent Yeti Engine >4-core job livelock.
    void ApplyEarlyCpuAffinityFromIni(HMODULE thisModule);

    // Initialize Interwise Official Simplified/Traditional Chinese localization
    // (loads LG_Dat\LG_Dat.dll and bridges Win10/11 DX11 D3D11CreateDevice -> D3D11CreateDeviceAndSwapChain).
    void InitInterwiseLocalization(bool enable, bool isDx11, const std::filesystem::path& exeDir);
}
