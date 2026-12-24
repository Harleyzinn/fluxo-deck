//! Neural tab: live MLP training, TF-Playground style network graph, decision map, curves.
//! Training runs in `nn::worker`; this tab only sends commands and draws the latest snapshot.

use super::Cx;
use crate::nn::data::Dataset;
use crate::nn::net::{Activation, Mlp};
use crate::nn::train::{MAX_HIDDEN_LAYERS, MAX_NEURONS, NnConfig, Optimizer};
use crate::nn::worker::{Cmd, GRID, Snapshot, Worker};
use crate::theme::{self, Palette};
use eframe::egui::{
    self, Align2, Color32, ColorImage, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, pos2, vec2,
};
use egui_plot::{Legend, Line, Plot, PlotPoints};
use std::sync::Arc;

const MAX_PLOT_POINTS: usize = 1200;

pub struct NeuralState {
    worker: Worker,
    /// UI-owned master copy of the config (the snapshot lags a frame or two behind edits)
    pub cfg: NnConfig,
    snap: Arc<Snapshot>,
    show_test: bool,
    tex: Option<TextureHandle>,
    tex_grid_id: u64,
    probe: [f64; 2],
}

impl NeuralState {
    pub fn new(ctx: &egui::Context, mut cfg: NnConfig) -> Self {
        cfg.sanitize();
        let worker = Worker::start(ctx.clone(), cfg.clone());
        let snap = worker.latest();
        Self { worker, cfg, snap, show_test: true, tex: None, tex_grid_id: 0, probe: [0.0, 0.0] }
    }

    /// Per frame: pull the newest snapshot and tell the worker how often the view repaints
    /// (0 = not on screen, worker sleeps).
    pub fn sync(&mut self, visible_ms: u64) {
        self.worker.set_visible(visible_ms);
        self.snap = self.worker.latest();
    }

    pub fn stop(&mut self) {
        self.worker.stop();
    }

