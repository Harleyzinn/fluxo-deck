//! ICMP latency monitor (IcmpSendEcho). Pings every 2 s, only while enabled and the UI keeps drawing it.

use super::Seen;
use eframe::egui::Context;
use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::{Duration, Instant};

pub const HISTORY: usize = 120;
const PERIOD: Duration = Duration::from_secs(2);
const TIMEOUT_MS: u32 = 1000;

#[derive(Clone, Default)]
pub struct Series {
    pub host: String,
    /// None = lost
    pub samples: VecDeque<Option<f32>>,
}

pub struct Shared {
    pub series: Mutex<Vec<Series>>,
    pub hosts: Mutex<Vec<String>>,
    pub enabled: AtomicBool,
    pub seen: Seen,
    quit: AtomicBool,
}

pub struct PingWorker {
    pub shared: Arc<Shared>,
    th: Thread,
}

impl PingWorker {
    pub fn start(ctx: Context, hosts: Vec<String>, enabled: bool) -> Self {
        let shared = Arc::new(Shared {
            series: Mutex::new(Vec::new()),
            hosts: Mutex::new(hosts),
            enabled: AtomicBool::new(enabled),
            seen: Seen::default(),
            quit: AtomicBool::new(false),
        });
        let sh = shared.clone();
        let th = std::thread::spawn(move || run(&sh, &ctx)).thread().clone();
        Self { shared, th }
    }

    /// Call every frame the latency data is on screen: wakes the worker and keeps it going.
    pub fn touch(&self) {
        self.shared.seen.touch();
        self.th.unpark();
    }

    pub fn set_enabled(&self, on: bool) {
        self.shared.enabled.store(on, Relaxed);
        self.th.unpark();
    }

    pub fn set_hosts(&self, hosts: Vec<String>) {
        if let Ok(mut h) = self.shared.hosts.lock() {
            *h = hosts;
        }
        self.th.unpark();
    }

    pub fn snapshot(&self) -> Vec<Series> {
        self.shared.series.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn stop(&self) {
        self.shared.quit.store(true, Relaxed);
        self.th.unpark();
    }
}

pub struct Stats {
    pub last: Option<f32>,
    pub loss: f32,
    pub min: f32,
    pub avg: f32,
    pub max: f32,
    /// mean absolute difference between consecutive replies
    pub jitter: f32,
}

pub fn stats(s: &VecDeque<Option<f32>>) -> Option<Stats> {
    if s.is_empty() {
        return None;
    }
    let ok: Vec<f32> = s.iter().flatten().copied().collect();
    let loss = 100.0 * (s.len() - ok.len()) as f32 / s.len() as f32;
    let last = s.back().copied().flatten();
    if ok.is_empty() {
        return Some(Stats { last, loss, min: 0.0, avg: 0.0, max: 0.0, jitter: 0.0 });
    }
    let jitter = if ok.len() > 1 {
        ok.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (ok.len() - 1) as f32
    } else {
        0.0
    };
    Some(Stats {
        last,
        loss,
        min: ok.iter().copied().fold(f32::MAX, f32::min),
        avg: ok.iter().sum::<f32>() / ok.len() as f32,
        max: ok.iter().copied().fold(0.0, f32::max),
        jitter,
    })
}

fn resolve(host: &str) -> Option<u32> {
    let addrs = (host.trim(), 0).to_socket_addrs().ok()?;
    addrs.into_iter().find_map(|a| match a {
        SocketAddr::V4(v) => Some(u32::from_ne_bytes(v.ip().octets())), // IPAddr is in network byte order
        SocketAddr::V6(_) => None,
    })
}

/// Round-trip ms, None on timeout/unreachable.
fn echo(h: windows_sys::Win32::Foundation::HANDLE, addr: u32) -> Option<f32> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{ICMP_ECHO_REPLY, IcmpSendEcho};
    let payload = *b"deck-ping-payload-32bytes-------";
    let mut buf = [0u64; 64]; // 8-byte aligned reply buffer (>= reply struct + payload + 8)
    // SAFETY: buffers are valid for the sizes passed; handle comes from IcmpCreateFile.
    let n = unsafe {
        IcmpSendEcho(
            h,
            addr,
            payload.as_ptr().cast(),
            payload.len() as u16,
            std::ptr::null(),
            buf.as_mut_ptr().cast(),
            std::mem::size_of_val(&buf) as u32,
            TIMEOUT_MS,
        )
    };
    if n == 0 {
        return None;
    }
    // SAFETY: n > 0 means the buffer starts with an ICMP_ECHO_REPLY; buf is 8-aligned.
    let r = unsafe { &*(buf.as_ptr().cast::<ICMP_ECHO_REPLY>()) };
    (r.Status == 0).then_some(r.RoundTripTime as f32)
}

fn run(sh: &Shared, ctx: &Context) {
    use windows_sys::Win32::NetworkManagement::IpHelper::{IcmpCloseHandle, IcmpCreateFile};
    // SAFETY: no preconditions.
    let h = unsafe { IcmpCreateFile() };
    if h.is_null() || h as isize == -1 {
        return;
    }
    let mut cache: HashMap<String, u32> = HashMap::new();
    while !sh.quit.load(Relaxed) {
        if !sh.enabled.load(Relaxed) || !sh.seen.recent(3500) {
            std::thread::park();
            continue;
        }
        let t0 = Instant::now();
        let hosts = sh.hosts.lock().map(|h| h.clone()).unwrap_or_default();
        let mut new: Vec<(String, Option<f32>)> = Vec::new();
        for host in hosts {
            let addr = cache.get(&host).copied().or_else(|| {
                let a = resolve(&host)?;
                cache.insert(host.clone(), a);
                Some(a)
            });
            let rtt = addr.and_then(|a| echo(h, a));
            if rtt.is_none() {
                cache.remove(&host); // re-resolve next round
            }
            new.push((host, rtt));
        }
        if let Ok(mut s) = sh.series.lock() {
            s.retain(|x| new.iter().any(|(h, _)| *h == x.host));
            for (host, rtt) in new {
                let i = s.iter().position(|x| x.host == host).unwrap_or_else(|| {
                    s.push(Series { host, ..Series::default() });
                    s.len() - 1
                });
                s[i].samples.push_back(rtt);
                while s[i].samples.len() > HISTORY {
                    s[i].samples.pop_front();
                }
            }
        }
        ctx.request_repaint();
        if let Some(rest) = PERIOD.checked_sub(t0.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    // SAFETY: handle from IcmpCreateFile.
    unsafe { IcmpCloseHandle(h) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_loss_jitter() {
        let s: VecDeque<_> = [Some(10.0), Some(20.0), None, Some(10.0)].into();
        let st = stats(&s).expect("stats");
        assert_eq!(st.loss, 25.0);
        assert_eq!((st.min, st.max), (10.0, 20.0));
        assert!((st.avg - 13.333_334).abs() < 1e-3);
        assert_eq!(st.jitter, 10.0);
        assert_eq!(st.last, Some(10.0));
        let all_lost: VecDeque<_> = [None, None].into();
        assert_eq!(stats(&all_lost).map(|s| s.loss), Some(100.0));
        assert!(stats(&VecDeque::new()).is_none());
    }
}
