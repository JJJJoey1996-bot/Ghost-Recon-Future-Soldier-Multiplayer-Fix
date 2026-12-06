#include "stdafx.h"
#include "gyro_aim.hpp"

#include <setupapi.h>
extern "C" {
#include <hidsdi.h>
}
#include <xinput.h>

#include <spdlog/spdlog.h>
#include <safetyhook.hpp>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace GyroAim {
namespace {

constexpr float kPi = 3.14159265358979323846f;
constexpr float kDegToRad = kPi / 180.0f;
constexpr float kRadToDeg = 180.0f / kPi;
constexpr float kStdGravity = 9.80665f;

// Steam Controller 2026 (Triton) USB/HID IDs verified against SDL3 SDL_hidapi_steam_triton.c
constexpr uint16_t kVidValve          = 0x28DE;
constexpr uint16_t kPidTritonUsb      = 0x1302;
constexpr uint16_t kPidTritonBle      = 0x1303;
constexpr uint16_t kPidProteusDongle  = 0x1304;
constexpr uint16_t kPidNereidDongle   = 0x1305;

constexpr uint16_t kVidSony           = 0x054C;
constexpr uint16_t kPidDs4V1          = 0x05C4;
constexpr uint16_t kPidDs4V2          = 0x09CC;
constexpr uint16_t kPidDualSense      = 0x0CE6;
constexpr uint16_t kPidDualSenseEdge  = 0x0DF2;

// Triton Feature / Input / Output report constants
constexpr uint8_t  kTritonSetSettingsValues  = 0x87;
constexpr uint8_t  kTritonSettingLizardMode  = 9;
constexpr uint8_t  kTritonSettingImuMode     = 48;
constexpr uint16_t kTritonLizardOff          = 0;
constexpr uint16_t kTritonLizardOn           = 1;
constexpr uint16_t kTritonGyroRawAccelAndGyro = 0x0018;
constexpr uint8_t  kTritonReportState        = 0x42;
constexpr uint8_t  kTritonReportStateBle     = 0x45;
constexpr uint8_t  kTritonReportOutRumble    = 0x80;
constexpr uint32_t kTritonSensorIntervalUs   = 4032;

// Triton button bits (SDL_hidapi_steam_triton.c)
constexpr uint32_t kTritonBtnA          = 0x00000001u;
constexpr uint32_t kTritonBtnB          = 0x00000002u;
constexpr uint32_t kTritonBtnX          = 0x00000004u;
constexpr uint32_t kTritonBtnY          = 0x00000008u;
constexpr uint32_t kTritonBtnR3         = 0x00000020u;
constexpr uint32_t kTritonBtnView       = 0x00000040u; // Start
constexpr uint32_t kTritonBtnRB         = 0x00000200u;
constexpr uint32_t kTritonBtnDpadDown   = 0x00000400u;
constexpr uint32_t kTritonBtnDpadRight  = 0x00000800u;
constexpr uint32_t kTritonBtnDpadLeft   = 0x00001000u;
constexpr uint32_t kTritonBtnDpadUp     = 0x00002000u;
constexpr uint32_t kTritonBtnMenu       = 0x00004000u; // Back
constexpr uint32_t kTritonBtnL3         = 0x00008000u;
constexpr uint32_t kTritonBtnLB         = 0x00080000u;

// Triton capacitive touch masks
constexpr uint32_t kTritonTouchRStick   = 0x00100000u;
constexpr uint32_t kTritonTouchRPad     = 0x00200000u;
constexpr uint32_t kTritonTouchLStick   = 0x01000000u;
constexpr uint32_t kTritonTouchLPad     = 0x02000000u;
constexpr uint32_t kTritonTouchRAux     = 0x10000000u;
constexpr uint32_t kTritonTouchLAux     = 0x20000000u;

#pragma pack(push, 1)
struct TritonImuNoQuat {
    uint32_t timestamp;
    int16_t  sAccelX;
    int16_t  sAccelY;
    int16_t  sAccelZ;
    int16_t  sGyroX;
    int16_t  sGyroY;
    int16_t  sGyroZ;
};

struct TritonStateNoQuat {
    uint8_t  seq_num;
    uint32_t buttons;
    int16_t  sTriggerLeft;
    int16_t  sTriggerRight;
    int16_t  sLeftStickX;
    int16_t  sLeftStickY;
    int16_t  sRightStickX;
    int16_t  sRightStickY;
    int16_t  sLeftPadX;
    int16_t  sLeftPadY;
    uint16_t ucPressureLeft;
    int16_t  sRightPadX;
    int16_t  sRightPadY;
    uint16_t ucPressureRight;
    TritonImuNoQuat imu;
};
static_assert(sizeof(TritonStateNoQuat) == 45, "Unexpected Triton report layout");

struct TritonFeatureSetting {
    uint8_t  settingNum;
    uint16_t settingValue;
};

struct TritonFeaturePacket {
    uint8_t  reportId;    // 0x01
    uint8_t  type;        // 0x87
    uint8_t  length;
    TritonFeatureSetting settings[4];
};

struct TritonRumblePacket {
    uint8_t  reportId;    // 0x80
    uint8_t  rumbleType;
    uint16_t intensity;
    uint16_t leftSpeed;
    int8_t   leftGain;
    uint16_t rightSpeed;
    int8_t   rightGain;
};
#pragma pack(pop)

struct Vec3 {
    float x, y, z;
};

inline Vec3 Cross(Vec3 a, Vec3 b) {
    return {
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x
    };
}

inline float Dot(Vec3 a, Vec3 b) {
    return a.x * b.x + a.y * b.y + a.z * b.z;
}

inline float Length(Vec3 a) {
    return std::sqrt(Dot(a, a));
}

inline Vec3 NormalizeOr(Vec3 a, Vec3 fallback) {
    float len = Length(a);
    if (len < 1e-5f) return fallback;
    float inv = 1.0f / len;
    return { a.x * inv, a.y * inv, a.z * inv };
}

inline int16_t ReadI16LE(const uint8_t* p) {
    return static_cast<int16_t>(static_cast<uint16_t>(p[0]) | (static_cast<uint16_t>(p[1]) << 8));
}

inline uint8_t ClampTriggerByte(int16_t v) {
    if (v <= 0) return 0;
    int32_t scaled = (static_cast<int32_t>(v) * 255) / 32767;
    return static_cast<uint8_t>(std::clamp<int32_t>(scaled, 0, 255));
}

constexpr size_t kMaxCamTimeSlots = 8;

struct CamTimeSlot {
    uintptr_t cam = 0;
    int64_t   lastNs = 0;
};

// Where the right stick's camera turn came from over the last 10 s of play (game aim thread
// only), logged so a player's log shows it when the stick settings seem to do nothing.
struct StickStats {
    int64_t  sinceNs = 0;
    uint32_t held = 0;        // camera updates with the right stick held
    uint32_t fromHid = 0;     // ...whose stick came from the controller's own HID reports
    uint32_t byMouse = 0;     // ...that the game ran as mouse input (replaced by the stick's turn)
    float    nativeYaw = 0.f; // the game's own yaw for those updates (radians, summed)
    float    stickYaw = 0.f;  // the stick settings' yaw for them (radians, summed)
};

struct SharedState {
    HANDLE mapHandle = nullptr;
    GyroSharedMem* shm = nullptr;
    Config defaultConfig{};
    HMODULE exeModule = nullptr;
    HWND gameHwnd = nullptr;

    std::atomic<bool> shuttingDown{ false };
    std::atomic<bool> workerExited{ false };

    std::mutex aiHookMutex;
    std::atomic<bool> aiHookAttached{ false };
    std::unique_ptr<SafetyHookMid> camUpdateHook{};
    std::unique_ptr<SafetyHookMid> aiAimHook{};
    std::atomic<uintptr_t> aiBase{ 0 };

    SafetyHookInline xinputGetHook{};
    SafetyHookInline xinputSetHook{};
    SafetyHookInline xinputCapsHook{};

    // Continuous frame-paced gyro angular velocity (rad/s) produced by HID thread, resampled at frameDt in Hook
    std::atomic<float> curYawRadS{ 0.0f };
    std::atomic<float> curPitchRadS{ 0.0f };
    std::atomic<int64_t> lastImuRxNs{ 0 };
    std::atomic<int64_t> lastCamCallNs{ 0 };
    std::atomic<int64_t> lastGyroMotionNs{ 0 };
    std::atomic<int64_t> lastTritonNavNs{ 0 };
    std::atomic<int64_t> lastTritonRPadNs{ 0 };
    std::atomic<int32_t> observedSensMode{ 0 };
    std::atomic<int64_t> lastSensModeNs{ 0 };
    std::atomic<bool> isForeground{ true };

    // Per-camera frame timing & stick outer-rim acceleration state (owned by game aim thread)
    CamTimeSlot camTimes[kMaxCamTimeSlots]{};
    float stickAccelRamp = 0.0f;

    // Latest raw normalized right stick [-1, 1] captured in XInput / Triton snapshot
    std::atomic<float> rawStickX{ 0.0f };
    std::atomic<float> rawStickY{ 0.0f };
    // The right stick in the controller's own HID report (Triton), whatever reaches the game
    std::atomic<float> hidStickX{ 0.0f };
    std::atomic<float> hidStickY{ 0.0f };
    std::atomic<int64_t> hidStickNs{ 0 };
    StickStats stickStats{};
    std::atomic<uint8_t> cachedDisableLizard{ 1 };

    // Latest controller input states for activation & XInput bridge
    std::atomic<uint8_t> hidTouchMask{ 0 };
    std::atomic<uint8_t> hidLtHeld{ 0 };
    std::atomic<uint8_t> hidLbHeld{ 0 };
    std::atomic<uint8_t> hidRbHeld{ 0 };
    std::atomic<uint8_t> realXinputLtHeld{ 0 };
    std::atomic<uint8_t> realXinputLbHeld{ 0 };
    std::atomic<uint8_t> realXinputRbHeld{ 0 };
    std::atomic<int64_t> realXinputSeenNs{ 0 };
    std::atomic<uint8_t> xinputFallbackInUse{ 0 };

    // Latest synthesized XInput state from Triton
    std::mutex xinputMutex;
    XINPUT_GAMEPAD tritonGamepad{};
    DWORD tritonPacketNum = 1;
    std::atomic<bool> tritonConnected{ false };
    std::atomic<bool> tritonHardwarePresent{ false };
    std::atomic<bool> loggedXInputBridgeGet{ false };
    std::atomic<bool> loggedXInputBridgeCaps{ false };

    // Pending rumble request from XInputSetState -> HID thread
    std::atomic<uint32_t> pendingRumblePacked{ 0 };
    std::atomic<uint32_t> rumbleSeq{ 0 };

    // Processing state (owned exclusively by HID thread)
    Vec3 gravityVec{ 0.0f, 1.0f, 0.0f };
    Vec3 biasDps{ 0.0f, 0.0f, 0.0f };
    float filtYawDps = 0.0f;
    float filtPitchDps = 0.0f;

    uint32_t lastHandledCalibSeq = 0;
    uint32_t lastHandledResetSeq = 0;
    bool manualCalibActive = false;
    std::chrono::steady_clock::time_point manualCalibEnd{};
    Vec3 manualCalibSumDps{ 0.0f, 0.0f, 0.0f };
    uint32_t manualCalibSamples = 0;

