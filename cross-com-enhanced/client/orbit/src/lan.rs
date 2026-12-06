//! Zero-config Offline LAN Multiplayer discovery & status helper.
//!
//! When `steam_relay = false` and `auto_local_server = true`, this PC acts as an
//! offline LAN Host (`crosscom-server.exe` with `lan_auto_register = true`) and
//! broadcasts a lightweight UDP beacon on port `21089` so any other PC on the same
//! LAN/Wi-Fi/VPN can discover and one-click join without Steam or manual IP entry.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crosscom_client_common::Config;
use log::{info, warn};

pub(crate) const LAN_DISCOVERY_PORT: u16 = 21089;
const MAGIC_BEACON: &[u8; 9] = b"GRFS_LAN1";
const MAGIC_PROBE: &[u8; 9] = b"GRFS_LANQ";
const BEACON_INTERVAL: Duration = Duration::from_millis(1500);
const HOST_TTL: Duration = Duration::from_secs(7);

#[derive(Clone, Debug)]
pub(crate) struct LanHost {
    pub ip: Ipv4Addr,
    pub port: u16,
    pub host_name: String,
    pub mode: String,
    pub players: u8,
    pub is_self: bool,
    pub last_seen: Instant,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LanStatus {
    pub local_lan_ip: Option<Ipv4Addr>,
    pub local_http_port: u16,
    pub is_lan_host: bool,
    pub is_lan_client: bool,
    #[allow(dead_code)]
    pub target_server: Option<String>,
    pub hosts: Vec<LanHost>,
}

struct LanState {
    local_lan_ip: Option<Ipv4Addr>,
    local_http_port: u16,
    host_name: String,
    mode_tag: String,
    is_lan_host: bool,
    is_lan_client: bool,
    target_server: Option<String>,
    hosts: HashMap<(Ipv4Addr, u16), LanHost>,
    sock: Option<UdpSocket>,
}

static STATE: OnceLock<Mutex<LanState>> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);

fn state() -> &'static Mutex<LanState> {
    STATE.get_or_init(|| {
        Mutex::new(LanState {
            local_lan_ip: None,
            local_http_port: 21080,
            host_name: String::from("Ghost"),
            mode_tag: String::from("coop"),
            is_lan_host: false,
            is_lan_client: false,
            target_server: None,
            hosts: HashMap::new(),
            sock: None,
        })
    })
}

fn is_loopback_host(server: &str) -> bool {
    let (h, _) = crosscom_client_common::http::address(server);
    h == "127.0.0.1" || h.eq_ignore_ascii_case("localhost")
}

fn is_lan_address(server: &str) -> bool {
    let (h, port) = crosscom_client_common::http::address(server);
    if let Ok(ip) = h.parse::<Ipv4Addr>() {
        let [a, b, ..] = ip.octets();
        ip.is_private()
            || ip.is_link_local()
            || (a == 100 && (64..128).contains(&b))
            || a == 25 // Hamachi
            || a == 26 // Radmin VPN
            || port == 21080
    } else {
        port == 21080
    }
}

/// RFC 2544's benchmark range, 198.18.0.0/15, where Clash / mihomo / sing-box / Surge put their TUN
/// adapter. With such a proxy's TUN mode on, the default route goes into that adapter, so every
/// probe below "finds" 198.18.0.1, an address no other PC on the LAN can reach this one at.
fn is_proxy_tun(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 198 && (b & 0xfe) == 18
}

fn usable_lan_ip(ip: Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && !is_proxy_tun(ip)
}

/// Detects this machine's best non-loopback LAN/VPN IPv4 address without sending any packets.
pub(crate) fn detect_local_lan_ip(peer_address: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    if let Some(ip) = peer_address.filter(|ip| !ip.is_loopback() && !ip.is_unspecified()) {
        return Some(ip);
    }
    let probes = [
        Ipv4Addr::new(192, 168, 255, 254),
        Ipv4Addr::new(10, 255, 255, 254),
        Ipv4Addr::new(172, 16, 255, 254),
        Ipv4Addr::new(1, 1, 1, 1),
    ];
    for target in probes {
        if let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
            if sock.connect(SocketAddrV4::new(target, 9)).is_ok() {
                if let Ok(SocketAddr::V4(local)) = sock.local_addr() {
                    let ip = *local.ip();
                    if usable_lan_ip(ip) {
                        return Some(ip);
                    }
                }
            }
        }
    }
    // The routes lead into a proxy's TUN adapter, or nowhere (a LAN without a router): take the
    // address of the network adapter itself.
    best_adapter_ip()
}

