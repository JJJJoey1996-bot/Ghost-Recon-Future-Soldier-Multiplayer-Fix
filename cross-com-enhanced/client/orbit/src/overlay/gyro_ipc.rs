//! Shared-memory IPC client for FutureSoldierFix.asi's native Yeti camera gyro module.
//!
//! Layout and size (`216` bytes) must match `GyroAim::GyroSharedMem` in
//! `futuresoldierfix/src/gyro_aim.hpp` byte-for-byte.

use std::ptr::{addr_of, addr_of_mut, NonNull};
use std::sync::atomic::{fence, Ordering};
use std::time::Instant;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Memory::MapViewOfFile;
use windows_sys::Win32::System::Memory::OpenFileMappingW;
use windows_sys::Win32::System::Memory::UnmapViewOfFile;
use windows_sys::Win32::System::Memory::FILE_MAP_ALL_ACCESS;
use windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS;

pub const GYRO_SHARED_MAGIC: u32 = 0x4759_5231; // "GYR1"
pub const GYRO_SHARED_VERSION: u32 = 3;

#[repr(C, packed(1))]
#[derive(Clone, Copy)]
pub struct GyroSharedMem {
    pub magic: u32,
    pub version: u32,
    pub struct_size: u32,
    pub config_seq: u32,

    pub enabled: u8,
    pub activation_mode: u8,
    pub ads_always_active: u8,
    pub gyro_space: u8,
    pub invert_x: u8,
    pub invert_y: u8,
    pub auto_calibrate: u8,
    pub block_stick_during_gyro: u8,
    pub triton_xinput_bridge: u8,
    pub triton_disable_lizard: u8,
    pub overlay_open: u8,
    pub replace_right_stick: u8,
    pub stick_curve: u8,
    pub stick_invert_y: u8,
    pub reserved_cfg0: u8,
    pub reserved_cfg1: u8,

    pub hipfire_sens: f32,
    pub ads_scale: f32,
    pub scope_scale: f32,
    pub vert_ratio: f32,
    pub tightening_deg_s: f32,
    pub smoothing_ms: f32,
    pub auto_cal_threshold: f32,
    pub stick_sens_x: f32,
    pub stick_sens_y: f32,
    pub stick_deadzone: f32,
    pub stick_ads_scale: f32,
    pub stick_accel: f32,

    pub calibrate_req_seq: u32,
    pub reset_req_seq: u32,

    pub connected: u8,
    pub device_kind: u8,
    pub hook_attached: u8,
    pub gyro_currently_active: u8,
    pub calib_state: u8,
    pub current_sens_mode: u8,
    pub active_touch_mask: u8,
    pub ads_lt_held: u8,
    pub lb_held: u8,
    pub rb_held: u8,
    pub xinput_fallback_active: u8,
    pub triton_nav_suppress: u8,

    pub raw_dps: [f32; 3],
    pub filtered_dps: [f32; 2],
    pub bias_dps: [f32; 3],
    pub gravity_vec: [f32; 3],

    pub report_rate_hz: u32,
    pub total_reports: u32,
    pub device_name: [u8; 64],
}

const _: () = assert!(std::mem::size_of::<GyroSharedMem>() == 216);

#[derive(Debug, Clone)]
pub struct GyroConfig {
    pub enabled: bool,
    pub activation_mode: usize,
    pub ads_always_active: bool,
    pub gyro_space: usize,
    pub hipfire_sens: f32,
    pub ads_scale: f32,
    pub scope_scale: f32,
    pub vert_ratio: f32,
    pub invert_x: bool,
    pub invert_y: bool,
    pub tightening_deg_s: f32,
    pub smoothing_ms: f32,
    pub auto_calibrate: bool,
    pub auto_cal_threshold: f32,
    pub block_stick_during_gyro: bool,
    pub triton_xinput_bridge: bool,
    pub triton_disable_lizard: bool,
    pub replace_right_stick: bool,
    pub stick_curve: usize,
    pub stick_sens_x: f32,
    pub stick_sens_y: f32,
    pub stick_deadzone: f32,
    pub stick_ads_scale: f32,
    pub stick_accel: f32,
    pub stick_invert_y: bool,
}

