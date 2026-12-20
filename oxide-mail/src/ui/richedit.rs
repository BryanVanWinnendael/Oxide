//! The rich-text editor shared by the signature editor and compose: MyGo's
//! richtext.Document and Editor cut to what Oxide Mail uses, with the
//! formatting bar both views draw (signature_editor.go, compose.go
//! composeToolbar).
//!
//! `RichDoc` is a text of styled characters (U+FFFC holds an image),
//! paragraph styles, the selection with its typing attributes, and undo. It
//! reads and writes the same rich-text JSON as the Go app
//! (`mail::RichText`). `RichEditor` is the entity that lays it out, paints it
//! and takes keyboard and IME input; `MainView::rich_toolbar` draws the
//! formatting bar for it.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Copy as CopyText, Cut, Delete, Input, InputEvent, InputState, Paste, SelectAll};

use super::MainView;
use super::kit::*;
use super::menu::{MenuItem, action, separator};
use crate::mail::{RichAttachment, RichAttributes, RichParagraph, RichParagraphStyle, RichRun, RichText};
use crate::theme::{self, Color, Palette, parse_theme_color};

/// The character an inline image takes in the text.
pub(super) const OBJ: char = '\u{FFFC}';

/// The families the editor offers; "" takes the system font.
const SIG_FONTS: [(&str, &str); 8] = [
    ("System", ""),
    ("Arial", "Arial, Helvetica, sans-serif"),
    ("Georgia", "Georgia, serif"),
    ("Times New Roman", "Times New Roman, Times, serif"),
    ("Courier New", "Courier New, Courier, monospace"),
    ("Verdana", "Verdana, Geneva, sans-serif"),
    ("Trebuchet MS", "Trebuchet MS, sans-serif"),
    ("Tahoma", "Tahoma, sans-serif"),
];

const SIG_SIZES: [&str; 11] = ["10", "11", "12", "13", "14", "16", "18", "20", "24", "28", "32"];

/// The text colors the color well offers.
const SIG_COLORS: [&str; 24] = [
    "#111111", "#444444", "#777777", "#aaaaaa", "#ffffff", "#2563eb", "#0ea5e9", "#14b8a6", "#16a34a", "#84cc16",
    "#eab308", "#f97316", "#dc2626", "#db2777", "#9333ea", "#6d28d9", "#1e3a8a", "#0f766e", "#166534", "#854d0e",
    "#9a3412", "#991b1b", "#831843", "#4c1d95",
];

// ------------------------------------------------------------- document ---

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub at: RichAttributes,
    pub att: Option<RichAttachment>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatState {
    Off,
    On,
    Mixed,
}

/// The formats of the selection, as the toolbar shows them.
pub struct Formatting {
    pub at: RichAttributes,
    pub bold: FormatState,
    pub italic: FormatState,
    pub underline: FormatState,
    pub strike: FormatState,
    pub para: RichParagraphStyle,
    pub paras_mixed: bool,
}

#[derive(Clone)]
struct Snap {
    cells: Vec<Cell>,
    paras: Vec<RichParagraphStyle>,
    sel: (usize, usize),
}

/// Formats that end with their run: typing after a link does not continue it.
fn extending(mut a: RichAttributes) -> RichAttributes {
    a.link.clear();
    a.code = false;
    a.tag.clear();
    a
}

pub struct RichDoc {
    pub(super) cells: Vec<Cell>,
    /// One style per paragraph: the newlines in `cells` plus one.
    pub(super) paras: Vec<RichParagraphStyle>,
    pub(super) anchor: usize,
    pub(super) caret: usize,
    typing: Option<RichAttributes>,
    pub version: u64,
    undo: Vec<(Snap, Snap)>,
    redo: Vec<(Snap, Snap)>,
    coalesce: bool,
    last_edit: Instant,
}

impl RichDoc {
    /// A document of `text`, the caret at its end.
    pub fn new(text: &RichText) -> RichDoc {
        let mut cells = vec![];
        let mut paras = vec![];
        for (i, p) in text.paragraphs.iter().enumerate() {
            if i > 0 {
                let at = text.paragraphs[i - 1].runs.last().map(|r| extending(r.attributes.clone())).unwrap_or_default();
                cells.push(Cell { ch: '\n', at, att: None });
            }
            paras.push(p.style.clone());
            for r in &p.runs {
                for ch in r.text.chars().filter(|c| *c != '\n' && *c != '\r') {
                    let att = if ch == OBJ { r.attachment.clone() } else { None };
                    cells.push(Cell { ch, at: r.attributes.clone(), att });
                }
            }
        }
        if paras.is_empty() {
            paras.push(RichParagraphStyle::default());
        }
        let n = cells.len();
        RichDoc {
            cells,
            paras,
            anchor: n,
            caret: n,
            typing: None,
            version: 1,
            undo: vec![],
            redo: vec![],
            coalesce: false,
            last_edit: Instant::now(),
        }
    }

