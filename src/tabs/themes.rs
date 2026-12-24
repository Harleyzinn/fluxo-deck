//! Theme gallery, as in Fluxo Music: search, favourites, a 10-second trial, automations and an editor
//! whose codes work in both programs.

use crate::store::{AutoTheme, Settings};
use crate::theme::{self, Icon, MyTheme, Nav, Palette};
use base64::Engine;
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::time::{Duration, Instant};

pub const MAX_MINE: usize = 60;
const TRIAL: Duration = Duration::from_secs(10);
const CODE: &str = "FLUXO-TEMA:";
const FIELDS: [&str; 6] = ["Fundo", "Painéis", "Texto", "Texto fraco", "Destaque", "Segundo destaque"];
const GROUPS: [(&str, &str); 10] = [
    ("", "Todos"),
    ("fav", "Favoritos"),
    ("mine", "Meus"),
    ("deck", "Do Deck"),
    ("games", "Jogos"),
    ("anime", "Animes"),
    ("design", "Design"),
    ("mood", "Atmosferas"),
    ("music", "Música"),
    ("cinema", "Cinema"),
];

#[derive(Default)]
pub struct ThemesUi {
    pub open: bool,
    query: String,
    group: &'static str,
    draft: Option<MyTheme>,
    trial: Option<(String, Instant)>,
    code_in: String,
    msg: Option<String>,
}

#[derive(Default)]
pub struct Changed {
    /// colours or menu position: apply again
    pub look: bool,
    pub any: bool,
}

/// Something that can be shown in the gallery.
struct Item<'a> {
    id: &'a str,
    name: &'a str,
    group: &'a str,
    nav: Nav,
    pal: Palette,
}

pub fn encode(t: &MyTheme) -> String {
    let colors: Vec<String> = t.c.iter().map(|c| format!("{c:06x}")).collect();
    let json = serde_json::json!({ "n": t.name, "b": t.base, "c": colors }).to_string();
    CODE.to_string() + &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json)
}

pub fn decode(code: &str) -> Option<MyTheme> {
    #[derive(serde::Deserialize)]
    struct Data {
        n: String,
        b: String,
        c: [String; 6],
    }
    let code: String = code.split_whitespace().collect();
    let body = match code.get(..CODE.len()) {
        Some(p) if p.eq_ignore_ascii_case(CODE) => &code[CODE.len()..],
        _ => &code,
    };
    if body.len() > 800 {
        return None;
    }
    let json = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body).ok()?;
    let d: Data = serde_json::from_slice(&json).ok()?;
    let mut c = [0; 6];
    for (c, hex) in c.iter_mut().zip(&d.c) {
        *c = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6 && !hex.starts_with('+'))?;
    }
    let base = theme::ready(&d.b).filter(|t| t.six.is_some())?.id.clone();
    Some(MyTheme { id: String::new(), name: clean_name(&d.n), base, c })
}

fn clean_name(s: &str) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
    if s.is_empty() { tr!("Meu tema", "My theme").into() } else { s }
}

/// Fluxo Music accepts "custom" and 6 to 12 characters.
fn new_id() -> String {
    format!("custom{:010x}", chrono::Utc::now().timestamp_micros() as u64 & 0xff_ffff_ffff)
}

fn nav_of(s: &Settings, id: &str) -> Nav {
    let base = s.my_themes.iter().find(|t| t.id == id).map_or(id, |t| &t.base);
    theme::ready(base).map_or(Nav::Left, |t| t.nav)
}

/// Another theme at random: among the favourites when there are two or more, as in Fluxo Music.
pub fn random(s: &Settings) -> String {
    let now = s.theme_id();
    let known = |id: &&String| theme::ready(id).is_some() || s.my_themes.iter().any(|t| t.id == **id);
    let mut pool: Vec<&String> = s.fav_themes.iter().filter(known).collect();
    if pool.len() < 2 {
        pool = theme::catalog().iter().map(|t| &t.id).collect();
    }
    pool.retain(|id| **id != now);
    pool[chrono::Utc::now().timestamp_subsec_micros() as usize % pool.len()].clone()
}

