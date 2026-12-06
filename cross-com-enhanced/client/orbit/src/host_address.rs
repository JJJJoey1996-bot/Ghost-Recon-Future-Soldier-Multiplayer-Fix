//! The address the game gives other players for itself: the one of the network adapter that
//! reaches the server, not a VPN's.
//!
//! To find its own address the game asks `gethostbyname` for its own computer's name and takes
//! the first address in the answer. Windows lists the addresses by its adapters' priority, and
//! VPNs for LAN play (Radmin VPN, Hamachi, ZeroTier) put theirs first, so the game announced an
//! address only that VPN's members reach (Radmin's 26.x). Hooking `gethostbyname` (in ws2_32
//! itself: the game imports it by ordinal), the client moves the address of the adapter Windows
//! would use to reach the server to the front, and the game announces that one, as it would on
//! a PC with no VPN. Nothing is dropped from the list. `peer_address` in `crosscom.toml` names
//! the address to put first instead.
//!
//! An answer for any other name doesn't hold this PC's addresses, so it's left as it is.

use std::net::Ipv4Addr;

/// Where in `listed` the address to give first is, when it isn't first already: `chosen` (the
/// setting), else `towards` (the adapter that reaches the server).
#[must_use]
pub fn to_front(listed: &[Ipv4Addr], chosen: Option<Ipv4Addr>, towards: Option<Ipv4Addr>) -> Option<usize> {
    let want = chosen.filter(|c| listed.contains(c)).or(towards)?;
    listed.iter().position(|a| *a == want).filter(|&i| i > 0)
}

#[cfg(windows)]
pub(crate) use hook::install;

#[cfg(windows)]
mod hook {
    use std::ffi::c_char;
    use std::net::Ipv4Addr;
    use std::net::ToSocketAddrs;
    use std::sync::Mutex;
    use std::sync::OnceLock;

    use log::error;
    use log::info;
    use log::warn;
    use retour::static_detour;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Foundation::SetLastError;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;

    /// ws2_32's `HOSTENT` (32-bit): an IPv4 answer has `h_addrtype` 2 and `h_length` 4, and
    /// `h_addr_list` points to the addresses, a null pointer after the last.
    #[repr(C)]
    struct HostEnt {
        _h_name: *mut c_char,
        _h_aliases: *mut *mut c_char,
        h_addrtype: i16,
        h_length: i16,
        h_addr_list: *mut *mut u8,
    }

