//! Animated backgrounds and the secret of each theme. Everything is a function of the clock and of the number of
//! the particle, so there is no state to keep and a hidden screen costs nothing.

use crate::theme::Palette;
use eframe::egui::{
    self, Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use std::f32::consts::TAU;

/// Slow enough to stay light all day long.
const FRAME: std::time::Duration = std::time::Duration::from_millis(50);
pub const EGG_SECS: f32 = 6.0;
/// Secrets with a scene of their own; any other one rains its character.
#[cfg(test)]
pub const SPECIAL: [&str; 7] = ["flood", "blue", "pac", "dark", "lines", "dash", "slash"];

/// 0..1, always the same for the same particle.
fn rnd(i: usize, salt: u32) -> f32 {
    let mut x = (i as u32).wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B);
    x = (x ^ (x >> 15)).wrapping_mul(0x2C1B_3C6D);
    x = (x ^ (x >> 12)).wrapping_mul(0x297A_2D39);
    (x ^ (x >> 15)) as f32 / u32::MAX as f32
}

struct Scene {
    p: Painter,
    r: Rect,
    t: f32,
    accent: Color32,
    second: Color32,
    text: Color32,
}

/// Many particles going the same way.
struct Flow {
    n: usize,
    speed: Vec2,
    /// side to side, in points
    sway: f32,
    size: (f32, f32),
    alpha: f32,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Dot,
    Ring,
    Streak,
    Petal,
    Square,
    Triangle,
    Bat,
    /// soft light of this many times the size
    Glow,
    Chars(&'static [&'static str]),
}

fn flow(fx: &str) -> Option<Flow> {
    use Kind::*;
    let f = |n, x, y, sway, size, alpha, kind| Some(Flow { n, speed: vec2(x, y), sway, size, alpha, kind });
    match fx {
        "rain" => f(90, -70.0, 640.0, 0.0, (10.0, 22.0), 0.35, Streak),
        "snow" => f(80, 8.0, 38.0, 18.0, (1.2, 3.4), 0.6, Dot),
        "embers" => f(55, 10.0, -52.0, 14.0, (1.0, 2.8), 0.8, Dot),
        "petals" => f(30, 26.0, 40.0, 26.0, (5.0, 9.0), 0.55, Petal),
        "leaves" => f(24, 46.0, 34.0, 22.0, (6.0, 11.0), 0.5, Petal),
        "bubbles" => f(32, 0.0, -34.0, 10.0, (3.0, 13.0), 0.45, Ring),
        "confetti" => f(50, 0.0, 70.0, 16.0, (4.0, 8.0), 0.6, Square),
        "dust" => f(45, 9.0, -5.0, 8.0, (0.8, 2.0), 0.5, Dot),
        "spores" => f(60, 5.0, -9.0, 20.0, (1.0, 2.6), 0.65, Dot),
        "sand" => f(90, 190.0, 8.0, 5.0, (6.0, 26.0), 0.28, Streak),
        "speed" => f(34, 900.0, 0.0, 0.0, (60.0, 220.0), 0.2, Streak),
        "blocks" => f(22, 0.0, 34.0, 0.0, (10.0, 24.0), 0.3, Square),
        "shapes" => f(18, 11.0, -7.0, 14.0, (12.0, 40.0), 0.22, Triangle),
        "shards" => f(30, -14.0, -30.0, 10.0, (8.0, 24.0), 0.3, Triangle),
        "bats" => f(12, 95.0, -8.0, 26.0, (8.0, 16.0), 0.5, Bat),
        "fog" => f(16, 14.0, 0.0, 20.0, (110.0, 230.0), 0.09, Glow),
        "clouds" => f(14, 12.0, 0.0, 6.0, (80.0, 190.0), 0.13, Glow),
        "steam" => f(16, 3.0, -26.0, 26.0, (30.0, 80.0), 0.1, Glow),
        "cells" => f(16, 5.0, 7.0, 24.0, (16.0, 46.0), 0.35, Ring),
        "hearts" => f(18, 0.0, -28.0, 14.0, (12.0, 26.0), 0.4, Chars(&["♥"])),
        "notes" => f(18, 12.0, -24.0, 16.0, (14.0, 26.0), 0.45, Chars(&["♪", "♫"])),
        "suits" => f(22, 0.0, 24.0, 14.0, (16.0, 34.0), 0.28, Chars(&["♠", "♥", "♣", "♦"])),
        "paws" => f(14, 8.0, -16.0, 8.0, (14.0, 26.0), 0.3, Chars(&["🐾"])),
        "runes" => f(26, 0.0, -14.0, 10.0, (14.0, 28.0), 0.35, Chars(&["Ж", "Ψ", "Ω", "Δ", "Ξ", "Φ", "Λ", "Θ"])),
        _ => None,
    }
}