/// An IPv4 address of one of this PC's adapters that are up (not the loopback, nor Steam SDR's
/// stand-in adapter from steam_sdr.rs, which isn't on any LAN).
struct AdapterAddress {
    ip: Ipv4Addr,
    /// The length of its network's prefix (8 for Radmin VPN's 26.0.0.0/8).
    prefix: u8,
    /// Whether its adapter has a default gateway.
    gateway: bool,
    metric: u32,
}

fn adapter_addresses() -> Vec<AdapterAddress> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    let mut out = Vec::new();
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    let mut buf: Vec<u64> = Vec::new(); // u64: the list needs 8-byte alignment
    let mut listed = false;
    for _ in 0..4 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        match unsafe { GetAdaptersAddresses(u32::from(AF_INET), flags, std::ptr::null(), first, &raw mut size) } {
            ERROR_SUCCESS => {
                listed = true;
                break;
            }
            ERROR_BUFFER_OVERFLOW => {}
            _ => return out,
        }
    }
    if !listed {
        return out;
    }

    let mut adapter = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !adapter.is_null() {
        let a = unsafe { &*adapter };
        adapter = a.Next;
        let sdr = !a.AdapterName.is_null()
            && unsafe { std::ffi::CStr::from_ptr(a.AdapterName.cast()) }.to_bytes() == b"GRFS-SDR";
        if a.OperStatus != IfOperStatusUp || a.IfType == IF_TYPE_SOFTWARE_LOOPBACK || sdr {
            continue;
        }
        let gateway = !a.FirstGatewayAddress.is_null();
        let mut unicast = a.FirstUnicastAddress;
        while !unicast.is_null() {
            let u = unsafe { &*unicast };
            unicast = u.Next;
            let sa = u.Address.lpSockaddr.cast::<u8>();
            if sa.is_null() || u.Address.iSockaddrLength < 8 {
                continue;
            }
            // SOCKADDR_IN: family (2 bytes, little-endian), port (2), address (4).
            let b = unsafe { std::slice::from_raw_parts(sa, 8) };
            if u16::from_le_bytes([b[0], b[1]]) != AF_INET {
                continue;
            }
            let ip = Ipv4Addr::new(b[4], b[5], b[6], b[7]);
            if usable_lan_ip(ip) {
                out.push(AdapterAddress { ip, prefix: u.OnLinkPrefixLength, gateway, metric: a.Ipv4Metric });
            }
        }
    }
    out
}

/// The IPv4 address of this PC's adapter on the local network: of the adapters that are up, one
/// with a default gateway (the Wi-Fi or Ethernet that has the router; a TUN, VMware, Hyper-V or
/// WSL adapter has none) and a private address first, 192.168.x.x before 10.x and 172.16-31.x,
/// then the lowest route metric.
fn best_adapter_ip() -> Option<Ipv4Addr> {
    let class = |ip: Ipv4Addr| match ip.octets() {
        [192, 168, ..] => 3u8,
        [10, ..] => 2,
        [172, b, ..] if (16..32).contains(&b) => 1,
        _ => 0,
    };
    // Reversed: max_by_key keeps the last of equals, and the first adapter listed should win.
    adapter_addresses()
        .into_iter()
        .rev()
        .max_by_key(|a| (a.gateway, a.ip.is_private(), class(a.ip), std::cmp::Reverse(a.metric)))
        .map(|a| a.ip)
}

/// The directed broadcast address of `ip`'s network, `prefix` bits long; None for a /30 or
/// longer (no room for other PCs) or a prefix shorter than /8.
fn directed_broadcast(ip: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    if !(8..=29).contains(&prefix) {
        return None;
    }
    let mask = u32::MAX << (32 - u32::from(prefix));
    Some(Ipv4Addr::from((u32::from(ip) & mask) | !mask))
}

