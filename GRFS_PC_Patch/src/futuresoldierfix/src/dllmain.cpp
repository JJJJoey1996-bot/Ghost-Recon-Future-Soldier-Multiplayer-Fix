#include "stdafx.h"
#include "version.h"
#include "helper.hpp"
#include "system_fixes.hpp"
#include "unlocks.hpp"
#include "gyro_aim.hpp"
#include "cutscene_skip.hpp"

#ifdef _DEBUG
    #define SPDLOG_ACTIVE_LEVEL SPDLOG_LEVEL_DEBUG
#else
    #define SPDLOG_ACTIVE_LEVEL SPDLOG_LEVEL_INFO
#endif

#include <spdlog/spdlog.h>
#include <spdlog/sinks/rotating_file_sink.h>
#include <inipp/inipp.h>
#include <safetyhook.hpp>

#include <cctype>
#include <cstring>

HMODULE exeModule = GetModuleHandle(NULL);
HMODULE thisModule;
HMODULE yetiModule = nullptr;

// Ini
inipp::Ini<char> ini;
// From the FIX_NAME literal, not sFixName: that's an inline variable, whose initialisation is only
// partially ordered; in a clang-cl build it ran after these two, which became ".ini" and ".log".
std::string sConfigFile = FIX_NAME ".ini";
std::filesystem::path FixPath;

// Logger
std::shared_ptr<spdlog::logger> logger;
std::string sLogFile = FIX_NAME ".log";
std::filesystem::path ExePath;
std::string sExeName;

// Aspect ratio / FOV / HUD
std::pair<int, int> DesktopDimensions = { 0, 0 };
constexpr float fPi = std::numbers::pi_v<float>;
constexpr float fNativeAspect = 16.0f / 9.0f;
float fAspectRatio = 16.0f / 9.0f;
float fAspectMultiplier = 1.0f;
float fHUDWidth = 1920.0f;
float fHUDWidthOffset = 0.0f;
float fHUDHeight = 1080.0f;
float fHUDHeightOffset = 0.0f;

// Ini settings
bool bBorderless = false;
bool bPauseOnFocusLoss = false;
bool bUncapFPS = false;
bool bFixResolution = false;
bool bFixHUD = false;
bool bDisableADSVignette = false;
bool bEnableInterwise = true;
bool bCutsceneSkip = true;
bool bCutsceneSkipHostSync = true;
bool bCutsceneSkipClientCanSkip = false;
bool bDisablePunkBuster = true;
bool bFastOnline = true;
int iSignInSilenceMs = 10000;
int iSignInKeepAliveMs = 2000;
int iMaxResends = 10;
int iLoginTimeoutMs = 10000;
int iConfigTimeoutMs = 6000;
int iQosTimeoutMs = 3000;
int iCallTimeoutMs = 15000;
SafetyHookInline g_rmcCallHook{};
void* (__cdecl* g_makeDeadline)(void* out, int ms) = nullptr;
// 13th pass, each switched on its own (not by FastTimeouts)
bool bHighResolutionTimer = true;
int iResendCapMs = 1000;
SafetyHookMid g_resendPacingHook{};
int iLoopbackConnectMs = 5000;
bool bFastTracking = true;
SafetyHookMid g_loopbackConnectHook{};
std::uint32_t g_loopbackConnectMs = 0;
// 15th pass
int iMatchIdleTimeoutMs = 25000;
SafetyHookMid g_matchIdleHook{};
std::uint32_t g_matchIdleSec = 0;
std::int32_t g_resendCapMs = 0; // 0 until the pacing hook is in
Unlocks::Options UnlockOpts{};
GyroAim::Config GyroOpts{};

// Variables
int iCurrentResX = 0;
int iCurrentResY = 0;
bool bIsDX11 = false;

template<typename T>
T GetConfigAndLog(inipp::Ini<char>& ini, const std::string& section, const std::string& key, T defaultValue)
{
    T value = defaultValue;
    inipp::get_value(ini.sections[section], key, value);
    SPDLOG_INFO("Config Parse: [{}]: {} = {}", section, key, value);
    return value;
}

// Booleans as the F5 overlay reads them (parse_ini_bool in ui.rs): true/false, 1/0, yes/no,
// on/off in any case, an inline "; comment" ignored. inipp alone takes only "true"/"false".
template<>
bool GetConfigAndLog<bool>(inipp::Ini<char>& ini, const std::string& section, const std::string& key, bool defaultValue)
{
    bool value = defaultValue;
    std::string raw;
    if (inipp::get_value(ini.sections[section], key, raw)) {
        raw = raw.substr(0, raw.find(';'));
        const auto first = raw.find_first_not_of(" \t");
        raw = (first == std::string::npos) ? std::string() : raw.substr(first, raw.find_last_not_of(" \t") - first + 1);
        for (char& c : raw) {
            c = static_cast<char>(std::tolower(static_cast<unsigned char>(c)));
        }
        if (raw == "true" || raw == "1" || raw == "yes" || raw == "on") {
            value = true;
        } else if (raw == "false" || raw == "0" || raw == "no" || raw == "off") {
            value = false;
        }
    }
    SPDLOG_INFO("Config Parse: [{}]: {} = {}", section, key, value);
    return value;
}

void CalculateAspectRatio(bool bLog)
{
    if (iCurrentResX <= 0 || iCurrentResY <= 0)
        return;

    fAspectRatio = static_cast<float>(iCurrentResX) / iCurrentResY;
    fAspectMultiplier = fAspectRatio / fNativeAspect;

    fHUDWidth = static_cast<float>(iCurrentResY) * fNativeAspect;
    fHUDHeight = static_cast<float>(iCurrentResY);
    fHUDWidthOffset = (static_cast<float>(iCurrentResX) - fHUDWidth) / 2.0f;
    fHUDHeightOffset = 0.0f;

    if (fAspectRatio < fNativeAspect) {
        fHUDWidth = static_cast<float>(iCurrentResX);
        fHUDHeight = static_cast<float>(iCurrentResX) / fNativeAspect;
        fHUDWidthOffset = 0.0f;
        fHUDHeightOffset = (static_cast<float>(iCurrentResY) - fHUDHeight) / 2.0f;
    }

    if (bLog) {
        SPDLOG_INFO("----------");
        SPDLOG_INFO("Current Resolution: Resolution: {:d}x{:d}", iCurrentResX, iCurrentResY);
        SPDLOG_INFO("Current Resolution: fAspectRatio: {}", fAspectRatio);
        SPDLOG_INFO("Current Resolution: fAspectMultiplier: {}", fAspectMultiplier);
        SPDLOG_INFO("Current Resolution: fHUDWidth: {}", fHUDWidth);
        SPDLOG_INFO("Current Resolution: fHUDHeight: {}", fHUDHeight);
        SPDLOG_INFO("Current Resolution: fHUDWidthOffset: {}", fHUDWidthOffset);
        SPDLOG_INFO("Current Resolution: fHUDHeightOffset: {}", fHUDHeightOffset);
        SPDLOG_INFO("----------");
    }
}

void Logging()
{
    // Get path to DLL
    WCHAR dllPath[_MAX_PATH] = {0};
    GetModuleFileNameW(thisModule, dllPath, MAX_PATH);
    FixPath = dllPath;
    FixPath = FixPath.remove_filename();

    // Get game name and exe path
    WCHAR gameExePath[_MAX_PATH] = {0};
    GetModuleFileNameW(exeModule, gameExePath, MAX_PATH);
    ExePath = gameExePath;
    sExeName = ExePath.filename().string();
    ExePath = ExePath.remove_filename();

    // Check if we're running the DX11 version
    bIsDX11 = sExeName.contains("DX11");

    // spdlog initialisation
    try
    {
        std::ofstream file(ExePath / sLogFile, std::ios::trunc);
        if (file.is_open()) file.close();

        logger = std::make_shared<spdlog::logger>(sFixName, std::make_shared<spdlog::sinks::rotating_file_sink_mt>((ExePath / sLogFile).string(), 10 * 1024 * 1024, 1));
        spdlog::set_default_logger(logger);
        spdlog::set_pattern("[%Y-%m-%d %H:%M:%S] [%l] %v");
        spdlog::flush_on(spdlog::level::debug);
        spdlog::set_level(spdlog::level::debug); 
        
        SPDLOG_INFO("----------");
        SPDLOG_INFO("{:s} v{:s}", sFixName, sFixVersion);
        SPDLOG_INFO("----------");
        SPDLOG_INFO("Log File: {}", (FixPath / sLogFile).string());
        SPDLOG_INFO("----------");
        SPDLOG_INFO("Module Name: {:s}", sExeName);
        SPDLOG_INFO("Module Path: {}", ExePath.string());
        SPDLOG_INFO("Module Address: 0x{:x}", reinterpret_cast<uintptr_t>(exeModule));
        SPDLOG_INFO("Module Timestamp: {:d}", Memory::GetModuleTimestamp(exeModule));
        SPDLOG_INFO("----------");
    }
    catch (const spdlog::spdlog_ex &ex) {
        Util::ConsoleExit(std::string("Log initialisation failed: ") + ex.what(), thisModule);
    }
}

