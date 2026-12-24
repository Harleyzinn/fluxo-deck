//! "Ferramentas": launchers, clipboard history, latency monitor, speed test, QR codes.

use super::Cx;
use crate::store;
use crate::theme::{self, Icon, Palette};
use crate::tools::ToolsCfg;
use crate::tools::clipboard::{ClipWorker, Entry, Kind};
use crate::tools::launcher::{self, Launcher, LauncherData};
use crate::tools::ping::{self, PingWorker};
use crate::tools::qr;
use crate::tools::speed::{self, SpeedTest};
use eframe::egui::{self, RichText, Ui, vec2};
use std::collections::VecDeque;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Launchers,
    Clipboard,
    Ping,
    Speed,
    Qr,
}

pub struct ToolsState {
    section: Section,
    cfg: ToolsCfg,
    cfg_path: PathBuf,
    launchers: LauncherData,
    launch_path: PathBuf,
    edit: Launcher,
    editing: Option<usize>,
    msg: Option<String>,
    clip: ClipWorker,
    search: String,
    ping: PingWorker,
    new_host: String,
    speed: SpeedTest,
    qr: QrUi,
}

#[derive(Default)]
struct QrUi {
    text: String,
    network: String,
    password: String,
    wifi: bool,
    /// what the picture shows
    drawn: String,
    pic: Option<Result<egui::TextureHandle, String>>,
}

impl ToolsState {
    pub fn new(ctx: &egui::Context) -> (Self, Vec<String>) {
        let dir = store::data_dir();
        let mut warns = Vec::new();
        let c = store::load_or_default::<ToolsCfg>(&dir.join("tools.json"));
        warns.extend(c.warning);
        let l = store::load_or_default::<LauncherData>(&dir.join("tools_launchers.json"));
        warns.extend(l.warning);
        let (clip, w) = ClipWorker::start(ctx.clone(), dir.clone(), c.value.clip_capture, c.value.clip_save);
        warns.extend(w);
        let ping = PingWorker::start(ctx.clone(), c.value.ping_hosts.clone(), c.value.ping_enabled);
        let (speed, w) = SpeedTest::load(dir.join("speed.json"));
        warns.extend(w);
        let s = Self {
            section: Section::Launchers,
            cfg: c.value,
            cfg_path: dir.join("tools.json"),
            launchers: l.value,
            launch_path: dir.join("tools_launchers.json"),
            edit: Launcher::default(),
            editing: None,
            msg: None,
            clip,
            search: String::new(),
            ping,
            new_host: String::new(),
            speed,
            qr: QrUi::default(),
        };
        (s, warns)
    }

    pub fn stop(&self) {
        self.clip.stop();
        self.ping.stop();
    }

    pub fn launcher_names(&self) -> Vec<String> {
        self.launchers.items.iter().map(|l| l.name.clone()).collect()
    }

    pub fn launch(&self, i: usize) -> Result<(), String> {
        self.launchers.items.get(i).map_or(Ok(()), launcher::launch)
    }

    pub fn open_ping(&mut self) {
        self.section = Section::Ping;
    }

    pub fn open_qr(&mut self, text: String) {
        self.section = Section::Qr;
        self.qr.wifi = false;
        self.qr.text = text;
    }

    fn save_cfg(&mut self) {
        if let Err(e) = store::save_atomic(&self.cfg_path, &self.cfg) {
            self.msg = Some(trf!("Falha ao salvar: {e}", "Could not save: {e}"));
        }
    }

