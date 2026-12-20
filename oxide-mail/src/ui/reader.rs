//! The reader (app.go reader 1618-1632, messageView 1633-1723,
//! attachmentSection 1724-1772, messageHTMLDoc 2871-2897; attachments.go
//! previewAttachment/downloadAttachment; logos.go senderAvatar/senderLogo,
//! in `reader/logos.rs`).
//!
//! Go shows HTML mail in a WebView2. GPUI has no web view, so the HTML is
//! drawn by gpui-base's rich text view on the same canvas Go's wrapper
//! paints (dark `#15161c`, or white for newsletters that declare a white
//! canvas), with the same forced text and link colors. Layout tables are
//! flattened into blocks; images (data URIs and remote ones, which the web
//! view would load too) are fetched in the background.

mod logos;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};

use base64::Engine as _;
use gpui::prelude::*;
use gpui::*;
use gpui_component::scroll::ScrollableElement;

use super::MainView;
use super::kit::*;
use crate::core::{self, Account, Message, SHARED};
use crate::state::{format_bytes, long_date};
use crate::theme::{self, Color};

/// The most a remote image in a message may be.
const IMAGE_LIMIT: u64 = 16 << 20;
/// How many remote images one message may load.
const MAX_REMOTE_IMAGES: usize = 80;

/// A message image: loading, decoded, or unusable.
#[derive(Clone)]
enum Img {
    Loading,
    Ready(Arc<Image>),
    Failed,
}

type Images = Arc<Mutex<HashMap<String, Img>>>;

/// A fetched attachment waiting for the UI to open or save it.
enum AttDone {
    Preview(String, Vec<u8>),
    Download(String, Vec<u8>),
}

/// The HTML body as the reader draws it (messageHTMLDoc's colors).
struct Doc {
    html: SharedString,
    fg: Color,
    bg: Color,
    link: Color,
}

/// The reader's own view state.
pub struct ReaderUi {
    seen_body: u64,
    logos: logos::Logos,
    doc: Option<Doc>,
    images: Images,
    att_done: Arc<Mutex<Vec<AttDone>>>,
    cx: AsyncApp,
    view: WeakEntity<MainView>,
}

impl ReaderUi {
    pub fn new(_window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let view = cx.weak_entity();
        let acx = cx.to_async();
        ReaderUi {
            seen_body: u64::MAX,
            logos: logos::Logos::new(acx.clone(), view.clone()),
            doc: None,
            images: Images::default(),
            att_done: Arc::default(),
            cx: acx,
            view,
        }
    }
}

impl MainView {
    pub(super) fn sync_reader(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.reader.seen_body != self.s.body_seq {
            self.reader.seen_body = self.s.body_seq;
            self.load_doc();
        }
        let done = std::mem::take(&mut *self.reader.att_done.lock().unwrap_or_else(|e| e.into_inner()));
        for d in done {
            match d {
                AttDone::Preview(name, data) => self.open_attachment(name, data, cx),
                AttDone::Download(name, data) => self.save_attachment(name, data, cx),
            }
        }
    }

    /// Rebuilds the HTML view for the body the state now shows (Go's
    /// readerView.Page().LoadHTML(messageHTMLDoc(..))).
    fn load_doc(&mut self) {
        let images = Images::default();
        self.reader.images = images.clone();
        if self.s.body_html.is_empty() {
            self.reader.doc = None;
            return;
        }
        let doc = message_html_doc(&self.s.body_html, &self.s.acct);
        let (fg, bg, link) = reader_colors(&doc);
        let html = flatten_tables(&doc);
        let mut remote = vec![];
        {
            let mut map = images.lock().unwrap_or_else(|e| e.into_inner());
            for src in image_sources(&html) {
                if map.contains_key(&src) {
                    continue;
                }
                let lower = src.to_ascii_lowercase();
                if lower.starts_with("data:") {
                    map.insert(src.clone(), decode_data_url(&src).map(Img::Ready).unwrap_or(Img::Failed));
                } else if (lower.starts_with("https://") || lower.starts_with("http://")) && remote.len() < MAX_REMOTE_IMAGES {
                    map.insert(src.clone(), Img::Loading);
                    remote.push(src);
                } else {
                    map.insert(src.clone(), Img::Failed);
                }
            }
        }
        for url in remote {
            let (images, view) = (images.clone(), self.reader.view.clone());
            self.reader
                .cx
                .spawn(async move |cx| {
                    let u = url.clone();
                    let img = cx
                        .background_executor()
                        .spawn(async move { logos::http_get(&u, false, IMAGE_LIMIT).and_then(|b| image_from_bytes(b, "")) })
                        .await;
                    images.lock().unwrap_or_else(|e| e.into_inner()).insert(url, img.map(Img::Ready).unwrap_or(Img::Failed));
                    let _ = view.update(cx, |_, cx| cx.notify());
                })
                .detach();
        }
        self.reader.doc = Some(Doc { html: html.into(), fg, bg, link });
    }

