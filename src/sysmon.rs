//! Background system sampler. Owns the `sysinfo` handles and all ring-buffer histories and
//! publishes immutable `Arc<SysSnapshot>`s; the UI only clones an `Arc` (never blocks on WMI).

use eframe::egui;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{Components, Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System};

pub const HIST_LEN: usize = 120;
const SLOW_EVERY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default)]
pub struct DiskInfo {
    pub label: String,
    pub total: u64,
    pub avail: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub mem: u64,
}

#[derive(Clone, Debug, Default)]
pub struct SysSnapshot {
    pub ready: bool,
    pub error: Option<String>,
    pub os: String,
    pub cpu_brand: String,
    pub cpu: f32,
    pub per_core: Vec<f32>,
    pub cpu_hist: VecDeque<f32>,
    pub core_hist: Vec<VecDeque<f32>>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub mem_hist: VecDeque<f32>,
    pub disks: Vec<DiskInfo>,
    pub down: f64,
    pub up: f64,
    pub down_hist: VecDeque<f32>,
    pub up_hist: VecDeque<f32>,
    pub top_cpu: Vec<ProcInfo>,
    pub top_mem: Vec<ProcInfo>,
    pub n_procs: usize,
    pub uptime: u64,
    pub temps: Vec<(String, f32)>,
}

impl SysSnapshot {
    pub fn mem_pct(&self) -> f32 {
        pct(self.mem_used, self.mem_total)
    }
}

const GB: u64 = 1 << 30;
const MEM_FULL_FOR: Duration = Duration::from_secs(120);

/// Tells once when a disk or the memory is almost full, and again only after it got better in between.
#[derive(Default)]
pub struct LowWatch {
    disks: Vec<String>,
    mem_since: Option<Instant>,
    mem_told: bool,
}

impl LowWatch {
    pub fn check(&mut self, s: &SysSnapshot, now: Instant) -> Option<String> {
        if !s.ready {
            return None;
        }
        // small drives (USB sticks, recovery partitions) are often full on purpose
        for d in s.disks.iter().filter(|d| d.total >= 32 * GB) {
            let told = self.disks.contains(&d.label);
            if d.avail < 5 * GB && !told {
                self.disks.push(d.label.clone());
                return Some(trf!(
                    "O disco {} está quase cheio: {} livres",
                    "Drive {} is almost full: {} free",
                    d.label,
                    crate::theme::fmt_bytes(d.avail)
                ));
            }
            if d.avail > 7 * GB && told {
                self.disks.retain(|l| *l != d.label);
            }
        }
        let mem = s.mem_pct();
        if mem < 95.0 {
            self.mem_since = None;
            self.mem_told &= mem > 90.0;
            return None;
        }
        // a short peak is normal
        let since = *self.mem_since.get_or_insert(now);
        if self.mem_told || now.saturating_duration_since(since) < MEM_FULL_FOR {
            return None;
        }
        self.mem_told = true;
        Some(trf!(
            "A memória está quase cheia ({mem:.0}%). Feche algum programa para evitar travamentos",
            "Memory is almost full ({mem:.0}%). Close a program to avoid freezes"
        ))
    }
}

pub fn pct(used: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { (used as f64 / total as f64 * 100.0) as f32 }
}

fn push(h: &mut VecDeque<f32>, v: f32) {
    if h.len() >= HIST_LEN {
        h.pop_front();
    }
    h.push_back(if v.is_finite() { v } else { 0.0 });
}

pub struct Sampler {
    shared: Arc<Mutex<Arc<SysSnapshot>>>,
    interval_ms: Arc<AtomicU64>,
    wants_repaint: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
}