    uint32_t lastTritonTimestamp = 0;
    uint8_t currentDeviceKind = DEV_NONE;
    std::chrono::steady_clock::time_point lastPacketTime{};
    std::chrono::steady_clock::time_point rateWindowStart{};
    uint32_t rateWindowPackets = 0;
};

SharedState g_st;

int64_t NowSteadyNs() {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(
               std::chrono::steady_clock::now().time_since_epoch())
        .count();
}

void AddAtomicFloat(std::atomic<float>& target, float delta) {
    float cur = target.load(std::memory_order_relaxed);
    while (!target.compare_exchange_weak(cur, cur + delta, std::memory_order_relaxed)) {
    }
}

void ApplyConfigToShared(const Config& cfg, GyroSharedMem* shm) {
    if (!shm) return;
    shm->enabled = cfg.enabled ? 1 : 0;
    shm->activation_mode = static_cast<uint8_t>(std::clamp(cfg.activationMode, 0, 7));
    shm->ads_always_active = cfg.adsAlwaysActive ? 1 : 0;
    shm->gyro_space = static_cast<uint8_t>(std::clamp(cfg.gyroSpace, 0, 2));
    shm->invert_x = cfg.invertX ? 1 : 0;
    shm->invert_y = cfg.invertY ? 1 : 0;
    shm->auto_calibrate = cfg.autoCalibrate ? 1 : 0;
    shm->block_stick_during_gyro = cfg.blockStickDuringGyro ? 1 : 0;
    shm->triton_xinput_bridge = cfg.tritonXInputBridge ? 1 : 0;
    shm->triton_disable_lizard = cfg.tritonDisableLizard ? 1 : 0;
    shm->replace_right_stick = cfg.replaceRightStick ? 1 : 0;
    shm->stick_curve = static_cast<uint8_t>(std::clamp(cfg.stickCurve, 0, 2));
    shm->stick_invert_y = cfg.stickInvertY ? 1 : 0;
    shm->hipfire_sens = std::clamp(cfg.hipfireSens, 0.1f, 12.0f);
    shm->ads_scale = std::clamp(cfg.adsScale, 0.05f, 3.0f);
    shm->scope_scale = std::clamp(cfg.scopeScale, 0.05f, 3.0f);
    shm->vert_ratio = std::clamp(cfg.vertRatio, 0.1f, 2.0f);
    shm->tightening_deg_s = std::clamp(cfg.tighteningDegS, 0.0f, 10.0f);
    shm->smoothing_ms = std::clamp(cfg.smoothingMs, 0.0f, 50.0f);
    shm->auto_cal_threshold = std::clamp(cfg.autoCalThreshold, 0.1f, 5.0f);
    shm->stick_sens_x = std::clamp(cfg.stickSensX, 30.0f, 720.0f);
    shm->stick_sens_y = std::clamp(cfg.stickSensY, 30.0f, 720.0f);
    shm->stick_deadzone = std::clamp(cfg.stickDeadzone, 0.0f, 0.45f);
    shm->stick_ads_scale = std::clamp(cfg.stickAdsScale, 0.05f, 2.0f);
    shm->stick_accel = std::clamp(cfg.stickAccel, 0.0f, 2.5f);
    g_st.cachedDisableLizard.store(shm->triton_disable_lizard, std::memory_order_relaxed);
    shm->config_seq += 1;
}

bool IsReadableMemory(const void* ptr, size_t size) {
    if (!ptr || size == 0) return false;
    MEMORY_BASIC_INFORMATION mbi{};
    if (VirtualQuery(ptr, &mbi, sizeof(mbi)) != sizeof(mbi)) return false;
    if (mbi.State != MEM_COMMIT) return false;
    constexpr DWORD kReadable = PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY |
                                PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
    if ((mbi.Protect & PAGE_GUARD) || (mbi.Protect & kReadable) == 0) return false;
    uintptr_t start = reinterpret_cast<uintptr_t>(ptr);
    uintptr_t end = reinterpret_cast<uintptr_t>(mbi.BaseAddress) + mbi.RegionSize;
    return start + size <= end;
}

bool IsGameForeground() {
    HWND fg = GetForegroundWindow();
    if (!fg) return true;
    DWORD fgPid = 0;
    GetWindowThreadProcessId(fg, &fgPid);
    return fgPid == GetCurrentProcessId();
}

void InitSharedMemory(const Config& initialConfig) {
    g_st.defaultConfig = initialConfig;
    g_st.mapHandle = CreateFileMappingW(
        INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE, 0, sizeof(GyroSharedMem), kGyroSharedName);
    if (!g_st.mapHandle) {
        SPDLOG_ERROR("[Gyro] CreateFileMappingW failed: {}", GetLastError());
        return;
    }
    void* view = MapViewOfFile(g_st.mapHandle, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(GyroSharedMem));
    if (!view) {
        SPDLOG_ERROR("[Gyro] MapViewOfFile failed: {}", GetLastError());
        CloseHandle(g_st.mapHandle);
        g_st.mapHandle = nullptr;
        return;
    }
    g_st.shm = reinterpret_cast<GyroSharedMem*>(view);
    std::memset(g_st.shm, 0, sizeof(GyroSharedMem));
    g_st.shm->magic = kGyroSharedMagic;
    g_st.shm->version = kGyroSharedVersion;
    g_st.shm->struct_size = sizeof(GyroSharedMem);
    g_st.shm->gravity_vec[1] = 1.0f;
    ApplyConfigToShared(initialConfig, g_st.shm);
    SPDLOG_INFO("[Gyro] Shared memory '{}' ready (size={} bytes, enabled={}, mode={})",
                "Local\\GRFSFix_GyroShared_v1", sizeof(GyroSharedMem),
                initialConfig.enabled, initialConfig.activationMode);
}

bool IsTritonPid(uint16_t pid) {
    return pid == kPidTritonUsb || pid == kPidTritonBle ||
           pid == kPidProteusDongle || pid == kPidNereidDongle;
}

uint8_t ClassifyDevice(uint16_t vid, uint16_t pid, uint16_t usagePage, uint16_t usage, bool isBtDs) {
    if (vid == kVidValve && IsTritonPid(pid)) {
        // Valve Triton vendor HID interface is UsagePage=0xFF00, Usage=0x0001
        if (usagePage == 0xFF00 && usage == 0x0001) {
            return DEV_STEAM_TRITON;
        }
        return DEV_NONE;
    }
    if (vid == kVidSony) {
        if (pid == kPidDualSense || pid == kPidDualSenseEdge) {
            if (usagePage == 0x0001 && (usage == 0x0005 || usage == 0x0004)) {
                return DEV_DUALSENSE;
            }
        }
        if (pid == kPidDs4V1 || pid == kPidDs4V2) {
            if (usagePage == 0x0001 && (usage == 0x0005 || usage == 0x0004)) {
                return DEV_DUALSHOCK4;
            }
        }
    }
    (void)isBtDs;
    return DEV_NONE;
}

// The kernel holds `ov` and `readBuf` while a read is pending, so a slot never moves (the worker
// keeps them by unique_ptr) and Close() waits the read out before anything is freed.
struct HidSlot {
    HidSlot() = default;
    HidSlot(const HidSlot&) = delete;
    HidSlot& operator=(const HidSlot&) = delete;
    ~HidSlot() { Close(); }

    HANDLE handle = INVALID_HANDLE_VALUE;
    HANDLE featureHandle = INVALID_HANDLE_VALUE; // Non-overlapped handle for HidD_SetFeature (no ReadFile contention)
    OVERLAPPED ov{};
    HANDLE eventHandle = nullptr;
    uint8_t readBuf[128]{};
    bool readPending = false;

    uint16_t vid = 0;
    uint16_t pid = 0;
    uint8_t kind = DEV_NONE;
    uint16_t inLen = 0;
    uint16_t outLen = 0;
    uint16_t featLen = 0;
    std::wstring path;
    std::string label;

    bool receivingData = false;
    bool activeTriton = false;
    bool loggedFeatureInit = false;
    uint32_t lastImuTimestamp = 0;
    std::chrono::steady_clock::time_point lastImuAdvanceTime{};
    std::chrono::steady_clock::time_point lastImuRetryTime{};
    std::chrono::steady_clock::time_point lastKeepalive{};
    std::chrono::steady_clock::time_point lastDataTime{};

