//! Ctrl+K command box: tabs, launchers, tasks, timers, maths, unit conversion, passwords and themes.

use crate::tabs::Tab;
use crate::theme::{self, Palette};
use chrono::{Days, NaiveDateTime, NaiveTime};
use eframe::egui::{self, Key, Modifiers, RichText, vec2};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Go(Tab),
    Launch(usize),
    AddTask(String),
    Note(String),
    Remind(NaiveDateTime, String),
    Timer(Duration),
    TogglePomodoro,
    ClockMode,
    Copy(String),
    /// make a random password of this length and copy it
    Password(usize),
    /// id in `theme::catalog`
    Theme(String),
    RandomTheme,
    /// open the gallery
    Themes,
    LockPc,
    Shutdown(Duration),
    CancelShutdown,
    /// cents, what for
    Spend(i64, String),
    /// show this text as a QR code
    Qr(String),
}

#[derive(Default)]
pub struct CommandBox {
    pub open: bool,
    query: String,
    sel: usize,
}

/// Converts typed amounts of money: "100 usd em brl" -> ("565,99", "BRL").
type Money<'a> = dyn Fn(&str) -> Option<(String, &'static str)> + 'a;

const MAX_ROWS: usize = 9;
const PASSWORD_LEN: usize = 16;

/// Lowercase without Portuguese accents, so "midia" finds "Mídia".
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'ê' | 'è' => 'e',
            'í' | 'ì' => 'i',
            'ó' | 'ô' | 'õ' | 'ò' | 'ö' => 'o',
            'ú' | 'ü' | 'ù' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// "10" / "10m" -> minutes, "90s" -> seconds, "1h" -> hours, "1:30" -> min:sec. Max 10 h.
fn parse_duration(s: &str) -> Option<Duration> {
    let s = s.trim().to_lowercase();
    let secs = if let Some((m, sec)) = s.split_once(':') {
        let sec: u64 = sec.parse().ok().filter(|v| *v < 60)?;
        m.parse::<u64>().ok()?.checked_mul(60)?.checked_add(sec)?
    } else {
        let (num, mul) = match s.strip_suffix("min").or_else(|| s.strip_suffix('m')) {
            Some(n) => (n, 60),
            None => match (s.strip_suffix('s'), s.strip_suffix('h')) {
                (Some(n), _) => (n, 1),
                (_, Some(n)) => (n, 3600),
                _ => (s.as_str(), 60),
            },
        };
        num.trim().parse::<u64>().ok()?.checked_mul(mul)?
    };
    (1..=36_000).contains(&secs).then(|| Duration::from_secs(secs))
}

/// "15:30 ligar", "20 min tirar o bolo", "amanhã 9:00 médico", "25/12 10:00 ligar". A time that already
/// passed today means tomorrow.
fn parse_reminder(text: &str, now: NaiveDateTime) -> Option<(NaiveDateTime, String)> {
    let clock = |w: &str| {
        let w = w.trim_end_matches(',');
        // "15h" is a time only after "às"; alone it is a duration, as in "timer 1h"
        NaiveTime::parse_from_str(w, "%H:%M")
            .ok()
            .or_else(|| NaiveTime::parse_from_str(&w.replace('h', ":"), "%H:%M").ok())
    };
    let mut words: Vec<&str> = text.split_whitespace().collect();
    let mut take = |n: usize| words.drain(..n.min(words.len())).collect::<Vec<_>>();
    let mut first = *take(1).first()?;
    if matches!(fold(first).as_str(), "em" | "daqui" | "in") {
        first = take(1).first()?;
    }
    let mut day = None;
    if matches!(fold(first).as_str(), "hoje" | "amanha" | "today" | "tomorrow") {
        day = now.date().checked_add_days(Days::new(u64::from(matches!(fold(first).as_str(), "amanha" | "tomorrow"))));
        first = take(1).first()?;
    } else if first.contains('/') {
        day = Some(crate::agenda::parse_user_date(first, now.date())?);
        first = take(1).first()?;
    }
    let at = matches!(fold(first).as_str(), "as" | "a" | "at");
    if at {
        first = take(1).first()?;
    }
    let time = clock(first)
        .or_else(|| first.strip_suffix('h').filter(|_| at || day.is_some()).and_then(|h| clock(&format!("{h}:00"))));
    let when = match (time, day) {
        (Some(t), Some(d)) => Some(d.and_time(t)).filter(|w| *w > now)?,
        (Some(t), None) if now.date().and_time(t) > now => now.date().and_time(t),
        (Some(t), None) => now.date().succ_opt()?.and_time(t),
        (None, Some(_)) => return None,
        (None, None) => {
            // a bare number is not enough: "lembrar 2 pães"
            let span = if first.ends_with(|c: char| c.is_ascii_digit()) {
                let unit = *take(1).first()?;
                let unit = match unit {
                    "min" | "minuto" | "minutos" | "minute" | "minutes" | "m" => "min",
                    "h" | "hora" | "horas" | "hour" | "hours" => "h",
                    _ => return None,
                };
                format!("{first}{unit}")
            } else {
                first.to_string()
            };
            now.checked_add_signed(chrono::Duration::from_std(parse_duration(&span)?).ok()?)?
        }
    };
    let what = words.join(" ");
    (!what.is_empty()).then_some((when, what))
}

