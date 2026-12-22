//! Home: glanceable grid of cards summarising every other tab.

use super::Cx;
use super::agenda::AgendaState;
use super::focus::FocusState;
use super::media::MediaState;
use super::neural::NeuralState;
use super::notes::NotesState;
use super::tools::ToolsState;
use super::weather::WeatherState;
use super::{Tab, disk, hardware};
use crate::hw::HwSnap;
use crate::store::Settings;
use crate::theme;
use eframe::egui::{self, RichText, Sense, Ui, vec2};
use std::time::Instant;

/// Everything Home needs from the other tabs (cards live next to their modules).
pub struct HomeData<'a> {
    pub focus: &'a FocusState,
    pub notes: &'a NotesState,
    pub neural: &'a mut NeuralState,
    pub settings: &'a Settings,
    pub media: &'a mut MediaState,
    pub hw: &'a HwSnap,
    pub weather: &'a WeatherState,
    pub agenda: &'a mut AgendaState,
    pub tools: &'a ToolsState,
    pub periph: &'a crate::periph::Snap,
}

/// Returns the tab to open when a card asks for it.
pub fn show(ui: &mut Ui, cx: &Cx, d: HomeData<'_>) -> Option<Tab> {
    let HomeData { focus, notes, neural, settings: s, media, hw, weather, agenda, tools, periph } = d;
    let mut open = None;
    let p = cx.pal;
    let sys = &cx.sys;
    neural.refresh_texture(ui.ctx());
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.columns(3, |c| {
            // ---- clock
            theme::titled_card(&mut c[0], &p, "Agora", |ui| {
                ui.label(theme::big(cx.now.format("%H:%M:%S").to_string(), 52.0, p.text));
                let dia = ["segunda", "terça", "quarta", "quinta", "sexta", "sábado", "domingo"]
                    [chrono::Datelike::weekday(&cx.now).num_days_from_monday() as usize];
                ui.label(RichText::new(format!("{dia}, {}", cx.now.format("%d/%m/%Y"))).color(p.muted));
                if sys.ready {
                    theme::caption(ui, &p, format!("uptime {}", theme::fmt_uptime(sys.uptime)));
                }
            });
            // ---- cpu
            theme::titled_card(&mut c[1], &p, "CPU", |ui| {
                ui.label(theme::big(format!("{:.0}%", sys.cpu), 40.0, p.gauge(sys.cpu)));
                theme::sparkline(
                    ui,
                    &p,
                    &sys.cpu_hist,
                    vec2(ui.available_width(), 40.0),
                    p.gauge(sys.cpu),
                    Some(100.0),
                );
            });
            // ---- ram
            theme::titled_card(&mut c[2], &p, "RAM", |ui| {
                let m = sys.mem_pct();
                ui.label(theme::big(format!("{m:.0}%"), 40.0, p.gauge(m)));
                theme::sparkline(ui, &p, &sys.mem_hist, vec2(ui.available_width(), 40.0), p.gauge(m), Some(100.0));
            });
        });
        ui.add_space(4.0);
        ui.columns(3, |c| {
            theme::titled_card(&mut c[0], &p, "Rede", |ui| {
                ui.label(RichText::new(format!("Baixa {}", theme::fmt_rate(sys.down))).color(p.ok).strong());
                ui.label(RichText::new(format!("Sobe {}", theme::fmt_rate(sys.up))).color(p.accent).strong());
                theme::sparkline(ui, &p, &sys.down_hist, vec2(ui.available_width(), 30.0), p.ok, None);
            });
            theme::titled_card(&mut c[1], &p, "Timer", |ui| {
                match focus.next_timer(Instant::now(), s) {
                    Some((name, left)) => {
                        ui.label(theme::big(theme::fmt_clock(left.as_secs() + 1), 40.0, p.accent));
                        ui.label(RichText::new(name).color(p.muted));
                    }
                    None => {
                        ui.label(theme::big("--:--", 40.0, p.muted));
                        theme::caption(ui, &p, "nenhum timer ativo");
                    }
                }
                if focus.stopwatch_running() {
                    theme::caption(ui, &p, "cronômetro rodando");
                }
            });
            theme::titled_card(&mut c[2], &p, "Tarefas abertas", |ui| {
                let open: Vec<_> = notes.open_tasks().collect();
                ui.label(theme::big(open.len().to_string(), 40.0, p.text));
                for t in open.iter().take(4) {
                    let line: String = t.text.chars().take(34).collect();
                    ui.label(RichText::new(format!("- {line}")).small().color(p.muted));
                }
            });
        });
        ui.add_space(4.0);
        ui.columns(2, |c| {
            theme::titled_card(&mut c[0], &p, "Neural", |ui| {
                ui.horizontal(|ui| {
                    let side = 150.0;
                    let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
                    neural.paint_map(ui, rect, &p, true);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(neural.cfg.dataset.label()).strong().color(p.accent));
                        ui.label(RichText::new(neural.summary()).color(p.text));
                        theme::caption(ui, &p, neural.state_label());
                    });
                });
            });
            if disk::disk_card(&mut c[1], cx) {
                open = Some(Tab::Disk);
            }
        });
        ui.add_space(4.0);
        ui.columns(3, |c| {
            media.home_card(&mut c[0], cx);
            hardware::gpu_card(&mut c[1], cx, hw);
            tools.ping_card(&mut c[2], cx);
        });
        ui.add_space(4.0);
        ui.columns(3, |c| {
            weather.weather_card(&mut c[0], &p);
            agenda.next_events_card(&mut c[1], &p, cx.now);
            agenda.habits_card(&mut c[2], &p, cx.now.date_naive());
        });
        ui.add_space(4.0);
        ui.columns(3, |c| {
            super::peripherals::peripherals_card(&mut c[0], cx, periph);
            hardware::battery_card(&mut c[1], cx, hw);
        });
    });
    open
}
