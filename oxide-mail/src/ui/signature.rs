//! The signature editor (signature_editor.go: signatureDoc 90-175,
//! insertSignatureImage 272-350, saveSignature 351-372,
//! signatureEditorView 425-542, image resize/remove 543-607).
//!
//! The document, the editor entity and the formatting bar are shared with
//! compose in `richedit.rs`; this file loads and saves the account's
//! signature and draws the editor in Settings.

use std::path::PathBuf;

use base64::Engine;
use gpui::prelude::*;
use gpui::*;

use super::MainView;
use super::kit::*;
use super::richedit::{OBJ, RichBar, RichDoc, Which, b64, image_dims};
use crate::core::Account;
use crate::mail::{RichAttachment, RichParagraph, RichRun, RichText, decode_signature_image, renumber_signature_attachments};
use crate::state::State;
use crate::theme::Color;
/// The largest picture a signature takes, as Go's picker allows.
const MAX_IMAGE_BYTES: usize = 500 * 1024;

// ------------------------------------------------------ load and save ---

/// The plain text of a rich text, without its images (PlainText).
pub fn rich_plain(t: &RichText) -> String {
    t.paragraphs
        .iter()
        .map(|p| p.runs.iter().map(|r| r.text.replace(OBJ, "")).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The document of an account's signature (signatureDoc), and the image
/// bytes to persist when they only came from an old canvas signature.
pub fn load_signature(acct: &Account) -> (RichDoc, Option<Vec<String>>) {
    let mut text = RichText {
        paragraphs: acct
            .signature
            .split('\n')
            .map(|l| {
                let l = l.trim_end_matches('\r');
                RichParagraph {
                    runs: if l.is_empty() { vec![] } else { vec![RichRun { text: l.into(), ..Default::default() }] },
                    ..Default::default()
                }
            })
            .collect(),
        ..Default::default()
    };
    let mut persist = None;
    let rich = acct.signature_rich.trim();
    if !rich.is_empty()
        && let Some(mut saved) = RichText::parse(rich)
    {
        // The JSON has no image bytes: match them up from the account, or
        // from an old canvas signature.
        let mut imgs = acct.signature_images.clone();
        let mut from_canvas = false;
        if imgs.is_empty() {
            imgs = acct.signature_canvas.iter().map(|c| c.data.clone()).collect();
            from_canvas = !imgs.is_empty();
        }
        let mut i = 0;
        for r in saved.paragraphs.iter_mut().flat_map(|p| p.runs.iter_mut()) {
            let Some(att) = &mut r.attachment else { continue };
            if i < imgs.len() && att.data.is_none() {
                att.data = Some(imgs[i].clone());
            }
            i += 1;
            if let Some((w, h)) = att.data.as_deref().and_then(b64).and_then(|raw| image_dims(&raw)) {
                if att.width <= 0.0 || att.height <= 0.0 {
                    att.width = w as f32;
                    att.height = h as f32;
                }
                if att.width > 400.0 {
                    att.height *= 400.0 / att.width;
                    att.width = 400.0;
                }
                if att.width < 1.0 {
                    att.width = 1.0;
                    att.height = 1.0;
                }
            }
        }
        let saved = renumber_signature_attachments(&saved, &mut Vec::new());
        if from_canvas {
            let data: Vec<String> = saved
                .paragraphs
                .iter()
                .flat_map(|p| &p.runs)
                .filter_map(|r| r.attachment.as_ref())
                .map(|a| a.data.clone().unwrap_or_default())
                .collect();
            if !data.is_empty() {
                persist = Some(data);
            }
        }
        text = saved;
    }
    // Legacy canvas images go inline, each on a line of its own.
    if !acct.signature_canvas.is_empty() && text.attachment_count() == 0 {
        for im in &acct.signature_canvas {
            let Some((raw, _)) = decode_signature_image(&im.data) else { continue };
            let Some((w, h)) = image_dims(&raw) else { continue };
            let (mut w, mut h) = (w as f32, h as f32);
            if w > 240.0 {
                h *= 240.0 / w;
                w = 240.0;
            }
            if w < 1.0 {
                w = 1.0;
                h = 1.0;
            }
            let data = base64::engine::general_purpose::STANDARD.encode(&raw);
            text.paragraphs.push(RichParagraph {
                runs: vec![RichRun {
                    text: OBJ.to_string(),
                    attachment: Some(RichAttachment { width: w, height: h, data: Some(data), ..Default::default() }),
                    ..Default::default()
                }],
                ..Default::default()
            });
        }
    }
    (RichDoc::new(&text), persist)
}

/// saveSignature: the rich JSON, the image bytes in order, and the plain
/// text compose inserts go into the account, which is saved.
pub fn save_signature(s: &mut State, text: &RichText) {
    let mut imgs = vec![];
    let ren = renumber_signature_attachments(text, &mut imgs);
    if let Ok(json) = serde_json::to_string(&ren) {
        s.acct.signature_rich = json;
    }
    s.acct.signature_images = imgs;
    s.acct.signature_html.clear();
    s.acct.signature = rich_plain(&ren);
    if let Some(i) = s.config.active_index()
        && s.config.accounts[i].email == s.acct.email
    {
        s.config.accounts[i] = s.acct.clone();
    }
    s.save();
}

// ------------------------------------------------------------- settings ---

/// The signature editor's view state in the main view.
pub struct SignatureUi {
    pub bar: RichBar,
    /// The account whose signature is loaded, and the version last saved.
    email: String,
    saved: u64,
}

impl SignatureUi {
    pub fn new(window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let bar = RichBar::new(Which::Sig, "Your name, role, phone or website", 100., false, window, cx);
        SignatureUi { bar, email: String::new(), saved: 0 }
    }
}

impl MainView {
    /// Loads the signed-in account's signature the first time it is shown.
    fn ensure_sig_doc(&mut self, cx: &mut Context<Self>) {
        if self.sig.email == self.s.acct.email {
            return;
        }
        let (doc, persist) = load_signature(&self.s.acct);
        if let Some(imgs) = persist {
            self.s.acct.signature_images = imgs;
            if let Some(i) = self.s.config.active_index()
                && self.s.config.accounts[i].email == self.s.acct.email
            {
                self.s.config.accounts[i] = self.s.acct.clone();
            }
            self.s.save();
        }
        self.sig.email = self.s.acct.email.clone();
        self.sig.saved = doc.version;
        self.sig.bar.color = Color::hex("#111111");
        self.sig.bar.color_open = false;
        self.sig.bar.editor.update(cx, |ed, cx| {
            ed.set_doc(doc);
            cx.notify();
        });
    }

    pub(super) fn save_sig(&mut self, cx: &mut Context<Self>) {
        let (rich, v) = {
            let ed = self.sig.bar.editor.read(cx);
            (ed.doc.to_rich(), ed.doc.version)
        };
        save_signature(&mut self.s, &rich);
        self.sig.saved = v;
    }

    /// Runs a toolbar command on the document and saves the signature.
    fn sig_edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut RichDoc)) {
        self.rich_edit(Which::Sig, cx, f);
    }

    /// insertSignatureImage: picked pictures go in at the caret.
    fn insert_sig_images(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.ensure_sig_doc(cx);
        self.sig.bar.editor.update(cx, |ed, cx| {
            for path in paths {
                let Ok(data) = std::fs::read(&path) else { continue };
                if data.len() > MAX_IMAGE_BYTES {
                    continue;
                }
                let encoded = base64::engine::general_purpose::STANDARD.encode(&data);
                if decode_signature_image(&encoded).is_none() {
                    continue;
                }
                let Some((w, h)) = image_dims(&data) else { continue };
                let (mut w, mut h) = (w as f32, h as f32);
                if w > 80.0 {
                    h *= 80.0 / w;
                    w = 80.0;
                }
                if w < 1.0 {
                    w = 1.0;
                    h = 1.0;
                }
                ed.doc.insert_image(RichAttachment { width: w, height: h, data: Some(encoded), ..Default::default() });
            }
            cx.notify();
        });
        self.save_sig(cx);
    }

    fn pick_sig_images(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Insert".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.insert_sig_images(paths, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// signatureEditorView: the formatting bar, the page, the selected
    /// image's tools and the note under it.
    pub(super) fn render_signature_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_sig_doc(cx);
        // Typing edits the document; keep the account in step.
        if self.sig.bar.editor.read(cx).doc.version != self.sig.saved {
            self.save_sig(cx);
        }
        let p = self.pal.clone();
        let (can_undo, can_redo, image) = {
            let d = &self.sig.bar.editor.read(cx).doc;
            (d.can_undo(), d.can_redo(), d.image_target().is_some())
        };
        let toolbar = self
            .rich_toolbar(Which::Sig, cx)
            .child(plain_button("sig-insert-image", &p, "Insert image", "image").on_click(cx.listener(|this, _, _, cx| {
                this.pick_sig_images(cx);
            })))
            .child(ghost_button("sig-undo", &p, "Undo", "").on_click(cx.listener(move |this, _, _, cx| {
                if can_undo {
                    this.sig_edit(cx, RichDoc::undo);
                    cx.notify();
                }
            })))
            .child(ghost_button("sig-redo", &p, "Redo", "").on_click(cx.listener(move |this, _, _, cx| {
                if can_redo {
                    this.sig_edit(cx, RichDoc::redo);
                    cx.notify();
                }
            })));

        let image_row = image.then(|| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(label("Image selected", 10.5, 400., p.muted))
                .child(ghost_button("sig-img-smaller", &p, "Smaller", "").on_click(cx.listener(|this, _, _, cx| {
                    this.sig_edit(cx, |d| d.resize_image(-20.0));
                    cx.notify();
                })))
                .child(ghost_button("sig-img-larger", &p, "Larger", "").on_click(cx.listener(|this, _, _, cx| {
                    this.sig_edit(cx, |d| d.resize_image(20.0));
                    cx.notify();
                })))
                .child(ghost_button("sig-img-remove", &p, "Remove", "trash").on_click(cx.listener(|this, _, _, cx| {
                    this.sig_edit(cx, RichDoc::remove_image);
                    cx.notify();
                })))
        });

        let _ = window;
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(toolbar)
            .child(div().id("sig-scroll").w_full().max_h(px(320.)).overflow_y_scroll().child(self.sig.bar.editor.clone()))
            .children(image_row)
            .child(label("The signature is sent with new messages, replies and forwards.", 9.5, 400., p.muted))
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use super::super::richedit::FormatState;
    use crate::core::SignatureImage;
    use crate::state::tests::test_state;
    // gpui's glob exports its own `test` attribute; take the standard one.
    use std::prelude::v1::test;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    fn img_rich() -> String {
        r#"{"paragraphs":[{"style":{},"runs":[{"text":"Hi ","attributes":{}},{"text":"￼","attributes":{},"attachment":{"width":120,"height":60}}]}]}"#.into()
    }

    // TestSignatureEditorLoadsRichText.
    #[test]
    fn loads_rich_text() {
        let json = r##"{"paragraphs":[{"style":{},"runs":[{"text":"Alex Doe","attributes":{"font":"Georgia, serif","size":20,"weight":700,"color":"#2563eb"}}]}]}"##;
        let acct = Account { email: "alex@example.com".into(), signature_rich: json.into(), ..Default::default() };
        let (doc, _) = load_signature(&acct);
        assert_eq!(doc.plain_text(), "Alex Doe");
        let html = doc.to_rich().html();
        for want in ["Georgia", "#2563eb", "font-size:20px"] {
            assert!(html.contains(want), "{html}");
        }
    }

    // TestSignatureImageSurvivesReload.
    #[test]
    fn image_survives_reload() {
        for acct in [
            Account { email: "a@b.c".into(), signature_rich: img_rich(), signature_images: vec![PNG.into()], ..Default::default() },
            Account {
                email: "a@b.c".into(),
                signature_rich: img_rich(),
                signature_canvas: vec![SignatureImage { data: PNG.into(), width: 22.0, ..Default::default() }],
                ..Default::default()
            },
        ] {
            let (doc, persist) = load_signature(&acct);
            let atts: Vec<_> = doc.cells.iter().filter_map(|c| c.att.as_ref()).collect();
            assert_eq!(atts.len(), 1);
            assert_eq!(atts[0].data.as_deref(), Some(PNG));
            assert_eq!(persist.is_some(), acct.signature_images.is_empty());
        }
    }

    #[test]
    fn legacy_canvas_goes_inline() {
        let acct = Account {
            email: "a@b.c".into(),
            signature: "Bob".into(),
            signature_canvas: vec![SignatureImage { data: PNG.into(), width: 22.0, ..Default::default() }],
            ..Default::default()
        };
        let (doc, _) = load_signature(&acct);
        assert_eq!(doc.cells.iter().map(|c| c.ch).collect::<String>(), format!("Bob\n{OBJ}"));
        assert_eq!(doc.paras.len(), 2);
    }

    // TestSignatureEditorSavesTyping.
    #[test]
    fn typing_is_saved() {
        let mut s = test_state();
        s.acct = Account { email: "alex@example.com".into(), signature: "Doe".into(), ..Default::default() };
        s.config.accounts = vec![s.acct.clone()];
        s.config.active = 0;
        let (mut doc, _) = load_signature(&s.acct);
        doc.set_selection(0, 0);
        doc.insert_text("Alex ", true);
        save_signature(&mut s, &doc.to_rich());
        assert_eq!(s.acct.signature, "Alex Doe");
        assert!(!s.acct.signature_rich.is_empty());
        assert_eq!(s.config.accounts[0].signature, s.acct.signature);
        let (back, _) = load_signature(&s.acct);
        assert_eq!(back.plain_text(), "Alex Doe");
    }

    #[test]
    fn images_save_their_bytes_in_order() {
        let mut s = test_state();
        s.acct = Account { email: "a@b.c".into(), ..Default::default() };
        let (mut doc, _) = load_signature(&s.acct);
        doc.insert_text("Hi", false);
        doc.insert_image(RichAttachment { width: 10.0, height: 10.0, data: Some(PNG.into()), ..Default::default() });
        assert_eq!(doc.caret, 5);
        assert_eq!(doc.paras.len(), 3);
        save_signature(&mut s, &doc.to_rich());
        assert_eq!(s.acct.signature_images, vec![PNG.to_string()]);
        assert!(s.acct.signature_rich.contains("cid:signature-image-0"));
        assert_eq!(s.acct.signature, "Hi\n\n");
    }

    #[test]
    fn formats_toggle_and_undo() {
        let mut doc = RichDoc::new(&RichText::default());
        doc.insert_text("hello world", false);
        doc.set_selection(0, 5);
        doc.toggle_bold();
        assert_eq!(doc.formatting().bold, FormatState::On);
        doc.set_selection(0, 11);
        assert_eq!(doc.formatting().bold, FormatState::Mixed);
        doc.toggle_bold();
        assert_eq!(doc.formatting().bold, FormatState::On);
        doc.set_align(1);
        assert_eq!(doc.to_rich().paragraphs[0].style.align, 1);
        doc.undo();
        doc.undo();
        doc.set_selection(0, 11);
        assert_eq!(doc.formatting().bold, FormatState::Mixed);
        doc.redo();
        doc.set_selection(0, 11);
        assert_eq!(doc.formatting().bold, FormatState::On);
        // A format at a caret is what typing gets.
        doc.set_selection(11, 11);
        doc.toggle_italic();
        doc.insert_text("!", false);
        assert!(doc.cells[11].at.italic);
    }

    #[test]
    fn typing_coalesces_into_one_undo_step() {
        let mut doc = RichDoc::new(&RichText::default());
        for ch in ["a", "b", "c"] {
            doc.insert_text(ch, true);
        }
        doc.undo();
        assert!(doc.is_empty());
    }

    #[test]
    fn newlines_keep_paragraph_styles() {
        let mut doc = RichDoc::new(&RichText::default());
        doc.insert_text("one", false);
        doc.set_align(2);
        doc.insert_text("\ntwo", false);
        assert_eq!(doc.paras.len(), 2);
        assert!(doc.paras.iter().all(|p| p.align == 2));
        doc.set_selection(3, 4);
        doc.backspace(false);
        assert_eq!(doc.paras.len(), 1);
        assert_eq!(doc.plain_text(), "onetwo");
    }

    #[test]
    fn image_resize_and_remove() {
        let mut doc = RichDoc::new(&RichText::default());
        doc.insert_image(RichAttachment { width: 80.0, height: 40.0, data: Some(PNG.into()), ..Default::default() });
        doc.set_selection(2, 2);
        assert_eq!(doc.image_target(), Some(1));
        doc.resize_image(20.0);
        let att = doc.cells[1].att.clone().unwrap();
        assert_eq!((att.width, att.height), (100.0, 50.0));
        doc.resize_image(-1000.0);
        assert_eq!(doc.cells[1].att.as_ref().unwrap().width, 20.0);
        doc.remove_image();
        assert_eq!(doc.plain_text(), "\n\n");
        assert!(doc.image_target().is_none());
    }
}
