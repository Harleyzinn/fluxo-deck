//! Notícias: headlines from RSS / Atom feeds. Fetched only while the tab or the Home card is on screen.

use super::Cx;
use crate::store;
use crate::theme::{self, Palette};
use crate::weather::http_get;
use chrono::DateTime;
use eframe::egui::{self, RichText, Sense, Ui};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(15 * 60);
const MAX_FEEDS: usize = 20;
const MAX_PER_FEED: usize = 40;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Feed {
    /// empty until the first answer tells the site's own name
    name: String,
    url: String,
    on: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct NewsData {
    feeds: Vec<Feed>,
}

impl Default for NewsData {
    fn default() -> Self {
        let feeds = [
            ("G1", "https://g1.globo.com/rss/g1/"),
            ("G1 Tecnologia", "https://g1.globo.com/rss/g1/tecnologia/"),
            ("BBC News Brasil", "https://feeds.bbci.co.uk/portuguese/rss.xml"),
            ("Tecnoblog", "https://tecnoblog.net/feed/"),
            ("ge", "https://ge.globo.com/rss/ge/"),
        ];
        Self { feeds: feeds.map(|(n, u)| Feed { name: n.into(), url: u.into(), on: true }).to_vec() }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    title: String,
    link: String,
    /// unix seconds, 0 = unknown
    ts: i64,
}

fn is_web(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Titles may carry HTML: drop the tags, decode the usual entities, join the whitespace.
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(['<', '&']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let tag = rest.starts_with('<');
        // a lone "<" or "&" is plain text
        let end = if tag {
            rest.find('>').filter(|_| rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/'))
        } else {
            rest.find(';').filter(|e| *e <= 10)
        };
        let decoded = match (tag, end) {
            (_, None) => None,
            (true, Some(_)) => Some(None),
            (false, Some(e)) => match &rest[1..e] {
                "amp" => Some(Some('&')),
                "lt" => Some(Some('<')),
                "gt" => Some(Some('>')),
                "quot" => Some(Some('"')),
                "apos" => Some(Some('\'')),
                "nbsp" => Some(Some(' ')),
                n => n
                    .strip_prefix('#')
                    .and_then(|n| match n.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok(),
                        None => n.parse().ok(),
                    })
                    .and_then(char::from_u32)
                    .map(Some),
            },
        };
        match (decoded, end) {
            (Some(c), Some(e)) => {
                out.extend(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Site name and headlines of an RSS or Atom document.
fn parse(xml: &str) -> Result<(String, Vec<Item>), String> {
    let doc = Document::parse(xml.trim_start_matches('\u{feff}').trim_start()).map_err(|_| {
        tr!("o endereço não é um feed RSS/Atom válido", "the address is not a valid RSS/Atom feed").to_string()
    })?;
    // same namespace as the parent, so <media:title> is not taken for <title>
    fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
        n.children().find(|c| c.tag_name().name() == name && c.tag_name().namespace() == n.tag_name().namespace())
    }
    let text = |n: Node, name: &str| child(n, name).and_then(|c| c.text()).map(clean).unwrap_or_default();
    let root = doc.root_element();
    let head = child(root, "channel").unwrap_or(root);
    let items: Vec<Item> = doc
        .descendants()
        .filter(|n| matches!(n.tag_name().name(), "item" | "entry"))
        .filter_map(|n| {
            let atom = n
                .children()
                .filter(|c| c.tag_name().name() == "link")
                .find(|c| c.attribute("href").is_some() && matches!(c.attribute("rel"), None | Some("alternate")))
                .and_then(|c| c.attribute("href"));
            let rss = child(n, "link").and_then(|c| c.text());
            let link = rss.or(atom)?.trim().to_string();
            let title = text(n, "title");
            let date = n
                .children()
                .find(|c| matches!(c.tag_name().name(), "pubDate" | "published" | "date" | "updated"))
                .and_then(|c| c.text())
                .map(str::trim)
                .and_then(|d| DateTime::parse_from_rfc2822(d).or_else(|_| DateTime::parse_from_rfc3339(d)).ok());
            // only web links: they are handed to Windows to open
            (is_web(&link) && !title.is_empty()).then(|| Item { title, link, ts: date.map_or(0, |d| d.timestamp()) })
        })
        .take(MAX_PER_FEED)
        .collect();
    if items.is_empty() {
        return Err(tr!("nenhuma notícia encontrada nesse endereço", "no news found at this address").into());
    }
    Ok((text(head, "title"), items))
}

pub fn ago(ts: i64, now: i64) -> String {
    let m = (now - ts).max(0) / 60;
    match m {
        _ if ts == 0 => String::new(),
        0 => tr!("agora", "now").into(),
        1..60 => trf!("há {m} min", "{m} min ago"),
        60..1440 => trf!("há {} h", "{} h ago", m / 60),
        _ => trf!("há {} d", "{} d ago", m / 1440),
    }
}

type Answer = (String, Result<(String, Vec<Item>), String>);

pub struct NewsState {
    data: NewsData,
    path: PathBuf,
    got: HashMap<String, Vec<Item>>,
    errs: HashMap<String, String>,
    /// (feed name, headline), newest first
    list: Vec<(String, Item)>,
    rx: Option<Receiver<Answer>>,
    last: Option<Instant>,
    search: String,
    new_url: String,
    msg: Option<String>,
}

impl NewsState {
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let l = store::load_or_default::<NewsData>(&path);
        let s = Self {
            data: l.value,
            path,
            got: HashMap::new(),
            errs: HashMap::new(),
            list: vec![],
            rx: None,
            last: None,
            search: String::new(),
            new_url: String::new(),
            msg: None,
        };
        (s, l.warning)
    }

    fn save(&mut self) {
        self.msg = store::save_atomic(&self.path, &self.data)
            .err()
            .map(|e| trf!("Falha ao salvar fontes: {e}", "Could not save the sources: {e}"));
    }

    fn fetch(&mut self, ctx: &egui::Context) {
        self.last = Some(Instant::now());
        let urls: Vec<String> = self.data.feeds.iter().filter(|f| f.on).map(|f| f.url.clone()).collect();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("news".into()).spawn(move || {
            std::thread::scope(|s| {
                for url in urls {
                    let (tx, ctx) = (tx.clone(), &ctx);
                    s.spawn(move || {
                        let r = http_get(&url).and_then(|x| parse(&x));
                        let _ = tx.send((url, r));
                        ctx.request_repaint();
                    });
                }
            });
            drop(tx);
            ctx.request_repaint();
        });
        self.rx = spawned.is_ok().then_some(rx);
    }

    /// Called by whatever shows headlines.
    fn update(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        while let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok((url, Ok((title, items)))) => {
                    if let Some(f) = self.data.feeds.iter_mut().find(|f| f.url == url && f.name.is_empty()) {
                        f.name = if title.is_empty() { host(&url) } else { title.chars().take(30).collect() };
                        self.save();
                    }
                    self.errs.remove(&url);
                    self.got.insert(url, items);
                    changed = true;
                }
                // the headlines from before stay
                Ok((url, Err(e))) => {
                    self.errs.insert(url, e);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.rx = None,
            }
        }
        if changed {
            self.rebuild();
        }
        if self.rx.is_none() && self.last.is_none_or(|t| t.elapsed() >= REFRESH) {
            self.fetch(ctx);
        }
    }

    fn rebuild(&mut self) {
        let mut seen = HashSet::new();
        self.list.clear();
        for f in self.data.feeds.iter().filter(|f| f.on) {
            for i in self.got.get(&f.url).into_iter().flatten() {
                if seen.insert(&i.link) {
                    self.list.push((f.label(), i.clone()));
                }
            }
        }
        self.list.sort_by_key(|(_, i)| std::cmp::Reverse(i.ts));
    }

    fn add_feed(&mut self, ctx: &egui::Context) {
        let mut url = self.new_url.trim().to_string();
        if !url.contains("://") {
            url.insert_str(0, "https://");
        }
        self.msg = if !is_web(&url) || !host(&url).contains('.') || url.contains(char::is_whitespace) {
            Some(tr!("Endereço inválido.", "Invalid address.").into())
        } else if self.data.feeds.iter().any(|f| f.url == url) {
            Some(tr!("Essa fonte já está na lista.", "This source is already on the list.").into())
        } else if self.data.feeds.len() >= MAX_FEEDS {
            Some(trf!("O limite é de {MAX_FEEDS} fontes.", "The limit is {MAX_FEEDS} sources."))
        } else {
            self.data.feeds.push(Feed { name: String::new(), url, on: true });
            self.new_url.clear();
            self.save();
            self.fetch(ctx);
            return;
        };
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let ctx = ui.ctx().clone();
        self.update(&ctx);
        let (mut toggle, mut remove) = (None, None);
        theme::titled_card(ui, &p, tr!("Fontes", "Sources"), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, f) in self.data.feeds.iter().enumerate() {
                    let r = ui.selectable_label(f.on, f.label()).on_hover_text(&f.url);
                    if r.clicked() {
                        toggle = Some(i);
                    }
                    r.context_menu(|ui| {
                        if ui.button(tr!("Remover", "Remove")).clicked() {
                            remove = Some(i);
                            ui.close();
                        }
                    });
                }
            });
            ui.horizontal(|ui| {
                let hint = tr!("Endereço de um feed RSS", "Address of an RSS feed");
                let r = ui.add(egui::TextEdit::singleline(&mut self.new_url).hint_text(hint).desired_width(280.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = !self.new_url.trim().is_empty();
                if ui.add_enabled(ok, egui::Button::new(tr!("Adicionar", "Add"))).clicked() || (enter && ok) {
                    self.add_feed(&ctx);
                }
                if ui.add_enabled(self.rx.is_none(), egui::Button::new(tr!("Atualizar", "Refresh"))).clicked() {
                    self.fetch(&ctx);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text(tr!("Filtrar títulos…", "Filter headlines…"))
                        .desired_width(180.0),
                );
            });
            theme::caption(
                ui,
                &p,
                tr!(
                    "Clique numa fonte para ligar ou desligar; botão direito para remover.",
                    "Click a source to turn it on or off; right-click to remove it."
                ),
            );
            for f in self.data.feeds.iter().filter(|f| f.on) {
                if let Some(e) = self.errs.get(&f.url) {
                    ui.label(RichText::new(format!("{}: {e}", f.label())).small().color(p.danger));
                }
            }
            if let Some(m) = &self.msg {
                ui.label(RichText::new(m).small().color(p.danger));
            }
        });
        if let Some(i) = toggle {
            self.data.feeds[i].on = !self.data.feeds[i].on;
            self.save();
            self.rebuild();
            if self.data.feeds[i].on && !self.got.contains_key(&self.data.feeds[i].url) {
                self.fetch(&ctx);
            }
        }
        if let Some(i) = remove {
            let f = self.data.feeds.remove(i);
            self.got.remove(&f.url);
            self.save();
            self.rebuild();
        }
        ui.add_space(6.0);
        let q = self.search.trim().to_lowercase();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            theme::titled_card(ui, &p, tr!("Últimas notícias", "Latest news"), |ui| {
                let now = cx.now.timestamp();
                let mut n = 0;
                for (src, i) in self.list.iter().filter(|(_, i)| q.is_empty() || i.title.to_lowercase().contains(&q)) {
                    headline(ui, &p, src, i, now, 15.0);
                    ui.add_space(5.0);
                    n += 1;
                }
                if n == 0 {
                    theme::caption(ui, &p, self.empty_text());
                }
            });
        });
    }

    fn empty_text(&self) -> &'static str {
        if self.rx.is_some() {
            tr!("carregando…", "loading…")
        } else if !self.list.is_empty() {
            tr!("nada com esse filtro", "nothing matches this filter")
        } else if self.data.feeds.iter().any(|f| f.on) {
            tr!("sem notícias agora", "no news now")
        } else {
            tr!("nenhuma fonte ligada", "no source turned on")
        }
    }

    pub fn home_card(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        self.update(ui.ctx());
        theme::titled_card(ui, &p, tr!("Notícias", "News"), |ui| {
            for (src, i) in self.list.iter().take(4) {
                headline(ui, &p, src, i, cx.now.timestamp(), 13.5);
            }
            if self.list.is_empty() {
                theme::caption(ui, &p, self.empty_text());
            }
        });
    }
}

