//! Themes, palette and small shared widgets (cards, bars, sparklines, formatters).

use crate::look::Look;
use crate::store::Settings;
use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, TextStyle, Ui, Vec2,
    epaint::Mesh, vec2,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Nav {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
    RailLeft,
    RailRight,
}

/// A theme of the user: six colours, and the Fluxo Music theme its code is based on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MyTheme {
    pub id: String,
    pub name: String,
    pub base: String,
    /// bg, panel, text, muted, accent, second
    pub c: [u32; 6],
}

/// Theme that comes with the Deck, ready to show.
pub struct Ready {
    pub id: String,
    pub name: &'static str,
    /// "deck", "games", "anime", "design", "mood", "music" or "cinema"
    pub group: &'static str,
    pub nav: Nav,
    /// the six colours of the Fluxo Music themes; None for the Deck's own
    pub six: Option<[u32; 6]>,
    pub pal: Palette,
}

/// The Deck's own themes, then the ones of Fluxo Music (themes.tsv, taken from its registry).
pub fn catalog() -> &'static [Ready] {
    static ALL: OnceLock<Vec<Ready>> = OnceLock::new();
    ALL.get_or_init(|| {
        let own = THEMES.iter().enumerate().map(|(i, t)| Ready {
            id: format!("deck{i}"),
            name: t.name,
            group: "deck",
            nav: Nav::Left,
            six: None,
            pal: Palette::ten(t.c, i == 0),
        });
        let fluxo = include_str!("themes.tsv").lines().filter_map(|l| {
            let f: Vec<&'static str> = l.split('\t').collect();
            let mut c = [0; 6];
            for (c, hex) in c.iter_mut().zip(f.get(4..10)?) {
                *c = u32::from_str_radix(hex, 16).ok()?;
            }
            let nav = match f[3] {
                "right" => Nav::Right,
                "top" => Nav::Top,
                "bottom" => Nav::Bottom,
                "rail-left" => Nav::RailLeft,
                "rail-right" => Nav::RailRight,
                _ => Nav::Left,
            };
            Some(Ready { id: f[0].into(), name: f[1], group: f[2], nav, six: Some(c), pal: Palette::six(c) })
        });
        let look = |mut t: Ready| {
            t.pal.look = crate::look::of(&t.id);
            t
        };
        own.chain(fluxo).map(look).collect()
    })
}

pub fn ready(id: &str) -> Option<&'static Ready> {
    catalog().iter().find(|t| t.id == id)
}

/// Two accents from an album cover: the strongest hue, and the strongest one far from it.
pub fn cover_colors(rgba: &[u8]) -> Option<[Color32; 2]> {
    let mut hues = [(0.0f32, [0.0f32; 3]); 12];
    for c in rgba.as_chunks::<4>().0 {
        let h = egui::ecolor::Hsva::from_srgb([c[0], c[1], c[2]]);
        if h.s < 0.3 || h.v < 0.2 {
            continue;
        }
        let (w, hue) = (h.s * h.v, &mut hues[(h.h * 12.0) as usize % 12]);
        hue.0 += w;
        for (sum, v) in hue.1.iter_mut().zip(c) {
            *sum += f32::from(*v) * w;
        }
    }
    let strongest = |skip: Option<usize>| {
        let far = |i: usize| skip.is_none_or(|s| (3..=9).contains(&((i + 12 - s) % 12)));
        (0..12).filter(|i| far(*i) && hues[*i].0 > 0.0).max_by(|a, b| hues[*a].0.total_cmp(&hues[*b].0))
    };
    let color = |i: usize| {
        let [r, g, b] = hues[i].1.map(|v| (v / hues[i].0) as u8);
        Color32::from_rgb(r, g, b)
    };
    // a speck of colour on a grey cover does not count
    let first = strongest(None).filter(|i| hues[*i].0 > rgba.len() as f32 / 4.0 * 0.01)?;
    Some([color(first), strongest(Some(first)).map_or_else(|| color(first), color)])
}