impl Sampler {
    pub fn start(ctx: egui::Context, interval_ms: u64) -> Self {
        let s = Self {
            shared: Arc::new(Mutex::new(Arc::new(SysSnapshot::default()))),
            interval_ms: Arc::new(AtomicU64::new(interval_ms)),
            wants_repaint: Arc::new(AtomicU8::new(2)),
            stop: Arc::new(AtomicBool::new(false)),
        };
        let (shared, interval, wants, stop) =
            (s.shared.clone(), s.interval_ms.clone(), s.wants_repaint.clone(), s.stop.clone());
        let spawned = std::thread::Builder::new().name("sysmon".into()).spawn(move || {
            run(ctx, shared, interval, wants, stop);
        });
        if let Err(e) = spawned {
            let snap = SysSnapshot { error: Some(format!("thread: {e}")), ..SysSnapshot::default() };
            *s.shared.lock().unwrap_or_else(|p| p.into_inner()) = Arc::new(snap);
        }
        s
    }

    pub fn latest(&self) -> Arc<SysSnapshot> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn set_interval(&self, ms: u64) {
        self.interval_ms.store(ms.clamp(500, 5000), Ordering::Relaxed);
    }

    /// 0 = no stats tab visible, 1 = Home (clock tick repaints it, sampler stays silent), 2 = Sistema (wake-ups + process scan).
    pub fn set_level(&self, v: u8) {
        self.wants_repaint.store(v, Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn is_virtual(name: &str) -> bool {
    let n = name.to_lowercase();
    ["loopback", "pseudo", "isatap", "teredo", "vethernet", "virtual", "vmware", "vbox", "hyper-v"]
        .iter()
        .any(|k| n.contains(k))
}

fn run(
    ctx: egui::Context,
    shared: Arc<Mutex<Arc<SysSnapshot>>>,
    interval: Arc<AtomicU64>,
    wants: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
) {
    let publish = |snap: SysSnapshot| {
        *shared.lock().unwrap_or_else(|p| p.into_inner()) = Arc::new(snap);
    };
    let mut sys = match System::new() {
        Ok(s) => s,
        Err(e) => {
            publish(SysSnapshot { error: Some(format!("sysinfo: {e}")), ..SysSnapshot::default() });
            return;
        }
    };
    sys.refresh_cpu_usage();
    sys.refresh_memory();
    let mut disks = Disks::new_with_refreshed_list().ok();
    let mut nets = Networks::new_with_refreshed_list().ok();
    let mut comps = Components::new_with_refreshed_list().ok();

    let mut snap = SysSnapshot {
        os: System::long_os_version().or_else(|_| System::name()).unwrap_or_default(),
        cpu_brand: sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
        core_hist: vec![VecDeque::new(); sys.cpus().len()],
        ..SysSnapshot::default()
    };
    let mut last = Instant::now();
    let mut last_slow: Option<Instant> = None;
    sleep_checked(&stop, Duration::from_millis(400));

    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f64().max(0.05);
        last = now;

        sys.refresh_cpu_usage();
        sys.refresh_memory();
        snap.cpu = sys.global_cpu_usage();
        snap.per_core = sys.cpus().iter().map(|c| c.usage()).collect();
        if snap.core_hist.len() != snap.per_core.len() {
            snap.core_hist = vec![VecDeque::new(); snap.per_core.len()];
        }
        push(&mut snap.cpu_hist, snap.cpu);
        for (h, v) in snap.core_hist.iter_mut().zip(&snap.per_core) {
            push(h, *v);
        }
        snap.mem_used = sys.used_memory();
        snap.mem_total = sys.total_memory();
        snap.swap_used = sys.used_swap();
        snap.swap_total = sys.total_swap();
        let mp = snap.mem_pct();
        push(&mut snap.mem_hist, mp);

        if let Some(n) = nets.as_mut() {
            n.refresh(true);
            let (mut rx, mut tx) = (0u64, 0u64);
            for (name, d) in &*n {
                if is_virtual(&name.to_string_lossy()) {
                    continue;
                }
                rx = rx.saturating_add(d.received());
                tx = tx.saturating_add(d.transmitted());
            }
            snap.down = rx as f64 / dt;
            snap.up = tx as f64 / dt;
        }
        push(&mut snap.down_hist, snap.down as f32);
        push(&mut snap.up_hist, snap.up as f32);

        if last_slow.is_none_or(|t| now.duration_since(t) >= SLOW_EVERY) {
            last_slow = Some(now);
            // the process scan is the costly part and only the Sistema tab shows it
            if wants.load(Ordering::Relaxed) >= 2 || snap.top_cpu.is_empty() {
                sys.refresh_processes_specifics(
                    ProcessesToUpdate::All,
                    true,
                    ProcessRefreshKind::nothing().with_cpu().with_memory(),
                );
                let ncpu = sys.cpus().len().max(1) as f32;
                let mut all: Vec<ProcInfo> = sys
                    .processes()
                    .values()
                    .map(|p| ProcInfo {
                        pid: p.pid().as_u32(),
                        name: p.name().to_string_lossy().into_owned(),
                        cpu: p.cpu_usage() / ncpu,
                        mem: p.memory(),
                    })
                    .collect();
                snap.n_procs = all.len();
                all.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
                snap.top_cpu = all.iter().take(8).cloned().collect();
                all.sort_by_key(|p| std::cmp::Reverse(p.mem));
                snap.top_mem = all.into_iter().take(8).collect();
            }

            if let Some(d) = disks.as_mut() {
                d.refresh(true);
                snap.disks = d
                    .iter()
                    .filter(|d| d.total_space() > 0)
                    .map(|d| {
                        let mp = d.mount_point().display().to_string();
                        let nm = d.name().to_string_lossy();
                        DiskInfo {
                            label: if nm.is_empty() { mp } else { format!("{mp} {nm}") },
                            total: d.total_space(),
                            avail: d.available_space(),
                        }
                    })
                    .collect();
            }
            if let Some(c) = comps.as_mut() {
                c.refresh(true);
                snap.temps = c
                    .iter()
                    .filter_map(|c| {
                        c.temperature().filter(|t| t.is_finite() && *t > 0.0).map(|t| (c.label().to_string(), t))
                    })
                    .take(6)
                    .collect();
            }
            snap.uptime = System::uptime().unwrap_or(0);
        }

        snap.ready = true;
        publish(snap.clone());
        if wants.load(Ordering::Relaxed) >= 2 {
            ctx.request_repaint();
        }
        sleep_checked(&stop, Duration::from_millis(interval.load(Ordering::Relaxed)));
    }
}

/// Sleep in short slices so `stop` is honoured quickly.
fn sleep_checked(stop: &AtomicBool, total: Duration) {
    let end = Instant::now() + total;
    while !stop.load(Ordering::Relaxed) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_watch_tells_once() {
        let disk = |avail| DiskInfo { label: "C:".into(), total: 100 * GB, avail };
        let snap = |avail, mem_used| SysSnapshot {
            ready: true,
            mem_used,
            mem_total: 100,
            disks: vec![disk(avail), DiskInfo { label: "USB".into(), total: 8 * GB, avail: 0 }],
            ..SysSnapshot::default()
        };
        let (mut w, t) = (LowWatch::default(), Instant::now());
        let s = Duration::from_secs;
        assert!(w.check(&SysSnapshot::default(), t).is_none());
        assert!(w.check(&snap(50 * GB, 50), t).is_none());
        assert!(w.check(&snap(4 * GB, 50), t).is_some_and(|m| m.contains("C:")));
        assert!(w.check(&snap(4 * GB, 50), t).is_none());
        assert!(w.check(&snap(6 * GB, 50), t).is_none()); // not enough to warn again
        assert!(w.check(&snap(4 * GB, 50), t).is_none());
        assert!(w.check(&snap(8 * GB, 50), t).is_none());
        assert!(w.check(&snap(4 * GB, 50), t).is_some());

        assert!(w.check(&snap(4 * GB, 96), t).is_none());
        assert!(w.check(&snap(4 * GB, 94), t + s(100)).is_none()); // the peak ended
        assert!(w.check(&snap(4 * GB, 96), t + s(130)).is_none());
        assert!(w.check(&snap(4 * GB, 96), t + s(250)).is_some_and(|m| m.contains("96%")));
        assert!(w.check(&snap(4 * GB, 96), t + s(900)).is_none());
    }
}
