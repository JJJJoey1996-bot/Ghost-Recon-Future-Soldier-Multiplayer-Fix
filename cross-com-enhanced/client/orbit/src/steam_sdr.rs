//! Incremental Valve Steam SDR Relay + Embedded Local Cross-Com Server helper.
//!
//! Designed to plug cleanly into Cross-Com Enhanced without duplicating detours:
//! - When `auto_local_server = true` and `server` points to loopback, spawns
//!   `GRFSFIX_Server\crosscom-server.exe` in a Kill-On-Close Job Object and auto-provisions
//!   the configured account.
//! - When `steam_relay = true`, spawns `grfsfix_steam_bridge.exe` (AppID 480, Spacewar SDR)
//!   in a Kill-On-Close Job Object, exposes a Smart OnlineConfig HTTP Router, hooks
//!   `ws2_32!connect` / `ws2_32!bind` / `iphlpapi!GetAdaptersAddresses` / `GetAdaptersInfo`,
//!   and serves `try_tx` / `rewrite_rx_from` / `local_vip` / `redirect_online_config` to
//!   Cross-Com's existing `net`, `host_address`, and `peers` modules.

#![allow(non_snake_case)]

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{c_char, c_void};
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use crosscom_client_common::Config;
use log::{info, warn};
use retour::static_detour;

const AF_INET: i16 = 2;
const AF_INET_U32: u32 = 2;
const SOCKET_ERROR: i32 = -1;
const WSAECONNREFUSED: i32 = 10061;
const ERROR_SUCCESS: u32 = 0;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
const PROCESS_SET_QUOTA_AND_TERMINATE: u32 = 0x0101;
const DEFAULT_LOCAL_HTTP_PORT: u16 = 21080;
const SOL_SOCKET: i32 = 0xFFFF;
const SO_SNDBUF: i32 = 0x1001;
const SO_RCVBUF: i32 = 0x1002;
const UDP_SOCK_BUF_BYTES: i32 = 1024 * 1024;
const SIO_UDP_CONNRESET: u32 = 0x9800_000C;
const SIO_UDP_NETRESET: u32 = 0x9800_000F;
const HANDLE_FLAG_INHERIT: u32 = 0x1;
/// Quazal's ports on a cross-com server: Auth, Secure, then the relay's.
const QUAZAL_PORTS: std::ops::RangeInclusive<u16> = 21030..=21039;
/// The top bit of a data frame's number: the packet goes to or comes from 127.0.0.1 on the lobby
/// host's machine. A joiner sets it on what its game sends to 127.0.0.1, which the host's bridge
/// sends on from its proxy for this PC there (`ForwardToLocalServerProxy`); the host's bridge sets
/// it on what that proxy takes from anything on its machine (its server, its game, another
/// player's proxy). See `route_tx`.
const VIA_HOST_LOOPBACK: u16 = 0x8000;
/// The cutscene-skip sync's port (FutureSoldierFix.asi): its broadcasts ride SDR too.
const CUTSCENE_SYNC_PORT: u16 = 21091;
/// The most sockets handing the game packets from the bridge (one per sender it is to see).
const MAX_INJECTORS: usize = 64;
/// The bridge's first start waits this long: the game starts itself again through its launcher a
/// moment after it starts, and the first process ends within about 1.5 s. Its bridge would sign in
/// to Steam (and make or join a lobby) only to be ended with it.
const BRIDGE_FIRST_DELAY: Duration = Duration::from_secs(3);
/// A bridge that hasn't said HELLO this long after starting (Steam's sign-in included), or this
/// long since its last (it says one every 2 s), is taken for hung and started again.
const BRIDGE_FIRST_HELLO: Duration = Duration::from_secs(30);
const BRIDGE_SILENCE: Duration = Duration::from_secs(10);
/// The wait before starting a bridge that ended again, doubled after each start that never said
/// HELLO (Steam not running: it exits at once), up to the longest.
const BRIDGE_RESTART_MIN: Duration = Duration::from_secs(2);
const BRIDGE_RESTART_MAX: Duration = Duration::from_secs(10);

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SockAddrIn {
    pub sin_family: i16,
    pub sin_port: u16,
    pub sin_addr: [u8; 4],
    pub sin_zero: [u8; 8],
}

#[repr(C)]
#[derive(Default)]
struct JobObjectBasicLimitInformation {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
#[derive(Default)]
struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
}

#[repr(C)]
#[derive(Default)]
struct JobObjectExtendedLimitInformation {
    basic_limit_information: JobObjectBasicLimitInformation,
    io_info: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> *mut c_void;
    fn CloseHandle(hObject: *mut c_void) -> i32;
    fn CreateJobObjectW(lpJobAttributes: *mut c_void, lpName: *const u16) -> *mut c_void;
    fn SetInformationJobObject(
        hJob: *mut c_void,
        jobObjectInformationClass: i32,
        lpJobObjectInformation: *const c_void,
        cbJobObjectInformationLength: u32,
    ) -> i32;
    fn AssignProcessToJobObject(hJob: *mut c_void, hProcess: *mut c_void) -> i32;
    fn GetModuleHandleA(lpModuleName: *const c_char) -> *mut c_void;
    fn LoadLibraryA(lpLibFileName: *const c_char) -> *mut c_void;
    fn GetProcAddress(hModule: *mut c_void, lpProcName: *const c_char) -> *const c_void;
    fn GetLastError() -> u32;
    fn SetLastError(dwErrCode: u32);
    fn CreateMutexW(lpMutexAttributes: *const c_void, bInitialOwner: i32, lpName: *const u16) -> *mut c_void;
    fn WaitForSingleObject(hHandle: *mut c_void, dwMilliseconds: u32) -> u32;
    fn SetHandleInformation(hObject: *mut c_void, dwMask: u32, dwFlags: u32) -> i32;
}

#[link(name = "ws2_32")]
unsafe extern "system" {
    fn WSASetLastError(iError: i32);
    fn getsockname(s: usize, name: *mut SockAddrIn, namelen: *mut i32) -> i32;
    fn setsockopt(s: usize, level: i32, optname: i32, optval: *const c_char, optlen: i32) -> i32;
    fn WSAIoctl(
        s: usize,
        dwIoControlCode: u32,
        lpvInBuffer: *const c_void,
        cbInBuffer: u32,
        lpvOutBuffer: *mut c_void,
        cbOutBuffer: u32,
        lpcbBytesReturned: *mut u32,
        lpOverlapped: *mut c_void,
        lpCompletionRoutine: *const c_void,
    ) -> i32;
}

type ConnectFn = unsafe extern "system" fn(usize, *const SockAddrIn, i32) -> i32;
type BindFn = unsafe extern "system" fn(usize, *const SockAddrIn, i32) -> i32;
type WsaIoctlFn = unsafe extern "system" fn(
    usize,
    u32,
    *const c_void,
    u32,
    *mut u8,
    u32,
    *mut u32,
    *mut c_void,
    *const c_void,
) -> i32;
type GetAdaptersAddressesFn =
    unsafe extern "system" fn(u32, u32, *mut c_void, *mut u8, *mut u32) -> u32;
type GetAdaptersInfoFn = unsafe extern "system" fn(*mut u8, *mut u32) -> u32;

static_detour! {
    static HookConnect: unsafe extern "system" fn(usize, *const SockAddrIn, i32) -> i32;
    static HookBind: unsafe extern "system" fn(usize, *const SockAddrIn, i32) -> i32;
    static HookWsaIoctl: unsafe extern "system" fn(usize, u32, *const c_void, u32, *mut u8, u32, *mut u32, *mut c_void, *const c_void) -> i32;
    static HookGetAdaptersAddresses: unsafe extern "system" fn(u32, u32, *mut c_void, *mut u8, *mut u32) -> u32;
    static HookGetAdaptersInfo: unsafe extern "system" fn(*mut u8, *mut u32) -> u32;
}

static STEAM_ENABLED: AtomicBool = AtomicBool::new(false);
static AUTO_LOCAL_SERVER: AtomicBool = AtomicBool::new(false);
static HAS_SERVER_CFG: AtomicBool = AtomicBool::new(false);
static LOCAL_SERVER_RUNNING: AtomicBool = AtomicBool::new(false);
static ROUTER_HTTP_PORT: AtomicU16 = AtomicU16::new(0);
static LOCAL_SERVER_HTTP_PORT: AtomicU16 = AtomicU16::new(DEFAULT_LOCAL_HTTP_PORT);
/// The game's packets' sequence numbers, in 0..0x8000 (the bridge numbers its own from 0x8000, so
/// a peer's duplicate filter never takes one for the other's). Starts at random each run.
static TX_SEQ: AtomicU16 = AtomicU16::new(1);
/// This PC's SDR virtual IP (10.78.x.y) as a big-endian u32, 0 until the bridge's HELLO.
static LOCAL_VIP: AtomicU32 = AtomicU32::new(0);
/// When SDR started (`start`).
static STARTED: OnceLock<Instant> = OnceLock::new();
/// How long after SDR started the address echo's answer waits for this PC's virtual IP (see
/// [`echo_answer`]); the bridge's HELLO normally comes within a second.
const ECHO_WAITS_FOR_VIP: Duration = Duration::from_secs(10);
/// Address echo answers rewritten so far (the first few are logged).
static ECHOES: AtomicU32 = AtomicU32::new(0);
/// OnlineConfig request numbers. Starts at random each run, and only answers to a number someone
/// is waiting for are kept.
static HTTP_REQ_SEQ: AtomicU32 = AtomicU32::new(1);
/// This module's socket for the bridge: any thread sends from it, the IPC thread reads it.
static IPC_SOCK: OnceLock<UdpSocket> = OnceLock::new();
/// The address each injecting socket's packets are to look like they came from, by its port.
static INJECT_FROM: OnceLock<RwLock<HashMap<u16, ([u8; 4], u16)>>> = OnceLock::new();
/// One kill-on-close job for this process's helpers (crosscom-server, the bridge), 0 if it
/// couldn't be made.
static JOB: OnceLock<usize> = OnceLock::new();

thread_local! {
    /// Set on threads (and around calls) whose sends and receives are this module's own: the
    /// bridge's IPC, the sockets handing the game its packets. The send and receive hooks leave
    /// those alone.
    static OURS: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Debug)]
pub(crate) struct LobbyListing {
    pub lobby_id: u64,
    pub owner_sid: u64,
    pub members: u8,
    pub max_members: u8,
    pub mode: String,
    pub host_name: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SteamStatus {
    pub enabled: bool,
    pub local_server_running: bool,
    pub bridge_ready: bool,
    pub relay_ready: bool,
    pub local_steam_id: u64,
    pub persona: String,
    pub local_vip: Option<[u8; 4]>,
    pub lobby_id: u64,
    pub lobby_owner: u64,
    pub peer_count: u8,
    pub mode: String,
    pub room_mode: String,
    pub total_online_players: u16,
    pub lobbies: Vec<LobbyListing>,
    pub last_refresh: Option<Instant>,
    pub host_ping_ms: i32,
    pub host_is_ice: bool,
    pub switch_notice: Option<String>,
    /// Seconds the bridge has been up without Steam's relay network (0 once it's up).
    pub relay_wait_secs: u64,
    /// A proxy's or VPN's TUN adapter among this PC's addresses.
    pub tun_adapter: Option<Ipv4Addr>,
}

struct SdrState {
    bridge_addr: Option<SocketAddr>,
    bridge_ready: bool,
    relay_ready: bool,
    local_steam_id: u64,
    persona: String,
    local_vip: [u8; 4],
    has_local_vip: bool,
    vip_to_steam: HashMap<[u8; 4], u64>,
    host_steam_id: u64,
    host_vip: Option<[u8; 4]>,
    last_prewarmed_host: u64,
    /// The pre-warm request in flight: (host, request ID).
    prewarm_req: Option<(u64, u32)>,
    /// The host that has answered a request for this PC's account (so has it provisioned).
    provisioned_on: u64,
    lobby_id: u64,
    peer_count: u8,
    mode: String,
    room_mode: String,
    total_online_players: u16,
    lobbies: Vec<LobbyListing>,
    last_refresh: Option<Instant>,
    host_ping_ms: i32,
    host_is_ice: bool,
    switch_notice: Option<(String, Instant)>,
    dedup_rings: HashMap<u64, VecDeque<u16>>,
    /// (game port, server port) pairs this PC's game sent to at 127.0.0.1 (the host's server), as a
    /// joiner: the server's answers there come from 127.0.0.1 too, the others from the host's 10.78.x.y.
    remote_srv_ports: HashSet<(u16, u16)>,
    ctrl_http_replies: HashMap<u32, String>,
    /// OnlineConfig requests someone waits for: only their answers are kept.
    http_waiting: HashSet<u32>,
    /// This PC's ports that sent over SDR: packets from the bridge may go to these.
    game_ports: HashSet<u16>,
    /// When the bridge first said HELLO in this run (see `relay_watch`).
    bridge_ready_at: Option<Instant>,
    /// Said once: Steam's relay network isn't up long after the bridge is.
    relay_warned: bool,
    /// A proxy's or VPN's TUN adapter (198.18.0.0/15) among this PC's addresses (see `note_tun_adapter`).
    tun_adapter: Option<Ipv4Addr>,
    /// The game's sign-in connections and whose server each was opened on (see [`pin_sign_in`]).
    sign_in_targets: Vec<SignInTarget>,
    /// The room host whose Steam link the bridge last reported up (HOST_DIAG), else 0.
    linked_host: u64,
}

fn state() -> &'static Mutex<SdrState> {
    static S: OnceLock<Mutex<SdrState>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(SdrState {
            bridge_addr: None,
            bridge_ready: false,
            relay_ready: false,
            local_steam_id: 0,
            persona: String::new(),
            local_vip: [10, 78, 0, 1],
            has_local_vip: false,
            vip_to_steam: HashMap::new(),
            host_steam_id: 0,
            host_vip: None,
            last_prewarmed_host: 0,
            prewarm_req: None,
            provisioned_on: 0,
            lobby_id: 0,
            peer_count: 0,
            mode: String::from("auto"),
            room_mode: String::from("coop"),
            total_online_players: 0,
            lobbies: Vec::new(),
            last_refresh: None,
            host_ping_ms: -1,
            host_is_ice: false,
            switch_notice: None,
            dedup_rings: HashMap::new(),
            remote_srv_ports: HashSet::new(),
            ctrl_http_replies: HashMap::new(),
            http_waiting: HashSet::new(),
            game_ports: HashSet::new(),
            bridge_ready_at: None,
            relay_warned: false,
            tun_adapter: None,
            sign_in_targets: Vec::new(),
            linked_host: 0,
        })
    })
}

/// Whether this thread is in this module's own socket work (see `OURS`).
pub(crate) fn ours_now() -> bool {
    OURS.with(Cell::get)
}