void Configuration()
{
    // Inipp initialisation
    std::ifstream iniFile(FixPath / sConfigFile);
    if (!iniFile) {
        spdlog::shutdown(); // Flush log
        Util::ConsoleExit("Could not locate config file.\nMake sure " + sConfigFile + " is located in " + FixPath.string() + sConfigFile, thisModule);
    }
    
    SPDLOG_INFO("Config File: {}", (FixPath / sConfigFile).string());
    ini.parse(iniFile);
    ini.strip_trailing_comments();
    
    // Read ini
    bBorderless = GetConfigAndLog(ini, "Borderless", "Enabled", false);
    bPauseOnFocusLoss = GetConfigAndLog(ini, "Borderless", "PauseOnFocusLoss", false);
    bUncapFPS =  GetConfigAndLog(ini, "Uncap Framerate", "Enabled", false);
    bDisableADSVignette = GetConfigAndLog(ini, "Remove ADS Vignette", "Enabled", false);

    bFixResolution = GetConfigAndLog(ini, "Fix Resolution", "Enabled", false);
    bFixHUD = GetConfigAndLog(ini, "Fix HUD", "Enabled", false);
    bCutsceneSkip = GetConfigAndLog(ini, "Cutscene Skip", "Enabled", true);
    bCutsceneSkipHostSync = GetConfigAndLog(ini, "Cutscene Skip", "HostSync", true);
    bCutsceneSkipClientCanSkip = GetConfigAndLog(ini, "Cutscene Skip", "ClientCanSkipInCoop", false);
    bDisablePunkBuster = GetConfigAndLog(ini, "PunkBuster", "Disable", true);
    bFastOnline = GetConfigAndLog(ini, "Online", "FastTimeouts", true);
    iSignInSilenceMs = GetConfigAndLog(ini, "Online", "SignInSilenceMs", 10000);
    iSignInKeepAliveMs = GetConfigAndLog(ini, "Online", "SignInKeepAliveMs", 2000);
    // 0 (the default) = fitted to the sign-in silence time-out when ResendCapMs paces resends,
    // else 10 (the 12th pass's value).
    iMaxResends = GetConfigAndLog(ini, "Online", "MaxResends", 0);
    iLoginTimeoutMs = GetConfigAndLog(ini, "Online", "LoginTimeoutMs", 10000);
    iConfigTimeoutMs = GetConfigAndLog(ini, "Online", "ConfigTimeoutMs", 6000);
    iQosTimeoutMs = GetConfigAndLog(ini, "Online", "QosTimeoutMs", 3000);
    iCallTimeoutMs = GetConfigAndLog(ini, "Online", "CallTimeoutMs", 15000);
    bHighResolutionTimer = GetConfigAndLog(ini, "Online", "HighResolutionTimer", true);
    iResendCapMs = GetConfigAndLog(ini, "Online", "ResendCapMs", 1000);
    iLoopbackConnectMs = GetConfigAndLog(ini, "Online", "LoopbackConnectMs", 5000);
    bFastTracking = GetConfigAndLog(ini, "Online", "FastTracking", true);
    iMatchIdleTimeoutMs = GetConfigAndLog(ini, "Online", "MatchIdleTimeoutMs", 25000);

    bEnableInterwise = GetConfigAndLog(ini, "Localization", "EnableInterwise", true);
    if (!ini.sections["Localization"].contains("EnableInterwise") && ini.sections["Localization"].contains("EnableZhCn")) {
        bEnableInterwise = GetConfigAndLog(ini, "Localization", "EnableZhCn", true);
    }
    UnlockOpts.unlockAllDlc = GetConfigAndLog(ini, "Unlocks", "UnlockAllDlc", true);
    UnlockOpts.unlockAllContent = GetConfigAndLog(ini, "Unlocks", "UnlockAllContent", true);
    UnlockOpts.unlockAllCampaignMissions = GetConfigAndLog(ini, "Unlocks", "UnlockAllCampaignMissions", true);
    UnlockOpts.unlockAllCampaignGear = GetConfigAndLog(ini, "Unlocks", "UnlockAllCampaignGear", true);
    UnlockOpts.showHiddenCampaignWeapons = GetConfigAndLog(ini, "Unlocks", "ShowHiddenCampaignWeapons", true);
    UnlockOpts.unlockAllCampaignCamo = GetConfigAndLog(ini, "Unlocks", "UnlockAllCampaignCamo", true);
    UnlockOpts.bypassUplayPassport = GetConfigAndLog(ini, "Unlocks", "BypassUplayPassport", true);

    GyroOpts.enabled = GetConfigAndLog(ini, "Gyro", "Enabled", true);
    GyroOpts.activationMode = GetConfigAndLog(ini, "Gyro", "ActivationMode", 6);
    GyroOpts.adsAlwaysActive = GetConfigAndLog(ini, "Gyro", "AdsAlwaysActive", true);
    GyroOpts.gyroSpace = GetConfigAndLog(ini, "Gyro", "GyroSpace", 0);
    GyroOpts.hipfireSens = GetConfigAndLog(ini, "Gyro", "HipfireSensitivity", 2.20f);
    GyroOpts.adsScale = GetConfigAndLog(ini, "Gyro", "AdsScale", 0.65f);
    GyroOpts.scopeScale = GetConfigAndLog(ini, "Gyro", "ScopeScale", 0.40f);
    GyroOpts.vertRatio = GetConfigAndLog(ini, "Gyro", "VerticalRatio", 0.75f);
    GyroOpts.invertX = GetConfigAndLog(ini, "Gyro", "InvertX", false);
    GyroOpts.invertY = GetConfigAndLog(ini, "Gyro", "InvertY", false);
    GyroOpts.tighteningDegS = GetConfigAndLog(ini, "Gyro", "TighteningDegPerSec", 0.50f);
    GyroOpts.smoothingMs = GetConfigAndLog(ini, "Gyro", "SmoothingMs", 4.0f);
    GyroOpts.autoCalibrate = GetConfigAndLog(ini, "Gyro", "AutoCalibrate", true);
    GyroOpts.autoCalThreshold = GetConfigAndLog(ini, "Gyro", "AutoCalThreshold", 1.20f);
    GyroOpts.blockStickDuringGyro = GetConfigAndLog(ini, "Gyro", "BlockStickDuringGyro", false);
    GyroOpts.tritonXInputBridge = GetConfigAndLog(ini, "Gyro", "TritonXInputBridge", true);
    GyroOpts.tritonDisableLizard = GetConfigAndLog(ini, "Gyro", "TritonDisableLizard", true);
    GyroOpts.replaceRightStick = GetConfigAndLog(ini, "Gyro", "ReplaceRightStick", true);
    GyroOpts.stickCurve = GetConfigAndLog(ini, "Gyro", "StickCurve", 0);
    GyroOpts.stickSensX = GetConfigAndLog(ini, "Gyro", "StickSensitivityX", 220.0f);
    GyroOpts.stickSensY = GetConfigAndLog(ini, "Gyro", "StickSensitivityY", 150.0f);
    GyroOpts.stickDeadzone = GetConfigAndLog(ini, "Gyro", "StickDeadzone", 0.10f);
    GyroOpts.stickAdsScale = GetConfigAndLog(ini, "Gyro", "StickAdsScale", 0.55f);
    GyroOpts.stickAccel = GetConfigAndLog(ini, "Gyro", "StickAcceleration", 0.0f);
    GyroOpts.stickInvertY = GetConfigAndLog(ini, "Gyro", "StickInvertY", false);

    SPDLOG_INFO("----------");
}

