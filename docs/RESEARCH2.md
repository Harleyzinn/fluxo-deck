# RESEARCH2 — new Deck modules (2026-12-22)

Legend: **[V]** verified today (crates.io API, docs.rs, live HTTP call, official page). **[M]** from memory / not verified — compile-check or test before relying on it.
No Rust toolchain on this box (`cargo` not found in Git Bash), so no snippet below was compiled. Treat snippets as API sketches.

## 0. Verified crate versions (crates.io API, 2026-12-22) [V]
windows 0.101.0 (2026-11-30) · windows-sys 0.101.0 · nvml-wrapper 0.13.0 · ureq 3.6.0 · serde 1.0.230 · serde_json 1.0.157 · chrono 0.4.46 · icalendar 0.17.18 · ical 0.11.0 · rrule 0.14.0 · arboard 3.7.0 · open 5.4.5 · self_update 1.4.0 · sha2 0.11.3 · minisign-verify 0.3.2 · ed25519-dalek 3.0.0 · surge-ping 0.9.1 · sysinfo 0.40.5 · semver 1.0.28 · walkdir 3.1.1 · jwalk 0.9.0 · csv 1.4.0 · rustls 0.23.49 · winreg 0.56.0.
Actions (latest release tags, GitHub API) [V]: actions/checkout **v7** (7.0.1) · Swatinem/rust-cache **v2** (2.9.3) · softprops/action-gh-release **v3** (3.1.0) · dtolnay/rust-toolchain **@stable** (tag `v1` is the floating tag; use `@stable`) · actions/upload-artifact v7.

## 1. Media control (SMTC)
**Pick: `windows` 0.101 directly** (no wrapper crate; I did not evaluate wrappers beyond noting they all just wrap this). Feature flags exist [V]: `Media_Control`, `Foundation`, `Foundation_Collections`, `Storage_Streams`. `IAsyncOperation` (crate `windows-future`, re-exported as `windows::Foundation::IAsyncOperation`) has a blocking **`.join()`** [V] — no tokio, no executor; call from a plain worker thread.
```rust
use windows::Media::Control::*;
let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;   // [M] exact call chain
if let Ok(s) = mgr.GetCurrentSession() {                       // Err/None when nothing is playing
    let props = s.TryGetMediaPropertiesAsync()?.join()?;       // Title()/Artist()/AlbumTitle() -> HSTRING
    let (title, artist) = (props.Title()?.to_string(), props.Artist()?.to_string());
    let app = s.SourceAppUserModelId()?.to_string();           // e.g. "Spotify.exe"
    let pb = s.GetPlaybackInfo()?;                             // PlaybackStatus() == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
    let tl = s.GetTimelineProperties()?;                       // Position()/EndTime() -> TimeSpan{Duration: i64 100ns}
    s.TryTogglePlayPauseAsync()?.join()?;  s.TrySkipNextAsync()?.join()?;  s.TrySkipPreviousAsync()?.join()?;
    s.TryChangePlaybackPositionAsync(pos_100ns)?.join()?;
    // thumbnail: props.Thumbnail()? -> IRandomAccessStreamReference; .OpenReadAsync()?.join()? -> IRandomAccessStreamWithContentType;
    //   DataReader::CreateDataReader(&stream)?; reader.LoadAsync(size as u32)?.join()?; reader.ReadBytes(&mut buf)?  -> decode with `image` crate (png/jpeg)
}
```
Pitfalls: worker thread should init WinRT (`windows::Win32::System::WinRT::RoInitialize(RO_INIT_MULTITHREADED)` — needs feature `Win32_System_WinRT`) [M]. `Position()` is a snapshot, not live: extrapolate `pos + (now - LastUpdatedTime)` while Playing, re-query every 1 s only (cheap COM call) or subscribe to `MediaPropertiesChanged/PlaybackInfoChanged` events. Not every app populates the timeline (browsers: often 0). Thumbnail is optional — fetch only when title changes. Cost: ~0 CPU at 1 Hz poll. Unavailable (no session, Win N edition without media feature): show "Nada tocando", never panic; wrap all in `Result`.

