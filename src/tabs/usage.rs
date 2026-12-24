//! Tempo de uso: seconds each program spent in front, per day. Kept only in a local file.

use super::Cx;
use crate::store;
use crate::theme::{self, Palette};
use chrono::{Datelike, Days, NaiveDate};
use eframe::egui::{self, RichText, Ui};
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
    /// what to call each program on screen
    names: BTreeMap<String, String>,
    /// minutes per day; the user is warned once when a program passes it
    limits: BTreeMap<String, u32>,
    #[serde(skip)]
    alert: Option<String>,
    /// program filling a whole monitor right now
    #[serde(skip)]
    game: Option<String>,
}

impl UsageData {
    /// Returns true when this passed the program's daily limit.
    fn add(&mut self, today: NaiveDate, app: &str, secs: u32) -> bool {
        let t = self.days.entry(today).or_default().entry(app.to_string()).or_default();
        let before = *t;
        *t = t.saturating_add(secs);
        let passed = self.limits.get(app).is_some_and(|m| *m > 0 && before / 60 < *m && *t / 60 >= *m);
        let oldest = today - Days::new(KEEP_DAYS - 1);
        self.days.retain(|d, _| *d >= oldest);
        passed
    }

    fn label<'a>(&'a self, app: &'a str) -> &'a str {
        self.names.get(app).map_or(app, |s| s)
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

struct Front {
    name: String,
    label: String,
    /// fills a whole monitor, and is neither the desktop nor this app
    full: bool,
}

/// Program in front right now, or None on the lock screen.
fn front() -> Option<Front> {
    let (pid, fullscreen) = crate::win::foreground()?;
    let crate::media::Program { name, label } = crate::media::program(pid)?;
    let full = fullscreen && pid != std::process::id() && !name.eq_ignore_ascii_case("explorer");
    (!name.eq_ignore_ascii_case("LockApp")).then_some(Front { name, label, full })
}

impl Front {
    /// Watching a video in full screen is not playing.
    fn is_game(&self) -> bool {
        const VIDEO: [&str; 16] = [
            "chrome",
            "msedge",
            "firefox",
            "opera",
            "brave",
            "vivaldi",
            "vlc",
            "mpc-hc",
            "mpc-be",
            "mpv",
            "potplayer",
            "wmplayer",
            "video.ui",
            "microsoft.media.player",
            "netflix",
            "powerpnt",
        ];
        let name = self.name.to_lowercase();
        self.full && !VIDEO.iter().any(|v| name.starts_with(v)) && name != "applicationframehost"
    }
}

fn pretty(name: &str) -> String {
    if name.to_lowercase().starts_with("fluxo-deck") {
        return "Fluxo Deck".into();
    }
    if name.eq_ignore_ascii_case("explorer") {
        return tr!("Explorador de Arquivos", "File Explorer").into();
    }
    let mut c = name.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn fmt(secs: u32) -> String {
    let m = secs / 60;
    match m {
        0 => tr!("menos de 1 min", "less than 1 min").into(),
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
    pub fn load(path: PathBuf, ctx: egui::Context) -> (Self, Option<String>) {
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
                let front = front();
                let game = front.as_ref().filter(|f| f.is_game()).map(|f| f.label.clone());
                let paused = {
                    let mut d = lock(&d);
                    if d.game != game {
                        d.game = game;
                        ctx.request_repaint();
                    }
                    d.paused
                };
                if secs <= 3 * TICK.as_secs()
                    && !paused
                    && let Some(Front { name, label, .. }) = front.filter(|f| f.full || crate::win::idle() < AWAY)
                {
                    let app = pretty(&name);
                    let mut d = lock(&d);
                    if d.add(chrono::Local::now().date_naive(), &app, secs as u32) {
                        let limit = fmt(d.limits[&app] * 60);
                        d.alert = Some(trf!(
                            "Você passou do limite de {limit} de {label} hoje",
                            "You went over the {limit} limit for {label} today"
                        ));
                        ctx.request_repaint();
                    }
                    if d.names.get(&app) != Some(&label) {
                        d.names.insert(app, label);
                    }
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
        store::save_atomic(&self.path, &*lock(&self.data))
            .err()
            .map(|e| trf!("Falha ao salvar: {e}", "Could not save: {e}"))
    }

    /// Game (or any program that is not a video) filling a monitor right now.
    pub fn game(&self) -> Option<String> {
        lock(&self.data).game.clone()
    }

    /// Warning of a limit just passed, once.
    pub fn take_alert(&self) -> Option<String> {
        lock(&self.data).alert.take()
    }

    /// "3 h 20 min" used today, None when nothing was counted.
    pub fn today(&self, today: NaiveDate) -> Option<String> {
        let total: u32 = lock(&self.data).days.get(&today)?.values().sum();
        (total >= 60).then(|| fmt(total))
    }

    pub fn flush(&self) {
        if let Some(e) = self.save() {
            store::log_line(&e);
        }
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
            for (n, label) in [(1, tr!("Hoje", "Today")), (7, tr!("7 dias", "7 days")), (30, tr!("30 dias", "30 days"))]
            {
                ui.selectable_value(&mut self.period, n, label);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.confirm_clear {
                    if ui.button(tr!("Cancelar", "Cancel")).clicked() {
                        self.confirm_clear = false;
                    }
                    if ui
                        .button(RichText::new(tr!("Apagar tudo mesmo", "Really delete everything")).color(p.danger))
                        .clicked()
                    {
                        lock(&self.data).days.clear();
                        self.confirm_clear = false;
                        changed = true;
                    }
                } else if ui.button(tr!("Apagar registro", "Delete the record")).clicked() {
                    self.confirm_clear = true;
                }
                let mut on = !lock(&self.data).paused;
                if ui.checkbox(&mut on, tr!("Registrar", "Record")).changed() {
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
        let mut new_limit = None;
        let d = lock(&self.data);
        let (apps, total) = d.top(today, self.period);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            theme::titled_card(ui, &p, tr!("Últimos 7 dias", "Last 7 days"), |ui| {
                week_chart(ui, &p, &d, today);
            });
            ui.add_space(6.0);
            theme::titled_card(ui, &p, tr!("Por programa", "By program"), |ui| {
                ui.label(theme::big(fmt(total), 34.0, p.text));
                ui.add_space(4.0);
                for (app, secs) in apps.iter().take(20) {
                    ui.horizontal(|ui| {
                        ui.label(d.label(app)).on_hover_text(app);
                        let old = d.limits.get(app).copied().unwrap_or(0);
                        let mut m = old;
                        let drag = egui::DragValue::new(&mut m)
                            .range(0..=960)
                            .speed(1.0)
                            .custom_formatter(|v, _| if v < 1.0 { tr!("sem limite", "no limit").into() } else { trf!("limite {}", "limit {}", fmt(v as u32 * 60)) });
                        ui.scope(|ui| {
                            ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
                            ui.add(drag).on_hover_text(tr!("Limite por dia: arraste, ou clique e digite os minutos", "Daily limit: drag, or click and type the minutes"));
                        });
                        if m != old {
                            new_limit = Some((app.clone(), m));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            theme::caption(ui, &p, format!("{:.0}%", 100.0 * *secs as f32 / total.max(1) as f32));
                            ui.label(RichText::new(fmt(*secs)).strong());
                        });
                    });
                    let used = d.days.get(&today).and_then(|day| day.get(app)).copied().unwrap_or(0);
                    let over = d.limits.get(app).is_some_and(|m| *m > 0 && used / 60 >= *m);
                    let col = if over { p.danger } else { p.accent };
                    theme::hbar(ui, &p, *secs as f32 / apps[0].1.max(1) as f32, col, 6.0);
                    if over {
                        ui.label(RichText::new(tr!("passou do limite de hoje", "over today's limit")).small().color(p.danger));
                    }
                    ui.add_space(4.0);
                }
                if apps.is_empty() {
                    theme::caption(ui, &p, if d.paused { tr!("registro pausado", "recording paused") } else { tr!("contando a partir de agora…", "counting from now on…") });
                }
            });
            theme::caption(
                ui,
                &p,
                tr!("Conta só o programa da janela da frente, com o Deck aberto. Fica só neste PC, por 30 dias; títulos de janelas e sites não são registrados.", "Counts only the program in the front window, while the Deck is open. Stays on this PC, for 30 days; window titles and sites are not recorded."),
            );
        });
        drop(d);
        if let Some((app, m)) = new_limit {
            let mut d = lock(&self.data);
            if m == 0 {
                d.limits.remove(&app);
            } else {
                d.limits.insert(app, m);
            }
            // written by the tracker within a minute, and on exit
        }
        ui.ctx().request_repaint_after(TICK);
    }

    pub fn home_card(&self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let d = lock(&self.data);
        let (apps, total) = d.top(cx.now.date_naive(), 1);
        theme::titled_card(ui, &p, tr!("Tempo de uso hoje", "Screen time today"), |ui| {
            ui.label(theme::big(fmt(total), 30.0, p.text));
            for (app, secs) in apps.iter().take(3) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(d.label(app)).small().color(p.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(fmt(*secs)).small());
                    });
                });
            }
            if d.paused {
                theme::caption(ui, &p, tr!("registro pausado", "recording paused"));
            }
        });
    }
}