void Resolution() 
{
    if (bFixResolution)
    {
        // Ultrawide Resolution
        std::uint8_t* UltrawideResolutionScanResult = Memory::PatternScan(exeModule, "3B ?? 73 ?? C1 ?? 04 89 ?? ?? ?? ?? ?? 89 ?? ?? ?? ?? ??");
        if (UltrawideResolutionScanResult) {
            SPDLOG_INFO("Resolution: Ultrawide: Address is {:s}+{:x}", sExeName, UltrawideResolutionScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
            Memory::PatchBytes(UltrawideResolutionScanResult + 0x2, "\xEB", 1);
        }
        else {
            SPDLOG_ERROR("Resolution: Ultrawide: Pattern scan failed.");
        }

        // Narrower Resolution
        std::uint8_t* NarrowerResolutionScanResult = Memory::PatternScan(exeModule, "7F ?? 7C ?? 3B ?? 73 ?? 89 ?? ?? ?? EB ?? 8B ?? 89 ?? ?? ?? 89 ?? ?? ?? ?? ??");
        if (NarrowerResolutionScanResult) {
            SPDLOG_INFO("Resolution: Narrower: Address is {:s}+{:x}", sExeName, NarrowerResolutionScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
            Memory::PatchBytes(NarrowerResolutionScanResult, "\xEB\x06", 2);
            Memory::PatchBytes(NarrowerResolutionScanResult + 0x30, "\x90\x90\x90\x90\x90\x90", 6);
        }
        else {
            SPDLOG_ERROR("Resolution: Narrower: Pattern scan failed.");
        }
    }

    // Current Resolution
    std::uint8_t* CurrentResolutionScanResult = Memory::PatternScan(exeModule, "83 ?? ?? 89 ?? ?? ?? ?? ?? 89 ?? ?? ?? ?? ?? 0F 14 ?? 0F 14 ?? 0F 14 ??");
    if (CurrentResolutionScanResult) {
        SPDLOG_INFO("Current Resolution: Address is {:s}+{:x}", sExeName, CurrentResolutionScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
        static SafetyHookMid CurrentResolutionMidHook{};
        CurrentResolutionMidHook = safetyhook::create_mid(CurrentResolutionScanResult + 0x3,
            [](SafetyHookContext& ctx) {
                int ResX = static_cast<int>(ctx.edi);
                int ResY = static_cast<int>(ctx.ebx);
  
                if (iCurrentResX != ResX || iCurrentResY != ResY) {
                    iCurrentResX = ResX;
                    iCurrentResY = ResY;
                    CalculateAspectRatio(true);
                }
            });
    }
    else {
        SPDLOG_ERROR("Current Resolution: Pattern scan failed.");
    }
}

void HUD()
{
    if (bFixHUD)
    {
        if (bIsDX11) {
            // Ultrawide HUD Size (DX11)
            std::uint8_t* UltrawideHUDSizeDX11ScanResult = Memory::PatternScan(exeModule, "66 0F ?? ?? ?? ?? ?? ?? 3B ?? ?? ?? C1 ?? 04 89 ?? ?? ?? ?? ??");
            if (UltrawideHUDSizeDX11ScanResult) { 
                SPDLOG_INFO("HUD: Ultrawide Size (DX11): Address is {:s}+{:x}", sExeName, UltrawideHUDSizeDX11ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                static SafetyHookMid UltrawideHUDSizeDX11MidHook{};
                UltrawideHUDSizeDX11MidHook = safetyhook::create_mid(UltrawideHUDSizeDX11ScanResult,
                    [](SafetyHookContext& ctx) {
                        float width = static_cast<float>(ctx.edi);
                        float height = static_cast<float>(ctx.ebx);
                        if (width <= 0.0f || height <= 0.0f || (width / height) <= fNativeAspect + 0.001f)
                            return;

                        float hudWidth = height * fNativeAspect;
                        float hudWidthOffset = (width - hudWidth) / 2.0f;

                        *reinterpret_cast<int*>(ctx.esi + 0xA69C) = static_cast<int>(hudWidthOffset);
                        *reinterpret_cast<int*>(ctx.esi + 0xA6A0) = 0;

                        ctx.xmm0.u32[0] = static_cast<int>(hudWidth + hudWidthOffset);
                        ctx.xmm0.u32[1] = static_cast<int>(height);
                    });
            }
            else {
                SPDLOG_ERROR("HUD: Ultrawide Size (DX11): Pattern scan failed.");
            }
        }
        else {
            // Ultrawide HUD Size (DX9)
            std::uint8_t* UltrawideHUDSizeDX9ScanResult = Memory::PatternScan(exeModule, "66 0F ?? ?? ?? 3B ?? EB ?? C1 ?? 04 89 ?? ?? ?? ?? ??");
            if (UltrawideHUDSizeDX9ScanResult) { 
                SPDLOG_INFO("HUD: Ultrawide Size (DX9): Address is {:s}+{:x}", sExeName, UltrawideHUDSizeDX9ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                static SafetyHookMid UltrawideHUDSizeDX9MidHook{};
                UltrawideHUDSizeDX9MidHook = safetyhook::create_mid(UltrawideHUDSizeDX9ScanResult,
                    [](SafetyHookContext& ctx) {
                        float width = static_cast<float>(ctx.edi);
                        float height = static_cast<float>(ctx.ebx);
                        if (width <= 0.0f || height <= 0.0f || (width / height) <= fNativeAspect + 0.001f)
                            return;

                        float hudWidth = height * fNativeAspect;
                        float hudWidthOffset = (width - hudWidth) / 2.0f;

                        *reinterpret_cast<int*>(ctx.esi + 0x10) = static_cast<int>(hudWidthOffset);
                        *reinterpret_cast<int*>(ctx.esi + 0x14) = 0;

                        ctx.xmm0.u32[0] = static_cast<int>(hudWidth + hudWidthOffset);
                        ctx.xmm0.u32[1] = static_cast<int>(height);
                    });
            }
            else {
                SPDLOG_ERROR("HUD: Ultrawide Size (DX9): Pattern scan failed.");
            }
        }
    }
}

void Misc()
{
    if (bBorderless)
    {
        // Force Windowed Mode + Native Desktop Window Size
        std::uint8_t* ForceWindowedScanResult = Memory::PatternScan(exeModule, "0F B6 ?? 0C 8B ?? ?? 8B ?? ?? 83 ?? 04 ?? FF ??");
        if (ForceWindowedScanResult) {
            SPDLOG_INFO("Borderless: Windowed Mode: Address is {:s}+{:x}", sExeName, ForceWindowedScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
            static SafetyHookMid ForceDesktopWinSizeMidHook{};
            ForceDesktopWinSizeMidHook = safetyhook::create_mid(ForceWindowedScanResult - 0x1F,
                [](SafetyHookContext& ctx) {
                    int deskW = GetSystemMetrics(SM_CXSCREEN);
                    int deskH = GetSystemMetrics(SM_CYSCREEN);
                    if (deskW > 0 && deskH > 0 && ctx.esi) {
                        *reinterpret_cast<int*>(ctx.esi + 0x4) = deskW;
                        *reinterpret_cast<int*>(ctx.esi + 0x8) = deskH;
                    }
                });
            static SafetyHookMid ForceWindowedMidHook{};
            ForceWindowedMidHook = safetyhook::create_mid(ForceWindowedScanResult + 0x4,
                [](SafetyHookContext& ctx) {
                    ctx.eax = 0;
                });
        }
        else {
            SPDLOG_ERROR("Borderless: Windowed Mode: Pattern scan failed.");
        }

        // Remove WS_EX_TOPMOST ExStyle
        std::uint8_t* TopmostStyleScanResult = Memory::PatternScan(exeModule, "68 ?? ?? ?? ?? 68 ?? ?? ?? ?? 6A 08 FF 15 ?? ?? ?? ??");
        if (TopmostStyleScanResult) {
            SPDLOG_INFO("Borderless: WS_EX_TOPMOST: Address is {:s}+{:x}", sExeName, TopmostStyleScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
            Memory::PatchBytes(TopmostStyleScanResult + 0xB, "\x00", 1); 
        }
        else {
            SPDLOG_ERROR("Borderless: WS_EX_TOPMOST: Pattern scan failed.");
        }

        // Always call ShowWindow with SW_SHOWMAXIMIZED for true borderless fullscreen
        std::uint8_t* ShowWindowScanResult = Memory::PatternScan(exeModule, "E8 ?? ?? ?? ?? 8B ?? ?? 6A 05 ?? FF 15 ?? ?? ?? ??");
        if (ShowWindowScanResult) {
            SPDLOG_INFO("Borderless: ShowWindow: Address is {:s}+{:x}", sExeName, ShowWindowScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
            Memory::PatchBytes(ShowWindowScanResult + 0x9, "\x03", 1); // SW_SHOW -> SW_SHOWMAXIMIZED
        }
        else {
            SPDLOG_ERROR("Borderless: ShowWindow: Pattern scan failed.");
        }

        // Force window style to be WS_POPUP
        std::uint8_t* WindowStyleScanResult = Memory::PatternScan(exeModule, "75 ?? C7 ?? ?? ?? 00 00 00 80 FF 15 ?? ?? ?? ??");
        if (WindowStyleScanResult) {
            SPDLOG_INFO("Borderless: Window Style: Address is {:s}+{:x}", sExeName, WindowStyleScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
            Memory::PatchBytes(WindowStyleScanResult, "\x90\x90", 2); // Force WS_POPUP style
        }
        else {
            SPDLOG_ERROR("Borderless: Window Style: Pattern scan failed.");
        }

        if (bIsDX11) {
            // Lock DX11 render / swapchain resolution to native desktop size in borderless mode
            std::uint8_t* ForceDesktopResScanResult = Memory::PatternScan(exeModule, "89 7C 24 18 89 44 24 1C 39 1D");
            if (ForceDesktopResScanResult) {
                SPDLOG_INFO("Borderless: Force Desktop Resolution (DX11): Address is {:s}+{:x}", sExeName, ForceDesktopResScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                static SafetyHookMid ForceDesktopResMidHook{};
                ForceDesktopResMidHook = safetyhook::create_mid(ForceDesktopResScanResult,
                    [](SafetyHookContext& ctx) {
                        int deskW = GetSystemMetrics(SM_CXSCREEN);
                        int deskH = GetSystemMetrics(SM_CYSCREEN);
                        if (deskW > 0 && deskH > 0) {
                            ctx.edi = static_cast<uint32_t>(deskW);
                            ctx.eax = static_cast<uint32_t>(deskH);
                        }
                    });
            }
            else {
                SPDLOG_ERROR("Borderless: Force Desktop Resolution (DX11): Pattern scan failed.");
            }
        }

        if (!bPauseOnFocusLoss)
        {
            if (bIsDX11) {
                // Disable pause on focus loss (DX11)
                std::uint8_t* PauseOnFocusLossDX11ScanResult = Memory::PatternScan(exeModule, "0F 95 ?? 83 ?? 01 0F ?? ?? A2 ?? ?? ?? ??");
                if (PauseOnFocusLossDX11ScanResult) {
                    SPDLOG_INFO("Borderless: Pause on Focus Loss (DX11): Address is {:s}+{:x}", sExeName, PauseOnFocusLossDX11ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                    static SafetyHookMid PauseOnFocusLossDX11MidHook{};
                    PauseOnFocusLossDX11MidHook = safetyhook::create_mid(PauseOnFocusLossDX11ScanResult + 0x3,
                    [](SafetyHookContext& ctx) {
                        ctx.eax = 0;
                    });
                }
                else {
                    SPDLOG_ERROR("Borderless: Pause on Focus Loss (DX11): Pattern scan failed.");
                }
            }
            else {                       
                // Disable pause on focus loss (DX9)
                std::uint8_t* PauseOnFocusLossDX9ScanResult = Memory::PatternScan(exeModule, "80 ?? 01 75 ?? E8 ?? ?? ?? ?? EB ?? E8 ?? ?? ?? ?? 8B ?? ?? ?? ?? ??");
                if (PauseOnFocusLossDX9ScanResult) {
                    SPDLOG_INFO("Borderless: Pause on Focus Loss (DX9): Address is {:s}+{:x}", sExeName, PauseOnFocusLossDX9ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                    Memory::PatchBytes(Memory::GetRelativeAddr(PauseOnFocusLossDX9ScanResult + 0xD) + 0x6, "\x00", 1);
                }
                else {
                    SPDLOG_ERROR("Borderless: Pause on Focus Loss (DX9): Pattern scan failed.");
                }
            }
        }
    }

    if (bUncapFPS)
    {
        // Framerate Cap
        std::uint8_t* FramerateCapScanResult = Memory::PatternScan(exeModule, "85 ?? 77 ?? 72 ?? 83 ?? 10 73 ??");
        if (FramerateCapScanResult) {
            SPDLOG_INFO("Framerate Cap: Address is {:s}+{:x}", sExeName, FramerateCapScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
            Memory::PatchBytes(FramerateCapScanResult + 0x9, "\xEB", 1);
        }
        else {
            SPDLOG_ERROR("Framerate Cap: Pattern scan failed.");
        }

        if (bIsDX11){
            // Fullscreen Refresh Rate (DX11)
            std::uint8_t* FullscreenRefreshRateDX11ScanResult = Memory::PatternScan(exeModule, "85 ?? 74 ?? 89 ?? ?? C7 ?? ?? 01 00 00 00 E8 ?? ?? ?? ??");
            if (FullscreenRefreshRateDX11ScanResult) {
                SPDLOG_INFO("Fullscreen Refresh Rate (DX11): Address is {:s}+{:x}", sExeName, FullscreenRefreshRateDX11ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                Memory::PatchBytes(FullscreenRefreshRateDX11ScanResult, "\x31\xC0\x90\x90", 4);
            }
            else {
                SPDLOG_ERROR("Fullscreen Refresh Rate (DX11): Pattern scan failed.");
            }
        }
        else {  
            // Fullscreen Refresh Rate (DX9)
            std::uint8_t* FullscreenRefreshRateDX9ScanResult = Memory::PatternScan(exeModule, "C7 ?? ?? ?? 3C 00 00 00 E8 ?? ?? ?? ?? 8B ?? E8 ?? ?? ?? ??");
            if (FullscreenRefreshRateDX9ScanResult) {
                SPDLOG_INFO("Fullscreen Refresh Rate (DX9): Address is {:s}+{:x}", sExeName, FullscreenRefreshRateDX9ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                Memory::PatchBytes(FullscreenRefreshRateDX9ScanResult + 0x4, "\x00", 1);
            }
            else {
                SPDLOG_ERROR("Fullscreen Refresh Rate (DX9): Pattern scan failed.");
            }
        }
    }

    if (bDisableADSVignette)
    {
        static thread_local uint32_t iOverlayID = 0;

        /*
            1BE2BF1Bh
            8721B548h
            AD03A414h
            6614D964h
            8720002Bh
            68122918h
            1E0385D1h
            68122D51h
            0D3043FCh
            68119C3Eh
        */

        if (bIsDX11)
        {
            // ADS Vignette (DX11)
            std::uint8_t* OverlayTypeDX11ScanResult = Memory::PatternScan(exeModule, "0F 84 ?? ?? ?? ?? 8B ?? ?? ?? E8 ?? ?? ?? ?? 84 ?? 0F 84 ?? ?? ?? ?? ?? 8D ?? ?? ??");
            std::uint8_t* OverlayScaleDX11ScanResult = Memory::PatternScan(exeModule, "8B ?? F3 0F ?? ?? ?? ?? E8 ?? ?? ?? ?? 8D ?? 60");
            if (OverlayTypeDX11ScanResult && OverlayScaleDX11ScanResult) {
                SPDLOG_INFO("ADS Vignette (DX11): Overlay Type: Address is {:s}+{:x}", sExeName, OverlayTypeDX11ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                Memory::PatchBytes(OverlayTypeDX11ScanResult, "\x90\x90\x90\x90\x90\x90", 6); // NOP aspect ratio check to capture the overlay type
                static SafetyHookMid OverlayTypeDX11MidHook{};
                OverlayTypeDX11MidHook = safetyhook::create_mid(OverlayTypeDX11ScanResult + 0xF,
                    [](SafetyHookContext& ctx) {
                        iOverlayID = ctx.ecx;

                        // Restore aspect ratio check
                        if (fAspectRatio <= fNativeAspect)
                            ctx.eax = 0;
                    });

                SPDLOG_INFO("ADS Vignette (DX11): Overlay Scale: Address is {:s}+{:x}", sExeName, OverlayScaleDX11ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                static SafetyHookMid OverlayScaleDX11MidHook{};
                OverlayScaleDX11MidHook = safetyhook::create_mid(OverlayScaleDX11ScanResult + 0xD,
                    [](SafetyHookContext& ctx) {
                        if (iOverlayID == 0x1BE2BF1B) { // ADS vignette overlay
                            *reinterpret_cast<float*>(ctx.ebp + 0x1C0) = 0.0f;
                            *reinterpret_cast<float*>(ctx.ebp + 0x1D0) = 0.0f;
                        }
                    });
            }
            else {
                SPDLOG_ERROR("ADS Vignette (DX11): Pattern scan(s) failed.");
            } 
        }
        else
        {
            // ADS Vignette (DX9)
            std::uint8_t* OverlayTypeDX9ScanResult = Memory::PatternScan(exeModule, "0F 84 ?? ?? ?? ?? 8B ?? ?? ?? ?? E8 ?? ?? ?? ?? 83 ?? ?? 84 ?? 0F 84 ?? ?? ?? ??");
            std::uint8_t* OverlayScaleDX9ScanResult = Memory::PatternScan(exeModule, "8B ?? F3 0F ?? ?? ?? ?? E8 ?? ?? ?? ?? 8D ?? 60");
            if (OverlayTypeDX9ScanResult && OverlayScaleDX9ScanResult) {
                SPDLOG_INFO("ADS Vignette (DX9): Overlay Type: Address is {:s}+{:x}", sExeName, OverlayTypeDX9ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                Memory::PatchBytes(OverlayTypeDX9ScanResult, "\x90\x90\x90\x90\x90\x90", 6); // NOP aspect ratio check to capture the overlay type
                static SafetyHookMid OverlayTypeDX9MidHook{};
                OverlayTypeDX9MidHook = safetyhook::create_mid(OverlayTypeDX9ScanResult + 0x10,
                    [](SafetyHookContext& ctx) {
                        iOverlayID = ctx.ecx;

                        // Restore aspect ratio check
                        if (fAspectRatio <= fNativeAspect)
                            ctx.eax = 0;
                    });

                SPDLOG_INFO("ADS Vignette (DX9): Overlay Scale: Address is {:s}+{:x}", sExeName, OverlayScaleDX9ScanResult - reinterpret_cast<std::uint8_t*>(exeModule));
                static SafetyHookMid OverlayScaleDX9MidHook{};
                OverlayScaleDX9MidHook = safetyhook::create_mid(OverlayScaleDX9ScanResult + 0xD,
                    [](SafetyHookContext& ctx) {
                        if (iOverlayID == 0x1BE2BF1B) { // ADS vignette overlay
                            *reinterpret_cast<float*>(ctx.edi + 0x1C0) = 0.0f;
                            *reinterpret_cast<float*>(ctx.edi + 0x1D0) = 0.0f;
                        }
                    });
            }
            else {
                SPDLOG_ERROR("ADS Vignette (DX9): Pattern scan(s) failed.");
            } 
        }
    }
}

void PunkBuster()
{
    if (!bDisablePunkBuster) {
        SPDLOG_INFO("PunkBuster: left on ([PunkBuster] Disable = false)");
        return;
    }
    // PunkBuster's master servers are long gone and its client can't run its checks on today's
    // Windows (its PnkBstrB service and kernel driver date from 2012-13); its server in the host's
    // game is the likeliest thing that took every co-op joiner out 2-3.5 min in (Dec 2026). The
    // game's PunkBuster code treats a DLL that won't load as PunkBuster being off and skips every
    // PunkBuster call after it, so each `push path; call [LoadLibraryA]` for pbsv.dll and pbcl.dll
    // becomes `push path; pop eax; xor eax, eax`: that load fails the way a missing DLL would.
    auto* base = reinterpret_cast<std::uint8_t*>(exeModule);
    const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS*>(base + reinterpret_cast<const IMAGE_DOS_HEADER*>(base)->e_lfanew);
    const std::uintptr_t lo = reinterpret_cast<std::uintptr_t>(base);
    const std::uintptr_t hi = lo + nt->OptionalHeader.SizeOfImage;
    int turnedOff = 0;
    for (std::uint8_t* hit : Memory::PatternScanAll(exeModule, "50 FF 15 ?? ?? ?? ?? 89 46 08 3B C3 75 ?? 5F 5E B8 ?? ?? ?? ??")) {
        const auto at = *reinterpret_cast<const std::uintptr_t*>(hit + 17);
        if (at < lo || at + 40 > hi)
            continue;
        const char* message = reinterpret_cast<const char*>(at);
        if (std::strncmp(message, "PB Error: ", 10) != 0 || !std::strstr(message, "DLL Load Failure"))
            continue;
        Memory::PatchBytes(hit + 1, "\x58\x31\xC0\x90\x90\x90", 6);
        SPDLOG_INFO("PunkBuster: turned off its load at {:s}+{:x} ({:s})", sExeName, hit + 1 - base, message);
        ++turnedOff;
    }
    if (turnedOff != 2)
        SPDLOG_WARN("PunkBuster: turned off {} of its 2 loads (a game build not known)", turnedOff);
    for (const char* dll : { "pbcl.dll", "pbsv.dll" })
        if (GetModuleHandleA(dll))
            SPDLOG_WARN("PunkBuster: {:s} had already loaded; it stays on until the game restarts", dll);
}

// The game's Quazal PRUDP time-outs (OSDK 1.3.14, 2012), for servers on the far side of the internet:
// its sign-in connections (stream type 3: the auth and secure servers) ping every 10 s and count a
// server gone only after 60 s without a packet, checked on that 10 s tick, and every stream resends
// an unanswered packet up to 20 times with a back-off that grows each time (about 260 round trips in
// all). With the server on this PC or one Steam link away, a dead server took the game 20-70 s to
// notice, and every menu step waited it out (Dec 2026). Each value is an immediate in the exe, found
// by pattern in both builds (addresses in re/addresses.tsv):
//   DX11 0x56be28 / DX9 0xa4d0e8  push 60000 -> SetSilenceTimeout   (StreamManager constructor)
//   DX11 0x56be4b / DX9 0xa4d10b  push 10000 -> SetKeepAlive
//   DX11 0x5a075f / DX9 0xadc13f  cmp edx, [eax+0x28] (the type's max resends) -> cmp edx, imm8
// The constructor runs when the game first goes online, long after this. Peer-to-peer streams keep
// their own 5 s / 1 s (the defaults); the resend cap is shared, but their 5 s silence comes first.
// The game's server calls (Quazal RMC) have no deadline of their own: its call register (checked
// every 100 ms) fails a call with Core::Timeout only when the call's context holds one (+0x68), and
// only the tracking re-login sets any. A call the server never answers (a lost server, a room
// switch, a method it doesn't know) left that menu waiting until the connection itself was given
// up, or for good. Every call goes through this cdecl `bool(msg, context)` (278 callers; DX11
// 0x56bc60, DX9 0xa4ce70), so a call it prepares gets CallTimeoutMs unless it has its own already.
// MakeDeadline(Time* out, int ms) is DX11 0x577ea0 / DX9 0xa80b50, found through the tracking
// re-login's own `push 40000; push eax; call MakeDeadline`.
bool __cdecl RmcPrepareCall(void* msg, std::uint8_t* context)
{
    const bool ok = g_rmcCallHook.unsafe_ccall<bool>(msg, context);
    if (ok && context && g_makeDeadline) {
        auto* deadline = reinterpret_cast<std::uint32_t*>(context + 0x68);
        if (deadline[0] == 0 && deadline[1] == 0)
            g_makeDeadline(deadline, iCallTimeoutMs);
    }
    return ok;
}

// PRUDP resend pacing (13th pass, [Online] ResendCapMs). Each send of a reliable packet waits
// n x 1.25 x (srtt + 4 rttvar) ms for its ACK, n counting this send, with no cap (DX11 0x597740,
// stored at 0x5978a0; DX9 0xad19b0 / 0xad1b10). RTT samples are at least 30 ms (0x59b771) and srtt
// starts at 250 ms. So on a slow relay the waits grow past a second (300 ms: 0.4, 0.8, 1.1, ...,
// 3.8 s) and a burst of loss is recovered seconds late, while on a fast link they stay tiny (30 ms:
// 10 sends in about 2 s), and how long a packet is tried for depends on the link. Here send n waits
// at least n x kResendStepMs and at most ResendCapMs: a packet lost on a relay goes again within a
// second, and MaxResends (fitted to the sign-in silence time-out when 0) sets how long it is tried
// for, nearly the same on any link.
constexpr std::int32_t kResendStepMs = 100;

// How long a packet is tried for when every send waits its least (the window's short end).
std::int32_t PacedTriesMs(std::int32_t sends)
{
    std::int32_t total = 0;
    for (std::int32_t n = 1; n <= sends; ++n)
        total += std::min(n * kResendStepMs, g_resendCapMs);
    return total;
}

void PaceResend(SafetyHookContext& ctx)
{
    // At `mov ecx, [esp+0x10]; mov [ecx], ebp`: ebp holds the game's wait in ms, edi the packet,
    // whose send count (u16 at +0xdc) already includes this send.
    const std::uint32_t n = *reinterpret_cast<const std::uint16_t*>(ctx.edi + 0xdc);
    const std::int32_t least = std::min(static_cast<std::int32_t>(std::min<std::uint32_t>(n, 1000)) * kResendStepMs, g_resendCapMs);
    std::int32_t wait = static_cast<std::int32_t>(ctx.ebp);
    if (wait < 0 || wait > g_resendCapMs)
        wait = g_resendCapMs;
    ctx.ebp = static_cast<std::uintptr_t>(std::max(wait, least));
}

void ResendPacing()
{
    if (iResendCapMs <= 0) {
        SPDLOG_INFO("Online: resends wait as long as the game works out ([Online] ResendCapMs = 0)");
        return;
    }
    auto* base = reinterpret_cast<std::uint8_t*>(exeModule);
    std::uint8_t* hit = Memory::PatternScan(exeModule, "8B 4C 24 10 89 29 8B 4E 04 57 83 C1 14 E8");
    if (!hit) {
        SPDLOG_WARN("Online: didn't find where the game times a resend (a game build not known); resends left as they were");
        return;
    }
    g_resendCapMs = std::clamp(iResendCapMs, 250, 5000);
    g_resendPacingHook = safetyhook::create_mid(hit, PaceResend);
    if (!g_resendPacingHook) {
        g_resendCapMs = 0;
        SPDLOG_WARN("Online: couldn't hook where the game times a resend at {:s}+{:x}; resends left as they were", sExeName, hit - base);
        return;
    }
    SPDLOG_INFO("Online: send n of an unanswered packet waits at least n x {} ms and at most {} ms for its answer (was n x 1.25 x the round trip, no cap) at {:s}+{:x}",
        kResendStepMs, g_resendCapMs, sExeName, hit - base);
}

// Windows' timer resolution (13th pass, [Online] HighResolutionTimer). The exe never raises it
// (binkw32 does, only while a video plays), and since Windows 10 2004 a process that hasn't asked
// gets the 15.6 ms tick whatever other programs asked for. Every wait in the game's network code
// then rounds up to it: the PRUDP thread's 10 ms socket wait (DX11 0x59ed0a, it also drives
// resends, pings and the RMC call expiry), the probe poll (50 ms), Hermes' Sleep(1) wait-for-task
// loop (0x8b5330) and thread joins (0x8c1f60). timeBeginPeriod(1) gives this process 1 ms. Windows
// 11 drops it while the window is minimised or hidden unless the process opts out of that
// throttling, which matters for a host left in the background. Windows ends the request with the
// process, so there's no timeEndPeriod.
double AverageSleep1Ms()
{
    constexpr int kSleeps = 6;
    LARGE_INTEGER freq{}, start{}, end{};
    QueryPerformanceFrequency(&freq);
    Sleep(1);
    QueryPerformanceCounter(&start);
    for (int i = 0; i < kSleeps; ++i)
        Sleep(1);
    QueryPerformanceCounter(&end);
    if (freq.QuadPart <= 0)
        return 0.0;
    return static_cast<double>(end.QuadPart - start.QuadPart) * 1000.0 / static_cast<double>(freq.QuadPart) / kSleeps;
}

void HighResolutionTimer()
{
    if (!bHighResolutionTimer) {
        SPDLOG_INFO("Online: the timer left at Windows' default ([Online] HighResolutionTimer = false)");
        return;
    }
    using QueryTimerResolution = LONG(NTAPI*)(PULONG coarsest, PULONG finest, PULONG current);
    const auto query = reinterpret_cast<QueryTimerResolution>(GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtQueryTimerResolution"));
    ULONG coarsest = 0, finest = 0, before = 0, after = 0;
    if (query)
        query(&coarsest, &finest, &before);
    const double sleptBefore = AverageSleep1Ms();

    using TimeBeginPeriod = UINT(WINAPI*)(UINT);
    const HMODULE winmm = LoadLibraryW(L"winmm.dll");
    const auto beginPeriod = winmm ? reinterpret_cast<TimeBeginPeriod>(GetProcAddress(winmm, "timeBeginPeriod")) : nullptr;
    if (!beginPeriod || beginPeriod(1) != 0 /* TIMERR_NOERROR */) {
        SPDLOG_WARN("Online: Windows refused a 1 ms timer (timeBeginPeriod); a Sleep(1) stays at {:.1f} ms", sleptBefore);
        return;
    }
    // PROCESS_POWER_THROTTLING_STATE { version 1, control IGNORE_TIMER_RESOLUTION (4), state 0 }:
    // keep honouring the request while hidden. ProcessPowerThrottling = 4. Windows 10 refuses the flag.
    bool keptHidden = false;
    using SetProcessInfo = BOOL(WINAPI*)(HANDLE, int, LPVOID, DWORD);
    if (const auto setInfo = reinterpret_cast<SetProcessInfo>(GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "SetProcessInformation"))) {
        struct { ULONG version, controlMask, stateMask; } state{ 1, 0x4, 0 };
        keptHidden = setInfo(GetCurrentProcess(), 4, &state, sizeof(state)) != FALSE;
    }
    if (query)
        query(&coarsest, &finest, &after);
    const double sleptAfter = AverageSleep1Ms();
    SPDLOG_INFO("Online: the timer runs at 1 ms for this game: a Sleep(1) takes {:.1f} ms (was {:.1f} ms); Windows' timer at {:.2f} ms (was {:.2f}, finest {:.2f}){}",
        sleptAfter, sleptBefore, after / 10000.0, before / 10000.0, finest / 10000.0,
        keptHidden ? ", kept while the window is hidden" : "");
}

void OnlineWaits()
{
    if (!bFastOnline) {
        SPDLOG_INFO("Online: the game's own network time-outs left as they were ([Online] FastTimeouts = false)");
        return;
    }
    auto* base = reinterpret_cast<std::uint8_t*>(exeModule);
    const std::int32_t silence = std::clamp(iSignInSilenceMs, 3000, 60000);
    const std::int32_t keepAlive = std::clamp(iSignInKeepAliveMs, 500, 10000);
    // MaxResends 0: with paced resends, the fewest sends whose least waits add up to the silence
    // time-out (10 s: 15 sends, 10.5-15 s in all), so a sign-in is never given up on before it
    // has been silent that long; without, the 12th pass's 10. `cmp edx, imm8` sign-extends: <= 127.
    std::int32_t resends = 10;
    if (iMaxResends > 0) {
        resends = std::clamp(iMaxResends, 4, 60);
    } else if (g_resendCapMs > 0) {
        resends = 4;
        while (resends < 60 && PacedTriesMs(resends) < silence)
            ++resends;
    }
    int done = 0;
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "68 60 EA 00 00 8D 54 24 08 89 46 04 8B 46 1C 52")) {
        Memory::PatchBytes(hit + 1, reinterpret_cast<const char*>(&silence), 4);
        SPDLOG_INFO("Online: sign-in connections count the server gone after {} ms without a packet (was 60000) at {:s}+{:x}", silence, sExeName, hit - base);
        ++done;
    }
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "68 10 27 00 00 8D 4C 24 08 51 52")) {
        Memory::PatchBytes(hit + 1, reinterpret_cast<const char*>(&keepAlive), 4);
        SPDLOG_INFO("Online: sign-in connections ping every {} ms (was 10000) at {:s}+{:x}", keepAlive, sExeName, hit - base);
        ++done;
    }
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "0F B7 D5 5E 5D 3B 50 28")) {
        const char code[3] = { '\x83', '\xFA', static_cast<char>(resends) };
        Memory::PatchBytes(hit + 5, code, 3);
        if (g_resendCapMs > 0)
            SPDLOG_INFO("Online: an unanswered packet is resent at most {} times (was 20), {}-{} ms in all{} at {:s}+{:x}", resends,
                PacedTriesMs(resends), resends * g_resendCapMs, iMaxResends > 0 ? "" : ", fitted to the sign-in silence time-out", sExeName, hit + 5 - base);
        else
            SPDLOG_INFO("Online: an unanswered packet is resent at most {} times (was 20) at {:s}+{:x}", resends, sExeName, hit + 5 - base);
        ++done;
    }
    const std::uintptr_t lo = reinterpret_cast<std::uintptr_t>(base);
    const std::uintptr_t hi = lo + reinterpret_cast<const IMAGE_NT_HEADERS*>(base + reinterpret_cast<const IMAGE_DOS_HEADER*>(base)->e_lfanew)->OptionalHeader.SizeOfImage;
    // Signing in: 30 s in all, the BackEndServices constructor's `mov [esi+0x8c], 30000` (DX11
    // 0x56558a, DX9 0xa40c6a). The login makes one try per URL, and that try's CONNECT gets all of
    // the time left. The routing technique is never on: the StreamManager builds its
    // ConnectionManager with `push 0; push 1; push 2` (DX11 0x56beb6). See LoopbackConnect().
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "C7 86 8C 00 00 00 30 75 00 00")) {
        const std::int32_t v = std::clamp(iLoginTimeoutMs, 4000, 30000);
        Memory::PatchBytes(hit + 6, reinterpret_cast<const char*>(&v), 4);
        SPDLOG_INFO("Online: signing in gives up after {} ms (was 30000) at {:s}+{:x}", v, sExeName, hit + 6 - base);
        ++done;
    }
    // Fetching OnlineConfig (answered by this patch's DLL): 30 s, a global only read (DX11 0xe43eec,
    // DX9 0x13c887c), found through its one reader.
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "89 86 F8 01 00 00 8B 15 ?? ?? ?? ?? 52 8D 44 24 10 50 E8")) {
        const auto at = *reinterpret_cast<const std::uintptr_t*>(hit + 8);
        if (at >= lo && at + 4 <= hi && *reinterpret_cast<const std::int32_t*>(at) == 30000) {
            const std::int32_t v = std::clamp(iConfigTimeoutMs, 3000, 30000);
            Memory::PatchBytes(reinterpret_cast<std::uint8_t*>(at), reinterpret_cast<const char*>(&v), 4);
            SPDLOG_INFO("Online: fetching OnlineConfig gives up after {} ms (was 30000) at {:s}+{:x}", v, sExeName, at - lo);
            ++done;
        }
    }
    // Asking the server for this PC's public address: 10 tries 250 ms apart, then 5 tries 200 ms apart.
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "83 F8 0A 73 1E 8B 4E 44 40 89 46 4C")) {
        Memory::PatchBytes(hit + 2, "\x05", 1);
        ++done;
    }
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "C7 46 20 01 00 00 00 C7 46 24 FA 00 00 00")) {
        Memory::PatchBytes(hit + 10, "\xC8\x00\x00\x00", 4);
        SPDLOG_INFO("Online: the public-address lookup tries 5 times 200 ms apart (was 10 times 250 ms apart)");
        ++done;
    }
    // Quality-of-service probes (session search, choosing a peer's address, before a join): 5 s for
    // each peer that doesn't answer. `push 2; push 5000` in TaskRDV2_QoS, TaskRDV2_QoSForPeers and
    // GetPreferredURL (DX11 0x907ee8, 0x908710, 0x908a41).
    {
        const std::int32_t v = std::clamp(iQosTimeoutMs, 1000, 5000);
        int qos = 0;
        for (std::uint8_t* hit : Memory::PatternScanAll(exeModule, "6A 02 68 88 13 00 00")) {
            Memory::PatchBytes(hit + 3, reinterpret_cast<const char*>(&v), 4);
            ++qos;
        }
        SPDLOG_INFO("Online: {} quality-of-service probe(s) wait {} ms for a peer (was 5000)", qos, v);
        if (qos == 3)
            ++done;
    }
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "68 40 9C 00 00 50 E8")) {
        std::uint8_t* call = hit + 6;
        g_makeDeadline = reinterpret_cast<void*(__cdecl*)(void*, int)>(call + 5 + *reinterpret_cast<std::int32_t*>(call + 1));
    }
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "51 56 8B 74 24 10 8B CE E8 ?? ?? ?? ?? 84 C0 75 03 5E 59 C3"); hit && g_makeDeadline) {
        iCallTimeoutMs = std::clamp(iCallTimeoutMs, 5000, 120000);
        g_rmcCallHook = safetyhook::create_inline(hit, &RmcPrepareCall);
        if (g_rmcCallHook) {
            SPDLOG_INFO("Online: a server call the server doesn't answer fails after {} ms (had no limit) at {:s}+{:x}", iCallTimeoutMs, sExeName, hit - base);
            ++done;
        }
    }
    if (done != 9)
        SPDLOG_WARN("Online: changed {} of the game's 9 network waits (a game build not known)", done);
}