impl Feed {
    fn label(&self) -> String {
        if self.name.is_empty() { host(&self.url) } else { self.name.clone() }
    }
}

fn host(url: &str) -> String {
    let h = url.split_once("://").map_or(url, |x| x.1);
    h.split(['/', '?', '#']).next().unwrap_or(h).trim_start_matches("www.").to_string()
}

fn headline(ui: &mut Ui, p: &Palette, src: &str, i: &Item, now: i64, size: f32) {
    ui.spacing_mut().item_spacing.y = 1.0;
    let text = RichText::new(&i.title).size(size).color(p.text);
    let r = ui.add(egui::Label::new(text).truncate().selectable(false).sense(Sense::click()));
    if r.on_hover_text(&i.title).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
        && let Err(e) = open::that_detached(&i.link)
    {
        store::log_line(&format!("open link failed: {e}"));
    }
    let when = ago(i.ts, now);
    theme::caption(ui, p, if when.is_empty() { src.to_string() } else { format!("{src} · {when}") });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rss_and_atom() {
        let rss = r#"<?xml version="1.0"?><rss xmlns:media="urn:m" xmlns:atom="http://www.w3.org/2005/Atom"><channel>
            <title>Site</title><atom:link href="https://x.com/feed" rel="self"/>
            <item><media:title>errado</media:title><title><![CDATA[Calor &amp; chuva <b>hoje</b>]]></title>
              <link> https://x.com/a </link><pubDate>Tue, 22 Dec 2026 21:59:37 +0000</pubDate></item>
            <item><title>perigoso</title><link>file:///C:/Windows/calc.exe</link></item>
            <item><title></title><link>https://x.com/b</link></item></channel></rss>"#;
        let (name, items) = parse(rss).expect("rss");
        assert_eq!(name, "Site");
        let want = Item { title: "Calor & chuva hoje".into(), link: "https://x.com/a".into(), ts: 1_797_976_777 };
        assert_eq!(items, vec![want]);
        let atom = "\u{feff}<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>A</title><entry><title>T</title>\
            <link rel=\"enclosure\" href=\"https://x.com/i.png\"/><link href=\"https://x.com/c\"/>\
            <updated>1970-01-01T01:00:00-01:00</updated></entry></feed>";
        let (_, items) = parse(atom).expect("atom");
        assert_eq!((items[0].link.as_str(), items[0].ts), ("https://x.com/c", 7200));
        for bad in ["", "<html><body>oi</body></html>", "<rss><channel/></rss>", "nada"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn cleans_titles() {
        assert_eq!(clean("AI &#8216;review&#x2019;  &nbsp;x"), "AI ‘review’ x");
        assert_eq!(clean("2 < 3 & ação &bogus; fim &"), "2 < 3 & ação &bogus; fim &");
        assert_eq!(clean("<a href='x'>é</a>"), "é");
    }

    #[test]
    fn labels() {
        assert_eq!(ago(0, 100), "");
        assert_eq!(ago(200, 100), "agora");
        assert_eq!(ago(1, 3601), "há 1 h");
        assert_eq!(ago(1, 86400 * 2 + 1), "há 2 d");
        assert_eq!(host("https://www.a.com/x?y"), "a.com");
    }

    #[test]
    #[ignore = "real network"]
    fn real_feeds() {
        for f in NewsData::default().feeds {
            let (name, items) = http_get(&f.url).and_then(|x| parse(&x)).unwrap_or_else(|e| panic!("{}: {e}", f.name));
            println!("{} ({name}): {} itens, {}", f.name, items.len(), items[0].title);
            assert!(items.len() > 3 && items.iter().all(|i| i.ts > 0));
        }
    }
}