    pub fn state_label(&self) -> &'static str {
        if self.snap.playing {
            tr!("treinando…", "training…")
        } else if self.snap.converged {
            tr!("convergiu", "converged")
        } else {
            tr!("pausado", "paused")
        }
    }

    /// Rebuild the decision-map texture only when the worker published a new grid.
    pub fn refresh_texture(&mut self, ctx: &egui::Context) {
        if self.tex.is_some() && self.tex_grid_id == self.snap.grid_id {
            return;
        }
        let px: Vec<Color32> = self.snap.grid.iter().map(|&p| theme::diverging(f64::from(2.0 * p - 1.0))).collect();
        let img = ColorImage::new([GRID, GRID], px);
        match &mut self.tex {
            Some(t) => t.set(img, TextureOptions::LINEAR),
            None => self.tex = Some(ctx.load_texture("nn_boundary", img, TextureOptions::LINEAR)),
        }
        self.tex_grid_id = self.snap.grid_id;
    }

    pub fn summary(&self) -> String {
        let m = &self.snap.last;
        trf!(
            "época {} · loss {:.3} · acc {:.0}%",
            "epoch {} · loss {:.3} · acc {:.0}%",
            self.snap.epoch,
            m.test_loss,
            m.test_acc * 100.0
        )
    }

    /// Paint decision map + data points into `rect`. Returns hovered data coords.
    pub fn paint_map(&self, ui: &mut Ui, rect: Rect, p: &Palette, points: bool) -> Option<[f64; 2]> {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6, p.bg);
        if let Some(t) = &self.tex {
            painter.image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        let to_screen = |x: f64, y: f64| {
            pos2(
                rect.left() + ((x as f32 + 1.0) / 2.0) * rect.width(),
                rect.bottom() - ((y as f32 + 1.0) / 2.0) * rect.height(),
            )
        };
        if points {
            let r = (rect.width() / 70.0).clamp(1.8, 4.0);
            // class 1 = white dot, class 0 = black dot; train rings contrast, test rings are grey
            let pt_color = |l: f64| if l >= 0.5 { Color32::WHITE } else { Color32::BLACK };
            for s in &self.snap.train {
                let ring = if s.label >= 0.5 { Color32::BLACK } else { Color32::WHITE };
                painter.circle(to_screen(s.x, s.y), r, pt_color(s.label), Stroke::new(1.2, ring));
            }
            if self.show_test {
                for s in &self.snap.test {
                    painter.circle(
                        to_screen(s.x, s.y),
                        r,
                        pt_color(s.label),
                        Stroke::new(2.0, Color32::from_gray(0x8A)),
                    );
                }
            }
        }
        painter.rect_stroke(rect, 6, Stroke::new(1.0, p.border), StrokeKind::Inside);
        let hover = ui.input(|i| i.pointer.hover_pos()).filter(|h| rect.contains(*h));
        hover.map(|h| {
            let x = ((h.x - rect.left()) / rect.width()) as f64 * 2.0 - 1.0;
            let y = ((rect.bottom() - h.y) / rect.height()) as f64 * 2.0 - 1.0;
            painter.circle_stroke(h, 5.0, Stroke::new(1.5, p.text));
            [x, y]
        })
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) -> Option<NnConfig> {
        let p = cx.pal;
        self.refresh_texture(ui.ctx());
        let mut new_cfg = None;
        let avail = ui.available_size();
        let down = egui::Layout::top_down(egui::Align::Min);
        if avail.x >= 820.0 {
            // wide: fixed 320px controls column (own scroll) + main area with the rest
            let gap = ui.spacing().item_spacing.x;
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(320.0, avail.y), down, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("nn_controls").show(ui, |ui| {
                        new_cfg = self.controls(ui, &p);
                    });
                });
                ui.allocate_ui_with_layout(vec2((avail.x - 320.0 - gap).max(300.0), avail.y), down, |ui| {
                    self.main_area(ui, &p);
                });
            });
        } else {
            // narrow: everything stacked in one scroll area
            egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("nn_stack").show(ui, |ui| {
                let w = ui.available_width();
                new_cfg = self.controls(ui, &p);
                ui.add_space(6.0);
                ui.allocate_ui_with_layout(vec2(w, 760.0), down, |ui| self.main_area(ui, &p));
            });
        }
        new_cfg
    }

    // ------------------------------------------------------------------ controls

    fn controls(&mut self, ui: &mut Ui, p: &Palette) -> Option<NnConfig> {
        let mut cfg = self.cfg.clone();
        // explicit slider track width: leave room for the label and the value box
        ui.spacing_mut().slider_width = (ui.available_width() - 190.0).clamp(60.0, 200.0);
        let mut regenerate = false;
        theme::titled_card(ui, p, tr!("Treino", "Training"), |ui| {
            ui.horizontal(|ui| {
                let playing = self.snap.playing;
                let label = if playing { tr!("Pausar", "Pause") } else { tr!("Treinar", "Train") };
                if ui.add(egui::Button::new(label).fill(p.accent.gamma_multiply(0.3))).clicked() {
                    self.worker.send(Cmd::Play(!playing));
                }
                if ui.button(tr!("Passo", "Step")).clicked() {
                    self.worker.send(Cmd::Step);
                }
                if ui.button("Reset").clicked() {
                    self.worker.send(Cmd::Reset);
                }
            });
            ui.add(
                egui::Slider::new(&mut cfg.speed, 1..=100).text(tr!("passos/frame", "steps/frame")).logarithmic(true),
            );
            theme::caption(ui, p, self.state_label());
        });
        ui.add_space(4.0);
        theme::titled_card(ui, p, tr!("Dados", "Data"), |ui| {
            ui.horizontal_wrapped(|ui| {
                for d in Dataset::ALL {
                    ui.selectable_value(&mut cfg.dataset, d, d.label());
                }
            });
            ui.add(egui::Slider::new(&mut cfg.noise, 0.0..=0.5).text(tr!("ruído", "noise")));
            ui.add(egui::Slider::new(&mut cfg.samples, 50..=600).text(tr!("amostras", "samples")));
            ui.horizontal(|ui| {
                if ui.button(tr!("Gerar de novo", "Generate again")).clicked() {
                    regenerate = true;
                }
                theme::caption(ui, p, trf!("semente {}", "seed {}", cfg.seed));
            });
            ui.checkbox(&mut self.show_test, tr!("mostrar pontos de teste", "show test points"));
        });
        ui.add_space(4.0);
        theme::titled_card(ui, p, tr!("Rede", "Network"), |ui| {
            ui.horizontal(|ui| {
                ui.label(trf!("Camadas ocultas: {}", "Hidden layers: {}", cfg.hidden.len()));
                if ui.add_enabled(!cfg.hidden.is_empty(), egui::Button::new("-").small()).clicked() {
                    cfg.hidden.pop();
                }
                if ui.add_enabled(cfg.hidden.len() < MAX_HIDDEN_LAYERS, egui::Button::new("+").small()).clicked() {
                    cfg.hidden.push(cfg.hidden.last().copied().unwrap_or(4));
                }
            });
            for (i, h) in cfg.hidden.iter_mut().enumerate() {
                ui.add(egui::Slider::new(h, 1..=MAX_NEURONS).text(trf!("camada {}", "layer {}", i + 1)));
            }
            egui::ComboBox::from_label(tr!("ativação", "activation")).selected_text(cfg.activation.label()).show_ui(
                ui,
                |ui| {
                    for a in Activation::ALL {
                        ui.selectable_value(&mut cfg.activation, a, a.label());
                    }
                },
            );
        });
        ui.add_space(4.0);
        theme::titled_card(ui, p, tr!("Otimização", "Optimization"), |ui| {
            egui::ComboBox::from_label(tr!("otimizador", "optimizer")).selected_text(cfg.optimizer.label()).show_ui(
                ui,
                |ui| {
                    for o in Optimizer::ALL {
                        ui.selectable_value(&mut cfg.optimizer, o, o.label());
                    }
                },
            );
            ui.add(egui::Slider::new(&mut cfg.lr, 0.0005..=1.0).logarithmic(true).text("learning rate"));
            ui.add(egui::Slider::new(&mut cfg.batch, 1..=100).text("batch"));
            ui.add(egui::Slider::new(&mut cfg.l2, 0.0..=0.05).text("L2"));
        });

        if regenerate {
            cfg.seed = cfg.seed.wrapping_add(1);
        }
        if cfg != self.cfg {
            cfg.sanitize();
            self.worker.send(Cmd::SetCfg(cfg.clone()));
            self.cfg = cfg.clone();
            return Some(cfg);
        }
        None
    }

    // ------------------------------------------------------------------ main area

    fn main_area(&mut self, ui: &mut Ui, p: &Palette) {
        let w = ui.available_width();
        let h = ui.available_height();
        let gap = ui.spacing().item_spacing.x;
        let top_h = (h * 0.58).clamp(240.0, 560.0).min(h - 120.0).max(180.0);
        let side = top_h.min(w * 0.42);
        let graph_w = (w - side - gap).max(150.0);
        let frame_pad = 30.0; // 2*14 margin + stroke

        // stats strip
        let snap = self.snap.clone();
        let (m, tr) = (snap.last, &*snap);
        theme::card(ui, p, |ui| {
            ui.set_width(w - frame_pad);
            ui.horizontal_wrapped(|ui| {
                stat(ui, p, tr!("ÉPOCA", "EPOCH"), tr.epoch.to_string(), p.text);
                stat(ui, p, tr!("PASSOS", "STEPS"), tr.steps.to_string(), p.text);
                stat(ui, p, tr!("LOSS TREINO", "TRAIN LOSS"), format!("{:.4}", m.train_loss), p.accent);
                stat(ui, p, tr!("LOSS TESTE", "TEST LOSS"), format!("{:.4}", m.test_loss), p.muted);
                stat(ui, p, tr!("ACC TREINO", "TRAIN ACC"), format!("{:.1}%", m.train_acc * 100.0), p.accent);
                stat(ui, p, tr!("ACC TESTE", "TEST ACC"), format!("{:.1}%", m.test_acc * 100.0), p.muted);
                stat(ui, p, tr!("PARÂMETROS", "PARAMETERS"), tr.net.params.len().to_string(), p.muted);
            });
            if let Some(s) = &tr.error {
                ui.label(RichText::new(s).color(p.danger));
            }
        });

        let mut hover_probe = None;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(graph_w, top_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                theme::card(ui, p, |ui| {
                    let size = vec2(graph_w - frame_pad, top_h - frame_pad - 4.0);
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
                    if let Some(t) = paint_net(ui, rect, p, &tr.net, self.probe) {
                        resp.on_hover_text_at_pointer(t);
                    }
                });
            });
            ui.allocate_ui_with_layout(vec2(side, top_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                theme::card(ui, p, |ui| {
                    let s = (side - frame_pad).min(top_h - frame_pad - 4.0).max(100.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(s, s), Sense::hover());
                    hover_probe = self.paint_map(ui, rect, p, true);
                });
            });
        });
        if let Some(pr) = hover_probe {
            self.probe = pr;
        }

        // curves
        let plots_h = (ui.available_height() - frame_pad - 24.0).max(80.0);
        ui.columns(2, |cols| {
            let hist = |f: fn(&crate::nn::train::Metrics) -> f32| -> Vec<[f64; 2]> {
                let n = tr.hist.len();
                let step = (n / MAX_PLOT_POINTS).max(1);
                tr.hist
                    .iter()
                    .enumerate()
                    .step_by(step)
                    .map(|(i, m)| [(tr.hist_start + i as u64) as f64, f64::from(f(m))])
                    .collect()
            };
            theme::titled_card(&mut cols[0], p, "Loss", |ui| {
                curves(ui, "nn_loss", plots_h, p, hist(|m| m.train_loss), hist(|m| m.test_loss), None);
            });
            theme::titled_card(&mut cols[1], p, tr!("Acurácia", "Accuracy"), |ui| {
                curves(ui, "nn_acc", plots_h, p, hist(|m| m.train_acc), hist(|m| m.test_acc), Some((0.0, 1.0)));
            });
        });
    }
}

