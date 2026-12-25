//! Roblox: live players, visits and votes of the experiences the user follows (public API, no login).

use super::Cx;
use super::news::ago;
use crate::store;
use crate::theme::{self, Icon, Palette};
use crate::weather::http_get;
use chrono::NaiveDate;
use eframe::egui::{self, RichText, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Roblox itself changes the numbers every 30 to 60 s; asking more often shows them as soon as they change
const REFRESH: Duration = Duration::from_secs(15);
const GOAL_REFRESH: Duration = Duration::from_secs(60);
/// While nothing shows the games: enough for the chart by hour
const HIDDEN_REFRESH: Duration = Duration::from_secs(600);
const KEEP_HOURS: i64 = 7 * 24;
const MAX_GAMES: usize = 20;
const MAX_ACCOUNTS: usize = 12;
/// Limited items come 100 per page; 20 pages (2000 items) covers all but the largest traders.
const MAX_PAGES: usize = 20;
/// 1 h of samples
const HISTORY: usize = 240;
const PEAK_DAYS: usize = 30;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct RobloxData {
    /// universe ids, in the user's order
    games: Vec<u64>,
    /// Roblox user ids whose account value is tracked, in the user's order
    accounts: Vec<u64>,
    /// most players seen on each day, by universe id
    peaks: HashMap<u64, BTreeMap<NaiveDate, u64>>,
    /// most players seen in each hour (unix time / 3600), by universe id
    hours: HashMap<u64, BTreeMap<i64, u64>>,
    /// players online that deserve a warning, by universe id
    goals: HashMap<u64, u64>,
    /// last day each goal was announced
    told: HashMap<u64, NaiveDate>,
    /// summed portfolio value over time (unix seconds, total in Robux), newest last
    portfolio: VecDeque<(i64, u64)>,
}

impl RobloxData {
    /// True once a day, when the goal is reached.
    fn goal_reached(&mut self, id: u64, n: u64, today: NaiveDate) -> bool {
        self.goals.get(&id).is_some_and(|goal| n >= *goal) && self.told.insert(id, today) != Some(today)
    }

    /// Returns true when the hour is new.
    fn note_hour(&mut self, id: u64, n: u64, hour: i64) -> bool {
        let hours = self.hours.entry(id).or_default();
        hours.retain(|h, _| *h > hour - KEEP_HOURS);
        let old = hours.insert(hour, n);
        if let Some(old) = old.filter(|old| *old > n) {
            hours.insert(hour, old);
        }
        old.is_none()
    }

    /// Returns true when it is a new peak for the day.
    fn note_peak(&mut self, id: u64, n: u64, today: NaiveDate) -> bool {
        let days = self.peaks.entry(id).or_default();
        if days.get(&today).is_some_and(|old| *old >= n) {
            return false;
        }
        days.insert(today, n);
        while days.len() > PEAK_DAYS {
            days.pop_first();
        }
        true
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Game {
    id: u64,
    root_place_id: u64,
    name: String,
    #[serde(default)]
    playing: Option<u64>,
    #[serde(default)]
    visits: Option<u64>,
    #[serde(default)]
    favorited_count: Option<u64>,
    #[serde(default)]
    updated: String,
    /// percentage of likes; comes from another request
    #[serde(skip)]
    liked: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Link {
    Place(u64),
    Universe(u64),
}

/// Game page, creator dashboard page or a bare place id.
fn parse_link(text: &str) -> Option<Link> {
    let text = text.trim();
    let after = |mark: &str| {
        let rest = &text[text.find(mark)? + mark.len()..];
        rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())].parse().ok()
    };
    after("/experiences/")
        .map(Link::Universe)
        .or_else(|| after("/games/").or_else(|| after("placeId=")).or_else(|| text.parse().ok()).map(Link::Place))
}

fn resolve(link: Link) -> Result<u64, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Answer {
        universe_id: Option<u64>,
    }
    let id = match link {
        Link::Universe(id) => id,
        Link::Place(place) => {
            let json = http_get(&format!("https://apis.roblox.com/universes/v1/places/{place}/universe"))?;
            let a: Answer = serde_json::from_str(&json)
                .map_err(|_| tr!("resposta inesperada do Roblox", "unexpected response from Roblox"))?;
            a.universe_id.ok_or(tr!("esse jogo não existe", "this game does not exist"))?
        }
    };
    if fetch(&[id])?.is_empty() { Err(tr!("esse jogo não existe", "this game does not exist").into()) } else { Ok(id) }
}

fn parse_games(json: &str) -> Result<Vec<Game>, String> {
    #[derive(Deserialize)]
    struct Answer {
        data: Vec<Game>,
    }
    serde_json::from_str::<Answer>(json)
        .map(|a| a.data)
        .map_err(|_| tr!("resposta inesperada do Roblox", "unexpected response from Roblox").into())
}

/// universe id -> percentage of likes; games without votes are left out
fn parse_votes(json: &str) -> HashMap<u64, f64> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Votes {
        id: u64,
        up_votes: u64,
        down_votes: u64,
    }
    #[derive(Deserialize)]
    struct Answer {
        data: Vec<Votes>,
    }
    let votes = serde_json::from_str::<Answer>(json).map(|a| a.data).unwrap_or_default();
    votes
        .into_iter()
        .filter(|v| v.up_votes + v.down_votes > 0)
        .map(|v| (v.id, v.up_votes as f64 / (v.up_votes + v.down_votes) as f64 * 100.0))
        .collect()
}

fn fetch(ids: &[u64]) -> Result<Vec<Game>, String> {
    let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    let mut games = parse_games(&http_get(&format!("https://games.roblox.com/v1/games?universeIds={ids}"))?)?;
    // the page is still useful without the votes
    if let Ok(json) = http_get(&format!("https://games.roblox.com/v1/games/votes?universeIds={ids}")) {
        let votes = parse_votes(&json);
        for g in &mut games {
            g.liked = votes.get(&g.id).copied();
        }
    }
    Ok(games)
}

/// One row of Rolimons' itemdetails: name, acronym, then eight numbers (RAP, value, …).
type ItemRow = (String, String, i64, i64, i64, i64, i64, i64, i64, i64);
/// A collectibles page: (asset id, RAP) pairs and the cursor of the next page.
type Page = (Vec<(u64, u64)>, Option<String>);