/// Theme of this hour. Each one starts at its own hour, in any order.
pub fn of_hour(s: &Settings, hour: u32) -> &str {
    let since = |from: u32| (hour + 24 - from) % 24;
    if since(s.day_from) <= since(s.night_from) { &s.day_theme } else { &s.night_theme }
}

/// Picking one by hand ends the day and night switch, which would undo it.
pub fn choose(s: &mut Settings, id: String) {
    if let Some(i) = id.strip_prefix("deck").and_then(|n| n.parse().ok()) {
        s.theme = i; // what an older version would show
    }
    if s.auto_theme == AutoTheme::DayNight {
        s.auto_theme = AutoTheme::Off;
    }
    s.look = id;
}

/// Miniature: background, the menu where the theme puts it, two cards and the accents.
pub fn swatch(ui: &mut Ui, p: &Palette, look: &Palette, nav: Nav, name: &str, sel: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(124.0, 88.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, name));
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let pt = ui.painter();
    let mini = egui::Rect::from_min_size(rect.min, vec2(rect.width(), 66.0));
    let round = look.look.radius.min(8);
    pt.rect_filled(mini, round, look.bg);
    let (mut body, mut bar) = (mini, mini);
    match nav {
        Nav::Left => (bar.max.x, body.min.x) = (mini.min.x + 28.0, mini.min.x + 28.0),
        Nav::RailLeft => (bar.max.x, body.min.x) = (mini.min.x + 11.0, mini.min.x + 11.0),
        Nav::Right => (bar.min.x, body.max.x) = (mini.max.x - 28.0, mini.max.x - 28.0),
        Nav::RailRight => (bar.min.x, body.max.x) = (mini.max.x - 11.0, mini.max.x - 11.0),
        Nav::Top => (bar.max.y, body.min.y) = (mini.min.y + 11.0, mini.min.y + 11.0),
        Nav::Bottom => (bar.min.y, body.max.y) = (mini.max.y - 11.0, mini.max.y - 11.0),
    }
    pt.rect_filled(bar, round, look.panel);
    let mark = egui::Rect::from_min_size(bar.min + vec2(3.0, 3.0), vec2((bar.width() - 6.0).min(16.0), 4.0));
    pt.rect_filled(mark, 2, look.accent);
    let body = body.shrink(6.0);
    let half = (body.width() - 5.0) / 2.0;
    for (x, col) in [(0.0, look.accent), (half + 5.0, look.ok)] {
        let card = egui::Rect::from_min_size(body.min + vec2(x, 0.0), vec2(half, body.height()));
        pt.rect(card, round / 2, look.card, Stroke::new(1.0, look.border), egui::StrokeKind::Inside);
        let line = |y: f32, w: f32, col| {
            let at = card.min + vec2(5.0, card.height() * y);
            pt.rect_filled(egui::Rect::from_min_size(at, vec2((half - 10.0) * w, 3.0)), 1, col);
        };
        line(0.2, 0.9, look.text);
        line(0.42, 0.6, look.muted);
        line(0.68, 1.0, col);
    }
    let line = match (sel, r.hovered() || r.has_focus()) {
        (true, _) => Stroke::new(2.0, p.accent),
        (_, true) => Stroke::new(1.0, p.text),
        _ => Stroke::new(1.0, p.border),
    };
    pt.rect_stroke(mini, round, line, egui::StrokeKind::Inside);
    let short: String =
        if name.chars().count() > 19 { name.chars().take(18).chain(['…']).collect() } else { name.into() };
    let col = if sel { p.text } else { p.muted };
    pt.text(
        pos2(rect.center().x, rect.max.y),
        egui::Align2::CENTER_BOTTOM,
        short,
        egui::FontId::proportional(12.0),
        col,
    );
    r.on_hover_text(name)
}

impl ThemesUi {
    /// What to show now: the draft in the editor, the trial, or the user's choice.
    pub fn look(&self, s: &Settings) -> (Palette, Nav) {
        let (p, nav) = match (&self.draft, &self.trial) {
            (Some(d), _) => (Palette::mine(d), theme::ready(&d.base).map_or(Nav::Left, |t| t.nav)),
            (_, Some((id, _))) => (Palette::of(id, s), nav_of(s, id)),
            _ => (Palette::new(s), nav_of(s, &s.theme_id())),
        };
        (p, s.nav.unwrap_or(nav))
    }