/// Runs `f` as this module's own socket work (see `OURS`).
fn ours<T>(f: impl FnOnce() -> T) -> T {
    let was = OURS.with(|o| o.replace(true));
    let r = f();
    OURS.with(|o| o.set(was));
    r
}

/// Sends `pkt` to the bridge at `bridge` from this module's IPC socket.
fn ipc_send(pkt: &[u8], bridge: SocketAddr) {
    if let Some(ipc) = IPC_SOCK.get() {
        ours(|| {
            let _ = ipc.send_to(pkt, bridge);
        });
    }
}

/// Sends a GFS1 0x03 frame (see `route_tx`) to the bridge.
pub(crate) fn to_bridge(frame: &[u8], bridge: SocketAddrV4) {
    ipc_send(frame, SocketAddr::V4(bridge));
}

fn inject_from() -> &'static RwLock<HashMap<u16, ([u8; 4], u16)>> {
    INJECT_FROM.get_or_init(|| RwLock::new(HashMap::new()))
}

/// The game's peer-to-peer ports: 2346 (`GAME_PEER_PORT`), or a little above when that one was
/// taken (a Windows run played on 2347).
pub(crate) fn is_game_peer_port(port: u16) -> bool {
    let base = crosscom_client_net::keep::GAME_PEER_PORT;
    (base..base.saturating_add(16)).contains(&port)
}

/// A number that differs from run to run (the standard library's random hash keys).
fn random_u32() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    h.finish() as u32
}

static CREDENTIALS: OnceLock<(String, String, PathBuf, Option<String>)> = OnceLock::new();

pub(crate) fn is_enabled() -> bool {
    STEAM_ENABLED.load(Ordering::Acquire)
}

pub(crate) fn is_local_server_running() -> bool {
    LOCAL_SERVER_RUNNING.load(Ordering::Acquire)
}

pub(crate) fn local_server_http_port() -> u16 {
    LOCAL_SERVER_HTTP_PORT.load(Ordering::Acquire)
}

pub(crate) fn status() -> SteamStatus {
    let enabled = is_enabled();
    let local_server_running = LOCAL_SERVER_RUNNING.load(Ordering::Acquire);
    let Ok(s) = state().try_lock() else {
        return SteamStatus {
            enabled,
            local_server_running,
            host_ping_ms: -1,
            ..Default::default()
        };
    };
    let notice = s
        .switch_notice
        .as_ref()
        .filter(|(_, at)| at.elapsed() < Duration::from_secs(25))
        .map(|(msg, _)| msg.clone());
    SteamStatus {
        enabled,
        local_server_running,
        bridge_ready: s.bridge_ready,
        relay_ready: s.relay_ready,
        local_steam_id: s.local_steam_id,
        persona: s.persona.clone(),
        local_vip: s.has_local_vip.then_some(s.local_vip),
        lobby_id: s.lobby_id,
        lobby_owner: s.host_steam_id,
        peer_count: s.peer_count,
        mode: s.mode.clone(),
        room_mode: s.room_mode.clone(),
        total_online_players: s.total_online_players,
        lobbies: s.lobbies.clone(),
        last_refresh: s.last_refresh,
        host_ping_ms: s.host_ping_ms,
        host_is_ice: s.host_is_ice,
        switch_notice: notice,
        relay_wait_secs: if s.bridge_ready && !s.relay_ready { s.bridge_ready_at.map_or(0, |at| at.elapsed().as_secs()) } else { 0 },
        tun_adapter: s.tun_adapter,
    }
}

/// `host_address` found a proxy's or VPN's TUN adapter (198.18.0.0/15) among this PC's addresses.
pub(crate) fn note_tun_adapter(ip: Ipv4Addr) {
    if let Ok(mut s) = state().lock() {
        s.tun_adapter = Some(ip);
    }
}

/// Steam's relay network still not up 25 s after the bridge: said once, in the log and the overlay.
/// Every Steam link needs it, so no join can work meanwhile (a Windows Sandbox behind a PC whose proxy
/// ran a TUN adapter never got it, and no link came up for 10 minutes; Dec 2026).
fn relay_watch() {
    let Ok(mut s) = state().lock() else { return };
    if s.relay_warned || s.relay_ready || !s.bridge_ready || s.bridge_ready_at.is_none_or(|at| at.elapsed() < Duration::from_secs(25)) {
        return;
    }
    s.relay_warned = true;
    let tun = s.tun_adapter;
    s.switch_notice = Some((
        match (tun, crate::zh()) {
            (Some(ip), true) => format!("Steam 中继网络 25 秒仍未连上，Steam 联机连不上任何人。本机有代理的 TUN 虚拟网卡 {ip}：请关闭代理的 TUN 模式，然后重启 Steam 和游戏。"),
            (Some(ip), false) => format!(
                "Steam's relay network still isn't up after 25 s, so Steam online play can't reach anyone. This PC has a proxy's TUN adapter ({ip}): turn off the proxy's TUN mode, then restart Steam and the game."
            ),
            (None, true) => String::from("Steam 中继网络 25 秒仍未连上，Steam 联机连不上任何人。请关闭代理或加速器的 TUN 模式（虚拟机、沙盒要关宿主机上的），然后重启 Steam 和游戏。"),
            (None, false) => String::from(
                "Steam's relay network still isn't up after 25 s, so Steam online play can't reach anyone. Turn off the TUN mode of any proxy or game booster (for a virtual machine or sandbox, the one on the host PC), then restart Steam and the game.",
            ),
        },
        Instant::now(),
    ));
    drop(s);
    warn!(
        "Steam's relay network isn't up 25 s after the bridge started: Steam can't link this PC to other players, so joins time out. Turn off any proxy/VPN/accelerator TUN mode (for a VM or Windows Sandbox, the one on the PC it goes out through), then restart Steam and the game"
    );
}

fn send_ipc_to_bridge(pkt: &[u8]) {
    let bridge = state().lock().ok().and_then(|s| s.bridge_addr);
    if let Some(bridge) = bridge {
        ipc_send(pkt, bridge);
    }
}

/// The account the game signs in with: the one in crosscom.toml when the game started (a name saved
/// since takes effect at the next start). The host provisions and befriends this one; a name read
/// afresh could differ from the one the game signs in with.
fn current_username() -> String {
    CREDENTIALS
        .get()
        .map(|(u, ..)| u.trim().to_owned())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| String::from("Player"))
}

/// GFS1 0x07: asks the lobby's host (through the bridge) for `path` of its OnlineConfig, for this
/// PC's account (which the host provisions on its server).
fn config_request(host_sid: u64, req_id: u32, path: &str) -> Vec<u8> {
    let user = current_username();
    let pass = CREDENTIALS.get().map_or("offline", |(_, p, _, _)| p.as_str());
    let (ub, pb, pathb) = (user.as_bytes(), pass.as_bytes(), path.as_bytes());
    let (ub, pb, pathb) = (&ub[..ub.len().min(255)], &pb[..pb.len().min(255)], &pathb[..pathb.len().min(65535)]);
    let mut pkt = Vec::with_capacity(20 + ub.len() + pb.len() + pathb.len());
    pkt.extend_from_slice(b"GFS1");
    pkt.push(0x07);
    pkt.extend_from_slice(&host_sid.to_le_bytes());
    pkt.extend_from_slice(&req_id.to_le_bytes());
    pkt.push(ub.len() as u8);
    pkt.extend_from_slice(ub);
    pkt.push(pb.len() as u8);
    pkt.extend_from_slice(pb);
    pkt.extend_from_slice(&(pathb.len() as u16).to_le_bytes());
    pkt.extend_from_slice(pathb);
    pkt
}

fn clear_session_routing(s: &mut SdrState) {
    s.remote_srv_ports.clear();
    s.dedup_rings.clear();
    s.ctrl_http_replies.clear();
    s.host_ping_ms = -1;
    s.host_is_ice = false;
    s.linked_host = 0;
    s.last_prewarmed_host = 0;
    s.prewarm_req = None;
    s.provisioned_on = 0;
}

fn clear_routing_tables(s: &mut SdrState) {
    clear_session_routing(s);
    s.vip_to_steam.clear();
}

/// Has a new lobby host provision this PC's account on its server before the game asks it for
/// anything. Its answer isn't kept, only that it came ([`SdrState::provisioned_on`]): the game's own
/// OnlineConfig request is then answered here at once.
fn prewarm_remote_host(host_sid: u64) {
    let req_id = HTTP_REQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let Some(bridge) = state().lock().ok().and_then(|mut s| {
        s.prewarm_req = Some((host_sid, req_id));
        s.bridge_addr
    }) else {
        return;
    };
    ipc_send(&config_request(host_sid, req_id, "/OnlineConfigService.svc/GetOnlineConfig"), bridge);
    info!("Pre-warmed remote Steam host 0x{host_sid:016X} for account '{}'", current_username());
}

pub(crate) fn refresh_lobbies() {
    if !is_enabled() {
        return;
    }
    send_ipc_to_bridge(b"GFS1\x09");
}

pub(crate) fn set_room_mode(mode: &str) {
    if !is_enabled() {
        return;
    }
    let m = match mode.trim().to_ascii_lowercase().as_str() {
        "guerrilla" => "guerrilla",
        "pvp" => "pvp",
        _ => "coop",
    };
    if let Ok(mut s) = state().lock() {
        s.room_mode = m.to_owned();
    }
    let mb = m.as_bytes();
    let mut pkt = Vec::with_capacity(6 + mb.len());
    pkt.extend_from_slice(b"GFS1");
    pkt.push(0x0D);
    pkt.push(mb.len().min(32) as u8);
    pkt.extend_from_slice(&mb[..mb.len().min(32)]);
    send_ipc_to_bridge(&pkt);
}

pub(crate) fn host_room(mode: &str) {
    if !is_enabled() {
        return;
    }
    let m = match mode.trim().to_ascii_lowercase().as_str() {
        "guerrilla" => "guerrilla",
        "pvp" => "pvp",
        _ => "coop",
    };
    let user = current_username();
    if let Ok(mut s) = state().lock() {
        clear_routing_tables(&mut s);
        s.room_mode = m.to_owned();
        s.mode = String::from("host");
        s.host_steam_id = s.local_steam_id;
        s.lobby_id = 0;
        s.peer_count = 0;
        s.switch_notice = Some((
            if crate::zh() {
                format!("已创建并切换至新房间（模式：{m}）——若已登录旧服，返回主菜单重进模式即可生效，无需重启游戏")
            } else {
                format!(
                    "Created a new room and switched to it (mode: {m}). If the game is signed in to the old server, go back to the main menu and enter online play again; no restart needed."
                )
            },
            Instant::now(),
        ));
    }
    let mb = m.as_bytes();
    let ub = user.as_bytes();
    let mut pkt = Vec::with_capacity(7 + mb.len() + ub.len());
    pkt.extend_from_slice(b"GFS1");
    pkt.push(0x0B);
    pkt.push(mb.len().min(32) as u8);
    pkt.extend_from_slice(&mb[..mb.len().min(32)]);
    pkt.push(ub.len().min(32) as u8);
    pkt.extend_from_slice(&ub[..ub.len().min(32)]);
    send_ipc_to_bridge(&pkt);
    info!("Hot-switched to hosting Steam SDR lobby (mode={m}, user='{user}')");
}

pub(crate) fn join_room(lobby_id: u64) {
    if !is_enabled() || lobby_id == 0 {
        return;
    }
    if let Ok(mut s) = state().lock() {
        clear_routing_tables(&mut s);
        s.mode = String::from("join");
        s.lobby_id = 0;
        s.host_steam_id = 0;
        s.host_vip = None;
        s.switch_notice = Some((
            if crate::zh() {
                format!("正在热切加入大厅 0x{lobby_id:X} —— 返回主菜单重新进入联网模式即可接入房主，无需重启游戏")
            } else {
                format!(
                    "Joining lobby 0x{lobby_id:X}. Go back to the main menu and enter online play again to reach its host; no restart needed."
                )
            },
            Instant::now(),
        ));
    }
    let mut pkt = [0u8; 13];
    pkt[0..4].copy_from_slice(b"GFS1");
    pkt[4] = 0x0C;
    pkt[5..13].copy_from_slice(&lobby_id.to_le_bytes());
    send_ipc_to_bridge(&pkt);
    info!("Hot-switching into Steam SDR lobby 0x{lobby_id:016X}");
}

pub(crate) fn local_vip() -> Option<Ipv4Addr> {
    if !is_enabled() {
        return None;
    }
    // An atomic, not the state lock: try_lock() answered None whenever the IPC, HTTP or overlay
    // thread held it, and the bind and adapter-list hooks then missed the address for good.
    match LOCAL_VIP.load(Ordering::Acquire) {
        0 => None,
        v => Some(Ipv4Addr::from(v)),
    }
}

pub(crate) fn is_dead_ubi_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    (h.ends_with(".ubi.com") || h == "ubi.com" || h.ends_with(".ubisoft.com") || h.contains("gconnect") || h.contains("demonware"))
        && !h.eq_ignore_ascii_case(crosscom_client_common::config::ONLINE_CONFIG_HOST)
}

/// Returns `(target_host, target_port)` when `steam_relay` or `auto_local_server` should handle
/// `onlineconfigservice.ubi.com` via the local Smart HTTP Router or local `crosscom-server`.
pub(crate) fn redirect_online_config() -> Option<(String, u16)> {
    let steam_on = is_enabled();
    let local_on = AUTO_LOCAL_SERVER.load(Ordering::Acquire);
    if !steam_on && !local_on {
        return None;
    }
    // Wait briefly if router is still initializing right after DllMain
    let mut rport = ROUTER_HTTP_PORT.load(Ordering::Acquire);
    if steam_on && rport == 0 {
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(20));
            rport = ROUTER_HTTP_PORT.load(Ordering::Acquire);
            if rport != 0 {
                break;
            }
        }
    }
    if rport != 0 {
        return Some(("127.0.0.1".to_owned(), rport));
    }
    if local_on {
        return Some(("127.0.0.1".to_owned(), LOCAL_SERVER_HTTP_PORT.load(Ordering::Acquire)));
    }
    None
}

