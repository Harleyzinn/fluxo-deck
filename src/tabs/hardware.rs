//! GPU and battery cards (Home) plus the full "Hardware" tab. Data: `hw::HwSampler`.

use super::Cx;
use crate::hw::{Battery, Gpu, HwSnap};
use crate::sysmon::pct;
use crate::theme::{self, Palette};
use eframe::egui::{self, RichText, Ui, vec2};

fn opt(v: Option<f32>, unit: &str) -> String {
    v.map_or_else(|| "—".into(), |v| format!("{v:.0}{unit}"))
}

fn vram(g: &Gpu) -> String {
    match (g.vram_used, g.vram_total) {
        (Some(u), Some(t)) => format!("{} / {}", theme::fmt_bytes(u), theme::fmt_bytes(t)),
        (Some(u), None) => theme::fmt_bytes(u),
        _ => "—".into(),
    }
}

pub fn battery_text(b: &Battery) -> (String, String) {
    let big = b.pct.map_or_else(|| "—".into(), |p| format!("{p}%"));
    let state = if b.charging {
        tr!("carregando", "charging").to_string()
    } else if b.plugged {
        tr!("na tomada", "plugged in").to_string()
    } else {
        b.secs_left.map_or_else(
            || tr!("na bateria", "on battery").into(),
            |s| trf!("{} restantes", "{} left", theme::fmt_uptime(u64::from(s))),
        )
    };
    (big, state)
}

/// Compact GPU card (~1 Home grid cell).
#[allow(dead_code)] // wired into Home by the integrator
pub fn gpu_card(ui: &mut Ui, cx: &Cx, snap: &HwSnap) {
    let p = cx.pal;
    theme::titled_card(ui, &p, "GPU", |ui| match (&snap.gpu, snap.ready) {
        (Some(g), _) => {
            let u = g.util.unwrap_or(0.0);
            ui.label(theme::big(opt(g.util, "%"), 28.0, p.gauge(u)));
            theme::caption(ui, &p, format!("VRAM {}", vram(g)));
            theme::sparkline(ui, &p, &g.hist, vec2(ui.available_width(), 28.0), p.gauge(u), Some(100.0));
        }
        (None, true) => theme::caption(ui, &p, tr!("GPU indisponível", "GPU unavailable")),
        (None, false) => theme::caption(ui, &p, tr!("Coletando...", "Collecting...")),
    });
}

/// Compact battery card; draws nothing when the machine has no battery.
#[allow(dead_code)] // wired into Home by the integrator
pub fn battery_card(ui: &mut Ui, cx: &Cx, snap: &HwSnap) {
    let (p, Some(b)) = (cx.pal, snap.battery) else { return };
    theme::titled_card(ui, &p, tr!("Bateria", "Battery"), |ui| {
        let (big, state) = battery_text(&b);
        ui.label(theme::big(big, 28.0, p.text));
        theme::caption(ui, &p, state);
        theme::hbar(ui, &p, f32::from(b.pct.unwrap_or(0)) / 100.0, p.text, 6.0);
    });
}

pub fn show(ui: &mut Ui, cx: &Cx, snap: &HwSnap) {
    let p = cx.pal;
    if !snap.ready {
        theme::card(ui, &p, |ui| {
            ui.label(RichText::new(tr!("Coletando dados...", "Collecting data...")).color(p.muted))
        });
        return;
    }
    match &snap.gpu {
        None => theme::titled_card(ui, &p, "GPU", |ui| {
            theme::caption(
                ui,
                &p,
                tr!(
                    "Nenhum contador de GPU disponível (sem driver NVIDIA e sem PDH).",
                    "No GPU counter available (no NVIDIA driver and no PDH)."
                ),
            );
        }),
        Some(g) => gpu_full(ui, &p, g),
    }
    if snap.battery.is_some() {
        ui.add_space(6.0);
        battery_card(ui, cx, snap);
    }
}

fn gpu_full(ui: &mut Ui, p: &Palette, g: &Gpu) {
    theme::titled_card(ui, p, "GPU", |ui| {
        let u = g.util.unwrap_or(0.0);
        ui.horizontal(|ui| {
            ui.label(theme::big(opt(g.util, "%"), 40.0, p.gauge(u)));
            ui.vertical(|ui| {
                ui.label(RichText::new(&g.name).color(p.muted));
                theme::caption(ui, p, trf!("fonte: {}", "source: {}", g.source));
            });
        });
        theme::sparkline(ui, p, &g.hist, vec2(ui.available_width(), 64.0), p.gauge(u), Some(100.0));
        ui.add_space(6.0);
        if let (Some(used), Some(total)) = (g.vram_used, g.vram_total) {
            theme::caption(ui, p, format!("VRAM {}", vram(g)));
            let f = pct(used, total);
            theme::hbar(ui, p, f / 100.0, p.gauge(f), 6.0);
            ui.add_space(4.0);
        }
        egui::Grid::new("gpu_stats").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
            let rows = [
                ("VRAM", vram(g)),
                (tr!("Temperatura", "Temperature"), opt(g.temp, " °C")),
                (tr!("Potência", "Power"), opt(g.power, " W")),
                ("Clock", g.clock.map_or_else(|| "—".into(), |c| format!("{c} MHz"))),
            ];
            for (k, v) in rows {
                theme::caption(ui, p, k);
                ui.label(v);
                ui.end_row();
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_labels() {
        let b = |pct, charging, plugged, secs_left| Battery { pct, charging, plugged, secs_left };
        assert_eq!(battery_text(&b(Some(55), true, true, None)), ("55%".into(), "carregando".into()));
        assert_eq!(battery_text(&b(Some(100), false, true, None)).1, "na tomada");
        assert_eq!(battery_text(&b(Some(40), false, false, Some(7500))).1, "2h 05m restantes");
        assert_eq!(battery_text(&b(None, false, false, None)), ("—".into(), "na bateria".into()));
    }

    #[test]
    fn optional_values() {
        assert_eq!(opt(None, " W"), "—");
        assert_eq!(opt(Some(61.4), " °C"), "61 °C");
    }
}
