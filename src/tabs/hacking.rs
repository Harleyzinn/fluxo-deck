//! "Hacking": a small, lawful security toolkit — scan your own machines' ports, check whether a
//! password has leaked (without sending the password), generate strong ones, and a CTF-style
//! encode/decode box. Nothing here attacks other people's devices: no forced disconnect, no traffic
//! capture, no credential cracking. It is for your own network, your own PC and learning.

use super::Cx;
use crate::store;
use crate::theme::{self, Palette};
use crate::weather::http_get;
use base64::Engine;
use eframe::egui::{self, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

const THREADS: usize = 16;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(600);

/// Well-known TCP ports and the service usually behind them, shown when one is open.
const COMMON: &[(u16, &str)] = &[
    (21, "FTP"),
    (22, "SSH"),
    (23, "Telnet"),
    (25, "SMTP"),
    (53, "DNS"),
    (80, "HTTP"),
    (110, "POP3"),
    (135, "RPC"),
    (139, "NetBIOS"),
    (143, "IMAP"),
    (443, "HTTPS"),
    (445, "SMB"),
    (587, "SMTP"),
    (993, "IMAPS"),
    (995, "POP3S"),
    (1433, "MSSQL"),
    (1521, "Oracle"),
    (3306, "MySQL"),
    (3389, "RDP"),
    (5432, "Postgres"),
    (5900, "VNC"),
    (6379, "Redis"),
    (8000, "HTTP"),
    (8080, "HTTP"),
    (8443, "HTTPS"),
    (8888, "HTTP"),
    (9000, "HTTP"),
    (27017, "MongoDB"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sec {
    Ports,
    Lookup,
    Pass,
    Toolkit,
}

#[derive(Clone)]
struct Port {
    num: u16,
    service: &'static str,
}

struct PortJob {
    rx: Receiver<Result<Vec<Port>, String>>,
}

#[derive(Default, Serialize, Deserialize)]
struct HackData {
    /// last host typed in the port scanner, so it comes back next time
    host: String,
}

pub struct HackingState {
    sec: Sec,
    data: HackData,
    path: PathBuf,
    port_job: Option<PortJob>,
    ports: Vec<Port>,
    scanned: Option<String>,
    port_msg: Option<String>,
    port_spec: String,
    pw: String,
    pw_show: bool,
    gen_len: usize,
    gen_symbols: bool,
    pwned_job: Option<Receiver<Result<u64, String>>>,
    pwned: Option<Result<u64, String>>,
    text: String,
    lk_host: String,
    dns_job: Option<Receiver<Result<Vec<String>, String>>>,
    dns_res: Option<Result<Vec<String>, String>>,
    lk_mac: String,
    mac_job: Option<Receiver<Result<String, String>>>,
    mac_res: Option<Result<String, String>>,
    wh_dom: String,
    wh_job: Option<Receiver<Result<String, String>>>,
    wh_res: Option<Result<String, String>>,
}

impl HackingState {
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let l = store::load_or_default::<HackData>(&path);
        let s = Self {
            sec: Sec::Ports,
            data: l.value,
            path,
            port_job: None,
            ports: Vec::new(),
            scanned: None,
            port_msg: None,
            port_spec: String::new(),
            pw: String::new(),
            pw_show: false,
            gen_len: 16,
            gen_symbols: true,
            pwned_job: None,
            pwned: None,
            text: String::new(),
            lk_host: String::new(),
            dns_job: None,
            dns_res: None,
            lk_mac: String::new(),
            mac_job: None,
            mac_res: None,
            wh_dom: String::new(),
            wh_job: None,
            wh_res: None,
        };
        (s, l.warning)
    }

    fn save(&mut self) {
        if let Err(e) = store::save_atomic(&self.path, &self.data) {
            self.port_msg = Some(trf!("Falha ao salvar: {e}", "Could not save: {e}"));
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        ui.horizontal(|ui| {
            for (s, name) in [
                (Sec::Ports, tr!("Portas", "Ports")),
                (Sec::Lookup, tr!("Consulta", "Lookup")),
                (Sec::Pass, tr!("Senhas", "Passwords")),
                (Sec::Toolkit, tr!("Caixa CTF", "CTF box")),
            ] {
                ui.selectable_value(&mut self.sec, s, name);
            }
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.sec {
            Sec::Ports => self.ports_ui(ui, &p),
            Sec::Lookup => self.lookup_ui(ui, &p),
            Sec::Pass => self.pass_ui(ui, &p),
            Sec::Toolkit => self.toolkit_ui(ui, &p),
        });
    }

    // --- Ports -----------------------------------------------------------------

    fn scan(&mut self, host: String) {
        let host = host.trim().to_string();
        if host.is_empty() || self.port_job.is_some() {
            return;
        }
        let ports = match parse_ports(&self.port_spec) {
            Some(p) => p,
            None if self.port_spec.trim().is_empty() => COMMON.iter().map(|(n, _)| *n).collect(),
            None => {
                self.port_msg = Some(
                    tr!("Portas inválidas (use 80, 443 ou 3000-3010).", "Invalid ports (use 80, 443 or 3000-3010).")
                        .into(),
                );
                return;
            }
        };
        self.port_msg = None;
        self.ports.clear();
        self.scanned = Some(host.clone());
        self.port_job = Some(scan_ports(host, ports));
    }

    fn poll_ports(&mut self) {
        let Some(job) = &self.port_job else { return };
        match job.rx.try_recv() {
            Ok(Ok(v)) => {
                self.ports = v;
                self.port_job = None;
            }
            Ok(Err(e)) => {
                self.port_msg = Some(e);
                self.scanned = None;
                self.port_job = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.port_job = None,
        }
    }

    fn ports_ui(&mut self, ui: &mut Ui, p: &Palette) {
        self.poll_ports();
        if self.port_job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let mut go = None;
        theme::titled_card(ui, p, tr!("Scan de portas", "Port scan"), |ui| {
            ui.horizontal_wrapped(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.data.host)
                        .hint_text(tr!("IP ou host (ex: 192.168.0.1)", "IP or host (e.g. 192.168.0.1)"))
                        .desired_width(220.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = !self.data.host.trim().is_empty() && self.port_job.is_none();
                if ui.add_enabled(ok, egui::Button::new(tr!("Escanear", "Scan"))).clicked() || (enter && ok) {
                    go = Some(self.data.host.clone());
                }
                if ui.add_enabled(self.port_job.is_none(), egui::Button::new(tr!("Este PC", "This PC"))).clicked() {
                    self.data.host = "127.0.0.1".into();
                    go = Some("127.0.0.1".into());
                }
                if self.port_job.is_some() {
                    ui.add(egui::Spinner::new());
                }
            });
            ui.horizontal_wrapped(|ui| {
                theme::caption(ui, p, tr!("Portas", "Ports"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.port_spec)
                        .hint_text(tr!("comuns · ou 80,443 · ou 3000-3010", "common · or 80,443 · or 3000-3010"))
                        .desired_width(220.0),
                );
            });
            theme::caption(
                ui,
                p,
                tr!(
                    "Veja quais portas estão abertas num aparelho (as conhecidas, ou as que você digitar). Use só na sua própria rede. Aberto não quer dizer vulnerável — serve para você saber o que está exposto e fechar o que não usa.",
                    "See which ports are open on a device (the well-known ones, or the ones you type). Use it only on your own network. Open does not mean vulnerable — it is so you know what is exposed and can close what you do not use."
                ),
            );
        });
        if let Some(h) = go {
            self.scan(h);
            self.save();
        }
        ui.add_space(6.0);
        if let Some(e) = &self.port_msg {
            ui.label(RichText::new(e).color(p.danger));
            return;
        }
        let Some(host) = self.scanned.clone() else {
            theme::caption(ui, p, tr!("Digite um host e clique em Escanear.", "Type a host and click Scan."));
            return;
        };
        if self.port_job.is_some() {
            theme::caption(ui, p, trf!("varrendo {}…", "scanning {}…", host));
            return;
        }
        if self.ports.is_empty() {
            theme::caption(
                ui,
                p,
                trf!("Nenhuma porta conhecida aberta em {}.", "No well-known port open on {}.", host),
            );
            return;
        }
        theme::caption(ui, p, trf!("{} · {} portas abertas", "{} · {} open ports", host, self.ports.len()));
        ui.add_space(4.0);
        for port in &self.ports.clone() {
            theme::card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(port.num.to_string()).strong().monospace());
                    theme::caption(ui, p, port.service);
                });
            });
            ui.add_space(3.0);
        }
    }

    // --- Lookup (DNS + MAC vendor) ---------------------------------------------

    fn lookup_ui(&mut self, ui: &mut Ui, p: &Palette) {
        if let Some(rx) = &self.dns_job
            && let Ok(r) = rx.try_recv()
        {
            self.dns_res = Some(r);
            self.dns_job = None;
        }
        if let Some(rx) = &self.mac_job
            && let Ok(r) = rx.try_recv()
        {
            self.mac_res = Some(r);
            self.mac_job = None;
        }
        if let Some(rx) = &self.wh_job
            && let Ok(r) = rx.try_recv()
        {
            self.wh_res = Some(r);
            self.wh_job = None;
        }
        if self.dns_job.is_some() || self.mac_job.is_some() || self.wh_job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        theme::titled_card(ui, p, tr!("DNS — resolver host", "DNS — resolve host"), |ui| {
            ui.horizontal_wrapped(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.lk_host)
                        .hint_text(tr!("nome do site (ex: roblox.com)", "site name (e.g. roblox.com)"))
                        .desired_width(220.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = !self.lk_host.trim().is_empty() && self.dns_job.is_none();
                if ui.add_enabled(ok, egui::Button::new(tr!("Resolver", "Resolve"))).clicked() || (enter && ok) {
                    let host = self.lk_host.trim().to_string();
                    self.dns_res = None;
                    let (tx, rx) = std::sync::mpsc::channel();
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(resolve_host(&host));
                        ctx.request_repaint();
                    });
                    self.dns_job = Some(rx);
                }
                if self.dns_job.is_some() {
                    ui.add(egui::Spinner::new());
                }
            });
            match &self.dns_res {
                Some(Ok(ips)) => {
                    for ip in ips {
                        ui.label(RichText::new(ip).monospace());
                    }
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(p.danger));
                }
                None => {}
            }
        });
        ui.add_space(6.0);
        theme::titled_card(ui, p, tr!("Fabricante de um MAC", "Vendor of a MAC"), |ui| {
            ui.horizontal_wrapped(|ui| {
                let r =
                    ui.add(egui::TextEdit::singleline(&mut self.lk_mac).hint_text("AA:BB:CC:…").desired_width(220.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = to_oui(&self.lk_mac).is_some() && self.mac_job.is_none();
                if (ui.add_enabled(ok, egui::Button::new(tr!("Buscar", "Look up"))).clicked() || (enter && ok))
                    && let Some(oui) = to_oui(&self.lk_mac)
                {
                    self.mac_res = None;
                    let (tx, rx) = std::sync::mpsc::channel();
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::net::mac_vendor(&oui));
                        ctx.request_repaint();
                    });
                    self.mac_job = Some(rx);
                }
                if self.mac_job.is_some() {
                    ui.add(egui::Spinner::new());
                }
            });
            match &self.mac_res {
                Some(Ok(v)) => {
                    ui.label(RichText::new(v).strong());
                }
                Some(Err(_)) => {
                    ui.label(RichText::new(tr!("fabricante não encontrado", "vendor not found")).color(p.muted));
                }
                None => {}
            }
            theme::caption(
                ui,
                p,
                tr!(
                    "Consulta o registro macvendors.com só com o prefixo (os 3 primeiros bytes).",
                    "Queries the macvendors.com registry with the prefix only (the first 3 bytes)."
                ),
            );
        });
        ui.add_space(6.0);
        theme::titled_card(ui, p, tr!("WHOIS de domínio", "Domain WHOIS"), |ui| {
            ui.horizontal_wrapped(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.wh_dom)
                        .hint_text(tr!("domínio (ex: roblox.com)", "domain (e.g. roblox.com)"))
                        .desired_width(220.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = self.wh_dom.contains('.') && self.wh_job.is_none();
                if ui.add_enabled(ok, egui::Button::new(tr!("Consultar", "Look up"))).clicked() || (enter && ok) {
                    let dom = self.wh_dom.trim().to_string();
                    self.wh_res = None;
                    let (tx, rx) = std::sync::mpsc::channel();
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(whois(&dom));
                        ctx.request_repaint();
                    });
                    self.wh_job = Some(rx);
                }
                if self.wh_job.is_some() {
                    ui.add(egui::Spinner::new());
                }
            });
            match &self.wh_res {
                Some(Ok(text)) => {
                    if ui.small_button(tr!("Copiar", "Copy")).clicked() {
                        ui.ctx().copy_text(text.clone());
                    }
                    egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, false]).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(text).small().monospace()).wrap());
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(p.danger));
                }
                None => {}
            }
        });
    }

    // --- Passwords -------------------------------------------------------------

    fn poll_pwned(&mut self) {
        let Some(rx) = &self.pwned_job else { return };
        match rx.try_recv() {
            Ok(r) => {
                self.pwned = Some(r);
                self.pwned_job = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.pwned_job = None,
        }
    }

    fn pass_ui(&mut self, ui: &mut Ui, p: &Palette) {
        self.poll_pwned();
        if self.pwned_job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        theme::titled_card(
            ui,
            p,
            tr!("Senha vazada? (Have I Been Pwned)", "Leaked password? (Have I Been Pwned)"),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.pw)
                            .password(!self.pw_show)
                            .hint_text(tr!("senha para testar", "password to test"))
                            .desired_width(220.0),
                    );
                    ui.checkbox(&mut self.pw_show, tr!("mostrar", "show"));
                    let ok = !self.pw.is_empty() && self.pwned_job.is_none();
                    if ui.add_enabled(ok, egui::Button::new(tr!("Verificar", "Check"))).clicked() {
                        let pw = self.pw.clone();
                        self.pwned = None;
                        let (tx, rx) = std::sync::mpsc::channel();
                        let ctx = ui.ctx().clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(pwned_count(&pw));
                            ctx.request_repaint();
                        });
                        self.pwned_job = Some(rx);
                    }
                    if self.pwned_job.is_some() {
                        ui.add(egui::Spinner::new());
                    }
                });
                if !self.pw.is_empty() {
                    let (bits, label) = strength(&self.pw);
                    ui.label(
                        RichText::new(trf!("força: {} (~{} bits)", "strength: {} (~{} bits)", label, bits as u64))
                            .color(p.muted),
                    );
                }
                match &self.pwned {
                    Some(Ok(0)) => ui.label(
                        RichText::new(tr!("Não apareceu em vazamentos conhecidos.", "Not found in known leaks."))
                            .color(p.ok),
                    ),
                    Some(Ok(n)) => ui.label(
                        RichText::new(trf!(
                            "Apareceu em {} vazamentos. Não use essa senha.",
                            "Found in {} leaks. Do not use this password.",
                            theme::thousands(&n.to_string())
                        ))
                        .color(p.danger),
                    ),
                    Some(Err(e)) => ui.label(RichText::new(e).color(p.danger)),
                    None => ui.label(""),
                };
                theme::caption(
                    ui,
                    p,
                    tr!(
                        "A senha nunca sai do seu PC: só os 5 primeiros caracteres do hash SHA-1 vão para a API, que devolve a lista para conferir aqui (k-anonymato).",
                        "The password never leaves your PC: only the first 5 characters of its SHA-1 hash go to the API, which returns the list to check here (k-anonymity)."
                    ),
                );
            },
        );
        ui.add_space(6.0);
        theme::titled_card(ui, p, tr!("Gerar senha forte", "Generate a strong password"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Slider::new(&mut self.gen_len, 8..=48).text(tr!("tamanho", "length")));
                ui.checkbox(&mut self.gen_symbols, tr!("símbolos", "symbols"));
                if ui.button(tr!("Gerar", "Generate")).clicked() {
                    self.pw = gen_password(self.gen_len, self.gen_symbols);
                    self.pw_show = true;
                    self.pwned = None;
                }
            });
            theme::caption(
                ui,
                p,
                tr!(
                    "Vai para o campo acima; marque \"mostrar\" para copiá-la.",
                    "It fills the field above; tick \"show\" to copy it."
                ),
            );
        });
    }

    // --- CTF box ---------------------------------------------------------------

    fn toolkit_ui(&mut self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(ui, p, tr!("Caixa CTF — codificar e decodificar", "CTF box — encode and decode"), |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.text)
                    .hint_text(tr!("cole o texto aqui", "paste the text here"))
                    .desired_width(f32::INFINITY)
                    .desired_rows(3),
            );
        });
        ui.add_space(6.0);
        let bytes = self.text.as_bytes();
        let rows: [(&str, String); 19] = [
            ("Base64", base64::engine::general_purpose::STANDARD.encode(bytes)),
            (tr!("Base64 decodificado", "Base64 decoded"), from_base64(&self.text)),
            ("Base32", base32_encode(bytes)),
            (tr!("Base32 decodificado", "Base32 decoded"), from_base32(&self.text)),
            ("Base58", base58_encode(bytes)),
            (tr!("Base58 decodificado", "Base58 decoded"), from_base58(&self.text)),
            ("Hex", hex_encode(bytes)),
            (tr!("Hex decodificado", "Hex decoded"), hex_decode(&self.text)),
            (tr!("Binário", "Binary"), to_binary(bytes)),
            (tr!("Binário decodificado", "Binary decoded"), from_binary(&self.text)),
            ("Morse", to_morse(&self.text)),
            (tr!("Morse decodificado", "Morse decoded"), from_morse(&self.text)),
            ("ROT13", rot13(&self.text)),
            ("Atbash", atbash(&self.text)),
            (tr!("URL codificado", "URL encoded"), url_encode(bytes)),
            (tr!("JWT decodificado", "JWT decoded"), jwt_decode(&self.text)),
            (tr!("Cara de hash", "Looks like hash"), hash_id(&self.text)),
            ("SHA-1", sha1_hex(bytes)),
            ("SHA-256", sha256_hex(bytes)),
        ];
        let mut copy: Option<String> = None;
        for (name, value) in rows {
            theme::card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).small().strong().color(p.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !value.is_empty() && ui.small_button(tr!("Copiar", "Copy")).clicked() {
                            copy = Some(value.clone());
                        }
                    });
                });
                ui.add(
                    egui::Label::new(RichText::new(if value.is_empty() { "—".into() } else { value }).monospace())
                        .wrap(),
                );
            });
            ui.add_space(3.0);
        }
        if let Some(v) = copy {
            ui.ctx().copy_text(v);
        }
    }
}