fn stat(ui: &mut Ui, p: &Palette, label: &str, value: String, color: Color32) {
    ui.vertical(|ui| {
        theme::caption(ui, p, label);
        ui.label(theme::big(value, 20.0, color));
    });
    ui.add_space(8.0);
}

fn curves(
    ui: &mut Ui,
    id: &str,
    h: f32,
    p: &Palette,
    train: Vec<[f64; 2]>,
    test: Vec<[f64; 2]>,
    y: Option<(f64, f64)>,
) {
    let mut plot = Plot::new(id.to_string())
        .height(h)
        .allow_zoom(false)
        .allow_drag(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .legend(Legend::default());
    match y {
        Some((lo, hi)) => plot = plot.include_y(lo).include_y(hi),
        None => plot = plot.include_y(0.0),
    }
    let (c1, c2) = (p.accent, p.muted);
    plot.show(ui, |pu| {
        pu.line(Line::new(tr!("treino", "train"), PlotPoints::from_iter(train)).color(c1).width(2.0));
        pu.line(Line::new(tr!("teste", "test"), PlotPoints::from_iter(test)).color(c2).width(2.0));
    });
}

// ---------------------------------------------------------------------- network graph

fn dist_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 < 1e-6 {
        return (p - a).length();
    }
    let t = (((p - a).dot(ab)) / len2).clamp(0.0, 1.0);
    (p - (a + ab * t)).length()
}

