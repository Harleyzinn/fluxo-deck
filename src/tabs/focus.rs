//! Clock, world clocks, pomodoro, countdown timer and stopwatch.
//! Timers store absolute deadlines (`Instant`), never accumulated deltas.

use super::Cx;
use crate::store::Settings;
use crate::theme::{self, Palette};
use chrono::Utc;
use chrono_tz::Tz;
use eframe::egui::{self, RichText, Ui};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Work,
    Short,
    Long,
}

impl Phase {
    fn label(self) -> &'static str {
        match self {
            Phase::Work => "Foco",
            Phase::Short => "Pausa curta",
            Phase::Long => "Pausa longa",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Clock {
    Idle,
    Running { end: Instant },
    Paused { left: Duration },
}

impl Clock {
    fn left(self, full: Duration, now: Instant) -> Duration {
        match self {
            Clock::Idle => full,
            Clock::Running { end } => end.saturating_duration_since(now),
            Clock::Paused { left } => left,
        }
    }
    fn running(self) -> bool {
        matches!(self, Clock::Running { .. })
    }
    fn toggle(&mut self, full: Duration, now: Instant) {
        *self = match *self {
            Clock::Idle => Clock::Running { end: now + full },
            Clock::Running { end } => Clock::Paused { left: end.saturating_duration_since(now) },
            Clock::Paused { left } => Clock::Running { end: now + left },
        };
    }
}

pub struct FocusState {
    pub phase: Phase,
    pub pomo: Clock,
    /// completed work sessions in the current cycle
    pub done: u32,
    pub timer: Clock,
    pub timer_min: u32,
    pub timer_sec: u32,
    watch_start: Option<Instant>,
    watch_acc: Duration,
    pub alert: Option<String>,
    tz_input: String,
    tz_error: Option<String>,
}

impl Default for FocusState {
    fn default() -> Self {
        Self {
            phase: Phase::Work,
            pomo: Clock::Idle,
            done: 0,
            timer: Clock::Idle,
            timer_min: 10,
            timer_sec: 0,
            watch_start: None,
            watch_acc: Duration::ZERO,
            alert: None,
            tz_input: String::new(),
            tz_error: None,
        }
    }
}

fn mins(m: u32) -> Duration {
    Duration::from_secs(u64::from(m) * 60)
}

impl FocusState {
    fn phase_len(&self, s: &Settings) -> Duration {
        mins(match self.phase {
            Phase::Work => s.pomo_work,
            Phase::Short => s.pomo_short,
            Phase::Long => s.pomo_long,
        })
    }

    fn timer_len(&self) -> Duration {
        Duration::from_secs(u64::from(self.timer_min) * 60 + u64::from(self.timer_sec))
    }

    fn watch_elapsed(&self, now: Instant) -> Duration {
        self.watch_acc + self.watch_start.map_or(Duration::ZERO, |t| now.saturating_duration_since(t))
    }

    fn advance_phase(&mut self, s: &Settings) {
        self.phase = match self.phase {
            Phase::Work => {
                self.done += 1;
                if self.done >= s.pomo_cycles {
                    self.done = 0;
                    Phase::Long
                } else {
                    Phase::Short
                }
            }
            _ => Phase::Work,
        };
        self.pomo = Clock::Idle;
    }

    /// Called every frame. Returns true when something finished (so the app can request attention).
    pub fn tick(&mut self, now: Instant, s: &Settings) -> bool {
        let mut fired = false;
        if let Clock::Running { end } = self.pomo
            && now >= end
        {
            self.alert = Some(format!("{} terminou", self.phase.label()));
            self.advance_phase(s);
            fired = true;
        }
        if let Clock::Running { end } = self.timer
            && now >= end
        {
            self.alert = Some("Timer terminou".into());
            self.timer = Clock::Idle;
            fired = true;
        }
        fired
    }

    /// Time until the earliest running countdown ends.
    pub fn next_deadline(&self, now: Instant) -> Option<Duration> {
        [self.pomo, self.timer]
            .into_iter()
            .filter_map(|c| match c {
                Clock::Running { end } => Some(end.saturating_duration_since(now)),
                _ => None,
            })
            .min()
    }

    pub fn stopwatch_running(&self) -> bool {
        self.watch_start.is_some()
    }

    /// Soonest running countdown as (label, remaining) for the Home card.
    pub fn next_timer(&self, now: Instant, s: &Settings) -> Option<(String, Duration)> {
        let p = self.pomo.running().then(|| (self.phase.label().to_string(), self.pomo.left(self.phase_len(s), now)));
        let t = self.timer.running().then(|| ("Timer".to_string(), self.timer.left(self.timer_len(), now)));
        match (p, t) {
            (Some(a), Some(b)) => Some(if a.1 <= b.1 { a } else { b }),
            (a, b) => a.or(b),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx, s: &mut Settings, settings_dirty: &mut bool) {
        let p = cx.pal;
        let now = Instant::now();

        theme::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(theme::big(cx.now.format("%H:%M:%S").to_string(), 84.0, p.text));
                    ui.label(RichText::new(cx.now.format("%A, %d/%m/%Y").to_string()).color(p.muted));
                });
                ui.add_space(24.0);
                ui.vertical(|ui| self.world_clocks(ui, &p, s, settings_dirty));
            });
        });
        ui.add_space(4.0);

        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            theme::titled_card(ui, &p, "Pomodoro", |ui| {
                let full = self.phase_len(s);
                let left = self.pomo.left(full, now);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.phase.label()).strong().color(p.accent));
                    theme::caption(ui, &p, format!("sessões: {}/{}", self.done, s.pomo_cycles));
                });
                ui.label(theme::big(theme::fmt_clock(ceil_secs(left)), 56.0, p.text));
                let frac = 1.0 - left.as_secs_f32() / full.as_secs_f32().max(1.0);
                theme::hbar(ui, &p, frac, p.accent, 8.0);
                ui.horizontal(|ui| {
                    let label = if self.pomo.running() { "Pausar" } else { "Iniciar" };
                    if ui.button(label).clicked() {
                        self.pomo.toggle(full, now);
                    }
                    if ui.button("Pular").clicked() {
                        self.advance_phase(s);
                    }
                    if ui.button("Reiniciar").clicked() {
                        self.pomo = Clock::Idle;
                    }
                });
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, "Cronômetro", |ui| {
                let e = self.watch_elapsed(now);
                let cs = e.subsec_millis() / 10;
                ui.label(theme::big(format!("{}.{cs:02}", theme::fmt_clock(e.as_secs())), 48.0, p.text));
                ui.horizontal(|ui| {
                    let running = self.watch_start.is_some();
                    if ui.button(if running { "Parar" } else { "Iniciar" }).clicked() {
                        if let Some(t) = self.watch_start.take() {
                            self.watch_acc += now.saturating_duration_since(t);
                        } else {
                            self.watch_start = Some(now);
                        }
                    }
                    if ui.button("Zerar").clicked() {
                        self.watch_start = None;
                        self.watch_acc = Duration::ZERO;
                    }
                });
            });

            let ui = &mut cols[1];
            theme::titled_card(ui, &p, "Timer", |ui| {
                let full = self.timer_len();
                let left = self.timer.left(full, now);
                ui.label(theme::big(theme::fmt_clock(ceil_secs(left)), 56.0, p.text));
                let frac = 1.0 - left.as_secs_f32() / full.as_secs_f32().max(1.0);
                theme::hbar(ui, &p, frac, p.ok, 8.0);
                let idle = matches!(self.timer, Clock::Idle);
                ui.add_enabled_ui(idle, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut self.timer_min).range(0..=599).suffix(" min"));
                        ui.add(egui::DragValue::new(&mut self.timer_sec).range(0..=59).suffix(" s"));
                        for m in [1, 5, 10, 25] {
                            if ui.small_button(format!("{m}m")).clicked() {
                                self.timer_min = m;
                                self.timer_sec = 0;
                            }
                        }
                    });
                });
                ui.horizontal(|ui| {
                    let label = if self.timer.running() { "Pausar" } else { "Iniciar" };
                    if ui.add_enabled(full > Duration::ZERO, egui::Button::new(label)).clicked() {
                        self.timer.toggle(full, now);
                    }
                    if ui.button("Zerar").clicked() {
                        self.timer = Clock::Idle;
                    }
                });
            });
        });
    }

    fn world_clocks(&mut self, ui: &mut Ui, p: &Palette, s: &mut Settings, dirty: &mut bool) {
        theme::caption(ui, p, "FUSOS HORÁRIOS");
        let utc = Utc::now();
        let mut remove = None;
        for (i, name) in s.world_clocks.iter().enumerate() {
            ui.horizontal(|ui| {
                match name.parse::<Tz>() {
                    Ok(tz) => {
                        let t = utc.with_timezone(&tz);
                        ui.label(theme::big(t.format("%H:%M").to_string(), 20.0, p.text));
                        ui.label(
                            RichText::new(name.rsplit('/').next().unwrap_or(name).replace('_', " ")).color(p.muted),
                        );
                    }
                    Err(_) => {
                        ui.label(RichText::new(format!("{name} (inválido)")).color(p.danger));
                    }
                }
                if ui.small_button("x").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            s.world_clocks.remove(i);
            *dirty = true;
        }
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.tz_input).hint_text("Ex.: Europe/Paris").desired_width(150.0),
            );
            let go = ui.button("+").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if go && !self.tz_input.trim().is_empty() {
                let name = self.tz_input.trim().to_string();
                if name.parse::<Tz>().is_ok() && s.world_clocks.len() < 8 {
                    s.world_clocks.push(name);
                    self.tz_input.clear();
                    self.tz_error = None;
                    *dirty = true;
                } else {
                    self.tz_error = Some("Fuso inválido (use Região/Cidade) ou limite de 8".into());
                }
            }
        });
        if let Some(e) = &self.tz_error {
            ui.label(RichText::new(e).small().color(p.danger));
        }
    }
}

fn ceil_secs(d: Duration) -> u64 {
    d.as_secs() + u64::from(d.subsec_nanos() > 0)
}
