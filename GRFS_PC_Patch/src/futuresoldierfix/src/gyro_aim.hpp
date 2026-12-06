#pragma once

#include <cstdint>
#include <filesystem>

namespace GyroAim {

constexpr uint32_t kGyroSharedMagic   = 0x47595231u; // "GYR1"
constexpr uint32_t kGyroSharedVersion = 3u;
constexpr wchar_t  kGyroSharedName[]  = L"Local\\GRFSFix_GyroShared_v1";

enum ActivationMode : uint8_t {
    ACT_ALWAYS_ON         = 0,
    ACT_ADS_LT            = 1,
    ACT_HOLD_LB           = 2,
    ACT_HOLD_RB           = 3,
    ACT_TOUCH_RSTICK      = 4,
    ACT_TOUCH_RPAD        = 5,
    ACT_TOUCH_ANY_RIGHT   = 6, // R-Stick or R-Pad (Steam Controller 2026 recommended)
    ACT_TOUCH_GRIP_AUX    = 7,
};

enum GyroSpace : uint8_t {
    SPACE_PLAYER_GRAVITY = 0, // Gravity-projected player space (Gyro4All default)
    SPACE_LOCAL_YAW      = 1, // Sensor local Y axis = yaw
    SPACE_LOCAL_ROLL     = 2, // Sensor local Z axis = yaw (handheld/steering)
};

enum DeviceKind : uint8_t {
    DEV_NONE          = 0,
    DEV_STEAM_TRITON  = 1, // Steam Controller 2026 (Triton / Proteus / Nereid)
    DEV_DUALSENSE     = 2, // PlayStation DualSense / Edge
    DEV_DUALSHOCK4    = 3, // PlayStation DualShock 4
};

enum CalibState : uint8_t {
    CALIB_IDLE        = 0,
    CALIB_SAMPLING    = 1,
    CALIB_READY       = 2,
};

enum StickCurve : uint8_t {
    CURVE_STANDARD    = 0,
    CURVE_LINEAR      = 1,
    CURVE_PRECISION   = 2,
};

#pragma pack(push, 1)
struct GyroSharedMem {
    uint32_t magic;
    uint32_t version;
    uint32_t struct_size;
    uint32_t config_seq;          // Bumped whenever config changes (INI or F5 UI)

    // Live tunable configuration (synced both ways with F5 overlay)
    uint8_t  enabled;             // Master enable (0/1)
    uint8_t  activation_mode;     // ActivationMode enum
    uint8_t  ads_always_active;   // Even in touch mode, LT ADS keeps gyro active (0/1)
    uint8_t  gyro_space;          // GyroSpace enum
    uint8_t  invert_x;            // Invert horizontal yaw (0/1)
    uint8_t  invert_y;            // Invert vertical pitch (0/1)
    uint8_t  auto_calibrate;      // Auto stillness bias compensation (0/1)
    uint8_t  block_stick_during_gyro; // 0 = hybrid stick+gyro, 1 = suppress R-stick when gyro active
    uint8_t  triton_xinput_bridge;// Fallback XInput slot 0 + rumble bridge for Steam Controller 2026
    uint8_t  triton_disable_lizard; // Send LIZARD_MODE_OFF to Triton alongside IMU enable
    uint8_t  overlay_open;        // Written by F5 overlay (pause gyro camera aim while menu open)
    uint8_t  replace_right_stick; // Replace game's native right-stick aim with unified camera curve (0/1)
    uint8_t  stick_curve;         // StickCurve enum (0=Standard, 1=Linear, 2=Precision)
    uint8_t  stick_invert_y;      // Invert unified right-stick pitch (0/1)
    uint8_t  reserved_cfg0;
    uint8_t  reserved_cfg1;

