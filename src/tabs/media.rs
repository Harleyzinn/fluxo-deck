//! "Mídia" tab: now playing (SMTC), transport, seek bar, artwork (grey on the black and white theme), master volume and per-app mixer.

use super::Cx;
use crate::media::{MediaSnap, MediaWorker, Track, seek_target};
use crate::theme::{self, Palette};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, ColorImage, Rect, RichText, Sense, Shape, Stroke, TextureHandle, TextureOptions, Ui, vec2,
};

/// Room to the right of a volume slider for the percentage and the mute button.
const VOLUME_TAIL: f32 = 130.0;

pub struct MediaState {
    worker: MediaWorker,
    tex: Option<((u64, bool), TextureHandle)>,
    vol: f32,
    vol_drag: bool,
    /// mixer slider being moved: (app, value, last change); shown until the worker catches up
    app_drag: Option<(String, f32, Instant)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Glyph {
    Prev,
    Play,
    Pause,
    Next,
}

impl MediaState {
    pub fn new(ctx: &egui::Context) -> Self {
        Self { worker: MediaWorker::start(ctx.clone()), tex: None, vol: 0.0, vol_drag: false, app_drag: None }
    }

    pub fn set_level(&self, v: u8) {
        self.worker.set_level(v);
    }

    /// (title and artist, cover id, cover pixels) of what is playing.
    pub fn playing(&self) -> (Option<String>, Option<std::sync::Arc<crate::media::Thumb>>) {
        let snap = self.worker.latest();
        (snap.track.as_ref().map(|t| format!("{}\n{}", t.title, t.artist)), snap.thumb.clone())
    }

    fn texture(&mut self, ui: &Ui, snap: &MediaSnap, mono: bool) -> Option<egui::TextureId> {
        let t = snap.thumb.as_ref()?;
        if self.tex.as_ref().is_none_or(|(id, _)| *id != (t.id, mono)) {
            let img = if mono {
                let grey =
                    |c: &[u8]| ((u32::from(c[0]) * 299 + u32::from(c[1]) * 587 + u32::from(c[2]) * 114) / 1000) as u8;
                ColorImage::from_gray(t.size, &t.rgba.as_chunks::<4>().0.iter().map(|c| grey(c)).collect::<Vec<_>>())
            } else {
                ColorImage::from_rgba_unmultiplied(t.size, &t.rgba)
            };
            self.tex = Some(((t.id, mono), ui.ctx().load_texture("media_thumb", img, TextureOptions::LINEAR)));
        }
        self.tex.as_ref().map(|(_, h)| h.id())
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let snap = self.worker.latest();
        if !snap.ready {
            theme::card(ui, &p, |ui| ui.label(RichText::new(tr!("Carregando...", "Loading...")).color(p.muted)));
            return;
        }
        let tex = self.texture(ui, &snap, p.mono);
        theme::titled_card(ui, &p, tr!("Tocando agora", "Now playing"), |ui| {
            if let Some(e) = &snap.error {
                theme::caption(ui, &p, trf!("Indisponível: {e}", "Unavailable: {e}"));
            }
            match &snap.track {
                None => {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(tr!("Nada tocando", "Nothing playing")).size(20.0).color(p.muted))
                    });
                    ui.add_space(24.0);
                }
                Some(t) => {
                    ui.horizontal(|ui| {
                        art(ui, &p, tex, 150.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&t.title).size(24.0).strong());
                            ui.label(RichText::new(&t.artist).size(16.0).color(p.text));
                            if !t.album.is_empty() {
                                theme::caption(ui, &p, &t.album);
                            }
                            if !t.app.is_empty() {
                                theme::caption(ui, &p, format!("via {}", t.app));
                            }
                        });
                    });
                    ui.add_space(8.0);
                    self.progress(ui, &p, t);
                    ui.add_space(4.0);
                    self.transport(ui, &p, t);
                }
            }
        });
        ui.add_space(6.0);
        theme::titled_card(ui, &p, "Volume", |ui| match snap.volume {
            None => theme::caption(ui, &p, tr!("Sem dispositivo de áudio.", "No audio device.")),
            Some((v, muted)) => {
                ui.set_min_width(ui.available_width());
                let mut x = if self.vol_drag { self.vol } else { v * 100.0 };
                ui.horizontal(|ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - VOLUME_TAIL).max(100.0);
                    let r = ui.add(egui::Slider::new(&mut x, 0.0..=100.0).show_value(false));
                    self.vol_drag = r.is_pointer_button_down_on();
                    if r.changed() {
                        self.worker.set_volume(x / 100.0);
                    }
                    ui.add_sized([46.0, 22.0], egui::Label::new(theme::big(format!("{x:.0}%"), 16.0, p.text)));
                    if ui.selectable_label(muted, tr!("Mudo", "Mute")).clicked() {
                        self.worker.set_mute(!muted);
                    }
                });
                self.vol = x;
            }
        });
        ui.add_space(6.0);
        self.mixer(ui, &p, &snap);
        // the worker repaints at ~1 Hz while this tab is visible; the bar advances by extrapolation
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }

    fn mixer(&mut self, ui: &mut Ui, p: &Palette, snap: &MediaSnap) {
        if self.app_drag.as_ref().is_some_and(|d| d.2.elapsed() > Duration::from_millis(1200)) {
            self.app_drag = None;
        }
        theme::titled_card(ui, p, tr!("Volume por aplicativo", "Volume by app"), |ui| {
            if snap.apps.is_empty() {
                theme::caption(ui, p, tr!("Nenhum aplicativo usando o som agora.", "No app is using sound now."));
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                for a in &snap.apps {
                    ui.horizontal(|ui| {
                        let name = RichText::new(&a.label).color(if a.muted { p.muted } else { p.text });
                        ui.allocate_ui_with_layout(
                            vec2(150.0, 22.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_min_width(150.0);
                                ui.add(egui::Label::new(name).truncate()).on_hover_text(&a.name);
                            },
                        );
                        let held = self.app_drag.as_ref().filter(|d| d.0 == a.name).map(|d| d.1);
                        let mut x = held.unwrap_or(a.vol * 100.0);
                        ui.spacing_mut().slider_width = (ui.available_width() - VOLUME_TAIL).max(100.0);
                        let r = ui.add(egui::Slider::new(&mut x, 0.0..=100.0).show_value(false));
                        if r.changed() || (r.is_pointer_button_down_on() && held.is_some()) {
                            if r.changed() {
                                self.worker.set_app_volume(&a.name, x / 100.0);
                            }
                            self.app_drag = Some((a.name.clone(), x, Instant::now()));
                        }
                        ui.add_sized([46.0, 22.0], egui::Label::new(theme::big(format!("{x:.0}%"), 16.0, p.text)));
                        if ui.selectable_label(a.muted, tr!("Mudo", "Mute")).clicked() {
                            self.worker.set_app_mute(&a.name, !a.muted);
                        }
                    });
                }
            });
        });
    }

    fn progress(&self, ui: &mut Ui, p: &Palette, t: &Track) {
        let pos = t.position();
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::click());
        let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), 6.0));
        ui.painter().rect_filled(bar, 3, p.bg);
        if t.dur_ms > 0 {
            let f = (pos as f32 / t.dur_ms as f32).clamp(0.0, 1.0);
            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * f, 6.0)), 3, p.text);
            if resp.clicked()
                && let Some(c) = resp.interact_pointer_pos()
            {
                self.worker.seek(seek_target((c.x - rect.left()) / rect.width(), t.dur_ms));
            }
        }
        ui.horizontal(|ui| {
            theme::caption(ui, p, theme::fmt_clock(pos / 1000));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if t.dur_ms > 0 {
                    theme::caption(ui, p, theme::fmt_clock(t.dur_ms / 1000));
                }
            });
        });
    }

    fn transport(&self, ui: &mut Ui, p: &Palette, t: &Track) {
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - 3.0 * 44.0 - 2.0 * ui.spacing().item_spacing.x) / 2.0).max(0.0));
            if glyph_button(ui, p, Glyph::Prev).clicked() {
                self.worker.prev();
            }
            if glyph_button(ui, p, if t.playing { Glyph::Pause } else { Glyph::Play }).clicked() {
                self.worker.play_pause();
            }
            if glyph_button(ui, p, Glyph::Next).clicked() {
                self.worker.next();
            }
        });
    }

    /// Compact Home card (~1 grid cell).
    #[allow(dead_code)] // wired into Home by the integrator
    pub fn home_card(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let snap = self.worker.latest();
        theme::titled_card(ui, &p, tr!("Mídia", "Media"), |ui| match &snap.track {
            None => {
                ui.label(RichText::new(tr!("Nada tocando", "Nothing playing")).color(p.muted));
            }
            Some(t) => {
                ui.label(RichText::new(&t.title).strong());
                theme::caption(ui, &p, &t.artist);
                let f = if t.dur_ms > 0 { t.position() as f32 / t.dur_ms as f32 } else { 0.0 };
                theme::hbar(ui, &p, f, p.text, 4.0);
                ui.horizontal(|ui| {
                    let (a, b) = (glyph_button(ui, &p, Glyph::Prev), glyph_button(ui, &p, Glyph::Next));
                    if a.clicked() {
                        self.worker.prev();
                    }
                    if b.clicked() {
                        self.worker.next();
                    }
                });
            }
        });
    }
}

