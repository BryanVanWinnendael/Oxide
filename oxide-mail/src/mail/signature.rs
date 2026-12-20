//! Signatures: the rich text document saved with an account (the same JSON
//! as the Go app's richtext.Text), its HTML, and its inline images.

use base64::Engine;
use serde::{Deserialize, Serialize};

use super::{Account, null_default};

/// Rich text as the Go richtext package saves it: paragraphs of runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichText {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub copy: String,
    #[serde(deserialize_with = "null_default")]
    pub paragraphs: Vec<RichParagraph>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichParagraph {
    pub style: RichParagraphStyle,
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "null_default")]
    pub runs: Vec<RichRun>,
}

/// Paragraph style. `list`: 0 none, 1 bullets, 2 numbers, 3 tasks.
/// `align`: 0 start, 1 center, 2 end.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichParagraphStyle {
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub heading: i32,
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub list: u8,
    #[serde(skip_serializing_if = "is_false")]
    pub checked: bool,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub indent: i32,
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub align: u8,
    #[serde(skip_serializing_if = "is_false")]
    pub quote: bool,
    #[serde(rename = "codeBlock", skip_serializing_if = "is_false")]
    pub code_block: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichRun {
    pub text: String,
    pub attributes: RichAttributes,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment: Option<RichAttachment>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichAttributes {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub font: String,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub size: f32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub weight: i32,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub strikethrough: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub background: String,
    #[serde(skip_serializing_if = "is_false")]
    pub code: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tag: String,
}

/// An inline object (an image). `data` is the app's in-memory base64
/// image, never saved in the JSON (as Go's Attachment.Data).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichAttachment {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub width: f32,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub height: f32,
    #[serde(skip)]
    pub data: Option<String>,
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}
fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}
fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}
fn is_false(v: &bool) -> bool {
    !*v
}

impl RichText {
    /// Reads the saved JSON and normalises it as Go's UnmarshalJSON does.
    pub fn parse(json: &str) -> Option<RichText> {
        let t: RichText = serde_json::from_str(json).ok()?;
        Some(t.normalized())
    }

    /// Normalises styles, colors, links and sizes, and joins neighbouring
    /// runs of equal attributes.
    pub fn normalized(&self) -> RichText {
        let mut out = RichText::default();
        for p in &self.paragraphs {
            let mut st = p.style.clone();
            st.heading = st.heading.clamp(0, 6);
            st.indent = st.indent.clamp(0, 8);
            if st.list > 3 {
                st.list = 0;
            }
            if st.list != 3 {
                st.checked = false;
            }
            let mut runs: Vec<RichRun> = Vec::new();
            for r in &p.runs {
                if r.text.is_empty() {
                    continue;
                }
                let mut r = r.clone();
                r.attributes.link = safe_link(&r.attributes.link);
                r.attributes.color = parse_css_color(&r.attributes.color).map(css_color).unwrap_or_default();
                r.attributes.background =
                    parse_css_color(&r.attributes.background).map(css_color).unwrap_or_default();
                if let Some(a) = &mut r.attachment {
                    a.width = side(a.width);
                    a.height = side(a.height);
                }
                if let Some(last) = runs.last_mut()
                    && last.attachment.is_none()
                    && r.attachment.is_none()
                    && last.attributes == r.attributes
                {
                    last.text.push_str(&r.text);
                    continue;
                }
                runs.push(r);
            }
            out.paragraphs.push(RichParagraph { style: st, runs });
        }
        out
    }

    /// The number of inline attachments (images).
    pub fn attachment_count(&self) -> usize {
        self.paragraphs
            .iter()
            .flat_map(|p| &p.runs)
            .filter(|r| r.attachment.is_some())
            .count()
    }

