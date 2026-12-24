//! Application shell: sidebar, tab routing, repaint scheduling, persistence, window control.

use crate::hw::HwSampler;
use crate::store::{self, Settings};
use crate::sysmon::{Sampler, SysSnapshot};
use crate::tabs::media::MediaState;
use crate::tabs::{
    self, Cx, Tab, agenda::AgendaState, focus::FocusState, market::MarketState, money::MoneyState, neural::NeuralState,
    news::NewsState, notes::NotesState, roblox::RobloxState, usage::UsageState, weather::WeatherState,
};
use crate::theme::{self, Palette};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke, ViewportCommand, vec2,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SETTINGS_DEBOUNCE: Duration = Duration::from_millis(600);
/// Passed to the new copy so it waits for this one to close.
pub const RESTART_ARG: &str = "--restart";
const STATUS_TTL: Duration = Duration::from_secs(8);

pub struct DeckApp {
    settings: Settings,
    pal: Palette,
    tab: Tab,
    sampler: Sampler,
    snap: Arc<SysSnapshot>,
    focus: FocusState,
    notes: NotesState,
    neural: NeuralState,
    media: MediaState,
    hw: HwSampler,
    periph: crate::periph::PeriphSampler,
    weather: WeatherState,
    market: MarketState,
    news: NewsState,
    usage: UsageState,
    roblox: RobloxState,
    money: MoneyState,
    low: crate::sysmon::LowWatch,
    system: tabs::system::SystemState,
    /// a Roblox goal waiting for the banner to be free
    goal: Option<String>,
    /// when to turn the PC off, and whether the last-minute warning was given
    shutdown: Option<(Instant, bool)>,
    command: crate::command::CommandBox,
    /// full-window clock; Some(true) = opened by idleness, so any input closes it
    clock: Option<bool>,
    autostart: bool,
    agenda: AgendaState,
    disk: tabs::disk::DiskState,
    tools: tabs::tools::ToolsState,
    settings_path: PathBuf,
    settings_dirty_at: Option<Instant>,
    status: Option<(String, Instant, bool)>,
    scale_draft: f32,
    fullscreen: bool,
    backup: tabs::settings::BackupUi,
    updater: crate::update::Updater,
}

#[derive(Debug, PartialEq)]
enum Step {
    Wait,
    Warn,
    Go,
    /// the PC slept through the moment: turning off right after waking up would be a nasty surprise
    Missed,
}

fn shutdown_step(at: Instant, warned: bool, now: Instant) -> Step {
    let minute = Duration::from_secs(60);
    if now.saturating_duration_since(at) > minute {
        Step::Missed
    } else if !warned && at.saturating_duration_since(now) <= minute {
        Step::Warn // also when late, so there is always a warning before turning off
    } else if now >= at {
        Step::Go
    } else {
        Step::Wait
    }
}

/// Own thread: the toast call can block; failure only goes to crash.log.
fn toast(msg: String) {
    std::thread::spawn(move || {
        if let Err(e) = notify_rust::Notification::new().summary("Fluxo Deck").body(&msg).show() {
            store::log_line(&format!("toast failed: {e}"));
        }
    });
}