## 2. GPU monitor
**Recommend: `nvml-wrapper` 0.13.0 (NVIDIA, dynamic load via libloading [V: deps = libloading, nvml-wrapper-sys, thiserror, bitflags, serde…]) + PDH "GPU Engine"/"GPU Adapter Memory" counters through `windows` as vendor-neutral fallback.** Skip DXGI-only (gives only VRAM budget/usage, no utilization).
```rust
match nvml_wrapper::Nvml::init() {            // Err(NvmlError::LibraryNotFound | DriverNotLoaded | LibloadingError) when no NVIDIA driver [V variants exist]
  Ok(n) => { let d = n.device_by_index(0)?;
     let u = d.utilization_rates()?;          // .gpu %, .memory %   [M names]
     let m = d.memory_info()?;                // .used/.total bytes
     let t = d.temperature(nvml_wrapper::enum_wrappers::device::TemperatureSensor::Gpu)?;
     let p = d.power_usage()? as f64/1000.0;  // mW -> W
     let c = d.clock_info(nvml_wrapper::enum_wrappers::device::Clock::Graphics)?; }  // MHz
  Err(_) => /* PDH fallback */ }
```
Hold `Nvml` and `Device` in the worker thread for the app lifetime (init is the expensive part). nvml.dll lives in `C:\Windows\System32` (DCH driver) or `C:\Program Files\NVIDIA Corporation\NVSMI` — the crate searches the default name; missing → Err, no crash [V from error variants]. Poll 1–2 s; ~0.1 % CPU.
PDH fallback [M]: `PdhOpenQueryW`, `PdhAddEnglishCounterW(q, w!("\\GPU Engine(*)\\Utilization Percentage"))`, `PdhCollectQueryData` twice (1 s apart), `PdhGetFormattedCounterArrayW(PDH_FMT_DOUBLE)`; sum values of instances whose name contains `engtype_3D` (per-adapter via the `luid_...` prefix; take max over engine types or sum 3D). VRAM: `\GPU Adapter Memory(*)\Dedicated Usage` (bytes); total via `IDXGIAdapter3::QueryVideoMemoryInfo` Budget or `DXGI_ADAPTER_DESC.DedicatedVideoMemory`. Features: `Win32_System_Performance`, `Win32_Graphics_Dxgi`. Temp/power/clock are NOT available on AMD/Intel through PDH → show "—" (AMD ADLX/Intel Level Zero are out of scope for v1). PDH needs Windows 10 1709+ WDDM 2.0 (OK on Win 11). Pitfall: wildcard instance list is large (hundreds of entries) → use `PdhGetFormattedCounterArray` with a growing buffer, and refresh the counter list rarely.

## 3. Weather (Open-Meteo)
All verified live today [V]:
- Geocoding: `GET https://geocoding-api.open-meteo.com/v1/search?name=Sao%20Paulo&count=5&language=pt&format=json` → `{"results":[{"id","name","latitude","longitude","elevation","country_code","country","admin1","timezone","population",…}]}` (`results` key absent when no match → `#[serde(default)]`).
- Forecast: `GET https://api.open-meteo.com/v1/forecast?latitude=-23.55&longitude=-46.63&current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,wind_speed_10m,precipitation&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,sunrise,sunset&timezone=auto&forecast_days=5` → `{"utc_offset_seconds","timezone","current_units":{…},"current":{"time":"2026-12-22T11:15","interval":900,"temperature_2m":31.5,"weather_code":80,"is_day":1},"daily_units":{…},"daily":{"time":[…],"weather_code":[…],"temperature_2m_max":[…],…}}`. `timezone` param required when `daily` is used. Errors: HTTP 400 `{"error":true,"reason":"…"}`. Default units °C, km/h, mm, hPa.
- WMO codes: 0 clear · 1 mainly clear · 2 partly cloudy · 3 overcast · 45 fog · 48 rime fog · 51/53/55 drizzle l/m/d · 56/57 freezing drizzle · 61/63/65 rain s/m/h · 66/67 freezing rain · 71/73/75 snow · 77 snow grains · 80/81/82 rain showers · 85/86 snow showers · 95 thunderstorm · 96/99 thunderstorm with hail (97 appears in the docs table as "heavy thunderstorm").
- Limits/terms [V pricing page]: no key; free tier is **non-commercial**, 600/min, 5 000/h, 10 000/day, 300 000/month. Deck at 1 call / 15 min is ~0.01 % of that. Data updates every 15 min (`interval:900`) → refresh every 15–30 min.
- HTTP: **`ureq` 3.6.0**. Default features are `gzip` + `rustls` (rustls → aws-lc-rs + webpki-roots) [V]. aws-lc-rs may need cmake/NASM/C toolchain on Windows MSVC [M] and enlarges the binary (~1 MB+). **Recommendation: `ureq = { version="3.6", default-features=false, features=["native-tls","json"] }`** → Windows Schannel, zero C-crypto build, system cert store [feature list V; exact provider selection call `Agent::config_builder().tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build()).build().into()` is M — verify]. Fallback if that misbehaves: default `rustls`. No tokio in any of this [V: ureq deps are sync]. Alternatives (reqwest/hyper → tokio) rejected.
- Serde structs: `#[derive(Deserialize)] struct Fc{current:Cur,daily:Daily}` with `Vec<f32>` arrays; parse with `serde_json::from_reader(resp.into_body().into_reader())` or `ureq`'s `.read_json()` (needs `json` feature).
- Cache: write last good JSON + timestamp to `%APPDATA%\Deck\weather.json`; on failure show cached data with "há X min" badge; backoff 1→2→4… up to 30 min; do requests on a worker thread, send result via `mpsc` + `ctx.request_repaint()`.

