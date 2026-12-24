//! Cotações: currencies and crypto in BRL (AwesomeAPI, no key), 30-day chart, converter, Home card.

use super::Cx;
use crate::store;
use crate::theme::{self, Icon, Palette};
use crate::weather::http_get;
use eframe::egui::{self, RichText, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

const REFRESH: Duration = Duration::from_secs(10 * 60);
const HISTORY_MAX_AGE: i64 = 6 * 3600;

/// Everything the service quotes in BRL that is worth offering.
const COINS: [(&str, &str); 12] = [
    ("USD", "Dólar"),
    ("EUR", "Euro"),
    ("GBP", "Libra"),
    ("ARS", "Peso argentino"),
    ("JPY", "Iene"),
    ("CAD", "Dólar canadense"),
    ("CHF", "Franco suíço"),
    ("BTC", "Bitcoin"),
    ("ETH", "Ethereum"),
    ("SOL", "Solana"),
    ("XRP", "XRP"),
    ("DOGE", "Dogecoin"),
];

fn coin_name(code: &str) -> &'static str {
    COINS.iter().find(|c| c.0 == code).map_or("", |c| c.1)
}

/// Code for what people type: "usd", "dolares", "r$".
fn coin_code(name: &str) -> Option<&'static str> {
    Some(match name {
        "real" | "reais" | "brl" | "r$" => "BRL",
        "dolar" | "dolares" | "dollar" | "dollars" | "us$" | "$" => "USD",
        "euro" | "euros" => "EUR",
        "libra" | "libras" | "pound" | "pounds" => "GBP",
        "iene" | "ienes" | "yen" => "JPY",
        "peso" | "pesos" => "ARS",
        "bitcoin" | "bitcoins" => "BTC",
        n => COINS.iter().find(|c| c.0.eq_ignore_ascii_case(n))?.0,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Quote {
    bid: f64,
    pct: f64,
    /// daily closes, oldest first
    days: VecDeque<f32>,
    days_ts: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct MarketData {
    codes: Vec<String>,
    quotes: BTreeMap<String, Quote>,
    ts: i64,
}

impl Default for MarketData {
    fn default() -> Self {
        Self { codes: ["USD", "EUR", "BTC"].map(String::from).to_vec(), quotes: BTreeMap::new(), ts: 0 }
    }
}

#[derive(Deserialize)]
struct RawQuote {
    #[serde(default)]
    code: String,
    bid: String,
    #[serde(rename = "pctChange", default)]
    pct: String,
}

fn parse_last(json: &str) -> Result<Vec<(String, f64, f64)>, String> {
    let m: BTreeMap<String, RawQuote> =
        serde_json::from_str(json).map_err(|e| trf!("resposta inválida: {e}", "invalid response: {e}"))?;
    Ok(m.into_values()
        .filter_map(|q| {
            let bid = q.bid.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)?;
            Some((q.code, bid, q.pct.parse().unwrap_or(0.0)))
        })
        .collect())
}

/// The API sends newest first; the chart wants oldest first.
fn parse_days(json: &str) -> Result<VecDeque<f32>, String> {
    let v: Vec<RawQuote> =
        serde_json::from_str(json).map_err(|e| trf!("resposta inválida: {e}", "invalid response: {e}"))?;
    Ok(v.iter().rev().filter_map(|q| q.bid.parse::<f32>().ok()).filter(|v| v.is_finite()).collect())
}

enum Cmd {
    /// codes to quote, and the ones whose daily history is stale
    Fetch(Vec<String>, Vec<String>),
    Quit,
}

enum Msg {
    Last(Result<Vec<(String, f64, f64)>, String>),
    Days(String, VecDeque<f32>),
    Done,
}

fn spawn(ctx: egui::Context) -> (Sender<Cmd>, Receiver<Msg>) {
    let (tx, rx) = mpsc::channel::<Cmd>();
    let (otx, orx) = mpsc::channel::<Msg>();
    let spawned = std::thread::Builder::new().name("market".into()).spawn(move || {
        let mut codes: Vec<String> = vec![];
        loop {
            let stale = match rx.recv_timeout(REFRESH) {
                Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Cmd::Fetch(c, stale)) => {
                    codes = c;
                    stale
                }
                Err(RecvTimeoutError::Timeout) => vec![],
            };
            if !codes.is_empty() {
                let pairs = codes.iter().map(|c| format!("{c}-BRL")).collect::<Vec<_>>().join(",");
                let last = http_get(&format!("https://economia.awesomeapi.com.br/json/last/{pairs}"));
                let _ = otx.send(Msg::Last(last.and_then(|j| parse_last(&j))));
                ctx.request_repaint();
                for c in stale {
                    // the chart is optional: a failure just leaves it empty until the next try
                    if let Ok(d) = http_get(&format!("https://economia.awesomeapi.com.br/json/daily/{c}-BRL/30"))
                        .and_then(|j| parse_days(&j))
                    {
                        let _ = otx.send(Msg::Days(c, d));
                    }
                }
            }
            let _ = otx.send(Msg::Done);
            ctx.request_repaint();
        }
    });
    if spawned.is_err() {
        store::log_line("market thread failed to start");
    }
    (tx, orx)
}

/// Brazilian money format; small values keep more digits.
fn brl(v: f64) -> String {
    let digits = if v.abs() >= 100.0 || v == 0.0 {
        2
    } else if v.abs() >= 0.1 {
        4
    } else {
        6
    };
    let s = format!("{:.digits$}", v.abs());
    let (int, dec) = s.split_once('.').unwrap_or((&s, "00"));
    format!("{}{}{}{dec}", if v < 0.0 { "-" } else { "" }, theme::thousands(int), tr!(",", "."))
}

pub struct MarketState {
    data: MarketData,
    path: PathBuf,
    tx: Sender<Cmd>,
    rx: Receiver<Msg>,
    err: Option<String>,
    busy: bool,
    amount: String,
    conv: String,
    to_brl: bool,
}

impl MarketState {
    pub fn load(path: PathBuf, ctx: egui::Context) -> (Self, Option<String>) {
        let mut l = store::load_or_default::<MarketData>(&path);
        // one unknown code makes the service reject the whole request
        l.value.codes.retain(|c| !coin_name(c).is_empty());
        let (tx, rx) = spawn(ctx);
        let mut s = Self {
            data: l.value,
            path,
            tx,
            rx,
            err: None,
            busy: false,
            amount: "1".into(),
            conv: "USD".into(),
            to_brl: true,
        };
        s.refresh();
        (s, l.warning)
    }

    fn refresh(&mut self) {
        let now = chrono::Utc::now().timestamp();
        let stale = self
            .data
            .codes
            .iter()
            .filter(|c| self.data.quotes.get(*c).is_none_or(|q| now - q.days_ts > HISTORY_MAX_AGE))
            .cloned()
            .collect();
        self.busy = self.tx.send(Cmd::Fetch(self.data.codes.clone(), stale)).is_ok();
    }

    pub fn poll(&mut self) -> Option<String> {
        let now = chrono::Utc::now().timestamp();
        let mut save = false;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Last(Ok(list)) => {
                    for (code, bid, pct) in list {
                        let q = self.data.quotes.entry(code).or_default();
                        (q.bid, q.pct) = (bid, pct);
                    }
                    self.data.ts = now;
                    self.err = None;
                    save = true;
                }
                Msg::Last(Err(e)) => self.err = Some(e),
                Msg::Days(code, days) => {
                    let q = self.data.quotes.entry(code).or_default();
                    (q.days, q.days_ts) = (days, now);
                    save = true;
                }
                Msg::Done => self.busy = false,
            }
        }
        if save { self.save() } else { None }
    }

    fn save(&self) -> Option<String> {
        store::save_atomic(&self.path, &self.data)
            .err()
            .map(|e| trf!("Falha ao salvar cotações: {e}", "Could not save the rates: {e}"))
    }

    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Quit);
    }

    /// "100 usd em brl" (lowercase, no accents) with the quotes on hand -> ("565,99", "BRL").
    pub fn convert(&self, text: &str) -> Option<(String, &'static str)> {
        let (v, from, to) = crate::convert::split(text)?;
        let rate = |name: &str| {
            let code = coin_code(name)?;
            let bid = if code == "BRL" { 1.0 } else { self.data.quotes.get(code)?.bid };
            (bid > 0.0).then_some((code, bid))
        };
        let ((_, a), (code, b)) = (rate(from)?, rate(to)?);
        Some((brl(v * a / b), code))
    }

    fn status(&self) -> String {
        let when = chrono::DateTime::from_timestamp(self.data.ts, 0)
            .filter(|_| self.data.ts > 0)
            .map(|t| t.with_timezone(&chrono::Local).format(tr!("%d/%m %H:%M", "%b %-d %H:%M")).to_string());
        match (&self.err, when) {
            (Some(_), Some(w)) => trf!("sem conexão · dados de {w}", "no connection · data from {w}"),
            (Some(e), None) => e.clone(),
            (None, Some(w)) => trf!("atualizado {w}", "updated {w}"),
            (None, None) => tr!("carregando…", "loading…").into(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let mut changed = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            theme::titled_card(ui, &p, tr!("Moedas acompanhadas", "Followed currencies"), |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (code, name) in COINS {
                        let on = self.data.codes.iter().any(|c| c == code);
                        if ui.selectable_label(on, code).on_hover_text(crate::lang::named(name)).clicked() {
                            if on {
                                self.data.codes.retain(|c| c != code);
                            } else {
                                self.data.codes.push(code.into());
                            }
                            changed = true;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.busy, egui::Button::new(tr!("Atualizar", "Refresh"))).clicked() {
                        self.refresh();
                    }
                    theme::caption(
                        ui,
                        &p,
                        trf!(
                            "{} · fonte: AwesomeAPI, a cada 10 min",
                            "{} · source: AwesomeAPI, every 10 min",
                            self.status()
                        ),
                    );
                });
            });
            ui.add_space(4.0);
            self.converter(ui, &p);
            ui.add_space(4.0);
            let codes = self.data.codes.clone();
            for row in codes.chunks(3) {
                ui.columns(3, |c| {
                    for (ui, code) in c.iter_mut().zip(row) {
                        theme::titled_card(
                            ui,
                            &p,
                            &format!("{} · {code}", crate::lang::named(coin_name(code))),
                            |ui| {
                                let Some(q) = self.data.quotes.get(code).filter(|q| q.bid > 0.0) else {
                                    theme::caption(ui, &p, tr!("sem dados ainda", "no data yet"));
                                    return;
                                };
                                ui.label(theme::big(format!("R$ {}", brl(q.bid)), 30.0, p.text));
                                change(ui, &p, q.pct);
                                days_chart(ui, &p, &q.days, 56.0);
                                theme::caption(ui, &p, tr!("últimos 30 dias", "last 30 days"));
                            },
                        );
                    }
                });
                ui.add_space(4.0);
            }
        });
        if changed {
            self.err = self.save();
            self.refresh();
        }
    }

    fn converter(&mut self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(ui, p, tr!("Conversor", "Converter"), |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.amount).desired_width(110.0));
                let known: Vec<&String> =
                    self.data.codes.iter().filter(|c| self.data.quotes.get(*c).is_some_and(|q| q.bid > 0.0)).collect();
                if !known.contains(&&self.conv)
                    && let Some(c) = known.first()
                {
                    self.conv = (*c).clone();
                }
                egui::ComboBox::from_id_salt("conv").selected_text(&self.conv).width(80.0).show_ui(ui, |ui| {
                    for c in known {
                        ui.selectable_value(&mut self.conv, c.clone(), c);
                    }
                });
                let dir = if self.to_brl {
                    tr!("para reais", "to reais")
                } else {
                    tr!("de reais para a moeda", "from reais to the currency")
                };
                if ui.button(dir).on_hover_text(tr!("Inverter", "Swap")).clicked() {
                    self.to_brl = !self.to_brl;
                }
                let bid = self.data.quotes.get(&self.conv).map_or(0.0, |q| q.bid);
                let amount = crate::convert::number(self.amount.trim()).filter(|v| v.is_finite());
                let text = match amount {
                    Some(a) if bid > 0.0 && self.to_brl => format!("R$ {}", brl(a * bid)),
                    Some(a) if bid > 0.0 => format!("{} {}", self.conv, brl(a / bid)),
                    Some(_) => tr!("sem cotação", "no rate").into(),
                    None => tr!("valor inválido", "invalid amount").into(),
                };
                ui.label(RichText::new(text).size(20.0).color(p.text));
            });
        });
    }

    pub fn home_card(&self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(ui, p, tr!("Cotações", "Rates"), |ui| {
            if self.data.codes.is_empty() {
                theme::caption(ui, p, tr!("escolha moedas na aba Cotações", "choose currencies in the Rates tab"));
            }
            for code in self.data.codes.iter().take(4) {
                let Some(q) = self.data.quotes.get(code).filter(|q| q.bid > 0.0) else { continue };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(code).color(p.muted));
                    ui.label(RichText::new(format!("R$ {}", brl(q.bid))).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| change(ui, p, q.pct));
                });
            }
            theme::caption(ui, p, self.status());
        });
    }
}

