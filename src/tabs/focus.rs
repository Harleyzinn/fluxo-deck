//! Clock, world clocks, pomodoro, countdown timer and stopwatch.
//! Timers store absolute deadlines (`Instant`), never accumulated deltas.

use super::Cx;
use crate::store::{self, Settings};
use crate::theme::{self, Palette};
use chrono::{Days, NaiveDate, Utc};
use chrono_tz::Tz;
use eframe::egui::{self, RichText, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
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
            Phase::Work => tr!("Foco", "Focus"),
            Phase::Short => tr!("Pausa curta", "Short break"),
            Phase::Long => tr!("Pausa longa", "Long break"),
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

/// Minutes of finished pomodoro work per day.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusStats {
    days: BTreeMap<NaiveDate, u32>,
}

impl FocusStats {
    pub fn minutes(&self, day: NaiveDate) -> u32 {
        self.days.get(&day).copied().unwrap_or(0)
    }

    fn add(&mut self, day: NaiveDate, min: u32) {
        let d = self.days.entry(day).or_default();
        *d = d.saturating_add(min);
    }

    /// Consecutive days with focus. Today only counts once something was done, but does not break it.
    fn streak(&self, today: NaiveDate) -> u32 {
        let mut n = u32::from(self.minutes(today) > 0);
        let mut d = today;
        while let Some(prev) = d.checked_sub_days(Days::new(1)).filter(|p| self.minutes(*p) > 0) {
            n += 1;
            d = prev;
        }
        n
    }
}

pub fn fmt_minutes(m: u32) -> String {
    if m >= 60 { format!("{}h {:02}min", m / 60, m % 60) } else { format!("{m} min") }
}

pub struct FocusState {
    pub stats: FocusStats,
    stats_path: Option<PathBuf>,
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
    /// at the PC without a pause since
    sitting_since: Option<Instant>,
    tz_input: String,
    tz_error: Option<String>,
}

impl Default for FocusState {
    fn default() -> Self {
        Self {
            stats: FocusStats::default(),
            stats_path: None,
            phase: Phase::Work,
            pomo: Clock::Idle,
            done: 0,
            timer: Clock::Idle,
            timer_min: 10,
            timer_sec: 0,
            watch_start: None,
            watch_acc: Duration::ZERO,
            alert: None,
            sitting_since: None,
            tz_input: String::new(),
            tz_error: None,
        }
    }
}

fn mins(m: u32) -> Duration {
    Duration::from_secs(u64::from(m) * 60)
}

