//! "Rede": who is connected to the local network, and the honest way to kick one off — the router.

use super::Cx;
use crate::net::{self, Device, Job};
use crate::theme::{self, Palette};
use eframe::egui::{self, RichText, Ui};
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

#[derive(Default)]
pub struct NetworkState {
    job: Option<Job>,
    devices: Vec<Device>,
    gateway: String,
    msg: Option<(String, bool)>,
    scanned: bool,
}

impl NetworkState {
    fn start(&mut self) {
        if self.job.is_some() {
            return;
        }
        if self.gateway.trim().is_empty()
            && let Some(ip) = net::local_ipv4()
        {
            self.gateway = net::gateway_guess(ip).to_string();
        }
        self.msg = None;
        self.job = Some(net::start());
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        match job.rx.try_recv() {
            Ok(Ok(d)) => {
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

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        self.poll();
        if self.job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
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
                if self.job.is_some() {
                    ui.add(egui::Spinner::new());
                    theme::caption(ui, p, tr!("varrendo a rede…", "sweeping the network…"));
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
        let gateway = self.gateway.trim().to_string();
        let mut copy: Option<String> = None;
        let mut router = false;
        for d in &self.devices {
            theme::card(ui, p, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(d.ip.to_string()).strong().monospace());
                    match &d.mac {
                        Some(m) => ui.label(RichText::new(net::mac_str(m)).monospace().color(p.muted)),
                        None => ui.label(RichText::new("—").color(p.muted)),
                    };
                    if d.me {
                        theme::caption(ui, p, tr!("· este PC", "· this PC"));
                    } else if d.ip.to_string() == gateway {
                        theme::caption(ui, p, tr!("· roteador", "· router"));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !d.me
                            && d.ip.to_string() != gateway
                            && ui.small_button(tr!("Bloquear no roteador", "Block on router")).clicked()
                        {
                            router = true;
                        }
                        if let Some(m) = &d.mac
                            && ui.small_button(tr!("Copiar MAC", "Copy MAC")).clicked()
                        {
                            copy = Some(net::mac_str(m));
                        }
                    });
                });
            });
            ui.add_space(3.0);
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