fn week_chart(ui: &mut Ui, p: &Palette, d: &UsageData, today: NaiveDate) {
    let days: Vec<_> = (0..7)
        .rev()
        .map(|i| {
            let day = today - Days::new(i);
            let secs: u32 = d.days.get(&day).map_or(0, |m| m.values().sum());
            let name = crate::lang::named(crate::agenda::WD_SHORT[day.weekday().num_days_from_monday() as usize]);
            let text = if secs >= 60 { format!("{}:{:02}", secs / 3600, secs / 60 % 60) } else { String::new() };
            (if i == 0 { tr!("hoje", "today") } else { name }.to_string(), secs as f32, text)
        })
        .collect();
    theme::bars(ui, p, &days);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_fill_the_screen_and_are_not_videos() {
        let is = |name: &str, full| Front { name: name.into(), label: String::new(), full }.is_game();
        assert!(is("RobloxPlayerBeta", true) && !is("RobloxPlayerBeta", false));
        assert!(!is("chrome", true) && !is("msedge", true) && !is("PotPlayerMini64", true));
    }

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
    fn limit_warns_once() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 22).expect("date");
        let mut u = UsageData::default();
        u.limits.insert("A".into(), 1);
        let hits: Vec<bool> = (0..14).map(|_| u.add(day, "A", 5)).collect();
        assert_eq!(hits.iter().filter(|h| **h).count(), 1);
        assert!(hits[11]); // the 12th step completes the minute
        assert!(!u.add(day, "B", 500));
        u.limits.insert("B".into(), 0); // edited by hand
        assert!(!u.add(day, "B", 500));
        assert!(!u.add(day.succ_opt().expect("next"), "A", 5)); // a new day starts from zero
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
        println!("{:?} -> {:?}", crate::win::foreground(), front().map(|f| (f.is_game(), f.label)));
    }
}
