//! JSON persistence: atomic writes, corrupt files are moved to `.bak` and replaced by defaults.

use crate::nn::train::NnConfig;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub struct Loaded<T> {
    pub value: T,
    /// Human readable note when something went wrong (shown as a toast).
    pub warning: Option<String>,
}

/// Directory for app state (`%APPDATA%\deck\data` on Windows).
pub fn data_dir() -> PathBuf {
    match directories::ProjectDirs::from("", "", "deck") {
        Some(d) => d.data_dir().to_path_buf(),
        None => PathBuf::from(".deck"),
    }
}

/// Append one timestamped line to `crash.log` (best effort, never fails).
pub fn log_line(msg: &str) {
    let dir = data_dir();
    let _ = fs::create_dir_all(&dir);
    let line = format!("{} {msg}\n", chrono::Local::now().to_rfc3339());
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("crash.log"))
        .and_then(|mut f| f.write_all(line.as_bytes()));
}

/// Window geometry guard. `area` = [left, top, right, bottom] of the visible desktop.
/// Returns None (let the OS place the window) unless at least 100x60 px of the window is inside it.
pub fn visible_pos(pos: [f32; 2], size: [f32; 2], area: [f32; 4]) -> Option<[f32; 2]> {
    let w = (pos[0] + size[0]).min(area[2]) - pos[0].max(area[0]);
    let h = (pos[1] + size[1]).min(area[3]) - pos[1].max(area[1]);
    (w >= 100.0 && h >= 60.0).then_some(pos)
}

/// Write `value` as pretty JSON via tmp file + rename, so a crash never leaves a half file.
pub fn save_atomic<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Load `path`. Missing file -> default, no warning. Unreadable/corrupt -> file is renamed
/// to `<name>.bak` (overwriting an older one) and defaults are returned with a warning.
pub fn load_or_default<T: DeserializeOwned + Default>(path: &Path) -> Loaded<T> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Loaded { value: T::default(), warning: None };
        }
        Err(e) => {
            return Loaded {
                value: T::default(),
                warning: Some(trf!("Não consegui ler {}: {e}", "Could not read {}: {e}", path.display())),
            };
        }
    };
    match serde_json::from_slice::<T>(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)) {
        // tolerate a Notepad BOM
        Ok(value) => Loaded { value, warning: None },
        Err(e) => {
            let bak = path.with_extension("bak");
            let _ = fs::remove_file(&bak);
            let moved = fs::rename(path, &bak).is_ok();
            let msg = if moved {
                trf!(
                    "Arquivo corrompido ({e}); salvei cópia em {} e comecei vazio.",
                    "Corrupt file ({e}); I kept a copy in {} and started empty.",
                    bak.display()
                )
            } else {
                trf!("Arquivo corrompido ({e}); comecei vazio.", "Corrupt file ({e}); I started empty.")
            };
            Loaded { value: T::default(), warning: Some(msg) }
        }
    }
}