/// Basic calculator: + - * / % ^ and parentheses; accepts a decimal comma.
/// None when it is not a complete expression with at least one operator.
pub fn calc(src: &str) -> Option<f64> {
    struct P<'a> {
        s: &'a [u8],
        i: usize,
        ops: u32,
        depth: u32,
    }
    impl P<'_> {
        fn peek(&mut self) -> Option<u8> {
            while self.s.get(self.i) == Some(&b' ') {
                self.i += 1;
            }
            self.s.get(self.i).copied()
        }
        fn sum(&mut self) -> Option<f64> {
            let mut v = self.product()?;
            while let Some(op @ (b'+' | b'-')) = self.peek() {
                self.i += 1;
                self.ops += 1;
                let r = self.product()?;
                v = if op == b'+' { v + r } else { v - r };
            }
            Some(v)
        }
        fn product(&mut self) -> Option<f64> {
            let mut v = self.unary()?;
            while let Some(op @ (b'*' | b'x' | b'/' | b'%')) = self.peek() {
                self.i += 1;
                self.ops += 1;
                let r = self.unary()?;
                v = match op {
                    b'/' => v / r,
                    b'%' => v % r,
                    _ => v * r,
                };
            }
            Some(v)
        }
        /// Every recursion goes through here, so the depth cap protects the stack.
        fn unary(&mut self) -> Option<f64> {
            self.depth += 1;
            if self.depth > 64 {
                return None;
            }
            let v = if self.peek() == Some(b'-') {
                self.i += 1;
                -self.unary()?
            } else {
                let base = self.atom()?;
                if self.peek() == Some(b'^') {
                    self.i += 1;
                    self.ops += 1;
                    base.powf(self.unary()?)
                } else {
                    base
                }
            };
            self.depth -= 1;
            Some(v)
        }
        fn atom(&mut self) -> Option<f64> {
            if self.peek()? == b'(' {
                self.i += 1;
                let v = self.sum()?;
                if self.peek()? != b')' {
                    return None;
                }
                self.i += 1;
                return Some(v);
            }
            let start = self.i;
            while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
                self.i += 1;
            }
            std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()
        }
    }
    let text = src.trim().trim_start_matches('=').replace(',', tr!(".", "")).to_lowercase();
    let mut p = P { s: text.as_bytes(), i: 0, ops: 0, depth: 0 };
    let v = p.sum()?;
    (p.peek().is_none() && p.ops > 0 && v.is_finite()).then_some(v)
}

fn fmt_number(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1e15 || v.abs() < 1e-6) {
        return crate::lang::decimal(format!("{v:e}"));
    }
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { crate::lang::decimal(s.into()) }
}