    /// The text in the saved shape: paragraphs of runs of equal attributes.
    pub fn to_rich(&self) -> RichText {
        let mut out = RichText::default();
        let mut pi = 0;
        let mut para = RichParagraph { style: self.paras[0].clone(), runs: vec![] };
        for c in &self.cells {
            if c.ch == '\n' {
                out.paragraphs.push(std::mem::take(&mut para));
                pi += 1;
                para.style = self.paras.get(pi).cloned().unwrap_or_default();
                continue;
            }
            if c.att.is_none()
                && let Some(last) = para.runs.last_mut()
                && last.attachment.is_none()
                && last.attributes == c.at
            {
                last.text.push(c.ch);
                continue;
            }
            para.runs.push(RichRun { text: c.ch.to_string(), attributes: c.at.clone(), attachment: c.att.clone() });
        }
        out.paragraphs.push(para);
        out
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    #[cfg(test)]
    pub fn plain_text(&self) -> String {
        self.cells.iter().filter(|c| c.ch != OBJ).map(|c| c.ch).collect()
    }

    pub fn span(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }

    pub fn set_selection(&mut self, anchor: usize, caret: usize) {
        let n = self.cells.len();
        self.anchor = anchor.min(n);
        self.caret = caret.min(n);
        self.typing = None;
        self.coalesce = false;
    }

    fn para_index(&self, pos: usize) -> usize {
        self.cells[..pos.min(self.cells.len())].iter().filter(|c| c.ch == '\n').count()
    }

    /// The paragraph holding `pos`: its first rune and its newline (or the end).
    fn para_bounds(&self, pos: usize) -> (usize, usize) {
        let pos = pos.min(self.cells.len());
        let ps = self.cells[..pos].iter().rposition(|c| c.ch == '\n').map(|i| i + 1).unwrap_or(0);
        let pe = self.cells[pos..].iter().position(|c| c.ch == '\n').map(|i| pos + i).unwrap_or(self.cells.len());
        (ps, pe)
    }

    fn attrs_at(&self, i: usize) -> RichAttributes {
        self.cells.get(i).or(self.cells.last()).map(|c| c.at.clone()).unwrap_or_default()
    }

    /// The attributes typing gets (TypingAttributes).
    pub fn typing_attributes(&self) -> RichAttributes {
        if let Some(t) = &self.typing {
            return t.clone();
        }
        let (a, z) = self.span();
        if a < z {
            return self.attrs_at(a);
        }
        let (ps, pe) = self.para_bounds(a);
        if a == ps {
            return extending(self.attrs_at(a));
        }
        let before = self.attrs_at(a - 1);
        let after = if a == pe { RichAttributes::default() } else { self.attrs_at(a) };
        let mut t = extending(before.clone());
        if before.link == after.link {
            t.link = before.link.clone();
        }
        if before.code && after.code {
            t.code = true;
        }
        if before.tag == after.tag {
            t.tag = before.tag.clone();
        }
        t
    }

    fn snap(&self) -> Snap {
        Snap { cells: self.cells.clone(), paras: self.paras.clone(), sel: (self.anchor, self.caret) }
    }

    /// Runs `f` as one step of undo, joined to the last one while typing.
    fn edit(&mut self, join: bool, f: impl FnOnce(&mut RichDoc)) {
        let before = self.snap();
        f(self);
        if self.cells == before.cells && self.paras == before.paras {
            return;
        }
        let after = self.snap();
        let now = Instant::now();
        if join
            && self.coalesce
            && now.duration_since(self.last_edit) < Duration::from_secs(1)
            && let Some(last) = self.undo.last_mut()
        {
            last.1 = after;
        } else {
            self.undo.push((before, after));
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.coalesce = join;
        self.last_edit = now;
        self.version += 1;
    }

    /// Replaces runes, keeping one paragraph style per paragraph: new
    /// paragraphs take the style of the one they split.
    fn replace_cells(&mut self, start: usize, end: usize, new: Vec<Cell>) {
        let removed = self.cells[start..end].iter().filter(|c| c.ch == '\n').count();
        let added = new.iter().filter(|c| c.ch == '\n').count();
        let pi = self.para_index(start);
        let style = self.paras[pi].clone();
        self.paras.drain(pi + 1..pi + 1 + removed);
        for _ in 0..added {
            self.paras.insert(pi + 1, style.clone());
        }
        self.cells.splice(start..end, new);
    }

    /// Replaces the selection with `s` in the typing attributes.
    pub fn insert_text(&mut self, s: &str, join: bool) {
        let s = s.replace("\r\n", "\n").replace(['\r', '\u{2029}'], "\n");
        let at = self.typing_attributes();
        let cells: Vec<Cell> = s
            .chars()
            .map(|ch| Cell { ch, at: if ch == '\n' { extending(at.clone()) } else { at.clone() }, att: None })
            .collect();
        self.insert_cells(cells, join);
    }

    pub fn insert_cells(&mut self, cells: Vec<Cell>, join: bool) {
        let (a, z) = self.span();
        let n = cells.len();
        self.edit(join, |d| {
            d.replace_cells(a, z, cells);
            d.anchor = a + n;
            d.caret = a + n;
            d.typing = None;
        });
    }

    pub fn delete_range(&mut self, a: usize, z: usize) {
        if a >= z || z > self.cells.len() {
            return;
        }
        self.edit(false, |d| {
            d.replace_cells(a, z, vec![]);
            d.anchor = a;
            d.caret = a;
            d.typing = None;
        });
    }

    pub fn backspace(&mut self, word: bool) {
        let (a, z) = self.span();
        if a < z {
            return self.delete_range(a, z);
        }
        if a == 0 {
            return;
        }
        let from = if word { self.prev_word(a) } else { a - 1 };
        self.delete_range(from, a);
    }

    pub fn delete_forward(&mut self, word: bool) {
        let (a, z) = self.span();
        if a < z {
            return self.delete_range(a, z);
        }
        if a >= self.cells.len() {
            return;
        }
        let to = if word { self.next_word(a) } else { a + 1 };
        self.delete_range(a, to);
    }

    pub fn prev_word(&self, pos: usize) -> usize {
        let mut i = pos.min(self.cells.len());
        while i > 0 && self.cells[i - 1].ch.is_whitespace() {
            i -= 1;
        }
        while i > 0 && !self.cells[i - 1].ch.is_whitespace() {
            i -= 1;
        }
        i
    }

    pub fn next_word(&self, pos: usize) -> usize {
        let n = self.cells.len();
        let mut i = pos.min(n);
        while i < n && self.cells[i].ch.is_whitespace() {
            i += 1;
        }
        while i < n && !self.cells[i].ch.is_whitespace() {
            i += 1;
        }
        i
    }

    pub fn select_all(&mut self) {
        let n = self.cells.len();
        self.set_selection(0, n);
    }

    pub fn select_word(&mut self, pos: usize) {
        let n = self.cells.len();
        let pos = pos.min(n);
        let ws = |c: &Cell| c.ch.is_whitespace();
        let mut a = pos;
        while a > 0 && !ws(&self.cells[a - 1]) {
            a -= 1;
        }
        let mut z = pos;
        while z < n && !ws(&self.cells[z]) {
            z += 1;
        }
        self.set_selection(a, z);
    }

    pub fn select_paragraph(&mut self, pos: usize) {
        let (ps, pe) = self.para_bounds(pos);
        self.set_selection(ps, pe);
    }

    /// Changes the attributes of the selection, or the typing attributes at
    /// a caret (Document.Format).
    pub fn format(&mut self, f: impl Fn(&mut RichAttributes)) {
        let (a, z) = self.span();
        if a == z {
            let mut t = self.typing_attributes();
            f(&mut t);
            self.typing = Some(t);
            return;
        }
        let typing = self.typing.clone();
        self.edit(false, |d| {
            for c in &mut d.cells[a..z] {
                f(&mut c.at);
            }
        });
        self.typing = typing;
    }

    pub fn formatting(&self) -> Formatting {
        let (a, z) = self.span();
        let mut at = self.typing_attributes();
        if a < z
            && let Some(c) = self.cells[a..z].iter().find(|c| c.ch != '\n')
        {
            at = c.at.clone();
        }
        let st = |on: bool| if on { FormatState::On } else { FormatState::Off };
        let mut f = Formatting {
            bold: st(at.weight >= 600),
            italic: st(at.italic),
            underline: st(at.underline),
            strike: st(at.strikethrough),
            at,
            para: RichParagraphStyle::default(),
            paras_mixed: false,
        };
        if a < z {
            let mix = |s: &mut FormatState, on: bool| {
                if (*s == FormatState::On) != on {
                    *s = FormatState::Mixed;
                }
            };
            for c in self.cells[a..z].iter().filter(|c| c.ch != '\n') {
                mix(&mut f.bold, c.at.weight >= 600);
                mix(&mut f.italic, c.at.italic);
                mix(&mut f.underline, c.at.underline);
                mix(&mut f.strike, c.at.strikethrough);
            }
        }
        let (pa, pz) = (self.para_index(a), self.para_index(z));
        f.para = self.paras[pa].clone();
        f.paras_mixed = self.paras[pa..=pz].iter().any(|p| *p != f.para);
        f
    }

    fn toggle(&mut self, state: impl Fn(&Formatting) -> FormatState, set: impl Fn(&mut RichAttributes, bool)) {
        let on = state(&self.formatting()) != FormatState::On;
        self.format(|a| set(a, on));
    }

    pub fn toggle_bold(&mut self) {
        self.toggle(|f| f.bold, |a, on| a.weight = if on { 700 } else { 0 });
    }

    pub fn toggle_italic(&mut self) {
        self.toggle(|f| f.italic, |a, on| a.italic = on);
    }

    pub fn toggle_underline(&mut self) {
        self.toggle(|f| f.underline, |a, on| a.underline = on);
    }

    pub fn toggle_strikethrough(&mut self) {
        self.toggle(|f| f.strike, |a, on| a.strikethrough = on);
    }

    /// Aligns the paragraphs selected: 0 start, 1 center, 2 end.
    pub fn set_align(&mut self, align: u8) {
        let (a, z) = self.span();
        let (pa, pz) = (self.para_index(a), self.para_index(z));
        let typing = self.typing.clone();
        self.edit(false, |d| {
            for p in &mut d.paras[pa..=pz] {
                p.align = align;
            }
        });
        self.typing = typing;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn restore(&mut self, s: &Snap) {
        self.cells = s.cells.clone();
        self.paras = s.paras.clone();
        self.version += 1;
        self.set_selection(s.sel.0, s.sel.1);
    }

    pub fn undo(&mut self) {
        if let Some((b, a)) = self.undo.pop() {
            self.restore(&b);
            self.redo.push((b, a));
        }
    }

    pub fn redo(&mut self) {
        if let Some((b, a)) = self.redo.pop() {
            self.restore(&a);
            self.undo.push((b, a));
        }
    }

    /// Puts an image at the caret on its own line, or in place of the
    /// selection (insertSignatureImage).
    pub fn insert_image(&mut self, att: RichAttachment) {
        let at = extending(self.typing_attributes());
        let img = Cell { ch: OBJ, at: at.clone(), att: Some(att) };
        let (a, z) = self.span();
        if a < z {
            self.insert_cells(vec![img], false);
        } else {
            let nl = Cell { ch: '\n', at, att: None };
            self.insert_cells(vec![nl.clone(), img, nl], false);
        }
    }

    /// The image the selection is: one selected, or the one before the caret.
    pub fn image_target(&self) -> Option<usize> {
        let (a, z) = self.span();
        if z == a + 1 && self.cells[a].att.is_some() {
            return Some(a);
        }
        (a == z && a > 0 && self.cells[a - 1].att.is_some()).then(|| a - 1)
    }

    /// Changes the width of the selected image, keeping its aspect.
    pub fn resize_image(&mut self, delta: f32) {
        let Some(i) = self.image_target() else { return };
        self.edit(false, |d| {
            if let Some(att) = &mut d.cells[i].att {
                let aspect = if att.width > 0.0 && att.height > 0.0 { att.height / att.width } else { 1.0 };
                let w = (att.width + delta).clamp(20.0, 600.0);
                att.width = w;
                att.height = w * aspect;
            }
        });
    }

    pub fn remove_image(&mut self) {
        if let Some(i) = self.image_target() {
            self.delete_range(i, i + 1);
        }
    }
}

pub(super) fn b64(data: &str) -> Option<Vec<u8>> {
    let clean: String = data.trim().chars().filter(|c| *c != '\r' && *c != '\n').collect();
    base64::engine::general_purpose::STANDARD.decode(clean).ok().filter(|d| !d.is_empty())
}

pub(super) fn image_dims(raw: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(std::io::Cursor::new(raw)).with_guessed_format().ok()?.into_dimensions().ok()
}

// --------------------------------------------------------------- layout ---

fn key_of(data: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}

fn decode_render(data: &str) -> Option<Arc<RenderImage>> {
    let raw = b64(data)?;
    let mut buf = image::load_from_memory(&raw).ok()?.to_rgba8();
    // The atlas takes BGRA.
    for px in buf.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

fn text_run(at: &RichAttributes, len: usize, p: &Palette) -> (TextRun, f32) {
    let size = if at.size > 0.0 { at.size } else { 14.0 };
    let family = at
        .font
        .split(',')
        .next()
        .map(|f| f.trim().trim_matches(['\'', '"']))
        .filter(|f| !f.is_empty())
        .unwrap_or("Segoe UI")
        .to_string();
    let mut f = font(SharedString::from(family));
    f.weight = if at.weight > 0 { FontWeight(at.weight as f32) } else { FontWeight::NORMAL };
    if at.italic {
        f.style = FontStyle::Italic;
    }
    let color = hx(parse_theme_color(&at.color).unwrap_or(p.text));
    let run = TextRun {
        len,
        font: f,
        color,
        background_color: parse_theme_color(&at.background).map(hx),
        underline: at.underline.then_some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }),
        strikethrough: at.strikethrough.then_some(StrikethroughStyle { color: Some(color), thickness: px(1.) }),
    };
    (run, size)
}

enum PieceKind {
    Text { shaped: ShapedLine, offs: Vec<usize>, ascent: f32, descent: f32 },
    Image { key: u64, h: f32 },
}

struct Piece {
    start: usize,
    end: usize,
    x: f32,
    w: f32,
    asc: f32,
    desc: f32,
    kind: PieceKind,
}

struct LLine {
    top: f32,
    height: f32,
    baseline: f32,
    start: usize,
    end: usize,
    x0: f32,
    width: f32,
    para_end: bool,
    pieces: Vec<Piece>,
}

/// The laid-out text, in the element's own coordinates.
pub struct DocLayout {
    lines: Vec<LLine>,
    height: f32,
}

fn shape_piece(cells: &[Cell], start: usize, p: &Palette, window: &mut Window) -> Piece {
    let mut text = String::new();
    let mut offs = vec![0];
    for c in cells {
        text.push(if c.ch == '\t' { ' ' } else { c.ch });
        offs.push(text.len());
    }
    let (run, size) = text_run(&cells[0].at, text.len(), p);
    let shaped = window.text_system().shape_line(text.into(), px(size), &[run], None);
    let (ascent, descent) = (f32::from(shaped.ascent), f32::from(shaped.descent));
    let lead = ((size * 1.3) - ascent - descent).max(0.0) / 2.0;
    Piece {
        start,
        end: start + cells.len(),
        x: 0.0,
        w: f32::from(shaped.width()),
        asc: ascent + lead,
        desc: descent + lead,
        kind: PieceKind::Text { shaped, offs, ascent, descent },
    }
}

fn layout_doc(doc: &RichDoc, images: &HashMap<u64, Option<Arc<RenderImage>>>, p: &Palette, width: f32, window: &mut Window) -> DocLayout {
    let width = width.max(20.0);
    let cells = &doc.cells;
    let n = cells.len();
    let mut lines: Vec<LLine> = vec![];
    let mut y = 0.0;
    let mut ps = 0;
    for style in &doc.paras {
        let pe = (ps..n).find(|&i| cells[i].ch == '\n').unwrap_or(n);
        let mut q = VecDeque::new();
        let mut i = ps;
        while i < pe {
            if cells[i].att.is_some() {
                q.push_back((i, i + 1));
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j < pe
                && cells[j].att.is_none()
                && cells[j].at == cells[i].at
                && !(cells[j - 1].ch.is_whitespace() && !cells[j].ch.is_whitespace())
            {
                j += 1;
            }
            q.push_back((i, j));
            i = j;
        }

        let mut cur: Vec<Piece> = vec![];
        let mut x = 0.0;
        let mut finish = |cur: &mut Vec<Piece>, x: &mut f32, para_end: bool, y: &mut f32, window: &mut Window| {
            let (mut asc, mut desc) = (0.0f32, 0.0f32);
            if cur.is_empty() {
                let space = [Cell { ch: ' ', at: doc.attrs_at(ps.min(n.saturating_sub(1)).max(0)), att: None }];
                let at = if n == 0 { RichAttributes::default() } else { space[0].at.clone() };
                let pc = shape_piece(&[Cell { at, ..space[0].clone() }], ps, p, window);
                asc = pc.asc;
                desc = pc.desc;
            }
            for pc in cur.iter() {
                asc = asc.max(pc.asc);
                desc = desc.max(pc.desc);
            }
            let line_w = *x;
            let x0 = match style.align {
                1 => ((width - line_w) / 2.0).max(0.0),
                2 => (width - line_w).max(0.0),
                _ => 0.0,
            };
            let start = cur.first().map(|c| c.start).unwrap_or(ps);
            let end = cur.last().map(|c| c.end).unwrap_or(ps);
            lines.push(LLine {
                top: *y,
                height: asc + desc,
                baseline: *y + asc,
                start,
                end,
                x0,
                width: line_w,
                para_end,
                pieces: std::mem::take(cur),
            });
            *y += asc + desc;
            *x = 0.0;
        };
        while let Some((s, e)) = q.pop_front() {
            let mut pc = match &cells[s].att {
                Some(att) => {
                    let key = att.data.as_deref().map(key_of).unwrap_or(0);
                    let (mut w, mut h) = (att.width, att.height);
                    if (w <= 0.0 || h <= 0.0)
                        && let Some(Some(img)) = images.get(&key)
                    {
                        let sz = img.size(0);
                        w = sz.width.0 as f32;
                        h = sz.height.0 as f32;
                    }
                    if w <= 0.0 || h <= 0.0 {
                        w = 1.0;
                        h = 1.0;
                    }
                    if w > width {
                        h *= width / w;
                        w = width;
                    }
                    Piece { start: s, end: e, x: 0.0, w, asc: h, desc: 0.0, kind: PieceKind::Image { key, h } }
                }
                None => shape_piece(&cells[s..e], s, p, window),
            };
            let blank = cells[s..e].iter().all(|c| c.ch.is_whitespace());
            if x + pc.w > width && !cur.is_empty() && !blank {
                finish(&mut cur, &mut x, false, &mut y, window);
            }
            if pc.w > width
                && cur.is_empty()
                && e - s > 1
                && let PieceKind::Text { shaped, offs, .. } = &pc.kind
            {
                // A word wider than the editor breaks where it runs out.
                let byte = shaped.index_for_x(px(width)).unwrap_or(offs[offs.len() - 1]);
                let k = offs.iter().rposition(|&o| o <= byte).unwrap_or(1).clamp(1, e - s - 1);
                q.push_front((s + k, e));
                pc = shape_piece(&cells[s..s + k], s, p, window);
            }
            pc.x = x;
            x += pc.w;
            cur.push(pc);
        }
        finish(&mut cur, &mut x, true, &mut y, window);
        ps = pe + 1;
    }
    DocLayout { lines, height: y }
}

impl DocLayout {
    fn line_for(&self, pos: usize) -> usize {
        for (li, l) in self.lines.iter().enumerate() {
            if pos >= l.start && pos <= l.end {
                if pos == l.end && !l.para_end && li + 1 < self.lines.len() {
                    continue;
                }
                return li;
            }
        }
        self.lines.len().saturating_sub(1)
    }

    fn x_in_line(&self, li: usize, pos: usize) -> f32 {
        let l = &self.lines[li];
        for pc in &l.pieces {
            if pos >= pc.start && pos <= pc.end {
                let dx = match &pc.kind {
                    PieceKind::Text { shaped, offs, .. } => f32::from(shaped.x_for_index(offs[pos - pc.start])),
                    PieceKind::Image { .. } => {
                        if pos == pc.start {
                            0.0
                        } else {
                            pc.w
                        }
                    }
                };
                return l.x0 + pc.x + dx;
            }
        }
        l.x0 + if pos <= l.start { 0.0 } else { l.width }
    }

    /// The caret at `pos`: x, the line's top and height.
    fn caret(&self, pos: usize) -> (f32, f32, f32) {
        if self.lines.is_empty() {
            return (0.0, 0.0, 18.0);
        }
        let li = self.line_for(pos);
        let l = &self.lines[li];
        (self.x_in_line(li, pos), l.top, l.height)
    }

    /// The rune index nearest to a point.
    fn hit(&self, x: f32, y: f32) -> usize {
        let Some(l) = self.lines.iter().find(|l| y < l.top + l.height).or(self.lines.last()) else { return 0 };
        let lx = x - l.x0;
        if lx <= 0.0 {
            return l.start;
        }
        for pc in &l.pieces {
            if lx < pc.x + pc.w {
                return match &pc.kind {
                    PieceKind::Text { shaped, offs, .. } => {
                        let byte = shaped.closest_index_for_x(px(lx - pc.x));
                        pc.start + offs.iter().position(|&o| o >= byte).unwrap_or(offs.len() - 1)
                    }
                    PieceKind::Image { .. } => {
                        if lx < pc.x + pc.w / 2.0 {
                            pc.start
                        } else {
                            pc.end
                        }
                    }
                };
            }
        }
        if !l.para_end && l.end > l.start { l.end - 1 } else { l.end }
    }
}

// --------------------------------------------------------------- editor ---

/// The editor's entity: the document, its focus, and what it last drew.
pub struct RichEditor {
    pub doc: RichDoc,
    pub focus: FocusHandle,
    main: WeakEntity<MainView>,
    /// What an empty editor shows, its least height, and whether it fills
    /// the height it is given (compose's Grow).
    placeholder: &'static str,
    min_h: f32,
    fill: bool,
    pub pal: Palette,
    images: HashMap<u64, Option<Arc<RenderImage>>>,
    layout: Option<DocLayout>,
    origin: Point<Pixels>,
    selecting: bool,
    marked: Option<Range<usize>>,
    goal_x: Option<f32>,
    /// What this editor last copied, to paste it back with its formats.
    clip: Option<(String, Vec<Cell>)>,
}

impl RichEditor {
    pub fn new(main: WeakEntity<MainView>, placeholder: &'static str, min_h: f32, fill: bool, cx: &mut Context<Self>) -> Self {
        RichEditor {
            doc: RichDoc::new(&RichText::default()),
            focus: cx.focus_handle(),
            main,
            placeholder,
            min_h,
            fill,
            pal: theme::theme_by_id("nocturne"),
            images: HashMap::new(),
            layout: None,
            origin: Point::default(),
            selecting: false,
            marked: None,
            goal_x: None,
            clip: None,
        }
    }

    /// Replaces the document, forgetting what was drawn for the old one.
    pub fn set_doc(&mut self, doc: RichDoc) {
        self.doc = doc;
        self.layout = None;
        self.marked = None;
        self.goal_x = None;
    }

    fn ensure_images(&mut self) {
        for c in &self.doc.cells {
            if let Some(data) = c.att.as_ref().and_then(|a| a.data.as_deref()) {
                self.images.entry(key_of(data)).or_insert_with(|| decode_render(data));
            }
        }
    }

    fn move_to(&mut self, pos: usize, shift: bool) {
        if shift {
            let a = self.doc.anchor;
            self.doc.set_selection(a, pos);
        } else {
            self.doc.set_selection(pos, pos);
        }
        self.goal_x = None;
    }

    fn vertical(&mut self, down: bool, shift: bool) {
        let caret = self.doc.caret;
        let target = {
            let Some(l) = &self.layout else { return };
            let (x, _, _) = l.caret(caret);
            let gx = self.goal_x.unwrap_or(x);
            let li = l.line_for(caret);
            let t = if down {
                if li + 1 >= l.lines.len() { self.doc.len() } else { l.hit(gx, l.lines[li + 1].top + 1.0) }
            } else if li == 0 {
                0
            } else {
                l.hit(gx, l.lines[li - 1].top + 1.0)
            };
            (t, gx)
        };
        self.move_to(target.0, shift);
        self.goal_x = Some(target.1);
    }

    fn line_edge(&mut self, end: bool, shift: bool) {
        let caret = self.doc.caret;
        let target = {
            let Some(l) = &self.layout else { return };
            let line = &l.lines[l.line_for(caret)];
            if !end {
                line.start
            } else if !line.para_end && line.end > line.start {
                line.end - 1
            } else {
                line.end
            }
        };
        self.move_to(target, shift);
    }

    fn hit_window(&self, p: Point<Pixels>) -> usize {
        self.layout
            .as_ref()
            .map(|l| l.hit(f32::from(p.x - self.origin.x), f32::from(p.y - self.origin.y)))
            .unwrap_or(self.doc.len())
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let (a, z) = self.doc.span();
        if a == z {
            return;
        }
        let cells = self.doc.cells[a..z].to_vec();
        let text: String = cells.iter().filter(|c| c.ch != OBJ).map(|c| c.ch).collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.clip = Some((text, cells));
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        self.copy(cx);
        let (a, z) = self.doc.span();
        self.doc.delete_range(a, z);
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else { return };
        match &self.clip {
            Some((t, cells)) if *t == text => {
                let cells = cells.clone();
                self.doc.insert_cells(cells, false);
            }
            _ => self.doc.insert_text(&text, false),
        }
    }

    fn key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let m = &ev.keystroke.modifiers;
        let (ctrl, shift) = (m.control || m.platform, m.shift);
        let caret = self.doc.caret;
        let (a, z) = self.doc.span();
        match ev.keystroke.key.as_str() {
            "backspace" => self.doc.backspace(ctrl),
            "delete" => self.doc.delete_forward(ctrl),
            "enter" => self.doc.insert_text("\n", false),
            "left" => {
                if !shift && a < z {
                    self.move_to(a, false);
                } else {
                    let t = if ctrl { self.doc.prev_word(caret) } else { caret.saturating_sub(1) };
                    self.move_to(t, shift);
                }
            }
            "right" => {
                if !shift && a < z {
                    self.move_to(z, false);
                } else {
                    let t = if ctrl { self.doc.next_word(caret) } else { (caret + 1).min(self.doc.len()) };
                    self.move_to(t, shift);
                }
            }
            "up" => self.vertical(false, shift),
            "down" => self.vertical(true, shift),
            "home" if ctrl => self.move_to(0, shift),
            "end" if ctrl => self.move_to(self.doc.len(), shift),
            "home" => self.line_edge(false, shift),
            "end" => self.line_edge(true, shift),
            "a" if ctrl => self.doc.select_all(),
            "c" if ctrl => self.copy(cx),
            "x" if ctrl => self.cut(cx),
            "v" if ctrl => self.paste(cx),
            "z" if ctrl && shift => self.doc.redo(),
            "z" if ctrl => self.doc.undo(),
            "y" if ctrl => self.doc.redo(),
            "b" if ctrl => self.doc.toggle_bold(),
            "i" if ctrl => self.doc.toggle_italic(),
            "u" if ctrl => self.doc.toggle_underline(),
            _ => return,
        }
        self.marked = None;
        cx.stop_propagation();
        cx.notify();
    }

    fn context_menu(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let (a, z) = self.doc.span();
        let selected = a < z;
        let me = cx.entity();
        let item = |label: &str, ic: &'static str, disabled: bool, f: fn(&mut RichEditor, &mut Context<RichEditor>)| MenuItem {
            disabled,
            ..action(label, ic, {
                let me = me.clone();
                move |_: &mut MainView, _, cx| {
                me.update(cx, |ed, cx| {
                    f(ed, cx);
                    cx.notify();
                });
            }})
        };
        let items = vec![
            item("Cut", "scissors", !selected, |ed, cx| ed.cut(cx)),
            item("Copy", "copy", !selected, |ed, cx| ed.copy(cx)),
            item("Paste", "clipboard", false, |ed, cx| ed.paste(cx)),
            item("Delete", "trash", !selected, |ed, _| {
                let (a, z) = ed.doc.span();
                ed.doc.delete_range(a, z);
            }),
            separator(),
            item("Select all", "select-all", false, |ed, _| ed.doc.select_all()),
        ];
        let pos = ev.position;
        let _ = self.main.update(cx, |m, cx| {
            m.open_menu(items, pos);
            cx.notify();
        });
        cx.stop_propagation();
    }

    fn to16(&self, i: usize) -> usize {
        self.doc.cells[..i.min(self.doc.len())].iter().map(|c| c.ch.len_utf16()).sum()
    }

    fn from16(&self, u: usize) -> usize {
        let mut acc = 0;
        for (i, c) in self.doc.cells.iter().enumerate() {
            if acc >= u {
                return i;
            }
            acc += c.ch.len_utf16();
        }
        self.doc.len()
    }

    /// Selects the range IME input replaces, unless it already is.
    fn take_range(&mut self, range: Option<Range<usize>>) {
        let r = range.map(|r| self.from16(r.start)..self.from16(r.end)).or(self.marked.clone());
        if let Some(r) = r
            && (r.start, r.end) != self.doc.span()
        {
            self.doc.set_selection(r.start, r.end);
        }
    }
}

impl Render for RichEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_images();
        let p = &self.pal;
        let focused = self.focus.is_focused(window);
        div()
            .id("rich-editor")
            .key_context("RichEditor")
            .track_focus(&self.focus)
            .w_full()
            .min_h(px(self.min_h))
            .when(self.fill, |d| d.min_h_full())
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(if focused { p.accent } else { p.border }))
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &CopyText, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Cut, _, cx| {
                this.cut(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                this.paste(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Delete, _, cx| {
                let (a, z) = this.doc.span();
                this.doc.delete_range(a, z);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.doc.select_all();
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    let pos = this.hit_window(ev.position);
                    match ev.click_count {
                        2 => this.doc.select_word(pos),
                        n if n >= 3 => this.doc.select_paragraph(pos),
                        _ => this.move_to(pos, ev.modifiers.shift),
                    }
                    this.marked = None;
                    this.selecting = true;
                    cx.notify();
                }),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(Self::context_menu))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.selecting {
                    let pos = this.hit_window(ev.position);
                    if pos != this.doc.caret {
                        this.move_to(pos, true);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.selecting = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.selecting = false))
            .child(RichElement { editor: cx.entity() })
    }
}

