//! "Rede": lists the devices on the local network (IP + MAC) so you can spot who is connected.
//! Disconnecting is left to the router's own page — the honest, legal way to block a device.

use std::net::{Ipv4Addr, UdpSocket};
use std::sync::mpsc::Receiver;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub ip: Ipv4Addr,
    pub mac: Option<[u8; 6]>,
    pub me: bool,
    /// hostname the network gives back (reverse DNS), when it has one
    pub name: Option<String>,
}

/// A running scan; the UI polls `rx` once a frame, like the disk scan.
pub struct Job {
    pub rx: Receiver<Result<Vec<Device>, String>>,
}

/// This machine's main IPv4, found by asking the OS which address it would route out through
/// (no packet is sent for a UDP connect).
pub fn local_ipv4() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

/// The 254 host addresses of the /24 that `local` sits in.
/// shortcut: assumes a /24 mask, true for almost every home network; widen if someone needs it.
pub fn hosts(local: Ipv4Addr) -> impl Iterator<Item = Ipv4Addr> {
    let [a, b, c, _] = local.octets();
    (1..=254u8).map(move |d| Ipv4Addr::new(a, b, c, d))
}

/// The usual router address of that /24 (its `.1`), a good default for "open the router".
pub fn gateway_guess(local: Ipv4Addr) -> Ipv4Addr {
    let [a, b, c, _] = local.octets();
    Ipv4Addr::new(a, b, c, 1)
}

pub fn mac_str(m: &[u8; 6]) -> String {
    m.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

/// The vendor block (OUI) of a MAC: its first three bytes. This is all that is sent to look a
/// manufacturer up — never the full address, which identifies the device.
pub fn oui(m: &[u8; 6]) -> String {
    format!("{:02X}:{:02X}:{:02X}", m[0], m[1], m[2])
}

/// Manufacturer for an OUI, from the public macvendors.com registry. Only the vendor prefix is sent.
/// 404 (unknown) and 429 (too fast) come back as Err from `http_get`.
pub fn mac_vendor(oui: &str) -> Result<String, String> {
    let v = crate::weather::http_get(&format!("https://api.macvendors.com/{oui}"))?.trim().to_string();
    if v.is_empty() { Err(tr!("sem fabricante", "no vendor").into()) } else { Ok(v) }
}

/// Starts a background scan: ping every host to populate the ARP cache, then read the cache for MACs.
pub fn start() -> Job {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(scan());
    });
    Job { rx }
}