    /// senderAvatar: the sender's brand logo when BIMI or its favicon
    /// provides one, and the initials avatar otherwise.
    pub fn sender_avatar(&self, name: &str, addr: &str, size: f32) -> AnyElement {
        let Some((image, vector)) = self.reader.logos.get(addr, || self.s.store.logos_dir()) else {
            let who = if name.trim().is_empty() { addr } else { name };
            return avatar(who, size, &self.pal).into_any_element();
        };
        // BIMI logos are designed to fill their square; favicons usually
        // carry padding of their own and look better smaller.
        let scale = if vector { 0.82 } else { 0.6 };
        div()
            .size(px(size))
            .flex_none()
            .rounded(px(size / 2.))
            .bg(hx(Color::hex("#ffffff")))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .child(img(ImageSource::Image(image)).size(px(size * scale)).object_fit(ObjectFit::Contain))
            .into_any_element()
    }

    /// messageView.
    pub(super) fn render_message(&mut self, m: &Message, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let mut toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .px(px(14.))
            .py(px(8.))
            .flex_none()
            .child(action_button("reply", &p, "reply", "Reply").on_click(cx.listener(|this, _, _, cx| {
                this.s.reply();
                cx.notify();
            })))
            .child(action_button("replyAll", &p, "reply", "Reply all").on_click(cx.listener(|this, _, _, cx| {
                this.s.reply_all();
                cx.notify();
            })))
            .child(action_button("forward", &p, "sent", "Forward").on_click(cx.listener(|this, _, _, cx| {
                this.s.forward();
                cx.notify();
            })));
        if self.s.config.theme.debug {
            let text = if self.s.view_as_text { "View as HTML" } else { "View as text" };
            toolbar = toolbar.child(action_button("toggleText", &p, "eye", text).on_click(cx.listener(|this, _, _, cx| {
                this.s.view_as_text = !this.s.view_as_text;
                cx.notify();
            })));
        }
        let root = div().size_full().flex().flex_col().child(toolbar).child(hdivider(&p));
        if self.s.body_loading && self.s.body_uid == m.uid {
            return root
                .child(div().flex_1().flex().items_center().justify_center().child(label("Loading message…", 13., 400., p.muted)))
                .into_any_element();
        }
        let header = self.message_header(m, 0.);
        let seq = self.s.body_seq;
        if let Some(doc) = self.reader.doc.as_ref().filter(|_| !self.s.body_html.is_empty() && !self.s.view_as_text) {
            let images = self.reader.images.clone();
            let style = gpui_base::TextViewStyle::default()
                .with_foreground(hx(doc.fg))
                .with_muted_foreground(hx(doc.fg))
                .with_link(hx(doc.link))
                .with_link_hover(hx(doc.link))
                .with_border(hx(doc.fg.alpha(0.18)))
                // The web view's default heading sizes (2em, 1.5em, 1.17em…), bold.
                .with_heading(|level| {
                    let em = [2.0, 1.5, 1.17, 1.0, 0.83, 0.67][(level.clamp(1, 6) - 1) as usize];
                    StyleRefinement::default().text_size(px(14. * em)).font_weight(FontWeight::BOLD)
                })
                .with_dark(doc.bg != Color::hex("#ffffff"));
            let view = gpui_base::TextView::html(ElementId::Name(format!("reader-html:{seq}").into()), doc.html.clone())
                .style(style)
                .image_source(move |uri| image_source(&images, uri.as_ref()));
            let canvas = div()
                .id(ElementId::Name(format!("reader-web:{seq}").into()))
                .size_full()
                .p(px(12.))
                .text_size(px(14.))
                .font_family("Segoe UI")
                .text_color(hx(doc.fg))
                .child(view)
                .overflow_y_scrollbar();
            return root
                .child(div().flex().flex_col().px(px(20.)).py(px(12.)).flex_none().child(header))
                .child(hdivider(&p))
                .child(div().relative().flex_1().min_h(px(100.)).bg(hx(doc.bg)).child(canvas))
                .children(self.attachment_section(m, cx))
                .into_any_element();
        }
        let body = if self.s.body.is_empty() {
            label("(This message has no text content.)", 13., 400., p.muted).into_any_element()
        } else {
            div()
                .text_size(px(13.5))
                .line_height(relative(1.65))
                .text_color(hx(theme::body_color(&p)))
                .child(
                    gpui_base::TextView::html(ElementId::Name(format!("reader-text:{seq}").into()), plain_to_html(&self.s.body))
                        .style(gpui_base::TextViewStyle::default().with_foreground(hx(theme::body_color(&p))).with_paragraph_gap(rems(0.))),
                )
                .into_any_element()
        };
        let column = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .px(px(32.))
            .py(px(26.))
            .max_w(px(760.))
            .child(self.message_header(m, 16.))
            .child(hdivider(&p))
            .child(body)
            .children(self.attachment_section(m, cx));
        root.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(div().id(ElementId::Name(format!("reader-scroll:{seq}").into())).size_full().child(column).overflow_y_scrollbar()),
        )
        .into_any_element()
    }

    /// The subject and the sender block both body views share.
    /// `gap` separates the subject from the sender, as the column around
    /// them does in Go (16 in the text view, none above the HTML view).
    fn message_header(&self, m: &Message, gap: f32) -> Div {
        let p = &self.pal;
        let mut who = div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .min_w_0()
            .child(label_trunc(m.from_name.clone(), 13.5, 600., p.text))
            .child(label_trunc(m.from_addr.clone(), 11.5, 400., p.muted));
        if self.s.folder == SHARED {
            let (r, g, b) = self.s.account_color(&m.folder);
            let c = Color::rgb(r, g, b);
            who = who.child(div().flex().flex_row().items_center().gap(px(6.)).child(dot(c, 8.)).child(label_trunc(m.folder.clone(), 11.5, 400., c)));
        }
        if !m.to.is_empty() {
            who = who.child(label_trunc(format!("To: {}", m.to.join(", ")), 11.5, 400., p.muted));
        }
        who = who.child(label(long_date(m), 11., 400., p.muted));
        div()
            .flex()
            .flex_col()
            .gap(px(gap))
            .child(div().text_size(px(21.)).font_weight(w(700.)).line_height(relative(1.3)).text_color(hx(p.text)).child(m.subject.clone()))
            .child(div().flex().flex_row().items_center().gap(px(12.)).child(self.sender_avatar(&m.from_name, &m.from_addr, 38.)).child(who))
    }

    /// attachmentSection: the files of a message, each in a quiet card with
    /// its actions on the right.
    fn attachment_section(&self, m: &Message, cx: &mut Context<Self>) -> Option<AnyElement> {
        if m.attachments.is_empty() {
            return None;
        }
        let p = &self.pal;
        let head = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.))
            .child(icon("attachment", 13., p.muted))
            .child(label("Attachments", 12., 600., p.text).flex_1())
            .child(label(m.attachments.len().to_string(), 10., 600., p.muted).px(px(7.)).py(px(2.)).rounded(px(99.)).bg(hx(p.field)));
        let mut col = div().w_full().flex().flex_col().gap(px(6.)).pt(px(10.)).px(px(12.)).pb(px(4.)).child(head);
        for (i, att) in m.attachments.iter().enumerate() {
            let hover = p.hover;
            let (m1, a1, m2, a2) = (m.clone(), att.clone(), m.clone(), att.clone());
            col = col.child(
                div()
                    .id(eid("att", &format!("{i}:{}", att.name)))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(9.))
                    .bg(hx(p.field))
                    .border_1()
                    .border_color(hx(p.border))
                    .hover(move |s| s.bg(hx(hover)))
                    .child(div().size(px(30.)).flex_none().rounded(px(8.)).bg(hx(p.hover)).flex().items_center().justify_center().child(icon("attachment", 14., p.muted)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(label_trunc(att.name.clone(), 11.5, 560., p.text))
                            .child(label(format_bytes(att.size as u64), 9.5, 400., p.muted)),
                    )
                    .child(small_button(eid("preview", &format!("{i}:{}", att.name)), p, "Preview").on_click(cx.listener(move |this, _, _, cx| {
                        this.preview_attachment(&m1, &a1);
                        cx.notify();
                    })))
                    .child(small_button(eid("dl", &format!("{i}:{}", att.name)), p, "Download").on_click(cx.listener(move |this, _, _, cx| {
                        this.download_attachment(&m2, &a2);
                        cx.notify();
                    }))),
            );
        }
        Some(div().w_full().flex().flex_col().flex_none().child(hdivider(p)).child(col).into_any_element())
    }

    /// previewAttachment: fetches the file, writes it to the temp folder and
    /// opens it with the system's default app.
    fn preview_attachment(&mut self, m: &Message, att: &core::Attachment) {
        let (q, name) = (self.reader.att_done.clone(), att.name.clone());
        self.s.fetch_attachment(m, att, move |s, res| match res {
            Ok(data) => q.lock().unwrap_or_else(|e| e.into_inner()).push(AttDone::Preview(name, data)),
            Err(e) => s.err_msg = e,
        });
    }

    /// downloadAttachment: fetches the file, then asks where to save it.
    fn download_attachment(&mut self, m: &Message, att: &core::Attachment) {
        let (q, name) = (self.reader.att_done.clone(), att.name.clone());
        self.s.fetch_attachment(m, att, move |s, res| match res {
            Ok(data) => q.lock().unwrap_or_else(|e| e.into_inner()).push(AttDone::Download(name, data)),
            Err(e) => s.err_msg = e,
        });
    }

    fn open_attachment(&mut self, name: String, data: Vec<u8>, cx: &mut Context<Self>) {
        let path = std::env::temp_dir().join(safe_file_name(&name));
        match std::fs::write(&path, data) {
            Ok(()) => cx.open_with_system(&path),
            Err(e) => self.s.err_msg = e.to_string(),
        }
    }

    fn save_attachment(&mut self, name: String, data: Vec<u8>, cx: &mut Context<Self>) {
        let dir = default_save_dir();
        let rx = cx.prompt_for_new_path(&dir, Some(&safe_file_name(&name)));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let res = std::fs::write(&path, data);
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        let base = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        this.s.note = format!("Saved {base}");
                    }
                    Err(e) => this.s.err_msg = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// actionButton: a bordered surface button with an icon and a label.
