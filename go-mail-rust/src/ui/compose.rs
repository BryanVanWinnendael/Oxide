//! The compose pane (app.go composeView 1773-1848 and send 2259-2322;
//! compose.go pickAttachments, startComposeDoc, composeToolbar,
//! composeMessageParts). The body is the shared rich-text editor
//! (`richedit.rs`), started with the account's signature and the quote.

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState};

use super::MainView;
use super::kit::*;
use super::menu::field_menu;
use super::richedit::{OBJ, RichBar, RichDoc, Which};
use super::signature::load_signature;
use crate::mail::{RichParagraph, RichRun, RichText, decode_signature_image, renumber_signature_attachments};
use crate::state::{ComposeParts, State, format_bytes};
use crate::theme::Color;

/// The compose pane's own view state.
pub struct ComposeUi {
    pub seen_seq: u64,
    pub to: Entity<InputState>,
    pub cc: Entity<InputState>,
    pub sub: Entity<InputState>,
    /// The message editor and its formatting bar.
    pub bar: RichBar,
    _subs: Vec<Subscription>,
}

impl ComposeUi {
    pub fn new(window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let field = |window: &mut Window, cx: &mut Context<MainView>, ph: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        let to = field(window, cx, "name@example.com");
        let cc = field(window, cx, "name@example.com (optional)");
        let sub = field(window, cx, "Subject");
        let bar = RichBar::new(Which::Compose, "Write your message\u{2026}", 180., true, window, cx);
        let mut subs = vec![];
        let fields: [(&Entity<InputState>, fn(&mut State, String)); 3] = [
            (&to, |s, v| s.compose_to = v),
            (&cc, |s, v| s.compose_cc = v),
            (&sub, |s, v| s.compose_sub = v),
        ];
        for (e, set) in fields {
            subs.push(cx.subscribe_in(e, window, move |this, st, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    set(&mut this.s, st.read(cx).value().to_string());
                    cx.notify();
                }
            }));
        }
        ComposeUi { seen_seq: 0, to, cc, sub, bar, _subs: subs }
    }
}