// --- port scan worker ----------------------------------------------------------

fn scan_ports(host: String, ports: Vec<u16>) -> PortJob {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(run_scan(&host, &ports));
    });
    PortJob { rx }
}

/// The service usually behind a port, or "" when it is not a well-known one.
fn service_of(port: u16) -> &'static str {
    COMMON.iter().find(|(n, _)| *n == port).map_or("", |(_, s)| s)
}

/// Parse a port spec like "80", "80,443" or "3000-3010" into a capped, deduped list. None if invalid.
fn parse_ports(spec: &str) -> Option<Vec<u16>> {
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for tok in spec.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        match tok.split_once('-') {
            Some((a, b)) => {
                let (a, b) = (a.trim().parse::<u16>().ok()?, b.trim().parse::<u16>().ok()?);
                if a == 0 || a > b {
                    return None;
                }
                out.extend(a..=b);
            }
            None => {
                let p = tok.parse::<u16>().ok()?;
                if p == 0 {
                    return None;
                }
                out.push(p);
            }
        }
        if out.len() > 2048 {
            return None; // keep a connect-scan bounded
        }
    }
    out.sort_unstable();
    out.dedup();
    (!out.is_empty()).then_some(out)
}

fn run_scan(host: &str, ports: &[u16]) -> Result<Vec<Port>, String> {
    // resolve once (an IP resolves offline; a name hits DNS); port 0 just to form an address
    let ip = (host, 0u16)
        .to_socket_addrs()
        .map_err(|_| trf!("host inválido: {}", "invalid host: {}", host))?
        .next()
        .ok_or_else(|| trf!("host não encontrado: {}", "host not found: {}", host))?
        .ip();
    let out = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for chunk in ports.chunks(ports.len().div_ceil(THREADS).max(1)) {
            let out = &out;
            s.spawn(move || {
                for &num in chunk {
                    if TcpStream::connect_timeout(&SocketAddr::new(ip, num), CONNECT_TIMEOUT).is_ok() {
                        out.lock().unwrap().push(Port { num, service: service_of(num) });
                    }
                }
            });
        }
    });
    let mut v = out.into_inner().unwrap();
    v.sort_by_key(|x| x.num);
    Ok(v)
}

