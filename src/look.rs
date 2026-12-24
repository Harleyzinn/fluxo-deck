//! What a theme changes besides colours: font, shapes, menu, Home layout, animated background and its secret.
//! One line per theme in looks.tsv; a test checks every word in it.

use crate::theme::Palette;
use eframe::egui::{
    self, Color32, FontFamily, Frame, Margin, Painter, Pos2, Rect, RichText, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub font: &'static str,
    pub radius: u8,
    pub card: &'static str,
    pub title: &'static str,
    /// entries of the menu
    pub item: &'static str,
    pub home: &'static str,
    /// where the status bar goes
    pub dock: &'static str,
    /// animated background, see `scene`
    pub fx: &'static str,
    /// what the secret throws on the screen: a character or the name of a scene
    pub egg: &'static str,
    /// its message, in Portuguese and English
    pub nod: [&'static str; 2],
}

fn sheet() -> &'static [(&'static str, Look)] {
    static ALL: OnceLock<Vec<(&str, Look)>> = OnceLock::new();
    ALL.get_or_init(|| include_str!("looks.tsv").lines().filter_map(read).collect())
}

fn read(line: &'static str) -> Option<(&'static str, Look)> {
    let [id, font, radius, card, title, item, home, dock, fx, egg, pt, en] =
        line.split('\t').collect::<Vec<_>>().try_into().ok()?;
    Some((id, Look { font, radius: radius.parse().ok()?, card, title, item, home, dock, fx, egg, nod: [pt, en] }))
}

/// Look of a built-in theme; the first one, plain, for anything else.
pub fn of(id: &str) -> Look {
    let all = sheet();
    all.iter().find(|l| l.0 == id).unwrap_or(&all[0]).1
}

type Font = (&'static [u8], &'static [u8], f32);

/// (regular, bold, scale). The scale evens out how large each one looks.
fn bundled(name: &str) -> Option<Font> {
    macro_rules! ttf {
        ($f:literal) => {
            include_bytes!(concat!("../assets/fonts/", $f, ".ttf"))
        };
    }
    Some(match name {
        "outfit" => (ttf!("outfit-400"), ttf!("outfit-700"), 1.0),
        "chakra" => (ttf!("chakra-petch-400"), ttf!("chakra-petch-700"), 1.0),
        "cinzel" => (ttf!("cinzel-400"), ttf!("cinzel-700"), 0.9),
        "mono" => (ttf!("space-mono-400"), ttf!("space-mono-700"), 0.88),
        "code" => (ttf!("fira-code-400"), ttf!("fira-code-400"), 0.9),
        "pixel" => (ttf!("press-start-2p-400"), ttf!("press-start-2p-400"), 0.6),
        "crt" => (ttf!("vt323-400"), ttf!("vt323-400"), 1.2),
        _ => return None,
    })
}

/// Fonts that come with Windows; one that is missing just leaves Segoe UI.
fn system(name: &str) -> Option<(&'static str, &'static str, f32)> {
    Some(match name {
        "georgia" => ("georgia.ttf", "georgiab.ttf", 0.96),
        "impact" => ("impact.ttf", "impact.ttf", 1.0),
        "comic" => ("comic.ttf", "comicbd.ttf", 0.95),
        "tahoma" => ("tahoma.ttf", "tahomabd.ttf", 0.96),
        "ink" => ("Inkfree.ttf", "Inkfree.ttf", 1.1),
        _ => return None,
    })
}

fn fonts_dir() -> PathBuf {
    std::env::var_os("WINDIR").map_or_else(|| "C:\\Windows".into(), PathBuf::from).join("Fonts")
}

/// Press Start 2P has no space between lines, and shrunk to our size they would overlap. Rewrites its ascent and
/// descent so a line is twice as tall, with the letters in the middle.
fn with_line_space(mut ttf: Vec<u8>) -> Vec<u8> {
    let n = usize::from(u16::from_be_bytes([ttf[4], ttf[5]]));
    let table = |tag: &[u8], ttf: &[u8]| {
        let entry = ttf[12..].chunks(16).take(n).find(|e| e[..4] == *tag)?;
        Some(u32::from_be_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize)
    };
    let Some(head) = table(b"head", &ttf) else { return ttf };
    let em = f32::from(u16::from_be_bytes([ttf[head + 18], ttf[head + 19]]));
    // both tables say it, and the font decides which one counts
    for at in [table(b"hhea", &ttf).map(|t| t + 4), table(b"OS/2", &ttf).map(|t| t + 68)].into_iter().flatten() {
        ttf[at..at + 2].copy_from_slice(&((em * 1.46) as i16).to_be_bytes());
        ttf[at + 2..at + 4].copy_from_slice(&((em * -0.58) as i16).to_be_bytes());
    }
    ttf
}