    /// Back to Config, dropping what was not kept. Returns true when the look changes.
    pub fn leave(&mut self) -> bool {
        let changed = self.draft.is_some() || self.trial.is_some();
        *self = Self::default();
        changed
    }

    /// True when a trial just ended.
    pub fn tick(&mut self, ctx: &egui::Context) -> bool {
        let Some((_, end)) = &self.trial else { return false };
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.trial = None;
            return true;
        }
        ctx.request_repaint_after(left.min(Duration::from_secs(1)));
        false
    }

    pub fn show(&mut self, ui: &mut Ui, p: &Palette, s: &mut Settings, cover: Option<[Color32; 2]>) -> Changed {
        let mut ch = Changed::default();
        if self.draft.is_some() {
            self.editor(ui, p, s, cover, &mut ch);
        } else {
            self.gallery(ui, p, s, &mut ch);
        }
        ch.any |= ch.look;
        ch
    }

    fn gallery(&mut self, ui: &mut Ui, p: &Palette, s: &mut Settings, ch: &mut Changed) {
        let current = s.theme_id();
        ui.horizontal(|ui| {
            if ui.button(tr!("Voltar", "Back")).clicked() {
                ch.look = self.leave();
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(tr!("Buscar tema…", "Search themes…"))
                    .desired_width(200.0),
            );
            if ui.button(tr!("Sortear", "Random")).clicked() {
                let id = random(s);
                choose(s, id);
                ch.look = true;
            }
            if ui.button(tr!("Criar tema", "Create theme")).clicked() {
                self.draft = Some(self.start_draft(s, &current));
                self.msg = None;
                ch.look = true;
            }
            if let Some((id, end)) = self.trial.clone() {
                let left = end.saturating_duration_since(Instant::now()).as_secs() + 1;
                ui.label(RichText::new(trf!("Experimentando por {left} s", "Trying it for {left} s")).strong());
                if ui.button(tr!("Manter", "Keep")).clicked() {
                    choose(s, id);
                    self.trial = None;
                    ch.look = true;
                }
                if ui.button(tr!("Desfazer", "Undo")).clicked() {
                    self.trial = None;
                    ch.look = true;
                }
            }
        });
        if !self.open {
            return;
        }
        ui.horizontal_wrapped(|ui| automations(ui, p, s, &current, ch));
        ui.add_space(4.0);

        let mine = s.my_themes.iter().map(|t| Item {
            id: &t.id,
            name: &t.name,
            group: "mine",
            nav: nav_of(s, &t.id),
            pal: Palette::six(t.c),
        });
        let ready = theme::catalog().iter().map(|t| Item {
            id: &t.id,
            name: crate::lang::named(t.name),
            group: t.group,
            nav: t.nav,
            pal: t.pal,
        });
        let all: Vec<Item> = mine.chain(ready).collect();
        let is_fav = |id: &str| s.fav_themes.iter().any(|f| f == id);
        let within = |t: &Item, g: &str| g.is_empty() || t.group == g || (g == "fav" && is_fav(t.id));
        ui.horizontal_wrapped(|ui| {
            for (key, name) in GROUPS {
                let n = all.iter().filter(|t| within(t, key)).count();
                ui.selectable_value(&mut self.group, key, format!("{} ({n})", crate::lang::named(name)));
            }
        });
        ui.add_space(4.0);
        let q = crate::command::fold(&self.query);
        let (mut pick, mut try_it, mut fav, mut edit) = (None, None, None, None);
        let shown: Vec<&Item> =
            all.iter().filter(|t| within(t, self.group) && crate::command::fold(t.name).contains(&q)).collect();
        if shown.is_empty() {
            theme::caption(ui, p, tr!("Nenhum tema aqui.", "No themes here."));
        }
        ui.spacing_mut().item_spacing.y = 10.0;
        let per_row = ((ui.available_width() / 136.0) as usize).max(1);
        // only the rows on screen are drawn
        let area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        area.show_rows(ui, 112.0, shown.len().div_ceil(per_row), |ui, rows| {
            for row in rows {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for t in shown.iter().skip(row * per_row).take(per_row) {
                        ui.vertical(|ui| {
                            ui.set_width(124.0);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if swatch(ui, p, &t.pal, t.nav, t.name, t.id == current).clicked() {
                                pick = Some(t.id.to_string());
                            }
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let on = is_fav(t.id);
                                let tint = Palette { muted: if on { p.accent } else { p.border }, ..*p };
                                if theme::icon_button(ui, &tint, Icon::Star, true)
                                    .on_hover_text(if on {
                                        tr!("Tirar dos favoritos", "Remove from favorites")
                                    } else {
                                        tr!("Favoritar", "Add to favorites")
                                    })
                                    .clicked()
                                {
                                    fav = Some(t.id.to_string());
                                }
                                if theme::icon_button(ui, p, Icon::Eye, true)
                                    .on_hover_text(tr!("Experimentar por 10 segundos", "Try it for 10 seconds"))
                                    .clicked()
                                {
                                    try_it = Some(t.id.to_string());
                                }
                                if t.group == "mine" && ui.small_button(tr!("Editar", "Edit")).clicked() {
                                    edit = Some(t.id.to_string());
                                }
                            });
                        });
                    }
                });
            }
        });
        if let Some(id) = fav {
            match s.fav_themes.iter().position(|f| *f == id) {
                Some(i) => drop(s.fav_themes.remove(i)),
                None => s.fav_themes.push(id),
            }
            ch.any = true;
        }
        if let Some(id) = pick {
            choose(s, id);
            self.trial = None;
            ch.look = true;
        }
        if let Some(id) = try_it {
            self.trial = Some((id, Instant::now() + TRIAL));
            ch.look = true;
        }
        if let Some(t) = edit.and_then(|id| s.my_themes.iter().find(|t| t.id == id)) {
            self.draft = Some(t.clone());
            self.trial = None;
            self.msg = None;
            ch.look = true;
        }
    }

    /// Starts from the colours on screen.
    fn start_draft(&self, s: &Settings, current: &str) -> MyTheme {
        if let Some(t) = s.my_themes.iter().find(|t| t.id == current) {
            return MyTheme { id: String::new(), name: tr!("Meu tema", "My theme").into(), ..t.clone() };
        }
        let ready = theme::ready(current);
        let p = Palette::of(current, s);
        let six = [p.bg, p.card, p.text, p.muted, p.accent, p.ok].map(to_u32);
        MyTheme {
            id: String::new(),
            name: tr!("Meu tema", "My theme").into(),
            base: ready.filter(|t| t.six.is_some()).map_or("default".into(), |t| t.id.clone()),
            c: ready.and_then(|t| t.six).unwrap_or(six),
        }
    }

    fn editor(&mut self, ui: &mut Ui, p: &Palette, s: &mut Settings, cover: Option<[Color32; 2]>, ch: &mut Changed) {
        let Some(mut d) = self.draft.take() else { return };
        let before = d.clone();
        let mut done = false;
        let title = if d.id.is_empty() { tr!("Criar tema", "Create theme") } else { tr!("Editar tema", "Edit theme") };
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            theme::titled_card(ui, p, title, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr!("Nome", "Name"));
                    ui.add(egui::TextEdit::singleline(&mut d.name).char_limit(40).desired_width(220.0));
                });
                ui.horizontal(|ui| {
                    ui.label(tr!("Estilo de", "Style of")).on_hover_text(tr!(
                        "Letra, formas, menu, fundo animado e segredo vêm desse tema",
                        "Font, shapes, menu, animated background and secret come from that theme"
                    ));
                    let name = theme::ready(&d.base).map_or("", |t| t.name);
                    egui::ComboBox::from_id_salt("theme_base").width(200.0).selected_text(name).show_ui(ui, |ui| {
                        for t in theme::catalog().iter().filter(|t| t.six.is_some()) {
                            ui.selectable_value(&mut d.base, t.id.clone(), t.name);
                        }
                    });
                });
                ui.add_space(4.0);
                egui::Grid::new("theme_colors").num_columns(4).spacing([12.0, 8.0]).show(ui, |ui| {
                    for (i, name) in FIELDS.iter().enumerate() {
                        let mut rgb = [(d.c[i] >> 16) as u8, (d.c[i] >> 8) as u8, d.c[i] as u8];
                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                            d.c[i] = u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]);
                        }
                        ui.label(crate::lang::named(name));
                        if i % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
                ui.add_space(4.0);
                let bad = Palette::warnings(d.c);
                if bad.is_empty() {
                    theme::caption(ui, p, tr!("Contraste bom.", "Good contrast."));
                } else {
                    let text = trf!(
                        "Atenção: {}. O Deck ajusta o necessário para dar para ler.",
                        "Careful: {}. The Deck adjusts what it needs to stay readable.",
                        bad.join(", ")
                    );
                    ui.label(RichText::new(text).small().color(p.warn));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr!("Cores do tema de base", "Colors of the base theme")).clicked()
                        && let Some(c) = theme::ready(&d.base).and_then(|t| t.six)
                    {
                        d.c = c;
                    }
                    let r = ui.add_enabled(
                        cover.is_some(),
                        egui::Button::new(tr!("Cores da capa atual", "Colors of the current cover")),
                    );
                    if r.on_disabled_hover_text(tr!("Toque uma música com capa", "Play a song with a cover")).clicked()
                        && let Some([a, b]) = cover
                    {
                        (d.c[4], d.c[5]) = (to_u32(a), to_u32(b));
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let full = d.id.is_empty() && s.my_themes.len() >= MAX_MINE;
                    if ui
                        .add_enabled(
                            !full,
                            egui::Button::new(RichText::new(tr!("Salvar e usar", "Save and use")).strong()),
                        )
                        .clicked()
                    {
                        d.name = clean_name(&d.name);
                        if d.id.is_empty() {
                            d.id = new_id();
                        }
                        s.my_themes.retain(|t| t.id != d.id);
                        s.my_themes.insert(0, d.clone());
                        choose(s, d.id.clone());
                        done = true;
                    }
                    if ui.button(tr!("Cancelar", "Cancel")).clicked() {
                        done = true;
                    }
                    if !d.id.is_empty() && ui.button(RichText::new(tr!("Excluir", "Delete")).color(p.danger)).clicked()
                    {
                        s.my_themes.retain(|t| t.id != d.id);
                        s.fav_themes.retain(|f| *f != d.id);
                        for id in [&mut s.look, &mut s.day_theme, &mut s.night_theme] {
                            if *id == d.id {
                                id.clone_from(&d.base);
                            }
                        }
                        done = true;
                    }
                    if full {
                        theme::caption(
                            ui,
                            p,
                            trf!("O limite é de {MAX_MINE} temas seus.", "The limit is {MAX_MINE} themes of your own."),
                        );
                    }
                });
            });

            let ui = &mut cols[1];
            theme::titled_card(ui, p, tr!("Compartilhar", "Share"), |ui| {
                theme::caption(
                    ui,
                    p,
                    tr!("O código funciona aqui e no Fluxo Music.", "The code works here and in Fluxo Music."),
                );
                let mut code = encode(&d);
                ui.add(egui::TextEdit::multiline(&mut code).desired_rows(3).desired_width(f32::INFINITY));
                if ui.button(tr!("Copiar código", "Copy code")).clicked() {
                    ui.ctx().copy_text(code);
                    self.msg = Some(tr!("Código copiado", "Code copied").into());
                }
                ui.add_space(8.0);
                ui.label(tr!("Importar o código de um amigo", "Import a friend's code"));
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 100.0).max(80.0);
                    ui.add(egui::TextEdit::singleline(&mut self.code_in).hint_text("FLUXO-TEMA:…").desired_width(w));
                    if ui.button(tr!("Importar", "Import")).clicked() {
                        self.msg = Some(match decode(&self.code_in) {
                            Some(t) => {
                                d = MyTheme { id: d.id.clone(), ..t };
                                self.code_in.clear();
                                trf!(
                                    "\"{}\" importado. Salve para guardar.",
                                    "\"{}\" imported. Save to keep it.",
                                    d.name
                                )
                            }
                            None => {
                                tr!("Esse código não é de um tema do Fluxo.", "This is not the code of a Fluxo theme.")
                                    .into()
                            }
                        });
                    }
                });
                if let Some(m) = &self.msg {
                    theme::caption(ui, p, m);
                }
            });
        });
        ch.any |= done;
        ch.look |= done || d != before;
        if !done {
            self.draft = Some(d);
        }
    }
}

