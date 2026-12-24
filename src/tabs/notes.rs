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
    /// last tasks deleted and where they were
    removed: Vec<(usize, Task)>,
    /// task being rewritten and its new text
    editing: Option<(usize, String)>,
}

impl NotesState {
    /// Returns the state plus an optional warning (e.g. corrupt file moved to .bak).
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let loaded = store::load_or_default::<NotesData>(&path);
        (
            Self {
                data: loaded.value,
                path,
                dirty_since: None,
                new_task: String::new(),
                removed: vec![],
                editing: None,
            },
            loaded.warning,
        )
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

    /// Adds a line at the end of the notes.
    pub fn add_note(&mut self, text: &str) {
        if !self.data.notes.is_empty() && !self.data.notes.ends_with('\n') {
            self.data.notes.push('\n');
        }
        self.data.notes.push_str(text);
        self.touch();
    }

    fn remove(&mut self, gone: impl Fn(usize, &Task) -> bool) {
        let old = std::mem::take(&mut self.data.tasks).into_iter().enumerate();
        let (removed, kept): (Vec<_>, Vec<_>) = old.partition(|(i, t)| gone(*i, t));
        self.data.tasks = kept.into_iter().map(|t| t.1).collect();
        self.editing = None; // positions moved
        if !removed.is_empty() {
            self.removed = removed;
            self.touch();
        }
    }

    fn undo(&mut self) {
        self.editing = None;
        for (i, t) in std::mem::take(&mut self.removed) {
            self.data.tasks.insert(i.min(self.data.tasks.len()), t);
        }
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
                Some(trf!("Falha ao salvar notas: {e}", "Could not save the notes: {e}"))
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            theme::titled_card(ui, &p, tr!("Tarefas", "Tasks"), |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.new_task)
                            .hint_text(tr!("Nova tarefa…", "New task…"))
                            .desired_width(ui.available_width() - 110.0),
                    );
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.button(tr!("Adicionar", "Add")).clicked() || enter) && !self.new_task.trim().is_empty() {
                        self.data.tasks.push(Task { text: self.new_task.trim().to_string(), done: false });
                        self.new_task.clear();
                        self.touch();
                        r.request_focus();
                    }
                });
                ui.horizontal(|ui| {
                    if ui.small_button(tr!("Limpar concluídas", "Clear completed")).clicked() {
                        self.remove(|_, t| t.done);
                    }
                    let n = self.removed.len();
                    if n > 0
                        && ui
                            .small_button(tr!("Desfazer", "Undo"))
                            .on_hover_text(trf!("Trazer de volta: {n}", "Bring back: {n}"))
                            .clicked()
                    {
                        self.undo();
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
                            if let Some((_, text)) = self.editing.as_mut().filter(|e| e.0 == i) {
                                let w = ui.available_width() - 90.0;
                                let r = ui.add(egui::TextEdit::singleline(text).desired_width(w));
                                if r.lost_focus() {
                                    let keep =
                                        !ui.input(|i| i.key_pressed(egui::Key::Escape)) && !text.trim().is_empty();
                                    if keep && text.trim() != t.text {
                                        t.text = text.trim().to_string();
                                        changed = true;
                                    }
                                    self.editing = None;
                                } else {
                                    r.request_focus();
                                }
                                return;
                            }
                            let mut txt = RichText::new(&t.text);
                            if t.done {
                                txt = txt.strikethrough().color(p.muted);
                            }
                            let r = ui.add(egui::Label::new(txt).selectable(false).sense(egui::Sense::click()));
                            if r.on_hover_text(tr!("Clique para alterar", "Click to edit")).clicked() {
                                self.editing = Some((i, t.text.clone()));
                            }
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
                        theme::caption(
                            ui,
                            &p,
                            tr!("Nada por aqui. Adicione a primeira tarefa.", "Nothing here. Add your first task."),
                        );
                    }
                });
                if let Some(i) = remove {
                    self.remove(|k, _| k == i);
                }
                if let Some((a, b)) = swap {
                    self.data.tasks.swap(a, b);
                    self.editing = None;
                    changed = true;
                }
                if changed {
                    self.touch();
                }
            });

            let ui = &mut cols[1];
            theme::titled_card(ui, &p, tr!("Notas", "Notes"), |ui| {
                let r = ui.add_sized(
                    ui.available_size(),
                    egui::TextEdit::multiline(&mut self.data.notes)
                        .hint_text(tr!("Escreva livremente…", "Write freely…")),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_brings_tasks_back_in_place() {
        let (mut s, _) = NotesState::load(std::env::temp_dir().join("deck-notes-does-not-exist.json"));
        s.data.tasks = ["a", "b", "c", "d"].map(|t| Task { text: t.into(), done: "bd".contains(t) }).to_vec();
        let all = s.data.tasks.clone();
        s.remove(|_, t| t.done);
        assert_eq!(s.data.tasks.len(), 2);
        s.remove(|_, t| t.done); // nothing left to clear: the undo stays
        s.undo();
        assert_eq!(s.data.tasks, all);
        s.remove(|i, _| i == 0);
        s.undo();
        assert_eq!(s.data.tasks, all);
    }

    #[test]
    fn edit_a_task_with_clicks() {
        let (mut s, _) = NotesState::load(std::env::temp_dir().join("deck-notes-does-not-exist.json"));
        s.add_task("comprar pao");
        s.add_note("um");
        s.add_note("dois");
        assert_eq!(s.data.notes, "um\ndois");
        let (cx, mut scr) = (crate::uitest::cx(), crate::uitest::Screen::new());
        for _ in 0..2 {
            scr.frame(vec![], |ui| s.show(ui, &cx));
        }
        scr.click("comprar pao", |ui| s.show(ui, &cx));
        assert!(s.editing.is_some());
        scr.write(" doce", |ui| s.show(ui, &cx));
        scr.enter(|ui| s.show(ui, &cx));
        assert!(s.editing.is_none());
        assert!(s.data.tasks[0].text.contains("doce") && s.data.tasks[0].text.len() == 16, "{}", s.data.tasks[0].text);
        // an empty text keeps the old one
        s.editing = Some((0, " ".into()));
        scr.frame(vec![], |ui| s.show(ui, &cx));
        scr.enter(|ui| s.show(ui, &cx));
        assert_eq!((s.data.tasks[0].text.len(), s.editing.is_none()), (16, true));
    }
}
