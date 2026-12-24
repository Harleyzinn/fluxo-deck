//! Now-playing (Windows SMTC), master volume and per-app volume (Core Audio) on one worker thread.
//! The thread blocks on a command channel: ~1 Hz poll while a consumer is visible, fully blocked otherwise.

use eframe::egui;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::{CloseHandle, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HSTRING, Interface, PWSTR};

const MAX_THUMB_BYTES: u32 = 8 << 20;
const FILETIME_UNIX_SECS: u64 = 11_644_473_600; // 1601 -> 1970

#[derive(Clone, Debug)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app: String,
    pub playing: bool,
    pub pos_ms: u64,
    pub dur_ms: u64,
    pub at: Instant,
}

impl Track {
    /// Playback position now, extrapolated from the last poll.
    pub fn position(&self) -> u64 {
        extrapolate(self.pos_ms, self.dur_ms, self.playing, self.at.elapsed().as_millis() as u64)
    }
}

/// Position after `since_ms` of wall time: advances only while playing, never past the end.
pub fn extrapolate(pos_ms: u64, dur_ms: u64, playing: bool, since_ms: u64) -> u64 {
    let p = if playing { pos_ms.saturating_add(since_ms) } else { pos_ms };
    if dur_ms > 0 { p.min(dur_ms) } else { p }
}

/// Seek target for a click at `frac` (0..1) of the bar.
pub fn seek_target(frac: f32, dur_ms: u64) -> u64 {
    (f64::from(frac.clamp(0.0, 1.0)) * dur_ms as f64) as u64
}

#[derive(Debug)]
pub struct Thumb {
    pub id: u64,
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

/// One row of the volume mixer: every audio session of the same program.
#[derive(Clone, Debug, PartialEq)]
pub struct AppVolume {
    pub name: String,
    pub label: String,
    pub vol: f32,
    pub muted: bool,
}

#[derive(Default, Debug)]
pub struct MediaSnap {
    pub ready: bool,
    pub track: Option<Track>,
    pub thumb: Option<Arc<Thumb>>,
    /// (scalar 0..1, muted); None when no audio endpoint is available.
    pub volume: Option<(f32, bool)>,
    /// only filled while the Media tab is open
    pub apps: Vec<AppVolume>,
    pub error: Option<String>,
}

enum Cmd {
    Wake,
    PlayPause,
    Next,
    Prev,
    Seek(u64),
    Volume(f32),
    Mute(bool),
    AppVolume(String, f32),
    AppMute(String, bool),
}

pub struct MediaWorker {
    shared: Arc<Mutex<Arc<MediaSnap>>>,
    tx: Sender<Cmd>,
    level: Arc<AtomicU8>,
}

impl MediaWorker {
    pub fn start(ctx: egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(Arc::new(MediaSnap::default())));
        let (tx, rx) = mpsc::channel();
        let level = Arc::new(AtomicU8::new(0));
        let (s, l) = (shared.clone(), level.clone());
        if let Err(e) = std::thread::Builder::new().name("media".into()).spawn(move || run(&ctx, &s, &rx, &l)) {
            *shared.lock().unwrap_or_else(|p| p.into_inner()) =
                Arc::new(MediaSnap { ready: true, error: Some(format!("thread: {e}")), ..MediaSnap::default() });
        }
        Self { shared, tx, level }
    }

    pub fn latest(&self) -> Arc<MediaSnap> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// 0 = nothing visible (worker blocks), 1 = Home card, 2 = Media tab.
    pub fn set_level(&self, v: u8) {
        if self.level.swap(v, Ordering::Relaxed) != v {
            let _ = self.tx.send(Cmd::Wake);
        }
    }

    pub fn play_pause(&self) {
        let _ = self.tx.send(Cmd::PlayPause);
    }
    pub fn next(&self) {
        let _ = self.tx.send(Cmd::Next);
    }
    pub fn prev(&self) {
        let _ = self.tx.send(Cmd::Prev);
    }
    pub fn seek(&self, ms: u64) {
        let _ = self.tx.send(Cmd::Seek(ms));
    }
    pub fn set_volume(&self, v: f32) {
        let _ = self.tx.send(Cmd::Volume(v));
    }
    pub fn set_mute(&self, m: bool) {
        let _ = self.tx.send(Cmd::Mute(m));
    }
    pub fn set_app_volume(&self, app: &str, v: f32) {
        let _ = self.tx.send(Cmd::AppVolume(app.into(), v));
    }
    pub fn set_app_mute(&self, app: &str, m: bool) {
        let _ = self.tx.send(Cmd::AppMute(app.into(), m));
    }
}