impl EntityInputHandler for RichEditor {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let (a, z) = (self.from16(range.start), self.from16(range.end));
        actual.replace(self.to16(a)..self.to16(z));
        Some(self.doc.cells[a..z.max(a)].iter().map(|c| c.ch).collect())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let (a, z) = self.doc.span();
        Some(UTF16Selection { range: self.to16(a)..self.to16(z), reversed: self.doc.caret < self.doc.anchor })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.to16(r.start)..self.to16(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.take_range(range);
        self.marked = None;
        self.doc.insert_text(text, true);
        self.goal_x = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.take_range(range);
        let start = self.doc.span().0;
        self.doc.insert_text(text, true);
        let n = text.chars().count();
        self.marked = (n > 0).then(|| start..start + n);
        if let Some(sel) = selected {
            let chars = |u: usize| {
                let mut acc = 0;
                text.chars().take_while(|c| {
                    let keep = acc < u;
                    acc += c.len_utf16();
                    keep
                })
                .count()
            };
            self.doc.set_selection(start + chars(sel.start), start + chars(sel.end));
        }
        cx.notify();
    }

    fn bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let pos = self.from16(range.start);
        let (x, top, h) = self.layout.as_ref()?.caret(pos);
        Some(Bounds::new(point(bounds.left() + px(x), bounds.top() + px(top)), size(px(2.), px(h))))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to16(self.hit_window(point)))
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        let (a, z) = (self.from16(range.start), self.from16(range.end));
        self.doc.set_selection(a, z);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to16(self.doc.len()))
    }
}