impl Default for GyroConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            activation_mode: 6, // Touch R-Stick or R-Pad (Steam Controller 2026)
            ads_always_active: true,
            gyro_space: 0, // Player Space (Gravity)
            hipfire_sens: 2.20,
            ads_scale: 0.65,
            scope_scale: 0.40,
            vert_ratio: 0.75,
            invert_x: false,
            invert_y: false,
            tightening_deg_s: 0.50,
            smoothing_ms: 4.0,
            auto_calibrate: true,
            auto_cal_threshold: 1.20,
            block_stick_during_gyro: false,
            triton_xinput_bridge: true,
            triton_disable_lizard: true,
            replace_right_stick: true,
            stick_curve: 0,
            stick_sens_x: 220.0,
            stick_sens_y: 150.0,
            stick_deadzone: 0.10,
            stick_ads_scale: 0.55,
            stick_accel: 0.0,
            stick_invert_y: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GyroTelemetry {
    pub ipc_connected: bool,
    pub connected: bool,
    pub device_kind: u8,
    pub hook_attached: bool,
    pub gyro_currently_active: bool,
    pub calib_state: u8,
    pub current_sens_mode: u8,
    pub active_touch_mask: u8,
    pub ads_lt_held: bool,
    pub lb_held: bool,
    pub rb_held: bool,
    pub xinput_fallback_active: bool,
    pub triton_nav_suppress: u8,
    pub raw_dps: [f32; 3],
    pub filtered_dps: [f32; 2],
    pub bias_dps: [f32; 3],
    pub gravity_vec: [f32; 3],
    pub report_rate_hz: u32,
    pub total_reports: u32,
    pub device_name: String,
    pub config_seq: u32,
}

pub struct GyroIpc {
    handle: Option<HANDLE>,
    view: Option<NonNull<GyroSharedMem>>,
    last_probe: Option<Instant>,
    last_synced_seq: u32,
}

unsafe impl Send for GyroIpc {}
unsafe impl Sync for GyroIpc {}

impl Default for GyroIpc {
    fn default() -> Self {
        Self {
            handle: None,
            view: None,
            last_probe: None,
            last_synced_seq: 0,
        }
    }
}

impl Drop for GyroIpc {
    fn drop(&mut self) {
        self.close();
    }
}