/// Direction by arrow, not colour: the UI is black and white.
fn change(ui: &mut Ui, p: &Palette, pct: f64) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 14.0), egui::Sense::hover());
        let icon = if pct < 0.0 { Icon::Down } else { Icon::Up };
        theme::draw_icon(ui.painter(), rect.center(), 5.0, icon, p.ok);
        ui.label(RichText::new(crate::lang::decimal(format!("{:.2}%", pct.abs()))).small().color(p.ok));
    });
}

/// Sparkline scaled to its own min..max: from zero, a currency would look like a flat line.
fn days_chart(ui: &mut Ui, p: &Palette, days: &VecDeque<f32>, h: f32) {
    let (lo, hi) = days.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    let pad = ((hi - lo) * 0.1).max(1e-9);
    let rel: VecDeque<f32> = days.iter().map(|v| v - lo + pad).collect();
    theme::sparkline(ui, p, &rel, vec2(ui.available_width(), h), p.accent, Some(hi - lo + 2.0 * pad));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_service_answers() {
        let j = r#"{"USDBRL":{"code":"USD","codein":"BRL","bid":"5.6599","pctChange":"-0.31"},
                    "XBRL":{"code":"X","bid":"abc","pctChange":"0"}}"#;
        assert_eq!(parse_last(j).expect("ok"), vec![("USD".to_string(), 5.6599, -0.31)]);
        assert!(parse_last(r#"{"status":404,"code":"CoinNotExists"}"#).is_err());
        let d = parse_days(r#"[{"code":"USD","bid":"3"},{"bid":"2"},{"bid":"1"}]"#).expect("ok");
        assert_eq!(d, [1.0, 2.0, 3.0]);
    }

    #[test]
    #[ignore = "real network"]
    fn real_service() {
        let all = COINS.map(|c| format!("{}-BRL", c.0)).join(",");
        let j = http_get(&format!("https://economia.awesomeapi.com.br/json/last/{all}")).expect("last");
        assert_eq!(parse_last(&j).expect("parse").len(), COINS.len());
        let j = http_get("https://economia.awesomeapi.com.br/json/daily/USD-BRL/30").expect("daily");
        assert!(parse_days(&j).expect("parse").len() > 10);
        // Clima shares the client
        assert!(!crate::weather::search_places("São Paulo").expect("geocoding").is_empty());
    }

    #[test]
    fn typed_conversion() {
        let (tx, rx) = (mpsc::channel().0, mpsc::channel().1);
        let mut data = MarketData::default();
        data.quotes.insert("USD".into(), Quote { bid: 5.0, ..Quote::default() });
        data.quotes.insert("BTC".into(), Quote { bid: 250_000.0, ..Quote::default() });
        let (path, amount, conv) = (PathBuf::new(), String::new(), String::new());
        let m = MarketState { data, path, tx, rx, err: None, busy: false, amount, conv, to_brl: true };
        assert_eq!(m.convert("100 usd em brl"), Some(("500,00".into(), "BRL")));
        assert_eq!(m.convert("1.000 reais em dolares"), Some(("200,00".into(), "USD")));
        assert_eq!(m.convert("1 btc em usd"), Some(("50.000,00".into(), "USD")));
        assert_eq!(m.convert("10 eur em brl"), None); // no quote on hand
        assert_eq!(m.convert("10 km em mi"), None);
    }

    #[test]
    fn money_format() {
        assert_eq!(brl(265770.0), "265.770,00");
        assert_eq!(brl(5.6599), "5,6599");
        assert_eq!(brl(0.003471), "0,003471");
        assert_eq!(brl(-1234567.891), "-1.234.567,89");
        assert_eq!(brl(0.0), "0,00");
    }
}
