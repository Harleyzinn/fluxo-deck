//! Wireless peripheral batteries (mouse / headset), in independent layers that never guess:
//!  1. Windows device property `DEVPKEY_Device_BatteryLevel` (SetupAPI), any present device.
//!  2. HID standard battery (usage page 0x84/0x85, usage 0x65 AbsoluteStateOfCharge / 0x66 RemainingCapacity),
//!     read with the documented GET_REPORT only (`HidD_GetFeature` / `HidD_GetInputReport`).
//!  3. Xenta mouse receivers (1D57:FA60 and siblings): they broadcast the level on their own, we only listen.
//!  4. Optional `headsetcontrol.exe` (detect-only) JSON output.
//!
//! The Redragon H510 dongle (040B:0897) does not pass the battery to the PC (see docs/PERIPHERALS.md).
//! Nothing is ever written to a device.

use eframe::egui;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::{CloseHandle, DEVPROPKEY, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    ReadFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, PCWSTR};

const VISIBLE_EVERY: Duration = Duration::from_secs(45);
const HIDDEN_EVERY: Duration = Duration::from_secs(180); // only while low-battery toasts are on
const RECEIVER: &str = "receptor 2.4 GHz";
const HELPER_URL: &str = "https://github.com/Sapd/HeadsetControl";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Mouse,
    Headset,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub role: Role,
    pub name: String,
    /// "VVVV:PPPP" when known
    pub id: String,
    pub pct: Option<u8>,
    pub charging: Option<bool>,
    pub source: &'static str,
    /// why there is no reading, or why the one shown is old (empty when it is current)
    pub reason: String,
}

#[derive(Clone, Default, Debug)]
pub struct Snap {
    pub ready: bool,
    pub devices: Vec<Device>,
    pub diag: Vec<String>,
    pub at: Option<chrono::DateTime<chrono::Local>>,
    pub helper_found: bool,
}

// ---------- pure logic ----------

pub fn classify(name: &str) -> Role {
    let n = name.to_lowercase();
    if ["headset", "headphone", "fone", "earbud", "earphone", "airpods", "buds"].iter().any(|k| n.contains(k)) {
        Role::Headset
    } else if ["mouse", "mice", "pointing", "trackball"].iter().any(|k| n.contains(k)) {
        Role::Mouse
    } else {
        Role::Other
    }
}

/// raw value in [min,max] -> 0..=100. None for an empty/inverted range or a value outside it.
pub fn scale_pct(raw: i64, min: i64, max: i64) -> Option<u8> {
    if max <= min || raw < min || raw > max {
        return None;
    }
    Some(((raw - min) * 100 / (max - min)) as u8)
}

/// Decode a HID battery value from a GET_REPORT buffer: `[report id, value (8 or 16 bit LE), ...]`.
/// shortcut: only the "single value right after the report id" layout, other layouts report None; upgrade
/// to HidP_GetUsageValue if a device with a multi-field report shows up.
pub fn decode_soc(report: &[u8], rid: u8, bits: u16, min: i64, max: i64) -> Option<u8> {
    if report.first() != Some(&rid) {
        return None;
    }
    let raw = match bits {
        8 => i64::from(*report.get(1)?),
        16 => i64::from(u16::from_le_bytes([*report.get(1)?, *report.get(2)?])),
        _ => return None,
    };
    scale_pct(raw, min, max)
}

/// Battery broadcast of a Xenta mouse receiver.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct XentaFrame {
    pub model: u8,
    pub pct: u8,
    pub charging: bool,
}

/// `[03, model, 40|41, state, level]`, state 1 = on battery, 2 = full, 3 = charging. Anything else the receiver
/// sends (e.g. `03 xx 01 00 00` when the link blinks) is not a battery level.
pub fn parse_xenta(r: &[u8]) -> Option<XentaFrame> {
    let &[3, model, 0x40 | 0x41, state @ 1..=3, level, ..] = r else { return None };
    // these two models count in tens
    let level = if matches!(model, 0x10 | 0xB3) { level.checked_mul(10)? } else { level };
    let pct = if state == 2 { 100 } else { level };
    (1..=100).contains(&pct).then_some(XentaFrame { model, pct, charging: state != 1 })
}