/// Draw the network; returns hover text for the edge under the pointer, if any.
fn paint_net(ui: &mut Ui, rect: Rect, p: &Palette, net: &Mlp, probe: [f64; 2]) -> Option<String> {
    let painter = ui.painter_at(rect);
    let mut cache = net.new_cache();
    net.forward(probe[0], probe[1], &mut cache);

    let ncols = net.sizes.len();
    let max_k = net.sizes.iter().copied().max().unwrap_or(1) as f32;
    let (pad_x, pad_top, pad_bot) = (34.0, 22.0, 10.0);
    let inner = Rect::from_min_max(
        pos2(rect.left() + pad_x, rect.top() + pad_top),
        pos2(rect.right() - pad_x, rect.bottom() - pad_bot),
    );
    let col_gap = if ncols > 1 { inner.width() / (ncols - 1) as f32 } else { inner.width() };
    let row_gap = inner.height() / max_k;
    let radius = (col_gap.min(row_gap) * 0.32).clamp(7.0, 17.0);
    let pos = |c: usize, i: usize| {
        let k = net.sizes[c] as f32;
        let y = inner.center().y + (i as f32 + 0.5 - k / 2.0) * row_gap;
        pos2(inner.left() + col_gap * c as f32, y)
    };

    // layer captions
    for c in 0..ncols {
        let t = if c == 0 {
            tr!("entrada", "input").to_string()
        } else if c == ncols - 1 {
            tr!("saída", "output").to_string()
        } else {
            trf!("oculta {c}", "hidden {c}")
        };
        painter.text(
            pos2(inner.left() + col_gap * c as f32, rect.top() + 8.0),
            Align2::CENTER_CENTER,
            t,
            FontId::proportional(11.0),
            p.muted,
        );
    }

    // edges
    let hover = ui.input(|i| i.pointer.hover_pos()).filter(|h| rect.contains(*h));
    let mut best: Option<(f32, usize, usize, usize)> = None;
    for l in 0..net.layers() {
        for j in 0..net.sizes[l + 1] {
            for i in 0..net.sizes[l] {
                let w = net.weight(l, j, i);
                let (a, b) = (pos(l, i), pos(l + 1, j));
                let col = if w < 0.0 { p.muted } else { p.text };
                let width = 0.5 + (w.abs().min(4.0) as f32) * 1.6;
                painter.line_segment([a, b], Stroke::new(width, col.gamma_multiply(0.72)));
                if let Some(h) = hover {
                    let d = dist_to_segment(h, a, b);
                    if d < 5.0 && best.is_none_or(|x| d < x.0) {
                        best = Some((d, l, j, i));
                    }
                }
            }
        }
    }
    let mut tip = None;
    if let Some((_, l, j, i)) = best {
        let w = net.weight(l, j, i);
        painter.line_segment([pos(l, i), pos(l + 1, j)], Stroke::new(3.0, p.text));
        tip = Some(trf!("peso {w:+.4}", "weight {w:+.4}"));
    }

    // nodes, coloured by activation at the probe point
    for c in 0..ncols {
        #[allow(clippy::needless_range_loop)]
        for i in 0..net.sizes[c] {
            let a = cache.a[c][i];
            let v = if c == 0 {
                a
            } else if c == ncols - 1 || net.act == Activation::Sigmoid {
                2.0 * a - 1.0
            } else {
                a
            };
            let center = pos(c, i);
            let fill = theme::diverging(v);
            let tc = theme::ink(fill);
            painter.circle_filled(center, radius, fill);
            let ring = if c == 0 { p.muted } else { theme::diverging(net.bias(c - 1, i) / 2.0) };
            painter.circle_stroke(center, radius, Stroke::new(2.0, ring));
            if c == 0 {
                painter.text(
                    center,
                    Align2::CENTER_CENTER,
                    if i == 0 { "x" } else { "y" },
                    FontId::proportional(12.0),
                    tc,
                );
            } else if c == ncols - 1 {
                painter.text(
                    center,
                    Align2::CENTER_CENTER,
                    format!("{:.0}%", a * 100.0),
                    FontId::proportional(10.0),
                    tc,
                );
                painter.text(
                    center + vec2(0.0, radius + 10.0),
                    Align2::CENTER_CENTER,
                    tr!("P(branco)", "P(white)"),
                    FontId::proportional(10.0),
                    p.muted,
                );
            }
        }
    }
    painter.text(
        pos2(rect.left() + 4.0, rect.bottom() - 2.0),
        Align2::LEFT_BOTTOM,
        tr!(
            "cor da aresta: sinal · espessura: |peso| · nós: ativação sob o mouse no mapa",
            "edge color: sign · thickness: |weight| · nodes: activation under the mouse on the map"
        ),
        FontId::proportional(10.0),
        p.muted,
    );
    tip
}
