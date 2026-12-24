//! "Periféricos" tab + compact Home card. Data: `periph::PeriphSampler`. Black and white, painter icons only.

use super::Cx;
use crate::periph::{Device, Role, Snap, helper_url};
use crate::theme::{self, Palette};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, vec2};

#[derive(Default, Clone, Copy)]
pub struct Action {
    pub refresh: bool,
    /// the notification setting was toggled (needs saving)
    pub changed: bool,
}

fn battery_icon(ui: &mut Ui, p: &Palette, pct: Option<u8>, charging: bool, size: Vec2) {
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let pt = ui.painter();
    let body = Rect::from_min_max(r.min, Pos2::new(r.max.x - size.y * 0.18, r.max.y));
    pt.rect_stroke(body, 3, Stroke::new(1.5, p.text), StrokeKind::Inside);
    pt.rect_filled(
        Rect::from_center_size(Pos2::new(r.max.x - size.y * 0.08, r.center().y), vec2(size.y * 0.16, size.y * 0.4)),
        1,
        p.text,
    );
    if let Some(v) = pct {
        let inner = body.shrink(3.0);
        let w = inner.width() * f32::from(v.min(100)) / 100.0;
        pt.rect_filled(
            Rect::from_min_size(inner.min, vec2(w, inner.height())),
            1,
            if v <= 20 { p.text } else { p.muted },
        );
    }
    if charging {
        let c = body.center();
        let h = body.height() * 0.35;
        // bolt: black outline over white so it reads on both fill states
        for (col, wd) in [(Color32::BLACK, 4.0), (Color32::WHITE, 1.8)] {
            pt.add(Shape::line(
                vec![
                    c + vec2(h * 0.3, -h),
                    c + vec2(-h * 0.4, h * 0.1),
                    c + vec2(h * 0.4, -h * 0.1),
                    c + vec2(-h * 0.3, h),
                ],
                Stroke::new(wd, col),
            ));
        }
    }
}

fn role_icon(ui: &mut Ui, p: &Palette, role: Role, r: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(r * 2.0), Sense::hover());
    let (pt, c, s) = (ui.painter(), rect.center(), Stroke::new(1.6, p.text));
    let u = |x: f32, y: f32| c + vec2(x * r, y * r);
    match role {
        Role::Mouse => {
            pt.rect_stroke(Rect::from_min_max(u(-0.5, -0.9), u(0.5, 0.9)), 10, s, StrokeKind::Inside);
            pt.line_segment([u(0.0, -0.9), u(0.0, -0.2)], s);
            pt.line_segment([u(-0.5, -0.2), u(0.5, -0.2)], s);
        }
        Role::Headset => {
            let arc: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
                    u(0.75 * a.cos(), 0.1 + 0.85 * a.sin())
                })
                .collect();
            pt.add(Shape::line(arc, s));
            for x in [-0.75, 0.75] {
                pt.rect_filled(Rect::from_center_size(u(x, 0.25), vec2(r * 0.45, r * 0.8)), 3, p.text);
            }
        }
        Role::Other => {
            pt.circle_stroke(c, r * 0.7, s);
        }
    }
}

fn level_text(d: &Device) -> String {
    d.pct.map_or_else(|| tr!("sem leitura", "no reading").into(), |p| format!("{p}%"))
}