fn device() -> windows::core::Result<IMMDevice> {
    // SAFETY: COM was initialised on this thread by RoInitialize.
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        en.GetDefaultAudioEndpoint(eRender, eConsole)
    }
}

fn endpoint() -> windows::core::Result<IAudioEndpointVolume> {
    // SAFETY: as above.
    unsafe { device()?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// exe name without path and extension: identifies the program
    pub name: String,
    /// what people call it
    pub label: String,
}

pub fn program(pid: u32) -> Option<Program> {
    static LABELS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    // SAFETY: the handle is closed once; the buffer length is passed in and the written length comes back.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        r.ok()?;
    }
    let path = String::from_utf16_lossy(&buf[..n as usize]);
    let name = std::path::Path::new(&path).file_stem()?.to_string_lossy().into_owned();
    let mut labels = LABELS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // read from the file only once per program
    let label = labels.entry(path).or_insert_with_key(|path| {
        let (product, description) = version_names(path).unwrap_or_default();
        pick_label(&name, &product, &description)
    });
    Some(Program { label: label.clone(), name })
}

/// "Roblox" beats "RobloxPlayerBeta". Microsoft uses one product name for many programs, so there the
/// description is the useful one.
fn pick_label(name: &str, product: &str, description: &str) -> String {
    if name.eq_ignore_ascii_case("explorer") {
        return tr!("Explorador de Arquivos", "File Explorer").into();
    }
    let order = if product.contains("Microsoft") { [description, ""] } else { [product, description] };
    let good = order.into_iter().map(str::trim).find(|s| (2..=40).contains(&s.chars().count()));
    good.map(String::from).unwrap_or_else(|| {
        let mut c = name.chars();
        c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
    })
}

/// (ProductName, FileDescription) of an exe, in its first language.
fn version_names(path: &str) -> Option<(String, String)> {
    let file = HSTRING::from(path);
    // SAFETY: the buffer has the size Windows asked for and outlives the pointers into it, which are
    // read with the lengths returned for them.
    unsafe {
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr().cast()).ok()?;
        let query = |key: &str| {
            let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
            VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(key), &mut ptr, &mut len)
                .as_bool()
                .then_some((ptr.cast::<u16>().cast_const(), len as usize))
                .filter(|(p, n)| !p.is_null() && *n > 0)
        };
        // length in bytes here: one (language, code page) pair is 4
        let (lang, _) = query(r"\VarFileInfo\Translation").filter(|(_, n)| *n >= 4)?;
        let table = format!("{:04x}{:04x}", lang.read_unaligned(), lang.add(1).read_unaligned());
        // length in characters here
        let text = |field: &str| {
            query(&format!(r"\StringFileInfo\{table}\{field}")).map_or(String::new(), |(p, n)| {
                let s: Vec<u16> = (0..n).map(|i| p.add(i).read_unaligned()).take_while(|c| *c != 0).collect();
                String::from_utf16_lossy(&s)
            })
        };
        Some((text("ProductName"), text("FileDescription")))
    }
}
/// Live audio sessions of the default output as (program, volume control).
fn sessions() -> windows::core::Result<Vec<(Program, ISimpleAudioVolume)>> {
    let mut out = Vec::new();
    // SAFETY: valid COM interfaces on an initialised thread.
    unsafe {
        let list = device()?.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            let Ok(s) = list.GetSession(i) else { continue };
            if s.GetState().is_ok_and(|st| st == AudioSessionStateExpired) {
                continue;
            }
            let (Ok(info), Ok(vol)) = (s.cast::<IAudioSessionControl2>(), s.cast::<ISimpleAudioVolume>()) else {
                continue;
            };
            let app = if info.IsSystemSoundsSession() == S_OK {
                Some(Program {
                    name: tr!("Sons do sistema", "System sounds").into(),
                    label: tr!("Sons do sistema", "System sounds").into(),
                })
            } else {
                info.GetProcessId().ok().and_then(program)
            };
            if let Some(app) = app {
                out.push((app, vol));
            }
        }
    }
    Ok(out)
}

fn read_apps() -> Vec<AppVolume> {
    let raw = sessions().unwrap_or_default().into_iter().filter_map(|(app, v)| {
        let Program { name, label } = app;
        // SAFETY: valid interface.
        unsafe { Some(AppVolume { name, label, vol: v.GetMasterVolume().ok()?, muted: v.GetMute().ok()?.as_bool() }) }
    });
    group_apps(raw)
}