// Connecting to a sign-in server on 127.x (13th pass, [Online] LoopbackConnectMs). That covers this
// PC's own server and every Steam SDR sign-in, which the bridge carries from 127.0.0.1. The single
// try gets all of the login time-out (10 s with LoginTimeoutMs). A server that is up answers within
// a few round trips, so the try is capped at LoopbackConnectMs. A server that isn't up, or a new
// room's host whose link isn't up yet, is then reported about 5 s sooner.
// Mid-hook in JobConnectEndPoint::TryCurrentURL right after `mov eax, [esi+0x90]` (DX11 0x59f3c6,
// DX9 0xadac06), where eax = the try's ms, pushed next as Connect's time-out. Also esi = the job;
// [esi+0x200] = the current URL's list node; its StationURL is at node+8, parsed once [url+0x78] = 1;
// [url] -> a sockaddr_in. The parser isn't called here: for a host name it blocks on gethostbyname.
void CapLoopbackConnect(SafetyHookContext& ctx)
{
    const auto* node = *reinterpret_cast<const std::uint8_t* const*>(ctx.esi + 0x200);
    if (!node)
        return;
    const std::uint8_t* url = node + 8;
    if (url[0x78] != 1)
        return;
    const auto* sa = *reinterpret_cast<const std::uint8_t* const*>(url);
    if (!sa || *reinterpret_cast<const std::uint16_t*>(sa) != 2 || sa[4] != 127)
        return;
    if (ctx.eax > g_loopbackConnectMs)
        ctx.eax = g_loopbackConnectMs;
}

