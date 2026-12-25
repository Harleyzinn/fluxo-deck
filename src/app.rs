//! Application shell: sidebar, tab routing, repaint scheduling, persistence, window control.

use crate::hw::HwSampler;
use crate::store::{self, Settings};
use crate::sysmon::{Sampler, SysSnapshot};
use crate::tabs::media::MediaState;
use crate::tabs::{
    self, Cx, Tab, agenda::AgendaState, focus::FocusState, market::MarketState, money::MoneyState, neural::NeuralState,
    news::NewsState, notes::NotesState, roblox::RobloxState, usage::UsageState, weather::WeatherState,
};
use crate::theme::{self, Nav, Palette};
use eframe::egui::{self, Align2, Color32, Frame, Margin, RichText, Sense, Stroke, ViewportCommand, vec2};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SETTINGS_DEBOUNCE: Duration = Duration::from_millis(600);
/// Passed to the new copy so it waits for this one to close.
pub const RESTART_ARG: &str = "--restart";
/// The game needs the CPU more than the Deck does.
const GAME_REFRESH_MS: u64 = 5000;
const STATUS_TTL: Duration = Duration::from_secs(8);

pub struct DeckApp {
    settings: Settings,
    pal: Palette,
    themes: tabs::themes::ThemesUi,
    /// accents of the album cover with this id
    cover: Option<(u64, Option<[Color32; 2]>)>,
    /// what was playing when the theme last changed by itself
    song: Option<String>,
    rotated: Instant,
    /// when the secret of the theme was found
    egg: Option<Instant>,
    name_clicks: (u8, Instant),
    konami: usize,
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
    /// program filling another monitor: the Deck shows only the essentials
    game: Option<String>,
    /// the user came back to the Deck; stays until that program leaves the front
    game_off: bool,
    /// when the current game-mode session began, for the "playing for" readout
    game_since: Option<Instant>,
    setup: tabs::setup::SetupState,
    /// when to turn the PC off, and whether the last-minute warning was given
    shutdown: Option<(Instant, bool)>,
    command: crate::command::CommandBox,
    /// full-window clock; Some(true) = opened by idleness, so any input closes it
    clock: Option<bool>,
    autostart: bool,
    agenda: AgendaState,
    disk: tabs::disk::DiskState,
    network: tabs::network::NetworkState,
    hacking: tabs::hacking::HackingState,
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

fn quiet_button(ui: &mut egui::Ui, pal: &Palette, text: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(text).color(pal.muted)).frame(false)).clicked()
}