// --- DNS / MAC lookup ----------------------------------------------------------

fn resolve_host(host: &str) -> Result<Vec<String>, String> {
    let mut ips: Vec<String> = (host, 0u16)
        .to_socket_addrs()
        .map_err(|_| trf!("não resolveu: {}", "could not resolve: {}", host))?
        .map(|s| s.ip().to_string())
        .collect();
    ips.sort();
    ips.dedup();
    if ips.is_empty() { Err(trf!("sem endereço para {}", "no address for {}", host)) } else { Ok(ips) }
}

/// WHOIS for a domain: ask IANA which registry holds the TLD, then that registry for the record.
fn whois(domain: &str) -> Result<String, String> {
    let d = domain
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or("")
        .to_lowercase();
    if !d.contains('.') {
        return Err(tr!("domínio inválido", "invalid domain").into());
    }
    let first = whois_query("whois.iana.org", &d)?;
    if let Some(server) = refer_server(&first)
        && let Ok(full) = whois_query(&server, &d)
        && !full.trim().is_empty()
    {
        return Ok(full);
    }
    Ok(first)
}

fn whois_query(server: &str, query: &str) -> Result<String, String> {
    let addr = (server, 43u16)
        .to_socket_addrs()
        .map_err(|_| trf!("servidor whois inválido: {}", "invalid whois server: {}", server))?
        .next()
        .ok_or_else(|| tr!("servidor whois não encontrado", "whois server not found").to_string())?;
    let mut stream =
        TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| trf!("whois: {e}", "whois: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(8))).ok();
    stream.write_all(format!("{query}\r\n").as_bytes()).map_err(|e| trf!("whois: {e}", "whois: {e}"))?;
    let mut buf = String::new();
    // whois servers close the connection after the record; cap it so a chatty one can't flood us
    stream.take(131_072).read_to_string(&mut buf).map_err(|e| trf!("whois: {e}", "whois: {e}"))?;
    Ok(buf)
}

/// The registry a WHOIS response refers us to, from its "refer:" line.
fn refer_server(resp: &str) -> Option<String> {
    resp.lines().find_map(|l| l.trim().strip_prefix("refer:").map(|s| s.trim().to_string())).filter(|s| !s.is_empty())
}

/// The OUI (first three bytes) from a typed MAC or prefix, as "AA:BB:CC". None if it is not hex.
fn to_oui(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.split([':', '-', '.', ' ']).filter(|x| !x.is_empty()).collect();
    if parts.len() < 3 {
        return None;
    }
    let b: Option<Vec<u8>> = parts[..3].iter().map(|h| u8::from_str_radix(h, 16).ok()).collect();
    b.map(|b| format!("{:02X}:{:02X}:{:02X}", b[0], b[1], b[2]))
}

// --- password strength / leak check -------------------------------------------

/// Rough entropy of a password: length × bits per character from the classes it uses.
fn strength(pw: &str) -> (f64, &'static str) {
    let mut pool = 0u32;
    if pw.chars().any(|c| c.is_ascii_lowercase()) {
        pool += 26;
    }
    if pw.chars().any(|c| c.is_ascii_uppercase()) {
        pool += 26;
    }
    if pw.chars().any(|c| c.is_ascii_digit()) {
        pool += 10;
    }
    if pw.chars().any(|c| !c.is_ascii_alphanumeric()) {
        pool += 33;
    }
    let bits = if pool <= 1 { 0.0 } else { pw.chars().count() as f64 * (pool as f64).log2() };
    let label = match bits as u64 {
        0..=35 => tr!("fraca", "weak"),
        36..=59 => tr!("média", "fair"),
        60..=89 => tr!("forte", "strong"),
        _ => tr!("excelente", "excellent"),
    };
    (bits, label)
}

/// How many times this exact password appears in known breaches, via Have I Been Pwned's
/// range API: only the first 5 hex chars of its SHA-1 are sent, never the password.
fn pwned_count(pw: &str) -> Result<u64, String> {
    let hash = sha1_hex(pw.as_bytes()).to_uppercase();
    let (prefix, suffix) = hash.split_at(5);
    let body = http_get(&format!("https://api.pwnedpasswords.com/range/{prefix}"))?;
    Ok(find_suffix(&body, suffix))
}

/// Find `suffix`'s count in an HIBP range response ("SUFFIX:count" per line).
fn find_suffix(body: &str, suffix: &str) -> u64 {
    body.lines()
        .find_map(|l| {
            let (s, c) = l.split_once(':')?;
            (s.trim() == suffix).then(|| c.trim().parse().ok())
        })
        .flatten()
        .unwrap_or(0)
}

fn gen_password(len: usize, symbols: bool) -> String {
    let mut pool: Vec<u8> = Vec::new();
    pool.extend(b'a'..=b'z');
    pool.extend(b'A'..=b'Z');
    pool.extend(b'0'..=b'9');
    if symbols {
        pool.extend_from_slice(b"!@#$%^&*()-_=+[]{};:,.?");
    }
    let n = pool.len() as u16;
    // rejection sampling so every character is equally likely (no modulo bias)
    let limit = (256 / n * n) as u8;
    let mut out = String::with_capacity(len);
    let mut buf = [0u8; 1];
    while out.len() < len {
        rand_bytes(&mut buf);
        if buf[0] < limit {
            out.push(pool[(buf[0] as u16 % n) as usize] as char);
        }
    }
    out
}

// --- CTF transforms ------------------------------------------------------------

fn from_base64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(s: &str) -> String {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(2) {
        return String::new();
    }
    let (pairs, _) = clean.as_chunks::<2>();
    let bytes: Option<Vec<u8>> =
        pairs.iter().map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()).collect();
    bytes.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

fn rot13(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' => (((c as u8 - b'a' + 13) % 26) + b'a') as char,
            'A'..='Z' => (((c as u8 - b'A' + 13) % 26) + b'A') as char,
            _ => c,
        })
        .collect()
}