void LoopbackConnect()
{
    if (iLoopbackConnectMs <= 0) {
        SPDLOG_INFO("Online: a sign-in on 127.x may take the whole login time-out to connect ([Online] LoopbackConnectMs = 0)");
        return;
    }
    auto* base = reinterpret_cast<std::uint8_t*>(exeModule);
    std::uint8_t* hit = Memory::PatternScan(exeModule, "8B 86 90 00 00 00 8B 4E 74 50");
    if (!hit) {
        SPDLOG_WARN("Online: didn't find where the game times a sign-in's connect: LoopbackConnectMs not applied");
        return;
    }
    g_loopbackConnectMs = static_cast<std::uint32_t>(std::clamp(iLoopbackConnectMs, 1000, 30000));
    g_loopbackConnectHook = safetyhook::create_mid(hit + 6, CapLoopbackConnect);
    if (!g_loopbackConnectHook) {
        SPDLOG_WARN("Online: couldn't hook a sign-in's connect at {:s}+{:x}: LoopbackConnectMs not applied", sExeName, hit + 6 - base);
        return;
    }
    SPDLOG_INFO("Online: a sign-in on 127.x (this PC's server, and every Steam SDR one) gives up connecting after {} ms (was the whole login time-out) at {:s}+{:x}",
        g_loopbackConnectMs, sExeName, hit + 6 - base);
}