fn xenta_name(model: u8) -> &'static str {
    match model {
        0x02 => "Attack Shark X8 SE",
        0x06 => "Attack Shark X8 Plus",
        0x07 => "Attack Shark X11 SE",
        0x08 => "Attack Shark X8 Pro",
        0x0E => "Attack Shark G3 Pro",
        0x10 => "Attack Shark X6 / R1",
        0x24 => "Attack Shark V6",
        0x30 | 0x3D | 0x50 => "Delux M900 Pro",
        0x47 => "IO Nova SE",
        0x4E => "Attack Shark X3 Max",
        0x55 => "Attack Shark X11",
        0xBE => "Attack Shark X11 Pro",
        0xE5 => "Attack Shark V3 Pro",
        _ => tr!("Mouse sem fio", "Wireless mouse"),
    }
}

fn is_xenta(h: &HidIf) -> bool {
    h.vid == 0x1D57 && matches!(h.pid, 0xFA60 | 0xFA61 | 0xFA65) && h.page == 0x0A && h.caps.0 >= 5 && h.caps.1 == 0
}

/// A mouse that went to sleep keeps its last level, with the time it was read in `reason`.
fn keep_last(old: &Snap, new: &mut Snap) {
    for d in new.devices.iter_mut().filter(|d| d.source == RECEIVER && d.pct.is_none()) {
        let Some(o) = old.devices.iter().find(|o| o.id == d.id && o.source == RECEIVER && o.pct.is_some()) else {
            continue;
        };
        let at = old.at.map_or_else(String::new, |t| t.format(tr!(" às %H:%M", " at %H:%M")).to_string());
        d.reason = if o.reason.is_empty() {
            trf!("mouse parado; última leitura{at}", "mouse idle; last reading{at}")
        } else {
            o.reason.clone()
        };
        (d.name, d.pct) = (o.name.clone(), o.pct);
    }
}

/// HeadsetControl `--output json` (https://github.com/Sapd/HeadsetControl, `devices[].battery.{status,level}`).
pub fn parse_headsetcontrol(json: &str) -> Vec<Device> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    let Some(list) = v.get("devices").and_then(|d| d.as_array()) else { return Vec::new() };
    list.iter()
        .filter_map(|d| {
            let name = d.get("device").and_then(|x| x.as_str()).unwrap_or("Headset").to_string();
            let b = d.get("battery")?;
            let status = b.get("status").and_then(|x| x.as_str()).unwrap_or("");
            let level = b.get("level").and_then(|x| x.as_i64()).filter(|l| (0..=100).contains(l));
            let pct = if status == "BATTERY_UNAVAILABLE" { None } else { level.map(|l| l as u8) };
            let id = match (d.get("id_vendor").and_then(|x| x.as_str()), d.get("id_product").and_then(|x| x.as_str())) {
                (Some(a), Some(p)) => format!("{}:{}", a.trim_start_matches("0x"), p.trim_start_matches("0x")),
                _ => String::new(),
            };
            Some(Device {
                role: Role::Headset,
                name,
                id,
                pct,
                charging: Some(status == "BATTERY_CHARGING"),
                source: "HeadsetControl",
                reason: if pct.is_none() {
                    tr!("HeadsetControl não conseguiu ler a bateria", "HeadsetControl could not read the battery")
                        .into()
                } else {
                    String::new()
                },
            })
        })
        .collect()
}

/// Which low-battery threshold (20 or 10) was crossed going from `prev` to `now`; once per crossing.
pub fn crossing(prev: Option<u8>, now: u8, charging: bool) -> Option<u8> {
    if charging {
        return None;
    }
    let prev = prev.unwrap_or(100);
    [10u8, 20].into_iter().find(|&t| now <= t && prev > t)
}

// ---------- layer 1: Windows device property ----------

struct Dev {
    class: String,
    name: String,
    instance: String,
    battery: Option<u8>,
    charging: Option<bool>,
}

fn utf16(b: &[u8]) -> String {
    let w: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&w)
}

fn reg_str(h: HDEVINFO, d: &SP_DEVINFO_DATA, prop: SETUP_DI_REGISTRY_PROPERTY) -> String {
    let mut buf = [0u8; 512];
    // SAFETY: valid set/data and a local buffer.
    match unsafe { SetupDiGetDeviceRegistryPropertyW(h, d, prop, None, Some(&mut buf), None) } {
        Ok(()) => utf16(&buf),
        Err(_) => String::new(),
    }
}

fn dev_prop_u8(h: HDEVINFO, d: &SP_DEVINFO_DATA, pid: u32) -> Option<u8> {
    let key = DEVPROPKEY { fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5), pid };
    let (mut ty, mut buf) = (Default::default(), [0u8; 8]);
    // SAFETY: valid set/data, key and buffer.
    unsafe { SetupDiGetDevicePropertyW(h, d, &key, &mut ty, Some(&mut buf), None, 0).ok()? };
    Some(buf[0])
}

