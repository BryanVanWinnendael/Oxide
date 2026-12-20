//! The request editor and response viewer (ui_request.go, ui_json.go,
//! ui_header_suggest.go, ui_variable.go).
//!
//! Every text field of the open request is an `InputState` kept here, bound
//! to one field of the model. Typing writes the model (subscriptions); a
//! model change from elsewhere (the URL rewriting the params, a tab switch)
//! is pushed back into the input by `sync_request`. `{{variables}}` and JSON
//! are colored with input decorations, and the suggestion popovers take
//! their keys through a keystroke interceptor, ahead of the inputs' own
//! bindings.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Copy as CopyText, Input, InputEvent, InputState, TextDecoration, Textarea, TextareaState};
use gpui_component::native_menu::NativeMenu;
use gpui_component::scroll::ScrollableElement;

use super::MainView;
use super::kit::*;
use gpui_component::Sizable as _;
use super::menu::{MenuItem, action, field_menu};
use crate::core::{self, HeaderLine, KV, Request, Suggestion};
use crate::state::{BODY_TYPES, KvEdit, KvList, REQUEST_TABS, ReqField, SEND_SHORTCUT, media_label};
use crate::theme::{self, Color, Palette, contrast_text};

const MONO: &str = "Cascadia Mono";
/// The largest body Oxide Post colors (maxHighlightedBody).
const MAX_HIGHLIGHTED_BODY: usize = 64 << 10;
/// The suggestion popovers' entrance (headerSuggestDuration).
const SUGGEST_MS: u64 = 150;

// JSON coloring (ui_json.go).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonKind {
    Key,
    Str,
    Num,
    Lit,
    Punct,
}

/// The colored runs of JSON as byte ranges. A lexer, not a parser: text that
/// is not valid JSON yet still colors the parts that look right (jsonTokens).
/// Every delimiter is ASCII, so the ranges fall on char boundaries.
pub fn json_tokens(s: &str) -> Vec<(Range<usize>, JsonKind)> {
    let b = s.as_bytes();
    let ws = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r');
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if ws(c) {
            i += 1;
        } else if c == b'"' {
            let start = i;
            i += 1;
            while i < b.len() {
                if b[i] == b'\\' && i + 1 < b.len() {
                    i += 2;
                    continue;
                }
                i += 1;
                if b[i - 1] == b'"' {
                    break;
                }
            }
            let i = i.min(b.len());
            let mut next = i;
            while next < b.len() && ws(b[next]) {
                next += 1;
            }
            // A string followed by a colon is a key, not a value.
            let kind = if next < b.len() && b[next] == b':' { JsonKind::Key } else { JsonKind::Str };
            out.push((start..i, kind));
        } else if c == b'-' || c.is_ascii_digit() {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || matches!(b[i], b'-' | b'+' | b'.' | b'e' | b'E')) {
                i += 1;
            }
            out.push((start..i, JsonKind::Num));
        } else if matches!(c, b't' | b'f' | b'n') {
            let start = i;
            while i < b.len() && b[i].is_ascii_lowercase() {
                i += 1;
            }
            out.push((start..i, JsonKind::Lit));
        } else if matches!(c, b'{' | b'}' | b'[' | b']' | b',' | b':') {
            out.push((i..i + 1, JsonKind::Punct));
            i += 1;
        } else {
            i += 1;
        }
        // A string's scan may stop past the end on a trailing escape.
        i = i.min(b.len());
    }
    out
}

/// The colors of JSON's parts, chosen for the field the text sits on: a
/// custom theme can be dark with a light panel (syntaxColors).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JsonColors {
    pub dark: bool,
    pub key: Color,
    pub str: Color,
    pub num: Color,
    pub lit: Color,
    pub punct: Color,
}

pub fn syntax_colors(p: &Palette) -> JsonColors {
    if theme::relative_luminance(p.field) < 0.45 {
        JsonColors {
            dark: true,
            key: Color::hex("#79c0ff"),
            str: Color::hex("#a5d6ff"),
            num: Color::hex("#d2a8ff"),
            lit: Color::hex("#ff7b72"),
            punct: Color::hex("#8b949e"),
        }
    } else {
        JsonColors {
            dark: false,
            key: Color::hex("#0550ae"),
            str: Color::hex("#0a3069"),
            num: Color::hex("#8250df"),
            lit: Color::hex("#cf222e"),
            punct: Color::hex("#6e7781"),
        }
    }
}

impl JsonColors {
    fn color(&self, k: JsonKind) -> Color {
        match k {
            JsonKind::Key => self.key,
            JsonKind::Str => self.str,
            JsonKind::Num => self.num,
            JsonKind::Lit => self.lit,
            JsonKind::Punct => self.punct,
        }
    }
}

/// Indents a JSON body keeping its key order, or says why it cannot.
pub fn pretty_json_body(body: &str) -> Result<String, &'static str> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err("the body is empty");
    }
    if serde_json::from_str::<serde_json::Value>(trimmed).is_err() {
        return Err("the body is not valid JSON");
    }
    Ok(core::indent_json(trimmed))
}

fn style(color: Color, weight: Option<f32>) -> HighlightStyle {
    HighlightStyle { color: Some(hx(color)), font_weight: weight.map(FontWeight), ..Default::default() }
}

/// JSON runs as decorations; keys stand out from the strings beside them.
fn json_decorations(body: &str, cols: &JsonColors) -> Vec<(Range<usize>, HighlightStyle)> {
    json_tokens(body)
        .into_iter()
        .map(|(r, k)| (r, style(cols.color(k), (k == JsonKind::Key).then_some(600.))))
        .collect()
}

// Variables (ui_variable.go).

/// Byte offset of every char, plus the end: `idx[char] = byte`.
fn char_bytes(s: &str) -> Vec<usize> {
    s.char_indices().map(|(b, _)| b).chain(std::iter::once(s.len())).collect()
}

pub fn char_to_byte(s: &str, ci: usize) -> usize {
    s.char_indices().nth(ci).map_or(s.len(), |(b, _)| b)
}

pub fn byte_to_char(s: &str, bi: usize) -> usize {
    s.char_indices().take_while(|(b, _)| *b < bi).count()
}

/// Known variables in the accent, unresolved ones in the error color, so a
/// typo shows before sending (variableRanges). Byte ranges.
fn variable_decorations(s: &str, vars: &VarInfo, p: &Palette) -> Vec<(Range<usize>, HighlightStyle)> {
    let idx = char_bytes(s);
    core::variable_tokens(s, &vars.values, &vars.secrets)
        .into_iter()
        .map(|t| (idx[t.start]..idx[t.end], style(if t.known { p.accent } else { p.bad }, Some(600.))))
        .collect()
}

/// `a` minus the ranges in `cut` (sorted, non-overlapping).
fn subtract(a: Range<usize>, cut: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out = vec![];
    let mut start = a.start;
    for c in cut.iter().filter(|c| c.start < a.end && c.end > a.start) {
        if c.start > start {
            out.push(start..c.start);
        }
        start = start.max(c.end);
    }
    if start < a.end {
        out.push(start..a.end);
    }
    out
}

/// Variables over JSON: a variable inside a JSON string keeps its own color.
fn merge_decorations(base: Vec<(Range<usize>, HighlightStyle)>, top: Vec<(Range<usize>, HighlightStyle)>) -> Vec<(Range<usize>, HighlightStyle)> {
    let cuts: Vec<Range<usize>> = top.iter().map(|(r, _)| r.clone()).collect();
    let mut out: Vec<_> = base.into_iter().flat_map(|(r, s)| subtract(r, &cuts).into_iter().map(move |r| (r, s))).chain(top).collect();
    out.sort_by_key(|(r, _)| r.start);
    out
}

fn decorations(list: Vec<(Range<usize>, HighlightStyle)>) -> Vec<TextDecoration> {
    list.into_iter().map(|(r, s)| TextDecoration::new(r, s)).collect()
}

/// The active environment's variables, and a hash that changes with them.
#[derive(Default)]
struct VarInfo {
    values: core::Vars,
    secrets: HashMap<String, bool>,
    names: Vec<String>,
    sig: u64,
}