    const AF_INET: i16 = 2;
    /// The most addresses looked at in one answer.
    const MAX_ADDRESSES: usize = 32;
    /// An address on the internet, for which adapter Windows would use when the server's
    /// address isn't known yet (no packet is sent to it).
    const INTERNET: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);

    type GetHostByNameFn = unsafe extern "system" fn(*const c_char) -> *mut HostEnt;

    static_detour! {
        static GetHostByName: unsafe extern "system" fn(*const c_char) -> *mut HostEnt;
    }

    static CHOSEN: OnceLock<Option<Ipv4Addr>> = OnceLock::new();
    static SERVER: OnceLock<Ipv4Addr> = OnceLock::new();
    /// The answer last logged (its addresses, as the game gets them), so each is said once.
    static SAID: Mutex<Vec<Ipv4Addr>> = Mutex::new(Vec::new());

    /// Hooks ws2_32's `gethostbyname`, and looks the server's address up (on a thread of its own).
    pub(crate) fn install(server: Option<&str>, chosen: Option<Ipv4Addr>) {
        let _ = CHOSEN.set(chosen);
        let target = unsafe {
            let module = GetModuleHandleA(c"ws2_32.dll".as_ptr().cast());
            if module.is_null() {
                error!("ws2_32.dll isn't loaded; the game's own address can't be chosen");
                return;
            }
            let Some(proc) = GetProcAddress(module, c"gethostbyname".as_ptr().cast()) else {
                error!("ws2_32.dll has no gethostbyname; the game's own address can't be chosen");
                return;
            };
            std::mem::transmute::<unsafe extern "system" fn() -> isize, GetHostByNameFn>(proc)
        };
        if let Err(e) = unsafe { GetHostByName.initialize(target, lookup).and_then(|hook| hook.enable()) } {
            error!("Couldn't hook gethostbyname; the game's own address can't be chosen: {e}");
            return;
        }
        if let Some(chosen) = chosen {
            info!("The game gives other players {chosen} as its address when it has it (peer_address)");
        }
        if let Some(server) = server.map(|s| crosscom_client_common::http::address(s).0) {
            let _ = std::thread::Builder::new().name("crosscom-server-address".into()).spawn(move || {
                let found = (server.as_str(), 0).to_socket_addrs().ok().and_then(|mut a| {
                    a.find_map(|a| match a {
                        std::net::SocketAddr::V4(a) => Some(*a.ip()),
                        std::net::SocketAddr::V6(_) => None,
                    })
                });
                if let Some(ip) = found {
                    let _ = SERVER.set(ip);
                }
            });
        }
    }

    /// The game's lookup: the answer, with Steam SDR virtual IP or the address to give first moved to the front.
    fn lookup(name: *const c_char) -> *mut HostEnt {
        if !name.is_null() {
            let host = unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy();
            if crate::config().server.is_some() && crate::steam_sdr::is_dead_ubi_host(&host) {
                unsafe { SetLastError(11001) };
                return std::ptr::null_mut();
            }
        }
        let answer = unsafe { GetHostByName.call(name) };
        if answer.is_null() {
            return answer;
        }
        // The game reads WSAGetLastError after the call: what this does mustn't change it.
        let error = unsafe { GetLastError() };
        let result = if let Some(vip) = crate::steam_sdr::local_vip() {
            if let Some(custom) = unsafe { prepend_steam_vip(name, answer, vip) } {
                custom
            } else {
                unsafe { reorder(answer) };
                answer
            }
        } else {
            unsafe { reorder(answer) };
            answer
        };
        unsafe { SetLastError(error) };
        result
    }

    struct StaticHostEntBuf {
        addrs: [[u8; 4]; MAX_ADDRESSES],
        ptrs: [*mut u8; MAX_ADDRESSES + 1],
        ent: HostEnt,
    }
    unsafe impl Send for StaticHostEntBuf {}

    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn gethostname(name: *mut c_char, namelen: i32) -> i32;
    }

    fn own_pc_name() -> &'static str {
        static NAME: OnceLock<String> = OnceLock::new();
        NAME.get_or_init(|| {
            let mut buf = [0u8; 256];
            if unsafe { gethostname(buf.as_mut_ptr().cast(), buf.len() as i32) } == 0 {
                let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                String::from_utf8_lossy(&buf[..end]).into_owned()
            } else {
                String::new()
            }
        })
    }

    unsafe fn prepend_steam_vip(name: *const c_char, answer: *mut HostEnt, vip: Ipv4Addr) -> Option<*mut HostEnt> {
        if name.is_null() {
            return None;
        }
        let host = unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy();
        let my_pc = own_pc_name();
        if my_pc.is_empty() || !host.eq_ignore_ascii_case(my_pc) {
            return None;
        }
        let entry = unsafe { &*answer };
        if entry.h_addrtype != AF_INET || entry.h_length != 4 || entry.h_addr_list.is_null() {
            return None;
        }
        static BUF: OnceLock<Mutex<Box<StaticHostEntBuf>>> = OnceLock::new();
        let lock = BUF.get_or_init(|| {
            Mutex::new(Box::new(StaticHostEntBuf {
                addrs: [[0; 4]; MAX_ADDRESSES],
                ptrs: [std::ptr::null_mut(); MAX_ADDRESSES + 1],
                ent: HostEnt {
                    _h_name: std::ptr::null_mut(),
                    _h_aliases: std::ptr::null_mut(),
                    h_addrtype: AF_INET,
                    h_length: 4,
                    h_addr_list: std::ptr::null_mut(),
                },
            }))
        });
        let mut b = lock.lock().ok()?;
        let vip_oct = vip.octets();
        b.addrs[0] = vip_oct;
        let mut count = 1usize;
        let mut p = entry.h_addr_list;
        while !p.is_null() && !unsafe { *p }.is_null() && count < MAX_ADDRESSES {
            let ip = unsafe { *((*p) as *const [u8; 4]) };
            if ip != vip_oct {
                b.addrs[count] = ip;
                count += 1;
            }
            p = unsafe { p.add(1) };
        }
        for i in 0..count {
            b.ptrs[i] = b.addrs[i].as_mut_ptr();
        }
        b.ptrs[count] = std::ptr::null_mut();
        b.ent._h_name = entry._h_name;
        b.ent._h_aliases = entry._h_aliases;
        b.ent.h_addrtype = AF_INET;
        b.ent.h_length = 4;
        b.ent.h_addr_list = b.ptrs.as_mut_ptr();
        Some(&raw mut b.ent)
    }

    unsafe fn reorder(answer: *mut HostEnt) {
        let entry = unsafe { &*answer };
        if entry.h_addrtype != AF_INET || entry.h_length != 4 || entry.h_addr_list.is_null() {
            return;
        }
        let mut pointers = Vec::new();
        while pointers.len() < MAX_ADDRESSES {
            let p = unsafe { *entry.h_addr_list.add(pointers.len()) };
            if p.is_null() {
                break;
            }
            pointers.push(p);
        }
        if pointers.len() < 2 {
            return;
        }
        let listed: Vec<Ipv4Addr> = pointers.iter().map(|&p| unsafe { Ipv4Addr::new(*p, *p.add(1), *p.add(2), *p.add(3)) }).collect();
        let chosen = CHOSEN.get().copied().flatten();
        let towards = SERVER
            .get()
            .copied()
            .filter(|ip| !ip.is_loopback())
            .and_then(|ip| crosscom_client_net::portmap::local_ip_towards(ip))
            .or_else(|| crate::lan::detect_local_lan_ip(None))
            .or_else(|| crosscom_client_net::portmap::local_ip_towards(INTERNET));
        // This PC's own addresses only: any other name's answer doesn't hold the adapter.
        let own = towards.is_some_and(|t| listed.contains(&t)) || chosen.is_some_and(|c| listed.contains(&c));
        if !own {
            return;
        }
        let moved = super::to_front(&listed, chosen, towards);
        if let Some(i) = moved {
            // Only the pointers move: each still points to its own address, in ws2_32's buffer.
            let p = pointers.remove(i);
            pointers.insert(0, p);
            for (k, p) in pointers.iter().enumerate() {
                unsafe { *entry.h_addr_list.add(k) = *p };
            }
        }
        // Said once for each list Windows gives, moved or not: which address other players get
        // is the first thing to know about a join that fails.
        let mut said = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *said != listed {
            let all = listed.iter().map(Ipv4Addr::to_string).collect::<Vec<_>>().join(", ");
            match moved {
                Some(i) => {
                    let why = if chosen == Some(listed[i]) {
                        "peer_address"
                    } else {
                        "the adapter that reaches the server"
                    };
                    info!("The game's own address: {} first ({why}); Windows listed {all}", listed[i]);
                }
                None => info!("The game's own address: {} (first as Windows listed them: {all})", listed[0]),
            }
            if chosen.is_some_and(|c| !listed.contains(&c)) {
                warn!("peer_address isn't one of this PC's addresses; the adapter that reaches the server goes first instead");
            }
            // A proxy's virtual adapter (TUN mode, as Clash's 198.18.0.0/15) takes this PC's traffic,
            // Steam's too: Steam's relay network then often doesn't come up here, or on a VM or
            // Windows Sandbox behind this PC, and no Steam link works (Dec 2026).
            if let Some(&tun) = listed.iter().find(|a| {
                let o = a.octets();
                o[0] == 198 && o[1] & 0xFE == 18
            }) {
                warn!(
                    "This PC has the address {tun}, a proxy's virtual network adapter (TUN mode): Steam's traffic goes through that proxy, and Steam links to other players often fail while it's on. Turn the proxy's TUN mode off, then restart Steam and the game"
                );
                crate::steam_sdr::note_tun_adapter(tun);
            }
            *said = listed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn the_adapter_that_reaches_the_server_goes_first() {
        let radmin = [ip("26.137.172.62"), ip("192.168.1.207")];
        assert_eq!(to_front(&radmin, None, Some(ip("192.168.1.207"))), Some(1));
        assert_eq!(to_front(&radmin, None, Some(ip("26.137.172.62"))), None, "first already");
        assert_eq!(to_front(&radmin, None, None), None, "not known: as Windows listed them");
    }

    #[test]
    fn the_setting_wins_when_it_is_one_of_the_addresses() {
        let three = [ip("26.1.2.3"), ip("192.168.1.5"), ip("10.0.0.7")];
        assert_eq!(to_front(&three, Some(ip("10.0.0.7")), Some(ip("192.168.1.5"))), Some(2));
        assert_eq!(to_front(&three, Some(ip("172.16.0.1")), Some(ip("192.168.1.5"))), Some(1), "not this PC's");
    }

    #[test]
    fn another_names_answer_is_left_alone() {
        // The server's addresses, say: this PC's adapter isn't among them.
        let server = [ip("2.28.137.33"), ip("2.28.137.34")];
        assert_eq!(to_front(&server, None, Some(ip("192.168.1.207"))), None);
    }
}
