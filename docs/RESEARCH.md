# RESEARCH.md — Rust second-monitor dashboard (checked 2026-12-22)

Verified = read from crates.io API, docs.rs, or the actual source at the git tag (egui 0.38.1, egui_plot 0.39.0, sysinfo v0.40.5, tensorflow/playground master). "UNVERIFIED" = from memory/inference.

## 1. Versions (crates.io, max stable) and compatibility

| crate | version | note |
|---|---|---|
| eframe | **0.38.1** (2026-12-15) | MSRV 1.95 (rustc 1.100.1 OK). Examples use edition 2024. |
| egui | **0.38.1** | pulled in by eframe; re-exported as `eframe::egui`. Don't add it separately. |
| egui_plot | **0.39.0** (2026-12-01) | Verified deps: `egui ^0.38.0`, `emath ^0.38.0` -> compatible with eframe 0.38.x. |
| sysinfo | **0.40.5** | Large API break vs. 0.30–0.33 (see §3). |
| serde / serde_json | 1.0.230 / 1.0.157 | |
| chrono | 0.4.46 | `clock` feature gives `Local::now()`. |
| chrono-tz | 0.10.4 | for world clocks (`Tz`, e.g. `chrono_tz::Asia::Tokyo`). |
| directories | 6.0.0 | `ProjectDirs::from("", "", "dashboard")`. Alternative: eframe Storage only. |
| rand | 0.10.5 | 0.10 API differs from the 0.8/0.9 tutorials. **Recommend: no rand.** Write a ~10-line xorshift/PCG + Box-Muller (reproducible seeds, zero API risk). rand_distr 0.6.0 exists if wanted. |
| crossbeam-channel | 0.5.17 | optional; `std::sync::mpsc` is enough. |
| notify-rust | 4.19.1 | optional toast notifications (pomodoro done). |
| tray-icon | 0.28.0 | optional; needs its own event loop handling next to winit — skip v1. |
| winresource | 0.1.34 | build-dependency for exe icon. |
| image | 0.25.10 | only if using `eframe::icon_data::from_png_bytes` (needs image dep). |
| env_logger | 0.11.13 | optional. |

### Cargo.toml block
```toml
[package]
name = "dashboard"
version = "0.1.0"
edition = "2024"
rust-version = "1.95"

[dependencies]
eframe = { version = "0.38.1", default-features = false, features = ["default_fonts", "glow", "persistence", "x11"] } # see pitfall 1: if this fails to compile/run on Windows, use plain `eframe = { version = "0.38.1", features = ["persistence"] }` (default = wgpu)
egui_plot = "0.39.0"
sysinfo = { version = "0.40.5", default-features = false, features = ["system", "disk", "network", "component"] } # drops default "gpu" and "user"
serde = { version = "1.0.230", features = ["derive"] }
serde_json = "1.0.157"
chrono = { version = "0.4.46", features = ["clock"] }
chrono-tz = "0.10.4"
directories = "6.0.0"

[build-dependencies]
winresource = "0.1.34"   # only if embedding the icon

[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
panic = "abort"
strip = true
```
UNVERIFIED: the exact `default-features = false` eframe feature set (default list is `accesskit, clipboard, default_fonts, links, system_fonts, wayland, web_screen_reader, wgpu, winit/default, x11`, verified). `x11` listed only to be safe for winit; on Windows it should be a no-op. The glow renderer is lighter/faster to compile than wgpu; if window creation fails, fall back to default features. Builder: run `cargo check` first.

## 2. eframe 0.38.1 skeleton — BREAKING vs old tutorials

