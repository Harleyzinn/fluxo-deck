# BUILD_NOTES: Deck

## Build / run
```powershell
$env:Path += ";$env:USERPROFILE\.cargo\bin"
cd deck
cargo test            # 19 tests
cargo clippy --all-targets   # 0 warnings
cargo build --release # -> target\release\deck.exe (lto fat, strip, no console, icon + version info embedded)
```
Needs `rc.exe` (Windows SDK) for the icon: `winresource` in `build.rs` fails the build loudly if it is missing.
State lives in `%APPDATA%\deck\data\` (`settings.json`, `notes.json`, `crash.log`; corrupt files are moved to `*.bak`; a UTF-8 BOM in the JSON is tolerated).

## File map (`deck/src`)
- `main.rs`: panic hook (-> `store::log_line`), settings load, startup window validation (`desktop()` = Win32 virtual screen + monitor count; off-screen saved pos dropped, missing `monitor` index falls back to a normal window), undecorated viewport + runtime icon.
- `build.rs`: draws the B/W icon (rounded outline + 3-node net, 4x supersampled) -> `deck.ico` (16/32/48/256 PNG frames, embedded via `winresource`, ProductName "Deck") and `icon64.rgba` (runtime `with_icon`).
- `app.rs`: shell. Custom title bar (DECK label, drag = `StartDrag`, double click = maximize, minimize/maximize/close drawn with the painter), 1px `border` outline, edge resize via `BeginResize` (5 px zone), sidebar, status bar, static alert banner (no repaint loop), repaint scheduling, windows toast thread, window commands, F11/Esc.
- `theme.rs`: B/W palette, widgets, `Icon` + `draw_icon`/`icon_button` (painter icons: egui's fonts lack symbol/emoji glyphs, so the UI has none).
- `store.rs`: `save_atomic`, `load_or_default`, `Settings` (+`notify_windows`, serde default), `visible_pos` (tested clamp), `log_line`.
- `sysmon.rs`: sampler thread. `set_level`: 0 hidden / 1 Home (no UI wake-ups, the clock tick repaints) / 2 Sistema (wake-ups + process scan; the scan only runs while Sistema is open).
- `nn/{data,net,train}.rs`: unchanged maths. `nn/worker.rs`: training thread.
- `tabs/*`: one module per tab; `tabs/neural.rs` only sends commands and draws the latest snapshot.

## Neural worker (`nn/worker.rs`)
- UI -> worker: `mpsc` `Cmd` (Play, Step, Reset, SetCfg, Wake, Quit). Worker -> UI: immutable `Arc<Snapshot>` swapped under a mutex (lock held only for the Arc clone, never while rendering; poisoned locks are recovered).
- Snapshot has net weights, train/test points, metric history, counters, `playing/converged/error`, and the decision grid (100x100, computed in the worker, new `grid_id` => UI rebuilds the texture).
- Worker blocks in `recv()` when paused, converged or the view is hidden (`set_visible(0)`): no busy loop. Tick 33 ms on Neural, 100 ms on Home (steps per tick scaled so throughput is the same), grid recomputed at most every 50 ms while playing.
- Convergence: after >= 100 epochs since play/reset/config change, if train loss improved < 0.5% between the older and newer 50 epochs (`plateaued`, tested) it stops (`converged`); Play resumes.
- A panic in the worker is caught (`catch_unwind`) and shown as an error line; release profile no longer uses `panic = "abort"` for that reason. `Worker::stop` sends Quit and joins (called in `on_exit`, also on Drop).

## Measured here (release, 1280x720, 10 s windows after >= 12 s warm-up; single runs are noisy, +-1%)
- Home 2.7-3.0 % of one core (was ~4.7 %), Sistema 1.1 %, Neural paused ~0.5 %, Neural training 25 % (30 fps GL repaint + training).
- Home is 1 frame/s; `ui()` takes ~0.3 ms, the rest is egui tessellation + GL/driver per frame, which I did not manage to cut below ~2.7 % (Sistema, also 1 fps, is 1.1 %; the large clock text tabs Home/Foco cost more). Not under the 2 % target: not solved.

## Verified
- `cargo clippy --all-targets`: 0 warnings. `cargo test`: 19/19. `cargo build --release` OK, exe shows 32x32 icon in Explorer API, ProductName "Deck".
- GUI launched and screenshotted (1280x720 all tabs, Neural also at 1700x1000 and 900x600). Neural layout fixed (root cause: `allocate_ui` inside a horizontal layout inherited the horizontal layout; now `allocate_ui_with_layout(top_down)`; slider rail was invisible because `inactive.bg_fill == card`).
- Toast: `notify-rust` (no default features => only `tauri-winrt-notification` on Windows, no zbus) `show()` returns Ok from a standalone test; the toast itself was not visually confirmed. It uses the default app id, so Windows may label it with the PowerShell/Terminal name.

## Known limits / not verified
- Off-screen check uses `GetSystemMetrics` virtual screen before DPI awareness is set, so on mixed-DPI setups the check is approximate (it only has to catch "window on an unplugged monitor").
- Monitor option = borderless fullscreen on monitor N; ordering of indices vs. Windows' own numbering not verified on a real second monitor.
- At 900 px wide the Neural tab stacks controls above the graph (scroll); only 1280/1700/900 were checked visually.
- Settings `borderless` was removed (window is always undecorated); old settings.json files still load (unknown fields ignored).

## Deviations from SPEC
- Extra `sysmon.rs`, `build.rs`. No `rand` crate. No eframe persistence. Inputs of the net are just (x, y). Neurons coloured by activation at the point under the mouse on the map.
- Pomodoro finish = static banner (dismissable, no repaint) + taskbar attention + optional Windows toast (Config).
