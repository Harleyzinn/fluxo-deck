//! "Disco": drive usage, WizTree/built-in scan, treemap, biggest folders/files, safe actions.

use super::Cx;
use crate::disk::scan::{self, Job};
use crate::disk::tree::{Report, Tree, norm, squarify};
use crate::disk::{self, DiskCfg, wiztree};
use crate::store;
use crate::sysmon::pct;
use crate::theme::{self, Palette};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, vec2};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

pub struct DiskState {
    cfg: DiskCfg,
    cfg_path: PathBuf,
    dir: PathBuf,
    wiz: Option<PathBuf>,
    job: Option<Job>,
    report: Option<Report>,
    tree: Tree,
    cur: usize,
    root_input: String,
    selected: Option<String>,
    confirm: Option<String>,
    msg: Option<(String, bool)>,
}

impl DiskState {
    pub fn new() -> (Self, Option<String>) {
        let dir = store::data_dir();
        let l = store::load_or_default::<DiskCfg>(&dir.join("disk_cfg.json"));
        let s = Self {
            wiz: wiztree::detect(&l.value.wiztree_path),
            cfg: l.value,
            cfg_path: dir.join("disk_cfg.json"),
            dir,
            job: None,
            report: None,
            tree: Tree { nodes: Vec::new() },
            cur: 0,
            root_input: String::new(),
            selected: None,
            confirm: None,
            msg: None,
        };
        (s, l.warning)
    }

    fn save_cfg(&mut self) {
        if let Err(e) = store::save_atomic(&self.cfg_path, &self.cfg) {
            self.msg = Some((format!("Falha ao salvar: {e}"), true));
        }
    }

    fn start(&mut self, ctx: &egui::Context, root: &str) {
        if self.job.is_some() {
            return;
        }
        let root = norm(root.trim());
        if root.is_empty() {
            return;
        }
        self.msg = None;
        self.job = Some(scan::start(ctx.clone(), root, self.wiz.clone(), self.cfg.admin));
    }

    fn set_report(&mut self, r: Report) {
        self.tree = Tree::build(&r);
        self.cur = 0;
        self.selected = Some(r.root.clone());
        self.root_input = r.root.clone();
        self.report = Some(r);
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        match job.rx.try_recv() {
            Ok(Ok(r)) => {
                if let Err(e) = store::save_atomic(&self.dir.join(disk::cache_name(&r.root)), &r) {
                    self.msg = Some((format!("Scan ok, mas não salvei o cache: {e}"), true));
                }
                self.job = None;
                self.set_report(r);
            }
            Ok(Err(e)) => {
                self.msg = (e != "cancelado").then(|| (format!("Scan falhou: {e}"), true));
                self.job = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.msg = Some(("O scan terminou sem resultado.".into(), true));
                self.job = None;
            }
        }
    }