/// Where probes and beacons go: 255.255.255.255, which Windows puts out on one adapter only, then
/// the directed broadcast of each network this PC is on, so a VPN for LAN play (Radmin VPN's
/// 26.0.0.0/8, Hamachi's 25.0.0.0/8, ZeroTier) hears them as well as the Wi-Fi or Ethernet.
/// The adapters are read again every 10 s, so a VPN joined later counts too.
fn broadcast_targets(local_ip: Option<Ipv4Addr>) -> Vec<Ipv4Addr> {
    static ADAPTERS: Mutex<Option<(Instant, Vec<Ipv4Addr>)>> = Mutex::new(None);
    let mut out = vec![Ipv4Addr::BROADCAST];
    let mut add = |t: Ipv4Addr| {
        if !out.contains(&t) {
            out.push(t);
        }
    };
    if let Some(ip) = local_ip {
        let [a, b, c, _] = ip.octets();
        add(Ipv4Addr::new(a, b, c, 255));
    }
    let mut cached = ADAPTERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if cached.as_ref().is_none_or(|(read, _)| read.elapsed() > Duration::from_secs(10)) {
        let targets = adapter_addresses().iter().filter_map(|a| directed_broadcast(a.ip, a.prefix)).collect();
        *cached = Some((Instant::now(), targets));
    }
    if let Some((_, targets)) = cached.as_ref() {
        for &t in targets {
            add(t);
        }
    }
    out
}

fn build_beacon_packet(port: u16, players: u8, mode: &str, host_name: &str) -> Vec<u8> {
    let mb = mode.as_bytes();
    let hb = host_name.as_bytes();
    let mlen = mb.len().min(32);
    let hlen = hb.len().min(48);
    let mut pkt = Vec::with_capacity(14 + mlen + hlen);
    pkt.extend_from_slice(MAGIC_BEACON);
    pkt.extend_from_slice(&port.to_le_bytes());
    pkt.push(players);
    pkt.push(mlen as u8);
    pkt.extend_from_slice(&mb[..mlen]);
    pkt.push(hlen as u8);
    pkt.extend_from_slice(&hb[..hlen]);
    pkt.extend_from_slice(&instance_tag());
    pkt
}

/// Ends this process's beacons, so it knows its own when one comes back from another of its
/// addresses (two adapters on one network, a TUN, a VPN). Older builds ignore the extra bytes.
fn instance_tag() -> [u8; 8] {
    static TAG: OnceLock<[u8; 8]> = OnceLock::new();
    *TAG.get_or_init(|| {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        (t ^ (u64::from(std::process::id()) << 32)).to_le_bytes()
    })
}

fn parse_beacon_packet(buf: &[u8]) -> Option<(u16, u8, String, String)> {
    if buf.len() < 14 || &buf[0..9] != MAGIC_BEACON {
        return None;
    }
    let port = u16::from_le_bytes([buf[9], buf[10]]);
    let players = buf[11];
    let mlen = buf[12] as usize;
    let pos = 13usize;
    if pos + mlen + 1 > buf.len() {
        return None;
    }
    let mode = String::from_utf8_lossy(&buf[pos..pos + mlen]).into_owned();
    let hlen = buf[pos + mlen] as usize;
    let hstart = pos + mlen + 1;
    if hstart + hlen > buf.len() {
        return None;
    }
    let host_name = String::from_utf8_lossy(&buf[hstart..hstart + hlen]).into_owned();
    Some((port, players, mode, host_name))
}

fn send_probe_on(sock: &UdpSocket, local_ip: Option<Ipv4Addr>) {
    for target in broadcast_targets(local_ip) {
        let _ = sock.send_to(MAGIC_PROBE, SocketAddrV4::new(target, LAN_DISCOVERY_PORT));
    }
}

fn send_beacon_on(sock: &UdpSocket, pkt: &[u8], local_ip: Option<Ipv4Addr>) {
    for target in broadcast_targets(local_ip) {
        let _ = sock.send_to(pkt, SocketAddrV4::new(target, LAN_DISCOVERY_PORT));
    }
}