fn url_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let mut bits = 0u32;
    let mut nbits = 0u32;
    for &byte in data {
        bits = (bits << 8) | byte as u32;
        nbits += 8;
        while nbits >= 5 {
            nbits -= 5;
            out.push(B32[((bits >> nbits) & 31) as usize] as char);
        }
    }
    if nbits > 0 {
        out.push(B32[((bits << (5 - nbits)) & 31) as usize] as char);
    }
    while !out.len().is_multiple_of(8) {
        out.push('=');
    }
    out
}

fn from_base32(s: &str) -> String {
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a') as u32),
            b'2'..=b'7' => Some((c - b'2') as u32 + 26),
            _ => None,
        }
    };
    let mut bits = 0u32;
    let mut nbits = 0u32;
    let mut out = Vec::new();
    for c in s.bytes().filter(|&c| c != b'=' && !c.is_ascii_whitespace()) {
        let Some(v) = val(c) else {
            return String::new();
        };
        bits = (bits << 5) | v;
        nbits += 5;
        if nbits >= 8 {
            nbits -= 8;
            out.push((bits >> nbits) as u8);
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

const B58: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

fn base58_encode(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    let zeros = data.iter().take_while(|&&b| b == 0).count();
    let mut digits: Vec<u8> = Vec::new(); // base-58 digits, least significant first
    for &byte in data {
        let mut carry = byte as u32;
        for d in digits.iter_mut() {
            carry += (*d as u32) << 8;
            *d = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let mut out = String::new();
    for _ in 0..zeros {
        out.push('1');
    }
    out.extend(digits.iter().rev().map(|&d| B58[d as usize] as char));
    out
}

fn from_base58(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return String::new();
    }
    let zeros = s.bytes().take_while(|&b| b == b'1').count();
    let mut bytes: Vec<u8> = Vec::new(); // result, least significant first
    for c in s.bytes() {
        let Some(pos) = B58.iter().position(|&x| x == c) else {
            return String::new();
        };
        let mut carry = pos as u32;
        for b in bytes.iter_mut() {
            carry += (*b as u32) * 58;
            *b = (carry & 0xff) as u8;
            carry >>= 8;
        }
        while carry > 0 {
            bytes.push((carry & 0xff) as u8);
            carry >>= 8;
        }
    }
    let mut out = vec![0u8; zeros];
    out.extend(bytes.iter().rev());
    String::from_utf8(out).unwrap_or_default()
}

/// Atbash: mirror each letter (a<->z, A<->Z); it is its own inverse.
fn atbash(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' => (b'z' - (c as u8 - b'a')) as char,
            'A'..='Z' => (b'Z' - (c as u8 - b'A')) as char,
            _ => c,
        })
        .collect()
}

const MORSE: &[(char, &str)] = &[
    ('A', ".-"),
    ('B', "-..."),
    ('C', "-.-."),
    ('D', "-.."),
    ('E', "."),
    ('F', "..-."),
    ('G', "--."),
    ('H', "...."),
    ('I', ".."),
    ('J', ".---"),
    ('K', "-.-"),
    ('L', ".-.."),
    ('M', "--"),
    ('N', "-."),
    ('O', "---"),
    ('P', ".--."),
    ('Q', "--.-"),
    ('R', ".-."),
    ('S', "..."),
    ('T', "-"),
    ('U', "..-"),
    ('V', "...-"),
    ('W', ".--"),
    ('X', "-..-"),
    ('Y', "-.--"),
    ('Z', "--.."),
    ('0', "-----"),
    ('1', ".----"),
    ('2', "..---"),
    ('3', "...--"),
    ('4', "....-"),
    ('5', "....."),
    ('6', "-...."),
    ('7', "--..."),
    ('8', "---.."),
    ('9', "----."),
    ('.', ".-.-.-"),
    (',', "--..--"),
    ('?', "..--.."),
    ('/', "-..-."),
    ('@', ".--.-."),
    ('-', "-....-"),
];

fn to_morse(s: &str) -> String {
    s.to_uppercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some("/".to_string()),
            _ => MORSE.iter().find(|(k, _)| *k == c).map(|(_, m)| (*m).to_string()),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn from_morse(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() || !t.chars().all(|c| matches!(c, '.' | '-' | '/' | ' ' | '\n' | '\t' | '\r')) {
        return String::new();
    }
    t.split_whitespace()
        .map(|tok| match tok {
            "/" => ' ',
            _ => MORSE.iter().find(|(_, m)| *m == tok).map_or('?', |(k, _)| *k),
        })
        .collect()
}

fn to_binary(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:08b}")).collect::<Vec<_>>().join(" ")
}

fn from_binary(s: &str) -> String {
    let clean: Vec<u8> = s.bytes().filter(|&c| c == b'0' || c == b'1').collect();
    if clean.is_empty() || !clean.len().is_multiple_of(8) {
        return String::new();
    }
    let (groups, _) = clean.as_chunks::<8>();
    let bytes: Vec<u8> = groups.iter().map(|g| g.iter().fold(0u8, |acc, &c| (acc << 1) | (c - b'0'))).collect();
    String::from_utf8(bytes).unwrap_or_default()
}

/// Decode the header and payload of a JWT (not verifying the signature), or "" if it is not one.
fn jwt_decode(s: &str) -> String {
    let parts: Vec<&str> = s.trim().split('.').collect();
    if parts.len() != 3 {
        return String::new();
    }
    let seg = |p: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(p)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    match (seg(parts[0]), seg(parts[1])) {
        (Some(h), Some(p)) if !h.is_empty() && !p.is_empty() => {
            trf!("cabeçalho: {h}\npayload: {p}", "header: {h}\npayload: {p}")
        }
        _ => String::new(),
    }
}

/// Guess the algorithm behind an all-hex digest from its length, or "" if it does not look like one.
fn hash_id(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 60 && (t.starts_with("$2a$") || t.starts_with("$2b$") || t.starts_with("$2y$")) {
        return "bcrypt".into();
    }
    if t.is_empty() || !t.bytes().all(|c| c.is_ascii_hexdigit()) {
        return String::new();
    }
    match t.len() {
        32 => tr!("MD5 ou NTLM (32 hex)", "MD5 or NTLM (32 hex)").into(),
        40 => "SHA-1 (40 hex)".into(),
        56 => "SHA-224 (56 hex)".into(),
        64 => "SHA-256 (64 hex)".into(),
        96 => "SHA-384 (96 hex)".into(),
        128 => "SHA-512 (128 hex)".into(),
        _ => String::new(),
    }
}

/// SHA-1 of `data` as lowercase hex. Used only for the HIBP k-anonymity lookup, not to protect secrets.
fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let ml = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&ml.to_be_bytes());
    let (blocks, _) = msg.as_chunks::<64>();
    for block in blocks {
        let mut w = [0u32; 80];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let tmp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Fill `buf` with random bytes from the OS CSPRNG.
#[cfg(windows)]
fn rand_bytes(buf: &mut [u8]) {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    // SAFETY: null algorithm handle with the system-preferred-RNG flag is the documented no-setup path.
    unsafe {
        BCryptGenRandom(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG);
    }
}

// shortcut: non-Windows builds (not shipped) seed from time, not a CSPRNG; swap for getrandom if ever released.
#[cfg(not(windows))]
fn rand_bytes(buf: &mut [u8]) {
    let mut x =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x9E37, |d| d.as_nanos() as u64);
    for b in buf {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_known_vectors() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            sha1_hex(b"The quick brown fox jumps over the lazy dog"),
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
        );
    }

    #[test]
    fn cipher_transforms() {
        // base58 against a known vector ("hello world" in Bitcoin base58) and a round trip
        assert_eq!(base58_encode(b"hello world"), "StV1DL6CwTryKyV");
        let s = "Olá, CTF! 42";
        assert_eq!(from_base58(&base58_encode(s.as_bytes())), s);
        assert_eq!(from_base58("0OIl"), ""); // characters not in the base58 alphabet
        assert_eq!(base58_encode(&[0, 0, 5]), "116"); // leading zeros become '1'
        // atbash is its own inverse
        assert_eq!(atbash("abcXYZ"), "zyxCBA");
        assert_eq!(atbash(&atbash(s)), s);
        // morse round trip (letters/digits/space, case folds to upper)
        assert_eq!(to_morse("SOS"), "... --- ...");
        assert_eq!(from_morse("... --- ..."), "SOS");
        assert_eq!(from_morse(&to_morse("HELLO WORLD 42")), "HELLO WORLD 42");
        assert_eq!(from_morse("hello"), ""); // not morse
    }

    #[test]
    fn more_ctf_transforms() {
        // base32 against the RFC 4648 vector, and round trips for base32 and binary
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI======");
        let s = "Olá, CTF! 42";
        assert_eq!(from_base32(&base32_encode(s.as_bytes())), s);
        assert_eq!(to_binary(b"A"), "01000001");
        assert_eq!(from_binary(&to_binary(s.as_bytes())), s);
        assert_eq!(from_binary("0100000"), ""); // not a whole byte
        assert_eq!(from_base32("1189"), ""); // 1,8,9 are not base32
        // jwt: {"alg":"HS256","typ":"JWT"} . {"sub":"1"} . sig
        let jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxIn0.abc";
        assert!(jwt_decode(jwt).contains("HS256") && jwt_decode(jwt).contains("sub"));
        assert_eq!(jwt_decode("not.a"), "");
        assert_eq!(jwt_decode("plain text"), "");
        // hash identifier
        assert!(hash_id("d41d8cd98f00b204e9800998ecf8427e").contains("MD5"));
        assert_eq!(hash_id("a9993e364706816aba3e25717850c26c9cd0d89d"), "SHA-1 (40 hex)");
        assert_eq!(hash_id("not hex"), "");
    }

    #[test]
    fn ctf_round_trips() {
        let s = "Olá, mundo! 123";
        assert_eq!(from_base64(&base64::engine::general_purpose::STANDARD.encode(s)), s);
        assert_eq!(hex_decode(&hex_encode(s.as_bytes())), s);
        assert_eq!(rot13(&rot13(s)), s);
        assert_eq!(url_encode(b"a b/c"), "a%20b%2Fc");
        assert_eq!(hex_decode("zz"), ""); // bad hex, not a panic
        assert_eq!(from_base64("!!!"), "");
    }

    #[test]
    fn pwned_parsing() {
        // body is "SUFFIX:count", one per line; the compared suffix is the hash minus its first 5 chars
        let body = "003D68EB55068C33ACE09247EE4C639306B:3\r\n1E4C9B93F3F0682250B6CF8331B7EE68FD8:2";
        assert_eq!(find_suffix(body, "1E4C9B93F3F0682250B6CF8331B7EE68FD8"), 2);
        assert_eq!(find_suffix(body, "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF"), 0);
    }

    #[test]
    fn strength_grows_with_length_and_classes() {
        assert_eq!(strength("").1, tr!("fraca", "weak"));
        let weak = strength("aaaa").0;
        let strong = strength("aA1!aA1!aA1!aA1!").0;
        assert!(strong > weak);
    }

    #[test]
    fn ports_spec_parsing() {
        assert_eq!(parse_ports("80"), Some(vec![80]));
        assert_eq!(parse_ports(" 80, 443 ,22"), Some(vec![22, 80, 443]));
        assert_eq!(parse_ports("3000-3003"), Some(vec![3000, 3001, 3002, 3003]));
        assert_eq!(parse_ports("22,22,80"), Some(vec![22, 80])); // deduped
        assert_eq!(parse_ports(""), None);
        assert_eq!(parse_ports("0"), None);
        assert_eq!(parse_ports("10-5"), None); // backwards
        assert_eq!(parse_ports("abc"), None);
        assert_eq!(parse_ports("1-70000"), None); // out of u16 range
        assert_eq!(parse_ports("1-5000"), None); // over the 2048 cap
        assert_eq!(service_of(443), "HTTPS");
        assert_eq!(service_of(12345), "");
    }

    #[test]
    fn whois_referral() {
        let resp = "domain:      COM\nrefer:        whois.verisign-grs.com\n\nwhois:        ...";
        assert_eq!(refer_server(resp).as_deref(), Some("whois.verisign-grs.com"));
        assert_eq!(refer_server("no referral here"), None);
    }

    #[test]
    fn oui_from_mac() {
        assert_eq!(to_oui("AA:9B:4A:7D:2C:61"), Some("AA:9B:4A".into()));
        assert_eq!(to_oui("aa-9b-4a"), Some("AA:9B:4A".into()));
        assert_eq!(to_oui("0:1a:2B"), Some("00:1A:2B".into()));
        assert_eq!(to_oui("xy:zz:11"), None);
        assert_eq!(to_oui("AA:BB"), None);
    }

    #[test]
    fn generated_password_has_the_length() {
        let pw = gen_password(20, true);
        assert_eq!(pw.chars().count(), 20);
        assert!(gen_password(8, false).chars().all(|c| c.is_ascii_alphanumeric()));
    }
}