// ---------------------------------------------------------------- data models

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Task {
    pub text: String,
    pub done: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NotesData {
    pub tasks: Vec<Task>,
    pub notes: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// position in `theme::THEMES`
    pub theme: usize,
    pub accent: usize,
    pub ui_scale: f32,
    /// borderless fullscreen on this monitor index (None = normal window)
    pub monitor: Option<usize>,
    pub always_on_top: bool,
    pub start_maximized: bool,
    pub refresh_ms: u64,
    pub world_clocks: Vec<String>,
    pub pomo_work: u32,
    pub pomo_short: u32,
    pub pomo_long: u32,
    pub pomo_cycles: u32,
    pub window_pos: Option<[f32; 2]>,
    pub window_size: Option<[f32; 2]>,
    pub last_tab: usize,
    /// native Windows toast when a timer/pomodoro finishes
    pub notify_windows: bool,
    /// low-battery toast (20 % / 10 %) for mouse / headset
    pub notify_battery: bool,
    pub nn: NnConfig,
    pub auto_update: bool,
    pub ignored_version: String,
    /// Home cards the user turned off (keys from `tabs::home::CARDS`)
    pub home_hidden: Vec<String>,
    /// Home cards in the user's order; the ones not listed come after, in the default order
    pub home_order: Vec<String>,
    /// side menu, same rules, with keys from `Tab::key`
    pub tabs_hidden: Vec<String>,
    pub tabs_order: Vec<String>,
    /// show the full-window clock after this many idle minutes (0 = never)
    pub clock_after_min: u32,
    /// remind to stand up after this many minutes at the PC (0 = never)
    pub break_every_min: u32,
    /// warn when a disk or the memory is almost full
    pub notify_low: bool,
    /// quiet, light screen while another program fills a whole monitor
    pub game_mode: bool,
    pub english: bool,
    /// the first-opening questions were answered (files from before them count as answered)
    pub setup_done: bool,
    /// id in theme::catalog or in my_themes; empty in older files, where the theme number is the choice
    pub look: String,
    pub my_themes: Vec<crate::theme::MyTheme>,
    pub fav_themes: Vec<String>,
    /// None = where the theme puts it
    pub nav: Option<crate::theme::Nav>,
    pub auto_theme: AutoTheme,
    pub day_theme: String,
    pub night_theme: String,
    /// hours when each one starts
    pub day_from: u32,
    pub night_from: u32,
    pub cover_colors: bool,
    /// moving background of the themes that have one
    pub animated: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum AutoTheme {
    #[default]
    Off,
    DayNight,
    /// another theme on every song
    Song,
    Quarter,
    Hour,
    /// when the Deck opens
    Start,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: 0,
            accent: 0,
            ui_scale: 1.0,
            monitor: None,
            always_on_top: false,
            start_maximized: false,
            refresh_ms: 1000,
            world_clocks: ["America/New_York", "Europe/London", "Asia/Tokyo"].map(String::from).to_vec(),
            pomo_work: 25,
            pomo_short: 5,
            pomo_long: 15,
            pomo_cycles: 4,
            window_pos: None,
            window_size: None,
            last_tab: 0,
            notify_windows: true,
            notify_battery: true,
            nn: NnConfig::default(),
            auto_update: true,
            ignored_version: String::new(),
            home_hidden: Vec::new(),
            home_order: Vec::new(),
            tabs_hidden: Vec::new(),
            tabs_order: Vec::new(),
            clock_after_min: 0,
            break_every_min: 0,
            notify_low: true,
            game_mode: true,
            english: false,
            setup_done: true,
            look: String::new(),
            my_themes: vec![],
            fav_themes: vec![],
            nav: None,
            auto_theme: AutoTheme::Off,
            day_theme: "deck7".into(),
            night_theme: "deck0".into(),
            day_from: 7,
            night_from: 18,
            cover_colors: false,
            // whoever turned the Windows animations off does not want these either
            animated: crate::win::animations(),
        }
    }
}

/// Sort by the user's order; items missing from it keep their relative order at the end.
pub fn arrange<T>(items: &mut [T], order: &[String], key: impl Fn(&T) -> String) {
    items.sort_by_key(|t| order.iter().position(|o| *o == key(t)).unwrap_or(usize::MAX));
}

impl Settings {
    pub fn theme_id(&self) -> String {
        if self.look.is_empty() { format!("deck{}", self.theme) } else { self.look.clone() }
    }