impl DeckApp {
    pub fn new(cc: &eframe::CreationContext<'_>, mut settings: Settings, mut warnings: Vec<String>) -> Self {
        let dir = store::data_dir();
        let (notes, w) = NotesState::load(dir.join("notes.json"));
        warnings.extend(w);
        let (weather, w) = WeatherState::load(dir.join("weather.json"), cc.egui_ctx.clone());
        warnings.extend(w);
        let (agenda, w) =
            AgendaState::load(dir.join("agenda.json"), cc.egui_ctx.clone(), chrono::Local::now().date_naive());
        warnings.extend(w);
        let (market, w) = MarketState::load(dir.join("quotes.json"), cc.egui_ctx.clone());
        warnings.extend(w);
        let (news, w) = NewsState::load(dir.join("news.json"));
        warnings.extend(w);
        let (usage, w) = UsageState::load(dir.join("usage.json"), cc.egui_ctx.clone());
        warnings.extend(w);
        let (roblox, w) = RobloxState::load(dir.join("roblox.json"));
        warnings.extend(w);
        let (money, w) = MoneyState::load(dir.join("money.json"));
        warnings.extend(w);
        let (focus, w) = FocusState::load(dir.join("focus.json"));
        warnings.extend(w);
        settings.sanitize();
        let (disk, w) = tabs::disk::DiskState::new();
        warnings.extend(w);
        let (tools, w) = tabs::tools::ToolsState::new(&cc.egui_ctx);
        warnings.extend(w);
        theme::install_fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx, &settings);
        cc.egui_ctx.set_zoom_factor(settings.ui_scale);
        let sampler = Sampler::start(cc.egui_ctx.clone(), settings.refresh_ms);
        let status = warnings.into_iter().next().map(|w| {
            let bad = w != crate::backup::RESTORED;
            (w, Instant::now() + Duration::from_secs(20), bad)
        });
        let status = if crate::update::post_update_flag() {
            Some((format!("Atualizado para v{}", crate::update::VERSION), Instant::now() + STATUS_TTL, false))
        } else {
            status
        };
        Self {
            pal: Palette::new(&settings),
            tab: Tab::from_index(settings.last_tab),
            snap: sampler.latest(),
            sampler,
            focus,
            notes,
            weather,
            market,
            news,
            usage,
            roblox,
            money,
            low: Default::default(),
            system: Default::default(),
            goal: None,
            shutdown: None,
            command: Default::default(),
            clock: None,
            autostart: crate::win::autostart(),
            agenda,
            neural: NeuralState::new(&cc.egui_ctx, settings.nn.clone()),
            media: MediaState::new(&cc.egui_ctx),
            hw: HwSampler::start(cc.egui_ctx.clone()),
            periph: crate::periph::PeriphSampler::start(cc.egui_ctx.clone()),
            disk,
            tools,
            settings_path: dir.join("settings.json"),
            settings_dirty_at: None,
            status,
            scale_draft: settings.ui_scale,
            fullscreen: settings.monitor.is_some(),
            backup: tabs::settings::BackupUi { data_dir: dir.display().to_string(), ..Default::default() },
            updater: crate::update::Updater::new(cc.egui_ctx.clone()),
            settings,
        }
    }

    fn say(&mut self, msg: impl Into<String>, error: bool) {
        self.status = Some((msg.into(), Instant::now() + STATUS_TTL, error));
    }

    fn mark_settings(&mut self) {
        self.settings_dirty_at.get_or_insert_with(Instant::now);
    }

    fn save_settings(&mut self) {
        match store::save_atomic(&self.settings_path, &self.settings) {
            Ok(()) => self.settings_dirty_at = None,
            Err(e) => {
                self.settings_dirty_at = Some(Instant::now());
                self.say(format!("Falha ao salvar configurações: {e}"), true);
            }
        }
    }

    /// Everything still in memory goes to disk, so the backup is current.
    fn save_all(&mut self) {
        self.save_settings();
        self.usage.flush();
        for e in [self.notes.flush(true), self.agenda.flush(true), self.weather.flush()].into_iter().flatten() {
            self.say(e, true);
        }
    }

    /// Leave the backup ready and start a new copy, which swaps the files once this one has closed.
    fn restore(&self, file: &std::path::Path) -> Result<(), String> {
        let dir = store::data_dir();
        crate::backup::stage(file, &dir)?;
        std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).arg(RESTART_ARG).spawn())
            .map(drop)
            .map_err(|e| {
                crate::backup::unstage(&dir);
                format!("Não consegui reiniciar o Deck: {e}")
            })
    }

    fn apply_window(&self, ctx: &egui::Context) {
        let s = &self.settings;
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if s.always_on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        }));
        match s.monitor {
            Some(m) => {
                ctx.send_viewport_cmd(ViewportCommand::SetMonitor(m));
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
            }
            None => ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false)),
        }
    }

    /// Remember window geometry (normal state only) so it reopens where it was.
    fn track_window(&mut self, ctx: &egui::Context) {
        let (outer, inner, fs, max, min) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect, v.fullscreen, v.maximized, v.minimized)
        });
        self.fullscreen = fs.unwrap_or(false);
        if self.fullscreen || max.unwrap_or(false) || min.unwrap_or(false) {
            return;
        }
        if let (Some(o), Some(i)) = (outer, inner) {
            let (pos, size) = ([o.min.x, o.min.y], [i.width(), i.height()]);
            let sane = pos.iter().all(|v| v.is_finite() && v.abs() < 20000.0)
                && size.iter().all(|v| v.is_finite() && *v >= 300.0 && *v < 10000.0);
            if sane && (self.settings.window_pos != Some(pos) || self.settings.window_size != Some(size)) {
                self.settings.window_pos = Some(pos);
                self.settings.window_size = Some(size);
                self.mark_settings();
            }
        }
    }

    /// Custom title bar, 1px outline and edge resizing (the window has no native decorations).
    fn window_chrome(&self, ctx: &egui::Context, ui: &mut egui::Ui) {
        use theme::Icon;
        let pal = self.pal;
        let maximized = ctx.input(|i| i.viewport().maximized).unwrap_or(false);
        let frame_rect = ctx.content_rect();

        if !self.fullscreen {
            egui::Panel::top("titlebar")
                .exact_size(30.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new().fill(pal.panel))
                .show(ui, |ui| {
                    let rect = ui.max_rect();
                    let drag = ui.interact(rect, ui.scope_id().with("tb_drag"), Sense::click_and_drag());
                    if drag.drag_started_by(egui::PointerButton::Primary) {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                    if drag.double_clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                    }
                    ui.painter().text(
                        rect.left_center() + vec2(14.0, 0.0),
                        Align2::LEFT_CENTER,
                        "FLUXO DECK",
                        egui::FontId::new(13.0, theme::semibold()),
                        pal.text,
                    );
                    let buttons = [
                        (Icon::Close, ViewportCommand::Close),
                        (if maximized { Icon::Restore } else { Icon::Max }, ViewportCommand::Maximized(!maximized)),
                        (Icon::Min, ViewportCommand::Minimized(true)),
                    ];
                    for (i, (icon, cmd)) in buttons.into_iter().enumerate() {
                        let b = egui::Rect::from_min_size(
                            egui::pos2(rect.right() - 46.0 * (i + 1) as f32, rect.top()),
                            vec2(46.0, rect.height()),
                        );
                        let r = ui.interact(b, ui.scope_id().with(("tb_btn", i)), Sense::click());
                        let close_hot = icon == Icon::Close && r.hovered();
                        if close_hot {
                            ui.painter().rect_filled(b, 0, pal.text);
                        } else if r.hovered() {
                            ui.painter().rect_filled(b, 0, pal.card);
                        }
                        let col = if close_hot { pal.bg } else { pal.text };
                        theme::draw_icon(ui.painter(), b.center(), 5.0, icon, col);
                        if r.clicked() {
                            ctx.send_viewport_cmd(cmd);
                        }
                    }
                });
        }

        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("deck_outline"))).rect_stroke(
            frame_rect,
            0,
            Stroke::new(1.0, pal.border),
            egui::StrokeKind::Inside,
        );

        if self.fullscreen || maximized {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        use egui::{CursorIcon as C, ResizeDirection as D};
        const M: f32 = 5.0;
        let (l, r) = (pos.x - frame_rect.left() < M, frame_rect.right() - pos.x < M);
        let (t, b) = (pos.y - frame_rect.top() < M, frame_rect.bottom() - pos.y < M);
        let hit = match (l, r, t, b) {
            (true, _, true, _) => Some((D::NorthWest, C::ResizeNwSe)),
            (_, true, true, _) => Some((D::NorthEast, C::ResizeNeSw)),
            (true, _, _, true) => Some((D::SouthWest, C::ResizeNeSw)),
            (_, true, _, true) => Some((D::SouthEast, C::ResizeNwSe)),
            (true, ..) => Some((D::West, C::ResizeHorizontal)),
            (_, true, ..) => Some((D::East, C::ResizeHorizontal)),
            (_, _, true, _) => Some((D::North, C::ResizeVertical)),
            (_, _, _, true) => Some((D::South, C::ResizeVertical)),
            _ => None,
        };
        if let Some((dir, cursor)) = hit {
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
            }
        }
    }

    /// Tab whose data is really on screen: the clock hides them all, so samplers rest as on Foco.
    fn visible_tab(&self) -> Tab {
        if self.clock.is_some() { Tab::Focus } else { self.tab }
    }

    /// Open the clock after the configured idle time; close it on the next input if we opened it.
    fn track_idle(&mut self, ctx: &egui::Context) {
        let after = Duration::from_secs(u64::from(self.settings.clock_after_min) * 60);
        if self.clock == Some(true) {
            if crate::win::idle() < Duration::from_secs(2) {
                self.clock = None;
            }
        } else if self.clock.is_none() && !after.is_zero() {
            let left = after.saturating_sub(crate::win::idle());
            if left.is_zero() {
                self.clock = Some(true);
                self.command.open = false;
            } else {
                ctx.request_repaint_after(left + Duration::from_millis(50));
            }
        }
    }

    fn alerts(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal;
        if let Some(msg) = self.focus.alert.clone() {
            Frame::new()
                .fill(pal.warn.gamma_multiply(0.3))
                .stroke(Stroke::new(1.5, pal.warn))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(msg.clone()).strong().color(pal.warn));
                        if ui.button("Dispensar").clicked() {
                            self.focus.alert = None;
                        }
                    });
                });
            ui.add_space(6.0);
        }
        self.agenda.banner(ui, &pal);
        if let Some((at, _)) = self.shutdown {
            let left = at.saturating_duration_since(Instant::now()).as_secs();
            Frame::new()
                .fill(pal.card)
                .stroke(Stroke::new(1.5, if left < 60 { pal.danger } else { pal.border }))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("O PC vai desligar em {}", theme::fmt_clock(left))).strong());
                        if ui.button("Cancelar").clicked() {
                            self.shutdown = None;
                        }
                        theme::caption(ui, &pal, "só funciona com o Deck aberto");
                    });
                });
            ui.add_space(6.0);
        }
    }

    /// Scheduled shutdown: warns one minute before, then asks Windows to turn off.
    fn tick_shutdown(&mut self, ctx: &egui::Context) {
        let Some((at, warned)) = self.shutdown else { return };
        match shutdown_step(at, warned, Instant::now()) {
            Step::Wait => {}
            Step::Warn => {
                self.shutdown = Some((at, true));
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical));
                toast("O PC vai desligar em 1 minuto. Abra o Deck para cancelar.".into());
            }
            Step::Missed => {
                self.shutdown = None;
                self.say("Desligamento cancelado: o PC estava suspenso na hora marcada", true);
            }
            Step::Go => {
                self.shutdown = None;
                if let Err(e) = crate::win::shut_down() {
                    self.say(e, true);
                }
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    /// Big clock on an empty window. Drifts a little every minute so an OLED does not burn in.
    fn clock_screen(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal;
        egui::CentralPanel::default().frame(Frame::new().fill(pal.bg).inner_margin(Margin::same(14))).show(ui, |ui| {
            self.alerts(ui);
            let rect = ui.available_rect_before_wrap();
            let click = ui.interact(rect, ui.scope_id().with("clock_close"), Sense::click());
            let now = chrono::Local::now();
            let t = (now.timestamp() / 60) as f32;
            let drift = vec2((t * 0.7).sin() * rect.width() * 0.05, (t * 1.1).cos() * rect.height() * 0.08);
            let c = rect.center() + drift;
            let size = (rect.width() * 0.2).min(rect.height() * 0.45);
            let paint = |dy: f32, text: String, size: f32, family, col| {
                ui.painter().text(c + vec2(0.0, dy), Align2::CENTER_CENTER, text, egui::FontId::new(size, family), col);
            };
            paint(-size * 0.2, now.format("%H:%M").to_string(), size, theme::light(), pal.text);
            paint(size * 0.5, theme::fmt_date(&now), size * 0.13, egui::FontFamily::Proportional, pal.muted);
            if let Some((name, left)) = self.focus.next_timer(Instant::now(), &self.settings) {
                let text = format!("{name} {}", theme::fmt_clock(left.as_secs() + 1));
                paint(size * 0.72, text, size * 0.13, theme::semibold(), pal.text);
            }
            if click.clicked() {
                self.clock = None;
            }
        });
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        self.pal = Palette::new(&self.settings);
        theme::apply(ctx, &self.settings);
    }

    fn run_command(&mut self, ctx: &egui::Context, a: crate::command::Action) -> Option<Tab> {
        use crate::command::Action;
        match a {
            Action::Go(t) => return Some(t),
            Action::Launch(i) => {
                if let Err(e) = self.tools.launch(i) {
                    self.say(e, true);
                }
            }
            Action::AddTask(t) => {
                self.notes.add_task(&t);
                self.say(format!("Tarefa adicionada: {t}"), false);
            }
            Action::Note(t) => {
                self.notes.add_note(&t);
                self.say(format!("Anotado: {t}"), false);
            }
            Action::Remind(at, what) => {
                self.say(format!("Lembrete para {}: {what}", at.format("%d/%m às %H:%M")), false);
                self.agenda.add_reminder(at, what);
            }
            Action::Timer(d) => {
                self.focus.start_timer(d);
                self.say(format!("Timer de {} iniciado", theme::fmt_clock(d.as_secs())), false);
            }
            Action::TogglePomodoro => {
                self.focus.toggle_pomodoro(&self.settings);
                self.say("Pomodoro alternado", false);
            }
            Action::ClockMode => self.clock = Some(false),
            Action::Copy(t) => {
                self.say(format!("Copiado: {t}"), false);
                ctx.copy_text(t);
            }
            Action::Password(n) => match crate::win::password(n).map(|p| crate::win::copy_secret(&p)) {
                Some(Ok(())) => self.say(format!("Senha de {n} caracteres copiada (fora dos históricos)"), false),
                Some(Err(e)) => self.say(e, true),
                None => self.say("O Windows não gerou números aleatórios", true),
            },
            Action::Theme(i) => {
                self.settings.theme = i;
                self.apply_theme(ctx);
                self.mark_settings();
            }
            Action::Shutdown(d) => {
                self.shutdown = Some((Instant::now() + d, d <= Duration::from_secs(60)));
                self.say(format!("O PC vai desligar em {}", theme::fmt_clock(d.as_secs())), false);
            }
            Action::CancelShutdown => {
                let msg = if self.shutdown.take().is_some() { "Desligamento cancelado" } else { "Nada agendado" };
                self.say(msg, false);
            }
            Action::Spend(cents, what) => match self.money.spend(cents, what, chrono::Local::now().date_naive()) {
                Ok(()) => self.say(format!("Gasto lançado: {}", tabs::money::brl(cents)), false),
                Err(e) => self.say(e, true),
            },
            Action::Qr(text) => {
                self.tools.open_qr(text);
                return Some(Tab::Tools);
            }
            Action::LockPc => {
                if !crate::win::lock_pc() {
                    self.say("O Windows não deixou bloquear o PC", true);
                }
            }
        }
        None
    }

    fn schedule_repaints(&self, ctx: &egui::Context, minimized: bool) {
        let tab = self.visible_tab();
        let stats_visible = tab == Tab::System;
        self.sampler.set_level(if minimized {
            0
        } else {
            match tab {
                Tab::Home => 1,
                Tab::System => 2,
                _ => 0,
            }
        });
        // media / hardware samplers: 0 hidden, 1 Home card, 2 own tab (they request their own ~1 Hz repaints)
        let (own_media, own_hw) = (tab == Tab::Media, tab == Tab::Hardware);
        let home = u8::from(tab == Tab::Home);
        self.media.set_level(if minimized {
            0
        } else if own_media {
            2
        } else {
            home
        });
        self.hw.set_level(if minimized {
            0
        } else if own_hw {
            2
        } else {
            home
        });
        self.periph.set_notify(self.settings.notify_battery);
        self.periph.set_level(u8::from(!minimized && matches!(tab, Tab::Home | Tab::Peripherals)));
        // timers and reminders must fire even on tabs that otherwise never repaint, and while minimized
        if let Some(d) = self.focus.next_deadline(Instant::now()) {
            ctx.request_repaint_after(d + Duration::from_millis(20));
        }
        if self.settings.break_every_min > 0 || self.settings.notify_low {
            ctx.request_repaint_after(Duration::from_secs(30)); // also notices when the user leaves the PC
        }
        // next agenda reminder (capped at 30 min)
        ctx.request_repaint_after(self.agenda.next_deadline(chrono::Local::now()));
        if minimized {
            return;
        }
        let secs_visible = matches!(tab, Tab::Home | Tab::Focus);
        if secs_visible {
            // wake right after the next whole second so the clock never lags
            let ms = 1000 - u64::from(chrono::Timelike::nanosecond(&chrono::Local::now()) / 1_000_000 % 1000);
            let fast = tab == Tab::Focus && self.clock.is_none() && self.focus.stopwatch_running();
            ctx.request_repaint_after(Duration::from_millis(if fast { 50 } else { ms + 15 }));
        }
        if stats_visible {
            // safety net in case a sample wake-up is missed
            ctx.request_repaint_after(Duration::from_millis(self.settings.refresh_ms * 2));
        }
        if self.agenda.is_dirty() {
            ctx.request_repaint_after(Duration::from_millis(750));
        }
        // weather/agenda labels refresh once a minute while visible
        if matches!(tab, Tab::Weather | Tab::Agenda | Tab::News) {
            ctx.request_repaint_after(Duration::from_secs(60));
        }
        if self.notes.is_dirty() {
            ctx.request_repaint_after(Duration::from_millis(750));
        }
        if self.settings_dirty_at.is_some() {
            ctx.request_repaint_after(Duration::from_millis(650));
        }
        if let Some((_, until, _)) = &self.status {
            ctx.request_repaint_after(until.saturating_duration_since(Instant::now()) + Duration::from_millis(20));
        }
    }
}

