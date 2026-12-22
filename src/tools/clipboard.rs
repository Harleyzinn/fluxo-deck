//! Clipboard history. A worker polls GetClipboardSequenceNumber (~400 ms) only while capture is enabled.
//! Text is kept (last 50 + pins, de-duplicated); images are listed as dimensions only; anything flagged
//! by password managers (Exclude.../CanIncludeInClipboardHistory=0) is skipped.

use super::{Seen, wide};
use crate::store;
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::Duration;

pub const MAX_UNPINNED: usize = 50;
const MAX_TEXT: usize = 100_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Kind {
    Text(String),
    Image { w: u32, h: u32, len: usize },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub pinned: bool,
    pub at: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    items: Vec<Entry>,
}

/// Newest first. Equal content moves to the top (keeping its pin); unpinned entries are capped.
pub fn push(list: &mut Vec<Entry>, mut e: Entry) {
    if let Some(i) = list.iter().position(|x| x.kind == e.kind) {
        e.pinned |= list[i].pinned;
        list.remove(i);
    }
    list.insert(0, e);
    let mut n = 0;
    list.retain(|x| {
        if !x.pinned {
            n += 1;
        }
        x.pinned || n <= MAX_UNPINNED
    });
}

pub struct Shared {
    pub list: Mutex<Vec<Entry>>,
    pub capture: AtomicBool,
    pub save: AtomicBool,
    pub seen: Seen,
    quit: AtomicBool,
    path: PathBuf,
}

impl Shared {
    pub fn items(&self) -> Vec<Entry> {
        self.list.lock().map(|l| l.clone()).unwrap_or_default()
    }

    pub fn edit(&self, f: impl FnOnce(&mut Vec<Entry>)) {
        if let Ok(mut l) = self.list.lock() {
            f(&mut l);
            self.persist(&l);
        }
    }

    fn persist(&self, l: &[Entry]) {
        if self.save.load(Relaxed)
            && let Err(e) = store::save_atomic(&self.path, &Saved { items: l.to_vec() })
        {
            store::log_line(&format!("clipboard history save failed: {e}"));
        }
    }

