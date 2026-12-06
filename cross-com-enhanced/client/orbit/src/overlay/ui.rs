//! What the overlay draws: tactical two-pane panel and corner toasts inspired by
//! Cross-Com Enhanced aesthetics (`#0A0F14` dark slate + `#0D141B` sidebar + `#4FC3DC` cyan),
//! with custom PC Fix controls, filtered Steam SDR room browser, and hot-switching.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use hudhook::ImguiRenderLoop;
use hudhook::MessageFilter;
use imgui::Condition;
use imgui::FontId;
use imgui::StyleColor;
use imgui::StyleVar;
use imgui::Ui;
use log::error;
use log::info;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::WindowsAndMessaging::WM_ACTIVATEAPP;
use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE;

use super::gyro_ipc::GyroConfig;
use super::gyro_ipc::GyroIpc;
use super::gyro_ipc::GyroTelemetry;
use super::input;
use super::Reach;
use super::Status;

const DESIGN_HEIGHT: f32 = 1080.0;
const BODY_PX: f32 = 16.5;
const SMALL_PX: f32 = 13.5;
const HEADING_PX: f32 = 22.0;
const TOAST_FOR: Duration = Duration::from_secs(6);
const FADE: f32 = 0.25;
const MAX_TOASTS: usize = 4;
const VK_ESCAPE: u16 = 0x1B;

const fn rgb(hex: u32) -> [f32; 4] {
    [
        ((hex >> 16) & 0xFF) as f32 / 255.0,
        ((hex >> 8) & 0xFF) as f32 / 255.0,
        (hex & 0xFF) as f32 / 255.0,
        1.0,
    ]
}
const fn alpha(c: [f32; 4], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], a]
}

// Obsidian Black + Pure White + Arknights Hover Cyan-Blue palette
const BG: [f32; 4] = alpha(rgb(0x0A0C10), 0.97);
const SIDEBAR_BG: [f32; 4] = rgb(0x080A0E);
const CHROME_BG: [f32; 4] = rgb(0x07090C);
const CARD_BG: [f32; 4] = alpha(rgb(0x11151C), 0.78);
const CONTROL: [f32; 4] = alpha(rgb(0x161C26), 0.90);
const CONTROL_HOVER: [f32; 4] = alpha(rgb(0x1EC8FF), 0.16);
const LINE: [f32; 4] = alpha(rgb(0xFFFFFF), 0.11);
const CONTROL_LINE: [f32; 4] = alpha(rgb(0xFFFFFF), 0.20);
const SECTION_LINE: [f32; 4] = alpha(rgb(0xFFFFFF), 0.16);
const FG: [f32; 4] = rgb(0xFFFFFF);
const SOFT: [f32; 4] = rgb(0xC5CEDB);
const MUTED: [f32; 4] = rgb(0x7B8798);
const WHITE: [f32; 4] = rgb(0xFFFFFF);
const ACCENT: [f32; 4] = rgb(0x1EC8FF);
const ACCENT_SOFT: [f32; 4] = rgb(0x28B8F0);
const ACCENT_HOVER: [f32; 4] = rgb(0x52D6FF);
const ACCENT_DIM: [f32; 4] = alpha(rgb(0x1EC8FF), 0.18);
const SELECTED: [f32; 4] = alpha(rgb(0x1EC8FF), 0.12);
const BAD: [f32; 4] = rgb(0xF87171);
const WARN: [f32; 4] = rgb(0xFBBF24);
const GOOD: [f32; 4] = rgb(0x34D399);
const DIM: [f32; 4] = [0.0, 0.0, 0.0, 0.62];

static FOCUS_LOST: AtomicBool = AtomicBool::new(false);
static WINDOW_MOUSE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Lobby,
    Server,
    Account,
    Fix,
    Gyro,
    News,
    Help,
}

const NAV_ITEMS_ZH: [(Tab, &str, &str); 7] = [
    (Tab::Lobby, "LOBBY", "联机大厅"),
    (Tab::Server, "SERVER", "服务器"),
    (Tab::Account, "ACCOUNT", "账号"),
    (Tab::Fix, "PATCH", "补丁设置"),
    (Tab::Gyro, "GYRO", "陀螺仪"),
    (Tab::News, "NEWS", "公告"),
    (Tab::Help, "ABOUT", "帮助与关于"),
];

const NAV_ITEMS_EN: [(Tab, &str, &str); 7] = [
    (Tab::Lobby, "LOBBY", "Online Rooms"),
    (Tab::Server, "SERVER", "Network & Mode"),
    (Tab::Account, "ACCOUNT", "Identity"),
    (Tab::Fix, "PATCH", "Fix Settings"),
    (Tab::Gyro, "GYRO", "Gyro Aim"),
    (Tab::News, "NEWS", "Announcements"),
    (Tab::Help, "ABOUT", "Help & Credits"),
];

#[derive(Debug, Clone)]
struct FixSettings {
    uncap_fps: bool,
    borderless: bool,
    pause_on_focus_loss: bool,
    remove_ads_vignette: bool,
    fix_resolution: bool,
    fix_hud: bool,
    max_cpu_cores: i32,
    enable_interwise: bool,
    unlock_all_dlc: bool,
    unlock_all_content: bool,
    unlock_all_campaign_missions: bool,
    bypass_uplay_passport: bool,
    skip_intro_videos: bool,
    cutscene_skip: bool,
}

impl Default for FixSettings {
    fn default() -> Self {
        Self {
            uncap_fps: true,
            borderless: true,
            pause_on_focus_loss: false,
            remove_ads_vignette: false,
            fix_resolution: true,
            fix_hud: true,
            max_cpu_cores: 4,
            enable_interwise: true,
            unlock_all_dlc: true,
            unlock_all_content: true,
            unlock_all_campaign_missions: true,
            bypass_uplay_passport: true,
            skip_intro_videos: false,
            cutscene_skip: true,
        }
    }
}

fn game_dir_path() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok()?.parent().map(|p| p.to_path_buf())
}

fn parse_ini_bool(val: &str, default: bool) -> bool {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => true,
        "false" | "0" | "no" | "off" => false,
        _ => default,
    }
}

fn load_fix_settings() -> FixSettings {
    let mut cfg = FixSettings {
        skip_intro_videos: crate::config().skip_intro_videos,
        ..FixSettings::default()
    };
    let Some(dir) = game_dir_path() else {
        return cfg;
    };
    let ini_path = dir.join("plugins").join("FutureSoldierFix.ini");
    let Ok((raw, _)) = read_settings_text(&ini_path) else {
        return cfg;
    };
    let mut section = String::new();
    for line in raw.lines() {
        let no_comment = line.split(';').next().unwrap_or("").trim();
        if no_comment.is_empty() {
            continue;
        }
        if no_comment.starts_with('[') && no_comment.ends_with(']') {
            section = no_comment[1..no_comment.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = no_comment.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match (section.as_str(), key.as_str()) {
            ("borderless", "enabled") => cfg.borderless = parse_ini_bool(val, cfg.borderless),
            ("borderless", "pauseonfocusloss") => cfg.pause_on_focus_loss = parse_ini_bool(val, cfg.pause_on_focus_loss),
            ("uncap framerate", "enabled") => cfg.uncap_fps = parse_ini_bool(val, cfg.uncap_fps),
            ("remove ads vignette", "enabled") => cfg.remove_ads_vignette = parse_ini_bool(val, cfg.remove_ads_vignette),
            ("fix resolution", "enabled") => cfg.fix_resolution = parse_ini_bool(val, cfg.fix_resolution),
            ("fix hud", "enabled") => cfg.fix_hud = parse_ini_bool(val, cfg.fix_hud),
            ("system", "maxcpucores") | ("system", "max_cpu_cores") => {
                if let Ok(n) = val.parse::<i32>() {
                    cfg.max_cpu_cores = n.clamp(0, 32);
                }
            }
            ("localization", "enableinterwise") | ("localization", "enablezhcn") => {
                cfg.enable_interwise = parse_ini_bool(val, cfg.enable_interwise);
            }
            ("unlocks", "unlockalldlc") => cfg.unlock_all_dlc = parse_ini_bool(val, cfg.unlock_all_dlc),
            ("unlocks", "unlockallcontent") => cfg.unlock_all_content = parse_ini_bool(val, cfg.unlock_all_content),
            ("unlocks", "unlockallcampaignmissions") => {
                cfg.unlock_all_campaign_missions = parse_ini_bool(val, cfg.unlock_all_campaign_missions);
            }
            ("unlocks", "bypassuplaypassport") => cfg.bypass_uplay_passport = parse_ini_bool(val, cfg.bypass_uplay_passport),
            ("cutscene skip", "enabled") => cfg.cutscene_skip = parse_ini_bool(val, cfg.cutscene_skip),
            _ => {}
        }
    }
    cfg
}

fn load_gyro_settings() -> GyroConfig {
    let mut cfg = GyroConfig::default();
    let Some(dir) = game_dir_path() else {
        return cfg;
    };
    let ini_path = dir.join("plugins").join("FutureSoldierFix.ini");
    let Ok((raw, _)) = read_settings_text(&ini_path) else {
        return cfg;
    };
    let mut section = String::new();
    for line in raw.lines() {
        let no_comment = line.split(';').next().unwrap_or("").trim();
        if no_comment.is_empty() {
            continue;
        }
        if no_comment.starts_with('[') && no_comment.ends_with(']') {
            section = no_comment[1..no_comment.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        if section != "gyro" {
            continue;
        }
        let Some((k, v)) = no_comment.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "enabled" => cfg.enabled = parse_ini_bool(val, cfg.enabled),
            "activationmode" => if let Ok(n) = val.parse::<usize>() { cfg.activation_mode = n.min(7); },
            "adsalwaysactive" => cfg.ads_always_active = parse_ini_bool(val, cfg.ads_always_active),
            "gyrospace" => if let Ok(n) = val.parse::<usize>() { cfg.gyro_space = n.min(2); },
            "hipfiresensitivity" => if let Ok(f) = val.parse::<f32>() { cfg.hipfire_sens = f.clamp(0.1, 12.0); },
            "adsscale" => if let Ok(f) = val.parse::<f32>() { cfg.ads_scale = f.clamp(0.05, 3.0); },
            "scopescale" => if let Ok(f) = val.parse::<f32>() { cfg.scope_scale = f.clamp(0.05, 3.0); },
            "verticalratio" => if let Ok(f) = val.parse::<f32>() { cfg.vert_ratio = f.clamp(0.1, 2.0); },
            "invertx" => cfg.invert_x = parse_ini_bool(val, cfg.invert_x),
            "inverty" => cfg.invert_y = parse_ini_bool(val, cfg.invert_y),
            "tighteningdegpersec" => if let Ok(f) = val.parse::<f32>() { cfg.tightening_deg_s = f.clamp(0.0, 10.0); },
            "smoothingms" => if let Ok(f) = val.parse::<f32>() { cfg.smoothing_ms = f.clamp(0.0, 50.0); },
            "autocalibrate" => cfg.auto_calibrate = parse_ini_bool(val, cfg.auto_calibrate),
            "autocalthreshold" => if let Ok(f) = val.parse::<f32>() { cfg.auto_cal_threshold = f.clamp(0.1, 5.0); },
            "blockstickduringgyro" => cfg.block_stick_during_gyro = parse_ini_bool(val, cfg.block_stick_during_gyro),
            "tritonxinputbridge" => cfg.triton_xinput_bridge = parse_ini_bool(val, cfg.triton_xinput_bridge),
            "tritondisablelizard" => cfg.triton_disable_lizard = parse_ini_bool(val, cfg.triton_disable_lizard),
            "replacerightstick" => cfg.replace_right_stick = parse_ini_bool(val, cfg.replace_right_stick),
            "stickcurve" => if let Ok(n) = val.parse::<usize>() { cfg.stick_curve = n.min(2); },
            "sticksensitivityx" => if let Ok(f) = val.parse::<f32>() { cfg.stick_sens_x = f.clamp(30.0, 720.0); },
            "sticksensitivityy" => if let Ok(f) = val.parse::<f32>() { cfg.stick_sens_y = f.clamp(30.0, 720.0); },
            "stickdeadzone" => if let Ok(f) = val.parse::<f32>() { cfg.stick_deadzone = f.clamp(0.0, 0.45); },
            "stickadsscale" => if let Ok(f) = val.parse::<f32>() { cfg.stick_ads_scale = f.clamp(0.05, 2.0); },
            "stickacceleration" => if let Ok(f) = val.parse::<f32>() { cfg.stick_accel = f.clamp(0.0, 2.5); },
            "stickinverty" => cfg.stick_invert_y = parse_ini_bool(val, cfg.stick_invert_y),
            _ => {}
        }
    }
    cfg
}

/// How a settings file was stored, so that rewriting it keeps it that way.
#[derive(Clone, Copy)]
enum TextEncoding {
    Utf8 { bom: bool },
    /// Not UTF-8 (an ANSI/GBK save from an old Notepad, say): each byte is held as the char of the
    /// same value, so the bytes nobody edits are written back as they were.
    Bytes,
}

/// Reads a settings file. A missing one is empty; any other failure is an error, so that a file
/// which is there is never rewritten from nothing.
fn read_settings_text(path: &std::path::Path) -> Result<(String, TextEncoding), String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((String::new(), TextEncoding::Utf8 { bom: false }));
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let (body, bom) = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (rest, true),
        None => (&bytes[..], false),
    };
    Ok(match std::str::from_utf8(body) {
        Ok(text) => (text.to_owned(), TextEncoding::Utf8 { bom }),
        Err(_) => (bytes.iter().map(|&b| char::from(b)).collect(), TextEncoding::Bytes),
    })
}

/// Writes a settings file through a temporary file and a rename, so that a crash or a full disk
/// can't leave it half written.
fn write_settings_text(path: &std::path::Path, text: &str, enc: TextEncoding) -> Result<(), String> {
    let bytes: Vec<u8> = match enc {
        TextEncoding::Utf8 { bom } => {
            let mut out = Vec::with_capacity(text.len() + 3);
            if bom {
                out.extend_from_slice(b"\xEF\xBB\xBF");
            }
            out.extend_from_slice(text.as_bytes());
            out
        }
        TextEncoding::Bytes => text
            .chars()
            .map(|c| u8::try_from(u32::from(c)))
            .collect::<Result<_, _>>()
            .map_err(|_| format!("{} isn't UTF-8: save it as UTF-8 first", path.display()))?,
    };
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    std::fs::write(&tmp, bytes)
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
}

/// A settings file couldn't be written, and why, in the overlay's language.
fn save_failed(zh: bool, e: &dyn std::fmt::Display) -> String {
    if zh {
        format!("保存失败：{e}")
    } else {
        format!("Couldn't save: {e}")
    }
}

/// `s` as a TOML basic string.
fn toml_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' || c == '\u{7f}' => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn update_ini_values(path: &std::path::Path, updates: &[(&str, &str, String)]) -> Result<(), String> {
    let (raw, enc) = read_settings_text(path)?;
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = if raw.is_empty() {
        Vec::new()
    } else {
        raw.lines().map(|s| s.to_owned()).collect()
    };

    for (target_sec, target_key, new_val) in updates {
        let target_sec_low = target_sec.to_ascii_lowercase();
        let target_key_low = target_key.to_ascii_lowercase();
        let mut cur_sec = String::new();
        let mut sec_start: Option<usize> = None;
        let mut sec_end: usize = lines.len();
        let mut found_idx: Option<usize> = None;

        for (i, line) in lines.iter().enumerate() {
            let trimmed = line.split(';').next().unwrap_or("").trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                let sname = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
                if sec_start.is_some() && cur_sec == target_sec_low {
                    sec_end = i;
                    break;
                }
                cur_sec = sname;
                if cur_sec == target_sec_low {
                    sec_start = Some(i);
                }
                continue;
            }
            if cur_sec == target_sec_low {
                if let Some((k, _)) = trimmed.split_once('=') {
                    if k.trim().to_ascii_lowercase() == target_key_low {
                        found_idx = Some(i);
                        break;
                    }
                }
            }
        }

        let formatted = format!("{target_key} = {new_val}");
        if let Some(idx) = found_idx {
            lines[idx] = formatted;
        } else if sec_start.is_some() {
            lines.insert(sec_end, formatted);
        } else {
            if !lines.is_empty() && !lines.last().unwrap().is_empty() {
                lines.push(String::new());
            }
            lines.push(format!("[{target_sec}]"));
            lines.push(formatted);
        }
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let out = lines.join(nl) + nl;
    write_settings_text(path, &out, enc)
}

fn update_toml_values(path: &std::path::Path, updates: &[(&str, String)]) -> Result<(), String> {
    let (raw, enc) = read_settings_text(path)?;
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = if raw.is_empty() {
        Vec::new()
    } else {
        raw.lines().map(|s| s.to_owned()).collect()
    };

    for (key, new_val) in updates {
        let mut replaced = false;
        for line in &mut lines {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') || trimmed.is_empty() {
                continue;
            }
            if let Some((lhs, _)) = trimmed.split_once('=') {
                if lhs.trim() == *key {
                    *line = format!("{key} = {new_val}");
                    replaced = true;
                    break;
                }
            }
        }
        if !replaced {
            lines.push(format!("{key} = {new_val}"));
        }
    }
    let out = lines.join(nl) + nl;
    write_settings_text(path, &out, enc)
}

fn remove_toml_keys(path: &std::path::Path, keys: &[&str]) -> Result<(), String> {
    let (raw, enc) = read_settings_text(path)?;
    if raw.is_empty() {
        return Ok(());
    }
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let filtered: Vec<&str> = raw
        .lines()
        .filter(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') || trimmed.is_empty() {
                return true;
            }
            if let Some((lhs, _)) = trimmed.split_once('=') {
                let k = lhs.trim();
                return !keys.contains(&k);
            }
            true
        })
        .collect();
    let out = filtered.join(nl) + nl;
    write_settings_text(path, &out, enc)
}