/// One row per program, by name: the loudest session gives the level; muted only when all sessions are.
fn group_apps(raw: impl Iterator<Item = AppVolume>) -> Vec<AppVolume> {
    let mut out: Vec<AppVolume> = Vec::new();
    for a in raw {
        match out.iter_mut().find(|o| o.name == a.name) {
            Some(o) => {
                o.vol = o.vol.max(a.vol);
                o.muted &= a.muted;
            }
            None => out.push(a),
        }
    }
    out.sort_by_key(|a| a.label.to_lowercase());
    out
}

fn for_app(app: &str, f: impl Fn(&ISimpleAudioVolume) -> windows::core::Result<()>) -> windows::core::Result<()> {
    sessions()?.iter().filter(|(n, _)| n.name == app).try_for_each(|(_, v)| f(v))
}

fn read_volume() -> Option<(f32, bool)> {
    let v = endpoint().ok()?;
    // SAFETY: valid interface.
    unsafe { Some((v.GetMasterVolumeLevelScalar().ok()?, v.GetMute().ok()?.as_bool())) }
}

fn exec(mgr: Option<&Manager>, cmd: Cmd) -> windows::core::Result<()> {
    let session = || mgr.and_then(|m| m.GetCurrentSession().ok());
    match cmd {
        Cmd::Wake => {}
        Cmd::PlayPause => {
            if let Some(s) = session() {
                s.TryTogglePlayPauseAsync()?.join()?;
            }
        }
        Cmd::Next => {
            if let Some(s) = session() {
                s.TrySkipNextAsync()?.join()?;
            }
        }
        Cmd::Prev => {
            if let Some(s) = session() {
                s.TrySkipPreviousAsync()?.join()?;
            }
        }
        Cmd::Seek(ms) => {
            if let Some(s) = session() {
                s.TryChangePlaybackPositionAsync(i64::try_from(ms).unwrap_or(0).saturating_mul(10_000))?.join()?;
            }
        }
        // SAFETY: valid interface; null event context.
        Cmd::Volume(v) => unsafe { endpoint()?.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null())? },
        Cmd::Mute(m) => unsafe { endpoint()?.SetMute(m, std::ptr::null())? },
        // SAFETY: valid interfaces; null event context.
        Cmd::AppVolume(app, v) => for_app(&app, |s| unsafe { s.SetMasterVolume(v.clamp(0.0, 1.0), std::ptr::null()) })?,
        Cmd::AppMute(app, m) => for_app(&app, |s| unsafe { s.SetMute(m, std::ptr::null()) })?,
    }
    Ok(())
}

/// Thumbnail (<= 256 px) of the session's artwork. None when absent or undecodable.
fn load_thumb(s: &Session, id: u64) -> Option<Thumb> {
    let props = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = u32::try_from(stream.Size().ok()?).ok().filter(|n| (1..=MAX_THUMB_BYTES).contains(n))?;
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size).ok()?.join().ok()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).ok()?;
    let g = image::load_from_memory(&buf).ok()?.thumbnail(256, 256).into_rgba8();
    Some(Thumb { id, size: [g.width() as usize, g.height() as usize], rgba: g.into_raw() })
}

fn now_filetime_ticks() -> i64 {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    ((d.as_secs() + FILETIME_UNIX_SECS) * 10_000_000 + u64::from(d.subsec_nanos()) / 100) as i64
}

fn read_track(s: &Session) -> windows::core::Result<Track> {
    let props = s.TryGetMediaPropertiesAsync()?.join()?;
    let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing;
    let tl = s.GetTimelineProperties()?;
    let ms = |t: windows::Foundation::TimeSpan| u64::try_from(t.duration / 10_000).unwrap_or(0);
    let (start, end) = (ms(tl.StartTime()?), ms(tl.EndTime()?));
    let mut pos = ms(tl.Position()?).saturating_sub(start);
    if playing {
        // Position is a snapshot taken at LastUpdatedTime: add the time since then.
        let lag = (now_filetime_ticks() - tl.LastUpdatedTime()?.universal_time) / 10_000;
        pos = pos.saturating_add(u64::try_from(lag).unwrap_or(0).min(3_600_000));
    }
    let dur = end.saturating_sub(start);
    let app = s.SourceAppUserModelId().map(|a| a.to_string_lossy()).unwrap_or_default();
    Ok(Track {
        title: props.Title()?.to_string_lossy(),
        artist: props.Artist()?.to_string_lossy(),
        album: props.AlbumTitle()?.to_string_lossy(),
        app: app.trim_end_matches(".exe").to_string(),
        playing,
        pos_ms: extrapolate(pos, dur, false, 0),
        dur_ms: dur,
        at: Instant::now(),
    })
}

