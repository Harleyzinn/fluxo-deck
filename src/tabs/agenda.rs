//! Agenda tab: month grid, day list, event form, .ics import/feed, reminders, plus habit tracker.

use super::Cx;
use crate::agenda::{self, AgendaData, Countdown, Event, FeedCmd, FeedResult, Freq, Habit, MONTHS, Rule, WD_SHORT};
use crate::store;
use crate::theme::{self, Palette};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime};
use eframe::egui::{self, Align2, FontId, Rect, RichText, Sense, Stroke, Ui, vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration as StdDuration, Instant};

const SAVE_DEBOUNCE: StdDuration = StdDuration::from_millis(700);
/// How late a reminder may still be shown.
const LATE_MIN: i64 = 12 * 60;
const SNOOZE_MIN: i64 = 10;
const REPEATS: [&str; 5] = ["Não repete", "Diário", "Semanal", "Mensal", "Anual"];

/// One occurrence of an event on a given date.
#[derive(Clone)]
struct Occ {
    date: NaiveDate,
    time: Option<NaiveTime>,
    title: String,
    dur: u32,
    remind: Option<u32>,
    key_id: String,
    feed: bool,
    idx: usize,
    recurring: bool,
}

type RangeCache = HashMap<(NaiveDate, NaiveDate), (u64, Vec<Occ>)>;

struct Form {
    idx: Option<usize>,
    title: String,
    date: String,
    time: String,
    dur: u32,
    repeat: usize,
    orig_repeat: usize,
    remind: bool,
    remind_min: u32,
    err: Option<String>,
}

pub struct AgendaState {
    data: AgendaData,
    path: PathBuf,
    dirty_since: Option<Instant>,
    version: u64,
    cache: RefCell<RangeCache>,
    ym: (i32, u32),
    sel: NaiveDate,
    form: Option<Form>,
    pub alert: Option<String>,
    /// titles of the reminders in the banner, to show them again later
    alert_titles: Vec<String>,
    ftx: Sender<FeedCmd>,
    frx: Receiver<FeedResult>,
    feed_err: Option<String>,
    import_path: String,
    url_draft: String,
    msg: Option<String>,
    new_habit: String,
    new_count: (String, String),
    count_err: bool,
}

fn repeat_idx(r: &Option<Rule>) -> usize {
    match r.as_ref().map(|r| r.freq) {
        None => 0,
        Some(Freq::Daily) => 1,
        Some(Freq::Weekly) => 2,
        Some(Freq::Monthly) => 3,
        Some(Freq::Yearly) => 4,
    }
}

fn toast(msg: String) {
    // own thread: the toast call can block; failure only goes to crash.log (same helper pattern as the Focus timers)
    std::thread::spawn(move || {
        if let Err(e) = notify_rust::Notification::new().summary("Deck · Agenda").body(&msg).show() {
            store::log_line(&format!("toast failed: {e}"));
        }
    });
}

impl AgendaState {
    pub fn load(path: PathBuf, ctx: egui::Context, today: NaiveDate) -> (Self, Option<String>) {
        let l = store::load_or_default::<AgendaData>(&path);
        let (ftx, frx) = agenda::spawn_feed(ctx);
        let url = l.value.feed_url.clone();
        let s = Self {
            data: l.value,
            path,
            dirty_since: None,
            version: 1,
            cache: RefCell::default(),
            ym: (today.year(), today.month()),
            sel: today,
            form: None,
            alert: None,
            alert_titles: vec![],
            ftx,
            frx,
            feed_err: None,
            import_path: String::new(),
            url_draft: url.clone(),
            msg: None,
            new_habit: String::new(),
            new_count: Default::default(),
            count_err: false,
        };
        if !url.is_empty() {
            let _ = s.ftx.send(FeedCmd::Url(url));
        }
        (s, l.warning)
    }

    fn touch(&mut self) {
        self.version += 1;
        self.dirty_since.get_or_insert_with(Instant::now);
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty_since.is_some()
    }

