//! Task list + free-form notes with debounced atomic autosave.

use super::Cx;
use crate::store::{self, NotesData, Task};
use crate::theme;
use eframe::egui::{self, RichText, Ui};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SAVE_DEBOUNCE: Duration = Duration::from_millis(700);
const MAX_NOTES_BYTES: usize = 2_000_000;

pub struct NotesState {
    pub data: NotesData,
    path: PathBuf,
    dirty_since: Option<Instant>,
    new_task: String,
}

impl NotesState {
    /// Returns the state plus an optional warning (e.g. corrupt file moved to .bak).
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let loaded = store::load_or_default::<NotesData>(&path);
        (Self { data: loaded.value, path, dirty_since: None, new_task: String::new() }, loaded.warning)
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty_since.is_some()
    }

    pub fn open_tasks(&self) -> impl Iterator<Item = &Task> {
        self.data.tasks.iter().filter(|t| !t.done)
    }

    pub fn add_task(&mut self, text: &str) {
        self.data.tasks.push(Task { text: text.to_string(), done: false });
        self.touch();
    }

    fn touch(&mut self) {
        self.dirty_since.get_or_insert_with(Instant::now);
    }

    /// Save if dirty and (forced or debounce elapsed). Returns an error message on failure.
    pub fn flush(&mut self, force: bool) -> Option<String> {
        let due = self.dirty_since.is_some_and(|t| force || t.elapsed() >= SAVE_DEBOUNCE);
        if !due {
            return None;
        }
        match store::save_atomic(&self.path, &self.data) {
            Ok(()) => {
                self.dirty_since = None;
                None
            }
            Err(e) => {
                // keep dirty so we retry, but push the next try out
                self.dirty_since = Some(Instant::now());
                Some(format!("Falha ao salvar notas: {e}"))
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let h = ui.available_height();
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            theme::titled_card(ui, &p, "Tarefas", |ui| {
                ui.set_min_height(h - 60.0);
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.new_task)
                            .hint_text("Nova tarefa…")
                            .desired_width(ui.available_width() - 70.0),
                    );
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.button("Adicionar").clicked() || enter) && !self.new_task.trim().is_empty() {
                        self.data.tasks.push(Task { text: self.new_task.trim().to_string(), done: false });
                        self.new_task.clear();
                        self.touch();
                        r.request_focus();
                    }
                });
                ui.add_space(6.0);
                let mut remove = None;
                let mut swap = None;
                let n = self.data.tasks.len();
                let mut changed = false;
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for (i, t) in self.data.tasks.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            changed |= ui.checkbox(&mut t.done, "").changed();
                            let mut txt = RichText::new(&t.text);
                            if t.done {
                                txt = txt.strikethrough().color(p.muted);
                            }
                            ui.label(txt);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if theme::icon_button(ui, &p, theme::Icon::Trash, true).clicked() {
                                    remove = Some(i);
                                }
                                if theme::icon_button(ui, &p, theme::Icon::Down, i + 1 < n).clicked() {
                                    swap = Some((i, i + 1));
                                }
                                if theme::icon_button(ui, &p, theme::Icon::Up, i > 0).clicked() {
                                    swap = Some((i - 1, i));
                                }
                            });
                        });
                    }
                    if n == 0 {
                        theme::caption(ui, &p, "Nada por aqui. Adicione a primeira tarefa.");
                    }
                });
                if let Some(i) = remove {
                    self.data.tasks.remove(i);
                    changed = true;
                }
                if let Some((a, b)) = swap {
                    self.data.tasks.swap(a, b);
                    changed = true;
                }
                if changed {
                    self.touch();
                }
            });
            if ui.small_button("Limpar concluídas").clicked() {
                self.data.tasks.retain(|t| !t.done);
                self.touch();
            }

            let ui = &mut cols[1];
            theme::titled_card(ui, &p, "Notas", |ui| {
                let r = ui.add_sized(
                    [ui.available_width(), h - 70.0],
                    egui::TextEdit::multiline(&mut self.data.notes).hint_text("Escreva livremente…"),
                );
                if r.changed() {
                    if self.data.notes.len() > MAX_NOTES_BYTES {
                        let mut cut = MAX_NOTES_BYTES;
                        while !self.data.notes.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        self.data.notes.truncate(cut);
                    }
                    self.touch();
                }
            });
        });
    }
}