fn layer1() -> Vec<Dev> {
    let mut out = Vec::new();
    // SAFETY: SetupAPI enumeration over a handle we destroy below.
    unsafe {
        let Ok(h) = SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_ALLCLASSES) else {
            return out;
        };
        let mut i = 0;
        loop {
            let mut d = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(h, i, &mut d).is_err() {
                break;
            }
            i += 1;
            let class = reg_str(h, &d, SPDRP_CLASS);
            if !["Bluetooth", "HIDClass", "Mouse", "MEDIA", "AudioEndpoint", "Keyboard", "USB", "Xbox", "XboxComposite"]
                .contains(&class.as_str())
            {
                continue;
            }
            let mut name = reg_str(h, &d, SPDRP_FRIENDLYNAME);
            if name.is_empty() {
                name = reg_str(h, &d, SPDRP_DEVICEDESC);
            }
            let mut inst = [0u16; 260];
            let instance = if SetupDiGetDeviceInstanceIdW(h, &d, Some(&mut inst), None).is_ok() {
                String::from_utf16_lossy(&inst[..inst.iter().position(|c| *c == 0).unwrap_or(0)])
            } else {
                String::new()
            };
            let battery = dev_prop_u8(h, &d, 2).filter(|b| *b <= 100);
            let charging = dev_prop_u8(h, &d, 3).map(|c| c != 0);
            out.push(Dev { class, name, instance, battery, charging });
        }
        let _ = SetupDiDestroyDeviceInfoList(h);
    }
    out
}

// ---------- layer 2: HID ----------

struct HidIf {
    vid: u16,
    pid: u16,
    product: String,
    page: u16,
    usage: u16,
    caps: (u16, u16, u16), // input / output / feature report byte lengths
    soc: Option<u8>,
    soc_note: String,
    path: Vec<u16>,
}

fn open_query(path: &[u16]) -> Option<HANDLE> {
    // access 0 = query only (no read/write of the device's data stream)
    // SAFETY: path is NUL-terminated.
    let h = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .ok()?;
    (h != INVALID_HANDLE_VALUE).then_some(h)
}

/// Standard battery usages of one interface: read-only GET_REPORT for each matching value cap.
unsafe fn read_soc(h: HANDLE, pre: PHIDP_PREPARSED_DATA, caps: &HIDP_CAPS) -> (Option<u8>, String) {
    let mut note = String::new();
    for (ty, n, len) in [
        (HIDP_REPORT_TYPE(2), caps.NumberFeatureValueCaps, caps.FeatureReportByteLength),
        (HIDP_REPORT_TYPE(0), caps.NumberInputValueCaps, caps.InputReportByteLength),
    ] {
        let mut n = n;
        if n == 0 || len == 0 {
            continue;
        }
        let mut vc = vec![HIDP_VALUE_CAPS::default(); usize::from(n)];
        // SAFETY (whole fn): buffers sized from the caps the API returned.
        if unsafe { HidP_GetValueCaps(ty, vc.as_mut_ptr(), &mut n, pre) }.0 < 0 {
            continue;
        }
        for c in vc.iter().take(usize::from(n)) {
            // SAFETY: reading the union variant selected by IsRange.
            let usage = unsafe { if c.IsRange != 0 { c.Anonymous.Range.UsageMin } else { c.Anonymous.NotRange.Usage } };
            if !(c.UsagePage == 0x84 || c.UsagePage == 0x85) || !(usage == 0x65 || usage == 0x66) {
                continue;
            }
            let mut buf = vec![0u8; usize::from(len)];
            buf[0] = c.ReportID;
            let ok = unsafe {
                if ty.0 == 2 {
                    HidD_GetFeature(h, buf.as_mut_ptr().cast(), u32::from(len))
                } else {
                    HidD_GetInputReport(h, buf.as_mut_ptr().cast(), u32::from(len))
                }
            };
            if ok == 0 {
                note = trf!(
                    "uso 0x{:X}:0x{usage:X} existe mas GET_REPORT falhou",
                    "usage 0x{:X}:0x{usage:X} exists but GET_REPORT failed",
                    c.UsagePage
                );
                continue;
            }
            match decode_soc(&buf, c.ReportID, c.BitSize, i64::from(c.LogicalMin), i64::from(c.LogicalMax)) {
                Some(p) => return (Some(p), String::new()),
                None => {
                    note = trf!(
                        "uso 0x{:X}:0x{usage:X} com layout não suportado ({} bits)",
                        "usage 0x{:X}:0x{usage:X} with an unsupported layout ({} bits)",
                        c.UsagePage,
                        c.BitSize
                    )
                }
            }
        }
    }
    (None, note)
}