fn valid_account_name(name: &str) -> bool {
    (1..=32).contains(&name.chars().count())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn sanitize_steam_persona(persona: &str, steam_id: u64) -> String {
    let clean: String = persona
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(32)
        .collect();
    if clean.is_empty() {
        format!("Ghost_{:04X}", steam_id & 0xFFFF)
    } else {
        clean
    }
}

fn mode_label(mode: &str, zh: bool) -> (&'static str, [f32; 4]) {
    match mode.trim().to_ascii_lowercase().as_str() {
        "guerrilla" => (if zh { "游击战" } else { "GUERRILLA" }, WARN),
        "pvp" => (if zh { "多人对抗" } else { "PVP" }, GOOD),
        _ => (if zh { "战役合作" } else { "CO-OP" }, ACCENT),
    }
}

fn draw_shadow_text(dl: &imgui::DrawListMut<'_>, pos: [f32; 2], col: [f32; 4], text: &str, s: f32) {
    let sh_deep = alpha(rgb(0x000000), 0.88 * col[3]);
    let sh_soft = alpha(rgb(0x000000), 0.48 * col[3]);
    dl.add_text([pos[0] + 1.5 * s, pos[1] + 2.0 * s], sh_deep, text);
    dl.add_text([pos[0] + 2.8 * s, pos[1] + 3.0 * s], sh_soft, text);
    dl.add_text([pos[0] - 0.8 * s, pos[1] + 1.0 * s], sh_soft, text);
    dl.add_text(pos, col, text);
}

#[derive(Default)]
struct BannerTextures {
    sidebars: [Option<imgui::TextureId>; 5],
}

fn load_bmp_rgba(path: &std::path::Path) -> Option<(Vec<u8>, u32, u32)> {
    let bytes = std::fs::read(path).ok()?;
    decode_bmp_rgba(&bytes)
}

fn decode_bmp_rgba(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    if bytes.len() < 54 || &bytes[0..2] != b"BM" {
        return None;
    }
    let data_offset = u32::from_le_bytes(bytes[10..14].try_into().ok()?) as usize;
    let dib_size = u32::from_le_bytes(bytes[14..18].try_into().ok()?);
    if dib_size < 40 {
        return None;
    }
    let width_i32 = i32::from_le_bytes(bytes[18..22].try_into().ok()?);
    let height_i32 = i32::from_le_bytes(bytes[22..26].try_into().ok()?);
    let bpp = u16::from_le_bytes(bytes[28..30].try_into().ok()?);
    let compression = u32::from_le_bytes(bytes[30..34].try_into().ok()?);

    if width_i32 <= 0 || height_i32 == 0 {
        return None;
    }
    let width = width_i32 as u32;
    let top_down = height_i32 < 0;
    let height = height_i32.unsigned_abs();
    if width > 4096 || height > 4096 {
        return None;
    }
    if !matches!((bpp, compression), (24, 0) | (32, 0) | (32, 3)) {
        return None;
    }

    let bytes_pp = (bpp / 8) as usize;
    let row_stride = ((width as usize * bytes_pp) + 3) & !3;
    let needed = data_offset.checked_add(row_stride.checked_mul(height as usize)?)?;
    if bytes.len() < needed {
        return None;
    }

    let pixel_count = (width as usize).checked_mul(height as usize)?;
    let mut out = vec![0u8; pixel_count.checked_mul(4)?];
    let mut any_nonzero_alpha = false;

    for y in 0..(height as usize) {
        let src_y = if top_down { y } else { (height as usize) - 1 - y };
        let src_row = data_offset + src_y * row_stride;
        let dst_row = y * (width as usize) * 4;
        for x in 0..(width as usize) {
            let s = src_row + x * bytes_pp;
            let d = dst_row + x * 4;
            let b = bytes[s];
            let g = bytes[s + 1];
            let r = bytes[s + 2];
            let a = if bytes_pp == 4 { bytes[s + 3] } else { 255 };
            if a != 0 {
                any_nonzero_alpha = true;
            }
            out[d] = r;
            out[d + 1] = g;
            out[d + 2] = b;
            out[d + 3] = a;
        }
    }

    if bytes_pp == 4 && !any_nonzero_alpha {
        for px in out.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }

    Some((out, width, height))
}

struct Fonts {
    strong: FontId,
    small: FontId,
    heading: FontId,
}

unsafe impl Send for Fonts {}
unsafe impl Sync for Fonts {}

struct ShownToast {
    toast: super::Toast,
    since: Option<Instant>,
}

pub(super) struct Overlay {
    key: &'static str,
    vk: u16,
    zh: bool,
    open: bool,
    tab: Tab,
    key_was_down: bool,
    esc_was_down: bool,
    fonts: Option<Fonts>,
    banners: BannerTextures,
    font_scale: f32,
    s: f32,
    status: Status,
    status_version: u32,
    toasts: Vec<ShownToast>,
    community_server_input: String,
    mode_switch_msg: Option<(String, bool)>,
    steam_lobby_mode_input: String,
    peer_address_input: String,
    username_input: String,
    account_msg: Option<(String, bool)>,
    fix: FixSettings,
    fix_save_msg: Option<(String, bool)>,
    gyro: GyroConfig,
    gyro_tel: GyroTelemetry,
    gyro_ipc: GyroIpc,
    gyro_save_msg: Option<(String, bool)>,
    room_mode_input: String,
    last_room_poll: Option<Instant>,
    lan_ip_input: String,
    lan_msg: Option<(String, bool)>,
    credit_msg: Option<String>,
    /// The QQ group's number was copied (or not), and when: said under its button for a while.
    qq_copied: Option<(bool, Instant)>,
    broken: bool,
    first_frame: bool,
}

impl Overlay {
    pub(super) fn new(key: &'static str, vk: u16, zh: bool) -> Self {
        let hint = super::Toast {
            text: if zh {
                format!("Cross-Com：按 {key} 打开控制台与联机大厅")
            } else {
                format!("Cross-Com: {key} opens the console")
            },
            bad: false,
        };
        let cfg = crate::config();
        let initial_server = cfg
            .server
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("127.0.0.1") && !s.eq_ignore_ascii_case("localhost"))
            .unwrap_or("grfs-test.jdevwebb.net")
            .to_owned();
        let initial_lobby_mode = match cfg.steam_lobby_mode.trim().to_ascii_lowercase().as_str() {
            "host" => "host".to_owned(),
            "join" => "join".to_owned(),
            _ => "auto".to_owned(),
        };
        let initial_peer_ip = cfg.peer_address.map(|ip| ip.to_string()).unwrap_or_default();
        let initial_username = cfg.username.clone();
        let initial_lan_ip = cfg
            .server
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("127.0.0.1") && !s.eq_ignore_ascii_case("localhost"))
            .unwrap_or("")
            .to_owned();
        Self {
            key,
            vk,
            zh,
            open: false,
            tab: Tab::Lobby,
            key_was_down: false,
            esc_was_down: false,
            fonts: None,
            banners: BannerTextures::default(),
            font_scale: 1.0,
            s: 1.0,
            status: Status::default(),
            status_version: 0,
            toasts: vec![ShownToast { toast: hint, since: None }],
            community_server_input: initial_server,
            mode_switch_msg: None,
            steam_lobby_mode_input: initial_lobby_mode,
            peer_address_input: initial_peer_ip,
            username_input: initial_username,
            account_msg: None,
            fix: load_fix_settings(),
            fix_save_msg: None,
            gyro: load_gyro_settings(),
            gyro_tel: GyroTelemetry::default(),
            gyro_ipc: GyroIpc::default(),
            gyro_save_msg: None,
            room_mode_input: String::from("coop"),
            last_room_poll: None,
            lan_ip_input: initial_lan_ip,
            lan_msg: None,
            credit_msg: None,
            qq_copied: None,
            broken: false,
            first_frame: true,
        }
    }

    fn px(&self, v: f32) -> f32 {
        (v * self.s).round()
    }

    /// Switches the overlay (and its notices) to Chinese or English at once, and keeps the choice
    /// in crosscom.toml's `language` for the next start. Only what this PC shows changes.
    fn set_language(&mut self, zh: bool) {
        self.zh = zh;
        crate::set_zh(zh);
        let value = if zh { "zh-CN" } else { "en" };
        match game_dir_path() {
            Some(dir) => match update_toml_values(&dir.join("crosscom.toml"), &[("language", toml_str(value))]) {
                Ok(()) => info!("Overlay: language set to {value} (saved to crosscom.toml)"),
                Err(e) => error!("Overlay: language set to {value} for this run; couldn't save it to crosscom.toml: {e}"),
            },
            None => error!("Overlay: language set to {value} for this run; no game folder to save it in"),
        }
    }

    fn set_open(&mut self, open: bool, closing_key: u16) {
        if self.open == open {
            return;
        }
        self.open = open;
        if open {
            crate::lan::probe_now();
            if crate::steam_sdr::is_enabled() {
                crate::steam_sdr::refresh_lobbies();
                self.last_room_poll = Some(Instant::now());
            } else {
                super::refresh_server_info();
            }
        } else {
            input::hold_until_released(closing_key);
        }
        input::set_open(open);
        info!("Overlay {}", if open { "opened" } else { "closed" });
    }

    fn poll_keys(&mut self) {
        let key = input::key_down(self.vk);
        let esc = input::key_down(VK_ESCAPE);
        let in_front = input::game_in_front();
        if key && !self.key_was_down && in_front {
            self.set_open(!self.open, self.vk);
        } else if esc && !self.esc_was_down && self.open {
            self.set_open(false, VK_ESCAPE);
        }
        self.key_was_down = key;
        self.esc_was_down = esc;
    }

    fn direct_input_mouse(&self, io: &mut imgui::Io) {
        let (dx, dy, wheel, buttons) = input::take_mouse();
        if WINDOW_MOUSE.load(Ordering::Relaxed) {
            return;
        }
        let [w, h] = io.display_size;
        let [x, y] = io.mouse_pos;
        let (x, y) = if x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0 {
            (x, y)
        } else {
            (w / 2.0, h / 2.0)
        };
        if dx != 0 || dy != 0 {
            io.add_mouse_pos_event([(x + dx as f32).clamp(0.0, w), (y + dy as f32).clamp(0.0, h)]);
        }
        if wheel != 0 {
            io.add_mouse_wheel_event([0.0, wheel as f32 / 120.0]);
        }
        for (bit, button) in [imgui::MouseButton::Left, imgui::MouseButton::Right, imgui::MouseButton::Middle]
            .into_iter()
            .enumerate()
        {
            let down = buttons & (1 << bit) != 0;
            if io.mouse_down[bit] != down {
                io.add_mouse_button_event(button, down);
            }
        }
    }

    fn frame(&mut self, ui: &Ui) {
        self.poll_keys();
        input::set_open(self.open);
        self.gyro_tel = self.gyro_ipc.poll(&mut self.gyro, self.open);
        input::set_triton_suppress(if self.open { 0 } else { self.gyro_tel.triton_nav_suppress });
        if let Some((version, status)) = super::status_since(self.status_version) {
            self.status_version = version;
            self.status = status;
        }
        crate::lobby::tick();
        self.toasts
            .extend(super::take_toasts().into_iter().map(|toast| ShownToast { toast, since: None }));
        if self.open {
            if crate::steam_sdr::is_enabled()
                && self.last_room_poll.is_none_or(|t| t.elapsed() >= Duration::from_secs(12))
            {
                crate::steam_sdr::refresh_lobbies();
                self.last_room_poll = Some(Instant::now());
            }
            self.panel(ui);
        }
        self.show_toasts(ui);
    }

    // ---------- Tactical Two-Pane Shell ----------

    fn panel(&mut self, ui: &Ui) {
        let [w, h] = ui.io().display_size;
        ui.get_background_draw_list().add_rect([0.0, 0.0], [w, h], DIM).filled(true).build();
        let panel_w = self.px(960.0).min(w - 32.0);
        let panel_h = self.px(630.0).min(h - 32.0);
        let _pad = ui.push_style_var(StyleVar::WindowPadding([0.0, 0.0]));
        let _gap = ui.push_style_var(StyleVar::ItemSpacing([0.0, 0.0]));
        let _border = ui.push_style_color(StyleColor::Border, CONTROL_LINE);

        ui.window("##crosscom-panel")
            .no_decoration()
            .movable(false)
            .position([w / 2.0, h / 2.0], Condition::Always)
            .position_pivot([0.5, 0.5])
            .size([panel_w, panel_h], Condition::Always)
            .build(|| {
                let top_h = self.px(42.0);
                let bot_h = self.px(32.0);
                let body_h = (panel_h - top_h - bot_h).max(160.0);
                let sidebar_w = self.px(250.0);
                let content_w = (panel_w - sidebar_w).max(200.0);

                self.draw_top_chrome(ui, panel_w, top_h);

                // Middle region: left sidebar (with switching Ghost Recon banner) + right light workspace
                let row_origin = ui.cursor_screen_pos();
                ui.child_window("##crosscom-sidebar")
                    .size([sidebar_w, body_h])
                    .border(false)
                    .build(|| {
                        let [sx0, sy0] = row_origin;
                        let sx1 = sx0 + sidebar_w;
                        let sy1 = sy0 + body_h;
                        let fade_start = sx0 + sidebar_w * 0.56;
                        {
                            let dl = ui.get_window_draw_list();
                            dl.add_rect([sx0, sy0], [sx1, sy1], SIDEBAR_BG).filled(true).build();
                            if let Some(tex) = self.sidebar_for(self.tab) {
                                dl.add_image(tex, [sx0, sy0], [sx1, sy1]).build();
                                // Subtle dark tint over artwork on left, smoothly melting into panel black (#0A0C10) on right
                                dl.add_rect_filled_multicolor(
                                    [sx0, sy0],
                                    [fade_start, sy1],
                                    alpha(rgb(0x05070A), 0.42),
                                    alpha(rgb(0x0A0C10), 0.62),
                                    alpha(rgb(0x0A0C10), 0.62),
                                    alpha(rgb(0x05070A), 0.42),
                                );
                                dl.add_rect_filled_multicolor(
                                    [fade_start, sy0],
                                    [sx1, sy1],
                                    alpha(rgb(0x0A0C10), 0.62),
                                    alpha(rgb(0x0A0C10), 0.98),
                                    alpha(rgb(0x0A0C10), 0.98),
                                    alpha(rgb(0x0A0C10), 0.62),
                                );
                                // Top & bottom edge vignettes
                                dl.add_rect_filled_multicolor(
                                    [sx0, sy0],
                                    [sx1, sy0 + self.px(96.0)],
                                    alpha(rgb(0x05070A), 0.78),
                                    alpha(rgb(0x05070A), 0.78),
                                    alpha(rgb(0x05070A), 0.0),
                                    alpha(rgb(0x05070A), 0.0),
                                );
                                dl.add_rect_filled_multicolor(
                                    [sx0, sy1 - self.px(96.0)],
                                    [sx1, sy1],
                                    alpha(rgb(0x05070A), 0.0),
                                    alpha(rgb(0x05070A), 0.0),
                                    alpha(rgb(0x05070A), 0.85),
                                    alpha(rgb(0x05070A), 0.85),
                                );
                            }
                        }
                        self.draw_sidebar(ui, sidebar_w);
                    });

                ui.same_line();
                let _pad_body = ui.push_style_var(StyleVar::WindowPadding([self.px(26.0), self.px(18.0)]));
                let _gap_body = ui.push_style_var(StyleVar::ItemSpacing([self.px(10.0), self.px(8.0)]));
                ui.child_window("##crosscom-page")
                    .size([content_w, body_h])
                    .border(false)
                    .build(|| {
                        self.draw_page_header(ui);
                        match self.tab {
                            Tab::Lobby => {
                                self.lobby_page(ui);
                                self.qq_group(ui);
                            }
                            Tab::Server => self.server_page(ui),
                            Tab::Account => self.account_page(ui),
                            Tab::Fix => self.fix_page(ui),
                            Tab::Gyro => self.gyro_page(ui),
                            Tab::News => self.news_page(ui),
                            Tab::Help => self.help_page(ui),
                        }
                    });
                drop(_gap_body);
                drop(_pad_body);

                self.draw_bottom_chrome(ui, panel_w, bot_h);
            });
    }

    fn sidebar_for(&self, tab: Tab) -> Option<imgui::TextureId> {
        let idx = match tab {
            Tab::Lobby | Tab::Help => 0,
            Tab::Server => 1,
            Tab::Account | Tab::News => 2,
            Tab::Fix => 3,
            Tab::Gyro => 4,
        };
        self.banners.sidebars[idx]
    }

    fn draw_crosscom_mark(&self, dl: &imgui::DrawListMut<'_>, x: f32, y: f32, sz: f32) {
        dl.add_rect([x, y], [x + sz, y + sz], alpha(ACCENT, 0.14))
            .filled(true)
            .build();
        dl.add_rect([x, y], [x + sz, y + sz], alpha(ACCENT, 0.55))
            .thickness(1.0)
            .build();
        let cx = x + sz * 0.5;
        let cy = y + sz * 0.5;
        let d = sz * 0.25;
        let r = self.px(1.6);
        dl.add_circle([cx, cy], r * 1.25, ACCENT).filled(true).build();
        dl.add_circle([cx - d, cy], r, WHITE).filled(true).build();
        dl.add_circle([cx + d, cy], r, WHITE).filled(true).build();
        dl.add_circle([cx, cy - d], r, WHITE).filled(true).build();
        dl.add_circle([cx, cy + d], r, WHITE).filled(true).build();
    }

    fn draw_top_chrome(&mut self, ui: &Ui, width: f32, height: f32) {
        let p = ui.cursor_screen_pos();
        {
            let dl = ui.get_window_draw_list();
            dl.add_rect(p, [p[0] + width, p[1] + height], CHROME_BG).filled(true).build();
            dl.add_line([p[0], p[1] + height - 1.0], [p[0] + width, p[1] + height - 1.0], LINE)
                .thickness(1.0)
                .build();

            let mark_sz = self.px(20.0);
            self.draw_crosscom_mark(&dl, p[0] + self.px(16.0), p[1] + (height - mark_sz) * 0.5, mark_sz);
        }

        ui.set_cursor_screen_pos([p[0] + self.px(44.0), p[1] + self.px(12.0)]);
        if let Some(fonts) = &self.fonts {
            let _f = ui.push_font(fonts.small);
            ui.text_colored(FG, "CROSS-COM");
            ui.same_line_with_pos(self.px(140.0));
            ui.text_colored(ACCENT, "PC FIX v1.8");
        } else {
            ui.text_colored(FG, "CROSS-COM  PC FIX v1.8");
        }

        // Top quick-tab links (pure white -> cyan on hover/active, sharp 2px cyan bottom underline, no boxes)
        let quick_tabs: [(Tab, &str); 3] = if self.zh {
            [(Tab::Lobby, "联机大厅"), (Tab::Server, "服务器"), (Tab::Fix, "补丁设置")]
        } else {
            [(Tab::Lobby, "Lobby"), (Tab::Server, "Server"), (Tab::Fix, "Fix Settings")]
        };
        let mut qx = p[0] + self.px(268.0);
        for (idx, (t, lbl)) in quick_tabs.into_iter().enumerate() {
            let tw = ui.calc_text_size(lbl)[0] + self.px(20.0);
            let th = height - self.px(4.0);
            ui.set_cursor_screen_pos([qx, p[1] + self.px(2.0)]);
            if ui.invisible_button(format!("##top-tab-{idx}"), [tw, th]) {
                self.tab = t;
            }
            let hovered = ui.is_item_hovered();
            let active = self.tab == t;
            let dl = ui.get_window_draw_list();
            let text_col = if active || hovered { ACCENT } else { FG };
            dl.add_text([qx + self.px(10.0), p[1] + self.px(12.0)], text_col, lbl);
            if active {
                dl.add_rect(
                    [qx + self.px(8.0), p[1] + height - self.px(2.5)],
                    [qx + tw - self.px(8.0), p[1] + height - 0.5],
                    ACCENT,
                )
                .filled(true)
                .build();
            }
            qx += tw + self.px(8.0);
        }

        let hint = if self.zh {
            format!("{} / Esc 关闭", self.key)
        } else {
            format!("{} / Esc to close", self.key)
        };
        let hw = ui.calc_text_size(&hint)[0];
        let close_sz = self.px(24.0);
        let close_x = p[0] + width - close_sz - self.px(14.0);
        let close_y = p[1] + (height - close_sz) * 0.5;
        ui.set_cursor_screen_pos([close_x - hw - self.px(12.0), p[1] + self.px(12.0)]);
        if let Some(fonts) = &self.fonts {
            let _f = ui.push_font(fonts.small);
            ui.text_colored(MUTED, &hint);
        } else {
            ui.text_colored(MUTED, &hint);
        }

        ui.set_cursor_screen_pos([close_x, close_y]);
        if ui.invisible_button("##close-top-x", [close_sz, close_sz]) {
            self.set_open(false, 0);
        }
        let close_hovered = ui.is_item_hovered();
        {
            let dl = ui.get_window_draw_list();
            let cx = close_x + close_sz * 0.5;
            let cy = close_y + close_sz * 0.5;
            let d = self.px(5.0);
            let x_col = if close_hovered { ACCENT } else { FG };
            dl.add_line([cx - d, cy - d], [cx + d, cy + d], x_col).thickness(1.8).build();
            dl.add_line([cx - d, cy + d], [cx + d, cy - d], x_col).thickness(1.8).build();
        }
        ui.set_cursor_screen_pos([p[0], p[1] + height]);
    }

    fn draw_bottom_chrome(&self, ui: &Ui, width: f32, height: f32) {
        let p = ui.cursor_screen_pos();
        let sdr = crate::steam_sdr::status();
        let lan = crate::lan::status();
        let cfg = crate::config();
        let (dot_col, summary) = if sdr.enabled {
            let role = if sdr.lobby_id == 0 {
                if self.zh { "未入房" } else { "Idle" }
            } else if sdr.lobby_owner == 0 || sdr.lobby_owner == sdr.local_steam_id {
                if self.zh { "房主" } else { "Host" }
            } else {
                if self.zh { "成员" } else { "Client" }
            };
            let link = if sdr.lobby_owner != 0 && sdr.lobby_owner != sdr.local_steam_id && sdr.host_ping_ms >= 0 {
                let kind = if sdr.host_is_ice { "ICE" } else { "SDR" };
                format!(" · {kind} {}ms", sdr.host_ping_ms)
            } else {
                String::new()
            };
            // Steam's relay network still down 25 s after the bridge: no Steam link can come up.
            let relay_down = !sdr.relay_ready && sdr.relay_wait_secs >= 25;
            let msg = if self.zh {
                format!(
                    "Steam 中继{} · 账号 {} · {role} · GRFS 在线 {} 人{link}{}",
                    if sdr.relay_ready {
                        "已就绪"
                    } else if relay_down {
                        "不可用"
                    } else {
                        "连接中"
                    },
                    cfg.username,
                    sdr.total_online_players,
                    sdr.tun_adapter.map(|ip| format!(" · 检测到代理 TUN 网卡 {ip}")).unwrap_or_default()
                )
            } else {
                format!(
                    "Steam Relay {} · {} · {role} · {} GRFS online{link}{}",
                    if sdr.relay_ready {
                        "Ready"
                    } else if relay_down {
                        "Unavailable"
                    } else {
                        "Connecting"
                    },
                    cfg.username,
                    sdr.total_online_players,
                    sdr.tun_adapter.map(|ip| format!(" · proxy TUN adapter {ip}")).unwrap_or_default()
                )
            };
            (
                if sdr.relay_ready {
                    GOOD
                } else if relay_down {
                    BAD
                } else {
                    WARN
                },
                msg,
            )
        } else {
            let srv = self.status.server.as_deref().unwrap_or("-");
            if lan.is_lan_host {
                let ip_disp = lan
                    .local_lan_ip
                    .map(|ip| format!("{ip}:{}", lan.local_http_port))
                    .unwrap_or_else(|| format!("127.0.0.1:{}", lan.local_http_port));
                let msg = if self.zh {
                    format!("局域网服务器 · 本机 {ip_disp} · 账号 {} · 离线免 Steam", cfg.username)
                } else {
                    format!("LAN Server · {ip_disp} · {} · Offline Ready", cfg.username)
                };
                (GOOD, msg)
            } else {
                let online = self
                    .status
                    .info
                    .as_ref()
                    .and_then(|i| i.players_online)
                    .map_or_else(|| "-".to_owned(), |n| n.to_string());
                let (c, state) = match self.status.reach {
                    Reach::Online if self.status.other_game.is_none() => (
                        GOOD,
                        if self.zh {
                            if lan.is_lan_client {
                                format!("已连接局域网服务器 ({srv}) · 账号 {} · 在线 {online} 人", cfg.username)
                            } else {
                                format!("已连接 {srv} · 账号 {} · 在线 {online} 人", cfg.username)
                            }
                        } else if lan.is_lan_client {
                            format!("Connected to LAN server ({srv}) · account {} · {online} online", cfg.username)
                        } else {
                            format!("Connected to {srv} · account {} · {online} online", cfg.username)
                        },
                    ),
                    Reach::Checking => (
                        WARN,
                        if self.zh {
                            format!("正在连接 {srv} · 账号 {}", cfg.username)
                        } else {
                            format!("Connecting to {srv} as {}", cfg.username)
                        },
                    ),
                    _ => (
                        BAD,
                        if self.zh {
                            format!("离线 ({srv}) · 账号 {}", cfg.username)
                        } else {
                            format!("Offline ({srv}) · {}", cfg.username)
                        },
                    ),
                };
                (c, state)
            }
        };

        {
            let dl = ui.get_window_draw_list();
            dl.add_rect(p, [p[0] + width, p[1] + height], CHROME_BG).filled(true).build();
            dl.add_line([p[0], p[1]], [p[0] + width, p[1]], LINE).thickness(1.0).build();
            dl.add_circle([p[0] + self.px(18.0), p[1] + height * 0.5], self.px(4.0), dot_col)
                .filled(true)
                .build();
        }
        ui.set_cursor_screen_pos([p[0] + self.px(30.0), p[1] + self.px(8.0)]);
        if let Some(fonts) = &self.fonts {
            let _f = ui.push_font(fonts.small);
            ui.text_colored(SOFT, summary);
        } else {
            ui.text_colored(SOFT, summary);
        }
    }

    fn draw_nav_icon(&self, dl: &imgui::DrawListMut<'_>, cx: f32, cy: f32, tab: Tab, col: [f32; 4]) {
        let r = self.px(7.5);
        match tab {
            Tab::Lobby => {
                dl.add_circle([cx, cy], r, col).thickness(1.5).build();
                dl.add_line([cx - r, cy], [cx + r, cy], col).thickness(1.2).build();
                dl.add_line([cx, cy - r], [cx, cy + r], col).thickness(1.2).build();
            }
            Tab::Server => {
                for dy in [-4.5_f32, 0.0, 4.5] {
                    let y = cy + self.px(dy);
                    dl.add_rect([cx - r, y - self.px(1.6)], [cx + r, y + self.px(1.6)], col)
                        .thickness(1.3)
                        .build();
                }
            }
            Tab::Account => {
                dl.add_circle([cx, cy - self.px(2.6)], self.px(3.2), col).thickness(1.5).build();
                dl.add_rect([cx - self.px(5.8), cy + self.px(2.2)], [cx + self.px(5.8), cy + self.px(7.0)], col)
                    .thickness(1.4)
                    .build();
            }
            Tab::Fix => {
                dl.add_rect([cx - r, cy - r * 0.8], [cx + r, cy + r * 0.8], col)
                    .thickness(1.4)
                    .build();
                dl.add_line([cx - r * 0.55, cy], [cx + r * 0.55, cy], col).thickness(1.4).build();
                dl.add_circle([cx + self.px(2.0), cy], self.px(2.2), col).filled(true).build();
            }
            Tab::Gyro => {
                dl.add_circle([cx, cy], r, col).thickness(1.5).build();
                dl.add_circle([cx, cy], self.px(2.5), col).filled(true).build();
                dl.add_line([cx - r - self.px(2.0), cy], [cx - r + self.px(2.0), cy], col).thickness(1.4).build();
                dl.add_line([cx + r - self.px(2.0), cy], [cx + r + self.px(2.0), cy], col).thickness(1.4).build();
                dl.add_line([cx, cy - r - self.px(2.0)], [cx, cy - r + self.px(2.0)], col).thickness(1.4).build();
                dl.add_line([cx, cy + r - self.px(2.0)], [cx, cy + r + self.px(2.0)], col).thickness(1.4).build();
            }
            Tab::News => {
                dl.add_rect([cx - r * 0.9, cy - r * 0.85], [cx + r * 0.9, cy + r * 0.85], col)
                    .thickness(1.4)
                    .build();
                dl.add_line([cx - r * 0.5, cy - self.px(2.2)], [cx + r * 0.5, cy - self.px(2.2)], col).thickness(1.3).build();
                dl.add_line([cx - r * 0.5, cy + self.px(2.2)], [cx + r * 0.3, cy + self.px(2.2)], col).thickness(1.3).build();
            }
            Tab::Help => {
                dl.add_circle([cx, cy], r, col).thickness(1.5).build();
                dl.add_circle([cx, cy - self.px(3.2)], self.px(1.2), col).filled(true).build();
                dl.add_line([cx, cy - self.px(0.5)], [cx, cy + self.px(4.5)], col).thickness(1.6).build();
            }
        }
    }

    fn draw_sidebar(&mut self, ui: &Ui, sidebar_w: f32) {
        let p0 = ui.cursor_screen_pos();
        let s = self.s;
        let x_pad = p0[0] + self.px(22.0);
        // Borderless floating shadow typography at top (zero boxes/cards)
        {
            let dl = ui.get_window_draw_list();
            if let Some(fonts) = &self.fonts {
                let _f = ui.push_font(fonts.small);
                draw_shadow_text(&dl, [x_pad, p0[1] + self.px(16.0)], ACCENT, "CROSS-COM  //  GRFS", s);
            } else {
                draw_shadow_text(&dl, [x_pad, p0[1] + self.px(16.0)], ACCENT, "CROSS-COM  //  GRFS", s);
            }
        }
        // The language switch, at the right end of the title row. It names the language it switches
        // to, applies at once and is kept in crosscom.toml.
        let switch_language = {
            let label = if self.zh { "EN" } else { "中文" };
            let (w, h) = (self.px(44.0), self.px(20.0));
            let (x, y) = (p0[0] + sidebar_w - self.px(12.0) - w, p0[1] + self.px(13.0));
            ui.set_cursor_screen_pos([x, y]);
            let clicked = ui.invisible_button("##language", [w, h]);
            let hovered = ui.is_item_hovered();
            if hovered {
                ui.tooltip_text(if self.zh { "Switch the console to English" } else { "切换为中文界面" });
            }
            let col = if hovered { ACCENT_HOVER } else { SOFT };
            let _f = self.fonts.as_ref().map(|fonts| ui.push_font(fonts.small));
            let size = ui.calc_text_size(label);
            let dl = ui.get_window_draw_list();
            dl.add_rect([x, y], [x + w, y + h], alpha(col, 0.85)).thickness(1.2).build();
            draw_shadow_text(&dl, [x + (w - size[0]) * 0.5, y + (h - size[1]) * 0.5], col, label, s);
            clicked
        };
        if switch_language {
            self.set_language(!self.zh);
        }
        {
            let dl = ui.get_window_draw_list();
            if let Some(fonts) = &self.fonts {
                let _f = ui.push_font(fonts.heading);
                draw_shadow_text(
                    &dl,
                    [x_pad, p0[1] + self.px(34.0)],
                    WHITE,
                    if self.zh { "控制台" } else { "CONSOLE" },
                    s,
                );
            } else {
                draw_shadow_text(
                    &dl,
                    [x_pad, p0[1] + self.px(34.0)],
                    WHITE,
                    if self.zh { "控制台" } else { "CONSOLE" },
                    s,
                );
            }
            dl.add_line(
                [x_pad, p0[1] + self.px(66.0)],
                [p0[0] + sidebar_w - self.px(40.0), p0[1] + self.px(66.0)],
                alpha(ACCENT, 0.65),
            )
            .thickness(1.5)
            .build();
        }

        let nav_start_y = p0[1] + self.px(82.0);
        let item_h = self.px(52.0);
        let items = if self.zh { NAV_ITEMS_ZH } else { NAV_ITEMS_EN };
        for (i, (tab, en_tag, zh_sub)) in items.into_iter().enumerate() {
            let iy = nav_start_y + (i as f32) * item_h;
            ui.set_cursor_screen_pos([p0[0], iy]);
            let clicked = ui.invisible_button(format!("##nav-{i}"), [sidebar_w - 1.0, item_h]);
            let hovered = ui.is_item_hovered();
            if clicked {
                self.tab = tab;
            }
            let active = self.tab == tab;
            // Pure white by default; turns electric cyan-blue on hover or active (matching reference shots!)
            let col = if active || hovered { ACCENT } else { WHITE };
            let sub_col = if active || hovered { ACCENT_HOVER } else { SOFT };
            let icon_cx = p0[0] + self.px(24.0);
            let icon_cy = iy + item_h * 0.5;
            let text_x = p0[0] + self.px(44.0);

            {
                let dl = ui.get_window_draw_list();
                if active {
                    // Sharp Arknights-style cyan block accent on left edge (no box around text)
                    dl.add_rect(
                        [p0[0], iy + self.px(8.0)],
                        [p0[0] + self.px(5.0), iy + item_h - self.px(8.0)],
                        ACCENT,
                    )
                    .filled(true)
                    .build();
                } else if hovered {
                    dl.add_rect(
                        [p0[0], iy + self.px(12.0)],
                        [p0[0] + self.px(3.0), iy + item_h - self.px(12.0)],
                        alpha(ACCENT, 0.70),
                    )
                    .filled(true)
                    .build();
                }
                self.draw_nav_icon(&dl, icon_cx + self.px(1.2), icon_cy + self.px(1.5), tab, alpha(rgb(0x000000), 0.75));
                self.draw_nav_icon(&dl, icon_cx, icon_cy, tab, col);
                draw_shadow_text(&dl, [text_x, iy + self.px(7.0)], col, en_tag, s);
            }
            if let Some(fonts) = &self.fonts {
                let _f = ui.push_font(fonts.small);
                let dl = ui.get_window_draw_list();
                draw_shadow_text(&dl, [text_x, iy + self.px(27.0)], sub_col, zh_sub, s);
            } else {
                let dl = ui.get_window_draw_list();
                draw_shadow_text(&dl, [text_x, iy + self.px(27.0)], sub_col, zh_sub, s);
            }
        }
    }

    fn draw_page_header(&self, ui: &Ui) {
        let (title, hint) = match (self.zh, self.tab) {
            (true, Tab::Lobby) => ("联机大厅与房间浏览", "仅显示当前已启用的联机模式"),
            (true, Tab::Server) => ("服务器与模式切换", "三选一联机模式：Steam SDR 中继 / 离线局域网 / 公网社区服"),
            (true, Tab::Account) => ("账号与玩家昵称", "支持导入 Steam 昵称（ASCII 规范）"),
            (true, Tab::Fix) => ("补丁与解锁设置", "保存至 plugins\\FutureSoldierFix.ini（重启生效）"),
            (true, Tab::Gyro) => ("原生陀螺仪瞄准 · Gyro4All", "滑块实时生效 · 专为 Steam Controller 2026 优化"),
            (true, Tab::News) => ("服务器公告", "来自当前社区服务器"),
            (true, Tab::Help) => ("帮助与关于", "F5 / Esc 随时呼出或关闭"),
            (false, Tab::Lobby) => ("ONLINE LOBBY BROWSER", "Active multiplayer mode only"),
            (false, Tab::Server) => ("SERVER & NETWORK", "Switch: Steam SDR / Offline LAN / Community Server"),
            (false, Tab::Account) => ("IDENTITY", "Your online username"),
            (false, Tab::Fix) => ("FIX SETTINGS", "Saved to plugins\\FutureSoldierFix.ini (restart)"),
            (false, Tab::Gyro) => ("GYRO AIM · GYRO4ALL ENGINE", "Live zero-restart tuning · Steam Controller 2026"),
            (false, Tab::News) => ("NEWS", "Announcements from server"),
            (false, Tab::Help) => ("HELP & ABOUT", "Press F5 or Esc to close"),
        };

        if let Some(fonts) = &self.fonts {
            let _f = ui.push_font(fonts.heading);
            ui.text_colored(FG, title);
        } else {
            ui.text_colored(FG, title);
        }
        let hw = ui.calc_text_size(hint)[0];
        let right = ui.window_content_region_max()[0];
        if right - hw > self.px(260.0) {
            ui.same_line_with_pos(right - hw);
            ui.text_colored(MUTED, hint);
        }
        ui.spacing();
        let p = ui.cursor_screen_pos();
        let avail_w = ui.content_region_avail()[0];
        ui.get_window_draw_list()
            .add_line(p, [p[0] + avail_w, p[1]], LINE)
            .thickness(1.2)
            .build();
        ui.dummy([0.0, self.px(8.0)]);
    }

    // ---------- Modern Light + Cobalt Reference Widgets ----------

    fn section_header(&self, ui: &Ui, title: &str) {
        ui.spacing();
        let p = ui.cursor_screen_pos();
        let avail = ui.content_region_avail()[0].max(self.px(120.0));
        let lh = ui.text_line_height();
        ui.get_window_draw_list()
            .add_rect([p[0], p[1] + self.px(2.0)], [p[0] + self.px(3.0), p[1] + lh - self.px(2.0)], ACCENT)
            .filled(true)
            .build();
        ui.set_cursor_screen_pos([p[0] + self.px(10.0), p[1]]);
        self.strong(ui, ACCENT, title);
        let line_y = p[1] + lh + self.px(4.0);
        ui.get_window_draw_list()
            .add_line([p[0], line_y], [p[0] + avail, line_y], SECTION_LINE)
            .thickness(1.0)
            .build();
        ui.set_cursor_screen_pos([p[0], line_y + self.px(6.0)]);
        ui.dummy([0.0, 0.0]);
    }

    fn draw_checkbox_visual(&self, ui: &Ui, p: [f32; 2], sz: f32, checked: bool, hovered: bool) {
        let dl = ui.get_window_draw_list();
        if checked {
            let fill = if hovered { ACCENT_HOVER } else { ACCENT };
            dl.add_rect(p, [p[0] + sz, p[1] + sz], fill).filled(true).build();
            let x0 = p[0] + sz * 0.22;
            let y0 = p[1] + sz * 0.52;
            let xm = p[0] + sz * 0.43;
            let ym = p[1] + sz * 0.72;
            let x1 = p[0] + sz * 0.78;
            let y1 = p[1] + sz * 0.28;
            dl.add_line([x0, y0], [xm, ym], CHROME_BG).thickness(2.0).build();
            dl.add_line([xm, ym], [x1, y1], CHROME_BG).thickness(2.0).build();
        } else {
            let border = if hovered { ACCENT } else { CONTROL_LINE };
            if hovered {
                dl.add_rect(p, [p[0] + sz, p[1] + sz], ACCENT_DIM).filled(true).build();
            }
            dl.add_rect(p, [p[0] + sz, p[1] + sz], border).thickness(1.3).build();
        }
    }

    fn blue_checkbox(&self, ui: &Ui, id: &str, value: &mut bool) -> bool {
        let sz = self.px(16.0);
        let p = ui.cursor_screen_pos();
        let pressed = ui.invisible_button(id, [sz, sz]);
        if pressed {
            *value = !*value;
        }
        let hovered = ui.is_item_hovered();
        self.draw_checkbox_visual(ui, p, sz, *value, hovered);
        pressed
    }

    fn setting_toggle_row(&self, ui: &Ui, id: &str, title: &str, subtitle: &str, value: &mut bool) {
        let start = ui.cursor_screen_pos();
        let avail = ui.content_region_avail()[0];
        let row_h = self.px(44.0);
        let cb_sz = self.px(16.0);

        ui.set_cursor_screen_pos(start);
        if ui.invisible_button(id, [avail, row_h]) {
            *value = !*value;
        }
        let hovered = ui.is_item_hovered();

        {
            let dl = ui.get_window_draw_list();
            if hovered {
                dl.add_rect(start, [start[0] + avail, start[1] + row_h], CONTROL_HOVER)
                    .filled(true)
                    .build();
                dl.add_rect(start, [start[0] + self.px(3.0), start[1] + row_h], ACCENT)
                    .filled(true)
                    .build();
            }
            dl.add_line([start[0], start[1] + row_h - 1.0], [start[0] + avail, start[1] + row_h - 1.0], LINE)
                .thickness(1.0)
                .build();
        }
        let cb_x = start[0] + self.px(10.0);
        let cb_y = start[1] + (row_h - cb_sz) * 0.5;
        self.draw_checkbox_visual(ui, [cb_x, cb_y], cb_sz, *value, hovered);

        let text_x = start[0] + self.px(38.0);
        ui.set_cursor_screen_pos([text_x, start[1] + self.px(5.0)]);
        ui.text_colored(if hovered { ACCENT } else { FG }, title);
        ui.set_cursor_screen_pos([text_x, start[1] + self.px(24.0)]);
        if let Some(fonts) = &self.fonts {
            let _f = ui.push_font(fonts.small);
            ui.text_colored(MUTED, subtitle);
        } else {
            ui.text_colored(MUTED, subtitle);
        }

        ui.set_cursor_screen_pos([start[0], start[1] + row_h + self.px(2.0)]);
        ui.dummy([0.0, 0.0]);
    }

    fn label(&self, ui: &Ui, text: &str) {
        let display = if self.zh { text.to_owned() } else { text.to_uppercase() };
        if let Some(fonts) = &self.fonts {
            let _f = ui.push_font(fonts.small);
            ui.text_colored(MUTED, display);
        } else {
            ui.text_colored(MUTED, display);
        }
    }

    fn row(&self, ui: &Ui, label: &str, value: &str, color: [f32; 4]) {
        self.label(ui, label);
        ui.same_line_with_pos(self.px(170.0));
        ui.text_colored(color, value);
    }

    fn strong(&self, ui: &Ui, color: [f32; 4], text: &str) {
        if let Some(fonts) = &self.fonts {
            let _f = ui.push_font(fonts.strong);
            ui.text_colored(color, text);
        } else {
            ui.text_colored(color, text);
        }
    }

    fn note(&self, ui: &Ui, text: &str) {
        let _t = ui.push_style_color(StyleColor::Text, MUTED);
        ui.text_wrapped(text);
    }

    fn stepper(&self, ui: &Ui, id: &str, label: &str, value: u8, low: u8, high: u8) -> Option<u8> {
        self.label(ui, label);
        ui.same_line_with_pos(self.px(170.0));
        let size = [self.px(32.0), 0.0];
        let mut chosen = None;
        ui.disabled(value <= low, || {
            if ui.button_with_size(format!("-##{id}"), size) {
                chosen = Some(value.saturating_sub(1).max(low));
            }
        });
        ui.same_line();
        ui.text_colored(FG, format!("{value:>2}"));
        ui.same_line();
        ui.disabled(value >= high, || {
            if ui.button_with_size(format!("+##{id}"), size) {
                chosen = Some(value.saturating_add(1).min(high));
            }
        });
        chosen
    }

    /// The players' QQ group (online play and help), at the foot of the Lobby page, with a button
    /// that copies its number.
    fn qq_group(&mut self, ui: &Ui) {
        const NUMBER: &str = "609074992";
        /// How long the result of a copy is said.
        const SAID_FOR: Duration = Duration::from_secs(6);
        let zh = self.zh;
        ui.spacing();
        ui.separator();
        ui.spacing();
        self.strong(ui, ACCENT, if zh { "未来战士联机群+帮助群" } else { "Future Soldier online play + help group" });
        ui.align_text_to_frame_padding();
        ui.text_colored(FG, if zh { format!("QQ群{NUMBER}") } else { format!("QQ group {NUMBER}") });
        ui.same_line_with_spacing(0.0, self.px(16.0));
        if ui.button_with_size(format!("{}##qq-copy", if zh { "一键复制群号" } else { "Copy number" }), [self.px(130.0), 0.0]) {
            let copied = copy_text(NUMBER);
            if copied {
                log::info!("Overlay: copied the QQ group's number");
            } else {
                log::warn!("Overlay: couldn't copy the QQ group's number to the clipboard");
            }
            self.qq_copied = Some((copied, Instant::now()));
        }
        if let Some((copied, at)) = self.qq_copied {
            if at.elapsed() < SAID_FOR {
                let (color, text) = match (copied, zh) {
                    (true, true) => (GOOD, format!("已复制群号 {NUMBER}，可在 QQ 中粘贴搜索加群")),
                    (true, false) => (GOOD, format!("Copied {NUMBER}: paste it into QQ's search to join")),
                    (false, true) => (BAD, format!("复制失败，请手动输入群号 {NUMBER}")),
                    (false, false) => (BAD, format!("Couldn't copy: enter {NUMBER} by hand")),
                };
                ui.text_colored(color, text);
            } else {
                self.qq_copied = None;
            }
        }
    }

    fn most_players(&self, ui: &Ui) {
        use crosscom_client_common::lobby_size::FEWEST;
        use crosscom_client_common::lobby_size::MOST;
        let zh = self.zh;
        let most = crate::lobby::most().unwrap_or(MOST);
        if let Some(chosen) = self.stepper(ui, "most", if zh { "新建房间人数上限" } else { "Most players" }, most, FEWEST, MOST) {
            crate::lobby::choose_most((chosen < MOST).then_some(chosen));
        }
        let note = if zh {
            if most < MOST {
                format!("此后创建的对战大厅最多容纳 {most} 名玩家（游击与战役合作上限仍为 4 人）。")
            } else {
                "使用游戏默认人数上限：对抗赛最多 12 人，游击战与合作战役最多 4 人。".to_owned()
            }
        } else if most < MOST {
            format!("New lobbies take at most {most} players (Guerrilla and co-op cap at 4).")
        } else {
            "Default sizes: 12 in Quick Match, 4 in Guerrilla and Co-op.".to_owned()
        };
        self.note(ui, &note);
    }

    // ---------- Pages ----------

    fn lobby_page(&mut self, ui: &Ui) {
        use crate::lobby::Kind;
        let zh = self.zh;
        let sdr = crate::steam_sdr::status();
        let lan = crate::lan::status();
        let lan_mode = !sdr.enabled && (lan.is_lan_host || lan.is_lan_client);
        let avail_w = ui.content_region_avail()[0];

        // 1. Live Status & Refresh Bar (strictly matches active mode)
        {
            let card_p = ui.cursor_screen_pos();
            let card_h = self.px(56.0);
            ui.get_window_draw_list()
                .add_rect(card_p, [card_p[0] + avail_w, card_p[1] + card_h], CARD_BG)
                .filled(true)
                .build();
            ui.get_window_draw_list()
                .add_rect(card_p, [card_p[0] + self.px(3.0), card_p[1] + card_h], ACCENT)
                .filled(true)
                .build();
            ui.get_window_draw_list()
                .add_rect(card_p, [card_p[0] + avail_w, card_p[1] + card_h], LINE)
                .thickness(1.0)
                .build();

            ui.set_cursor_screen_pos([card_p[0] + self.px(16.0), card_p[1] + self.px(10.0)]);
            if sdr.enabled {
                let (m_lbl, m_col) = mode_label(&sdr.room_mode, zh);
                let title = if zh {
                    format!(
                        "GRFS 专属在线：{} 人  ·  {} 个活跃房间（已严格过滤 Spacewar 杂项）",
                        sdr.total_online_players,
                        sdr.lobbies.len()
                    )
                } else {
                    format!(
                        "GRFS Online: {} player(s) · {} room(s) (strictly filtered)",
                        sdr.total_online_players,
                        sdr.lobbies.len()
                    )
                };
                self.strong(ui, ACCENT, &title);
                ui.set_cursor_screen_pos([card_p[0] + self.px(16.0), card_p[1] + self.px(32.0)]);
                let sub = if sdr.lobby_id == 0 {
                    if zh { "当前状态：未加入任何 Steam 房间".to_owned() } else { "Status: Not in a Steam lobby".to_owned() }
                } else if sdr.lobby_owner == 0 || sdr.lobby_owner == sdr.local_steam_id {
                    if zh {
                        format!("当前身份：房主 · 模式【{m_lbl}】· 大厅 {:016X}", sdr.lobby_id)
                    } else {
                        format!("Role: Host · Mode [{m_lbl}] · Lobby {:016X}", sdr.lobby_id)
                    }
                } else {
                    let net_str = if sdr.host_ping_ms >= 0 {
                        let via = if sdr.host_is_ice {
                            if zh { "直连 ICE" } else { "ICE Direct" }
                        } else {
                            if zh { "Valve SDR 中继" } else { "Valve SDR Relay" }
                        };
                        format!(" · {via} {} ms", sdr.host_ping_ms)
                    } else {
                        String::new()
                    };
                    if zh {
                        format!("当前身份：已连入房主 · 模式【{m_lbl}】{net_str}")
                    } else {
                        format!("Role: Member · Mode [{m_lbl}]{net_str}")
                    }
                };
                ui.text_colored(if sdr.lobby_id != 0 { m_col } else { MUTED }, sub);
            } else if lan_mode {
                let ip_disp = lan
                    .local_lan_ip
                    .map(|ip| format!("{ip}:{}", lan.local_http_port))
                    .unwrap_or_else(|| if zh { "未检测到内网网卡".to_owned() } else { "No LAN IP".to_owned() });
                let srv = self.status.server.as_deref().unwrap_or("-");
                let (title, sub) = if lan.is_lan_host {
                    (
                        if zh {
                            format!("离线局域网服务器（本机托管） · 已发现 {} 台", lan.hosts.len())
                        } else {
                            format!("Offline LAN Server (Host) · {} server(s) seen", lan.hosts.len())
                        },
                        if zh {
                            format!("本机服务器地址：{ip_disp}（无需 Steam，同网段自动免注册互加好友）")
                        } else {
                            format!("Local Server Endpoint: {ip_disp} (Steam-free)")
                        },
                    )
                } else {
                    (
                        if zh {
                            format!("离线局域网客户端 · 已连接服务器 {srv}")
                        } else {
                            format!("Offline LAN Client · Server {srv}")
                        },
                        if zh {
                            format!("本机内网地址：{ip_disp} · 已发现 {} 台服务器", lan.hosts.len())
                        } else {
                            format!("Local IP: {ip_disp} · {} server(s) seen", lan.hosts.len())
                        },
                    )
                };
                self.strong(ui, GOOD, &title);
                ui.set_cursor_screen_pos([card_p[0] + self.px(16.0), card_p[1] + self.px(32.0)]);
                ui.text_colored(MUTED, sub);
            } else {
                let online = self
                    .status
                    .info
                    .as_ref()
                    .and_then(|i| i.players_online)
                    .map_or_else(|| "-".to_owned(), |n| n.to_string());
                let today = self
                    .status
                    .info
                    .as_ref()
                    .and_then(|i| i.players_today)
                    .map_or_else(|| "-".to_owned(), |n| n.to_string());
                let srv = self.status.server.as_deref().unwrap_or("-");
                self.strong(
                    ui,
                    GOOD,
                    &if zh {
                        format!("社区服在线：{online} 人（24 小时活跃 {today} 人）")
                    } else {
                        format!("Community Server: {online} online ({today} today)")
                    },
                );
                ui.set_cursor_screen_pos([card_p[0] + self.px(16.0), card_p[1] + self.px(32.0)]);
                ui.text_colored(MUTED, format!("Server: {srv}"));
            }

            let btn_w = self.px(84.0);
            let btn_h = self.px(30.0);
            ui.set_cursor_screen_pos([card_p[0] + avail_w - btn_w - self.px(14.0), card_p[1] + (card_h - btn_h) * 0.5]);
            let _b = ui.push_style_color(StyleColor::Button, CONTROL);
            let _t = ui.push_style_color(StyleColor::Text, ACCENT);
            if ui.button_with_size(if zh { "刷新##refresh" } else { "Refresh##refresh" }, [btn_w, btn_h]) {
                if sdr.enabled {
                    crate::steam_sdr::refresh_lobbies();
                    self.last_room_poll = Some(Instant::now());
                } else if lan_mode {
                    crate::lan::probe_now();
                } else {
                    super::refresh_server_info();
                }
            }
            ui.set_cursor_screen_pos([card_p[0], card_p[1] + card_h + self.px(12.0)]);
            ui.dummy([0.0, 0.0]);
        }

        // 2. Steam SDR Room List (All GRFS Rooms) + Hot Room Creator
        if sdr.enabled {
            let create_w = self.px(116.0);

            self.strong(
                ui,
                FG,
                if zh { "在线可加入的 GRFS 房间列表" } else { "Active GRFS Rooms" },
            );
            let right = ui.window_content_region_max()[0];
            if right - create_w > self.px(210.0) {
                ui.same_line_with_pos(right - create_w);
            }
            {
                let _b = ui.push_style_color(StyleColor::Button, ACCENT);
                let _bh = ui.push_style_color(StyleColor::ButtonHovered, ACCENT_HOVER);
                let _t = ui.push_style_color(StyleColor::Text, CHROME_BG);
                if ui.button_with_size(
                    if zh { "创建新房间##create-room" } else { "Create Room##create-room" },
                    [create_w, self.px(28.0)],
                ) {
                    crate::steam_sdr::host_room(&self.room_mode_input);
                    self.last_room_poll = Some(Instant::now());
                }
            }

            if let Some(notice) = &sdr.switch_notice {
                ui.spacing();
                ui.text_colored(GOOD, notice);
            }
            ui.spacing();

            if sdr.lobbies.is_empty() {
                self.note(
                    ui,
                    if zh {
                        "暂未搜索到其他 GRFS 在线房间。可点击右侧「创建新房间」开房等待好友或网友加入，或点击右上角「刷新」。"
                    } else {
                        "No active GRFS rooms found yet. Create one on the right or click Refresh."
                    },
                );
            } else {
                for (idx, room) in sdr.lobbies.iter().enumerate() {
                    let row_p = ui.cursor_screen_pos();
                    let row_h = self.px(46.0);
                    let is_mine = room.lobby_id == sdr.lobby_id;
                    let is_my_hosted_room = is_mine && (room.owner_sid == 0 || room.owner_sid == sdr.local_steam_id);
                    let active_mode = if is_my_hosted_room {
                        sdr.room_mode.clone()
                    } else {
                        room.mode.clone()
                    };
                    let (m_lbl, m_col) = mode_label(&active_mode, zh);
                    let badge_w = self.px(110.0);
                    let badge_h = self.px(24.0);
                    let bx0 = row_p[0] + self.px(12.0);
                    let by0 = row_p[1] + (row_h - badge_h) * 0.5;
                    {
                        let dl = ui.get_window_draw_list();
                        dl.add_rect(row_p, [row_p[0] + avail_w, row_p[1] + row_h], if is_mine { SELECTED } else { CARD_BG })
                            .filled(true)
                            .build();
                        if is_mine {
                            dl.add_rect(row_p, [row_p[0] + self.px(3.0), row_p[1] + row_h], ACCENT)
                                .filled(true)
                                .build();
                        }
                        dl.add_line([row_p[0], row_p[1] + row_h - 1.0], [row_p[0] + avail_w, row_p[1] + row_h - 1.0], LINE)
                            .thickness(1.0)
                            .build();
                        if !is_my_hosted_room {
                            dl.add_rect([bx0, by0], [bx0 + badge_w, by0 + badge_h], alpha(m_col, 0.16))
                                .filled(true)
                                .build();
                            dl.add_text([bx0 + self.px(12.0), by0 + self.px(3.5)], m_col, m_lbl);
                        }
                    }

                    if is_my_hosted_room {
                        let combo_h = self.px(26.0);
                        ui.set_cursor_screen_pos([bx0, row_p[1] + (row_h - combo_h) * 0.5]);
                        ui.set_next_item_width(badge_w);
                        let combo = {
                            let _fp = ui.push_style_var(StyleVar::FramePadding([self.px(8.0), self.px(4.0)]));
                            let _fb = ui.push_style_color(StyleColor::FrameBg, alpha(m_col, 0.16));
                            let _fbh = ui.push_style_color(StyleColor::FrameBgHovered, alpha(m_col, 0.28));
                            let _cb = ui.push_style_color(StyleColor::Button, alpha(m_col, 0.22));
                            let _cbh = ui.push_style_color(StyleColor::ButtonHovered, alpha(m_col, 0.35));
                            let _ct = ui.push_style_color(StyleColor::Text, m_col);
                            ui.begin_combo(format!("##host-mode-{idx}"), m_lbl)
                        };
                        if let Some(_popup) = combo {
                            for (code, lbl_zh, lbl_en, col) in [
                                ("coop", "战役合作", "Co-op", ACCENT),
                                ("guerrilla", "游击战", "Guerrilla", WARN),
                                ("pvp", "多人对抗", "PVP", GOOD),
                            ] {
                                let selected = active_mode.eq_ignore_ascii_case(code);
                                let _ot = ui.push_style_color(StyleColor::Text, col);
                                if ui.selectable_config(if zh { lbl_zh } else { lbl_en }).selected(selected).build() {
                                    self.room_mode_input = code.to_owned();
                                    crate::steam_sdr::set_room_mode(code);
                                }
                            }
                        }
                    }

                    let host_txt = if room.owner_sid == sdr.local_steam_id {
                        if zh {
                            format!("{}（我）", room.host_name)
                        } else {
                            format!("{} (You)", room.host_name)
                        }
                    } else {
                        room.host_name.clone()
                    };
                    ui.set_cursor_screen_pos([bx0 + badge_w + self.px(14.0), row_p[1] + self.px(6.0)]);
                    ui.text_colored(FG, &host_txt);

                    ui.set_cursor_screen_pos([bx0 + badge_w + self.px(14.0), row_p[1] + self.px(25.0)]);
                    if let Some(fonts) = &self.fonts {
                        let _f = ui.push_font(fonts.small);
                        ui.text_colored(
                            MUTED,
                            if self.zh {
                                format!("Lobby {:016X}  ·  {}/{} 人", room.lobby_id, room.members, room.max_members)
                            } else {
                                format!("Lobby {:016X}  ·  {}/{} players", room.lobby_id, room.members, room.max_members)
                            },
                        );
                    } else {
                        ui.text_colored(MUTED, format!("Lobby {:016X} · {}/{}", room.lobby_id, room.members, room.max_members));
                    }

                    let act_w = self.px(136.0);
                    let act_h = self.px(28.0);
                    ui.set_cursor_screen_pos([row_p[0] + avail_w - act_w - self.px(12.0), row_p[1] + (row_h - act_h) * 0.5]);
                    if is_mine {
                        let _b = ui.push_style_color(StyleColor::Button, SELECTED);
                        let _t = ui.push_style_color(StyleColor::Text, GOOD);
                        ui.button_with_size(
                            format!("{}##mine-{idx}", if zh { "当前所在房间" } else { "Current Room" }),
                            [act_w, act_h],
                        );
                    } else {
                        let _b = ui.push_style_color(StyleColor::Button, CONTROL);
                        let _t = ui.push_style_color(StyleColor::Text, ACCENT);
                        if ui.button_with_size(
                            format!("{}##join-{idx}", if zh { "加入房间（不重启）" } else { "Join Room" }),
                            [act_w, act_h],
                        ) {
                            crate::steam_sdr::join_room(room.lobby_id);
                            self.last_room_poll = Some(Instant::now());
                        }
                    }

                    ui.set_cursor_screen_pos([row_p[0], row_p[1] + row_h + self.px(6.0)]);
                    ui.dummy([0.0, 0.0]);
                }
            }
            self.note(
                ui,
                if zh {
                    "当前处于【Steam SDR 中继】模式（已自动关闭局域网广播避免混淆）；如需切换至离线局域网或公网社区服，请前往左侧「服务器」页签切换联机模式。"
                } else {
                    "Active mode: Steam SDR Relay. Switch between Steam SDR, Offline LAN, and Community Server in the Server tab."
                },
            );
            ui.spacing();
            ui.separator();
            ui.spacing();
        } else if lan_mode {
            // 2b. Offline LAN Multiplayer Section (shown ONLY in LAN mode)
            self.lan_section(ui, avail_w);
            self.note(
                ui,
                if zh {
                    "当前处于【离线局域网 (LAN)】模式；如需切换至 Steam SDR 中继或公网社区服，请前往左侧「服务器」页签切换联机模式。"
                } else {
                    "Active mode: Offline LAN. Switch modes in the Server tab."
                },
            );
            ui.spacing();
            ui.separator();
            ui.spacing();
        } else {
            self.note(
                ui,
                if zh {
                    "当前处于【公网社区服】模式，请直接在游戏内「多人游戏 / 战役合作」创建或加入房间；如需切换至 Steam SDR 中继或离线局域网，请前往左侧「服务器」页签。"
                } else {
                    "Active mode: Community Server. Create or join lobbies in-game, or switch mode in the Server tab."
                },
            );
            ui.spacing();
            ui.separator();
            ui.spacing();
        }

        // 3. Match Player Limits (Quick Match / Squad Room)
        self.most_players(ui);
        ui.spacing();
        let Some(lobby) = crate::lobby::current() else {
            self.note(
                ui,
                if zh {
                    "提示：在游戏内作为房主创建“快速对战”或“小队房间”后，可在此实时调整开局最低人数；好友与最近玩家均已支持互相搜房直连。"
                } else {
                    "Tip: Host a Quick Match or Squad Room in-game to customize start count here."
                },
            );
            return;
        };
        let kind = match (zh, lobby.kind) {
            (true, Kind::QuickMatch) => "快速对战 (Quick Match)",
            (true, Kind::Custom) => "自定义比赛",
            (true, Kind::SquadRoom) => "小队房间",
            (false, Kind::QuickMatch) => "Quick Match",
            (false, Kind::Custom) => "Custom match",
            (false, Kind::SquadRoom) => "Squad room",
        };
        self.row(ui, if zh { "当前局内大厅" } else { "In-game Lobby" }, kind, FG);
        self.row(ui, if zh { "最大人数" } else { "Max players" }, &lobby.max.to_string(), FG);
        if !lobby.kind.starts_at_minimum() {
            self.row(
                ui,
                if zh { "开局人数" } else { "Players to start" },
                if zh { "由房主手动开始" } else { "When host starts" },
                FG,
            );
        } else if lobby.host {
            let (low, high) = crate::lobby::min_range(lobby.max);
            if let Some(min) = self.stepper(ui, "min", if zh { "开局最低人数" } else { "Players to start" }, lobby.min, low, high) {
                crate::lobby::choose_min(min);
            }
        } else {
            self.row(ui, if zh { "开局最低人数" } else { "Players to start" }, &lobby.min.to_string(), FG);
        }
    }

    fn lan_section(&mut self, ui: &Ui, avail_w: f32) {
        let zh = self.zh;
        let lan = crate::lan::status();
        self.strong(
            ui,
            ACCENT,
            if zh {
                "局域网联机 (LAN · 无需 Steam / 离线可用)"
            } else {
                "LAN MULTIPLAYER (OFFLINE / NO STEAM)"
            },
        );
        ui.spacing();

        let my_ip = lan
            .local_lan_ip
            .map(|ip| format!("{ip}:{}", lan.local_http_port))
            .unwrap_or_else(|| if zh { "未检测到局域网网卡".to_owned() } else { "No LAN IP detected".to_owned() });
        let role_badge = if lan.is_lan_host {
            (if zh { "当前：已创建局域网服务器" } else { "Active: LAN Server Host" }, GOOD)
        } else if lan.is_lan_client {
            (if zh { "当前：已加入局域网服务器" } else { "Active: LAN Client" }, ACCENT)
        } else {
            (if zh { "当前：Steam 中继 / 社区服模式" } else { "Active: Steam / Server Mode" }, MUTED)
        };
        self.row(ui, if zh { "本机局域网 IP" } else { "Local LAN IP" }, &my_ip, FG);
        self.row(ui, if zh { "局域网角色" } else { "LAN Role" }, role_badge.0, role_badge.1);

        ui.spacing();
        {
            let _b = ui.push_style_color(StyleColor::Button, ACCENT);
            let _bh = ui.push_style_color(StyleColor::ButtonHovered, ACCENT_HOVER);
            let _t = ui.push_style_color(StyleColor::Text, CHROME_BG);
            if ui.button_with_size(
                if zh { "切换并创建局域网服务器" } else { "Create LAN Server" },
                [self.px(186.0), self.px(28.0)],
            ) {
                self.lan_msg = Some(Self::save_lan_host(zh, &my_ip));
            }
        }
        ui.same_line();
        if ui.button_with_size(
            if zh { "扫描局域网服务器" } else { "Scan LAN Servers" },
            [self.px(148.0), self.px(28.0)],
        ) {
            crate::lan::probe_now();
            self.lan_msg = Some((
                if zh { "已向局域网发送服务器发现广播 (UDP 21089)...".to_owned() } else { "Sent LAN server discovery probe (UDP 21089)...".to_owned() },
                true,
            ));
        }

        ui.spacing();
        if let Some(msg) = self.lan_hosts_list(ui, &lan.hosts, avail_w, "lan") {
            self.lan_msg = Some(msg);
        }

        ui.spacing();
        self.label(ui, if zh { "手动 IP (备用)" } else { "Manual IP" });
        ui.same_line_with_pos(self.px(170.0));
        {
            let _w = ui.push_item_width(self.px(220.0));
            ui.input_text("##lan-ip-input", &mut self.lan_ip_input)
                .hint(if zh { "例: 192.168.1.10" } else { "e.g. 192.168.1.10" })
                .build();
        }
        ui.same_line();
        if ui.button(if zh { "直连此服务器 IP" } else { "Connect IP" }) {
            self.lan_msg = Some(Self::save_lan_client(zh, &self.lan_ip_input));
        }
        if let Some((msg, ok)) = &self.lan_msg {
            ui.text_colored(if *ok { GOOD } else { BAD }, msg);
        }

        if let Some((msg, ok)) = &self.lan_msg {
            ui.spacing();
            ui.text_colored(if *ok { GOOD } else { BAD }, msg);
        }
        self.note(
            ui,
            if zh {
                "说明：局域网模式下同网段玩家将自动注册并互加为游戏内好友（亦兼容 Radmin VPN / Hamachi / ZeroTier 虚拟局域网：所有玩家加入同一虚拟网络后，照常创建并扫描即可）。若搜不到主机，请放行防火墙 TCP 21080 与 UDP 21030-21039 / 2346 / 21089 / 21091（过场动画同步）。"
            } else {
                "Note: LAN players auto-register & become mutual friends. Also works over Radmin VPN / Hamachi / ZeroTier: everyone joins the same virtual network, then hosts and scans as usual. If no host shows up, allow TCP 21080 and UDP 21030-21039, 2346, 21089, 21091 (cutscene sync) in Windows Firewall."
            },
        );
    }

    fn server_page(&mut self, ui: &Ui) {
        let s = self.status.clone();
        let zh = self.zh;
        let sdr = crate::steam_sdr::status();
        let lan = crate::lan::status();
        let lan_mode = !sdr.enabled && (lan.is_lan_host || lan.is_lan_client);

        if let Some(server) = &s.server {
            self.row(ui, if zh { "配置服务器" } else { "Address" }, server, FG);
            let (state, color) = match s.reach {
                Reach::Checking => (if zh { "检测中..." } else { "Checking..." }, MUTED),
                Reach::Online if s.other_game.is_some() => (if zh { "其他游戏服务器" } else { "Another game" }, BAD),
                Reach::Online => (if zh { "在线" } else { "Online" }, GOOD),
                Reach::Offline => (if zh { "离线" } else { "Offline" }, BAD),
            };
            self.row(ui, if zh { "连接状态" } else { "Status" }, state, color);
            let info = s.info.as_ref();
            let version = info.and_then(|i| i.version.clone()).unwrap_or_else(|| "-".into());
            self.row(ui, if zh { "服务端版本" } else { "Version" }, &version, FG);
            let players = info.and_then(|i| i.players_online).map_or_else(|| "-".into(), |n| n.to_string());
            self.row(ui, if zh { "社区服在线" } else { "Players online" }, &players, FG);
            if let Some(today) = info.and_then(|i| i.players_today) {
                self.row(ui, if zh { "24小时活跃" } else { "Played today" }, &today.to_string(), FG);
            }
            if let Some(info) = info {
                let waiting = if info.waiting.is_empty() {
                    if zh { "暂无等待中大厅".to_owned() } else { "No lobbies open".to_owned() }
                } else {
                    info.waiting
                        .iter()
                        .map(|w| match w.out_of_reach(super::installed_packs()) {
                            Some(why) => format!("{} ({}; {why})", w.describe(), w.players),
                            None => format!("{} ({})", w.describe(), w.players),
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                self.row(ui, if zh { "等待中大厅" } else { "Waiting" }, &waiting, if info.waiting.is_empty() { MUTED } else { GOOD });
            }
        } else {
            self.note(
                ui,
                if zh {
                    "crosscom.toml 中未配置 server 地址。"
                } else {
                    "No server set in crosscom.toml."
                },
            );
        }

        if let Some(c) = &s.connection {
            ui.spacing();
            ui.separator();
            ui.spacing();
            self.strong(ui, FG, if zh { "直连网络诊断" } else { "CONNECTION DIAGNOSTICS" });
            let reachable = c.reachable();
            let color = match reachable {
                crosscom_client_net::keep::Reachable::Open | crosscom_client_net::keep::Reachable::Forwarded => GOOD,
                crosscom_client_net::keep::Reachable::Checking => MUTED,
                _ => BAD,
            };
            let title = if zh {
                match reachable {
                    crosscom_client_net::keep::Reachable::Open => "开放（可被直连）",
                    crosscom_client_net::keep::Reachable::Forwarded => "已转发（路由器 UPnP/NAT-PMP）",
                    crosscom_client_net::keep::Reachable::Moderate => "中等（部分玩家无法直连，建议用 Steam 中继）",
                    crosscom_client_net::keep::Reachable::Strict => "严格 NAT（建议用 Steam 中继）",
                    crosscom_client_net::keep::Reachable::Checking => "检测中...",
                }
            } else {
                match reachable {
                    crosscom_client_net::keep::Reachable::Moderate => "Moderate (some players can't connect directly: use the Steam relay)",
                    crosscom_client_net::keep::Reachable::Strict => "Strict NAT (use the Steam relay)",
                    _ => reachable.title(),
                }
            };
            self.row(ui, if zh { "外部可达性" } else { "Reachability" }, title, color);
            self.row(ui, if zh { "端口转发" } else { "Port forward" }, c.forward.as_deref().unwrap_or(if zh { "无" } else { "none" }), FG);
            self.row(ui, if zh { "路由器 NAT" } else { "Router" }, &c.nat, FG);
        }

        ui.spacing();
        ui.separator();
        ui.spacing();
        self.strong(ui, FG, if zh { "Steam SDR 中继状态" } else { "STEAM SDR RELAY STATUS" });
        self.row(
            ui,
            if zh { "内置本地服" } else { "Local Server" },
            if sdr.local_server_running {
                if zh { "运行中 (127.0.0.1:21080)" } else { "Running (127.0.0.1:21080)" }
            } else if zh {
                "未启用"
            } else {
                "Inactive"
            },
            if sdr.local_server_running { GOOD } else { MUTED },
        );
        self.row(
            ui,
            if zh { "中继开关" } else { "Steam Relay" },
            if sdr.enabled {
                if zh { "已启用 (AppID 480 + 严格过滤)" } else { "Enabled (AppID 480)" }
            } else if zh {
                "已禁用（直连社区服）"
            } else {
                "Disabled"
            },
            if sdr.enabled { ACCENT } else { MUTED },
        );
        if sdr.enabled {
            let user_str = if sdr.bridge_ready {
                format!("{} (0x{:016X})", sdr.persona, sdr.local_steam_id)
            } else if zh {
                "等待 Steam 客户端...".into()
            } else {
                "Waiting for Steam...".into()
            };
            self.row(ui, if zh { "Steam 账号" } else { "Steam User" }, &user_str, if sdr.bridge_ready { FG } else { MUTED });
            let vip_str = sdr
                .local_vip
                .map(|v| format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3]))
                .unwrap_or_else(|| "-".into());
            self.row(ui, if zh { "虚拟中继 IP" } else { "Virtual IP" }, &vip_str, FG);
            let link_desc = if sdr.lobby_owner != 0 && sdr.lobby_owner != sdr.local_steam_id && sdr.host_ping_ms >= 0 {
                match (sdr.host_is_ice, zh) {
                    (true, true) => format!("ICE 直连 ({} ms)", sdr.host_ping_ms),
                    (true, false) => format!("ICE Direct ({} ms)", sdr.host_ping_ms),
                    (false, true) => format!("Valve SDR 中继 ({} ms)", sdr.host_ping_ms),
                    (false, false) => format!("Valve SDR Relay ({} ms)", sdr.host_ping_ms),
                }
            } else if sdr.relay_ready {
                if zh { "Valve SDR 骨干网已就绪".into() } else { "Valve SDR Ready".into() }
            } else if sdr.relay_wait_secs >= 25 {
                // No Steam link can come up meanwhile: say what usually fixes it.
                if zh {
                    format!("中继 {} 秒未连上：关闭代理/加速器的 TUN 模式（虚拟机、沙盒要关宿主机上的），再重启 Steam 和游戏", sdr.relay_wait_secs)
                } else {
                    format!("Relay not up for {} s: turn off proxy/VPN TUN mode (the host PC's for a VM), then restart Steam and the game", sdr.relay_wait_secs)
                }
            } else if zh {
                "正在接入中继节点...".into()
            } else {
                "Connecting...".into()
            };
            self.row(
                ui,
                if zh { "传输路径" } else { "Transport" },
                &link_desc,
                if sdr.relay_ready {
                    GOOD
                } else if sdr.relay_wait_secs >= 25 {
                    BAD
                } else {
                    WARN
                },
            );
            if let Some(ip) = sdr.tun_adapter {
                let tun = if zh {
                    format!("{ip}（代理的 TUN 虚拟网卡：Steam 联机常因它失败，建议关闭 TUN 模式）")
                } else {
                    format!("{ip} (a proxy's TUN adapter: Steam links often fail through it; turn TUN mode off)")
                };
                self.row(ui, if zh { "TUN 网卡" } else { "TUN adapter" }, &tun, WARN);
            }
        }

        ui.spacing();
        ui.separator();
        ui.spacing();
        self.strong(
            ui,
            ACCENT,
            if zh {
                "联机模式切换（三选一互斥，写入 crosscom.toml 重启生效）"
            } else {
                "MULTIPLAYER MODE SWITCHER (3 mutually exclusive modes, restart required)"
            },
        );
        ui.spacing();

        // Mode 1: Steam SDR Relay
        self.label(ui, if zh { "模式 1 · Steam" } else { "Mode 1 · Steam" });
        ui.same_line_with_pos(self.px(170.0));
        if ui.button(if zh {
            "切换为 Steam SDR 中继（内置本地服 + 房间热切）"
        } else {
            "Use Steam SDR Relay (Embedded Server)"
        }) {
            if let Some(dir) = game_dir_path() {
                let toml_path = dir.join("crosscom.toml");
                match update_toml_values(
                    &toml_path,
                    &[
                        ("server", "\"127.0.0.1:21080\"".to_owned()),
                        ("auto_local_server", "true".to_owned()),
                        ("steam_relay", "true".to_owned()),
                    ],
                ) {
                    Ok(()) => {
                        self.mode_switch_msg = Some((
                            if zh {
                                "已保存为【Steam SDR 中继】模式，重启游戏后生效！".to_owned()
                            } else {
                                "Saved Steam SDR mode. Restart game to apply.".to_owned()
                            },
                            true,
                        ));
                    }
                    Err(e) => {
                        self.mode_switch_msg = Some((save_failed(zh, &e), false));
                    }
                }
            }
        }
        if sdr.enabled {
            ui.same_line();
            ui.text_colored(GOOD, if zh { "[当前模式]" } else { "[ACTIVE]" });
        }

        self.label(ui, if zh { "启动大厅策略" } else { "Startup Policy" });
        ui.same_line_with_pos(self.px(170.0));
        for (mode_val, lbl_zh, lbl_en) in [
            ("auto", "自动 (auto)", "Auto"),
            ("host", "始终房主 (host)", "Host"),
            ("join", "始终加入 (join)", "Join"),
        ] {
            let active = self.steam_lobby_mode_input == mode_val;
            let _b = ui.push_style_color(StyleColor::Button, if active { SELECTED } else { CONTROL });
            let _t = ui.push_style_color(StyleColor::Text, if active { ACCENT } else { SOFT });
            if ui.button(if zh { lbl_zh } else { lbl_en }) {
                self.steam_lobby_mode_input = mode_val.to_owned();
                if let Some(dir) = game_dir_path() {
                    let res = update_toml_values(
                        &dir.join("crosscom.toml"),
                        &[("steam_lobby_mode", toml_str(mode_val))],
                    );
                    self.mode_switch_msg = Some(match res {
                        Ok(()) => (
                            if zh {
                                format!("已保存启动策略为【{lbl_zh}】，游戏内仍可通过「联机大厅」随时热切！")
                            } else {
                                format!("Saved steam_lobby_mode = \"{mode_val}\".")
                            },
                            true,
                        ),
                        Err(e) => (save_failed(zh, &e), false),
                    });
                }
            }
            ui.same_line();
        }
        ui.new_line();
        ui.spacing();

        // Mode 2: Offline LAN (Steam-free)
        let lan_ip_label = lan
            .local_lan_ip
            .map(|ip| format!("{ip}:{}", lan.local_http_port))
            .unwrap_or_else(|| if zh { "未检测到内网网卡".to_owned() } else { "No LAN IP".to_owned() });
        self.label(ui, if zh { "模式 2 · 局域网" } else { "Mode 2 · LAN" });
        ui.same_line_with_pos(self.px(170.0));
        if ui.button(if zh {
            "切换并创建局域网服务器（离线免 Steam）"
        } else {
            "Create LAN Server (No Steam)"
        }) {
            self.mode_switch_msg = Some(Self::save_lan_host(zh, &lan_ip_label));
        }
        ui.same_line();
        if ui.button(if zh {
            "扫描局域网服务器##srv-lan-scan"
        } else {
            "Scan LAN Servers##srv-lan-scan"
        }) {
            crate::lan::probe_now();
            self.mode_switch_msg = Some((
                if zh {
                    "已向局域网发送服务器发现广播 (UDP 21089)...".to_owned()
                } else {
                    "Sent LAN server discovery probe (UDP 21089)...".to_owned()
                },
                true,
            ));
        }
        if lan_mode {
            ui.same_line();
            ui.text_colored(GOOD, if zh { "[当前模式]" } else { "[ACTIVE]" });
        }
        ui.same_line();
        ui.text_colored(MUTED, format!("({lan_ip_label})"));

        let srv_avail_w = ui.content_region_avail()[0].max(self.px(320.0));
        if let Some(msg) = self.lan_hosts_list(ui, &lan.hosts, srv_avail_w, "srv-lan") {
            self.mode_switch_msg = Some(msg);
        }

        self.label(ui, if zh { "手动 IP (备用)" } else { "Manual IP" });
        ui.same_line_with_pos(self.px(170.0));
        {
            let _w = ui.push_item_width(self.px(250.0));
            ui.input_text("##srv-lan-ip-input", &mut self.lan_ip_input)
                .hint(if zh { "房主内网 IP，例: 192.168.1.10" } else { "e.g. 192.168.1.10" })
                .build();
        }
        ui.same_line();
        if ui.button(if zh { "直连此服务器 IP" } else { "Join LAN IP" }) {
            self.mode_switch_msg = Some(Self::save_lan_client(zh, &self.lan_ip_input));
        }

        ui.spacing();

        // Mode 3: Public Community Server
        self.label(ui, if zh { "模式 3 · 社区服" } else { "Mode 3 · Public" });
        ui.same_line_with_pos(self.px(170.0));
        {
            let _w = ui.push_item_width(self.px(250.0));
            ui.input_text("##community-srv-input", &mut self.community_server_input).build();
        }
        ui.same_line();
        if ui.button(if zh { "官方测试服" } else { "Official" }) {
            self.community_server_input = "grfs-test.jdevwebb.net".to_owned();
        }
        ui.same_line();
        if ui.button(if zh { "切换为社区服直连" } else { "Use Community Server" }) {
            let trimmed = self.community_server_input.trim().to_owned();
            if trimmed.is_empty() {
                self.mode_switch_msg = Some((
                    if zh { "社区服务器地址不能为空！".to_owned() } else { "Address cannot be empty.".to_owned() },
                    false,
                ));
            } else if let Some(dir) = game_dir_path() {
                let quoted = toml_str(&trimmed);
                match update_toml_values(
                    &dir.join("crosscom.toml"),
                    &[
                        ("server", quoted),
                        ("auto_local_server", "false".to_owned()),
                        ("steam_relay", "false".to_owned()),
                    ],
                ) {
                    Ok(()) => {
                        self.mode_switch_msg = Some((
                            if zh {
                                format!("已保存为【社区服直连 ({trimmed})】，重启游戏后生效！")
                            } else {
                                format!("Saved server ({trimmed}). Restart game to apply.")
                            },
                            true,
                        ));
                    }
                    Err(e) => {
                        self.mode_switch_msg = Some((save_failed(zh, &e), false));
                    }
                }
            }
        }
        if !sdr.enabled && !lan_mode {
            ui.same_line();
            ui.text_colored(GOOD, if zh { "[当前模式]" } else { "[ACTIVE]" });
        }
        ui.spacing();

        self.label(ui, if zh { "指定网卡 IP" } else { "Peer Address" });
        ui.same_line_with_pos(self.px(170.0));
        {
            let _w = ui.push_item_width(self.px(210.0));
            ui.input_text("##peer-address-input", &mut self.peer_address_input).build();
        }
        ui.same_line();
        if ui.button(if zh { "保存绑定 IP" } else { "Save Peer IP" }) {
            let trimmed = self.peer_address_input.trim().to_owned();
            if !trimmed.is_empty() && trimmed.parse::<std::net::Ipv4Addr>().is_err() {
                self.mode_switch_msg = Some((
                    if zh { "网卡 IPv4 格式无效！".to_owned() } else { "Invalid IPv4 address.".to_owned() },
                    false,
                ));
            } else if let Some(dir) = game_dir_path() {
                let toml_path = dir.join("crosscom.toml");
                let res = if trimmed.is_empty() {
                    remove_toml_keys(&toml_path, &["peer_address"])
                } else {
                    update_toml_values(&toml_path, &[("peer_address", toml_str(&trimmed))])
                };
                self.mode_switch_msg = Some(match res {
                    Ok(()) => (
                        if zh {
                            if trimmed.is_empty() {
                                "已清除 peer_address，恢复自动检测！".to_owned()
                            } else {
                                format!("已绑定直连 IP 为 {trimmed}（重启生效）！")
                            }
                        } else if trimmed.is_empty() {
                            "Cleared peer_address: the address is detected automatically again.".to_owned()
                        } else {
                            format!("Saved peer_address = {trimmed}. Restart the game to apply.")
                        },
                        true,
                    ),
                    Err(e) => (save_failed(zh, &e), false),
                });
            }
        }
        if let Some((msg, ok)) = &self.mode_switch_msg {
            ui.spacing();
            ui.text_colored(if *ok { GOOD } else { BAD }, msg);
        }
    }

    fn save_lan_host(zh: bool, my_ip: &str) -> (String, bool) {
        let Some(dir) = game_dir_path() else {
            return (
                if zh { "未找到游戏目录".to_owned() } else { "Game directory not found".to_owned() },
                false,
            );
        };
        match update_toml_values(
            &dir.join("crosscom.toml"),
            &[
                ("server", "\"127.0.0.1:21080\"".to_owned()),
                ("auto_local_server", "true".to_owned()),
                ("steam_relay", "false".to_owned()),
            ],
        ) {
            Ok(()) => (
                if zh {
                    format!("已切换并创建【局域网服务器】，重启游戏后生效！其他玩家点「扫描局域网服务器」即可加入本机 ({my_ip})")
                } else {
                    format!(
                        "Saved LAN Server Host mode ({my_ip}). Restart the game to apply; the other players then click Scan LAN Servers to join this PC."
                    )
                },
                true,
            ),
            Err(e) => (save_failed(zh, &e), false),
        }
    }

    fn save_lan_client(zh: bool, raw_ip: &str) -> (String, bool) {
        let raw = raw_ip.trim();
        if raw.is_empty() || raw.contains(['"', ' ', '\t']) {
            return (
                if zh {
                    "请输入有效的局域网或虚拟局域网 IP（如 192.168.1.10）".to_owned()
                } else {
                    "Enter a valid LAN IPv4 address.".to_owned()
                },
                false,
            );
        }
        let target = if raw.contains(':') { raw.to_owned() } else { format!("{raw}:21080") };
        let Some(dir) = game_dir_path() else {
            return (
                if zh { "未找到游戏目录".to_owned() } else { "Game directory not found".to_owned() },
                false,
            );
        };
        match update_toml_values(
            &dir.join("crosscom.toml"),
            &[
                ("server", toml_str(&target)),
                ("auto_local_server", "false".to_owned()),
                ("steam_relay", "false".to_owned()),
            ],
        ) {
            Ok(()) => (
                if zh {
                    format!("已加入局域网服务器 {target}，重启游戏后即可连接并自动注册互加好友！")
                } else {
                    format!("Saved LAN server {target}. Restart game to connect.")
                },
                true,
            ),
            Err(e) => (save_failed(zh, &e), false),
        }
    }

    fn lan_hosts_list(
        &self,
        ui: &Ui,
        hosts: &[crate::lan::LanHost],
        avail_w: f32,
        id_prefix: &str,
    ) -> Option<(String, bool)> {
        let zh = self.zh;
        if hosts.is_empty() {
            self.note(
                ui,
                if zh {
                    "暂未扫描到局域网服务器：房主点击「切换并创建局域网服务器」并重启游戏后，其他玩家点击「扫描局域网服务器」即可自动发现并一键加入。"
                } else {
                    "No LAN servers found yet. The host clicks Create LAN Server and restarts the game; the others then click Scan LAN Servers (or enter the host's IP below)."
                },
            );
            return None;
        }

        let mut action_msg = None;
        for (idx, host) in hosts.iter().enumerate() {
            let row_p = ui.cursor_screen_pos();
            let row_h = self.px(42.0);
            let (m_lbl, m_col) = mode_label(&host.mode, zh);
            let endpoint = format!("{}:{}", host.ip, host.port);
            {
                let dl = ui.get_window_draw_list();
                dl.add_rect(
                    row_p,
                    [row_p[0] + avail_w, row_p[1] + row_h],
                    if host.is_self { SELECTED } else { CARD_BG },
                )
                .filled(true)
                .build();
                if host.is_self {
                    dl.add_rect(row_p, [row_p[0] + self.px(3.0), row_p[1] + row_h], ACCENT)
                        .filled(true)
                        .build();
                }
                dl.add_line([row_p[0], row_p[1] + row_h - 1.0], [row_p[0] + avail_w, row_p[1] + row_h - 1.0], LINE)
                    .thickness(1.0)
                    .build();
            }
            ui.set_cursor_screen_pos([row_p[0] + self.px(12.0), row_p[1] + self.px(6.0)]);
            let title = if host.is_self {
                if zh { format!("{}（本机服务器）", host.host_name) } else { format!("{} (This PC)", host.host_name) }
            } else {
                host.host_name.clone()
            };
            ui.text_colored(FG, &title);
            ui.same_line();
            ui.text_colored(m_col, format!("[{m_lbl}]"));
            ui.set_cursor_screen_pos([row_p[0] + self.px(12.0), row_p[1] + self.px(23.0)]);
            ui.text_colored(
                MUTED,
                if zh { format!("{endpoint} · {} 人", host.players) } else { format!("{endpoint} · {} player(s)", host.players) },
            );

            let act_w = self.px(158.0);
            let act_h = self.px(26.0);
            ui.set_cursor_screen_pos([row_p[0] + avail_w - act_w - self.px(10.0), row_p[1] + (row_h - act_h) * 0.5]);
            if host.is_self {
                ui.button_with_size(
                    format!("{}##{id_prefix}-self-{idx}", if zh { "本机服务器" } else { "This Server" }),
                    [act_w, act_h],
                );
            } else if ui.button_with_size(
                format!("{}##{id_prefix}-join-{idx}", if zh { "加入此局域网服务器" } else { "Join LAN Server" }),
                [act_w, act_h],
            ) {
                // Accounts are keyed by name: joining under the host's name signs in as the host,
                // so the two seats share one profile and can't befriend or invite each other.
                // The saved name, not the running one, so renaming on the Account tab is enough.
                let my_name = game_dir_path()
                    .and_then(|dir| crosscom_client_common::config::Config::load(&dir).ok())
                    .map_or_else(|| crate::config().username.clone(), |c| c.username);
                action_msg = Some(if my_name.trim().eq_ignore_ascii_case(host.host_name.trim()) {
                    (
                        if zh {
                            "该主机与本机用户名相同，无法加入：请先在「账号」页改用不同的用户名".to_owned()
                        } else {
                            format!("The host is also named \"{}\": pick another username on the Identity tab first.", host.host_name)
                        },
                        false,
                    )
                } else {
                    Self::save_lan_client(zh, &endpoint)
                });
            }
            ui.set_cursor_screen_pos([row_p[0], row_p[1] + row_h + self.px(6.0)]);
            ui.dummy([0.0, 0.0]);
        }
        action_msg
    }

    fn account_page(&mut self, ui: &Ui) {
        let zh = self.zh;
        let name = &crate::config().username;
        if name.is_empty() {
            self.note(ui, if zh { "crosscom.toml 中未配置用户名。" } else { "No account in crosscom.toml." });
        } else {
            self.row(ui, if zh { "当前登录账号" } else { "Account" }, name, FG);
            let (state, color) = if super::login_was_given() {
                (if zh { "已提交给游戏" } else { "Signing in" }, GOOD)
            } else {
                (if zh { "尚未请求" } else { "Not yet" }, MUTED)
            };
            self.row(ui, if zh { "登录状态" } else { "Sign-in" }, state, color);
        }
        ui.spacing();
        self.note(
            ui,
            if zh {
                "本地 Steam SDR 模式下，同大厅成员会自动在房主本地服务器注册账号并互加为 Cross-Com 好友。"
            } else {
                "In Steam SDR mode, players in the same lobby are provisioned & mutually friended automatically."
            },
        );

        ui.spacing();
        ui.separator();
        ui.spacing();
        self.strong(
            ui,
            ACCENT,
            if zh { "修改登录用户名（写入 crosscom.toml）" } else { "CHANGE USERNAME" },
        );
        ui.spacing();
        self.label(ui, if zh { "新用户名" } else { "New Username" });
        ui.same_line_with_pos(self.px(170.0));
        {
            let _w = ui.push_item_width(self.px(240.0));
            ui.input_text("##username-input", &mut self.username_input).build();
        }
        ui.same_line();
        if ui.button(if zh { "导入 Steam 昵称" } else { "Import Steam Name" }) {
            let sdr = crate::steam_sdr::status();
            if sdr.bridge_ready {
                let sanitized = sanitize_steam_persona(&sdr.persona, sdr.local_steam_id);
                self.username_input = sanitized.clone();
                self.account_msg = Some((
                    if zh {
                        format!("已导入 Steam 昵称合规版本：{sanitized}（请点击“保存用户名”）")
                    } else {
                        format!("Imported {sanitized}; click Save.")
                    },
                    true,
                ));
            } else {
                self.account_msg = Some((
                    if zh { "Steam 桥接未就绪，请先启动 Steam 或手动输入英文用户名。".to_owned() } else { "Steam bridge not ready: start Steam, or type a username (letters and digits).".to_owned() },
                    false,
                ));
            }
        }
        ui.same_line();
        if ui.button(if zh { "保存用户名" } else { "Save Username" }) {
            let trimmed = self.username_input.trim().to_owned();
            if !valid_account_name(&trimmed) {
                self.account_msg = Some((
                    if zh { "格式无效：仅支持 1~32 位英文、数字、-、_、.，不支持中文与空格！".to_owned() } else { "Invalid ASCII username.".to_owned() },
                    false,
                ));
            } else if let Some(dir) = game_dir_path() {
                let res = update_toml_values(&dir.join("crosscom.toml"), &[("username", toml_str(&trimmed))]);
                self.account_msg = Some(match res {
                    Ok(()) => (
                        if zh {
                            format!("已将用户名保存为 {trimmed}（重启游戏后生效）！")
                        } else {
                            format!("Saved username \"{trimmed}\" (takes effect when the game restarts).")
                        },
                        true,
                    ),
                    Err(e) => (save_failed(zh, &e), false),
                });
            }
        }
        self.note(
            ui,
            if zh {
                "规范：1~32 位 ASCII 字符（a-zA-Z0-9_-.），不支持中文和空格。"
            } else {
                "Rule: 1-32 ASCII chars (a-zA-Z0-9_.-)."
            },
        );
        if let Some((msg, ok)) = &self.account_msg {
            ui.spacing();
            ui.text_colored(if *ok { GOOD } else { BAD }, msg);
        }
    }

    fn fix_page(&mut self, ui: &Ui) {
        let zh = self.zh;

        self.section_header(ui, if zh { "画面与性能" } else { "Display & Performance" });
        let mut v_uncap = self.fix.uncap_fps;
        self.setting_toggle_row(
            ui,
            "##fix-uncap",
            if zh { "解锁帧率上限与全屏 60Hz 锁定" } else { "Uncap Framerate & 60Hz Lock" },
            if zh { "解除游戏内建 60FPS 与全屏刷新率限制" } else { "Remove built-in 60Hz and FPS limits" },
            &mut v_uncap,
        );
        self.fix.uncap_fps = v_uncap;

        let mut v_border = self.fix.borderless;
        self.setting_toggle_row(
            ui,
            "##fix-border",
            if zh { "无边框全屏窗口模式" } else { "Borderless Windowed Mode" },
            if zh { "消除切屏黑屏，提升现代系统稳定性" } else { "Smooth Alt-Tab without exclusive fullscreen crash" },
            &mut v_border,
        );
        self.fix.borderless = v_border;

        let mut v_pause = self.fix.pause_on_focus_loss;
        self.setting_toggle_row(
            ui,
            "##fix-pause",
            if zh { "窗口失焦时自动暂停" } else { "Pause on Focus Loss" },
            if zh { "建议关闭，防止后台切屏导致联机超时" } else { "Recommended OFF for multiplayer stability" },
            &mut v_pause,
        );
        self.fix.pause_on_focus_loss = v_pause;

        let mut v_res = self.fix.fix_resolution;
        self.setting_toggle_row(
            ui,
            "##fix-res",
            if zh { "超宽屏分辨率修正" } else { "Fix Ultrawide Resolution" },
            if zh { "解除 21:9 / 32:9 分辨率枚举与纵横比限制" } else { "Allow 21:9 and custom aspect ratios" },
            &mut v_res,
        );
        self.fix.fix_resolution = v_res;

        let mut v_hud = self.fix.fix_hud;
        self.setting_toggle_row(
            ui,
            "##fix-hud",
            if zh { "超宽屏 HUD 居中修复" } else { "Fix Ultrawide HUD" },
            if zh { "防止 21:9 下 UI 准星与界面被横向拉伸" } else { "Keep HUD elements properly scaled in 21:9" },
            &mut v_hud,
        );
        self.fix.fix_hud = v_hud;

        let mut v_vig = self.fix.remove_ads_vignette;
        self.setting_toggle_row(
            ui,
            "##fix-vig",
            if zh { "举枪瞄准去除暗角晕影" } else { "Remove ADS Vignette" },
            if zh { "移除开镜瞄准时屏幕四周变暗遮罩" } else { "Disable dark edge vignette while aiming" },
            &mut v_vig,
        );
        self.fix.remove_ads_vignette = v_vig;

        let mut v_intro = self.fix.skip_intro_videos;
        self.setting_toggle_row(
            ui,
            "##fix-intro",
            if zh { "跳过开场启动动画" } else { "Skip Intro Videos" },
            if zh { "启动游戏直达标题画面（crosscom.toml）" } else { "Skip Ubisoft/splash movies on launch" },
            &mut v_intro,
        );
        self.fix.skip_intro_videos = v_intro;

        let mut v_cutskip = self.fix.cutscene_skip;
        self.setting_toggle_row(
            ui,
            "##fix-cutskip",
            if zh { "过场动画按键一键跳过" } else { "One-Key Cutscene Skip" },
            if zh { "播放过场或任务简报时按 Space / Esc / Enter 或手柄 A / B / Start 立即跳过" } else { "Press Space/Esc/Enter or A/B/Start during Bink cutscenes to skip immediately" },
            &mut v_cutskip,
        );
        self.fix.cutscene_skip = v_cutskip;

        self.section_header(ui, if zh { "系统稳定与汉化" } else { "System & Localization" });
        self.label(ui, if zh { "CPU 核心数限制" } else { "Max CPU Cores" });
        ui.same_line_with_pos(self.px(170.0));
        for cores in [0, 2, 4, 6, 8] {
            let active = self.fix.max_cpu_cores == cores;
            let _b = ui.push_style_color(StyleColor::Button, if active { SELECTED } else { CONTROL });
            let _t = ui.push_style_color(StyleColor::Text, if active { ACCENT } else { SOFT });
            let lbl = if cores == 0 {
                if zh { "不限(0)".to_owned() } else { "All(0)".to_owned() }
            } else if zh {
                format!("{cores} 核")
            } else {
                format!("{cores} cores")
            };
            if ui.button(lbl) {
                self.fix.max_cpu_cores = cores;
            }
            ui.same_line();
        }
        ui.new_line();
        ui.spacing();

        let mut v_zhcn = self.fix.enable_interwise;
        self.setting_toggle_row(
            ui,
            "##fix-zhcn",
            if zh { "英特卫简体中文汉化 + 2K 清晰抗炫光字库" } else { "Interwise Simplified Chinese Text & 2K Fonts" },
            if zh {
                "加载 LG_Dat 简中文本并启用 Win10/11 DX11 渲染桥接"
            } else {
                "Loads LG_Dat.dll (Chinese game text, needs the Chinese package) via a Win10/11 DX11 bridge. Off = English"
            },
            &mut v_zhcn,
        );
        self.fix.enable_interwise = v_zhcn;

        self.section_header(ui, if zh { "DLC 与全内容解锁" } else { "DLC & Unlocks" });

        let mut v_dlc = self.fix.unlock_all_dlc;
        self.setting_toggle_row(
            ui,
            "##fix-dlc",
            if zh { "授权全部 3 个 DLC 扩展包" } else { "Unlock All 3 DLC Packs" },
            if zh { "北极打击 / 渡鸦打击 / 凯伯尔打击 自动挂载授权" } else { "Arctic Strike, Raven Strike & Khyber Strike" },
            &mut v_dlc,
        );
        self.fix.unlock_all_dlc = v_dlc;

        let mut v_all = self.fix.unlock_all_content;
        self.setting_toggle_row(
            ui,
            "##fix-all",
            if zh { "全武器 / 多人配件 / 游击地图 / 等级上限 80" } else { "Unlock Weapons, MP Attachments & Level Cap 80" },
            if zh { "解锁 Gunsmith 全部配件迷彩、游击 50 波与 Uplay 奖励" } else { "Unlock MP Gunsmith, Guerrilla maps & rewards" },
            &mut v_all,
        );
        self.fix.unlock_all_content = v_all;

        let mut v_camp = self.fix.unlock_all_campaign_missions;
        self.setting_toggle_row(
            ui,
            "##fix-camp",
            if zh { "强制解锁全部主线战役章节选关" } else { "Unlock All Campaign Missions" },
            if zh { "内存注入 6 处选关门控，直接开启全 12 关任务选择" } else { "Unlock Campaign Mission Select 1..12 without overwriting save" },
            &mut v_camp,
        );
        self.fix.unlock_all_campaign_missions = v_camp;

        let mut v_pass = self.fix.bypass_uplay_passport;
        self.setting_toggle_row(
            ui,
            "##fix-pass",
            if zh { "绕过 Uplay Passport 验证" } else { "Bypass Uplay Passport" },
            if zh { "跳过已停服的 Uplay 通行证检测" } else { "Bypass defunct Uplay Passport check" },
            &mut v_pass,
        );
        self.fix.bypass_uplay_passport = v_pass;

        ui.spacing();
        let _b = ui.push_style_color(StyleColor::Button, ACCENT);
        let _bh = ui.push_style_color(StyleColor::ButtonHovered, ACCENT_HOVER);
        let _t = ui.push_style_color(StyleColor::Text, CHROME_BG);
        if ui.button_with_size(if zh { "保存补丁设置" } else { "Save Fix Settings" }, [self.px(140.0), self.px(32.0)]) {
            let b = |v: bool| if v { "true".to_owned() } else { "false".to_owned() };
            let Some(dir) = game_dir_path() else {
                self.fix_save_msg = Some((if zh { "无法定位游戏目录！" } else { "Couldn't find the game folder." }.to_owned(), false));
                return;
            };
            let ini_res = update_ini_values(
                &dir.join("plugins").join("FutureSoldierFix.ini"),
                &[
                    ("Borderless", "Enabled", b(self.fix.borderless)),
                    ("Borderless", "PauseOnFocusLoss", b(self.fix.pause_on_focus_loss)),
                    ("Uncap Framerate", "Enabled", b(self.fix.uncap_fps)),
                    ("Remove ADS Vignette", "Enabled", b(self.fix.remove_ads_vignette)),
                    ("Cutscene Skip", "Enabled", b(self.fix.cutscene_skip)),
                    ("Fix Resolution", "Enabled", b(self.fix.fix_resolution)),
                    ("Fix HUD", "Enabled", b(self.fix.fix_hud)),
                    ("System", "MaxCpuCores", self.fix.max_cpu_cores.to_string()),
                    ("Localization", "EnableInterwise", b(self.fix.enable_interwise)),
                    ("Unlocks", "UnlockAllDlc", b(self.fix.unlock_all_dlc)),
                    ("Unlocks", "UnlockAllContent", b(self.fix.unlock_all_content)),
                    ("Unlocks", "UnlockAllCampaignMissions", b(self.fix.unlock_all_campaign_missions)),
                    ("Unlocks", "BypassUplayPassport", b(self.fix.bypass_uplay_passport)),
                ],
            );
            let toml_res = update_toml_values(
                &dir.join("crosscom.toml"),
                &[("skip_intro_videos", b(self.fix.skip_intro_videos))],
            );
            match (ini_res, toml_res) {
                (Ok(()), Ok(())) => {
                    self.fix_save_msg = Some((
                        if zh {
                            "已保存至 FutureSoldierFix.ini 与 crosscom.toml，重启游戏后生效！".to_owned()
                        } else {
                            "Saved to FutureSoldierFix.ini & crosscom.toml. Restart the game to apply.".to_owned()
                        },
                        true,
                    ));
                }
                (Err(e), _) | (_, Err(e)) => {
                    self.fix_save_msg = Some((save_failed(zh, &e), false));
                }
            }
        }
        drop(_b);
        ui.same_line();
        if ui.button_with_size(if zh { "恢复推荐默认" } else { "Reset Defaults" }, [self.px(120.0), self.px(32.0)]) {
            self.fix = FixSettings::default();
            self.fix_save_msg = Some((
                if zh { "已恢复推荐设置，请点击“保存补丁设置”。".to_owned() } else { "Reset to defaults; click Save.".to_owned() },
                true,
            ));
        }
        if let Some((msg, ok)) = &self.fix_save_msg {
            ui.spacing();
            ui.text_colored(if *ok { GOOD } else { BAD }, msg);
        }
    }

    fn gyro_page(&mut self, ui: &Ui) {
        let zh = self.zh;
        let tel = self.gyro_tel.clone();
        let avail = ui.content_region_avail()[0];

        // 1. Live Hardware & Telemetry Status Card
        let card_p = ui.cursor_screen_pos();
        let card_h = self.px(116.0);
        {
            let dl = ui.get_window_draw_list();
            dl.add_rect(card_p, [card_p[0] + avail, card_p[1] + card_h], CARD_BG)
                .filled(true)
                .build();
            dl.add_rect(
                card_p,
                [card_p[0] + self.px(3.0), card_p[1] + card_h],
                if tel.gyro_currently_active { ACCENT } else { CONTROL_LINE },
            )
            .filled(true)
            .build();
            dl.add_rect(
                card_p,
                [card_p[0] + avail, card_p[1] + card_h],
                if tel.gyro_currently_active { alpha(ACCENT, 0.45) } else { LINE },
            )
            .thickness(1.0)
            .build();

            let status_col = if tel.connected {
                GOOD
            } else if tel.ipc_connected {
                WARN
            } else {
                BAD
            };
            dl.add_circle([card_p[0] + self.px(16.0), card_p[1] + self.px(18.0)], self.px(5.0), status_col)
                .filled(true)
                .build();
        }

        ui.set_cursor_screen_pos([card_p[0] + self.px(28.0), card_p[1] + self.px(10.0)]);
        let dev_title = if tel.connected {
            let dev = if tel.device_name.is_empty() { "HID Gyro Controller" } else { tel.device_name.as_str() };
            if zh {
                format!("{dev}   ·   {} Hz   ·   数据包 #{}", tel.report_rate_hz, tel.total_reports)
            } else {
                format!("{dev}   ·   {} Hz   ·   Reports #{}", tel.report_rate_hz, tel.total_reports)
            }
        } else if tel.ipc_connected {
            if zh {
                "等待手柄连接（请插上 Steam Controller 2026 接收器或有线 / DualSense / DS4）".to_owned()
            } else {
                "Waiting for Steam Controller 2026 (Triton) / DualSense / DS4 HID...".to_owned()
            }
        } else if zh {
            "未检测到 FutureSoldierFix.asi 共享内存（仅可调整预设，需加载补丁插件）".to_owned()
        } else {
            "FutureSoldierFix.asi IPC offline (edits saved to INI only)".to_owned()
        };
        self.strong(ui, if tel.connected { FG } else { SOFT }, &dev_title);

        ui.set_cursor_screen_pos([card_p[0] + self.px(16.0), card_p[1] + self.px(34.0)]);
        let hook_txt = if tel.hook_attached {
            if zh { "Yeti 摄像机直注 (0x0A3E00): 已挂载" } else { "Yeti Camera Hook (0x0A3E00): Attached" }
        } else if zh {
            "Yeti 摄像机直注: 等待进入游戏"
        } else {
            "Yeti Camera Hook: Waiting"
        };
        let act_txt = if tel.gyro_currently_active {
            if zh { "激活状态: 实时追踪中" } else { "Gyro: ACTIVE" }
        } else if zh {
            "激活状态: 待机"
        } else {
            "Gyro: Idle"
        };
        let stance_txt = match (zh, tel.current_sens_mode) {
            (true, 1) => "当前姿态: 举枪 ADS",
            (true, 2) => "当前姿态: 高倍镜 Scope",
            (true, _) => "当前姿态: 腰射 Hipfire",
            (false, 1) => "Stance: ADS",
            (false, 2) => "Stance: Scope",
            (false, _) => "Stance: Hipfire",
        };
        let calib_txt = match (zh, tel.calib_state) {
            (true, 1) => "零偏: 采样校准中...",
            (true, 2) => "零偏: 已校准",
            (true, _) => "零偏: 自动",
            (false, 1) => "Bias: Calibrating...",
            (false, 2) => "Bias: Ready",
            (false, _) => "Bias: Auto",
        };
        ui.text_colored(if tel.hook_attached { GOOD } else { MUTED }, hook_txt);
        ui.set_cursor_screen_pos([card_p[0] + self.px(250.0), card_p[1] + self.px(34.0)]);
        ui.text_colored(if tel.gyro_currently_active { ACCENT } else { MUTED }, act_txt);
        ui.set_cursor_screen_pos([card_p[0] + self.px(400.0), card_p[1] + self.px(34.0)]);
        ui.text_colored(SOFT, stance_txt);
        ui.set_cursor_screen_pos([card_p[0] + self.px(540.0), card_p[1] + self.px(34.0)]);
        ui.text_colored(if tel.calib_state == 1 { WARN } else { MUTED }, calib_txt);

        // Touch & trigger pills
        ui.set_cursor_screen_pos([card_p[0] + self.px(16.0), card_p[1] + self.px(58.0)]);
        let indicators = [
            (if zh { "右摇杆触摸" } else { "R-Stick Touch" }, (tel.active_touch_mask & 0x01) != 0),
            (if zh { "右触控板" } else { "R-Pad Touch" }, (tel.active_touch_mask & 0x02) != 0),
            (if zh { "左摇杆" } else { "L-Stick" }, (tel.active_touch_mask & 0x04) != 0),
            (if zh { "左板" } else { "L-Pad" }, (tel.active_touch_mask & 0x08) != 0),
            (if zh { "背键握持" } else { "Grip Aux" }, (tel.active_touch_mask & 0x30) != 0),
            (if zh { "LT 举枪" } else { "LT ADS" }, tel.ads_lt_held),
            ("LB", tel.lb_held),
            ("RB", tel.rb_held),
        ];
        for (i, (label, lit)) in indicators.into_iter().enumerate() {
            if i > 0 {
                ui.same_line();
            }
            let _bg = ui.push_style_color(StyleColor::Button, if lit { SELECTED } else { CONTROL });
            let _fg = ui.push_style_color(StyleColor::Text, if lit { ACCENT } else { MUTED });
            let _fp = ui.push_style_var(StyleVar::FramePadding([self.px(6.0), self.px(2.0)]));
            let _ = ui.small_button(format!("{label}##ind-{i}"));
        }
        if tel.xinput_fallback_active {
            ui.same_line();
            ui.text_colored(GOOD, if zh { "· XInput 桥接中" } else { "· XInput Bridge" });
        }

        // Raw & filtered gyro telemetry line
        ui.set_cursor_screen_pos([card_p[0] + self.px(16.0), card_p[1] + self.px(86.0)]);
        if let Some(fonts) = &self.fonts {
            let _f = ui.push_font(fonts.small);
            ui.text_colored(
                MUTED,
                if zh {
                    format!(
                        "角速度 (deg/s): Raw({:+.1}, {:+.1}, {:+.1})  输出 Yaw={:+.1} Pitch={:+.1}   零偏({:+.2}, {:+.2}, {:+.2})",
                        tel.raw_dps[0],
                        tel.raw_dps[1],
                        tel.raw_dps[2],
                        tel.filtered_dps[0],
                        tel.filtered_dps[1],
                        tel.bias_dps[0],
                        tel.bias_dps[1],
                        tel.bias_dps[2]
                    )
                } else {
                    format!(
                        "deg/s: Raw({:+.1}, {:+.1}, {:+.1})  Out(Y={:+.1}, P={:+.1})  Bias({:+.2}, {:+.2}, {:+.2})",
                        tel.raw_dps[0],
                        tel.raw_dps[1],
                        tel.raw_dps[2],
                        tel.filtered_dps[0],
                        tel.filtered_dps[1],
                        tel.bias_dps[0],
                        tel.bias_dps[1],
                        tel.bias_dps[2]
                    )
                },
            );
        }

        ui.set_cursor_screen_pos([card_p[0], card_p[1] + card_h + self.px(10.0)]);
        ui.dummy([0.0, 0.0]);

        let mut changed = false;

        // 2. Master Enable, Activation Mode & Gyro Space
        self.section_header(ui, if zh { "激活方式与空间映射（实时生效）" } else { "Activation & Gyro Space (Live)" });

        let mut v_enabled = self.gyro.enabled;
        if self.setting_toggle_row_ret(
            ui,
            "##gyro-en",
            if zh { "启用 Gyro4All 原生视角陀螺仪瞄准" } else { "Enable Native Camera Gyro Aim" },
            if zh { "直接注入 Yeti 摄像机角度增量（不模拟鼠标，UI 按键零闪烁）" } else { "Direct Yeti camera yaw/pitch injection without mouse emulation" },
            &mut v_enabled,
        ) {
            self.gyro.enabled = v_enabled;
            changed = true;
        }

        let mut v_rep_stick = self.gyro.replace_right_stick;
        if self.setting_toggle_row_ret(
            ui,
            "##gyro-repstick",
            if zh { "将摇杆视角替换为游戏原生统一输入（避免与陀螺仪冲突）" } else { "Unified Native Right-Stick Aim (Avoid Gyro Conflict)" },
            if zh { "接管游戏右摇杆并通过同一摄像机接口输入，消除卡顿拉扯（开启后下方可调曲线/灵敏度/死区）" } else { "Routes right stick through native camera injection cleanly alongside gyro" },
            &mut v_rep_stick,
        ) {
            self.gyro.replace_right_stick = v_rep_stick;
            changed = true;
        }

        if self.gyro.replace_right_stick {
            self.section_header(ui, if zh { "统一右摇杆视角调校（实时生效）" } else { "Unified Right-Stick Aiming (Live)" });

            self.label(ui, if zh { "响应曲线" } else { "Response Curve" });
            ui.same_line_with_pos(self.px(170.0));
            ui.set_next_item_width(self.px(320.0));
            let curve_zh = [
                "普通 (Standard · 1.8次幂舒适平滑)",
                "线性 (Linear · 1:1 直出无加速)",
                "精细 (Precision · 2.6次幂微调)",
            ];
            let curve_en = [
                "Standard (power 1.8, smooth)",
                "Linear (1:1, no acceleration)",
                "Precision (power 2.6, fine control)",
            ];
            let curve_items = if zh { curve_zh } else { curve_en };
            let mut c_idx = self.gyro.stick_curve.min(curve_items.len() - 1);
            if ui.combo_simple_string("##stick-curve", &mut c_idx, &curve_items) {
                self.gyro.stick_curve = c_idx;
                changed = true;
            }

            let sw = self.px(320.0);
            let mut sx = self.gyro.stick_sens_x;
            if self.gyro_slider(ui, if zh { "摇杆水平灵敏度" } else { "Stick Horiz Speed" }, "##stick-sx", &mut sx, 30.0, 600.0, "%.0f °/s", sw) {
                self.gyro.stick_sens_x = sx;
                changed = true;
            }
            let mut sy = self.gyro.stick_sens_y;
            if self.gyro_slider(ui, if zh { "摇杆垂直灵敏度" } else { "Stick Vert Speed" }, "##stick-sy", &mut sy, 30.0, 450.0, "%.0f °/s", sw) {
                self.gyro.stick_sens_y = sy;
                changed = true;
            }
            let mut sads = self.gyro.stick_ads_scale;
            if self.gyro_slider(ui, if zh { "摇杆举枪倍率 (ADS)" } else { "Stick ADS Scale" }, "##stick-ads", &mut sads, 0.10, 1.50, "%.2fx", sw) {
                self.gyro.stick_ads_scale = sads;
                changed = true;
            }
            let mut sdz = self.gyro.stick_deadzone;
            if self.gyro_slider(ui, if zh { "摇杆内死区 (Deadzone)" } else { "Stick Deadzone" }, "##stick-dz", &mut sdz, 0.0, 0.35, "%.2f", sw) {
                self.gyro.stick_deadzone = sdz;
                changed = true;
            }
            let mut saccel = self.gyro.stick_accel;
            if self.gyro_slider(ui, if zh { "摇杆外圈加速度" } else { "Stick Acceleration" }, "##stick-accel", &mut saccel, 0.0, 2.5, "%.2fx", sw) {
                self.gyro.stick_accel = saccel;
                changed = true;
            }
            if let Some(fonts) = &self.fonts {
                let _f = ui.push_font(fonts.small);
                ui.set_cursor_pos([self.px(170.0), ui.cursor_pos()[1]]);
                ui.text_colored(
                    MUTED,
                    if zh {
                        "0.00 = 关闭加速度（纯匀速）；>0 仅在推满外圈时平滑提速"
                    } else {
                        "0.00 = Off (no accel); >0 smoothly boosts full outer-rim deflection"
                    },
                );
            }

            self.label(ui, if zh { "摇杆轴向" } else { "Stick Axis" });
            ui.same_line_with_pos(self.px(170.0));
            let mut v_sinvy = self.gyro.stick_invert_y;
            if self.blue_checkbox(ui, "##stick-invy", &mut v_sinvy) {
                self.gyro.stick_invert_y = v_sinvy;
                changed = true;
            }
            ui.same_line();
            ui.text_colored(FG, if zh { "反转摇杆垂直方向 (Y)" } else { "Invert Stick Y" });
            ui.spacing();
        }

        self.label(ui, if zh { "触发方式" } else { "Activation" });
        ui.same_line_with_pos(self.px(170.0));
        ui.set_next_item_width(self.px(320.0));
        let act_labels_zh = [
            "常开 (Always On)",
            "举枪瞄准 (按住 LT)",
            "按住 LB 激活",
            "按住 RB 激活",
            "电容触摸右摇杆 (Steam Controller 2026)",
            "电容触摸右触控板 (SC2026 / DualSense)",
            "触摸右摇杆或右触控板 (SC 2026 推荐)",
            "触摸背键握持电容区 (SC 2026 Grip)",
        ];
        let act_labels_en = [
            "Always On",
            "ADS Hold (LT Trigger)",
            "Hold LB",
            "Hold RB",
            "Capacitive Touch: R-Stick",
            "Capacitive Touch: R-Pad / Touchpad",
            "Capacitive Touch: R-Stick or R-Pad (Recommended)",
            "Capacitive Touch: Grip Aux",
        ];
        let act_items = if zh { act_labels_zh } else { act_labels_en };
        let mut act_idx = self.gyro.activation_mode.min(act_items.len() - 1);
        if ui.combo_simple_string("##gyro-act", &mut act_idx, &act_items) {
            self.gyro.activation_mode = act_idx;
            changed = true;
        }

        let mut v_ads_over = self.gyro.ads_always_active;
        if self.setting_toggle_row_ret(
            ui,
            "##gyro-adsover",
            if zh { "触摸模式下按住 LT 举枪强制激活" } else { "Always Activate Gyro While Holding LT (ADS)" },
            if zh { "防止仅按 LT 开镜开火时拇指短暂离开右摇杆导致体感中断" } else { "Keeps gyro active during LT ADS even in capacitive touch modes" },
            &mut v_ads_over,
        ) {
            self.gyro.ads_always_active = v_ads_over;
            changed = true;
        }

        self.label(ui, if zh { "空间坐标系" } else { "Gyro Space" });
        ui.same_line_with_pos(self.px(170.0));
        ui.set_next_item_width(self.px(320.0));
        let space_labels_zh = [
            "Player Space (重力世界空间 · 推荐，倾斜握持也水平)",
            "Local Yaw (机身 Y 轴直接偏航)",
            "Local Roll (机身 Z 轴横滚转向)",
        ];
        let space_labels_en = [
            "Player Space (Gravity World · Recommended)",
            "Local Yaw (Controller Yaw Axis)",
            "Local Roll (Steering / Handheld Roll)",
        ];
        let space_items = if zh { space_labels_zh } else { space_labels_en };
        let mut sp_idx = self.gyro.gyro_space.min(space_items.len() - 1);
        if ui.combo_simple_string("##gyro-space", &mut sp_idx, &space_items) {
            self.gyro.gyro_space = sp_idx;
            changed = true;
        }

        let mut v_block_stick = self.gyro.block_stick_during_gyro;
        if self.setting_toggle_row_ret(
            ui,
            "##gyro-blkstick",
            if zh { "开启时屏蔽右摇杆输入" } else { "Suppress Right Stick While Gyro Active" },
            if zh { "关闭 = 右摇杆大范围转身 + 陀螺仪微调混操（Gyro4All 默认）" } else { "Off = Hybrid Stick + Gyro (Gyro4All default)" },
            &mut v_block_stick,
        ) {
            self.gyro.block_stick_during_gyro = v_block_stick;
            changed = true;
        }
        if self.gyro.block_stick_during_gyro && matches!(self.gyro.activation_mode, 4 | 6) {
            if let Some(fonts) = &self.fonts {
                let _f = ui.push_font(fonts.small);
                ui.set_cursor_pos([self.px(170.0), ui.cursor_pos()[1]]);
                ui.text_colored(
                    WARN,
                    if zh {
                        "提示：当前为触摸右摇杆激活，开启此项会导致手指碰到右摇杆时摇杆无法转身，建议关闭！"
                    } else {
                        "Warning: Touch R-Stick activation + Suppress R-Stick blocks thumbstick turning while touched!"
                    },
                );
            }
        }

        // 3. Real-World Sensitivity & Filtering Sliders
        self.section_header(ui, if zh { "灵敏度与滤波微调（Real-World Sensitivity）" } else { "Sensitivity & Filtering" });

        let slider_w = self.px(320.0);
        let mut hip = self.gyro.hipfire_sens;
        if self.gyro_slider(ui, if zh { "腰射灵敏度 (RWS)" } else { "Hipfire Sens (RWS)" }, "##gyro-hip", &mut hip, 0.2, 8.0, "%.2fx", slider_w) {
            self.gyro.hipfire_sens = hip;
            changed = true;
        }
        let mut ads = self.gyro.ads_scale;
        if self.gyro_slider(ui, if zh { "举枪瞄准倍率 (ADS)" } else { "ADS Multiplier" }, "##gyro-ads", &mut ads, 0.1, 2.0, "%.2fx", slider_w) {
            self.gyro.ads_scale = ads;
            changed = true;
        }
        let mut scope = self.gyro.scope_scale;
        if self.gyro_slider(ui, if zh { "高倍镜倍率 (Scope)" } else { "Scope Multiplier" }, "##gyro-scope", &mut scope, 0.1, 2.0, "%.2fx", slider_w) {
            self.gyro.scope_scale = scope;
            changed = true;
        }
        let mut vert = self.gyro.vert_ratio;
        if self.gyro_slider(ui, if zh { "垂直灵敏度比例" } else { "Vertical Ratio" }, "##gyro-vert", &mut vert, 0.2, 1.5, "%.2fx", slider_w) {
            self.gyro.vert_ratio = vert;
            changed = true;
        }
        let mut tight = self.gyro.tightening_deg_s;
        if self.gyro_slider(ui, if zh { "微动紧致 (Tightening)" } else { "Tightening (deg/s)" }, "##gyro-tight", &mut tight, 0.0, 5.0, "%.2f °/s", slider_w) {
            self.gyro.tightening_deg_s = tight;
            changed = true;
        }
        let mut smooth = self.gyro.smoothing_ms;
        if self.gyro_slider(ui, if zh { "指数平滑时间常数" } else { "Smoothing" }, "##gyro-smooth", &mut smooth, 0.0, 30.0, "%.1f ms", slider_w) {
            self.gyro.smoothing_ms = smooth;
            changed = true;
        }

        ui.spacing();
        self.label(ui, if zh { "轴向反转" } else { "Axis Invert" });
        ui.same_line_with_pos(self.px(170.0));
        let mut v_invx = self.gyro.invert_x;
        if self.blue_checkbox(ui, "##invx", &mut v_invx) {
            self.gyro.invert_x = v_invx;
            changed = true;
        }
        ui.same_line();
        ui.text_colored(FG, if zh { "反转水平方向 (X)" } else { "Invert X" });
        ui.same_line_with_pos(self.px(370.0));
        let mut v_invy = self.gyro.invert_y;
        if self.blue_checkbox(ui, "##invy", &mut v_invy) {
            self.gyro.invert_y = v_invy;
            changed = true;
        }
        ui.same_line();
        ui.text_colored(FG, if zh { "反转垂直方向 (Y)" } else { "Invert Y" });

        // 4. Steam Controller 2026 & Calibration
        self.section_header(ui, if zh { "零偏校准与 Steam Controller 2026 桥接" } else { "Calibration & Triton Bridge" });

        let mut v_autocal = self.gyro.auto_calibrate;
        if self.setting_toggle_row_ret(
            ui,
            "##gyro-autocal",
            if zh { "静止自动微调零偏漂移" } else { "Auto Stillness Bias Calibration" },
            if zh { "手柄静置时自动吸收微小温度零偏，消除缓慢自动飘移" } else { "Tracks gyro zero-bias automatically while resting still" },
            &mut v_autocal,
        ) {
            self.gyro.auto_calibrate = v_autocal;
            changed = true;
        }

        let mut v_xibridge = self.gyro.triton_xinput_bridge;
        if self.setting_toggle_row_ret(
            ui,
            "##gyro-xibridge",
            if zh { "未开 Steam Input 时自动桥接 SC2026 为 XInput + 震动" } else { "SC 2026 Standalone XInput + Rumble Bridge" },
            if zh { "若未运行 Steam 客户端，自动将 Triton 手柄与扳机马达映射至 XInput 0 号位" } else { "Maps Triton buttons/sticks/rumble to XInput slot 0 if Steam Input is off" },
            &mut v_xibridge,
        ) {
            self.gyro.triton_xinput_bridge = v_xibridge;
            changed = true;
        }

        let mut v_lizard = self.gyro.triton_disable_lizard;
        if self.setting_toggle_row_ret(
            ui,
            "##gyro-lizard",
            if zh { "屏蔽 SC2026 桌面 Lizard 鼠标模拟（防抢鼠标焦点）" } else { "Send Triton Lizard-Mode-Off" },
            if zh { "防止右触控板在未开 Steam Input 时向 Windows 桌面发送伪鼠标移动" } else { "Prevents Triton firmware mouse/keyboard emulation when connected directly" },
            &mut v_lizard,
        ) {
            self.gyro.triton_disable_lizard = v_lizard;
            changed = true;
        }

        if changed {
            self.gyro_ipc.push_config(&self.gyro);
        }

        ui.spacing();
        let _bc = ui.push_style_color(StyleColor::Button, CONTROL);
        if ui.button_with_size(if zh { "校准静止零偏 (0.5秒)" } else { "Calibrate Still (0.5s)" }, [self.px(165.0), self.px(32.0)]) {
            self.gyro_ipc.request_calibrate();
            self.gyro_save_msg = Some((
                if zh { "正在采样 0.5 秒静止零偏，请保持手柄平稳...".to_owned() } else { "Sampling 0.5s bias, keep controller still...".to_owned() },
                true,
            ));
        }
        drop(_bc);

        ui.same_line();
        let _bs = ui.push_style_color(StyleColor::Button, ACCENT);
        let _bsh = ui.push_style_color(StyleColor::ButtonHovered, ACCENT_HOVER);
        let _bst = ui.push_style_color(StyleColor::Text, CHROME_BG);
        if ui.button_with_size(if zh { "保存至配置文件" } else { "Save to INI" }, [self.px(140.0), self.px(32.0)]) {
            let b = |v: bool| if v { "true".to_owned() } else { "false".to_owned() };
            if let Some(dir) = game_dir_path() {
                let res = update_ini_values(
                    &dir.join("plugins").join("FutureSoldierFix.ini"),
                    &[
                        ("Gyro", "Enabled", b(self.gyro.enabled)),
                        ("Gyro", "ActivationMode", self.gyro.activation_mode.to_string()),
                        ("Gyro", "AdsAlwaysActive", b(self.gyro.ads_always_active)),
                        ("Gyro", "GyroSpace", self.gyro.gyro_space.to_string()),
                        ("Gyro", "HipfireSensitivity", format!("{:.2}", self.gyro.hipfire_sens)),
                        ("Gyro", "AdsScale", format!("{:.2}", self.gyro.ads_scale)),
                        ("Gyro", "ScopeScale", format!("{:.2}", self.gyro.scope_scale)),
                        ("Gyro", "VerticalRatio", format!("{:.2}", self.gyro.vert_ratio)),
                        ("Gyro", "InvertX", b(self.gyro.invert_x)),
                        ("Gyro", "InvertY", b(self.gyro.invert_y)),
                        ("Gyro", "TighteningDegPerSec", format!("{:.2}", self.gyro.tightening_deg_s)),
                        ("Gyro", "SmoothingMs", format!("{:.1}", self.gyro.smoothing_ms)),
                        ("Gyro", "AutoCalibrate", b(self.gyro.auto_calibrate)),
                        ("Gyro", "AutoCalThreshold", format!("{:.2}", self.gyro.auto_cal_threshold)),
                        ("Gyro", "BlockStickDuringGyro", b(self.gyro.block_stick_during_gyro)),
                        ("Gyro", "TritonXInputBridge", b(self.gyro.triton_xinput_bridge)),
                        ("Gyro", "TritonDisableLizard", b(self.gyro.triton_disable_lizard)),
                        ("Gyro", "ReplaceRightStick", b(self.gyro.replace_right_stick)),
                        ("Gyro", "StickCurve", self.gyro.stick_curve.to_string()),
                        ("Gyro", "StickSensitivityX", format!("{:.1}", self.gyro.stick_sens_x)),
                        ("Gyro", "StickSensitivityY", format!("{:.1}", self.gyro.stick_sens_y)),
                        ("Gyro", "StickDeadzone", format!("{:.2}", self.gyro.stick_deadzone)),
                        ("Gyro", "StickAdsScale", format!("{:.2}", self.gyro.stick_ads_scale)),
                        ("Gyro", "StickAcceleration", format!("{:.2}", self.gyro.stick_accel)),
                        ("Gyro", "StickInvertY", b(self.gyro.stick_invert_y)),
                    ],
                );
                match res {
                    Ok(()) => {
                        self.gyro_save_msg = Some((
                            if zh {
                                "已实时应用并保存至 plugins\\FutureSoldierFix.ini [Gyro]！".to_owned()
                            } else {
                                "Applied live & saved to plugins\\FutureSoldierFix.ini [Gyro].".to_owned()
                            },
                            true,
                        ));
                    }
                    Err(e) => {
                        self.gyro_save_msg = Some((save_failed(zh, &e), false));
                    }
                }
            } else {
                self.gyro_save_msg = Some(("无法定位游戏目录！".to_owned(), false));
            }
        }
        drop(_bs);

        ui.same_line();
        if ui.button_with_size(if zh { "恢复推荐默认" } else { "Reset Defaults" }, [self.px(120.0), self.px(32.0)]) {
            self.gyro_ipc.request_reset(&mut self.gyro);
            self.gyro_save_msg = Some((
                if zh { "已恢复陀螺仪推荐设置并实时应用（如需持久化请点击保存）。".to_owned() } else { "Reset to defaults and applied live; click Save to keep them.".to_owned() },
                true,
            ));
        }

        if let Some((msg, ok)) = &self.gyro_save_msg {
            ui.spacing();
            ui.text_colored(if *ok { GOOD } else { BAD }, msg);
        }
    }

    fn setting_toggle_row_ret(&self, ui: &Ui, id: &str, title: &str, desc: &str, value: &mut bool) -> bool {
        let before = *value;
        self.setting_toggle_row(ui, id, title, desc, value);
        *value != before
    }

    fn gyro_slider(&self, ui: &Ui, label: &str, id: &str, val: &mut f32, min: f32, max: f32, fmt: &str, width: f32) -> bool {
        let p = ui.cursor_screen_pos();
        let avail = ui.content_region_avail()[0];
        let w = (width + self.px(180.0)).min(avail).max(self.px(260.0));
        let row_h = self.px(40.0);
        let val_str = format_slider_val(fmt, *val);

        let track_y = p[1] + self.px(26.0);
        let track_h = self.px(3.0);
        let thumb_w = self.px(6.0);
        let thumb_h = self.px(14.0);
        let track_x0 = p[0] + thumb_w * 0.5;
        let track_x1 = (p[0] + w - thumb_w * 0.5).max(track_x0 + self.px(40.0));

        ui.set_cursor_screen_pos([p[0], track_y - self.px(10.0)]);
        ui.invisible_button(id, [w, self.px(20.0)]);
        let hovered = ui.is_item_hovered();
        let active = ui.is_item_active();

        let mut changed = false;
        if active {
            let mx = ui.io().mouse_pos[0];
            let frac = ((mx - track_x0) / (track_x1 - track_x0)).clamp(0.0, 1.0);
            let next = min + frac * (max - min);
            if (next - *val).abs() > 1e-5 {
                *val = next;
                changed = true;
            }
        }

        let frac = if (max - min).abs() > f32::EPSILON {
            ((*val - min) / (max - min)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let knob_x = track_x0 + frac * (track_x1 - track_x0);

        ui.set_cursor_screen_pos(p);
        ui.text_colored(if hovered || active { ACCENT } else { FG }, label);
        let vw = ui.calc_text_size(&val_str)[0];
        ui.set_cursor_screen_pos([p[0] + w - vw, p[1]]);
        self.strong(ui, if hovered || active { ACCENT } else { WHITE }, &val_str);

        {
            let dl = ui.get_window_draw_list();
            let ty0 = track_y - track_h * 0.5;
            let ty1 = track_y + track_h * 0.5;
            dl.add_rect([track_x0, ty0], [track_x1, ty1], alpha(WHITE, 0.16))
                .filled(true)
                .build();
            if knob_x > track_x0 {
                dl.add_rect([track_x0, ty0], [knob_x, ty1], ACCENT)
                    .filled(true)
                    .build();
            }
            dl.add_rect(
                [knob_x - thumb_w * 0.5, track_y - thumb_h * 0.5],
                [knob_x + thumb_w * 0.5, track_y + thumb_h * 0.5],
                if active || hovered { ACCENT } else { WHITE },
            )
            .filled(true)
            .build();
        }

        ui.set_cursor_screen_pos([p[0], p[1] + row_h + self.px(4.0)]);
        ui.dummy([0.0, 0.0]);
        changed
    }

    fn news_page(&self, ui: &Ui) {
        let zh = self.zh;
        let news = self.status.info.as_ref().map(|i| i.news.as_slice()).unwrap_or_default();
        if news.is_empty() {
            self.note(
                ui,
                if self.status.info.is_some() {
                    if zh { "暂无服务器公告。" } else { "No news." }
                } else if zh {
                    "连接社区服务器后将在此显示公告。"
                } else {
                    "The server's news shows here once connected."
                },
            );
            return;
        }
        for (i, item) in news.iter().enumerate() {
            if i > 0 {
                ui.spacing();
                ui.separator();
                ui.spacing();
            }
            let untitled = if self.zh { "(无标题)" } else { "(untitled)" };
            self.strong(ui, FG, if item.title.is_empty() { untitled } else { &item.title });
            let mut meta = item.date.clone().unwrap_or_default();
            if let Some(shows) = item.shows.as_deref().filter(|s| !s.is_empty()) {
                if !meta.is_empty() {
                    meta.push_str("  -  ");
                }
                meta.push_str(&capitalised(shows));
            }
            if !meta.is_empty() {
                self.label(ui, &meta);
            }
            if !item.body.is_empty() {
                let _t = ui.push_style_color(StyleColor::Text, SOFT);
                ui.text_wrapped(&item.body);
            }
        }
    }

    fn help_page(&mut self, ui: &Ui) {
        let zh = self.zh;

        // 1. Open-Source Project Credits
        self.section_header(ui, if zh { "开源项目致谢" } else { "Open-Source Credits" });
        let credits: [(&str, &str, &str, &str, &str); 3] = [
            (
                "幽灵行动 FutureSoldierFix 修复项目 (Lyall)",
                "FutureSoldierFix (Lyall)",
                "提供帧率解锁、无边框、超宽屏及 PC 基础修复基座",
                "Frame-rate unlock, borderless window, ultrawide: the PC fixes this patch builds on",
                "https://codeberg.org/Lyall/FutureSoldierFix",
            ),
            (
                "Cross-Com Enhanced 自架设联机服务器项目 (JDevWebb)",
                "Cross-Com Enhanced (JDevWebb)",
                "提供自架设服务端、局域网与社区服联机及客户端基座",
                "The self-hosted server, LAN and community-server play this patch builds on",
                "https://github.com/JDevWebb/cross-com-enhanced",
            ),
            (
                "Gyro4All 陀螺仪体感瞄准项目 (gfgerard)",
                "Gyro4All (gfgerard)",
                "提供世界空间陀螺仪解算与高精度体感瞄准参考架构",
                "World-space gyro solving: the reference for this patch's gyro aim",
                "https://github.com/gfgerard/Gyro4All",
            ),
        ];

        let avail_w = ui.content_region_avail()[0];
        for (idx, (title_zh, title_en, desc_zh, desc_en, url)) in credits.iter().enumerate() {
            let desc = if zh { *desc_zh } else { *desc_en };
            let row_p = ui.cursor_screen_pos();
            let row_h = self.px(64.0);
            {
                let dl = ui.get_window_draw_list();
                dl.add_rect(row_p, [row_p[0] + avail_w, row_p[1] + row_h], CARD_BG)
                    .filled(true)
                    .build();
                dl.add_rect(row_p, [row_p[0] + self.px(3.0), row_p[1] + row_h], ACCENT)
                    .filled(true)
                    .build();
                dl.add_line([row_p[0], row_p[1] + row_h - 1.0], [row_p[0] + avail_w, row_p[1] + row_h - 1.0], LINE)
                    .thickness(1.0)
                    .build();
            }
            ui.set_cursor_screen_pos([row_p[0] + self.px(12.0), row_p[1] + self.px(6.0)]);
            self.strong(ui, FG, if zh { *title_zh } else { *title_en });
            ui.set_cursor_screen_pos([row_p[0] + self.px(12.0), row_p[1] + self.px(25.0)]);
            if let Some(fonts) = &self.fonts {
                let _f = ui.push_font(fonts.small);
                ui.text_colored(MUTED, desc);
            } else {
                ui.text_colored(MUTED, desc);
            }
            ui.set_cursor_screen_pos([row_p[0] + self.px(12.0), row_p[1] + self.px(42.0)]);
            if let Some(fonts) = &self.fonts {
                let _f = ui.push_font(fonts.small);
                ui.text_colored(ACCENT, url);
            } else {
                ui.text_colored(ACCENT, url);
            }

            let btn_w = self.px(82.0);
            let btn_h = self.px(26.0);
            let gap = self.px(6.0);
            let right_edge = row_p[0] + avail_w - self.px(10.0);
            ui.set_cursor_screen_pos([right_edge - btn_w * 2.0 - gap, row_p[1] + (row_h - btn_h) * 0.5]);
            {
                let _ob = ui.push_style_color(StyleColor::Button, ACCENT);
                let _obh = ui.push_style_color(StyleColor::ButtonHovered, ACCENT_HOVER);
                let _ot = ui.push_style_color(StyleColor::Text, CHROME_BG);
                if ui.button_with_size(
                    format!("{}##credit-open-{idx}", if zh { "打开网页" } else { "Open" }),
                    [btn_w, btn_h],
                ) {
                    open_url(url);
                    self.credit_msg = Some(if zh {
                        format!("已尝试在浏览器中打开：{url}")
                    } else {
                        format!("Opened in browser: {url}")
                    });
                }
            }
            ui.set_cursor_screen_pos([right_edge - btn_w, row_p[1] + (row_h - btn_h) * 0.5]);
            if ui.button_with_size(
                format!("{}##credit-copy-{idx}", if zh { "复制链接" } else { "Copy URL" }),
                [btn_w, btn_h],
            ) {
                ui.set_clipboard_text(url);
                self.credit_msg = Some(if zh {
                    format!("已复制链接（也可直接手动输入）：{url}")
                } else {
                    format!("Copied URL: {url}")
                });
            }
            ui.set_cursor_screen_pos([row_p[0], row_p[1] + row_h + self.px(6.0)]);
            ui.dummy([0.0, 0.0]);
        }
        if let Some(msg) = &self.credit_msg {
            ui.text_colored(GOOD, msg);
        }

        ui.spacing();
        ui.separator();
        ui.spacing();

        // 2. Quick Guide & Hotkey
        self.row(
            ui,
            if zh { "面板热键" } else { "Hotkey" },
            &if zh {
                format!("按 {} 打开/关闭面板，Esc 关闭", self.key)
            } else {
                format!("{} opens/closes, Esc closes", self.key)
            },
            FG,
        );
        ui.spacing();
        self.strong(ui, ACCENT, if zh { "Steam 中继 / 局域网联机说明" } else { "Multiplayer Guide" });
        ui.spacing();
        let _t = ui.push_style_color(StyleColor::Text, SOFT);
        ui.text_wrapped(if zh {
            "1. Steam SDR 中继（默认）：在「联机大厅」选好模式后点击「创建新房间（不重启）」，装有补丁的玩家均可刷新加入或一键热切房间，无需重启。\n\
             2. 离线局域网 (LAN)：在「服务器」页签点「切换并创建局域网服务器」开服，其他玩家点「扫描局域网服务器 -> 加入此局域网服务器」即可连入同一服务器（免 Steam / 自动互加好友）。\n\
             3. 游戏内可直接使用底部 [鼠标中键] 我的好友 互相邀请或加入；合作模式支持房主按按键一键跳过动画并同步全部客房。"
        } else {
            "1. Steam SDR (default): Create or hot-switch rooms in the Lobby tab without restarting.\n\
             2. Offline LAN: Host clicks Create LAN Server in Server tab; clients click Scan LAN Servers -> Join LAN Server.\n\
             3. Use [Middle Mouse] Friends in-game to invite/join."
        });
        drop(_t);
        ui.spacing();
        self.strong(ui, FG, if zh { "日志文件位置" } else { "Log Files" });
        self.note(
            ui,
            if zh {
                "crosscom.log · FutureSoldierFix.log · FutureSoldierFix_Steam.log · GRFSFIX_Server\\server.log"
            } else {
                "crosscom.log · FutureSoldierFix.log · FutureSoldierFix_Steam.log · GRFSFIX_Server\\server.log"
            },
        );
    }

    // ---------- Toasts ----------

    fn show_toasts(&mut self, ui: &Ui) {
        let now = Instant::now();
        self.toasts.retain(|t| t.since.is_none_or(|since| now.duration_since(since) < TOAST_FOR));
        let [w, _] = ui.io().display_size;
        let margin = self.px(24.0);
        let gap = self.px(8.0);
        let stripe_w = self.px(4.0);
        let pad_x = self.px(16.0);
        let mut y = margin;
        for (i, shown) in self.toasts.iter_mut().take(MAX_TOASTS).enumerate() {
            let since = *shown.since.get_or_insert(now);
            let age = now.duration_since(since).as_secs_f32();
            let left = TOAST_FOR.as_secs_f32() - age;
            let fade = (age / FADE).min(left / FADE).clamp(0.0, 1.0);
            let _a = ui.push_style_var(StyleVar::Alpha(fade));
            let _bg = ui.push_style_color(StyleColor::WindowBg, CARD_BG);
            let _border = ui.push_style_color(StyleColor::Border, if shown.toast.bad { BAD } else { CONTROL_LINE });
            let height = ui
                .window(format!("##crosscom-toast-{i}"))
                .no_decoration()
                .no_inputs()
                .no_nav()
                .movable(false)
                .focus_on_appearing(false)
                .always_auto_resize(true)
                .position([w - margin, y], Condition::Always)
                .position_pivot([1.0, 0.0])
                .build(|| {
                    let tp = ui.window_pos();
                    let ts = ui.window_size();
                    ui.get_window_draw_list()
                        .add_rect(
                            tp,
                            [tp[0] + stripe_w, tp[1] + ts[1]],
                            if shown.toast.bad { BAD } else { ACCENT },
                        )
                        .filled(true)
                        .build();
                    ui.set_cursor_pos([pad_x, ui.cursor_pos()[1]]);
                    ui.text_colored(if shown.toast.bad { BAD } else { FG }, &shown.toast.text);
                    ts[1]
                })
                .unwrap_or(0.0);
            y += height + gap;
        }
    }
}

fn format_slider_val(fmt: &str, v: f32) -> String {
    if let Some(rest) = fmt.strip_prefix("%.0f") {
        format!("{:.0}{rest}", v)
    } else if let Some(rest) = fmt.strip_prefix("%.1f") {
        format!("{:.1}{rest}", v)
    } else if let Some(rest) = fmt.strip_prefix("%.2f") {
        format!("{:.2}{rest}", v)
    } else {
        format!("{:.2}", v)
    }
}

fn open_url(url: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// Puts `text` on the Windows clipboard (as Unicode text); whether it's there. Called straight
/// rather than through Dear ImGui's clipboard, so the overlay knows the copy worked.
fn copy_text(text: &str) -> bool {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::CloseClipboard;
    use windows_sys::Win32::System::DataExchange::EmptyClipboard;
    use windows_sys::Win32::System::DataExchange::OpenClipboard;
    use windows_sys::Win32::System::DataExchange::SetClipboardData;
    use windows_sys::Win32::System::Memory::GlobalAlloc;
    use windows_sys::Win32::System::Memory::GlobalLock;
    use windows_sys::Win32::System::Memory::GlobalUnlock;
    use windows_sys::Win32::System::Memory::GMEM_MOVEABLE;
    /// `CF_UNICODETEXT`: UTF-16, ending in a 0.
    const UNICODE_TEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: the block is allocated, filled with exactly `wide` while locked, and handed to the
    // clipboard (which owns it from then on) or freed; the clipboard is closed on every path that
    // opened it.
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, wide.len() * std::mem::size_of::<u16>());
        if block.is_null() {
            return false;
        }
        let at = GlobalLock(block).cast::<u16>();
        if at.is_null() {
            GlobalFree(block);
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), at, wide.len());
        GlobalUnlock(block);
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            GlobalFree(block);
            return false;
        }
        let put = EmptyClipboard() != 0 && !SetClipboardData(UNICODE_TEXT, block).is_null();
        CloseClipboard();
        if !put {
            GlobalFree(block);
        }
        put
    }
}

