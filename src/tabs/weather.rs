//! Clima tab: saved places, current conditions, 24 h strip, 7-day forecast. Data lives in weather.json.

use super::Cx;
use crate::store;
use crate::theme;
use crate::weather::{self, Cmd, Forecast, Kind, Msg, Place};
use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, Color32, Pos2, RichText, Sense, Shape, Stroke, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};

#[derive(Clone, Serialize, Deserialize)]
struct CacheEntry {
    key: String,
    ts: i64,
    fc: Forecast,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherData {
    places: Vec<Place>,
    active: usize,
    cache: Vec<CacheEntry>,
}

pub struct WeatherState {
    data: WeatherData,
    path: PathBuf,
    tx: Sender<Cmd>,
    rx: Receiver<Msg>,
    results: Vec<Place>,
    query: String,
    err: Option<String>,
    online: bool,
    busy: bool,
    dirty: bool,
}

/// "há 5 min" style age.
fn ago(secs: i64) -> String {
    match secs.max(0) {
        s if s < 90 => tr!("agora há pouco", "just now").into(),
        s if s < 3600 => trf!("há {} min", "{} min ago", s / 60),
        s if s < 86400 => trf!("há {} h", "{} h ago", s / 3600),
        s => trf!("há {} d", "{} d ago", s / 86400),
    }
}

impl WeatherState {
    pub fn load(path: PathBuf, ctx: eframe::egui::Context) -> (Self, Option<String>) {
        let l = store::load_or_default::<WeatherData>(&path);
        let (tx, rx) = weather::spawn(ctx);
        let mut s = Self {
            data: l.value,
            path,
            tx,
            rx,
            results: vec![],
            query: String::new(),
            err: None,
            online: true,
            busy: false,
            dirty: false,
        };
        s.data.active = s.data.active.min(s.data.places.len().saturating_sub(1));
        s.refresh();
        (s, l.warning)
    }

    fn place(&self) -> Option<&Place> {
        self.data.places.get(self.data.active)
    }

    fn cached(&self) -> Option<&CacheEntry> {
        let k = self.place()?.key();
        self.data.cache.iter().find(|c| c.key == k)
    }

    fn refresh(&mut self) {
        if let Some(p) = self.place().cloned() {
            self.busy = true;
            let _ = self.tx.send(Cmd::Fetch(p));
        }
    }