    float    hipfire_sens;        // Real-World Sensitivity multiplier (1.0 = 1:1 world degrees)
    float    ads_scale;           // Multiplier when aiming down sights (sens_mode == 1)
    float    scope_scale;         // Multiplier in optics / scope (sens_mode == 2)
    float    vert_ratio;          // Vertical-to-horizontal sensitivity ratio (e.g. 0.75)
    float    tightening_deg_s;    // Gyro4All jitter tightening threshold in deg/s
    float    smoothing_ms;        // Exponential smoothing time constant in ms
    float    auto_cal_threshold;  // Max angular velocity (deg/s) considered still
    float    stick_sens_x;        // Unified right-stick max yaw speed (deg/s)
    float    stick_sens_y;        // Unified right-stick max pitch speed (deg/s)
    float    stick_deadzone;      // Unified right-stick radial deadzone [0.0..0.45]
    float    stick_ads_scale;     // Unified right-stick ADS multiplier
    float    stick_accel;         // Unified right-stick outer-rim acceleration boost [0.0=off..2.5]

    // Commands (F5 UI -> ASI)
    uint32_t calibrate_req_seq;   // Increment to trigger 0.5s still zero-bias calibration
    uint32_t reset_req_seq;       // Increment to reset gyro settings back to defaults

    // Live telemetry (ASI -> F5 UI)
    uint8_t  connected;           // 1 if a supported gyro HID controller is streaming
    uint8_t  device_kind;         // DeviceKind enum
    uint8_t  hook_attached;       // 1 if AICLASS_PC_F.dll+0x0A3E00 hook is active
    uint8_t  gyro_currently_active; // 1 if activation rule + foreground + active
    uint8_t  calib_state;         // CalibState enum
    uint8_t  current_sens_mode;   // 0=Hipfire, 1=ADS, 2=Scope
    uint8_t  active_touch_mask;   // bit0=RStick, bit1=RPad, bit2=LStick, bit3=LPad, bit4=RGrip, bit5=LGrip
    uint8_t  ads_lt_held;         // 1 if LT > threshold
    uint8_t  lb_held;             // 1 if LB held
    uint8_t  rb_held;             // 1 if RB held
    uint8_t  xinput_fallback_active; // 1 if Triton XInput bridge is driving slot 0
    uint8_t  triton_nav_suppress; // bit0=suppress desktop nav keys, bit1=suppress R-pad desktop mouse

    float    raw_dps[3];          // Latest raw deg/s (X, Y, Z)
    float    filtered_dps[2];     // Latest output (yaw_dps, pitch_dps)
    float    bias_dps[3];         // Current estimated zero-rate bias (deg/s)
    float    gravity_vec[3];      // Estimated up/gravity vector for Player Space

    uint32_t report_rate_hz;      // Measured HID packet rate
    uint32_t total_reports;       // Total HID IMU reports received
    char     device_name[64];     // UTF-8 device label
};
#pragma pack(pop)

static_assert(sizeof(GyroSharedMem) == 216, "GyroSharedMem size must stay synchronized with Rust F5 overlay");

struct Config {
    bool  enabled                 = true;
    int   activationMode          = ACT_TOUCH_ANY_RIGHT;
    bool  adsAlwaysActive         = true;
    int   gyroSpace               = SPACE_PLAYER_GRAVITY;
    float hipfireSens             = 2.20f;
    float adsScale                = 0.65f;
    float scopeScale              = 0.40f;
    float vertRatio               = 0.75f;
    bool  invertX                 = false;
    bool  invertY                 = false;
    float tighteningDegS          = 0.50f;
    float smoothingMs             = 4.0f;
    bool  autoCalibrate           = true;
    float autoCalThreshold        = 1.20f;
    bool  blockStickDuringGyro    = false;
    bool  tritonXInputBridge      = true;
    bool  tritonDisableLizard     = true;
    bool  replaceRightStick       = true;
    int   stickCurve              = CURVE_STANDARD;
    float stickSensX              = 220.0f;
    float stickSensY              = 150.0f;
    float stickDeadzone           = 0.10f;
    float stickAdsScale           = 0.55f;
    float stickAccel              = 0.0f;
    bool  stickInvertY            = false;
};

void Init(const Config& initialConfig, HMODULE exeModule, const std::filesystem::path& fixDir);
void OnAiClassLoaded(uintptr_t aiBase);
void Shutdown();
bool IsOverlayOpen();
bool IsSkipButtonDown();

} // namespace GyroAim
