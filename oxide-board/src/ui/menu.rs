//! The themed context menu (ui_context_menu.go) and the board, lane and card
//! menus built on it.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Copy as CopyText, Cut, Delete, InputState, Paste, SelectAll, TextareaState};
use gpui_component::native_menu::NativeMenu;
use gpui_component::scroll::ScrollableElement;

use super::MainView;
use super::kit::*;
use super::color_picker::SetColor;
use crate::core::LABEL_COLORS;
use crate::state::{State, plural};
use crate::theme::{Color, label_color, label_name};

pub type Act = Rc<dyn Fn(&mut MainView, &mut Window, &mut Context<MainView>)>;

#[derive(Clone, Default)]
pub struct MenuItem {
    pub label: String,
    pub icon: &'static str,
    pub danger: bool,
    pub disabled: bool,
    pub separator: bool,
    pub checked: bool,
    /// Shown as a dot in place of the icon.
    pub color: Option<Color>,
    pub submenu: Vec<MenuItem>,
    pub action: Option<Act>,
}

pub struct Menu {
    pub pos: Point<Pixels>,
    pub items: Vec<MenuItem>,
    pub submenu: Option<usize>,
    pub seq: usize,
}

const MENU_W: f32 = 228.0;
const SUBMENU_W: f32 = 244.0;
const SUBMENU_LIST_H: f32 = 341.0;

pub fn action(label: &str, icon: &'static str, f: impl Fn(&mut MainView, &mut Window, &mut Context<MainView>) + 'static) -> MenuItem {
    MenuItem { label: label.into(), icon, action: Some(Rc::new(f)), ..Default::default() }
}

pub fn danger(label: &str, icon: &'static str, f: impl Fn(&mut MainView, &mut Window, &mut Context<MainView>) + 'static) -> MenuItem {
    MenuItem { danger: true, ..action(label, icon, f) }
}

pub fn separator() -> MenuItem {
    MenuItem { separator: true, ..Default::default() }
}

/// A text field that gets the themed edit menu.
pub trait Field: Clone + 'static {
    /// Its focus handle, and whether it has a selection.
    fn info(&self, cx: &App) -> (FocusHandle, bool);
}

impl Field for Entity<InputState> {
    fn info(&self, cx: &App) -> (FocusHandle, bool) {
        let s = self.read(cx);
        (s.focus_handle(cx), !s.selected_range().is_empty())
    }
}

impl Field for Entity<TextareaState> {
    fn info(&self, cx: &App) -> (FocusHandle, bool) {
        let s = self.read(cx);
        (s.focus_handle(cx), !s.selected_range().is_empty())
    }
}