pub struct Theme {
    pub name: &'static str,
    /// bg, panel, card, border, text, muted, accent, ok, warn, danger
    c: [u32; 10],
}

/// Settings store the position in this list: only append.
#[rustfmt::skip]
pub const THEMES: [Theme; 8] = [
    Theme { name: "Preto e branco", c: [0x000000, 0x060606, 0x0E0E0E, 0x2A2A2A, 0xEDEDED, 0x8C8C8C, 0xFFFFFF, 0xBDBDBD, 0xFFFFFF, 0xFFFFFF] },
    Theme { name: "Grafite", c: [0x16181C, 0x1B1E23, 0x23272E, 0x363C46, 0xE6E9EE, 0x949CA8, 0x7FB2FF, 0x8FD3A8, 0xF2C46D, 0xFF8A80] },
    Theme { name: "Meia-noite", c: [0x0A0F1E, 0x0D1426, 0x131C33, 0x26345A, 0xE3EAFB, 0x8E9CC0, 0x6EA8FF, 0x7AD0C0, 0xF5C56B, 0xFF8595] },
    Theme { name: "Floresta", c: [0x0B120E, 0x0E1712, 0x14211A, 0x274034, 0xE2F0E7, 0x8DA898, 0x6FD08C, 0x9AD8B0, 0xEBCB6B, 0xFF8F7F] },
    Theme { name: "Vinho", c: [0x140A0E, 0x1A0D12, 0x25131A, 0x472532, 0xF6E6EA, 0xB5929C, 0xFF7A99, 0xE0A5B5, 0xF4C06A, 0xFF6B6B] },
    Theme { name: "Roxo", c: [0x100B1A, 0x150F22, 0x1E1630, 0x3A2C5A, 0xECE6FA, 0xA196BD, 0xB794FF, 0x9CC7F0, 0xF3C26E, 0xFF86A0] },
    Theme { name: "Terminal âmbar", c: [0x0C0900, 0x110D02, 0x1A1405, 0x3D2F0C, 0xFFD98A, 0xB08F4A, 0xFFB300, 0xD9B45A, 0xFFE08A, 0xFF8A5C] },
    Theme { name: "Claro", c: [0xE9ECF1, 0xF1F3F7, 0xFFFFFF, 0xCBD0D9, 0x1B1E24, 0x5C6470, 0x1F5FD0, 0x2F7D4F, 0x8A5200, 0xB3261E] },
];

/// Accent choices; `None` = the theme's own. Settings store the position: only append.
pub const ACCENTS: [(&str, Option<Color32>); 9] = [
    ("Do tema", None),
    ("Cinza claro", Some(rgb(0xC4C4C4))),
    ("Cinza", Some(rgb(0x8A8A8A))),
    ("Azul", Some(rgb(0x5B9DFF))),
    ("Verde", Some(rgb(0x4FCB7B))),
    ("Amarelo", Some(rgb(0xF5C542))),
    ("Laranja", Some(rgb(0xFF9447))),
    ("Rosa", Some(rgb(0xFF7AB8))),
    ("Lilás", Some(rgb(0xB28CFF))),
];

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub light: bool,
    /// the black and white theme: pictures are shown in grey too
    pub mono: bool,
    /// font, shapes, layout, background and secret
    pub look: Look,
}

impl Palette {
    pub fn new(s: &Settings) -> Self {
        Self::of(&s.theme_id(), s)
    }

    /// Theme with this id and the accent the user chose.
    pub fn of(id: &str, s: &Settings) -> Self {
        let mine = s.my_themes.iter().find(|t| t.id == id);
        let p = mine.map(Self::mine).or_else(|| ready(id).map(|t| t.pal)).unwrap_or(catalog()[0].pal);
        p.with_accent(ACCENTS.get(s.accent).and_then(|a| a.1).unwrap_or(p.accent))
    }

    /// A theme of the user: its colours, and the look of the theme it started from.
    pub fn mine(t: &MyTheme) -> Self {
        Self { look: crate::look::of(&t.base), ..Self::six(t.c) }
    }