/// Profile link (…/users/ID/…) or a bare id. Usernames are resolved over the network instead.
fn parse_user_link(text: &str) -> Option<u64> {
    let t = text.trim();
    if let Some(i) = t.find("/users/") {
        let rest = &t[i + "/users/".len()..];
        return rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())].parse().ok();
    }
    t.parse().ok()
}

fn resolve_user(input: &str) -> Result<u64, String> {
    if let Some(id) = parse_user_link(input) {
        return Ok(id);
    }
    let name = input.trim();
    if name.is_empty() {
        return Err(tr!("digite um usuário", "type a username").into());
    }
    let body = serde_json::json!({ "usernames": [name], "excludeBannedUsers": false }).to_string();
    let mut resp = crate::weather::http_agent(Duration::from_secs(20))
        .post("https://users.roblox.com/v1/usernames/users")
        .header("Content-Type", "application/json")
        .send(body.as_bytes())
        .map_err(|e| trf!("rede: {e}", "network: {e}"))?;
    let json = resp
        .body_mut()
        .with_config()
        .limit(1_000_000)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|e| trf!("rede: {e}", "network: {e}"))?;
    #[derive(Deserialize)]
    struct U {
        id: u64,
    }
    #[derive(Deserialize)]
    struct A {
        data: Vec<U>,
    }
    serde_json::from_str::<A>(&json)
        .ok()
        .and_then(|a| a.data.into_iter().next())
        .map(|u| u.id)
        .ok_or(tr!("usuário não encontrado", "user not found").into())
}

fn fetch_user_name(id: u64) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct U {
        name: String,
        display_name: Option<String>,
    }
    let u: U = serde_json::from_str(&http_get(&format!("https://users.roblox.com/v1/users/{id}")).ok()?).ok()?;
    Some(u.display_name.filter(|s| !s.is_empty()).unwrap_or(u.name))
}

/// The account's headshot as an egui image: ask Roblox for the thumbnail URL, fetch it, decode it.
fn fetch_avatar(id: u64) -> Option<egui::ColorImage> {
    #[derive(Deserialize)]
    struct Resp {
        data: Vec<Thumb>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Thumb {
        image_url: String,
    }
    let body = http_get(&format!(
        "https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={id}&size=150x150&format=Png&isCircular=false"
    ))
    .ok()?;
    let url = serde_json::from_str::<Resp>(&body).ok()?.data.into_iter().next()?.image_url;
    if url.is_empty() {
        return None;
    }
    let bytes = crate::weather::http_bytes(&url).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw()))
}

/// Rolimons' value table: asset id → its value, keeping only items that have one.
fn parse_item_vals(json: &str) -> Result<HashMap<u64, u32>, String> {
    #[derive(Deserialize)]
    struct Dump {
        items: HashMap<String, ItemRow>,
    }
    let d: Dump = serde_json::from_str(json)
        .map_err(|_| tr!("resposta inesperada do Rolimons", "unexpected response from Rolimons"))?;
    Ok(d.items
        .into_iter()
        .filter_map(|(k, v)| Some((k.parse().ok()?, u32::try_from(v.3).ok()?)))
        .filter(|&(_, v)| v > 0)
        .collect())
}

fn fetch_item_vals() -> Result<HashMap<u64, u32>, String> {
    parse_item_vals(&http_get("https://api.rolimons.com/items/v1/itemdetails")?)
}

/// (asset id, RAP) of one collectibles page, plus the cursor of the next page.
fn parse_collectibles(json: &str) -> Result<Page, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Item {
        asset_id: u64,
        #[serde(default)]
        recent_average_price: Option<u64>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct A {
        data: Vec<Item>,
        #[serde(default)]
        next_page_cursor: Option<String>,
    }
    let a: A = serde_json::from_str(json)
        .map_err(|_| tr!("resposta inesperada do Roblox", "unexpected response from Roblox"))?;
    let items = a.data.into_iter().map(|i| (i.asset_id, i.recent_average_price.unwrap_or(0))).collect();
    Ok((items, a.next_page_cursor.filter(|s| !s.is_empty())))
}

/// (RAP total, Rolimons value total): the value falls back to each item's RAP when Rolimons has none.
fn totals(pairs: &[(u64, u64)], vals: &HashMap<u64, u32>) -> (u64, u64) {
    pairs
        .iter()
        .fold((0, 0), |(rap, value), &(asset, r)| (rap + r, value + vals.get(&asset).map_or(r, |v| u64::from(*v))))
}

fn fetch_account(id: u64, vals: &HashMap<u64, u32>) -> Result<Account, String> {
    let mut cursor: Option<String> = None;
    let (mut rap, mut value, mut items) = (0u64, 0u64, 0usize);
    for _ in 0..MAX_PAGES {
        let base = format!("https://inventory.roblox.com/v1/users/{id}/assets/collectibles?limit=100&sortOrder=Asc");
        let url = match &cursor {
            Some(c) => format!("{base}&cursor={c}"),
            None => base,
        };
        let json = http_get(&url).map_err(|e| {
            if e.contains("403") { tr!("inventário privado", "inventory is private").into() } else { e }
        })?;
        let (pairs, next) = parse_collectibles(&json)?;
        let (r, v) = totals(&pairs, vals);
        rap += r;
        value += v;
        items += pairs.len();
        match next {
            Some(c) => cursor = Some(c),
            None => break,
        }
    }
    let name = fetch_user_name(id).unwrap_or_else(|| id.to_string());
    Ok(Account { id, name, rap, value, items })
}

fn load_account(id: u64, have: Option<Arc<HashMap<u64, u32>>>) -> Result<(Account, Arc<HashMap<u64, u32>>), String> {
    let vals = match have {
        Some(v) => v,
        None => Arc::new(fetch_item_vals()?),
    };
    let acc = fetch_account(id, &vals)?;
    Ok((acc, vals))
}

enum Answer {
    Added(Result<u64, String>),
    Games(Result<Vec<Game>, String>),
    AccAdded(Result<u64, String>),
    /// a computed account, plus the Rolimons value table the worker used (cached on return)
    Account(Result<(Account, Arc<HashMap<u64, u32>>), String>),
}

/// An account's worth, worked out from its Roblox inventory and Rolimons' value table.
#[derive(Clone, Debug)]
struct Account {
    id: u64,
    name: String,
    /// sum of Roblox's recent average price
    rap: u64,
    /// sum of Rolimons values (its value, or the item's RAP where Rolimons has none)
    value: u64,
    items: usize,
}

