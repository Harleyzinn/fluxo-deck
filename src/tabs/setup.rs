//! First opening: language and what the Deck will be used for, so only the useful tabs show up.

use super::Tab;
use super::home::{CARDS, tab_of};
use crate::store::Settings;
use crate::theme::{self, Icon, Palette};
use eframe::egui::{self, RichText, Sense, Stroke, Ui, vec2};

struct Use {
    icon: Icon,
    name: &'static str,
    about: &'static str,
    tabs: &'static [Tab],
}

/// Tabs in none of these are for everyone and always start visible.
const USES: [Use; 6] = [
    Use {
        icon: Icon::Blocks,
        name: "Jogos",
        about: "Roblox, tempo de uso e periféricos",
        tabs: &[Tab::Roblox, Tab::Usage, Tab::Peripherals, Tab::System],
    },
    Use {
        icon: Icon::Clock,
        name: "Estudo e foco",
        about: "Pomodoro e tempo de uso do PC",
        tabs: &[Tab::Focus, Tab::Usage],
    },
    Use { icon: Icon::Coin, name: "Dinheiro", about: "Gastos e cotações", tabs: &[Tab::Money, Tab::Market] },
    Use { icon: Icon::News, name: "Ficar por dentro", about: "Notícias dos seus sites", tabs: &[Tab::News] },
    Use {
        icon: Icon::Chip,
        name: "Cuidar do PC",
        about: "Sistema, hardware, disco e baterias",
        tabs: &[Tab::System, Tab::Hardware, Tab::Disk, Tab::Peripherals],
    },
    Use { icon: Icon::Neuron, name: "Ver uma IA treinando", about: "Rede neural ao vivo", tabs: &[Tab::Neural] },
];

#[derive(Default)]
pub struct SetupState {
    picked: [bool; USES.len()],
    /// opened from Config: can be left without changing anything
    pub redo: bool,
}

fn hide_unpicked(s: &mut Settings, picked: &[bool]) {
    let wanted = |t: &Tab| USES.iter().zip(picked).any(|(u, on)| *on && u.tabs.contains(t));
    let extra = |t: &Tab| USES.iter().any(|u| u.tabs.contains(t));
    let hidden: Vec<Tab> = Tab::movable().into_iter().filter(|t| extra(t) && !wanted(t)).collect();
    s.home_hidden =
        CARDS.iter().filter(|c| c.0 != "clock" && hidden.contains(&tab_of(c.0))).map(|c| c.0.to_string()).collect();
    s.tabs_hidden = hidden.iter().map(|t| t.key()).collect();
}

impl SetupState {
    /// Returns true when the settings changed.
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, s: &mut Settings) -> bool {
        let mut changed = false;
        let side = ((ui.available_width() - 760.0) / 2.0).max(0.0);
        let area = ui.available_rect_before_wrap().shrink2(vec2(side, 0.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(ui.available_height() * 0.06);
                ui.label(theme::big(tr!("Bem-vindo ao Fluxo Deck", "Welcome to Fluxo Deck"), 38.0, p.text));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (on, name) in [(false, "Português"), (true, "English")] {
                        if ui.selectable_label(s.english == on, name).clicked() {
                            s.english = on;
                            changed = true;
                        }
                    }
                });
                ui.add_space(18.0);
                ui.label(
                    RichText::new(tr!("Para que você vai usar?", "What will you use it for?")).size(18.0).strong(),
                );
                theme::caption(
                    ui,
                    p,
                    tr!(
                        "Escolha quantos quiser. O resto fica escondido e volta quando você quiser, em Config.",
                        "Pick as many as you like. The rest stays hidden and comes back whenever you want, in Settings."
                    ),
                );
                ui.add_space(8.0);
                for row in 0..USES.len().div_ceil(2) {
                    ui.columns(2, |cols| {
                        for (i, ui) in (row * 2..USES.len()).zip(cols) {
                            if use_card(ui, p, &USES[i], self.picked[i]) {
                                self.picked[i] = !self.picked[i];
                            }
                        }
                    });
                    ui.add_space(8.0);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let start = egui::Button::new(RichText::new(tr!("Começar", "Start")).strong());
                    if ui.add_enabled(self.picked.contains(&true), start).clicked() {
                        hide_unpicked(s, &self.picked);
                        s.setup_done = true;
                    }
                    if ui.button(tr!("Mostrar tudo", "Show everything")).clicked() {
                        s.tabs_hidden.clear();
                        s.home_hidden.clear();
                        s.setup_done = true;
                    }
                    if self.redo && ui.button(tr!("Voltar sem mudar", "Go back without changes")).clicked() {
                        s.setup_done = true;
                    }
                });
            });
        });
        if s.setup_done {
            *self = Self::default();
        }
        changed || s.setup_done
    }
}

fn use_card(ui: &mut Ui, p: &Palette, u: &Use, on: bool) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, crate::lang::named(u.name)));
    let line = match (on, r.hovered() || r.has_focus()) {
        (true, _) => Stroke::new(2.0, p.accent),
        (_, true) => Stroke::new(1.0, p.text),
        _ => Stroke::new(1.0, p.border),
    };
    let pt = ui.painter();
    pt.rect(rect, 10, if on { p.shade(20) } else { p.card }, line, egui::StrokeKind::Inside);
    theme::draw_icon(pt, rect.left_center() + vec2(30.0, 0.0), 10.0, u.icon, if on { p.text } else { p.muted });
    let left = rect.left_center() + vec2(58.0, 0.0);
    let (name, about) = (egui::FontId::new(16.0, theme::semibold()), egui::FontId::proportional(12.5));
    pt.text(left - vec2(0.0, 1.0), egui::Align2::LEFT_BOTTOM, crate::lang::named(u.name), name, p.text);
    pt.text(left + vec2(0.0, 3.0), egui::Align2::LEFT_TOP, crate::lang::named(u.about), about, p.muted);
    r.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_what_was_not_picked() {
        let mut s = Settings::default();
        hide_unpicked(&mut s, &[true, false, false, false, false, false]);
        let m = Tab::menu(&s);
        for t in [Tab::Home, Tab::Roblox, Tab::System, Tab::Agenda, Tab::Notes, Tab::Tools, Tab::Settings] {
            assert!(m.contains(&t), "{t:?}");
        }
        for t in [Tab::Money, Tab::News, Tab::Neural, Tab::Disk, Tab::Focus] {
            assert!(!m.contains(&t), "{t:?}");
        }
        assert!(!s.home_hidden.contains(&"clock".to_string()));
        assert!(s.home_hidden.contains(&"money".to_string()) && !s.home_hidden.contains(&"tasks".to_string()));
    }
}