#[cfg(windows)]
fn bind_discovery_socket() -> Option<UdpSocket> {
    use std::os::windows::io::FromRawSocket;

    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn socket(af: i32, sock_type: i32, protocol: i32) -> usize;
        fn setsockopt(s: usize, level: i32, optname: i32, optval: *const std::ffi::c_char, optlen: i32) -> i32;
        fn bind(s: usize, name: *const u8, namelen: i32) -> i32;
        fn closesocket(s: usize) -> i32;
    }

    const AF_INET: i32 = 2;
    const SOCK_DGRAM: i32 = 2;
    const IPPROTO_UDP: i32 = 17;
    const SOL_SOCKET: i32 = 0xFFFF;
    const SO_REUSEADDR: i32 = 0x0004;
    const INVALID_SOCKET: usize = usize::MAX;

    #[repr(C)]
    struct SockAddrIn {
        sin_family: i16,
        sin_port: u16,
        sin_addr: [u8; 4],
        sin_zero: [u8; 8],
    }

    // std starts Winsock (WSAStartup) on its first socket; the raw socket() below doesn't. Without
    // this, a set peer_address (no probe sockets made) left it failing with WSANOTINITIALISED.
    let _ = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0));
    let raw = unsafe { socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP) };
    if raw != INVALID_SOCKET {
        let yes: i32 = 1;
        unsafe {
            let _ = setsockopt(raw, SOL_SOCKET, SO_REUSEADDR, (&raw const yes).cast(), 4);
        }
        let addr = SockAddrIn {
            sin_family: AF_INET as i16,
            sin_port: LAN_DISCOVERY_PORT.to_be(),
            sin_addr: [0, 0, 0, 0],
            sin_zero: [0; 8],
        };
        if unsafe { bind(raw, (&raw const addr).cast(), std::mem::size_of::<SockAddrIn>() as i32) } == 0 {
            let sock = unsafe { UdpSocket::from_raw_socket(raw as _) };
            let _ = sock.set_broadcast(true);
            let _ = sock.set_read_timeout(Some(Duration::from_millis(150)));
            return Some(sock);
        }
        unsafe {
            let _ = closesocket(raw);
        }
    }

    warn!("LAN discovery: UDP port {LAN_DISCOVERY_PORT} bind failed; falling back to ephemeral probe socket");
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(150)));
    Some(sock)
}

pub(crate) fn status() -> LanStatus {
    let Ok(s) = state().try_lock() else {
        return LanStatus::default();
    };
    let mut hosts: Vec<LanHost> = s
        .hosts
        .values()
        .filter(|h| h.last_seen.elapsed() <= HOST_TTL)
        .cloned()
        .collect();
    hosts.sort_by_key(|h| (h.is_self, h.host_name.clone(), h.ip));
    LanStatus {
        local_lan_ip: s.local_lan_ip,
        local_http_port: s.local_http_port,
        is_lan_host: s.is_lan_host,
        is_lan_client: s.is_lan_client,
        target_server: s.target_server.clone(),
        hosts,
    }
}

pub(crate) fn probe_now() {
    let (sock, local_ip) = {
        let Ok(s) = state().lock() else { return };
        let Some(sock) = s.sock.as_ref().and_then(|u| u.try_clone().ok()) else {
            return;
        };
        (sock, s.local_lan_ip)
    };
    send_probe_on(&sock, local_ip);
}

#[allow(dead_code)]
pub(crate) fn set_lan_mode_tag(mode: &str) {
    let m = match mode.trim().to_ascii_lowercase().as_str() {
        "guerrilla" => "guerrilla",
        "pvp" => "pvp",
        _ => "coop",
    };
    if let Ok(mut s) = state().lock() {
        s.mode_tag = m.to_owned();
    }
}