fn scan() -> Result<Vec<Device>, String> {
    let local = local_ipv4().ok_or(tr!("sem rede IPv4", "no IPv4 network").to_string())?;
    let alive = imp::sweep(local);
    let macs = imp::arp_table(local);
    let mut seen: Vec<Ipv4Addr> = alive;
    for ip in macs.keys() {
        if !seen.contains(ip) {
            seen.push(*ip);
        }
    }
    if !seen.contains(&local) {
        seen.push(local);
    }
    seen.sort_by_key(|ip| ip.octets());
    seen.dedup();
    let names = imp::names(&seen);
    Ok(seen
        .into_iter()
        .map(|ip| Device { ip, mac: macs.get(&ip).copied(), me: ip == local, name: names.get(&ip).cloned() })
        .collect())
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, INVALID_HANDLE_VALUE, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetIpNetTable, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, MIB_IPNETROW_LH, MIB_IPNETTABLE,
    };
    use windows_sys::Win32::Networking::WinSock::{
        ADDRESS_FAMILY, AF_INET, IN_ADDR, IN_ADDR_0, NI_NAMEREQD, SOCKADDR_IN, getnameinfo,
    };

    const THREADS: usize = 24;
    const TIMEOUT_MS: u32 = 400;

    fn ping(ip: Ipv4Addr) -> bool {
        // SAFETY: handle is checked and closed once; the reply buffer is large enough for one
        // ICMP_ECHO_REPLY (28 bytes) plus the 1-byte payload and the required 8-byte margin.
        unsafe {
            let h = IcmpCreateFile();
            if h == INVALID_HANDLE_VALUE {
                return false;
            }
            let data = [0u8; 1];
            let mut reply = [0u8; 128];
            let dest = u32::from_ne_bytes(ip.octets());
            let n = IcmpSendEcho(
                h,
                dest,
                data.as_ptr().cast(),
                data.len() as u16,
                std::ptr::null(),
                reply.as_mut_ptr().cast(),
                reply.len() as u32,
                TIMEOUT_MS,
            );
            IcmpCloseHandle(h);
            n > 0
        }
    }

    pub fn sweep(local: Ipv4Addr) -> Vec<Ipv4Addr> {
        let all: Vec<Ipv4Addr> = hosts(local).collect();
        let out = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for chunk in all.chunks(all.len().div_ceil(THREADS)) {
                let out = &out;
                s.spawn(move || {
                    let alive: Vec<Ipv4Addr> = chunk.iter().copied().filter(|&ip| ping(ip)).collect();
                    out.lock().unwrap().extend(alive);
                });
            }
        });
        out.into_inner().unwrap()
    }

    /// IP → MAC from the system ARP cache, kept to the host's own /24 and real unicast entries.
    pub fn arp_table(local: Ipv4Addr) -> HashMap<Ipv4Addr, [u8; 6]> {
        let [a, b, c, _] = local.octets();
        let mut size: u32 = 0;
        // SAFETY: first call only measures the table; a null pointer with size 0 is the documented probe.
        let probe = unsafe { GetIpNetTable(std::ptr::null_mut(), &mut size, 0) };
        if probe != ERROR_INSUFFICIENT_BUFFER || size == 0 {
            return HashMap::new();
        }
        let mut buf = vec![0u8; size as usize];
        // SAFETY: buffer is `size` bytes, matching what the probe above asked for.
        if unsafe { GetIpNetTable(buf.as_mut_ptr().cast(), &mut size, 0) } != NO_ERROR {
            return HashMap::new();
        }
        let mut map = HashMap::new();
        // SAFETY: the buffer holds a MIB_IPNETTABLE; `dwNumEntries` rows follow `table` contiguously.
        unsafe {
            let t = buf.as_ptr() as *const MIB_IPNETTABLE;
            let n = (*t).dwNumEntries as usize;
            let rows = (&raw const (*t).table) as *const MIB_IPNETROW_LH;
            for i in 0..n {
                let row = &*rows.add(i);
                if row.Anonymous.dwType == 2 || row.dwPhysAddrLen < 6 {
                    continue; // 2 = invalid entry
                }
                let ip = Ipv4Addr::from(row.dwAddr.to_ne_bytes());
                let [ra, rb, rc, _] = ip.octets();
                let mac: [u8; 6] = row.bPhysAddr[..6].try_into().unwrap();
                if (ra, rb, rc) == (a, b, c) && mac != [0; 6] && mac != [0xFF; 6] {
                    map.insert(ip, mac);
                }
            }
        }
        map
    }

    /// Reverse-DNS names for the addresses, resolved in parallel; addresses with no name are left out.
    pub fn names(ips: &[Ipv4Addr]) -> HashMap<Ipv4Addr, String> {
        let out = Mutex::new(HashMap::new());
        std::thread::scope(|s| {
            for chunk in ips.chunks(ips.len().div_ceil(THREADS).max(1)) {
                let out = &out;
                s.spawn(move || {
                    for &ip in chunk {
                        if let Some(n) = reverse_dns(ip) {
                            out.lock().unwrap().insert(ip, n);
                        }
                    }
                });
            }
        });
        out.into_inner().unwrap()
    }

    /// Winsock is already up: std starts it for the UDP socket in `local_ipv4` (called first) and
    /// never shuts it down. NI_NAMEREQD returns a real name or nothing, never the address back.
    fn reverse_dns(ip: Ipv4Addr) -> Option<String> {
        let sa = SOCKADDR_IN {
            sin_family: AF_INET as ADDRESS_FAMILY,
            sin_port: 0,
            sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes(ip.octets()) } },
            sin_zero: [0; 8],
        };
        let mut host = [0u8; 256];
        // SAFETY: a filled SOCKADDR_IN of the stated size; host is 256 bytes; no service name wanted.
        let rc = unsafe {
            getnameinfo(
                (&raw const sa).cast(),
                std::mem::size_of::<SOCKADDR_IN>() as i32,
                host.as_mut_ptr(),
                host.len() as u32,
                std::ptr::null_mut(),
                0,
                NI_NAMEREQD as i32,
            )
        };
        if rc != 0 {
            return None;
        }
        let end = host.iter().position(|&b| b == 0).unwrap_or(host.len());
        let name = String::from_utf8_lossy(&host[..end]).into_owned();
        (!name.is_empty()).then_some(name)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::collections::HashMap;
    pub fn sweep(_: Ipv4Addr) -> Vec<Ipv4Addr> {
        Vec::new()
    }
    pub fn arp_table(_: Ipv4Addr) -> HashMap<Ipv4Addr, [u8; 6]> {
        HashMap::new()
    }
    pub fn names(_: &[Ipv4Addr]) -> HashMap<Ipv4Addr, String> {
        HashMap::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_cover_the_subnet() {
        let h: Vec<_> = hosts(Ipv4Addr::new(192, 168, 0, 57)).collect();
        assert_eq!(h.len(), 254);
        assert_eq!(h[0], Ipv4Addr::new(192, 168, 0, 1));
        assert_eq!(h[253], Ipv4Addr::new(192, 168, 0, 254));
        assert!(!h.contains(&Ipv4Addr::new(192, 168, 0, 0))); // network address, never a host
    }

    #[test]
    fn gateway_and_mac_format() {
        assert_eq!(gateway_guess(Ipv4Addr::new(10, 0, 5, 200)), Ipv4Addr::new(10, 0, 5, 1));
        assert_eq!(mac_str(&[0x00, 0x1A, 0x2b, 0xFF, 0x0C, 0x09]), "00:1A:2B:FF:0C:09");
    }
}
