//! Agenda logic without UI: events, recurrence, .ics parsing, habit streaks, month grid, feed worker.

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;

pub const WD_SHORT: [&str; 7] = ["Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom"];
pub const MONTHS: [&str; 12] = [
    "Janeiro",
    "Fevereiro",
    "Março",
    "Abril",
    "Maio",
    "Junho",
    "Julho",
    "Agosto",
    "Setembro",
    "Outubro",
    "Novembro",
    "Dezembro",
];
const YEARS: std::ops::RangeInclusive<i32> = 1970..=2200;
const MAX_FEED_EVENTS: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub freq: Freq,
    pub interval: u32,
    pub count: Option<u32>,
    pub until: Option<NaiveDate>,
    /// 0 = Monday .. 6 = Sunday (weekly only)
    pub byday: Vec<u8>,
    pub exdates: Vec<NaiveDate>,
}

impl Rule {
    pub fn simple(freq: Freq) -> Self {
        Rule { freq, interval: 1, count: None, until: None, byday: vec![], exdates: vec![] }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Event {
    pub id: u64,
    pub uid: String,
    pub title: String,
    pub date: NaiveDate,
    pub time: Option<NaiveTime>,
    pub dur_min: u32,
    pub rule: Option<Rule>,
    pub remind: Option<u32>,
}

impl Event {
    pub fn key_id(&self) -> String {
        if self.uid.is_empty() { self.id.to_string() } else { self.uid.clone() }
    }
}

fn add_days(d: NaiveDate, n: i64) -> Option<NaiveDate> {
    d.checked_add_signed(Duration::try_days(n)?)
}

/// Dates in `[from, to]` on which `ev` occurs. Supports DAILY/WEEKLY(BYDAY)/MONTHLY/YEARLY, INTERVAL, COUNT, UNTIL, EXDATE.
/// shortcut: monthly/yearly ignore BYDAY/BYMONTHDAY (repeat on the start's day-of-month), upgrade if feeds need "2nd Tuesday".
pub fn occurrences(ev: &Event, from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
    let Some(r) = &ev.rule else {
        return if ev.date >= from && ev.date <= to { vec![ev.date] } else { vec![] };
    };
    let step = i64::from(r.interval.clamp(1, 1000));
    let (mut out, mut n) = (vec![], 0u32);
    let monday = add_days(ev.date, -i64::from(ev.date.weekday().num_days_from_monday()));
    let m0 = ev.date.year() * 12 + ev.date.month0() as i32;
    'outer: for k in 0..50_000i64 {
        let group: Vec<NaiveDate> = match r.freq {
            Freq::Daily => add_days(ev.date, k * step).into_iter().collect(),
            Freq::Weekly => {
                let Some(mon) = monday.and_then(|m| add_days(m, 7 * step * k)) else { break };
                let mut days = r.byday.clone();
                if days.is_empty() {
                    days.push(ev.date.weekday().num_days_from_monday() as u8);
                }
                days.sort_unstable();
                days.dedup();
                days.into_iter().filter_map(|d| add_days(mon, i64::from(d.min(6)))).filter(|d| *d >= ev.date).collect()
            }
            Freq::Monthly => {
                let m = m0 + (k * step) as i32;
                NaiveDate::from_ymd_opt(m.div_euclid(12), m.rem_euclid(12) as u32 + 1, ev.date.day())
                    .into_iter()
                    .collect()
            }
            Freq::Yearly => NaiveDate::from_ymd_opt(ev.date.year() + (k * step) as i32, ev.date.month(), ev.date.day())
                .into_iter()
                .collect(),
        };
        for d in group {
            if d > to || r.until.is_some_and(|u| d > u) {
                break 'outer;
            }
            n += 1;
            if r.count.is_some_and(|c| n > c) {
                break 'outer;
            }
            if d >= from && !r.exdates.contains(&d) {
                out.push(d);
            }
        }
    }
    out
}

/// 42 dates (6 weeks, Monday first) covering the month.
pub fn month_grid(year: i32, month: u32) -> [NaiveDate; 42] {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_default();
    let start = add_days(first, -i64::from(first.weekday().num_days_from_monday())).unwrap_or(first);
    std::array::from_fn(|i| add_days(start, i as i64).unwrap_or(start))
}

/// (current streak, best streak). Current counts back from today, or from yesterday if today is not done yet.
pub fn streaks(done: &BTreeSet<NaiveDate>, today: NaiveDate) -> (u32, u32) {
    let (mut best, mut run, mut prev) = (0u32, 0u32, None::<NaiveDate>);
    for &d in done {
        run = if prev.and_then(|p| p.succ_opt()) == Some(d) { run + 1 } else { 1 };
        best = best.max(run);
        prev = Some(d);
    }
    let mut cur = 0;
    let mut d = if done.contains(&today) { Some(today) } else { today.pred_opt() };
    while let Some(x) = d.filter(|x| done.contains(x)) {
        cur += 1;
        d = x.pred_opt();
    }
    (cur, best)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Habit {
    pub id: u64,
    pub name: String,
    pub done: BTreeSet<NaiveDate>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AgendaData {
    pub events: Vec<Event>,
    /// read-only events from the ICS URL, kept for offline use
    pub feed: Vec<Event>,
    /// secret: whoever has this URL can read the calendar
    pub feed_url: String,
    pub feed_ts: i64,
    /// "YYYY-MM-DD|event|HH:MM" keys of reminders already shown
    pub fired: Vec<String>,
    pub habits: Vec<Habit>,
    pub next_id: u64,
    pub countdowns: Vec<Countdown>,
    /// reminders to show again, and when
    pub snoozed: Vec<(NaiveDateTime, String)>,
}

/// A date the user is waiting for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Countdown {
    pub name: String,
    pub date: NaiveDate,
}

impl Countdown {
    pub fn label(&self, today: NaiveDate) -> String {
        match (self.date - today).num_days() {
            0 => tr!("é hoje", "is today").into(),
            1 => tr!("falta 1 dia", "1 day left").into(),
            -1 => tr!("foi ontem", "was yesterday").into(),
            n if n > 0 => trf!("faltam {n} dias", "{n} days left"),
            n => trf!("há {} dias", "{} days ago", -n),
        }
    }
}

/// "25/12/2026", "25/12" (the next one) or "2026-12-25".
pub fn parse_user_date(s: &str, today: NaiveDate) -> Option<NaiveDate> {
    let s = s.trim();
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some(d).filter(|d| (1971..2200).contains(&d.year()));
    }
    let mut parts = s.split('/').map(|p| p.trim().parse::<u32>().ok());
    let (d, m) = (parts.next()??, parts.next()??);
    match (parts.next(), parts.next()) {
        // eight years always include a 29/02
        (None, _) => (0..=8).filter_map(|i| NaiveDate::from_ymd_opt(today.year() + i, m, d)).find(|x| *x >= today),
        (Some(y), None) => NaiveDate::from_ymd_opt(y.filter(|y| (1971..2200).contains(y))? as i32, m, d),
        _ => None,
    }
}

// ------------------------------------------------------------------ ICS

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

/// "20261222", "20261222T093000", "...Z" -> (date, time). `Z` values are converted to local time.
fn parse_dt(v: &str) -> Option<(NaiveDate, Option<NaiveTime>)> {
    let v = v.trim();
    if v.len() == 8 {
        return Some((NaiveDate::parse_from_str(v, "%Y%m%d").ok()?, None));
    }
    let ndt = NaiveDateTime::parse_from_str(v.get(..15)?, "%Y%m%dT%H%M%S").ok()?;
    // shortcut: TZID values are read as local time (Google exports UTC `Z`, which is converted exactly)
    let ndt = if v.ends_with('Z') { Utc.from_utc_datetime(&ndt).with_timezone(&Local).naive_local() } else { ndt };
    Some((ndt.date(), Some(ndt.time())))
}

/// ISO-8601 duration ("PT15M", "-PT1H30M", "P1D", "P1W") -> minutes.
fn parse_dur(v: &str) -> Option<i64> {
    let v = v.trim();
    let (neg, v) = v.strip_prefix('-').map_or((false, v.strip_prefix('+').unwrap_or(v)), |r| (true, r));
    let v = v.strip_prefix('P')?;
    let (mut total, mut num, mut in_time) = (0i64, String::new(), false);
    for c in v.chars() {
        if c == 'T' {
            in_time = true;
        } else if c.is_ascii_digit() {
            num.push(c);
        } else {
            let n: i64 = num.parse().ok()?;
            num.clear();
            total += n * match (c, in_time) {
                ('W', false) => 7 * 1440,
                ('D', false) => 1440,
                ('H', true) => 60,
                ('M', true) => 1,
                ('S', true) => 0,
                _ => return None,
            };
        }
    }
    Some(if neg { -total } else { total })
}

fn parse_rrule(v: &str, exdates: Vec<NaiveDate>) -> Option<Rule> {
    let mut r = Rule::simple(Freq::Daily);
    let mut freq = None;
    for part in v.split(';') {
        let (k, val) = part.split_once('=')?;
        match k.to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = match val.to_ascii_uppercase().as_str() {
                    "DAILY" => Some(Freq::Daily),
                    "WEEKLY" => Some(Freq::Weekly),
                    "MONTHLY" => Some(Freq::Monthly),
                    "YEARLY" => Some(Freq::Yearly),
                    _ => None, // HOURLY etc.: shown once
                }
            }
            "INTERVAL" => r.interval = val.parse().unwrap_or(1),
            "COUNT" => r.count = val.parse().ok(),
            "UNTIL" => r.until = parse_dt(val).map(|d| d.0),
            "BYDAY" => {
                r.byday = val
                    .split(',')
                    .filter_map(|d| {
                        let d = d.get(d.len().saturating_sub(2)..)?;
                        ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
                            .iter()
                            .position(|x| x.eq_ignore_ascii_case(d))
                            .map(|p| p as u8)
                    })
                    .collect()
            }
            _ => {}
        }
    }
    r.freq = freq?;
    r.exdates = exdates;
    Some(r)
}