pub(crate) fn start(config: &Config) {
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }

    let peer_address = config.peer_address;
    let server = config.server.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let is_loop = server.as_deref().is_some_and(is_loopback_host);
    let is_lan_host = !config.steam_relay && config.auto_local_server && is_loop;
    let is_lan_client = !config.steam_relay && !is_loop && server.as_deref().is_some_and(is_lan_address);
    let local_http_port = server
        .as_deref()
        .filter(|s| is_loopback_host(s))
        .map(|s| {
            let (_, p) = crosscom_client_common::http::address(s);
            if p == 80 { 21080 } else { p }
        })
        .unwrap_or(21080);

    let host_name = if config.username.trim().is_empty() {
        String::from("Ghost")
    } else {
        config.username.trim().to_owned()
    };

    if let Ok(mut s) = state().lock() {
        s.local_http_port = local_http_port;
        s.host_name = host_name.clone();
        s.is_lan_host = is_lan_host;
        s.is_lan_client = is_lan_client;
        s.target_server = server.clone();
    }

    // The rest runs on the discovery thread: this is called from DllMain, where Winsock calls and
    // GetAdaptersAddresses (the adapter scan) risk the loader lock. The thread starts once DllMain
    // has returned.
    std::thread::Builder::new()
        .name("crosscom-lan-discovery".into())
        .spawn(move || {
            let local_lan_ip = detect_local_lan_ip(peer_address);
            if let Ok(mut s) = state().lock() {
                s.local_lan_ip = local_lan_ip;
            }
            info!(
                "LAN discovery initialized: local_lan_ip={:?}, local_http_port={}, is_lan_host={}, is_lan_client={}, server={:?}",
                local_lan_ip, local_http_port, is_lan_host, is_lan_client, server
            );

            let Some(sock) = bind_discovery_socket() else {
                warn!("LAN discovery: failed to create UDP socket");
                return;
            };
            let Ok(sock_rx) = sock.try_clone() else { return };
            if let Ok(mut s) = state().lock() {
                s.sock = Some(sock);
            }

            send_probe_on(&sock_rx, local_lan_ip);

            let mut last_beacon = Instant::now() - BEACON_INTERVAL;
            let mut buf = [0u8; 512];
            loop {
                let hosting = !crate::steam_sdr::is_enabled() && crate::steam_sdr::is_local_server_running();
                if hosting && last_beacon.elapsed() >= BEACON_INTERVAL {
                    last_beacon = Instant::now();
                    let (pkt, lip) = {
                        let Ok(s) = state().lock() else { continue };
                        let port = crate::steam_sdr::local_server_http_port();
                        let players = 1u8;
                        (build_beacon_packet(port, players, &s.mode_tag, &s.host_name), s.local_lan_ip)
                    };
                    send_beacon_on(&sock_rx, &pkt, lip);
                }

                match sock_rx.recv_from(&mut buf) {
                    Ok((n, SocketAddr::V4(src))) => {
                        let src_ip = *src.ip();
                        if n == MAGIC_PROBE.len() && &buf[..n] == MAGIC_PROBE {
                            if hosting {
                                let pkt = {
                                    let Ok(s) = state().lock() else { continue };
                                    let port = crate::steam_sdr::local_server_http_port();
                                    build_beacon_packet(port, 1, &s.mode_tag, &s.host_name)
                                };
                                let _ = sock_rx.send_to(&pkt, SocketAddr::V4(src));
                            }
                        } else if let Some((port, players, mode, hname)) = parse_beacon_packet(&buf[..n]) {
                            if let Ok(mut s) = state().lock() {
                                let is_self = buf[..n].ends_with(&instance_tag())
                                    || s.local_lan_ip == Some(src_ip)
                                    || src_ip.is_loopback();
                                let display_ip = if is_self { s.local_lan_ip.unwrap_or(src_ip) } else { src_ip };
                                s.hosts.insert(
                                    (display_ip, port),
                                    LanHost {
                                        ip: display_ip,
                                        port,
                                        host_name: hname,
                                        mode,
                                        players,
                                        is_self,
                                        last_seen: Instant::now(),
                                    },
                                );
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {}
                }

                if let Ok(mut s) = state().lock() {
                    s.hosts.retain(|_, h| h.last_seen.elapsed() <= HOST_TTL);
                }
            }
        })
        .ok();
}