    fn save_launchers(&mut self) {
        if let Err(e) = store::save_atomic(&self.launch_path, &self.launchers) {
            self.msg = Some(trf!("Falha ao salvar atalhos: {e}", "Could not save the shortcuts: {e}"));
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        ui.horizontal(|ui| {
            for (s, name) in [
                (Section::Launchers, tr!("Atalhos", "Shortcuts")),
                (Section::Clipboard, tr!("Área de transferência", "Clipboard")),
                (Section::Ping, tr!("Latência", "Latency")),
                (Section::Speed, tr!("Velocidade", "Speed")),
                (Section::Qr, "QR code"),
            ] {
                ui.selectable_value(&mut self.section, s, name);
            }
            if let Some(m) = &self.msg {
                ui.label(RichText::new(m).small().color(p.danger));
            }
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.section {
            Section::Launchers => self.launchers_ui(ui, &p),
            Section::Clipboard => self.clipboard_ui(ui, &p),
            Section::Ping => self.ping_ui(ui, &p),
            Section::Speed => self.speed_ui(ui, &p),
            Section::Qr => self.qr.show(ui, &p),
        });
        // the ping worker also needs to know the section is on screen; clipboard repaints likewise
        match self.section {
            Section::Ping => self.ping.touch(),
            Section::Clipboard => self.clip.shared.seen.touch(),
            Section::Launchers | Section::Speed | Section::Qr => {}
        }
    }

    // ---------------------------------------------------------------- launchers
    fn launchers_ui(&mut self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(
            ui,
            p,
            if self.editing.is_some() {
                tr!("Editar atalho", "Edit shortcut")
            } else {
                tr!("Novo atalho", "New shortcut")
            },
            |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.edit.name)
                            .hint_text(tr!("Nome", "Name"))
                            .desired_width(140.0),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.edit.target)
                            .hint_text(tr!("Arquivo, pasta, URL ou programa", "File, folder, URL or program"))
                            .desired_width((ui.available_width() - 260.0).max(120.0)),
                    );
                    ui.checkbox(&mut self.edit.admin, tr!("Administrador", "Administrator"));
                    let ok = !self.edit.name.trim().is_empty() && !self.edit.target.trim().is_empty();
                    if ui
                        .add_enabled(
                            ok,
                            egui::Button::new(if self.editing.is_some() {
                                tr!("Salvar", "Save")
                            } else {
                                tr!("Adicionar", "Add")
                            }),
                        )
                        .clicked()
                    {
                        let l = Launcher {
                            name: self.edit.name.trim().into(),
                            target: self.edit.target.trim().into(),
                            admin: self.edit.admin,
                        };
                        match self.editing.take() {
                            Some(i) if i < self.launchers.items.len() => self.launchers.items[i] = l,
                            _ => self.launchers.items.push(l),
                        }
                        self.edit = Launcher::default();
                        self.save_launchers();
                    }
                    if self.editing.is_some() && ui.button(tr!("Cancelar", "Cancel")).clicked() {
                        self.editing = None;
                        self.edit = Launcher::default();
                    }
                });
            },
        );
        ui.add_space(6.0);
        if self.launchers.items.is_empty() {
            theme::caption(
                ui,
                p,
                tr!(
                    "Nenhum atalho ainda. Clique com o botão direito num atalho para editar ou remover.",
                    "No shortcuts yet. Right-click a shortcut to edit or remove it."
                ),
            );
        }
        let (mut run, mut edit, mut del) = (None, None, None);
        ui.horizontal_wrapped(|ui| {
            for (i, l) in self.launchers.items.iter().enumerate() {
                let label = if l.admin { format!("{}\nadmin", l.name) } else { l.name.clone() };
                let r = ui.add_sized([170.0, 54.0], egui::Button::new(label)).on_hover_text(&l.target);
                if r.clicked() {
                    run = Some(i);
                }
                r.context_menu(|ui| {
                    if ui.button(tr!("Editar", "Edit")).clicked() {
                        edit = Some(i);
                        ui.close();
                    }
                    if ui.button(tr!("Remover", "Remove")).clicked() {
                        del = Some(i);
                        ui.close();
                    }
                });
            }
        });
        if let Some(i) = run {
            self.msg = launcher::launch(&self.launchers.items[i]).err();
        }
        if let Some(i) = edit {
            self.edit = self.launchers.items[i].clone();
            self.editing = Some(i);
        }
        if let Some(i) = del {
            self.launchers.items.remove(i);
            self.editing = None;
            self.save_launchers();
        }
    }

    // ---------------------------------------------------------------- clipboard
    fn clipboard_ui(&mut self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(
            ui,
            p,
            tr!("Histórico (últimas 50 cópias de texto)", "History (last 50 text copies)"),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    let mut cap = self.cfg.clip_capture;
                    if ui.checkbox(&mut cap, tr!("Capturar", "Capture")).changed() {
                        self.cfg.clip_capture = cap;
                        self.clip.set_capture(cap);
                        self.save_cfg();
                    }
                    let mut save = self.cfg.clip_save;
                    if ui.checkbox(&mut save, tr!("Salvar histórico em disco", "Save the history to disk")).changed() {
                        self.cfg.clip_save = save;
                        self.clip.shared.set_save(save);
                        self.save_cfg();
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text(tr!("Buscar…", "Search…"))
                            .desired_width(160.0),
                    );
                    if ui.button(tr!("Limpar (mantém fixados)", "Clear (keeps pinned)")).clicked() {
                        self.clip.shared.edit(|l| l.retain(|e| e.pinned));
                    }
                });
                theme::caption(
                    ui,
                    p,
                    tr!(
                        "Senhas de gerenciadores (formatos marcados como sensíveis) nunca são guardadas. Imagens aparecem só como tamanho.",
                        "Passwords from managers (formats marked as sensitive) are never kept. Images appear only as a size."
                    ),
                );
                ui.add_space(6.0);
                let q = self.search.to_lowercase();
                let items: Vec<(usize, Entry)> = self.clip.shared.items().into_iter().enumerate().collect();
                let (mut pinned, mut rest): (Vec<_>, Vec<_>) = items.into_iter().partition(|(_, e)| e.pinned);
                pinned.append(&mut rest);
                let (mut copy, mut toggle, mut del) = (None, None, None);
                let mut shown = 0;
                for (i, e) in &pinned {
                    let (text, label) = match &e.kind {
                        Kind::Text(t) => (
                            Some(t),
                            t.lines()
                                .find(|l| !l.trim().is_empty())
                                .unwrap_or("")
                                .chars()
                                .take(110)
                                .collect::<String>(),
                        ),
                        Kind::Image { w, h, .. } => (None, trf!("[imagem {w}x{h}]", "[image {w}x{h}]")),
                    };
                    if !q.is_empty()
                        && !label.to_lowercase().contains(&q)
                        && !text.is_some_and(|t| t.to_lowercase().contains(&q))
                    {
                        continue;
                    }
                    shown += 1;
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(if e.pinned { tr!("Fixado", "Pinned") } else { tr!("Fixar", "Pin") })
                            .clicked()
                        {
                            toggle = Some(*i);
                        }
                        theme::caption(ui, p, &e.at);
                        let mut t = RichText::new(label);
                        if e.pinned {
                            t = t.strong();
                        }
                        if text.is_some() {
                            if ui
                                .add(egui::Label::new(t).sense(egui::Sense::click()).truncate())
                                .on_hover_text(tr!("Clique para copiar de volta", "Click to copy it back"))
                                .clicked()
                            {
                                copy = text.cloned();
                            }
                        } else {
                            ui.label(t.color(p.muted));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::icon_button(ui, p, Icon::Trash, true).clicked() {
                                del = Some(*i);
                            }
                        });
                    });
                }
                if shown == 0 {
                    theme::caption(ui, p, tr!("Nada aqui ainda.", "Nothing here yet."));
                }
                if let Some(t) = copy {
                    ui.ctx().copy_text(t);
                }
                if let Some(i) = toggle {
                    self.clip.shared.edit(|l| {
                        if let Some(e) = l.get_mut(i) {
                            e.pinned = !e.pinned;
                        }
                    });
                }
                if let Some(i) = del {
                    self.clip.shared.edit(|l| {
                        if i < l.len() {
                            l.remove(i);
                        }
                    });
                }
            },
        );
    }

    // ---------------------------------------------------------------- ping
    fn ping_ui(&mut self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(ui, p, "Hosts", |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut on = self.cfg.ping_enabled;
                if ui.checkbox(&mut on, tr!("Ativo (ping a cada 2 s)", "Active (ping every 2 s)")).changed() {
                    self.cfg.ping_enabled = on;
                    self.ping.set_enabled(on);
                    self.save_cfg();
                }
                let mut remove = None;
                for (i, h) in self.cfg.ping_hosts.iter().enumerate() {
                    ui.label(h);
                    if theme::icon_button(ui, p, Icon::Close, true).clicked() {
                        remove = Some(i);
                    }
                }
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.new_host)
                        .hint_text(tr!("host ou IP", "host or IP"))
                        .desired_width(140.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let h = self.new_host.trim().to_string();
                let valid = !h.is_empty()
                    && h.len() < 100
                    && !h.contains(char::is_whitespace)
                    && !self.cfg.ping_hosts.contains(&h);
                if (ui.add_enabled(valid, egui::Button::new(tr!("Adicionar", "Add"))).clicked() || (enter && valid))
                    && self.cfg.ping_hosts.len() < 8
                {
                    self.cfg.ping_hosts.push(h);
                    self.new_host.clear();
                    self.sync_hosts();
                }
                if let Some(i) = remove {
                    self.cfg.ping_hosts.remove(i);
                    self.sync_hosts();
                }
            });
        });
        ui.add_space(6.0);
        let series = self.ping.snapshot();
        if series.is_empty() {
            theme::caption(
                ui,
                p,
                if self.cfg.ping_enabled { tr!("Medindo…", "Measuring…") } else { tr!("Pausado.", "Paused.") },
            );
        }
        for s in &series {
            theme::titled_card(ui, p, &s.host, |ui| ping_body(ui, p, &s.samples));
            ui.add_space(4.0);
        }
    }

    // ---------------------------------------------------------------- speed
    fn speed_ui(&mut self, ui: &mut Ui, p: &Palette) {
        let s = self.speed.snapshot();
        theme::titled_card(ui, p, tr!("Velocidade da internet", "Internet speed"), |ui| {
            ui.horizontal(|ui| {
                if ui.add_enabled(s.phase.is_none(), egui::Button::new(tr!("Testar agora", "Test now"))).clicked() {
                    self.speed.start(ui.ctx().clone());
                }
                theme::caption(ui, p, s.phase.unwrap_or(tr!("leva uns 15 segundos", "takes about 15 seconds")));
            });
            ui.add_space(6.0);
            ui.columns(3, |c| {
                for (ui, (name, v, unit)) in c.iter_mut().zip([
                    ("Download", s.now.down, "Mbps"),
                    ("Upload", s.now.up, "Mbps"),
                    (tr!("Resposta", "Response"), s.now.ping, "ms"),
                ]) {
                    ui.label(RichText::new(name).color(p.muted));
                    let text = if v > 0.0 { format!("{} {unit}", speed_number(v)) } else { "–".into() };
                    ui.label(theme::big(text, 34.0, p.text));
                }
            });
            if let Some(e) = &s.err {
                ui.label(RichText::new(e).small().color(p.danger));
            }
            theme::caption(
                ui,
                p,
                trf!(
                    "Usa os servidores da Cloudflare e gasta até {} MB em conexões rápidas. Só roda quando você clica.",
                    "Uses Cloudflare's servers and up to {} MB on fast connections. Only runs when you click.",
                    2 * speed::MAX_MB
                ),
            );
        });
        if s.past.is_empty() {
            return;
        }
        ui.add_space(6.0);
        theme::titled_card(ui, p, tr!("Testes anteriores", "Previous tests"), |ui| {
            egui::Grid::new("speed_past").num_columns(4).spacing([32.0, 6.0]).show(ui, |ui| {
                for h in [tr!("Quando", "When"), "Download", "Upload", tr!("Resposta", "Response")] {
                    theme::caption(ui, p, h);
                }
                ui.end_row();
                for o in &s.past {
                    let when = chrono::DateTime::from_timestamp(o.ts, 0).map(|t| {
                        t.with_timezone(&chrono::Local).format(tr!("%d/%m %H:%M", "%b %-d %H:%M")).to_string()
                    });
                    ui.label(RichText::new(when.unwrap_or_default()).color(p.muted));
                    ui.label(format!("{} Mbps", speed_number(o.down)));
                    ui.label(format!("{} Mbps", speed_number(o.up)));
                    ui.label(format!("{} ms", speed_number(o.ping)));
                    ui.end_row();
                }
            });
        });
    }

    fn sync_hosts(&mut self) {
        self.ping.set_hosts(self.cfg.ping_hosts.clone());
        self.save_cfg();
    }

    /// Compact card for Home.
    #[allow(dead_code)] // wired into Home by the integrator
    pub fn ping_card(&self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        self.ping.touch();
        theme::titled_card(ui, &p, tr!("Latência", "Latency"), |ui| {
            let series = self.ping.snapshot();
            if series.is_empty() {
                theme::caption(
                    ui,
                    &p,
                    if self.cfg.ping_enabled {
                        tr!("medindo…", "measuring…")
                    } else {
                        tr!("pausado (aba Ferramentas)", "paused (Tools tab)")
                    },
                );
            }
            for s in series.iter().take(2) {
                ui.horizontal(|ui| {
                    ui.label(&s.host);
                    match ping::stats(&s.samples) {
                        Some(st) => ui.label(
                            RichText::new(st.last.map_or(tr!("perdido", "lost").into(), |v| format!("{v:.0} ms")))
                                .strong(),
                        ),
                        None => ui.label("-"),
                    };
                });
                theme::sparkline(ui, &p, &to_plot(&s.samples), vec2(ui.available_width(), 24.0), p.ok, None);
            }
        });
    }
}

