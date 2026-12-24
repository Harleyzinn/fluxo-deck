//! Gastos: what came in and went out each month, by category, with an optional monthly limit.

use super::Cx;
use crate::store;
use crate::theme::{self, Icon, Palette};
use chrono::{Datelike, Months, NaiveDate};
use eframe::egui::{self, RichText, Sense, Ui};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const CATEGORIES: [&str; 8] = ["Comida", "Transporte", "Casa", "Lazer", "Jogos", "Saúde", "Compras", "Outros"];
const OTHER: &str = CATEGORIES[7];
const INCOME: &str = "Entrada";
/// R$ 10 milhões: far above any real entry, and sums stay well inside i64
const MAX_CENTS: f64 = 1e9;
const MAX_DAYS_AGO: i64 = 36_500;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    date: NaiveDate,
    what: String,
    /// always positive; `category` tells whether it came in or went out
    cents: i64,
    category: String,
}

impl Entry {
    fn label(&self) -> &str {
        if self.what.is_empty() { crate::lang::named(&self.category) } else { &self.what }
    }
}

impl Fixed {
    /// Next entry still falls in this month.
    fn due_later(&self, today: NaiveDate) -> bool {
        self.first.checked_add_months(Months::new(self.done)).is_some_and(|d| d > today && same_month(d, today))
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct MoneyData {
    entries: Vec<Entry>,
    /// spending limit per month in cents, 0 = none
    limit: i64,
    fixed: Vec<Fixed>,
}

/// Rent, subscriptions, salary: entered by itself every month.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Fixed {
    what: String,
    cents: i64,
    category: String,
    /// day of the first entry; shorter months use their last day
    first: NaiveDate,
    /// how many months were already entered
    done: u32,
}

fn cents(text: &str) -> Option<i64> {
    let v = crate::convert::number(text.trim().trim_start_matches("R$").trim())?;
    let c = (v * 100.0).round();
    (1.0..=MAX_CENTS).contains(&c).then_some(c as i64)
}

pub fn brl(c: i64) -> String {
    let (sign, c) = (if c < 0 { "-" } else { "" }, c.unsigned_abs());
    format!("{sign}R$ {}{}{:02}", theme::thousands(&(c / 100).to_string()), tr!(",", "."), c % 100)
}

/// "25,50 almoço" or "almoço 25,50" -> (2550, "almoço")
pub fn parse_entry(text: &str) -> Option<(i64, String)> {
    let text = text.trim();
    let (first, rest) = text.split_once(' ').unwrap_or((text, ""));
    if let Some(c) = cents(first) {
        return Some((c, rest.trim().to_string()));
    }
    let (rest, last) = text.rsplit_once(' ')?;
    Some((cents(last)?, rest.trim().to_string()))
}

fn same_month(a: NaiveDate, b: NaiveDate) -> bool {
    (a.year(), a.month()) == (b.year(), b.month())
}

impl MoneyData {
    /// Enter the monthly items whose day has come, including months when the Deck stayed closed.
    fn enter_fixed(&mut self, today: NaiveDate) -> usize {
        let before = self.entries.len();
        for f in &mut self.fixed {
            while let Some(date) = f.first.checked_add_months(Months::new(f.done)).filter(|d| *d <= today) {
                let (what, category) = (f.what.clone(), f.category.clone());
                self.entries.push(Entry { date, what, cents: f.cents, category });
                f.done += 1;
            }
        }
        self.entries.len() - before
    }
    /// (came in, went out)
    fn totals(&self, month: NaiveDate) -> (i64, i64) {
        self.entries
            .iter()
            .filter(|e| same_month(e.date, month))
            .fold((0, 0), |(i, o), e| if e.category == INCOME { (i + e.cents, o) } else { (i, o + e.cents) })
    }

