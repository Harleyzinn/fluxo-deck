//! Tempo de uso: seconds each program spent in front, per day. Kept only in a local file.

use super::Cx;
use crate::store;
use crate::theme::{self, Palette};
use chrono::{Datelike, Days, NaiveDate};
use eframe::egui::{self, Align2, FontId, RichText, Sense, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(5);
const SAVE_EVERY: Duration = Duration::from_secs(60);
/// Without keyboard or mouse for this long nobody is using the program (unless it fills the screen).
const AWAY: Duration = Duration::from_secs(5 * 60);
const KEEP_DAYS: u64 = 30;

type Day = BTreeMap<String, u32>;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct UsageData {
    paused: bool,
    days: BTreeMap<NaiveDate, Day>,
}

impl UsageData {
    fn add(&mut self, today: NaiveDate, app: &str, secs: u32) {
        let t = self.days.entry(today).or_default().entry(app.to_string()).or_default();
        *t = t.saturating_add(secs);
        let oldest = today - Days::new(KEEP_DAYS - 1);
        self.days.retain(|d, _| *d >= oldest);
    }

    /// Programs of the last `n` days, most used first, and their sum.
    fn top(&self, today: NaiveDate, n: u64) -> (Vec<(String, u32)>, u32) {
        let mut sum = Day::new();
        for (_, day) in self.days.range(today - Days::new(n - 1)..=today) {
            for (app, s) in day {
                *sum.entry(app.clone()).or_default() += s;
            }
        }
        let total = sum.values().sum();
        let mut v: Vec<_> = sum.into_iter().collect();
        v.sort_by_key(|(_, s)| std::cmp::Reverse(*s));
        (v, total)
    }
}

/// Program in front right now, or None when nobody is at the PC.
fn current() -> Option<String> {
    let (pid, fullscreen) = crate::win::foreground()?;
    let name = crate::media::process_name(pid)?;
    // the desktop also "fills the screen", and so does this app on its monitor
    let watching = fullscreen && pid != std::process::id() && !name.eq_ignore_ascii_case("explorer");
    if name.eq_ignore_ascii_case("LockApp") || (crate::win::idle() >= AWAY && !watching) {
        return None;
    }
    Some(pretty(&name))
}

fn pretty(name: &str) -> String {
    if name.to_lowercase().starts_with("fluxo-deck") {
        return "Fluxo Deck".into();
    }
    if name.eq_ignore_ascii_case("explorer") {
        return "Explorador de Arquivos".into();
    }
    let mut c = name.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn fmt(secs: u32) -> String {
    let m = secs / 60;
    match m {
        0 => "menos de 1 min".into(),
        1..60 => format!("{m} min"),
        _ => format!("{} h {:02} min", m / 60, m % 60),
    }
}

fn lock(d: &Mutex<UsageData>) -> MutexGuard<'_, UsageData> {
    d.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct UsageState {
    data: Arc<Mutex<UsageData>>,
    path: PathBuf,
    quit: Sender<()>,
    period: u64,
    confirm_clear: bool,
    err: Option<String>,
}

impl UsageState {
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let l = store::load_or_default::<UsageData>(&path);
        let data = Arc::new(Mutex::new(l.value));
        let (quit, rx) = mpsc::channel::<()>();
        let (d, file) = (data.clone(), path.clone());
        let spawned = std::thread::Builder::new().name("usage".into()).spawn(move || {
            let (mut last, mut saved, mut dirty) = (Instant::now(), Instant::now(), false);
            while let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(TICK) {
                let secs = last.elapsed().as_secs();
                last += Duration::from_secs(secs);
                // a long gap means the PC was asleep
                let paused = lock(&d).paused;
                if secs <= 3 * TICK.as_secs()
                    && !paused
                    && let Some(app) = current()
                {
                    lock(&d).add(chrono::Local::now().date_naive(), &app, secs as u32);
                    dirty = true;
                }
                if dirty && saved.elapsed() >= SAVE_EVERY {
                    if let Err(e) = store::save_atomic(&file, &*lock(&d)) {
                        store::log_line(&format!("usage save failed: {e}"));
                    }
                    (saved, dirty) = (Instant::now(), false);
                }
            }
        });
        if spawned.is_err() {
            store::log_line("usage thread failed to start");
        }
        (Self { data, path, quit, period: 1, confirm_clear: false, err: None }, l.warning)
    }

    fn save(&self) -> Option<String> {
        store::save_atomic(&self.path, &*lock(&self.data)).err().map(|e| format!("Falha ao salvar: {e}"))
    }

    pub fn stop(&self) {
        let _ = self.quit.send(());
        let _ = self.save();
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let today = cx.now.date_naive();
        let mut changed = false;
        ui.horizontal(|ui| {
            for (n, label) in [(1, "Hoje"), (7, "7 dias"), (30, "30 dias")] {
                ui.selectable_value(&mut self.period, n, label);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.confirm_clear {
                    if ui.button("Cancelar").clicked() {
                        self.confirm_clear = false;
                    }
                    if ui.button(RichText::new("Apagar tudo mesmo").color(p.danger)).clicked() {
                        lock(&self.data).days.clear();
                        self.confirm_clear = false;
                        changed = true;
                    }
                } else if ui.button("Apagar registro").clicked() {
                    self.confirm_clear = true;
                }
                let mut on = !lock(&self.data).paused;
                if ui.checkbox(&mut on, "Registrar").changed() {
                    lock(&self.data).paused = !on;
                    changed = true;
                }
            });
        });
        if changed {
            self.err = self.save();
        }
        if let Some(e) = &self.err {
            ui.label(RichText::new(e).small().color(p.danger));
        }
        ui.add_space(6.0);
        let d = lock(&self.data);
        let (apps, total) = d.top(today, self.period);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            theme::titled_card(ui, &p, "Últimos 7 dias", |ui| {
                ui.set_min_width(ui.available_width());
                week_chart(ui, &p, &d, today);
            });
            ui.add_space(6.0);
            theme::titled_card(ui, &p, "Por programa", |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::big(fmt(total), 34.0, p.text));
                ui.add_space(4.0);
                for (app, secs) in apps.iter().take(20) {
                    ui.horizontal(|ui| {
                        ui.label(app);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            theme::caption(ui, &p, format!("{:.0}%", 100.0 * *secs as f32 / total.max(1) as f32));
                            ui.label(RichText::new(fmt(*secs)).strong());
                        });
                    });
                    theme::hbar(ui, &p, *secs as f32 / apps[0].1.max(1) as f32, p.accent, 6.0);
                    ui.add_space(4.0);
                }
                if apps.is_empty() {
                    theme::caption(ui, &p, if d.paused { "registro pausado" } else { "contando a partir de agora…" });
                }
            });
            theme::caption(
                ui,
                &p,
                "Conta só o programa da janela da frente, com o Deck aberto. Fica só neste PC, por 30 dias; títulos de janelas e sites não são registrados.",
            );
        });
        ui.ctx().request_repaint_after(TICK);
    }

    pub fn home_card(&self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let d = lock(&self.data);
        let (apps, total) = d.top(cx.now.date_naive(), 1);
        theme::titled_card(ui, &p, "Tempo de uso hoje", |ui| {
            ui.label(theme::big(fmt(total), 30.0, p.text));
            for (app, secs) in apps.iter().take(3) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(app).small().color(p.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(fmt(*secs)).small());
                    });
                });
            }
            if d.paused {
                theme::caption(ui, &p, "registro pausado");
            }
        });
    }
}