impl QrUi {
    fn show(&mut self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(ui, p, "QR code", |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.wifi, false, tr!("Link ou texto", "Link or text"));
                ui.selectable_value(&mut self.wifi, true, "Wi-Fi");
            });
            if self.wifi {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.network)
                            .hint_text(tr!("Nome da rede", "Network name"))
                            .desired_width(200.0),
                    );
                    let hint = tr!("Senha (vazio = rede aberta)", "Password (empty = open network)");
                    let pass = egui::TextEdit::singleline(&mut self.password).password(true);
                    ui.add(pass.hint_text(hint).desired_width(220.0));
                });
            } else {
                ui.add(
                    egui::TextEdit::multiline(&mut self.text)
                        .hint_text(tr!("Cole um link ou escreva um texto", "Paste a link or write some text"))
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
            }
            theme::caption(
                ui,
                p,
                tr!(
                    "Aponte a câmera do celular para o código. Feito no seu PC; nada é enviado nem salvo.",
                    "Point your phone's camera at the code. Made on your PC; nothing is sent or saved."
                ),
            );
        });
        let content = match self.wifi {
            true if self.network.trim().is_empty() => String::new(),
            true => qr::wifi(self.network.trim(), &self.password),
            false => self.text.trim().to_string(),
        };
        if content.is_empty() {
            self.pic = None;
            self.drawn.clear();
            return;
        }
        if self.drawn != content {
            let img = qr::image(&content);
            self.pic = Some(img.map(|i| ui.ctx().load_texture("qr", i, egui::TextureOptions::NEAREST)));
            self.drawn = content;
        }
        ui.add_space(8.0);
        match &self.pic {
            Some(Ok(t)) => {
                // whole pixels per module keep the edges sharp
                let room = ui.available_width().min(ui.clip_rect().bottom() - ui.cursor().top()).clamp(160.0, 420.0);
                let side = t.resolution()[0] as f32;
                ui.image((t.id(), egui::Vec2::splat(side * (room / side).floor().max(1.0))));
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(p.danger));
            }
            None => {}
        }
    }
}