fn layer2() -> Vec<HidIf> {
    let mut out = Vec::new();
    // SAFETY: SetupAPI + HID calls with local buffers; handles closed below.
    unsafe {
        let guid = HidD_GetHidGuid();
        let Ok(set) = SetupDiGetClassDevsW(Some(&guid), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE)
        else {
            return out;
        };
        let mut i = 0;
        loop {
            let mut ifd =
                SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &guid, i, &mut ifd).is_err() {
                break;
            }
            i += 1;
            let mut need = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &ifd, None, 0, Some(&mut need), None);
            if need < 8 {
                continue;
            }
            let mut raw = vec![0u32; (need as usize).div_ceil(4)];
            let det = raw.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*det).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &ifd, Some(det), need, None, None).is_err() {
                continue;
            }
            // DevicePath is NUL-terminated inside `raw`
            let path = std::slice::from_raw_parts(
                std::ptr::addr_of!((*det).DevicePath).cast::<u16>(),
                (need as usize - 4) / 2,
            );
            let Some(h) = open_query(path) else { continue };
            let mut at = HIDD_ATTRIBUTES { Size: size_of::<HIDD_ATTRIBUTES>() as u32, ..Default::default() };
            let mut prod = [0u16; 128];
            let _ = HidD_GetProductString(h, prod.as_mut_ptr().cast(), 256);
            if HidD_GetAttributes(h, &mut at) != 0 {
                let mut pre = PHIDP_PREPARSED_DATA::default();
                let (mut caps, mut soc) = (HIDP_CAPS::default(), (None, String::new()));
                if HidD_GetPreparsedData(h, &mut pre) != 0 {
                    if HidP_GetCaps(pre, &mut caps).0 >= 0 {
                        soc = read_soc(h, pre, &caps);
                    }
                    let _ = HidD_FreePreparsedData(pre);
                }
                out.push(HidIf {
                    vid: at.VendorID,
                    pid: at.ProductID,
                    product: String::from_utf16_lossy(&prod[..prod.iter().position(|c| *c == 0).unwrap_or(0)]),
                    page: caps.UsagePage,
                    usage: caps.Usage,
                    caps: (caps.InputReportByteLength, caps.OutputReportByteLength, caps.FeatureReportByteLength),
                    soc: soc.0,
                    soc_note: soc.1,
                    path: path.to_vec(),
                });
            }
            let _ = CloseHandle(h);
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

// ---------- layer 3: Xenta mouse receivers (listen only) ----------

/// Waits for the broadcast (one every ~2 s). Two equal frames in a row are required: every link-up starts with
/// a false 100 %. Blocks up to 7 s, so only the sampler thread may call it. `raw` gets each frame for the diagnostics.
fn listen_xenta(path: &[u16], raw: &mut Vec<String>) -> Result<XentaFrame, String> {
    // SAFETY: NUL-terminated path; `ov`, `ev` and `buf` outlive every pending read, because a read that did not
    // finish is cancelled and then waited for before the next loop turn or the return.
    unsafe {
        let h = CreateFileW(
            PCWSTR(path.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            None,
        )
        .map_err(|e| trf!("não consegui abrir o receptor: {}", "could not open the receiver: {}", e.message()))?;
        let Ok(ev) = CreateEventW(None, true, false, None) else {
            let _ = CloseHandle(h);
            return Err(tr!("sem evento do Windows", "no Windows event").into());
        };
        let end = Instant::now() + Duration::from_secs(7);
        let mut last = None;
        let mut out = Err(tr!(
            "o mouse não está transmitindo (desligado ou dormindo)",
            "the mouse is not transmitting (off or asleep)"
        )
        .to_string());
        loop {
            let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
            if left == 0 {
                break;
            }
            let mut buf = [0u8; 64];
            let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
            let mut n = 0u32;
            let started = ReadFile(h, Some(&mut buf), None, Some(&mut ov));
            if let Err(e) = started
                && e.code() != windows::Win32::Foundation::ERROR_IO_PENDING.to_hresult()
            {
                out = Err(trf!("falha ao ler o receptor: {}", "could not read the receiver: {}", e.message()));
                break;
            }
            if WaitForSingleObject(ev, left) != WAIT_OBJECT_0 {
                let _ = CancelIoEx(h, Some(&ov));
            }
            if GetOverlappedResult(h, &ov, &mut n, true).is_err() {
                break; // timed out or unplugged
            }
            let r = &buf[..(n as usize).min(buf.len())];
            raw.push(r.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
            let Some(f) = parse_xenta(r) else { continue };
            if last == Some(f) {
                out = Ok(f);
                break;
            }
            last = Some(f);
        }
        let _ = CloseHandle(ev);
        let _ = CloseHandle(h);
        out
    }
}

// ---------- layer 4: HeadsetControl (detect-only) ----------

fn find_helper() -> Option<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        dirs.insert(0, d);
    }
    dirs.into_iter().map(|d| d.join("headsetcontrol.exe")).find(|p| p.is_file())
}