/// The element that lays out, paints and takes input for a `RichEditor`.
struct RichElement {
    editor: Entity<RichEditor>,
}

impl Element for RichElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<DocLayout>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let editor = self.editor.clone();
        let id = window.request_measured_layout(style, move |known, avail, window, cx| {
            let w = known
                .width
                .or(match avail.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                })
                .unwrap_or(px(400.));
            let ed = editor.read(cx);
            let l = layout_doc(&ed.doc, &ed.images, &ed.pal, f32::from(w), window);
            size(w, px(l.height))
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<DocLayout> {
        let ed = self.editor.read(cx);
        Some(layout_doc(&ed.doc, &ed.images, &ed.pal, f32::from(bounds.size.width), window))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        layout: &mut Option<DocLayout>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(layout) = layout.take() else { return };
        let (focus, (a, z), caret, empty, pal, imgs, placeholder) = {
            let ed = self.editor.read(cx);
            let imgs: HashMap<u64, Arc<RenderImage>> = ed.images.iter().filter_map(|(k, v)| v.clone().map(|v| (*k, v))).collect();
            (ed.focus.clone(), ed.doc.span(), ed.doc.caret, ed.doc.is_empty(), ed.pal.clone(), imgs, ed.placeholder)
        };
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        let (ox, oy) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let rect = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(ox + x), px(oy + y)), size(px(w), px(h)));

        // The selection, line by line; a selected newline shows as a sliver.
        if a < z {
            for (li, l) in layout.lines.iter().enumerate() {
                let s = a.max(l.start);
                let e = z.min(l.end);
                let past_newline = l.para_end && a <= l.end && z > l.end;
                if s > e || (s == e && !past_newline) {
                    continue;
                }
                let x1 = layout.x_in_line(li, s);
                let x2 = layout.x_in_line(li, e) + if past_newline { 6.0 } else { 0.0 };
                window.paint_quad(fill(rect(x1, l.top, x2 - x1, l.height), hx(pal.accent.alpha(0.25))));
            }
        }

        for l in &layout.lines {
            for pc in &l.pieces {
                let x = l.x0 + pc.x;
                match &pc.kind {
                    PieceKind::Text { shaped, ascent, descent, .. } => {
                        let origin = point(px(ox + x), px(oy + l.baseline - ascent));
                        let _ = shaped.paint(origin, px(ascent + descent), TextAlign::Left, None, window, cx);
                    }
                    PieceKind::Image { key, h } => {
                        let b = rect(x, l.baseline - h, pc.w, *h);
                        match imgs.get(key) {
                            Some(img) => {
                                let _ = window.paint_image(b, b, Corners::default(), img.clone(), 0, false);
                            }
                            None => window.paint_quad(fill(b, hx(pal.border))),
                        }
                    }
                }
            }
        }

        if empty && let Some(l) = layout.lines.first() {
            let text = placeholder;
            let (mut run, size) = text_run(&RichAttributes::default(), text.len(), &pal);
            run.color = hx(pal.muted);
            let shaped = window.text_system().shape_line(text.into(), px(size), &[run], None);
            let (asc, desc) = (f32::from(shaped.ascent), f32::from(shaped.descent));
            let _ = shaped.paint(point(px(ox), px(oy + l.baseline - asc)), px(asc + desc), TextAlign::Left, None, window, cx);
        }

        if focus.is_focused(window) && a == z {
            let (x, top, h) = layout.caret(caret);
            window.paint_quad(fill(rect(x, top, 1.5, h), hx(pal.text)));
        }

        self.editor.update(cx, |ed, _| {
            ed.layout = Some(layout);
            ed.origin = bounds.origin;
        });
    }
}