impl GyroIpc {
    fn close(&mut self) {
        if let Some(view) = self.view.take() {
            unsafe {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: view.as_ptr().cast(),
                });
            }
        }
        if let Some(h) = self.handle.take() {
            unsafe {
                CloseHandle(h);
            }
        }
    }

    fn ensure_connected(&mut self) -> bool {
        if self.view.is_some() {
            return true;
        }
        if self.last_probe.is_some_and(|t| t.elapsed().as_millis() < 500) {
            return false;
        }
        self.last_probe = Some(Instant::now());

        let name: Vec<u16> = "Local\\GRFSFix_GyroShared_v1"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let h = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, name.as_ptr()) };
        if h.is_null() {
            return false;
        }
        let mapped = unsafe { MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, std::mem::size_of::<GyroSharedMem>()) };
        let Some(ptr) = NonNull::new(mapped.Value.cast::<GyroSharedMem>()) else {
            unsafe { CloseHandle(h) };
            return false;
        };

        let header = unsafe { ptr.as_ptr().read_unaligned() };
        if header.magic != GYRO_SHARED_MAGIC
            || header.version != GYRO_SHARED_VERSION
            || header.struct_size as usize != std::mem::size_of::<GyroSharedMem>()
        {
            unsafe {
                UnmapViewOfFile(mapped);
                CloseHandle(h);
            }
            return false;
        }

        self.handle = Some(h);
        self.view = Some(ptr);
        true
    }

    pub fn poll(&mut self, cfg: &mut GyroConfig, overlay_open: bool) -> GyroTelemetry {
        if !self.ensure_connected() {
            return GyroTelemetry::default();
        }
        let Some(ptr) = self.view else {
            return GyroTelemetry::default();
        };

        let mem = unsafe { ptr.as_ptr().read_unaligned() };
        let want_open = u8::from(overlay_open);
        if mem.overlay_open != want_open {
            // Write only overlay_open byte; never overwrite telemetry/config across threads.
            unsafe {
                addr_of_mut!((*ptr.as_ptr()).overlay_open).write_volatile(want_open);
            }
        }

        if mem.config_seq != self.last_synced_seq && mem.config_seq != 0 {
            self.last_synced_seq = mem.config_seq;
            cfg.enabled = mem.enabled != 0;
            cfg.activation_mode = (mem.activation_mode as usize).min(7);
            cfg.ads_always_active = mem.ads_always_active != 0;
            cfg.gyro_space = (mem.gyro_space as usize).min(2);
            cfg.hipfire_sens = mem.hipfire_sens.clamp(0.1, 12.0);
            cfg.ads_scale = mem.ads_scale.clamp(0.05, 3.0);
            cfg.scope_scale = mem.scope_scale.clamp(0.05, 3.0);
            cfg.vert_ratio = mem.vert_ratio.clamp(0.1, 2.0);
            cfg.invert_x = mem.invert_x != 0;
            cfg.invert_y = mem.invert_y != 0;
            cfg.tightening_deg_s = mem.tightening_deg_s.clamp(0.0, 10.0);
            cfg.smoothing_ms = mem.smoothing_ms.clamp(0.0, 50.0);
            cfg.auto_calibrate = mem.auto_calibrate != 0;
            cfg.auto_cal_threshold = mem.auto_cal_threshold.clamp(0.1, 5.0);
            cfg.block_stick_during_gyro = mem.block_stick_during_gyro != 0;
            cfg.triton_xinput_bridge = mem.triton_xinput_bridge != 0;
            cfg.triton_disable_lizard = mem.triton_disable_lizard != 0;
            cfg.replace_right_stick = mem.replace_right_stick != 0;
            cfg.stick_curve = (mem.stick_curve as usize).min(2);
            cfg.stick_sens_x = mem.stick_sens_x.clamp(30.0, 720.0);
            cfg.stick_sens_y = mem.stick_sens_y.clamp(30.0, 720.0);
            cfg.stick_deadzone = mem.stick_deadzone.clamp(0.0, 0.45);
            cfg.stick_ads_scale = mem.stick_ads_scale.clamp(0.05, 2.0);
            cfg.stick_accel = mem.stick_accel.clamp(0.0, 2.5);
            cfg.stick_invert_y = mem.stick_invert_y != 0;
        }

        let end = mem.device_name.iter().position(|&b| b == 0).unwrap_or(mem.device_name.len());
        let dev_name = String::from_utf8_lossy(&mem.device_name[..end]).into_owned();

        GyroTelemetry {
            ipc_connected: true,
            connected: mem.connected != 0,
            device_kind: mem.device_kind,
            hook_attached: mem.hook_attached != 0,
            gyro_currently_active: mem.gyro_currently_active != 0,
            calib_state: mem.calib_state,
            current_sens_mode: mem.current_sens_mode,
            active_touch_mask: mem.active_touch_mask,
            ads_lt_held: mem.ads_lt_held != 0,
            lb_held: mem.lb_held != 0,
            rb_held: mem.rb_held != 0,
            xinput_fallback_active: mem.xinput_fallback_active != 0,
            triton_nav_suppress: mem.triton_nav_suppress,
            raw_dps: mem.raw_dps,
            filtered_dps: mem.filtered_dps,
            bias_dps: mem.bias_dps,
            gravity_vec: mem.gravity_vec,
            report_rate_hz: mem.report_rate_hz,
            total_reports: mem.total_reports,
            device_name: dev_name,
            config_seq: mem.config_seq,
        }
    }

    pub fn push_config(&mut self, cfg: &GyroConfig) {
        if !self.ensure_connected() {
            return;
        }
        let Some(ptr) = self.view else {
            return;
        };
        let p = ptr.as_ptr();
        unsafe {
            // Field-level writes only: never clobber overlay_open or ASI telemetry fields.
            addr_of_mut!((*p).enabled).write_unaligned(u8::from(cfg.enabled));
            addr_of_mut!((*p).activation_mode).write_unaligned((cfg.activation_mode as u8).min(7));
            addr_of_mut!((*p).ads_always_active).write_unaligned(u8::from(cfg.ads_always_active));
            addr_of_mut!((*p).gyro_space).write_unaligned((cfg.gyro_space as u8).min(2));
            addr_of_mut!((*p).invert_x).write_unaligned(u8::from(cfg.invert_x));
            addr_of_mut!((*p).invert_y).write_unaligned(u8::from(cfg.invert_y));
            addr_of_mut!((*p).auto_calibrate).write_unaligned(u8::from(cfg.auto_calibrate));
            addr_of_mut!((*p).block_stick_during_gyro).write_unaligned(u8::from(cfg.block_stick_during_gyro));
            addr_of_mut!((*p).triton_xinput_bridge).write_unaligned(u8::from(cfg.triton_xinput_bridge));
            addr_of_mut!((*p).triton_disable_lizard).write_unaligned(u8::from(cfg.triton_disable_lizard));
            addr_of_mut!((*p).hipfire_sens).write_unaligned(cfg.hipfire_sens.clamp(0.1, 12.0));
            addr_of_mut!((*p).ads_scale).write_unaligned(cfg.ads_scale.clamp(0.05, 3.0));
            addr_of_mut!((*p).scope_scale).write_unaligned(cfg.scope_scale.clamp(0.05, 3.0));
            addr_of_mut!((*p).vert_ratio).write_unaligned(cfg.vert_ratio.clamp(0.1, 2.0));
            addr_of_mut!((*p).tightening_deg_s).write_unaligned(cfg.tightening_deg_s.clamp(0.0, 10.0));
            addr_of_mut!((*p).smoothing_ms).write_unaligned(cfg.smoothing_ms.clamp(0.0, 50.0));
            addr_of_mut!((*p).auto_cal_threshold).write_unaligned(cfg.auto_cal_threshold.clamp(0.1, 5.0));
            addr_of_mut!((*p).replace_right_stick).write_unaligned(u8::from(cfg.replace_right_stick));
            addr_of_mut!((*p).stick_curve).write_unaligned((cfg.stick_curve as u8).min(2));
            addr_of_mut!((*p).stick_invert_y).write_unaligned(u8::from(cfg.stick_invert_y));
            addr_of_mut!((*p).stick_sens_x).write_unaligned(cfg.stick_sens_x.clamp(30.0, 720.0));
            addr_of_mut!((*p).stick_sens_y).write_unaligned(cfg.stick_sens_y.clamp(30.0, 720.0));
            addr_of_mut!((*p).stick_deadzone).write_unaligned(cfg.stick_deadzone.clamp(0.0, 0.45));
            addr_of_mut!((*p).stick_ads_scale).write_unaligned(cfg.stick_ads_scale.clamp(0.05, 2.0));
            addr_of_mut!((*p).stick_accel).write_unaligned(cfg.stick_accel.clamp(0.0, 2.5));
            fence(Ordering::Release);
            let prev_seq = addr_of!((*p).config_seq).read_unaligned();
            let next_seq = prev_seq.wrapping_add(1).max(1);
            addr_of_mut!((*p).config_seq).write_unaligned(next_seq);
            self.last_synced_seq = next_seq;
        }
    }

    pub fn request_calibrate(&mut self) {
        if !self.ensure_connected() {
            return;
        }
        if let Some(ptr) = self.view {
            let p = ptr.as_ptr();
            unsafe {
                let prev = addr_of!((*p).calibrate_req_seq).read_unaligned();
                let next = prev.wrapping_add(1).max(1);
                addr_of_mut!((*p).calibrate_req_seq).write_unaligned(next);
            }
        }
    }

    pub fn request_reset(&mut self, cfg: &mut GyroConfig) {
        *cfg = GyroConfig::default();
        self.push_config(cfg);
    }
}