impl Scene {
    fn color(&self, i: usize, alpha: f32) -> Color32 {
        [self.accent, self.second, self.accent, self.text][i % 4].gamma_multiply(alpha.clamp(0.0, 1.0))
    }

    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.r.min + vec2(x * self.r.width(), y * self.r.height())
    }

    /// Disc of light that fades out.
    fn glow(&self, c: Pos2, radius: f32, col: Color32) {
        let mut m = Mesh::default();
        m.colored_vertex(c, col);
        const N: u32 = 20;
        for i in 0..N {
            m.colored_vertex(c + Vec2::angled(i as f32 / N as f32 * TAU) * radius, Color32::TRANSPARENT);
            m.add_triangle(0, 1 + i, 1 + (i + 1) % N);
        }
        self.p.add(m);
    }

    #[expect(clippy::too_many_arguments)]
    fn particle(&self, kind: Kind, c: Pos2, size: f32, turn: f32, col: Color32, dir: Vec2, i: usize) {
        let around = |n: usize| -> Vec<Pos2> {
            (0..n).map(|k| c + Vec2::angled(turn + k as f32 / n as f32 * TAU) * size).collect()
        };
        match kind {
            Kind::Dot => drop(self.p.circle_filled(c, size, col)),
            Kind::Ring => drop(self.p.circle_stroke(c, size, Stroke::new(1.2, col))),
            Kind::Streak => drop(self.p.line_segment([c, c - dir.normalized() * size], Stroke::new(1.3, col))),
            Kind::Square => drop(self.p.add(Shape::convex_polygon(around(4), col, Stroke::NONE))),
            Kind::Triangle => {
                let n = 3 + i % 3 * usize::from(size > 26.0);
                self.p.add(Shape::closed_line(around(n), Stroke::new(1.5, col)));
            }
            Kind::Petal => {
                let (a, b) = (Vec2::angled(turn) * size, Vec2::angled(turn + TAU / 4.0) * size * 0.42);
                let edge =
                    vec![c - a, c - a * 0.3 + b, c + a * 0.5 + b * 0.8, c + a, c + a * 0.5 - b * 0.8, c - a * 0.3 - b];
                self.p.add(Shape::convex_polygon(edge, col, Stroke::NONE));
            }
            Kind::Bat => {
                let flap = (self.t * 9.0 + i as f32).sin() * size * 0.6;
                for s in [-1.0, 1.0] {
                    let wing = vec![c, c + vec2(s * size, -flap), c + vec2(s * size * 0.5, size * 0.35)];
                    self.p.add(Shape::convex_polygon(wing, col, Stroke::NONE));
                }
            }
            Kind::Glow => self.glow(c, size, col),
            Kind::Chars(set) => {
                self.p.text(c, Align2::CENTER_CENTER, set[i % set.len()], FontId::proportional(size.round()), col);
            }
        }
    }

    fn flow(&self, f: &Flow) {
        let pad = f.size.1 + f.sway;
        let area = self.r.size() + Vec2::splat(pad * 2.0);
        for i in 0..f.n {
            // near ones are larger and faster
            let near = rnd(i, 3);
            let v = f.speed * (0.6 + 0.8 * near);
            let phase = rnd(i, 4) * TAU;
            let x = (rnd(i, 1) * area.x + v.x * self.t).rem_euclid(area.x);
            let y = (rnd(i, 2) * area.y + v.y * self.t).rem_euclid(area.y);
            let sway = f.sway * (self.t * (0.4 + rnd(i, 5)) + phase).sin();
            let off = if v.x.abs() > v.y.abs() { vec2(0.0, sway) } else { vec2(sway, 0.0) };
            let c = self.r.min + vec2(x - pad, y - pad) + off;
            let flicker = 0.75 + 0.25 * (self.t * (1.0 + 2.0 * near) + phase).sin();
            let size = egui::lerp(f.size.0..=f.size.1, near);
            self.particle(f.kind, c, size, phase + self.t * (rnd(i, 6) - 0.5), self.color(i, f.alpha * flicker), v, i);
        }
    }

    /// Lines from the middle of the screen to the horizon, as in the 80s.
    fn synth(&self) {
        let (w, horizon) = (self.r.width(), self.at(0.5, 0.58));
        let sun = self.r.height() * 0.2;
        self.glow(horizon - vec2(0.0, sun * 0.4), sun * 1.9, self.second.gamma_multiply(0.22));
        let sky = self.p.with_clip_rect(Rect::from_min_max(self.r.min, pos2(self.r.max.x, horizon.y)));
        sky.circle_filled(horizon - vec2(0.0, sun * 0.35), sun, self.second.gamma_multiply(0.35));
        let line = Stroke::new(1.0, self.accent.gamma_multiply(0.38));
        let ground = self.p.with_clip_rect(Rect::from_min_max(pos2(self.r.min.x, horizon.y), self.r.max));
        for i in -14..=14 {
            let x = i as f32 / 14.0;
            ground.line_segment([horizon + vec2(x * w * 0.5, 0.0), pos2(horizon.x + x * w * 3.0, self.r.max.y)], line);
        }
        let deep = self.r.max.y - horizon.y;
        for i in 0..12 {
            let k = (i as f32 + (self.t * 0.6).fract()) / 12.0;
            ground.hline(self.r.x_range(), horizon.y + deep * k * k, line);
        }
    }

    /// Columns of falling characters. `dense` is the secret of the hacker themes.
    fn code(&self, dense: bool) {
        let (cell, set) = (18.0, "01アイウ7Z4XK9<>/=+*#%&");
        let set: Vec<char> = set.chars().filter(|c| c.is_ascii()).collect();
        let font = FontId::monospace(14.0);
        let rows = self.r.height() / cell;
        for col in 0..(self.r.width() / cell) as usize {
            if !dense && col % 2 == 1 {
                continue;
            }
            let len = 6.0 + rnd(col, 1) * 12.0;
            let head = (rnd(col, 2) * 90.0 + self.t * (3.0 + 6.0 * rnd(col, 3))).rem_euclid(rows + len);
            for k in 0..len as usize {
                let row = head.floor() - k as f32;
                if row < 0.0 || row > rows {
                    continue;
                }
                let pick = rnd(col * 131 + row as usize, 7 + (self.t * 0.7) as u32) * set.len() as f32;
                let fade = (1.0 - k as f32 / len) * if dense { 0.9 } else { 0.38 };
                let color = if k == 0 { self.text } else { self.accent };
                let at = self.r.min + vec2(col as f32 * cell, row * cell);
                self.p.text(
                    at,
                    Align2::LEFT_TOP,
                    set[pick as usize % set.len()],
                    font.clone(),
                    color.gamma_multiply(fade),
                );
            }
        }
    }

    /// Horizontal curves stacked from `top` down.
    fn waves(&self, top: f32, n: usize, height: f32, alpha: f32, fill: bool) {
        for k in 0..n {
            let base = egui::lerp(top..=1.0, (k as f32 + 0.5) / n as f32);
            let col = self.color(k, alpha);
            let y = |x: f32| {
                let a = x * (5.0 + k as f32) + self.t * (0.35 + 0.12 * k as f32) + k as f32;
                self.at(x, base).y + (a.sin() + 0.5 * (a * 1.7).cos()) * height
            };
            let pts: Vec<Pos2> = (0..=48).map(|i| i as f32 / 48.0).map(|x| pos2(self.at(x, 0.0).x, y(x))).collect();
            if fill {
                let mut m = Mesh::default();
                for (i, c) in pts.iter().enumerate() {
                    m.colored_vertex(*c, col);
                    m.colored_vertex(*c + vec2(0.0, self.r.height() * 0.3), Color32::TRANSPARENT);
                    if i > 0 {
                        let i = i as u32 * 2;
                        m.add_triangle(i - 2, i - 1, i);
                        m.add_triangle(i - 1, i, i + 1);
                    }
                }
                self.p.add(m);
            } else {
                self.p.line(pts, Stroke::new(1.5, col));
            }
        }
    }

    /// Paints `fx`; false when there is no such background.
    fn paint(&self, fx: &str) -> bool {
        if let Some(f) = flow(fx) {
            self.flow(&f);
            return true;
        }
        let (r, t, p) = (self.r, self.t, &self.p);
        let (w, h, c) = (r.width(), r.height(), r.center());
        match fx {
            "stars" | "comet" => {
                for i in 0..110 {
                    let light = 0.25 + 0.55 * (t * (0.5 + rnd(i, 3) * 1.6) + rnd(i, 4) * TAU).sin().abs();
                    p.circle_filled(self.at(rnd(i, 1), rnd(i, 2)), 0.7 + rnd(i, 5) * 1.3, self.color(i + 1, light));
                }
                // now and then one falls; the comet is always there
                let (every, long) = if fx == "comet" { (14.0, 260.0) } else { (9.0, 90.0) };
                let (k, run) = ((t / every) as usize, (t % every) / if fx == "comet" { 12.0 } else { 0.9 });
                if run < 1.0 {
                    let head = self.at(rnd(k, 8) * 0.6 + run * 0.6, rnd(k, 9) * 0.3 + run * 0.35);
                    for s in 0..8 {
                        let a = vec2(-long, -long * 0.55 * h / w.max(1.0)) / 8.0;
                        let line = Stroke::new(2.0, self.text.gamma_multiply(0.7 * (1.0 - s as f32 / 8.0)));
                        p.line_segment([head + a * s as f32, head + a * (s + 1) as f32], line);
                    }
                }
            }
            "sparks" => {
                for i in 0..34 {
                    let life = (t * 0.45 + rnd(i, 3)).fract();
                    let k = i + ((t * 0.45 + rnd(i, 3)) as usize) * 57;
                    let (at, s) = (self.at(rnd(k, 1), rnd(k, 2)), (life * TAU / 2.0).sin() * (3.0 + 6.0 * rnd(i, 4)));
                    let line = Stroke::new(1.3, self.color(i, 0.7));
                    p.line_segment([at - vec2(s, 0.0), at + vec2(s, 0.0)], line);
                    p.line_segment([at - vec2(0.0, s), at + vec2(0.0, s)], line);
                }
            }
            "warp" => {
                for i in 0..90 {
                    let z = (rnd(i, 3) + t * 0.16).fract();
                    let d = Vec2::angled(rnd(i, 1) * TAU) * (w * 0.62) * z * z;
                    p.line_segment([c + d, c + d * (1.0 + 0.07 * z)], Stroke::new(1.6, self.color(i, z * 0.8)));
                }
            }
            "flies" => {
                for i in 0..26 {
                    let (a, b) = (t * (0.08 + 0.1 * rnd(i, 3)) + rnd(i, 4) * TAU, t * 0.11 + rnd(i, 5) * TAU);
                    let at = self.at(rnd(i, 1) + 0.05 * a.sin(), rnd(i, 2) + 0.07 * (b * 1.3).cos());
                    let light = (t * (0.6 + rnd(i, 6)) + rnd(i, 7) * TAU).sin().max(0.0);
                    self.glow(at, 13.0, self.color(i, 0.35 * light));
                    p.circle_filled(at, 1.7, self.color(i, 0.2 + 0.7 * light));
                }
            }
            "synth" => self.synth(),
            "code" => self.code(false),
            "waves" => self.waves(0.55, 6, 9.0, 0.3, false),
            "aurora" => self.waves(0.0, 4, 34.0, 0.16, true),
            "scan" => {
                let line = Stroke::new(1.0, self.accent.gamma_multiply(0.07));
                for i in 0..(h / 4.0) as usize {
                    p.hline(r.x_range(), r.min.y + i as f32 * 4.0, line);
                }
                let y = r.min.y + (t * 70.0).rem_euclid(h + 160.0) - 80.0;
                for k in 0..10 {
                    let band = Rect::from_min_size(pos2(r.min.x, y + k as f32 * 8.0), vec2(w, 8.0));
                    p.rect_filled(band, 0, self.accent.gamma_multiply(0.008 * k as f32));
                }
            }
            "hex" => {
                let s = 34.0;
                for row in 0..(h / (s * 1.5)) as usize + 2 {
                    for col in 0..(w / (s * 1.74)) as usize + 2 {
                        let i = row * 97 + col;
                        let light = (t * 0.5 + rnd(i, 1) * TAU).sin().max(0.0).powi(3);
                        let shift = if row % 2 == 0 { 0.0 } else { s * 0.87 };
                        let at = r.min + vec2(col as f32 * s * 1.74 + shift, row as f32 * s * 1.5);
                        let edge = (0..6).map(|k| at + Vec2::angled(TAU * (k as f32 / 6.0 + 1.0 / 12.0)) * s).collect();
                        p.add(Shape::closed_line(edge, Stroke::new(1.0, self.color(i, 0.07 + 0.32 * light))));
                    }
                }
            }
            "circuit" => {
                for i in 0..22 {
                    let (y, turn) = (r.min.y + rnd(i, 1) * h, 0.2 + 0.6 * rnd(i, 2));
                    let step = (rnd(i, 3) - 0.5) * 120.0;
                    let x = r.min.x + turn * w;
                    let path = [pos2(r.min.x, y), pos2(x, y), pos2(x + step.abs(), y + step), pos2(r.max.x, y + step)];
                    p.line(path.to_vec(), Stroke::new(1.0, self.color(i, 0.14)));
                    let mut go = (rnd(i, 4) * w + t * (50.0 + 90.0 * rnd(i, 5))).rem_euclid(w + step.abs());
                    for s in path.windows(2) {
                        let len = s[0].distance(s[1]);
                        if go <= len {
                            p.circle_filled(s[0].lerp(s[1], go / len.max(1.0)), 2.4, self.color(i, 0.85));
                            break;
                        }
                        go -= len;
                    }
                }
            }
            "glitch" => {
                let k = (t * 5.0) as usize;
                for i in 0..14 {
                    if rnd(i + k * 31, 1) > 0.45 {
                        let at = self.at(rnd(i + k * 17, 2), rnd(i + k / 4 * 13, 3));
                        let size = vec2(30.0 + 240.0 * rnd(i, 4), 2.0 + 9.0 * rnd(i, 5));
                        p.rect_filled(Rect::from_min_size(at, size), 0, self.color(i, 0.22));
                    }
                }
            }
            "orbit" => {
                for i in 0..7 {
                    let d = h * (0.13 + 0.12 * i as f32);
                    p.circle_stroke(c, d, Stroke::new(1.0, self.color(i, 0.2)));
                    let at = c + Vec2::angled(t * 0.5 / (1.0 + i as f32 * 0.6) + rnd(i, 1) * TAU) * d;
                    p.circle_filled(at, 3.0 + 4.0 * rnd(i, 2), self.color(i, 0.75));
                }
                self.glow(c, h * 0.16, self.accent.gamma_multiply(0.3));
            }
            "rings" | "aura" => {
                for i in 0..7 {
                    let k = ((i as f32 + t * 0.7) / 7.0).fract();
                    let line = Stroke::new(if fx == "aura" { 5.0 } else { 1.5 }, self.color(i, 0.4 * (1.0 - k)));
                    let wobble = |a: f32| if fx == "aura" { 1.0 + 0.07 * (a * 6.0 + t * 3.0).sin() } else { 1.0 };
                    let edge = (0..60).map(|s| s as f32 / 60.0 * TAU);
                    let edge = edge.map(|a| c + Vec2::angled(a) * (w * 0.55 * k * wobble(a))).collect();
                    p.add(Shape::closed_line(edge, line));
                }
            }
            "dots" => {
                let s = 26.0;
                for row in 0..(h / s) as usize + 1 {
                    for col in 0..(w / s) as usize + 1 {
                        let a = (col as f32 * 0.35 + row as f32 * 0.5 - t * 0.9).sin() * 0.5 + 0.5;
                        let at = r.min + vec2(col as f32 * s, row as f32 * s);
                        p.circle_filled(at, 0.8 + 3.4 * a, self.color(row / 6, 0.2));
                    }
                }
            }
            "stripes" | "slash" => {
                let (gap, thick, alpha) = if fx == "slash" { (150.0, 2.0, 0.3) } else { (64.0, 26.0, 0.09) };
                for i in 0..((w + h) / gap) as usize + 2 {
                    let x = r.min.x - h + i as f32 * gap + (t * 16.0).rem_euclid(gap);
                    let line = Stroke::new(thick, self.color(i % 2, alpha));
                    p.line_segment([pos2(x, r.max.y + 20.0), pos2(x + h, r.min.y - 20.0)], line);
                }
            }
            "checker" => {
                let s = 46.0;
                let go = (t * 9.0).rem_euclid(s * 2.0);
                for row in 0..(h / s) as usize + 3 {
                    for col in 0..(w / s) as usize + 3 {
                        if (row + col) % 2 == 0 {
                            let at = r.min + vec2(col as f32 * s - go, row as f32 * s - go);
                            p.rect_filled(Rect::from_min_size(at, Vec2::splat(s)), 0, self.color(0, 0.08));
                        }
                    }
                }
            }
            "spiral" => {
                for arm in 0..4 {
                    let pts = (0..90).map(|k| {
                        let k = k as f32 / 90.0;
                        c + Vec2::angled(k * 9.0 + arm as f32 * TAU / 4.0 - t * 0.6) * (k * w * 0.6)
                    });
                    p.line(pts.collect(), Stroke::new(3.0, self.color(arm, 0.28)));
                }
            }
            "rays" | "spot" => {
                let (n, wide, from) =
                    if fx == "rays" { (18, 0.055, self.at(0.5, 1.05)) } else { (3, 0.13, self.at(0.5, -0.08)) };
                for i in 0..n {
                    let a = if fx == "rays" {
                        -TAU / 2.0 * (i as f32 + 0.5 + 0.3 * (t * 0.3).sin()) / n as f32
                    } else {
                        TAU / 4.0 + (t * 0.35 + i as f32 * 2.1).sin() * 0.55
                    };
                    let mut m = Mesh::default();
                    m.colored_vertex(from, self.color(i, 0.3));
                    m.colored_vertex(from + Vec2::angled(a - wide) * w, Color32::TRANSPARENT);
                    m.colored_vertex(from + Vec2::angled(a + wide) * w, Color32::TRANSPARENT);
                    m.add_triangle(0, 1, 2);
                    p.add(m);
                }
            }
            "bars" => {
                let n = 44;
                for i in 0..n {
                    let beat = (t * (1.6 + 2.0 * rnd(i, 1)) + rnd(i, 2) * TAU).sin() * 0.5 + 0.5;
                    let (bw, bh) = (w / n as f32, h * (0.05 + 0.34 * beat * rnd(i, 3)));
                    let at = pos2(r.min.x + i as f32 * bw + 2.0, r.max.y - bh);
                    p.rect_filled(Rect::from_min_size(at, vec2(bw - 4.0, bh)), 2, self.color(i, 0.25));
                }
            }
            "paper" => {
                for i in 0..(h / 30.0) as usize + 1 {
                    p.hline(r.x_range(), r.min.y + i as f32 * 30.0, Stroke::new(1.0, self.text.gamma_multiply(0.08)));
                }
                // a pen that draws a line, over and over
                let (k, go) = ((t / 7.0) as usize, (t % 7.0) / 7.0);
                let y = self.at(0.0, rnd(k, 1) * 0.9 + 0.05).y;
                let pts = (0..=(go * 80.0) as usize).map(|i| {
                    let x = i as f32 / 80.0;
                    pos2(self.at(x, 0.0).x, y + ((x * 23.0 + k as f32).sin() + (x * 51.0).cos()) * 7.0)
                });
                p.line(pts.collect(), Stroke::new(1.6, self.accent.gamma_multiply(0.45 * (1.0 - go * go))));
            }
            "bolt" => {
                self.flow(&Flow { alpha: 0.16, ..flow("rain").expect("rain") });
                let (k, go) = ((t / 4.0) as usize, t % 4.0);
                if go < 0.35 {
                    let mut at = self.at(0.1 + 0.8 * rnd(k, 1), 0.0);
                    let mut pts = vec![at];
                    for i in 0..12 {
                        at += vec2((rnd(k * 13 + i, 2) - 0.5) * 90.0, h / 12.0);
                        pts.push(at);
                    }
                    p.line(pts, Stroke::new(2.2, self.text.gamma_multiply(0.7 * (1.0 - go / 0.35))));
                }
            }
            "drips" => {
                for i in 0..26 {
                    let len = h * (0.1 + 0.55 * rnd(i, 1)) * (0.75 + 0.25 * (t * 0.25 + rnd(i, 2) * TAU).sin());
                    let (x, s) = (self.at((i as f32 + 0.5) / 26.0, 0.0).x, 3.0 + 7.0 * rnd(i, 3));
                    let col = self.color(i, 0.24);
                    p.rect_filled(Rect::from_min_max(pos2(x - s, r.min.y - 20.0), pos2(x + s, r.min.y + len)), s, col);
                }
            }
            "tape" => {
                for (i, x) in [0.27, 0.73].into_iter().enumerate() {
                    let (at, d) = (self.at(x, 0.5), h * 0.3);
                    for k in 1..=7 {
                        p.circle_stroke(at, d * k as f32 / 7.0, Stroke::new(1.0, self.color(i, 0.22)));
                    }
                    for k in 0..3 {
                        let a = Vec2::angled(t * 0.9 + k as f32 * TAU / 3.0);
                        p.line_segment([at + a * d * 0.16, at + a * d * 0.42], Stroke::new(5.0, self.color(i, 0.4)));
                    }
                }
            }
            "road" => {
                for i in 0..9 {
                    let k = ((i as f32 / 9.0) + t * 0.5).fract();
                    let (y, s) = (egui::lerp(0.45..=1.05, k * k), k * k);
                    let bend = (t * 0.3).sin() * 0.16 * (1.0 - k);
                    let at = self.at(0.5 + bend, y);
                    p.rect_filled(
                        Rect::from_center_size(at, vec2(3.0 + 20.0 * s, 6.0 + 60.0 * s)),
                        1,
                        self.color(0, 0.45),
                    );
                    for side in [-1.0, 1.0] {
                        self.glow(at + vec2(side * w * (0.06 + 0.5 * s), 0.0), 6.0 + 22.0 * s, self.color(1, 0.5));
                    }
                }
            }
            "pellets" => {
                let s = 40.0;
                let row = (h / s / 2.0).floor();
                let eat = (t * 90.0).rem_euclid(w + 200.0) - 60.0;
                for y in 0..(h / s) as usize + 1 {
                    for x in 0..(w / s) as usize + 1 {
                        let at = r.min + vec2(x as f32 * s, y as f32 * s);
                        if y as f32 != row || at.x - r.min.x > eat {
                            p.circle_filled(at, 2.0, self.color(2, 0.3));
                        }
                    }
                }
                self.pac(r.min + vec2(eat, row * s), 13.0, 0.75);
            }
            "glass" => {
                for i in 0..16 {
                    let a = |k: usize| self.at(rnd(k, 1) * 1.2 - 0.1, rnd(k, 2) * 1.2 - 0.1);
                    let light = 0.05 + 0.13 * (t * 0.5 + rnd(i, 4) * TAU).sin().abs();
                    let line = Stroke::new(1.5, self.text.gamma_multiply(0.14));
                    p.add(Shape::convex_polygon(vec![a(i), a(i + 40), a(i + 80)], self.color(i, light), line));
                }
            }
            _ => return false,
        }
        true
    }

    fn pac(&self, c: Pos2, size: f32, alpha: f32) {
        let mouth = 0.1 + 0.6 * (self.t * 9.0).sin().abs();
        let mut m = Mesh::default();
        let col = self.accent.gamma_multiply(alpha);
        m.colored_vertex(c, col);
        for i in 0..=24 {
            m.colored_vertex(c + Vec2::angled(mouth + (TAU - 2.0 * mouth) * i as f32 / 24.0) * size, col);
            if i > 0 {
                m.add_triangle(0, i, i + 1);
            }
        }
        self.p.add(m);
    }
}