    fn ten(c: [u32; 10], mono: bool) -> Self {
        let [bg, panel, card, border, text, muted, accent, ok, warn, danger] = c.map(rgb);
        let light = luminance(card) > 0.5;
        Self { bg, panel, card, border, text, muted, accent, ok, warn, danger, light, mono, look: crate::look::of("") }
            .with_accent(accent)
    }

    /// Fluxo Music colours. They were chosen for another layout, so each is adjusted only as far as needed to be read.
    pub fn six(c: [u32; 6]) -> Self {
        let [mut bg, mut card, text, muted, accent, second] = c.map(rgb);
        let ink = ink(card);
        let paper = if ink == Color32::BLACK { Color32::WHITE } else { Color32::BLACK };
        while contrast(ink, card) < 9.0 {
            card = mix(card, paper, 0.1);
        }
        while contrast(ink, bg) < 9.0 {
            bg = mix(bg, card, 0.15);
        }
        let panel = mix(bg, card, 0.5);
        let fit = |mut c: Color32, min: f32| {
            while [bg, panel, card].iter().any(|b| contrast(c, *b) < min) && c != ink {
                c = mix(c, ink, 0.08);
            }
            c
        };
        let light = ink == Color32::BLACK;
        let [good, warn, danger] =
            if light { [0x2F7D4F, 0x8A5200, 0xB3261E] } else { [0x8FD3A8, 0xF2C46D, 0xFF8A80] }.map(rgb);
        let text = fit(text, 7.0);
        // the second accent also means "all right", which red would contradict
        let red = second.r() > second.g().saturating_add(50) && second.r() > second.b().saturating_add(30);
        let ok = fit(if red { good } else { second }, 4.5);
        Self {
            bg,
            panel,
            card,
            border: mix(card, text, 0.18),
            text,
            muted: fit(muted, 4.5),
            accent: fit(accent, 3.0),
            ok,
            warn: fit(warn, 4.5),
            danger: fit(danger, 4.5),
            light,
            mono: false,
            look: crate::look::of(""),
        }
    }

    /// A pale accent on a light theme would vanish: pull it towards the text colour until it shows.
    pub fn with_accent(mut self, mut accent: Color32) -> Self {
        while contrast(accent, self.card) < 3.0 && accent != self.text {
            accent = mix(accent, self.text, 0.1);
        }
        self.accent = accent;
        self
    }

    /// Accents taken from the album cover.
    pub fn with_cover(self, [first, second]: [Color32; 2]) -> Self {
        let mut p = self.with_accent(first);
        p.ok = self.with_accent(second).accent;
        while contrast(p.ok, p.card) < 4.5 && p.ok != p.text {
            p.ok = mix(p.ok, p.text, 0.1);
        }
        p.mono = false;
        p
    }

    /// What makes these colours hard to read as they were typed.
    pub fn warnings(c: [u32; 6]) -> Vec<&'static str> {
        let [_, panel, text, muted, accent, _] = c.map(rgb);
        [
            (text, 4.5, tr!("o texto fica difícil de ler", "the text is hard to read")),
            (muted, 3.0, tr!("o texto fraco quase some", "the faint text almost disappears")),
            (accent, 3.0, tr!("o destaque aparece pouco", "the accent barely shows")),
        ]
        .into_iter()
        .filter(|(c, min, _)| contrast(*c, panel) < *min)
        .map(|w| w.2)
        .collect()
    }

    /// `card` moved towards the text colour: `by` 0..=255.
    pub fn shade(&self, by: u8) -> Color32 {
        mix(self.card, self.text, f32::from(by) / 255.0)
    }

    /// normal -> warning -> danger colour at 60 / 85 %.
    pub fn gauge(&self, pct: f32) -> Color32 {
        if pct >= 85.0 {
            self.danger
        } else if pct >= 60.0 {
            self.warn
        } else {
            self.ok
        }
    }
}

