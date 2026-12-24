//! Home: glanceable grid of cards summarising every other tab. Cards can be hidden in Config.

use super::Cx;
use super::agenda::AgendaState;
use super::focus::FocusState;
use super::market::MarketState;
use super::media::MediaState;
use super::money::MoneyState;
use super::neural::NeuralState;
use super::news::NewsState;
use super::notes::NotesState;
use super::roblox::RobloxState;
use super::tools::ToolsState;
use super::usage::UsageState;
use super::weather::WeatherState;
use super::{Tab, disk, hardware};
use crate::hw::HwSnap;
use crate::store::Settings;
use crate::theme;
use eframe::egui::{self, RichText, Sense, Ui, vec2};
use std::time::Instant;

/// (key saved in settings, label). Order = order on screen, left to right.
pub const CARDS: [(&str, &str); 21] = [
    ("clock", "Relógio"),
    ("cpu", "CPU"),
    ("ram", "RAM"),
    ("net", "Rede"),
    ("timer", "Timer"),
    ("tasks", "Tarefas"),
    ("weather", "Clima"),
    ("market", "Cotações"),
    ("events", "Próximos eventos"),
    ("news", "Notícias"),
    ("usage", "Tempo de uso"),
    ("countdown", "Contagem regressiva"),
    ("media", "Mídia"),
    ("gpu", "GPU"),
    ("disk", "Disco"),
    ("ping", "Latência"),
    ("habits", "Hábitos"),
    ("neural", "Neural"),
    ("power", "Baterias"),
    ("roblox", "Roblox"),
    ("money", "Gastos"),
];

/// Everything Home needs from the other tabs (cards live next to their modules).
pub struct HomeData<'a> {
    pub focus: &'a FocusState,
    pub notes: &'a NotesState,
    pub neural: &'a mut NeuralState,
    pub settings: &'a Settings,
    pub media: &'a mut MediaState,
    pub hw: &'a HwSnap,
    pub weather: &'a WeatherState,
    pub market: &'a MarketState,
    pub news: &'a mut NewsState,
    pub usage: &'a UsageState,
    pub roblox: &'a mut RobloxState,
    pub money: &'a MoneyState,
    pub agenda: &'a mut AgendaState,
    pub tools: &'a mut ToolsState,
    pub periph: &'a crate::periph::Snap,
}

/// Returns the tab to open when a card asks for it.
pub fn show(ui: &mut Ui, cx: &Cx, mut d: HomeData<'_>) -> Option<Tab> {
    let mut open = None;
    let mut shown: Vec<&str> =
        CARDS.iter().map(|c| c.0).filter(|k| !d.settings.home_hidden.iter().any(|h| h == k)).collect();
    crate::store::arrange(&mut shown, &d.settings.home_order, |k| k.to_string());
    if shown.contains(&"neural") {
        d.neural.refresh_texture(ui.ctx());
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if shown.is_empty() {
            theme::caption(
                ui,
                &cx.pal,
                tr!(
                    "Todos os cartões estão ocultos. Escolha quais mostrar em Config.",
                    "All cards are hidden. Choose which to show in Settings."
                ),
            );
            return;
        }
        // each column stacks on its own, so a short card never leaves a hole beside a tall one
        let layout = cx.pal.look.home;
        let mut one = |ui: &mut Ui, key: &&str| {
            let title = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 32.0));
            if let Some(t) = card(ui, cx, key, &mut d) {
                open = Some(t);
            }
            if title_clicked(ui, cx, title, key) {
                open = Some(tab_of(key));
                if *key == "ping" {
                    d.tools.open_ping();
                }
            }
            ui.add_space(2.0);
        };
        let full = ui.available_width();
        let width = if layout == "center" { full.min(1080.0) } else { full };
        let mut rest = &shown[..];
        if let ("wide", Some((first, others))) = (layout, shown.split_first()) {
            one(ui, first);
            rest = others;
        }
        ui.horizontal_top(|ui| {
            ui.add_space((full - width) / 2.0);
            ui.vertical(|ui| {
                ui.set_width(width);
                let (each, max) = if layout == "dense" { (285.0, 6) } else { (340.0, 5) };
                let n = ((width / each) as usize).clamp(2, max);
                ui.columns(n, |cols| {
                    if layout == "stagger" {
                        cols.iter_mut().skip(1).step_by(2).for_each(|c| c.add_space(34.0));
                    }
                    for (i, key) in rest.iter().enumerate() {
                        one(&mut cols[i % n], key);
                    }
                });
            });
        });
    });
    open
}