fn capitalised(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn theme(style: &mut imgui::Style) {
    let c = &mut style.colors;
    c[StyleColor::Text as usize] = FG;
    c[StyleColor::TextDisabled as usize] = MUTED;
    c[StyleColor::WindowBg as usize] = BG;
    c[StyleColor::ChildBg as usize] = [0.0; 4];
    c[StyleColor::PopupBg as usize] = rgb(0x0D1117);
    c[StyleColor::Border as usize] = LINE;
    c[StyleColor::BorderShadow as usize] = [0.0; 4];
    c[StyleColor::FrameBg as usize] = CONTROL;
    c[StyleColor::FrameBgHovered as usize] = CONTROL_HOVER;
    c[StyleColor::FrameBgActive as usize] = ACCENT_DIM;
    c[StyleColor::ScrollbarBg as usize] = [0.0; 4];
    c[StyleColor::ScrollbarGrab as usize] = alpha(WHITE, 0.16);
    c[StyleColor::ScrollbarGrabHovered as usize] = ACCENT_SOFT;
    c[StyleColor::ScrollbarGrabActive as usize] = ACCENT;
    c[StyleColor::CheckMark as usize] = ACCENT;
    c[StyleColor::SliderGrab as usize] = WHITE;
    c[StyleColor::SliderGrabActive as usize] = ACCENT;
    c[StyleColor::Button as usize] = alpha(WHITE, 0.06);
    c[StyleColor::ButtonHovered as usize] = alpha(ACCENT, 0.22);
    c[StyleColor::ButtonActive as usize] = alpha(ACCENT, 0.34);
    c[StyleColor::Header as usize] = ACCENT_DIM;
    c[StyleColor::HeaderHovered as usize] = ACCENT_DIM;
    c[StyleColor::HeaderActive as usize] = ACCENT_DIM;
    c[StyleColor::Separator as usize] = LINE;
    c[StyleColor::ResizeGrip as usize] = [0.0; 4];
    c[StyleColor::ResizeGripHovered as usize] = [0.0; 4];
    c[StyleColor::ResizeGripActive as usize] = [0.0; 4];
    c[StyleColor::TextSelectedBg as usize] = ACCENT_DIM;
    c[StyleColor::NavHighlight as usize] = ACCENT;
}

fn theme_sizes(style: &mut imgui::Style, s: f32) {
    style.window_rounding = 0.0;
    style.child_rounding = 0.0;
    style.frame_rounding = 0.0;
    style.popup_rounding = 0.0;
    style.grab_rounding = 0.0;
    style.scrollbar_rounding = 0.0;
    style.window_border_size = 1.0;
    style.child_border_size = 0.0;
    style.frame_border_size = 0.0;
    style.window_padding = [20.0 * s, 16.0 * s];
    style.frame_padding = [12.0 * s, 7.0 * s];
    style.item_spacing = [10.0 * s, 8.0 * s];
    style.item_inner_spacing = [8.0 * s, 6.0 * s];
    style.scrollbar_size = 6.0 * s;
}

fn add_fonts(ctx: &mut imgui::Context, scale: f32) -> Fonts {
    let mut heavy_path_loaded = None;
    let heavy_bytes: Option<Vec<u8>> = game_dir_path()
        .map(|d| d.join("GRFSFIX_Assets").join("fonts").join("SourceHanSansCN-Heavy.ttf"))
        .filter(|p| p.exists())
        .and_then(|p| {
            let data = std::fs::read(&p).ok()?;
            heavy_path_loaded = Some(p);
            Some(data)
        });

    if let Some(ref heavy) = heavy_bytes {
        if let Some(p) = &heavy_path_loaded {
            info!("Overlay: loaded Heavy font {}", p.display());
        }
        let mut add_heavy = |px: f32, ranges: &'static [u32]| {
            let sz = (px * scale).round();
            ctx.fonts().add_font(&[imgui::FontSource::TtfData {
                data: heavy.as_slice(),
                size_pixels: sz,
                config: Some(imgui::FontConfig {
                    oversample_h: 1,
                    oversample_v: 1,
                    glyph_ranges: imgui::FontGlyphRanges::from_slice(ranges),
                    ..imgui::FontConfig::default()
                }),
            }])
        };
        // CJK_GLYPH_RANGES and HEADING_GLYPH_RANGES already start with 0x0020..=0x00FF,
        // so one FontSource per size avoids copying the 7.4 MB TTF 8 times into 32-bit heap.
        // Heavy has a single weight, so `strong` reuses `body`.
        let body = add_heavy(BODY_PX, super::cjk_ranges::CJK_GLYPH_RANGES);
        let strong = body;
        let small = add_heavy(SMALL_PX, super::cjk_ranges::CJK_GLYPH_RANGES);
        let heading = add_heavy(HEADING_PX, super::cjk_ranges::HEADING_GLYPH_RANGES);
        return Fonts { strong, small, heading };
    }

    let cjk_bytes: Option<Vec<u8>> = [
        r"C:\Windows\Fonts\msyhbd.ttc",
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
    ]
    .iter()
    .find_map(|p| std::fs::read(p).ok());

    let mut add = |data: &'static [u8], px: f32, ranges: &'static [u32]| {
        let sz = (px * scale).round();
        let base = imgui::FontSource::TtfData {
            data,
            size_pixels: sz,
            config: None,
        };
        if let Some(ref cjk) = cjk_bytes {
            ctx.fonts().add_font(&[
                base,
                imgui::FontSource::TtfData {
                    data: cjk.as_slice(),
                    size_pixels: sz,
                    config: Some(imgui::FontConfig {
                        oversample_h: 1,
                        oversample_v: 1,
                        glyph_ranges: imgui::FontGlyphRanges::from_slice(ranges),
                        ..imgui::FontConfig::default()
                    }),
                },
            ])
        } else {
            ctx.fonts().add_font(&[base])
        }
    };
    add(
        include_bytes!("../../../../assets/fonts/IBMPlexSans-Regular.ttf"),
        BODY_PX,
        super::cjk_ranges::CJK_GLYPH_RANGES,
    );
    let strong = add(
        include_bytes!("../../../../assets/fonts/IBMPlexSans-SemiBold.ttf"),
        BODY_PX,
        super::cjk_ranges::CJK_GLYPH_RANGES,
    );
    let small = add(
        include_bytes!("../../../../assets/fonts/IBMPlexSans-SemiBold.ttf"),
        SMALL_PX,
        super::cjk_ranges::CJK_GLYPH_RANGES,
    );
    let heading = add(
        include_bytes!("../../../../assets/fonts/IBMPlexSansCondensed-Bold.ttf"),
        HEADING_PX,
        super::cjk_ranges::HEADING_GLYPH_RANGES,
    );
    Fonts { strong, small, heading }
}