/// Black or white, whichever reads better on `c`.
pub fn ink(c: Color32) -> Color32 {
    if luminance(c) > 0.18 { Color32::BLACK } else { Color32::WHITE }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    // always moves at least one step, so a loop towards `b` ends
    let f = |a: u8, b: u8| {
        let d = (f32::from(b) - f32::from(a)) * t;
        (f32::from(a) + if d < 0.0 { d.floor() } else { d.ceil() }) as u8
    };
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// WCAG relative luminance, 0..1.
fn luminance(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// WCAG contrast ratio, 1..21.
fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn apply(ctx: &egui::Context, p: &Palette) {
    crate::look::use_font(ctx, p.look.font);
    let mut v = if p.light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.bg;
    v.faint_bg_color = p.card;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(p.look.radius.min(14));
    v.menu_corner_radius = CornerRadius::same(p.look.radius.min(10));
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    let r = CornerRadius::same(p.look.radius.min(12) * 7 / 10);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.card;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = p.shade(39); // also the slider rail: must be visible on a card
    w.inactive.weak_bg_fill = p.shade(11);
    w.inactive.bg_stroke = Stroke::new(1.0, p.border);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = p.shade(25);
    w.hovered.weak_bg_fill = p.shade(25);
    w.hovered.bg_stroke = Stroke::new(1.0, p.accent.gamma_multiply(0.7));
    w.hovered.corner_radius = r;
    w.active.bg_fill = p.accent.gamma_multiply(0.45);
    w.active.weak_bg_fill = p.accent.gamma_multiply(0.45);
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.corner_radius = r;
    w.open.corner_radius = r;
    ctx.set_visuals(v);

    ctx.global_style_mut(|st| {
        st.spacing.item_spacing = vec2(10.0, 8.0);
        st.spacing.button_padding = vec2(10.0, 5.0);
        st.spacing.interact_size.y = 24.0;
        st.text_styles = [
            (TextStyle::Heading, FontId::new(22.0, semibold())),
            (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.5, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
    });
}

/// Titles and card captions.
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Large numerals (Segoe digits all have the same width, so clocks do not jitter).
pub fn light() -> FontFamily {
    FontFamily::Name("light".into())
}

/// Card in the shape of the theme. Returns whatever the closure returns.
pub fn card<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    crate::look::card(ui, p, add)
}

/// Card with a title on top.
pub fn titled_card<R>(ui: &mut Ui, p: &Palette, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    card(ui, p, |ui| {
        crate::look::title(ui, p, title);
        add(ui)
    })
}

pub fn caption(ui: &mut Ui, p: &Palette, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).small().color(p.muted));
}

pub fn big(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text.into()).size(size).color(color).family(light())
}

/// Horizontal progress bar (frac 0..1).
pub fn hbar(ui: &mut Ui, p: &Palette, frac: f32, color: Color32, height: f32) {
    let w = ui.available_width().max(10.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let r = CornerRadius::same(if p.look.radius < 3 { 0 } else { (height / 2.0) as u8 });
    ui.painter().rect_filled(rect, r, p.bg);
    let f = if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 };
    if f > 0.0 {
        let fill = Rect::from_min_size(rect.min, vec2((rect.width() * f).max(height), height));
        ui.painter().rect_filled(fill, r, color);
    }
}

/// Column chart; each bar has its name below and its value on top, and the last one stands out.
pub fn bars(ui: &mut Ui, p: &Palette, items: &[(String, f32, String)]) {
    let max = items.iter().map(|x| x.1).fold(0.0, f32::max).max(1e-6);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 130.0), Sense::hover());
    let w = rect.width() / items.len().max(1) as f32;
    for (i, (name, value, text)) in items.iter().enumerate() {
        let x = rect.left() + w * (i as f32 + 0.5);
        let (top, base) = (rect.top() + 18.0, rect.bottom() - 18.0);
        let y = base - (base - top) * value / max;
        let half = (w * 0.3).min(34.0);
        let bar = Rect::from_min_max(Pos2::new(x - half, y), Pos2::new(x + half, base));
        let col = if i + 1 == items.len() { p.accent } else { p.accent.gamma_multiply(0.5) };
        ui.painter().rect_filled(bar, 3, col);
        let font = egui::FontId::proportional(11.5);
        ui.painter().text(Pos2::new(x, y - 2.0), egui::Align2::CENTER_BOTTOM, text, font.clone(), p.text);
        ui.painter().text(Pos2::new(x, rect.bottom()), egui::Align2::CENTER_BOTTOM, name, font, p.muted);
    }
}