## 4. Calendar / agenda
- Month grid: pure `chrono` 0.4.46 (`NaiveDate::from_ymd_opt`, `Weekday::num_days_from_monday`, `Datelike::with_day`). No extra crate.
- Storage: `events.json` (serde) with `{id,title,start,end,all_day,rrule:Option<String>,remind_min:Vec<u32>,color}`. Reminders: on each 30 s tick compare `now` with `start - remind`; notify with an in-app toast (+ optional `Shell_NotifyIconW`/PowerShell toast later); keep a `fired` set persisted to avoid repeats.
- .ics import: **recommend hand-rolled minimal VEVENT parser** (~120 lines): unfold lines (`\r\n ` continuation), split `NAME;PARAMS:VALUE`, handle `SUMMARY, DTSTART, DTEND, DURATION, RRULE, EXDATE, UID, DESCRIPTION, LOCATION, BEGIN:VALARM/TRIGGER`, date forms `YYYYMMDD`, `YYYYMMDDTHHMMSS`, `…Z`, and `TZID=` (map to local; Google exports UTC `Z` for most). Reason: `icalendar` 0.17.18 depends on chrono-tz, nom, rrule, uuid, serde [V deps] → heavy for a read-only feed; `ical` 0.11.0 is lighter (line/property parser only, no recurrence, no tz) — acceptable if you'd rather not unfold lines yourself.
- Recurrence: implement only `FREQ=DAILY|WEEKLY|MONTHLY|YEARLY`, `INTERVAL`, `BYDAY`, `COUNT`, `UNTIL`, `EXDATE`, expanded lazily for the visible window (≤ 42 days). `rrule` 0.14.0 is the full-featured option but drags chrono-tz; only adopt if complex rules appear.
- Google Calendar read-only: user pastes the "Secret address in iCal format" (`https://calendar.google.com/calendar/ical/<id>/private-<token>/basic.ics`) in settings; `ureq` GET every 15–30 min, with `If-None-Match` if ETag present; store the URL in the config file as a **secret** (it grants read to the whole calendar; never log it, mask in UI). Offline → keep last parsed copy. [Format of URL is M — it's the long-standing Google format; the user copies it from Google settings.]

## 5. Clipboard history
- `arboard` 3.7.0 [V]; on Windows it depends on `clipboard-win` + `windows-sys`, and `image` (optional feature `image-data`, default) [V deps]. Use `default-features=false` to skip `image` if image history is cut, else keep it (image crate adds compile time).
- Cheap change detection: `windows::Win32::System::DataExchange::GetClipboardSequenceNumber()` (feature `Win32_System_DataExchange`) returns u32, no need to open the clipboard; poll every 300–500 ms on a thread; only when it changes call `Clipboard::new()?.get_text()`/`get_image()` [M]. Cost ≈ 0.
- Pitfalls: `OpenClipboard` fails if another app holds it → retry 3× with 20 ms sleep; password managers set `ExcludeClipboardContentFromMonitorProcessing` / `CanIncludeInClipboardHistory=0` formats — honor it (`RegisterClipboardFormatW` + `IsClipboardFormatAvailable`) to avoid storing secrets [M]. Limits: text ≤ 64 KB per entry and 200 entries; images: store as PNG-compressed, cap 20 MB total, skip > 8 MP; persist only text by default; offer "pin" and "clear". Self-writes (user clicks an entry to re-copy) bump the sequence → remember the last own sequence number to ignore it.

## 6. Launcher / shortcuts
- **`open` 5.4.5** [V version] (`open::that("C:\\path")`, URLs, folders; on Windows it calls ShellExecuteW internally [M]). For "run as admin": `ShellExecuteW(None, w!("runas"), file, args, dir, SW_SHOWNORMAL)` (feature `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging`). Use `open::that_detached`.
- Icons: feasible. `SHGetFileInfoW(path, 0, &mut info, size, SHGFI_ICON|SHGFI_LARGEICON)` → HICON → `GetIconInfo` → `GetDIBits` on color bitmap (BGRA, alpha often needs the mask handling) → `egui::ColorImage::from_rgba_unmultiplied` → `ctx.load_texture`. ~60 lines of unsafe; features `Win32_UI_Shell`, `Win32_Graphics_Gdi`, `Win32_UI_WindowsAndMessaging`, `Win32_Storage_FileSystem` [M]. Simplest alternative with zero unsafe: letter-badge tiles with accent color, and add real icons in a later version. Cache textures by path; load lazily on a worker thread.

## 7. Ping / latency
**Recommend `IcmpSendEcho` via `windows` (feature `Win32_NetworkManagement_IpHelper`; may also need `Win32_Networking_WinSock`, `Win32_System_IO`)**: no admin needed, no deps, sync [M names: `IcmpCreateFile`, `IcmpSendEcho(handle, dest_u32, data_ptr, len, None, reply_buf_ptr, reply_size, timeout_ms)`, parse `ICMP_ECHO_REPLY.RoundTripTime/Status`]. Reply buffer ≥ `size_of::<ICMP_ECHO_REPLY>() + data_len + 8`. DNS resolve first with `std::net::ToSocketAddrs` (IPv4 only for `IcmpSendEcho`; IPv6 needs `Icmp6SendEcho2`). `surge-ping` 0.9.1 [V] pulls tokio/socket2 → rejected. Fallback when ICMP is blocked by firewall: TCP connect timing (`TcpStream::connect_timeout` to host:443) — also useful as "internet up" check. Interval 2–5 s per target, on a worker thread; ~0 CPU. Keep a ring buffer of 120 samples for the sparkline; loss % = timeouts/total.

## 8. Battery/power and volume
- Battery: `GetSystemPowerStatus` (`Win32_System_Power`) → `SYSTEM_POWER_STATUS{ACLineStatus, BatteryFlag (128 = no battery → hide module), BatteryLifePercent (255 = unknown), BatteryLifeTime}` [M]. Cheaper than `sysinfo` (0.40.5 has no battery API anyway [M]). Poll every 10–30 s.
- Volume: Core Audio via `windows` features `Win32_Media_Audio`, `Win32_Media_Audio_Endpoints` [V exist], `Win32_System_Com`:
```rust
CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;                                      // [M]
let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
let v = vol.GetMasterVolumeLevelScalar()?; vol.SetMasterVolumeLevelScalar(0.5, std::ptr::null())?;
let m = vol.GetMute()?.as_bool(); vol.SetMute(true, std::ptr::null())?;
```
Re-fetch the default endpoint every few seconds (user can switch device). COM must be initialized per thread that uses it — keep everything on one audio worker thread. Poll 500 ms–1 s only while the panel is visible.

## 9. Self-updater (most important)
**Recommendation: hand-rolled** (~150 lines) with `ureq`, `sha2`, `semver`. Reasons: `self_update` 1.4.0 [V] default features = `archive-tar, compression-tar-gz, github, progress-bar(indicatif), reqwest(0.13), rustls, tar, flate2` → pulls **reqwest/hyper (tokio)** + indicatif; its `ureq` feature exists but you must disable defaults and carefully select (`default-features=false, features=["ureq","rustls"]` is possible); signatures use `zipsign` (needs zip/tar archives, not a bare exe). Hand-rolled gives one tiny dep set and exact control over Windows replacement. Only reconsider `self_update` if you move to zip archives with zipsign signatures.

**Release asset convention**: `deck-x86_64-pc-windows-msvc.exe` and `deck-x86_64-pc-windows-msvc.exe.sha256` (content: `<hex>  deck-…exe`). Bonus [V live]: GitHub's releases API now returns `"digest": "sha256:<hex>"` per asset (confirmed on cli/cli) → you can verify against the API digest *and* the `.sha256` file without a second download; use the digest field if present, else the `.sha256` asset.

**Check** (unauthenticated, 60 req/h [V `x-ratelimit-limit: 60`], ETag returned [V]; conditional requests answering 304 don't count toward the limit [M]; check at startup + every 6 h):
```rust
let agent: ureq::Agent = ureq::config::Config::builder().timeout_global(Some(Duration::from_secs(15)))
    .user_agent("deck-updater").build().into();
let mut req = agent.get("https://api.github.com/repos/OWNER/deck/releases/latest")
    .header("Accept","application/vnd.github+json").header("X-GitHub-Api-Version","2022-11-28");
if let Some(e)=&saved_etag { req = req.header("If-None-Match", e); }
let mut resp = req.call()?;                       // [M] ureq3: 304 comes back as Ok? set http_status_as_error(false) and branch on status
if resp.status()==304 { return Ok(None) }
let etag = resp.headers().get("etag").and_then(|v|v.to_str().ok()).map(String::from);
#[derive(Deserialize)] struct Rel{tag_name:String, prerelease:bool, draft:bool, assets:Vec<Asset>}
#[derive(Deserialize)] struct Asset{name:String, browser_download_url:String, size:u64, digest:Option<String>}
let rel: Rel = resp.body_mut().read_json()?;
let latest = semver::Version::parse(rel.tag_name.trim_start_matches('v'))?;
let cur = semver::Version::parse(env!("CARGO_PKG_VERSION"))?;
if latest > cur && !rel.prerelease && !rel.draft { /* offer update */ }
```
(`/releases/latest` already excludes drafts/prereleases.) 

**Download with progress + verify** (to `deck.exe.new` in the exe's own dir so rename is same-volume):
```rust
let exe = std::env::current_exe()?; let new = exe.with_extension("exe.new"); let old = exe.with_extension("exe.old");
let mut body = agent.get(&asset.browser_download_url).call()?.into_body();   // follows redirects to objects.githubusercontent.com
let mut rd = body.as_reader(); let mut f = File::create(&new)?; let mut h = sha2::Sha256::new();
let mut buf=[0u8;64*1024]; let mut done=0u64;
loop { let n=rd.read(&mut buf)?; if n==0{break}; f.write_all(&buf[..n])?; h.update(&buf[..n]); done+=n as u64; progress.store(done, Relaxed); /* + ctx.request_repaint() */ }
f.sync_all()?; drop(f);
let got = format!("{:x}", h.finalize());
if !got.eq_ignore_ascii_case(expected_hex) || done != asset.size { fs::remove_file(&new)?; bail!("hash mismatch") }
// sanity: file starts with "MZ" and size > 1 MB
```
**Replace + relaunch + rollback** (Windows lets you *rename* a running exe, not overwrite it):
```rust
let _ = fs::remove_file(&old);
fs::rename(&exe, &old)?;                              // running exe -> .old
if let Err(e) = fs::rename(&new, &exe) { let _ = fs::rename(&old, &exe); return Err(e.into()); }   // rollback
match Command::new(&exe).arg("--updated").spawn() { Ok(_) => std::process::exit(0),
   Err(e) => { let _ = fs::remove_file(&exe); let _ = fs::rename(&old,&exe); return Err(e.into()); } }
// on every start: if exe.with_extension("exe.old") exists -> try remove_file (ignore error; retry next start). Optional: if --updated and crashes within 10s, keep .old for manual rollback.
```
Caveats: if installed in `Program Files` rename needs admin → install location should be user-writable (`%LOCALAPPDATA%\Deck\deck.exe` or next to user's folder); antivirus may lock the new file briefly → retry rename 5×/200 ms; SmartScreen warns on unsigned exe (not an updater issue). Single-instance guard: the new instance must wait/ignore the old instance's mutex (the old one exits right after spawn; add 500 ms retry on the mutex).
**Security**: HTTPS only (pin host allowlist: `api.github.com`, `github.com`, `objects.githubusercontent.com`); a sha256 published in the *same* release (or the API digest) protects against corruption/CDN tampering, **not** against a compromised GitHub account/token, because the attacker replaces both. **v1 recommendation: sha256 + HTTPS only is acceptable for a personal app; add minisign signatures in v1.1** if cheap: `minisign-verify` 0.3.2 [V] is dependency-free, public key embedded in the binary, `.minisig` produced in CI with the `minisign` CLI and a private key stored as an Actions secret (a secret in the same repo is still compromised with the repo, but separate from release-asset write access it raises the bar). `ed25519-dalek` 3.0.0 is the lower-level alternative (more code, more deps). Never allow downgrade (strict `latest > cur`), never run anything but the verified file.

## 10. GitHub Actions
`.github/workflows/release.yml` (versions [V]: checkout v7, rust-cache v2, action-gh-release v3):
```yaml
name: release
on:
  push:
    tags: ['v*']
permissions:
  contents: write
jobs:
  build:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - name: Check tag matches Cargo version
        shell: pwsh
        run: |
          $v = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1).Matches.Groups[1].Value
          if ("v$v" -ne "${{ github.ref_name }}") { throw "Tag ${{ github.ref_name }} != Cargo.toml v$v" }
      - run: cargo build --release --locked
      - name: Package + sha256
        shell: pwsh
        run: |
          Copy-Item target/release/deck.exe deck-x86_64-pc-windows-msvc.exe
          $h = (Get-FileHash deck-x86_64-pc-windows-msvc.exe -Algorithm SHA256).Hash.ToLower()
          "$h  deck-x86_64-pc-windows-msvc.exe" | Out-File -Encoding ascii deck-x86_64-pc-windows-msvc.exe.sha256
      - uses: softprops/action-gh-release@v3
        with:
          files: |
            deck-x86_64-pc-windows-msvc.exe
            deck-x86_64-pc-windows-msvc.exe.sha256
          generate_release_notes: true
```
`.github/workflows/ci.yml`:
```yaml
name: ci
on: { pull_request: {}, push: { branches: [main] } }
jobs:
  check:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
        with: { components: "rustfmt, clippy" }
      - uses: Swatinem/rust-cache@v2
      - run: cargo fmt --all -- --check
      - run: cargo clippy --all-targets --locked -- -D warnings
      - run: cargo test --locked
```
Notes: `Out-File -Encoding ascii` avoids the UTF-16/BOM that PowerShell 5 `>` writes (would break the hash parse); parse only the first 64 hex chars client-side anyway. Binary name must be `deck` (check `[[bin]]`/package name). Add `[profile.release] lto="thin", codegen-units=1, strip=true, opt-level=3` for size/speed. `windows-latest` currently = Windows Server 2025 [M]. First release: `git tag v0.1.0 && git push --tags`. Private-repo not needed: repo is PUBLIC so the unauthenticated API works.

## 11. WizTree integration
Sources: diskanalyzer.com/guide, /eula [V]; WebSearch results for distribution license [V]. Items marked M are not on the fetched pages.
**(a) CLI** [V from guide]: `WizTree64.exe "C:\" /export="out.csv" /admin=0|1 /exportfolders=0|1 /exportfiles=0|1 /sortby=N /exportmaxdepth=N /treemapimagefile=x.png` (+`/treemapimagewidth` def 1920, `/treemapimageheight` def 1080, `/treemapimagegray`, `/treemapimagefreespace`, `/treemapimageshowallocated`). `%d`/`%t` placeholders in the filename (doubled `%%` in .bat). `/sortby`: 0 name (default), 1 size desc, 2 allocated desc, 3 modified desc (needs ≥ 4.13). **`/filemaxdepth` does not exist** — the real one is `/exportmaxdepth` (default 0 = unlimited). `/admin=1` is needed for the fast MFT scan [V]; `/admin=0` scans via the file system (slower) [V partly]. UAC: WizTree self-elevates when `/admin=1` [M] — safest is to launch with `ShellExecuteW "runas"` yourself and wait for the CSV file to appear/finish. Exit codes: **not documented on the fetched page** [could not verify]; treat "process exited AND CSV file exists and is complete (last line parsed)" as success. Scan time: MFT on NTFS SSD is seconds (≈ 10–30 s for 1–5 M files [M, vendor claims "fast"]); non-admin scan is minutes. Don't run it headlessly with a hidden window and no timeout: set a 10-min timeout and kill the child.
**CSV layout** [V]: columns `File Name, Size, Allocated, Modified, Attributes, Files, Folders`; modified `yyyy/mm/dd HH:mm:ss`; folder rows end with `\`; Attributes is a bit sum (1 RO, 2 hidden, 4 system, 32 archive, 2048 compressed); a leading `0` on Allocated means hard link. Encoding/quoting **not specified** [could not verify]; from experience [M]: UTF-8 (possibly BOM), fields double-quoted, file 1st line is a comment like `Generated by WizTree 4.xx …` (free version adds a donation notice) followed by the header row → parser should skip lines until one starting with `"File Name"`/`File Name`, strip BOM, use `String::from_utf8_lossy`, and use `csv::ReaderBuilder::new().has_headers(false).flexible(true)`. Folder `Size` includes all descendants (WizTree's tree semantics) [M — verify on a small folder before depending on it].
**(b) Detection** [M, not on fetched pages]: `C:\Program Files\WizTree\WizTree64.exe` (installer), also `C:\Program Files\WizTree64\`? and portable zip folder anywhere; winget id `AntibodySoftware.WizTree` (supplied by coordinator, unverified); Uninstall registry key under `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*` with `DisplayName` starting "WizTree" → `InstallLocation`/`DisplayIcon` (use `winreg` 0.56.0 [V version]). Detection order: user-configured path → registry → the two Program Files paths → `where WizTree64.exe` on PATH → ask the user to browse.
**(c) License** [V EULA]: free for **personal use only**; business use needs a supporter code per site; **bundling/redistribution requires a paid Distribution License subscription**; combining/distributing otherwise prohibited. The EULA does not address automated downloads or being driven by another program. **Recommendation: detect-only. Do NOT bundle or auto-download.** Offer a button "Baixar WizTree" that opens `https://diskanalyzer.com/download` via `open::that`. Since Deck is a personal-use app of a personal user, calling the user's own installed WizTree is fine; if Deck is ever distributed commercially, re-read EULA.
**(d) Launch GUI**: `Command::new(wiztree).arg(r"C:\")` (WizTree opens and scans that path) or `ShellExecuteW(…, "runas", wiztree, "\"C:\\\"", …)` for elevation — mind that a trailing `\"` in the argument breaks Windows command-line parsing: pass `C:` or `C:\\` [M pitfall].
**(e) Parser design**: stream with `csv::Reader::from_path` + `read_record(&mut rec)` reusing one `StringRecord` (no per-row allocation); never store all rows. 5 M rows ≈ 500–700 MB CSV, parse ≈ 5–10 s single thread [M estimate]. Keep: (1) total used/Files; (2) `HashMap<Box<str>, FolderAgg>` only for folder rows with depth ≤ 3 (count of `\`) — a few tens of thousands of entries (~10 MB); (3) a `BinaryHeap` min-heap of top-50 files by Size (store path String only when it enters the heap); (4) extension totals map (`.mp4`, `.dll`…) from file rows. Result `struct DiskReport{drive, scanned_at, top_folders: Vec<(String,u64)>, top_files, by_ext}` cached as JSON in `%APPDATA%\Deck\disk_<drive>.json` so the dashboard shows instantly and offers "Re-scan". Run in a worker thread; pass `/exportfiles=1 /exportfolders=1 /sortby=1` so the largest items come first and you can even stop reading early for the top-N lists (the totals row—the drive root folder—comes first/last depending on sort; verify).
**(f) Built-in fallback** (WizTree missing): `jwalk` 0.9.0 [V version] (rayon-based parallel walker; brings rayon+crossbeam, no tokio) or hand-rolled `std::fs::read_dir` on a small thread pool; compute per-directory sums bottom-up with `metadata().len()`; skip reparse points/junctions (`FILE_ATTRIBUTE_REPARSE_POINT`) to avoid loops and double-counting OneDrive; ignore access-denied. Speed: roughly 100–300 k files/s warm on NVMe, i.e. a full 1–5 M-file C: takes ~1–5 min cold vs seconds for MFT [M estimates]; show progress (files counted) and make it cancellable; also scope it to user-chosen folders (Downloads, AppData\Local\Temp, %USERPROFILE%) by default. Free space totals (cheap, instant): `GetDiskFreeSpaceExW` or `sysinfo::Disks`.
**Conclusion**: WizTree = optional accelerator, detect-only, never shipped; built-in jwalk scanner is the always-works path.

## 12. Cargo.toml additions (recommended)
```toml
[dependencies]
windows = { version = "0.101", features = [
  "Foundation","Foundation_Collections","Storage_Streams","Media_Control",          # SMTC
  "Win32_System_Com","Win32_System_WinRT",                                       # COM/WinRT init
  "Win32_Media_Audio","Win32_Media_Audio_Endpoints",                              # volume
  "Win32_System_Power",                                                          # battery
  "Win32_System_Performance","Win32_Graphics_Dxgi",                               # GPU fallback
  "Win32_NetworkManagement_IpHelper","Win32_Networking_WinSock","Win32_System_IO",# ICMP
  "Win32_System_DataExchange",                                                   # clipboard seq
  "Win32_UI_Shell","Win32_UI_WindowsAndMessaging","Win32_Graphics_Gdi","Win32_Storage_FileSystem" # launcher/icons
] }                                                   # feature names: Media_Control/Storage_Streams/IpHelper/Endpoints/Dxgi/DataExchange/Performance/Power/Shell [V exist]; the rest [M]
nvml-wrapper = "0.13"
ureq = { version = "3.6", default-features = false, features = ["native-tls", "json"] }   # fallback: default features (rustls/aws-lc-rs)
serde = { version = "1", features = ["derive"] }
serde_json = "1"
chrono = { version = "0.4", default-features = false, features = ["clock","std"] }
arboard = { version = "3.7", default-features = false }        # add "image-data" only if image history is wanted
open = "5"
sha2 = "0.11"
semver = "1"
csv = "1.4"
jwalk = "0.9"
winreg = "0.56"
# later (v1.1): minisign-verify = "0.3"
```
Heavy/tokio check [V via crates.io deps / feature lists]: **none of these pull tokio** (self_update(default), surge-ping, reqwest would). `icalendar`/`rrule` pull chrono-tz+nom (skip). `jwalk` pulls rayon+crossbeam (moderate). `windows` itself is large to compile but only the listed features are built. `ureq` rustls default → aws-lc-rs (C build, +~1 MB) — avoided by native-tls. Estimates [M]: binary +1.5–3 MB total over current (windows APIs ~0.5 MB, ureq+schannel ~0.5 MB, nvml-wrapper ~0.2 MB, csv/jwalk/rayon ~0.5 MB, image if enabled ~0.5–1 MB); clean build +60–120 s (windows features with Media_Control are the main cost), incremental unaffected. Use `[profile.release] lto="thin", strip=true, codegen-units=1`.

## 13. Could not verify
- Exact `windows` 0.101 method signatures (docs.rs item pages 404'd for that version); snippets are from windows-rs conventions. Compile before trusting; `.join()` on IAsyncOperation is verified.
- nvml-wrapper method names, PDH/ICMP/IAudioEndpointVolume/SHGetFileInfo call details, ureq 3 native-tls provider selection API and 304 handling.
- WizTree: exit codes, CSV quoting/encoding/first-line comment, install paths, uninstall key, scan times, winget id.
- Whether a conditional `If-None-Match` 304 is exempt from the 60/h limit (documented GitHub behavior, not re-tested).
- Open-Meteo: 97 appears in doc table; no rate-limit header behaviour tested.