fn to_u32(c: Color32) -> u32 {
    u32::from_be_bytes([0, c.r(), c.g(), c.b()])
}

fn automations(ui: &mut Ui, p: &Palette, s: &mut Settings, current: &str, ch: &mut Changed) {
    let autos = [
        (AutoTheme::Off, tr!("Não trocar sozinho", "Do not switch automatically")),
        (AutoTheme::DayNight, tr!("Um de dia, outro de noite", "One by day, another by night")),
        (AutoTheme::Song, tr!("Trocar a cada música", "Switch on every song")),
        (AutoTheme::Quarter, tr!("Trocar a cada 15 minutos", "Switch every 15 minutes")),
        (AutoTheme::Hour, tr!("Trocar a cada hora", "Switch every hour")),
        (AutoTheme::Start, tr!("Surpresa ao abrir", "Surprise on opening")),
    ];
    let name = autos.iter().find(|a| a.0 == s.auto_theme).map_or("", |a| a.1);
    let tip =
        tr!("Com dois ou mais favoritos, sorteia só entre eles", "With two or more favorites, picks only among them");
    egui::ComboBox::from_id_salt("theme_auto")
        .width(190.0)
        .selected_text(name)
        .show_ui(ui, |ui| {
            for (v, name) in autos {
                ch.any |= ui.selectable_value(&mut s.auto_theme, v, name).changed();
            }
        })
        .response
        .on_hover_text(tip);
    if s.auto_theme == AutoTheme::DayNight {
        for (what, id, from) in [
            (tr!("Dia:", "Day:"), &mut s.day_theme, &mut s.day_from),
            (tr!("Noite:", "Night:"), &mut s.night_theme, &mut s.night_from),
        ] {
            let mine = s.my_themes.iter().find(|t| t.id == *id).map(|t| t.name.as_str());
            ui.label(format!(
                "{what} {}",
                mine.or_else(|| theme::ready(id).map(|t| crate::lang::named(t.name))).unwrap_or("–")
            ));
            if ui.small_button(tr!("Usar o atual", "Use current")).clicked() {
                *id = current.to_string();
                ch.any = true;
            }
            ch.any |= ui.add(egui::DragValue::new(from).range(0..=23).prefix(tr!("às ", "at ")).suffix("h")).changed();
        }
    }
    let navs = [
        (None, tr!("Menu onde o tema põe", "Menu where the theme puts it")),
        (Some(Nav::Left), tr!("Menu à esquerda", "Menu on the left")),
        (Some(Nav::Right), tr!("Menu à direita", "Menu on the right")),
        (Some(Nav::Top), tr!("Menu no topo", "Menu on top")),
        (Some(Nav::Bottom), tr!("Menu embaixo", "Menu at the bottom")),
        (Some(Nav::RailLeft), tr!("Só ícones à esquerda", "Icons only, left")),
        (Some(Nav::RailRight), tr!("Só ícones à direita", "Icons only, right")),
    ];
    let name = navs.iter().find(|n| n.0 == s.nav).map_or("", |n| n.1);
    egui::ComboBox::from_id_salt("theme_nav").width(170.0).selected_text(name).show_ui(ui, |ui| {
        for (v, name) in navs {
            ch.look |= ui.selectable_value(&mut s.nav, v, name).changed();
        }
    });
    ch.look |= ui
        .checkbox(&mut s.animated, tr!("Fundo animado", "Animated background"))
        .on_hover_text(tr!(
            "Quase todos os temas têm um; usa um pouco de processador e para no modo jogo",
            "Almost every theme has one; it uses a little CPU and stops in game mode"
        ))
        .changed();
    ch.look |= ui
        .checkbox(&mut s.cover_colors, tr!("Cores da capa da música", "Colors of the album cover"))
        .on_hover_text(tr!(
            "Os destaques do tema seguem a capa do que está tocando no Windows",
            "The theme's accents follow the cover of what is playing on Windows"
        ))
        .changed();
    theme::caption(
        ui,
        p,
        tr!(
            "Cada tema esconde um segredo. Dica: clique muito no nome do app.",
            "Every theme hides a secret. Hint: click the app's name a lot."
        ),
    );
    if s.accent != 0 {
        theme::caption(
            ui,
            p,
            tr!(
                "Você escolheu uma cor de destaque em Config; ela vale para todos os temas.",
                "You chose an accent color in Settings; it applies to every theme."
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_match_fluxo_music() {
        let t = MyTheme {
            id: String::new(),
            name: "Ação".into(),
            base: "galaxy".into(),
            c: [0x06040f, 0x140f28, 0xffffff, 0xa29bfe, 0x00f0ff, 0xff007f],
        };
        assert_eq!(decode(&encode(&t)), Some(t.clone()));
        assert_eq!(decode(&format!("  {} ", encode(&t).replace(CODE, "fluxo-tema:"))), Some(t.clone()));
        // made by the encoder of Fluxo Music
        let theirs = include_str!("fluxo-code.txt").trim();
        assert_eq!(decode(theirs), Some(t));
        for bad in ["", "FLUXO-TEMA:", "FLUXO-TEMA:abc", "ação", &"a".repeat(2000)] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }

    #[test]
    fn day_and_night() {
        let mut s = Settings { day_theme: "d".into(), night_theme: "n".into(), ..Settings::default() };
        let at = |s: &Settings, h| of_hour(s, h).to_string();
        assert_eq!([6, 7, 17, 18, 23, 0].map(|h| at(&s, h)), ["n", "d", "d", "n", "n", "n"]);
        (s.day_from, s.night_from) = (20, 5); // works at night
        assert_eq!([19, 20, 0, 4, 5].map(|h| at(&s, h)), ["n", "d", "d", "d", "n"]);
    }

    #[test]
    fn draws_from_the_favourites() {
        let mut s = Settings { look: "galaxy".into(), ..Settings::default() };
        assert_ne!(random(&s), "galaxy");
        s.fav_themes = ["galaxy", "limbo", "gone"].map(String::from).to_vec();
        assert_eq!(random(&s), "limbo");
    }

    #[test]
    fn gallery_with_clicks() {
        let (cx, mut scr) = (crate::uitest::cx(), crate::uitest::Screen::new());
        let (mut s, mut t) = (Settings::default(), ThemesUi { open: true, ..Default::default() });
        for _ in 0..2 {
            scr.frame(vec![], |ui| {
                t.show(ui, &cx.pal, &mut s, None);
            });
        }
        scr.click("Buscar tema…", |ui| {
            t.show(ui, &cx.pal, &mut s, None);
        });
        scr.write("grafite", |ui| {
            t.show(ui, &cx.pal, &mut s, None);
        });
        scr.frame(vec![], |ui| {
            t.show(ui, &cx.pal, &mut s, None);
        });
        scr.click("Grafite", |ui| {
            t.show(ui, &cx.pal, &mut s, None);
        });
        assert_eq!((s.look.as_str(), s.theme), ("deck1", 1));
        scr.click("Criar tema", |ui| {
            t.show(ui, &cx.pal, &mut s, None);
        });
        scr.frame(vec![], |ui| {
            t.show(ui, &cx.pal, &mut s, None);
        });
        scr.click("Salvar e usar", |ui| {
            t.show(ui, &cx.pal, &mut s, None);
        });
        assert_eq!((s.my_themes.len(), s.my_themes[0].id == s.look), (1, true));
        assert_eq!(s.my_themes[0].c[0], 0x16181C);
    }
}
