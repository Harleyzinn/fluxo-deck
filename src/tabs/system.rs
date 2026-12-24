//! Detailed system monitor (data comes from the background sampler).

use super::Cx;
use crate::sysmon::{ProcInfo, pct};
use crate::theme::{self, Palette};
use eframe::egui::{self, RichText, Ui, vec2};

/// Program the user wants to close, waiting for confirmation.
#[derive(Default)]
pub struct SystemState {
    asking: Option<(u32, String)>,
    msg: Option<Result<String, String>>,
}

impl SystemState {
    fn close_ui(&mut self, ui: &mut Ui, p: &Palette) {
        if let Some((pid, name)) = self.asking.clone() {
            let mut force = None;
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(trf!("Fechar {name}?", "Close {name}?")).strong());
                if ui
                    .button(tr!("Fechar", "Close"))
                    .on_hover_text(tr!(
                        "O programa ainda pode pedir para salvar",
                        "The program can still ask you to save"
                    ))
                    .clicked()
                {
                    force = Some(false);
                }
                let text = RichText::new(tr!("Forçar", "Force")).color(p.danger);
                if ui
                    .button(text)
                    .on_hover_text(tr!(
                        "Encerra na hora; o que não foi salvo se perde",
                        "Ends it right away; unsaved work is lost"
                    ))
                    .clicked()
                {
                    force = Some(true);
                }
                if ui.button(tr!("Cancelar", "Cancel")).clicked() {
                    self.asking = None;
                }
            });
            if let Some(force) = force {
                let done = if force {
                    trf!("{name} encerrado", "{name} ended")
                } else {
                    trf!("Pedi para {name} fechar", "Asked {name} to close")
                };
                self.msg = Some(crate::win::close_program(pid, &name, force).map(|()| done));
                // "no window" suggests forcing, so the buttons stay
                if self.msg.as_ref().is_some_and(Result::is_ok) || force {
                    self.asking = None;
                }
            }
        }
        match &self.msg {
            Some(Ok(m)) => theme::caption(ui, p, m),
            Some(Err(m)) => {
                ui.label(RichText::new(m).small().color(p.danger));
            }
            None => {}
        }
    }
}