    fn load_cached(&mut self, root: &str) {
        let l = store::load_or_default::<Report>(&self.dir.join(disk::cache_name(&norm(root))));
        if l.value.folders.is_empty() {
            self.msg = Some(("Nenhum scan salvo para este disco. Clique em Escanear.".into(), false));
        } else {
            self.set_report(l.value);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        self.poll();
        if self.job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            self.drives_ui(ui, cx);
            ui.add_space(6.0);
            self.job_ui(ui, &p);
            if let Some((m, err)) = &self.msg {
                ui.label(RichText::new(m).color(if *err { p.danger } else { p.muted }));
            }
            if self.report.is_some() && !self.tree.is_empty() {
                ui.add_space(6.0);
                self.result_ui(ui, &p);
            }
        });
        self.confirm_ui(ui.ctx(), &p);
    }

    fn drives_ui(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        theme::titled_card(ui, &p, "Discos", |ui| {
            if cx.sys.disks.is_empty() {
                ui.ctx().request_repaint_after(Duration::from_millis(500)); // sampler stays silent on this tab
                theme::caption(ui, &p, "coletando…");
            }
            let mut act: Option<(String, bool)> = None; // (root, scan?)
            for d in &cx.sys.disks {
                let root = d.label.split(' ').next().unwrap_or("").to_string();
                let used = d.total.saturating_sub(d.avail);
                let u = pct(used, d.total);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&d.label).strong());
                    theme::caption(
                        ui,
                        &p,
                        format!(
                            "{} usados de {} ({u:.0}%) · {} livres",
                            theme::fmt_bytes(used),
                            theme::fmt_bytes(d.total),
                            theme::fmt_bytes(d.avail)
                        ),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(self.job.is_none(), egui::Button::new("Escanear")).clicked() {
                            act = Some((root.clone(), true));
                        }
                        if ui.button("Ver último").clicked() {
                            act = Some((root.clone(), false));
                        }
                    });
                });
                theme::hbar(ui, &p, u / 100.0, p.gauge(u), 8.0);
                ui.add_space(4.0);
            }
            if let Some((root, scan)) = act {
                if scan {
                    self.start(ui.ctx(), &root);
                } else {
                    self.load_cached(&root);
                }
            }
        });
    }

    fn job_ui(&mut self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(ui, p, "Scan", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.root_input)
                        .hint_text(r"Pasta ou disco, ex.: C:\Users")
                        .desired_width(260.0),
                );
                if ui.add_enabled(self.job.is_none(), egui::Button::new("Escanear pasta")).clicked() {
                    let r = self.root_input.clone();
                    self.start(ui.ctx(), &r);
                }
                if ui.checkbox(&mut self.cfg.admin, "Administrador (WizTree: leitura rápida da MFT)").changed() {
                    self.save_cfg();
                }
            });
            match &self.wiz {
                Some(w) => theme::caption(ui, p, format!("WizTree detectado: {}", w.display())),
                None => {
                    ui.horizontal_wrapped(|ui| {
                        theme::caption(ui, p, "WizTree não encontrado: usando o scanner interno (mais lento).");
                        if ui.small_button("Baixar WizTree").clicked() {
                            let _ = open::that_detached(wiztree::DOWNLOAD_URL);
                        }
                    });
                }
            }
            ui.horizontal(|ui| {
                theme::caption(ui, p, "Caminho do WizTree64.exe (opcional)");
                let r = ui.add(egui::TextEdit::singleline(&mut self.cfg.wiztree_path).desired_width(300.0));
                if r.lost_focus() {
                    self.wiz = wiztree::detect(&self.cfg.wiztree_path);
                    self.save_cfg();
                }
            });
            if let Some(j) = &self.job {
                let what = match j.phase.load(Relaxed) {
                    scan::PHASE_WIZTREE => "WizTree escaneando".to_string(),
                    scan::PHASE_PARSE => format!("lendo o CSV: {} linhas", j.rows.load(Relaxed)),
                    _ => format!("scanner interno: {} arquivos", j.rows.load(Relaxed)),
                };
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label(format!("{} · {what} · {}s", j.root, j.started.elapsed().as_secs()));
                    if ui.button("Cancelar").clicked() {
                        j.cancel.store(true, Relaxed);
                    }
                });
            }
        });
    }

    fn result_ui(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(rep) = self.report.clone() else { return };
        theme::caption(
            ui,
            p,
            format!(
                "{} · {} · {} em {} arquivos · {}",
                rep.root,
                rep.source,
                theme::fmt_bytes(rep.total),
                rep.files,
                rep.scanned_at
            ),
        );
        // breadcrumb
        let mut go = None;
        ui.horizontal_wrapped(|ui| {
            for (k, n) in self.tree.crumbs(self.cur).into_iter().enumerate() {
                if k > 0 {
                    ui.label("›");
                }
                if ui.link(&self.tree.nodes[n].name).clicked() {
                    go = Some(n);
                }
            }
            if let Some(par) = self.tree.nodes[self.cur].parent
                && ui.small_button("Subir").clicked()
            {
                go = Some(par);
            }
        });
        ui.add_space(4.0);
        let mut click = None; // folder node clicked in treemap or list
        let mut pick = None; // path selected
        ui.columns(2, |c| {
            let ui = &mut c[0];
            let h = (ui.available_width() * 0.62).clamp(260.0, 520.0);
            click = self.treemap(ui, p, vec2(ui.available_width(), h));
            self.actions_ui(ui, p);
            let ui = &mut c[1];
            theme::titled_card(ui, p, "Maiores pastas", |ui| {
                let mut idx: Vec<usize> = (1..self.tree.nodes.len()).collect();
                idx.sort_by_key(|&i| std::cmp::Reverse(self.tree.nodes[i].size));
                for &i in idx.iter().take(12) {
                    let n = &self.tree.nodes[i];
                    let sel = self.selected.as_deref() == Some(n.path.as_str());
                    if ui.selectable_label(sel, format!("{}   {}", theme::fmt_bytes(n.size), n.path)).clicked() {
                        click = Some(i);
                    }
                }
            });
            ui.add_space(4.0);
            theme::titled_card(ui, p, "Maiores arquivos", |ui| {
                for (path, size) in rep.top_files.iter().take(12) {
                    let sel = self.selected.as_deref() == Some(path.as_str());
                    if ui.selectable_label(sel, format!("{}   {path}", theme::fmt_bytes(*size))).clicked() {
                        pick = Some(path.clone());
                    }
                }
            });
            ui.add_space(4.0);
            theme::titled_card(ui, p, "Tipos de arquivo", |ui| ext_bar(ui, p, &rep));
        });
        if let Some(i) = click.or(go) {
            self.cur = i;
            self.selected = Some(self.tree.nodes[i].path.clone());
        }
        if pick.is_some() {
            self.selected = pick;
        }
    }

    /// Draws the treemap of the current folder; returns a folder node to drill into.
    fn treemap(&mut self, ui: &mut Ui, p: &Palette, size: egui::Vec2) -> Option<usize> {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let items = self.tree.items(self.cur);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0, p.bg);
        painter.rect_stroke(rect, 0, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
        let sizes: Vec<u64> = items.iter().map(|i| i.size).collect();
        let rects = squarify(&sizes, rect.shrink(1.0));
        let hover = resp.hover_pos().and_then(|pos| rects.iter().position(|r| r.contains(pos)));
        for (i, (it, r)) in items.iter().zip(&rects).enumerate() {
            let inner: Rect = r.shrink(1.0);
            if inner.width() < 1.0 || inner.height() < 1.0 {
                continue;
            }
            let base = if it.child.is_some() { 30 + (i as u32 * 29 % 45) as u8 } else { 18 };
            let g = if hover == Some(i) { base + 55 } else { base };
            painter.rect_filled(inner, 0, Color32::from_gray(g));
            if inner.width() > 64.0 && inner.height() > 30.0 {
                let txt = format!("{}\n{}", it.label, theme::fmt_bytes(it.size));
                let galley = painter.layout(
                    txt,
                    FontId::proportional(12.0),
                    if it.child.is_some() { p.text } else { p.muted },
                    inner.width() - 8.0,
                );
                painter.with_clip_rect(inner).galley(inner.left_top() + vec2(4.0, 3.0), galley, p.text);
            }
        }
        let total = self.tree.nodes[self.cur].size.max(1);
        let cur_path = self.tree.nodes[self.cur].path.clone();
        if let Some(h) = hover {
            let it = &items[h];
            let path =
                it.child.map_or_else(|| format!("{cur_path}  (arquivos soltos)"), |c| self.tree.nodes[c].path.clone());
            let text = format!("{path}\n{} ({:.1}%)", theme::fmt_bytes(it.size), 100.0 * it.size as f32 / total as f32);
            let resp2 = resp.clone();
            resp2.on_hover_text_at_pointer(text);
        }
        if items.is_empty() {
            painter.text(rect.center(), Align2::CENTER_CENTER, "pasta vazia", FontId::proportional(14.0), p.muted);
        }
        resp.clicked().then_some(hover).flatten().and_then(|h| items[h].child)
    }

    fn actions_ui(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(sel) = self.selected.clone() else { return };
        ui.add_space(6.0);
        theme::card(ui, p, |ui| {
            ui.label(RichText::new(&sel).monospace());
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(self.wiz.is_some(), egui::Button::new("Abrir no WizTree")).clicked()
                    && let Some(w) = &self.wiz
                {
                    disk::open_in_wiztree(w, &sel);
                }
                if ui.button("Mostrar no Explorador").clicked() {
                    disk::show_in_explorer(&sel);
                }
                if ui.button("Mover para a Lixeira").clicked() {
                    match disk::trash_refusal(&sel, &disk::protected_paths(), &disk::exact_paths()) {
                        Some(why) => self.msg = Some((format!("Bloqueado: {why}."), true)),
                        None => self.confirm = Some(sel.clone()),
                    }
                }
            });
        });
    }

    fn confirm_ui(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(path) = self.confirm.clone() else { return };
        let mut close = false;
        egui::Window::new("Mover para a Lixeira?")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(&path).monospace());
                theme::caption(
                    ui,
                    p,
                    "O item vai para a Lixeira do Windows e pode ser restaurado de lá. Não é exclusão permanente.",
                );
                ui.horizontal(|ui| {
                    if ui.button("Mover para a Lixeira").clicked() {
                        self.msg = Some(match disk::move_to_trash(&path) {
                            Ok(()) => (
                                format!("Movido para a Lixeira: {path}. Escaneie de novo para atualizar os números."),
                                false,
                            ),
                            Err(e) => (format!("Não movido: {e}"), true),
                        });
                        close = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        close = true;
                    }
                });
            });
        if close {
            self.confirm = None;
        }
    }
}