    /// The text as HTML, prefixed with `<meta charset="utf-8">` as Go's
    /// Text.HTML.
    pub fn html(&self) -> String {
        let mut b = String::from(r#"<meta charset="utf-8">"#);
        write_blocks(&mut b, &self.paragraphs);
        b
    }
}

/// Points every attachment at `cid:signature-image-N` in order, appending
/// each one's in-memory data (or "") to `imgs`.
pub fn renumber_signature_attachments(text: &RichText, imgs: &mut Vec<String>) -> RichText {
    let mut out = text.clone();
    let mut idx = 0;
    for p in &mut out.paragraphs {
        for r in &mut p.runs {
            if let Some(att) = &mut r.attachment {
                att.url = format!("cid:signature-image-{idx}");
                imgs.push(att.data.clone().filter(|d| !d.is_empty()).unwrap_or_default());
                idx += 1;
            }
        }
    }
    out
}

/// The signature's rich text as HTML (no meta tag), falling back to HTML or
/// plain text saved by older versions.
pub fn rich_signature_html(a: &Account) -> String {
    let rich = a.signature_rich.trim();
    if !rich.is_empty()
        && let Some(text) = RichText::parse(rich)
    {
        let text = renumber_signature_attachments(&text, &mut Vec::new());
        let h = text.html();
        return h.strip_prefix(r#"<meta charset="utf-8">"#).unwrap_or(&h).to_string();
    }
    let legacy = a.signature_html.trim();
    if !legacy.is_empty() {
        return legacy.strip_prefix(r#"<meta charset="utf-8">"#).unwrap_or(legacy).to_string();
    }
    if a.signature.trim().is_empty() {
        return String::new();
    }
    text_to_html(a.signature.trim())
}

/// The rich signature in a light card; legacy canvas images are appended
/// for old signatures.
pub fn signature_html(a: &Account) -> String {
    let mut rich = rich_signature_html(a);
    if !rich.contains("<img") && !a.signature_canvas.is_empty() {
        let mut idx = inline_image_count(a);
        for im in &a.signature_canvas {
            if decode_signature_image(&im.data).is_none() {
                continue;
            }
            let mut wpx = (im.width / 100.0 * 600.0) as i32;
            if wpx < 12 {
                wpx = 120;
            }
            rich.push_str(&format!(
                r#"<br><img src="cid:signature-image-{idx}" width="{wpx}" alt="" style="display:block;border:0;outline:none;height:auto;max-width:100%;">"#
            ));
            idx += 1;
        }
    }
    if rich.trim().is_empty() {
        return String::new();
    }
    format!(
        r#"<div style="background:#ffffff;color:#111111;padding:8px 10px;border-radius:4px;margin-top:8px;">{rich}</div>"#
    )
}

/// How many inline images the rich signature holds.
pub fn inline_image_count(a: &Account) -> usize {
    let rich = a.signature_rich.trim();
    if rich.is_empty() {
        return 0;
    }
    RichText::parse(rich).map(|t| t.attachment_count()).unwrap_or(0)
}

pub fn legacy_signature_images(a: &Account) -> Vec<String> {
    if !a.signature_images.is_empty() {
        return a.signature_images.clone();
    }
    if !a.signature_image.is_empty() {
        return vec![a.signature_image.clone()];
    }
    Vec::new()
}

/// Turns the composed plain body into its HTML part, replacing the plain
/// signature with the rich one. Reports whether the rich signature was used.
pub fn compose_html(a: &Account, body: &str) -> (String, bool) {
    let rich = signature_html(a);
    let sig = a.signature.trim();
    if !rich.is_empty() && !sig.is_empty()
        && let Some(i) = body.find(sig)
    {
        return (
            text_to_html(&body[..i]) + &rich + &text_to_html(&body[i + sig.len()..]),
            true,
        );
    }
    if !rich.is_empty() && sig.is_empty() {
        return (text_to_html(body) + "<br>" + &rich, true);
    }
    (text_to_html(body), false)
}

/// The bytes and content types of the images sent inline with the
/// signature: rich-text images first, else legacy canvas images.
pub fn signature_image_parts(a: &Account) -> (Vec<Vec<u8>>, Vec<String>) {
    let mut data = Vec::new();
    let mut types = Vec::new();
    let push = |raw: &str, data: &mut Vec<Vec<u8>>, types: &mut Vec<String>| {
        if let Some((d, ct)) = decode_signature_image(raw) {
            data.push(d);
            types.push(ct);
        }
    };
    let rich = a.signature_rich.trim();
    if !rich.is_empty()
        && let Some(text) = RichText::parse(rich)
    {
        for i in 0..text.attachment_count() {
            let mut raw = a.signature_images.get(i).cloned().unwrap_or_default();
            if raw.is_empty()
                && let Some(c) = a.signature_canvas.get(i)
            {
                raw = c.data.clone();
            }
            push(&raw, &mut data, &mut types);
        }
    }
    if data.is_empty() {
        for im in &a.signature_canvas {
            push(&im.data, &mut data, &mut types);
        }
        if data.is_empty() {
            for b64 in legacy_signature_images(a) {
                push(&b64, &mut data, &mut types);
            }
        }
    }
    (data, types)
}

/// Decodes a base64 image and sniffs its type; `None` unless it is an image.
pub fn decode_signature_image(b64: &str) -> Option<(Vec<u8>, String)> {
    let clean: String = b64.trim().chars().filter(|c| *c != '\r' && *c != '\n').collect();
    if clean.is_empty() {
        return None;
    }
    let data = base64::engine::general_purpose::STANDARD.decode(clean).ok()?;
    if data.is_empty() {
        return None;
    }
    let ct = sniff_image(&data)?;
    Some((data, ct.to_string()))
}

/// The image types Go's http.DetectContentType recognises.
fn sniff_image(d: &[u8]) -> Option<&'static str> {
    if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if d.starts_with(b"\xFF\xD8\xFF") {
        Some("image/jpeg")
    } else if d.starts_with(b"GIF87a") || d.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if d.len() >= 14 && d.starts_with(b"RIFF") && &d[8..14] == b"WEBPVP" {
        Some("image/webp")
    } else if d.starts_with(b"BM") {
        Some("image/bmp")
    } else if d.starts_with(b"\x00\x00\x01\x00") || d.starts_with(b"\x00\x00\x02\x00") {
        Some("image/x-icon")
    } else {
        None
    }
}

/// Escapes text as HTML, keeping its line breaks.
pub fn text_to_html(s: &str) -> String {
    escape_html(s).replace('\n', "<br>\n")
}

/// Go's html.EscapeString.
pub(crate) fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\'' => out.push_str("&#39;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            _ => out.push(c),
        }
    }
    out
}

