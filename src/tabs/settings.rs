//! Settings tab: theme, scale, window behaviour, refresh interval, pomodoro lengths.

use super::Cx;
use crate::store::Settings;
use crate::theme::{self, ACCENTS, Palette, THEMES};
use eframe::egui::{self, RichText, Sense, Stroke, Ui, vec2};

#[derive(Default, Debug, Clone, Copy)]
pub struct Changes {
    pub theme: bool,
    pub window: bool,
    pub scale: bool,
    pub refresh: bool,
    pub reset_window: bool,
    pub autostart: bool,
    /// anything at all changed (needs saving)
    pub any: bool,
}

/// Miniature of a theme: its background, a card, two text lines and the accent.
fn theme_swatch(ui: &mut Ui, p: &Palette, look: &Palette, name: &str, sel: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(112.0, 74.0), Sense::click());
    let pt = ui.painter();
    let mini = egui::Rect::from_min_size(rect.min, vec2(rect.width(), 52.0));
    pt.rect_filled(mini, 8, look.bg);
    let card = mini.shrink2(vec2(10.0, 9.0));
    pt.rect(card, 5, look.card, Stroke::new(1.0, look.border), egui::StrokeKind::Inside);
    let line = |x: f32, y: f32, w: f32, col| {
        pt.rect_filled(egui::Rect::from_min_size(card.min + vec2(x, y), vec2(w, 4.0)), 2, col);
    };
    line(8.0, 8.0, 44.0, look.text);
    line(8.0, 16.0, 30.0, look.muted);
    line(8.0, 25.0, 60.0, look.accent);
    let (w, col) = if sel {
        (2.0, p.accent)
    } else if resp.hovered() {
        (1.0, p.text)
    } else {
        (1.0, p.border)
    };
    pt.rect_stroke(mini, 8, Stroke::new(w, col), egui::StrokeKind::Inside);
    pt.text(
        egui::pos2(rect.center().x, rect.bottom()),
        egui::Align2::CENTER_BOTTOM,
        name,
        egui::FontId::proportional(12.0),
        if sel { p.text } else { p.muted },
    );
    resp.clicked()
}