fn scale_for(height: f32) -> f32 {
    if height > 0.0 {
        (height / DESIGN_HEIGHT).clamp(0.6, 2.5)
    } else {
        1.0
    }
}

impl ImguiRenderLoop for Overlay {
    fn initialize(&mut self, ctx: &mut imgui::Context, render_context: &mut dyn hudhook::RenderContext) {
        theme(ctx.style_mut());
        self.font_scale = scale_for(ctx.io().display_size[1]);
        self.s = self.font_scale;
        self.fonts = Some(add_fonts(ctx, self.font_scale));
        // This runs again when the renderer is rebuilt: ids from the last texture heap mean
        // nothing in the new one.
        self.banners = BannerTextures::default();
        if let Some(dir) = game_dir_path() {
            let banner_dir = dir.join("GRFSFIX_Assets").join("banners");
            let mut loaded = 0usize;
            for idx in 0..5 {
                let p = banner_dir.join(format!("sidebar_{idx}.bmp"));
                if let Some((rgba, bw, bh)) = load_bmp_rgba(&p) {
                    match render_context.load_texture(&rgba, bw, bh) {
                        Ok(id) => {
                            self.banners.sidebars[idx] = Some(id);
                            loaded += 1;
                        }
                        Err(e) => log::warn!("Overlay: failed to upload {}: {e}", p.display()),
                    }
                }
            }
            info!("Overlay: loaded {loaded}/5 left-sidebar banners from {}", banner_dir.display());
        }
        ctx.set_ini_filename(None::<std::path::PathBuf>);
        ctx.io_mut().config_flags |= imgui::ConfigFlags::NAV_ENABLE_KEYBOARD;
    }