// The match's idle time-out (15th pass, [Online] MatchIdleTimeoutMs). Matches run on Lighthouse HM
// (UDP 2346, not PRUDP), which drops a peer it has heard nothing from for settings+0x28 seconds
// (checked at DX11 0x5ef28c, 1 s resolution). NET_Manager_LHHM's apply (DX11 0xa633e0, DX9
// 0x747650) sets that to g_ms / 1000 = 10 s and the connect time-out (+0x38) to g_ms, at start and
// each time g_ms is set (script native 0x6ca and two more setters tail-call it). In report 8 (Dec
// 2026) a relayed Steam link stopped carrying one way; Steam kept it "connected" for about 16 s,
// so the joiner's game dropped the host at 10 s. The bridge restarts such a link after 2.5 s; this
// leaves room for a second try, or for Steam's own new link, before the game gives up. Only the idle
// time-out is raised: a join that can't connect still fails after 10 s. A player whose game really
// stops (a crash, a pulled cable) is now dropped after this time instead of 10 s; a normal leave is
// still seen at once.
// Mid-hook on `mov [eax+0x28], edx` (edx = g_ms / 1000), pattern common to both exes.
void RaiseMatchIdle(SafetyHookContext& ctx)
{
    static volatile LONG logged = 0;
    const auto game = static_cast<std::uint32_t>(ctx.edx);
    if (game < g_matchIdleSec)
        ctx.edx = g_matchIdleSec;
    if (InterlockedIncrement(&logged) <= 4)
        SPDLOG_INFO("Online: the game set its match idle time-out to {} s; a silent match player is dropped after {} s", game, static_cast<std::uint32_t>(ctx.edx));
}