    void Close() {
        if (handle != INVALID_HANDLE_VALUE) {
            if (readPending) {
                CancelIoEx(handle, &ov);
                DWORD ignored = 0;
                GetOverlappedResult(handle, &ov, &ignored, TRUE); // until the kernel lets go of ov/readBuf
            }
            CloseHandle(handle);
            handle = INVALID_HANDLE_VALUE;
        }
        if (featureHandle != INVALID_HANDLE_VALUE) {
            CloseHandle(featureHandle);
            featureHandle = INVALID_HANDLE_VALUE;
        }
        if (eventHandle) {
            CloseHandle(eventHandle);
            eventHandle = nullptr;
        }
        readPending = false;
        receivingData = false;
        activeTriton = false;
        lastImuTimestamp = 0;
    }
};

bool SendTritonSingleSetting(HANDLE h, ULONG reportBytes, uint8_t setting, uint16_t value) {
    uint8_t buf[65]{};
    auto* pkt = reinterpret_cast<TritonFeaturePacket*>(buf);
    pkt->reportId = 0x01;
    pkt->type = kTritonSetSettingsValues;
    pkt->length = static_cast<uint8_t>(sizeof(TritonFeatureSetting));
    pkt->settings[0].settingNum = setting;
    pkt->settings[0].settingValue = value;
    return HidD_SetFeature(h, buf, reportBytes) == TRUE;
}

bool SendTritonFeatureModeHandle(HANDLE h, uint16_t featLen, bool enableSensors, bool disableLizard, DWORD* outErr = nullptr) {
    if (h == INVALID_HANDLE_VALUE) return false;
    uint8_t buf[65]{};
    auto* pkt = reinterpret_cast<TritonFeaturePacket*>(buf);
    pkt->reportId = 0x01;
    pkt->type = kTritonSetSettingsValues;
    pkt->length = static_cast<uint8_t>(2 * sizeof(TritonFeatureSetting));
    pkt->settings[0].settingNum = kTritonSettingLizardMode;
    pkt->settings[0].settingValue = disableLizard ? kTritonLizardOff : kTritonLizardOn;
    pkt->settings[1].settingNum = kTritonSettingImuMode;
    pkt->settings[1].settingValue = enableSensors ? kTritonGyroRawAccelAndGyro : 0;

    ULONG reportBytes = std::clamp<ULONG>(featLen ? featLen : 64u, 64u, 65u);
    if (HidD_SetFeature(h, buf, reportBytes) == TRUE) {
        if (outErr) *outErr = ERROR_SUCCESS;
        return true;
    }

    // Fallback: send Lizard and IMU settings as separate 1-setting (length = 3) reports
    bool ok1 = SendTritonSingleSetting(h, reportBytes, kTritonSettingLizardMode, disableLizard ? kTritonLizardOff : kTritonLizardOn);
    DWORD err = ok1 ? ERROR_SUCCESS : GetLastError();
    bool ok2 = SendTritonSingleSetting(h, reportBytes, kTritonSettingImuMode, enableSensors ? kTritonGyroRawAccelAndGyro : 0);
    if (!ok2 && err == ERROR_SUCCESS) err = GetLastError();
    if (outErr) *outErr = err;
    return ok1 && ok2;
}

bool IsTritonDonglePid(uint16_t pid) {
    return pid == kPidProteusDongle || pid == kPidNereidDongle;
}

bool SendTritonFeatureMode(HidSlot& slot, bool enableSensors, bool disableLizard) {
    if (slot.kind != DEV_STEAM_TRITON) return false;
    HANDLE fh = (slot.featureHandle != INVALID_HANDLE_VALUE) ? slot.featureHandle : slot.handle;
    if (fh == INVALID_HANDLE_VALUE) return false;
    DWORD err = ERROR_SUCCESS;
    ULONG reportBytes = std::clamp<ULONG>(slot.featLen ? slot.featLen : 64u, 64u, 65u);
    bool ok = SendTritonFeatureModeHandle(fh, slot.featLen, enableSensors, disableLizard, &err);
    if (ok) {
        slot.activeTriton = true;
        if (!slot.loggedFeatureInit) {
            slot.loggedFeatureInit = true;
            SPDLOG_INFO("[Gyro] Triton SetFeature (PID={:04X} lizardOff={}, imu={}, bytes={}, dedicatedHandle={}) -> ok=true",
                        slot.pid, disableLizard, enableSensors, reportBytes, slot.featureHandle != INVALID_HANDLE_VALUE);
        }
    } else if (!IsTritonDonglePid(slot.pid) || slot.receivingData) {
        if (!slot.loggedFeatureInit) {
            slot.loggedFeatureInit = true;
            SPDLOG_WARN("[Gyro] Triton SetFeature (PID={:04X} lizardOff={}, imu={}, bytes={}) -> ok=false err={}",
                        slot.pid, disableLizard, enableSensors, reportBytes, err);
        }
    }
    return ok;
}

bool SendTritonRumble(HidSlot& slot, uint16_t leftSpeed, uint16_t rightSpeed) {
    if (slot.handle == INVALID_HANDLE_VALUE || slot.kind != DEV_STEAM_TRITON) return false;
    uint8_t buf[65]{};
    auto* msg = reinterpret_cast<TritonRumblePacket*>(buf);
    msg->reportId = kTritonReportOutRumble;
    msg->rumbleType = 0;
    msg->intensity = 0;
    msg->leftSpeed = leftSpeed;
    msg->leftGain = 0;
    msg->rightSpeed = rightSpeed;
    msg->rightGain = 0;

    DWORD outBytes = std::max<DWORD>(10, std::min<DWORD>(slot.outLen ? slot.outLen : 64, 65));
    OVERLAPPED ov{};
    ov.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    DWORD written = 0;
    BOOL ok = WriteFile(slot.handle, buf, outBytes, &written, &ov);
    if (!ok && GetLastError() == ERROR_IO_PENDING) {
        WaitForSingleObject(ov.hEvent, 15);
    }
    if (ov.hEvent) CloseHandle(ov.hEvent);
    return true;
}

bool ProbeTritonHardwarePresent() {
    GUID hidGuid{};
    HidD_GetHidGuid(&hidGuid);

    HDEVINFO devInfo = SetupDiGetClassDevsW(&hidGuid, nullptr, nullptr, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
    if (devInfo == INVALID_HANDLE_VALUE) return false;

    SP_DEVICE_INTERFACE_DATA ifData{};
    ifData.cbSize = sizeof(ifData);
    bool found = false;

    for (DWORD idx = 0; !found && SetupDiEnumDeviceInterfaces(devInfo, nullptr, &hidGuid, idx, &ifData); ++idx) {
        DWORD reqSize = 0;
        SetupDiGetDeviceInterfaceDetailW(devInfo, &ifData, nullptr, 0, &reqSize, nullptr);
        if (reqSize == 0 || reqSize > 4096) continue;

        std::vector<uint8_t> detailBuf(reqSize);
        auto* detail = reinterpret_cast<SP_DEVICE_INTERFACE_DETAIL_DATA_W*>(detailBuf.data());
        detail->cbSize = sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W);
        if (!SetupDiGetDeviceInterfaceDetailW(devInfo, &ifData, detail, reqSize, nullptr, nullptr)) continue;

        HANDLE h = CreateFileW(
            detail->DevicePath,
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            nullptr,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            nullptr);
        if (h == INVALID_HANDLE_VALUE) {
            h = CreateFileW(
                detail->DevicePath,
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                nullptr,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                nullptr);
        }
        if (h == INVALID_HANDLE_VALUE) continue;

        HIDD_ATTRIBUTES attrs{};
        attrs.Size = sizeof(attrs);
        PHIDP_PREPARSED_DATA preparsed = nullptr;
        HIDP_CAPS caps{};

        if (HidD_GetAttributes(h, &attrs) &&
            HidD_GetPreparsedData(h, &preparsed) &&
            HidP_GetCaps(preparsed, &caps) == HIDP_STATUS_SUCCESS)
        {
            if (attrs.VendorID == kVidValve && IsTritonPid(attrs.ProductID) &&
                caps.UsagePage == 0xFF00 && caps.Usage == 0x0001)
            {
                found = true;
            }
        }
        if (preparsed) HidD_FreePreparsedData(preparsed);
        CloseHandle(h);
    }

    SetupDiDestroyDeviceInfoList(devInfo);
    return found;
}

void EnumerateAndOpenNewSlots(std::vector<std::unique_ptr<HidSlot>>& slots) {
    GUID hidGuid{};
    HidD_GetHidGuid(&hidGuid);

    HDEVINFO devInfo = SetupDiGetClassDevsW(&hidGuid, nullptr, nullptr, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
    if (devInfo == INVALID_HANDLE_VALUE) return;

    SP_DEVICE_INTERFACE_DATA ifData{};
    ifData.cbSize = sizeof(ifData);

    for (DWORD idx = 0; SetupDiEnumDeviceInterfaces(devInfo, nullptr, &hidGuid, idx, &ifData); ++idx) {
        DWORD reqSize = 0;
        SetupDiGetDeviceInterfaceDetailW(devInfo, &ifData, nullptr, 0, &reqSize, nullptr);
        if (reqSize == 0 || reqSize > 4096) continue;

        std::vector<uint8_t> detailBuf(reqSize);
        auto* detail = reinterpret_cast<SP_DEVICE_INTERFACE_DETAIL_DATA_W*>(detailBuf.data());
        detail->cbSize = sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W);
        if (!SetupDiGetDeviceInterfaceDetailW(devInfo, &ifData, detail, reqSize, nullptr, nullptr)) continue;

        std::wstring path(detail->DevicePath);
        bool alreadyOpen = false;
        for (const auto& s : slots) {
            if (_wcsicmp(s->path.c_str(), path.c_str()) == 0) {
                alreadyOpen = true;
                break;
            }
        }
        if (alreadyOpen) continue;

        HANDLE h = CreateFileW(
            path.c_str(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            nullptr,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            nullptr);
        if (h == INVALID_HANDLE_VALUE) {
            h = CreateFileW(
                path.c_str(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                nullptr,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                nullptr);
        }
        if (h == INVALID_HANDLE_VALUE) continue;

        HIDD_ATTRIBUTES attrs{};
        attrs.Size = sizeof(attrs);
        PHIDP_PREPARSED_DATA preparsed = nullptr;
        HIDP_CAPS caps{};

        if (!HidD_GetAttributes(h, &attrs) ||
            !HidD_GetPreparsedData(h, &preparsed) ||
            HidP_GetCaps(preparsed, &caps) != HIDP_STATUS_SUCCESS) {
            if (preparsed) HidD_FreePreparsedData(preparsed);
            CloseHandle(h);
            continue;
        }
        HidD_FreePreparsedData(preparsed);

        uint8_t kind = ClassifyDevice(attrs.VendorID, attrs.ProductID, caps.UsagePage, caps.Usage, false);
        if (kind == DEV_NONE || caps.InputReportByteLength == 0 || caps.InputReportByteLength > 128) {
            CloseHandle(h);
            continue;
        }

        auto slot = std::make_unique<HidSlot>();
        HidD_SetNumInputBuffers(h, 64);
        slot->handle = h;
        slot->eventHandle = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        slot->vid = attrs.VendorID;
        slot->pid = attrs.ProductID;
        slot->kind = kind;
        slot->inLen = caps.InputReportByteLength;
        slot->outLen = caps.OutputReportByteLength;
        slot->featLen = caps.FeatureReportByteLength;
        slot->path = std::move(path);

        if (kind == DEV_STEAM_TRITON) {
            g_st.tritonHardwarePresent.store(true, std::memory_order_release);
            if (attrs.ProductID == kPidProteusDongle) slot->label = "Steam Controller 2026 (Triton Proteus)";
            else if (attrs.ProductID == kPidNereidDongle) slot->label = "Steam Controller 2026 (Triton Nereid)";
            else if (attrs.ProductID == kPidTritonBle) slot->label = "Steam Controller 2026 (Triton BLE)";
            else slot->label = "Steam Controller 2026 (Triton USB)";

            // Open a dedicated non-overlapped handle for synchronous HidD_SetFeature so it never races overlapped ReadFile.
            HANDLE fh = CreateFileW(
                slot->path.c_str(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                nullptr,
                OPEN_EXISTING,
                0,
                nullptr);
            if (fh == INVALID_HANDLE_VALUE) {
                fh = CreateFileW(
                    slot->path.c_str(),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    nullptr,
                    OPEN_EXISTING,
                    0,
                    nullptr);
            }
            slot->featureHandle = fh;

            bool disableLizard = !g_st.shm || g_st.shm->triton_disable_lizard != 0;
            if (SendTritonFeatureMode(*slot, true, disableLizard)) {
                slot->lastKeepalive = std::chrono::steady_clock::now();
            }
        } else if (kind == DEV_DUALSENSE) {
            slot->label = (attrs.ProductID == kPidDualSenseEdge) ? "Sony DualSense Edge" : "Sony DualSense";
        } else {
            slot->label = "Sony DualShock 4";
        }

        SPDLOG_INFO("[Gyro] Opened HID device '{}' (VID={:04X} PID={:04X} in={} out={} feat={})",
                    slot->label, slot->vid, slot->pid, slot->inLen, slot->outLen, slot->featLen);
        slots.push_back(std::move(slot));
    }

    SetupDiDestroyDeviceInfoList(devInfo);
}

bool ComputeActivationNow() {
    const GyroSharedMem* shm = g_st.shm;
    if (!shm || !shm->enabled || shm->overlay_open) return false;
    if (!g_st.isForeground.load(std::memory_order_relaxed)) return false;

    const bool ltHeld = (g_st.hidLtHeld.load(std::memory_order_relaxed) != 0) ||
                        (g_st.realXinputLtHeld.load(std::memory_order_relaxed) != 0);
    const bool lbHeld = (g_st.hidLbHeld.load(std::memory_order_relaxed) != 0) ||
                        (g_st.realXinputLbHeld.load(std::memory_order_relaxed) != 0);
    const bool rbHeld = (g_st.hidRbHeld.load(std::memory_order_relaxed) != 0) ||
                        (g_st.realXinputRbHeld.load(std::memory_order_relaxed) != 0);
    const uint8_t tmask = g_st.hidTouchMask.load(std::memory_order_relaxed);

    if (shm->ads_always_active && ltHeld) {
        return true;
    }

    switch (shm->activation_mode) {
    case ACT_ALWAYS_ON:       return true;
    case ACT_ADS_LT:          return ltHeld;
    case ACT_HOLD_LB:         return lbHeld;
    case ACT_HOLD_RB:         return rbHeld;
    case ACT_TOUCH_RSTICK:    return (tmask & 0x01u) != 0;
    case ACT_TOUCH_RPAD:      return (tmask & 0x02u) != 0;
    case ACT_TOUCH_ANY_RIGHT: return (tmask & 0x03u) != 0;
    case ACT_TOUCH_GRIP_AUX:  return (tmask & 0x30u) != 0;
    default:                  return false;
    }
}

bool SyncTelemetryAndUiCommands(const char* devLabel, uint8_t devKind) {
    GyroSharedMem* shm = g_st.shm;
    if (!shm) return false;

    if (shm->reset_req_seq != g_st.lastHandledResetSeq) {
        g_st.lastHandledResetSeq = shm->reset_req_seq;
        ApplyConfigToShared(g_st.defaultConfig, shm);
        SPDLOG_INFO("[Gyro] Reset config to INI/recommended defaults via F5 UI");
    }
    if (shm->calibrate_req_seq != g_st.lastHandledCalibSeq) {
        g_st.lastHandledCalibSeq = shm->calibrate_req_seq;
        g_st.manualCalibActive = true;
        g_st.manualCalibEnd = std::chrono::steady_clock::now() + std::chrono::milliseconds(500);
        g_st.manualCalibSumDps = { 0.0f, 0.0f, 0.0f };
        g_st.manualCalibSamples = 0;
        shm->calib_state = CALIB_SAMPLING;
    }

    const bool activeNow = ComputeActivationNow() && !g_st.manualCalibActive;
    shm->connected = 1;
    shm->device_kind = devKind;
    shm->hook_attached = g_st.aiHookAttached.load(std::memory_order_relaxed) ? 1 : 0;
    shm->gyro_currently_active = activeNow ? 1 : 0;
    shm->active_touch_mask = g_st.hidTouchMask.load(std::memory_order_relaxed);
    shm->ads_lt_held = (g_st.hidLtHeld.load(std::memory_order_relaxed) || g_st.realXinputLtHeld.load(std::memory_order_relaxed)) ? 1 : 0;
    shm->lb_held = (g_st.hidLbHeld.load(std::memory_order_relaxed) || g_st.realXinputLbHeld.load(std::memory_order_relaxed)) ? 1 : 0;
    shm->rb_held = (g_st.hidRbHeld.load(std::memory_order_relaxed) || g_st.realXinputRbHeld.load(std::memory_order_relaxed)) ? 1 : 0;
    const uint8_t xiFallback = g_st.xinputFallbackInUse.load(std::memory_order_relaxed);
    shm->xinput_fallback_active = xiFallback;
    uint8_t sup = 0;
    if (xiFallback != 0 && shm->triton_disable_lizard != 0) {
        const int64_t nowNs = NowSteadyNs();
        const int64_t navNs = g_st.lastTritonNavNs.load(std::memory_order_relaxed);
        const int64_t rpadNs = g_st.lastTritonRPadNs.load(std::memory_order_relaxed);
        if (navNs > 0 && nowNs >= navNs && (nowNs - navNs) < 250'000'000LL) sup |= 0x01u;
        if (rpadNs > 0 && nowNs >= rpadNs && (nowNs - rpadNs) < 180'000'000LL) sup |= 0x02u;
    }
    shm->triton_nav_suppress = sup;
    if (devLabel) {
        std::strncpy(shm->device_name, devLabel, sizeof(shm->device_name) - 1);
        shm->device_name[sizeof(shm->device_name) - 1] = '\0';
    }
    return activeNow;
}

void ProcessImuSample(Vec3 gyroRadS, Vec3 accelMs2, float dtSec, const char* devLabel, uint8_t devKind) {
    GyroSharedMem* shm = g_st.shm;
    if (!shm) return;

    dtSec = std::clamp(dtSec, 0.0005f, 0.05f);
    const bool activeNow = SyncTelemetryAndUiCommands(devLabel, devKind);

    Vec3 rawDps{ gyroRadS.x * kRadToDeg, gyroRadS.y * kRadToDeg, gyroRadS.z * kRadToDeg };
    shm->raw_dps[0] = rawDps.x;
    shm->raw_dps[1] = rawDps.y;
    shm->raw_dps[2] = rawDps.z;

    // Update calibration (manual 0.5s or gentle auto-stillness)
    if (g_st.manualCalibActive) {
        g_st.manualCalibSumDps.x += rawDps.x;
        g_st.manualCalibSumDps.y += rawDps.y;
        g_st.manualCalibSumDps.z += rawDps.z;
        g_st.manualCalibSamples++;
        if (std::chrono::steady_clock::now() >= g_st.manualCalibEnd && g_st.manualCalibSamples > 0) {
            float inv = 1.0f / static_cast<float>(g_st.manualCalibSamples);
            g_st.biasDps = {
                g_st.manualCalibSumDps.x * inv,
                g_st.manualCalibSumDps.y * inv,
                g_st.manualCalibSumDps.z * inv
            };
            g_st.manualCalibActive = false;
            shm->calib_state = CALIB_READY;
            SPDLOG_INFO("[Gyro] Manual bias calibrated ({} samples): ({:.3f}, {:.3f}, {:.3f}) deg/s",
                        g_st.manualCalibSamples, g_st.biasDps.x, g_st.biasDps.y, g_st.biasDps.z);
        }
    } else if (shm->auto_calibrate) {
        Vec3 corrTmp{ rawDps.x - g_st.biasDps.x, rawDps.y - g_st.biasDps.y, rawDps.z - g_st.biasDps.z };
        float thr = std::max(0.1f, shm->auto_cal_threshold);
        if (Length(corrTmp) < thr && std::fabs(Length(accelMs2) - kStdGravity) < 1.8f) {
            float beta = std::min(0.05f, dtSec * 0.4f);
            g_st.biasDps.x += (rawDps.x - g_st.biasDps.x) * beta;
            g_st.biasDps.y += (rawDps.y - g_st.biasDps.y) * beta;
            g_st.biasDps.z += (rawDps.z - g_st.biasDps.z) * beta;
            if (shm->calib_state == CALIB_IDLE) shm->calib_state = CALIB_READY;
        }
    }

    shm->bias_dps[0] = g_st.biasDps.x;
    shm->bias_dps[1] = g_st.biasDps.y;
    shm->bias_dps[2] = g_st.biasDps.z;

    Vec3 gyroCorrRad{
        (rawDps.x - g_st.biasDps.x) * kDegToRad,
        (rawDps.y - g_st.biasDps.y) * kDegToRad,
        (rawDps.z - g_st.biasDps.z) * kDegToRad
    };

    // Gravity estimation for Player Space (rotate g opposite to gyro, fuse near 1G accel)
    Vec3 dG = Cross(g_st.gravityVec, gyroCorrRad);
    g_st.gravityVec.x += dG.x * dtSec;
    g_st.gravityVec.y += dG.y * dtSec;
    g_st.gravityVec.z += dG.z * dtSec;
    float accMag = Length(accelMs2);
    if (accMag > 2.0f) {
        Vec3 accUp{ accelMs2.x / accMag, accelMs2.y / accMag, accelMs2.z / accMag };
        float trust = (std::fabs(accMag - kStdGravity) < 2.2f) ? std::min(0.12f, dtSec * 2.5f) : std::min(0.01f, dtSec * 0.25f);
        g_st.gravityVec.x += (accUp.x - g_st.gravityVec.x) * trust;
        g_st.gravityVec.y += (accUp.y - g_st.gravityVec.y) * trust;
        g_st.gravityVec.z += (accUp.z - g_st.gravityVec.z) * trust;
    }
    g_st.gravityVec = NormalizeOr(g_st.gravityVec, { 0.0f, 1.0f, 0.0f });
    shm->gravity_vec[0] = g_st.gravityVec.x;
    shm->gravity_vec[1] = g_st.gravityVec.y;
    shm->gravity_vec[2] = g_st.gravityVec.z;

    // Project into chosen Gyro Space (deg/s)
    Vec3 corrDps{ gyroCorrRad.x * kRadToDeg, gyroCorrRad.y * kRadToDeg, gyroCorrRad.z * kRadToDeg };
    float yawDps = 0.0f;
    float pitchDps = corrDps.x;
    switch (shm->gyro_space) {
    case SPACE_LOCAL_YAW:
        yawDps = corrDps.y;
        break;
    case SPACE_LOCAL_ROLL:
        yawDps = corrDps.z;
        break;
    case SPACE_PLAYER_GRAVITY:
    default:
        yawDps = Dot(corrDps, g_st.gravityVec);
        break;
    }

    // Gyro4All jitter tightening (smooth power ramp inside deadzone threshold)
    float tight = std::max(0.0f, shm->tightening_deg_s);
    if (tight > 0.01f) {
        float speed = std::sqrt(yawDps * yawDps + pitchDps * pitchDps);
        if (speed < tight) {
            float scale = speed / tight;
            yawDps *= scale;
            pitchDps *= scale;
        }
    }

    // Exponential smoothing (enforce >= 3.0 ms anti-aliasing floor when resampled at frame rate)
    float tauSec = std::max(3.0f, shm->smoothing_ms) * 0.001f;
    float alpha = dtSec / (tauSec + dtSec);
    g_st.filtYawDps += (yawDps - g_st.filtYawDps) * alpha;
    g_st.filtPitchDps += (pitchDps - g_st.filtPitchDps) * alpha;

    shm->filtered_dps[0] = activeNow ? g_st.filtYawDps : 0.0f;
    shm->filtered_dps[1] = activeNow ? g_st.filtPitchDps : 0.0f;
    shm->total_reports += 1;

    // Always publish filtered gyro angular velocity + arrival timestamp so LT/touch activation
    // transitions are instantaneous even on the exact packet where activation begins.
    g_st.curYawRadS.store(g_st.filtYawDps * kDegToRad, std::memory_order_relaxed);
    g_st.curPitchRadS.store(g_st.filtPitchDps * kDegToRad, std::memory_order_relaxed);
    g_st.lastImuRxNs.store(NowSteadyNs(), std::memory_order_release);
}

void UpdateTritonGamepadSnapshot(const TritonStateNoQuat& r) {
    XINPUT_GAMEPAD gp{};
    uint32_t b = r.buttons;
    if (b & kTritonBtnDpadUp)    gp.wButtons |= XINPUT_GAMEPAD_DPAD_UP;
    if (b & kTritonBtnDpadDown)  gp.wButtons |= XINPUT_GAMEPAD_DPAD_DOWN;
    if (b & kTritonBtnDpadLeft)  gp.wButtons |= XINPUT_GAMEPAD_DPAD_LEFT;
    if (b & kTritonBtnDpadRight) gp.wButtons |= XINPUT_GAMEPAD_DPAD_RIGHT;
    if (b & kTritonBtnView)      gp.wButtons |= XINPUT_GAMEPAD_START;
    if (b & kTritonBtnMenu)      gp.wButtons |= XINPUT_GAMEPAD_BACK;
    if (b & kTritonBtnL3)        gp.wButtons |= XINPUT_GAMEPAD_LEFT_THUMB;
    if (b & kTritonBtnR3)        gp.wButtons |= XINPUT_GAMEPAD_RIGHT_THUMB;
    if (b & kTritonBtnLB)        gp.wButtons |= XINPUT_GAMEPAD_LEFT_SHOULDER;
    if (b & kTritonBtnRB)        gp.wButtons |= XINPUT_GAMEPAD_RIGHT_SHOULDER;
    if (b & kTritonBtnA)         gp.wButtons |= XINPUT_GAMEPAD_A;
    if (b & kTritonBtnB)         gp.wButtons |= XINPUT_GAMEPAD_B;
    if (b & kTritonBtnX)         gp.wButtons |= XINPUT_GAMEPAD_X;
    if (b & kTritonBtnY)         gp.wButtons |= XINPUT_GAMEPAD_Y;

    gp.bLeftTrigger  = ClampTriggerByte(r.sTriggerLeft);
    gp.bRightTrigger = ClampTriggerByte(r.sTriggerRight);
    gp.sThumbLX = r.sLeftStickX;
    gp.sThumbLY = r.sLeftStickY;
    gp.sThumbRX = r.sRightStickX;
    gp.sThumbRY = r.sRightStickY;

    constexpr WORD kTritonNavMask = XINPUT_GAMEPAD_DPAD_UP | XINPUT_GAMEPAD_DPAD_DOWN |
        XINPUT_GAMEPAD_DPAD_LEFT | XINPUT_GAMEPAD_DPAD_RIGHT |
        XINPUT_GAMEPAD_A | XINPUT_GAMEPAD_B | XINPUT_GAMEPAD_X | XINPUT_GAMEPAD_Y |
        XINPUT_GAMEPAD_START | XINPUT_GAMEPAD_BACK;
    if ((gp.wButtons & kTritonNavMask) != 0 ||
        std::abs(static_cast<int32_t>(gp.sThumbLX)) > 7000 ||
        std::abs(static_cast<int32_t>(gp.sThumbLY)) > 7000)
    {
        g_st.lastTritonNavNs.store(NowSteadyNs(), std::memory_order_relaxed);
    }
    if ((r.buttons & kTritonTouchRPad) != 0) {
        g_st.lastTritonRPadNs.store(NowSteadyNs(), std::memory_order_relaxed);
    }

    std::lock_guard<std::mutex> lock(g_st.xinputMutex);
    g_st.tritonGamepad = gp;
    g_st.tritonPacketNum++;
    g_st.tritonConnected.store(true, std::memory_order_release);

    if (g_st.xinputFallbackInUse.load(std::memory_order_relaxed) != 0) {
        g_st.rawStickX.store(std::clamp(static_cast<float>(gp.sThumbRX) / 32768.0f, -1.0f, 1.0f), std::memory_order_relaxed);
        g_st.rawStickY.store(std::clamp(static_cast<float>(gp.sThumbRY) / 32768.0f, -1.0f, 1.0f), std::memory_order_relaxed);
    }
    g_st.hidStickX.store(std::clamp(static_cast<float>(gp.sThumbRX) / 32768.0f, -1.0f, 1.0f), std::memory_order_relaxed);
    g_st.hidStickY.store(std::clamp(static_cast<float>(gp.sThumbRY) / 32768.0f, -1.0f, 1.0f), std::memory_order_relaxed);
    g_st.hidStickNs.store(NowSteadyNs(), std::memory_order_release);
}

void HandleInputReport(HidSlot& slot, const uint8_t* data, DWORD len) {
    auto now = std::chrono::steady_clock::now();

    if (slot.kind == DEV_STEAM_TRITON) {
        if (len < 1 + sizeof(TritonStateNoQuat)) return;
        uint8_t id = data[0];
        if (id != kTritonReportState && id != kTritonReportStateBle) return;

        TritonStateNoQuat rep{};
        std::memcpy(&rep, data + 1, sizeof(rep));

        const bool wasReceiving = slot.receivingData;
        slot.receivingData = true;
        slot.lastDataTime = now;
        g_st.lastPacketTime = now;
        if (!wasReceiving && !g_st.shuttingDown.load(std::memory_order_acquire)) {
            bool curDisableLizard = !g_st.shm || g_st.shm->triton_disable_lizard != 0;
            SPDLOG_INFO("[Gyro] Triton active wireless stream detected on '{}' (seq={})", slot.label, rep.seq_num);
            SendTritonFeatureMode(slot, true, curDisableLizard);
            slot.lastKeepalive = now;
            slot.lastImuRetryTime = now;
        }

        // Capacitive touch bitmask -> compact 6-bit mask
        uint8_t tm = 0;
        if (rep.buttons & kTritonTouchRStick) tm |= 0x01u;
        if (rep.buttons & kTritonTouchRPad)   tm |= 0x02u;
        if (rep.buttons & kTritonTouchLStick) tm |= 0x04u;
        if (rep.buttons & kTritonTouchLPad)   tm |= 0x08u;
        if (rep.buttons & kTritonTouchRAux)   tm |= 0x10u;
        if (rep.buttons & kTritonTouchLAux)   tm |= 0x20u;
        g_st.hidTouchMask.store(tm, std::memory_order_relaxed);

        // OR analog trigger travel and digital full-pull switch (bit 27 = 0x08000000)
        uint8_t lt = (ClampTriggerByte(rep.sTriggerLeft) > 64 || (rep.buttons & 0x08000000u) != 0) ? 1 : 0;
        g_st.hidLtHeld.store(lt, std::memory_order_relaxed);
        g_st.hidLbHeld.store((rep.buttons & kTritonBtnLB) ? 1 : 0, std::memory_order_relaxed);
        g_st.hidRbHeld.store((rep.buttons & kTritonBtnRB) ? 1 : 0, std::memory_order_relaxed);

        UpdateTritonGamepadSnapshot(rep);

        if (rep.imu.timestamp == slot.lastImuTimestamp) {
            SyncTelemetryAndUiCommands(slot.label.c_str(), DEV_STEAM_TRITON);
            return;
        }
        uint32_t deltaUs = (slot.lastImuTimestamp == 0)
                               ? kTritonSensorIntervalUs
                               : (rep.imu.timestamp - slot.lastImuTimestamp);
        if (deltaUs == 0 || deltaUs > 100000) deltaUs = kTritonSensorIntervalUs;
        slot.lastImuTimestamp = rep.imu.timestamp;
        slot.lastImuAdvanceTime = now;
        g_st.lastTritonTimestamp = rep.imu.timestamp;
        float dtSec = static_cast<float>(deltaUs) * 1e-6f;

        constexpr float kGyroScale  = (1.0f / 32768.0f) * (2000.0f * kDegToRad);
        constexpr float kAccelScale = (1.0f / 32768.0f) * 2.0f * kStdGravity;
        Vec3 gyroRadS{
            rep.imu.sGyroX * kGyroScale,
            rep.imu.sGyroZ * kGyroScale,
            -rep.imu.sGyroY * kGyroScale
        };
        Vec3 accelMs2{
            rep.imu.sAccelX * kAccelScale,
            rep.imu.sAccelZ * kAccelScale,
            -rep.imu.sAccelY * kAccelScale
        };
        ProcessImuSample(gyroRadS, accelMs2, dtSec, slot.label.c_str(), DEV_STEAM_TRITON);
    } else if (slot.kind == DEV_DUALSENSE) {
        size_t off = 0;
        if (data[0] == 0x01 && len >= 35) off = 1;
        else if (data[0] == 0x31 && len >= 36) off = 2;
        else return;

        slot.receivingData = true;
        slot.lastDataTime = now;
        g_st.lastPacketTime = now;

        g_st.hidLtHeld.store(data[off + 4] > 64 ? 1 : 0, std::memory_order_relaxed);
        g_st.hidLbHeld.store((data[off + 8] & 0x01) ? 1 : 0, std::memory_order_relaxed);
        g_st.hidRbHeld.store((data[off + 8] & 0x02) ? 1 : 0, std::memory_order_relaxed);
        uint8_t touchByte = (len > off + 33) ? data[off + 32] : 0x80;
        g_st.hidTouchMask.store((touchByte & 0x80) == 0 ? 0x02u : 0x00u, std::memory_order_relaxed);

        constexpr float kSonyGyro = (1.0f / 32768.0f) * (2000.0f * kDegToRad);
        constexpr float kSonyAcc  = (1.0f / 8192.0f) * kStdGravity;
        Vec3 gyroRadS{
            ReadI16LE(&data[off + 15]) * kSonyGyro,
            ReadI16LE(&data[off + 17]) * kSonyGyro,
            ReadI16LE(&data[off + 19]) * kSonyGyro
        };
        Vec3 accelMs2{
            ReadI16LE(&data[off + 21]) * kSonyAcc,
            ReadI16LE(&data[off + 23]) * kSonyAcc,
            ReadI16LE(&data[off + 25]) * kSonyAcc
        };
        ProcessImuSample(gyroRadS, accelMs2, 0.004f, slot.label.c_str(), DEV_DUALSENSE);
    } else if (slot.kind == DEV_DUALSHOCK4) {
        size_t off = 0;
        if (data[0] == 0x01 && len >= 32) off = 1;
        else if (data[0] == 0x11 && len >= 34) off = 3;
        else return;

        slot.receivingData = true;
        slot.lastDataTime = now;
        g_st.lastPacketTime = now;

        g_st.hidLtHeld.store(data[off + 7] > 64 ? 1 : 0, std::memory_order_relaxed);
        g_st.hidLbHeld.store((data[off + 5] & 0x01) ? 1 : 0, std::memory_order_relaxed);
        g_st.hidRbHeld.store((data[off + 5] & 0x02) ? 1 : 0, std::memory_order_relaxed);
        uint8_t touchByte = (len > off + 35) ? data[off + 34] : 0x80;
        g_st.hidTouchMask.store((touchByte & 0x80) == 0 ? 0x02u : 0x00u, std::memory_order_relaxed);

        constexpr float kSonyGyro = (1.0f / 32768.0f) * (2000.0f * kDegToRad);
        constexpr float kSonyAcc  = (1.0f / 8192.0f) * kStdGravity;
        Vec3 gyroRadS{
            ReadI16LE(&data[off + 12]) * kSonyGyro,
            ReadI16LE(&data[off + 14]) * kSonyGyro,
            ReadI16LE(&data[off + 16]) * kSonyGyro
        };
        Vec3 accelMs2{
            ReadI16LE(&data[off + 18]) * kSonyAcc,
            ReadI16LE(&data[off + 20]) * kSonyAcc,
            ReadI16LE(&data[off + 22]) * kSonyAcc
        };
        ProcessImuSample(gyroRadS, accelMs2, 0.004f, slot.label.c_str(), DEV_DUALSHOCK4);
    }

    // Packet rate window (update once per second)
    g_st.rateWindowPackets++;
    auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(now - g_st.rateWindowStart).count();
    if (elapsedMs >= 1000 && g_st.shm) {
        g_st.shm->report_rate_hz = static_cast<uint32_t>((g_st.rateWindowPackets * 1000) / static_cast<uint64_t>(elapsedMs));
        g_st.rateWindowPackets = 0;
        g_st.rateWindowStart = now;
    }
}

// The right stick as the player holds it: the Triton's own HID report while it streams, else what
// XInput gave the game. The HID report holds the stick whatever reaches the game: our XInput
// bridge, Steam Input's virtual pad, or, for a game Steam didn't start, Steam's desktop
// configuration, which can turn the stick into mouse movement (XInput then has no stick at all).
bool CurrentRightStick(float& rx, float& ry) {
    const int64_t hidNs = g_st.hidStickNs.load(std::memory_order_acquire);
    const int64_t now = NowSteadyNs();
    if (hidNs > 0 && now >= hidNs && (now - hidNs) < 100'000'000LL) {
        rx = g_st.hidStickX.load(std::memory_order_relaxed);
        ry = g_st.hidStickY.load(std::memory_order_relaxed);
        return true;
    }
    rx = g_st.rawStickX.load(std::memory_order_relaxed);
    ry = g_st.rawStickY.load(std::memory_order_relaxed);
    return false;
}

void ComputeUnifiedStickDelta(const GyroSharedMem* shm, int32_t sensMode, float frameDt, float rx, float ry, float& outDyaw, float& outDpitch) {
    outDyaw = 0.0f;
    outDpitch = 0.0f;
    if (!shm || !shm->replace_right_stick) return;

    float mag = std::sqrt(rx * rx + ry * ry);
    float dz = std::clamp(shm->stick_deadzone, 0.0f, 0.45f);
    if (mag <= dz || mag < 1e-5f) {
        g_st.stickAccelRamp = std::max(0.0f, g_st.stickAccelRamp - frameDt / 0.12f);
        return;
    }

    float normMag = std::clamp((mag - dz) / std::max(0.98f - dz, 1e-4f), 0.0f, 1.0f);
    float expo = 1.8f;
    if (shm->stick_curve == CURVE_LINEAR) expo = 1.0f;
    else if (shm->stick_curve == CURVE_PRECISION) expo = 2.6f;

    float curved = std::pow(normMag, expo);
    float dirX = rx / mag;
    float dirY = ry / mag;

    float accelCfg = std::clamp(shm->stick_accel, 0.0f, 2.5f);
    float accelBoost = 1.0f;
    if (accelCfg > 0.01f && normMag > 0.80f) {
        float rimT = (normMag - 0.80f) / 0.20f;
        g_st.stickAccelRamp = std::min(1.0f, g_st.stickAccelRamp + frameDt / 0.20f);
        accelBoost = 1.0f + accelCfg * (rimT * rimT) * g_st.stickAccelRamp;
    } else {
        g_st.stickAccelRamp = std::max(0.0f, g_st.stickAccelRamp - frameDt / 0.12f);
    }

    float stanceScale = 1.0f;
    if (sensMode == 1) stanceScale = std::clamp(shm->stick_ads_scale, 0.05f, 2.0f);
    else if (sensMode == 2) stanceScale = std::clamp(shm->stick_ads_scale * 0.65f, 0.05f, 2.0f);

    float sxRadS = std::clamp(shm->stick_sens_x, 30.0f, 600.0f) * kDegToRad * stanceScale * accelBoost;
    float syRadS = std::clamp(shm->stick_sens_y, 30.0f, 450.0f) * kDegToRad * stanceScale * accelBoost;

    outDyaw = -dirX * curved * sxRadS * frameDt;
    outDpitch = dirY * curved * syRadS * frameDt * (shm->stick_invert_y ? -1.0f : 1.0f);
}

void OnAiAimObserverHook(SafetyHookContext& ctx) {
    GyroSharedMem* shm = g_st.shm;
    const int64_t now = NowSteadyNs();

    int32_t sensMode = 0;
    if (ctx.ebp && IsReadableMemory(reinterpret_cast<const void*>(ctx.ebp + 0x20), sizeof(int32_t))) {
        sensMode = *reinterpret_cast<const int32_t*>(ctx.ebp + 0x20);
    }
    sensMode = std::clamp(sensMode, 0, 2);
    g_st.observedSensMode.store(sensMode, std::memory_order_relaxed);
    g_st.lastSensModeNs.store(now, std::memory_order_relaxed);

    if (!shm || !shm->enabled || shm->overlay_open) {
        return;
    }

    // Zero native Yeti gamepad aim deltas before secondary accumulators (e.g. 0x104B2E11) consume them.
    if (shm->replace_right_stick && ctx.esp &&
        IsReadableMemory(reinterpret_cast<const void*>(ctx.esp + 0x28), sizeof(float)) &&
        IsReadableMemory(reinterpret_cast<const void*>(ctx.esp + 0x1C), sizeof(float)))
    {
        *reinterpret_cast<float*>(ctx.esp + 0x28) = 0.0f;
        *reinterpret_cast<float*>(ctx.esp + 0x1C) = 0.0f;
    }

    const int64_t lastMot = g_st.lastGyroMotionNs.load(std::memory_order_relaxed);
    if (lastMot > 0 && now >= lastMot && (now - lastMot) < 250'000'000LL &&
        ctx.ecx && IsReadableMemory(reinterpret_cast<const void*>(ctx.ecx + 0x155), 1))
    {
        *reinterpret_cast<uint8_t*>(ctx.ecx + 0x155) = 1;
    }
}

void OnCameraUpdateMidHook(SafetyHookContext& ctx) {
    const int64_t now = NowSteadyNs();
    g_st.lastCamCallNs.store(now, std::memory_order_relaxed);

    // Per-camera frame timing (never drop a second camera object updating on the same frame).
    const uintptr_t camPtr = ctx.ebx;
    int slotIdx = -1;
    for (int i = 0; i < static_cast<int>(kMaxCamTimeSlots); ++i) {
        if (g_st.camTimes[i].cam == camPtr) {
            slotIdx = i;
            break;
        }
        if (g_st.camTimes[i].cam == 0 && slotIdx < 0) {
            slotIdx = i;
        }
    }
    if (slotIdx < 0) {
        int oldest = 0;
        for (int i = 1; i < static_cast<int>(kMaxCamTimeSlots); ++i) {
            if (g_st.camTimes[i].lastNs < g_st.camTimes[oldest].lastNs) {
                oldest = i;
            }
        }
        slotIdx = oldest;
    }
    const int64_t prev = (g_st.camTimes[slotIdx].cam == camPtr) ? g_st.camTimes[slotIdx].lastNs : 0;
    const double gapMs = (prev > 0 && now >= prev) ? static_cast<double>(now - prev) * 1e-6 : 16.667;
    if (g_st.camTimes[slotIdx].cam == camPtr && gapMs < 0.15) {
        return;
    }
    g_st.camTimes[slotIdx].cam = camPtr;
    g_st.camTimes[slotIdx].lastNs = now;

    GyroSharedMem* shm = g_st.shm;
    if (!shm || !shm->enabled || shm->overlay_open || !ctx.esp) {
        return;
    }

    float frameDt = std::clamp(static_cast<float>(gapMs * 1e-3), 0.001f, 0.05f);
    if (ctx.ebp && IsReadableMemory(reinterpret_cast<const void*>(ctx.ebp + 0x14), sizeof(float))) {
        float gameDt = *reinterpret_cast<const float*>(ctx.ebp + 0x14);
        if (std::isfinite(gameDt) && gameDt >= 0.0005f && gameDt <= 0.1f) {
            frameDt = gameDt;
        }
    }
    frameDt = std::clamp(frameDt, 0.0005f, 0.05f);

    const bool ltHeld = (g_st.hidLtHeld.load(std::memory_order_relaxed) != 0) ||
                        (g_st.realXinputLtHeld.load(std::memory_order_relaxed) != 0);
    int32_t sensMode = ltHeld ? 1 : 0;
    const int64_t sensNs = g_st.lastSensModeNs.load(std::memory_order_relaxed);
    if (sensNs > 0 && now >= sensNs && (now - sensNs) < 150'000'000LL) {
        sensMode = g_st.observedSensMode.load(std::memory_order_relaxed);
    }
    sensMode = std::clamp(sensMode, 0, 2);
    shm->current_sens_mode = static_cast<uint8_t>(sensMode);

    // 1. Frame-paced continuous gyro resampling (prevents 250 Hz HID vs frame rate sawtooth)
    float gyroDyaw = 0.0f;
    float gyroDpitch = 0.0f;
    const int64_t lastImuNs = g_st.lastImuRxNs.load(std::memory_order_acquire);
    const bool gyroFresh = (lastImuNs > 0 && now >= lastImuNs && (now - lastImuNs) <= 250'000'000LL);
    const bool gyroActive = gyroFresh && ComputeActivationNow() && !g_st.manualCalibActive;
    if (gyroActive) {
        float yRadS = g_st.curYawRadS.load(std::memory_order_relaxed);
        float pRadS = g_st.curPitchRadS.load(std::memory_order_relaxed);
        float stanceScale = 1.0f;
        if (sensMode == 1) stanceScale = shm->ads_scale;
        else if (sensMode == 2) stanceScale = shm->scope_scale;

        float rws = shm->hipfire_sens * stanceScale;
        gyroDyaw = yRadS * frameDt * rws * (shm->invert_x ? -1.0f : 1.0f);
        gyroDpitch = pRadS * frameDt * rws * shm->vert_ratio * (shm->invert_y ? -1.0f : 1.0f);
    }

    // 2. Unified right-stick camera replacement (eliminates game stick auto-aim/ramp conflict)
    float stickDyaw = 0.0f;
    float stickDpitch = 0.0f;
    float stickX = 0.0f;
    float stickY = 0.0f;
    const bool stickFromHid = CurrentRightStick(stickX, stickY);
    // Held well past any deadzone: mouse movement at the same time is taken for the stick's own
    // (Steam's desktop configuration) below, so a stray tremor never drops a real mouse's.
    constexpr float kStickHeldForMouse = 0.20f;
    const bool stickHeld = shm->replace_right_stick &&
                           std::sqrt(stickX * stickX + stickY * stickY) > std::max(kStickHeldForMouse, shm->stick_deadzone);
    if (shm->replace_right_stick && !(shm->block_stick_during_gyro && gyroActive)) {
        ComputeUnifiedStickDelta(shm, sensMode, frameDt, stickX, stickY, stickDyaw, stickDpitch);
    }

    float totalDyaw = gyroDyaw + stickDyaw;
    float totalDpitch = gyroDpitch + stickDpitch;
    if (!std::isfinite(totalDyaw) || !std::isfinite(totalDpitch)) return;

    totalDyaw = std::clamp(totalDyaw, -1.57f, 1.57f);
    totalDpitch = std::clamp(totalDpitch, -1.57f, 1.57f);

    if (!IsReadableMemory(reinterpret_cast<const void*>(ctx.esp + 0x10), sizeof(float)) ||
        !IsReadableMemory(reinterpret_cast<const void*>(ctx.esp + 0x1C), sizeof(float))) {
        return;
    }

    float* pDyaw = reinterpret_cast<float*>(ctx.esp + 0x10);
    float* pDpitch = reinterpret_cast<float*>(ctx.esp + 0x1C);
    uint8_t isMouse = 0;
    if (IsReadableMemory(reinterpret_cast<const void*>(ctx.esp + 0x0F), 1)) {
        isMouse = *reinterpret_cast<const uint8_t*>(ctx.esp + 0x0F);
    }

    const bool hasMotion = (std::fabs(totalDyaw) > 1e-7f || std::fabs(totalDpitch) > 1e-7f);
    const float nativeDyaw = *pDyaw;

    if (isMouse == 0) {
        if (shm->replace_right_stick) {
            // Unconditionally overwrite native gamepad camera delta (even 0 when idle) to stop native curve leaks.
            *pDyaw = totalDyaw;
            *pDpitch = totalDpitch;
        } else if (shm->block_stick_during_gyro && gyroActive) {
            *pDyaw = gyroDyaw;
            *pDpitch = gyroDpitch;
        } else if (hasMotion) {
            *pDyaw += totalDyaw;
            *pDpitch += totalDpitch;
        }
    } else if (stickHeld) {
        // Mouse input while the right stick is held: for a game Steam didn't start, Steam's desktop
        // configuration turns the stick into mouse movement at its own speed, which the stick
        // settings never reached (XInput has no stick then). Replaced, as in the stick branch.
        *pDyaw = totalDyaw;
        *pDpitch = totalDpitch;
    } else if (hasMotion) {
        // After mouse input (e.g. closing F5 overlay), Yeti runs the mouse branch; add controller delta on top.
        *pDyaw += totalDyaw;
        *pDpitch += totalDpitch;
    }

    StickStats& st = g_st.stickStats;
    if (st.sinceNs == 0) {
        st.sinceNs = now;
    }
    if (stickHeld) {
        st.held += 1;
        st.fromHid += stickFromHid ? 1 : 0;
        st.byMouse += (isMouse != 0) ? 1 : 0;
        st.nativeYaw += std::fabs(nativeDyaw);
        st.stickYaw += std::fabs(stickDyaw);
    }
    if (now - st.sinceNs >= 10'000'000'000LL) {
        if (st.held > 0) {
            SPDLOG_INFO("[Gyro] Right stick, last 10 s: held for {} camera updates ({} read from the controller's HID, "
                        "{} the game took as mouse input); the game's own turn {:.2f} rad, the stick settings' {:.2f} rad "
                        "(speed {:.0f}/{:.0f} deg/s)",
                        st.held, st.fromHid, st.byMouse, st.nativeYaw, st.stickYaw, shm->stick_sens_x, shm->stick_sens_y);
        }
        st = StickStats{};
        st.sinceNs = now;
    }

    if (hasMotion) {
        g_st.lastGyroMotionNs.store(now, std::memory_order_relaxed);
    }

    // Release Yeti ADS camera aim-lock (Camera+0x17A bits 0x01|0x08|0x80) and assert active aim flags
    // (Camera+0x179 bits 0x02|0x20) so ADS/camera auto-recenter never fights gyro or stick movement.
    const int64_t lastMot = g_st.lastGyroMotionNs.load(std::memory_order_relaxed);
    if (hasMotion || (lastMot > 0 && now >= lastMot && (now - lastMot) < 150'000'000LL)) {
        if (camPtr && IsReadableMemory(reinterpret_cast<const void*>(camPtr + 0x179), 2)) {
            uint8_t* flags79 = reinterpret_cast<uint8_t*>(camPtr + 0x179);
            uint8_t* flags7A = reinterpret_cast<uint8_t*>(camPtr + 0x17A);
            *flags7A &= static_cast<uint8_t>(~0x89u);
            *flags79 |= 0x22u;
        }
        if (camPtr && IsReadableMemory(reinterpret_cast<const void*>(camPtr + 0x238), sizeof(float) * 3)) {
            float* followVec = reinterpret_cast<float*>(camPtr + 0x238);
            followVec[0] = 0.0f;
            followVec[1] = 0.0f;
            followVec[2] = 0.0f;
        }
    }
}

DWORD WINAPI HookXInputGetState(DWORD dwUserIndex, XINPUT_STATE* pState) {
    DWORD rc = ERROR_DEVICE_NOT_CONNECTED;
    if (g_st.xinputGetHook) {
        rc = g_st.xinputGetHook.unsafe_stdcall<DWORD>(dwUserIndex, pState);
    }

    if (dwUserIndex == 0 && pState) {
        GyroSharedMem* shm = g_st.shm;
        bool validState = false;
        const bool tritonConnected = g_st.tritonConnected.load(std::memory_order_acquire);
        const bool tritonBridgeReady = tritonConnected || g_st.tritonHardwarePresent.load(std::memory_order_acquire);
        if (rc == ERROR_SUCCESS) {
            g_st.realXinputLtHeld.store(pState->Gamepad.bLeftTrigger > 64 ? 1 : 0, std::memory_order_relaxed);
            g_st.realXinputLbHeld.store((pState->Gamepad.wButtons & XINPUT_GAMEPAD_LEFT_SHOULDER) ? 1 : 0, std::memory_order_relaxed);
            g_st.realXinputRbHeld.store((pState->Gamepad.wButtons & XINPUT_GAMEPAD_RIGHT_SHOULDER) ? 1 : 0, std::memory_order_relaxed);
            g_st.realXinputSeenNs.store(NowSteadyNs(), std::memory_order_relaxed);
            g_st.xinputFallbackInUse.store(0, std::memory_order_relaxed);
            validState = true;
        } else if (shm && shm->triton_xinput_bridge && tritonBridgeReady) {
            if (tritonConnected) {
                std::lock_guard<std::mutex> lock(g_st.xinputMutex);
                pState->dwPacketNumber = g_st.tritonPacketNum;
                pState->Gamepad = g_st.tritonGamepad;
            } else {
                pState->dwPacketNumber = 1;
                std::memset(&pState->Gamepad, 0, sizeof(pState->Gamepad));
            }
            if (!g_st.loggedXInputBridgeGet.exchange(true, std::memory_order_relaxed)) {
                SPDLOG_INFO("[Gyro] XInput bridge claimed slot 0 (XInputGetState connected={}, hwPresent={})",
                            tritonConnected, g_st.tritonHardwarePresent.load(std::memory_order_relaxed));
            }
            g_st.xinputFallbackInUse.store(1, std::memory_order_relaxed);
            rc = ERROR_SUCCESS;
            validState = true;
        } else {
            const int64_t now = NowSteadyNs();
            const int64_t realSeen = g_st.realXinputSeenNs.load(std::memory_order_relaxed);
            if (realSeen > 0 && (now - realSeen) > 250'000'000LL) {
                g_st.realXinputLtHeld.store(0, std::memory_order_relaxed);
                g_st.realXinputLbHeld.store(0, std::memory_order_relaxed);
                g_st.realXinputRbHeld.store(0, std::memory_order_relaxed);
            }
            g_st.xinputFallbackInUse.store(0, std::memory_order_relaxed);
            g_st.rawStickX.store(0.0f, std::memory_order_relaxed);
            g_st.rawStickY.store(0.0f, std::memory_order_relaxed);
        }

        if (validState) {
            float rx = static_cast<float>(pState->Gamepad.sThumbRX) / 32768.0f;
            float ry = static_cast<float>(pState->Gamepad.sThumbRY) / 32768.0f;
            g_st.rawStickX.store(std::clamp(rx, -1.0f, 1.0f), std::memory_order_relaxed);
            g_st.rawStickY.store(std::clamp(ry, -1.0f, 1.0f), std::memory_order_relaxed);

            // Suppress native game right-stick polling while in active gameplay (keep Gunsmith/menus working!)
            if (shm && shm->enabled && shm->replace_right_stick && !shm->overlay_open) {
                int64_t lastCam = g_st.lastCamCallNs.load(std::memory_order_relaxed);
                if (lastCam > 0 && (NowSteadyNs() - lastCam) < 200'000'000LL) {
                    pState->Gamepad.sThumbRX = 0;
                    pState->Gamepad.sThumbRY = 0;
                }
            }
        }
    }
    return rc;
}

DWORD WINAPI HookXInputSetState(DWORD dwUserIndex, XINPUT_VIBRATION* pVibration) {
    DWORD rc = ERROR_DEVICE_NOT_CONNECTED;
    if (g_st.xinputSetHook) {
        rc = g_st.xinputSetHook.unsafe_stdcall<DWORD>(dwUserIndex, pVibration);
    }
    const bool tritonBridgeReady = g_st.tritonConnected.load(std::memory_order_acquire) ||
                                   g_st.tritonHardwarePresent.load(std::memory_order_acquire);
    if (dwUserIndex == 0 && pVibration && rc != ERROR_SUCCESS &&
        g_st.shm && g_st.shm->triton_xinput_bridge && tritonBridgeReady)
    {
        uint32_t packed = static_cast<uint32_t>(pVibration->wLeftMotorSpeed) |
                          (static_cast<uint32_t>(pVibration->wRightMotorSpeed) << 16);
        g_st.pendingRumblePacked.store(packed, std::memory_order_relaxed);
        g_st.rumbleSeq.fetch_add(1, std::memory_order_release);
        return ERROR_SUCCESS;
    }
    return rc;
}

DWORD WINAPI HookXInputGetCapabilities(DWORD dwUserIndex, DWORD dwFlags, XINPUT_CAPABILITIES* pCapabilities) {
    DWORD rc = ERROR_DEVICE_NOT_CONNECTED;
    if (g_st.xinputCapsHook) {
        rc = g_st.xinputCapsHook.unsafe_stdcall<DWORD>(dwUserIndex, dwFlags, pCapabilities);
    }
    const bool tritonBridgeReady = g_st.tritonConnected.load(std::memory_order_acquire) ||
                                   g_st.tritonHardwarePresent.load(std::memory_order_acquire);
    if (dwUserIndex == 0 && pCapabilities && rc != ERROR_SUCCESS &&
        g_st.shm && g_st.shm->triton_xinput_bridge && tritonBridgeReady)
    {
        if (!g_st.loggedXInputBridgeCaps.exchange(true, std::memory_order_relaxed)) {
            SPDLOG_INFO("[Gyro] XInput bridge claimed slot 0 (XInputGetCapabilities connected={}, hwPresent={})",
                        g_st.tritonConnected.load(std::memory_order_acquire),
                        g_st.tritonHardwarePresent.load(std::memory_order_acquire));
        }
        std::memset(pCapabilities, 0, sizeof(*pCapabilities));
        pCapabilities->Type = XINPUT_DEVTYPE_GAMEPAD;
        pCapabilities->SubType = XINPUT_DEVSUBTYPE_GAMEPAD;
        pCapabilities->Flags = 0;
        pCapabilities->Gamepad.wButtons = 0xFFFF;
        pCapabilities->Gamepad.bLeftTrigger = 0xFF;
        pCapabilities->Gamepad.bRightTrigger = 0xFF;
        pCapabilities->Gamepad.sThumbLX = static_cast<SHORT>(0x7FFF);
        pCapabilities->Gamepad.sThumbLY = static_cast<SHORT>(0x7FFF);
        pCapabilities->Gamepad.sThumbRX = static_cast<SHORT>(0x7FFF);
        pCapabilities->Gamepad.sThumbRY = static_cast<SHORT>(0x7FFF);
        pCapabilities->Vibration.wLeftMotorSpeed = 0xFFFF;
        pCapabilities->Vibration.wRightMotorSpeed = 0xFFFF;
        return ERROR_SUCCESS;
    }
    return rc;
}

void TryInstallXInputHook() {
    if (g_st.xinputGetHook) return;
    static const char* kCandidates[] = { "xinput1_3.dll", "xinput1_4.dll", "xinput9_1_0.dll" };
    for (const char* dll : kCandidates) {
        HMODULE h = GetModuleHandleA(dll);
        if (!h) continue;
        void* pGet = GetProcAddress(h, "XInputGetState");
        void* pSet = GetProcAddress(h, "XInputSetState");
        void* pCaps = GetProcAddress(h, "XInputGetCapabilities");
        if (pGet) g_st.xinputGetHook = safetyhook::create_inline(pGet, &HookXInputGetState);
        if (pSet) g_st.xinputSetHook = safetyhook::create_inline(pSet, &HookXInputSetState);
        if (pCaps) g_st.xinputCapsHook = safetyhook::create_inline(pCaps, &HookXInputGetCapabilities);
        SPDLOG_INFO("[Gyro] Hooked {} (XInputGetState={}, XInputSetState={}, XInputGetCapabilities={})",
                    dll, static_cast<bool>(g_st.xinputGetHook), static_cast<bool>(g_st.xinputSetHook),
                    static_cast<bool>(g_st.xinputCapsHook));
        break;
    }
}

void HidWorkerThread() {
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    std::vector<std::unique_ptr<HidSlot>> slots;
    auto lastEnum = std::chrono::steady_clock::time_point{};
    auto lastModCheck = std::chrono::steady_clock::time_point{};
    auto lastFgCheck = std::chrono::steady_clock::time_point{};
    uint32_t lastRumbleSeq = 0;
    bool lastDisableLizard = !g_st.shm || g_st.shm->triton_disable_lizard != 0;
    g_st.rateWindowStart = std::chrono::steady_clock::now();

    std::vector<HANDLE> waitHandles;
    std::vector<size_t> waitIdx;
    waitHandles.reserve(16);
    waitIdx.reserve(16);

    while (!g_st.shuttingDown.load(std::memory_order_acquire)) {
        auto now = std::chrono::steady_clock::now();

        if ((now - lastFgCheck) >= std::chrono::milliseconds(100)) {
            g_st.isForeground.store(IsGameForeground(), std::memory_order_relaxed);
            lastFgCheck = now;
        }

        // Throttle module check to every 250 ms
        if ((now - lastModCheck) >= std::chrono::milliseconds(250)) {
            lastModCheck = now;
            // A reference while OnAiClassLoaded reads its code: the game unloads AICLASS often.
            HMODULE hAi = nullptr;
            if (GetModuleHandleExW(0, L"AICLASS_PC_F.dll", &hAi)) {
                uintptr_t curBase = reinterpret_cast<uintptr_t>(hAi);
                if (!g_st.aiHookAttached.load(std::memory_order_relaxed) ||
                    curBase != g_st.aiBase.load(std::memory_order_relaxed))
                {
                    OnAiClassLoaded(curBase);
                }
                FreeLibrary(hAi);
            } else if (g_st.aiHookAttached.load(std::memory_order_relaxed)) {
                g_st.aiHookAttached.store(false, std::memory_order_relaxed);
                if (g_st.shm) g_st.shm->hook_attached = 0;
            }
            if (!g_st.xinputGetHook) {
                TryInstallXInputHook();
            }
        }

        // Re-enumerate HID devices every 2 seconds if no slot is actively streaming
        bool anyStreaming = false;
        for (const auto& s : slots) {
            if (s->receivingData && (now - s->lastDataTime) < std::chrono::seconds(2)) {
                anyStreaming = true;
                break;
            }
        }
        if (!anyStreaming && (now - lastEnum) >= std::chrono::seconds(2)) {
            EnumerateAndOpenNewSlots(slots);
            lastEnum = now;
        }

        // Update disconnection telemetry if idle > 2.5s
        if (!anyStreaming && g_st.shm && g_st.shm->connected &&
            g_st.lastPacketTime.time_since_epoch().count() > 0 &&
            (now - g_st.lastPacketTime) > std::chrono::milliseconds(2500))
        {
            g_st.shm->connected = 0;
            g_st.shm->device_kind = DEV_NONE;
            g_st.shm->gyro_currently_active = 0;
            g_st.shm->report_rate_hz = 0;
            g_st.shm->filtered_dps[0] = 0.0f;
            g_st.shm->filtered_dps[1] = 0.0f;
            g_st.curYawRadS.store(0.0f, std::memory_order_relaxed);
            g_st.curPitchRadS.store(0.0f, std::memory_order_relaxed);
            g_st.tritonConnected.store(false, std::memory_order_release);
            g_st.hidTouchMask.store(0, std::memory_order_relaxed);
            g_st.hidLtHeld.store(0, std::memory_order_relaxed);
            g_st.hidLbHeld.store(0, std::memory_order_relaxed);
            g_st.hidRbHeld.store(0, std::memory_order_relaxed);
            g_st.lastTritonNavNs.store(0, std::memory_order_relaxed);
            g_st.lastTritonRPadNs.store(0, std::memory_order_relaxed);
            g_st.shm->triton_nav_suppress = 0;
        }

        // Clear stale dongle handles & forward rumble off-blocking
        uint32_t curRumble = g_st.rumbleSeq.load(std::memory_order_acquire);
        bool sendRumble = (curRumble != lastRumbleSeq);
        if (sendRumble) lastRumbleSeq = curRumble;
        uint32_t packedRumble = g_st.pendingRumblePacked.load(std::memory_order_relaxed);

        if (!g_st.shuttingDown.load(std::memory_order_acquire)) {
            const bool curDisableLizard = !g_st.shm || g_st.shm->triton_disable_lizard != 0;
            g_st.cachedDisableLizard.store(curDisableLizard ? 1 : 0, std::memory_order_relaxed);
            const bool lizardToggled = (curDisableLizard != lastDisableLizard);
            lastDisableLizard = curDisableLizard;

            for (auto& slot : slots) {
                HidSlot& s = *slot;
                if (s.kind == DEV_STEAM_TRITON) {
                    if (s.receivingData && (now - s.lastDataTime) > std::chrono::milliseconds(2500)) {
                        s.receivingData = false;
                        s.activeTriton = false;
                        s.lastImuTimestamp = 0;
                        s.lastImuAdvanceTime = std::chrono::steady_clock::time_point{};
                    }
                    if (s.receivingData) {
                        const bool needKeepalive = lizardToggled || (now - s.lastKeepalive) >= std::chrono::milliseconds(500);
                        const bool imuStalled = (s.lastImuAdvanceTime.time_since_epoch().count() == 0 ||
                                                 (now - s.lastImuAdvanceTime) >= std::chrono::milliseconds(250)) &&
                                                (now - s.lastImuRetryTime) >= std::chrono::milliseconds(250);
                        if (needKeepalive || imuStalled) {
                            SendTritonFeatureMode(s, true, curDisableLizard);
                            s.lastKeepalive = now;
                            if (imuStalled) s.lastImuRetryTime = now;
                        }
                    }
                    if (sendRumble && s.receivingData) {
                        SendTritonRumble(
                            s,
                            static_cast<uint16_t>(packedRumble & 0xFFFFu),
                            static_cast<uint16_t>((packedRumble >> 16) & 0xFFFFu));
                    }
                }
            }
        }

        if (slots.empty()) {
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
            continue;
        }

        // Issue overlapped reads & drain all ready packets per slot (zero-alloc)
        waitHandles.clear();
        waitIdx.clear();
        bool removedAny = false;
        for (size_t i = 0; i < slots.size(); ++i) {
            HidSlot& s = *slots[i];
            int drained = 0;
            while (!s.readPending && drained < 16) {
                ResetEvent(s.eventHandle);
                std::memset(&s.ov, 0, sizeof(s.ov));
                s.ov.hEvent = s.eventHandle;
                DWORD nRead = 0;
                BOOL ok = ReadFile(s.handle, s.readBuf, s.inLen, &nRead, &s.ov);
                if (ok) {
                    if (nRead > 0) HandleInputReport(s, s.readBuf, nRead);
                    ++drained;
                    continue;
                }
                DWORD err = GetLastError();
                if (err == ERROR_IO_PENDING) {
                    s.readPending = true;
                } else {
                    s.Close();
                    removedAny = true;
                }
                break;
            }
            if (s.handle != INVALID_HANDLE_VALUE && s.readPending && waitHandles.size() < MAXIMUM_WAIT_OBJECTS) {
                waitHandles.push_back(s.eventHandle);
                waitIdx.push_back(i);
            }
        }

        if (removedAny) {
            slots.erase(
                std::remove_if(slots.begin(), slots.end(), [](const std::unique_ptr<HidSlot>& s) {
                    return s->handle == INVALID_HANDLE_VALUE;
                }),
                slots.end());
            continue;
        }

        if (waitHandles.empty()) continue;

        DWORD waitRc = WaitForMultipleObjects(static_cast<DWORD>(waitHandles.size()), waitHandles.data(), FALSE, 50);
        if (waitRc >= WAIT_OBJECT_0 && waitRc < WAIT_OBJECT_0 + waitHandles.size()) {
            size_t slotIdx = waitIdx[waitRc - WAIT_OBJECT_0];
            HidSlot& s = *slots[slotIdx];
            DWORD bytes = 0;
            if (GetOverlappedResult(s.handle, &s.ov, &bytes, FALSE)) {
                s.readPending = false;
                if (bytes > 0) HandleInputReport(s, s.readBuf, bytes);
            } else {
                DWORD err = GetLastError();
                if (err != ERROR_IO_INCOMPLETE) {
                    SPDLOG_WARN("[Gyro] HID device '{}' disconnected (err={})", s.label, err);
                    s.Close();
                    slots.erase(slots.begin() + static_cast<ptrdiff_t>(slotIdx));
                }
            }
        }
    }

    for (auto& slot : slots) {
        HidSlot& s = *slot;
        if (s.kind == DEV_STEAM_TRITON) {
            SendTritonFeatureMode(s, false, false);
        }
        s.Close();
    }
    g_st.workerExited.store(true, std::memory_order_release);
}

} // namespace

void OnAiClassLoaded(uintptr_t aiBase) {
    if (!aiBase || g_st.shuttingDown.load(std::memory_order_acquire)) return;

    std::lock_guard<std::mutex> lock(g_st.aiHookMutex);
    const uintptr_t prevBase = g_st.aiBase.load(std::memory_order_relaxed);
    // This runs on every Unlocks poll: say what's wrong with a load once, not each time.
    static uintptr_t s_reportedBase = 0;
    const bool report = (s_reportedBase != aiBase);

    // 1. Primary Camera Hook at AICLASS_PC_F.dll+0x4A4BA0 (intercepts BOTH gamepad and mouse branches + ADS aim-lock)
    bool primaryAttached = false;
    const uintptr_t camAddr = aiBase + 0x4A4BA0;
    const uint8_t camExpected[12] = { 0xD9, 0x44, 0x24, 0x10, 0x8D, 0x73, 0x08, 0xD8, 0x06, 0xD9, 0x1E, 0xD9 };
    if (IsReadableMemory(reinterpret_cast<const void*>(camAddr), sizeof(camExpected))) {
        const bool camOrig = (std::memcmp(reinterpret_cast<const void*>(camAddr), camExpected, sizeof(camExpected)) == 0);
        if (!camOrig) {
            if (prevBase == aiBase && g_st.camUpdateHook && *reinterpret_cast<const uint8_t*>(camAddr) == 0xE9) {
                primaryAttached = true;
            } else if (report) {
                s_reportedBase = aiBase;
                SPDLOG_ERROR("[Gyro] Unexpected prologue at AICLASS_PC_F.dll+0x4A4BA0 (0x{:08X}); primary camera hook skipped.", camAddr);
            }
        } else {
            if (g_st.camUpdateHook) {
                g_st.camUpdateHook.release();
            }
            auto createdCam = safetyhook::create_mid(reinterpret_cast<void*>(camAddr), &OnCameraUpdateMidHook);
            if (createdCam) {
                g_st.camUpdateHook = std::make_unique<SafetyHookMid>(std::move(createdCam));
                primaryAttached = true;
                SPDLOG_INFO("[Gyro] Primary camera hook attached at AICLASS_PC_F.dll+0x4A4BA0 (0x{:08X})", camAddr);
            } else {
                SPDLOG_ERROR("[Gyro] Failed to create safetyhook mid-hook at AICLASS_PC_F.dll+0x4A4BA0");
            }
        }
    }

    // 2. Observer Hook at AICLASS_PC_F.dll+0x0A3E00 (tracks sens_mode & clears secondary native stick delta)
    const uintptr_t obsAddr = aiBase + 0x0A3E00;
    const uint8_t obsExpected[7] = { 0xD9, 0x44, 0x24, 0x28, 0x8B, 0x45, 0x18 };
    if (IsReadableMemory(reinterpret_cast<const void*>(obsAddr), sizeof(obsExpected))) {
        const bool obsOrig = (std::memcmp(reinterpret_cast<const void*>(obsAddr), obsExpected, sizeof(obsExpected)) == 0);
        if (!obsOrig) {
            if (report && !(prevBase == aiBase && g_st.aiAimHook && *reinterpret_cast<const uint8_t*>(obsAddr) == 0xE9)) {
                s_reportedBase = aiBase;
                SPDLOG_WARN("[Gyro] Unexpected prologue at AICLASS_PC_F.dll+0x0A3E00 (0x{:08X}); observer hook skipped.", obsAddr);
            }
        } else {
            if (g_st.aiAimHook) {
                g_st.aiAimHook.release();
            }
            auto createdObs = safetyhook::create_mid(reinterpret_cast<void*>(obsAddr), &OnAiAimObserverHook);
            if (createdObs) {
                g_st.aiAimHook = std::make_unique<SafetyHookMid>(std::move(createdObs));
                SPDLOG_INFO("[Gyro] Observer hook attached at AICLASS_PC_F.dll+0x0A3E00 (0x{:08X})", obsAddr);
            } else {
                SPDLOG_WARN("[Gyro] Failed to create safetyhook mid-hook at AICLASS_PC_F.dll+0x0A3E00");
            }
        }
    }

    if (primaryAttached) {
        g_st.aiBase.store(aiBase, std::memory_order_release);
    }
    g_st.aiHookAttached.store(primaryAttached, std::memory_order_release);
    if (g_st.shm) g_st.shm->hook_attached = primaryAttached ? 1 : 0;
}

void Shutdown() {
    if (g_st.shuttingDown.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    for (int i = 0; i < 15 && !g_st.workerExited.load(std::memory_order_acquire); ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
}

void Init(const Config& initialConfig, HMODULE exeModule, const std::filesystem::path& fixDir) {
    (void)fixDir;
    g_st.exeModule = exeModule;
    // No std::atexit(&Shutdown): a DLL's atexit list runs in its PROCESS_DETACH, which on exit
    // comes after the worker was killed, so it could only wait out its 150 ms for nothing.
    InitSharedMemory(initialConfig);
    const bool tritonPresent = ProbeTritonHardwarePresent();
    g_st.tritonHardwarePresent.store(tritonPresent, std::memory_order_release);
    SPDLOG_INFO("[Gyro] Synchronous Triton HID hardware probe: present={}", tritonPresent);
    TryInstallXInputHook();
    std::thread(HidWorkerThread).detach();
}

bool IsOverlayOpen() {
    return g_st.shm != nullptr && g_st.shm->overlay_open != 0;
}

bool IsSkipButtonDown() {
    constexpr WORD kSkipButtons = XINPUT_GAMEPAD_A | XINPUT_GAMEPAD_B | XINPUT_GAMEPAD_START;
    if (g_st.tritonConnected.load(std::memory_order_acquire)) {
        std::lock_guard<std::mutex> lock(g_st.xinputMutex);
        if ((g_st.tritonGamepad.wButtons & kSkipButtons) != 0) {
            return true;
        }
    }
    if (g_st.xinputGetHook) {
        for (DWORD slot = 0; slot < 4; ++slot) {
            XINPUT_STATE xs{};
            if (g_st.xinputGetHook.unsafe_stdcall<DWORD>(slot, &xs) == ERROR_SUCCESS &&
                (xs.Gamepad.wButtons & kSkipButtons) != 0)
            {
                return true;
            }
        }
    }
    return false;
}

} // namespace GyroAim