    fn before_render(&mut self, ctx: &mut imgui::Context, _render_context: &mut dyn hudhook::RenderContext) {
        if self.broken {
            // The frame is still drawn (empty): don't leave imgui's cursor on it.
            ctx.io_mut().mouse_draw_cursor = false;
            return;
        }
        let focus_lost = FOCUS_LOST.swap(false, Ordering::SeqCst);
        if self.open && (focus_lost || !input::game_in_front()) {
            self.set_open(false, 0);
        }
        let height = ctx.io().display_size[1];
        if height > 0.0 {
            self.s = scale_for(height);
        }
        theme_sizes(ctx.style_mut(), self.s);
        let io = ctx.io_mut();
        io.font_global_scale = self.s / self.font_scale;
        io.mouse_draw_cursor = self.open;
        if self.open {
            self.direct_input_mouse(io);
        } else {
            let _ = input::take_mouse();
        }
    }

    fn render(&mut self, ui: &mut Ui) {
        if self.broken {
            return;
        }
        if std::mem::take(&mut self.first_frame) {
            let [w, h] = ui.io().display_size;
            info!("Overlay drawing at {w}x{h}");
        }
        if let Err(payload) = std::panic::catch_unwind(AssertUnwindSafe(|| self.frame(ui))) {
            let msg = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("unknown panic");
            error!("Overlay: drawing failed ({msg}); it's off until the game restarts");
            self.broken = true;
            self.open = false;
            input::set_open(false);
            // Nothing updates the Triton mask any more: let the game have its keyboard and mouse.
            input::set_triton_suppress(0);
        }
    }