fn action_button(id: &str, p: &theme::Palette, ic: &str, text: &str) -> Stateful<Div> {
    let hover = p.hover;
    button_base(eid("action", id))
        .px(px(10.))
        .py(px(6.))
        .gap(px(6.))
        .rounded(px(8.))
        .bg(hx(p.field))
        .border_1()
        .border_color(hx(p.border))
        .hover(move |s| s.bg(hx(hover)))
        .child(icon(ic, 14., p.text))
        .child(label(text.to_string(), 12., 500., p.text))
}

/// MyGo's plain Button with Padding(4, 10).Radius(6).
fn small_button(id: ElementId, p: &theme::Palette, text: &str) -> Stateful<Div> {
    let hover = p.hover.mix(p.text, 0.06);
    button_base(id)
        .px(px(10.))
        .py(px(4.))
        .rounded(px(6.))
        .bg(hx(p.hover))
        .border_1()
        .border_color(hx(p.border))
        .hover(move |s| s.bg(hx(hover)))
        .child(label(text.to_string(), 12., 500., p.text))
}

fn safe_file_name(name: &str) -> String {
    let base = std::path::Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let base: String = base.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    if base.trim().is_empty() { "attachment".into() } else { base }
}

fn default_save_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dl = home.join("Downloads");
    if dl.is_dir() { dl } else { home }
}