pub struct RobloxState {
    data: RobloxData,
    path: PathBuf,
    got: HashMap<u64, Game>,
    /// how much the players changed the last time the number moved
    delta: HashMap<u64, i64>,
    got_at: Option<Instant>,
    /// players online since the Deck opened
    history: HashMap<u64, VecDeque<f32>>,
    rx: Option<Receiver<Answer>>,
    last: Option<Instant>,
    link: String,
    msg: Option<String>,
    net_err: Option<String>,
    alert: Option<String>,
    /// the request on its way came from HIDDEN_REFRESH, too sparse for the live line
    sparse: bool,
    chart_hours: i64,
    chart_relative: bool,
    // accounts (Rolimons value)
    accounts: HashMap<u64, Account>,
    item_vals: Option<Arc<HashMap<u64, u32>>>,
    acc_queue: VecDeque<u64>,
    acc_rx: Option<Receiver<Answer>>,
    acc_link: String,
    acc_msg: Option<String>,
    // account avatar headshots: loaded textures by user id, and ids that failed (so we stop retrying)
    avatars: HashMap<u64, egui::TextureHandle>,
    avatar_failed: HashSet<u64>,
    avatar_rx: Option<Receiver<(u64, Option<egui::ColorImage>)>>,
}

/// Local hour of the day with most players on average, once there is about a day of data.
fn best_hour(hours: &BTreeMap<i64, u64>) -> Option<(u32, u64)> {
    use chrono::{TimeZone, Timelike};
    let mut sum = [(0u64, 0u64); 24];
    for (h, n) in hours {
        let at = chrono::Local.timestamp_opt(h * 3600, 0).single()?;
        let s = &mut sum[at.hour() as usize];
        *s = (s.0 + n, s.1 + 1);
    }
    if sum.iter().filter(|s| s.1 > 0).count() < 20 {
        return None;
    }
    (0..24).filter(|h| sum[*h as usize].1 > 0).map(|h| (h, sum[h as usize].0 / sum[h as usize].1)).max_by_key(|x| x.1)
}