    /// Drain worker results (cheap; called every frame).
    pub fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Forecast(key, Ok(fc)) => {
                    let ts = chrono::Utc::now().timestamp();
                    self.data.cache.retain(|c| c.key != key);
                    self.data.cache.push(CacheEntry { key, ts, fc });
                    self.online = true;
                    self.err = None;
                    self.dirty = true;
                }
                Msg::Forecast(_, Err(e)) => {
                    self.online = false;
                    self.err = Some(e);
                }
                Msg::Places(Ok(p)) => {
                    self.err = if p.is_empty() { Some(tr!("nenhum resultado", "no results").into()) } else { None };
                    self.results = p;
                }
                Msg::Places(Err(e)) => self.err = Some(e),
            }
            self.busy = false;
        }
    }

    /// Persist if changed. Returns an error line on failure.
    pub fn flush(&mut self) -> Option<String> {
        if !self.dirty {
            return None;
        }
        match store::save_atomic(&self.path, &self.data) {
            Ok(()) => {
                self.dirty = false;
                None
            }
            Err(e) => {
                self.dirty = false; // don't spam; next change retries
                Some(trf!("Falha ao salvar clima: {e}", "Could not save the weather: {e}"))
            }
        }
    }

    pub fn stop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        let _ = self.flush();
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let mut select = None;
        let mut remove = None;
        let mut add = None;
        let mut search = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            theme::titled_card(ui, &p, tr!("Locais", "Places"), |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (i, pl) in self.data.places.iter().enumerate() {
                        if ui.selectable_label(i == self.data.active, &pl.name).clicked() {
                            select = Some(i);
                        }
                        if i == self.data.active && theme::icon_button(ui, &p, theme::Icon::Trash, true).clicked() {
                            remove = Some(i);
                        }
                    }
                    if self.data.places.is_empty() {
                        theme::caption(
                            ui,
                            &p,
                            tr!(
                                "Nenhum local salvo. Busque uma cidade abaixo.",
                                "No saved places. Search for a city below."
                            ),
                        );
                    }
                });
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text(tr!("Buscar cidade…", "Search for a city…"))
                            .desired_width(220.0),
                    );
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.button(tr!("Buscar", "Search")).clicked() || enter) && !self.query.trim().is_empty() {
                        search = true;
                    }
                    if ui.add_enabled(self.place().is_some(), egui::Button::new(tr!("Atualizar", "Refresh"))).clicked()
                    {
                        self.refresh();
                    }
                    if self.busy {
                        theme::caption(ui, &p, tr!("carregando…", "loading…"));
                    }
                });
                for r in &self.results {
                    ui.horizontal(|ui| {
                        if ui.small_button(tr!("Adicionar", "Add")).clicked() {
                            add = Some(r.clone());
                        }
                        ui.label(format!("{} · {}", r.name, r.country));
                    });
                }
                if let Some(e) = &self.err {
                    ui.label(RichText::new(e).small().color(p.muted));
                }
            });
            ui.add_space(6.0);
            match self.cached() {
                Some(c) => {
                    let (fc, ts) = (c.fc.clone(), c.ts);
                    let name = self.place().map(|x| x.name.clone()).unwrap_or_default();
                    let age = chrono::Utc::now().timestamp() - ts;
                    let badge = if self.online {
                        trf!("atualizado {}", "updated {}", ago(age))
                    } else {
                        trf!("offline · atualizado {}", "offline · updated {}", ago(age))
                    };
                    current(ui, &p, &fc, &name, &badge);
                    ui.add_space(6.0);
                    hourly(ui, &p, &fc);
                    ui.add_space(6.0);
                    daily(ui, &p, &fc);
                }
                None if self.place().is_some() => theme::caption(
                    ui,
                    &p,
                    if self.busy {
                        tr!("Carregando…", "Loading…")
                    } else {
                        tr!("Sem dados ainda.", "No data yet.")
                    },
                ),
                None => {}
            }
        });
        if let Some(i) = select {
            self.data.active = i;
            self.dirty = true;
            self.refresh();
        }
        if let Some(i) = remove {
            self.data.places.remove(i);
            self.data.active = self.data.active.min(self.data.places.len().saturating_sub(1));
            self.dirty = true;
            self.refresh();
        }
        if let Some(pl) = add {
            if !self.data.places.iter().any(|x| x.key() == pl.key()) {
                self.data.places.push(pl);
                self.data.active = self.data.places.len() - 1;
                self.dirty = true;
                self.refresh();
            }
            self.results.clear();
            self.query.clear();
        }
        if search {
            self.busy = true;
            let _ = self.tx.send(Cmd::Search(self.query.clone()));
        }
    }

    /// Compact Home card.
    #[allow(dead_code)] // wired into Home by the integrator
    pub fn weather_card(&self, ui: &mut Ui, p: &theme::Palette) {
        theme::titled_card(ui, p, tr!("Clima", "Weather"), |ui| match (self.cached(), self.place()) {
            (Some(c), Some(pl)) => {
                ui.horizontal(|ui| {
                    let (kind, label) = weather::wmo(c.fc.code, c.fc.is_day);
                    let (rect, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                    draw_weather(ui.painter(), rect.center(), 18.0, kind, p.text, p.card);
                    ui.vertical(|ui| {
                        ui.label(theme::big(format!("{:.0}°", c.fc.temp), 34.0, p.text));
                        theme::caption(ui, p, label);
                    });
                });
                theme::caption(
                    ui,
                    p,
                    format!(
                        "{} · {}{}",
                        pl.name,
                        ago(chrono::Utc::now().timestamp() - c.ts),
                        if self.online { "" } else { " · offline" }
                    ),
                );
            }
            (_, Some(_)) => theme::caption(ui, p, tr!("carregando…", "loading…")),
            _ => theme::caption(ui, p, tr!("adicione um local na aba Clima", "add a place in the Weather tab")),
        });
    }
}