fn sig<T: Hash + ?Sized>(t: &T) -> u64 {
    let mut h = DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

/// Completions for a `{{` query: every variable right after the braces,
/// otherwise the names the query matches (variableSuggestions).
fn variable_suggestions(names: &[String], query: &str) -> Vec<Suggestion> {
    if query.trim().is_empty() {
        return names
            .iter()
            .take(core::MAX_HEADER_SUGGESTIONS)
            .map(|n| Suggestion { text: n.clone(), match_start: 0, match_end: 0 })
            .collect();
    }
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    core::match_suggestions(&refs, query)
}

// View state.

/// What a single-line field writes.
#[derive(Clone, PartialEq)]
enum Bind {
    Url,
    Bearer,
    Username,
    Password,
    Description,
    /// A key (false) or value (true) of a query or header row.
    Kv(KvList, String, bool),
}

struct TextField {
    st: Entity<InputState>,
    bind: Bind,
    /// The request it is bound to, and the model value it last showed.
    req: String,
    last: String,
    /// Hash of what its decorations were built from.
    sig: u64,
    masked: bool,
    _sub: Subscription,
}

/// The header autocomplete (headerSuggestState); one field at a time.
#[derive(Clone, Default)]
struct HeaderSuggest {
    row: String,
    field: String,
    query: String,
    index: usize,
    open: bool,
    /// Closed by Escape until the text changes.
    muted: bool,
    seq: usize,
}

/// The `{{name}}` being completed (variableSuggestState). start..end is the
/// char range a completion replaces.
#[derive(Clone, Default)]
struct VarSuggest {
    field: String,
    start: usize,
    end: usize,
    query: String,
    index: usize,
    open: bool,
    muted: bool,
    seq: usize,
}

/// The variable under the pointer (varHoverInfo).
#[derive(Clone)]
struct VarHover {
    field: String,
    name: String,
    value: String,
    known: bool,
    secret: bool,
    x: Pixels,
    seq: usize,
}

/// A decoded image response: its key, and the image with its size when it
/// could be read.
type ImageCache = (String, Option<(Arc<Image>, u32, u32)>);

/// The request page's own view state, owned by `MainView::req`.
pub struct RequestUi {
    fields: HashMap<String, TextField>,
    body: Entity<TextareaState>,
    body_req: String,
    body_last: String,
    body_sig: u64,
    /// The read-only response body, and what it shows.
    resp: Entity<TextareaState>,
    resp_key: String,
    hs: HeaderSuggest,
    vs: VarSuggest,
    hover: Option<VarHover>,
    hover_seq: usize,
    image: Option<ImageCache>,
    /// A field to focus on the next frame.
    focus_next: Option<String>,
    split_drag: bool,
    pub _subs: Vec<Subscription>,
}

fn new_field(window: &mut Window, cx: &mut Context<MainView>, key: &str, bind: Bind, placeholder: &str, masked: bool) -> TextField {
    let placeholder = placeholder.to_string();
    let st = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(masked));
    let k = key.to_string();
    let sub = cx.subscribe_in(&st, window, move |this: &mut MainView, st, ev: &InputEvent, _, cx| {
        if let InputEvent::Change = ev {
            let v = st.read(cx).value().to_string();
            this.field_changed(&k, v);
            cx.notify();
        }
    });
    TextField { st, bind, req: String::new(), last: String::new(), sig: 0, masked, _sub: sub }
}

const FIXED: [(&str, &str, bool); 5] = [
    ("url", "https://api.example.com/endpoint", false),
    ("bearer", "{{token}}", false),
    ("username", "", false),
    ("password", "", true),
    ("desc", "What does this request do?", false),
];

fn fixed_bind(key: &str) -> Bind {
    match key {
        "url" => Bind::Url,
        "bearer" => Bind::Bearer,
        "username" => Bind::Username,
        "password" => Bind::Password,
        _ => Bind::Description,
    }
}

fn kv_key(list: KvList, row: &str, value: bool) -> String {
    let l = if list == KvList::Query { 'q' } else { 'h' };
    let f = if value { 'v' } else { 'k' };
    format!("{l}{f}:{row}")
}

impl RequestUi {
    pub fn new(window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let mut fields = HashMap::new();
        for (key, ph, masked) in FIXED {
            fields.insert(key.to_string(), new_field(window, cx, key, fixed_bind(key), ph, masked));
        }
        let body = cx.new(|cx| TextareaState::new(window, cx).placeholder("Write the request body\u{2026}"));
        let resp = cx.new(|cx| TextareaState::new(window, cx).soft_wrap(false));
        let mut subs = vec![cx.subscribe_in(&body, window, |this: &mut MainView, st, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                let v = st.read(cx).value().to_string();
                this.req.body_last = v.clone();
                let id = this.req.body_req.clone();
                this.s.set_request_field(&id, ReqField::Body(v));
                cx.notify();
            }
        })];
        // The suggestion popovers take arrows, Enter, Tab and Escape before
        // the focused input's own bindings see them.
        let main = cx.entity().downgrade();
        let handle = window.window_handle();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != handle || ev.keystroke.modifiers.modified() {
                return;
            }
            let key = ev.keystroke.key.clone();
            let handled = main
                .update(cx, |this, cx| {
                    let h = this.suggest_key(&key, window, cx);
                    if h {
                        cx.notify();
                    }
                    h
                })
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        }));
        RequestUi {
            fields,
            body,
            body_req: String::new(),
            body_last: String::new(),
            body_sig: 0,
            resp,
            resp_key: String::new(),
            hs: HeaderSuggest::default(),
            vs: VarSuggest::default(),
            hover: None,
            hover_seq: 0,
            image: None,
            focus_next: None,
            split_drag: false,
            _subs: subs,
        }
    }

    fn reset_header(&mut self) {
        self.hs = HeaderSuggest { seq: self.hs.seq, ..Default::default() };
    }

    fn reset_var(&mut self) {
        self.vs = VarSuggest { seq: self.vs.seq, ..Default::default() };
    }
}

/// The resolved authorization the Auth tab describes.
struct AuthView {
    kind: String,
    source_path: Option<String>,
    /// The folder its link opens, and whether that is a top-level collection.
    target: Option<(String, bool)>,
}

/// The parts of a response the pane header and bodies need, without the
/// body bytes.
struct RespView {
    code: i32,
    status: String,
    duration: i64,
    size: i64,
    error: String,
    headers: Vec<HeaderLine>,
    binary: bool,
    image: bool,
    mime: String,
    filename: String,
}

fn spinner(size: f32, color: Color, key: &str) -> impl IntoElement {
    icon("refresh", size, color).with_animation(ElementId::Name(format!("spin-{key}").into()), Animation::new(Duration::from_millis(900)).repeat(), |el, t| {
        el.with_transformation(Transformation::rotate(percentage(t)))
    })
}

/// A column header of the key/value tables (kvHeader).
fn kv_header(p: &Palette) -> Div {
    div()
        .w_full()
        .h(px(24.))
        .px(px(4.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.))
        .child(div().w(px(22.)).flex_none())
        .child(label("Key", 10.5, 600., p.muted).flex_basis(px(0.)).flex_grow(1.))
        .child(label("Value", 10.5, 600., p.muted).flex_basis(px(0.)).flex_grow(1.35))
        .child(div().w(px(28.)).flex_none())
}

/// A hint line under a table with its icon.
fn hint_row(p: &Palette, ic: &str, size: f32, text: &str) -> Div {
    div().w_full().flex().flex_row().gap(px(8.)).child(icon(ic, size, p.accent).mt(px(1.))).child(key_value_hint(p, text).flex_1().min_w_0())
}

/// The response's read-only text gets Copy and Copy all (selectableMenu).
fn selectable_menu(main: WeakEntity<MainView>, st: Entity<TextareaState>) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + 'static {
    move |native, window, cx| {
        let s = st.read(cx);
        let focus = s.focus_handle(cx);
        let selected = !s.selected_range().is_empty();
        let all = st.clone();
        let items = vec![
            MenuItem {
                disabled: !selected,
                ..action("Copy", "copy", move |_, window, cx| {
                    focus.focus(window, cx);
                    focus.dispatch_action(&CopyText, window, cx);
                })
            },
            action("Copy all", "clipboard", move |_, _, cx| {
                let text = all.read(cx).value().to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }),
        ];
        let pos = window.mouse_position();
        main.update(cx, |m, cx| {
            m.open_menu(items, pos);
            cx.notify();
        })
        .ok();
        native
    }
}

impl MainView {
    // Model writes.

    /// A field's input changed: write the model it is bound to.
    fn field_changed(&mut self, key: &str, v: String) {
        let Some(f) = self.req.fields.get_mut(key) else { return };
        f.last = v.clone();
        let (req, bind) = (f.req.clone(), f.bind.clone());
        self.write_bind(&req, &bind, v);
    }

    fn write_bind(&mut self, req: &str, bind: &Bind, v: String) {
        match bind {
            Bind::Url => self.s.set_request_field(req, ReqField::Url(v)),
            Bind::Bearer => self.s.set_request_field(req, ReqField::Bearer(v)),
            Bind::Username => self.s.set_request_field(req, ReqField::Username(v)),
            Bind::Password => self.s.set_request_field(req, ReqField::Password(v)),
            Bind::Description => self.s.set_request_field(req, ReqField::Description(v)),
            Bind::Kv(list, row, value) => {
                let edit = if *value { KvEdit::Value(v) } else { KvEdit::Key(v) };
                self.s.set_kv(req, *list, row, edit);
            }
        }
    }

    fn field_text(&self, key: &str, cx: &App) -> Option<String> {
        if key == "body" {
            return Some(self.req.body.read(cx).value().to_string());
        }
        Some(self.req.fields.get(key)?.st.read(cx).value().to_string())
    }

    /// Replaces a field's text from the app (a completion, Pretty): writes
    /// the model and the input, places the caret and keeps the focus.
    fn set_field_text(&mut self, key: &str, text: String, caret: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if key == "body" {
            self.req.body_last = text.clone();
            let id = self.req.body_req.clone();
            self.s.set_request_field(&id, ReqField::Body(text.clone()));
            self.req.body.update(cx, |st, cx| {
                st.set_value(text, window, cx);
                if let Some(c) = caret {
                    st.set_selected_range(c..c, cx);
                }
                st.focus(window, cx);
            });
            return;
        }
        let Some(f) = self.req.fields.get_mut(key) else { return };
        f.last = text.clone();
        let (req, bind, st) = (f.req.clone(), f.bind.clone(), f.st.clone());
        self.write_bind(&req, &bind, text.clone());
        st.update(cx, |st, cx| {
            st.set_value(text, window, cx);
            if let Some(c) = caret {
                st.set_selected_range(c..c, cx);
            }
            st.focus(window, cx);
        });
    }