// ------------------------------------------------------------ the body ---

/// messageHTMLDoc wraps an email's HTML for the reader. Many HTML mails
/// hard-code a dark text colour; a stylesheet rule with !important wins
/// over those, so text stays readable; links keep their own accent.
/// Newsletters that declare a white canvas get a light wrapper instead.
pub fn message_html_doc(html_body: &str, acct: &Account) -> String {
    let body = resolve_signature_cids(html_body, acct);
    let (fg, bg, link) = if html_has_light_background(&body) {
        ("#1a1a1a", "#ffffff", "#1558d6")
    } else {
        ("#e7e7ea", "#15161c", "#7db4ff")
    };
    let css = format!(
        r#"body{{font-family:"Segoe UI",Arial,sans-serif;font-size:14px;margin:12px;word-wrap:break-word;background:{bg};color:{fg};}}body,body *{{color:{fg}!important;}}a,a *{{color:{link}!important;}}img{{max-width:100%;height:auto;}}"#
    );
    format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>{css}</style></head><body>{body}</body></html>")
}

/// The wrapper's text, canvas and link colors, read back from the doc.
fn reader_colors(doc: &str) -> (Color, Color, Color) {
    let head = doc.split("</style>").next().unwrap_or_default();
    if head.contains("background:#ffffff;") {
        (Color::hex("#1a1a1a"), Color::hex("#ffffff"), Color::hex("#1558d6"))
    } else {
        (Color::hex("#e7e7ea"), Color::hex("#15161c"), Color::hex("#7db4ff"))
    }
}