/// Filled sparkline. `max` fixes the top of the scale (e.g. 100 for percentages).
pub fn sparkline(ui: &mut Ui, p: &Palette, data: &VecDeque<f32>, size: Vec2, color: Color32, max: Option<f32>) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(6), p.bg);
    if data.len() < 2 {
        return;
    }
    let top = max.unwrap_or_else(|| data.iter().copied().fold(1.0f32, f32::max) * 1.15).max(1e-6);
    let n = data.len();
    let pts: Vec<Pos2> = data
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = rect.left() + rect.width() * i as f32 / (n - 1) as f32;
            let f = if v.is_finite() { (v / top).clamp(0.0, 1.0) } else { 0.0 };
            Pos2::new(x, rect.bottom() - 2.0 - (rect.height() - 4.0) * f)
        })
        .collect();
    let mut mesh = Mesh::default();
    let fill = color.gamma_multiply(0.18);
    for pt in &pts {
        mesh.colored_vertex(*pt, fill);
        mesh.colored_vertex(Pos2::new(pt.x, rect.bottom()), Color32::TRANSPARENT);
    }
    for i in 0..(n as u32 - 1) {
        let k = i * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::line(pts, Stroke::new(1.6, color)));
}

/// "1234567" -> "1.234.567"
pub fn thousands(digits: &str) -> String {
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(if crate::lang::english() { ',' } else { '.' });
        }
        out.push(c);
    }
    out
}

pub fn fmt_bytes(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{v:.1} {}", U[i]) }
}

pub fn fmt_rate(bps: f64) -> String {
    format!("{}/s", fmt_bytes(if bps.is_finite() && bps > 0.0 { bps as u64 } else { 0 }))
}

pub fn fmt_uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    if d > 0 { format!("{d}d {h:02}h {m:02}m") } else { format!("{h}h {m:02}m") }
}

/// "terça, 22/12/2026"
pub fn fmt_date(d: &chrono::DateTime<chrono::Local>) -> String {
    if crate::lang::english() {
        return d.format("%A, %B %-d, %Y").to_string();
    }
    let dia = ["segunda", "terça", "quarta", "quinta", "sexta", "sábado", "domingo"]
        [chrono::Datelike::weekday(d).num_days_from_monday() as usize];
    format!("{dia}, {}", d.format(tr!("%d/%m/%Y", "%b %-d, %Y")))
}

pub fn fmt_clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// Map a value in [-1, 1] to a grey level: -1 near black, 0 mid grey, +1 near white.
pub fn diverging(v: f64) -> Color32 {
    let t = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
    Color32::from_gray(((0.10 + 0.85 * (t + 1.0) / 2.0) * 255.0).round() as u8)
}

/// Icons drawn with the painter (egui's bundled fonts lack most symbol glyphs).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Home,
    Chart,
    Neuron,
    Clock,
    Note,
    Gear,
    Cloud,
    Calendar,
    Disk,
    Tools,
    Up,
    Down,
    Trash,
    Min,
    Max,
    Restore,
    Close,
    Play,
    Chip,
    Mouse,
    Trend,
    News,
    Hourglass,
    Blocks,
    Coin,
    Star,
    Eye,
    Search,
    Net,
    Terminal,
}