pub fn show(ui: &mut Ui, cx: &Cx, st: &mut SystemState) {
    let p = cx.pal;
    let s = &cx.sys;
    if let Some(e) = &s.error {
        theme::card(ui, &p, |ui| {
            ui.label(
                RichText::new(trf!("Monitor de sistema indisponível: {e}", "System monitor unavailable: {e}"))
                    .color(p.danger),
            );
        });
        return;
    }
    if !s.ready {
        theme::card(ui, &p, |ui| {
            ui.label(RichText::new(tr!("Coletando dados…", "Collecting data…")).color(p.muted));
        });
        return;
    }
    // above the scroll area, so the question is always in sight
    st.close_ui(ui, &p);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.columns(2, |cols| {
            // ---------------------------------------------------------------- left
            let ui = &mut cols[0];
            theme::titled_card(ui, &p, "CPU", |ui| {
                ui.horizontal(|ui| {
                    ui.label(theme::big(format!("{:.0}%", s.cpu), 40.0, p.gauge(s.cpu)));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&s.cpu_brand).color(p.muted));
                        theme::caption(
                            ui,
                            &p,
                            trf!(
                                "{} núcleos lógicos · {} processos",
                                "{} logical cores · {} processes",
                                s.per_core.len(),
                                s.n_procs
                            ),
                        );
                    });
                });
                theme::sparkline(ui, &p, &s.cpu_hist, vec2(ui.available_width(), 64.0), p.gauge(s.cpu), Some(100.0));
                ui.add_space(6.0);
                let cols_n = if s.per_core.len() > 12 { 4 } else { 3 };
                let cell_w = ((ui.available_width() - 10.0 * (cols_n as f32 - 1.0)) / cols_n as f32).max(60.0);
                egui::Grid::new("cores").num_columns(cols_n).spacing([10.0, 8.0]).striped(false).show(ui, |ui| {
                    for (i, v) in s.per_core.iter().enumerate() {
                        ui.vertical(|ui| {
                            ui.set_width(cell_w);
                            ui.horizontal(|ui| {
                                theme::caption(ui, &p, format!("C{i}"));
                                ui.label(RichText::new(format!("{v:.0}%")).small().color(p.gauge(*v)));
                            });
                            if let Some(h) = s.core_hist.get(i) {
                                theme::sparkline(ui, &p, h, vec2(ui.available_width(), 22.0), p.gauge(*v), Some(100.0));
                            }
                        });
                        if (i + 1) % cols_n == 0 {
                            ui.end_row();
                        }
                    }
                });
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Memória", "Memory"), |ui| {
                let m = s.mem_pct();
                ui.horizontal(|ui| {
                    ui.label(theme::big(format!("{m:.0}%"), 32.0, p.gauge(m)));
                    ui.label(
                        RichText::new(format!("{} / {}", theme::fmt_bytes(s.mem_used), theme::fmt_bytes(s.mem_total)))
                            .color(p.muted),
                    );
                });
                theme::sparkline(ui, &p, &s.mem_hist, vec2(ui.available_width(), 48.0), p.gauge(m), Some(100.0));
                if s.swap_total > 0 {
                    ui.add_space(4.0);
                    let sp = pct(s.swap_used, s.swap_total);
                    theme::caption(
                        ui,
                        &p,
                        format!("Swap {} / {}", theme::fmt_bytes(s.swap_used), theme::fmt_bytes(s.swap_total)),
                    );
                    theme::hbar(ui, &p, sp / 100.0, p.gauge(sp), 6.0);
                }
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Rede", "Network"), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(trf!("Baixa {}", "Down {}", theme::fmt_rate(s.down))).color(p.ok).strong());
                    ui.label(RichText::new(trf!("Sobe {}", "Up {}", theme::fmt_rate(s.up))).color(p.accent).strong());
                });
                let w = (ui.available_width() - 10.0) / 2.0;
                ui.horizontal(|ui| {
                    theme::sparkline(ui, &p, &s.down_hist, vec2(w, 48.0), p.ok, None);
                    theme::sparkline(ui, &p, &s.up_hist, vec2(w, 48.0), p.accent, None);
                });
            });

            // ---------------------------------------------------------------- right
            let ui = &mut cols[1];
            theme::titled_card(ui, &p, tr!("Discos", "Drives"), |ui| {
                if s.disks.is_empty() {
                    theme::caption(ui, &p, tr!("Nenhum volume encontrado.", "No volume found."));
                }
                for d in &s.disks {
                    let used = d.total.saturating_sub(d.avail);
                    let u = pct(used, d.total);
                    ui.horizontal(|ui| {
                        ui.label(&d.label);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            theme::caption(
                                ui,
                                &p,
                                format!("{} / {} ({u:.0}%)", theme::fmt_bytes(used), theme::fmt_bytes(d.total)),
                            );
                        });
                    });
                    theme::hbar(ui, &p, u / 100.0, p.gauge(u), 6.0);
                    ui.add_space(4.0);
                }
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Top processos · CPU", "Top processes · CPU"), |ui| {
                proc_table(ui, &p, "p_cpu", &s.top_cpu, true, st);
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Top processos · RAM", "Top processes · RAM"), |ui| {
                proc_table(ui, &p, "p_mem", &s.top_mem, false, st);
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Máquina", "Machine"), |ui| {
                ui.label(RichText::new(&s.os).color(p.text));
                theme::caption(ui, &p, format!("Uptime {}", theme::fmt_uptime(s.uptime)));
                if s.temps.is_empty() {
                    theme::caption(
                        ui,
                        &p,
                        tr!(
                            "Temperaturas: sem sensores acessíveis (normal no Windows sem admin).",
                            "Temperatures: no accessible sensors (normal on Windows without admin)."
                        ),
                    );
                }
                for (name, t) in &s.temps {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        ui.label(RichText::new(format!("{t:.0} °C")).color(p.gauge(*t)));
                    });
                }
            });
        });
    });
}

fn proc_table(ui: &mut Ui, p: &Palette, id: &str, rows: &[ProcInfo], by_cpu: bool, st: &mut SystemState) {
    egui::Grid::new(id).num_columns(4).spacing([14.0, 4.0]).show(ui, |ui| {
        for r in rows {
            let name: String = r.name.chars().take(28).collect();
            ui.label(name).on_hover_text(format!("PID {}", r.pid));
            let (a, b) = (format!("{:.1}%", r.cpu), theme::fmt_bytes(r.mem));
            if by_cpu {
                ui.label(RichText::new(a).strong().color(p.gauge(r.cpu)));
                ui.label(RichText::new(b).color(p.muted));
            } else {
                ui.label(RichText::new(b).strong());
                ui.label(RichText::new(a).color(p.muted));
            }
            if theme::icon_button(ui, p, theme::Icon::Close, true)
                .on_hover_text(tr!("Fechar este programa", "Close this program"))
                .clicked()
            {
                st.asking = Some((r.pid, r.name.clone()));
                st.msg = None;
            }
            ui.end_row();
        }
    });
    if rows.is_empty() {
        theme::caption(ui, p, tr!("Coletando…", "Collecting…"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_asks_first() {
        let (cx, mut scr) = (crate::uitest::cx(), crate::uitest::Screen::new());
        // this very process: the close is always refused
        let mut st = SystemState { asking: Some((std::process::id(), "Jogo.exe".into())), msg: None };
        for _ in 0..2 {
            scr.frame(vec![], |ui| st.close_ui(ui, &cx.pal));
        }
        scr.click("Fechar", |ui| st.close_ui(ui, &cx.pal));
        assert!(matches!(st.msg, Some(Err(_))) && st.asking.is_some());
        scr.click("Cancelar", |ui| st.close_ui(ui, &cx.pal));
        assert!(st.asking.is_none());
    }
}