/// htmlHasLightBackground spots the common way newsletters declare a white
/// canvas, so their own dark text is kept rather than inverted.
pub fn html_has_light_background(html: &str) -> bool {
    let s = html.to_lowercase();
    [
        r##"bgcolor="#ffffff""##, "bgcolor='#ffffff'", r##"bgcolor="#fff""##, r#"bgcolor="white""#,
        "background:#fff", "background: #fff", "background:#ffffff", "background: #ffffff",
        "background-color:#fff", "background-color: #fff", "background-color:#ffffff",
        "background-color: #ffffff", "background:white", "background-color:white",
    ]
    .iter()
    .any(|n| s.contains(n))
}

/// resolveSignatureCIDs: cid:signature-image-N references become data URLs.
fn resolve_signature_cids(html: &str, a: &Account) -> String {
    if !html.contains("cid:signature-image-") {
        return html.to_string();
    }
    let (data, types) = crate::mail::signature_image_parts(a);
    let mut html = html.to_string();
    for (i, (d, t)) in data.iter().zip(types.iter()).enumerate() {
        let du = format!("data:{t};base64,{}", base64::engine::general_purpose::STANDARD.encode(d));
        html = html.replace(&format!("cid:signature-image-{i}"), &du);
    }
    html
}

/// Mail lays out with tables; the rich text view would draw them as grids,
/// so their rows and cells become plain blocks. Data tables (a header cell,
/// no table or image inside) stay tables, as the web view shows them.
fn flatten_tables(html: &str) -> String {
    static RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)<(/?)(table|tbody|thead|tfoot|tr|td|th|img)\b").unwrap());
    struct Tbl {
        th: bool,
        layout: bool,
    }
    let mut tables: Vec<Tbl> = vec![];
    let mut stack: Vec<usize> = vec![];
    // Each table tag with the table it belongs to.
    let mut owners: Vec<(std::ops::Range<usize>, bool, Option<usize>)> = vec![];
    for c in RE.captures_iter(html) {
        let close = !c[1].is_empty();
        let name = c[2].to_ascii_lowercase();
        let whole = c.get(0).unwrap().range();
        match (name.as_str(), close) {
            ("img", _) => {
                if let Some(&t) = stack.last() {
                    tables[t].layout = true;
                }
                continue;
            }
            ("table", false) => {
                for &t in &stack {
                    tables[t].layout = true;
                }
                tables.push(Tbl { th: false, layout: false });
                stack.push(tables.len() - 1);
                owners.push((whole, close, stack.last().copied()));
                continue;
            }
            ("table", true) => {
                owners.push((whole, close, stack.pop()));
                continue;
            }
            ("th", false) => {
                if let Some(&t) = stack.last() {
                    tables[t].th = true;
                }
            }
            _ => {}
        }
        owners.push((whole, close, stack.last().copied()));
    }
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    for (r, close, owner) in owners {
        let keep = owner.is_some_and(|t| tables[t].th && !tables[t].layout);
        if keep {
            continue;
        }
        out.push_str(&html[at..r.start]);
        out.push_str(if close { "</div" } else { "<div" });
        at = r.end;
    }
    out.push_str(&html[at..]);
    out
}