/// The theme's font first, then Segoe UI (shipped with Windows), then egui's own for the glyphs both lack.
fn definitions(name: &str) -> egui::FontDefinitions {
    let dir = fonts_dir();
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |name: &str, bytes: Option<Vec<u8>>, scale: f32| {
        let Some(b) = bytes else { return false };
        let tweak = egui::FontTweak { scale, ..Default::default() };
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(b).tweak(tweak)));
        true
    };
    let read = |file: &str| std::fs::read(dir.join(file)).ok();
    let (regular, semi, thin) = (
        add("segoe", read("segoeui.ttf"), 1.0),
        add("segoe-semi", read("seguisb.ttf"), 1.0),
        add("segoe-light", read("segoeuisl.ttf"), 1.0),
    );
    let (sym, mono) = (add("segoe-sym", read("seguisym.ttf"), 1.0), add("cascadia", read("CascadiaMono.ttf"), 1.0));
    let themed = match (bundled(name), system(name)) {
        (Some((r, _, s)), _) if name == "pixel" => {
            let ttf = with_line_space(r.to_vec());
            add("theme", Some(ttf.clone()), s) && add("theme-bold", Some(ttf), s)
        }
        (Some((r, b, s)), _) => add("theme", Some(r.to_vec()), s) && add("theme-bold", Some(b.to_vec()), s),
        (_, Some((r, b, s))) => add("theme", read(r), s) && add("theme-bold", read(b), s),
        _ => false,
    };
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if regular {
        prop.insert(0, "segoe".into());
    }
    if sym {
        prop.push("segoe-sym".into());
    }
    // egui panics on an unknown family, so both names are always bound, even with the files missing
    let base = prop.clone();
    if themed {
        prop.insert(0, "theme".into());
    }
    let families = [
        (crate::theme::semibold(), "segoe-semi", semi, "theme-bold"),
        (crate::theme::light(), "segoe-light", thin, "theme"),
    ];
    for (family, file, found, own) in families {
        let mut list = base.clone();
        if found {
            list.insert(0, file.into());
        }
        if themed {
            list.insert(0, own.into());
        }
        fonts.families.insert(family, list);
    }
    if mono {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "cascadia".into());
    }
    fonts
}

/// Loading fonts redraws every glyph, so only when the theme really brings another one.
pub fn use_font(ctx: &egui::Context, name: &'static str) {
    let id = egui::Id::unique("look_font");
    if ctx.data(|d| d.get_temp::<&'static str>(id)) != Some(name) {
        ctx.data_mut(|d| d.insert_temp(id, name));
        ctx.set_fonts(definitions(name));
    }
}