    fn message_filter(&self, _io: &imgui::Io) -> MessageFilter {
        if input::held_back() {
            MessageFilter::InputAll
        } else {
            let sup = input::triton_suppress();
            let mut filter = MessageFilter::empty();
            if (sup & 0x01) != 0 {
                filter |= MessageFilter::InputKeyboard;
            }
            if (sup & 0x02) != 0 {
                filter |= MessageFilter::InputMouse;
            }
            filter
        }
    }

    fn on_wnd_proc(&self, hwnd: HWND, umsg: u32, wparam: WPARAM, _lparam: LPARAM) {
        input::seen_window(hwnd);
        if umsg == WM_ACTIVATEAPP && wparam.0 == 0 {
            FOCUS_LOST.store(true, Ordering::SeqCst);
        }
        if umsg == WM_MOUSEMOVE && self.open {
            WINDOW_MOUSE.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_come_from_hex() {
        assert_eq!(rgb(0xff0000), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(capitalised("multiplayer"), "Multiplayer");
        assert_eq!(capitalised(""), "");
        assert_eq!(format_slider_val("%.1f ms", 6.25), "6.2 ms");
    }

    #[test]
    fn bmp_loader_decodes_bgra_to_rgba() {
        let mut bmp = Vec::new();
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&58u32.to_le_bytes()); // file size
        bmp.extend_from_slice(&0u32.to_le_bytes());  // reserved
        bmp.extend_from_slice(&54u32.to_le_bytes()); // pixel offset
        bmp.extend_from_slice(&40u32.to_le_bytes()); // DIB size
        bmp.extend_from_slice(&1i32.to_le_bytes());  // width = 1
        bmp.extend_from_slice(&(-1i32).to_le_bytes()); // top-down height = 1
        bmp.extend_from_slice(&1u16.to_le_bytes());  // planes
        bmp.extend_from_slice(&32u16.to_le_bytes()); // bpp = 32
        bmp.extend_from_slice(&[0u8; 24]);           // compression=0 + metrics
        bmp.extend_from_slice(&[0x11, 0x22, 0x33, 0xFF]); // B, G, R, A

        let (rgba, w, h) = decode_bmp_rgba(&bmp).expect("valid 32bpp BMP");
        assert_eq!((w, h), (1, 1));
        assert_eq!(rgba, vec![0x33, 0x22, 0x11, 0xFF]);
    }

    #[test]
    fn renders_all_tabs_without_panicking() {
        let mut ctx = imgui::Context::create();
        ctx.io_mut().display_size = [1920.0, 1080.0];
        ctx.io_mut().delta_time = 1.0 / 60.0;
        ctx.io_mut().mouse_draw_cursor = true;
        ctx.io_mut().mouse_pos = [960.0, 540.0];
        let fonts = add_fonts(&mut ctx, 1.0);
        let fonts_atlas = ctx.fonts();
        let _ = fonts_atlas.build_rgba32_texture();
        unsafe {
            let raw = imgui::internal::RawCast::raw_mut(fonts_atlas);
            let mut freed = 0usize;
            if !raw.ConfigData.Data.is_null() && raw.ConfigData.Size > 0 {
                let configs = std::slice::from_raw_parts_mut(
                    raw.ConfigData.Data,
                    raw.ConfigData.Size as usize,
                );
                for cfg in configs {
                    if !cfg.FontData.is_null() && cfg.FontDataOwnedByAtlas {
                        imgui::sys::igMemFree(cfg.FontData);
                        cfg.FontData = std::ptr::null_mut();
                        cfg.FontDataSize = 0;
                        freed += 1;
                    }
                }
            }
            assert!(freed > 0, "expected owned TTF buffers to be freed");
            assert_ne!(raw.PackIdMouseCursors, -1, "PackIdMouseCursors must remain valid");
        }
        fonts_atlas.clear_tex_data();

        let tabs = [
            Tab::Lobby,
            Tab::Server,
            Tab::Account,
            Tab::Fix,
            Tab::Gyro,
            Tab::News,
            Tab::Help,
        ];
        for zh in [true, false] {
            for tab in tabs {
                let mut overlay = Overlay::new("F5", 0x74, zh);
                overlay.fonts = Some(Fonts {
                    strong: fonts.strong,
                    small: fonts.small,
                    heading: fonts.heading,
                });
                overlay.open = true;
                overlay.tab = tab;
                let ui = ctx.new_frame();
                overlay.panel(ui);
                let _ = ctx.render();
            }
        }
    }

    #[test]
    fn heading_ranges_cover_all_page_titles() {
        let ranges = crate::overlay::cjk_ranges::HEADING_GLYPH_RANGES;
        assert_eq!(*ranges.last().unwrap(), 0, "must end with 0");
        let pairs: Vec<(u32, u32)> = ranges[..ranges.len() - 1]
            .chunks_exact(2)
            .map(|c| (c[0], c[1]))
            .collect();
        for (i, &(lo, hi)) in pairs.iter().enumerate() {
            assert!(lo <= hi, "invalid pair ({lo:#X}, {hi:#X})");
            if i > 0 {
                assert!(pairs[i - 1].1 < lo, "ranges not sorted/disjoint at {i}");
            }
        }
        let in_ranges = |ch: char| {
            let cp = ch as u32;
            pairs.iter().any(|&(lo, hi)| (lo..=hi).contains(&cp))
        };
        for title in [
            "控制台",
            "联机大厅与房间浏览",
            "服务器与模式切换",
            "账号与玩家昵称",
            "补丁与解锁设置",
            "原生陀螺仪瞄准 · Gyro4All",
            "服务器公告",
            "帮助与关于",
        ] {
            for ch in title.chars() {
                assert!(in_ranges(ch), "heading glyph {ch:?} (U+{:04X}) missing from HEADING_GLYPH_RANGES", ch as u32);
            }
        }
    }

    #[test]
    fn cjk_ranges_include_basic_latin() {
        let r = crate::overlay::cjk_ranges::CJK_GLYPH_RANGES;
        assert!(r.len() >= 3 && r[0] == 0x0020 && r[1] == 0x00FF);
    }
}