// -------------------------------------------------------------- toolbar ---

/// Which view's editor a formatting bar drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Sig,
    Compose,
}

impl Which {
    /// A key or id unique to this bar.
    fn key(self, part: &str) -> String {
        let prefix = match self {
            Which::Sig => "sig",
            Which::Compose => "compose",
        };
        format!("{prefix}-{part}")
    }
}

/// An editor with its formatting bar's state: the color well's color
/// (signatureEditor.color / composeColor) and its picker.
pub struct RichBar {
    pub editor: Entity<RichEditor>,
    pub color: Color,
    pub color_open: bool,
    hex: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl RichBar {
    pub fn new(which: Which, placeholder: &'static str, min_h: f32, fill: bool, window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let main = cx.weak_entity();
        let editor = cx.new(|cx| RichEditor::new(main, placeholder, min_h, fill, cx));
        let hex = cx.new(|cx| InputState::new(window, cx).placeholder("#111111"));
        let sub = cx.subscribe_in(&hex, window, move |this, st, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev
                && let Some(c) = parse_theme_color(st.read(cx).value().as_ref())
                && c != this.bar(which).color
            {
                this.rich_set_color(which, c, cx);
                cx.notify();
            }
        });
        RichBar { editor, color: Color::hex("#111111"), color_open: false, hex, _subs: vec![sub] }
    }
}