pub fn show(
    ui: &mut Ui,
    cx: &Cx,
    s: &mut Settings,
    scale_draft: &mut f32,
    data_dir: &str,
    upd: &mut crate::update::Updater,
    autostart: &mut bool,
) -> Changes {
    let p = cx.pal;
    let mut ch = Changes::default();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            theme::titled_card(ui, &p, "Aparência", |ui| {
                ui.label("Tema");
                ui.horizontal_wrapped(|ui| {
                    for (i, t) in THEMES.iter().enumerate() {
                        let look = Palette::new(&Settings { theme: i, accent: 0, ..Settings::default() });
                        if theme_swatch(ui, &p, &look, t.name, s.theme == i) && s.theme != i {
                            s.theme = i;
                            ch.theme = true;
                        }
                    }
                });
                ui.label("Cor de destaque");
                ui.horizontal_wrapped(|ui| {
                    for (i, (name, _)) in ACCENTS.iter().enumerate() {
                        let col = Palette::new(&Settings { theme: s.theme, accent: i, ..Settings::default() }).accent;
                        let sel = s.accent == i;
                        let text = RichText::new(*name).color(if sel { theme::ink(col) } else { col });
                        let b = egui::Button::new(text).fill(if sel { col } else { p.card });
                        if ui.add(b).clicked() && !sel {
                            s.accent = i;
                            ch.theme = true;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Escala da UI");
                    let r = ui.add(egui::Slider::new(scale_draft, 0.7..=2.0).fixed_decimals(2));
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        s.ui_scale = *scale_draft;
                        ch.scale = true;
                    }
                });
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, "Janela", |ui| {
                let mut mon = s.monitor.map_or(0, |m| m + 1);
                egui::ComboBox::from_label("Tela cheia (sem bordas) no monitor")
                    .selected_text(match s.monitor {
                        None => "desligado".to_string(),
                        Some(m) => format!("monitor {m}"),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut mon, 0, "desligado");
                        for m in 0..4 {
                            ui.selectable_value(&mut mon, m + 1, format!("monitor {m}"));
                        }
                    });
                let new_mon = if mon == 0 { None } else { Some(mon - 1) };
                if new_mon != s.monitor {
                    s.monitor = new_mon;
                    ch.window = true;
                }
                ch.window |= ui.checkbox(&mut s.always_on_top, "Sempre no topo").changed();
                ch.any |= ui.checkbox(&mut s.start_maximized, "Iniciar maximizado").changed();
                ch.autostart = ui.checkbox(autostart, "Iniciar com o Windows").changed();
                ui.horizontal(|ui| {
                    ui.label("Modo relógio após");
                    ch.any |= ui
                        .add(egui::DragValue::new(&mut s.clock_after_min).range(0..=120).custom_formatter(|v, _| {
                            if v < 1.0 { "nunca".into() } else { format!("{v:.0} min parado") }
                        }))
                        .changed();
                });
                if ui.button("Redefinir posição/tamanho").clicked() {
                    ch.reset_window = true;
                }
                theme::caption(ui, &p, "F11 alterna tela cheia · Esc sai da tela cheia");
                theme::caption(ui, &p, "Posição e tamanho da janela são lembrados ao fechar.");
            });

            ui.add_space(4.0);
            theme::titled_card(ui, &p, "Cartões da Home", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (key, label) in super::home::CARDS {
                        let on = !s.home_hidden.iter().any(|h| h == key);
                        if ui.selectable_label(on, label).clicked() {
                            if on {
                                s.home_hidden.push(key.into());
                            } else {
                                s.home_hidden.retain(|h| h != key);
                            }
                            ch.any = true;
                        }
                    }
                });
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, "Atalhos do teclado", |ui| {
                for (k, what) in [
                    ("Ctrl+K", "busca, contas, unidades, timer, tarefas, senha e temas"),
                    ("Ctrl+1 a 9", "vai direto para a aba"),
                    ("F10", "modo relógio"),
                    ("F11", "tela cheia"),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(k).monospace());
                        theme::caption(ui, &p, what);
                    });
                }
            });

            let ui = &mut cols[1];
            theme::titled_card(ui, &p, "Atualização", |ui| {
                let r =
                    ui.add(egui::Slider::new(&mut s.refresh_ms, 500..=5000).suffix(" ms").text("intervalo do monitor"));
                ch.refresh |= r.changed();
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, "Pomodoro", |ui| {
                ch.any |= ui.add(egui::Slider::new(&mut s.pomo_work, 1..=120).suffix(" min").text("foco")).changed();
                ch.any |=
                    ui.add(egui::Slider::new(&mut s.pomo_short, 1..=30).suffix(" min").text("pausa curta")).changed();
                ch.any |=
                    ui.add(egui::Slider::new(&mut s.pomo_long, 1..=60).suffix(" min").text("pausa longa")).changed();
                ch.any |=
                    ui.add(egui::Slider::new(&mut s.pomo_cycles, 2..=8).text("sessões até a pausa longa")).changed();
                ui.horizontal(|ui| {
                    ui.label("Lembrar de fazer pausa a cada");
                    ch.any |= ui
                        .add(
                            egui::DragValue::new(&mut s.break_every_min)
                                .range(0..=240)
                                .custom_formatter(|v, _| if v < 1.0 { "nunca".into() } else { format!("{v:.0} min") }),
                        )
                        .changed();
                });
                ch.any |= ui.checkbox(&mut s.notify_windows, "Notificação do Windows").changed();
            });
            ui.add_space(4.0);
            ch.any |= crate::update::card(ui, &p, upd, s);
            ui.add_space(4.0);
            theme::titled_card(ui, &p, "Dados", |ui| {
                theme::caption(ui, &p, "Notas, tarefas e configurações ficam em:");
                ui.label(RichText::new(data_dir).monospace().small());
            });
        });
    });
    ch.any |= ch.theme || ch.window || ch.scale || ch.refresh;
    ch
}
