//! Utility tools: launchers, clipboard history, latency monitor, speed test, QR codes.

pub mod clipboard;
pub mod launcher;
pub mod ping;
pub mod qr;
pub mod speed;

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolsCfg {
    pub clip_capture: bool,
    /// opt-in: clipboard history is written to disk (default OFF)
    pub clip_save: bool,
    pub ping_enabled: bool,
    pub ping_hosts: Vec<String>,
}

impl Default for ToolsCfg {
    fn default() -> Self {
        Self {
            clip_capture: true,
            clip_save: false,
            ping_enabled: true,
            ping_hosts: vec!["1.1.1.1".into(), "8.8.8.8".into()],
        }
    }
}

/// "UI drew me recently" marker: workers only run (and repaint) while the UI keeps touching it.
#[derive(Default)]
pub struct Seen(AtomicU64);

fn now_ms() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

impl Seen {
    pub fn touch(&self) {
        self.0.store(now_ms(), Relaxed);
    }

    pub fn recent(&self, within_ms: u64) -> bool {
        let t = self.0.load(Relaxed);
        t != 0 && now_ms().saturating_sub(t) <= within_ms
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