/// The title strip of a card has no widgets of its own, so it opens the tab. Call after drawing the card.
fn title_clicked(ui: &mut Ui, cx: &Cx, strip: egui::Rect, key: &str) -> bool {
    let r = ui.interact(strip, ui.scope_id().with(key), Sense::click());
    if r.hovered() {
        let font = egui::FontId::proportional(11.5);
        let at = strip.right_top() + vec2(-14.0, 14.0);
        ui.painter().text(at, egui::Align2::RIGHT_TOP, tr!("abrir", "open"), font, cx.pal.text);
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

pub fn tab_of(key: &str) -> Tab {
    match key {
        "cpu" | "ram" | "net" => Tab::System,
        "clock" | "timer" => Tab::Focus,
        "tasks" => Tab::Notes,
        "weather" => Tab::Weather,
        "market" => Tab::Market,
        "events" | "countdown" | "habits" => Tab::Agenda,
        "news" => Tab::News,
        "usage" => Tab::Usage,
        "media" => Tab::Media,
        "gpu" => Tab::Hardware,
        "disk" => Tab::Disk,
        "ping" => Tab::Tools,
        "neural" => Tab::Neural,
        "power" => Tab::Peripherals,
        "roblox" => Tab::Roblox,
        "money" => Tab::Money,
        _ => Tab::Home,
    }
}

fn card(ui: &mut Ui, cx: &Cx, key: &str, d: &mut HomeData<'_>) -> Option<Tab> {
    let p = cx.pal;
    let sys = &cx.sys;
    match key {
        "clock" => theme::titled_card(ui, &p, tr!("Agora", "Now"), |ui| {
            ui.label(theme::big(cx.now.format("%H:%M:%S").to_string(), 52.0, p.text));
            ui.label(RichText::new(theme::fmt_date(&cx.now)).color(p.muted));
            if sys.ready {
                theme::caption(ui, &p, trf!("ligado há {}", "up for {}", theme::fmt_uptime(sys.uptime)));
            }
        }),
        "cpu" => theme::titled_card(ui, &p, "CPU", |ui| {
            let col = p.gauge(sys.cpu);
            ui.label(theme::big(format!("{:.0}%", sys.cpu), 40.0, col));
            theme::sparkline(ui, &p, &sys.cpu_hist, vec2(ui.available_width(), 40.0), col, Some(100.0));
        }),
        "ram" => theme::titled_card(ui, &p, "RAM", |ui| {
            let m = sys.mem_pct();
            ui.label(theme::big(format!("{m:.0}%"), 40.0, p.gauge(m)));
            theme::sparkline(ui, &p, &sys.mem_hist, vec2(ui.available_width(), 40.0), p.gauge(m), Some(100.0));
        }),
        "net" => theme::titled_card(ui, &p, tr!("Rede", "Network"), |ui| {
            ui.label(RichText::new(trf!("Baixa {}", "Down {}", theme::fmt_rate(sys.down))).color(p.ok).strong());
            ui.label(RichText::new(trf!("Sobe {}", "Up {}", theme::fmt_rate(sys.up))).color(p.accent).strong());
            theme::sparkline(ui, &p, &sys.down_hist, vec2(ui.available_width(), 30.0), p.ok, None);
        }),
        "timer" => theme::titled_card(ui, &p, "Timer", |ui| {
            match d.focus.next_timer(Instant::now(), d.settings) {
                Some((name, left)) => {
                    ui.label(theme::big(theme::fmt_clock(left.as_secs() + 1), 40.0, p.accent));
                    ui.label(RichText::new(name).color(p.muted));
                }
                None => {
                    ui.label(theme::big("--:--", 40.0, p.muted));
                    theme::caption(ui, &p, tr!("nenhum timer ativo", "no active timer"));
                }
            }
            if d.focus.stopwatch_running() {
                theme::caption(ui, &p, tr!("cronômetro rodando", "stopwatch running"));
            }
            let today = d.focus.stats.minutes(cx.now.date_naive());
            if today > 0 {
                theme::caption(ui, &p, trf!("foco hoje: {}", "focus today: {}", super::focus::fmt_minutes(today)));
            }
        }),
        "tasks" => theme::titled_card(ui, &p, tr!("Tarefas abertas", "Open tasks"), |ui| {
            let open: Vec<_> = d.notes.open_tasks().collect();
            ui.label(theme::big(open.len().to_string(), 40.0, p.text));
            for t in open.iter().take(4) {
                ui.add(egui::Label::new(RichText::new(format!("- {}", t.text)).small().color(p.muted)).truncate());
            }
        }),
        "neural" => theme::titled_card(ui, &p, "Neural", |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(120.0, 120.0), Sense::hover());
                d.neural.paint_map(ui, rect, &p, true);
                ui.vertical(|ui| {
                    ui.label(RichText::new(d.neural.cfg.dataset.label()).strong().color(p.accent));
                    ui.label(RichText::new(d.neural.summary()).color(p.text));
                    theme::caption(ui, &p, d.neural.state_label());
                });
            });
        }),
        "disk" => {
            if disk::disk_card(ui, cx) {
                return Some(Tab::Disk);
            }
        }
        "media" => d.media.home_card(ui, cx),
        "gpu" => hardware::gpu_card(ui, cx, d.hw),
        "ping" => d.tools.ping_card(ui, cx),
        "weather" => d.weather.weather_card(ui, &p),
        "market" => d.market.home_card(ui, &p),
        "events" => d.agenda.next_events_card(ui, &p, cx.now),
        "news" => d.news.home_card(ui, cx),
        "usage" => d.usage.home_card(ui, cx),
        "roblox" => d.roblox.home_card(ui, cx),
        "money" => d.money.home_card(ui, cx),
        "countdown" => d.agenda.countdown_card(ui, &p, cx.now.date_naive()),
        "habits" => d.agenda.habits_card(ui, &p, cx.now.date_naive()),
        "power" => {
            super::peripherals::peripherals_card(ui, cx, d.periph);
            ui.add_space(2.0);
            hardware::battery_card(ui, cx, d.hw);
        }
        _ => {}
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_title_opens_the_tab() {
        let (cx, mut scr) = (crate::uitest::cx(), crate::uitest::Screen::new());
        let (mut opened, mut pressed) = (0, 0);
        let mut show = |ui: &mut Ui| {
            let strip = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 32.0));
            theme::titled_card(ui, &cx.pal, "Teste", |ui| pressed += u32::from(ui.button("Dentro").clicked()));
            opened += u32::from(title_clicked(ui, &cx, strip, "x"));
        };
        scr.frame(vec![], &mut show);
        scr.frame(vec![], &mut show);
        scr.click("TESTE", &mut show);
        assert!(scr.has("abrir"));
        scr.click("Dentro", &mut show);
        assert_eq!((opened, pressed), (1, 1));
    }

    #[test]
    fn every_card_opens_a_tab() {
        for (key, _) in CARDS {
            assert_ne!(tab_of(key), Tab::Home, "{key}");
        }
    }
}