    /// Opt-in toggled: write now, or delete the file when turned off.
    pub fn set_save(&self, on: bool) {
        self.save.store(on, Relaxed);
        if on {
            self.edit(|_| {});
        } else {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub struct ClipWorker {
    pub shared: Arc<Shared>,
    th: Thread,
}

impl ClipWorker {
    pub fn start(ctx: Context, dir: PathBuf, capture: bool, save: bool) -> (Self, Option<String>) {
        let path = dir.join("tools_clipboard.json");
        let (mut list, mut warn) = (Vec::new(), None);
        if save {
            let l = store::load_or_default::<Saved>(&path);
            list = l.value.items;
            warn = l.warning;
        }
        let shared = Arc::new(Shared {
            list: Mutex::new(list),
            capture: AtomicBool::new(capture),
            save: AtomicBool::new(save),
            seen: Seen::default(),
            quit: AtomicBool::new(false),
            path,
        });
        let sh = shared.clone();
        let th = std::thread::spawn(move || run(&sh, &ctx)).thread().clone();
        (Self { shared, th }, warn)
    }

    pub fn set_capture(&self, on: bool) {
        self.shared.capture.store(on, Relaxed);
        self.th.unpark();
    }

    pub fn stop(&self) {
        self.shared.quit.store(true, Relaxed);
        self.th.unpark();
    }
}

// ---------------------------------------------------------------- Win32 reading

enum Clip {
    Text(String),
    Image(u32, u32, usize),
    Skip,
}

struct Fmts {
    exclude: u32,
    can_include: u32,
}

fn run(sh: &Shared, ctx: &Context) {
    use windows_sys::Win32::System::DataExchange::{GetClipboardSequenceNumber, RegisterClipboardFormatW};
    // SAFETY: plain calls with NUL-terminated wide strings.
    let fm = unsafe {
        Fmts {
            exclude: RegisterClipboardFormatW(wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr()),
            can_include: RegisterClipboardFormatW(wide("CanIncludeInClipboardHistory").as_ptr()),
        }
    };
    let mut last = 0u32;
    let mut was_on = false;
    while !sh.quit.load(Relaxed) {
        if !sh.capture.load(Relaxed) {
            was_on = false;
            std::thread::park();
            continue;
        }
        // SAFETY: no preconditions.
        let seq = unsafe { GetClipboardSequenceNumber() };
        if !was_on {
            was_on = true; // what was copied while paused is not captured
            last = seq;
        } else if seq != last {
            last = seq;
            let kind = match read(&fm) {
                Clip::Text(t) if !t.trim().is_empty() => Some(Kind::Text(t)),
                Clip::Image(w, h, len) => Some(Kind::Image { w, h, len }),
                _ => None,
            };
            if let Some(kind) = kind {
                let e = Entry { kind, pinned: false, at: chrono::Local::now().format("%H:%M").to_string() };
                sh.edit(|l| push(l, e));
                if sh.seen.recent(2000) {
                    ctx.request_repaint();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

fn read(fm: &Fmts) -> Clip {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    const CF_DIB: u32 = 8;
    // SAFETY (whole block): the clipboard is opened/closed in this function; HGLOBALs from
    // GetClipboardData stay valid until CloseClipboard and are only read while locked, within GlobalSize.
    unsafe {
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if !opened {
            return Clip::Skip;
        }
        let out = (|| {
            if IsClipboardFormatAvailable(fm.exclude) != 0 {
                return Clip::Skip;
            }
            if IsClipboardFormatAvailable(fm.can_include) != 0 {
                let h = GetClipboardData(fm.can_include);
                if !h.is_null() {
                    let p = GlobalLock(h).cast::<u32>();
                    if !p.is_null() {
                        let v = if GlobalSize(h) >= 4 { p.read_unaligned() } else { 1 };
                        GlobalUnlock(h);
                        if v == 0 {
                            return Clip::Skip;
                        }
                    }
                }
            }
            if IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 {
                let h = GetClipboardData(CF_UNICODETEXT);
                if h.is_null() {
                    return Clip::Skip;
                }
                let p = GlobalLock(h).cast::<u16>();
                if p.is_null() {
                    return Clip::Skip;
                }
                let max = GlobalSize(h) / 2;
                let mut n = 0;
                while n < max && n < MAX_TEXT && p.add(n).read_unaligned() != 0 {
                    n += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                GlobalUnlock(h);
                return Clip::Text(s);
            }
            if IsClipboardFormatAvailable(CF_DIB) != 0 {
                let h = GetClipboardData(CF_DIB);
                if h.is_null() {
                    return Clip::Skip;
                }
                let len = GlobalSize(h);
                let p = GlobalLock(h).cast::<u8>();
                if p.is_null() || len < 12 {
                    return Clip::Skip;
                }
                // BITMAPINFOHEADER: width at 4, height at 8 (negative = top-down)
                let w = p.add(4).cast::<i32>().read_unaligned();
                let hh = p.add(8).cast::<i32>().read_unaligned();
                GlobalUnlock(h);
                return Clip::Image(w.unsigned_abs(), hh.unsigned_abs(), len);
            }
            Clip::Skip
        })();
        CloseClipboard();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Entry {
        Entry { kind: Kind::Text(s.into()), pinned: false, at: String::new() }
    }

    #[test]
    fn dedupes_caps_and_keeps_pins() {
        let mut l = Vec::new();
        push(&mut l, t("a"));
        push(&mut l, t("b"));
        push(&mut l, t("a"));
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].kind, Kind::Text("a".into()));
        l[1].pinned = true; // "b"
        push(&mut l, Entry { pinned: false, ..t("b") });
        assert!(l[0].pinned, "re-copy keeps the pin");
        for i in 0..80 {
            push(&mut l, t(&format!("x{i}")));
        }
        assert_eq!(l.iter().filter(|e| !e.pinned).count(), MAX_UNPINNED);
        assert!(l.iter().any(|e| e.pinned && e.kind == Kind::Text("b".into())));
    }
}