    pub fn flush(&mut self, force: bool) -> Option<String> {
        if !self.dirty_since.is_some_and(|t| force || t.elapsed() >= SAVE_DEBOUNCE) {
            return None;
        }
        match store::save_atomic(&self.path, &self.data) {
            Ok(()) => {
                self.dirty_since = None;
                None
            }
            Err(e) => {
                self.dirty_since = Some(Instant::now());
                Some(trf!("Falha ao salvar agenda: {e}", "Could not save the calendar: {e}"))
            }
        }
    }

    pub fn stop(&mut self) {
        let _ = self.ftx.send(FeedCmd::Quit);
        let _ = self.flush(true);
    }

    pub fn poll(&mut self) {
        while let Ok(r) = self.frx.try_recv() {
            match r {
                Ok(ev) => {
                    self.data.feed = ev;
                    self.data.feed_ts = chrono::Utc::now().timestamp();
                    self.feed_err = None;
                    self.touch();
                }
                Err(e) => self.feed_err = Some(e),
            }
        }
    }

    fn next_id(&mut self) -> u64 {
        self.data.next_id += 1;
        self.data.next_id
    }

    /// All occurrences in [from, to], sorted; cached until the data changes.
    fn range(&self, from: NaiveDate, to: NaiveDate) -> Vec<Occ> {
        if let Some((v, o)) = self.cache.borrow().get(&(from, to))
            && *v == self.version
        {
            return o.clone();
        }
        let mut out = vec![];
        for (feed, list) in [(false, &self.data.events), (true, &self.data.feed)] {
            for (idx, e) in list.iter().enumerate() {
                for date in agenda::occurrences(e, from, to) {
                    out.push(Occ {
                        date,
                        time: e.time,
                        title: e.title.clone(),
                        dur: e.dur_min,
                        remind: e.remind,
                        key_id: e.key_id(),
                        feed,
                        idx,
                        recurring: e.rule.is_some(),
                    });
                }
            }
        }
        out.sort_by_key(|o| (o.date, o.time));
        let mut c = self.cache.borrow_mut();
        c.retain(|_, (v, _)| *v == self.version);
        c.insert((from, to), (self.version, out.clone()));
        out
    }

    /// One-off reminder at that moment.
    pub fn add_reminder(&mut self, at: chrono::NaiveDateTime, title: String) {
        let id = self.next_id();
        let (date, time) = (at.date(), Some(at.time()));
        self.data.events.push(Event { id, title, date, time, remind: Some(0), ..Event::default() });
        self.touch();
    }

    /// Fire due reminders (banner + Windows toast). Cheap: reads the cached 2-day window.
    pub fn tick(&mut self, now: DateTime<Local>, notify: bool) {
        let (today, now) = (now.date_naive(), now.naive_local());
        let mut fire = vec![];
        for (_, title) in self.data.snoozed.extract_if(.., |s| s.0 <= now) {
            fire.push((None, trf!("{title} · adiado", "{title} · snoozed"), title));
        }
        for o in self.range(today - Duration::days(1), today + Duration::days(1)) {
            let (Some(t), Some(m)) = (o.time, o.remind) else { continue };
            let start = o.date.and_time(t);
            // the user's own ones still show up when the Deck was closed at the time; a synced calendar
            // would bring back the whole day at once
            let late = if o.feed { i64::from(o.dur.max(1)) } else { i64::from(o.dur).max(LATE_MIN) };
            let key = format!("{}|{}|{}", o.date, o.key_id, t.format("%H:%M"));
            if start - Duration::minutes(i64::from(m)) <= now
                && now < start + Duration::minutes(late)
                && !self.data.fired.contains(&key)
            {
                let left = (start - now).num_minutes();
                let when = if left > 0 {
                    trf!("em {left} min ({})", "in {left} min ({})", t.format("%H:%M"))
                } else if left < -1 {
                    trf!("era às {}", "was at {}", t.format("%H:%M"))
                } else {
                    trf!("agora ({})", "now ({})", t.format("%H:%M"))
                };
                fire.push((Some(key), format!("{} · {when}", o.title), o.title));
            }
        }
        let yesterday = (today - Duration::days(1)).to_string();
        let before = self.data.fired.len();
        self.data.fired.retain(|k| k.get(..10).is_some_and(|d| d >= yesterday.as_str()));
        let mut changed = before != self.data.fired.len();
        if self.alert.is_none() {
            self.alert_titles.clear();
        }
        for (key, text, title) in fire {
            self.data.fired.extend(key);
            self.alert_titles.push(title);
            // two at the same moment are both shown
            self.alert = Some(match self.alert.take() {
                Some(old) => format!("{old}\n{text}"),
                None => text.clone(),
            });
            if notify {
                toast(text);
            }
            changed = true;
        }
        if changed {
            self.dirty_since.get_or_insert_with(Instant::now);
        }
    }