impl RobloxState {
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let mut l = store::load_or_default::<RobloxData>(&path);
        l.value.games.truncate(MAX_GAMES);
        l.value.accounts.truncate(MAX_ACCOUNTS);
        let acc_queue = l.value.accounts.iter().copied().collect();
        let s = Self {
            data: l.value,
            path,
            accounts: HashMap::new(),
            item_vals: None,
            acc_queue,
            acc_rx: None,
            acc_link: String::new(),
            acc_msg: None,
            avatars: HashMap::new(),
            avatar_failed: HashSet::new(),
            avatar_rx: None,
            got: HashMap::new(),
            delta: HashMap::new(),
            got_at: None,
            history: HashMap::new(),
            rx: None,
            last: None,
            link: String::new(),
            msg: None,
            net_err: None,
            alert: None,
            sparse: false,
            chart_hours: 24,
            chart_relative: false,
        };
        (s, l.warning)
    }

    /// Games are followed even while hidden, more often when one has a goal. Returns a goal just reached.
    pub fn watch(&mut self, ctx: &egui::Context) -> Option<String> {
        self.update(ctx, if self.data.goals.is_empty() { HIDDEN_REFRESH } else { GOAL_REFRESH });
        self.alert.take()
    }

    pub fn stop(&mut self) {
        if !self.data.games.is_empty() {
            self.save();
        }
    }

    fn save(&mut self) {
        self.msg = store::save_atomic(&self.path, &self.data)
            .err()
            .map(|e| trf!("Falha ao salvar jogos: {e}", "Could not save the games: {e}"));
    }

    /// Append a portfolio reading when the total changed (or an hour passed), capped so it never grows unbounded.
    fn push_portfolio(&mut self, total: u64) {
        let now = chrono::Local::now().timestamp();
        let record = match self.data.portfolio.back() {
            None => true,
            Some(&(t, v)) => v != total || now - t >= 3600,
        };
        if record {
            self.data.portfolio.push_back((now, total));
            while self.data.portfolio.len() > 1000 {
                self.data.portfolio.pop_front();
            }
            self.save();
        }
    }

    fn spawn(ctx: &egui::Context, job: impl FnOnce() -> Answer + Send + 'static) -> Option<Receiver<Answer>> {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("roblox".into()).spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
        spawned.is_ok().then_some(rx)
    }

    fn ask(&mut self, ctx: &egui::Context, job: impl FnOnce() -> Answer + Send + 'static) {
        self.rx = Self::spawn(ctx, job);
    }

    /// One account request at a time: collect a reply, then start the next queued id.
    fn pump_accounts(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.acc_rx {
            match rx.try_recv() {
                Ok(a) => {
                    self.acc_rx = None;
                    self.receive(a);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.acc_rx = None,
            }
        }
        if self.acc_rx.is_none()
            && let Some(id) = self.acc_queue.pop_front()
        {
            let have = self.item_vals.clone();
            self.acc_rx = Self::spawn(ctx, move || Answer::Account(load_account(id, have)));
        }
    }

    /// Fetch one missing account headshot at a time, off-thread; the texture is built here on the UI thread.
    fn pump_avatars(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.avatar_rx {
            match rx.try_recv() {
                Ok((id, Some(img))) => {
                    let tex = ctx.load_texture(format!("rbx-avatar-{id}"), img, egui::TextureOptions::LINEAR);
                    self.avatars.insert(id, tex);
                    self.avatar_rx = None;
                }
                Ok((id, None)) => {
                    self.avatar_failed.insert(id);
                    self.avatar_rx = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.avatar_rx = None,
            }
        }
        if self.avatar_rx.is_none()
            && let Some(&id) =
                self.data.accounts.iter().find(|id| !self.avatars.contains_key(id) && !self.avatar_failed.contains(id))
        {
            let (tx, rx) = mpsc::channel();
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send((id, fetch_avatar(id)));
                ctx2.request_repaint();
            });
            self.avatar_rx = Some(rx);
        }
    }

    fn update(&mut self, ctx: &egui::Context, every: Duration) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(a) => {
                    self.rx = None;
                    self.receive(a);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.rx = None,
            }
        }
        self.pump_accounts(ctx);
        self.pump_avatars(ctx);
        if self.data.games.is_empty() {
            return;
        }
        if self.rx.is_none() && self.last.is_none_or(|t| t.elapsed() >= every) {
            self.sparse = every > REFRESH && self.last.is_some();
            self.last = Some(Instant::now());
            let ids = self.data.games.clone();
            self.ask(ctx, move || Answer::Games(fetch(&ids)));
        }
        ctx.request_repaint_after(every);
    }

    fn receive(&mut self, a: Answer) {
        match a {
            Answer::Added(Ok(id)) => {
                if self.data.games.contains(&id) {
                    self.msg = Some(tr!("Esse jogo já está na lista.", "This game is already on the list.").into());
                } else {
                    self.data.games.push(id);
                    self.link.clear();
                    self.save();
                    self.last = None;
                }
            }
            Answer::Added(Err(e)) => self.msg = Some(trf!("Não consegui adicionar: {e}", "Could not add it: {e}")),
            Answer::Games(Ok(games)) => {
                self.net_err = None;
                self.got_at = Some(Instant::now());
                let (now, mut peak) = (chrono::Local::now(), false);
                let today = now.date_naive();
                for g in games {
                    if let Some(n) = g.playing {
                        peak |= self.data.note_peak(g.id, n, today);
                        peak |= self.data.note_hour(g.id, n, now.timestamp().div_euclid(3600));
                        if self.data.goal_reached(g.id, n, today) {
                            self.alert = Some(trf!(
                                "{} bateu a meta: {} jogando agora",
                                "{} reached the goal: {} playing now",
                                g.name,
                                count(Some(n))
                            ));
                            peak = true; // saved, so a restart does not repeat it
                        }
                        let h = self.history.entry(g.id).or_default();
                        if self.sparse {
                            h.clear();
                        }
                        h.push_back(n as f32);
                        if h.len() > HISTORY {
                            h.pop_front();
                        }
                    }
                    let before = self.got.get(&g.id).and_then(|old| old.playing);
                    if let (Some(a), Some(b)) = (before, g.playing)
                        && a != b
                    {
                        self.delta.insert(g.id, b as i64 - a as i64);
                    }
                    self.got.insert(g.id, g);
                }
                if peak {
                    self.save();
                }
            }
            // the numbers from before stay
            Answer::Games(Err(e)) => self.net_err = Some(e),
            Answer::AccAdded(Ok(id)) => {
                if self.data.accounts.contains(&id) {
                    self.acc_msg = Some(tr!("Essa conta já está na lista.", "This account is already listed.").into());
                } else {
                    self.data.accounts.push(id);
                    self.acc_link.clear();
                    self.save();
                    self.acc_queue.push_back(id);
                }
            }
            Answer::AccAdded(Err(e)) => {
                self.acc_msg = Some(trf!("Não consegui adicionar: {e}", "Could not add it: {e}"))
            }
            Answer::Account(Ok((acc, vals))) => {
                self.item_vals = Some(vals);
                self.accounts.insert(acc.id, acc);
            }
            Answer::Account(Err(e)) => self.acc_msg = Some(trf!("Conta: {e}", "Account: {e}")),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let ctx = ui.ctx().clone();
        self.update(&ctx, REFRESH);
        theme::titled_card(ui, &p, tr!("Acompanhar um jogo", "Follow a game"), |ui| {
            ui.horizontal(|ui| {
                let hint = tr!("Link do jogo ou do painel do criador", "Link to the game or its creator dashboard");
                let r = ui.add(egui::TextEdit::singleline(&mut self.link).hint_text(hint).desired_width(380.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = !self.link.trim().is_empty() && self.rx.is_none();
                if ui.add_enabled(ok, egui::Button::new(tr!("Adicionar", "Add"))).clicked() || (enter && ok) {
                    self.msg = match parse_link(&self.link) {
                        _ if self.data.games.len() >= MAX_GAMES => {
                            Some(trf!("O limite é de {MAX_GAMES} jogos.", "The limit is {MAX_GAMES} games."))
                        }
                        None => Some(
                            tr!(
                                "Não achei o número do jogo nesse link.",
                                "I could not find the game number in this link."
                            )
                            .into(),
                        ),
                        Some(link) => {
                            self.ask(&ctx, move || Answer::Added(resolve(link)));
                            None
                        }
                    };
                }
                if self.rx.is_some() {
                    ui.spinner();
                }
            });
            theme::caption(
                ui,
                &p,
                tr!(
                    "Dados públicos do Roblox, sem login. Consulta a cada 15 segundos com esta aba ou a Home abertas; o Roblox muda o número a cada 30 a 60 segundos.",
                    "Public Roblox data, no login. Checked every 15 seconds while this tab or Home is open; Roblox changes the number every 30 to 60 seconds."
                ),
            );
            if let Some(t) = self.got_at {
                theme::caption(ui, &p, trf!("atualizado há {} s", "updated {} s ago", t.elapsed().as_secs()));
                ctx.request_repaint_after(Duration::from_secs(1));
            }
            for e in self.msg.iter().chain(&self.net_err) {
                ui.label(RichText::new(e).small().color(p.danger));
            }
        });
        ui.add_space(6.0);
        let (mut remove, mut goal) = (None, None);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            self.accounts_ui(ui, &p, &ctx);
            self.compare(ui, &p, cx.now);
            let n = ((ui.available_width() / 420.0) as usize).clamp(1, 3);
            ui.columns(n, |cols| {
                for (i, id) in self.data.games.iter().enumerate() {
                    let ui = &mut cols[i % n];
                    let game = self.got.get(id);
                    let title = game.map_or_else(|| trf!("Jogo {id}", "Game {id}"), |g| g.name.clone());
                    theme::card(ui, &p, |ui| {
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if theme::icon_button(ui, &p, Icon::Trash, true)
                                    .on_hover_text(tr!("Tirar da lista", "Remove from the list"))
                                    .clicked()
                                {
                                    remove = Some(i);
                                }
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                                });
                            });
                        });
                        match game {
                            Some(g) => {
                                game_body(
                                    ui,
                                    &p,
                                    g,
                                    self.delta.get(id).copied(),
                                    self.history.get(id),
                                    self.data.peaks.get(id),
                                    cx.now,
                                );
                                if let Some((h, n)) = self.data.hours.get(id).and_then(best_hour) {
                                    let text = trf!(
                                        "melhor horário: {h}h, com {} em média",
                                        "best hour: {h}:00, with {} on average",
                                        count(Some(n))
                                    );
                                    theme::caption(ui, &p, text);
                                }
                                let mut n = self.data.goals.get(id).copied().unwrap_or(0);
                                ui.horizontal(|ui| {
                                    theme::caption(ui, &p, tr!("Avisar com", "Notify at"));
                                    let tip = tr!(
                                        "Jogadores ao mesmo tempo; avisa uma vez por dia, em qualquer aba",
                                        "Players at the same time; notifies once a day, on any tab"
                                    );
                                    let drag = egui::DragValue::new(&mut n)
                                        .range(0..=100_000_000u64)
                                        .custom_parser(|s| crate::convert::number(s.trim()))
                                        .custom_formatter(|v, _| {
                                            if v < 1.0 {
                                                tr!("sem meta", "no goal").into()
                                            } else {
                                                count(Some(v as u64))
                                            }
                                        });
                                    let r = ui.add(drag).on_hover_text(tip);
                                    if r.changed() || r.drag_stopped() || r.lost_focus() {
                                        goal = Some((*id, n, !r.dragged()));
                                    }
                                });
                            }
                            None => theme::caption(
                                ui,
                                &p,
                                if self.rx.is_some() {
                                    tr!("carregando…", "loading…")
                                } else {
                                    tr!("sem dados", "no data")
                                },
                            ),
                        }
                    });
                    ui.add_space(4.0);
                }
            });
        });
        if let Some((id, n, done)) = goal {
            if n == 0 {
                self.data.goals.remove(&id);
            } else if self.data.goals.insert(id, n) != Some(n) {
                self.data.told.remove(&id);
            }
            // one write per drag
            if done {
                self.save();
            }
        }
        if let Some(i) = remove {
            let id = self.data.games.remove(i);
            self.got.remove(&id);
            self.history.remove(&id);
            self.data.peaks.remove(&id);
            self.data.hours.remove(&id);
            self.data.goals.remove(&id);
            self.data.told.remove(&id);
            self.save();
        }
    }

    /// Account value via Rolimons: add an account, see its RAP and Rolimons value, refresh or remove it.
    fn accounts_ui(&mut self, ui: &mut Ui, p: &Palette, ctx: &egui::Context) {
        let busy = self.acc_rx.is_some() || !self.acc_queue.is_empty();
        theme::titled_card(ui, p, tr!("Valor de contas (Rolimons)", "Account value (Rolimons)"), |ui| {
            ui.horizontal(|ui| {
                let hint = tr!("Usuário, id ou link do perfil", "Username, id or profile link");
                let r = ui.add(egui::TextEdit::singleline(&mut self.acc_link).hint_text(hint).desired_width(300.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = !self.acc_link.trim().is_empty() && self.acc_rx.is_none();
                if ui.add_enabled(ok, egui::Button::new(tr!("Adicionar", "Add"))).clicked() || (enter && ok) {
                    if self.data.accounts.len() >= MAX_ACCOUNTS {
                        self.acc_msg =
                            Some(trf!("O limite é de {MAX_ACCOUNTS} contas.", "The limit is {MAX_ACCOUNTS} accounts."));
                    } else {
                        let input = self.acc_link.clone();
                        self.acc_rx = Self::spawn(ctx, move || Answer::AccAdded(resolve_user(&input)));
                        self.acc_msg = None;
                    }
                }
                if !self.data.accounts.is_empty()
                    && ui.add_enabled(!busy, egui::Button::new(tr!("Atualizar todas", "Refresh all"))).clicked()
                {
                    for id in self.data.accounts.clone() {
                        if !self.acc_queue.contains(&id) {
                            self.acc_queue.push_back(id);
                        }
                    }
                }
                if busy {
                    ui.spinner();
                }
            });
            theme::caption(
                ui,
                p,
                tr!(
                    "Soma dos itens limitados do inventário público, cruzada com os valores do Rolimons. O RAP vem do Roblox; o valor, do Rolimons (ou o RAP do item, quando o Rolimons não tem). Inventário privado não dá para somar.",
                    "Sum of the public inventory's limited items, matched with Rolimons values. RAP is from Roblox; the value from Rolimons (or the item's RAP when Rolimons has none). A private inventory cannot be summed."
                ),
            );
            if let Some(e) = &self.acc_msg {
                ui.label(RichText::new(e).small().color(p.danger));
            }
        });
        ui.add_space(6.0);
        // portfolio total across the accounts that have loaded
        let loaded: Vec<&Account> = self.data.accounts.iter().filter_map(|id| self.accounts.get(id)).collect();
        if !loaded.is_empty() {
            let (tv, trap, ti) =
                loaded.iter().fold((0u64, 0u64, 0usize), |(v, r, i), a| (v + a.value, r + a.rap, i + a.items));
            let count_n = loaded.len();
            let all_loaded = count_n == self.data.accounts.len();
            theme::titled_card(ui, p, tr!("Total do portfólio", "Portfolio total"), |ui| {
                ui.label(theme::big(count(Some(tv)), 30.0, p.text));
                theme::caption(ui, p, tr!("valor Rolimons somado, em Robux", "total Rolimons value, in Robux"));
                ui.columns(3, |c| {
                    for (ui, (name, val)) in c.iter_mut().zip([
                        ("RAP".to_string(), count(Some(trap))),
                        (tr!("Limitados", "Limiteds").to_string(), count(Some(ti as u64))),
                        (tr!("Contas", "Accounts").to_string(), count(Some(count_n as u64))),
                    ]) {
                        theme::caption(ui, p, name);
                        ui.label(val);
                    }
                });
            });
            ui.add_space(6.0);
            // keep a value-over-time trail once every account has a number
            if all_loaded && tv > 0 {
                self.push_portfolio(tv);
            }
            if self.data.portfolio.len() >= 2 {
                use egui_plot::{Line, Plot, PlotPoints};
                theme::titled_card(ui, p, tr!("Histórico do portfólio", "Portfolio history"), |ui| {
                    let first = self.data.portfolio.front().map_or(0, |x| x.0);
                    let pts: Vec<[f64; 2]> =
                        self.data.portfolio.iter().map(|&(t, v)| [(t - first) as f64 / 86400.0, v as f64]).collect();
                    Plot::new("rbx_portfolio")
                        .height(150.0)
                        .allow_drag(false)
                        .allow_zoom(false)
                        .allow_scroll(false)
                        .show_axes([false, true])
                        .y_axis_formatter(|m, _| theme::thousands(&format!("{:.0}", m.value.max(0.0))))
                        .show(ui, |plot| {
                            plot.line(
                                Line::new(tr!("valor", "value"), PlotPoints::from(pts)).color(p.accent).width(2.0),
                            );
                        });
                    theme::caption(
                        ui,
                        p,
                        trf!(
                            "{} leituras, uma por mudança de valor (em dias)",
                            "{} readings, one per value change (in days)",
                            self.data.portfolio.len()
                        ),
                    );
                });
                ui.add_space(6.0);
            }
        }
        let (mut remove, mut refresh, mut open, mut profile): (Option<u64>, Option<u64>, Option<u64>, Option<u64>) =
            (None, None, None, None);
        // show the richest first; accounts still loading fall to the end
        let mut ids = self.data.accounts.clone();
        ids.sort_by(|a, b| {
            let val = |id: &u64| self.accounts.get(id).map(|x| x.value);
            val(b).cmp(&val(a))
        });
        let n = ((ui.available_width() / 300.0) as usize).clamp(1, 3);
        ui.columns(n, |cols| {
            for (i, id) in ids.iter().enumerate() {
                let ui = &mut cols[i % n];
                let acc = self.accounts.get(id);
                let avatar = self.avatars.get(id);
                theme::card(ui, p, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::icon_button(ui, p, Icon::Trash, true)
                                .on_hover_text(tr!("Tirar da lista", "Remove from the list"))
                                .clicked()
                            {
                                remove = Some(*id);
                            }
                            let title = acc.map_or_else(|| trf!("Conta {id}", "Account {id}"), |a| a.name.clone());
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                if let Some(tex) = avatar {
                                    ui.add(egui::Image::new(tex).fit_to_exact_size(vec2(28.0, 28.0)));
                                }
                                ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                            });
                        });
                    });
                    match acc {
                        Some(a) => {
                            ui.label(theme::big(count(Some(a.value)), 28.0, p.text));
                            theme::caption(ui, p, tr!("valor Rolimons, em Robux", "Rolimons value, in Robux"));
                            ui.columns(2, |c| {
                                for (ui, (name, v)) in c.iter_mut().zip([
                                    ("RAP".to_string(), count(Some(a.rap))),
                                    (tr!("Limitados", "Limiteds").to_string(), count(Some(a.items as u64))),
                                ]) {
                                    theme::caption(ui, p, name);
                                    ui.label(v);
                                }
                            });
                            ui.horizontal(|ui| {
                                if ui.button(tr!("Atualizar", "Refresh")).clicked() {
                                    refresh = Some(*id);
                                }
                                if ui.button(tr!("Abrir no Rolimons", "Open in Rolimons")).clicked() {
                                    open = Some(*id);
                                }
                                if ui.button(tr!("Abrir perfil", "Open profile")).clicked() {
                                    profile = Some(*id);
                                }
                            });
                        }
                        None => theme::caption(
                            ui,
                            p,
                            if busy { tr!("calculando…", "working…") } else { tr!("sem dados", "no data") },
                        ),
                    }
                });
                ui.add_space(4.0);
            }
        });
        if let Some(id) = remove {
            self.data.accounts.retain(|x| *x != id);
            self.accounts.remove(&id);
            self.acc_queue.retain(|q| *q != id);
            self.save();
        }
        if let Some(id) = refresh.filter(|id| !self.acc_queue.contains(id)) {
            self.acc_queue.push_back(id);
        }
        if let Some(id) = open {
            let _ = open::that_detached(format!("https://www.rolimons.com/player/{id}"));
        }
        if let Some(id) = profile {
            let _ = open::that_detached(format!("https://www.roblox.com/users/{id}/profile"));
        }
        ui.add_space(4.0);
    }

    /// Players by hour, one line per game.
    fn compare(&mut self, ui: &mut Ui, p: &Palette, now: chrono::DateTime<chrono::Local>) {
        use egui_plot::{Legend, Line, LineStyle, Plot, PlotPoints};
        if !self.data.hours.values().any(|h| h.len() > 1) {
            return;
        }
        theme::titled_card(ui, p, tr!("Jogadores por hora", "Players per hour"), |ui| {
            ui.horizontal(|ui| {
                for (n, name) in [(24, "24 h"), (KEEP_HOURS, tr!("7 dias", "7 days"))] {
                    ui.selectable_value(&mut self.chart_hours, n, name);
                }
                ui.checkbox(&mut self.chart_relative, tr!("Comparar em % do recorde", "Compare as % of the record"))
                    .on_hover_text(tr!(
                        "Deixa um jogo pequeno e um gigante na mesma escala",
                        "Puts a small game and a huge one on the same scale"
                    ));
            });
            let hour = now.timestamp().div_euclid(3600);
            let time = move |x: f64| now + chrono::Duration::hours(x.round() as i64);
            let (relative, days) = (self.chart_relative, self.chart_hours > 24);
            let value = move |y: f64| if relative { format!("{y:.0}%") } else { count(Some(y.max(0.0) as u64)) };
            let since = hour - self.chart_hours;
            let seen = self.data.hours.values().flat_map(|h| h.range(since..)).map(|h| *h.1).max().unwrap_or(0);
            let top = if relative { 100.0 } else { seen as f64 };
            Plot::new("rbx_hours")
                .height(210.0)
                .legend(Legend::default().position(egui_plot::Corner::LeftTop))
                .allow_drag(false)
                .allow_zoom(false)
                .allow_scroll(false)
                .allow_boxed_zoom(false)
                .include_x(-(self.chart_hours as f64))
                .include_x(0.0)
                .include_y(0.0)
                .include_y(top * (1.1 + 0.16 * self.data.games.len().min(5) as f64)) // room for the names
                .x_axis_formatter(move |m, _| {
                    time(m.value).format(if days { tr!("%d/%m", "%b %-d") } else { tr!("%Hh", "%H:00") }).to_string()
                })
                .y_axis_formatter(move |m, _| value(m.value))
                .label_formatter(move |at| match at {
                    egui_plot::HoverPosition::NearDataPoint { plot_name, position, .. } if !plot_name.is_empty() => {
                        let when = time(position.x).format(tr!("%d/%m %Hh", "%b %-d %H:00"));
                        Some(format!("{plot_name}\n{when}\n{}", value(position.y)))
                    }
                    _ => None,
                })
                .show(ui, |plot| {
                    for (i, id) in self.data.games.iter().enumerate() {
                        let Some(hours) = self.data.hours.get(id) else { continue };
                        let best = hours.values().copied().max().unwrap_or(0).max(1) as f64;
                        let pts: Vec<[f64; 2]> = hours
                            .range(since..)
                            .map(|(h, n)| [(h - hour) as f64, *n as f64 * if relative { 100.0 / best } else { 1.0 }])
                            .collect();
                        let name = self.got.get(id).map_or_else(|| trf!("Jogo {id}", "Game {id}"), |g| g.name.clone());
                        // black and white tells the lines apart by their pattern
                        let (color, style) = if p.mono {
                            let style = match i % 3 {
                                0 => LineStyle::Solid,
                                1 => LineStyle::dashed_loose(),
                                _ => LineStyle::dotted_dense(),
                            };
                            ([p.text, p.muted][i % 2], style)
                        } else {
                            let colors: Vec<_> = theme::ACCENTS[3..].iter().filter_map(|a| a.1).collect();
                            (p.with_accent(colors[i % colors.len()]).accent, LineStyle::Solid)
                        };
                        // hours with the Deck closed are a gap, not a straight line
                        for part in pts.chunk_by(|a, b| b[0] - a[0] < 1.5) {
                            let line = Line::new(name.clone(), PlotPoints::from(part.to_vec()))
                                .id(egui::Id::unique((id, part[0][0] as i64)))
                                .color(color)
                                .style(style)
                                .width(2.0);
                            plot.line(line);
                        }
                    }
                });
            theme::caption(
                ui,
                p,
                tr!(
                    "O maior número visto em cada hora, só com o Deck aberto. Clique em um nome para esconder a linha.",
                    "The highest number seen in each hour, only while the Deck is open. Click a name to hide its line."
                ),
            );
        });
        ui.add_space(4.0);
    }

    pub fn home_card(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        self.update(ui.ctx(), REFRESH);
        theme::titled_card(ui, &p, "Roblox", |ui| {
            if self.data.games.is_empty() {
                theme::caption(ui, &p, tr!("adicione um jogo na aba Roblox", "add a game in the Roblox tab"));
            }
            for id in self.data.games.iter().take(4) {
                let game = self.got.get(id);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(count(game.and_then(|g| g.playing))).strong());
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let name = game.map_or(
                                if self.got.is_empty() {
                                    tr!("carregando…", "loading…")
                                } else {
                                    tr!("sem dados", "no data")
                                },
                                |g| &g.name,
                            );
                            ui.add(egui::Label::new(RichText::new(name).color(p.muted)).truncate());
                        });
                    });
                });
            }
            if self.net_err.is_some() {
                theme::caption(ui, &p, tr!("sem conexão com o Roblox", "no connection to Roblox"));
            }
        });
    }
}

