//! The themed context menu (ui_context_menu.go) and the collection, request
//! and method menus built on it (ui_shell.go).

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Copy as CopyText, Cut, Delete, InputState, Paste, SelectAll, TextareaState};
use gpui_component::native_menu::NativeMenu;
use gpui_component::scroll::ScrollableElement;

use super::MainView;
use super::kit::*;
use crate::state::{HTTP_METHODS, ReqField, quote};

pub type Act = Rc<dyn Fn(&mut MainView, &mut Window, &mut Context<MainView>)>;

#[derive(Clone, Default)]
pub struct MenuItem {
    pub label: String,
    pub icon: &'static str,
    pub danger: bool,
    pub disabled: bool,
    pub separator: bool,
    pub checked: bool,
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

impl MainView {
    pub fn open_menu(&mut self, items: Vec<MenuItem>, pos: Point<Pixels>) {
        self.s.close_popovers();
        self.material_open = false;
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
                let sub_h = (12. + 24. + 1. + it.submenu.len() as f32 * 31.).min(12. + 25. + 300.) + 2.;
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
                        .child(div().id("submenu-scroll").max_h(px(300.)).child(list).overflow_y_scrollbar()),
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

    /// Opens a menu under an element measured into `rects` as `key`, or at
    /// `fallback` when it was not measured (openContextMenuBelow).
    pub fn open_menu_below(&mut self, items: Vec<MenuItem>, key: &str, fallback: Point<Pixels>) {
        let pos = self.rects.borrow().get(key).map(|b| point(b.left(), b.bottom() + px(4.))).unwrap_or(fallback);
        self.open_menu(items, pos);
    }

    // The app's menus.

    pub fn collection_menu(&self, id: &str) -> Vec<MenuItem> {
        let Some(col) = self.s.ws().and_then(|w| w.collection(id)) else { return vec![] };
        let (id, name, nested) = (col.id.clone(), col.name.clone(), !col.parent_id.is_empty());
        let (i1, i2, i3, i4, i5, i6) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
        let mut items = vec![
            action("New request", "plus", move |this, _, _| this.s.add_request_to(&i1)),
            action("New folder", "folder", move |this, _, _| this.s.open_new_folder(&i2)),
            action("Authorization\u{2026}", "shield", move |this, _, _| this.s.open_collection_auth(&i3)),
            action("Rename", "edit", move |this, _, _| this.s.open_rename_collection(&i4)),
        ];
        if nested {
            items.push(action("Move to top level", "arrow-left", move |this, _, _| this.s.move_collection(&i5, "")));
        }
        let kind = if nested { "folder" } else { "collection" };
        items.push(separator());
        items.push(danger("Delete", "trash", move |this, _, _| {
            let id = i6.clone();
            this.s.open_confirm(
                &format!("Delete {kind}?"),
                &format!("{} and everything inside it will be removed.", quote(&name)),
                move |s| s.delete_collection(&id),
            );
        }));
        items
    }

    pub fn request_menu(&self, id: &str) -> Vec<MenuItem> {
        let Some((r, col)) = self.s.ws().and_then(|w| w.request(id)) else { return vec![] };
        let (id, name, col_id, col_name) = (r.id.clone(), r.name.clone(), col.id.clone(), col.name.clone());
        let (i1, i2, i3, i5) = (id.clone(), id.clone(), id.clone(), id.clone());
        let saved = name.clone();
        vec![
            action("Open request", "arrow-up-right", move |this, _, _| this.s.open_request(&i1)),
            action("Rename request", "edit", move |this, _, _| this.s.open_rename_request(&i2)),
            action("Duplicate", "copy", move |this, _, _| this.s.duplicate_request(&i3)),
            MenuItem { label: "Move to".into(), icon: "folder", submenu: self.move_request_menu(&id, &col_id), ..Default::default() },
            action("Save now", "save", move |this, _, _| {
                this.s.save();
                this.s.toast("Request saved", &saved, "success");
            }),
            separator(),
            danger("Delete request", "trash", move |this, _, _| {
                let id = i5.clone();
                this.s.open_confirm(
                    "Delete request?",
                    &format!("{} will be removed from {col_name}.", quote(&name)),
                    move |s| s.delete_request(&id),
                );
            }),
        ]
    }

    fn move_request_menu(&self, req: &str, col: &str) -> Vec<MenuItem> {
        let Some(w) = self.s.ws() else { return vec![] };
        let mut items: Vec<MenuItem> = w
            .collections
            .iter()
            .filter(|t| t.id != col)
            .map(|t| {
                let (req, col, target) = (req.to_string(), col.to_string(), t.id.clone());
                action(&w.collection_path(&t.id), "folder", move |this, _, _| this.s.move_request(&col, &req, &target))
            })
            .collect();
        if items.is_empty() {
            items.push(MenuItem { label: "No other collections".into(), icon: "folder", disabled: true, ..Default::default() });
        }
        items
    }

    /// The method picker of the URL bar (methodMenu).
    pub fn method_menu(&self, req: &str) -> Vec<MenuItem> {
        let current = self.s.request(req).map(|(r, _)| r.method.clone()).unwrap_or_default();
        HTTP_METHODS
            .iter()
            .map(|m| {
                let req = req.to_string();
                MenuItem {
                    checked: current == *m,
                    ..action(m, "", move |this, _, _| {
                        this.s.set_request_field(&req, ReqField::Method(m.to_string()));
                        this.s.save();
                    })
                }
            })
            .collect()
    }
}