/// Ties helper `pid` to the game: it's ended when the game's process ends, however it ends. One job
/// for all helpers (a restarted bridge included), its handle open for the process's lifetime.
fn assign_kill_on_close_job(pid: u32) {
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
        if job.is_null() {
            warn!("Couldn't make the helpers' job object (error {}): they may outlive the game", GetLastError());
            return 0;
        }
        let mut info = JobObjectExtendedLimitInformation::default();
        info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let limited = SetInformationJobObject(
            job,
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
            (&raw const info).cast(),
            std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
        ) != 0;
        if !limited {
            warn!("Couldn't make the helpers' job end them with the game (error {}): they may outlive it", GetLastError());
            CloseHandle(job);
            return 0;
        }
        job as usize
    });
    if job == 0 {
        return;
    }
    unsafe {
        let hproc = OpenProcess(PROCESS_SET_QUOTA_AND_TERMINATE, 0, pid);
        let assigned = !hproc.is_null() && AssignProcessToJobObject(job as *mut c_void, hproc) != 0;
        let err = GetLastError();
        if !hproc.is_null() {
            CloseHandle(hproc);
        }
        if !assigned {
            warn!("PID={pid} isn't tied to the game (job object: error {err}): it may outlive it");
        }
    }
}

/// Ends helper `what`, without waiting forever on one that won't die.
fn stop_child(child: &mut Child, what: &str) {
    let _ = child.kill();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    warn!("{what} PID={} is still running after being ended", child.id());
}

fn is_loopback_server(server: &str) -> Option<u16> {
    let (host, port) = crosscom_client_common::http::address(server);
    if host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost") {
        Some(if port == 80 { DEFAULT_LOCAL_HTTP_PORT } else { port })
    } else {
        None
    }
}

fn local_server_ports_free(http_port: u16) -> bool {
    TcpListener::bind(("0.0.0.0", http_port)).is_ok()
        && UdpSocket::bind(("0.0.0.0", 21030)).is_ok()
        && UdpSocket::bind(("0.0.0.0", 21031)).is_ok()
}

fn local_http_reachable(http_port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], http_port)),
        Duration::from_millis(200),
    )
    .is_ok()
}

fn spawn_local_crosscom_server(game_dir: PathBuf, username: String, password: String, http_port: u16) {
    let srv_dir = game_dir.join("GRFSFIX_Server");
    let srv_exe = srv_dir.join("crosscom-server.exe");
    if !srv_exe.is_file() {
        info!("auto_local_server: {} not found; skipping", srv_exe.display());
        return;
    }

    // One supervisor at a time. The game relaunches itself through its launcher, so the second
    // process gets here while the first one's server (ended with that process) is starting or still
    // holds the ports; once, its own server then never came up and 21080 refused the whole session.
    // This thread holds the mutex for good: it passes on when the first process is gone.
    let mutex_name: Vec<u16> = "Local\\GRFSFIX_LocalServer\0".encode_utf16().collect();
    let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
    if !mutex.is_null() {
        const WAIT_OBJECT_0: u32 = 0;
        const WAIT_ABANDONED: u32 = 0x80;
        let waited = Instant::now();
        match unsafe { WaitForSingleObject(mutex, 15_000) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => {
                if waited.elapsed() > Duration::from_millis(200) {
                    info!("auto_local_server: the previous game process's server is gone ({} ms)", waited.elapsed().as_millis());
                }
            }
            _ => info!("auto_local_server: another game process still runs a server; going ahead"),
        }
    }

    for attempt in 1..=8 {
        // Wait for Process #1's self-relaunch Job Object to close and release 21080/21030/21031.
        let mut logged_wait = false;
        let wait_deadline = Instant::now() + Duration::from_secs(6);
        while !local_server_ports_free(http_port) {
            if !logged_wait {
                logged_wait = true;
                info!("auto_local_server: waiting for ports {http_port}/21030/21031 to become free...");
            }
            if Instant::now() >= wait_deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }

        if !local_server_ports_free(http_port) {
            if local_http_reachable(http_port) {
                LOCAL_SERVER_RUNNING.store(true, Ordering::Release);
                info!("auto_local_server: reusing already-running server on 127.0.0.1:{http_port}");
                return;
            }
            warn!("auto_local_server: ports {http_port}/21030/21031 still busy (attempt {attempt}/8); retrying...");
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }

        let _ = fs::create_dir_all(srv_dir.join("logs"));
        let news_file = srv_dir.join("news.toml");
        if !news_file.exists() {
            let _ = fs::write(&news_file, "");
        }

        let toml_cfg = format!(
            "public_address = \"127.0.0.1\"\n\
             http_port = {http_port}\n\
             https_port = {http_port}\n\
             answer_as_reached = true\n\
             auth_port = 21030\n\
             secure_port = 21031\n\
             relay_ports = \"21032-21039\"\n\
             min_client_version = \"off\"\n\
             database = \"crosscom.db\"\n\
             logs_dir = \"logs\"\n\
             news = \"news.toml\"\n\
             signup = true\n\
             lan_auto_register = true\n\
             log_level = \"info\"\n"
        );
        let _ = fs::write(srv_dir.join("crosscom-server.toml"), toml_cfg);

        if !username.is_empty() && !password.is_empty() {
            let _ = Command::new(&srv_exe)
                .current_dir(&srv_dir)
                .creation_flags(CREATE_NO_WINDOW)
                .args(["--config", "crosscom-server.toml", "add-account", &username, &password])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }

        keep_last_server_log(&srv_dir.join("server.log"));
        let log_file = fs::File::create(srv_dir.join("server.log")).ok();
        let err_file = log_file.as_ref().and_then(|f| f.try_clone().ok());
        let mut cmd = Command::new(&srv_exe);
        cmd.current_dir(&srv_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .args(["--config", "crosscom-server.toml"]);
        if let (Some(out), Some(err)) = (log_file, err_file) {
            cmd.stdout(Stdio::from(out)).stderr(Stdio::from(err));
        } else {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }

        match cmd.spawn() {
            Ok(mut child) => {
                let pid = child.id();
                assign_kill_on_close_job(pid);
                info!("Started embedded crosscom-server.exe PID={pid} (HTTP 127.0.0.1:{http_port}, Auth 21030, Secure 21031)");

                let mut ready = false;
                let mut exited_early = false;
                let ready_deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < ready_deadline {
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            LOCAL_SERVER_RUNNING.store(false, Ordering::Release);
                            warn!("Embedded crosscom-server.exe PID={pid} exited early ({status}); retrying...");
                            exited_early = true;
                            break;
                        }
                        Ok(None) => {}
                        Err(_) => break,
                    }
                    if local_http_reachable(http_port) {
                        LOCAL_SERVER_RUNNING.store(true, Ordering::Release);
                        info!("Embedded crosscom-server.exe READY on 127.0.0.1:{http_port} (PID={pid})");
                        ready = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }

                if exited_early {
                    std::thread::sleep(Duration::from_millis(300));
                    continue;
                }
                if !ready {
                    LOCAL_SERVER_RUNNING.store(false, Ordering::Release);
                    warn!("Embedded crosscom-server.exe PID={pid} timed out waiting for HTTP {http_port}; retrying...");
                    stop_child(&mut child, "Embedded crosscom-server.exe");
                    std::thread::sleep(Duration::from_millis(300));
                    continue;
                }

                let status = child.wait();
                LOCAL_SERVER_RUNNING.store(false, Ordering::Release);
                warn!("Embedded crosscom-server.exe PID={pid} exited ({status:?}); restarting...");
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(e) => {
                warn!("Failed to start embedded crosscom-server.exe: {e}");
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
    warn!("auto_local_server: gave up after 8 attempts; no local server on 127.0.0.1:{http_port} (see GRFSFIX_Server\\server.log)");
}

/// Keeps the last run's server log `log` as `server.prev.log` before a new start empties it: a
/// host's restart wiped the log of the match a report was about (Dec 2026). A log written in the
/// last minute is this run's own (the game starts itself twice; a failed start is tried again) and
/// is left as it is.
fn keep_last_server_log(log: &std::path::Path) {
    let age = fs::metadata(log).and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
    if age.is_some_and(|age| age > Duration::from_secs(60)) {
        let _ = fs::rename(log, log.with_file_name("server.prev.log"));
    }
}

fn handle_smart_http_client(mut client: TcpStream) {
    let _ = client.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = client.set_write_timeout(Some(Duration::from_secs(2)));
    let mut req_buf = [0u8; 4096];
    let Ok(n) = client.read(&mut req_buf) else { return };
    if n == 0 {
        return;
    }
    let req_str = String::from_utf8_lossy(&req_buf[..n]);
    let first_line = req_str.lines().next().unwrap_or("GET / HTTP/1.1");
    let path = first_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/OnlineConfigService.svc/GetOnlineConfig");

    // The host's answer is the same as this PC's server's (everything at 127.0.0.1): it's asked only
    // so that it provisions this PC's account, so only while its link is up and it hasn't answered
    // the pre-warm. Otherwise the local answer goes back at once (it waited up to 3.5 s; Dec 2026).
    let remote_host = state().lock().ok().and_then(|s| {
        let remote = s.host_steam_id != 0 && s.host_steam_id != s.local_steam_id;
        let ask = remote && s.linked_host == s.host_steam_id && s.provisioned_on != s.host_steam_id;
        Some((s.host_steam_id, s.bridge_addr?)).filter(|_| ask)
    });

    if let Some((host_sid, bridge)) = remote_host {
        let req_id = HTTP_REQ_SEQ.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut s) = state().lock() {
            s.http_waiting.insert(req_id);
        }
        ipc_send(&config_request(host_sid, req_id, path), bridge);
        let deadline = Instant::now() + Duration::from_millis(2000);
        let mut reply = None;
        while reply.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(15));
            reply = state().lock().ok().and_then(|mut s| s.ctrl_http_replies.remove(&req_id));
        }
        if let Ok(mut s) = state().lock() {
            s.http_waiting.remove(&req_id);
            s.ctrl_http_replies.remove(&req_id);
        }
        if let Some(json_body) = reply {
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                json_body.len(),
                json_body
            );
            let _ = client.write_all(http_resp.as_bytes());
            if let Ok(mut s) = state().lock() {
                s.provisioned_on = host_sid;
            }
            info!("Resolved OnlineConfig via Steam Lobby Host 0x{host_sid:016X} ({} bytes)", json_body.len());
            return;
        }
        warn!("Steam Lobby Host 0x{host_sid:016X} sent no OnlineConfig in 2 s; asking the configured server instead");
    }

    // Fallback: proxy to configured local/remote Cross-Com HTTP server
    let upstream_target = CREDENTIALS
        .get()
        .and_then(|(_, _, _, srv)| srv.as_deref())
        .map(crosscom_client_common::http::address)
        .map(|(h, p)| (h, if p == 80 && AUTO_LOCAL_SERVER.load(Ordering::Acquire) { LOCAL_SERVER_HTTP_PORT.load(Ordering::Acquire) } else { p }))
        .unwrap_or_else(|| ("127.0.0.1".to_owned(), LOCAL_SERVER_HTTP_PORT.load(Ordering::Acquire)));

    if AUTO_LOCAL_SERVER.load(Ordering::Acquire)
        && (upstream_target.0 == "127.0.0.1" || upstream_target.0.eq_ignore_ascii_case("localhost"))
        && !LOCAL_SERVER_RUNNING.load(Ordering::Acquire)
    {
        let wait_until = Instant::now() + Duration::from_millis(3500);
        while !LOCAL_SERVER_RUNNING.load(Ordering::Acquire) && Instant::now() < wait_until {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    if let Ok(mut upstream) = TcpStream::connect((upstream_target.0.as_str(), upstream_target.1)) {
        let _ = upstream.set_read_timeout(Some(Duration::from_millis(1500)));
        let _ = upstream.write_all(&req_buf[..n]);
        let mut resp = Vec::new();
        let _ = upstream.read_to_end(&mut resp);
        if !resp.is_empty() {
            let _ = client.write_all(&resp);
            return;
        }
    }

    let empty = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]";
    let _ = client.write_all(empty.as_bytes());
}

fn start_smart_http_router() {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0") else { return };
    let Ok(addr) = listener.local_addr() else { return };
    ROUTER_HTTP_PORT.store(addr.port(), Ordering::Release);
    info!("Steam SDR Smart OnlineConfig router listening on 127.0.0.1:{}", addr.port());

    std::thread::Builder::new()
        .name("crosscom-sdr-http".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || handle_smart_http_client(stream));
            }
        })
        .ok();
}

/// Hands the game the packets that come from the bridge, each from a socket of its own for the
/// address the game is to see it from (a player's 10.78.x.y:port, or 127.0.0.1:2103x for the host's
/// server). `rewrite_rx_from` then knows the sender from that socket's port alone, however late it
/// runs, and a packet lost on the way leaves nothing behind to mislabel the next one.
#[derive(Default)]
struct Injectors {
    by_from: HashMap<([u8; 4], u16), (UdpSocket, Instant)>,
}

impl Injectors {
    fn send(&mut self, from: ([u8; 4], u16), payload: &[u8], dport: u16) {
        if !self.by_from.contains_key(&from) {
            if self.by_from.len() >= MAX_INJECTORS {
                self.drop_oldest();
            }
            let Ok(sock) = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)) else { return };
            let Ok(local) = sock.local_addr() else { return };
            if let Ok(mut m) = inject_from().write() {
                m.insert(local.port(), from);
            }
            self.by_from.insert(from, (sock, Instant::now()));
        }
        if let Some((sock, used)) = self.by_from.get_mut(&from) {
            *used = Instant::now();
            let _ = sock.send_to(payload, (Ipv4Addr::LOCALHOST, dport));
        }
    }

    fn drop_oldest(&mut self) {
        let Some(oldest) = self.by_from.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| *k) else {
            return;
        };
        if let Some((sock, _)) = self.by_from.remove(&oldest) {
            if let (Ok(local), Ok(mut m)) = (sock.local_addr(), inject_from().write()) {
                m.remove(&local.port());
            }
        }
    }
}

/// Ports a packet from the bridge may be handed to: the game's peer-to-peer ports, the cutscene
/// sync's, and any this PC's sockets sent from over SDR. A lobby member can't aim packets at anything
/// else listening here (this PC's own crosscom-server, say).
fn inject_allowed(s: &SdrState, dport: u16) -> bool {
    is_game_peer_port(dport) || dport == CUTSCENE_SYNC_PORT || s.game_ports.contains(&dport)
}

/// The sign-in services every crosscom-server runs (`Auth 21030, Secure 21031`): the game's
/// connections there are what a change of the room's server has to end.
const SIGN_IN_PORTS: [u16; 2] = [21030, 21031];
/// What the checksum of a packet to an RVSec port adds: the low byte of the sum of the game's PRUDP
/// access key `8dtRv2oj` (`quazal::Context::ghost_recon_future_soldier`, `Context::key`). Every
/// packet a sign-in is learnt from is checked with it, so a wrong key learns (and closes) nothing.
const PRUDP_KEY_BYTE: u8 = 0xE3;
/// How long a sign-in counts as live after its server last sent on it (the server's one-minute
/// `SESSION_TIMEOUT` has a live game ping it, and each ping is answered).
const SIGN_IN_FRESH: Duration = Duration::from_secs(180);
/// How long a sign-in told closed is watched for the game using it still.
const ENDED_WATCH: Duration = Duration::from_secs(60);
/// The wait after telling the game a sign-in is closed before telling it again.
const ENDED_RETRY: Duration = Duration::from_secs(4);