fn scene(p: &Painter, r: Rect, pal: &Palette, t: f32) -> Scene {
    Scene { p: p.with_clip_rect(r), r, t, accent: pal.accent, second: pal.ok, text: pal.text }
}

/// Behind the cards of a tab. Asks for the next frame only when something moves.
pub fn background(ui: &egui::Ui, r: Rect, pal: &Palette) {
    if pal.look.fx == "none" {
        return;
    }
    // an hour loses no precision in f32
    let t = ui.input(|i| i.time % 3600.0) as f32;
    scene(ui.painter(), r, pal, t).paint(pal.look.fx);
    ui.ctx().request_repaint_after(FRAME);
}

/// The secret of the theme, over everything, for `EGG_SECS`. `t` = seconds since it was found.
pub fn secret(ctx: &egui::Context, r: Rect, pal: &Palette, t: f32) {
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("secret"));
    let s = scene(&ctx.layer_painter(layer), r, pal, t);
    // comes and goes softly
    let on = (t * 3.0).min((EGG_SECS - t) * 2.0).clamp(0.0, 1.0);
    let (w, h, p) = (r.width(), r.height(), &s.p);
    let nod = pal.look.nod[usize::from(crate::lang::english())];
    match pal.look.egg {
        "blue" => {
            p.rect_filled(r, 0, Color32::from_rgb(0, 60, 170).gamma_multiply(on));
            let white = Color32::WHITE.gamma_multiply(on);
            p.text(s.at(0.1, 0.24), Align2::LEFT_CENTER, ":)", FontId::proportional(110.0), white);
            p.text(s.at(0.1, 0.5), Align2::LEFT_CENTER, nod, FontId::proportional(24.0), white);
            let pct = (t / EGG_SECS * 115.0).min(100.0);
            let text = trf!("{pct:.0}% de brincadeira concluída", "{pct:.0}% of the joke complete");
            p.text(s.at(0.1, 0.6), Align2::LEFT_CENTER, text, FontId::proportional(18.0), white);
            ctx.request_repaint_after(FRAME);
            return;
        }
        "flood" => {
            p.rect_filled(r, 0, pal.bg.gamma_multiply(0.85 * on));
            s.code(true);
        }
        "dark" => {
            p.rect_filled(r, 0, Color32::BLACK.gamma_multiply(0.94 * on));
            // eyes that open for a moment here and there
            for i in 0..7 {
                let k = i + (t * 0.8 + rnd(i, 1)) as usize * 11;
                let open = ((t * 0.8 + rnd(i, 1)).fract() * TAU / 2.0).sin() * on;
                let at = s.at(0.08 + 0.84 * rnd(k, 2), 0.1 + 0.8 * rnd(k, 3));
                for side in [-9.0, 9.0] {
                    let eye = egui::epaint::EllipseShape::filled(
                        at + vec2(side, 0.0),
                        vec2(5.0, 6.0 * open.max(0.05)),
                        Color32::WHITE.gamma_multiply(open),
                    );
                    p.add(eye);
                }
            }
        }
        "pac" => {
            let x = r.min.x - 60.0 + (w + 420.0) * t / EGG_SECS;
            for i in 0..40 {
                let dot = r.min.x + i as f32 * w / 40.0;
                if dot > x {
                    p.circle_filled(pos2(dot, r.center().y), 5.0, pal.text.gamma_multiply(on));
                }
            }
            s.pac(pos2(x, r.center().y), 38.0, 1.0);
            for i in 0..3 {
                let at = pos2(x - 110.0 - i as f32 * 82.0, r.center().y + (t * 8.0 + i as f32).sin() * 5.0);
                let col = [pal.danger, pal.ok, pal.warn][i];
                p.circle_filled(at - vec2(0.0, 6.0), 26.0, col);
                p.rect_filled(Rect::from_center_size(at + vec2(0.0, 12.0), vec2(52.0, 34.0)), 4, col);
                for e in [-9.0, 9.0] {
                    p.circle_filled(at + vec2(e, -8.0), 6.5, Color32::WHITE);
                    p.circle_filled(at + vec2(e + 2.0, -8.0), 3.0, Color32::BLACK);
                }
            }
        }
        "lines" => {
            // four rows fill up, blink and vanish
            let cell = w / 20.0;
            let filled = (t / 3.2 * 80.0) as usize;
            let blink = t > 3.2 && ((t * 9.0) as usize).is_multiple_of(2);
            for i in 0..filled.min(80) {
                if blink || t > 4.8 {
                    break;
                }
                let (x, y) = (i % 20, i / 20);
                let at = pos2(r.min.x + x as f32 * cell, r.max.y - (y + 1) as f32 * cell);
                let block = Rect::from_min_size(at, Vec2::splat(cell)).shrink(1.0);
                let col = [pal.accent, pal.ok, pal.warn, pal.danger][(x / 4 + y) % 4];
                p.rect(block, 2, col, Stroke::new(2.0, pal.text.gamma_multiply(0.5)), StrokeKind::Inside);
            }
        }
        "dash" => {
            for i in 0..9 {
                let go = (t * 0.9 - i as f32 * 0.32) * 1.6;
                let y = s.at(0.0, 0.12 + 0.76 * rnd(i, 1)).y;
                let head = r.min.x + go * w;
                for k in 0..14 {
                    let x = head - k as f32 * 26.0;
                    let col = s.color(i, 0.9 * (1.0 - k as f32 / 14.0));
                    p.line_segment([pos2(x, y), pos2(x - 26.0, y)], Stroke::new(7.0 - k as f32 * 0.4, col));
                }
                p.circle_filled(pos2(head, y), 7.0, pal.text);
            }
        }
        "slash" => {
            for i in 0..5 {
                let go = (t * 4.0 - i as f32 * 1.1).clamp(0.0, 1.0);
                let fade = (1.0 - (t - i as f32 * 0.3) / 3.0).clamp(0.0, 1.0);
                let (a, b) = (s.at(rnd(i, 1), -0.05), s.at(rnd(i, 2), 1.05));
                p.line_segment([a, a.lerp(b, go)], Stroke::new(1.0 + 7.0 * fade, pal.accent.gamma_multiply(fade)));
            }
        }
        pic => {
            for i in 0..46 {
                let born = rnd(i, 1) * 2.4;
                let age = t - born;
                if age < 0.0 {
                    continue;
                }
                let x = rnd(i, 2) + 0.03 * (age * 2.0 + rnd(i, 3) * TAU).sin();
                let at = pos2(s.at(x, 0.0).x, r.min.y - 40.0 + age * h * (0.28 + 0.3 * rnd(i, 4)));
                let size = 20.0 + 6.0 * (i % 6) as f32;
                p.text(at, Align2::CENTER_CENTER, pic, FontId::proportional(size), s.color(i, on));
            }
        }
    }
    let text = p.layout(nod.into(), FontId::new(20.0, crate::theme::semibold()), pal.text, w * 0.7);
    // the middle belongs to who crosses it
    let at = s.at(0.5, if pal.look.egg == "pac" { 0.25 } else { 0.5 }) - text.size() / 2.0;
    let plate = Rect::from_min_size(at, text.size()).expand2(vec2(24.0, 16.0));
    p.rect(
        plate,
        pal.look.radius,
        pal.card.gamma_multiply(on),
        Stroke::new(2.0, pal.accent.gamma_multiply(on)),
        StrokeKind::Inside,
    );
    if on > 0.5 {
        p.galley(at, text, pal.text);
    }
    ctx.request_repaint_after(FRAME);
}