fn side(v: f32) -> f32 {
    if !(v > 0.0) || v > 1e5 { 0.0 } else { v }
}

fn safe_link(s: &str) -> String {
    let s = s.trim_matches(|c: char| c <= ' ');
    let scheme: String = s
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .flat_map(char::to_lowercase)
        .collect();
    if ["javascript:", "vbscript:", "data:"].iter().any(|b| scheme.starts_with(b)) {
        return String::new();
    }
    s.to_string()
}

fn parse_css_color(s: &str) -> Option<[u8; 4]> {
    let s = s.trim().to_lowercase();
    if s.is_empty() || s == "transparent" || s == "inherit" || s == "initial" {
        return None;
    }
    if let Some(h) = s.strip_prefix('#') {
        let h: String = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
        if h.len() != 6 && h.len() != 8 {
            return None;
        }
        let v = u32::from_str_radix(&h, 16).ok()?;
        return Some(if h.len() == 8 {
            [(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8]
        } else {
            [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]
        });
    }
    let inner = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb("))?;
    let inner = inner.trim_end_matches(')');
    let parts: Vec<&str> = inner.split([',', ' ', '/']).filter(|p| !p.is_empty()).collect();
    if parts.len() < 3 {
        return None;
    }
    let mut c = [0f64, 0.0, 0.0, 1.0];
    for (i, p) in parts.iter().take(4).enumerate() {
        let mut f: f64 = p.trim_end_matches('%').parse().ok()?;
        if p.ends_with('%') {
            f = f / 100.0 * 255.0;
            if i == 3 {
                f /= 255.0;
            }
        }
        c[i] = f;
    }
    if c[3] <= 0.0 {
        return None;
    }
    let ch = |v: f64| v.clamp(0.0, 255.0) as u8;
    Some([ch(c[0]), ch(c[1]), ch(c[2]), (c[3].min(1.0) * 255.0).round() as u8])
}

fn css_color(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    } else {
        format!("rgba({},{},{},{})", c[0], c[1], c[2], fmt_g(c[3] as f64 / 255.0, 3))
    }
}

/// Go's %g with a precision: significant digits, trailing zeros dropped.
fn fmt_g(v: f64, prec: usize) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let digits = prec as i32 - 1 - v.abs().log10().floor() as i32;
    let s = format!("{:.*}", digits.max(0) as usize, v);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

fn css_family(f: &str) -> String {
    if f.contains([' ', ',']) && !f.contains(['"', '\'']) { format!("'{f}'") } else { f.to_string() }
}

fn write_blocks(b: &mut String, paras: &[RichParagraph]) {
    let mut open: Vec<&'static str> = Vec::new();
    fn close_lists(b: &mut String, open: &mut Vec<&'static str>, depth: usize) {
        while open.len() > depth {
            b.push_str(&format!("</li></{}>", open.pop().unwrap()));
        }
    }
    let mut i = 0;
    while i < paras.len() {
        let p = &paras[i];
        let st = &p.style;
        if st.list == 0 || st.quote {
            close_lists(b, &mut open, 0);
        }
        let align = match st.align {
            1 => r#" style="text-align:center""#,
            2 => r#" style="text-align:right""#,
            _ => "",
        };
        if st.quote {
            let mut quoted = Vec::new();
            let mut j = i;
            while j < paras.len() && paras[j].style.quote {
                let mut q = paras[j].clone();
                q.style.quote = false;
                quoted.push(q);
                j += 1;
            }
            b.push_str("<blockquote>");
            write_blocks(b, &quoted);
            b.push_str("</blockquote>");
            i = j;
            continue;
        } else if st.list != 0 {
            let tag = if st.list == 2 { "ol" } else { "ul" };
            let depth = st.indent.max(0) as usize + 1;
            if open.len() >= depth && open[depth - 1] != tag {
                close_lists(b, &mut open, depth - 1);
            }
            if open.len() >= depth {
                close_lists(b, &mut open, depth);
                b.push_str("</li>");
            } else {
                while open.len() < depth {
                    b.push_str(&format!("<{tag}>"));
                    open.push(tag);
                    if open.len() < depth {
                        b.push_str("<li>");
                    }
                }
            }
            b.push_str(&format!("<li{align}>"));
            if st.list == 3 {
                b.push_str(if st.checked {
                    r#"<input type="checkbox" checked disabled> "#
                } else {
                    r#"<input type="checkbox" disabled> "#
                });
            }
            write_runs(b, &p.runs);
        } else if st.code_block {
            b.push_str("<pre><code>");
            while i < paras.len() && paras[i].style.code_block {
                for r in &paras[i].runs {
                    b.push_str(&escape_html(&r.text));
                }
                if i + 1 < paras.len() && paras[i + 1].style.code_block {
                    b.push('\n');
                }
                i += 1;
            }
            b.push_str("</code></pre>");
            continue;
        } else {
            let tag = if st.heading > 0 { format!("h{}", st.heading.min(6)) } else { "p".into() };
            b.push_str(&format!("<{tag}{align}>"));
            if p.runs.is_empty() {
                b.push_str("<br>");
            }
            write_runs(b, &p.runs);
            b.push_str(&format!("</{tag}>"));
        }
        i += 1;
    }
    close_lists(b, &mut open, 0);
}

fn write_runs(b: &mut String, runs: &[RichRun]) {
    let mut i = 0;
    while i < runs.len() {
        let a = &runs[i].attributes;
        let link = safe_link(&a.link);
        if !link.is_empty() {
            b.push_str(&format!(r#"<a href="{}">"#, escape_html(&link)));
            let l = a.link.clone();
            while i < runs.len() && runs[i].attributes.link == l {
                write_run(b, &runs[i]);
                i += 1;
            }
            b.push_str("</a>");
            continue;
        }
        write_run(b, &runs[i]);
        i += 1;
    }
}

fn write_run(b: &mut String, r: &RichRun) {
    let a = &r.attributes;
    if let Some(at) = &r.attachment {
        let w = at.width.max(1.0);
        let h = at.height.max(1.0);
        b.push_str(&format!(
            r#"<img src="{}" alt="{}" width="{}" height="{}">"#,
            escape_html(&at.url),
            escape_html(&at.name),
            (w + 0.5) as i32,
            (h + 0.5) as i32
        ));
        return;
    }
    let mut style = Vec::new();
    if !a.font.is_empty() {
        style.push(format!("font-family:{}", css_family(&a.font)));
    }
    if a.size > 0.0 {
        style.push(format!("font-size:{}px", fmt_g(a.size as f64, 4)));
    }
    if !a.color.is_empty() {
        style.push(format!("color:{}", a.color));
    }
    if !a.background.is_empty() {
        style.push(format!("background-color:{}", a.background));
    }
    if a.weight > 0 && a.weight != 400 && a.weight != 700 {
        style.push(format!("font-weight:{}", a.weight));
    }
    let mut tags = Vec::new();
    if a.weight == 700 {
        tags.push("b");
    }
    if a.italic {
        tags.push("i");
    }
    if a.underline {
        tags.push("u");
    }
    if a.strikethrough {
        tags.push("s");
    }
    if a.code {
        tags.push("code");
    }
    if !style.is_empty() {
        b.push_str(&format!(r#"<span style="{}">"#, escape_html(&style.join(";"))));
    }
    for t in &tags {
        b.push_str(&format!("<{t}>"));
    }
    b.push_str(&escape_html(&r.text));
    for t in tags.iter().rev() {
        b.push_str(&format!("</{t}>"));
    }
    if !style.is_empty() {
        b.push_str("</span>");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::SignatureImage;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    fn rich_sig() -> String {
        r##"{"paragraphs":[{"style":{},"runs":[{"text":"Bryan","attributes":{"weight":700,"color":"#FF0000"}},{"text":" ","attributes":{}},{"text":"￼","attributes":{},"attachment":{"name":"logo","width":40.4,"height":20}}]},{"style":{"list":1},"runs":[{"text":"item","attributes":{"link":"https://x.y/?a=1&b=2"}}]}]}"##.to_string()
    }

    #[test]
    fn rich_signature_renders_html() {
        let a = Account { signature_rich: rich_sig(), ..Default::default() };
        let h = rich_signature_html(&a);
        assert_eq!(
            h,
            r#"<p><span style="color:#ff0000"><b>Bryan</b></span> <img src="cid:signature-image-0" alt="logo" width="40" height="20"></p><ul><li><a href="https://x.y/?a=1&amp;b=2">item</a></li></ul>"#
        );
        assert_eq!(inline_image_count(&a), 1);
    }

    #[test]
    fn renumber_collects_data() {
        let mut t = RichText::parse(&rich_sig()).unwrap();
        t.paragraphs[0].runs[2].attachment.as_mut().unwrap().data = Some("AAA".into());
        let mut imgs = Vec::new();
        let r = renumber_signature_attachments(&t, &mut imgs);
        assert_eq!(imgs, ["AAA"]);
        assert_eq!(r.paragraphs[0].runs[2].attachment.as_ref().unwrap().url, "cid:signature-image-0");
        let json = serde_json::to_string(&r).unwrap();
        assert!(!json.contains("AAA") && json.contains("\"url\":\"cid:signature-image-0\""));
    }

    #[test]
    fn compose_html_replaces_plain_signature() {
        let a = Account { signature: "-- Bryan".into(), signature_html: "<b>Bryan</b>".into(), ..Default::default() };
        let (h, rich) = compose_html(&a, "Hi <you>\n-- Bryan\nPS");
        assert!(rich);
        assert!(h.starts_with("Hi &lt;you&gt;<br>\n<div style="), "{h}");
        assert!(h.ends_with("</div><br>\nPS"), "{h}");
        let plain = Account::default();
        assert_eq!(compose_html(&plain, "a\nb"), ("a<br>\nb".to_string(), false));
    }

    #[test]
    fn signature_images() {
        assert!(decode_signature_image("").is_none());
        assert!(decode_signature_image("aGVsbG8=").is_none());
        let (d, ct) = decode_signature_image(PNG).unwrap();
        assert_eq!(ct, "image/png");
        assert!(!d.is_empty());

        let a = Account {
            signature: "sig".into(),
            signature_canvas: vec![SignatureImage { data: PNG.into(), width: 10.0, ..Default::default() }],
            ..Default::default()
        };
        let (data, types) = signature_image_parts(&a);
        assert_eq!((data.len(), types[0].as_str()), (1, "image/png"));
        let h = signature_html(&a);
        assert!(h.contains(r#"<br><img src="cid:signature-image-0" width="60""#), "{h}");

        let legacy = Account { signature_image: PNG.into(), ..Default::default() };
        assert_eq!(signature_image_parts(&legacy).0.len(), 1);
    }

    #[test]
    fn colors() {
        assert_eq!(parse_css_color("#abc").map(css_color).unwrap(), "#aabbcc");
        assert_eq!(parse_css_color("rgba(1,2,3,0.5)").map(css_color).unwrap(), "rgba(1,2,3,0.502)");
        assert!(parse_css_color("transparent").is_none());
        assert_eq!(fmt_g(13.5, 4), "13.5");
        assert_eq!(fmt_g(14.0, 4), "14");
    }
}