/// The `src` of every `<img>`, entity-decoded as the parser will see it.
fn image_sources(html: &str) -> Vec<String> {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?is)<img\b[^>]*?\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap()
    });
    RE.captures_iter(html)
        .filter_map(|c| c.get(1).or(c.get(2)).or(c.get(3)))
        .map(|m| html_escape::decode_html_entities(m.as_str().trim()).into_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

fn image_source(images: &Images, uri: &str) -> ImageSource {
    let state = images.lock().unwrap_or_else(|e| e.into_inner()).get(uri).cloned();
    match state {
        Some(Img::Ready(image)) => ImageSource::Image(image),
        Some(Img::Loading) => ImageSource::Custom(Arc::new(|_, _| None)),
        _ => ImageSource::Custom(Arc::new(|_, _| Some(Err(anyhow::anyhow!("image unavailable").into())))),
    }
}

fn decode_data_url(url: &str) -> Option<Arc<Image>> {
    let rest = &url[5..];
    let (meta, payload) = rest.split_once(',')?;
    let mime = meta.split(';').next().unwrap_or_default().to_ascii_lowercase();
    let bytes = if meta.to_ascii_lowercase().ends_with(";base64") {
        let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD.decode(clean.trim_end_matches('=')).ok().or_else(|| {
            base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean.trim_end_matches('=')).ok()
        })?
    } else {
        percent_decode(payload)
    };
    image_from_bytes(bytes, &mime)
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("x"), 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// An image GPUI can draw from fetched bytes.
fn image_from_bytes(bytes: Vec<u8>, mime: &str) -> Option<Arc<Image>> {
    let format = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => ImageFormat::Png,
        Ok(image::ImageFormat::Jpeg) => ImageFormat::Jpeg,
        Ok(image::ImageFormat::Gif) => ImageFormat::Gif,
        Ok(image::ImageFormat::WebP) => ImageFormat::Webp,
        Ok(image::ImageFormat::Bmp) => ImageFormat::Bmp,
        Ok(image::ImageFormat::Tiff) => ImageFormat::Tiff,
        Ok(image::ImageFormat::Ico) => ImageFormat::Ico,
        _ if mime.contains("svg") || bytes.windows(4).any(|w| w == b"<svg") => ImageFormat::Svg,
        _ => return None,
    };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

/// The plain body as markup that keeps its line breaks and spacing.
fn plain_to_html(s: &str) -> String {
    let lines: Vec<String> = s
        .replace("\r\n", "\n")
        .split('\n')
        .map(|l| {
            let esc = html_escape::encode_text(l).replace('\t', "    ");
            let mut out = String::with_capacity(esc.len());
            let mut prev_space = true;
            for c in esc.chars() {
                if c == ' ' && prev_space {
                    out.push_str("&nbsp;");
                } else {
                    out.push(c);
                }
                prev_space = c == ' ';
            }
            out
        })
        .collect();
    format!("<p>{}</p>", lines.join("<br>"))
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui's glob exports its own `test` attribute; use the standard one.
    use std::prelude::rust_2024::test;

    #[test]
    fn html_doc_forces_readable_text() {
        let doc = message_html_doc(
            r##"<html><body style="color:#000000"><div style="color:#222">Hello</div><a href="#">link</a></body></html>"##,
            &Account::default(),
        );
        for want in ["background:#15161c", "color:#e7e7ea!important", "a,a *{color:#7db4ff!important;}"] {
            assert!(doc.contains(want), "{want}: {doc}");
        }
        assert_eq!(reader_colors(&doc).1, Color::hex("#15161c"));
    }

    #[test]
    fn html_doc_keeps_light_newsletters_light() {
        let doc = message_html_doc(r##"<body bgcolor="#ffffff"><p style="color:#333">Hello</p></body>"##, &Account::default());
        for want in ["background:#ffffff", "color:#1a1a1a!important"] {
            assert!(doc.contains(want), "{want}: {doc}");
        }
        assert_eq!(reader_colors(&doc).1, Color::hex("#ffffff"));
    }

    #[test]
    fn tables_flatten_and_images_are_found() {
        let h = r#"<TABLE width=1><tr><td><img src="https://x.y/a.png?a=1&amp;b=2"></td><th>t</th></tr></table><thead>"#;
        let f = flatten_tables(h);
        assert_eq!(f, r#"<div width=1><div><div><img src="https://x.y/a.png?a=1&amp;b=2"></div><div>t</div></div></div><div>"#);
        assert_eq!(image_sources(&f), vec!["https://x.y/a.png?a=1&b=2".to_string()]);
        // A data table stays a table; the layout table around it does not.
        let h = "<table><tr><td><table><tr><th>A</th></tr><tr><td>1</td></tr></table></td></tr></table>";
        assert_eq!(
            flatten_tables(h),
            "<div><div><div><table><tr><th>A</th></tr><tr><td>1</td></tr></table></div></div></div>"
        );
    }

    #[test]
    fn data_urls_decode() {
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
        assert!(decode_data_url(png).is_some());
        assert!(decode_data_url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg'/%3E").is_some());
        assert!(decode_data_url("data:text/plain,hello").is_none());
    }

    #[test]
    fn plain_text_keeps_spacing() {
        assert_eq!(plain_to_html("a  b\n <x>"), "<p>a &nbsp;b<br>&nbsp;&lt;x&gt;</p>");
        assert_eq!(safe_file_name(r"..\evil/na:me.pdf"), "na_me.pdf");
    }
}
