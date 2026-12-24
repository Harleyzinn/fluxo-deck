//! Settings tab: theme, scale, window behaviour, refresh interval, pomodoro lengths.

use super::home::CARDS;
use super::{Cx, Tab};
use crate::store::{self, Settings};
use crate::theme::{self, ACCENTS, Palette};
use eframe::egui::{self, RichText, Sense, Stroke, Ui};
use std::path::PathBuf;

/// Backups found on disk (read when the tab opens and after each new one).
#[derive(Default)]
pub struct BackupUi {
    pub data_dir: String,
    pub found: Option<Vec<PathBuf>>,
    pub confirm: Option<PathBuf>,
}

#[derive(Default, Debug)]
pub struct Changes {
    pub theme: bool,
    pub window: bool,
    pub scale: bool,
    pub refresh: bool,
    pub reset_window: bool,
    pub autostart: bool,
    pub backup: bool,
    /// open the theme gallery
    pub themes: bool,
    /// ask the first-opening questions again
    pub setup: bool,
    /// restore this file and restart
    pub restore: Option<PathBuf>,
    /// anything at all changed (needs saving)
    pub any: bool,
}

fn backup_ui(ui: &mut Ui, p: &Palette, b: &mut BackupUi, ch: &mut Changes) {
    let folder = crate::backup::folder();
    ui.horizontal(|ui| {
        ch.backup = ui.button(tr!("Fazer backup agora", "Back up now")).clicked();
        if ui.button(tr!("Abrir pasta", "Open folder")).clicked() {
            let _ = std::fs::create_dir_all(&folder);
            if let Err(e) = open::that_detached(&folder) {
                store::log_line(&format!("open backup folder failed: {e}"));
            }
        }
        if ui.button(tr!("Recarregar", "Reload")).clicked() {
            b.found = None;
        }
    });
    theme::caption(ui, p, trf!("Os backups ficam em {}", "Backups are kept in {}", folder.display()));
    theme::caption(
        ui,
        p,
        tr!(
            "Não inclui a área de transferência. Inclui o endereço da agenda, se houver: guarde bem.",
            "The clipboard is not included. Your calendar address is, if you set one: keep the file safe."
        ),
    );
    let found = b.found.get_or_insert_with(|| crate::backup::list(&folder));
    for f in found.iter().take(5) {
        ui.horizontal(|ui| {
            let name = f.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ui.label(RichText::new(name).small());
            if b.confirm.as_ref() == Some(f) {
                if ui
                    .small_button(
                        RichText::new(tr!("Trocar os dados e reiniciar", "Replace the data and restart"))
                            .color(p.danger),
                    )
                    .clicked()
                {
                    ch.restore = b.confirm.take();
                } else if ui.small_button(tr!("Cancelar", "Cancel")).clicked() {
                    b.confirm = None;
                }
            } else if ui.small_button(tr!("Restaurar", "Restore")).clicked() {
                b.confirm = Some(f.clone());
            }
        });
    }
}

/// Labels that toggle on click and change places when dragged. Returns true when something changed.
fn chips(
    ui: &mut Ui,
    p: &Palette,
    id: &'static str,
    mut items: Vec<(String, &str)>,
    hidden: &mut Vec<String>,
    order: &mut Vec<String>,
) -> bool {
    store::arrange(&mut items, order, |i| i.0.clone());
    let (mut toggle, mut moved) = (None, None);
    ui.horizontal_wrapped(|ui| {
        for (i, (key, label)) in items.iter().enumerate() {
            let on = !hidden.contains(key);
            let r = ui.add(egui::Button::selectable(on, *label).sense(Sense::click_and_drag()));
            if r.clicked() {
                toggle = Some(key.clone());
            }
            // the list's id travels along, so a card can not be dropped on the menu
            r.dnd_set_drag_payload((id, i));
            if r.dnd_hover_payload::<(&str, usize)>().is_some_and(|d| d.0 == id && d.1 != i) {
                ui.painter().rect_stroke(r.rect, 6, Stroke::new(2.0, p.accent), egui::StrokeKind::Outside);
            }
            if let Some(d) = r.dnd_release_payload::<(&str, usize)>().filter(|d| d.0 == id && d.1 != i) {
                moved = Some((d.1, i));
            }
        }
    });
    if let Some(k) = &toggle {
        if hidden.contains(k) {
            hidden.retain(|h| h != k);
        } else {
            hidden.push(k.clone());
        }
    }
    if let Some((from, to)) = moved {
        let it = items.remove(from);
        items.insert(to, it);
        *order = items.into_iter().map(|i| i.0).collect();
    }
    toggle.is_some() || moved.is_some()
}