/// Up up down down left right left right B A.
pub fn konami(ctx: &egui::Context, at: &mut usize) -> bool {
    use egui::Key::*;
    const KEYS: [egui::Key; 10] =
        [ArrowUp, ArrowUp, ArrowDown, ArrowDown, ArrowLeft, ArrowRight, ArrowLeft, ArrowRight, B, A];
    if ctx.memory(|m| m.focused().is_some()) {
        return false;
    }
    let pressed: Vec<egui::Key> = ctx.input(|i| {
        let key = |e: &egui::Event| match e {
            egui::Event::Key { key, pressed: true, repeat: false, .. } => Some(*key),
            _ => None,
        };
        i.events.iter().filter_map(key).collect()
    });
    for k in pressed {
        *at = if k == KEYS[*at] { *at + 1 } else { usize::from(k == KEYS[0]) };
        if *at == KEYS.len() {
            *at = 0;
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every background and every secret draws, inside a sane amount of work, at any time and size.
    #[test]
    fn all_of_them_draw() {
        let ctx = egui::Context::default();
        crate::look::use_font(&ctx, "segoe");
        for size in [vec2(1100.0, 700.0), vec2(300.0, 60.0)] {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, size));
            for t in crate::theme::catalog() {
                for time in [0.0, 2.2, 5.9, 3599.0] {
                    let input = egui::RawInput { screen_rect, time: Some(time), ..Default::default() };
                    let mut out = ctx.run_ui(input, |ui| {
                        let r = ui.max_rect();
                        let known = scene(ui.painter(), r, &t.pal, time as f32).paint(t.pal.look.fx);
                        assert!(known || t.pal.look.fx == "none", "{}: {}", t.id, t.pal.look.fx);
                        if time < 6.0 {
                            secret(ui.ctx(), r, &t.pal, time as f32);
                        }
                    });
                    out.textures_delta.clear();
                    assert!(out.shapes.len() < 3500, "{}: {} shapes", t.id, out.shapes.len());
                }
            }
        }
    }

    #[test]
    fn konami_needs_the_right_keys() {
        let ctx = egui::Context::default();
        let mut at = 0;
        let mut press = |keys: &str| {
            let mut found = false;
            for c in keys.chars() {
                let key = egui::Key::from_name(match c {
                    'u' => "Up",
                    'd' => "Down",
                    'l' => "Left",
                    'r' => "Right",
                    'b' => "B",
                    _ => "A",
                })
                .expect("key");
                let modifiers = egui::Modifiers::NONE;
                let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
                let events = vec![event(true), event(false)];
                let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                    found |= konami(ui.ctx(), &mut at);
                });
                out.textures_delta.clear();
            }
            found
        };
        assert!(!press("uuddlrlra") && press("uuddlrlrba") && !press("ba"));
    }
}