    /// Time until the next pending reminder (at most 30 min so day rollover is noticed).
    pub fn next_deadline(&self, now: DateTime<Local>) -> StdDuration {
        let (today, now) = (now.date_naive(), now.naive_local());
        let mut best = StdDuration::from_secs(1800);
        for (at, _) in &self.data.snoozed {
            best = best.min((*at - now).to_std().unwrap_or_default() + StdDuration::from_millis(50));
        }
        for o in self.range(today, today + Duration::days(1)) {
            let (Some(t), Some(m)) = (o.time, o.remind) else { continue };
            let key = format!("{}|{}|{}", o.date, o.key_id, t.format("%H:%M"));
            if let Ok(d) = (o.date.and_time(t) - Duration::minutes(i64::from(m)) - now).to_std()
                && !self.data.fired.contains(&key)
            {
                best = best.min(d + StdDuration::from_millis(50));
            }
        }
        best
    }

    /// In-app reminder banner; call at the top of the central panel.
    pub fn banner(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(msg) = self.alert.clone() else { return };
        egui::Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.5, p.text))
            .corner_radius(p.look.radius)
            .inner_margin(egui::Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(trf!("Lembrete: {msg}", "Reminder: {msg}")).strong().color(p.text));
                    let later = ui.button(tr!("Daqui a 10 min", "In 10 min")).clicked();
                    if later {
                        let at = Local::now().naive_local() + Duration::minutes(SNOOZE_MIN);
                        self.data.snoozed.extend(self.alert_titles.drain(..).map(|t| (at, t)));
                        self.dirty_since.get_or_insert_with(Instant::now);
                    }
                    if ui.button(tr!("Dispensar", "Dismiss")).clicked() || later {
                        self.alert = None;
                        self.alert_titles.clear();
                    }
                });
            });
        ui.add_space(6.0);
    }

    // ---------------------------------------------------------------- UI

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let today = cx.now.date_naive();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.columns(2, |c| {
                self.month_card(&mut c[0], &p, today);
                self.day_card(&mut c[1], &p, today);
            });
            ui.add_space(6.0);
            self.countdowns_full(ui, &p, today);
            ui.add_space(6.0);
            self.habits_card_full(ui, &p, today);
            ui.add_space(6.0);
            self.import_card(ui, &p);
        });
    }

    fn month_card(&mut self, ui: &mut Ui, p: &Palette, today: NaiveDate) {
        theme::card(ui, p, |ui| {
            ui.horizontal(|ui| {
                let (y, m) = self.ym;
                if ui.small_button("<").clicked() {
                    self.ym = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
                }
                ui.label(
                    RichText::new(format!("{} {}", crate::lang::named(MONTHS[(m as usize - 1).min(11)]), y)).strong(),
                );
                if ui.small_button(">").clicked() {
                    self.ym = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
                }
                if ui.small_button(tr!("Hoje", "Today")).clicked() {
                    self.ym = (today.year(), today.month());
                    self.sel = today;
                }
            });
            self.ym.0 = self.ym.0.clamp(1971, 2199);
            let grid = agenda::month_grid(self.ym.0, self.ym.1);
            let occ = self.range(grid[0], grid[41]);
            let w = ui.available_width() / 7.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for n in WD_SHORT.map(crate::lang::named) {
                    ui.add_sized([w, 18.0], egui::Label::new(RichText::new(n).small().color(p.muted)));
                }
            });
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            for row in grid.chunks(7) {
                ui.horizontal(|ui| {
                    for &d in row {
                        let (rect, resp) = ui.allocate_exact_size(vec2(w, 44.0), Sense::click());
                        let cell = rect.shrink(2.0);
                        let is_today = d == today;
                        if is_today {
                            ui.painter().rect_filled(cell, 6, p.text);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(cell, 6, p.panel);
                        }
                        if d == self.sel {
                            ui.painter().rect_stroke(cell, 6, Stroke::new(1.5, p.text), egui::StrokeKind::Inside);
                        }
                        let in_month = d.month() == self.ym.1;
                        let col = if is_today {
                            p.bg
                        } else if in_month {
                            p.text
                        } else {
                            p.border
                        };
                        ui.painter().text(
                            cell.center_top() + vec2(0.0, 6.0),
                            Align2::CENTER_TOP,
                            d.day().to_string(),
                            FontId::proportional(14.0),
                            col,
                        );
                        if occ.iter().any(|o| o.date == d) {
                            ui.painter().circle_filled(
                                cell.center_bottom() - vec2(0.0, 7.0),
                                2.5,
                                if is_today { p.bg } else { p.muted },
                            );
                        }
                        if resp.clicked() {
                            self.sel = d;
                            if !in_month {
                                self.ym = (d.year(), d.month());
                            }
                        }
                    }
                });
            }
        });
    }

    fn day_card(&mut self, ui: &mut Ui, p: &Palette, today: NaiveDate) {
        let title = format!(
            "{} {}",
            crate::lang::named(WD_SHORT[self.sel.weekday().num_days_from_monday() as usize]),
            self.sel.format(tr!("%d/%m/%Y", "%b %-d, %Y"))
        );
        theme::titled_card(ui, p, &title, |ui| {
            let items = self.range(self.sel, self.sel);
            let (mut edit, mut del) = (None, None);
            if items.is_empty() {
                theme::caption(
                    ui,
                    p,
                    if self.sel == today {
                        tr!("Nada para hoje.", "Nothing for today.")
                    } else {
                        tr!("Sem eventos neste dia.", "No events on this day.")
                    },
                );
            }
            for o in &items {
                ui.horizontal(|ui| {
                    let t = o.time.map_or(tr!("dia todo", "all day").to_string(), |t| format!("{}", t.format("%H:%M")));
                    ui.add_sized([62.0, 20.0], egui::Label::new(RichText::new(t).monospace().color(p.muted)));
                    ui.label(&o.title);
                    if o.recurring {
                        theme::caption(ui, p, tr!("repete", "repeats"));
                    }
                    if o.feed {
                        theme::caption(ui, p, "ics");
                    } else {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::icon_button(ui, p, theme::Icon::Trash, true).clicked() {
                                del = Some(o.idx);
                            }
                            if ui.small_button(tr!("Editar", "Edit")).clicked() {
                                edit = Some(o.idx);
                            }
                        });
                    }
                });
            }
            if let Some(i) = del {
                self.data.events.remove(i);
                self.touch();
            }
            if let Some(i) = edit.filter(|i| *i < self.data.events.len()) {
                let e = &self.data.events[i];
                self.form = Some(Form {
                    idx: Some(i),
                    title: e.title.clone(),
                    date: e.date.to_string(),
                    time: e.time.map_or(String::new(), |t| t.format("%H:%M").to_string()),
                    dur: e.dur_min,
                    repeat: repeat_idx(&e.rule),
                    orig_repeat: repeat_idx(&e.rule),
                    remind: e.remind.is_some(),
                    remind_min: e.remind.unwrap_or(10),
                    err: None,
                });
            }
            ui.add_space(6.0);
            if self.form.is_none() {
                if ui.button(tr!("Novo evento", "New event")).clicked() {
                    self.form = Some(Form {
                        idx: None,
                        title: String::new(),
                        date: self.sel.to_string(),
                        time: String::new(),
                        dur: 60,
                        repeat: 0,
                        orig_repeat: 0,
                        remind: false,
                        remind_min: 10,
                        err: None,
                    });
                }
            } else {
                self.form_ui(ui, p);
            }
        });
    }

    fn form_ui(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(f) = self.form.as_mut() else { return };
        let (mut save, mut cancel) = (false, false);
        ui.separator();
        ui.add(egui::TextEdit::singleline(&mut f.title).hint_text(tr!("Título", "Title")).desired_width(f32::INFINITY));
        egui::Grid::new("ev_form").num_columns(2).show(ui, |ui| {
            ui.label(tr!("Data", "Date"));
            ui.add(
                egui::TextEdit::singleline(&mut f.date).hint_text(tr!("AAAA-MM-DD", "YYYY-MM-DD")).desired_width(110.0),
            );
            ui.end_row();
            ui.label(tr!("Hora", "Time"));
            ui.add(
                egui::TextEdit::singleline(&mut f.time)
                    .hint_text(tr!("HH:MM (vazio = dia todo)", "HH:MM (empty = all day)"))
                    .desired_width(170.0),
            );
            ui.end_row();
            ui.label(tr!("Duração", "Duration"));
            ui.add(egui::DragValue::new(&mut f.dur).range(0..=1440).suffix(" min"));
            ui.end_row();
            ui.label(tr!("Repetição", "Repeat"));
            egui::ComboBox::from_id_salt("ev_rep").selected_text(crate::lang::named(REPEATS[f.repeat.min(4)])).show_ui(
                ui,
                |ui| {
                    for (i, n) in REPEATS.map(crate::lang::named).into_iter().enumerate() {
                        ui.selectable_value(&mut f.repeat, i, n);
                    }
                },
            );
            ui.end_row();
            ui.label(tr!("Lembrete", "Reminder"));
            ui.horizontal(|ui| {
                ui.checkbox(&mut f.remind, "");
                ui.add_enabled(
                    f.remind,
                    egui::DragValue::new(&mut f.remind_min).range(0..=10080).suffix(tr!(" min antes", " min before")),
                );
            });
            ui.end_row();
        });
        if let Some(e) = &f.err {
            ui.label(RichText::new(e).small().color(p.muted));
        }
        ui.horizontal(|ui| {
            save = ui.button(tr!("Salvar", "Save")).clicked();
            cancel = ui.button(tr!("Cancelar", "Cancel")).clicked();
        });
        if cancel {
            self.form = None;
            return;
        }
        if !save {
            return;
        }
        let time = f.time.trim();
        let parsed = (
            NaiveDate::parse_from_str(f.date.trim(), "%Y-%m-%d").ok().filter(|d| (1971..2200).contains(&d.year())),
            if time.is_empty() { Some(None) } else { NaiveTime::parse_from_str(time, "%H:%M").ok().map(Some) },
        );
        match parsed {
            _ if f.title.trim().is_empty() => {
                f.err = Some(tr!("Dê um título ao evento.", "Give the event a title.").into())
            }
            (None, _) => f.err = Some(tr!("Data inválida (use AAAA-MM-DD).", "Invalid date (use YYYY-MM-DD).").into()),
            (_, None) => f.err = Some(tr!("Hora inválida (use HH:MM).", "Invalid time (use HH:MM).").into()),
            (Some(date), Some(t)) => {
                let (title, dur, repeat, orig, idx) =
                    (f.title.trim().to_string(), f.dur, f.repeat, f.orig_repeat, f.idx);
                let remind = f.remind.then_some(f.remind_min);
                let new_rule = [None, Some(Freq::Daily), Some(Freq::Weekly), Some(Freq::Monthly), Some(Freq::Yearly)]
                    [repeat.min(4)]
                .map(Rule::simple);
                self.form = None;
                match idx.filter(|i| *i < self.data.events.len()) {
                    Some(i) => {
                        let e = &mut self.data.events[i];
                        (e.title, e.date, e.time, e.dur_min, e.remind) = (title, date, t, dur, remind);
                        if repeat != orig {
                            e.rule = new_rule;
                        }
                    }
                    None => {
                        let id = self.next_id();
                        self.data.events.push(Event {
                            id,
                            title,
                            date,
                            time: t,
                            dur_min: dur,
                            rule: new_rule,
                            remind,
                            ..Event::default()
                        });
                    }
                }
                self.sel = date;
                self.ym = (date.year(), date.month());
                self.touch();
            }
        }
    }

    fn import_card(&mut self, ui: &mut Ui, p: &Palette) {
        theme::titled_card(ui, p, tr!("Importar calendário (.ics)", "Import calendar (.ics)"), |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.import_path)
                        .hint_text(r"Caminho do arquivo, ex.: C:\Users\eu\agenda.ics")
                        .desired_width(380.0),
                );
                if ui.button(tr!("Importar arquivo", "Import file")).clicked() {
                    self.import_file();
                }
            });
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.url_draft)
                        .password(true)
                        .hint_text(tr!("URL privada .ics (somente leitura)", "Private .ics URL (read only)"))
                        .desired_width(380.0),
                );
                if ui.button(tr!("Salvar e atualizar", "Save and refresh")).clicked() {
                    self.data.feed_url = self.url_draft.trim().to_string();
                    if self.data.feed_url.is_empty() {
                        self.data.feed.clear();
                    }
                    self.touch();
                    let _ = self.ftx.send(FeedCmd::Url(self.data.feed_url.clone()));
                }
            });
            if let Some(m) = self.msg.as_ref().or(self.feed_err.as_ref()) {
                ui.label(RichText::new(m).small().color(p.muted));
            } else if !self.data.feed_url.is_empty() {
                let age = chrono::Utc::now().timestamp() - self.data.feed_ts;
                theme::caption(
                    ui,
                    p,
                    trf!(
                        "feed: {} eventos · atualizado há {} min · renova a cada hora",
                        "feed: {} events · updated {} min ago · refreshes every hour",
                        self.data.feed.len(),
                        (age / 60).max(0)
                    ),
                );
            }
        });
    }

    fn import_file(&mut self) {
        let path = self.import_path.trim().trim_matches('"').to_string();
        self.msg = Some(match std::fs::read(&path) {
            Err(e) => trf!("Não consegui ler o arquivo: {e}", "Could not read the file: {e}"),
            Ok(b) => {
                let evs = agenda::parse_ics(&String::from_utf8_lossy(&b));
                let mut added = 0;
                for mut e in evs {
                    if !e.uid.is_empty() && self.data.events.iter().any(|x| x.uid == e.uid && x.date == e.date) {
                        continue;
                    }
                    e.id = self.next_id();
                    self.data.events.push(e);
                    added += 1;
                }
                self.touch();
                trf!("{added} evento(s) importado(s).", "{added} event(s) imported.")
            }
        });
    }

    fn countdowns_full(&mut self, ui: &mut Ui, p: &Palette, today: NaiveDate) {
        theme::titled_card(ui, p, tr!("Contagem regressiva", "Countdown"), |ui| {
            ui.horizontal(|ui| {
                let (name, date) = &mut self.new_count;
                ui.add(
                    egui::TextEdit::singleline(name)
                        .hint_text(tr!("Viagem, prova, aniversário…", "Trip, exam, birthday…"))
                        .desired_width(260.0),
                );
                let r = ui.add(
                    egui::TextEdit::singleline(date).hint_text(tr!("dd/mm/aaaa", "dd/mm/yyyy")).desired_width(120.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = !name.trim().is_empty() && !date.trim().is_empty();
                if ui.add_enabled(ok, egui::Button::new(tr!("Adicionar", "Add"))).clicked() || (enter && ok) {
                    let parsed = agenda::parse_user_date(date, today);
                    self.count_err = parsed.is_none();
                    if let Some(date) = parsed {
                        self.data.countdowns.push(Countdown { name: name.trim().to_string(), date });
                        self.data.countdowns.sort_by_key(|c| c.date);
                        self.new_count = Default::default();
                        self.touch();
                    }
                }
                if self.count_err {
                    ui.label(
                        RichText::new(tr!("Data inválida (use dd/mm/aaaa).", "Invalid date (use dd/mm/yyyy)."))
                            .small()
                            .color(p.danger),
                    );
                }
            });
            if self.data.countdowns.is_empty() {
                theme::caption(
                    ui,
                    p,
                    tr!(
                        "Nenhuma data ainda. As próximas aparecem na Home.",
                        "No dates yet. The next ones appear on Home."
                    ),
                );
            }
            let mut del = None;
            for (i, c) in self.data.countdowns.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&c.name).strong());
                    theme::caption(
                        ui,
                        p,
                        format!("{} · {}", c.date.format(tr!("%d/%m/%Y", "%b %-d, %Y")), c.label(today)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::icon_button(ui, p, theme::Icon::Trash, true).clicked() {
                            del = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = del {
                self.data.countdowns.remove(i);
                self.touch();
            }
        });
    }

    pub fn countdown_card(&self, ui: &mut Ui, p: &Palette, today: NaiveDate) {
        theme::titled_card(ui, p, tr!("Contagem regressiva", "Countdown"), |ui| {
            let mut next = self.data.countdowns.iter().filter(|c| c.date >= today);
            match next.next() {
                Some(c) => {
                    ui.label(theme::big(c.label(today), 30.0, p.text));
                    ui.add(egui::Label::new(RichText::new(&c.name).color(p.muted)).truncate());
                }
                None => theme::caption(ui, p, tr!("adicione uma data na aba Agenda", "add a date in the Calendar tab")),
            }
            for c in next.take(3) {
                theme::caption(ui, p, format!("{}: {}", c.name, c.label(today)));
            }
        });
    }

    fn habits_card_full(&mut self, ui: &mut Ui, p: &Palette, today: NaiveDate) {
        theme::titled_card(ui, p, tr!("Hábitos", "Habits"), |ui| {
            ui.horizontal(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.new_habit)
                        .hint_text(tr!("Novo hábito…", "New habit…"))
                        .desired_width(260.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button(tr!("Adicionar", "Add")).clicked() || enter) && !self.new_habit.trim().is_empty() {
                    let id = self.next_id();
                    self.data.habits.push(Habit { id, name: self.new_habit.trim().to_string(), ..Habit::default() });
                    self.new_habit.clear();
                    self.touch();
                }
            });
            if self.data.habits.is_empty() {
                theme::caption(ui, p, tr!("Nenhum hábito ainda.", "No habits yet."));
            }
            let (mut toggle, mut del) = (None, None);
            for (i, h) in self.data.habits.iter().enumerate() {
                ui.add_space(4.0);
                let (cur, best) = agenda::streaks(&h.done, today);
                ui.horizontal(|ui| {
                    let done = h.done.contains(&today);
                    if ui
                        .button(if done { tr!("Feito hoje", "Done today") } else { tr!("Marcar hoje", "Mark today") })
                        .clicked()
                    {
                        toggle = Some(i);
                    }
                    ui.label(RichText::new(&h.name).strong());
                    theme::caption(ui, p, trf!("sequência {cur} · melhor {best}", "streak {cur} · best {best}"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::icon_button(ui, p, theme::Icon::Trash, true).clicked() {
                            del = Some(i);
                        }
                    });
                });
                heatmap(ui, p, &h.done, today);
            }
            if let Some(i) = toggle {
                toggle_today(&mut self.data.habits[i], today);
                self.touch();
            }
            if let Some(i) = del {
                self.data.habits.remove(i);
                self.touch();
            }
        });
    }

    // ---------------------------------------------------------------- Home cards

    #[allow(dead_code)] // wired into Home by the integrator
    pub fn next_events_card(&self, ui: &mut Ui, p: &Palette, now: DateTime<Local>) {
        theme::titled_card(ui, p, tr!("Próximos eventos", "Next events"), |ui| {
            let (today, t) = (now.date_naive(), now.time());
            let next: Vec<Occ> = self
                .range(today, today + Duration::days(14))
                .into_iter()
                .filter(|o| o.date > today || o.time.is_none_or(|x| x >= t))
                .take(4)
                .collect();
            if next.is_empty() {
                theme::caption(ui, p, tr!("nada nos próximos 14 dias", "nothing in the next 14 days"));
            }
            for o in next {
                let when = if o.date == today {
                    tr!("hoje", "today").to_string()
                } else {
                    o.date.format(tr!("%d/%m", "%b %-d")).to_string()
                };
                let at = o.time.map_or(String::new(), |t| format!(" {}", t.format("%H:%M")));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{when}{at}")).monospace().small().color(p.muted));
                    ui.label(RichText::new(o.title).small());
                });
            }
        });
    }

    #[allow(dead_code)] // wired into Home by the integrator
    pub fn habits_card(&mut self, ui: &mut Ui, p: &Palette, today: NaiveDate) {
        let mut toggle = None;
        theme::titled_card(ui, p, tr!("Hábitos", "Habits"), |ui| {
            if self.data.habits.is_empty() {
                theme::caption(ui, p, tr!("crie hábitos na aba Agenda", "create habits in the Calendar tab"));
            }
            for (i, h) in self.data.habits.iter().take(4).enumerate() {
                ui.horizontal(|ui| {
                    let done = h.done.contains(&today);
                    if ui.small_button(if done { "[x]" } else { "[ ]" }).clicked() {
                        toggle = Some(i);
                    }
                    ui.label(RichText::new(&h.name).small());
                    theme::caption(ui, p, agenda::streaks(&h.done, today).0.to_string());
                });
            }
        });
        if let Some(i) = toggle {
            toggle_today(&mut self.data.habits[i], today);
            self.touch();
        }
    }
}