/// Draw `icon` centred on `c`, fitting a square of half-size `r`.
pub fn draw_icon(p: &egui::Painter, c: Pos2, r: f32, icon: Icon, col: Color32) {
    let s = Stroke::new((r * 0.16).max(1.2), col);
    let pt = |x: f32, y: f32| c + vec2(x * r, y * r);
    let line = |a: Pos2, b: Pos2| p.line_segment([a, b], s);
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pt(x0, y0), pt(x1, y1));
    match icon {
        Icon::Home => {
            p.add(Shape::line(vec![pt(-1.0, -0.1), pt(0.0, -0.95), pt(1.0, -0.1)], s));
            p.add(Shape::line(vec![pt(-0.7, -0.3), pt(-0.7, 0.85), pt(0.7, 0.85), pt(0.7, -0.3)], s));
        }
        Icon::Chart => {
            for (x, top) in [(-0.8, 0.1), (-0.25, -0.5), (0.3, -0.9)] {
                p.rect_filled(rect(x, top, x + 0.45, 0.9), 0, col);
            }
        }
        Icon::Neuron => {
            let (a, b, d) = (pt(-0.75, -0.55), pt(-0.75, 0.55), pt(0.75, 0.0));
            line(a, d);
            line(b, d);
            for n in [a, b, d] {
                p.circle_filled(n, r * 0.28, col);
            }
        }
        Icon::Clock => {
            p.circle_stroke(c, r * 0.95, s);
            line(c, pt(0.0, -0.6));
            line(c, pt(0.45, 0.2));
        }
        Icon::Note => {
            p.rect_stroke(rect(-0.75, -0.9, 0.75, 0.9), 1, s, egui::StrokeKind::Inside);
            for y in [-0.4, 0.0, 0.4] {
                line(pt(-0.4, y), pt(0.4, y));
            }
        }
        Icon::Gear => {
            p.circle_stroke(c, r * 0.5, s);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let d = vec2(a.cos(), a.sin()) * r;
                line(c + d * 0.72, c + d * 1.0);
            }
        }
        Icon::Cloud => crate::tabs::weather::draw_weather(p, c, r, crate::weather::Kind::Cloud, col, col),
        Icon::Calendar => {
            p.rect_stroke(rect(-0.85, -0.7, 0.85, 0.9), 1, s, egui::StrokeKind::Inside);
            line(pt(-0.85, -0.2), pt(0.85, -0.2));
            line(pt(-0.4, -0.95), pt(-0.4, -0.5));
            line(pt(0.4, -0.95), pt(0.4, -0.5));
        }
        Icon::Disk => {
            p.circle_stroke(c, r * 0.95, s);
            p.circle_filled(c, r * 0.22, col);
            line(pt(0.25, -0.1), pt(0.8, -0.55));
        }
        Icon::Tools => {
            line(pt(-0.8, 0.8), pt(0.5, -0.5));
            p.circle_stroke(pt(0.5, -0.5), r * 0.4, s);
        }
        Icon::Up => {
            p.add(Shape::convex_polygon(vec![pt(0.0, -0.6), pt(0.7, 0.5), pt(-0.7, 0.5)], col, Stroke::NONE));
        }
        Icon::Down => {
            p.add(Shape::convex_polygon(vec![pt(0.0, 0.6), pt(0.7, -0.5), pt(-0.7, -0.5)], col, Stroke::NONE));
        }
        Icon::Trash => {
            line(pt(-0.8, -0.6), pt(0.8, -0.6));
            line(pt(-0.25, -0.6), pt(-0.25, -0.9));
            line(pt(0.25, -0.6), pt(0.25, -0.9));
            line(pt(-0.25, -0.9), pt(0.25, -0.9));
            p.add(Shape::line(vec![pt(-0.6, -0.6), pt(-0.5, 0.9), pt(0.5, 0.9), pt(0.6, -0.6)], s));
        }
        Icon::Min => {
            line(pt(-0.8, 0.5), pt(0.8, 0.5));
        }
        Icon::Max => {
            p.rect_stroke(rect(-0.8, -0.8, 0.8, 0.8), 0, s, egui::StrokeKind::Inside);
        }
        Icon::Restore => {
            p.rect_stroke(rect(-0.8, -0.4, 0.4, 0.8), 0, s, egui::StrokeKind::Inside);
            p.add(Shape::line(vec![pt(-0.4, -0.4), pt(-0.4, -0.8), pt(0.8, -0.8), pt(0.8, 0.4), pt(0.4, 0.4)], s));
        }
        Icon::Close => {
            line(pt(-0.8, -0.8), pt(0.8, 0.8));
            line(pt(-0.8, 0.8), pt(0.8, -0.8));
        }
        Icon::Play => {
            p.add(Shape::convex_polygon(vec![pt(-0.55, -0.8), pt(0.8, 0.0), pt(-0.55, 0.8)], col, Stroke::NONE));
        }
        Icon::Trend => {
            p.add(Shape::line(vec![pt(-0.95, 0.6), pt(-0.3, -0.1), pt(0.15, 0.3), pt(0.95, -0.6)], s));
            p.add(Shape::line(vec![pt(0.4, -0.6), pt(0.95, -0.6), pt(0.95, -0.05)], s));
        }
        Icon::News => {
            p.rect_stroke(rect(-0.95, -0.8, 0.95, 0.8), 1, s, egui::StrokeKind::Inside);
            p.rect_filled(rect(-0.6, -0.4, -0.05, 0.15), 0, col);
            line(pt(0.2, -0.35), pt(0.6, -0.35));
            line(pt(0.2, 0.05), pt(0.6, 0.05));
            line(pt(-0.6, 0.45), pt(0.6, 0.45));
        }
        Icon::Hourglass => {
            for y in [-0.9, 0.9] {
                line(pt(-0.7, y), pt(0.7, y));
                p.add(Shape::line(vec![pt(-0.5, y), pt(0.0, 0.0), pt(0.5, y)], s));
            }
        }
        Icon::Blocks => {
            p.rect_stroke(rect(-0.4, -0.95, 0.4, -0.1), 0, s, egui::StrokeKind::Inside);
            p.rect_stroke(rect(-0.95, 0.05, -0.1, 0.9), 0, s, egui::StrokeKind::Inside);
            p.rect_stroke(rect(0.1, 0.05, 0.95, 0.9), 0, s, egui::StrokeKind::Inside);
        }
        Icon::Star => {
            let pts = (0..10)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
                    let d = if i % 2 == 0 { 1.0 } else { 0.42 };
                    pt(a.cos() * d, a.sin() * d)
                })
                .collect();
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Eye => {
            p.add(Shape::closed_line(
                vec![pt(-1.0, 0.0), pt(-0.5, -0.5), pt(0.5, -0.5), pt(1.0, 0.0), pt(0.5, 0.5), pt(-0.5, 0.5)],
                s,
            ));
            p.circle_filled(c, r * 0.28, col);
        }
        Icon::Search => {
            p.circle_stroke(pt(-0.2, -0.2), r * 0.6, s);
            line(pt(0.25, 0.25), pt(0.85, 0.85));
        }
        Icon::Coin => {
            p.circle_stroke(c, r * 0.95, s);
            line(pt(0.0, -0.7), pt(0.0, 0.7));
            p.add(Shape::line(
                vec![pt(0.38, -0.4), pt(-0.35, -0.4), pt(-0.35, 0.0), pt(0.35, 0.0), pt(0.35, 0.4), pt(-0.38, 0.4)],
                s,
            ));
        }
        Icon::Mouse => {
            p.rect_stroke(rect(-0.5, -0.95, 0.5, 0.95), 5, s, egui::StrokeKind::Inside);
            line(pt(0.0, -0.95), pt(0.0, -0.2));
            line(pt(-0.5, -0.2), pt(0.5, -0.2));
        }
        Icon::Chip => {
            p.rect_stroke(rect(-0.55, -0.55, 0.55, 0.55), 1, s, egui::StrokeKind::Inside);
            for k in [-0.3, 0.3] {
                line(pt(k, -0.55), pt(k, -0.95));
                line(pt(k, 0.55), pt(k, 0.95));
                line(pt(-0.55, k), pt(-0.95, k));
                line(pt(0.55, k), pt(0.95, k));
            }
        }
        Icon::Net => {
            p.circle_filled(c, r * 0.16, col);
            for (x, y) in [(-0.8, -0.6), (0.8, -0.6), (0.0, 0.85)] {
                let o = pt(x, y);
                line(c, o);
                p.circle_filled(o, r * 0.18, col);
            }
        }
        Icon::Terminal => {
            // a terminal screen with a ">" prompt and a cursor underline
            p.add(Shape::line(vec![pt(-0.9, -0.7), pt(0.9, -0.7), pt(0.9, 0.7), pt(-0.9, 0.7), pt(-0.9, -0.7)], s));
            p.add(Shape::line(vec![pt(-0.5, -0.15), pt(-0.2, 0.1), pt(-0.5, 0.35)], s));
            line(pt(0.05, 0.4), pt(0.5, 0.4));
        }
    }
}

