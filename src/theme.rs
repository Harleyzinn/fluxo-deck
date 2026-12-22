//! Dark theme, palette and small shared widgets (cards, bars, sparklines, formatters).

use crate::store::Settings;
use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Pos2, Rect, RichText, Sense, Shape, Stroke,
    TextStyle, Ui, Vec2, epaint::Mesh, vec2,
};
use std::collections::VecDeque;

/// Negative / positive weights and series: grey vs white (the whole UI is black and white).
pub const NEG: Color32 = Color32::from_rgb(0x8A, 0x8A, 0x8A);
pub const POS: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);

pub const ACCENTS: [(&str, Color32); 3] = [
    ("Branco", Color32::from_rgb(0xFF, 0xFF, 0xFF)),
    ("Cinza claro", Color32::from_rgb(0xC4, 0xC4, 0xC4)),
    ("Cinza", Color32::from_rgb(0x8A, 0x8A, 0x8A)),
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
}

impl Palette {
    pub fn new(s: &Settings) -> Self {
        let accent = ACCENTS.get(s.accent).map_or(ACCENTS[0].1, |a| a.1);
        Self {
            bg: rgb(0x000000),
            panel: rgb(0x060606),
            card: rgb(0x0E0E0E),
            border: rgb(0x2A2A2A),
            text: rgb(0xEDEDED),
            muted: rgb(0x8C8C8C),
            accent,
            ok: rgb(0xBDBDBD),
            warn: rgb(0xFFFFFF),
            danger: rgb(0xFFFFFF),
        }
    }

    /// grey -> light grey -> white at 60 / 85 %.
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

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn apply(ctx: &egui::Context, s: &Settings) {
    let p = Palette::new(s);
    let mut v = egui::Visuals::dark();
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.bg;
    v.faint_bg_color = p.card;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    let r = CornerRadius::same(7);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.card;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = lighten(p.card, 34); // also the slider rail: must be visible on a card
    w.inactive.weak_bg_fill = lighten(p.card, 10);
    w.inactive.bg_stroke = Stroke::new(1.0, p.border);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = lighten(p.card, 22);
    w.hovered.weak_bg_fill = lighten(p.card, 22);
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

/// Use Segoe UI (shipped with Windows) as the main font; egui's built-in fonts stay as fallback
/// for glyphs it lacks. Nothing is bundled, so a missing file just keeps the default look.
pub fn install_fonts(ctx: &egui::Context) {
    let dir =
        std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    let mut fonts = egui::FontDefinitions::default();
    let mut load = |name: &str, file: &str| match std::fs::read(dir.join(file)) {
        Ok(b) => {
            fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(b)));
            true
        }
        Err(_) => false,
    };
    let (regular, semi, thin) =
        (load("segoe", "segoeui.ttf"), load("segoe-semi", "seguisb.ttf"), load("segoe-light", "segoeuisl.ttf"));
    let (sym, mono) = (load("segoe-sym", "seguisym.ttf"), load("cascadia", "CascadiaMono.ttf"));
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if regular {
        prop.insert(0, "segoe".into());
    }
    if sym {
        prop.push("segoe-sym".into());
    }
    // egui panics on an unknown family, so both names are always bound, even with the files missing
    let base = prop.clone();
    for (family, file, found) in [(semibold(), "segoe-semi", semi), (light(), "segoe-light", thin)] {
        let mut list = base.clone();
        if found {
            list.insert(0, file.into());
        }
        fonts.families.insert(family, list);
    }
    if mono {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "cascadia".into());
    }
    ctx.set_fonts(fonts);
}

fn lighten(c: Color32, by: u8) -> Color32 {
    Color32::from_rgb(c.r().saturating_add(by), c.g().saturating_add(by), c.b().saturating_add(by))
}

/// Rounded card. Returns whatever the closure returns.
pub fn card<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(10)
        .inner_margin(Margin::same(14))
        .show(ui, add)
        .inner
}

/// Card with a small muted caption on top.
pub fn titled_card<R>(ui: &mut Ui, p: &Palette, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    card(ui, p, |ui| {
        ui.label(RichText::new(title.to_uppercase()).small().family(semibold()).color(p.muted));
        ui.add_space(2.0);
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
    let r = CornerRadius::same((height / 2.0) as u8);
    ui.painter().rect_filled(rect, r, p.bg);
    let f = if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 };
    if f > 0.0 {
        let fill = Rect::from_min_size(rect.min, vec2((rect.width() * f).max(height), height));
        ui.painter().rect_filled(fill, r, color);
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
    let dia = ["segunda", "terça", "quarta", "quinta", "sexta", "sábado", "domingo"]
        [chrono::Datelike::weekday(d).num_days_from_monday() as usize];
    format!("{dia}, {}", d.format("%d/%m/%Y"))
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