fn run_helper(exe: &std::path::Path) -> Result<Vec<Device>, String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut child = Command::new(exe)
        .args(["-b", "--output", "json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or(tr!("sem stdout", "no stdout"))?;
    let reader = thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut s);
        s
    });
    let end = Instant::now() + Duration::from_secs(5);
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            return Err(tr!("tempo esgotado", "timed out").into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok(parse_headsetcontrol(&reader.join().unwrap_or_default()))
}

// ---------- merge ----------

fn vp(v: u16, p: u16) -> String {
    format!("{v:04X}:{p:04X}")
}

pub fn gather() -> Snap {
    let (l1, l2) = (layer1(), layer2());
    let mut diag = vec![trf!(
        "Camada 1 (propriedade de bateria do Windows): {} dispositivos de classes relevantes, {} com leitura",
        "Layer 1 (Windows battery property): {} devices of relevant classes, {} with a reading",
        l1.len(),
        l1.iter().filter(|d| d.battery.is_some()).count()
    )];
    let mut devices: Vec<Device> = Vec::new();
    for d in &l1 {
        diag.push(trf!(
            "  [{}] {} ({}) bateria={}",
            "  [{}] {} ({}) battery={}",
            d.class,
            d.name,
            d.instance,
            d.battery.map_or("—".into(), |b| format!("{b}%"))
        ));
        if let Some(b) = d.battery {
            devices.push(Device {
                role: classify(&d.name),
                name: d.name.clone(),
                id: String::new(),
                pct: Some(b),
                charging: d.charging,
                source: "Windows",
                reason: String::new(),
            });
        }
    }
    diag.push(trf!(
        "Camada 2 (HID padrão 0x84/0x85): {} interfaces HID",
        "Layer 2 (standard HID 0x84/0x85): {} HID interfaces",
        l2.len()
    ));
    let mut groups: Vec<(u16, u16)> = Vec::new();
    for h in &l2 {
        diag.push(format!(
            "  {} page=0x{:X} usage=0x{:X} in/out/feat={}/{}/{} '{}' soc={} {}",
            vp(h.vid, h.pid),
            h.page,
            h.usage,
            h.caps.0,
            h.caps.1,
            h.caps.2,
            h.product,
            h.soc.map_or("—".into(), |s| format!("{s}%")),
            h.soc_note
        ));
        if !groups.contains(&(h.vid, h.pid)) {
            groups.push((h.vid, h.pid));
        }
    }
    for (vid, pid) in groups {
        let ifs: Vec<&HidIf> = l2.iter().filter(|h| h.vid == vid && h.pid == pid).collect();
        let name = ifs.iter().map(|h| h.product.as_str()).find(|p| !p.is_empty()).unwrap_or("").to_string();
        let low = name.to_lowercase();
        if low.contains("virtual") {
            continue; // software HID (e.g. Feizhi/Steam), not a physical device
        }
        let role = if classify(&name) == Role::Headset {
            Role::Headset
        } else if ifs.iter().any(|h| h.page == 1 && h.usage == 2)
            && !low.contains("keyboard")
            && !low.contains("teclado")
        {
            Role::Mouse
        } else {
            classify(&name)
        };
        let id = vp(vid, pid);
        let note = ifs.iter().map(|h| h.soc_note.as_str()).find(|n| !n.is_empty()).unwrap_or("");
        if let Some(x) = ifs.iter().find(|h| is_xenta(h)) {
            let mut raw = Vec::new();
            let got = listen_xenta(&x.path, &mut raw);
            diag.push(trf!(
                "  {id} receptor Xenta, só escuta: [{}] -> {got:?}",
                "  {id} Xenta receiver, listening only: [{}] -> {got:?}",
                raw.join(" | ")
            ));
            let (name, pct, charging, reason) = match got {
                Ok(f) => (xenta_name(f.model).to_string(), Some(f.pct), Some(f.charging), String::new()),
                Err(e) => (if name.is_empty() { format!("Mouse {id}") } else { name }, None, None, e),
            };
            devices.push(Device { role: Role::Mouse, name, id, pct, charging, source: RECEIVER, reason });
        } else if let Some(p) = ifs.iter().find_map(|h| h.soc) {
            devices.push(Device {
                role,
                name: if name.is_empty() { id.clone() } else { name },
                id,
                pct: Some(p),
                charging: None,
                source: tr!("HID padrão", "standard HID"),
                reason: String::new(),
            });
        } else if role != Role::Other {
            let why = if (vid, pid) == (0x040B, 0x0897) {
                tr!("o receptor USB deste headset não repassa a bateria ao PC; o nível só chega ao Windows por Bluetooth", "this headset's USB receiver does not pass the battery on to the PC; the level only reaches Windows over Bluetooth")
                    .to_string()
            } else if note.is_empty() {
                trf!(
                    "sem relatório padrão de bateria no HID; o receptor {id} usa protocolo proprietário não documentado",
                    "no standard battery report over HID; receiver {id} uses an undocumented proprietary protocol"
                )
            } else {
                note.to_string()
            };
            devices.push(Device {
                role,
                name: if name.is_empty() { format!("Mouse {id}") } else { name },
                id,
                pct: None,
                charging: None,
                source: "HID",
                reason: why,
            });
        }
    }
    for d in l1.iter().filter(|d| d.class == "MEDIA" && classify(&d.name) == Role::Headset) {
        let n = d.name.to_lowercase();
        if !devices.iter().any(|x| {
            x.role == Role::Headset && (x.name.to_lowercase().contains(&n) || n.contains(&x.name.to_lowercase()))
        }) {
            devices.push(Device {
                role: Role::Headset,
                name: d.name.clone(),
                id: String::new(),
                pct: None,
                charging: None,
                source: tr!("áudio", "audio"),
                reason: tr!(
                    "dispositivo de áudio sem propriedade de bateria",
                    "audio device without a battery property"
                )
                .into(),
            });
        }
    }
    let helper = find_helper();
    diag.push(match &helper {
        None => trf!(
            "Camada 4 (HeadsetControl): headsetcontrol.exe não encontrado no PATH nem ao lado do Deck ({HELPER_URL})",
            "Layer 4 (HeadsetControl): headsetcontrol.exe not found in PATH or next to the Deck ({HELPER_URL})"
        ),
        Some(p) => trf!("Camada 4 (HeadsetControl): {}", "Layer 4 (HeadsetControl): {}", p.display()),
    });
    if let Some(p) = &helper {
        match run_helper(p) {
            Ok(list) => {
                diag.push(trf!(
                    "  HeadsetControl devolveu {} dispositivo(s)",
                    "  HeadsetControl returned {} device(s)",
                    list.len()
                ));
                for hc in list.into_iter().filter(|d| d.pct.is_some()) {
                    match devices.iter_mut().find(|d| d.role == Role::Headset && d.pct.is_none()) {
                        Some(slot) => *slot = hc,
                        None => devices.push(hc),
                    }
                }
            }
            Err(e) => diag.push(trf!("  HeadsetControl falhou: {e}", "  HeadsetControl failed: {e}")),
        }
    }
    for d in devices
        .iter_mut()
        .filter(|d| d.role == Role::Headset && d.pct.is_none() && d.source != "HeadsetControl" && d.id != "040B:0897")
    {
        if helper.is_none() {
            d.reason.push_str(tr!(
                "; instale o HeadsetControl para tentar (veja o link abaixo)",
                "; install HeadsetControl to try (see the link below)"
            ));
        } else {
            d.reason.push_str(tr!(
                "; o HeadsetControl está instalado, mas não leu este headset",
                "; HeadsetControl is installed but did not read this headset"
            ));
        }
    }
    Snap { ready: true, devices, diag, at: Some(chrono::Local::now()), helper_found: helper.is_some() }
}