fn count(n: Option<u64>) -> String {
    n.map_or("–".into(), |n| theme::thousands(&n.to_string()))
}

fn game_body(
    ui: &mut Ui,
    p: &Palette,
    g: &Game,
    delta: Option<i64>,
    history: Option<&VecDeque<f32>>,
    peaks: Option<&BTreeMap<NaiveDate, u64>>,
    now: chrono::DateTime<chrono::Local>,
) {
    ui.horizontal(|ui| {
        // rolls to the new number
        let id = egui::Id::unique(("rbx_n", g.id));
        let shown = g.playing.map(|n| ui.ctx().animate_value_with_time(id, n as f32, 0.8).round() as u64);
        ui.label(theme::big(count(shown), 34.0, p.text));
        ui.label(RichText::new(tr!("jogando agora", "playing now")).color(p.muted));
        if let Some(d) = delta {
            let (sign, col) = if d > 0 { ("+", p.ok) } else { ("-", p.danger) };
            ui.label(RichText::new(format!("{sign}{}", count(Some(d.unsigned_abs())))).strong().color(col))
                .on_hover_text(tr!("Última mudança", "Last change"));
        }
    });
    if let Some(h) = history.filter(|h| h.len() > 1) {
        theme::sparkline(ui, p, h, vec2(ui.available_width(), 40.0), p.accent, None);
    }
    if let Some(days) = peaks {
        let today = days.get(&now.date_naive()).copied();
        // the last key wins a tie, so the most recent day is shown
        if let Some((day, best)) = days.iter().max_by_key(|d| d.1) {
            let text = trf!(
                "pico hoje: {} · recorde: {} em {}",
                "peak today: {} · record: {} on {}",
                count(today),
                count(Some(*best)),
                day.format(tr!("%d/%m", "%b %-d"))
            );
            ui.label(RichText::new(text).small().color(p.muted)).on_hover_text(tr!(
                "Medido só com o Deck aberto, últimos 30 dias",
                "Measured only while the Deck is open, last 30 days"
            ));
        }
    }
    ui.columns(3, |c| {
        let liked = g.liked.map_or("–".into(), |v| format!("{v:.0}%"));
        for (ui, (name, v)) in c.iter_mut().zip([
            (tr!("Visitas", "Visits"), count(g.visits)),
            (tr!("Favoritos", "Favorites"), count(g.favorited_count)),
            (tr!("Gostaram", "Liked"), liked),
        ]) {
            theme::caption(ui, p, name);
            ui.label(v);
        }
    });
    ui.horizontal(|ui| {
        if ui.button(tr!("Abrir página", "Open page")).clicked()
            && let Err(e) = open::that_detached(format!("https://www.roblox.com/games/{}", g.root_place_id))
        {
            store::log_line(&format!("open link failed: {e}"));
        }
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(&g.updated) {
            theme::caption(ui, p, trf!("atualizado {}", "updated {}", ago(t.timestamp(), now.timestamp())));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        for (text, want) in [
            ("https://www.roblox.com/games/920587237/Adopt-Me", Some(Link::Place(920587237))),
            ("https://www.roblox.com/pt/games/12?x=1", Some(Link::Place(12))),
            ("https://www.roblox.com/games/start?placeId=77&launch=1", Some(Link::Place(77))),
            (
                "https://create.roblox.com/dashboard/creations/experiences/383310974/overview",
                Some(Link::Universe(383310974)),
            ),
            (" 920587237 ", Some(Link::Place(920587237))),
            ("https://www.roblox.com/users/1/profile", None),
            ("ação", None),
            ("", None),
        ] {
            assert_eq!(parse_link(text), want, "{text}");
        }
    }

    #[test]
    fn answers() {
        let json = r#"{"data":[{"id":1,"rootPlaceId":2,"name":"A","playing":3,"visits":4,"favoritedCount":5,
            "updated":"2026-12-23T18:02:24.483Z"},{"id":6,"rootPlaceId":7,"name":"B","playing":null}]}"#;
        let g = parse_games(json).expect("games");
        assert_eq!((g[0].playing, g[0].favorited_count, g[1].playing), (Some(3), Some(5), None));
        assert!(parse_games("<html>").is_err());
        let v = parse_votes(r#"{"data":[{"id":1,"upVotes":3,"downVotes":1},{"id":2,"upVotes":0,"downVotes":0}]}"#);
        assert_eq!(v, HashMap::from([(1, 75.0)]));
        assert!(parse_votes("x").is_empty());
    }

    #[test]
    fn account_math() {
        assert_eq!(parse_user_link("https://www.roblox.com/users/156/profile"), Some(156));
        assert_eq!(parse_user_link(" 156 "), Some(156));
        assert_eq!(parse_user_link("builderman"), None); // a name needs the network

        let vals = parse_item_vals(
            r#"{"items":{"1029025":["Fedora","CF",488236,480000,0,0,0,0,0,0],
                "1031429":["Domino","DC",5726071,24000000,0,0,0,0,0,0],
                "9999":["NoValue","",100,-1,0,0,0,0,0,0]}}"#,
        )
        .expect("vals");
        assert_eq!((vals.get(&1029025), vals.get(&1031429), vals.get(&9999)), (Some(&480000), Some(&24000000), None));

        let page = r#"{"nextPageCursor":"abc","data":[
            {"userAssetId":1,"assetId":1029025,"recentAveragePrice":490000},
            {"userAssetId":2,"assetId":9999,"recentAveragePrice":120},
            {"userAssetId":3,"assetId":55,"recentAveragePrice":null}]}"#;
        let (pairs, cursor) = parse_collectibles(page).expect("page");
        assert_eq!((pairs.len(), cursor.as_deref()), (3, Some("abc")));
        // RAP sums Roblox prices; value takes Rolimons (480000) where it has one, else the item's RAP
        // (120 for asset 9999; asset 55 has no price, so 0).
        assert_eq!(totals(&pairs, &vals), (490120, 480120));
        assert_eq!(parse_collectibles(r#"{"data":[]}"#).expect("empty"), (vec![], None));
    }

    #[test]
    #[ignore = "real network"]
    fn real_account() {
        let id = resolve_user("builderman").expect("resolve");
        assert_eq!(id, 156);
        let vals = fetch_item_vals().expect("vals");
        assert!(vals.len() > 500);
        let acc = fetch_account(id, &vals).expect("account");
        println!("{} rap={} value={} items={}", acc.name, acc.rap, acc.value, acc.items);
        assert!(acc.items > 0 && acc.value > 0);
    }

    #[test]
    #[ignore = "real network"]
    fn real_game() {
        let id = resolve(Link::Place(920587237)).expect("resolve");
        let g = fetch(&[id]).expect("fetch");
        println!("{:?}", g[0]);
        assert!(g[0].playing.is_some() && g[0].liked.is_some());
        assert!(resolve(Link::Place(1)).is_err() && resolve(Link::Universe(1)).is_err());
    }

    #[test]
    fn goal_is_told_once_a_day() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).expect("date");
        let mut d = RobloxData::default();
        assert!(!d.goal_reached(1, 50, day(1)));
        d.goals.insert(1, 50);
        assert!(!d.goal_reached(1, 49, day(1)));
        assert!(d.goal_reached(1, 50, day(1)) && !d.goal_reached(1, 60, day(1)));
        assert!(d.goal_reached(1, 60, day(2)));
    }

    #[test]
    fn hours() {
        let mut d = RobloxData::default();
        assert!(d.note_hour(1, 5, 1000) && !d.note_hour(1, 9, 1000) && !d.note_hour(1, 3, 1000));
        assert_eq!((d.hours[&1][&1000], best_hour(&d.hours[&1])), (9, None));
        for h in 1001..1300 {
            d.note_hour(1, if h % 24 == 7 { 50 } else { 10 }, h);
        }
        assert_eq!(d.hours[&1].len() as i64, KEEP_HOURS);
        let local = |h: i64| {
            let at = chrono::DateTime::from_timestamp(h * 3600, 0).expect("time").with_timezone(&chrono::Local);
            chrono::Timelike::hour(&at)
        };
        let want = d.hours[&1].iter().find(|h| *h.1 == 50).map(|h| (local(*h.0), 50));
        assert_eq!(best_hour(&d.hours[&1]), want);
    }

    #[test]
    fn peaks_keep_the_best_of_each_day() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, 1).expect("date") + chrono::Days::new(d);
        let mut d = RobloxData::default();
        assert!(d.note_peak(1, 5, day(0)) && !d.note_peak(1, 5, day(0)) && !d.note_peak(1, 3, day(0)));
        assert!(d.note_peak(1, 9, day(0)) && d.note_peak(1, 2, day(1)));
        assert_eq!(d.peaks[&1], BTreeMap::from([(day(0), 9), (day(1), 2)]));
        for i in 2..40 {
            d.note_peak(1, 1, day(i));
        }
        assert_eq!((d.peaks[&1].len(), d.peaks[&1].first_key_value()), (PEAK_DAYS, Some((&day(10), &1))));
        let back: RobloxData = serde_json::from_str(&serde_json::to_string(&d).expect("json")).expect("json");
        assert_eq!(back.peaks, d.peaks);
    }

    #[test]
    fn form_with_clicks() {
        let path = std::env::temp_dir().join(format!("deck-roblox-ui-{}.json", std::process::id()));
        let (mut s, _) = RobloxState::load(path.clone());
        let (cx, mut scr) = (crate::uitest::cx(), crate::uitest::Screen::new());
        for _ in 0..2 {
            scr.frame(vec![], |ui| s.show(ui, &cx));
        }
        scr.click("Link do jogo ou do painel do criador", |ui| s.show(ui, &cx));
        scr.write("https://www.roblox.com/users/1", |ui| s.show(ui, &cx));
        scr.click("Adicionar", |ui| s.show(ui, &cx));
        assert!(scr.has("Não achei o número do jogo") && s.rx.is_none());
        s.receive(Answer::Added(Ok(7)));
        s.receive(Answer::Added(Ok(7)));
        assert_eq!((s.data.games.as_slice(), s.link.as_str()), (&[7][..], ""));
        assert!(s.msg.as_deref().is_some_and(|m| m.contains("já está")));
        let _ = std::fs::remove_file(path);
    }
}