/// Small square icon button (list-row actions).
pub fn icon_button(ui: &mut Ui, p: &Palette, icon: Icon, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), if enabled { Sense::click() } else { Sense::hover() });
    if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, 4, p.card);
    }
    let col = if !enabled {
        p.border
    } else if resp.hovered() {
        p.text
    } else {
        p.muted
    };
    draw_icon(ui.painter(), rect.center(), 6.0, icon, col);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every theme with every accent must stay readable.
    #[test]
    fn themes_are_readable() {
        for (theme, t) in THEMES.iter().enumerate() {
            for (accent, a) in ACCENTS.iter().enumerate() {
                let p = Palette::new(&Settings { theme, accent, ..Settings::default() });
                for bg in [p.bg, p.panel, p.card] {
                    for (what, c, min) in [
                        ("text", p.text, 7.0),
                        ("muted", p.muted, 4.5),
                        ("ok", p.ok, 4.0),
                        ("warn", p.warn, 4.5),
                        ("danger", p.danger, 4.5),
                        ("accent", p.accent, 2.4),
                    ] {
                        let r = contrast(c, bg);
                        assert!(r >= min, "{} + {}: {what} on {bg:?} is {r:.1}", t.name, a.0);
                    }
                }
                assert!(contrast(ink(p.accent), p.accent) >= 4.5);
            }
        }
    }

    #[test]
    fn fluxo_themes_are_readable() {
        assert_eq!(catalog().len(), THEMES.len() + 252);
        for t in catalog().iter().filter(|t| t.six.is_some()) {
            for accent in 0..ACCENTS.len() {
                let p = Palette::of(&t.id, &Settings { accent, ..Settings::default() });
                for bg in [p.bg, p.panel, p.card] {
                    for (what, c, min) in
                        [("text", p.text, 6.9), ("muted", p.muted, 4.4), ("ok", p.ok, 4.4), ("danger", p.danger, 4.4)]
                    {
                        let r = contrast(c, bg);
                        assert!(r >= min, "{}: {what} on {bg:?} is {r:.1}", t.id);
                    }
                }
                assert!(contrast(p.accent, p.card) >= 3.0, "{}", t.id);
            }
        }
    }

    #[test]
    fn colors_from_a_cover() {
        let px = |c: [u8; 3], n: usize| [c[0], c[1], c[2], 255].repeat(n);
        let cover = [px([200, 30, 30], 60), px([20, 60, 220], 30), px([128, 128, 128], 200)].concat();
        let [a, b] = cover_colors(&cover).expect("colours");
        assert!(a.r() > 150 && b.b() > 150);
        assert!(cover_colors(&px([90, 90, 90], 50)).is_none() && cover_colors(&[]).is_none());
    }

    #[test]
    fn default_theme_is_black_and_white() {
        let p = Palette::new(&Settings::default());
        for c in [p.bg, p.panel, p.card, p.border, p.text, p.muted, p.accent, p.ok, p.warn, p.danger] {
            assert!(c.r() == c.g() && c.g() == c.b());
        }
        assert!(p.mono && !p.light);
        let bad = Palette::new(&Settings { theme: 999, accent: 999, ..Settings::default() });
        assert_eq!(bad.bg, p.bg);
    }
}