fn toggle_today(h: &mut Habit, today: NaiveDate) {
    if !h.done.remove(&today) {
        h.done.insert(today);
    }
}

/// 12 weeks x 7 days, Monday-first columns, ending with the current week.
fn heatmap(ui: &mut Ui, p: &Palette, done: &std::collections::BTreeSet<NaiveDate>, today: NaiveDate) {
    const CELL: f32 = 12.0;
    const GAP: f32 = 3.0;
    let (rect, _) = ui.allocate_exact_size(vec2(12.0 * (CELL + GAP), 7.0 * (CELL + GAP)), Sense::hover());
    let monday = today - Duration::days(i64::from(today.weekday().num_days_from_monday()));
    for w in 0..12i64 {
        for d in 0..7i64 {
            let date = monday - Duration::days((11 - w) * 7) + Duration::days(d);
            if date > today {
                continue;
            }
            let min = rect.min + vec2(w as f32 * (CELL + GAP), d as f32 * (CELL + GAP));
            let col = if done.contains(&date) { p.text } else { p.shade(23) };
            ui.painter().rect_filled(Rect::from_min_size(min, vec2(CELL, CELL)), 2, col);
            if date == today {
                ui.painter().rect_stroke(
                    Rect::from_min_size(min, vec2(CELL, CELL)),
                    2,
                    Stroke::new(1.0, p.muted),
                    egui::StrokeKind::Outside,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminders_show_once_even_late() {
        let now = Local::now();
        let path = std::env::temp_dir().join(format!("deck-agenda-{}.json", std::process::id()));
        let (mut s, _) = AgendaState::load(path, egui::Context::default(), now.date_naive());
        let at = |min| now.naive_local() + Duration::minutes(min);
        s.add_reminder(at(5), "depois".into());
        s.tick(now, false);
        assert!(s.alert.is_none());
        assert!(s.next_deadline(now) <= StdDuration::from_secs(301));
        s.add_reminder(at(-90), "perdido".into());
        s.add_reminder(at(0), "agora".into());
        s.add_reminder(at(-60 * 13), "velho".into());
        s.tick(now, false);
        let text = s.alert.take().expect("alert");
        assert!(
            text.contains("perdido · era às") && text.contains("agora · agora") && !text.contains("velho"),
            "{text}"
        );
        s.tick(now, false);
        assert!(s.alert.is_none());
        s.tick(now + Duration::minutes(5), false);
        assert!(s.alert.as_ref().is_some_and(|a| a.contains("depois")));

        // put off with the button: comes back once, ten minutes later
        let (cx, mut scr) = (crate::uitest::cx(), crate::uitest::Screen::new());
        for _ in 0..2 {
            scr.frame(vec![], |ui| s.banner(ui, &cx.pal));
        }
        scr.click("Daqui a 10 min", |ui| s.banner(ui, &cx.pal));
        assert!(s.alert.is_none() && s.is_dirty() && s.next_deadline(now) <= StdDuration::from_secs(620));
        s.tick(now + Duration::minutes(9), false);
        assert!(s.alert.is_none());
        s.tick(now + Duration::minutes(11), false);
        assert_eq!(s.alert.take().as_deref(), Some("depois · adiado"));
        s.tick(now + Duration::minutes(12), false);
        assert!(s.alert.is_none() && s.data.snoozed.is_empty());
    }
}