// ---------- sampler thread ----------

pub struct PeriphSampler {
    shared: Arc<Mutex<Arc<Snap>>>,
    level: Arc<AtomicU8>,
    notify: Arc<AtomicBool>,
    refresh: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<Thread>,
}

impl PeriphSampler {
    pub fn start(ctx: egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(Arc::new(Snap::default())));
        let (level, notify) = (Arc::new(AtomicU8::new(0)), Arc::new(AtomicBool::new(true)));
        let (refresh, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (s, l, n, r, st) = (shared.clone(), level.clone(), notify.clone(), refresh.clone(), stop.clone());
        let thread = thread::Builder::new().name("periph".into()).spawn(move || run(&ctx, &s, &l, &n, &r, &st)).ok();
        Self { shared, level, notify, refresh, stop, thread: thread.map(|h| h.thread().clone()) }
    }

    pub fn latest(&self) -> Arc<Snap> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn wake(&self) {
        if let Some(t) = &self.thread {
            t.unpark();
        }
    }

    /// 0 = nothing visible, 1 = Home card or the tab.
    pub fn set_level(&self, v: u8) {
        if self.level.swap(v, Ordering::Relaxed) != v {
            self.wake();
        }
    }

    pub fn set_notify(&self, on: bool) {
        if self.notify.swap(on, Ordering::Relaxed) != on {
            self.wake();
        }
    }

