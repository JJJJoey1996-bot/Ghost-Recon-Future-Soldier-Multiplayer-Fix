#pragma once

#include <filesystem>
#include <windows.h>

namespace Unlocks
{
    struct Options
    {
        bool unlockAllDlc = true;
        bool unlockAllContent = true;
        bool unlockAllCampaignMissions = true;
        bool unlockAllCampaignGear = true;
        bool showHiddenCampaignWeapons = true; // only with unlockAllCampaignGear
        bool unlockAllCampaignCamo = true;     // only with unlockAllCampaignGear
        bool bypassUplayPassport = true;
    };

    // Initializes EXE HasDlc patch, LoadLibrary hooks for AICLASS_PC_F.dll,
    // and starts a lightweight background watchdog to authorize mounted DLCs and
    // re-apply AICLASS unlocks/callbacks whenever AICLASS_PC_F.dll reloads.
    void Init(const Options& opts, bool isDx11, HMODULE exeModule, const std::filesystem::path& exeDir);
}