impl eframe::App for DeckApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let minimized = ctx.input(|i| i.viewport().minimized).unwrap_or(false);
        self.snap = self.sampler.latest();

        let rest = self.focus.break_due(Instant::now(), self.settings.break_every_min, crate::win::idle());
        let done = self.focus.tick(Instant::now(), &self.settings);
        // left for the next frame when a timer needs the banner now
        let mut limit = if done || rest { None } else { self.usage.take_alert() };
        // waits for the banner to be free, so it never replaces another warning
        if self.settings.notify_low && limit.is_none() && !done && !rest && self.focus.alert.is_none() {
            limit = self.low.check(&self.snap, Instant::now());
        }
        self.goal = self.roblox.watch(ctx).or(self.goal.take());
        if limit.is_none() && !done && !rest && self.focus.alert.is_none() {
            limit = self.goal.take();
        }
        let passed = limit.is_some();
        if passed {
            self.focus.alert = limit;
        }
        if done || rest || passed {
            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            if self.settings.notify_windows
                && let Some(msg) = self.focus.alert.clone()
            {
                toast(msg);
            }
        }

        self.tick_shutdown(ctx);

        // worker trains/repaints at 30 Hz on Neural, 10 Hz (mini viewer) on Home, sleeps elsewhere
        let nn_ms = match (self.visible_tab(), minimized) {
            (Tab::Neural, false) => 33,
            (Tab::Home, false) => 100,
            _ => 0,
        };
        self.neural.sync(nn_ms);
        self.updater.tick(self.settings.auto_update);
        if self.updater.restarting() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }

        self.weather.poll();
        self.agenda.poll();
        self.agenda.tick(chrono::Local::now(), self.settings.notify_windows);
        for e in [self.weather.flush(), self.agenda.flush(false), self.market.poll()].into_iter().flatten() {
            self.say(e, true);
        }
        if let Some(e) = self.notes.flush(false) {
            self.say(e, true);
        }
        if self.settings_dirty_at.is_some_and(|t| t.elapsed() >= SETTINGS_DEBOUNCE) {
            self.save_settings();
        }
        if self.status.as_ref().is_some_and(|(_, until, _)| Instant::now() >= *until) {
            self.status = None;
        }

        if let Some(m) = self.money.tick(chrono::Local::now().date_naive()) {
            self.say(m, false);
        }

        self.track_window(ctx);
        let (f11, esc) = ctx.input(|i| (i.key_pressed(egui::Key::F11), i.key_pressed(egui::Key::Escape)));
        if !minimized {
            self.track_idle(ctx);
        }
        // Esc closes whatever is on top first; only then does it leave fullscreen
        let overlay = self.command.open || self.clock.is_some();
        if esc && !self.command.open {
            self.clock = None;
        }
        if f11 || (esc && self.fullscreen && !overlay) {
            let target = if f11 { !self.fullscreen } else { false };
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(target));
        }

        self.schedule_repaints(ctx, minimized);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let mut goto = None;
        let mut quit = false;

        // before any widget: a focused text field would take Ctrl+K for itself
        let (toggle_cmd, toggle_clock, digit) = ctx.input_mut(|i| {
            use egui::{Key, Modifiers};
            const KEYS: [Key; 9] =
                [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
            (
                i.consume_key(Modifiers::CTRL, Key::K),
                i.consume_key(Modifiers::NONE, Key::F10),
                KEYS.iter().position(|k| i.consume_key(Modifiers::CTRL, *k)),
            )
        });
        if toggle_clock {
            self.clock = if self.clock.is_some() { None } else { Some(false) };
            self.command.open = false;
        }
        if toggle_cmd {
            self.clock = None;
            self.command.toggle();
        }
        if let Some(i) = digit {
            self.clock = None;
            goto = Tab::menu(&self.settings).get(i).copied();
        }

        self.window_chrome(&ctx, ui);
        if self.clock.is_some() {
            self.clock_screen(ui);
            return;
        }

        egui::Panel::left("nav")
            .exact_size(150.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(pal.panel).inner_margin(Margin::same(10)))
            .show(ui, |ui| {
                ui.add_space(4.0);
                // the title bar already shows the name, except in fullscreen where it is hidden
                if self.fullscreen {
                    ui.label(RichText::new("FLUXO DECK").size(16.5).family(theme::semibold()).color(pal.accent));
                    ui.add_space(8.0);
                }
                let nav_h = (ui.available_height() - 98.0).max(120.0);
                egui::ScrollArea::vertical()
                    .max_height(nav_h)
                    .auto_shrink([false, true])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let tabs = Tab::menu(&self.settings);
                        // rows get a little shorter before the list has to scroll
                        let row = (nav_h / tabs.len() as f32 - 2.0).clamp(26.0, 32.0);
                        for t in tabs {
                            let sel = self.tab == t;
                            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row), Sense::click());
                            let bg = if sel {
                                pal.accent.gamma_multiply(0.22)
                            } else if resp.hovered() {
                                pal.card
                            } else {
                                Color32::TRANSPARENT
                            };
                            ui.painter().rect_filled(rect, CornerRadius::same(9), bg);
                            if sel {
                                let bar = egui::Rect::from_min_size(
                                    rect.left_top() + vec2(0.0, 8.0),
                                    vec2(3.0, rect.height() - 16.0),
                                );
                                ui.painter().rect_filled(bar, CornerRadius::same(2), pal.accent);
                            }
                            let col = if sel { pal.text } else { pal.muted };
                            theme::draw_icon(ui.painter(), rect.left_center() + vec2(22.0, 0.0), 8.0, t.icon(), col);
                            ui.painter().text(
                                rect.left_center() + vec2(40.0, 0.0),
                                Align2::LEFT_CENTER,
                                t.label(),
                                egui::FontId::proportional(14.5),
                                col,
                            );
                            if resp.clicked() {
                                goto = Some(t);
                            }
                        }
                    });
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    if ui.add(egui::Button::new(RichText::new("Sair").color(pal.muted)).frame(false)).clicked() {
                        quit = true;
                    }
                    theme::caption(ui, &pal, format!("v{}", crate::update::VERSION));
                    if self.fullscreen {
                        theme::caption(ui, &pal, "F11 / Esc: janela");
                    } else {
                        theme::caption(ui, &pal, "F11: tela cheia");
                    }
                    if ui
                        .add(egui::Button::new(RichText::new("Buscar  Ctrl+K").small().color(pal.muted)).frame(false))
                        .clicked()
                    {
                        self.command.toggle();
                    }
                });
            });

        egui::Panel::bottom("status")
            .exact_size(24.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(pal.panel).inner_margin(Margin::symmetric(14, 3)))
            .show(ui, |ui| {
                ui.horizontal(|ui| match &self.status {
                    Some((msg, _, err)) => {
                        ui.label(RichText::new(msg).small().color(if *err { pal.danger } else { pal.ok }));
                    }
                    None => {
                        let mut parts = vec![match self.notes.open_tasks().count() {
                            0 => "nenhuma tarefa aberta".to_string(),
                            1 => "1 tarefa aberta".to_string(),
                            n => format!("{n} tarefas abertas"),
                        }];
                        parts.extend(
                            self.usage.today(chrono::Local::now().date_naive()).map(|t| format!("uso do PC hoje: {t}")),
                        );
                        if self.tab == Tab::Neural {
                            parts.push(self.neural.summary());
                        }
                        theme::caption(ui, &pal, parts.join(" · "));
                    }
                });
            });

        let cx = Cx { pal, sys: self.snap.clone(), now: chrono::Local::now() };
        let mut ch = tabs::settings::Changes::default();

        egui::CentralPanel::default().frame(Frame::new().fill(pal.bg).inner_margin(Margin::same(14))).show(ui, |ui| {
            if crate::update::banner(ui, &pal, &mut self.updater, &mut self.settings) {
                self.mark_settings();
            }
            self.alerts(ui);
            match self.tab {
                Tab::Home => {
                    let hw = self.hw.latest();
                    let periph = self.periph.latest();
                    let data = tabs::home::HomeData {
                        focus: &self.focus,
                        notes: &self.notes,
                        neural: &mut self.neural,
                        settings: &self.settings,
                        media: &mut self.media,
                        hw: &hw,
                        weather: &self.weather,
                        market: &self.market,
                        news: &mut self.news,
                        usage: &self.usage,
                        roblox: &mut self.roblox,
                        money: &self.money,
                        agenda: &mut self.agenda,
                        tools: &mut self.tools,
                        periph: &periph,
                    };
                    if let Some(t) = tabs::home::show(ui, &cx, data) {
                        goto = Some(t);
                    }
                }
                Tab::System => tabs::system::show(ui, &cx, &mut self.system),
                Tab::Neural => {
                    if let Some(cfg) = self.neural.show(ui, &cx) {
                        self.settings.nn = cfg;
                        ch.any = true;
                    }
                }
                Tab::Focus => {
                    let mut dirty = false;
                    self.focus.show(ui, &cx, &mut self.settings, &mut dirty);
                    ch.any |= dirty;
                }
                Tab::Notes => self.notes.show(ui, &cx),
                Tab::Media => self.media.show(ui, &cx),
                Tab::Hardware => tabs::hardware::show(ui, &cx, &self.hw.latest()),
                Tab::Peripherals => {
                    let a = tabs::peripherals::show(ui, &cx, &self.periph.latest(), &mut self.settings.notify_battery);
                    if a.refresh {
                        self.periph.refresh();
                    }
                    ch.any |= a.changed;
                }
                Tab::Weather => self.weather.show(ui, &cx),
                Tab::Agenda => self.agenda.show(ui, &cx),
                Tab::Market => self.market.show(ui, &cx),
                Tab::News => self.news.show(ui, &cx),
                Tab::Usage => self.usage.show(ui, &cx),
                Tab::Roblox => self.roblox.show(ui, &cx),
                Tab::Money => self.money.show(ui, &cx),
                Tab::Disk => self.disk.show(ui, &cx),
                Tab::Tools => self.tools.show(ui, &cx),
                Tab::Settings => {
                    ch = tabs::settings::show(
                        ui,
                        &cx,
                        &mut self.settings,
                        &mut self.scale_draft,
                        &mut self.backup,
                        &mut self.updater,
                        &mut self.autostart,
                    );
                }
            }
        });

        if self.command.open
            && let Some(a) = self.command.show(&ctx, &pal, &self.tools.launcher_names(), &|q| self.market.convert(q))
            && let Some(t) = self.run_command(&ctx, a)
        {
            goto = Some(t);
        }
        if ch.autostart
            && let Err(e) = crate::win::set_autostart(self.autostart)
        {
            self.autostart = crate::win::autostart();
            self.say(format!("Não consegui mudar o início automático: {e}"), true);
        }
        if let Some(t) = goto {
            self.tab = t;
            self.settings.last_tab = t.index();
            self.mark_settings();
        }
        if ch.theme {
            self.apply_theme(&ctx);
        }
        if ch.scale {
            ctx.set_zoom_factor(self.settings.ui_scale);
        }
        if ch.window {
            self.apply_window(&ctx);
        }
        if ch.refresh {
            self.sampler.set_interval(self.settings.refresh_ms);
        }
        if ch.backup {
            self.save_all();
            match crate::backup::create(&store::data_dir(), &crate::backup::folder(), "backup") {
                Ok(_) => self.say("Backup feito", false),
                Err(e) => self.say(e, true),
            }
            self.backup.found = None;
        }
        if let Some(file) = &ch.restore {
            match self.restore(file) {
                Ok(()) => quit = true,
                Err(e) => self.say(e, true),
            }
        }
        if ch.reset_window {
            self.settings.window_pos = None;
            self.settings.window_size = None;
            self.settings.monitor = None;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(1280.0, 720.0)));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(80.0, 80.0)));
            self.say("Janela redefinida.", false);
            ch.any = true;
        }
        if ch.any {
            self.mark_settings();
        }
        if quit {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let c = self.pal.bg;
        [f32::from(c.r()) / 255.0, f32::from(c.g()) / 255.0, f32::from(c.b()) / 255.0, 1.0]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.sampler.stop();
        self.neural.stop();
        self.tools.stop();
        let _ = self.notes.flush(true);
        self.weather.stop();
        self.market.stop();
        self.usage.stop();
        self.agenda.stop();
        self.settings.nn = self.neural.cfg.clone();
        let _ = store::save_atomic(&self.settings_path, &self.settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_steps() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let at = t0 + s(600);
        assert_eq!(shutdown_step(at, false, t0), Step::Wait);
        assert_eq!(shutdown_step(at, false, t0 + s(540)), Step::Warn);
        assert_eq!(shutdown_step(at, true, t0 + s(541)), Step::Wait);
        assert_eq!(shutdown_step(at, true, t0 + s(600)), Step::Go);
        assert_eq!(shutdown_step(at, false, t0 + s(601)), Step::Warn);
        assert_eq!(shutdown_step(at, true, t0 + s(661)), Step::Missed);
    }
}