    pub fn sanitize(&mut self) {
        self.day_from = self.day_from.min(23);
        self.night_from = self.night_from.min(23);
        self.my_themes.truncate(crate::tabs::themes::MAX_MINE);
        self.ui_scale = if self.ui_scale.is_finite() { self.ui_scale.clamp(0.6, 2.5) } else { 1.0 };
        self.refresh_ms = self.refresh_ms.clamp(500, 5000);
        self.pomo_work = self.pomo_work.clamp(1, 120);
        self.pomo_short = self.pomo_short.clamp(1, 30);
        self.pomo_long = self.pomo_long.clamp(1, 60);
        self.pomo_cycles = self.pomo_cycles.clamp(2, 8);
        self.clock_after_min = self.clock_after_min.min(120);
        self.break_every_min = self.break_every_min.min(240);
        self.theme = self.theme.min(crate::theme::THEMES.len() - 1);
        self.accent = self.accent.min(crate::theme::ACCENTS.len() - 1);
        // hand-edited geometry: drop anything that could open an unusable window
        if self.window_size.is_some_and(|s| !s.iter().all(|v| v.is_finite() && (300.0..10000.0).contains(v))) {
            self.window_size = None;
        }
        if self.window_pos.is_some_and(|p| !p.iter().all(|v| v.is_finite() && v.abs() < 20000.0)) {
            self.window_pos = None;
        }
        self.nn.sanitize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deck-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).expect("tmp dir");
        d.join("state.json")
    }

    #[test]
    fn round_trip() {
        let p = tmp("rt");
        let v = NotesData {
            tasks: vec![Task { text: "comprar pão".into(), done: true }, Task { text: "ação ✓".into(), done: false }],
            notes: "linha 1\nlinha 2".into(),
        };
        save_atomic(&p, &v).expect("save");
        assert!(!p.with_extension("json.tmp").exists());
        let l: Loaded<NotesData> = load_or_default(&p);
        assert!(l.warning.is_none());
        assert_eq!(l.value, v);
        // overwrite works (rename over existing)
        save_atomic(&p, &NotesData::default()).expect("save2");
        let l: Loaded<NotesData> = load_or_default(&p);
        assert_eq!(l.value, NotesData::default());
    }

    #[test]
    fn missing_file_is_default() {
        let p = tmp("missing");
        let l: Loaded<NotesData> = load_or_default(&p);
        assert!(l.warning.is_none());
        assert_eq!(l.value, NotesData::default());
    }

    #[test]
    fn corrupt_file_becomes_bak() {
        let p = tmp("corrupt");
        fs::write(&p, b"{ this is not json").expect("write");
        let l: Loaded<NotesData> = load_or_default(&p);
        assert!(l.warning.is_some());
        assert_eq!(l.value, NotesData::default());
        assert!(!p.exists());
        assert_eq!(fs::read(p.with_extension("bak")).expect("bak"), b"{ this is not json");
        // a second corruption replaces the old bak instead of failing
        fs::write(&p, b"[1,2").expect("write");
        let l: Loaded<NotesData> = load_or_default(&p);
        assert!(l.warning.is_some());
        assert_eq!(fs::read(p.with_extension("bak")).expect("bak"), b"[1,2");
    }

    #[test]
    fn partial_settings_fill_defaults() {
        let p = tmp("partial");
        fs::write(&p, br#"{"accent": 2, "ui_scale": 99.0}"#).expect("write");
        let mut l: Loaded<Settings> = load_or_default(&p);
        l.value.sanitize();
        assert_eq!(l.value.accent, 2);
        assert!(l.value.ui_scale <= 2.5);
        assert_eq!(l.value.pomo_work, 25);
    }

    #[test]
    fn offscreen_window_is_dropped() {
        let area = [0.0, 0.0, 1920.0, 1080.0];
        assert!(visible_pos([100.0, 100.0], [800.0, 600.0], area).is_some());
        assert!(visible_pos([1850.0, 100.0], [800.0, 600.0], area).is_none()); // only 70 px visible
        assert!(visible_pos([-720.0, 100.0], [800.0, 600.0], area).is_none()); // 80 px visible
        assert!(visible_pos([-700.0, 100.0], [800.0, 600.0], area).is_some()); // exactly 100
        assert!(visible_pos([3000.0, 0.0], [800.0, 600.0], area).is_none()); // unplugged monitor
        assert!(visible_pos([0.0, 1040.0], [800.0, 600.0], area).is_none()); // 40 px tall
    }

    #[test]
    fn sanitize_matches_ui_and_drops_bad_geometry() {
        let mut s =
            Settings { window_size: Some([5.0, 5.0]), window_pos: Some([f32::NAN, 0.0]), ..Settings::default() };
        s.nn.lr = 3.0;
        s.sanitize();
        assert!(s.window_size.is_none() && s.window_pos.is_none());
        assert_eq!(s.nn.lr, 1.0);
    }
}