/// The plain text of rich text, images as `OBJ` (Text.PlainText).
fn plain_text(t: &RichText) -> String {
    t.paragraphs.iter().map(|p| p.runs.iter().map(|r| r.text.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// Unformatted paragraphs, one per line (richtext.NewText).
fn plain_paras(s: &str) -> Vec<RichParagraph> {
    s.split('\n')
        .map(|l| RichParagraph {
            runs: if l.is_empty() { vec![] } else { vec![RichRun { text: l.to_string(), ..Default::default() }] },
            ..Default::default()
        })
        .collect()
}

/// startComposeDoc's text: the typed body (or an empty line, so typing goes
/// first), the signature, then the quote, each after a blank line.
pub fn compose_text(sig: &RichText, body: &str, quote: &str) -> RichText {
    let mut blocks = vec![plain_paras(body.trim_end_matches('\n'))];
    if !plain_text(sig).trim().is_empty() {
        blocks.push(sig.paragraphs.clone());
    }
    if !quote.trim().is_empty() {
        blocks.push(plain_paras(quote.trim_start_matches('\n')));
    }
    let mut paragraphs = Vec::new();
    for (i, b) in blocks.into_iter().enumerate() {
        if i > 0 {
            paragraphs.push(RichParagraph::default());
        }
        paragraphs.extend(b);
    }
    RichText { paragraphs, ..Default::default() }
}

/// composeMessageParts: the plain text, the HTML and the inline image bytes
/// of the composed document.
pub fn message_parts(text: &RichText) -> ComposeParts {
    let rich = renumber_signature_attachments(text, &mut Vec::new());
    let plain = plain_text(&rich).replace(OBJ, "");
    let h = rich.html();
    let html = h.strip_prefix(r#"<meta charset="utf-8">"#).unwrap_or(&h).to_string();
    let mut inline = Vec::new();
    let mut inline_types = Vec::new();
    for att in rich.paragraphs.iter().flat_map(|p| &p.runs).filter_map(|r| r.attachment.as_ref()) {
        match att.data.as_deref().and_then(decode_signature_image) {
            Some((d, ct)) => {
                inline.push(d);
                inline_types.push(ct);
            }
            None => {
                // Keep the part slot so later cid: indices still line up.
                inline.push(Vec::new());
                inline_types.push("application/octet-stream".into());
            }
        }
    }
    ComposeParts { plain, html, inline, inline_types }
}


impl MainView {
    /// Refills the fields and the body when a new draft starts.
    pub(super) fn sync_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.compose.seen_seq == self.s.compose_seq {
            return;
        }
        self.compose.seen_seq = self.s.compose_seq;
        let sig = load_signature(&self.s.acct).0.to_rich();
        let mut doc = RichDoc::new(&compose_text(&sig, &self.s.compose_body, &self.s.compose_quote));
        doc.set_selection(0, 0);
        self.compose.bar.editor.update(cx, |ed, cx| {
            ed.set_doc(doc);
            cx.notify();
        });
        let text = self.pal.text;
        self.compose.bar.color = if text.a == 0 { Color::hex("#111111") } else { text };
        self.compose.bar.color_open = false;
        let c = &self.compose;
        let fields = [(c.to.clone(), self.s.compose_to.clone()), (c.cc.clone(), self.s.compose_cc.clone()), (c.sub.clone(), self.s.compose_sub.clone())];
        cx.defer_in(window, move |_, window, cx| {
            for (input, value) in fields {
                input.update(cx, |st, cx| st.set_value(value, window, cx));
            }
        });
    }

    fn pick_attachments(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            if paths.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.s.add_attachment_paths(&paths);
                cx.notify();
            });
        })
        .detach();
    }

    fn send_compose(&mut self, cx: &mut Context<Self>) {
        if self.s.sending {
            return;
        }
        let text = self.compose.bar.editor.read(cx).doc.to_rich();
        self.s.send(message_parts(&text));
        cx.notify();
    }

    /// formField: a muted caption over its input.
    fn compose_field(&self, caption: &str, input: &Entity<InputState>, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        div().flex().flex_col().gap(px(6.)).child(label(caption.to_string(), 12., 500., p.muted)).child(
            input_frame(p, 33.).relative().child(focus_ring(input.read(cx).focus_handle(cx), p.accent, 8.)).child(
                Input::new(input)
                    .context_menu(field_menu(cx.weak_entity(), input.clone()))
                    .appearance(false)
                    .w_full()
                    .h_full()
                    .px(px(0.))
                    .text_size(px(13.)),
            ),
        )
    }

    /// composeView.
    pub(super) fn render_compose(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(label("New message", 17., 700., p.text).flex_1())
            .child(icon_button("compose-close", &p, "x", "Close", 28.).on_click(cx.listener(|this, _, _, cx| {
                this.s.close_compose();
                cx.notify();
            })));

        let w = Which::Compose;
        let toolbar = self
            .rich_toolbar(w, cx)
            .child(self.rich_tool(w, "undo", "Undo", "Undo", false).on_click(cx.listener(move |this, _, _, cx| {
                this.rich_edit(w, cx, RichDoc::undo);
                cx.notify();
            })))
            .child(self.rich_tool(w, "redo", "Redo", "Redo", false).on_click(cx.listener(move |this, _, _, cx| {
                this.rich_edit(w, cx, RichDoc::redo);
                cx.notify();
            })));
        // The editor draws its own surface and border: no box inside a box.
        let editor = div().id("compose-scroll").flex_1().min_h(px(180.)).overflow_y_scroll().child(self.compose.bar.editor.clone());

        let hover = p.hover;
        let attach = button_base("compose-attach")
            .py(px(6.))
            .px(px(10.))
            .gap(px(6.))
            .rounded(px(8.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .hover(move |s| s.bg(hx(hover)))
            .child(icon("attachment", 14., p.text))
            .child(label("Attach files", 12., 500., p.text))
            .on_click(cx.listener(|this, _, _, cx| this.pick_attachments(cx)));

        let atts = (!self.s.compose_attachments.is_empty()).then(|| {
            div().flex().flex_col().gap(px(4.)).children(self.s.compose_attachments.iter().enumerate().map(|(i, att)| {
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .py(px(6.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(hx(p.field))
                    .child(icon("attachment", 14., p.muted))
                    .child(label_trunc(att.name.clone(), 12., 400., p.text).flex_1())
                    .child(label(format_bytes(att.size), 10., 400., p.muted))
                    .child(icon_button(eid("compose-att-remove", &i.to_string()), &p, "x", "Remove", 26.).on_click(cx.listener(move |this, _, _, cx| {
                        if i < this.s.compose_attachments.len() {
                            this.s.compose_attachments.remove(i);
                        }
                        cx.notify();
                    })))
            }))
        });

        let err = (!self.s.compose_err.is_empty()).then(|| {
            div().w_full().py(px(9.)).px(px(14.)).rounded(px(9.)).bg(hx(p.bad.alpha(0.1))).child(para(self.s.compose_err.clone(), 12., p.bad))
        });

        let sending = self.s.sending;
        let send = text_button("compose-send", &p, "Send", true, 24.).when(sending, |b| b.opacity(0.5).cursor_default());
        let send = if sending { send } else { send.on_click(cx.listener(|this, _, _, cx| this.send_compose(cx))) };
        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .py(px(6.))
            .px(px(10.))
            .when(sending, |d| d.child(label("Sending\u{2026}", 12., 400., p.muted)))
            .child(div().flex_1())
            .child(text_button("compose-cancel", &p, "Cancel", false, 14.).on_click(cx.listener(|this, _, _, cx| {
                this.s.close_compose();
                cx.notify();
            })))
            .child(send);

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .py(px(20.))
            .px(px(24.))
            .child(header)
            .child(self.compose_field("To", &self.compose.to.clone(), cx))
            .child(self.compose_field("Cc", &self.compose.cc.clone(), cx))
            .child(self.compose_field("Subject", &self.compose.sub.clone(), cx))
            .child(div().flex_1().min_h(px(180.)).flex().flex_col().gap(px(6.)).child(toolbar).child(editor))
            .child(div().flex().flex_row().items_center().gap(px(8.)).child(attach))
            .children(atts)
            .children(err)
            .child(footer)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's `test` macro would shadow the built-in one.
    use super::{compose_text, message_parts};
    use crate::mail::{Account, RichText, SignatureImage};
    use crate::ui::richedit::RichDoc;
    use crate::ui::signature::load_signature;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    fn sig_of(a: &Account) -> RichText {
        load_signature(a).0.to_rich()
    }

    #[test]
    fn draft_puts_an_empty_line_above_signature_and_quote() {
        let a = Account { signature: "-- \nBryan".into(), ..Default::default() };
        let t = compose_text(&sig_of(&a), "", "\n\nOn x wrote:\n> hi");
        let doc = RichDoc::new(&t);
        assert_eq!(doc.plain_text(), "\n\n-- \nBryan\n\nOn x wrote:\n> hi");
        let none = compose_text(&sig_of(&Account::default()), "", "");
        assert_eq!(RichDoc::new(&none).plain_text(), "");
    }

    #[test]
    fn plain_body_sends_paragraphs() {
        let mut doc = RichDoc::new(&compose_text(&RichText::default(), "", ""));
        doc.insert_text("Hi <you>\n\nbye", false);
        let parts = message_parts(&doc.to_rich());
        assert_eq!(parts.plain, "Hi <you>\n\nbye");
        assert_eq!(parts.html, "<p>Hi &lt;you&gt;</p><p><br></p><p>bye</p>");
        assert!(parts.inline.is_empty());
    }

    #[test]
    fn rich_signature_and_formatting_are_sent() {
        let rich = r##"{"paragraphs":[{"style":{},"runs":[{"text":"Bryan","attributes":{"weight":700}},{"text":"￼","attributes":{},"attachment":{"name":"logo","width":10,"height":10}}]}]}"##;
        let a = Account { signature: "Bryan".into(), signature_rich: rich.into(), signature_images: vec![PNG.into()], ..Default::default() };
        let mut doc = RichDoc::new(&compose_text(&sig_of(&a), "", ""));
        doc.set_selection(0, 0);
        doc.toggle_italic();
        doc.insert_text("Hello", false);
        let parts = message_parts(&doc.to_rich());
        assert_eq!(
            parts.html,
            r#"<p><i>Hello</i></p><p><br></p><p><b>Bryan</b><img src="cid:signature-image-0" alt="logo" width="10" height="10"></p>"#
        );
        assert_eq!(parts.plain, "Hello\n\nBryan");
        assert_eq!((parts.inline.len(), parts.inline_types[0].as_str()), (1, "image/png"));
    }

    #[test]
    fn legacy_canvas_signature_goes_inline_above_the_quote() {
        let a = Account { signature_canvas: vec![SignatureImage { data: PNG.into(), width: 10.0, ..Default::default() }], ..Default::default() };
        let parts = message_parts(&compose_text(&sig_of(&a), "Hi", "> q"));
        assert_eq!(
            parts.html,
            r#"<p>Hi</p><p><br></p><p><br></p><p><img src="cid:signature-image-0" alt="" width="1" height="1"></p><p><br></p><p>&gt; q</p>"#
        );
        assert_eq!(parts.inline.len(), 1);
    }
}