/// Card in the shape of the theme. Returns whatever the closure returns.
pub fn card<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (style, r) = (p.look.card, p.look.radius);
    let under = ui.painter().add(Shape::Noop);
    let fill = match (p.look.fx, style) {
        ("none", _) => p.card,
        (_, "glass") => p.card.gamma_multiply(0.72),
        _ => p.card.gamma_multiply(0.9),
    };
    let (fill, line) = match style {
        "cut" => (Color32::TRANSPARENT, Stroke::NONE),
        "flat" | "line" | "bracket" => (fill, Stroke::NONE),
        "hard" => (p.card, Stroke::new(2.0, p.border)),
        "glass" => (fill, Stroke::new(1.0, p.text.gamma_multiply(0.22))),
        _ => (fill, Stroke::new(1.0, p.border)),
    };
    let out = Frame::new().fill(fill).stroke(line).corner_radius(r).inner_margin(Margin::same(14)).show(ui, |ui| {
        // stacked cards share the same width, whatever is inside
        let w = ui.available_width();
        if ui.layout().main_dir().is_vertical() && w.is_finite() {
            ui.set_min_width(w);
        }
        add(ui)
    });
    let c = out.response.rect;
    let pt = ui.painter();
    match style {
        "cut" => {
            let k = 14.0;
            let edge = [
                c.min,
                pos2(c.max.x - k, c.min.y),
                pos2(c.max.x, c.min.y + k),
                c.max,
                pos2(c.min.x + k, c.max.y),
                pos2(c.min.x, c.max.y - k),
            ];
            pt.set(under, Shape::convex_polygon(edge.to_vec(), p.card, Stroke::new(1.0, p.border)));
            pt.line_segment([edge[1], edge[2]], Stroke::new(2.0, p.accent));
        }
        "hard" => pt.set(under, Shape::rect_filled(c.translate(vec2(4.0, 4.0)), r, p.accent.gamma_multiply(0.55))),
        "line" => {
            pt.hline(c.x_range(), c.min.y + 1.0, Stroke::new(2.0, p.accent));
        }
        "side" => {
            let bar = Rect::from_min_size(c.min + vec2(0.0, f32::from(r)), vec2(3.0, c.height() - 2.0 * f32::from(r)));
            pt.rect_filled(bar, 1, p.accent);
        }
        "double" => {
            pt.rect_stroke(c.shrink(4.0), r.saturating_sub(4), Stroke::new(1.0, p.border), StrokeKind::Inside);
        }
        "bracket" => brackets(pt, c, 12.0, Stroke::new(1.5, p.accent)),
        "ticket" => {
            for x in [c.min.x, c.max.x] {
                pt.circle(pos2(x, c.min.y + 36.0), 6.0, p.bg, Stroke::new(1.0, p.border));
            }
        }
        _ => {}
    }
    out.inner
}

fn brackets(pt: &Painter, c: Rect, k: f32, s: Stroke) {
    for (at, x, y) in
        [(c.left_top(), k, k), (c.right_top(), -k, k), (c.left_bottom(), k, -k), (c.right_bottom(), -k, -k)]
    {
        pt.line(vec![at + vec2(x, 0.0), at, at + vec2(0.0, y)], s);
    }
}

pub fn title(ui: &mut Ui, p: &Palette, text: &str) {
    let caps = |t: String, col: Color32| RichText::new(t).small().family(crate::theme::semibold()).color(col);
    let up = text.to_uppercase();
    match p.look.title {
        "prompt" => drop(ui.label(caps(format!("> {}", text.to_lowercase()), p.accent))),
        "slash" => drop(ui.label(caps(format!("// {up}"), p.accent))),
        "big" => drop(ui.label(RichText::new(text).size(16.0).family(crate::theme::semibold()).color(p.text))),
        "center" => drop(ui.vertical_centered(|ui| ui.label(caps(format!("·  {up}  ·"), p.muted)))),
        "under" => {
            let r = ui.label(caps(up, p.muted)).rect;
            ui.painter().hline(r.min.x..=r.min.x + 26.0, r.max.y + 3.0, Stroke::new(2.0, p.accent));
            ui.add_space(4.0);
        }
        "strip" => {
            let under = ui.painter().add(Shape::Noop);
            let r = ui.label(caps(up, crate::theme::ink(p.accent))).rect;
            let w = ui.max_rect();
            let strip = Rect::from_min_max(pos2(w.min.x - 13.0, r.min.y - 13.0), pos2(w.max.x + 13.0, r.max.y + 5.0));
            let k = p.look.radius.saturating_sub(1);
            let round = egui::CornerRadius { nw: k, ne: k, sw: 0, se: 0 };
            ui.painter().set(under, Shape::rect_filled(strip, round, p.accent));
            ui.add_space(6.0);
        }
        _ => drop(ui.label(caps(up, p.muted))),
    }
    ui.add_space(2.0);
}