impl MainView {
    pub(super) fn bar(&mut self, w: Which) -> &mut RichBar {
        match w {
            Which::Sig => &mut self.sig.bar,
            Which::Compose => &mut self.compose.bar,
        }
    }

    fn bar_ref(&self, w: Which) -> &RichBar {
        match w {
            Which::Sig => &self.sig.bar,
            Which::Compose => &self.compose.bar,
        }
    }

    /// Runs a toolbar command on the document; the signature saves after.
    pub(super) fn rich_edit(&mut self, w: Which, cx: &mut Context<Self>, f: impl FnOnce(&mut RichDoc)) {
        self.bar(w).editor.clone().update(cx, |ed, cx| {
            f(&mut ed.doc);
            cx.notify();
        });
        if w == Which::Sig {
            self.save_sig(cx);
        }
    }

    fn rich_set_color(&mut self, w: Which, c: Color, cx: &mut Context<Self>) {
        self.bar(w).color = c;
        let hex = c.to_hex();
        self.rich_edit(w, cx, move |d| d.format(|a| a.color = hex.clone()));
    }

    /// A formatting button (composeToolButton): accent-tinted while on.
    pub(super) fn rich_tool(&self, w: Which, id: &str, text: &str, tip: &str, on: bool) -> Stateful<Div> {
        let p = &self.pal;
        let hover = p.hover;
        button_base(eid(&w.key("tool"), id))
            .h(px(26.))
            .min_w(px(28.))
            .px(px(8.))
            .rounded(px(6.))
            .bg(hx(if on { p.accent.alpha(0.18) } else { p.field }))
            .border_1()
            .border_color(hx(p.border))
            .when(!on, |d| d.hover(move |s| s.bg(hx(hover))))
            .tooltip(tooltip(p, tip.to_string()))
            .child(label(text.to_string(), 14., 400., if on { p.accent } else { p.text }))
    }

