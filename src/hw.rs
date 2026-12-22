//! GPU + battery sampler. One thread, parked while no consumer is visible (level 0).
//! GPU: NVML when an NVIDIA driver exists, otherwise PDH "GPU Engine" / "GPU Adapter Memory" counters.

use eframe::egui;
use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::System::Performance::*;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::core::w;

const HIST: usize = 120;
const EVERY: Duration = Duration::from_millis(1500);

#[derive(Clone, Default, Debug)]
pub struct Gpu {
    pub name: String,
    pub source: &'static str,
    pub util: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub temp: Option<f32>,
    pub power: Option<f32>,
    pub clock: Option<u32>,
    pub hist: VecDeque<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub pct: Option<u8>,
    pub charging: bool,
    pub plugged: bool,
    pub secs_left: Option<u32>,
}

#[derive(Clone, Default, Debug)]
pub struct HwSnap {
    pub ready: bool,
    pub gpu: Option<Gpu>,
    pub battery: Option<Battery>,
}

/// SYSTEM_POWER_STATUS fields -> Battery. None = no battery present / state unknown.
pub fn battery_from(ac: u8, flag: u8, pct: u8, life: u32) -> Option<Battery> {
    if flag & 128 != 0 || flag == 255 {
        return None;
    }
    Some(Battery {
        pct: (pct <= 100).then_some(pct),
        charging: flag & 8 != 0,
        plugged: ac == 1,
        secs_left: (life != u32::MAX).then_some(life),
    })
}

/// 3D-engine utilisation over all processes (Task Manager's "GPU" figure), clamped to 0..100.
pub fn pdh_util(items: &[(String, f64)]) -> f32 {
    let sum: f64 = items.iter().filter(|(n, _)| n.contains("engtype_3D")).map(|(_, v)| *v).sum();
    if sum.is_finite() { sum.clamp(0.0, 100.0) as f32 } else { 0.0 }
}

/// Dedicated VRAM in use, summed over adapters/processes.
pub fn pdh_bytes(items: &[(String, f64)]) -> u64 {
    items.iter().map(|(_, v)| if v.is_finite() && *v > 0.0 { *v as u64 } else { 0 }).fold(0, u64::saturating_add)
}

struct Pdh {
    query: PDH_HQUERY,
    util: PDH_HCOUNTER,
    mem: PDH_HCOUNTER,
    name: String,
    total: u64,
}

impl Pdh {
    fn new() -> Option<Self> {
        // SAFETY: plain PDH/DXGI calls with valid out-pointers; handles are released in Drop.
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            let (mut util, mut mem) = (PDH_HCOUNTER::default(), PDH_HCOUNTER::default());
            let a = PdhAddEnglishCounterW(query, w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut util);
            let b = PdhAddEnglishCounterW(query, w!("\\GPU Adapter Memory(*)\\Dedicated Usage"), 0, &mut mem);
            if a != 0 || PdhCollectQueryData(query) != 0 {
                PdhCloseQuery(query);
                return None;
            }
            let (mut name, mut total) = (String::new(), 0u64);
            if let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>()
                && let Ok(ad) = f.EnumAdapters1(0)
                && let Ok(d) = ad.GetDesc1()
            {
                let n = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
                name = String::from_utf16_lossy(&d.Description[..n]);
                total = d.DedicatedVideoMemory as u64;
            }
            Some(Self { query, util, mem: if b == 0 { mem } else { PDH_HCOUNTER::default() }, name, total })
        }
    }

    fn sample(&self) -> Option<(f32, Option<u64>)> {
        // SAFETY: handles were created in `new` and live until Drop.
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let util = pdh_util(&read_array(self.util));
            let mem = (!self.mem.0.is_null()).then(|| pdh_bytes(&read_array(self.mem)));
            Some((util, mem))
        }
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        // SAFETY: query handle is valid and closed once.
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

/// Formatted counter array -> (instance name, value). Empty on any failure.
///
/// # Safety
/// `counter` must be a live PDH counter handle.
unsafe fn read_array(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
    let (mut size, mut count) = (0u32, 0u32);
    // SAFETY: first call only asks for the required buffer size.
    let st = unsafe { PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None) };
    if st != PDH_MORE_DATA || size == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u64; (size as usize).div_ceil(8)]; // u64 elements: 8-byte aligned for the item structs
    let p = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    // SAFETY: buffer is at least `size` bytes as requested; items are valid for `count` entries afterwards.
    unsafe {
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(p)) != 0 {
            return Vec::new();
        }
        std::slice::from_raw_parts(p, count as usize)
            .iter()
            .map(|it| {
                let v = if it.FmtValue.CStatus == 0 { it.FmtValue.Anonymous.doubleValue } else { 0.0 };
                (it.szName.to_string().unwrap_or_default(), v)
            })
            .collect()
    }
}

enum Backend {
    Nvml(Box<Nvml>, String),
    Pdh(Pdh),
    None,
}

