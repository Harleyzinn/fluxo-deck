//! Settings tab: theme, scale, window behaviour, refresh interval, pomodoro lengths.

use super::Cx;
use crate::store::Settings;
use crate::theme::{self, ACCENTS};
use eframe::egui::{self, RichText, Ui};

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
                ui.label("Cor de destaque");
                ui.horizontal(|ui| {
                    for (i, (name, col)) in ACCENTS.iter().enumerate() {
                        let sel = s.accent == i;
                        let b = egui::Button::new(RichText::new(*name).color(if sel {
                            egui::Color32::BLACK
                        } else {
                            *col
                        }))
                        .fill(if sel { *col } else { p.card });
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
                    ("Ctrl+K", "busca rápida, contas, timer e tarefas"),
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