Verified from `crates/eframe/src/epi.rs` and `examples/hello_world/src/main.rs` at tag 0.38.1:
- `App::update(&mut self, ctx, frame)` **no longer exists**. Required method is `fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame)`. Optional `fn logic(&mut self, ctx: &egui::Context, frame: &mut Frame)` runs before each `ui` and also while window is hidden (use it for polling sysinfo/timers/channel draining if you want it to continue when minimized).
- The `Ui` passed in has **no margin or background**; wrap in `egui::CentralPanel::default().show(ui, |ui| {...})`.
- Panels: `egui::Panel::left("id") / right / top / bottom` (all take `id_salt`); `SidePanel`/`TopBottomPanel` are gone (0.35 removed deprecated items). Show with `.show(ui, |ui| ..)` (`show_inside` is deprecated alias). Order: add side/top/bottom panels first, `CentralPanel` last, all on the root `ui`. Builders: `.resizable(b) .default_size(f32) .min_size .max_size .exact_size(f32) .frame(Frame) .show_separator_line(b)`.
- `egui::Rounding` is now `egui::CornerRadius` (u8 fields); `Margin` fields are i8: `Margin::same(8)`, `Margin::symmetric(10, 6)`. `Frame::new().fill(c).stroke(s).corner_radius(10).inner_margin(12).outer_margin(4).shadow(..)` (`Frame::new`, not `Frame::none`). `Frame::central_panel(&ctx.global_style())`.
- Style access: `ctx.global_style()`, `ctx.global_style_mut(|s| ..)`, `ctx.set_global_style(..)`, `ctx.all_styles_mut(|s| ..)`, `ctx.set_visuals(v)`, `ctx.set_visuals_of(Theme::Dark, v)`. (`ctx.style()`/`style_mut` older names — don't use; UNVERIFIED whether still present as deprecated.)
- `ctx.request_repaint_after(Duration)`, `request_repaint_after_secs(f32)`, `request_repaint()` (thread-safe via cloned `Context`).
- 0.37: `Id::new` / `From<&str> for Id` deprecated -> use `Id::new` replaced by `Id::unique`/id salts; for plot/panel IDs just pass `&str` to the widgets that take `impl AsIdSalt`. `ComboBox` takes atoms. `global_theme_preference_switch` -> `global_theme_preference_buttons`. 0.38: `ColorImage` internals private (use constructors), `Grid` striped by default.
- `run_native` returns `eframe::Result` (so `fn main() -> eframe::Result`); creator closure returns `Ok(Box::new(App::new(cc)))`.

```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console in release

use eframe::egui;
use std::time::Duration;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Dashboard")
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([900.0, 600.0]),
        // .with_icon(icon_data)            // Arc<IconData>
        ..Default::default()
    };
    eframe::run_native("Dashboard", options, Box::new(|cc| {
        // theme / fonts here: cc.egui_ctx.set_visuals(...)
        // restore: cc.storage -> eframe::get_value::<State>(storage, "state")
        Ok(Box::new(App::new(cc)))
    }))
}

struct App { /* ... */ }
impl App { fn new(cc: &eframe::CreationContext<'_>) -> Self { /* ... */ todo!() } }

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _f: &mut eframe::Frame) {
        // poll timers / drain channels; works even when hidden
        ctx.request_repaint_after(Duration::from_millis(1000)); // idle heartbeat
    }
    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        egui::Panel::top("top").show(ui, |ui| { ui.heading("hi"); });
        egui::CentralPanel::default().show(ui, |ui| { /* tabs / grid */ });
    }
    fn save(&mut self, storage: &mut dyn eframe::Storage) {           // needs feature "persistence"
        eframe::set_value(storage, "state", &self.persisted);          // T: Serialize
    }
    fn auto_save_interval(&self) -> Duration { Duration::from_secs(30) } // default 30 s
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] { [0.04, 0.05, 0.07, 1.0] }
}
```
`eframe::get_value::<T>(storage, key) -> Option<T>` / `set_value` verified. `persist_egui_memory()` default persists window/panel sizes.

### Second monitor / borderless / always-on-top (verified in viewport.rs)
- `ViewportBuilder::with_monitor(index)` — **borderless fullscreen** on the monitor at winit `available_monitors()` order (index; ignored if out of range). Runtime: `ctx.send_viewport_cmd(ViewportCommand::SetMonitor(usize))`, also `Fullscreen(bool)`, `Decorations(bool)`, `WindowLevel(WindowLevel::AlwaysOnTop|Normal|AlwaysOnBottom)`, `OuterPosition(Pos2)`, `InnerSize(Vec2)`, `Maximized(bool)`, `Minimized(bool)`, `Visible(bool)`, `Title`, `Icon`, `MousePassthrough`.
- Builder: `.with_decorations(false)`, `.with_fullscreen(true)`, `.with_always_on_top()`, `.with_window_level(..)`, `.with_position([x, y])` (virtual-desktop coordinates, so a monitor right of a 1920-wide primary starts at x=1920; negative if left), `.with_taskbar(bool)`, `.with_resizable`, `.with_transparent`.
- Design: store monitor index + fullscreen/borderless/always-on-top flags in persisted settings; expose a settings popup that sends the viewport commands. There is no egui API to enumerate monitors; indices are guesswork -> offer a "Monitor N" combo (0..N, N unknown; allow stepping and look at `ctx.input(|i| i.viewport().monitor_size)` to confirm). UNVERIFIED: `SetMonitor` only works in fullscreen mode per its docs ("borderless fullscreen") — test it; fallback `OuterPosition`.
- Hidden window: `logic` still runs but no `ui`; send `ViewportCommand::RequestPaintWhileHidden` if you need paint.

## 3. sysinfo 0.40.5 (verified at tag v0.40.5)

Big changes: constructors are **fallible**: `System::new() -> Result<System, Error>`, `System::new_all()`, `Disks::new_with_refreshed_list() -> Result`, `Networks::new_with_refreshed_list() -> Result`, `Components::new_with_refreshed_list() -> Result`; `System::uptime() -> Result<u64, Error>`, `System::boot_time()`, `System::name()` -> `Result<String, Error>`. `Disks/Components/Networks::list()` removed in 0.40 (iterate the struct: `for d in &disks`, or `.iter()`; UNVERIFIED if `iter()` exists — `&disks` iteration is shown in the README). `Networks` iterates as `(&OsString, &NetworkData)` -> `name.display()`. `Process::name() -> &OsStr` (`.to_string_lossy()`). `Process::cpu_usage()` is per-core percent (may exceed 100): divide by `sys.cpus().len()`. Keep ONE `System` for the whole app.

```rust
use sysinfo::{System, Disks, Networks, Components, ProcessesToUpdate, ProcessRefreshKind,
              MemoryRefreshKind, CpuRefreshKind, RefreshKind, MINIMUM_CPU_UPDATE_INTERVAL};

let mut sys = System::new().expect("sysinfo");           // empty, cheap
sys.refresh_cpu_usage();                                  // first call = baseline, results meaningless
sys.refresh_memory();
let mut disks = Disks::new_with_refreshed_list().ok();
let mut nets  = Networks::new_with_refreshed_list().ok();
let mut comps = Components::new_with_refreshed_list().ok();

// Every tick (>= MINIMUM_CPU_UPDATE_INTERVAL ~200ms; use 1000ms):
sys.refresh_cpu_usage();                // fast, CPU only
sys.refresh_memory();                   // cheap
let total = sys.global_cpu_usage();     // f32 %
let per_core: Vec<f32> = sys.cpus().iter().map(|c| c.cpu_usage()).collect(); // c.name(), c.brand(), c.frequency()
let (used, tot) = (sys.used_memory(), sys.total_memory());      // bytes (u64)
let (sw_used, sw_tot) = (sys.used_swap(), sys.total_swap());
if let Some(n) = nets.as_mut() { n.refresh(true); /* then per iface: d.received(), d.transmitted() = bytes since last refresh; divide by dt */ }

// Slower cadence (every 2–5 s): processes, disks, temps
sys.refresh_processes_specifics(
    ProcessesToUpdate::All, true,
    ProcessRefreshKind::nothing().with_cpu().with_memory());   // avoid default .with_tasks()/disk/exe (expensive on Linux; refresh_processes() default enables them)
// top N: collect sys.processes().values(), sort by cpu_usage(), take 8
if let Some(d) = disks.as_mut() { d.refresh(true); }  // each disk: mount_point() &Path, name() &OsStr, total_space(), available_space(), kind(), is_removable()
if let Some(c) = comps.as_mut() { c.refresh(true); }  // each: label() &str, temperature() -> Option<f32>
let up = System::uptime();              // Result<u64 secs>
```
Caveats:
- `MINIMUM_CPU_UPDATE_INTERVAL` is documented as 200 ms-class; CPU usage = diff between two refreshes, so refreshing faster than that gives garbage/same values. Refresh once/s in a worker or in `logic` gated by `Instant`.
- `RefreshKind`/`refresh_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing().with_cpu_usage()).with_memory(MemoryRefreshKind::nothing().with_ram().with_swap()))` is the "only what you need" form; the simple `refresh_cpu_usage()`/`refresh_memory()` is equivalent and simpler.
- **Windows temperatures: `Components` on Windows goes through WMI `MSAcpi_ThermalZoneTemperature` (verified in source) — on many desktops it returns an empty list or needs admin.** Treat as optional; hide the card if empty. Do not poll more than every 5–10 s (WMI is slow). `System::load_average` is `Err(Unsupported)` on Windows — don't show.
- Cheap idle: poll on one cadence (1 s) via `request_repaint_after(1s)`; do process/disk refresh every 3–5 s; run sysinfo in a background thread that sends a `Snapshot` through `mpsc` and calls `ctx.request_repaint()` so a slow WMI/process refresh never stalls the UI. Keep history in `VecDeque<f32>` (60–120 points) per core.
- Drop default feature `gpu` (new in 0.40) and `user` unless needed.

## 4. egui_plot 0.39.0 (verified from tag source/examples)
```rust
use egui_plot::{Plot, Line, PlotPoints, FilledArea, Points, Polygon, Heatmap, HLine, VLine, Legend, PlotPoint, MarkerShape};
Plot::new("loss")                       // id salt
    .height(160.0).allow_zoom(false).allow_drag(false).allow_scroll(false)
    .show_axes([false, true]).show_grid(true).include_y(0.0)
    .legend(Legend::default())
    .show(ui, |plot_ui| {
        plot_ui.line(Line::new("loss",                       // NOTE: name is FIRST arg now
            PlotPoints::from_iter(hist.iter().enumerate().map(|(i, &y)| [i as f64, y as f64])) // or .collect::<PlotPoints<'_>>()
        ).color(Color32::from_rgb(8,119,189)).width(2.0));
        plot_ui.add(FilledArea::new("band", &xs, &ys_min, &ys_max)
            .fill_color(Color32::from_rgba_unmultiplied(100,200,100,50)));
        plot_ui.points(Points::new("data", pts).radius(3.0).color(c).shape(MarkerShape::Circle));
    });
```
- `PlotPoints<'_>` has a lifetime param (can borrow); collect from an iterator of `[f64; 2]`. `Line::new(name, points)`, `.color() .width() .stroke() .style(LineStyle) .name() .fill()` (`fill` UNVERIFIED — use FilledArea).
- Verified a **`Heatmap`** item exists: `Heatmap::new(values: Vec<f64>, cols: usize)` with `.resolution() .palette(&[Color32]) .range(min,max) .custom_mapping(Box<dyn Fn(f64)->Color32>) .show_labels(bool) .at(PlotPoint) .size(x,y) .tile_size(x,y)` (see `examples/heatmap/src/app.rs`). It draws tiles/labels; fine for coarse grids, but for the smooth decision boundary prefer the texture approach below.
- **Recommended decision-boundary rendering**: compute an N×N (e.g. 64–100 per TF Playground's DENSITY=100) grid of network outputs, build `egui::ColorImage::new([n, n], Vec<Color32>)` (or `from_rgba_unmultiplied([n,n], &[u8])`; fields are private now), upload once with `ctx.load_texture("boundary", img, egui::TextureOptions::LINEAR)` and update with `handle.set(new_img, TextureOptions::LINEAR)` (`TextureHandle::set(&mut self, impl Into<ImageData>, TextureOptions)` verified; `TextureOptions::LINEAR`/`NEAREST` consts verified). Draw inside a Plot with `egui_plot::PlotImage::new("boundary", texture_id/handle, center: PlotPoint, size)` (signature UNVERIFIED — check docs.rs; simplest reliable alternative: `ui.painter().image(tex.id(), rect, Rect::from_min_max(pos2(0,0), pos2(1,1)), Color32::WHITE)` then overlay dataset points with `painter.circle_filled` mapping data coords -> rect). Using the raw painter (no Plot) for the boundary + scatter gives pixel control and avoids plot interaction/axis overhead. Flip the y axis (row 0 = y max).
- Cheap: only recompute the grid when weights changed (training running) and at ≤15–20 Hz; 100×100 = 10k forward passes of a few hundred params is ~microseconds-to-low-ms.
- Network graph: draw with `ui.painter()` — `line_segment` / `Shape::line`/`CubicBezierShape` for edges, `circle_filled`/`circle_stroke` for neurons, `Painter::text`. No egui_plot needed.

## 5. Windows release build
- Hide console: `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` at top of main.rs (verified in eframe's own example). Caveat: in release no stdout/stderr — log to a file or panic hook if debugging.
- Profile: see Cargo.toml block (`lto="fat"`, `codegen-units=1`, `panic="abort"`, `strip=true`). Add a `[profile.dev] opt-level = 1` and `[profile.dev.package."*"] opt-level = 3` for usable debug speed (UNVERIFIED but standard practice).
- Icon (exe/Explorer): `build.rs` with `winresource`:
```rust
fn main() {
    #[cfg(windows)] {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");     // needs a real .ico (multi-size 16/32/48/256)
        res.compile().unwrap();
    }
}
```
 Needs `rc.exe`/windres: MSVC toolchain with Windows SDK (comes with VS Build Tools "Desktop development with C++"). If rc is missing, the build fails — **check before relying on it**. Window/taskbar icon at runtime: `ViewportBuilder::with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))?)` — `from_png_bytes` verified, requires `image` crate (png feature) in eframe's feature graph (eframe pulls `image` in default features; with `default-features=false` add `image = { version = "0.25.10", default-features = false, features = ["png"] }` if the fn is missing — UNVERIFIED).
- `eframe` `persistence` stores RON under `%APPDATA%\<app_name>\data\app.ron` (UNVERIFIED path; the app_name given to `run_native`). Keep user todo/notes in their own JSON via `directories` for robustness (write atomically: write temp + rename).
- Needs MSVC linker (`link.exe`) — user chose winget Rust install; the VS Build Tools (C++ workload + Windows 11 SDK) must also be present or `cargo build` fails at link.

## 6. Training: background thread vs UI thread
Network is ~tens–hundreds of params, dataset ≤ ~500 points: one SGD epoch is microseconds. Recommendation:
- **Simplest robust**: train on the UI thread in time-sliced batches — each `ui` frame, if playing, run steps until ~3–4 ms elapsed (or fixed N steps/frame, user "speed" slider), then `ctx.request_repaint()`. No locks, no races, deterministic, trivial to step/reset. Idle (paused) = no repaint requests beyond the 1 s heartbeat -> near-0 CPU.
- If you want a thread anyway (so heavy panels never slow training): worker owns `Mlp`, receives `enum Cmd { Play, Pause, Step, Reset(cfg), SetLr(f32), ... }` over `std::sync::mpsc::Sender`; publishes immutable `Arc<Snapshot { weights, biases, activations_for_probe, loss, epoch, grid: Vec<f32> }>` into `Arc<Mutex<Arc<Snapshot>>>` (or sends over a channel) at ≤30 Hz and calls `ctx.request_repaint()` (cloned `egui::Context` is `Send+Sync`). UI only clones the `Arc` (cheap) under a very short lock; never hold the lock while painting. Worker sleeps (`recv_timeout`) when paused — never busy-spins. Compute the decision grid in the worker so the UI just uploads the texture.
- Recompute activation display for the network graph with a fixed probe input (e.g. mouse-hover point or a selected sample), not per frame over the whole dataset.
- Implementation notes: flat `Vec<f32>` weights; He/Xavier init with own PRNG; activations tanh/ReLU/sigmoid/linear + derivatives; loss = MSE or BCE with sigmoid output; mini-batch SGD, momentum, Adam (store m/v per param); clip/NaN guard (if loss non-finite -> auto pause + warning). Datasets: xor, circles, spirals, moons (TF Playground's noise in `dataset.ts`: uniform noise scaled by `noise`; 500 samples classify, 50% train/test split).

## 7. Visual design
**TF Playground (read from `src/playground.ts`)**: diverging colour scale domain [-1, 0, 1] -> `#f59322` (orange, negative) / `#e8eaeb` (neutral) / `#0877bd` (blue, positive), clamped; used for edge colour (by weight sign) AND neuron-bias swatch AND heatmap. Edge width = linear clamp of |weight| 0..5 -> 1..10 px. Each neuron is a small square showing its own mini decision heatmap (DENSITY/10 = 10×10 grid per neuron, main output heatmap DENSITY=100 at 300px). Output + training/test loss numbers shown top-right, data points drawn on top as small circles coloured by class (orange/blue) with white stroke; test points have black outline. Layers are columns with +/- buttons for neurons/hidden layers; feature inputs (x1, x2, x1², sin…) on the left column; edge hover shows weight. Mimic: column layout, signed colour edges with |w|-scaled width, per-neuron mini-heatmaps (cheap: 10×10), loss curve with train + test lines.

**Dark dashboard theme (palette ideas, all UNVERIFIED aesthetic suggestions; implement via `Visuals::dark()` modified):**
1. *Midnight blue*: bg `#0B0F14`, panel `#10161D`, card `#151C25`, border `#212B38`, text `#E6EDF3`, muted `#7D8DA0`, accent cyan `#22D3EE`, ok `#34D399`, warn `#FBBF24`, danger `#F87171`.
2. *Neon-on-graphite*: bg `#0D0D12`, card `#16161D`, accent magenta `#E879F9` + violet `#818CF8`, gradient-ish line colours per core via HSV rotation.
3. *Neural palette (match Playground)*: positive `#0877BD`, negative `#F59322`, neutral `#E8EAEB` on dark bg — brighten for dark: pos `#38A6E8`, neg `#FFAE42`.
4. *OLED black* for second monitor: bg `#000000`, card `#0A0A0C`, very low-contrast borders `#1A1A1F`, text `#C9D1D9` (reduces glare/burn-in; add slow pixel-shift option if desired).
- Spacing/shape: card = `Frame::new().fill(card).stroke(Stroke::new(1.0, border)).corner_radius(10).inner_margin(14)`; `style.spacing.item_spacing = vec2(10.0, 8.0)`; `button_padding = vec2(10.0, 5.0)`; `window_corner_radius = 10`; widgets `corner_radius 6`; flat widgets (no bright fills); selection colour = accent at ~35% alpha. 12–16 px gutters between cards; large numeric readouts (clock 64–96 px) with muted small caption labels.
- Fonts: egui default (Hubot/Ubuntu-Light/NotoEmoji) is fine; for a polished look embed one proportional font via `FontDefinitions` (`font_data.insert(name, Arc::new(FontData::from_static(include_bytes!(..))))` — exact 0.38 signature UNVERIFIED, check docs) e.g. Inter + JetBrains Mono for numbers (use `egui::TextStyle`/`FontId::monospace` so digits don't jitter). Set `text_styles` sizes: Heading 22, Body 14, Small 11, Monospace 13.
- Glanceable: colour-code gauges green->amber->red thresholds (60/85%); sparklines via egui_plot (no axes, no interaction) or raw painter polylines (cheaper); animate with `ctx.animate_value_with_time` sparingly (animation forces repaints).

## Pitfalls
1. **Default eframe renderer is wgpu** (verified in Cargo features). It works but costs more RAM/startup and compile time; glow is the lighter option. Try glow first; check `NativeOptions.renderer` if both enabled.
2. Old tutorials: `fn update(&mut self, ctx, frame)`, `SidePanel`, `TopBottomPanel`, `Rounding`, `Margin::same(8.0)` (floats), `Frame::none()`, `ctx.style()` — all wrong for 0.38. App method is `ui`.
3. Idle CPU: egui repaints only on input/`request_repaint*`. Do **not** call `request_repaint()` unconditionally each frame. Use `request_repaint_after(1s)` for clocks/system stats; clock seconds text only changes at 1 Hz. While training, request repaint continuously only if playing. Animations, hovering plots, and `ctx.animate_*` request repaints too. If the window is fullscreen on a 144 Hz monitor, vsync is not an issue unless repainting continuously.
4. sysinfo: first CPU reading is meaningless; keep one `System`; per-process cpu can exceed 100 %; process list refresh is the expensive call; WMI temps unreliable on Windows; constructors return `Result`.
5. `Networks::received()` = bytes since last refresh — divide by elapsed seconds yourself; interface names are `OsString`; filter loopback/virtual adapters (sum only up/active ones or pick the max).
6. Persistence needs `features = ["persistence"]` and `Serialize/Deserialize` on state; `save` is only invoked on shutdown and every 30 s; also save explicitly on todo edits (atomic file write) so a kill/crash doesn't lose notes. Don't persist transient data (histories, textures).
7. `ColorImage` internals private in 0.38 — use constructors. Texture max side is limited (usually ≥ 2048), fine.
8. Textures: update the existing `TextureHandle` with `.set(...)`, don't `load_texture` every frame (leaks/churn).
9. Borderless fullscreen on a secondary monitor: `with_monitor(i)` indexes winit's list; always provide a keyboard shortcut (Esc / F11) to leave fullscreen/always-on-top and a visible way to close the app, since decorations may be off.
10. `windows_subsystem = "windows"` hides panics: add a panic hook that writes `%LOCALAPPDATA%\dashboard\crash.log`.
11. Linker: MSVC `link.exe` + Windows SDK required for any Rust MSVC build; `winresource` also needs `rc.exe`.
12. rand 0.10 API differs from 0.8/0.9 samples; avoid by own PRNG.
13. Pomodoro/timers: store absolute end `Instant`/`DateTime` and compute remaining each tick (don't accumulate dt); notify via `notify-rust` (optional, UNVERIFIED on Win11 toast without AppUserModelID registration; may show as "Windows PowerShell" source) or just flash the UI/`ViewportCommand::RequestUserAttention`.
14. World clocks need `chrono-tz` (embeds tz DB, adds ~0.5 MB) — acceptable.

## Could NOT verify
- Exact minimal feature set for `eframe` with `default-features=false` + glow on Windows (not compiled here).
- `egui_plot::PlotImage::new` argument list in 0.39.0; `Line::fill` existence.
- `FontData`/`FontDefinitions` 0.38 exact signatures; `Disks`/`Components` `.iter()` method names in sysinfo 0.40 (struct iteration via `&` verified in README).
- `SetMonitor` behaviour when not fullscreen; eframe persistence file location on Windows.
- Actual `MINIMUM_CPU_UPDATE_INTERVAL` constant value on Windows (docs say 200 ms-class; the Windows value was not read).
- WebSearch was not used (WebFetch of crates.io API/docs.rs/GitHub raw sources used instead; those are primary sources).
- Nothing was compiled; no code was run against these crates.