    fn var_info(&self) -> VarInfo {
        let Some(w) = self.s.ws() else { return VarInfo::default() };
        let (values, secrets) = w.active_var_info();
        let names = w.variable_names();
        let mut sorted: Vec<_> = values.iter().map(|(k, v)| (k.clone(), v.clone(), secrets.get(k).copied().unwrap_or(false))).collect();
        sorted.sort();
        VarInfo { values, secrets, names, sig: sig(&sorted) }
    }

    // Per-frame sync.

    /// Runs every frame of the main window before it is built: keeps the
    /// inputs, their colors and the suggestion state in step with the model.
    pub fn sync_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.s.active_request().map(|(r, _)| r.clone()) else {
            self.req.reset_header();
            self.req.reset_var();
            self.req.hover = None;
            return;
        };
        let p = self.pal.clone();
        let vars = self.var_info();
        let palette_sig = sig(&(p.accent.to_hex(), p.bad.to_hex(), syntax_colors(&p).dark));

        // Fixed fields.
        let fixed = [
            ("url", r.url.as_str()),
            ("bearer", r.bearer.as_str()),
            ("username", r.username.as_str()),
            ("password", r.password.as_str()),
            ("desc", r.description.as_str()),
        ];
        for (key, value) in fixed {
            if let Some(f) = self.req.fields.get_mut(key) {
                push_value(f, &r.id, value, window, cx);
            }
        }

        // Key/value rows: a field pair per row, dropped with the row.
        let mut live: HashSet<String> = FIXED.iter().map(|(k, _, _)| k.to_string()).collect();
        for (list, rows) in [(KvList::Query, &r.query), (KvList::Headers, &r.headers)] {
            for row in rows.iter() {
                for value in [false, true] {
                    let key = kv_key(list, &row.id, value);
                    if !self.req.fields.contains_key(&key) {
                        let ph = match (list, value) {
                            (_, true) => "Value",
                            (KvList::Query, false) => "Parameter",
                            (KvList::Headers, false) => "Key",
                        };
                        let f = new_field(window, cx, &key, Bind::Kv(list, row.id.clone(), value), ph, false);
                        self.req.fields.insert(key.clone(), f);
                    }
                    let f = self.req.fields.get_mut(&key).unwrap();
                    push_value(f, &r.id, if value { &row.value } else { &row.key }, window, cx);
                    // A secret header value is masked (secretInput).
                    let secret = value && list == KvList::Headers && row.secret;
                    if f.masked != secret {
                        f.masked = secret;
                        f.st.update(cx, |st, cx| st.set_masked(secret, window, cx));
                    }
                    live.insert(key);
                }
            }
        }
        self.req.fields.retain(|k, _| live.contains(k));

        // Variable colors, rebuilt only when the text, variables or theme change.
        for f in self.req.fields.values_mut() {
            let text = f.st.read(cx).value().to_string();
            let s = sig(&(text.as_str(), vars.sig, palette_sig));
            if s != f.sig {
                f.sig = s;
                let deco = decorations(variable_decorations(&text, &vars, &p));
                f.st.update(cx, |st, cx| st.set_decorations(deco, cx));
            }
        }

        // Body.
        if self.req.body_req != r.id || self.req.body_last != r.body {
            self.req.body_req = r.id.clone();
            self.req.body_last = r.body.clone();
            if self.req.body.read(cx).value().as_ref() != r.body.as_str() {
                let v = r.body.clone();
                self.req.body.update(cx, |st, cx| st.set_value(v, window, cx));
            }
        }
        {
            let text = self.req.body.read(cx).value().to_string();
            let json = r.body_type == "json";
            let s = sig(&(text.as_str(), json, vars.sig, palette_sig));
            if s != self.req.body_sig {
                self.req.body_sig = s;
                let base = if json && text.len() <= MAX_HIGHLIGHTED_BODY { json_decorations(&text, &syntax_colors(&p)) } else { vec![] };
                let deco = decorations(merge_decorations(base, variable_decorations(&text, &vars, &p)));
                self.req.body.update(cx, |st, cx| st.set_decorations(deco, cx));
            }
        }

        self.sync_response(&r.id, &p, window, cx);

        // Suggestions follow the focused field.
        let focused = if self.req.body.read(cx).focus_handle(cx).is_focused(window) {
            Some("body".to_string())
        } else {
            self.req.fields.iter().find(|(_, f)| f.req == r.id && f.st.read(cx).focus_handle(cx).is_focused(window)).map(|(k, _)| k.clone())
        };
        self.update_header_suggest(focused.as_deref(), &r);
        self.update_var_suggest(focused.as_deref(), &vars, cx);