fn current(ui: &mut Ui, p: &theme::Palette, fc: &Forecast, place: &str, badge: &str) {
    theme::titled_card(ui, p, place, |ui| {
        let (kind, label) = weather::wmo(fc.code, fc.is_day);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(84.0, 84.0), Sense::hover());
            draw_weather(ui.painter(), rect.center(), 34.0, kind, p.text, p.card);
            ui.vertical(|ui| {
                ui.label(theme::big(format!("{:.0}°C", fc.temp), 48.0, p.text));
                ui.label(RichText::new(label).color(p.muted));
            });
            ui.add_space(24.0);
            egui::Grid::new("wx_now").num_columns(2).spacing([18.0, 4.0]).show(ui, |ui| {
                let uv = fc.days.first().and_then(|d| d.uv).map_or("--".to_string(), |u| format!("{u:.0}"));
                for (k, v) in [
                    (tr!("Sensação", "Feels like"), format!("{:.0}°C", fc.feels)),
                    (tr!("Umidade", "Humidity"), format!("{:.0}%", fc.humidity)),
                    (tr!("Vento", "Wind"), format!("{:.0} km/h", fc.wind)),
                    (tr!("Precipitação", "Precipitation"), format!("{:.1} mm", fc.precip)),
                    (tr!("UV máx", "Max UV"), uv),
                    (tr!("Nascer / pôr", "Sunrise / sunset"), format!("{} / {}", fc.sunrise, fc.sunset)),
                ] {
                    ui.label(RichText::new(k).small().color(p.muted));
                    ui.label(v);
                    ui.end_row();
                }
            });
        });
        theme::caption(ui, p, badge);
    });
}

fn hourly(ui: &mut Ui, p: &theme::Palette, fc: &Forecast) {
    theme::titled_card(ui, p, tr!("Próximas 24 h", "Next 24 h"), |ui| {
        if fc.hours.len() < 2 {
            theme::caption(ui, p, tr!("sem dados horários", "no hourly data"));
            return;
        }
        let n = fc.hours.len();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), Sense::hover());
        let pt = ui.painter_at(rect);
        let (lo, hi) = fc.hours.iter().fold((f32::MAX, f32::MIN), |(a, b), h| (a.min(h.temp), b.max(h.temp)));
        let span = (hi - lo).max(1.0);
        let step = rect.width() / n as f32;
        let ys = |t: f32| rect.top() + 34.0 + (rect.height() - 70.0) * (1.0 - (t - lo) / span);
        let pts: Vec<Pos2> = fc
            .hours
            .iter()
            .enumerate()
            .map(|(i, h)| Pos2::new(rect.left() + step * (i as f32 + 0.5), ys(h.temp)))
            .collect();
        pt.add(Shape::line(pts.clone(), Stroke::new(1.6, p.text)));
        for (i, (h, pos)) in fc.hours.iter().zip(&pts).enumerate() {
            pt.circle_filled(*pos, 2.0, p.text);
            if i % 2 == 0 {
                pt.text(
                    Pos2::new(pos.x, pos.y - 9.0),
                    egui::Align2::CENTER_BOTTOM,
                    format!("{:.0}°", h.temp),
                    egui::FontId::proportional(11.0),
                    p.text,
                );
                pt.text(
                    Pos2::new(pos.x, rect.bottom() - 2.0),
                    egui::Align2::CENTER_BOTTOM,
                    format!("{}h", h.label),
                    egui::FontId::proportional(11.0),
                    p.muted,
                );
                draw_weather(
                    &pt,
                    Pos2::new(pos.x, rect.bottom() - 28.0),
                    7.0,
                    weather::wmo(h.code, true).0,
                    p.muted,
                    p.card,
                );
            }
        }
    });
}