pub fn show(
    ui: &mut Ui,
    cx: &Cx,
    s: &mut Settings,
    scale_draft: &mut f32,
    backup: &mut BackupUi,
    upd: &mut crate::update::Updater,
    autostart: &mut bool,
) -> Changes {
    let p = cx.pal;
    let mut ch = Changes::default();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            theme::titled_card(ui, &p, tr!("Aparência", "Appearance"), |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr!("Idioma", "Language"));
                    for (on, name) in [(false, "Português"), (true, "English")] {
                        ch.any |= ui.selectable_value(&mut s.english, on, name).changed();
                    }
                });
                ui.label(tr!("Tema", "Theme"));
                ui.horizontal_wrapped(|ui| {
                    let current = s.theme_id();
                    let mine = s.my_themes.iter().find(|t| t.id == current);
                    let mine = mine.map(|t| (t.id.clone(), t.name.clone(), Palette::six(t.c), theme::Nav::Left));
                    let own = theme::catalog().iter().filter(|t| t.group == "deck" || t.id == current);
                    let own = own.map(|t| (t.id.clone(), crate::lang::named(t.name).to_string(), t.pal, t.nav));
                    for (id, name, pal, nav) in mine.into_iter().chain(own) {
                        let sel = id == current;
                        if super::themes::swatch(ui, &p, &pal, nav, &name, sel).clicked() && !sel {
                            super::themes::choose(s, id);
                            ch.theme = true;
                        }
                    }
                });
                let n = theme::catalog().len() + s.my_themes.len();
                if ui.button(trf!("Ver todos os {n} temas, criar e trocar sozinho", "See all {n} themes, create one or switch automatically")).clicked() {
                    ch.themes = true;
                }
                ui.label(tr!("Cor de destaque", "Accent color"));
                ui.horizontal_wrapped(|ui| {
                    for (i, (name, _)) in ACCENTS.iter().enumerate() {
                        let col = Palette::of(&s.theme_id(), &Settings { accent: i, my_themes: s.my_themes.clone(), ..Settings::default() }).accent;
                        let sel = s.accent == i;
                        let text = RichText::new(crate::lang::named(name)).color(if sel { theme::ink(col) } else { col });
                        let b = egui::Button::new(text).fill(if sel { col } else { p.card });
                        if ui.add(b).clicked() && !sel {
                            s.accent = i;
                            ch.theme = true;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tr!("Escala da UI", "UI scale"));
                    let r = ui.add(egui::Slider::new(scale_draft, 0.7..=2.0).fixed_decimals(2));
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        s.ui_scale = *scale_draft;
                        ch.scale = true;
                    }
                });
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Janela", "Window"), |ui| {
                let mut mon = s.monitor.map_or(0, |m| m + 1);
                egui::ComboBox::from_label(tr!("Tela cheia (sem bordas) no monitor", "Full screen (borderless) on monitor"))
                    .selected_text(match s.monitor {
                        None => tr!("desligado", "off").to_string(),
                        Some(m) => format!("monitor {m}"),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut mon, 0, tr!("desligado", "off"));
                        for m in 0..4 {
                            ui.selectable_value(&mut mon, m + 1, format!("monitor {m}"));
                        }
                    });
                let new_mon = if mon == 0 { None } else { Some(mon - 1) };
                if new_mon != s.monitor {
                    s.monitor = new_mon;
                    ch.window = true;
                }
                ch.window |= ui.checkbox(&mut s.always_on_top, tr!("Sempre no topo", "Always on top")).changed();
                ch.any |= ui.checkbox(&mut s.start_maximized, tr!("Iniciar maximizado", "Start maximized")).changed();
                ch.autostart = ui.checkbox(autostart, tr!("Iniciar com o Windows", "Start with Windows")).changed();
                ui.horizontal(|ui| {
                    ui.label(tr!("Modo relógio após", "Clock mode after"));
                    ch.any |= ui
                        .add(egui::DragValue::new(&mut s.clock_after_min).range(0..=120).custom_formatter(|v, _| {
                            if v < 1.0 { tr!("nunca", "never").into() } else { trf!("{v:.0} min parado", "{v:.0} min idle") }
                        }))
                        .changed();
                });
                if ui.button(tr!("Redefinir posição/tamanho", "Reset position/size")).clicked() {
                    ch.reset_window = true;
                }
                theme::caption(ui, &p, tr!("F11 alterna tela cheia · Esc sai da tela cheia", "F11 toggles full screen · Esc leaves full screen"));
                theme::caption(ui, &p, tr!("Posição e tamanho da janela são lembrados ao fechar.", "The window position and size are remembered when you close it."));
            });

            ui.add_space(4.0);
            let hint = tr!("Clique mostra ou esconde · arraste para mudar a ordem", "Click to show or hide · drag to reorder");
            theme::titled_card(ui, &p, tr!("Cartões da Home", "Home cards"), |ui| {
                let items = CARDS.map(|(k, l)| (k.to_string(), crate::lang::named(l))).to_vec();
                ch.any |= chips(ui, &p, "home_chips", items, &mut s.home_hidden, &mut s.home_order);
                theme::caption(ui, &p, hint);
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Menu lateral", "Menu"), |ui| {
                let items = Tab::movable().into_iter().map(|t| (t.key(), t.label())).collect();
                ch.any |= chips(ui, &p, "tab_chips", items, &mut s.tabs_hidden, &mut s.tabs_order);
                theme::caption(ui, &p, hint);
                theme::caption(ui, &p, tr!("Abas escondidas continuam acessíveis pelo Ctrl+K.", "Hidden tabs can still be reached with Ctrl+K."));
                if ui.button(tr!("Escolher de novo pelo que você usa", "Choose again by what you use")).clicked() {
                    ch.setup = true;
                }
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Atalhos do teclado", "Keyboard shortcuts"), |ui| {
                for (k, what) in [
                    ("Ctrl+K", tr!("busca, contas, unidades, timer, lembretes, tarefas, notas, gastos, QR code e temas", "search, math, units, timer, reminders, tasks, notes, expenses, QR code and themes")),
                    (tr!("Ctrl+1 a 9", "Ctrl+1 to 9"), tr!("vai direto para a aba", "goes straight to the tab")),
                    ("F10", tr!("modo relógio", "clock mode")),
                    ("F11", tr!("tela cheia", "full screen")),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(k).monospace());
                        theme::caption(ui, &p, what);
                    });
                }
            });

            let ui = &mut cols[1];
            theme::titled_card(ui, &p, tr!("Monitor do sistema", "System monitor"), |ui| {
                let r =
                    ui.add(egui::Slider::new(&mut s.refresh_ms, 500..=5000).suffix(" ms").text(tr!("intervalo do monitor", "monitor interval")));
                ch.refresh |= r.changed();
                ch.any |= ui
                    .checkbox(&mut s.notify_low, tr!("Avisar quando o disco ou a memória estiverem quase cheios", "Warn when a drive or the memory is almost full"))
                    .changed();
                ch.any |= ui
                    .checkbox(&mut s.game_mode, tr!("Modo jogo quando um programa ocupa a tela toda", "Game mode when a program fills the whole screen"))
                    .on_hover_text(tr!("Mostra só hora, CPU e memória, e guarda para depois os avisos de pausa, meta, bateria, disco e memória. Vídeos em tela cheia não contam.", "Shows only the time, CPU and memory, and keeps break, goal, battery, drive and memory alerts for later. Full-screen videos do not count."))
                    .changed();
            });
            ui.add_space(4.0);
            theme::titled_card(ui, &p, "Pomodoro", |ui| {
                ch.any |= ui.add(egui::Slider::new(&mut s.pomo_work, 1..=120).suffix(" min").text(tr!("foco", "focus"))).changed();
                ch.any |=
                    ui.add(egui::Slider::new(&mut s.pomo_short, 1..=30).suffix(" min").text(tr!("pausa curta", "short break"))).changed();
                ch.any |=
                    ui.add(egui::Slider::new(&mut s.pomo_long, 1..=60).suffix(" min").text(tr!("pausa longa", "long break"))).changed();
                ch.any |=
                    ui.add(egui::Slider::new(&mut s.pomo_cycles, 2..=8).text(tr!("sessões até a pausa longa", "sessions until the long break"))).changed();
                ui.horizontal(|ui| {
                    ui.label(tr!("Lembrar de fazer pausa a cada", "Remind me to take a break every"));
                    ch.any |= ui
                        .add(
                            egui::DragValue::new(&mut s.break_every_min)
                                .range(0..=240)
                                .custom_formatter(|v, _| if v < 1.0 { tr!("nunca", "never").into() } else { format!("{v:.0} min") }),
                        )
                        .changed();
                });
                ch.any |= ui.checkbox(&mut s.notify_windows, tr!("Notificação do Windows", "Windows notification")).changed();
            });
            ui.add_space(4.0);
            ch.any |= crate::update::card(ui, &p, upd, s);
            ui.add_space(4.0);
            theme::titled_card(ui, &p, tr!("Dados", "Data"), |ui| {
                theme::caption(ui, &p, tr!("Notas, tarefas e configurações ficam em:", "Notes, tasks and settings are kept in:"));
                ui.label(RichText::new(&backup.data_dir).monospace().small());
                ui.add_space(6.0);
                backup_ui(ui, &p, backup, &mut ch);
            });
        });
    });
    ch.any |= ch.theme || ch.window || ch.scale || ch.refresh;
    ch
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2};

    /// Real egui frames with a synthetic mouse: a click hides, a drag reorders.
    #[test]
    fn chips_click_and_drag() {
        let ctx = egui::Context::default();
        let p = Palette::new(&Settings::default());
        let (mut hidden, mut order) = (vec![], vec![]);
        let mut time = 0.0;
        let mut frame = |events: Vec<Event>, hidden: &mut Vec<String>, order: &mut Vec<String>| {
            time += 0.1;
            let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(600.0, 200.0));
            let input = egui::RawInput { events, time: Some(time), screen_rect: Some(rect), ..Default::default() };
            let mut changed = false;
            let mut out = ctx.run_ui(input, |ui| {
                let items = ["a", "b", "c"].map(|k| (k.to_string(), "botao")).to_vec();
                changed |= chips(ui, &p, "t", items, hidden, order);
            });
            out.textures_delta.clear();
            changed
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let (first, third) = (Pos2::new(20.0, 12.0), Pos2::new(125.0, 12.0));
        frame(vec![], &mut hidden, &mut order);
        frame(vec![Event::PointerMoved(first)], &mut hidden, &mut order);
        frame(vec![button(first, true)], &mut hidden, &mut order);
        assert!(frame(vec![button(first, false)], &mut hidden, &mut order));
        assert_eq!((hidden.clone(), order.len()), (vec!["a".to_string()], 0));

        frame(vec![button(first, true)], &mut hidden, &mut order);
        frame(vec![Event::PointerMoved(Pos2::new(70.0, 12.0))], &mut hidden, &mut order);
        frame(vec![Event::PointerMoved(third)], &mut hidden, &mut order);
        assert!(frame(vec![button(third, false)], &mut hidden, &mut order));
        assert_eq!(order, ["b", "c", "a"]);
        assert_eq!(hidden, ["a"]); // a drag is not a click
    }
}