fn week_chart(ui: &mut Ui, p: &Palette, d: &UsageData, today: NaiveDate) {
    let days: Vec<(NaiveDate, u32)> = (0..7)
        .rev()
        .map(|i| today - Days::new(i))
        .map(|day| (day, d.days.get(&day).map_or(0, |m| m.values().sum())))
        .collect();
    let max = days.iter().map(|x| x.1).max().unwrap_or(0).max(1) as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 130.0), Sense::hover());
    let w = rect.width() / 7.0;
    for (i, (day, secs)) in days.iter().enumerate() {
        let x = rect.left() + w * (i as f32 + 0.5);
        let (top, base) = (rect.top() + 18.0, rect.bottom() - 18.0);
        let y = base - (base - top) * *secs as f32 / max;
        let half = (w * 0.3).min(34.0);
        let bar = egui::Rect::from_min_max(egui::pos2(x - half, y), egui::pos2(x + half, base));
        let is_today = *day == today;
        ui.painter().rect_filled(bar, 3, if is_today { p.accent } else { p.accent.gamma_multiply(0.5) });
        let font = FontId::proportional(11.5);
        if *secs >= 60 {
            let t = format!("{}:{:02}", secs / 3600, secs / 60 % 60);
            ui.painter().text(egui::pos2(x, y - 2.0), Align2::CENTER_BOTTOM, t, font.clone(), p.text);
        }
        let name = crate::agenda::WD_SHORT[day.weekday().num_days_from_monday() as usize];
        let label = if is_today { "hoje" } else { name };
        ui.painter().text(egui::pos2(x, rect.bottom()), Align2::CENTER_BOTTOM, label, font, p.muted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_and_forgets() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).expect("date");
        let mut u = UsageData::default();
        u.add(NaiveDate::from_ymd_opt(2026, 11, 20).expect("date"), "Velho", 100);
        u.add(day(20), "A", 100);
        u.add(day(22), "A", 5);
        u.add(day(22), "B", 7);
        u.add(day(22), "B", 5);
        assert_eq!(u.days.len(), 2); // older than 30 days is gone
        assert_eq!(u.top(day(22), 1), (vec![("B".into(), 12), ("A".into(), 5)], 17));
        assert_eq!(u.top(day(22), 7), (vec![("A".into(), 105), ("B".into(), 12)], 117));
        // survives the trip to the file
        let json = serde_json::to_string(&u).expect("json");
        assert!(json.contains("\"2026-12-22\":{\"A\":5"), "{json}");
        let back: UsageData = serde_json::from_str(&json).expect("back");
        assert_eq!(back.days, u.days);
    }

    #[test]
    fn labels() {
        assert_eq!((fmt(59), fmt(60), fmt(3900)), ("menos de 1 min".into(), "1 min".into(), "1 h 05 min".into()));
        assert_eq!(pretty("chrome"), "Chrome");
        assert_eq!(pretty("fluxo-deck-x86_64-pc-windows-msvc"), "Fluxo Deck");
        assert_eq!(pretty(""), "");
    }

    #[test]
    #[ignore = "reads the real foreground window"]
    fn real_foreground() {
        println!("{:?} -> {:?}", crate::win::foreground(), current());
    }
}