/// One entry of the menu; without a name it is just the icon, with the name on hover.
fn nav_item(ui: &mut egui::Ui, pal: &Palette, t: Tab, sel: bool, size: egui::Vec2, name: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let col = crate::look::menu_item(ui.painter(), pal, rect, sel, resp.hovered(), t as usize + 1);
    let icon = if name { rect.left_center() + vec2(22.0, 0.0) } else { rect.center() };
    theme::draw_icon(ui.painter(), icon, 8.0, t.icon(), col);
    if name {
        let end = if pal.look.item == "num" { 62.0 } else { 46.0 };
        crate::look::fit_text(
            ui.painter(),
            rect.left_center() + vec2(40.0, 0.0),
            rect.width() - end,
            t.label(),
            14.5,
            col,
        );
        resp.clicked()
    } else {
        resp.on_hover_text(t.label()).clicked()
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
        let (network, w) = tabs::network::NetworkState::load(dir.join("network.json"));
        warnings.extend(w);
        let (hacking, w) = tabs::hacking::HackingState::load(dir.join("hacking.json"));
        warnings.extend(w);
        if settings.auto_theme == store::AutoTheme::Start {
            settings.look = tabs::themes::random(&settings);
        }
        let pal = Palette::new(&settings);
        theme::apply(&cc.egui_ctx, &pal);
        cc.egui_ctx.set_zoom_factor(settings.ui_scale);
        let sampler = Sampler::start(cc.egui_ctx.clone(), settings.refresh_ms);
        let status = warnings.into_iter().next().map(|w| {
            let bad = w != crate::backup::RESTORED;
            (crate::lang::named(&w).to_string(), Instant::now() + Duration::from_secs(20), bad)
        });
        let status = if crate::update::post_update_flag() {
            Some((
                trf!("Atualizado para v{}", "Updated to v{}", crate::update::VERSION),
                Instant::now() + STATUS_TTL,
                false,
            ))
        } else {
            status
        };
        Self {
            pal,
            themes: Default::default(),
            cover: None,
            song: None,
            rotated: Instant::now(),
            egg: None,
            name_clicks: (0, Instant::now()),
            konami: 0,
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
            game: None,
            game_off: false,
            game_since: None,
            setup: Default::default(),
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
            network,
            hacking,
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
        crate::lang::set(self.settings.english);
        self.settings_dirty_at.get_or_insert_with(Instant::now);
    }

    fn save_settings(&mut self) {
        match store::save_atomic(&self.settings_path, &self.settings) {
            Ok(()) => self.settings_dirty_at = None,
            Err(e) => {
                self.settings_dirty_at = Some(Instant::now());
                self.say(trf!("Falha ao salvar configurações: {e}", "Could not save the settings: {e}"), true);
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
                trf!("Não consegui reiniciar o Deck: {e}", "Could not restart the Deck: {e}")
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
    fn window_chrome(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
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
                    let name = egui::Rect::from_min_size(rect.min, vec2(130.0, rect.height()));
                    let name = ui.interact(name, ui.scope_id().with("tb_name"), Sense::click_and_drag());
                    if name.drag_started_by(egui::PointerButton::Primary) {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                    if name.clicked() {
                        let (n, last) = self.name_clicks;
                        let n = if last.elapsed() < Duration::from_secs(1) { n + 1 } else { 1 };
                        self.name_clicks = (n % 5, Instant::now());
                        if n == 5 {
                            self.egg = Some(Instant::now());
                        }
                    }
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

    /// The menu, where the theme or the user puts it.
    fn menu(&mut self, ui: &mut egui::Ui, nav: Nav, goto: &mut Option<Tab>, quit: &mut bool) {
        let pal = self.pal;
        let side = |p: egui::Panel, w: f32| {
            p.exact_size(w)
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new().fill(pal.panel).inner_margin(Margin::same(if w < 100.0 { 6 } else { 10 })))
        };
        let tabs = Tab::menu(&self.settings);
        match nav {
            Nav::Top | Nav::Bottom => {
                let id = "nav_flat";
                let bar = if nav == Nav::Top { egui::Panel::top(id) } else { egui::Panel::bottom(id) };
                side(bar, 44.0).show(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        *quit |= quiet_button(ui, &pal, tr!("Sair", "Quit"));
                        if theme::icon_button(ui, &pal, theme::Icon::Search, true)
                            .on_hover_text(tr!("Buscar  Ctrl+K", "Search  Ctrl+K"))
                            .clicked()
                        {
                            self.command.toggle();
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            // names only when they all fit; the open tab always has its own
                            let each = ui.available_width() / tabs.len() as f32 - 2.0;
                            let names = each >= 104.0;
                            let open = 118.0;
                            let small =
                                ((ui.available_width() - open) / (tabs.len() - 1).max(1) as f32 - 2.0).min(44.0);
                            for t in tabs {
                                let sel = self.tab == t;
                                let w = if names {
                                    each.min(130.0)
                                } else if sel {
                                    open
                                } else {
                                    small
                                };
                                if nav_item(ui, &pal, t, sel, vec2(w, 32.0), names || sel) {
                                    *goto = Some(t);
                                }
                            }
                        });
                    });
                });
            }
            _ => {
                let rail = matches!(nav, Nav::RailLeft | Nav::RailRight);
                let (left, right) = (egui::Panel::left("nav"), egui::Panel::right("nav_right"));
                let panel = if matches!(nav, Nav::Right | Nav::RailRight) { right } else { left };
                side(panel, if rail { 52.0 } else { 150.0 }).show(ui, |ui| {
                    ui.add_space(4.0);
                    // the title bar already shows the name, except in fullscreen where it is hidden
                    if self.fullscreen && !rail {
                        ui.label(RichText::new("FLUXO DECK").size(16.5).family(theme::semibold()).color(pal.accent));
                        ui.add_space(8.0);
                    }
                    let nav_h = (ui.available_height() - if rail { 60.0 } else { 98.0 }).max(120.0);
                    egui::ScrollArea::vertical()
                        .max_height(nav_h)
                        .auto_shrink([false, true])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            // rows get a little shorter before the list has to scroll
                            let row = (nav_h / tabs.len() as f32 - 2.0).clamp(26.0, 32.0);
                            for t in tabs {
                                let size = vec2(ui.available_width(), row);
                                if nav_item(ui, &pal, t, self.tab == t, size, !rail) {
                                    *goto = Some(t);
                                }
                            }
                        });
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        *quit |= quiet_button(ui, &pal, tr!("Sair", "Quit"));
                        if rail {
                            if theme::icon_button(ui, &pal, theme::Icon::Search, true)
                                .on_hover_text(tr!("Buscar  Ctrl+K", "Search  Ctrl+K"))
                                .clicked()
                            {
                                self.command.toggle();
                            }
                            return;
                        }
                        theme::caption(ui, &pal, format!("v{}", crate::update::VERSION));
                        theme::caption(
                            ui,
                            &pal,
                            if self.fullscreen {
                                tr!("F11 / Esc: janela", "F11 / Esc: window")
                            } else {
                                tr!("F11: tela cheia", "F11: full screen")
                            },
                        );
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(tr!("Buscar  Ctrl+K", "Search  Ctrl+K")).small().color(pal.muted),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            self.command.toggle();
                        }
                    });
                });
            }
        }
    }

    /// Tab whose data is really on screen: the clock hides them all, so samplers rest as on Foco.
    fn visible_tab(&self) -> Tab {
        if self.clock.is_some() || self.game.is_some() { Tab::Focus } else { self.tab }
    }

    fn track_game(&mut self) {
        let mut now = self.usage.game().filter(|_| self.settings.game_mode && self.settings.setup_done);
        self.game_off &= now.is_some();
        if self.game_off {
            now = None;
        }
        if now.is_some() != self.game.is_some() {
            let ms = if now.is_some() { GAME_REFRESH_MS } else { self.settings.refresh_ms };
            self.sampler.set_interval(ms);
            if now.is_some() {
                self.command.open = false;
                self.game_since = Some(Instant::now());
            } else {
                self.game_since = None;
            }
        }
        self.game = now;
    }

    fn leave_game(&mut self) {
        if self.game.take().is_some() {
            self.game_off = true;
            self.game_since = None;
            self.sampler.set_interval(self.settings.refresh_ms);
        }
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
                .corner_radius(pal.look.radius)
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(msg.clone()).strong().color(pal.warn));
                        if ui.button(tr!("Dispensar", "Dismiss")).clicked() {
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
                .corner_radius(pal.look.radius)
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(trf!(
                                "O PC vai desligar em {}",
                                "The PC will shut down in {}",
                                theme::fmt_clock(left)
                            ))
                            .strong(),
                        );
                        if ui.button(tr!("Cancelar", "Cancel")).clicked() {
                            self.shutdown = None;
                        }
                        theme::caption(
                            ui,
                            &pal,
                            tr!("só funciona com o Deck aberto", "only works while the Deck is open"),
                        );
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
                toast(
                    tr!(
                        "O PC vai desligar em 1 minuto. Abra o Deck para cancelar.",
                        "The PC will shut down in 1 minute. Open the Deck to cancel."
                    )
                    .into(),
                );
            }
            Step::Missed => {
                self.shutdown = None;
                self.say(
                    tr!(
                        "Desligamento cancelado: o PC estava suspenso na hora marcada",
                        "Shutdown cancelled: the PC was asleep at the set time"
                    ),
                    true,
                );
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
            if self.game.is_none() {
                crate::scene::background(ui, ui.max_rect().expand(14.0), &pal);
            }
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
            if let Some(name) = self.game.clone() {
                let sys = &self.snap;
                let hw = self.hw.latest();
                paint(-size * 0.85, name, size * 0.11, theme::semibold(), pal.muted);
                // CPU, GPU (when a reading exists) and RAM, each with a load bar
                let mut tiles: Vec<(String, f32)> = vec![("CPU".into(), sys.cpu)];
                if let Some(g) = &hw.gpu
                    && let Some(u) = g.util
                {
                    let label = g.temp.map_or_else(|| "GPU".to_string(), |t| format!("GPU {t:.0}°"));
                    tiles.push((label, u));
                }
                tiles.push(("RAM".into(), sys.mem_pct()));
                let last = tiles.len().saturating_sub(1).max(1) as f32;
                for (i, (what, v)) in tiles.iter().enumerate() {
                    let frac = if tiles.len() == 1 { 0.0 } else { i as f32 / last * 2.0 - 1.0 };
                    let at = c + vec2(frac * size * 0.8, size * 0.98);
                    let text = if sys.ready { format!("{what} {v:.0}%") } else { what.clone() };
                    let font = egui::FontId::new(size * 0.13, theme::semibold());
                    ui.painter().text(at, Align2::CENTER_CENTER, text, font, pal.gauge(*v));
                    let bar = egui::Rect::from_center_size(at + vec2(0.0, size * 0.12), vec2(size * 0.62, 6.0));
                    ui.painter().rect_filled(bar, 3, pal.card);
                    let full = vec2(bar.width() * (v / 100.0).clamp(0.0, 1.0), bar.height());
                    ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, full), 3, pal.gauge(*v));
                }
                // bottom line: time played, network throughput, and the hint to leave
                let mut parts = Vec::new();
                if let Some(since) = self.game_since {
                    parts.push(trf!("jogando há {}", "playing for {}", theme::fmt_clock(since.elapsed().as_secs())));
                }
                if sys.ready {
                    parts.push(format!("↓ {}  ↑ {}", theme::fmt_rate(sys.down), theme::fmt_rate(sys.up)));
                }
                parts.push(tr!("clique para voltar ao Deck", "click to return to the Deck").into());
                let (at, font) = (rect.center_bottom() - vec2(0.0, 6.0), egui::FontId::proportional(12.5));
                ui.painter().text(at, Align2::CENTER_BOTTOM, parts.join("  ·  "), font, pal.muted);
            }
            if click.clicked() {
                self.clock = None;
                self.leave_game();
            }
        });
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        self.pal = self.themes.look(&self.settings).0;
        if let Some(c) = self.cover.and_then(|c| c.1).filter(|_| self.settings.cover_colors) {
            self.pal = self.pal.with_cover(c);
        }
        if !self.settings.animated {
            self.pal.look.fx = "none";
        }
        theme::apply(ctx, &self.pal);
    }

    /// Theme changes nobody clicked: end of a trial, day and night, rotation, album cover.
    fn track_theme(&mut self, ctx: &egui::Context) {
        use store::AutoTheme as A;
        let mut changed = self.themes.tick(ctx);
        let auto = self.settings.auto_theme;
        // the editor and the gallery can also use the cover
        if self.settings.cover_colors || auto == A::Song || self.themes.open {
            let (song, thumb) = self.media.playing();
            let id = thumb.as_ref().map(|t| t.id);
            if self.cover.map(|c| c.0) != id {
                self.cover = thumb.map(|t| (t.id, theme::cover_colors(&t.rgba)));
                changed |= self.settings.cover_colors;
            }
            if song.is_some() && song != self.song {
                // the song already playing when this was turned on is not a change
                if self.song.is_some() && auto == A::Song {
                    self.settings.look = tabs::themes::random(&self.settings);
                    self.mark_settings();
                    changed = true;
                }
                self.song = song;
            }
        }
        let wait = match auto {
            A::Quarter => Duration::from_secs(15 * 60),
            A::Hour => Duration::from_secs(3600),
            _ => Duration::MAX,
        };
        if self.rotated.elapsed() >= wait {
            self.rotated = Instant::now();
            self.settings.look = tabs::themes::random(&self.settings);
            self.mark_settings();
            changed = true;
        }
        if auto == A::DayNight {
            let hour = chrono::Timelike::hour(&chrono::Local::now());
            let want = tabs::themes::of_hour(&self.settings, hour).to_string();
            if want != self.settings.theme_id() {
                self.settings.look = want;
                self.mark_settings();
                changed = true;
            }
        }
        if matches!(auto, A::DayNight | A::Quarter | A::Hour) {
            ctx.request_repaint_after(Duration::from_secs(60));
        }
        if changed {
            self.apply_theme(ctx);
        }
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
                self.say(trf!("Tarefa adicionada: {t}", "Task added: {t}"), false);
            }
            Action::Note(t) => {
                self.notes.add_note(&t);
                self.say(trf!("Anotado: {t}", "Noted: {t}"), false);
            }
            Action::Remind(at, what) => {
                self.say(
                    trf!(
                        "Lembrete para {}: {what}",
                        "Reminder for {}: {what}",
                        at.format(tr!("%d/%m às %H:%M", "%b %-d at %H:%M"))
                    ),
                    false,
                );
                self.agenda.add_reminder(at, what);
            }
            Action::Timer(d) => {
                self.focus.start_timer(d);
                self.say(trf!("Timer de {} iniciado", "{} timer started", theme::fmt_clock(d.as_secs())), false);
            }
            Action::TogglePomodoro => {
                self.focus.toggle_pomodoro(&self.settings);
                self.say(tr!("Pomodoro alternado", "Pomodoro toggled"), false);
            }
            Action::ClockMode => self.clock = Some(false),
            Action::Copy(t) => {
                self.say(trf!("Copiado: {t}", "Copied: {t}"), false);
                ctx.copy_text(t);
            }
            Action::Password(n) => match crate::win::password(n).map(|p| crate::win::copy_secret(&p)) {
                Some(Ok(())) => self.say(
                    trf!(
                        "Senha de {n} caracteres copiada (fora dos históricos)",
                        "{n}-character password copied (kept out of clipboard histories)"
                    ),
                    false,
                ),
                Some(Err(e)) => self.say(e, true),
                None => self.say(
                    tr!("O Windows não gerou números aleatórios", "Windows did not generate random numbers"),
                    true,
                ),
            },
            Action::Theme(i) => {
                tabs::themes::choose(&mut self.settings, i);
                self.apply_theme(ctx);
                self.mark_settings();
            }
            Action::RandomTheme => {
                let id = tabs::themes::random(&self.settings);
                tabs::themes::choose(&mut self.settings, id);
                self.apply_theme(ctx);
                self.mark_settings();
            }
            Action::Themes => {
                self.themes.open = true;
                return Some(Tab::Settings);
            }
            Action::Shutdown(d) => {
                self.shutdown = Some((Instant::now() + d, d <= Duration::from_secs(60)));
                self.say(
                    trf!("O PC vai desligar em {}", "The PC will shut down in {}", theme::fmt_clock(d.as_secs())),
                    false,
                );
            }
            Action::CancelShutdown => {
                let msg = if self.shutdown.take().is_some() {
                    tr!("Desligamento cancelado", "Shutdown cancelled")
                } else {
                    tr!("Nada agendado", "Nothing scheduled")
                };
                self.say(msg, false);
            }
            Action::Spend(cents, what) => match self.money.spend(cents, what, chrono::Local::now().date_naive()) {
                Ok(()) => self.say(trf!("Gasto lançado: {}", "Expense added: {}", tabs::money::brl(cents)), false),
                Err(e) => self.say(e, true),
            },
            Action::Qr(text) => {
                self.tools.open_qr(text);
                return Some(Tab::Tools);
            }
            Action::LockPc => {
                if !crate::win::lock_pc() {
                    self.say(tr!("O Windows não deixou bloquear o PC", "Windows did not allow locking the PC"), true);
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
                _ if self.game.is_some() => 1,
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
            let theme = self.settings.cover_colors || self.settings.auto_theme == store::AutoTheme::Song;
            home.max(u8::from(theme || self.themes.open))
        });
        self.hw.set_level(if minimized {
            0
        } else if own_hw {
            2
        } else {
            // keep the GPU readout alive for the game-mode HUD
            home.max(u8::from(self.game.is_some()))
        });
        self.periph.set_notify(self.settings.notify_battery && self.game.is_none());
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
        // in a game the sampler sets the pace
        let secs_visible = matches!(tab, Tab::Home | Tab::Focus) && self.game.is_none();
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

        self.track_theme(ctx);
        self.track_game();
        // breaks, goals and low space or battery wait for the game to end; timers, reminders and usage limits do not
        let quiet = self.game.is_some();
        let rest = !quiet && self.focus.break_due(Instant::now(), self.settings.break_every_min, crate::win::idle());
        let done = self.focus.tick(Instant::now(), &self.settings);
        // left for the next frame when a timer needs the banner now
        let mut limit = if done || rest { None } else { self.usage.take_alert() };
        // waits for the banner to be free, so it never replaces another warning
        if self.settings.notify_low && !quiet && limit.is_none() && !done && !rest && self.focus.alert.is_none() {
            limit = self.low.check(&self.snap, Instant::now());
        }
        self.goal = self.roblox.watch(ctx).or(self.goal.take());
        if limit.is_none() && !quiet && !done && !rest && self.focus.alert.is_none() {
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
        if !minimized && self.game.is_none() {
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

        if toggle_cmd || digit.is_some() {
            self.leave_game();
        }

        self.window_chrome(&ctx, ui);
        if crate::scene::konami(&ctx, &mut self.konami) {
            self.egg = Some(Instant::now());
        }
        if let Some(t) = self.egg.map(|e| e.elapsed().as_secs_f32()) {
            if t < crate::scene::EGG_SECS {
                crate::scene::secret(&ctx, ui.max_rect(), &pal, t);
            } else {
                self.egg = None;
            }
        }
        if !self.settings.setup_done {
            self.command.open = false;
            let frame = Frame::new().fill(pal.bg).inner_margin(Margin::same(14));
            if egui::CentralPanel::default()
                .frame(frame)
                .show(ui, |ui| self.setup.show(ui, &pal, &mut self.settings))
                .inner
            {
                self.mark_settings();
            }
            return;
        }
        if self.clock.is_some() || self.game.is_some() {
            self.clock_screen(ui);
            return;
        }

        let nav = self.themes.look(&self.settings).1;
        self.menu(ui, nav, &mut goto, &mut quit);

        let (bar, line) = match pal.look.dock {
            "top" => (egui::Panel::top("status_top"), Frame::new().fill(pal.panel)),
            // a pill apart from the edges
            "float" => (
                egui::Panel::bottom("status"),
                Frame::new().fill(pal.card).corner_radius(12).outer_margin(Margin {
                    left: 14,
                    right: 14,
                    top: 0,
                    bottom: 8,
                }),
            ),
            _ => (egui::Panel::bottom("status"), Frame::new().fill(pal.panel)),
        };
        bar.exact_size(if pal.look.dock == "float" { 32.0 } else { 24.0 })
            .resizable(false)
            .show_separator_line(false)
            .frame(line.inner_margin(Margin::symmetric(14, 3)))
            .show(ui, |ui| {
                ui.horizontal(|ui| match &self.status {
                    Some((msg, _, err)) => {
                        ui.label(RichText::new(msg).small().color(if *err { pal.danger } else { pal.ok }));
                    }
                    None => {
                        let mut parts = vec![match self.notes.open_tasks().count() {
                            0 => tr!("nenhuma tarefa aberta", "no open tasks").to_string(),
                            1 => tr!("1 tarefa aberta", "1 open task").to_string(),
                            n => trf!("{n} tarefas abertas", "{n} open tasks"),
                        }];
                        parts.extend(
                            self.usage
                                .today(chrono::Local::now().date_naive())
                                .map(|t| trf!("uso do PC hoje: {t}", "PC use today: {t}")),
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
            crate::scene::background(ui, ui.max_rect().expand(14.0), &pal);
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
                Tab::Network => self.network.show(ui, &cx),
                Tab::Hacking => self.hacking.show(ui, &cx),
                Tab::Tools => self.tools.show(ui, &cx),
                Tab::Settings if self.themes.open => {
                    let cover = self.cover.and_then(|c| c.1);
                    let c = self.themes.show(ui, &pal, &mut self.settings, cover);
                    (ch.theme, ch.any) = (c.look, c.any);
                }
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
            self.say(
                trf!("Não consegui mudar o início automático: {e}", "Could not change starting with Windows: {e}"),
                true,
            );
        }
        self.themes.open |= ch.themes;
        if let Some(t) = goto {
            if t != Tab::Settings && self.themes.leave() {
                ch.theme = true;
            }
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
                Ok(_) => self.say(tr!("Backup feito", "Backup done"), false),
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
        if ch.setup {
            self.setup.redo = true;
            self.settings.setup_done = false;
        }
        if ch.reset_window {
            self.settings.window_pos = None;
            self.settings.window_size = None;
            self.settings.monitor = None;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(1280.0, 720.0)));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(80.0, 80.0)));
            self.say(tr!("Janela redefinida.", "Window reset."), false);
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
        self.roblox.stop();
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
