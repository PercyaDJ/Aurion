//! QR code to join the Aurion Wi-Fi in one scan.
//!
//! Payload: the `WIFI:` format read by the cameras of Android and iOS
//! (ZXing « Barcode Contents », Wi-Fi network config):
//! `WIFI:T:WPA;S:<ssid>;P:<password>;;`, where `\`, `;`, `,`, `"` and `:`
//! in the name and the password are escaped with a backslash.
//!
//! The encoder is the `qrcode` crate (MIT or Apache-2.0, pure Rust, built
//! without the `image` feature: no extra dependency), so the QR code is
//! made on the Raspberry Pi with no internet.
//!
//! The QR code holds the password in clear: the page only shows it when
//! asked, and the server never sends the stored password back. It encodes
//! the password the page sends (the one just typed).

use qrcode::render::svg;
use qrcode::{EcLevel, QrCode};

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | ';' | ',' | '"' | ':') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Text of the Wi-Fi QR code (WPA/WPA2 network, not hidden).
pub fn payload(ssid: &str, password: &str) -> String {
    format!("WIFI:T:WPA;S:{};P:{};;", escape(ssid), escape(password))
}

/// The QR code as an SVG image (black on white, quiet zone included).
pub fn svg(ssid: &str, password: &str) -> Result<String, String> {
    let code = QrCode::with_error_correction_level(payload(ssid, password).as_bytes(), EcLevel::M)
        .map_err(|e| format!("QR code impossible : {}", e))?;
    Ok(code
        .render::<svg::Color<'_>>()
        .min_dimensions(256, 256)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_format_and_escaping() {
        assert_eq!(payload("Aurion", "aurora2024"), "WIFI:T:WPA;S:Aurion;P:aurora2024;;");
        assert_eq!(payload("Mon;Wi:Fi", r#"a\b,c"d"#), r#"WIFI:T:WPA;S:Mon\;Wi\:Fi;P:a\\b\,c\"d;;"#);
    }

    #[test]
    fn svg_is_a_real_qr_code() {
        let s = svg("Aurion", "aurora2024").unwrap();
        assert!(s.starts_with("<?xml") && s.contains("<svg") && s.ends_with("</svg>"), "{}", &s[..80.min(s.len())]);
        // Same payload, same image (the code is deterministic)
        assert_eq!(s, svg("Aurion", "aurora2024").unwrap());
        assert_ne!(s, svg("Aurion", "autre-mot-de-passe").unwrap());
        // The QR code matrix itself decodes back the payload size (version 3, 29 modules, for 35 bytes at level M)
        let code = QrCode::with_error_correction_level(payload("Aurion", "aurora2024").as_bytes(), EcLevel::M).unwrap();
        assert_eq!(code.width(), 29);
    }

    #[test]
    fn guide_image_matches_the_default_network() {
        // docs/img/wifi-aurion-usine.svg, shown in docs/GUIDE_DEMARRAGE.md
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/img/wifi-aurion-usine.svg");
        let expected = svg("Aurion", crate::core::config::DEFAULT_WIFI_PASSWORD).unwrap();
        if std::env::var_os("AURION_WRITE_DOC_QR").is_some() {
            std::fs::write(path, &expected).unwrap();
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), expected, "regenerate with AURION_WRITE_DOC_QR=1 cargo test guide_image");
    }
}