    /// "R$ 50,00 a menos que em novembro até o dia 23". A month still running is compared with the
    /// same days of the one before; None when that one has nothing.
    fn compare(&self, month: NaiveDate, today: NaiveDate) -> Option<String> {
        let before = month.checked_sub_months(Months::new(1))?;
        let running = same_month(month, today);
        let last = if running { today.day() } else { 31 };
        let spent = |m| {
            let of = |e: &&Entry| same_month(e.date, m) && e.date.day() <= last && e.category != INCOME;
            self.entries.iter().filter(of).map(|e| e.cents).sum::<i64>()
        };
        let (now, old) = (spent(month), spent(before));
        if old == 0 {
            return None;
        }
        let name = month_name(before);
        let name = name.split(' ').next().unwrap_or_default();
        let until = if running { trf!(" até o dia {last}", " up to day {last}") } else { String::new() };
        Some(match now - old {
            0 => trf!("igual a {name}{until}", "same as {name}{until}"),
            d => trf!(
                "{} a {} que em {name}{until}",
                "{} {} than in {name}{until}",
                brl(d.abs()),
                if d > 0 { tr!("mais", "more") } else { tr!("menos", "less") }
            ),
        })
    }

    /// Spreadsheet with everything, with the separators Excel expects on this PC. Returns the new file.
    fn export(&self, folder: &Path, (column, decimal): (char, char)) -> Result<PathBuf, String> {
        let fail = |e: &dyn std::fmt::Display| trf!("Falha ao exportar: {e}", "Could not export: {e}");
        let mut w = csv::WriterBuilder::new().delimiter(column as u8).from_writer(b"\xEF\xBB\xBF".to_vec());
        w.write_record([
            tr!("Data", "Date"),
            tr!("Descrição", "Description"),
            tr!("Categoria", "Category"),
            tr!("Valor", "Amount"),
        ])
        .map_err(|e| fail(&e))?;
        let mut rows: Vec<&Entry> = self.entries.iter().collect();
        rows.sort_by_key(|e| e.date);
        for e in rows {
            let sign = if e.category == INCOME { "" } else { "-" };
            let value = format!("{sign}{}{decimal}{:02}", e.cents / 100, e.cents % 100);
            let date = e.date.to_string(); // 2026-12-24 is a date for Excel in any language
            w.write_record([&date, &e.what, crate::lang::named(&e.category), &value]).map_err(|e| fail(&e))?;
        }
        let bytes = w.into_inner().map_err(|e| fail(&e))?;
        let path = folder.join(format!("gastos-{}.csv", chrono::Local::now().format("%Y-%m-%d-%H%M%S")));
        std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&path, bytes)).map_err(|e| fail(&e))?;
        Ok(path)
    }

    /// Spending by category, largest first.
    fn by_category(&self, month: NaiveDate) -> Vec<(&str, i64)> {
        let mut v: Vec<(&str, i64)> = vec![];
        for e in self.entries.iter().filter(|e| same_month(e.date, month) && e.category != INCOME) {
            match v.iter_mut().find(|c| c.0 == e.category) {
                Some(c) => c.1 += e.cents,
                None => v.push((&e.category, e.cents)),
            }
        }
        v.sort_by_key(|c| std::cmp::Reverse(c.1));
        v
    }
}

pub struct MoneyState {
    data: MoneyData,
    path: PathBuf,
    /// months back from the current one
    back: u32,
    value: String,
    what: String,
    category: String,
    /// 0 = today, 1 = yesterday…
    days_ago: u32,
    monthly: bool,
    /// entry being changed in the form
    editing: Option<usize>,
    /// last one deleted and where it was
    removed: Option<(usize, Entry)>,
    exported: Option<String>,
    err: Option<String>,
}