    /// A Select: the value and a chevron; its menu opens under it. MyGo
    /// keeps a Select at least 140px wide, so the size one asks for 62 in
    /// Go but shows at 140.
    fn rich_select(&self, key: &str, value: String, width: f32) -> Stateful<Div> {
        let p = &self.pal;
        let hover = p.hover;
        button_base(ElementId::Name(key.to_string().into()))
            .relative()
            .w(px(width.max(140.)))
            .h(px(30.))
            .px(px(14.))
            .gap(px(6.))
            .rounded(px(9.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .hover(move |s| s.bg(hx(hover)))
            .child(measure(&self.rects, key))
            .child(label_trunc(value, 14., 400., p.text).flex_1())
            .child(icon("chevron-down", 16., p.muted))
    }

    fn open_rich_menu(&mut self, key: &str, items: Vec<MenuItem>) {
        let Some(b) = self.rects.borrow().get(key).copied() else { return };
        self.open_menu(items, point(b.left(), b.bottom() + px(4.)));
    }

    fn rich_color_panel(&self, w: Which, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let bar = self.bar_ref(w);
        let mut grid = div().grid().grid_cols(8).gap(px(5.));
        for hex in SIG_COLORS {
            let c = Color::hex(hex);
            let on = c == bar.color;
            grid = grid.child(
                div()
                    .id(eid(&w.key("swatch"), hex))
                    .size(px(20.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .bg(hx(c))
                    .border_1()
                    .border_color(hx(if on { p.accent } else { p.border }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bar(w).color_open = false;
                        this.rich_set_color(w, c, cx);
                        cx.notify();
                    })),
            );
        }
        let hex = bar.hex.clone();
        let well_key = w.key("color");
        div()
            .id(ElementId::Name(w.key("color-panel").into()))
            .w(px(222.))
            .p(px(10.))
            .mt(px(4.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .bg(hx(p.panel))
            .rounded(px(11.))
            .border_1()
            .border_color(hx(p.border))
            .shadow(vec![BoxShadow {
                color: hx(Color::rgb(0, 0, 0).alpha(0.45)),
                offset: point(px(0.), px(18.)),
                blur_radius: px(48.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                let on_well = this.rects.borrow().get(&well_key).is_some_and(|b| b.contains(&ev.position));
                if !on_well {
                    this.bar(w).color_open = false;
                    cx.notify();
                }
            }))
            .child(section_label("Text color", p))
            .child(grid)
            .child(
                input_frame(p, 30.).child(
                    Input::new(&hex)
                        .context_menu(super::menu::field_menu(cx.weak_entity(), hex.clone()))
                        .appearance(false)
                        .w_full()
                        .h_full()
                        .px(px(0.))
                        .text_size(px(11.5)),
                ),
            )
    }

    /// The formatting bar (composeToolbar / the signature's): Font, Size,
    /// B I U S, the text color and the alignments, then a separator. The
    /// caller adds what follows.
    pub(super) fn rich_toolbar(&mut self, w: Which, cx: &mut Context<Self>) -> Div {
        let p = self.pal.clone();
        let pal = p.clone();
        let editor = self.bar(w).editor.clone();
        editor.update(cx, |ed, _| ed.pal = pal);
        let f = editor.read(cx).doc.formatting();
        if let Some(c) = parse_theme_color(&f.at.color)
            && c.a > 0
        {
            self.bar(w).color = c;
        }

        let font_name = SIG_FONTS.iter().find(|(_, v)| *v == f.at.font).map(|(n, _)| *n).unwrap_or("System");
        let size = if f.at.size > 0.0 { ((f.at.size + 0.5) as i32).to_string() } else { "14".into() };
        let sep = || div().w(px(1.)).h(px(20.)).flex_none().bg(hx(p.border));

        let font_key = w.key("font");
        let font_sel = self.rich_select(&font_key, font_name.to_string(), 142.).on_click(cx.listener(move |this, _, _, cx| {
            let items = SIG_FONTS
                .iter()
                .map(|(name, value)| MenuItem {
                    checked: *name == font_name,
                    ..action(name, "", move |m, _, cx| m.rich_edit(w, cx, |d| d.format(|a| a.font = value.to_string())))
                })
                .collect();
            this.open_rich_menu(&font_key, items);
            cx.notify();
        }));
        let size_key = w.key("size");
        let cur_size = size.clone();
        let size_sel = self.rich_select(&size_key, size, 62.).on_click(cx.listener(move |this, _, _, cx| {
            let items = SIG_SIZES
                .iter()
                .map(|s| MenuItem {
                    checked: *s == cur_size,
                    ..action(s, "", move |m, _, cx| {
                        if let Ok(v) = s.parse::<f32>() {
                            m.rich_edit(w, cx, |d| d.format(|a| a.size = v));
                        }
                    })
                })
                .collect();
            this.open_rich_menu(&size_key, items);
            cx.notify();
        }));

        let on = |s: FormatState| s == FormatState::On;
        let tool = |this: &Self, id: &str, text: &str, tip: &str, is_on: bool, run: fn(&mut RichDoc), cx: &mut Context<Self>| {
            this.rich_tool(w, id, text, tip, is_on).on_click(cx.listener(move |this, _, _, cx| {
                this.rich_edit(w, cx, run);
                cx.notify();
            }))
        };

        let (color, open) = (self.bar(w).color, self.bar(w).color_open);
        let panel = open.then(|| self.rich_color_panel(w, cx));
        let well_key = w.key("color");
        let well = button_base(ElementId::Name(well_key.clone().into()))
            .relative()
            .w(px(38.))
            .h(px(28.))
            .p(px(3.))
            .rounded(px(8.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .tooltip(tooltip(&p, "Text color"))
            .child(measure(&self.rects, well_key))
            .child(div().w_full().h(px(14.)).rounded(px(2.)).bg(hx(color)))
            .when_some(panel, |d, panel| {
                d.child(div().absolute().top(px(28.)).right_0().child(deferred(anchored().anchor(Anchor::TopRight).child(panel)).with_priority(2)))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                let bar = this.bar(w);
                bar.color_open = !bar.color_open;
                if bar.color_open {
                    let (hex, st) = (bar.color.to_hex(), bar.hex.clone());
                    cx.defer_in(window, move |_, window, cx| st.update(cx, |st, cx| st.set_value(hex, window, cx)));
                }
                cx.notify();
            }));

        let mut toolbar = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(5.))
            .child(font_sel)
            .child(size_sel)
            .child(tool(self, "bold", "B", "Bold", on(f.bold), RichDoc::toggle_bold, cx))
            .child(tool(self, "italic", "I", "Italic", on(f.italic), RichDoc::toggle_italic, cx))
            .child(tool(self, "underline", "U", "Underline", on(f.underline), RichDoc::toggle_underline, cx))
            .child(tool(self, "strike", "S", "Strikethrough", on(f.strike), RichDoc::toggle_strikethrough, cx))
            .child(sep())
            .child(well)
            .child(sep());
        let aligns: [(&str, u8, fn(&mut RichDoc)); 3] =
            [("Left", 0, |d| d.set_align(0)), ("Center", 1, |d| d.set_align(1)), ("Right", 2, |d| d.set_align(2))];
        for (name, value, run) in aligns {
            let is_on = !f.paras_mixed && f.para.align == value;
            toolbar = toolbar.child(tool(self, name, name, &format!("Align {name}"), is_on, run, cx));
        }
        toolbar.child(sep())
    }
}