fn run(ctx: &egui::Context, shared: &Mutex<Arc<MediaSnap>>, rx: &mpsc::Receiver<Cmd>, level: &AtomicU8) {
    // SAFETY: once per thread; also initialises COM (MTA) for the audio calls.
    let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let mgr = Manager::RequestAsync().and_then(|o| o.join());
    let mut error =
        init.err().map(|e| format!("WinRT: {e}")).or_else(|| mgr.as_ref().err().map(|e| format!("SMTC: {e}")));
    let mgr = mgr.ok();
    let (mut key, mut thumb, mut next_id) = (String::new(), None::<Arc<Thumb>>, 1u64);
    let mut cmd = Cmd::Wake;
    loop {
        if !matches!(cmd, Cmd::Wake) {
            // a dragged slider queues many commands: run them all before the pause below
            for c in std::iter::once(cmd).chain(rx.try_iter()) {
                if let Err(e) = exec(mgr.as_ref(), c) {
                    error = Some(trf!("comando: {e}", "command: {e}"));
                }
            }
            std::thread::sleep(Duration::from_millis(150)); // let the player publish the new state
        }
        let track = mgr.as_ref().and_then(|m| m.GetCurrentSession().ok()).and_then(|s| {
            let t = read_track(&s).ok()?;
            let k = format!("{}\u{1}{}\u{1}{}", t.app, t.title, t.artist);
            if k != key {
                thumb = load_thumb(&s, next_id).map(Arc::new);
                next_id += 1;
                key = k;
            }
            Some(t)
        });
        if track.is_none() {
            key.clear();
            thumb = None;
        }
        let apps = if level.load(Ordering::Relaxed) == 2 { read_apps() } else { Vec::new() };
        let snap =
            MediaSnap { ready: true, thumb: thumb.clone(), track, volume: read_volume(), apps, error: error.clone() };
        *shared.lock().unwrap_or_else(|p| p.into_inner()) = Arc::new(snap);
        if level.load(Ordering::Relaxed) > 0 {
            ctx.request_repaint();
        }
        // hidden: block until a command / wake arrives; visible: poll again in 1 s
        cmd = if level.load(Ordering::Relaxed) == 0 {
            match rx.recv() {
                Ok(c) => c,
                Err(_) => return,
            }
        } else {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => Cmd::Wake,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrapolation() {
        assert_eq!(extrapolate(1_000, 10_000, true, 2_500), 3_500);
        assert_eq!(extrapolate(1_000, 10_000, false, 2_500), 1_000); // paused
        assert_eq!(extrapolate(9_000, 10_000, true, 5_000), 10_000); // clamp to the end
        assert_eq!(extrapolate(1_000, 0, true, 500), 1_500); // unknown duration: no clamp
        assert_eq!(extrapolate(u64::MAX, 0, true, 5), u64::MAX);
    }

    #[test]
    fn program_labels() {
        assert_eq!(pick_label("RobloxPlayerBeta", "Roblox", "Roblox Game Client"), "Roblox");
        assert_eq!(pick_label("WINWORD", "Microsoft Office", "Microsoft Word"), "Microsoft Word");
        assert_eq!(pick_label("jogo", " ", ""), "Jogo");
        assert_eq!(pick_label("x1", &"a".repeat(80), "Jogo X"), "Jogo X");
        let me = program(std::process::id()).expect("own process");
        assert!(me.name.starts_with("fluxo_deck") && !me.label.is_empty(), "{me:?}");
        let root = std::env::var("SystemRoot").expect("windows");
        let (product, description) = version_names(&format!(r"{root}\System32\cmd.exe")).expect("version");
        assert!(product.contains("Microsoft") && !description.is_empty());
        assert_eq!(version_names(r"C:\nao\existe.exe"), None);
    }

    #[test]
    fn mixer_groups_sessions_by_program() {
        let a = |name: &str, vol, muted| AppVolume { name: name.into(), label: name.into(), vol, muted };
        let got = group_apps([a("Spotify", 0.5, true), a("chrome", 0.2, true), a("chrome", 0.8, false)].into_iter());
        assert_eq!(got, [a("chrome", 0.8, false), a("Spotify", 0.5, true)]);
    }

    /// `cargo test real_mixer -- --ignored --nocapture`: only reads the sessions of this machine.
    #[test]
    #[ignore]
    fn real_mixer() {
        // SAFETY: once on this test thread.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.expect("com");
        for a in read_apps() {
            println!("{a:?}");
        }
    }

    #[test]
    fn seek_mapping() {
        assert_eq!(seek_target(0.5, 200_000), 100_000);
        assert_eq!(seek_target(-1.0, 200_000), 0);
        assert_eq!(seek_target(2.0, 200_000), 200_000);
        assert_eq!(seek_target(f32::NAN, 200_000), 0);
    }
}
