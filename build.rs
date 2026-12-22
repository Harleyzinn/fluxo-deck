//! Draws the black-and-white app icon (rounded outline + 3-node net) and embeds it in the exe.
//! Outputs in OUT_DIR: `deck.ico` (16/32/48/256 PNG frames) and `icon64.rgba` (runtime window icon).

use std::{env, fs, path::PathBuf};

fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * abx + (p.1 - a.1) * aby) / (abx * abx + aby * aby)).clamp(0.0, 1.0);
    ((p.0 - a.0 - abx * t).powi(2) + (p.1 - a.1 - aby * t).powi(2)).sqrt()
}

/// 0 = transparent, 1 = black, 2 = white, at p in [-1, 1]^2.
fn shade(p: (f32, f32)) -> u8 {
    let (qx, qy) = (p.0.abs() - 0.62, p.1.abs() - 0.62);
    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - 0.24;
    if d > 0.0 {
        return 0;
    }
    let (a, b, c) = ((-0.32, -0.24), (-0.32, 0.24), (0.32, 0.0));
    let node = |n: (f32, f32)| ((p.0 - n.0).powi(2) + (p.1 - n.1).powi(2)).sqrt() < 0.11;
    if d > -0.07 || node(a) || node(b) || node(c) || seg_dist(p, a, c) < 0.03 || seg_dist(p, b, c) < 0.03 {
        2
    } else {
        1
    }
}

fn render(n: usize) -> Vec<u8> {
    const SS: usize = 4;
    let mut out = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let (mut white, mut black) = (0u32, 0u32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let u = ((x * SS + sx) as f32 + 0.5) / (n * SS) as f32 * 2.0 - 1.0;
                    let v = ((y * SS + sy) as f32 + 0.5) / (n * SS) as f32 * 2.0 - 1.0;
                    match shade((u, v)) {
                        2 => white += 1,
                        1 => black += 1,
                        _ => {}
                    }
                }
            }
            let covered = white + black;
            let g = (white * 255).checked_div(covered).unwrap_or(0) as u8;
            let a = (covered * 255 / (SS * SS) as u32) as u8;
            out.extend_from_slice(&[g, g, g, a]);
        }
    }
    out
}

fn encode_png(n: usize, rgba: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = png::Encoder::new(&mut buf, n as u32, n as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(rgba).expect("png data");
    w.finish().expect("png finish");
    buf
}

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let sizes = [16usize, 32, 48, 256];
    let pngs: Vec<Vec<u8>> = sizes.iter().map(|&n| encode_png(n, &render(n))).collect();

    let mut ico = vec![0, 0, 1, 0];
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len();
    for (&n, png) in sizes.iter().zip(&pngs) {
        let dim = if n >= 256 { 0 } else { n as u8 };
        ico.extend_from_slice(&[dim, dim, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += png.len();
    }
    pngs.iter().for_each(|p| ico.extend_from_slice(p));
    let ico_path = out.join("deck.ico");
    fs::write(&ico_path, ico).expect("write ico");
    fs::write(out.join("icon64.rgba"), render(64)).expect("write rgba");

    if env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico_path.to_str().expect("utf8 path"))
            .set("ProductName", "Fluxo Deck")
            .set("FileDescription", "Fluxo Deck")
            .set("InternalName", "fluxo-deck");
        if let Err(e) = res.compile() {
            // fail loudly: a silent missing icon/version is worse than a visible build error
            panic!("winresource failed (needs rc.exe from the Windows SDK): {e}");
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
}