impl MoneyState {
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let l = store::load_or_default::<MoneyData>(&path);
        let s = Self {
            data: l.value,
            path,
            back: 0,
            value: String::new(),
            what: String::new(),
            category: CATEGORIES[0].into(),
            days_ago: 0,
            monthly: false,
            editing: None,
            removed: None,
            exported: None,
            err: None,
        };
        (s, l.warning)
    }

    fn save(&mut self) -> Result<(), String> {
        let r = store::save_atomic(&self.path, &self.data)
            .map_err(|e| trf!("Falha ao salvar gastos: {e}", "Could not save the expenses: {e}"));
        self.err = r.clone().err();
        r
    }

    /// Call often; returns what to tell the user when monthly items were entered.
    pub fn tick(&mut self, today: NaiveDate) -> Option<String> {
        let n = self.data.enter_fixed(today);
        if n == 0 {
            return None;
        }
        Some(match self.save() {
            Ok(()) if n == 1 => {
                tr!("1 lançamento fixo do mês adicionado em Gastos", "1 monthly entry added in Expenses").into()
            }
            Ok(()) => trf!("{n} lançamentos fixos adicionados em Gastos", "{n} monthly entries added in Expenses"),
            Err(e) => e,
        })
    }

    fn reset_form(&mut self) {
        self.value.clear();
        self.what.clear();
        self.days_ago = 0;
        self.monthly = false;
        self.editing = None;
    }

    /// Add, or replace the entry being edited. When saving fails everything stays in the fields.
    fn submit(&mut self, today: NaiveDate) {
        let Some(cents) = cents(&self.value) else {
            self.err = Some(tr!("Valor inválido. Exemplo: 25,50", "Invalid amount. Example: 25.50").into());
            return;
        };
        let (what, category) = (self.what.trim().to_string(), self.category.clone());
        let date = today - chrono::Days::new(u64::from(self.days_ago));
        let (entries, fixed) = (self.data.entries.clone(), self.data.fixed.clone());
        if self.monthly && self.editing.is_none() {
            self.data.fixed.push(Fixed { what, cents, category, first: date, done: 0 });
            self.data.enter_fixed(today);
        } else {
            let e = Entry { date, what, cents, category };
            match self.editing.and_then(|i| self.data.entries.get_mut(i)) {
                Some(old) => *old = e,
                None => self.data.entries.push(e),
            }
        }
        if self.save().is_ok() {
            self.reset_form();
        } else {
            (self.data.entries, self.data.fixed) = (entries, fixed);
        }
    }

    fn edit(&mut self, i: usize, today: NaiveDate) {
        let e = &self.data.entries[i];
        self.value = format!("{}{}{:02}", e.cents / 100, tr!(",", "."), e.cents % 100);
        self.what = e.what.clone();
        self.category = e.category.clone();
        self.days_ago = (today - e.date).num_days().clamp(0, MAX_DAYS_AGO) as u32;
        self.monthly = false;
        self.editing = Some(i);
    }

    /// From Ctrl+K. A name used before keeps its category.
    pub fn spend(&mut self, cents: i64, what: String, date: NaiveDate) -> Result<(), String> {
        let same = |e: &&Entry| e.category != INCOME && e.what.to_lowercase() == what.to_lowercase();
        let category = self.data.entries.iter().rev().find(same).map_or(OTHER.into(), |e| e.category.clone());
        self.data.entries.push(Entry { date, what, cents, category });
        self.save().inspect_err(|_| {
            self.data.entries.pop();
        })
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let today = cx.now.date_naive();
        self.form(ui, &p, today);
        ui.add_space(6.0);
        let month = today.checked_sub_months(Months::new(self.back)).unwrap_or(today);
        ui.horizontal(|ui| {
            if ui.add_enabled(self.back < 240, egui::Button::new("<")).clicked() {
                self.back += 1;
            }
            ui.label(RichText::new(month_name(month)).strong());
            if ui.add_enabled(self.back > 0, egui::Button::new(">")).clicked() {
                self.back -= 1;
            }
            if ui
                .add_enabled(
                    !self.data.entries.is_empty(),
                    egui::Button::new(tr!("Exportar planilha", "Export spreadsheet")),
                )
                .clicked()
            {
                match self.data.export(&crate::backup::folder(), crate::win::csv_format()) {
                    Ok(f) => self.exported = Some(trf!("Salvo em {}", "Saved in {}", f.display())),
                    Err(e) => self.err = Some(e),
                }
            }
            if let Some(m) = &self.exported {
                theme::caption(ui, &p, m);
            }
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.columns(2, |cols| {
                self.summary(&mut cols[0], &p, month, today);
                self.list(&mut cols[1], &p, month, today);
                self.fixed_list(&mut cols[1], &p, today);
            });
        });
    }

    fn form(&mut self, ui: &mut Ui, p: &Palette, today: NaiveDate) {
        theme::titled_card(
            ui,
            p,
            if self.editing.is_some() { tr!("Alterar lançamento", "Edit entry") } else { tr!("Lançar", "Add entry") },
            |ui| {
                let mut add = false;
                ui.horizontal_wrapped(|ui| {
                    let value = ui.add(
                        egui::TextEdit::singleline(&mut self.value)
                            .hint_text(tr!("Valor", "Amount"))
                            .desired_width(90.0),
                    );
                    let what = ui.add(
                        egui::TextEdit::singleline(&mut self.what)
                            .hint_text(tr!("Com o quê (opcional)", "What for (optional)"))
                            .desired_width(220.0),
                    );
                    add = (value.lost_focus() || what.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    egui::ComboBox::from_id_salt("money_cat")
                        .selected_text(crate::lang::named(&self.category))
                        .show_ui(ui, |ui| {
                            for c in CATEGORIES.into_iter().chain([INCOME]) {
                                ui.selectable_value(&mut self.category, c.to_string(), crate::lang::named(c));
                            }
                        });
                    ui.add(egui::DragValue::new(&mut self.days_ago).range(0..=MAX_DAYS_AGO as u32).custom_formatter(
                        |v, _| match v as u32 {
                            0 => tr!("hoje", "today").into(),
                            1 => tr!("ontem", "yesterday").into(),
                            n => trf!("há {n} dias", "{n} days ago"),
                        },
                    ));
                    if self.editing.is_some() {
                        add |= ui.button(tr!("Salvar", "Save")).clicked();
                        if ui.button(tr!("Cancelar", "Cancel")).clicked() {
                            add = false;
                            self.reset_form();
                        }
                    } else {
                        ui.checkbox(&mut self.monthly, tr!("Todo mês", "Every month")).on_hover_text(tr!(
                            "Lança sozinho todo mês, no mesmo dia",
                            "Added by itself every month, on the same day"
                        ));
                        add |= ui.button(tr!("Adicionar", "Add")).clicked();
                    }
                });
                if add {
                    self.submit(today);
                }
                theme::caption(
                    ui,
                    p,
                    tr!(
                        "Pelo Ctrl+K: gasto 25,50 almoço. Tudo fica só neste PC.",
                        "With Ctrl+K: spend 25.50 lunch. Everything stays on this PC."
                    ),
                );
                if let Some(e) = &self.err {
                    ui.label(RichText::new(e).small().color(p.danger));
                }
            },
        );
    }

    fn summary(&mut self, ui: &mut Ui, p: &Palette, month: NaiveDate, today: NaiveDate) {
        let (income, spent) = self.data.totals(month);
        theme::titled_card(ui, p, tr!("Resumo do mês", "Month summary"), |ui| {
            ui.label(theme::big(brl(spent), 38.0, p.text));
            theme::caption(ui, p, self.data.compare(month, today).unwrap_or_else(|| tr!("gastos", "spent").into()));
            if income > 0 {
                ui.label(trf!("Entrou {} · sobrou {}", "In {} · left {}", brl(income), brl(income - spent)));
            }
            let mut reais = self.data.limit / 100;
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr!("Limite por mês", "Monthly limit")).color(p.muted));
                let r = ui.add(
                    egui::DragValue::new(&mut reais)
                        .range(0..=1_000_000)
                        .speed(5.0)
                        .custom_parser(|s| crate::convert::number(s.trim_start_matches("R$").trim()))
                        .custom_formatter(|v, _| {
                            if v < 1.0 {
                                tr!("sem limite", "no limit").into()
                            } else {
                                format!("R$ {}", theme::thousands(&format!("{v:.0}")))
                            }
                        }),
                );
                self.data.limit = reais * 100;
                // one write per drag, not one per pixel
                if r.drag_stopped() || r.lost_focus() {
                    let _ = self.save();
                }
            });
            limit_bar(ui, p, spent, self.data.limit);
        });
        ui.add_space(4.0);
        theme::titled_card(ui, p, tr!("Por categoria", "By category"), |ui| {
            let cats = self.data.by_category(month);
            if cats.is_empty() {
                theme::caption(ui, p, tr!("nenhum gasto neste mês", "no expenses this month"));
            }
            for (name, c) in cats {
                let name = crate::lang::named(name);
                ui.horizontal(|ui| {
                    ui.label(name);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        theme::caption(ui, p, format!("{:.0}%", c as f64 / spent as f64 * 100.0));
                        ui.label(brl(c));
                    });
                });
                theme::hbar(ui, p, c as f32 / spent as f32, p.accent, 6.0);
            }
        });
        ui.add_space(4.0);
        theme::titled_card(ui, p, tr!("Gastos em 6 meses", "Expenses in 6 months"), |ui| {
            let months: Vec<_> = (0..6)
                .rev()
                .filter_map(|i| month.checked_sub_months(Months::new(i)))
                .map(|m| {
                    let c = self.data.totals(m).1;
                    // whole reais: there is no room for cents over a bar
                    let text = if c > 0 { theme::thousands(&(c / 100).to_string()) } else { String::new() };
                    (month_name(m).chars().take(3).collect(), c as f32, text)
                })
                .collect();
            theme::bars(ui, p, &months);
        });
    }

    fn list(&mut self, ui: &mut Ui, p: &Palette, month: NaiveDate, today: NaiveDate) {
        let (mut remove, mut edit, mut undo) = (None, None, false);
        theme::titled_card(ui, p, tr!("Lançamentos", "Entries"), |ui| {
            if let Some((_, e)) = &self.removed {
                ui.horizontal(|ui| {
                    theme::caption(ui, p, trf!("Apagado: {} {}", "Deleted: {} {}", e.label(), brl(e.cents)));
                    undo = ui.small_button(tr!("Desfazer", "Undo")).clicked();
                });
            }
            let mut rows: Vec<(usize, &Entry)> =
                self.data.entries.iter().enumerate().filter(|(_, e)| same_month(e.date, month)).collect();
            rows.sort_by_key(|(i, e)| std::cmp::Reverse((e.date, *i)));
            if rows.is_empty() {
                theme::caption(ui, p, tr!("nada lançado neste mês", "no entries this month"));
            }
            for (i, e) in rows {
                ui.horizontal(|ui| {
                    theme::caption(ui, p, e.date.format(tr!("%d/%m", "%b %-d")).to_string());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::icon_button(ui, p, Icon::Trash, true).on_hover_text(tr!("Apagar", "Delete")).clicked()
                        {
                            remove = Some(i);
                        }
                        let sign = if e.category == INCOME { "+" } else { "" };
                        ui.label(RichText::new(format!("{sign}{}", brl(e.cents))).strong());
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let r =
                                ui.add(egui::Label::new(e.label()).truncate().selectable(false).sense(Sense::click()));
                            let hint =
                                trf!("{} · clique para alterar", "{} · click to edit", crate::lang::named(&e.category));
                            if r.on_hover_text(hint).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                edit = Some(i);
                            }
                        });
                    });
                });
            }
        });
        if let Some(i) = edit {
            self.edit(i, today);
        }
        if let Some(i) = remove {
            // positions move, so an edit in progress would hit another entry
            if self.editing.is_some() {
                self.reset_form();
            }
            self.removed = Some((i, self.data.entries.remove(i)));
            let _ = self.save();
        }
        if undo && let Some((i, e)) = self.removed.take() {
            if self.editing.is_some() {
                self.reset_form();
            }
            self.data.entries.insert(i.min(self.data.entries.len()), e);
            let _ = self.save();
        }
    }

    fn fixed_list(&mut self, ui: &mut Ui, p: &Palette, today: NaiveDate) {
        if self.data.fixed.is_empty() {
            return;
        }
        let mut stop = None;
        ui.add_space(4.0);
        theme::titled_card(ui, p, tr!("Todo mês", "Every month"), |ui| {
            for (i, f) in self.data.fixed.iter().enumerate() {
                ui.horizontal(|ui| {
                    theme::caption(ui, p, trf!("dia {}", "day {}", f.first.day()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let tip =
                            tr!("Parar de lançar (o que já entrou continua)", "Stop adding (existing entries stay)");
                        if theme::icon_button(ui, p, Icon::Close, true).on_hover_text(tip).clicked() {
                            stop = Some(i);
                        }
                        let sign = if f.category == INCOME { "+" } else { "" };
                        ui.label(RichText::new(format!("{sign}{}", brl(f.cents))).strong());
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let name = if f.what.is_empty() { crate::lang::named(&f.category) } else { &f.what };
                            ui.add(egui::Label::new(name).truncate());
                        });
                    });
                });
            }
            let coming: i64 =
                self.data.fixed.iter().filter(|f| f.category != INCOME && f.due_later(today)).map(|f| f.cents).sum();
            if coming > 0 {
                theme::caption(ui, p, trf!("ainda vão sair este mês: {}", "still to come this month: {}", brl(coming)));
            }
        });
        if let Some(i) = stop {
            self.data.fixed.remove(i);
            let _ = self.save();
        }
    }
    pub fn home_card(&self, ui: &mut Ui, cx: &Cx) {
        let p = cx.pal;
        let today = cx.now.date_naive();
        theme::titled_card(ui, &p, tr!("Gastos do mês", "Expenses this month"), |ui| {
            let (_, spent) = self.data.totals(today);
            ui.label(theme::big(brl(spent), 30.0, p.text));
            limit_bar(ui, &p, spent, self.data.limit);
            if let Some((name, c)) = self.data.by_category(today).first() {
                let name = crate::lang::named(name);
                theme::caption(ui, &p, trf!("maior: {name}, {}", "largest: {name}, {}", brl(*c)));
            }
        });
    }
}