void MatchIdleTimeout()
{
    if (iMatchIdleTimeoutMs <= 0) {
        SPDLOG_INFO("Online: a silent match player is dropped after the game's own 10 s ([Online] MatchIdleTimeoutMs = 0)");
        return;
    }
    auto* base = reinterpret_cast<std::uint8_t*>(exeModule);
    // mov eax, [ecx+0xe30]; shr edx, 6; mov [eax+0x28], edx; mov edx, [ecx+0xe30]
    std::uint8_t* hit = Memory::PatternScan(exeModule, "8B 81 30 0E 00 00 C1 EA 06 89 50 28 8B 91 30 0E 00 00");
    if (!hit) {
        SPDLOG_WARN("Online: didn't find where the game sets its match idle time-out: MatchIdleTimeoutMs not applied");
        return;
    }
    g_matchIdleSec = static_cast<std::uint32_t>((std::clamp(iMatchIdleTimeoutMs, 5000, 60000) + 999) / 1000);
    g_matchIdleHook = safetyhook::create_mid(hit + 9, RaiseMatchIdle);
    if (!g_matchIdleHook) {
        SPDLOG_WARN("Online: couldn't hook the game's match idle time-out at {:s}+{:x}: MatchIdleTimeoutMs not applied", sExeName, hit + 9 - base);
        return;
    }
    SPDLOG_INFO("Online: a match player this PC hears nothing from is dropped after {} s (was 10 s), so a Steam link that stalls has time to come back; joins still time out after 10 s, at {:s}+{:x}",
        g_matchIdleSec, sExeName, hit + 9 - base);
}