impl FocusState {
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let l = store::load_or_default::<FocusStats>(&path);
        (Self { stats: l.value, stats_path: Some(path), ..Self::default() }, l.warning)
    }

    pub fn toggle_pomodoro(&mut self, s: &Settings) {
        self.pomo.toggle(self.phase_len(s), Instant::now());
    }

    /// Replaces any running countdown.
    pub fn start_timer(&mut self, d: Duration) {
        let secs = d.as_secs().min(599 * 60 + 59) as u32;
        (self.timer_min, self.timer_sec) = (secs / 60, secs % 60);
        self.timer = Clock::Running { end: Instant::now() + self.timer_len() };
    }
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
            self.alert = Some(trf!("{} terminou", "{} finished", self.phase.label()));
            if self.phase == Phase::Work {
                self.stats.add(chrono::Local::now().date_naive(), s.pomo_work);
                if let Some(path) = &self.stats_path
                    && let Err(e) = store::save_atomic(path, &self.stats)
                {
                    store::log_line(&format!("focus stats: {e}"));
                }
            }
            self.advance_phase(s);
            fired = true;
        }
        if let Clock::Running { end } = self.timer
            && now >= end
        {
            self.alert = Some(tr!("Timer terminou", "Timer finished").into());
            self.timer = Clock::Idle;
            fired = true;
        }
        fired
    }

    /// Break reminder: true once `every` minutes passed since the last pause. Five idle minutes count as a pause.
    pub fn break_due(&mut self, now: Instant, every: u32, idle: Duration) -> bool {
        if every == 0 {
            self.sitting_since = None;
            return false;
        }
        let since = *self.sitting_since.get_or_insert(now);
        if idle >= mins(5) {
            self.sitting_since = Some(now);
            return false;
        }
        if now.saturating_duration_since(since) < mins(every) {
            return false;
        }
        self.sitting_since = Some(now);
        self.alert = Some(
            tr!(
                "Hora de uma pausa: levante, alongue e beba água",
                "Time for a break: stand up, stretch and drink water"
            )
            .into(),
        );
        true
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
                    ui.label(RichText::new(theme::fmt_date(&cx.now)).color(p.muted));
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
                    theme::caption(ui, &p, trf!("sessões: {}/{}", "sessions: {}/{}", self.done, s.pomo_cycles));
                });
                ui.label(theme::big(theme::fmt_clock(ceil_secs(left)), 56.0, p.text));
                let frac = 1.0 - left.as_secs_f32() / full.as_secs_f32().max(1.0);
                theme::hbar(ui, &p, frac, p.accent, 8.0);
                ui.horizontal(|ui| {
                    let label = if self.pomo.running() { tr!("Pausar", "Pause") } else { tr!("Iniciar", "Start") };
                    if ui.button(label).clicked() {
                        self.pomo.toggle(full, now);
                    }
                    if ui.button(tr!("Pular", "Skip")).clicked() {
                        self.advance_phase(s);
                    }
                    if ui.button(tr!("Reiniciar", "Restart")).clicked() {
                        self.pomo = Clock::Idle;
                    }
                });
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Cronômetro", "Stopwatch"), |ui| {
                let e = self.watch_elapsed(now);
                let cs = e.subsec_millis() / 10;
                ui.label(theme::big(format!("{}.{cs:02}", theme::fmt_clock(e.as_secs())), 48.0, p.text));
                ui.horizontal(|ui| {
                    let running = self.watch_start.is_some();
                    if ui.button(if running { tr!("Parar", "Stop") } else { tr!("Iniciar", "Start") }).clicked() {
                        if let Some(t) = self.watch_start.take() {
                            self.watch_acc += now.saturating_duration_since(t);
                        } else {
                            self.watch_start = Some(now);
                        }
                    }
                    if ui.button(tr!("Zerar", "Reset")).clicked() {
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
                    let label = if self.timer.running() { tr!("Pausar", "Pause") } else { tr!("Iniciar", "Start") };
                    if ui.add_enabled(full > Duration::ZERO, egui::Button::new(label)).clicked() {
                        self.timer.toggle(full, now);
                    }
                    if ui.button(tr!("Zerar", "Reset")).clicked() {
                        self.timer = Clock::Idle;
                    }
                });
            });
            ui.add_space(4.0);
            self.stats_card(ui, &p, cx.now.date_naive());
        });
    }

    /// Bars for the last 14 days.
    fn stats_card(&self, ui: &mut Ui, p: &Palette, today: NaiveDate) {
        theme::titled_card(ui, p, tr!("Foco nos últimos 14 dias", "Focus in the last 14 days"), |ui| {
            let days: Vec<(NaiveDate, u32)> = (0..14u64)
                .rev()
                .filter_map(|i| today.checked_sub_days(Days::new(i)))
                .map(|d| (d, self.stats.minutes(d)))
                .collect();
            let total: u32 = days.iter().map(|d| d.1).sum();
            ui.horizontal(|ui| {
                ui.label(RichText::new(trf!("hoje {}", "today {}", fmt_minutes(self.stats.minutes(today)))).strong());
                theme::caption(
                    ui,
                    p,
                    trf!(
                        "14 dias: {} · sequência: {} dia(s)",
                        "14 days: {} · streak: {} day(s)",
                        fmt_minutes(total),
                        self.stats.streak(today)
                    ),
                );
            });
            let top = days.iter().map(|d| d.1).max().unwrap_or(0).max(1) as f32;
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 70.0), egui::Sense::hover());
            let w = rect.width() / days.len().max(1) as f32;
            for (i, (day, min)) in days.iter().enumerate() {
                let slot = egui::Rect::from_min_size(rect.min + vec2(i as f32 * w, 0.0), vec2(w, rect.height()));
                // empty days keep a 2 px stub so the row still reads as 14 days
                let h = (rect.height() * *min as f32 / top).max(2.0);
                let bar = egui::Rect::from_min_max(
                    egui::pos2(slot.left() + 2.0, slot.bottom() - h),
                    slot.max - vec2(2.0, 0.0),
                );
                let col = if *day == today { p.accent } else { p.muted };
                ui.painter().rect_filled(bar, 2, if *min == 0 { p.border } else { col });
                ui.interact(slot, ui.scope_id().with(("focus_day", i)), egui::Sense::hover()).on_hover_text(format!(
                    "{}: {}",
                    day.format(tr!("%d/%m", "%b %-d")),
                    fmt_minutes(*min)
                ));
            }
            if total == 0 {
                theme::caption(
                    ui,
                    p,
                    tr!("Termine um pomodoro para começar o histórico.", "Finish a pomodoro to start the history."),
                );
            }
        });
    }

    fn world_clocks(&mut self, ui: &mut Ui, p: &Palette, s: &mut Settings, dirty: &mut bool) {
        theme::caption(ui, p, tr!("FUSOS HORÁRIOS", "TIME ZONES"));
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
                        ui.label(RichText::new(trf!("{name} (inválido)", "{name} (invalid)")).color(p.danger));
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
                egui::TextEdit::singleline(&mut self.tz_input)
                    .hint_text(tr!("Ex.: Europe/Paris", "E.g. Europe/Paris"))
                    .desired_width(150.0),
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
                    self.tz_error = Some(
                        tr!(
                            "Fuso inválido (use Região/Cidade) ou limite de 8",
                            "Invalid time zone (use Region/City) or limit of 8"
                        )
                        .into(),
                    );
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

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).expect("date")
    }

    #[test]
    fn streak_survives_an_empty_today_but_not_a_gap() {
        let mut s = FocusStats::default();
        assert_eq!(s.streak(day(22)), 0);
        for d in [18, 20, 21] {
            s.add(day(d), 25);
        }
        assert_eq!(s.streak(day(22)), 2);
        s.add(day(22), 25);
        s.add(day(22), 25);
        assert_eq!(s.streak(day(22)), 3);
        assert_eq!(s.minutes(day(22)), 50);
        let back: FocusStats = serde_json::from_str(&serde_json::to_string(&s).expect("json")).expect("parse");
        assert_eq!(back.streak(day(22)), 3);
    }

    #[test]
    fn finished_work_is_recorded_and_skipped_work_is_not() {
        let set = Settings::default();
        let mut f = FocusState::default();
        let now = Instant::now();
        f.toggle_pomodoro(&set);
        assert!(f.tick(now + mins(set.pomo_work) + Duration::from_secs(1), &set));
        assert_eq!(f.stats.days.values().sum::<u32>(), set.pomo_work);
        f.advance_phase(&set); // skip the break
        f.advance_phase(&set); // skip the work session
        assert_eq!(f.stats.days.values().sum::<u32>(), set.pomo_work);
    }

    #[test]
    fn command_timer_runs_for_the_requested_time() {
        let mut f = FocusState::default();
        f.start_timer(Duration::from_secs(90));
        assert_eq!((f.timer_min, f.timer_sec), (1, 30));
        assert!(f.next_deadline(Instant::now()).is_some_and(|d| d.as_secs() >= 88));
    }

    #[test]
    fn break_reminder() {
        let mut f = FocusState::default();
        let t0 = Instant::now();
        let at = |m| t0 + mins(m);
        let busy = Duration::ZERO;
        assert!(!f.break_due(t0, 0, busy)); // off
        assert!(!f.break_due(t0, 50, busy));
        assert!(!f.break_due(at(49), 50, busy));
        assert!(f.break_due(at(50), 50, busy) && f.alert.is_some());
        assert!(!f.break_due(at(51), 50, busy)); // once per period
        assert!(!f.break_due(at(90), 50, mins(6))); // away from the PC: starts over
        assert!(!f.break_due(at(130), 50, busy));
        assert!(f.break_due(at(140), 50, busy));
    }
}