fn device_card(ui: &mut Ui, p: &Palette, d: &Device, at: &str) {
    theme::card(ui, p, |ui| {
        ui.horizontal(|ui| {
            role_icon(ui, p, d.role, 16.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(&d.name).strong());
                let kind = match d.role {
                    Role::Mouse => "mouse",
                    Role::Headset => "headset",
                    Role::Other => tr!("outro", "other"),
                };
                theme::caption(ui, p, if d.id.is_empty() { kind.to_string() } else { format!("{kind} · {}", d.id) });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(theme::big(
                    level_text(d),
                    if d.pct.is_some() { 26.0 } else { 16.0 },
                    if d.pct.is_some() { p.text } else { p.muted },
                ));
                battery_icon(ui, p, d.pct, d.charging == Some(true), vec2(40.0, 20.0));
            });
        });
        ui.add_space(4.0);
        match d.pct {
            Some(v) => {
                theme::hbar(ui, p, f32::from(v) / 100.0, p.text, 6.0);
                let ch = if d.charging == Some(true) { tr!(" · carregando", " · charging") } else { "" };
                let when = if d.reason.is_empty() { trf!("atualizado {at}", "updated {at}") } else { d.reason.clone() };
                theme::caption(
                    ui,
                    p,
                    trf!("fonte: {}{ch} · {when}", "source: {}{ch} · {when}", crate::lang::named(d.source)),
                );
            }
            None => {
                theme::caption(ui, p, trf!("{} (fonte: {})", "{} (source: {})", d.reason, crate::lang::named(d.source)))
            }
        }
    });
}

fn at_text(s: &Snap) -> String {
    s.at.map_or_else(|| "—".into(), |t| t.format("%H:%M:%S").to_string())
}

/// Compact Home card (one grid cell): one row per peripheral.
#[allow(dead_code)] // wired into Home by the integrator
pub fn peripherals_card(ui: &mut Ui, cx: &Cx, snap: &Snap) {
    let p = cx.pal;
    theme::titled_card(ui, &p, tr!("Periféricos", "Peripherals"), |ui| {
        if !snap.ready {
            theme::caption(ui, &p, tr!("Coletando...", "Collecting..."));
        } else if snap.devices.is_empty() {
            theme::caption(ui, &p, tr!("Nenhum mouse/headset sem fio detectado", "No wireless mouse/headset detected"));
        }
        for d in snap.devices.iter().take(4) {
            ui.horizontal(|ui| {
                role_icon(ui, &p, d.role, 9.0);
                battery_icon(ui, &p, d.pct, d.charging == Some(true), vec2(26.0, 13.0));
                let live = d.pct.is_some() && d.reason.is_empty();
                ui.label(theme::big(level_text(d), 15.0, if live { p.text } else { p.muted }));
                ui.add(egui::Label::new(RichText::new(&d.name).small().color(p.muted)).truncate());
            });
        }
    });
}

pub fn show(ui: &mut Ui, cx: &Cx, snap: &Snap, notify: &mut bool) -> Action {
    let p = cx.pal;
    let mut act = Action::default();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.button(tr!("Atualizar", "Refresh")).clicked() {
                act.refresh = true;
            }
            act.changed = ui.checkbox(notify, tr!("Avisar bateria baixa (20% e 10%)", "Warn about low battery (20% and 10%)")).changed();
            theme::caption(ui, &p, trf!("última leitura {}", "last reading {}", at_text(snap)));
        });
        ui.add_space(6.0);
        if !snap.ready {
            theme::card(ui, &p, |ui| ui.label(RichText::new(tr!("Coletando dados...", "Collecting data...")).color(p.muted)));
        }
        for d in &snap.devices {
            device_card(ui, &p, d, &at_text(snap));
            ui.add_space(6.0);
        }
        if snap.ready && snap.devices.is_empty() {
            theme::titled_card(ui, &p, tr!("Nenhum periférico", "No peripherals"), |ui| theme::caption(ui, &p, tr!("Nenhum mouse ou headset detectado. Veja o diagnóstico.", "No mouse or headset detected. See the diagnostics.")));
        }
        if snap.ready && !snap.helper_found {
            theme::caption(ui, &p, tr!("Para headsets suportados, coloque headsetcontrol.exe no PATH ou ao lado do Deck (não é baixado automaticamente):", "For supported headsets, put headsetcontrol.exe in PATH or next to the Deck (it is not downloaded automatically):"));
            ui.hyperlink(helper_url());
        }
        ui.add_space(6.0);
        egui::CollapsingHeader::new(tr!("Diagnóstico (todas as camadas)", "Diagnostics (all layers)")).show(ui, |ui| {
            for l in &snap.diag {
                ui.label(RichText::new(l).monospace().small().color(p.muted));
            }
        });
    });
    act
}