/// Rows for a query, best first.
fn matches(query: &str, launchers: &[String], money: &Money) -> Vec<(String, Action)> {
    let raw = query.trim();
    let q = fold(raw);
    let mut out = Vec::new();
    if let Some(v) = calc(raw) {
        let r = fmt_number(v);
        out.push((trf!("= {r}   (copiar)", "= {r}   (copy)"), Action::Copy(r)));
    }
    if let Some((v, unit)) = crate::convert::convert(&q) {
        let unit = crate::lang::named(unit);
        let r = fmt_number(v);
        out.push((trf!("= {r} {unit}   (copiar)", "= {r} {unit}   (copy)"), Action::Copy(r)));
    }
    if let Some((r, code)) = money(&q) {
        out.push((trf!("= {r} {code}   (copiar)", "= {r} {code}   (copy)"), Action::Copy(r)));
    }
    if let Some((word, rest)) = raw.split_once(' ') {
        let (word, rest) = (fold(word), rest.trim());
        if word == "timer"
            && let Some(d) = parse_duration(rest)
        {
            out.push((
                trf!("Iniciar timer de {}", "Start a {} timer", theme::fmt_clock(d.as_secs())),
                Action::Timer(d),
            ));
        }
        if matches!(word.as_str(), "desligar" | "shutdown")
            && let Some(d) = parse_duration(rest)
        {
            out.push((
                trf!("Desligar o PC em {}", "Shut down the PC in {}", theme::fmt_clock(d.as_secs())),
                Action::Shutdown(d),
            ));
        }
        if matches!(word.as_str(), "senha" | "password")
            && let Some(n) = rest.parse().ok().filter(|n| (8..=64).contains(n))
        {
            out.push((
                trf!("Gerar e copiar senha de {n} caracteres", "Create and copy a {n}-character password"),
                Action::Password(n),
            ));
        }
        if matches!(word.as_str(), "gasto" | "spend" | "spent")
            && let Some((cents, what)) = crate::tabs::money::parse_entry(rest)
        {
            let label = trf!("Lançar gasto de {} {what}", "Add expense of {} {what}", crate::tabs::money::brl(cents));
            out.push((label.trim_end().to_string(), Action::Spend(cents, what)));
        }
        if matches!(word.as_str(), "lembrar" | "lembrete" | "remind" | "reminder")
            && let Some((at, what)) =
                parse_reminder(rest.strip_prefix("me ").unwrap_or(rest), chrono::Local::now().naive_local())
        {
            out.push((
                trf!("Lembrar {}: {what}", "Remind on {}: {what}", at.format(tr!("%d/%m às %H:%M", "%b %-d at %H:%M"))),
                Action::Remind(at, what),
            ));
        }
        if matches!(word.as_str(), "nota" | "anotar" | "note") && !rest.is_empty() {
            out.push((trf!("Anotar: {rest}", "Note: {rest}"), Action::Note(rest.to_string())));
        }
        if word == "qr" && !rest.is_empty() {
            out.push((trf!("QR code de {rest}", "QR code for {rest}"), Action::Qr(rest.to_string())));
        }
        if matches!(word.as_str(), "tarefa" | "task" | "+") && !rest.is_empty() {
            out.push((trf!("Nova tarefa: {rest}", "New task: {rest}"), Action::AddTask(rest.to_string())));
        }
    }
    let all = Tab::ALL
        .into_iter()
        .map(|t| (trf!("Ir para {}", "Go to {}", t.label()), Action::Go(t)))
        .chain([
            (tr!("Iniciar / pausar pomodoro", "Start / pause pomodoro").to_string(), Action::TogglePomodoro),
            (tr!("Modo relógio", "Clock mode").to_string(), Action::ClockMode),
            (
                trf!(
                    "Gerar e copiar senha de {PASSWORD_LEN} caracteres",
                    "Create and copy a {PASSWORD_LEN}-character password"
                ),
                Action::Password(PASSWORD_LEN),
            ),
            (tr!("Bloquear o PC", "Lock the PC").to_string(), Action::LockPc),
            (
                tr!("Desligar o PC em 1 hora", "Shut down the PC in 1 hour").to_string(),
                Action::Shutdown(Duration::from_secs(3600)),
            ),
            (tr!("Cancelar desligamento", "Cancel shutdown").to_string(), Action::CancelShutdown),
        ])
        .chain([
            (tr!("Ver todos os temas", "See all themes").to_string(), Action::Themes),
            (tr!("Sortear um tema", "Random theme").to_string(), Action::RandomTheme),
        ])
        .chain(
            theme::catalog()
                .iter()
                .map(|t| (trf!("Tema {}", "Theme {}", crate::lang::named(t.name)), Action::Theme(t.id.clone()))),
        )
        .chain(launchers.iter().enumerate().map(|(i, n)| (trf!("Abrir {n}", "Open {n}"), Action::Launch(i))));
    out.extend(all.filter(|(label, _)| q.split_whitespace().all(|w| fold(label).contains(w))));
    out.truncate(MAX_ROWS);
    out
}