fn speed_number(v: f64) -> String {
    if v < 10.0 { crate::lang::decimal(format!("{v:.1}")) } else { format!("{v:.0}") }
}

fn to_plot(s: &VecDeque<Option<f32>>) -> VecDeque<f32> {
    s.iter().map(|v| v.unwrap_or(0.0)).collect()
}

fn ping_body(ui: &mut Ui, p: &Palette, samples: &VecDeque<Option<f32>>) {
    let Some(st) = ping::stats(samples) else {
        theme::caption(ui, p, tr!("medindo…", "measuring…"));
        return;
    };
    ui.horizontal(|ui| {
        ui.label(theme::big(st.last.map_or(tr!("perdido", "lost").into(), |v| format!("{v:.0} ms")), 26.0, p.text));
        ui.vertical(|ui| {
            theme::caption(
                ui,
                p,
                trf!("perda {:.0}% · jitter {:.1} ms", "loss {:.0}% · jitter {:.1} ms", st.loss, st.jitter),
            );
            theme::caption(
                ui,
                p,
                trf!(
                    "min {:.0} · média {:.0} · máx {:.0} ms ({} amostras)",
                    "min {:.0} · avg {:.0} · max {:.0} ms ({} samples)",
                    st.min,
                    st.avg,
                    st.max,
                    samples.len()
                ),
            );
        });
    });
    theme::sparkline(ui, p, &to_plot(samples), vec2(ui.available_width(), 56.0), p.accent, None);
}