    pub fn refresh(&self) {
        self.refresh.store(true, Ordering::Relaxed);
        self.wake();
    }
}

impl Drop for PeriphSampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.wake();
    }
}

fn run(
    ctx: &egui::Context,
    shared: &Mutex<Arc<Snap>>,
    level: &AtomicU8,
    notify: &AtomicBool,
    refresh: &AtomicBool,
    stop: &AtomicBool,
) {
    let mut last: Option<Instant> = None;
    let mut prev: HashMap<String, u8> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        let (visible, toasts) = (level.load(Ordering::Relaxed) != 0, notify.load(Ordering::Relaxed));
        if !visible && !toasts {
            thread::park();
            continue;
        }
        let every = if visible { VISIBLE_EVERY } else { HIDDEN_EVERY };
        let left = last.map_or(Duration::ZERO, |t| every.saturating_sub(t.elapsed()));
        if left.is_zero() || refresh.swap(false, Ordering::Relaxed) {
            let mut snap = gather();
            keep_last(&shared.lock().unwrap_or_else(|p| p.into_inner()).clone(), &mut snap);
            if toasts {
                for d in &snap.devices {
                    let Some(p) = d.pct else { continue };
                    if let Some(t) = crossing(prev.get(&d.name).copied(), p, d.charging == Some(true)) {
                        let msg =
                            trf!("Bateria baixa ({t}%): {} está em {p}%", "Low battery ({t}%): {} is at {p}%", d.name);
                        if let Err(e) = notify_rust::Notification::new().summary("Deck").body(&msg).show() {
                            crate::store::log_line(&format!("toast failed: {e}"));
                        }
                    }
                    prev.insert(d.name.clone(), p);
                }
            }
            *shared.lock().unwrap_or_else(|p| p.into_inner()) = Arc::new(snap);
            last = Some(Instant::now());
            ctx.request_repaint();
            continue;
        }
        thread::park_timeout(left);
    }
}