impl Backend {
    fn init() -> Self {
        if let Ok(n) = Nvml::init()
            && let Ok(d) = n.device_by_index(0)
        {
            let name = d.name().unwrap_or_else(|_| "NVIDIA GPU".into());
            return Backend::Nvml(Box::new(n), name);
        }
        Pdh::new().map_or(Backend::None, Backend::Pdh)
    }

    fn sample(&self, hist: &mut VecDeque<f32>) -> Option<Gpu> {
        let mut g = Gpu::default();
        match self {
            Backend::Nvml(n, name) => {
                let d = n.device_by_index(0).ok()?;
                g.name = name.clone();
                g.source = "NVML";
                g.util = d.utilization_rates().ok().map(|u| u.gpu as f32);
                if let Ok(m) = d.memory_info() {
                    g.vram_used = Some(m.used);
                    g.vram_total = Some(m.total);
                }
                g.temp = d.temperature(TemperatureSensor::Gpu).ok().map(|t| t as f32);
                g.power = d.power_usage().ok().map(|mw| mw as f32 / 1000.0);
                g.clock = d.clock_info(Clock::Graphics).ok();
            }
            Backend::Pdh(p) => {
                let (u, m) = p.sample()?;
                g.name = p.name.clone();
                g.source = "PDH";
                g.util = Some(u);
                g.vram_used = m;
                g.vram_total = (p.total > 0).then_some(p.total);
            }
            Backend::None => return None,
        }
        if let Some(u) = g.util {
            if hist.len() >= HIST {
                hist.pop_front();
            }
            hist.push_back(u);
        }
        g.hist = hist.clone();
        Some(g)
    }
}

fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: valid out-pointer.
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    battery_from(s.ACLineStatus, s.BatteryFlag, s.BatteryLifePercent, s.BatteryLifeTime)
}

pub struct HwSampler {
    shared: Arc<Mutex<Arc<HwSnap>>>,
    level: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
    thread: Option<Thread>,
}

impl HwSampler {
    pub fn start(ctx: egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(Arc::new(HwSnap::default())));
        let (level, stop) = (Arc::new(AtomicU8::new(0)), Arc::new(AtomicBool::new(false)));
        let (s, l, st) = (shared.clone(), level.clone(), stop.clone());
        let thread = thread::Builder::new().name("hw".into()).spawn(move || run(&ctx, &s, &l, &st)).ok();
        Self { shared, level, stop, thread: thread.map(|h| h.thread().clone()) }
    }

    pub fn latest(&self) -> Arc<HwSnap> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// 0 = nothing visible (thread parked), 1 = Home card, 2 = Hardware tab.
    pub fn set_level(&self, v: u8) {
        if self.level.swap(v, Ordering::Relaxed) != v
            && let Some(t) = &self.thread
        {
            t.unpark();
        }
    }
}

impl Drop for HwSampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = &self.thread {
            t.unpark();
        }
    }
}

fn run(ctx: &egui::Context, shared: &Mutex<Arc<HwSnap>>, level: &AtomicU8, stop: &AtomicBool) {
    let backend = Backend::init();
    let mut hist = VecDeque::new();
    while !stop.load(Ordering::Relaxed) {
        if level.load(Ordering::Relaxed) == 0 {
            thread::park();
            continue;
        }
        let snap = HwSnap { ready: true, gpu: backend.sample(&mut hist), battery: battery() };
        *shared.lock().unwrap_or_else(|p| p.into_inner()) = Arc::new(snap);
        ctx.request_repaint();
        let wake = Instant::now() + EVERY;
        while !stop.load(Ordering::Relaxed) && level.load(Ordering::Relaxed) != 0 {
            let left = wake.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            thread::park_timeout(left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(n: &str, v: f64) -> (String, f64) {
        (n.to_string(), v)
    }

    #[test]
    fn battery_mapping() {
        assert_eq!(battery_from(1, 128, 255, u32::MAX), None); // desktop: no battery
        assert_eq!(battery_from(255, 255, 0, 0), None); // unknown
        let b = battery_from(1, 9, 80, u32::MAX).unwrap(); // high + charging
        assert!(b.charging && b.plugged && b.pct == Some(80) && b.secs_left.is_none());
        let b = battery_from(0, 1, 255, 7200).unwrap();
        assert!(!b.charging && b.pct.is_none() && b.secs_left == Some(7200));
    }

    #[test]
    fn pdh_mapping() {
        let e =
            [it("pid_1_luid_0_engtype_3D", 30.0), it("pid_2_luid_0_engtype_3D", 15.5), it("pid_1_engtype_Copy", 90.0)];
        assert_eq!(pdh_util(&e), 45.5);
        assert_eq!(pdh_util(&[it("engtype_3D", 400.0)]), 100.0);
        assert_eq!(pdh_util(&[it("engtype_3D", f64::NAN)]), 0.0);
        assert_eq!(pdh_bytes(&[it("a", 1000.0), it("b", -5.0), it("c", f64::NAN), it("d", 24.0)]), 1024);
    }
}