fn daily(ui: &mut Ui, p: &theme::Palette, fc: &Forecast) {
    theme::titled_card(ui, p, tr!("7 dias", "7 days"), |ui| {
        let lo = fc.days.iter().map(|d| d.min).fold(f32::MAX, f32::min);
        let hi = fc.days.iter().map(|d| d.max).fold(f32::MIN, f32::max);
        let span = (hi - lo).max(1.0);
        for (i, d) in fc.days.iter().enumerate() {
            let name = match NaiveDate::parse_from_str(&d.date, "%Y-%m-%d") {
                Ok(dt) if i == 0 => trf!("Hoje {}", "Today {}", dt.format(tr!("%d/%m", "%b %-d"))),
                Ok(dt) => format!(
                    "{} {}",
                    crate::lang::named(crate::agenda::WD_SHORT[dt.weekday().num_days_from_monday() as usize]),
                    dt.format(tr!("%d/%m", "%b %-d"))
                ),
                Err(_) => d.date.clone(),
            };
            ui.horizontal(|ui| {
                ui.add_sized([90.0, 20.0], egui::Label::new(name));
                let (rect, _) = ui.allocate_exact_size(vec2(26.0, 22.0), Sense::hover());
                draw_weather(ui.painter(), rect.center(), 9.0, weather::wmo(d.code, true).0, p.text, p.card);
                ui.add_sized(
                    [110.0, 20.0],
                    egui::Label::new(RichText::new(weather::wmo(d.code, true).1).small().color(p.muted)),
                );
                ui.label(RichText::new(format!("{:>3.0}°", d.min)).color(p.muted));
                let (r, _) = ui.allocate_exact_size(vec2(120.0, 6.0), Sense::hover());
                ui.painter().rect_filled(r, 3, p.bg);
                let (a, b) = ((d.min - lo) / span, (d.max - lo) / span);
                let bar = egui::Rect::from_min_max(
                    Pos2::new(r.left() + r.width() * a, r.top()),
                    Pos2::new((r.left() + r.width() * b).max(r.left() + r.width() * a + 4.0), r.bottom()),
                );
                ui.painter().rect_filled(bar, 3, p.text);
                ui.label(format!("{:.0}°", d.max));
                if let Some(r) = d.rain_pct {
                    ui.label(RichText::new(format!("{r:.0}%")).small().color(p.muted));
                }
            });
        }
    });
}

/// Monochrome weather glyph centred on `c` within half-size `r`; `bg` is used to carve the moon.
pub fn draw_weather(p: &egui::Painter, c: Pos2, r: f32, kind: Kind, col: Color32, bg: Color32) {
    let s = Stroke::new((r * 0.12).max(1.2), col);
    let pt = |x: f32, y: f32| c + vec2(x * r, y * r);
    let cloud = |dy: f32| {
        p.circle_filled(pt(-0.35, dy + 0.1), r * 0.38, col);
        p.circle_filled(pt(0.15, dy - 0.15), r * 0.48, col);
        p.circle_filled(pt(0.5, dy + 0.15), r * 0.33, col);
        p.rect_filled(egui::Rect::from_min_max(pt(-0.35, dy + 0.1), pt(0.5, dy + 0.48)), 0, col);
        p.circle_filled(pt(-0.35, dy + 0.1), r * 0.38, col);
    };
    match kind {
        Kind::Sun => {
            p.circle_stroke(c, r * 0.42, s);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let d = vec2(a.cos(), a.sin()) * r;
                p.line_segment([c + d * 0.65, c + d * 0.95], s);
            }
        }
        Kind::Moon => {
            p.circle_filled(c, r * 0.7, col);
            p.circle_filled(pt(0.35, -0.25), r * 0.6, bg);
        }
        Kind::Cloud => cloud(-0.05),
        Kind::Fog => {
            for (y, a, b) in [(-0.5, -0.8, 0.8), (-0.1, -0.5, 0.9), (0.3, -0.8, 0.6), (0.7, -0.4, 0.8)] {
                p.line_segment([pt(a, y), pt(b, y)], s);
            }
        }
        Kind::Rain => {
            cloud(-0.35);
            for x in [-0.5, -0.05, 0.4] {
                p.line_segment([pt(x, 0.4), pt(x - 0.18, 0.85)], s);
            }
        }
        Kind::Snow => {
            cloud(-0.35);
            for (x, y) in [(-0.5, 0.55), (0.0, 0.8), (0.5, 0.55)] {
                p.circle_filled(pt(x, y), r * 0.1, col);
            }
        }
        Kind::Storm => {
            cloud(-0.35);
            p.add(Shape::line(vec![pt(0.1, 0.3), pt(-0.15, 0.62), pt(0.12, 0.62), pt(-0.1, 0.95)], s));
        }
    }
}