        if let Some(key) = self.req.focus_next.take() {
            cx.defer_in(window, move |this, window, cx| {
                if let Some(f) = this.req.fields.get(&key) {
                    f.st.update(cx, |st, cx| st.focus(window, cx));
                }
            });
        }
    }

    /// Fills the response text and image for the open request's response.
    fn sync_response(&mut self, id: &str, p: &Palette, window: &mut Window, cx: &mut Context<Self>) {
        let Some(res) = self.s.responses.get(id) else { return };
        if !res.error.is_empty() {
            return;
        }
        if res.is_image() {
            let key = format!("{id}:{:p}:{}", res.bytes.as_ptr(), res.bytes.len());
            if self.req.image.as_ref().is_none_or(|(k, _)| *k != key) {
                let decoded = ImageFormat::from_mime_type(&res.mime).and_then(|fmt| {
                    let (w, h) = ::image::ImageReader::new(std::io::Cursor::new(&res.bytes[..])).with_guessed_format().ok()?.into_dimensions().ok()?;
                    Some((Arc::new(Image::from_bytes(fmt, res.bytes.clone())), w, h))
                });
                self.req.image = Some((key, decoded));
            }
            return;
        }
        if !res.bytes.is_empty() {
            return;
        }
        let cols = syntax_colors(p);
        let key = format!("{id}:{:p}:{}:{}", res.body.as_ptr(), res.body.len(), cols.dark);
        if self.req.resp_key == key {
            return;
        }
        self.req.resp_key = key;
        let empty = res.body.trim().is_empty();
        let text = if empty { "(empty body)".to_string() } else { res.body.clone() };
        let deco = if res.json && !empty && text.len() <= MAX_HIGHLIGHTED_BODY { decorations(json_decorations(&text, &cols)) } else { vec![] };
        self.req.resp.update(cx, |st, cx| {
            st.set_value(text, window, cx);
            st.set_decorations(deco, cx);
        });
    }

    /// Keeps the header autocomplete in step with the focused header field
    /// (headerFieldSuggestions).
    fn update_header_suggest(&mut self, focused: Option<&str>, r: &Request) {
        let target = focused.and_then(|k| {
            let field = if k.starts_with("hk:") {
                "key"
            } else if k.starts_with("hv:") {
                "value"
            } else {
                return None;
            };
            let row = r.headers.iter().find(|h| h.id == k[3..])?;
            Some((row, field))
        });
        let Some((row, field)) = target else {
            self.req.reset_header();
            return;
        };
        let query = if field == "key" { &row.key } else { &row.value };
        let hs = &mut self.req.hs;
        if hs.row != row.id || hs.field != field || hs.query != *query {
            hs.row = row.id.clone();
            hs.field = field.into();
            hs.query = query.clone();
            hs.index = 0;
            hs.muted = false;
        }
        let items = core::header_suggestions(field, &row.key, query);
        if hs.index >= items.len() {
            hs.index = 0;
        }
        let open = !hs.muted && !items.is_empty();
        if open && !hs.open {
            hs.seq += 1;
        }
        hs.open = open;
    }

    /// Keeps the `{{` completion in step with the caret of the focused field
    /// (updateVariableSuggestions).
    fn update_var_suggest(&mut self, focused: Option<&str>, vars: &VarInfo, cx: &App) {
        let Some(key) = focused else {
            self.req.reset_var();
            return;
        };
        let (text, sel) = if key == "body" {
            let s = self.req.body.read(cx);
            (s.value().to_string(), s.selected_range())
        } else {
            let s = self.req.fields[key].st.read(cx);
            (s.value().to_string(), s.selected_range())
        };
        // Only a caret completes; another field's state is dropped.
        let query = if sel.is_empty() { core::variable_query(&text, byte_to_char(&text, sel.start)) } else { None };
        let Some((start, end, query)) = query else {
            self.req.reset_var();
            return;
        };
        let vs = &mut self.req.vs;
        if vs.field != key || vs.query != query || vs.start != start {
            *vs = VarSuggest { field: key.into(), start, end, query: query.clone(), seq: vs.seq, ..Default::default() };
        }
        vs.end = end;
        let items = variable_suggestions(&vars.names, &query);
        if vs.index >= items.len() {
            vs.index = 0;
        }
        let open = !vs.muted && !items.is_empty();
        if open && !vs.open {
            vs.seq += 1;
        }
        vs.open = open;
    }

    // Suggestion keys and acceptance.

    fn var_items(&self) -> Vec<Suggestion> {
        let names = self.s.ws().map(|w| w.variable_names()).unwrap_or_default();
        variable_suggestions(&names, &self.req.vs.query)
    }

    fn header_items(&self) -> Vec<Suggestion> {
        let hs = &self.req.hs;
        let key = self
            .s
            .active_request()
            .and_then(|(r, _)| r.headers.iter().find(|h| h.id == hs.row).map(|h| h.key.clone()))
            .unwrap_or_default();
        core::header_suggestions(&hs.field, &key, &hs.query)
    }

    /// A key while a popover is open: arrows move, Enter and Tab accept,
    /// Escape closes (variableTextKey, headerTextKey).
    fn suggest_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.req.vs.open {
            let items = self.var_items();
            if !items.is_empty() {
                let n = items.len();
                let vs = &mut self.req.vs;
                match key {
                    "down" => vs.index = (vs.index + 1) % n,
                    "up" => vs.index = (vs.index + n - 1) % n,
                    "enter" | "tab" => {
                        let choice = items[vs.index.min(n - 1)].text.clone();
                        self.accept_var(&choice, window, cx);
                    }
                    "escape" => {
                        vs.open = false;
                        vs.muted = true;
                    }
                    _ => return false,
                }
                return true;
            }
        }
        if self.req.hs.open {
            let items = self.header_items();
            if !items.is_empty() {
                let n = items.len();
                let hs = &mut self.req.hs;
                match key {
                    "down" => hs.index = (hs.index + 1) % n,
                    "up" => hs.index = (hs.index + n - 1) % n,
                    "enter" | "tab" => {
                        let choice = items[hs.index.min(n - 1)].text.clone();
                        self.accept_header(choice, window, cx);
                    }
                    "escape" => {
                        hs.open = false;
                        hs.muted = true;
                    }
                    _ => return false,
                }
                return true;
            }
        }
        false
    }

    /// Replaces the partial reference with `{{name}}`, caret after its braces
    /// (acceptVariableSuggestion).
    fn accept_var(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let vs = self.req.vs.clone();
        let Some(text) = self.field_text(&vs.field, cx) else { return };
        let chars: Vec<char> = text.chars().collect();
        let end = vs.end.min(chars.len());
        let start = vs.start.min(end);
        let inserted = format!("{{{{{name}}}}}");
        let next: String = chars[..start].iter().copied().chain(inserted.chars()).chain(chars[end..].iter().copied()).collect();
        let caret = char_to_byte(&next, start + inserted.chars().count());
        self.set_field_text(&vs.field, next, Some(caret), window, cx);
        self.req.vs = VarSuggest { field: vs.field, muted: true, seq: vs.seq, ..Default::default() };
    }

    /// Writes a chosen header key or value; a key accepted into a row with
    /// no value moves on to the value (acceptHeaderSuggestion).
    fn accept_header(&mut self, choice: String, window: &mut Window, cx: &mut Context<Self>) {
        let hs = self.req.hs.clone();
        let is_key = hs.field == "key";
        let key = kv_key(KvList::Headers, &hs.row, !is_key);
        self.set_field_text(&key, choice.clone(), None, window, cx);
        if is_key {
            let empty = self.s.active_request().and_then(|(r, _)| r.headers.iter().find(|h| h.id == hs.row).map(|h| h.value.trim().is_empty()));
            if empty == Some(true) {
                self.req.focus_next = Some(kv_key(KvList::Headers, &hs.row, true));
            }
        }
        let hs = &mut self.req.hs;
        hs.query = choice;
        hs.index = 0;
        hs.muted = true;
        hs.open = false;
        self.s.save();
    }

    // Variable hover and Ctrl+click.

    /// The variable token of a single-line field under the pointer.
    fn token_at(&self, key: &str, pos: Point<Pixels>, cx: &App) -> Option<VarHover> {
        let f = self.req.fields.get(key)?;
        if f.masked {
            return None;
        }
        let st = f.st.read(cx);
        let text = st.value().to_string();
        let w = self.s.ws()?;
        let (values, secrets) = w.active_var_info();
        let idx = char_bytes(&text);
        core::variable_tokens(&text, &values, &secrets).into_iter().find_map(|t| {
            let b = st.range_to_bounds(&(idx[t.start]..idx[t.end]))?;
            (pos.x >= b.left() && pos.x < b.right()).then(|| VarHover {
                field: key.into(),
                name: t.name,
                value: t.value,
                known: t.known,
                secret: t.secret,
                x: b.left(),
                seq: 0,
            })
        })
    }

    fn hover_field(&mut self, key: &str, pos: Point<Pixels>, cx: &mut Context<Self>) {
        match self.token_at(key, pos, cx) {
            Some(mut hit) => {
                if self.req.hover.as_ref().is_some_and(|h| h.field == hit.field && h.name == hit.name) {
                    return;
                }
                self.req.hover_seq += 1;
                hit.seq = self.req.hover_seq;
                self.req.hover = Some(hit);
            }
            None => {
                if !self.req.hover.as_ref().is_some_and(|h| h.field == key) {
                    return;
                }
                self.req.hover = None;
            }
        }
        cx.notify();
    }

    /// Escape: closes a popover or tooltip this page owns.
    pub fn dismiss_request(&mut self) -> bool {
        let r = &mut self.req;
        if r.vs.open || r.hs.open {
            r.vs.open = false;
            r.vs.muted = true;
            r.hs.open = false;
            r.hs.muted = true;
            return true;
        }
        r.hover.take().is_some()
    }

    // Building.

    /// A single-line field of the request page in MyGo's frame. Interactive
    /// fields show a variable's value on hover and open it on Ctrl+click.
    fn text_field(&self, key: &str, h: f32, size: f32, mono: bool, interactive: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = &self.pal;
        let Some(f) = self.req.fields.get(key) else { return div().id(eid("field", key)) };
        let st = f.st.clone();
        let input = Input::new(&st)
            .appearance(false)
            .context_menu(field_menu(cx.weak_entity(), st.clone()))
            .w_full()
            .h_full()
            .px(px(0.))
            .text_size(px(size));
        let frame = field_frame(p, h, &st, cx)
            .min_w_0()
            .when(mono, |d| d.font_family(MONO))
            .child(measure(&self.rects, format!("field:{key}")))
            .child(input)
            .id(eid("field", key));
        if !interactive {
            return frame;
        }
        let (k1, k2, k3) = (key.to_string(), key.to_string(), key.to_string());
        frame
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| this.hover_field(&k1, ev.position, cx)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !*hovered && this.req.hover.as_ref().is_some_and(|h| h.field == k2) {
                    this.req.hover = None;
                    cx.notify();
                }
            }))
            .capture_any_mouse_down(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                // A plain click places the caret; Ctrl+click opens the variable.
                if ev.button != MouseButton::Left || !ev.modifiers.control {
                    return;
                }
                if let Some(hit) = this.token_at(&k3, ev.position, cx) {
                    this.req.hover = None;
                    this.menu = None;
                    this.s.open_variable(&hit.name);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
    }

    /// The URL bar, editor tabs and response pane of the open request, split
    /// vertically by `s.split` percent.
    pub fn request_area(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((r, auth)) = self.s.active_request().map(|(r, col)| {
            let w = self.s.ws().unwrap();
            let res = w.resolve_auth(r, Some(col));
            let source_path = res.source.as_ref().map(|id| w.collection_path(id));
            let target = res.source.clone().or(Some(col.id.clone())).and_then(|id| w.collection(&id)).map(|c| (c.id.clone(), c.parent_id.is_empty()));
            (r.clone(), AuthView { kind: res.kind, source_path, target })
        }) else {
            return div().into_any_element();
        };
        let p = self.pal.clone();
        let editor = self.request_editor(&r, &auth, window, cx);
        let response = self.response_pane(&r, cx);
        let accent = p.accent;
        let split = self.s.split.clamp(15., 85.);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(measure(&self.rects, "req-split"))
            .child(div().w_full().h(relative(split / 100.)).flex_none().min_h_0().flex().flex_col().overflow_hidden().child(editor))
            .child(
                div().w_full().h(px(1.)).flex_none().relative().bg(hx(p.border)).child(
                    div()
                        .id("req-split-divider")
                        .group("req-split")
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(-3.))
                        .h(px(7.))
                        .cursor(CursorStyle::ResizeUpDown)
                        .flex()
                        .flex_col()
                        .justify_center()
                        .child(div().w_full().h(px(1.)).when(self.req.split_drag, |d| d.bg(hx(accent))).group_hover("req-split", move |s| s.bg(hx(accent))))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.req.split_drag = true;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                ),
            )
            .child(div().w_full().flex_1().min_h_0().flex().flex_col().overflow_hidden().child(response))
            .into_any_element()
    }

    fn request_editor(&mut self, r: &Request, auth: &AuthView, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let url_bar = self.url_bar(r, cx);
        let params = r.query.iter().filter(|q| q.enabled).count();
        let headers = r.headers.iter().filter(|h| h.enabled).count();
        let tab = self.s.req_tab.min(REQUEST_TABS.len() - 1);
        let mut tabs = div()
            .w_full()
            .h(px(38.))
            .pt(px(1.))
            .flex_none()
            .px(px(12.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .border_b_1()
            .border_color(hx(p.border));
        for (i, name) in REQUEST_TABS.iter().enumerate() {
            let count = match i {
                0 => params.to_string(),
                1 => headers.to_string(),
                2 if !matches!(r.body_type.as_str(), "none" | "") => "\u{2022}".into(),
                3 if auth.kind != "none" => "\u{2022}".into(),
                _ => String::new(),
            };
            tabs = tabs.child(tab_button(ElementId::NamedInteger("req-tab".into(), i as u64), &p, name, tab == i, &count).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.s.req_tab = i;
                    cx.notify();
                },
            )));
        }
        tabs = tabs.child(div().flex_1()).child(label(format!("{params} params \u{b7} {headers} headers"), 10., 400., p.muted));
        let body = match tab {
            0 => self.kv_tab(r, KvList::Query, cx),
            1 => self.kv_tab(r, KvList::Headers, cx),
            2 => self.body_tab(r, cx),
            3 => self.auth_tab(r, auth, cx),
            _ => self.options_tab(cx),
        };
        let _ = window;
        // The active tab fades in over the cleared pane.
        let content = div().w_full().flex_1().min_h_0().flex().flex_col().overflow_hidden().child(body).with_animation(
            ElementId::Name(format!("req-tab-{}-{tab}", r.id).into()),
            Animation::new(Duration::from_millis(130)).with_easing(ease_out),
            |el, t| el.opacity(t).mt(px(4. * (1. - t))),
        );
        div().size_full().flex().flex_col().min_h_0().child(url_bar).child(tabs).child(content).into_any_element()
    }

    fn url_bar(&self, r: &Request, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let mc = method_color(p, &r.method);
        let (hover, id) = (mc.alpha(0.20), r.id.clone());
        let method = button_base("method")
            .relative()
            .w(px(104.))
            .h(px(34.))
            .px(px(10.))
            .gap(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(hx(p.border))
            .bg(hx(mc.alpha(0.12)))
            .hover(move |s| s.bg(hx(hover)))
            .child(measure(&self.rects, "method"))
            .child(label(r.method.clone(), 11., 650., mc).flex_1())
            .child(icon("chevron-down", 11., p.muted))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let items = this.method_menu(&id);
                this.open_menu_below(items, "method", ev.position());
                cx.notify();
            }));
        let send = if self.s.is_sending(&r.id) {
            let fg = contrast_text(p.accent);
            button_base("sending")
                .h(px(34.))
                .px(px(14.))
                .gap(px(7.))
                .rounded(px(8.))
                .cursor_default()
                .bg(hx(p.accent.alpha(0.55)))
                .child(spinner(13., fg, "send"))
                .child(label("Sending\u{2026}", 12., 650., fg))
        } else {
            accent_button("send", p, "Send", "send").on_click(cx.listener(|this, _, _, cx| this.send_active(cx)))
        };
        let name = r.name.clone();
        div()
            .w_full()
            .h(px(58.))
            // MyGo rounds a half-pixel centering down the row; so does this.
            .pt(px(1.))
            .flex_none()
            .px(px(14.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(hx(p.border))
            .child(method)
            .child(self.text_field("url", 34., 12.2, true, true, cx).flex_1())
            .child(send)
            .child(icon_button("save-request", p, "save", "Save request", 34.).on_click(cx.listener(move |this, _, _, cx| {
                this.s.save();
                this.s.toast("Request saved", &name, "success");
                cx.notify();
            })))
    }

    /// The Params or Headers tab (paramsTab, headersTab).
    fn kv_tab(&self, r: &Request, list: KvList, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let rows = if list == KvList::Query { &r.query } else { &r.headers };
        let (add, hint, id) = if list == KvList::Query {
            (
                "Add parameter",
                "Parameters stay in sync with the URL. Enabled rows are sent with the request, using {{variables}}.",
                "params-scroll",
            )
        } else {
            (
                "Add header",
                "Use {{variables}} from the active environment in keys and values. Header values are sent exactly as written.",
                "headers-scroll",
            )
        };
        let rid = r.id.clone();
        let items: Vec<AnyElement> = rows.iter().map(|row| self.kv_row(&r.id, list, row, cx)).collect();
        div()
            .id(id)
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pt(px(12.))
                    .px(px(16.))
                    .pb(px(18.))
                    .gap(px(4.))
                    .child(kv_header(p))
                    .children(items)
                    .child(div().flex().flex_row().py(px(4.)).px(px(2.)).gap(px(4.)).child(add_row(eid("kv-add", id), p, add).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.s.add_kv(&rid, list);
                            cx.notify();
                        }),
                    )))
                    .child(hint_row(p, "braces", 13., hint).mt(px(12.))),
            )
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn kv_row(&self, req: &str, list: KvList, row: &KV, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let (r1, r2, row1, row2, en) = (req.to_string(), req.to_string(), row.id.clone(), row.id.clone(), row.enabled);
        let key = self.text_field(&kv_key(list, &row.id, false), 32., 12., false, true, cx).flex_basis(px(0.)).flex_grow(1.);
        let value = self.text_field(&kv_key(list, &row.id, true), 32., 12., false, true, cx).flex_basis(px(0.)).flex_grow(1.35);
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.))
            .py(px(3.))
            .px(px(2.))
            .child(div().w(px(22.)).flex_none().flex().child(checkbox(eid("kv-on", &row.id), p, en, "").on_click(cx.listener(
                move |this, _, _, cx| {
                    this.s.set_kv(&r1, list, &row1, KvEdit::Enabled(!en));
                    cx.notify();
                },
            ))))
            .child(key)
            .child(value)
            .child(icon_button(eid("kv-del", &row.id), p, "x", "Remove", 28.).on_click(cx.listener(move |this, _, _, cx| {
                this.s.remove_kv(&r2, list, &row2);
                if this.req.hs.row == row2 {
                    this.req.reset_header();
                }
                cx.notify();
            })))
            .into_any_element()
    }

    fn body_tab(&self, r: &Request, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let kind = if r.body_type.is_empty() { "none" } else { r.body_type.as_str() };
        // The body type as a segmented control.
        let mut seg = div().h(px(30.)).flex().flex_row().items_center().p(px(2.)).gap(px(2.)).rounded(px(8.)).bg(hx(p.field)).border_1().border_color(hx(p.border));
        // MyGo's Segmented: theme-size text, the pressed fill under the choice.
        let pressed = if p.dark { p.hover.mix(p.text, 0.06) } else { p.bg };
        let font = self.s.data.settings.font_size;
        let font = if font > 0. { font } else { 14. };
        for (key, name) in BODY_TYPES {
            let on = key == kind;
            let (hover, id) = (p.hover, r.id.clone());
            seg = seg.child(
                button_base(eid("body-type", key))
                    .h_full()
                    .px(px(12.))
                    .rounded(px(6.))
                    .when(on, |d| {
                        d.bg(hx(pressed)).shadow(vec![BoxShadow {
                            color: hsla(0., 0., 0., 0.12),
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(2.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                    })
                    .when(!on, |d| d.hover(move |s| s.bg(hx(hover))))
                    .child(label(name, font, 400., p.text))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.s.set_request_field(&id, ReqField::BodyType(key.to_string()));
                        this.s.save();
                        cx.notify();
                    })),
            );
        }
        let pretty = (kind == "json" && !r.body.trim().is_empty()).then(|| {
            small_button("pretty", p, "Pretty", "sparkles", "Format the JSON body").on_click(cx.listener(|this, _, window, cx| {
                let body = this.req.body.read(cx).value().to_string();
                match pretty_json_body(&body) {
                    Ok(pretty) => {
                        this.set_field_text("body", pretty, None, window, cx);
                        this.s.save();
                    }
                    Err(_) => this.s.toast(
                        "Cannot format the body",
                        "This is not valid JSON yet. Fix the syntax and try Pretty again.",
                        "error",
                    ),
                }
                cx.notify();
            }))
        });
        let top = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(label("Body type", 10.5, 600., p.muted).w(px(66.)).flex_none())
            .child(seg)
            .child(div().flex_1())
            .when(kind != "none", |d| d.child(label(format!("{} bytes", r.body.len()), 10., 400., p.muted)))
            .children(pretty);
        let editor = if kind == "none" {
            div()
                .w_full()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(icon("file", 28., p.muted.alpha(0.6)))
                .child(label("This request sends no body", 12., 400., p.muted))
        } else {
            let st = self.req.body.clone();
            // MyGo's text area: five lines tall at least, growing with the
            // text up to forty, rather than filling the pane.
            let lines = st.read(cx).value().split('\n').count().clamp(5, 40) as f32;
            div()
                .relative()
                .w_full()
                .flex_none()
                .h(px(lines * 15.6 + 6.))
                .min_h_0()
                .py(px(8.))
                .px(px(6.))
                .rounded(px(8.))
                .bg(hx(p.field))
                .border_1()
                .border_color(hx(p.border))
                .font_family(MONO)
                .child(measure(&self.rects, "field:body"))
                .child(focus_ring(st.read(cx).focus_handle(cx), p.accent, 8.))
                .child(Textarea::new(&st).appearance(false).with_size(gpui_component::Size::XSmall).context_menu(field_menu(cx.weak_entity(), st.clone())).w_full().h_full().p(px(0.)).text_size(px(12.)).line_height(relative(1.3)))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(12.))
            .px(px(16.))
            .pb(px(16.))
            .gap(px(10.))
            .child(top)
            .child(editor)
            .child(hint_row(
                p,
                "sparkles",
                12.,
                "Environment variables are substituted before sending. JSON is colored as you type, here and in responses; Pretty indents the body.",
            ))
            .into_any_element()
    }

    fn auth_tab(&self, r: &Request, auth: &AuthView, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let current = if r.auth_type.is_empty() { "inherit" } else { r.auth_type.as_str() };
        let label_of = core::AUTH_OPTIONS[core::auth_option_index(current)].1;
        let (hover, id) = (p.hover, r.id.clone());
        let select = button_base("auth-type")
            .relative()
            .w(px(240.))
            .h(px(32.))
            .px(px(10.))
            .gap(px(6.))
            .rounded(px(8.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .hover(move |s| s.bg(hx(hover)))
            .child(measure(&self.rects, "auth-type"))
            .child(label(label_of, 12., 400., p.text).flex_1())
            .child(icon("chevron-down", 11., p.muted))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let cur = this.s.request(&id).map(|(r, _)| if r.auth_type.is_empty() { "inherit".to_string() } else { r.auth_type.clone() }).unwrap_or_default();
                let items = core::AUTH_OPTIONS
                    .iter()
                    .map(|&(key, name)| {
                        let id = id.clone();
                        MenuItem {
                            checked: cur == key,
                            ..action(name, "", move |this, _, _| {
                                this.s.set_request_field(&id, ReqField::AuthType(key.to_string()));
                                this.s.save();
                            })
                        }
                    })
                    .collect();
                this.open_menu_below(items, "auth-type", ev.position());
                cx.notify();
            }));
        let field_label = |text: &str| label(text.to_string(), 10.5, 600., p.muted);
        let detail = match current {
            "inherit" => {
                let tint = if auth.kind == "none" { p.muted } else { p.accent };
                let (title, sub) = if auth.kind == "none" {
                    ("No authorization is inherited".to_string(), "Set it on a folder, or choose a type above.")
                } else {
                    let source = auth.source_path.as_ref().map(|s| format!(" from {s}")).unwrap_or_default();
                    (format!("{}{source}", core::auth_label(&auth.kind)), "The folder's value is used whenever this request is sent.")
                };
                let card = div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .py(px(11.))
                    .px(px(12.))
                    .gap(px(9.))
                    .rounded(px(9.))
                    .bg(hx(p.field))
                    .border_1()
                    .border_color(hx(p.border))
                    .child(icon("shield", 15., tint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(label(title, 11.5, 600., p.text))
                            .child(label(sub, 10.5, 400., p.muted)),
                    );
                let link = auth.target.clone().map(|(target, top)| {
                    let text = if top { "Collection authorization" } else { "Folder authorization" };
                    div().flex().flex_row().child(plain_button("auth-folder", p, text, "shield").on_click(cx.listener(move |this, _, _, cx| {
                        this.s.open_collection_auth(&target);
                        cx.notify();
                    })))
                });
                div().flex().flex_col().gap(px(14.)).child(card).children(link).into_any_element()
            }
            "bearer" => div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(field_label("Token"))
                .child(self.text_field("bearer", 34., 12., true, true, cx))
                .into_any_element(),
            "basic" => div()
                .flex()
                .flex_row()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(field_label("Username"))
                        .child(self.text_field("username", 34., 12., false, false, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(field_label("Password"))
                        .child(self.text_field("password", 34., 12., false, false, cx)),
                )
                .into_any_element(),
            _ => label("This request has no authorization header.", 11., 400., p.muted).into_any_element(),
        };
        div()
            .id("auth-scroll")
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pt(px(16.))
                    .px(px(18.))
                    .pb(px(20.))
                    .gap(px(14.))
                    .max_w(px(620.))
                    .child(label("Authentication", 13., 650., p.text))
                    .child(para(
                        "Requests use the nearest folder's authorization unless they set their own. Headers from here are added after the headers tab, so they win when both set Authorization.",
                        11.,
                        p.muted,
                    ))
                    .child(div().flex().flex_row().child(select))
                    .child(detail),
            )
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn options_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let (follow, skip) = (self.s.data.settings.follow_redirects, self.s.data.settings.skip_verify);
        div()
            .id("options-scroll")
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pt(px(16.))
                    .px(px(18.))
                    .pb(px(20.))
                    .gap(px(16.))
                    .max_w(px(650.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .py(px(10.))
                            .px(px(12.))
                            .gap(px(8.))
                            .rounded(px(9.))
                            .bg(hx(p.field))
                            .border_1()
                            .border_color(hx(p.border))
                            .child(icon("shield", 14., p.accent))
                            .child(para("Client certificates are matched to the request host automatically. Manage them in Settings.", 10.5, p.muted).flex_1()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(label("Description", 11., 600., p.muted))
                            .child(self.text_field("desc", 34., 12., false, false, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .child(checkbox("opt-follow", p, follow, "Follow redirects").on_click(cx.listener(move |this, _, _, cx| {
                                this.s.set_follow_redirects(!follow);
                                cx.notify();
                            })))
                            .child(checkbox("opt-skip", p, skip, "Skip TLS verification").on_click(cx.listener(move |this, _, _, cx| {
                                this.s.set_skip_verify(!skip);
                                cx.notify();
                            })))
                            .when(skip, |d| d.child(badge("insecure", p.bad))),
                    )
                    .child(label("Redirect and TLS options apply to every request. The request timeout is in Settings.", 10.5, 400., p.muted)),
            )
            .overflow_y_scrollbar()
            .into_any_element()
    }

    // Response pane.

    fn response_pane(&mut self, r: &Request, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let sending = self.s.is_sending(&r.id);
        let res = self.s.responses.get(&r.id).map(|res| RespView {
            code: res.status_code,
            status: res.status.clone(),
            duration: res.duration_ms,
            size: res.size,
            error: res.error.clone(),
            headers: res.headers.clone(),
            binary: !res.bytes.is_empty(),
            image: res.is_image(),
            mime: res.mime.clone(),
            filename: res.filename.clone(),
        });
        let tab = self.s.resp_tab;
        let mut head = div()
            .w_full()
            .h(px(40.))
            .flex_none()
            .px(px(14.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(hx(p.border))
            .child(label("Response", 11.5, 650., p.muted).pr(px(8.)));
        let meta = |t: String| label(t, 10., 400., p.muted);
        if sending {
            head = head.child(spinner(12., p.muted, "resp-head")).child(meta("Waiting for server\u{2026}".into()));
        } else if let Some(res) = &res {
            if !res.error.is_empty() {
                head = head.child(badge("error", p.bad));
            } else {
                head = head
                    .child(status_pill(&p, res.code))
                    .child(meta(res.status.clone()))
                    .child(meta("\u{b7}".into()))
                    .child(meta(core::short_duration(res.duration)))
                    .child(meta("\u{b7}".into()))
                    .child(meta(core::short_size(res.size)));
            }
        }
        head = head.child(div().flex_1());
        if let Some(res) = res.as_ref().filter(|res| res.error.is_empty() && !sending) {
            head = head
                .child(tab_button("resp-body", &p, "Body", tab == 0, "").on_click(cx.listener(|this, _, _, cx| {
                    this.s.resp_tab = 0;
                    cx.notify();
                })))
                .child(tab_button("resp-headers", &p, "Headers", tab == 1, &res.headers.len().to_string()).on_click(cx.listener(|this, _, _, cx| {
                    this.s.resp_tab = 1;
                    cx.notify();
                })));
            // A binary body has no text to copy: saving it is the useful action.
            if tab == 1 || !res.binary {
                head = head.child(icon_button("resp-copy", &p, "copy", "Copy response", 28.).on_click(cx.listener(|this, _, _, cx| {
                    let text = match this.s.current_response() {
                        Some(res) if this.s.resp_tab == 1 => core::headers_text(&res.headers),
                        Some(res) => res.body.clone(),
                        None => return,
                    };
                    this.copy_text(text, "Copied to clipboard", "The response is on your clipboard.", cx);
                    cx.notify();
                })));
            } else {
                head = head.child(icon_button("resp-save", &p, "download", "Save response", 28.).on_click(cx.listener(|this, _, _, cx| this.save_response_file(cx))));
            }
        }

        // One state of the pane at a time, each fading in.
        let state = match &res {
            _ if sending => "sending",
            None => "empty",
            Some(res) if !res.error.is_empty() => "error",
            _ if tab == 1 => "headers",
            _ => "body",
        };
        let centered = || div().size_full().flex().flex_col().items_center().justify_center();
        let body = match (state, &res) {
            ("sending", _) => centered()
                .gap(px(10.))
                .child(spinner(26., p.accent, "resp-body"))
                .child(label("Sending request", 13., 600., p.text))
                .child(label("The response will appear here.", 11., 400., p.muted))
                .into_any_element(),
            ("error", Some(res)) => {
                let err = res.error.clone();
                centered()
                    .p(px(24.))
                    .child(
                        div()
                            .id("resp-error")
                            .max_w(px(520.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .p(px(16.))
                            .rounded(px(12.))
                            .bg(hx(p.bad.alpha(0.08)))
                            .border_1()
                            .border_color(hx(p.bad.alpha(0.18)))
                            .child(div().flex().flex_row().items_center().gap(px(8.)).child(icon("alert", 16., p.bad)).child(label("Request failed", 12., 650., p.bad)))
                            .child(para(err.clone(), 11., p.text))
                            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                let e = err.clone();
                                this.open_menu(vec![action("Copy all", "clipboard", move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(e.clone())))], ev.position);
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }
            ("headers", Some(res)) => self.response_headers(&res.headers, cx),
            ("body", Some(res)) => self.response_body(res, cx),
            _ => centered()
                .gap(px(7.))
                .child(icon("send", 28., p.muted.alpha(0.45)))
                .child(label("Send a request to see the response", 12., 400., p.muted))
                .child(label(format!("{SEND_SHORTCUT} sends from anywhere"), 10., 400., p.muted.alpha(0.7)))
                .into_any_element(),
        };
        let content = div().w_full().flex_1().min_h_0().flex().flex_col().overflow_hidden().child(body).with_animation(
            ElementId::Name(format!("response:{}:{state}", r.id).into()),
            Animation::new(Duration::from_millis(140)).with_easing(ease_out),
            |el, t| el.opacity(t).mt(px(3. * (1. - t))),
        );
        div().size_full().flex().flex_col().min_h_0().child(head).child(content).into_any_element()
    }

    fn response_headers(&self, headers: &[HeaderLine], cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let all = core::headers_text(headers);
        let rows: Vec<AnyElement> = headers
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let (value, all) = (h.value.clone(), all.clone());
                div()
                    .id(ElementId::NamedInteger("resp-header".into(), i as u64))
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(12.))
                    .py(px(3.))
                    .px(px(2.))
                    .font_family(MONO)
                    // Cascadia Mono's own line height, which MyGo uses.
                    .line_height(relative(1.17))
                    .child(label(h.key.clone(), 10.5, 650., p.text).w(px(190.)).flex_none().whitespace_normal())
                    .child(para(h.value.clone(), 10.5, p.muted).flex_1().min_w_0())
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let (v, a) = (value.clone(), all.clone());
                        this.open_menu(
                            vec![
                                action("Copy", "copy", move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(v.clone()))),
                                action("Copy all", "clipboard", move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(a.clone()))),
                            ],
                            ev.position,
                        );
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .id("resp-headers-scroll")
            .size_full()
            .child(div().flex().flex_col().gap(px(4.)).pt(px(12.)).px(px(16.)).pb(px(16.)).children(rows))
            .overflow_y_scrollbar()
            .into_any_element()
    }

    /// The body: its text, an image preview, or a card for any other binary
    /// download (responseBody).
    fn response_body(&self, res: &RespView, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let image = res.image.then(|| self.req.image.as_ref().and_then(|(_, d)| d.clone())).flatten();
        if let Some((img_src, w, h)) = image {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .pt(px(12.))
                .px(px(16.))
                .pb(px(16.))
                .gap(px(10.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(icon("eye", 13., p.muted))
                        .child(label(format!("{} \u{b7} {w} \u{d7} {h}", media_label(&res.mime)), 10.5, 400., p.muted))
                        .child(div().flex_1())
                        .child(plain_button("img-save", p, "Save\u{2026}", "download").on_click(cx.listener(|this, _, _, cx| this.save_response_file(cx)))),
                )
                .child(
                    div()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .p(px(10.))
                        .rounded(px(10.))
                        .bg(hx(p.field))
                        .border_1()
                        .border_color(hx(p.border))
                        .child(img(img_src).size_full().object_fit(ObjectFit::Contain)),
                )
                .into_any_element();
        }
        if res.binary {
            let name = if res.filename.is_empty() { "response.bin".to_string() } else { res.filename.clone() };
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .p(px(24.))
                .child(
                    div()
                        .w(px(360.))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .p(px(18.))
                        .rounded(px(14.))
                        .bg(hx(p.field))
                        .border_1()
                        .border_color(hx(p.border))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .size(px(42.))
                                        .flex_none()
                                        .rounded(px(11.))
                                        .bg(hx(p.accent.alpha(0.12)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon("file", 20., p.accent)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .child(para(name, 12.5, p.text).font_weight(FontWeight(600.)))
                                        .child(label(format!("{} \u{b7} {}", media_label(&res.mime), core::short_size(res.size)), 10.5, 400., p.muted)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(8.))
                                .child(accent_button("file-save", p, "Save\u{2026}", "download").on_click(cx.listener(|this, _, _, cx| this.save_response_file(cx))))
                                .child(plain_button("file-open", p, "Open", "external").on_click(cx.listener(|this, _, _, cx| this.open_response_file(cx)))),
                        ),
                )
                .into_any_element();
        }
        let st = self.req.resp.clone();
        div()
            .size_full()
            // The text area pads its text by 4px on the sides at this size.
            .pt(px(14.))
            .px(px(12.))
            .pb(px(16.))
            .font_family(MONO)
            .child(
                Textarea::new(&st)
                    .appearance(false)
                    .readonly(true)
                    .with_size(gpui_component::Size::XSmall)
                    .context_menu(selectable_menu(cx.weak_entity(), st.clone()))
                    .size_full()
                    .p(px(0.))
                    .text_size(px(11.2))
                    .line_height(relative(1.55)),
            )
            .into_any_element()
    }

    /// Writes a binary response wherever the user chooses (saveResponseFile).
    fn save_response_file(&mut self, cx: &mut Context<Self>) {
        let Some(res) = self.s.current_response() else { return };
        let name = if res.filename.is_empty() { "response.bin".to_string() } else { res.filename.clone() };
        let bytes = if res.bytes.is_empty() { res.body.clone().into_bytes() } else { res.bytes.clone() };
        let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_else(|| ".".into());
        let downloads = home.join("Downloads");
        let dir = if downloads.is_dir() { downloads } else { home };
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let res = std::fs::write(&path, &bytes);
            let _ = this.update(cx, |this, cx| {
                match res {
                    Err(e) => this.s.toast("Could not save the response", &e.to_string(), "error"),
                    Ok(()) => {
                        let base = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        this.s.toast("Response saved", &base, "success");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Writes a binary response to a temporary file and opens it with the
    /// system's default application (openResponseFile).
    fn open_response_file(&mut self, cx: &mut Context<Self>) {
        let Some(res) = self.s.current_response() else { return };
        let name = if res.filename.is_empty() { "response.bin".to_string() } else { res.filename.clone() };
        let dir = std::env::temp_dir().join(format!("oxide-post-response-{}", core::new_id("r")));
        let path = dir.join(name);
        let written = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, &res.bytes));
        match written {
            Err(e) => self.s.toast("Could not open the response", &e.to_string(), "error"),
            Ok(()) => cx.open_with_system(&path),
        }
        cx.notify();
    }

    // Overlays.

    /// Floating layers of the request page: the split drag, the header and
    /// variable suggestions and the variable tooltip.
    pub fn request_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.s.page != crate::state::Page::Request || self.s.active_request().is_none() {
            self.req.split_drag = false;
            return None;
        }
        let mut kids: Vec<AnyElement> = vec![];
        if self.req.split_drag {
            kids.push(
                div()
                    .id("req-split-drag")
                    .absolute()
                    .size_full()
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        let Some(b) = this.rects.borrow().get("req-split").copied() else { return };
                        let h = f32::from(b.size.height);
                        if h > 0. {
                            this.s.split = (f32::from(ev.position.y - b.top()) / h * 100.).clamp(15., 85.);
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.req.split_drag = false;
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        let win_w = f32::from(window.viewport_size().width);
        let clamp_x = |x: f32, w: f32| x.min(win_w - w - 8.).max(8.);
        if self.req.vs.open {
            let items = self.var_items();
            let key = self.req.vs.field.clone();
            if let Some(field) = self.rects.borrow().get(&format!("field:{key}")).copied() {
                let text = self.field_text(&key, cx).unwrap_or_default();
                let start = char_to_byte(&text, self.req.vs.start);
                let caret = if key == "body" {
                    self.req.body.read(cx).range_to_bounds(&(start..start))
                } else {
                    self.req.fields.get(&key).and_then(|f| f.st.read(cx).range_to_bounds(&(start..start)))
                };
                let left = caret.map_or(field.left() + px(11.), |c| c.left());
                // Under the token's line in the body, under the field otherwise.
                let top = match (key == "body", caret) {
                    (true, Some(c)) => c.bottom().min(field.bottom()) + px(4.),
                    _ => field.bottom() + px(4.),
                };
                let rows = items
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let text = s.text.clone();
                        self.suggestion_row(ElementId::NamedInteger("var-suggest".into(), i as u64), s, i == self.req.vs.index)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.accept_var(&text, window, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                    })
                    .collect();
                kids.push(self.suggest_panel("variable-suggest", clamp_x(f32::from(left), 280.), f32::from(top), 280., self.req.vs.seq, rows));
            }
        } else if self.req.hs.open {
            let items = self.header_items();
            let key = kv_key(KvList::Headers, &self.req.hs.row, self.req.hs.field == "value");
            if let Some(field) = self.rects.borrow().get(&format!("field:{key}")).copied() {
                let rows = items
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let text = s.text.clone();
                        self.suggestion_row(ElementId::NamedInteger("header-suggest".into(), i as u64), s, i == self.req.hs.index)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.accept_header(text.clone(), window, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                    })
                    .collect();
                kids.push(self.suggest_panel(
                    "header-suggest",
                    clamp_x(f32::from(field.left()), 324.),
                    f32::from(field.bottom()) + 4.,
                    324.,
                    self.req.hs.seq,
                    rows,
                ));
            }
        }
        if let Some(tip) = self.variable_tooltip() {
            kids.push(tip);
        }
        if kids.is_empty() {
            return None;
        }
        Some(layer(window, 2, div().size_full().children(kids)).into_any_element())
    }

    /// A completion with the part that matched in the accent, drawn as one
    /// run of text (suggestionText).
    fn suggestion_row(&self, id: ElementId, s: &Suggestion, selected: bool) -> Stateful<Div> {
        let p = &self.pal;
        let hover = p.hover;
        let (a, b) = (char_to_byte(&s.text, s.match_start), char_to_byte(&s.text, s.match_end));
        let highlights = if b > a { vec![(a..b, style(p.accent, Some(650.)))] } else { vec![] };
        div()
            .id(id)
            .w_full()
            .h(px(32.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.))
            .gap(px(6.))
            .rounded(px(7.))
            .cursor_pointer()
            .when(selected, |d| d.bg(hx(p.accent.alpha(0.12))))
            .when(!selected, |d| d.hover(move |s| s.bg(hx(hover))))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(px(11.5))
                    .text_color(hx(p.text))
                    .whitespace_nowrap()
                    .child(StyledText::new(s.text.clone()).with_highlights(highlights)),
            )
            .child(div().flex_1())
            .when(selected, |d| d.child(label("\u{21b5}", 10., 400., p.muted)))
    }

    /// A suggestion popover panel (menuPanel), rising into place.
    fn suggest_panel(&self, id: &'static str, left: f32, top: f32, width: f32, seq: usize, rows: Vec<AnyElement>) -> AnyElement {
        let p = &self.pal;
        div()
            .id(id)
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .bg(hx(p.panel))
            .rounded(px(11.))
            .border_1()
            .border_color(hx(p.border))
            .shadow(vec![BoxShadow {
                color: hx(p.shadow),
                offset: point(px(0.), px(18.)),
                blur_radius: px(48.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .children(rows)
            .with_animation(
                ElementId::NamedInteger(id.into(), seq as u64),
                Animation::new(Duration::from_millis(SUGGEST_MS)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(-4. * (1. - t))),
            )
            .into_any_element()
    }

    /// The hovered variable's value in a card under its token
    /// (variableTooltip). It takes no pointer events, so the field stays hovered.
    fn variable_tooltip(&self) -> Option<AnyElement> {
        let p = &self.pal;
        let h = self.req.hover.as_ref()?;
        let field = self.rects.borrow().get(&format!("field:{}", h.field)).copied()?;
        let left = field.left() + (h.x - field.left()).min(px(180.)).max(px(0.));
        let value = if !h.known {
            label("Not defined in this workspace", 10.5, 400., p.muted)
        } else if h.secret {
            label("\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}  (secret value)", 10.5, 400., p.muted)
        } else {
            label_trunc(h.value.clone(), 10.5, 400., p.text)
        };
        Some(
            div()
                .absolute()
                .left(left)
                .top(field.bottom() + px(4.))
                .w(px(252.))
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .bg(hx(p.panel))
                .rounded(px(11.))
                .border_1()
                .border_color(hx(p.border))
                .shadow(vec![BoxShadow {
                    color: hx(p.shadow),
                    offset: point(px(0.), px(12.)),
                    blur_radius: px(32.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.))
                        .child(dot(if h.known { p.good } else { p.bad }, 6.))
                        .child(label_trunc(h.name.clone(), 11., 650., p.text)),
                )
                .child(value)
                .child(label("Ctrl+click to open", 9.5, 400., p.muted))
                .with_animation(
                    ElementId::NamedInteger("variable-tip".into(), h.seq as u64),
                    Animation::new(Duration::from_millis(110)).with_easing(ease_out),
                    |el, t| el.opacity(t).mt(px(-3. * (1. - t))),
                )
                .into_any_element(),
        )
    }
}

/// Pushes the model's value into a field when the model changed from
/// elsewhere, or when the field now shows another request.
fn push_value(f: &mut TextField, req: &str, value: &str, window: &mut Window, cx: &mut Context<MainView>) {
    if f.req == req && f.last == value {
        return;
    }
    f.req = req.to_string();
    f.last = value.to_string();
    if f.st.read(cx).value().as_ref() != value {
        let v = value.to_string();
        f.st.update(cx, |st, cx| st.set_value(v, window, cx));
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's glob would make `#[test]` mean `gpui::test`.
    use super::{
        JsonKind, Palette, VarInfo, byte_to_char, char_to_byte, hx, json_decorations, json_tokens, merge_decorations, pretty_json_body,
        syntax_colors, theme, variable_decorations, variable_suggestions,
    };
    use crate::core::{CustomTheme, Settings};

    fn colored(body: &str, kind: JsonKind) -> Vec<&str> {
        json_tokens(body).into_iter().filter(|(_, k)| *k == kind).map(|(r, _)| &body[r]).collect()
    }

    fn palette(theme: &str, custom: Vec<CustomTheme>) -> Palette {
        theme::resolve_palette(&Settings { theme: theme.into(), ..Default::default() }, true, &custom)
    }

    #[test]
    fn json_tokens_separate_keys_from_strings() {
        let body = r#"{"name": "Oxide Post", "count": 12, "ok": true, "none": null, "list": ["a", "b"]}"#;
        assert_eq!(colored(body, JsonKind::Key), [r#""name""#, r#""count""#, r#""ok""#, r#""none""#, r#""list""#]);
        assert_eq!(colored(body, JsonKind::Str), [r#""Oxide Post""#, r#""a""#, r#""b""#]);
        assert_eq!(colored(body, JsonKind::Num), ["12"]);
        assert_eq!(colored(body, JsonKind::Lit), ["true", "null"]);
    }

    #[test]
    fn json_tokens_survive_escapes_and_unicode() {
        let body = r#"{"quote": "say \"hi\"", "after": 1, "é": "ü\\"}"#;
        assert_eq!(colored(body, JsonKind::Str), [r#""say \"hi\"""#, r#""ü\\""#]);
        assert_eq!(colored(body, JsonKind::Key), [r#""quote""#, r#""after""#, r#""é""#]);
        // An unfinished escape at the end stays inside the text.
        for (r, _) in json_tokens("{\"a\\") {
            assert!(r.end <= 4);
        }
    }

    #[test]
    fn syntax_colors_follow_the_panel_not_the_dark_flag() {
        assert!(syntax_colors(&palette("nocturne", vec![])).dark);
        assert!(!syntax_colors(&palette("daylight", vec![])).dark);
    }

    #[test]
    fn custom_light_surface_picks_light_colors() {
        let ct = CustomTheme { id: "theme_t".into(), base: "nocturne".into(), surface: "#ffffff".into(), ..Default::default() };
        let p = palette("theme_t", vec![ct]);
        assert_eq!(syntax_colors(&p).dark, theme::relative_luminance(p.field) < 0.45);
    }

    #[test]
    fn pretty_json_body_formats_and_keeps_key_order() {
        assert_eq!(pretty_json_body(r#"{"z":1,"a":[true,null]}"#).unwrap(), "{\n  \"z\": 1,\n  \"a\": [\n    true,\n    null\n  ]\n}");
        assert!(pretty_json_body(r#"{"a":"#).is_err());
        assert!(pretty_json_body("   ").is_err());
    }

    #[test]
    fn body_decorations_stay_inside_and_variables_win() {
        let p = palette("nocturne", vec![]);
        let vars = VarInfo { values: [("id".to_string(), "1".to_string())].into(), ..Default::default() };
        let body = r#"{"ü": "{{id}}/x", "n": 1}"#;
        let deco = merge_decorations(json_decorations(body, &syntax_colors(&p)), variable_decorations(body, &vars, &p));
        for (r, _) in &deco {
            assert!(r.start < r.end && r.end <= body.len() && body.is_char_boundary(r.start) && body.is_char_boundary(r.end));
        }
        let var = deco.iter().find(|(r, _)| &body[r.clone()] == "{{id}}").expect("variable range");
        assert_eq!(var.1.color, Some(hx(p.accent)));
        // The string around it keeps its color on both sides, without overlap.
        let mut sorted: Vec<_> = deco.iter().map(|(r, _)| r.clone()).collect();
        sorted.sort_by_key(|r| r.start);
        assert!(sorted.windows(2).all(|w| w[0].end <= w[1].start));
    }

    #[test]
    fn char_and_byte_offsets_convert() {
        let s = "é{{x";
        assert_eq!(char_to_byte(s, 1), 2);
        assert_eq!(char_to_byte(s, 9), s.len());
        assert_eq!(byte_to_char(s, 2), 1);
        assert_eq!(byte_to_char(s, s.len()), 4);
    }

    #[test]
    fn variable_suggestions_offer_all_after_braces() {
        let names: Vec<String> = ["apiKey", "baseUrl", "token"].map(String::from).into();
        assert_eq!(variable_suggestions(&names, "").len(), 3);
        let got = variable_suggestions(&names, "ba");
        assert_eq!(got[0].text, "baseUrl");
        assert!(variable_suggestions(&names, "zz").is_empty());
    }
}