/// The edit menu of a text field (ui_input_menu.go), drawn like every other
/// menu. It is an input's context-menu builder: it opens the themed menu and
/// returns the native one empty, which keeps that from showing.
pub fn field_menu(main: WeakEntity<MainView>, field: impl Field) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + 'static {
    move |native, window, cx| {
        let (focus, selected) = field.info(cx);
        let send = |a: Box<dyn Action>| {
            let focus = focus.clone();
            move |_: &mut MainView, window: &mut Window, cx: &mut Context<MainView>| {
                focus.focus(window, cx);
                focus.dispatch_action(a.as_ref(), window, cx);
            }
        };
        let item = |label: &str, ic: &'static str, a: Box<dyn Action>, disabled: bool| MenuItem { disabled, ..action(label, ic, send(a)) };
        let items = vec![
            item("Cut", "scissors", Box::new(Cut), !selected),
            item("Copy", "copy", Box::new(CopyText), !selected),
            item("Paste", "clipboard", Box::new(Paste), false),
            item("Delete", "trash", Box::new(Delete), !selected),
            separator(),
            item("Select all", "select-all", Box::new(SelectAll), false),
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

fn items_height(items: &[MenuItem]) -> f32 {
    let rows: f32 = items.iter().map(|it| if it.separator { 9.0 } else { 30.0 }).sum();
    12.0 + rows + items.len().saturating_sub(1) as f32 + 2.0
}

fn quote(s: &str) -> String {
    format!("\u{201c}{s}\u{201d}")
}

impl MainView {
    pub fn open_menu(&mut self, items: Vec<MenuItem>, pos: Point<Pixels>) {
        self.s.ws_open = false;
        if items.is_empty() {
            self.menu = None;
            return;
        }
        self.menu_seq += 1;
        self.menu = Some(Menu { pos, items, submenu: None, seq: self.menu_seq });
    }

    fn menu_row(&self, it: &MenuItem, id: ElementId, open: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = &self.pal;
        let (text, ic) = if it.disabled {
            (p.muted.alpha(0.5), p.muted.alpha(0.5))
        } else if it.danger {
            (p.bad, p.bad)
        } else {
            (p.text, p.muted)
        };
        let hover = if it.danger { p.bad.alpha(0.10) } else { p.hover };
        let lead = if it.checked {
            icon("check", 13., p.accent).into_any_element()
        } else if let Some(c) = it.color {
            div().size(px(13.)).flex_none().flex().items_center().justify_center().child(div().size(px(10.)).rounded(px(3.)).bg(hx(c))).into_any_element()
        } else if !it.icon.is_empty() {
            icon(it.icon, 13., ic).into_any_element()
        } else {
            div().size(px(13.)).flex_none().into_any_element()
        };
        let act = (!it.disabled && it.submenu.is_empty()).then(|| it.action.clone()).flatten();
        div()
            .id(id)
            .w_full()
            .h(px(30.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(9.))
            .gap(px(8.))
            .rounded(px(6.))
            .when(open, |d| d.bg(hx(p.hover)))
            .when(!it.disabled, |d| d.cursor_pointer().hover(move |s| s.bg(hx(hover))))
            .child(lead)
            .child(label_trunc(it.label.clone(), 11.2, 400., text).flex_1())
            .when(!it.submenu.is_empty(), |d| d.child(icon("chevron-right", 11., p.muted)))
            .when_some(act, |d, act| {
                d.on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    act(this, window, cx);
                    cx.notify();
                }))
            })
    }

    pub fn menu_layer(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let menu = self.menu.as_ref()?;
        let p = &self.pal;
        let size = window.viewport_size();
        let (win_w, win_h) = (f32::from(size.width), f32::from(size.height));
        let height = items_height(&menu.items);
        let clamp = |v: f32, lo: f32, hi: f32| if hi < lo { lo } else { v.clamp(lo, hi) };
        let x = clamp(f32::from(menu.pos.x), 8., win_w - MENU_W - 8.);
        let y = clamp(f32::from(menu.pos.y), 8., win_h - height - 8.);

        let mut rows = div().flex().flex_col().gap(px(1.));
        let mut row_top = y + 7.;
        let mut sub_at = None;
        for (i, it) in menu.items.iter().enumerate() {
            if it.separator {
                rows = rows.child(div().h(px(1.)).m(px(4.)).bg(hx(p.border)));
                row_top += 10.;
                continue;
            }
            let open = menu.submenu == Some(i);
            if open {
                sub_at = Some(row_top);
            }
            let has_sub = !it.disabled && !it.submenu.is_empty();
            let row = self.menu_row(it, ElementId::NamedInteger("menu-row".into(), i as u64), open, cx).on_hover(cx.listener(
                move |this, hovered: &bool, _, cx| {
                    if !*hovered {
                        return;
                    }
                    if let Some(m) = this.menu.as_mut() {
                        let next = has_sub.then_some(i);
                        if m.submenu != next {
                            m.submenu = next;
                            cx.notify();
                        }
                    }
                },
            ));
            rows = rows.child(row);
            row_top += 31.;
        }

        let panel = |id: &'static str| {
            div()
                .id(id)
                .absolute()
                .flex()
                .flex_col()
                .p(px(6.))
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
        };
        let main = panel("context-menu")
            .left(px(x))
            .top(px(y))
            .w(px(MENU_W))
            .child(rows)
            .with_animation(
                ElementId::NamedInteger("menu-in".into(), menu.seq as u64),
                Animation::new(Duration::from_millis(120)).with_easing(ease_out),
                |el, t| el.opacity(t),
            );

        let sub = match (menu.submenu, sub_at) {
            (Some(i), Some(top)) => {
                let it = &menu.items[i];
                let sub_h = (12. + 24. + 1. + it.submenu.len() as f32 * 31.).min(12. + 25. + SUBMENU_LIST_H) + 2.;
                let mut sx = x + MENU_W;
                if sx + SUBMENU_W > win_w - 8. {
                    sx = x - SUBMENU_W;
                }
                let sy = clamp(top - 7., 8., win_h - sub_h - 8.);
                let mut list = div().flex().flex_col().gap(px(1.));
                for (j, sit) in it.submenu.iter().enumerate() {
                    list = list.child(self.menu_row(sit, ElementId::NamedInteger("submenu-row".into(), j as u64), false, cx));
                }
                Some(
                    panel("context-submenu")
                        .left(px(sx))
                        .top(px(sy))
                        .w(px(SUBMENU_W))
                        .child(
                            div()
                                .w_full()
                                .h(px(24.))
                                .px(px(4.))
                                .flex()
                                .flex_row()
                                .items_center()
                                .child(section_label(&it.label, p)),
                        )
                        .child(div().id("submenu-scroll").max_h(px(SUBMENU_LIST_H)).child(list).overflow_y_scrollbar()),
                )
            }
            _ => None,
        };

        let backdrop = div()
            .id("menu-backdrop")
            .absolute()
            .size_full()
            .occlude()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered {
                    if let Some(m) = this.menu.as_mut() {
                        if m.submenu.is_some() {
                            m.submenu = None;
                            cx.notify();
                        }
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }),
            );
        Some(layer(window, 3, div().size_full().child(backdrop).child(main).children(sub)))
    }

    // The app's menus.

    fn color_menu(&self, current: &str, set: impl Fn(&mut State, &str) + 'static) -> Vec<MenuItem> {
        let set: SetColor = Rc::new(set);
        let (own, start) = (set.clone(), current.to_string());
        let mut items = vec![action("Custom color\u{2026}", "palette", move |this, window, cx| {
            this.open_color_picker(&start, own.clone(), window, cx)
        })];
        let keys = std::iter::once(String::new()).chain(LABEL_COLORS.iter().map(|k| k.to_string())).chain(self.s.custom_colors());
        items.extend(keys.map(|key| {
            let set = set.clone();
            MenuItem {
                checked: key == current,
                color: (!key.is_empty()).then(|| label_color(&key)),
                ..action(&label_name(&key), "circle", move |this, _, _| set(&mut this.s, &key))
            }
        }));
        items
    }

    pub fn board_menu(&self, id: &str) -> Vec<MenuItem> {
        let Some(b) = self.s.ws().and_then(|w| w.board(id)) else { return vec![] };
        let (id, name, color) = (b.id.clone(), b.name.clone(), b.color.clone());
        let (i1, i2, i3, i4, i5) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
        vec![
            action("Open board", "kanban", move |this, _, _| this.s.open_board(&i1)),
            action("Rename board", "edit", move |this, _, _| this.s.open_rename_board(&i2)),
            MenuItem {
                label: "Color".into(),
                icon: "palette",
                submenu: self.color_menu(&color, move |s, k| s.set_board_color(&i3, k)),
                ..Default::default()
            },
            action("Duplicate board", "copy", move |this, _, _| this.s.duplicate_board(&i4)),
            separator(),
            danger("Delete board", "trash", move |this, _, _| {
                let id = i5.clone();
                this.s.open_confirm("Delete board?", &format!("{} and all of its cards will be removed.", quote(&name)), move |s| {
                    s.delete_board(&id)
                });
            }),
        ]
    }

    pub fn lane_menu(&self, id: &str) -> Vec<MenuItem> {
        let Some(b) = self.s.board() else { return vec![] };
        let Some(idx) = b.column_index(id) else { return vec![] };
        let col = &b.columns[idx];
        let (name, n) = (col.name.clone(), col.cards.len());
        let id = col.id.clone();
        let (i1, i2, i3, i4, i6) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
        let mut items = vec![
            action("Add card", "plus", move |this, _, _| {
                this.s.composer = i1.clone();
                this.s.card_draft.clear();
            }),
            action("Rename lane", "edit", move |this, _, _| this.s.open_rename_lane(&i2)),
            action("Card limit…", "filter", move |this, _, _| this.s.open_lane_limit(&i3)),
            action("Card rules…", "zap", move |this, _, _| this.s.open_lane_rules(&i4)),
        ];
        if idx > 0 {
            let (id, before) = (id.clone(), b.columns[idx - 1].id.clone());
            items.push(action("Move left", "arrow-left", move |this, _, _| this.s.move_lane(&id, &before)));
        }
        if idx + 1 < b.columns.len() {
            let before = b.columns.get(idx + 2).map(|c| c.id.clone()).unwrap_or_default();
            let id = id.clone();
            items.push(action("Move right", "arrow-right", move |this, _, _| this.s.move_lane(&id, &before)));
        }
        items.push(separator());
        items.push(danger("Delete lane", "trash", move |this, _, _| {
            let msg = if n > 0 {
                format!("{} and its {} will be removed.", quote(&name), plural(n, "card", "cards"))
            } else {
                format!("{} will be removed.", quote(&name))
            };
            let id = i6.clone();
            this.s.open_confirm("Delete lane?", &msg, move |s| s.delete_lane(&id));
        }));
        items
    }

    pub fn card_menu(&self, col_id: &str, card_id: &str) -> Vec<MenuItem> {
        let Some(b) = self.s.board() else { return vec![] };
        let Some((card, _)) = b.find(card_id) else { return vec![] };
        let (id, title, label) = (card.id.clone(), card.title.clone(), card.label.clone());
        let mut moves: Vec<MenuItem> = b
            .columns
            .iter()
            .filter(|c| c.id != col_id)
            .map(|c| {
                let (id, target) = (id.clone(), c.id.clone());
                action(&c.name, "lane", move |this, _, _| this.s.move_card(&id, &target, ""))
            })
            .collect();
        if moves.is_empty() {
            moves.push(MenuItem { label: "No other lanes".into(), icon: "lane", disabled: true, ..Default::default() });
        }
        let (i1, i2, i3, i4) = (id.clone(), id.clone(), id.clone(), id.clone());
        vec![
            action("Open card", "arrow-up-right", move |this, _, _| this.s.open_card(&i1)),
            MenuItem { label: "Move to".into(), icon: "arrow-right", submenu: moves, ..Default::default() },
            MenuItem {
                label: "Label".into(),
                icon: "tag",
                submenu: self.color_menu(&label, move |s, k| s.set_card_label(&i2, k)),
                ..Default::default()
            },
            action("Duplicate", "copy", move |this, _, _| this.s.duplicate_card(&i3)),
            separator(),
            danger("Delete card", "trash", move |this, _, _| {
                let id = i4.clone();
                this.s.open_confirm("Delete card?", &format!("{} will be removed.", quote(&title)), move |s| s.delete_card(&id));
            }),
        ]
    }
}