fn ext_bar(ui: &mut Ui, p: &Palette, rep: &Report) {
    let sum: u64 = rep.by_ext.iter().map(|e| e.1).sum();
    if sum == 0 {
        theme::caption(ui, p, "sem dados");
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let mut x = rect.left();
    for (i, (_, s)) in rep.by_ext.iter().enumerate() {
        let w = rect.width() * *s as f32 / sum as f32;
        let r = Rect::from_min_size(egui::pos2(x, rect.top()), vec2(w, rect.height()));
        ui.painter().rect_filled(r.shrink2(vec2(0.5, 0.0)), 0, Color32::from_gray(70 + (i as u32 * 47 % 150) as u8));
        x += w;
    }
    for (e, s) in rep.by_ext.iter().take(8) {
        theme::caption(ui, p, format!(".{e}   {} ({:.0}%)", theme::fmt_bytes(*s), 100.0 * *s as f32 / sum as f32));
    }
}

/// Compact Home card; returns true when "Abrir Disco" was clicked.
#[allow(dead_code)] // wired into Home by the integrator
pub fn disk_card(ui: &mut Ui, cx: &Cx) -> bool {
    let p = cx.pal;
    theme::titled_card(ui, &p, "Discos", |ui| {
        if cx.sys.disks.is_empty() {
            theme::caption(ui, &p, "coletando…");
        }
        for d in cx.sys.disks.iter().take(4) {
            let u = pct(d.total.saturating_sub(d.avail), d.total);
            ui.horizontal(|ui| {
                ui.label(&d.label);
                theme::caption(ui, &p, format!("{u:.0}% · {} livres", theme::fmt_bytes(d.avail)));
            });
            theme::hbar(ui, &p, u / 100.0, p.gauge(u), 6.0);
        }
        ui.add_space(2.0);
        ui.button("Abrir Disco").clicked()
    })
}