/// Artwork or an empty frame with a play mark.
fn art(ui: &mut Ui, p: &Palette, tex: Option<egui::TextureId>, side: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    match tex {
        Some(id) => {
            let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(id, rect, uv, Color32::WHITE);
        }
        None => {
            ui.painter().rect_stroke(rect, 8, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            theme::draw_icon(ui.painter(), rect.center(), side * 0.2, theme::Icon::Play, p.border);
        }
    }
}

fn glyph_button(ui: &mut Ui, p: &Palette, g: Glyph) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(44.0, 36.0), Sense::click());
    let bg = if resp.hovered() { p.border } else { p.panel };
    ui.painter().rect_filled(rect, 8, bg);
    ui.painter().rect_stroke(rect, 8, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    let (c, r) = (rect.center(), 7.0);
    let col = p.text;
    let tri = |x0: f32, dir: f32| {
        Shape::convex_polygon(
            vec![c + vec2(x0 * r, -r), c + vec2(x0 * r + dir * 1.4 * r, 0.0), c + vec2(x0 * r, r)],
            col,
            Stroke::NONE,
        )
    };
    let painter = ui.painter();
    match g {
        Glyph::Play => {
            painter.add(tri(-0.6, 1.0));
        }
        Glyph::Pause => {
            for x in [-0.9, 0.2] {
                painter.rect_filled(Rect::from_min_size(c + vec2(x * r, -r), vec2(0.7 * r, 2.0 * r)), 1, col);
            }
        }
        Glyph::Next => {
            painter.add(tri(-1.1, 1.0));
            painter.rect_filled(Rect::from_min_size(c + vec2(0.5 * r, -r), vec2(0.4 * r, 2.0 * r)), 0, col);
        }
        Glyph::Prev => {
            painter.add(tri(1.1, -1.0));
            painter.rect_filled(Rect::from_min_size(c + vec2(-0.9 * r, -r), vec2(0.4 * r, 2.0 * r)), 0, col);
        }
    }
    resp
}