const V0_SYN: u8 = 0;
const V0_CONNECT: u8 = 1;
const V0_DATA: u8 = 2;
const V0_DISCONNECT: u8 = 3;
const V0_PING: u8 = 4;
const V0_ACK: u8 = 0b0001;
const V0_RELIABLE: u8 = 0b0010;
const V0_NEED_ACK: u8 = 0b0100;
const V0_HAS_SIZE: u8 = 0b1000;

/// One PRUDP V0 packet's header (`quazal::prudp::packet`): ports, type (the low 3 bits of the third
/// byte), flags (the rest), session, signature and sequence.
#[derive(Clone, Copy)]
struct V0Header {
    src: u8,
    dst: u8,
    kind: u8,
    flags: u8,
    session: u8,
    signature: u32,
    sequence: u16,
}

/// The PRUDP V0 checksum (`calc_checksum_from_data`) of `data`, a packet to an RVSec port but for
/// its last byte.
fn prudp_checksum(data: &[u8]) -> u8 {
    let whole = data.len() - data.len() % 4;
    let words = data[..whole]
        .chunks_exact(4)
        .fold(0u32, |sum, w| sum.wrapping_add(u32::from_le_bytes([w[0], w[1], w[2], w[3]])));
    let folded = words.to_le_bytes().iter().fold(PRUDP_KEY_BYTE, |sum, b| sum.wrapping_add(*b));
    data[whole..].iter().fold(folded, |sum, b| sum.wrapping_add(*b))
}

/// The header of the PRUDP V0 packet `packet` starts with, if that packet is whole, goes to an RVSec
/// port (the sign-in services' stream) and checks out.
fn v0_header(packet: &[u8]) -> Option<V0Header> {
    if packet.len() < 11 {
        return None;
    }
    let (kind, flags) = (packet[2] & 0x7, packet[2] >> 3);
    let body = 10 + match kind {
        V0_SYN | V0_CONNECT => 4,
        V0_DATA => 1,
        V0_DISCONNECT | V0_PING => 0,
        _ => return None,
    };
    let end = if flags & V0_HAS_SIZE == 0 {
        packet.len() - 1
    } else {
        body + 2 + usize::from(u16::from_le_bytes([*packet.get(body)?, *packet.get(body + 1)?]))
    };
    if end < body || end >= packet.len() || packet[1] >> 4 != 3 || prudp_checksum(&packet[..end]) != packet[end] {
        return None;
    }
    Some(V0Header {
        src: packet[0],
        dst: packet[1],
        kind,
        flags,
        session: packet[3],
        signature: u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]),
        sequence: u16::from_le_bytes([packet[8], packet[9]]),
    })
}

/// A connection of the game's to a server's sign-in service, as the server's packets on it show it:
/// what that server's DISCONNECT carries (`send_disconnect` in `quazal::prudp`).
#[derive(Clone, Copy)]
struct SignIn {
    sock: usize,
    /// The server where the game sees it: 127.0.0.1:2103x, or a host's 10.78.x.y:2103x.
    server: ([u8; 4], u16),
    src: u8,
    dst: u8,
    session: u8,
    signature: u32,
    /// The server's last reliable sequence number seen (0 before one).
    sequence: u16,
    seen: Instant,
}

/// A sign-in told closed (see [`end_sign_ins`]), watched for the game sending on it still.
struct Ended {
    sign_in: SignIn,
    /// The game socket's port.
    port: u16,
    first: Instant,
    told: Instant,
    again: bool,
    /// When the game last sent data or a ping on that socket to a sign-in port.
    stale: Option<Instant>,
    /// The game sent a handshake since: it took the close.
    fresh: bool,
    gave_up: bool,
}

/// One of the game's connections to a sign-in service at 127.0.0.1 (its socket, the service's port,
/// the game's PRUDP port in it) and whose server the game opened it on: 0 this PC's own, else that
/// host's Steam ID (the room's server at its handshake).
#[derive(Clone, Copy)]
struct SignInTarget {
    sock: usize,
    server_port: u16,
    vport: u8,
    target: u64,
    used: Instant,
}

/// Whose server gets the game's sign-in packet `payload` from `sock` to 127.0.0.1:`dport`, with
/// `current` the room's server of the moment (0 this PC's own): a handshake opens the connection on
/// `current`, and the rest of a connection opened on this PC's server stays there. A change of room
/// once moved a live sign-in on this PC's server to the new host's server, which drops packets it
/// doesn't know: every menu step of the game's then hung until its own time-outs (20-48 s), backing
/// out to the main menu included (Dec 2026). Now it keeps working until the new host's server can be
/// reached, and is then cut (see [`end_sign_ins`]), so the game signs in again straight there. One opened on another host's server can't be
/// kept so (that host's bridge takes nothing from a PC out of its room): it follows the room as before.
fn pin_sign_in(s: &mut SdrState, sock: usize, dport: u16, payload: &[u8], current: u64) -> u64 {
    if payload.len() < 3 {
        return current;
    }
    let (vport, kind, flags) = (payload[0], payload[2] & 0x7, payload[2] >> 3);
    let now = Instant::now();
    let found = s.sign_in_targets.iter().position(|t| t.sock == sock && t.server_port == dport && t.vport == vport);
    if kind == V0_SYN && flags & V0_ACK == 0 {
        let fresh = SignInTarget { sock, server_port: dport, vport, target: current, used: now };
        match found {
            Some(i) => s.sign_in_targets[i] = fresh,
            None => {
                if s.sign_in_targets.len() >= 16 {
                    if let Some(oldest) = s.sign_in_targets.iter().enumerate().min_by_key(|(_, t)| t.used).map(|(i, _)| i) {
                        s.sign_in_targets.swap_remove(oldest);
                    }
                }
                s.sign_in_targets.push(fresh);
            }
        }
        return current;
    }
    let Some(i) = found else { return current };
    let t = &mut s.sign_in_targets[i];
    t.used = now;
    if t.target == 0 { 0 } else { current }
}

fn sign_ins() -> &'static Mutex<Vec<SignIn>> {
    static T: OnceLock<Mutex<Vec<SignIn>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(Vec::new()))
}

fn ended_sign_ins() -> &'static Mutex<Vec<Ended>> {
    static T: OnceLock<Mutex<Vec<Ended>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(Vec::new()))
}

/// Whether [`ended_sign_ins`] has any: the send hook looks only then.
static WATCHING_ENDED: AtomicBool = AtomicBool::new(false);
/// Sign-in service packets that did and didn't check out with [`PRUDP_KEY_BYTE`].
static SIGN_IN_READ: AtomicU32 = AtomicU32::new(0);
static SIGN_IN_UNREAD: AtomicU32 = AtomicU32::new(0);

/// Called by `peers.rs` for the `size` bytes at `data` that game socket `sock` received from `from`
/// (as the game sees it, after [`rewrite_rx_from`]): a sign-in service's packet notes the connection
/// it's on, for [`end_sign_ins`].
pub(crate) fn note_server_rx(sock: usize, from: *const u8, data: usize, size: usize) {
    if !is_enabled() || from.is_null() || data == 0 || size < 11 || ours_now() {
        return;
    }
    // SAFETY: the game's SOCKADDR the receive filled in (16 bytes for an IPv4 socket).
    let sa = unsafe { from.cast::<SockAddrIn>().read_unaligned() };
    let (ip, port) = (sa.sin_addr, u16::from_be(sa.sin_port));
    if sa.sin_family != AF_INET || !SIGN_IN_PORTS.contains(&port) || !(ip == [127, 0, 0, 1] || (ip[0] == 10 && ip[1] == 78)) {
        return;
    }
    // SAFETY: the `size` bytes the receive put at `data`, valid for this call.
    let packet = unsafe { std::slice::from_raw_parts(data as *const u8, size) };
    let Some(h) = v0_header(packet) else {
        // The server's sign-in port (0x31) to an RVSec one, yet no checksum match: said once, as a
        // change of room then can't close the sign-in.
        if packet[0] == 0x31 && packet[1] >> 4 == 3 && SIGN_IN_UNREAD.fetch_add(1, Ordering::Relaxed) == 20 && SIGN_IN_READ.load(Ordering::Relaxed) == 0 {
            warn!(
                "The game's sign-in packets from {}.{}.{}.{}:{port} don't check out as PRUDP with its key: a change of room can't close its sign-in",
                ip[0], ip[1], ip[2], ip[3]
            );
        }
        return;
    };
    SIGN_IN_READ.fetch_add(1, Ordering::Relaxed);
    let server = (ip, port);
    if h.kind == V0_DISCONNECT {
        // The server closed it itself: nothing left to close.
        if let Ok(mut table) = sign_ins().lock() {
            table.retain(|c| !(c.sock == sock && c.server == server && c.dst == h.dst));
        }
        return;
    }
    if h.kind == V0_SYN || h.signature == 0 {
        return;
    }
    let reliable = h.kind == V0_DATA && h.flags & V0_ACK == 0 && h.flags & V0_RELIABLE != 0;
    let now = Instant::now();
    let fresh = SignIn {
        sock,
        server,
        src: h.src,
        dst: h.dst,
        session: h.session,
        signature: h.signature,
        sequence: if reliable { h.sequence } else { 0 },
        seen: now,
    };
    let new = {
        let Ok(mut table) = sign_ins().lock() else { return };
        // The game keeps two connections to each server on one socket, with one signature (its
        // account's and its anonymous tracking's): the game's port in them tells them apart.
        match table.iter_mut().find(|c| c.sock == sock && c.server == server && c.dst == h.dst) {
            Some(c) if c.signature == h.signature && c.session == h.session => {
                c.seen = now;
                // A resent packet's older number is no step back.
                if reliable && h.sequence.wrapping_sub(c.sequence) < 0x8000 {
                    c.sequence = h.sequence;
                }
                false
            }
            Some(c) => {
                *c = fresh;
                true
            }
            None => {
                if table.len() >= 8 {
                    if let Some(oldest) = table.iter().enumerate().min_by_key(|(_, c)| c.seen).map(|(i, _)| i) {
                        table.swap_remove(oldest);
                    }
                }
                table.push(fresh);
                true
            }
        }
    };
    if new {
        info!(
            "The game's sign-in at {}.{}.{}.{}:{port} (its port {:02X}): session {}, its signature {:08X}",
            ip[0], ip[1], ip[2], ip[3], h.dst, h.session, h.signature
        );
    }
}

/// The game sending `payload` from `sock` to sign-in port `dport`, after [`end_sign_ins`]: a
/// handshake shows it took the close; data or a ping to that port before one is the old sign-in in
/// use.
fn note_server_tx(sock: usize, payload: &[u8], dport: u16) {
    if !WATCHING_ENDED.load(Ordering::Acquire) || payload.len() < 11 {
        return;
    }
    let kind = payload[2] & 0x7;
    if !matches!(kind, V0_SYN | V0_DATA | V0_PING) {
        return;
    }
    let Some(port) = socket_port(sock) else { return };
    let now = Instant::now();
    let Ok(mut ended) = ended_sign_ins().lock() else { return };
    for e in ended.iter_mut().filter(|e| e.port == port) {
        if kind == V0_SYN {
            e.fresh = true;
        } else if e.sign_in.server.1 == dport && e.sign_in.dst == payload[0] {
            e.stale = Some(now);
        }
    }
}

/// Whose server the game's sign-ins reach now: 0 for this PC's own, else the lobby host's Steam ID
/// (`route_tx` sends a joiner's sign-in packets there).
fn server_target() -> u64 {
    state().lock().map_or(0, |s| if s.host_steam_id != 0 && s.host_steam_id != s.local_steam_id { s.host_steam_id } else { 0 })
}

/// Whether the bridge reports this PC's Steam link to room host `target` up.
fn host_linked(target: u64) -> bool {
    target != 0 && state().lock().is_ok_and(|s| s.linked_host == target)
}

/// The longest a sign-in on this PC's server is kept after a room change while the new host's link
/// isn't up. It was 20 s until Dec 2026. A player who stayed in the game's online menus that long
/// (creating a party, say) went on working on the old server, then lost it all and sat through long
/// loads. Now the game drops the old server about 2 s after the switch. If it signs in again before
/// the new host's link is up, its login waits for that link, up to the login's own time-out. If the
/// bridge gives up on the room (10-15 s), new sign-ins go to this PC's server again.
const LOCAL_CUT_WAIT_MAX: Duration = Duration::from_secs(2);

fn server_name(target: u64) -> String {
    if target == 0 { String::from("this PC's server") } else { format!("host 0x{target:016X}'s server") }
}

/// The DISCONNECT the server at the other end of `c` closes it with (`send_disconnect`): its ports,
/// session and the game's signature, the next sequence number, `flags`, no payload.
fn v0_disconnect(c: &SignIn, flags: u8) -> Vec<u8> {
    let mut p = vec![c.src, c.dst, V0_DISCONNECT | (flags << 3), c.session];
    p.extend_from_slice(&c.signature.to_le_bytes());
    p.extend_from_slice(&c.sequence.wrapping_add(1).to_le_bytes());
    if flags & V0_HAS_SIZE != 0 {
        p.extend_from_slice(&[0, 0]);
    }
    let sum = prudp_checksum(&p);
    p.push(sum);
    p
}

/// A CONNECT from the server's side of `c` on a session byte other than the server's. The game
/// ignores a server's DISCONNECT on a connection it opened itself (it acts on one only for a
/// connection the other side opened), but takes a connect request on a live connection with a
/// wrong session byte as a fault: it drops the connection at once and tells the layer above the way
/// its own time-out does (DX11 HandlePacket 0x59dbd0, Fault(0) at 0x59dc7d; see re/addresses.tsv;
/// Dec 2026). With the server's session byte 0 the game hasn't stored one and adopts this one
/// instead: this CONNECT then marks the connection as opened by the server, and the DISCONNECT sent
/// after it ([`v0_disconnect`]) is passed up.
fn v0_fault_connect(c: &SignIn) -> Vec<u8> {
    let session = if c.session == 0 { 0 } else { c.session ^ 0x5A };
    let mut p = vec![c.src, c.dst, V0_CONNECT | (V0_HAS_SIZE << 3), session];
    p.extend_from_slice(&c.signature.to_le_bytes());
    p.extend_from_slice(&0u16.to_le_bytes());
    // The connection signature a CONNECT carries: any value does.
    p.extend_from_slice(&c.signature.to_le_bytes());
    p.extend_from_slice(&[0, 0]);
    let sum = prudp_checksum(&p);
    p.push(sum);
    p
}