// The tracking sign-in (13th pass, [Online] FastTracking). `Quazal::Tracking` signs the anonymous
// principal 4369 in on its own connection to each server. The server logs a match from its tags,
// but nothing the player waits on depends on it.
// Until OnlineConfig gives it a URL, its monitor's period doubles from 250 ms while it stays under
// the wait after a failure (60 s): 250 ms ... 32 s. That is why a joiner's tracking sign-in once came
// 6.6 s after its account sign-in. Now:
// - the doubling stops at 1 s (the `cmp ecx, [esi+0x12c]` at DX11 0x5a81a4 compares with 2000);
// - a failed try is tried again after 10 s (was 60 s; the Tracking constructor's [esi+0x12c],
//   DX11 0x5a83b9);
// - its login call gives up after 10 s (was 40 s; `push 40000` at DX11 0x5a6256).
// Run after OnlineWaits(): it finds MakeDeadline by that push's stock bytes.
void TrackingWaits()
{
    if (!bFastTracking) {
        SPDLOG_INFO("Online: the tracking sign-in keeps the game's own waits ([Online] FastTracking = false)");
        return;
    }
    int done = 0;
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "8B 46 38 8B 48 40 03 C9 3B 8E 2C 01 00 00 7D")) {
        Memory::PatchBytes(hit + 8, "\x81\xF9\xD0\x07\x00\x00", 6); // cmp ecx, 2000
        ++done;
    }
    const std::int32_t retryMs = 10000;
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "C7 86 2C 01 00 00 60 EA 00 00")) {
        Memory::PatchBytes(hit + 6, reinterpret_cast<const char*>(&retryMs), 4);
        ++done;
    }
    if (std::uint8_t* hit = Memory::PatternScan(exeModule, "8B 7E 30 8D 44 24 10 68 ?? ?? ?? ?? 50 E8");
        hit && *reinterpret_cast<const std::int32_t*>(hit + 8) == 40000) {
        Memory::PatchBytes(hit + 8, reinterpret_cast<const char*>(&retryMs), 4);
        ++done;
    }
    if (done == 3)
        SPDLOG_INFO("Online: the tracking sign-in follows OnlineConfig within 1 s (was up to 32 s), tries again 10 s after a failure (was 60 s), and its login gives up after 10 s (was 40 s)");
    else
        SPDLOG_WARN("Online: changed {} of the tracking sign-in's 3 waits (a game build not known)", done);
}

// An incomplete DLC folder (13th pass; a stock-game crash, so there is no switch).
// The game lists DLC\* (BIG_cl_DLCEnumerator, DX11 0xc6ec60) and opens DLC\<name>\<name>.big for
// every folder without checking the result. A folder without its archive makes the DLC-scan thread
// read a null pointer (DX11 0xc2acbe). The game's crash handler then shows "Yeti / Fatal error.
// Generate minidump?" at every start. The no-DLC package once left such a folder: DLC\dlc2 holding
// only DLC2's Chinese text, on PCs without the DLC.
// Mid-hook at the scan's directory test (DX11 0xc6ed53, DX9 0x43c980, `test byte [esp+0x3c], 0x10`
// on the WIN32_FIND_DATAA's attributes). A folder whose archive the game couldn't open loses
// FILE_ATTRIBUTE_DIRECTORY, so the game's own `je` passes it over like a file. "Couldn't open" means
// missing, 0x100 bytes or less, or not starting with "YBIG" version 1; these are the game's own
// checks (DX11 0xc1b9f2, 0xc1a240).
std::uint8_t g_dlcFindDataOffset = 0;
SafetyHookMid g_dlcScanHook{};

bool DlcArchiveUsable(const char* name)
{
    char path[MAX_PATH];
    const int n = std::snprintf(path, sizeof(path), "DLC\\%s\\%s.big", name, name);
    if (n <= 0 || n >= static_cast<int>(sizeof(path)))
        return false;
    HANDLE f = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (f == INVALID_HANDLE_VALUE)
        return false;
    LARGE_INTEGER size{};
    std::uint8_t head[5]{};
    DWORD got = 0;
    const bool ok = GetFileSizeEx(f, &size) && size.QuadPart > 0x100 && ReadFile(f, head, sizeof(head), &got, nullptr) &&
                    got == sizeof(head) && std::memcmp(head, "YBIG\x01", 5) == 0;
    CloseHandle(f);
    return ok;
}

void SkipIncompleteDlc(SafetyHookContext& ctx)
{
    auto* fd = reinterpret_cast<WIN32_FIND_DATAA*>(ctx.esp + g_dlcFindDataOffset);
    if (!(fd->dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY))
        return;
    const char* name = fd->cFileName;
    if (std::strcmp(name, ".") == 0 || std::strcmp(name, "..") == 0 || DlcArchiveUsable(name))
        return;
    fd->dwFileAttributes &= ~static_cast<DWORD>(FILE_ATTRIBUTE_DIRECTORY);
    SPDLOG_WARN("DLC: DLC\\{} has no usable {}.big, so the game skips that folder (an incomplete DLC folder crashed the game at start with \"Yeti / Fatal error\"). Delete the folder, or copy the whole DLC in", name, name);
}

void IncompleteDlcGuard()
{
    auto* base = reinterpret_cast<std::uint8_t*>(exeModule);
    std::uint8_t* hit = Memory::PatternScan(exeModule, "F6 44 24 ?? 10 0F 84 ?? ?? ?? ?? B9 ?? ?? ?? ?? 8D 44 24 ?? 8A 10 3A 11");
    // hit[3]: the WIN32_FIND_DATAA's offset from esp; hit[19]: its cFileName's (+0x2c), checked.
    if (!hit || hit[19] != static_cast<std::uint8_t>(hit[3] + 0x2C)) {
        SPDLOG_WARN("DLC: didn't find the game's DLC folder scan: an incomplete DLC folder still crashes the game");
        return;
    }
    g_dlcFindDataOffset = hit[3];
    g_dlcScanHook = safetyhook::create_mid(hit, SkipIncompleteDlc);
    if (!g_dlcScanHook) {
        SPDLOG_WARN("DLC: couldn't hook the game's DLC folder scan at {:s}+{:x}: an incomplete DLC folder still crashes the game", sExeName, hit - base);
        return;
    }
    SPDLOG_INFO("DLC: a DLC folder without a usable archive is skipped instead of crashing the game at {:s}+{:x}", sExeName, hit - base);
}

DWORD __stdcall Main(void*)
{
    Logging();
    IncompleteDlcGuard(); // first: the game's DLC scan thread may start at any moment
    Configuration();
    PunkBuster();
    ResendPacing(); // before OnlineWaits(), which fits MaxResends to it
    OnlineWaits();
    LoopbackConnect();
    MatchIdleTimeout(); // before the game starts its network manager, which applies the time-out
    TrackingWaits(); // after OnlineWaits(), which finds MakeDeadline by a push this changes
    SystemFixes::InitInterwiseLocalization(bEnableInterwise, bIsDX11, ExePath);
    Unlocks::Init(UnlockOpts, bIsDX11, exeModule, ExePath);
    GyroAim::Init(GyroOpts, exeModule, FixPath);
    CutsceneSkip::Init(bCutsceneSkip, bCutsceneSkipHostSync, bCutsceneSkipClientCanSkip);
    Resolution();
    HUD();
    Misc();
    HighResolutionTimer(); // last: it measures Sleep(1) for about 0.2 s
    return true;
}

BOOL APIENTRY DllMain(HMODULE hModule, DWORD ul_reason_for_call, LPVOID lpReserved)
{
    switch (ul_reason_for_call) 
    {
    case DLL_PROCESS_ATTACH:
    {  
        DisableThreadLibraryCalls(hModule);
        thisModule = hModule;
        SystemFixes::ApplyEarlyCpuAffinityFromIni(hModule);

        HANDLE mainHandle = CreateThread(NULL, 0, Main, 0, NULL, 0);
        if (mainHandle)
        {
            SetThreadPriority(mainHandle, THREAD_PRIORITY_HIGHEST);
            CloseHandle(mainHandle);
        }
        break;
    }
    case DLL_THREAD_ATTACH:
    case DLL_THREAD_DETACH:
        break;
    case DLL_PROCESS_DETACH:
        // On process exit (lpReserved set) every other thread is gone already, maybe holding the
        // locks these take, and WSACleanup inside a DllMain can deadlock: leave it all to the OS.
        if (lpReserved) {
            break;
        }
        CutsceneSkip::Shutdown();
        GyroAim::Shutdown();
        break;
    }
    return TRUE;
}