fn limit_bar(ui: &mut Ui, p: &Palette, spent: i64, limit: i64) {
    if limit <= 0 {
        return;
    }
    let over = spent > limit;
    theme::hbar(ui, p, spent as f32 / limit as f32, if over { p.danger } else { p.accent }, 6.0);
    let text =
        if over { tr!("passou do limite em", "over the limit by") } else { tr!("ainda cabem", "still available") };
    theme::caption(ui, p, format!("{text} {}", brl((limit - spent).abs())));
}

fn month_name(d: NaiveDate) -> String {
    const NAMES: [&str; 12] = [
        "janeiro",
        "fevereiro",
        "março",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
    ];
    trf!(
        "{} de {}",
        "{} {}",
        if crate::lang::english() {
            crate::lang::named(crate::agenda::MONTHS[d.month0() as usize])
        } else {
            NAMES[d.month0() as usize]
        },
        d.year()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        for (text, want) in [
            ("25,50", Some(2550)),
            ("25.5", Some(2550)),
            ("R$ 1.234,56", Some(123_456)),
            ("1.500", Some(150_000)),
            ("0,1", Some(10)),
            ("0", None),
            ("-5", None),
            ("inf", None),
            ("nan", None),
            ("99999999999", None),
            ("abc", None),
        ] {
            assert_eq!(cents(text), want, "{text}");
        }
        assert_eq!(brl(123_456), "R$ 1.234,56");
        assert_eq!(brl(-5), "-R$ 0,05");
        assert_eq!(parse_entry("25,50 almoço bom"), Some((2550, "almoço bom".into())));
        assert_eq!(parse_entry("almoço bom 25"), Some((2500, "almoço bom".into())));
        assert_eq!(parse_entry("10"), Some((1000, String::new())));
        assert_eq!(parse_entry("almoço"), None);
    }

    #[test]
    fn month_totals() {
        let day = |m, d| NaiveDate::from_ymd_opt(2026, m, d).expect("date");
        let e = |date, cents, category: &str| Entry { date, what: "Pão".into(), cents, category: category.into() };
        let entries = vec![
            e(day(11, 30), 999, "Casa"),
            e(day(12, 1), 100, "Comida"),
            e(day(12, 31), 300, "Casa"),
            e(day(12, 5), 250, "Comida"),
            e(day(12, 5), 1000, INCOME),
        ];
        let data = MoneyData { entries, ..Default::default() };
        assert_eq!(data.totals(day(12, 23)), (1000, 650));
        assert_eq!(data.by_category(day(12, 23)), [("Comida", 350), ("Casa", 300)]);

        let path = std::env::temp_dir().join(format!("deck-money-{}.json", std::process::id()));
        let (mut s, _) = MoneyState::load(path.clone());
        s.data = data;
        s.spend(5, "pão".into(), day(12, 6)).expect("save");
        assert_eq!(s.data.entries.last().map(|e| e.category.as_str()), Some("Comida")); // skips the income
        s.spend(5, "novo".into(), day(12, 6)).expect("save");
        assert_eq!(s.data.entries.last().map(|e| e.category.as_str()), Some(OTHER));
        assert_eq!(MoneyState::load(path.clone()).0.data.entries, s.data.entries);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn fixed_entries_catch_up() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).expect("date");
        let f = Fixed { what: "Aluguel".into(), cents: 5, category: "Casa".into(), first: day(2026, 12, 31), done: 0 };
        let mut d = MoneyData { fixed: vec![f], ..Default::default() };
        assert_eq!(d.enter_fixed(day(2026, 12, 30)), 0);
        assert!(d.fixed[0].due_later(day(2026, 12, 30)));
        assert_eq!(d.enter_fixed(day(2026, 12, 31)), 1);
        assert_eq!(d.enter_fixed(day(2026, 12, 31)), 0); // once a month
        assert_eq!(d.enter_fixed(day(2027, 3, 30)), 2); // closed since: January and February
        let dates: Vec<_> = d.entries.iter().map(|e| e.date).collect();
        assert_eq!(dates, [day(2026, 12, 31), day(2027, 1, 31), day(2027, 2, 28)]);
        assert!(!d.fixed[0].due_later(day(2027, 2, 28)));
    }

    /// The whole tab with a synthetic mouse and keyboard: add, change, delete, undo.
    #[test]
    fn form_with_clicks() {
        let path = std::env::temp_dir().join(format!("deck-money-ui-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let (mut s, _) = MoneyState::load(path.clone());
        let (cx, mut scr) = (crate::uitest::cx(), crate::uitest::Screen::new());
        for _ in 0..2 {
            scr.frame(vec![], |ui| s.show(ui, &cx));
        }
        scr.click("Valor", |ui| s.show(ui, &cx));
        scr.write("abc", |ui| s.show(ui, &cx));
        scr.click("Adicionar", |ui| s.show(ui, &cx));
        assert!(scr.has("Valor inválido") && s.data.entries.is_empty());
        s.value.clear();
        scr.frame(vec![], |ui| s.show(ui, &cx));
        scr.click("Valor", |ui| s.show(ui, &cx));
        scr.write("25,50", |ui| s.show(ui, &cx));
        scr.click("Com o quê (opcional)", |ui| s.show(ui, &cx));
        scr.write("Pão", |ui| s.show(ui, &cx));
        scr.enter(|ui| s.show(ui, &cx));
        assert_eq!((s.data.entries.len(), s.data.entries[0].cents), (1, 2550));
        assert!(s.value.is_empty() && s.err.is_none());

        scr.click("Pão", |ui| s.show(ui, &cx));
        assert_eq!((s.editing, s.value.as_str()), (Some(0), "25,50"));
        s.value = "30".into();
        scr.click("Salvar", |ui| s.show(ui, &cx));
        assert_eq!((s.data.entries.len(), s.data.entries[0].cents, s.editing), (1, 3000, None));

        let row = scr.pos("Pão");
        scr.click_at(egui::pos2(1100.0 - 8.0 - 14.0 - 11.0, row.y), |ui| s.show(ui, &cx));
        assert!(s.data.entries.is_empty() && scr.has("Apagado: Pão"));
        scr.click("Desfazer", |ui| s.show(ui, &cx));
        assert_eq!(s.data.entries.len(), 1);

        scr.click("Valor", |ui| s.show(ui, &cx));
        scr.write("10", |ui| s.show(ui, &cx));
        scr.click("Todo mês", |ui| s.show(ui, &cx));
        scr.click("Adicionar", |ui| s.show(ui, &cx));
        assert_eq!((s.data.entries.len(), s.data.fixed.len(), s.monthly), (2, 1, false));
        assert_eq!(s.tick(cx.now.date_naive()), None);
        assert_eq!(MoneyState::load(path.clone()).0.data.entries, s.data.entries);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn compares_and_exports() {
        let day = |m, d| NaiveDate::from_ymd_opt(2026, m, d).expect("date");
        let e = |date, cents, category: &str| Entry { date, what: "a;b".into(), cents, category: category.into() };
        let entries = vec![
            e(day(12, 3), 5000, "Casa"),
            e(day(11, 2), 8000, "Casa"),
            e(day(11, 25), 9050, "Casa"),
            e(day(11, 2), 100, INCOME),
        ];
        let d = MoneyData { entries, ..Default::default() };
        let say = |m, today| d.compare(m, today);
        assert_eq!(say(day(12, 23), day(12, 23)), Some("R$ 30,00 a menos que em novembro até o dia 23".into()));
        assert_eq!(say(day(12, 1), day(12, 31)).as_deref(), Some("R$ 120,50 a menos que em novembro até o dia 31"));
        assert_eq!(say(day(11, 23), day(12, 23)), None);

        let dir = std::env::temp_dir().join(format!("deck-export-{}", std::process::id()));
        let text = std::fs::read_to_string(d.export(&dir, (';', ',')).expect("export")).expect("read");
        assert!(text.starts_with("\u{feff}Data;Descrição;Categoria;Valor\n2026-11-02;\"a;b\";Casa;-80,00\n"), "{text}");
        assert!(text.contains("2026-11-02;\"a;b\";Entrada;1,00") && text.lines().count() == 5);
        let _ = std::fs::remove_dir_all(dir);
    }
}