pub const fn helper_url() -> &'static str {
    HELPER_URL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale() {
        assert_eq!(scale_pct(50, 0, 100), Some(50));
        assert_eq!(scale_pct(128, 0, 255), Some(50));
        assert_eq!(scale_pct(5, 0, 0), None);
        assert_eq!(scale_pct(300, 0, 255), None);
        assert_eq!(scale_pct(-1, 0, 100), None);
    }

    #[test]
    fn roles() {
        assert_eq!(classify("H510-PRO Wireless headset"), Role::Headset);
        assert_eq!(classify("Fones de ouvido (X)"), Role::Headset);
        assert_eq!(classify("Feizhi Pointing Device"), Role::Mouse);
        assert_eq!(classify("HID-compliant mouse"), Role::Mouse);
        assert_eq!(classify("Xbox Gamepad"), Role::Other);
    }

    #[test]
    fn hid_fixture() {
        assert_eq!(decode_soc(&[0x05, 80], 5, 8, 0, 100), Some(80)); // report 5, 80 %
        assert_eq!(decode_soc(&[0x05, 0xFF, 0x00], 5, 16, 0, 255), Some(100));
        assert_eq!(decode_soc(&[0x06, 80], 5, 8, 0, 100), None); // wrong report id
        assert_eq!(decode_soc(&[0x05], 5, 8, 0, 100), None); // truncated
        assert_eq!(decode_soc(&[0x05, 80], 5, 12, 0, 100), None); // odd width
        assert_eq!(decode_soc(&[0x05, 200], 5, 8, 0, 100), None); // out of logical range
    }

    #[test]
    fn xenta_frames() {
        let ok = |model, pct, charging| Some(XentaFrame { model, pct, charging });
        assert_eq!(parse_xenta(&[3, 0x55, 0x40, 1, 69]), ok(0x55, 69, false));
        assert_eq!(parse_xenta(&[3, 0x24, 0x41, 3, 81]), ok(0x24, 81, true));
        assert_eq!(parse_xenta(&[3, 0x55, 0x40, 2, 97]), ok(0x55, 100, true)); // full, on the cable
        assert_eq!(parse_xenta(&[3, 0x10, 0x40, 1, 7]), ok(0x10, 70, false)); // counts in tens
        assert_eq!(parse_xenta(&[3, 0xE5, 1, 0, 0]), None); // link blink, not 0 %
        assert_eq!(parse_xenta(&[3, 0x55, 0x40, 1, 0]), None);
        assert_eq!(parse_xenta(&[3, 0x55, 0x40, 1, 101]), None);
        assert_eq!(parse_xenta(&[3, 0x10, 0x40, 1, 200]), None);
        assert_eq!(parse_xenta(&[2, 0x55, 0x40, 1, 69]), None);
        assert_eq!(parse_xenta(&[3, 0x55, 0x40, 1]), None);
    }

    #[test]
    fn sleeping_mouse_keeps_its_last_level() {
        let snap = |pct, name: &str, reason: &str| Snap {
            devices: vec![Device {
                role: Role::Mouse,
                name: name.into(),
                id: "1D57:FA60".into(),
                pct,
                charging: None,
                source: RECEIVER,
                reason: reason.into(),
            }],
            at: Some(chrono::Local::now()),
            ..Default::default()
        };
        let mut b = snap(None, "2.4G", "dormindo");
        keep_last(&snap(Some(85), "X11", ""), &mut b);
        assert_eq!((b.devices[0].pct, b.devices[0].name.as_str()), (Some(85), "X11"));
        let first = b.devices[0].reason.clone();
        assert!(first.starts_with("mouse parado; última leitura às "));
        let mut c = snap(None, "2.4G", "dormindo"); // still asleep: the original time stays
        keep_last(&b, &mut c);
        assert_eq!(c.devices[0].reason, first);
        let mut d = snap(Some(84), "X11", ""); // awake again
        keep_last(&c, &mut d);
        assert_eq!((d.devices[0].pct, d.devices[0].reason.as_str()), (Some(84), ""));
        let mut e = snap(None, "2.4G", "dormindo"); // never read
        keep_last(&Snap::default(), &mut e);
        assert_eq!(e.devices[0].pct, None);
    }

    #[test]
    fn headsetcontrol_json() {
        let j = r#"{"name":"HeadsetControl","devices":[{"status":"success","device":"Arctis 7","vendor":"SteelSeries","id_vendor":"0x1038","id_product":"0x12ad","battery":{"status":"BATTERY_CHARGING","level":55}},{"device":"X","battery":{"status":"BATTERY_UNAVAILABLE","level":-1}}]}"#;
        let d = parse_headsetcontrol(j);
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].pct, d[0].charging, d[0].id.as_str()), (Some(55), Some(true), "1038:12ad"));
        assert_eq!(d[1].pct, None);
        assert!(parse_headsetcontrol("garbage").is_empty());
    }

    #[test]
    fn toast_crossings() {
        assert_eq!(crossing(Some(25), 20, false), Some(20));
        assert_eq!(crossing(Some(20), 19, false), None); // already below
        assert_eq!(crossing(Some(15), 10, false), Some(10));
        assert_eq!(crossing(Some(25), 8, false), Some(10)); // jumped both: most urgent only
        assert_eq!(crossing(Some(25), 8, true), None); // charging
        assert_eq!(crossing(None, 15, false), Some(20)); // first sample already low
        assert_eq!(crossing(None, 60, false), None);
    }

    /// `cargo test dump -- --ignored --nocapture`: read-only enumeration of this machine.
    #[test]
    #[ignore]
    fn dump() {
        let s = gather();
        for l in &s.diag {
            println!("{l}");
        }
        for d in &s.devices {
            println!("{d:?}");
        }
    }
}
