//! "Rede": who is connected to the local network, and the honest way to kick one off — the router.

use super::Cx;
use crate::net::{self, Device, Job};
use crate::store;
use crate::theme::{self, Palette};
use eframe::egui::{self, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

const AUTO_EVERY: Duration = Duration::from_secs(30);

#[derive(Default, Serialize, Deserialize)]
struct NetData {
    /// MAC → the name you gave the device, so it is recognised on the next scan.
    labels: HashMap<String, String>,
    /// OUI (vendor prefix) → manufacturer, cached so each is looked up online only once.
    #[serde(default)]
    vendors: HashMap<String, String>,
    auto: bool,
}

#[derive(Default)]
pub struct NetworkState {
    job: Option<Job>,
    devices: Vec<Device>,
    gateway: String,
    msg: Option<(String, bool)>,
    scanned: bool,
    last: Option<Instant>,
    /// MACs seen in an earlier scan; anything outside it in a later scan is "new".
    known: HashSet<String>,
    fresh: HashSet<String>,
    vendor_job: Option<std::sync::mpsc::Receiver<Vec<(String, String)>>>,
    data: NetData,
    path: PathBuf,
}

impl NetworkState {
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let l = store::load_or_default::<NetData>(&path);
        (Self { data: l.value, path, ..Default::default() }, l.warning)
    }

    fn save(&mut self) {
        self.data.labels.retain(|_, v| !v.trim().is_empty());
        if let Err(e) = store::save_atomic(&self.path, &self.data) {
            self.msg = Some((trf!("Falha ao salvar: {e}", "Could not save: {e}"), true));
        }
    }

    fn start(&mut self) {
        if self.job.is_some() {
            return;
        }
        if self.gateway.trim().is_empty()
            && let Some(ip) = net::local_ipv4()
        {
            self.gateway = net::gateway_guess(ip).to_string();
        }
        self.last = Some(Instant::now());
        self.job = Some(net::start());
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        match job.rx.try_recv() {
            Ok(Ok(d)) => {
                let macs: HashSet<String> = d.iter().filter_map(|x| x.mac.map(|m| net::mac_str(&m))).collect();
                if !self.known.is_empty() {
                    self.fresh = macs.difference(&self.known).cloned().collect();
                }
                self.known.extend(macs);
                self.devices = d;
                self.scanned = true;
                self.job = None;
            }
            Ok(Err(e)) => {
                self.msg = Some((trf!("Falha na busca: {e}", "Scan failed: {e}"), true));
                self.job = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.job = None,
        }
    }

    fn open_router(&mut self) {
        let g = self.gateway.trim();
        if g.is_empty() {
            return;
        }
        if let Err(e) = open::that_detached(format!("http://{g}")) {
            self.msg = Some((trf!("Não consegui abrir o roteador: {e}", "Could not open the router: {e}"), true));
        }
    }

    /// Look up the manufacturer of every device whose OUI we have not cached yet. One request a
    /// second (the registry is rate-limited); only the vendor prefix is sent, never the full MAC.
    fn lookup_vendors(&mut self, ctx: &egui::Context) {
        if self.vendor_job.is_some() {
            return;
        }
        let mut ouis: Vec<String> = self
            .devices
            .iter()
            .filter_map(|d| d.mac.map(|m| net::oui(&m)))
            .filter(|o| !self.data.vendors.contains_key(o))
            .collect();
        ouis.sort();
        ouis.dedup();
        if ouis.is_empty() {
            self.msg =
                Some((tr!("Fabricantes já estão atualizados.", "Vendors are already up to date.").into(), false));
            return;
        }
        let ctx = ctx.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for (i, o) in ouis.iter().enumerate() {
                if i > 0 {
                    std::thread::sleep(Duration::from_millis(1100)); // registry allows ~1 lookup/second
                }
                if let Ok(v) = net::mac_vendor(o) {
                    out.push((o.clone(), v));
                }
            }
            let _ = tx.send(out);
            ctx.request_repaint();
        });
        self.vendor_job = Some(rx);
    }

    fn poll_vendors(&mut self) {
        let Some(rx) = &self.vendor_job else { return };
        match rx.try_recv() {
            Ok(found) => {
                self.data.vendors.extend(found);
                self.vendor_job = None;
                self.save();
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.vendor_job = None,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        self.poll();
        self.poll_vendors();
        if self.vendor_job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(400));
        }
        if self.data.auto && self.job.is_none() && self.last.is_none_or(|t| t.elapsed() >= AUTO_EVERY) {
            self.start();
        }
        if self.job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        } else if self.data.auto {
            ui.ctx().request_repaint_after(AUTO_EVERY);
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            self.controls_ui(ui, &p);
            ui.add_space(6.0);
            if let Some((m, err)) = &self.msg {
                ui.label(RichText::new(m).color(if *err { p.danger } else { p.muted }));
                ui.add_space(4.0);
            }
            self.list_ui(ui, &p);
        });
    }

    fn controls_ui(&mut self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(ui, p, tr!("Rede local", "Local network"), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(self.job.is_none(), egui::Button::new(tr!("Buscar dispositivos", "Scan devices")))
                    .clicked()
                {
                    self.start();
                }
                if ui.checkbox(&mut self.data.auto, tr!("Atualizar sozinho", "Auto refresh")).changed() {
                    self.save();
                }
                if self.scanned
                    && ui
                        .add_enabled(
                            self.vendor_job.is_none() && !self.devices.is_empty(),
                            egui::Button::new(tr!("Descobrir fabricantes", "Find vendors")),
                        )
                        .clicked()
                {
                    self.lookup_vendors(ui.ctx());
                }
                if self.job.is_some() {
                    ui.add(egui::Spinner::new());
                    theme::caption(ui, p, tr!("varrendo a rede…", "sweeping the network…"));
                } else if self.vendor_job.is_some() {
                    ui.add(egui::Spinner::new());
                    theme::caption(ui, p, tr!("consultando fabricantes…", "looking up vendors…"));
                } else if self.scanned {
                    theme::caption(ui, p, trf!("{} dispositivos", "{} devices", self.devices.len()));
                }
            });
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                theme::caption(ui, p, tr!("Roteador", "Router"));
                ui.add(egui::TextEdit::singleline(&mut self.gateway).hint_text("192.168.0.1").desired_width(140.0));
                if ui.button(tr!("Abrir roteador", "Open router")).clicked() {
                    self.open_router();
                }
            });
            theme::caption(
                ui,
                p,
                tr!(
                    "Para desconectar um aparelho, bloqueie-o na página do roteador (filtro de MAC / lista de bloqueio). Copie o MAC aqui e cole lá. É o único jeito seguro e dentro da lei — o Deck não derruba aparelhos dos outros pela força.",
                    "To disconnect a device, block it on the router's page (MAC filter / block list). Copy its MAC here and paste it there. That is the only safe and lawful way — the Deck will not force other people's devices off."
                ),
            );
            theme::caption(
                ui,
                p,
                tr!(
                    "\"Descobrir fabricantes\" consulta um registro online (macvendors.com) enviando só o prefixo do MAC (o bloco do fabricante), nunca o endereço completo.",
                    "\"Find vendors\" queries an online registry (macvendors.com), sending only the MAC prefix (the vendor block), never the full address."
                ),
            );
        });
    }

    fn list_ui(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.scanned && self.job.is_none() {
            theme::caption(
                ui,
                p,
                tr!(
                    "Clique em Buscar dispositivos para ver quem está na rede.",
                    "Click Scan devices to see who is on the network."
                ),
            );
            return;
        }
        let devices = self.devices.clone();
        let gateway = self.gateway.trim().to_string();
        let mut copy: Option<String> = None;
        let mut router = false;
        let mut dirty = false;
        for d in &devices {
            let key = d.mac.map(|m| net::mac_str(&m));
            let is_new = key.as_ref().is_some_and(|k| self.fresh.contains(k));
            let vendor = d.mac.map(|m| net::oui(&m)).and_then(|o| self.data.vendors.get(&o).cloned());
            theme::card(ui, p, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(d.ip.to_string()).strong().monospace());
                    if let Some(n) = &d.name {
                        ui.label(RichText::new(n).color(p.text));
                    }
                    if let Some(v) = &vendor {
                        theme::caption(ui, p, format!("· {v}"));
                    }
                    if d.me {
                        theme::caption(ui, p, tr!("· este PC", "· this PC"));
                    } else if d.ip.to_string() == gateway {
                        theme::caption(ui, p, tr!("· roteador", "· router"));
                    }
                    if is_new {
                        ui.label(RichText::new(tr!("novo", "new")).small().strong().color(p.accent));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !d.me
                            && d.ip.to_string() != gateway
                            && ui.small_button(tr!("Bloquear no roteador", "Block on router")).clicked()
                        {
                            router = true;
                        }
                        if let Some(k) = &key
                            && ui.small_button(tr!("Copiar MAC", "Copy MAC")).clicked()
                        {
                            copy = Some(k.clone());
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| match &key {
                    Some(k) => {
                        let buf = self.data.labels.entry(k.clone()).or_default();
                        if ui
                            .add(
                                egui::TextEdit::singleline(buf).hint_text(tr!("apelido", "label")).desired_width(160.0),
                            )
                            .changed()
                        {
                            dirty = true;
                        }
                        theme::caption(ui, p, k);
                    }
                    None => theme::caption(ui, p, tr!("sem MAC", "no MAC")),
                });
            });
            ui.add_space(3.0);
        }
        if dirty {
            self.save();
        }
        if let Some(m) = copy {
            ui.ctx().copy_text(m);
            self.msg = Some((
                tr!(
                    "MAC copiado. Cole na lista de bloqueio do roteador.",
                    "MAC copied. Paste it into the router's block list."
                )
                .into(),
                false,
            ));
        }
        if router {
            self.open_router();
        }
    }
}
