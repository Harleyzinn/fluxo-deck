#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod lang;
mod agenda;
mod app;
mod backup;
mod command;
mod convert;
mod disk;
mod hw;
mod look;
mod media;
mod net;
mod nn;
mod periph;
mod scene;
mod store;
mod sysmon;
mod tabs;
mod theme;
mod tools;
#[cfg(test)]
mod uitest;
mod update;
mod weather;
mod win;

use eframe::egui;

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| store::log_line(&info.to_string())));
}

/// Visible desktop [left, top, right, bottom] and monitor count (Windows virtual screen).
#[cfg(windows)]
fn desktop() -> Option<([f32; 4], usize)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    // SAFETY: GetSystemMetrics has no preconditions.
    let m = |i| unsafe { GetSystemMetrics(i) };
    let (x, y, w, h) = (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN), m(SM_CXVIRTUALSCREEN), m(SM_CYVIRTUALSCREEN));
    (w > 0 && h > 0).then(|| ([x as f32, y as f32, (x + w) as f32, (y + h) as f32], m(SM_CMONITORS).max(1) as usize))
}

#[cfg(not(windows))]
fn desktop() -> Option<([f32; 4], usize)> {
    None
}

fn main() -> eframe::Result {
    install_panic_hook();
    let wait = std::time::Duration::from_secs(
        if update::post_update_flag() || std::env::args().any(|a| a == app::RESTART_ARG) { 10 } else { 0 },
    );
    if !win::claim_single_instance(wait) {
        return Ok(());
    }
    let dir = store::data_dir();
    let restored = backup::apply_pending(&dir, &backup::folder());
    let file = dir.join("settings.json");
    let first_time = !file.exists();
    let loaded = store::load_or_default::<store::Settings>(&file);
    let mut settings = loaded.value;
    if first_time {
        settings.setup_done = false;
        settings.english = !win::portuguese();
    }
    settings.sanitize();
    lang::set(settings.english);
    let restored = restored.map(|r| r.map_or_else(|e| e, |()| backup::RESTORED.into()));
    let warnings: Vec<String> = restored.into_iter().chain(loaded.warning).collect();

    if let Some((area, monitors)) = desktop() {
        let size = settings.window_size.unwrap_or([1280.0, 760.0]);
        settings.window_pos = settings.window_pos.and_then(|p| store::visible_pos(p, size, area));
        if settings.monitor.is_some_and(|m| m >= monitors) {
            settings.monitor = None; // that monitor is gone: open as a normal window
        }
    }
    let size = settings.window_size.unwrap_or([1280.0, 760.0]);
    let mut vb = egui::ViewportBuilder::default()
        .with_title("Fluxo Deck")
        .with_icon(egui::IconData {
            rgba: include_bytes!(concat!(env!("OUT_DIR"), "/icon64.rgba")).to_vec(),
            width: 64,
            height: 64,
        })
        .with_inner_size(size)
        .with_min_inner_size([900.0, 600.0])
        .with_decorations(false);
    if settings.always_on_top {
        vb = vb.with_always_on_top();
    }
    if let Some(m) = settings.monitor {
        vb = vb.with_monitor(m);
    } else if settings.start_maximized {
        vb = vb.with_maximized(true);
    } else if let Some(p) = settings.window_pos {
        vb = vb.with_position(p);
    }
    let options = eframe::NativeOptions { viewport: vb, ..Default::default() };
    eframe::run_native("Deck", options, Box::new(move |cc| Ok(Box::new(app::DeckApp::new(cc, settings, warnings)))))
}