/// Minimal VEVENT reader. Unfolds lines, handles SUMMARY/DTSTART/DTEND/DURATION/RRULE/EXDATE/UID/VALARM TRIGGER.
/// shortcut: RECURRENCE-ID overrides and multi-day spans are ignored; upgrade if a feed shows duplicates.
pub fn parse_ics(text: &str) -> Vec<Event> {
    let mut lines: Vec<String> = vec![];
    for l in text.lines() {
        match (l.strip_prefix(' ').or_else(|| l.strip_prefix('\t')), lines.last_mut()) {
            (Some(rest), Some(prev)) => prev.push_str(rest),
            _ => lines.push(l.to_string()),
        }
    }
    let mut out = vec![];
    let mut cur: Option<Event> = None;
    let (mut end, mut dur, mut rrule, mut exd) = (None, None, None::<String>, vec![]);
    let (mut in_alarm, mut skip, mut has_start) = (false, false, false);
    for l in &lines {
        let Some((head, val)) = l.split_once(':') else { continue };
        let name = head.split(';').next().unwrap_or("").to_ascii_uppercase();
        match (name.as_str(), val.trim()) {
            ("BEGIN", "VEVENT") => {
                cur = Some(Event::default());
                (end, dur, rrule, exd, in_alarm, skip, has_start) = (None, None, None, vec![], false, false, false);
            }
            ("END", "VEVENT") => {
                if let Some(mut e) = cur.take().filter(|_| !skip) {
                    let timed =
                        e.time.zip(end.and_then(|x: (NaiveDate, Option<NaiveTime>)| x.1.map(|t| x.0.and_time(t))));
                    e.dur_min = match (timed, dur) {
                        (Some((t, end)), _) => u32::try_from((end - e.date.and_time(t)).num_minutes()).unwrap_or(0),
                        (None, Some(d)) => u32::try_from(d).unwrap_or(0),
                        _ => 0,
                    };
                    e.rule = rrule.take().and_then(|r| parse_rrule(&r, std::mem::take(&mut exd)));
                    if has_start && YEARS.contains(&e.date.year()) && !e.title.is_empty() && out.len() < MAX_FEED_EVENTS
                    {
                        out.push(e);
                    }
                }
            }
            ("BEGIN", "VALARM") => in_alarm = true,
            ("END", "VALARM") => in_alarm = false,
            (_, v) if cur.is_some() => {
                let Some(e) = cur.as_mut() else { continue };
                if in_alarm {
                    if name == "TRIGGER" && e.remind.is_none() {
                        e.remind = parse_dur(v).filter(|m| *m <= 0).and_then(|m| u32::try_from(-m).ok());
                    }
                    continue;
                }
                match name.as_str() {
                    "SUMMARY" => e.title = unescape(v),
                    "UID" => e.uid = v.to_string(),
                    "DTSTART" => {
                        if let Some((d, t)) = parse_dt(v) {
                            (e.date, e.time, has_start) = (d, t, true);
                        } else {
                            skip = true;
                        }
                    }
                    "DTEND" => end = parse_dt(v),
                    "DURATION" => dur = parse_dur(v),
                    "RRULE" => rrule = Some(v.to_string()),
                    "EXDATE" => exd.extend(v.split(',').filter_map(parse_dt).map(|d| d.0)),
                    "RECURRENCE-ID" => skip = true,
                    "STATUS" if v.eq_ignore_ascii_case("CANCELLED") => skip = true,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out
}

// ------------------------------------------------------------------ feed worker

pub enum FeedCmd {
    Url(String),
    Quit,
}

pub type FeedResult = Result<Vec<Event>, String>;

/// Fetches the private ICS URL on demand and hourly. Blocks (no CPU) between jobs.
pub fn spawn_feed(ctx: eframe::egui::Context) -> (Sender<FeedCmd>, Receiver<FeedResult>) {
    let (tx, rx) = mpsc::channel::<FeedCmd>();
    let (otx, orx) = mpsc::channel::<FeedResult>();
    let spawned = thread::Builder::new().name("ics-feed".into()).spawn(move || {
        let mut url = String::new();
        loop {
            match rx.recv_timeout(std::time::Duration::from_secs(3600)) {
                Ok(FeedCmd::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(FeedCmd::Url(u)) => url = u,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if url.trim().is_empty() {
                continue;
            }
            let res =
                crate::weather::http_get(url.trim()).map_err(|e| e.replace(url.trim(), "[url]")).and_then(|body| {
                    let ev = parse_ics(&body);
                    if ev.is_empty() && !body.contains("BEGIN:VCALENDAR") {
                        Err(tr!("não parece um arquivo .ics", "this does not look like an .ics file").into())
                    } else {
                        Ok(ev)
                    }
                });
            let _ = otx.send(res);
            ctx.request_repaint();
        }
    });
    if spawned.is_err() {
        crate::store::log_line("ics feed thread failed to start");
    }
    (tx, orx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdowns() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).expect("date");
        let today = day(2026, 12, 22);
        for (s, want) in [
            ("25/12", Some(day(2026, 12, 25))),
            ("1/1", Some(day(2027, 1, 1))),
            ("29/02", Some(day(2028, 2, 29))),
            (" 05/03/2027 ", Some(day(2027, 3, 5))),
            ("2027-03-05", Some(day(2027, 3, 5))),
            ("31/02", None),
            ("25/12/26", None),
            ("natal", None),
            ("1/2/2027/4", None),
        ] {
            assert_eq!(parse_user_date(s, today), want, "{s}");
        }
        let label = |d| Countdown { name: String::new(), date: d }.label(today);
        assert_eq!((label(today), label(day(2026, 12, 25))), ("é hoje".into(), "faltam 3 dias".into()));
        assert_eq!((label(day(2026, 12, 23)), label(day(2026, 12, 20))), ("falta 1 dia".into(), "há 2 dias".into()));
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("date")
    }
    fn ev(date: NaiveDate, rule: Option<Rule>) -> Event {
        Event { title: "x".into(), date, rule, ..Event::default() }
    }

    #[test]
    fn single_and_daily() {
        let e = ev(d(2026, 12, 22), None);
        assert_eq!(occurrences(&e, d(2026, 12, 1), d(2026, 12, 31)), vec![d(2026, 12, 22)]);
        assert!(occurrences(&e, d(2026, 12, 23), d(2026, 12, 31)).is_empty());
        let mut r = Rule::simple(Freq::Daily);
        r.interval = 2;
        r.count = Some(3);
        let e = ev(d(2026, 12, 1), Some(r));
        assert_eq!(
            occurrences(&e, d(2026, 11, 1), d(2027, 1, 1)),
            vec![d(2026, 12, 1), d(2026, 12, 3), d(2026, 12, 5)]
        );
    }

    #[test]
    fn weekly_byday_until_exdate() {
        let mut r = Rule::simple(Freq::Weekly);
        r.byday = vec![2, 0]; // Wed, Mon (unsorted on purpose)
        r.until = Some(d(2026, 12, 16));
        r.exdates = vec![d(2026, 12, 9)];
        let e = ev(d(2026, 12, 2), Some(r)); // a Wednesday
        assert_eq!(
            occurrences(&e, d(2026, 12, 1), d(2026, 12, 31)),
            vec![d(2026, 12, 2), d(2026, 12, 7), d(2026, 12, 14), d(2026, 12, 16)]
        );
        // default weekday = start's weekday, biweekly
        let mut r = Rule::simple(Freq::Weekly);
        r.interval = 2;
        let e = ev(d(2026, 12, 2), Some(r));
        assert_eq!(
            occurrences(&e, d(2026, 12, 1), d(2027, 1, 10)),
            vec![d(2026, 12, 2), d(2026, 12, 16), d(2026, 12, 30)]
        );
    }

    #[test]
    fn monthly_skips_missing_day_and_yearly_leap() {
        let e = ev(d(2026, 1, 31), Some(Rule::simple(Freq::Monthly)));
        assert_eq!(
            occurrences(&e, d(2026, 1, 1), d(2026, 5, 31)),
            vec![d(2026, 1, 31), d(2026, 3, 31), d(2026, 5, 31)]
        );
        let e = ev(d(2024, 2, 29), Some(Rule::simple(Freq::Yearly)));
        assert_eq!(
            occurrences(&e, d(2024, 1, 1), d(2032, 12, 31)),
            vec![d(2024, 2, 29), d(2028, 2, 29), d(2032, 2, 29)]
        );
    }

    #[test]
    fn month_grid_starts_monday() {
        let g = month_grid(2026, 12); // 1 Dec 2026 is a Tuesday
        assert_eq!(g[0], d(2026, 11, 30));
        assert_eq!(g[1], d(2026, 12, 1));
        assert_eq!(g[41], d(2027, 1, 10));
        assert_eq!(g[0].weekday(), chrono::Weekday::Mon);
    }

    #[test]
    fn streak_calc() {
        let today = d(2026, 12, 22);
        let set = |v: &[u32]| v.iter().map(|x| d(2026, 12, *x)).collect::<BTreeSet<_>>();
        assert_eq!(streaks(&set(&[]), today), (0, 0));
        assert_eq!(streaks(&set(&[20, 21, 22]), today), (3, 3));
        assert_eq!(streaks(&set(&[20, 21]), today), (2, 2)); // today not done yet: streak alive
        assert_eq!(streaks(&set(&[10, 11, 12, 13, 20]), today), (0, 4)); // broken
    }

    #[test]
    fn durations_and_dates() {
        assert_eq!(parse_dur("-PT15M"), Some(-15));
        assert_eq!(parse_dur("PT1H30M"), Some(90));
        assert_eq!(parse_dur("P1D"), Some(1440));
        assert_eq!(parse_dur("garbage"), None);
        assert_eq!(parse_dt("20261222"), Some((d(2026, 12, 22), None)));
        assert_eq!(parse_dt("20261222T093000").map(|x| x.1), Some(NaiveTime::from_hms_opt(9, 30, 0)));
        assert_eq!(parse_dt("nope"), None);
    }

    #[test]
    fn ics_parsing() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a1\r\nSUMMARY:Reunião\\, geral\r\n  com folding\r\n\
DTSTART:20261222T090000\r\nDTEND:20261222T103000\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=4\r\nEXDATE:20261228T090000\r\n\
BEGIN:VALARM\r\nTRIGGER:-PT10M\r\nDESCRIPTION:alarm\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nSUMMARY:Feriado\r\nDTSTART;VALUE=DATE:20261225\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nSUMMARY:Cancelado\r\nSTATUS:CANCELLED\r\nDTSTART:20261201\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nSUMMARY:Sem data\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let v = parse_ics(ics);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].title, "Reunião, geral com folding");
        assert_eq!(v[0].dur_min, 90);
        assert_eq!(v[0].remind, Some(10));
        let r = v[0].rule.as_ref().expect("rule");
        assert_eq!((r.freq, r.count, r.byday.clone()), (Freq::Weekly, Some(4), vec![0, 2]));
        assert_eq!(r.exdates, vec![d(2026, 12, 28)]);
        // 22 Tue(start, not in BYDAY -> skipped by rule? start Tuesday: week of 21st gives Mon 21 (<start, dropped), Wed 23)
        assert_eq!(
            occurrences(&v[0], d(2026, 12, 1), d(2027, 1, 31)),
            vec![d(2026, 12, 23), d(2026, 12, 30), d(2027, 1, 4)]
        );
        assert_eq!(v[1].time, None);
    }
}