/// Background of a menu entry; returns the colour of its icon and name.
pub fn menu_item(pt: &Painter, p: &Palette, rect: Rect, sel: bool, hover: bool, number: usize) -> Color32 {
    let r = p.look.radius.min(9);
    let soft = if sel {
        p.accent.gamma_multiply(0.22)
    } else if hover {
        p.card
    } else {
        Color32::TRANSPARENT
    };
    let normal = if sel { p.text } else { p.muted };
    let solid = |pt: &Painter, shape: Shape| {
        pt.add(shape);
        if sel { crate::theme::ink(p.accent) } else { p.muted }
    };
    let strong = if sel { p.accent } else { soft };
    match p.look.item {
        "block" => solid(pt, Shape::rect_filled(rect, r, strong)),
        "slant" => {
            let k = 8.0;
            let edge = vec![rect.min + vec2(k, 0.0), rect.right_top(), rect.max - vec2(k, 0.0), rect.left_bottom()];
            solid(pt, Shape::convex_polygon(edge, strong, Stroke::NONE))
        }
        "under" => {
            let line = Stroke::new(2.0, if sel { p.accent } else { soft });
            pt.hline(rect.x_range().shrink(6.0), rect.max.y - 2.0, line);
            normal
        }
        "dot" => {
            if sel {
                pt.circle_filled(pos2(rect.max.x - 8.0, rect.center().y), 3.5, p.accent);
            }
            if hover { p.text } else { normal }
        }
        "bracket" => {
            if sel || hover {
                brackets(pt, rect.shrink(2.0), 6.0, Stroke::new(1.5, if sel { p.accent } else { p.border }));
            }
            normal
        }
        "box" => {
            let line = Stroke::new(1.0, if sel { p.accent } else { p.border });
            pt.rect(rect.shrink(1.0), r, soft, line, StrokeKind::Inside);
            normal
        }
        "num" => {
            pt.rect_filled(rect, r, soft);
            let font = egui::FontId::proportional(10.0);
            let at = rect.right_center() - vec2(6.0, 0.0);
            pt.text(at, egui::Align2::RIGHT_CENTER, format!("{number:02}"), font, p.accent);
            normal
        }
        _ => {
            pt.rect_filled(rect, r, soft);
            if sel {
                let bar = Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, rect.height() - 16.0));
                pt.rect_filled(bar, 2, p.accent);
            }
            normal
        }
    }
}

/// Text that shrinks until it fits: some fonts are much wider than others.
pub fn fit_text(pt: &Painter, at: Pos2, width: f32, text: &str, size: f32, col: Color32) {
    let lay = |size: f32| pt.layout_no_wrap(text.into(), egui::FontId::proportional(size), col);
    let mut g = lay(size);
    if g.size().x > width {
        g = lay((size * width / g.size().x).max(8.0));
    }
    pt.galley(at - vec2(0.0, g.size().y / 2.0), g, col);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_has_a_complete_look() {
        let known = |list: &str, word: &str| list.split(' ').any(|w| w == word);
        for t in crate::theme::catalog() {
            let l = sheet().iter().find(|l| l.0 == t.id).unwrap_or_else(|| panic!("{} has no look", t.id)).1;
            for (list, word) in [
                ("soft side glass double cut bracket flat line hard strip ticket", l.card),
                ("caps big center slash prompt under strip", l.title),
                ("pill block under slant bracket dot box num", l.item),
                ("columns wide stagger dense center", l.home),
                ("bottom float top", l.dock),
            ] {
                assert!(known(list, word), "{}: {word}", t.id);
            }
            assert!(l.font == "segoe" || bundled(l.font).is_some() || system(l.font).is_some(), "{}", l.font);
            assert!(l.nod.iter().all(|n| (4..=70).contains(&n.chars().count())), "{}: {:?}", t.id, l.nod);
        }
        assert_eq!(sheet().len(), crate::theme::catalog().len());
    }

    /// Every font loads, has the Portuguese letters, and the secrets' pictures exist.
    #[test]
    fn fonts_have_the_letters() {
        for font in "segoe outfit chakra cinzel mono code pixel crt georgia impact comic tahoma ink".split(' ') {
            let ctx = egui::Context::default();
            use_font(&ctx, font);
            let mut line = 0.0;
            let mut missing = String::new();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let id = egui::FontId::proportional(14.0);
                line = ui.fonts_mut(|f| f.row_height(&id));
                let eggs = sheet().iter().map(|l| l.1.egg).filter(|e| !crate::scene::SPECIAL.contains(e));
                let text: String = eggs.chain(["ãõçáéíóúâêôàÃÇÉ…·—°²“”→♪♥♦♣♠"]).collect();
                missing = ui.fonts_mut(|f| text.chars().filter(|c| !f.has_glyph(&id, *c)).collect());
            });
            out.textures_delta.clear();
            assert_eq!(missing, "", "{font}");
            assert!((13.0..22.0).contains(&line), "{font}: lines {line} apart");
        }
    }
}