impl CommandBox {
    pub fn toggle(&mut self) {
        *self = Self { open: !self.open, ..Self::default() };
    }

    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, launchers: &[String], money: &Money) -> Option<Action> {
        if !self.open {
            return None;
        }
        // taken before the text field sees them
        let (up, down, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        let mut picked = None;
        let modal = egui::Modal::new(egui::Id::unique("command_box")).show(ctx, |ui| {
            ui.set_width(460.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(tr!(
                        "Buscar, 12*3, 10 km em mi, 50 usd em brl, timer 10, gasto 25 almoço",
                        "Search, 12*3, 10 km in mi, 50 usd in brl, timer 10, spend 25 lunch"
                    ))
                    .desired_width(f32::INFINITY),
            );
            r.request_focus();
            if r.changed() {
                self.sel = 0;
            }
            let rows = matches(&self.query, launchers, money);
            let last = rows.len().saturating_sub(1);
            if down {
                self.sel = if self.sel >= last { 0 } else { self.sel + 1 };
            }
            if up {
                self.sel = if self.sel == 0 { last } else { self.sel - 1 };
            }
            self.sel = self.sel.min(last);
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, (label, action)) in rows.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), egui::Sense::click());
                let on = i == self.sel;
                if on || resp.hovered() {
                    ui.painter().rect_filled(rect, 7, p.accent.gamma_multiply(if on { 0.22 } else { 0.10 }));
                }
                let text = ui.painter().layout_no_wrap(
                    label.clone(),
                    egui::FontId::proportional(14.5),
                    if on { p.text } else { p.muted },
                );
                let pos = rect.left_center() + vec2(12.0, -text.size().y / 2.0);
                ui.painter().with_clip_rect(rect).galley(pos, text, p.text);
                if resp.clicked() || (enter && on) {
                    picked = Some(action.clone());
                }
            }
            if rows.is_empty() {
                ui.label(RichText::new(tr!("Nada encontrado.", "Nothing found.")).color(p.muted));
            }
        });
        if picked.is_some() || modal.should_close() {
            self.open = false;
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculator() {
        assert_eq!(calc("2+3*4"), Some(14.0));
        assert_eq!(calc("(2+3)*4"), Some(20.0));
        assert_eq!(calc("1,5 x 2"), Some(3.0));
        assert_eq!(calc("-2^2"), Some(-4.0));
        assert_eq!(calc("2^3^2"), Some(512.0));
        assert_eq!(calc("= 10 % 4"), Some(2.0));
        for bad in ["", "42", "1/0", "2+", "(1+2", "abc", "1 2", "2 + ação"] {
            assert_eq!(calc(bad), None, "{bad}");
        }
        assert_eq!(calc(&("(".repeat(10_000) + "1")), None); // no stack overflow
        assert_eq!(calc(&("-".repeat(10_000) + "1")), None);
    }

    #[test]
    fn numbers_print_clean() {
        assert_eq!(fmt_number(0.1 + 0.2), "0,3");
        assert_eq!(fmt_number(1200.0), "1200");
        assert_eq!(fmt_number(-0.0000000), "0");
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("10"), Some(Duration::from_secs(600)));
        assert_eq!(parse_duration("90s"), Some(Duration::from_secs(90)));
        assert_eq!(parse_duration("5 min"), Some(Duration::from_secs(300)));
        assert_eq!(parse_duration("1:30"), Some(Duration::from_secs(90)));
        assert_eq!(parse_duration("1h"), Some(Duration::from_secs(3600)));
        for bad in ["0", "x", "1:75", "99h", "-3", "99999999999999999999"] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn reminders() {
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").expect("date");
        let now = at("2026-12-23 14:00");
        for (text, want) in [
            ("15:30 ligar pro João", Some(("2026-12-23 15:30", "ligar pro João"))),
            ("às 15h ligar", Some(("2026-12-23 15:00", "ligar"))),
            ("9:00 acordar", Some(("2026-12-24 09:00", "acordar"))),
            ("20 min tirar o bolo", Some(("2026-12-23 14:20", "tirar o bolo"))),
            ("em 20min bolo", Some(("2026-12-23 14:20", "bolo"))),
            ("1h pausa", Some(("2026-12-23 15:00", "pausa"))),
            ("10 h dormir", Some(("2026-12-24 00:00", "dormir"))),
            ("Amanhã 9:00 médico", Some(("2026-12-24 09:00", "médico"))),
            ("amanhã às 9h30 médico", Some(("2026-12-24 09:30", "médico"))),
            ("25/12 10:00 ligar", Some(("2026-12-25 10:00", "ligar"))),
            ("tomorrow at 9:00 doctor", Some(("2026-12-24 09:00", "doctor"))),
            ("in 20 minutes cake", Some(("2026-12-23 14:20", "cake"))),
            ("hoje 9:00 tarde demais", None),
            ("2 pães", None),
            ("15:30", None),
            ("25:99 x", None),
            ("amanhã", None),
            ("ligar", None),
            ("", None),
        ] {
            assert_eq!(parse_reminder(text, now), want.map(|(d, t)| (at(d), t.to_string())), "{text}");
        }
    }

    /// Real egui frames with synthetic keys: typing filters, arrows move, Enter picks, Esc closes.
    #[test]
    fn keyboard_drives_the_box() {
        let ctx = egui::Context::default();
        let pal = Palette::new(&crate::store::Settings::default());
        let mut b = CommandBox::default();
        b.toggle();
        let frame = |b: &mut CommandBox, events: Vec<egui::Event>| {
            let mut got = None;
            let input = egui::RawInput { events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| got = got.take().or(b.show(ui.ctx(), &pal, &[], &|_| None)));
            out.textures_delta.clear();
            got
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        frame(&mut b, vec![]);
        frame(&mut b, vec![]);
        frame(&mut b, vec![egui::Event::Text("ir para".into())]);
        assert_eq!(b.query, "ir para");
        assert_eq!(frame(&mut b, vec![key(Key::ArrowDown)]), None);
        assert_eq!(frame(&mut b, vec![key(Key::Enter)]), Some(Action::Go(Tab::ALL[1])));
        assert!(!b.open);
        b.toggle();
        frame(&mut b, vec![]);
        frame(&mut b, vec![key(Key::Escape)]);
        assert!(!b.open && b.query.is_empty());
    }

    #[test]
    fn query_finds_things() {
        let l = vec!["Steam".to_string()];
        let money = |q: &str| (q == "2 usd em brl").then(|| ("10,00".to_string(), "BRL"));
        let matches = |q: &str, l: &[String]| matches(q, l, &money);
        assert_eq!(matches("2 USD em BRL", &l), [("= 10,00 BRL   (copiar)".into(), Action::Copy("10,00".into()))]);
        assert_eq!(matches("desligar 30", &l)[0].1, Action::Shutdown(Duration::from_secs(1800)));
        assert_eq!(matches("cancelar", &l)[0].1, Action::CancelShutdown);
        assert_eq!(matches("midia", &l)[0].1, Action::Go(Tab::Media));
        assert_eq!(matches("steam", &l)[0].1, Action::Launch(0));
        assert_eq!(matches("timer 5", &l)[0].1, Action::Timer(Duration::from_secs(300)));
        assert_eq!(matches("tarefa Comprar pão", &l)[0].1, Action::AddTask("Comprar pão".into()));
        assert_eq!(
            matches("gasto 25,5 Pão", &l)[0],
            ("Lançar gasto de R$ 25,50 Pão".into(), Action::Spend(2550, "Pão".into()))
        );
        assert_eq!(matches("qr https://A.com", &l)[0].1, Action::Qr("https://A.com".into()));
        assert_eq!(matches("nota Ligar às 15h", &l)[0].1, Action::Note("Ligar às 15h".into()));
        assert_eq!(matches("7*6", &l)[0].1, Action::Copy("42".into()));
        assert_eq!(matches("10 km em cm", &l)[0].1, Action::Copy("1000000".into()));
        assert_eq!(matches("Senha 20", &l)[0].1, Action::Password(20));
        assert_eq!(matches("senha", &l)[0].1, Action::Password(16));
        assert!(matches("senha 3", &l).is_empty());
        assert_eq!(matches("tema roxo", &l)[0].1, Action::Theme("deck5".into()));
        assert!(matches("zzzz", &l).is_empty());
    }
}
