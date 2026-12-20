//! The Go app's icon set (icons.go), served to GPUI as `icons/<name>.svg`.
//! GPUI paints an SVG as a mask in the element's text color, so the stroke
//! and fill colors here only mark what is drawn.

const HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">"#;
const SOLID_HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="black" stroke="none">"#;

fn body(name: &str) -> Option<(&'static str, bool)> {
    let line = |b| Some((b, false));
    match name {
        "tiles" => line(r#"<rect x="3.5" y="3.5" width="7" height="7" rx="2"/><rect x="13.5" y="3.5" width="7" height="7" rx="2"/><rect x="3.5" y="13.5" width="7" height="7" rx="2"/><rect x="13.5" y="13.5" width="7" height="7" rx="2"/>"#),
        "store" => line(r#"<path d="M5.2 8h13.6l-1 10.9a2 2 0 0 1-2 1.8H8.2a2 2 0 0 1-2-1.8Z"/><path d="M9 8V6.2a3 3 0 0 1 6 0V8"/>"#),
        "library" => line(r#"<path d="M12 3.2 20 7.6l-8 4.4-8-4.4Z"/><path d="m4 12.2 8 4.4 8-4.4"/><path d="m4 16.6 8 4.4 8-4.4"/>"#),
        "info" => line(r#"<circle cx="12" cy="12" r="8.4"/><path d="M12 11.2v5.2"/><path d="M12 7.9h.01"/>"#),
        "refresh" => line(r#"<path d="M19.6 12a7.6 7.6 0 1 1-2.4-5.5"/><path d="M19.8 4.4v4.6h-4.6"/>"#),
        "download" => line(r#"<path d="M12 4.2v10.4"/><path d="m7.9 10.6 4.1 4.1 4.1-4.1"/><path d="M5.2 19h13.6"/>"#),
        "play" => Some((r#"<path d="M8.6 5.4v13.2L19.2 12z"/>"#, true)),
        "trash" => line(r#"<path d="M4.6 7h14.8"/><path d="M9.4 7V5.3A1.3 1.3 0 0 1 10.7 4h2.6a1.3 1.3 0 0 1 1.3 1.3V7"/><path d="m6.6 7 .8 12a1.9 1.9 0 0 0 1.9 1.8h5.4a1.9 1.9 0 0 0 1.9-1.8l.8-12"/>"#),
        "folder" => line(r#"<path d="M3.4 7.2a2 2 0 0 1 2-2h3.4l2 2.4h7.8a2 2 0 0 1 2 2v8.2a2 2 0 0 1-2 2H5.4a2 2 0 0 1-2-2Z"/>"#),
        "alert" => line(r#"<circle cx="12" cy="12" r="8.4"/><path d="M12 7.8v5.2"/><path d="M12 16.4h.01"/>"#),
        "x" => line(r#"<path d="M6 6l12 12"/><path d="M18 6 6 18"/>"#),
        "minimize" => line(r#"<path d="M5 12h14"/>"#),
        "maximize" => line(r#"<rect x="5.5" y="5.5" width="13" height="13" rx="1.6"/>"#),
        "restore" => line(r#"<rect x="8" y="8" width="11" height="11" rx="1.6"/><path d="M5.5 15.5V6.8a1.3 1.3 0 0 1 1.3-1.3h8.7"/>"#),
        "monitor" => line(r#"<rect x="3.4" y="4.8" width="17.2" height="11.6" rx="2"/><path d="M9 20.2h6"/><path d="M12 16.4v3.8"/>"#),
        "moon" => line(r#"<path d="M19.8 14.6A8.2 8.2 0 0 1 9.4 4.2a8.4 8.4 0 1 0 10.4 10.4Z"/>"#),
        "sun" => line(r#"<circle cx="12" cy="12" r="4"/><path d="M12 3v2"/><path d="M12 19v2"/><path d="M3 12h2"/><path d="M19 12h2"/><path d="m5.6 5.6 1.4 1.4"/><path d="m17 17 1.4 1.4"/><path d="M18.4 5.6 17 7"/><path d="m7 17-1.4 1.4"/>"#),
        "send" => line(r#"<path d="M20.5 3.5 3.7 9.9l6.7 3.7 3.7 6.7Z"/><path d="m10.4 13.6 4.2-4.2"/>"#),
        "mail" => line(r#"<rect x="2.6" y="4.6" width="18.8" height="14.8" rx="2.5"/><path d="m3 7 8.2 5.5a1.5 1.5 0 0 0 1.6 0L21 7"/>"#),
        "back" => line(r#"<path d="m15 18-6-6 6-6"/>"#),
        "next" => line(r#"<path d="m9 6 6 6-6 6"/>"#),
        // MyGo's Spinner: a three-quarter arc that turns.
        "spinner" => line(r#"<path d="M12 3.6a8.4 8.4 0 1 1-8.4 8.4"/>"#),
        _ => None,
    }
}

/// The SVG document for an icon name.
pub fn svg(name: &str) -> Option<String> {
    body(name).map(|(b, solid)| format!("{}{b}</svg>", if solid { SOLID_HEAD } else { HEAD }))
}

/// The outline drawn when no real icon could be read for an app.
pub fn app_glyph(id: &str) -> &'static str {
    if id == "oxidemail" { "mail" } else { "send" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_resolves() {
        for name in [
            "tiles", "store", "library", "info", "refresh", "download", "play", "trash", "folder", "alert", "x", "minimize", "maximize", "restore",
            "monitor", "moon", "sun", "send", "mail", "back", "next", "spinner",
        ] {
            assert!(svg(name).is_some_and(|s| s.ends_with("</svg>")), "{name}");
        }
        assert!(svg("nope").is_none());
        assert_eq!(app_glyph("oxidemail"), "mail");
        assert_eq!(app_glyph("oxidepost"), "send");
    }
}
