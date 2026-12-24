//! QR codes for passing a link, text or the Wi-Fi password to a phone. Nothing leaves the PC or is saved.

use eframe::egui::{Color32, ColorImage};
use qrcodegen::{QrCode, QrCodeEcc};

/// Quiet zone the readers need around the code.
const BORDER: i32 = 4;

/// One pixel per module, black on white in every theme (inverted codes fail on some phones).
pub fn image(text: &str) -> Result<ColorImage, String> {
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium)
        .map_err(|_| tr!("Texto longo demais para um QR code", "Text too long for a QR code"))?;
    let side = qr.size() + 2 * BORDER;
    let gray: Vec<u8> = (0..side * side)
        .map(|i| if qr.get_module(i % side - BORDER, i / side - BORDER) { Color32::BLACK.r() } else { 255 })
        .collect();
    Ok(ColorImage::from_gray([side as usize; 2], &gray))
}

/// The format phone cameras understand as "join this network".
pub fn wifi(name: &str, password: &str) -> String {
    let esc = |s: &str| {
        s.chars().fold(String::new(), |mut out, c| {
            if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                out.push('\\');
            }
            out.push(c);
            out
        })
    };
    if password.is_empty() {
        format!("WIFI:T:nopass;S:{};;", esc(name))
    } else {
        format!("WIFI:T:WPA;S:{};P:{};;", esc(name), esc(password))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_codes() {
        let img = image("https://github.com").expect("qr");
        assert_eq!(img.resolution()[0], 25 + 8); // version 2
        assert!(image(&"x".repeat(5000)).is_err());
        assert_eq!(wifi("Casa;1", r"a:b\c"), r"WIFI:T:WPA;S:Casa\;1;P:a\:b\\c;;");
        assert_eq!(wifi("Livre", ""), "WIFI:T:nopass;S:Livre;;");
    }
}