/// Ends the game's sign-in `c` at once: the faulting CONNECT, then the DISCONNECT a server whose
/// session byte is 0 needs.
fn cut_sign_in(injectors: &mut Injectors, c: &SignIn, port: u16) {
    injectors.send(c.server, &v0_fault_connect(c), port);
    injectors.send(c.server, &v0_disconnect(c, V0_HAS_SIZE), port);
}

/// The room's server changed from `old` to `new` ([`server_target`]). The game's sign-ins on any
/// other server are cut at once ([`cut_sign_in`]): the game shows its lost connection and signs in
/// afresh, on the new server. Before Dec 2026 their packets went on to the new server, which drops
/// them unanswered, and every menu step hung 32-57 s on the game's own time-outs.
///
/// With `local_too` false, a sign-in opened on this PC's own server is kept (its packets stay
/// there, see [`pin_sign_in`]) until the new host's server can be reached: the bridge loop calls
/// again with it true once the bridge reports that link up, so the game signs in again straight
/// there; if this PC goes back to hosting first, it never has to.
fn end_sign_ins(injectors: &mut Injectors, old: u64, new: u64, local_too: bool) {
    let now = Instant::now();
    // The server each sign-in was opened on (by its handshake): one opened on the new server
    // already (the room changed a moment before this check saw it) is left alone.
    let targets: Vec<SignInTarget> = state().lock().map(|s| s.sign_in_targets.clone()).unwrap_or_default();
    let opened_on = |c: &SignIn| {
        targets
            .iter()
            .find(|t| c.server.0 == [127, 0, 0, 1] && t.sock == c.sock && t.server_port == c.server.1 && t.vport == c.dst)
            .map(|t| t.target)
    };
    let (cut, kept_local) = match sign_ins().lock() {
        Ok(mut t) => {
            let mut keep = Vec::new();
            let mut cut = Vec::new();
            let mut kept_local = 0usize;
            for c in std::mem::take(&mut *t) {
                if now.duration_since(c.seen) >= SIGN_IN_FRESH {
                    continue;
                }
                match opened_on(&c) {
                    Some(on) if on == new => keep.push(c),
                    Some(0) if !local_too => {
                        kept_local += 1;
                        keep.push(c);
                    }
                    _ => cut.push(c),
                }
            }
            *t = keep;
            (cut, kept_local)
        }
        Err(_) => return,
    };
    if kept_local > 0 {
        info!(
            "The room's server changed from {} to {}: the game's {kept_local} sign-in(s) on this PC's server stay there until that server can be reached, {} s at most",
            server_name(old),
            server_name(new),
            LOCAL_CUT_WAIT_MAX.as_secs()
        );
    }
    let mut told = Vec::new();
    for c in cut {
        let Some(port) = socket_port(c.sock) else { continue };
        cut_sign_in(injectors, &c, port);
        let (ip, sport) = c.server;
        info!(
            "The room's server changed from {} to {}: cut the game's sign-in at {}.{}.{}.{}:{sport} (session {}), so it signs in afresh",
            server_name(old),
            server_name(new),
            ip[0],
            ip[1],
            ip[2],
            ip[3],
            c.session
        );
        told.push(Ended { sign_in: c, port, first: now, told: now, again: false, stale: None, fresh: false, gave_up: false });
    }
    if told.is_empty() {
        return;
    }
    if let Ok(mut s) = state().lock() {
        s.switch_notice = Some((
            String::from(if crate::zh() {
                "已切换到新房间的服务器：游戏会提示与服务器断开，重新进入联网模式即可登录新房间。"
            } else {
                "Switched to the new room's server. The game will say it lost the server: enter online play again to sign in to the new room."
            }),
            now,
        ));
    }
    if let Ok(mut ended) = ended_sign_ins().lock() {
        ended.retain(|e| now.duration_since(e.first) < ENDED_WATCH);
        ended.extend(told);
    }
    WATCHING_ENDED.store(true, Ordering::Release);
}

/// Sign-ins told closed that the game still sends on (data or pings, no handshake since) a few
/// seconds on: cut again; if that's ignored too, the overlay
/// asks the player to go back to the main menu.
fn watch_ended(injectors: &mut Injectors) {
    if !WATCHING_ENDED.load(Ordering::Acquire) {
        return;
    }
    let now = Instant::now();
    let mut notice = false;
    {
        let Ok(mut ended) = ended_sign_ins().lock() else { return };
        for e in ended.iter_mut() {
            if e.fresh || e.gave_up || now.duration_since(e.told) < ENDED_RETRY || !e.stale.is_some_and(|at| at > e.told + Duration::from_secs(1)) {
                continue;
            }
            let (ip, sport) = e.sign_in.server;
            if e.again {
                e.gave_up = true;
                notice = true;
                warn!(
                    "The game didn't take the cut of its sign-in at {}.{}.{}.{}:{sport} (session {}): going back to the main menu, or restarting the game, signs it in on the new server",
                    ip[0], ip[1], ip[2], ip[3], e.sign_in.session
                );
            } else {
                cut_sign_in(injectors, &e.sign_in, e.port);
                e.again = true;
                e.told = now;
                info!(
                    "The game still sends on its sign-in at {}.{}.{}.{}:{sport} (session {}): cut it again",
                    ip[0], ip[1], ip[2], ip[3], e.sign_in.session
                );
            }
        }
        ended.retain(|e| !e.fresh && now.duration_since(e.first) < ENDED_WATCH);
        if ended.is_empty() {
            WATCHING_ENDED.store(false, Ordering::Release);
        }
    }
    if notice {
        if let Ok(mut s) = state().lock() {
            s.switch_notice = Some((
                String::from(if crate::zh() {
                    "游戏还在用旧服务器的登录：请返回主菜单重新进入联网模式，仍不行就重启游戏"
                } else {
                    "The game is still signed in to the old server: go back to the main menu and enter online play again. If that doesn't help, restart the game."
                }),
                now,
            ));
        }
    }
}

/// The bridge is gone: SDR sends pass through again until it's back, and the overlay says so.
fn mark_bridge_down() {
    if let Ok(mut s) = state().lock() {
        s.bridge_ready = false;
        s.relay_ready = false;
        s.bridge_addr = None;
        s.peer_count = 0;
        s.host_ping_ms = -1;
        s.host_is_ice = false;
        s.linked_host = 0;
    }
}

/// How a restarted bridge starts: back into the lobby this PC was in, hosting again if it hosted
/// (its players lost it with the old bridge), else as configured. With the room's mode.
fn restart_plan(configured: &str) -> (Option<u64>, String, String) {
    let Ok(s) = state().lock() else {
        return (None, configured.to_owned(), String::from("coop"));
    };
    let in_lobby = s.lobby_id != 0;
    let hosting = in_lobby && s.local_steam_id != 0 && s.host_steam_id == s.local_steam_id;
    let rejoin = (in_lobby && !hosting).then_some(s.lobby_id);
    let mode = if hosting { "host" } else { s.mode.as_str() };
    (rejoin, mode.to_owned(), s.room_mode.clone())
}

/// Handles one GFS1 message `msg` from the bridge at `src`; says whether it was the bridge's HELLO.
fn handle_bridge_msg(msg: &[u8], src: SocketAddr, injectors: &mut Injectors, logged_ready: &mut bool) -> bool {
    let n = msg.len();
    let cmd_id = msg[4];
    if cmd_id == 0x01 && n >= 16 {
        let sid = u64::from_le_bytes(msg[5..13].try_into().unwrap_or([0; 8]));
        let vip = [10, 78, msg[13], msg[14]];
        let nlen = (msg[15] as usize).min(n - 16);
        let persona = String::from_utf8_lossy(&msg[16..16 + nlen]).into_owned();
        if let Ok(mut s) = state().lock() {
            s.bridge_addr = Some(src);
            s.bridge_ready = true;
            s.bridge_ready_at.get_or_insert_with(Instant::now);
            s.local_steam_id = sid;
            s.persona = persona.clone();
            s.local_vip = vip;
            s.has_local_vip = true;
        }
        LOCAL_VIP.store(u32::from_be_bytes(vip), Ordering::Release);
        if !*logged_ready {
            *logged_ready = true;
            info!("Steam SDR Bridge READY: user='{persona}' SteamID=0x{sid:016X} VirtualIP=10.78.{}.{}", vip[2], vip[3]);
        }
        return true;
    }
    if cmd_id == 0x02 && n >= 16 {
        let peer_id = u64::from_le_bytes(msg[5..13].try_into().unwrap_or([0; 8]));
        let vip = [10, 78, msg[13], msg[14]];
        let is_host = msg[15] != 0;
        let mut prewarm_host: Option<u64> = None;
        if let Ok(mut s) = state().lock() {
            s.bridge_addr = Some(src);
            let is_new = s.vip_to_steam.insert(vip, peer_id).is_none();
            if is_host {
                s.host_steam_id = peer_id;
                s.host_vip = Some(vip);
                if peer_id != 0 && peer_id != s.local_steam_id && s.last_prewarmed_host != peer_id {
                    s.last_prewarmed_host = peer_id;
                    prewarm_host = Some(peer_id);
                }
            }
            if is_new {
                info!("Steam SDR Peer linked: 0x{peer_id:016X} <-> 10.78.{}.{} (isHost={is_host})", vip[2], vip[3]);
            }
        }
        if let Some(new_host) = prewarm_host {
            std::thread::spawn(move || prewarm_remote_host(new_host));
        }
    } else if cmd_id == 0x04 && n >= 21 {
        let src_sid = u64::from_le_bytes(msg[5..13].try_into().unwrap_or([0; 8]));
        let vip = [10, 78, msg[13], msg[14]];
        let seq = u16::from_le_bytes([msg[15], msg[16]]);
        let sport = u16::from_le_bytes([msg[17], msg[18]]);
        let dport = u16::from_le_bytes([msg[19], msg[20]]);
        let from = {
            let Ok(mut s) = state().lock() else { return false };
            s.vip_to_steam.entry(vip).or_insert(src_sid);
            let ring = s.dedup_rings.entry(src_sid).or_insert_with(|| VecDeque::with_capacity(64));
            if ring.contains(&seq) {
                // The second copy of a small packet (each goes twice).
                None
            } else {
                if ring.len() >= 64 {
                    ring.pop_front();
                }
                ring.push_back(seq);
                if inject_allowed(&s, dport) {
                    let from_host = src_sid == s.host_steam_id && s.host_steam_id != s.local_steam_id;
                    if QUAZAL_PORTS.contains(&sport) {
                        // The host's server answering this PC's game, which sent to
                        // 127.0.0.1:2103x: the answer is to come from there too (the sign-in, sent
                        // to the host's 10.78.x.y, is answered from there).
                        let via_host_loopback = from_host && s.remote_srv_ports.contains(&(dport, sport));
                        Some((if via_host_loopback { [127, 0, 0, 1] } else { vip }, sport))
                    } else if from_host && seq & VIA_HOST_LOOPBACK != 0 {
                        // Anything else at 127.0.0.1 on the host's machine (its game, another
                        // player's proxy), through its bridge's proxy for this PC (the number's top
                        // bit): dropped, as this game's packets there are (`route_tx`). The players
                        // reach each other at their 10.78.x.y only, one way.
                        None
                    } else {
                        Some((vip, sport))
                    }
                } else {
                    None
                }
            }
        };
        if let Some(from) = from {
            injectors.send(from, &msg[21..], dport);
        }
    } else if cmd_id == 0x08 && n >= 9 {
        let req_id = u32::from_le_bytes(msg[5..9].try_into().unwrap_or([0; 4]));
        if let Ok(mut s) = state().lock() {
            // A pre-warm's answer: that host has this PC's account now.
            if let Some((host, _)) = s.prewarm_req.filter(|&(_, id)| id == req_id) {
                s.provisioned_on = host;
                s.prewarm_req = None;
            }
            // Kept only for a request someone waits on: a late one would pile up.
            if s.http_waiting.contains(&req_id) {
                let body = String::from_utf8_lossy(&msg[9..]).into_owned();
                s.ctrl_http_replies.insert(req_id, body);
            }
        }
    } else if cmd_id == 0x09 && n >= 24 {
        let lobby_id = u64::from_le_bytes(msg[5..13].try_into().unwrap_or([0; 8]));
        let owner = u64::from_le_bytes(msg[13..21].try_into().unwrap_or([0; 8]));
        let relay_ready = msg[21] != 0;
        let peer_count = msg[22];
        let mut host_changed_to: Option<u64> = None;
        if let Ok(mut s) = state().lock() {
            s.lobby_id = lobby_id;
            if owner != 0 {
                let prev = s.host_steam_id;
                let local = s.local_steam_id;
                if owner != prev {
                    clear_session_routing(&mut s);
                }
                if owner != local && s.last_prewarmed_host != owner {
                    s.last_prewarmed_host = owner;
                    host_changed_to = Some(owner);
                }
                s.host_steam_id = owner;
            } else if lobby_id == 0 && s.host_steam_id != 0 && s.host_steam_id != s.local_steam_id {
                // Out of every room (left, or one that couldn't be reached): the game's sign-ins go
                // to this PC's own server, not to the host of a room this PC is no longer in.
                clear_session_routing(&mut s);
                s.host_steam_id = 0;
                s.host_vip = None;
            }
            s.relay_ready = relay_ready;
            s.peer_count = peer_count;
        }
        if let Some(new_host) = host_changed_to {
            std::thread::spawn(move || prewarm_remote_host(new_host));
        }
    } else if cmd_id == 0x0A && n >= 8 {
        let total_online = u16::from_le_bytes([msg[5], msg[6]]);
        let count = msg[7] as usize;
        let mut pos = 8usize;
        let mut rooms = Vec::with_capacity(count.min(24));
        for _ in 0..count {
            if pos + 20 > n {
                break;
            }
            let lobby_id = u64::from_le_bytes(msg[pos..pos + 8].try_into().unwrap_or([0; 8]));
            pos += 8;
            let owner_sid = u64::from_le_bytes(msg[pos..pos + 8].try_into().unwrap_or([0; 8]));
            pos += 8;
            let members = msg[pos];
            let max_members = msg[pos + 1];
            let mlen = msg[pos + 2] as usize;
            pos += 3;
            if pos + mlen + 1 > n {
                break;
            }
            let mode = String::from_utf8_lossy(&msg[pos..pos + mlen]).into_owned();
            pos += mlen;
            let hlen = msg[pos] as usize;
            pos += 1;
            if pos + hlen > n {
                break;
            }
            let host_name = String::from_utf8_lossy(&msg[pos..pos + hlen]).into_owned();
            pos += hlen;
            rooms.push(LobbyListing {
                lobby_id,
                owner_sid,
                members,
                max_members,
                mode,
                host_name,
            });
        }
        if let Ok(mut s) = state().lock() {
            s.total_online_players = total_online;
            s.lobbies = rooms;
            s.last_refresh = Some(Instant::now());
        }
    } else if cmd_id == 0x0E && n >= 11 {
        let ping_ms = i32::from_le_bytes(msg[5..9].try_into().unwrap_or([-1i32 as u8; 4]));
        let is_ice = msg[9] != 0;
        let mlen = (msg[10] as usize).min(n - 11);
        let mode = String::from_utf8_lossy(&msg[11..11 + mlen]).into_owned();
        // Since Dec 2026 the bridge adds the owner it's about, after the mode.
        let owner = msg.get(11 + mlen..19 + mlen).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])));
        if let Ok(mut s) = state().lock() {
            s.host_ping_ms = ping_ms;
            s.host_is_ice = is_ice;
            s.linked_host = if ping_ms >= 0 { owner } else { 0 };
            if !mode.is_empty() {
                s.room_mode = mode;
            }
        }
    } else if cmd_id == 0x0F && n >= 14 {
        // The bridge didn't join (or left) a lobby whose host has this PC's account name: this game
        // would have signed in there as the host's own account.
        let lobby = u64::from_le_bytes(msg[5..13].try_into().unwrap_or([0; 8]));
        let hlen = (msg[13] as usize).min(n - 14);
        let host = String::from_utf8_lossy(&msg[14..14 + hlen]).into_owned();
        warn!(
            "Not joining Steam SDR lobby 0x{lobby:016X}: its host is named '{host}', as this PC's account is; one of the two has to change it (F5 > Account) and restart the game"
        );
        if let Ok(mut s) = state().lock() {
            s.switch_notice = Some((
                if crate::zh() {
                    format!("没能加入房间：房主的昵称也是「{host}」，和你的一样（双方都没改默认昵称时常见）。请其中一人按 F5 →「账号」改个不同的昵称，重启游戏后再加入。")
                } else {
                    format!(
                        "Couldn't join the room: its host is also named \"{host}\", like you (common when neither of you changed the default name). One of you should pick another name in F5 > ACCOUNT, restart the game, then join again."
                    )
                },
                Instant::now(),
            ));
        }
    } else if cmd_id == 0x10 && n >= 24 {
        // The bridge left a room whose host Steam couldn't link this PC to, and hosts instead.
        let lobby = u64::from_le_bytes(msg[5..13].try_into().unwrap_or([0; 8]));
        let owner = u64::from_le_bytes(msg[13..21].try_into().unwrap_or([0; 8]));
        let (secs, relay_ok) = (msg[21], msg[22] != 0);
        warn!(
            "Steam couldn't link this PC to room 0x{lobby:016X}'s host 0x{owner:016X} in {secs} s: left the room and hosts one instead, so the game signs in on this PC's own server{}",
            if relay_ok { " (this PC's Steam network works: the host's may not)" } else { " (this PC's own Steam relay network isn't up: that's the likely cause)" }
        );
        if let Ok(mut s) = state().lock() {
            s.switch_notice = Some((
                match (relay_ok, crate::zh()) {
                    (true, true) => format!("{secs} 秒内没能和房主建立 Steam 连接，已退出该房间并改为自己开房（游戏登录本机服务器）。可能是房主那边的网络问题，可让对方加入你的房间，或稍后再按 F5 加入。"),
                    (true, false) => format!(
                        "Steam couldn't link you to the room's host within {secs} s, so you left that room and now host your own (the game signs in to this PC's server). The trouble is likely on the host's side: have them join your room, or try again later from F5."
                    ),
                    (false, true) => format!("{secs} 秒内没能和房主建立 Steam 连接，已退出该房间并改为自己开房。本机的 Steam 中继网络也没连上：请关闭代理或加速器的 TUN 模式，然后重启 Steam 和游戏。"),
                    (false, false) => format!(
                        "Steam couldn't link you to the room's host within {secs} s, so you left that room and now host your own. This PC's Steam relay network isn't up either: turn off the TUN mode of any proxy or game booster, then restart Steam and the game."
                    ),
                },
                Instant::now(),
            ));
        }
    }
    false
}

/// Runs the bridge (`grfsfix_steam_bridge.exe`) and its IPC for the rest of the game's life: starts
/// it again when it ends or stops saying HELLO (Steam not running yet: it exits at once, and is
/// tried again, less often each time, so SDR comes up once Steam does).
fn spawn_steam_bridge(game_dir: PathBuf, mode: String) {
    // All of this thread's socket work is this module's own (see `OURS`).
    OURS.with(|o| o.set(true));
    let helper_exe = game_dir.join("grfsfix_steam_bridge.exe");
    if !helper_exe.is_file() {
        warn!("steam_relay = true, but {} not found", helper_exe.display());
        return;
    }

    let Ok(ipc_sock) = UdpSocket::bind("127.0.0.1:0") else { return };
    let Ok(ipc_addr) = ipc_sock.local_addr() else { return };
    let _ = ipc_sock.set_read_timeout(Some(Duration::from_millis(50)));
    let Ok(ipc_send_sock) = ipc_sock.try_clone() else { return };
    let _ = IPC_SOCK.set(ipc_send_sock);
    if let Ok(mut s) = state().lock() {
        s.mode = mode.clone();
    }

    std::thread::sleep(BRIDGE_FIRST_DELAY);

    let pid = unsafe { GetCurrentProcessId() };
    let start_bridge = |rejoin: Option<u64>, mode: &str, room_mode: &str| -> Option<Child> {
        let mut args = vec![
            "--game-port".to_owned(),
            ipc_addr.port().to_string(),
            "--parent-pid".to_owned(),
            pid.to_string(),
            "--http-port".to_owned(),
            LOCAL_SERVER_HTTP_PORT.load(Ordering::Acquire).to_string(),
            "--room-mode".to_owned(),
            room_mode.to_owned(),
        ];
        // `--join` before `--mode`: the bridge reads them in order, and falls back on the mode if
        // the lobby is gone.
        if let Some(lobby) = rejoin {
            args.extend(["--join".to_owned(), lobby.to_string()]);
        }
        args.extend(["--mode".to_owned(), mode.to_owned()]);
        if let Some((host_user, _, _, _)) = CREDENTIALS.get() {
            let hu = host_user.trim();
            if !hu.is_empty() {
                args.extend(["--host-user".to_owned(), hu.to_owned()]);
            }
        }
        match Command::new(&helper_exe)
            .current_dir(&game_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .args(&args)
            .spawn()
        {
            Ok(child) => {
                assign_kill_on_close_job(child.id());
                let rejoining = rejoin.map(|l| format!(", rejoining lobby 0x{l:016X}")).unwrap_or_default();
                info!("Spawned Steam SDR Bridge PID={} (ipcPort={}, mode={mode}{rejoining})", child.id(), ipc_addr.port());
                Some(child)
            }
            Err(e) => {
                warn!("Failed to spawn grfsfix_steam_bridge.exe: {e}");
                None
            }
        }
    };

    let first_room = state().lock().map(|s| s.room_mode.clone()).unwrap_or_else(|_| String::from("coop"));
    let mut child = start_bridge(None, &mode, &first_room);
    let mut started_at = Instant::now();
    let mut hello_at: Option<Instant> = None;
    let mut logged_ready = false;
    let mut backoff = BRIDGE_RESTART_MIN;
    let mut next_start = child.is_none().then(|| Instant::now() + backoff);
    let mut failed_starts = 0u32;
    let mut next_check = Instant::now();
    let mut injectors = Injectors::default();
    let mut buf = vec![0u8; 65536];
    let mut target = server_target();
    // A room change whose sign-ins on this PC's server wait for the new host's link: (old, since).
    let mut cut_pending: Option<(u64, Instant)> = None;
    loop {
        if let Ok((n, src)) = ipc_sock.recv_from(&mut buf) {
            if n >= 5 && &buf[0..4] == b"GFS1" && handle_bridge_msg(&buf[..n], src, &mut injectors, &mut logged_ready) {
                hello_at = Some(Instant::now());
            }
        }

        // Each pass (not every 0.5 s): a room change cuts the game's old sign-ins at once.
        let now_target = server_target();
        if now_target != target {
            end_sign_ins(&mut injectors, target, now_target, now_target == 0 || host_linked(now_target));
            cut_pending = (now_target != 0 && !host_linked(now_target)).then(|| (target, Instant::now()));
            target = now_target;
        }
        if let Some((old, since)) = cut_pending {
            if target == 0 {
                cut_pending = None;
            } else if host_linked(target) || since.elapsed() >= LOCAL_CUT_WAIT_MAX {
                end_sign_ins(&mut injectors, old, target, true);
                cut_pending = None;
            }
        }

        let now = Instant::now();
        if now < next_check {
            continue;
        }
        next_check = now + Duration::from_millis(500);
        watch_ended(&mut injectors);
        relay_watch();
        if let Some(c) = child.as_mut() {
            let exited = match c.try_wait() {
                Ok(None) => None,
                Ok(Some(status)) => Some(status.code()),
                Err(_) => Some(None),
            };
            let quiet = match hello_at {
                Some(at) => at.elapsed() > BRIDGE_SILENCE,
                None => started_at.elapsed() > BRIDGE_FIRST_HELLO,
            };
            if exited.is_none() && !quiet {
                continue;
            }
            if hello_at.is_some() {
                // It ran: start it again soon.
                backoff = BRIDGE_RESTART_MIN;
                failed_starts = 0;
            } else {
                failed_starts += 1;
            }
            let say = failed_starts <= 3 || failed_starts % 10 == 0;
            let cpid = c.id();
            let wait = backoff.as_secs();
            match exited {
                Some(Some(2)) if say => {
                    warn!("Steam SDR Bridge PID={cpid} ended: Steam isn't running (or wouldn't sign in); trying again in {wait} s")
                }
                Some(code) if say => warn!("Steam SDR Bridge PID={cpid} ended (exit code {code:?}); starting it again in {wait} s"),
                None => {
                    warn!("Steam SDR Bridge PID={cpid} stopped answering; starting it again in {wait} s");
                    stop_child(c, "Steam SDR Bridge");
                }
                _ => {}
            }
            child = None;
            hello_at = None;
            logged_ready = false;
            mark_bridge_down();
            next_start = Some(now + backoff);
            backoff = (backoff * 2).min(BRIDGE_RESTART_MAX);
        } else if next_start.is_some_and(|at| now >= at) {
            let (rejoin, restart_mode, room_mode) = restart_plan(&mode);
            child = start_bridge(rejoin, &restart_mode, &room_mode);
            started_at = now;
            next_start = None;
            if child.is_none() {
                next_start = Some(now + backoff);
                backoff = (backoff * 2).min(BRIDGE_RESTART_MAX);
            }
        }
    }
}

fn socket_local_port(sock: usize) -> u16 {
    socket_port(sock).unwrap_or(2346)
}

/// The port socket `sock` is bound to, if Windows says.
fn socket_port(sock: usize) -> Option<u16> {
    let mut sa = SockAddrIn {
        sin_family: 0,
        sin_port: 0,
        sin_addr: [0; 4],
        sin_zero: [0; 8],
    };
    let mut slen = std::mem::size_of::<SockAddrIn>() as i32;
    (unsafe { getsockname(sock, &raw mut sa, &raw mut slen) } == 0).then(|| u16::from_be(sa.sin_port))
}

pub(crate) enum TxAction {
    PassThrough,
    Sent(i32),
    LoopbackSelf,
}

/// Where a packet the game sends goes.
pub(crate) enum Route {
    /// Not SDR's: the game's call goes on unchanged.
    PassThrough,
    /// To this PC's own virtual IP: sent to 127.0.0.1 instead.
    LoopbackSelf,
    /// For the bridge: `frame` (GFS1 0x03 and the packet) to `bridge`. `twice`: a small packet to one
    /// player, sent twice (a loss would cost a resend). `lan_too`: a broadcast, which goes on the LAN
    /// as well.
    Bridge { frame: Vec<u8>, bridge: SocketAddrV4, twice: bool, lan_too: bool },
    /// Dropped (the game is told it was sent; `bridge` finishes an overlapped send, see `peers.rs`).
    Drop { bridge: SocketAddrV4 },
}

/// Where the game's packet `payload` from socket `sock` to the address at `to_ptr` goes (`peers.rs`
/// calls this for every `sendto` and `WSASendTo`, with or without an OVERLAPPED).
pub(crate) fn route_tx(sock: usize, payload: &[u8], to_ptr: *const u8, tolen: i32) -> Route {
    if !is_enabled() || ours_now() || to_ptr.is_null() || tolen < std::mem::size_of::<SockAddrIn>() as i32 || payload.is_empty() {
        return Route::PassThrough;
    }
    // SAFETY: the game's SOCKADDR, `tolen` (at least 16) bytes.
    let dst = unsafe { to_ptr.cast::<SockAddrIn>().read_unaligned() };
    if dst.sin_family != AF_INET {
        return Route::PassThrough;
    }
    let ip = dst.sin_addr;
    let dport = u16::from_be(dst.sin_port);
    let loopback = ip == [127, 0, 0, 1];
    let is_vip = ip[0] == 10 && ip[1] == 78;
    let is_bcast = ip == [255, 255, 255, 255] || (is_vip && ip[3] == 255);
    if !loopback && !is_vip && !is_bcast {
        return Route::PassThrough;
    }
    if SIGN_IN_PORTS.contains(&dport) && !is_bcast {
        note_server_tx(sock, payload, dport);
    }

    let Ok(mut s) = state().lock() else { return Route::PassThrough };
    if is_vip && !is_bcast && s.has_local_vip && ip == s.local_vip {
        return Route::LoopbackSelf;
    }
    let joiner = s.host_steam_id != 0 && s.host_steam_id != s.local_steam_id;
    // A sign-in the game opened on this PC's own server stays there (see `pin_sign_in`); each
    // handshake is noted even before the bridge is up.
    let stays_here = loopback && SIGN_IN_PORTS.contains(&dport) && {
        let current = if joiner { s.host_steam_id } else { 0 };
        pin_sign_in(&mut s, sock, dport, payload, current) == 0
    };
    let Some(SocketAddr::V4(bridge)) = s.bridge_addr.filter(|_| s.bridge_ready) else {
        return Route::PassThrough;
    };
    // The host's own game and its server talk directly: no getsockname for those packets.
    if loopback && (!joiner || stays_here) {
        return Route::PassThrough;
    }
    let dst_steam_id = if is_bcast {
        if s.vip_to_steam.is_empty() {
            return Route::PassThrough;
        }
        0
    } else if is_vip {
        let Some(&sid) = s.vip_to_steam.get(&ip) else {
            return Route::PassThrough;
        };
        sid
    } else {
        s.host_steam_id
    };
    let sport = socket_local_port(sock);
    // A joiner's 127.0.0.1 is the host's machine: its server's ports (sign-in, relay) are sent on
    // there and leave the bridge's proxy for this PC, to 127.0.0.1:dport on that machine; the
    // answer comes back through the same proxy, from the address the game sent to (see
    // `handle_bridge_msg`). The players themselves reach each other at their 10.78.x.y only: every
    // game is told that's where it's seen (`echo_answer`). The host's game and its server do see
    // the others at 127.0.0.1:<proxy port>, and the games once reached each other there too, beside
    // their 10.78.x.y: the joiner then held two connections to the host and was kicked from the
    // session (Dec 2026). A joiner's peer-to-peer packet for anything else on the host's machine is
    // dropped, so a 127.0.0.1 address given out anyway can't open a second way; other sockets'
    // loopback (none of the game's peer-to-peer ones) stays on this PC.
    if loopback && !QUAZAL_PORTS.contains(&dport) {
        if is_game_peer_port(sport) {
            return Route::Drop { bridge };
        }
        return Route::PassThrough;
    }
    if loopback && QUAZAL_PORTS.contains(&dport) {
        s.remote_srv_ports.insert((sport, dport));
    }
    if s.game_ports.len() < 64 {
        s.game_ports.insert(sport);
    }
    drop(s);

    let seq = (TX_SEQ.fetch_add(1, Ordering::Relaxed) & !VIA_HOST_LOOPBACK) | if loopback { VIA_HOST_LOOPBACK } else { 0 };
    let mut frame = Vec::with_capacity(5 + 8 + 6 + payload.len());
    frame.extend_from_slice(b"GFS1");
    frame.push(0x03);
    frame.extend_from_slice(&dst_steam_id.to_le_bytes());
    frame.extend_from_slice(&seq.to_le_bytes());
    frame.extend_from_slice(&sport.to_le_bytes());
    frame.extend_from_slice(&dport.to_le_bytes());
    frame.extend_from_slice(payload);
    Route::Bridge {
        frame,
        bridge,
        twice: dst_steam_id != 0 && payload.len() <= 256,
        lan_too: is_bcast,
    }
}

/// Called by `peers.rs` on `sendto`, and on `WSASendTo` without an OVERLAPPED: what goes to the
/// bridge goes from this module's socket.
pub(crate) fn try_tx(sock: usize, payload: &[u8], to_ptr: *const u8, tolen: i32) -> TxAction {
    let len = i32::try_from(payload.len()).unwrap_or(i32::MAX);
    match route_tx(sock, payload, to_ptr, tolen) {
        Route::PassThrough => TxAction::PassThrough,
        Route::LoopbackSelf => TxAction::LoopbackSelf,
        Route::Drop { .. } => TxAction::Sent(len),
        Route::Bridge { frame, bridge, twice, lan_too } => {
            to_bridge(&frame, bridge);
            if twice {
                to_bridge(&frame, bridge);
            }
            if lan_too {
                TxAction::PassThrough
            } else {
                TxAction::Sent(len)
            }
        }
    }
}

/// Called by `peers.rs` once a receive is done, before the game reads the sender: a packet one of
/// the injecting sockets handed the game (see `Injectors`) gets the sender it stands for, a player's
/// 10.78.x.y:port or the host's server at 127.0.0.1:2103x, in place of that socket's address.
pub(crate) fn rewrite_rx_from(from_ptr: *mut u8, fromlen_ptr: *const i32) {
    if !is_enabled() || from_ptr.is_null() || ours_now() {
        return;
    }
    // SAFETY: the game's count of the address's bytes.
    if !fromlen_ptr.is_null() && unsafe { *fromlen_ptr } < std::mem::size_of::<SockAddrIn>() as i32 {
        return;
    }
    let at = from_ptr.cast::<SockAddrIn>();
    // SAFETY: the game's SOCKADDR the receive filled in (16 bytes for an IPv4 socket).
    let mut sa = unsafe { at.read_unaligned() };
    if sa.sin_family != AF_INET || sa.sin_addr != [127, 0, 0, 1] {
        return;
    }
    let Some((ip, port)) = inject_from().read().ok().and_then(|m| m.get(&u16::from_be(sa.sin_port)).copied()) else {
        return;
    };
    sa.sin_addr = ip;
    sa.sin_port = port.to_be();
    // SAFETY: as above.
    unsafe { at.write_unaligned(sa) };
}

/// A packet `packet` that came into the game's peer-to-peer socket: if it's a server's address
/// echo, what the game is to read instead. `sender` gives where it came from (once rewritten by
/// [`rewrite_rx_from`]), `local_port` the socket's own port.
///
/// The game asks a server where it sees it (`address_echo` in the server: the answer is the game's
/// own payload, then `udp:/address=IP;port=PORT` and a NUL) and gives that address out as its
/// own. The host's server sees every player at 127.0.0.1: its own game directly, the others
/// through its bridge's proxy for each. The games gave those 127.0.0.1 addresses out beside their
/// 10.78.x.y, reached each other both ways, and a joiner holding two connections to the host was
/// kicked from the session within seconds (Dec 2026). Told it's seen at this PC's 10.78.x.y and
/// its socket's own port, every game gives out the one address every player reaches over SDR
/// (`route_tx` drops a joiner's peer-to-peer packets for the host's 127.0.0.1). An answer naming a
/// server port (the relay's URL: the server's relay carries this game) is left as it is.
///
/// Until the bridge has given this PC its virtual IP, the answer becomes one zero byte, which the
/// game drops and asks again; after [`ECHO_WAITS_FOR_VIP`] it's left as it is.
pub(crate) fn echo_answer(
    packet: &[u8],
    sender: impl FnOnce() -> Option<SocketAddrV4>,
    local_port: impl FnOnce() -> Option<u16>,
) -> Option<Vec<u8>> {
    if !is_enabled() {
        return None;
    }
    let (payload, seen) = echo_parts(packet)?;
    if QUAZAL_PORTS.contains(&seen.port()) {
        return None;
    }
    let sender = sender()?;
    let ip = sender.ip().octets();
    if !QUAZAL_PORTS.contains(&sender.port()) || !(ip == [127, 0, 0, 1] || (ip[0] == 10 && ip[1] == 78)) {
        return None;
    }
    let port = local_port()?;
    let Some(vip) = local_vip() else {
        if STARTED.get().is_none_or(|at| at.elapsed() >= ECHO_WAITS_FOR_VIP) {
            return None;
        }
        if ECHOES.fetch_add(1, Ordering::Relaxed) < 8 {
            info!("Steam SDR: address echo {seen} from {sender} held back: no virtual IP from the bridge yet");
        }
        return Some(vec![0]);
    };
    let given = SocketAddrV4::new(vip, port);
    if seen == given {
        return None;
    }
    if ECHOES.fetch_add(1, Ordering::Relaxed) < 8 {
        info!("Steam SDR: address echo {seen} from {sender} given to the game as {given}");
    }
    let mut answer = payload.to_vec();
    answer.extend_from_slice(format!("udp:/address={vip};port={port}\0").as_bytes());
    Some(answer)
}

/// An address echo's answer split into the game's own payload and the address after it.
fn echo_parts(packet: &[u8]) -> Option<(&[u8], SocketAddrV4)> {
    const TAG: &[u8] = b"udp:/address=";
    let body = packet.strip_suffix(b"\0")?;
    let at = body.windows(TAG.len()).rposition(|w| w == TAG)?;
    let (ip, port) = std::str::from_utf8(&body[at + TAG.len()..]).ok()?.split_once(";port=")?;
    Some((&packet[..at], SocketAddrV4::new(ip.parse().ok()?, port.parse().ok()?)))
}

fn connect_detour(sock: usize, name: *const SockAddrIn, namelen: i32) -> i32 {
    if !name.is_null() && namelen >= std::mem::size_of::<SockAddrIn>() as i32 {
        let sa = unsafe { &*name };
        if sa.sin_family == AF_INET {
            let ip = sa.sin_addr;
            let port = u16::from_be(sa.sin_port);

            if ip == [127, 0, 0, 1] && port == 80 {
                if let Some((_, target_port)) = redirect_online_config() {
                    let mut rewritten = *sa;
                    rewritten.sin_port = target_port.to_be();
                    return unsafe { HookConnect.call(sock, &raw const rewritten, namelen) };
                }
            }

            if !is_enabled() && port == 80 && ip != [127, 0, 0, 1] {
                static REMOTE_HTTP_EP: OnceLock<Option<([u8; 4], u16)>> = OnceLock::new();
                if let Some((srv_ip, srv_port)) = *REMOTE_HTTP_EP.get_or_init(|| {
                    use std::net::ToSocketAddrs;
                    let (_, _, _, srv) = CREDENTIALS.get()?;
                    let (host, p) = crosscom_client_common::http::address(srv.as_deref()?);
                    if p == 80 {
                        return None;
                    }
                    let v4 = (host.as_str(), p).to_socket_addrs().ok()?.find_map(|a| match a {
                        SocketAddr::V4(v4) => Some(v4.ip().octets()),
                        SocketAddr::V6(_) => None,
                    })?;
                    Some((v4, p))
                }) {
                    if ip == srv_ip {
                        let mut rewritten = *sa;
                        rewritten.sin_port = srv_port.to_be();
                        return unsafe { HookConnect.call(sock, &raw const rewritten, namelen) };
                    }
                }
            }

            if ip[0] == 216 && ip[1] == 98 && HAS_SERVER_CFG.load(Ordering::Acquire) {
                unsafe { WSASetLastError(WSAECONNREFUSED) };
                return SOCKET_ERROR;
            }
        }
    }
    unsafe { HookConnect.call(sock, name, namelen) }
}

fn boost_game_udp_buffers(sock: usize) {
    let sz = UDP_SOCK_BUF_BYTES;
    unsafe {
        let _ = setsockopt(sock, SOL_SOCKET, SO_RCVBUF, (&raw const sz).cast(), 4);
        let _ = setsockopt(sock, SOL_SOCKET, SO_SNDBUF, (&raw const sz).cast(), 4);
    }
}

/// No WSAECONNRESET / WSAENETRESET on the game's peer socket for an ICMP unreachable that an earlier
/// send drew (a probe of an address with nothing behind it): one would fail the game's next
/// receive, or the overlapped one under way.
fn quiet_udp_resets(sock: usize) {
    let off: u32 = 0;
    let mut returned = 0u32;
    for code in [SIO_UDP_CONNRESET, SIO_UDP_NETRESET] {
        // SAFETY: a 4-byte BOOL in, nothing out, no OVERLAPPED.
        unsafe {
            WSAIoctl(
                sock,
                code,
                (&raw const off).cast(),
                4,
                std::ptr::null_mut(),
                0,
                &raw mut returned,
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
    }
}

fn bind_detour(sock: usize, name: *const SockAddrIn, namelen: i32) -> i32 {
    let mut is_game_peer = false;
    let mut rewritten_opt: Option<SockAddrIn> = None;

    if !name.is_null() && namelen >= std::mem::size_of::<SockAddrIn>() as i32 {
        // SAFETY: the game's SOCKADDR, `namelen` (at least 16) bytes.
        let sa = unsafe { name.read_unaligned() };
        if sa.sin_family == AF_INET {
            is_game_peer = is_game_peer_port(u16::from_be(sa.sin_port));
            if is_enabled() && sa.sin_addr[0] == 10 && sa.sin_addr[1] == 78 {
                if let Some(vip) = local_vip() {
                    if sa.sin_addr == vip.octets() {
                        let mut rewritten = sa;
                        rewritten.sin_addr = [0, 0, 0, 0]; // INADDR_ANY so bind succeeds on host
                        rewritten_opt = Some(rewritten);
                    }
                }
            }
        }
    }

    let rc = if let Some(rewritten) = rewritten_opt {
        unsafe { HookBind.call(sock, &raw const rewritten, namelen) }
    } else {
        unsafe { HookBind.call(sock, name, namelen) }
    };

    if rc == 0 {
        let err = unsafe { GetLastError() };
        // The helpers (crosscom-server, the bridge) are started inheriting every inheritable handle,
        // and a socket one inherits keeps its port after the game closes it: the game's next bind
        // there fails, and it moves on (a Windows run played on 2347). Sockets bound here aren't
        // handed down.
        // SAFETY: a socket is a handle; one that isn't (a layered provider's) just fails.
        unsafe { SetHandleInformation(sock as *mut c_void, HANDLE_FLAG_INHERIT, 0) };
        if is_game_peer {
            boost_game_udp_buffers(sock);
            quiet_udp_resets(sock);
        }
        unsafe { SetLastError(err) };
    }
    rc
}

// Synthetic IP_ADAPTER_ADDRESSES_LH prepend block (32-bit x86 WinSDK exact offsets)
const SYNTH_ADDR_ALIGNED: usize = 512;
const OFF_AA_LEN: usize = 0;
const OFF_AA_IFINDEX: usize = 4;
const OFF_AA_NEXT: usize = 8;
const OFF_AA_NAME: usize = 12;
const OFF_AA_UNICAST: usize = 16;
const OFF_AA_IFTYPE: usize = 64;
const OFF_AA_OPER: usize = 68;
const AA_STRUCT_SIZE: u32 = 376;

const OFF_UA_FLAGS: usize = 4;
const OFF_UA_NEXT: usize = 8;
const OFF_UA_ADDR_PTR: usize = 12;
const OFF_UA_ADDR_LEN: usize = 16;
const OFF_UA_PREFIX: usize = 44;
const UA_STRUCT_SIZE: u32 = 48;

const SIO_GET_INTERFACE_LIST: u32 = 0x4004_747F;
const INTERFACE_INFO_SIZE: usize = 76;

#[allow(clippy::too_many_arguments)]
fn wsa_ioctl_detour(
    sock: usize,
    io_ctrl_code: u32,
    in_buf: *const c_void,
    in_buf_len: u32,
    out_buf: *mut u8,
    out_buf_len: u32,
    bytes_returned: *mut u32,
    overlapped: *mut c_void,
    completion: *const c_void,
) -> i32 {
    let rc = unsafe {
        HookWsaIoctl.call(
            sock,
            io_ctrl_code,
            in_buf,
            in_buf_len,
            out_buf,
            out_buf_len,
            bytes_returned,
            overlapped,
            completion,
        )
    };
    if rc == 0 && io_ctrl_code == SIO_GET_INTERFACE_LIST && !out_buf.is_null() && !bytes_returned.is_null() {
        if let Some(vip) = local_vip() {
            let err_saved = unsafe { GetLastError() };
            let ret_bytes = unsafe { *bytes_returned } as usize;
            let cap = out_buf_len as usize;
            if cap >= INTERFACE_INFO_SIZE {
                let existing_count = (ret_bytes / INTERFACE_INFO_SIZE).min((cap - INTERFACE_INFO_SIZE) / INTERFACE_INFO_SIZE);
                unsafe {
                    if existing_count > 0 {
                        std::ptr::copy(
                            out_buf,
                            out_buf.add(INTERFACE_INFO_SIZE),
                            existing_count * INTERFACE_INFO_SIZE,
                        );
                    }
                    std::ptr::write_bytes(out_buf, 0, INTERFACE_INFO_SIZE);
                    let base = out_buf as usize;
                    // iiFlags = IFF_UP | IFF_BROADCAST | IFF_MULTICAST = 0x13
                    *(base as *mut u32) = 0x13;
                    let addr = SockAddrIn {
                        sin_family: AF_INET,
                        sin_port: 0,
                        sin_addr: vip.octets(),
                        sin_zero: [0; 8],
                    };
                    let bcast = SockAddrIn {
                        sin_family: AF_INET,
                        sin_port: 0,
                        sin_addr: [vip.octets()[0], vip.octets()[1], 255, 255],
                        sin_zero: [0; 8],
                    };
                    let mask = SockAddrIn {
                        sin_family: AF_INET,
                        sin_port: 0,
                        sin_addr: [255, 255, 0, 0],
                        sin_zero: [0; 8],
                    };
                    std::ptr::copy_nonoverlapping((&raw const addr).cast::<u8>(), (base + 4) as *mut u8, 16);
                    std::ptr::copy_nonoverlapping((&raw const bcast).cast::<u8>(), (base + 28) as *mut u8, 16);
                    std::ptr::copy_nonoverlapping((&raw const mask).cast::<u8>(), (base + 52) as *mut u8, 16);
                    *bytes_returned = ((existing_count + 1) * INTERFACE_INFO_SIZE) as u32;
                }
            }
            unsafe { SetLastError(err_saved) };
        }
    }
    rc
}

fn get_adapters_addresses_detour(
    family: u32,
    flags: u32,
    reserved: *mut c_void,
    adapter_addresses: *mut u8,
    size_pointer: *mut u32,
) -> u32 {
    let Some(vip) = (family == 0 || family == AF_INET_U32).then(local_vip).flatten() else {
        return unsafe { HookGetAdaptersAddresses.call(family, flags, reserved, adapter_addresses, size_pointer) };
    };
    if size_pointer.is_null() {
        return unsafe { HookGetAdaptersAddresses.call(family, flags, reserved, adapter_addresses, size_pointer) };
    }
    let err_saved = unsafe { GetLastError() };
    let cap = unsafe { *size_pointer } as usize;
    if adapter_addresses.is_null() || cap < SYNTH_ADDR_ALIGNED + 376 {
        let rc = unsafe { HookGetAdaptersAddresses.call(family, flags, reserved, adapter_addresses, size_pointer) };
        unsafe { *size_pointer = (*size_pointer).saturating_add(SYNTH_ADDR_ALIGNED as u32) };
        if rc == ERROR_SUCCESS {
            return ERROR_BUFFER_OVERFLOW;
        }
        return rc;
    }

    let mut rem = (cap - SYNTH_ADDR_ALIGNED) as u32;
    let real_buf = unsafe { adapter_addresses.add(SYNTH_ADDR_ALIGNED) };
    let rc = unsafe { HookGetAdaptersAddresses.call(family, flags, reserved, real_buf, &raw mut rem) };
    unsafe { *size_pointer = rem.saturating_add(SYNTH_ADDR_ALIGNED as u32) };
    if rc != ERROR_SUCCESS {
        return rc;
    }

    // Write synthetic Ethernet adapter + unicast entry at adapter_addresses[0..512]
    unsafe {
        std::ptr::write_bytes(adapter_addresses, 0, SYNTH_ADDR_ALIGNED);
        let aa = adapter_addresses as usize;
        let ua = aa + 384; // 376..384 pad, 384..432 IP_ADAPTER_UNICAST_ADDRESS_LH
        let sa = aa + 432; // 432..448 SOCKADDR_IN
        let nm = aa + 448; // 448..464 "GRFS-SDR\0"
        let wnm = aa + 464; // 464..496 L"GRFS-SDR\0"
        let wempty = aa + 496; // 496..498 L"\0"

        let name_bytes = b"GRFS-SDR\0";
        std::ptr::copy_nonoverlapping(name_bytes.as_ptr(), nm as *mut u8, name_bytes.len());
        let wname_bytes: [u16; 9] = [b'G' as u16, b'R' as u16, b'F' as u16, b'S' as u16, b'-' as u16, b'S' as u16, b'D' as u16, b'R' as u16, 0];
        std::ptr::copy_nonoverlapping(wname_bytes.as_ptr(), wnm as *mut u16, wname_bytes.len());

        let sin = SockAddrIn {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: vip.octets(),
            sin_zero: [0; 8],
        };
        std::ptr::copy_nonoverlapping((&raw const sin).cast::<u8>(), sa as *mut u8, std::mem::size_of::<SockAddrIn>());

        *(ua as *mut u32) = UA_STRUCT_SIZE;
        *((ua + OFF_UA_FLAGS) as *mut u32) = 0;
        *((ua + OFF_UA_NEXT) as *mut usize) = 0;
        *((ua + OFF_UA_ADDR_PTR) as *mut usize) = sa;
        *((ua + OFF_UA_ADDR_LEN) as *mut i32) = std::mem::size_of::<SockAddrIn>() as i32;
        *((ua + OFF_UA_PREFIX) as *mut u8) = 16;

        *((aa + OFF_AA_LEN) as *mut u32) = AA_STRUCT_SIZE;
        *((aa + OFF_AA_IFINDEX) as *mut u32) = 99;
        *((aa + OFF_AA_NEXT) as *mut usize) = if rem > 0 { real_buf as usize } else { 0 };
        *((aa + OFF_AA_NAME) as *mut usize) = nm;
        *((aa + OFF_AA_UNICAST) as *mut usize) = ua;
        *((aa + 32) as *mut usize) = wempty; // DnsSuffix
        *((aa + 36) as *mut usize) = wnm; // Description
        *((aa + 40) as *mut usize) = wnm; // FriendlyName
        *((aa + OFF_AA_IFTYPE) as *mut u32) = 6; // IF_TYPE_ETHERNET_CSMACD
        *((aa + OFF_AA_OPER) as *mut u32) = 1; // IfOperStatusUp
        SetLastError(err_saved);
    }
    ERROR_SUCCESS
}

// Synthetic IP_ADAPTER_INFO prepend block (32-bit x86 WinSDK exact size = 648 bytes)
const SYNTH_INFO_SIZE: usize = 648;
const OFF_AI_NEXT: usize = 0;
const OFF_AI_NAME: usize = 8;
const OFF_AI_DESC: usize = 268;
const OFF_AI_TYPE: usize = 416;
const OFF_AI_IPLIST: usize = 428; // IP_ADDR_STRING: Next(4), IpAddress(16), IpMask(16), Context(4)

fn get_adapters_info_detour(adapter_info: *mut u8, size_pointer: *mut u32) -> u32 {
    let Some(vip) = local_vip() else {
        return unsafe { HookGetAdaptersInfo.call(adapter_info, size_pointer) };
    };
    if size_pointer.is_null() {
        return unsafe { HookGetAdaptersInfo.call(adapter_info, size_pointer) };
    }
    let cap = unsafe { *size_pointer } as usize;
    if adapter_info.is_null() || cap < SYNTH_INFO_SIZE + 648 {
        let rc = unsafe { HookGetAdaptersInfo.call(adapter_info, size_pointer) };
        unsafe { *size_pointer = (*size_pointer).saturating_add(SYNTH_INFO_SIZE as u32) };
        if rc == ERROR_SUCCESS {
            return ERROR_BUFFER_OVERFLOW;
        }
        return rc;
    }

    let mut rem = (cap - SYNTH_INFO_SIZE) as u32;
    let real_buf = unsafe { adapter_info.add(SYNTH_INFO_SIZE) };
    let rc = unsafe { HookGetAdaptersInfo.call(real_buf, &raw mut rem) };
    unsafe { *size_pointer = rem.saturating_add(SYNTH_INFO_SIZE as u32) };
    if rc != ERROR_SUCCESS {
        return rc;
    }

    unsafe {
        std::ptr::write_bytes(adapter_info, 0, SYNTH_INFO_SIZE);
        let base = adapter_info as usize;
        *((base + OFF_AI_NEXT) as *mut usize) = if rem > 0 { real_buf as usize } else { 0 };
        let nm = b"GRFS-SDR\0";
        std::ptr::copy_nonoverlapping(nm.as_ptr(), (base + OFF_AI_NAME) as *mut u8, nm.len());
        let desc = b"Steam SDR Virtual Adapter\0";
        std::ptr::copy_nonoverlapping(desc.as_ptr(), (base + OFF_AI_DESC) as *mut u8, desc.len());
        *((base + OFF_AI_TYPE) as *mut u32) = 6; // MIB_IF_TYPE_ETHERNET

        let ip_str = format!("{}.{}.{}.{}\0", vip.octets()[0], vip.octets()[1], vip.octets()[2], vip.octets()[3]);
        let mask_str = b"255.255.0.0\0";
        let list_base = base + OFF_AI_IPLIST;
        std::ptr::copy_nonoverlapping(ip_str.as_ptr(), (list_base + 4) as *mut u8, ip_str.len().min(15));
        std::ptr::copy_nonoverlapping(mask_str.as_ptr(), (list_base + 20) as *mut u8, mask_str.len());
    }
    ERROR_SUCCESS
}

fn install_hooks() {
    unsafe {
        let ws2 = GetModuleHandleA(c"ws2_32.dll".as_ptr().cast());
        if !ws2.is_null() {
            let p = GetProcAddress(ws2, c"connect".as_ptr().cast());
            if !p.is_null() {
                let f: ConnectFn = std::mem::transmute(p);
                if let Err(e) = HookConnect.initialize(f, connect_detour).and_then(|h| h.enable()) {
                    warn!("steam_sdr: couldn't hook connect: {e}");
                }
            }
            let p = GetProcAddress(ws2, c"bind".as_ptr().cast());
            if !p.is_null() {
                let f: BindFn = std::mem::transmute(p);
                if let Err(e) = HookBind.initialize(f, bind_detour).and_then(|h| h.enable()) {
                    warn!("steam_sdr: couldn't hook bind: {e}");
                }
            }
            if is_enabled() {
                let p = GetProcAddress(ws2, c"WSAIoctl".as_ptr().cast());
                if !p.is_null() {
                    let f: WsaIoctlFn = std::mem::transmute(p);
                    if let Err(e) = HookWsaIoctl.initialize(f, wsa_ioctl_detour).and_then(|h| h.enable()) {
                        warn!("steam_sdr: couldn't hook WSAIoctl: {e}");
                    }
                }
            }
        }
    }
}

/// Hooks iphlpapi's adapter lists, which then show the virtual IP. On the SDR thread, not in
/// DllMain: loading iphlpapi.dll there (under the loader lock) can deadlock. Nothing is lost
/// meanwhile: the lists have no virtual IP to show until the bridge's HELLO.
fn install_adapter_hooks() {
    unsafe {
        if is_enabled() {
            let mut iphlp = GetModuleHandleA(c"iphlpapi.dll".as_ptr().cast());
            if iphlp.is_null() {
                iphlp = LoadLibraryA(c"iphlpapi.dll".as_ptr().cast());
            }
            if !iphlp.is_null() {
                let p = GetProcAddress(iphlp, c"GetAdaptersAddresses".as_ptr().cast());
                if !p.is_null() {
                    let f: GetAdaptersAddressesFn = std::mem::transmute(p);
                    if let Err(e) = HookGetAdaptersAddresses
                        .initialize(f, get_adapters_addresses_detour)
                        .and_then(|h| h.enable())
                    {
                        warn!("steam_sdr: couldn't hook GetAdaptersAddresses: {e}");
                    }
                }
                let p = GetProcAddress(iphlp, c"GetAdaptersInfo".as_ptr().cast());
                if !p.is_null() {
                    let f: GetAdaptersInfoFn = std::mem::transmute(p);
                    if let Err(e) = HookGetAdaptersInfo
                        .initialize(f, get_adapters_info_detour)
                        .and_then(|h| h.enable())
                    {
                        warn!("steam_sdr: couldn't hook GetAdaptersInfo: {e}");
                    }
                }
            }
        }
    }
}

pub(crate) fn start(game_dir: PathBuf, config: &Config) {
    let server = config.server.clone().filter(|s| !s.trim().is_empty());
    HAS_SERVER_CFG.store(server.is_some(), Ordering::Release);
    STEAM_ENABLED.store(config.steam_relay, Ordering::Release);
    STARTED.get_or_init(Instant::now);

    let local_port = server.as_deref().and_then(is_loopback_server);
    let start_local = (config.auto_local_server && local_port.is_some()) || config.steam_relay;
    AUTO_LOCAL_SERVER.store(start_local, Ordering::Release);
    if let Some(lp) = local_port {
        LOCAL_SERVER_HTTP_PORT.store(lp, Ordering::Release);
    }

    let _ = CREDENTIALS.set((
        config.username.clone(),
        config.password.clone(),
        game_dir.clone(),
        server.clone(),
    ));

    install_hooks();

    if start_local {
        let dir_srv = game_dir.clone();
        let u = config.username.clone();
        let p = config.password.clone();
        let port = LOCAL_SERVER_HTTP_PORT.load(Ordering::Acquire);
        std::thread::Builder::new()
            .name("crosscom-local-srv".into())
            .spawn(move || spawn_local_crosscom_server(dir_srv, u, p, port))
            .ok();
    }

    if config.steam_relay {
        let mode = match config.steam_lobby_mode.trim().to_ascii_lowercase().as_str() {
            "host" => "host",
            "join" => "join",
            _ => "auto",
        }
        .to_owned();
        let dir_sdr = game_dir;
        std::thread::Builder::new()
            .name("crosscom-steam-sdr".into())
            .spawn(move || {
                // Fresh numbers each run: a peer's duplicate filter still holds the last run's, and
                // an OnlineConfig answer can't be guessed.
                TX_SEQ.store(random_u32() as u16, Ordering::Relaxed);
                HTTP_REQ_SEQ.store(random_u32(), Ordering::Relaxed);
                // Here, not in DllMain (under the loader lock): the router's socket starts Winsock,
                // the adapter hooks may load iphlpapi.dll. `redirect_online_config` waits for the
                // router's port.
                start_smart_http_router();
                install_adapter_hooks();
                spawn_steam_bridge(dir_sdr, mode);
            })
            .ok();
    }
}
