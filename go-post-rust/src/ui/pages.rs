//! The secondary pages (ui_pages.go): collections, environments, workspaces
//! and history.
//!
//! The shell (mod.rs) draws each page's header (Back, icon, title) and its
//! title-bar actions, then calls the page body below. The environments and
//! history bodies sit inside the stage bezel (padding 22, 24, 28, 24);
//! collections and workspaces get the bare stage and scroll themselves.

use std::collections::HashMap;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;

use super::kit::*;
use super::menu::field_menu;
use super::{MainView, drag_ghost};
use crate::core;
use crate::state::{KvEdit, Page, TreeDrag, count_requests, pretty_history_time, quote};
use crate::theme::Palette;

pub(super) const MONO: &str = "Cascadia Mono";

/// The inputs of one environment variable row.
struct VarInputs {
    key: Entity<InputState>,
    value: Entity<InputState>,
    masked: bool,
    _subs: [Subscription; 2],
}

/// The pages' own view state, owned by `MainView::pg`.
pub struct PagesUi {
    env_name: Entity<InputState>,
    /// The environment `env_name` edits.
    env_name_for: String,
    filter: Entity<InputState>,
    vars: HashMap<String, VarInputs>,
    /// A variable row whose key input takes the focus once it exists.
    focus_var: Option<String>,
    /// The row followed from a request, flashed once.
    reveal_row: Option<String>,
    reveal_seq: usize,
    var_scroll: ScrollHandle,
    /// The collection card a drag is over.
    card_drop: Option<String>,
    pub _subs: Vec<Subscription>,
}

impl PagesUi {
    pub fn new(window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let env_name = cx.new(|cx| InputState::new(window, cx).placeholder("Environment name"));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter history"));
        let subs = vec![
            cx.subscribe_in(&env_name, window, |this, st, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let v = st.read(cx).value().to_string();
                    let id = this.pg.env_name_for.clone();
                    this.s.rename_environment(&id, &v);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&filter, window, |this, st, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    this.s.history_filter = st.read(cx).value().to_string();
                    cx.notify();
                }
            }),
        ];
        PagesUi {
            env_name,
            env_name_for: String::new(),
            filter,
            vars: HashMap::new(),
            focus_var: None,
            reveal_row: None,
            reveal_seq: 0,
            var_scroll: ScrollHandle::new(),
            card_drop: None,
            _subs: subs,
        }
    }
}

/// A themed text field: MyGo's input frame holding an `Input`.
pub(super) fn field_input(p: &Palette, st: &Entity<InputState>, h: f32, size: f32, main: WeakEntity<MainView>, cx: &App) -> Div {
    field_frame(p, h, st, cx).child(
        Input::new(st).context_menu(field_menu(main, st.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(size)),
    )
}

fn focused(st: &Entity<InputState>, window: &Window, cx: &App) -> bool {
    st.read(cx).focus_handle(cx).is_focused(window)
}

/// Puts `v` into an input after this frame unless it already holds it.
fn put_value(st: &Entity<InputState>, v: &str, window: &mut Window, cx: &mut Context<MainView>) {
    if st.read(cx).value().as_ref() == v {
        return;
    }
    let (st, v) = (st.clone(), v.to_string());
    cx.defer_in(window, move |_, window, cx| {
        st.update(cx, |st, cx| st.set_value(v, window, cx));
    });
}

fn focus_later(st: &Entity<InputState>, window: &mut Window, cx: &mut Context<MainView>) {
    let st = st.clone();
    cx.defer_in(window, move |_, window, cx| {
        st.update(cx, |st, cx| st.focus(window, cx));
    });
}

impl MainView {
    /// Runs every frame of the main window before it is built.
    pub fn sync_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            self.pg.card_drop = None;
        }
        if self.s.page == Page::Environments {
            self.sync_env_inputs(window, cx);
        }
        if self.s.page == Page::History && !focused(&self.pg.filter, window, cx) {
            let v = self.s.history_filter.clone();
            put_value(&self.pg.filter.clone(), &v, window, cx);
        }
    }

    fn sync_env_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.s.active_env().cloned() else {
            self.pg.vars.clear();
            return;
        };
        let name_st = self.pg.env_name.clone();
        if self.pg.env_name_for != e.id {
            self.pg.env_name_for = e.id.clone();
            let (v, st) = (e.name.clone(), name_st.clone());
            cx.defer_in(window, move |_, window, cx| st.update(cx, |st, cx| st.set_value(v, window, cx)));
        } else if !focused(&name_st, window, cx) {
            put_value(&name_st, &e.name, window, cx);
        }

        self.pg.vars.retain(|id, _| e.vars.iter().any(|v| v.id == *id));
        for v in &e.vars {
            if !self.pg.vars.contains_key(&v.id) {
                let inputs = self.var_inputs(&e.id, &v.id, &v.key, &v.value, window, cx);
                self.pg.vars.insert(v.id.clone(), inputs);
            }
            let masked = v.secret && !self.s.reveal.contains(&v.id);
            let vi = self.pg.vars.get_mut(&v.id).unwrap();
            let (key, value) = (vi.key.clone(), vi.value.clone());
            if vi.masked != masked {
                vi.masked = masked;
                let st = value.clone();
                cx.defer_in(window, move |_, window, cx| st.update(cx, |st, cx| st.set_masked(masked, window, cx)));
            }
            if !focused(&key, window, cx) {
                put_value(&key, &v.key, window, cx);
            }
            if !focused(&value, window, cx) {
                put_value(&value, &v.value, window, cx);
            }
        }

        if let Some(id) = self.pg.focus_var.take() {
            match self.pg.vars.get(&id) {
                Some(vi) => focus_later(&vi.key.clone(), window, cx),
                None => self.pg.focus_var = Some(id),
            }
        }

        // A variable followed here from a request gets the focus, is
        // scrolled into view and flashes once.
        if !self.s.env_reveal.is_empty() && !self.s.env_reveal_done {
            self.s.env_reveal_done = true;
            if let Some((i, v)) = e.vars.iter().enumerate().find(|(_, v)| v.key == self.s.env_reveal) {
                if let Some(vi) = self.pg.vars.get(&v.id) {
                    focus_later(&vi.key.clone(), window, cx);
                }
                // Child 0 of the scroll list is the column header.
                self.pg.var_scroll.scroll_to_item(i + 1);
                self.pg.reveal_seq += 1;
                self.pg.reveal_row = Some(v.id.clone());
            }
        }
    }

    fn var_inputs(&mut self, env: &str, var: &str, key: &str, value: &str, window: &mut Window, cx: &mut Context<Self>) -> VarInputs {
        let key_st = cx.new(|cx| InputState::new(window, cx).placeholder("Key").default_value(key.to_string()));
        let value_st = cx.new(|cx| InputState::new(window, cx).placeholder("Value").default_value(value.to_string()));
        let sub = |st: &Entity<InputState>, is_key: bool, cx: &mut Context<Self>, window: &mut Window| {
            let (env, var) = (env.to_string(), var.to_string());
            cx.subscribe_in(st, window, move |this, st, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let v = st.read(cx).value().to_string();
                    let edit = if is_key { KvEdit::Key(v) } else { KvEdit::Value(v) };
                    this.s.set_env_var(&env, &var, edit);
                    cx.notify();
                }
            })
        };
        let s1 = sub(&key_st, true, cx, window);
        let s2 = sub(&value_st, false, cx, window);
        VarInputs { key: key_st, value: value_st, masked: false, _subs: [s1, s2] }
    }

    // Collections.

    pub fn collections_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let Some(w) = self.s.ws() else { return div().into_any_element() };
        if w.collections.is_empty() {
            let action = accent_button("empty-new-collection", &p, "New collection", "plus")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.s.open_new_collection();
                    cx.notify();
                }))
                .into_any_element();
            return empty_state(&p, "folder", "No collections yet", "A collection keeps related requests together. Start with one for your API.", Some(action))
                .into_any_element();
        }
        let mut list = div().w_full().max_w(px(1060.)).flex().flex_col().pt(px(22.)).px(px(24.)).pb(px(28.)).gap(px(14.));
        for col in &w.collections {
            list = list.child(self.collection_card(w, col, &p, cx));
        }
        div().id("collections-page").flex_1().min_h_0().size_full().child(list).overflow_y_scrollbar().into_any_element()
    }

    fn collection_card(&self, w: &core::Workspace, col: &core::Collection, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = col.id.clone();
        let hover = p.field.alpha(0.65);
        let mut subtitle = format!("{} requests", w.collection_request_count(&col.id));
        if let Some(parent) = w.collection(&col.parent_id) {
            subtitle = format!("in {} \u{b7} {subtitle}", parent.name);
        }
        let drag_part = |el: Stateful<Div>| {
            let (gp, gname) = (p.clone(), col.name.clone());
            el.on_drag(TreeDrag::Collection(col.id.clone()), move |_, _, _, cx| cx.new(|_| drag_ghost(&gp, gname.clone(), None, "folder")))
        };
        let more_key = format!("colmore:{}", col.id);
        let top = div()
            .w_full()
            .h(px(50.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(14.))
            .gap(px(9.))
            .child(drag_part(
                div()
                    .id(eid("colpage-folder", &col.id))
                    .size(px(28.))
                    .flex_none()
                    .rounded(px(8.))
                    .bg(hx(p.accent.alpha(0.10)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("folder", 15., p.accent)),
            ))
            .child(drag_part(
                div()
                    .id(eid("colpage-info", &col.id))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(label_trunc(col.name.clone(), 12.5, 650., p.text))
                    .child(label_trunc(subtitle, 10., 400., p.muted)),
            ))
            .child(icon_button(eid("colpage-add", &col.id), p, "plus", "Add request", 28.).on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| {
                    this.s.add_request_to(&id);
                    cx.notify();
                }
            })))
            .when(col.auth_type == "bearer" || col.auth_type == "basic", |d| d.child(badge(&col.auth_type, p.muted)))
            .child(
                icon_button(eid("colpage-more", &col.id), p, "more", "Collection actions", 28.)
                    .relative()
                    .child(measure(&self.rects, more_key.clone()))
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, ev: &ClickEvent, _, cx| {
                            let items = this.collection_menu(&id);
                            this.open_menu_below(items, &more_key, ev.position());
                            cx.notify();
                        }
                    })),
            );

        let mut card = card(p).w_full().overflow_hidden().child(top);
        if col.requests.is_empty() && w.collection_children(&col.id).is_empty() {
            card = card.child(
                div()
                    .w_full()
                    .h(px(42.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(14.))
                    .border_t_1()
                    .border_color(hx(p.border))
                    .child(add_row(eid("colpage-first", &col.id), p, "Add the first request").on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            this.s.add_request_to(&id);
                            cx.notify();
                        }
                    }))),
            );
        }
        for r in &col.requests {
            let auth = w.resolve_auth(r, Some(col));
            let badge_color = if r.auth_type == "inherit" || r.auth_type.is_empty() { p.muted } else { p.warn };
            let (rid1, rid2) = (r.id.clone(), r.id.clone());
            let (gp, gname, gcolor) = (p.clone(), r.name.clone(), method_color(p, &r.method));
            card = card.child(
                div()
                    .id(eid("colreq", &r.id))
                    .w_full()
                    .h(px(43.))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(14.))
                    .gap(px(10.))
                    .border_t_1()
                    .border_color(hx(p.border))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hx(hover)))
                    .child(method_chip(p, &r.method, 56.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(label_trunc(r.name.clone(), 11.5, 560., p.text))
                            .child(label_trunc(r.url.clone(), 9.8, 400., p.muted).font_family(MONO)),
                    )
                    .when(auth.kind != "none", |d| d.child(badge(&auth.kind, badge_color)))
                    .child(icon("chevron-right", 12., p.muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.s.open_request(&rid1);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let items = this.request_menu(&rid2);
                            this.open_menu(items, ev.position);
                            cx.notify();
                        }),
                    )
                    .on_drag(TreeDrag::Request { col: col.id.clone(), req: r.id.clone() }, move |_, _, _, cx| {
                        cx.new(|_| drag_ghost(&gp, gname.clone(), Some(gcolor), ""))
                    }),
            );
        }
        let over = self.pg.card_drop.as_deref() == Some(col.id.as_str());
        let (id_menu, id_move, id_drop) = (id.clone(), id.clone(), id.clone());
        div()
            .id(eid("collection", &col.id))
            .w_full()
            .child(card.when(over, |d| d.border_color(hx(p.accent))))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let items = this.collection_menu(&id_menu);
                    this.open_menu(items, ev.position);
                    cx.notify();
                }),
            )
            .on_drag_move::<TreeDrag>(cx.listener(move |this, ev: &DragMoveEvent<TreeDrag>, _, cx| {
                let inside = ev.bounds.contains(&ev.event.position);
                let next = if inside && this.s.can_drop_on(ev.drag(cx), &id_move) {
                    Some(id_move.clone())
                } else if this.pg.card_drop.as_deref() == Some(id_move.as_str()) {
                    None
                } else {
                    return;
                };
                if this.pg.card_drop != next {
                    this.pg.card_drop = next;
                    cx.notify();
                }
            }))
            .on_drop::<TreeDrag>(cx.listener(move |this, d: &TreeDrag, _, cx| {
                this.pg.card_drop = None;
                this.s.drop_on(d, &id_drop);
                cx.notify();
            }))
            .into_any_element()
    }

    // Environments.

    pub fn environments_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let Some(w) = self.s.ws() else { return div().into_any_element() };

        let mut items = div().w_full().flex().flex_col().gap(px(3.));
        for e in &w.environments {
            let on = w.active_env == e.id;
            let id = e.id.clone();
            let hover = p.field;
            items = items.child(
                div()
                    .id(eid("env", &e.id))
                    .w_full()
                    .h(px(46.))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(10.))
                    .gap(px(9.))
                    .rounded(px(9.))
                    .border_1()
                    .cursor_pointer()
                    .when(on, |d| d.bg(hx(p.accent.alpha(0.10))).border_color(hx(p.accent.alpha(0.22))))
                    .when(!on, |d| d.border_color(transparent_black()).hover(move |s| s.bg(hx(hover))))
                    .child(dot(if on { p.accent } else { p.muted.alpha(0.35) }, 7.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(label_trunc(e.name.clone(), 11.8, if on { 620. } else { 500. }, p.text))
                            .child(label(format!("{} variables", e.vars.len()), 9.5, 400., p.muted)),
                    )
                    .when(on, |d| d.child(label("ACTIVE", 8., 700., p.accent)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.s.set_active_env(&id);
                        cx.notify();
                    })),
            );
        }
        if w.environments.is_empty() {
            items = items.child(
                div().p(px(10.)).flex().flex_col().gap(px(8.)).child(label("No environments", 11., 400., p.muted)).child(
                    add_row("env-create-one", &p, "Create one").on_click(cx.listener(|this, _, _, cx| {
                        this.s.open_new_environment();
                        cx.notify();
                    })),
                ),
            );
        }
        let list = div()
            .w(px(262.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .py(px(14.))
            .px(px(12.))
            .gap(px(6.))
            .border_r_1()
            .border_color(hx(p.border))
            .child(
                div()
                    .h(px(24.))
                    .px(px(4.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(section_label("Variable sets", &p).flex_1())
                    .child(label(w.environments.len().to_string(), 10., 400., p.muted)),
            )
            .child(div().id("env-list").flex_1().min_h_0().child(items).overflow_y_scrollbar());

        let detail = match w.environment(&w.active_env).cloned() {
            None => {
                let action = accent_button("empty-new-env", &p, "New environment", "plus")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.s.open_new_environment();
                        cx.notify();
                    }))
                    .into_any_element();
                empty_state(&p, "environment", "No environment selected", "Create an environment and add variables such as baseUrl and token.", Some(action))
                    .into_any_element()
            }
            Some(e) => self.env_detail(&e, &p, cx),
        };

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .child(list)
            .child(div().flex_1().min_w_0().h_full().flex().flex_col().child(detail))
            .into_any_element()
    }

    fn env_detail(&self, e: &core::Environment, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let (del_id, del_name) = (e.id.clone(), e.name.clone());
        let header = div()
            .h(px(54.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(18.))
            .gap(px(10.))
            .border_b_1()
            .border_color(hx(p.border))
            .child(field_input(p, &self.pg.env_name, 32., 12.5, weak.clone(), cx).w(px(220.)).font_weight(w(600.)))
            .child(badge("active", p.good))
            .child(div().flex_1())
            .child(icon_button("env-delete", p, "trash", "Delete environment", 30.).on_click(cx.listener(move |this, _, _, cx| {
                let id = del_id.clone();
                this.s.open_confirm("Delete environment?", &format!("{} and its variables will be removed.", quote(&del_name)), move |s| {
                    s.delete_environment(&id)
                });
                cx.notify();
            })));

        let col_head = |text: &str| label(text.to_string(), 10.5, 600., p.muted);
        let mut rows = div()
            .id("env-vars")
            .track_scroll(&self.pg.var_scroll)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .pt(px(18.))
            .px(px(20.))
            .pb(px(24.))
            .gap(px(3.))
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .h(px(24.))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .py(px(4.))
                    .px(px(2.))
                    .child(div().w(px(26.)).flex_none())
                    .child(col_head("Variable").w(px(220.)).flex_none())
                    .child(col_head("Value").flex_1())
                    .child(div().w(px(96.)).flex_none()),
            );
        for v in &e.vars {
            let Some(vi) = self.pg.vars.get(&v.id) else { continue };
            let revealed = self.s.reveal.contains(&v.id);
            let (env1, env2, env3, var1, var2, var3, var4) =
                (e.id.clone(), e.id.clone(), e.id.clone(), v.id.clone(), v.id.clone(), v.id.clone(), v.id.clone());
            let (enabled, secret) = (v.enabled, v.secret);
            let row = div()
                .w_full()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.))
                .py(px(3.))
                .px(px(2.))
                .rounded(px(8.))
                .child(
                    div().w(px(22.)).flex_none().child(checkbox(eid("envvar-on", &v.id), p, v.enabled, "").on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.s.set_env_var(&env1, &var1, KvEdit::Enabled(!enabled));
                            cx.notify();
                        },
                    ))),
                )
                .child(field_input(p, &vi.key, 32., 11., weak.clone(), cx).w(px(220.)).flex_none().font_family(MONO))
                .child(field_input(p, &vi.value, 32., 11., weak.clone(), cx).flex_1().min_w_0().font_family(MONO))
                .child(
                    icon_button(eid("envvar-secret", &v.id), p, "lock", "Mark as secret", 28.)
                        .when(secret, |d| d.bg(hx(p.accent.alpha(0.10))))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.s.set_env_var(&env2, &var2, KvEdit::Secret(!secret));
                            cx.notify();
                        })),
                )
                .child(if secret {
                    icon_button(eid("envvar-eye", &v.id), p, if revealed { "eye-off" } else { "eye" }, "Show or hide value", 28.)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.s.toggle_reveal(&var3);
                            cx.notify();
                        }))
                        .into_any_element()
                } else {
                    div().w(px(28.)).flex_none().into_any_element()
                })
                .child(icon_button(eid("envvar-remove", &v.id), p, "x", "Remove variable", 28.).on_click(cx.listener(move |this, _, _, cx| {
                    this.s.remove_env_var(&env3, &var4);
                    cx.notify();
                })));
            let flash = self.pg.reveal_row.as_deref() == Some(v.id.as_str());
            rows = rows.child(if flash {
                let accent = p.accent;
                row.with_animation(
                    ElementId::Name(format!("envvar-flash-{}-{}", v.id, self.pg.reveal_seq).into()),
                    Animation::new(Duration::from_millis(1800)),
                    move |el, t| {
                        let a = if t < 0.6 { 1.0 } else { 1.0 - ease_out((t - 0.6) / 0.4) };
                        el.bg(hx(accent.alpha(0.10 * a)))
                    },
                )
                .into_any_element()
            } else {
                row.into_any_element()
            });
        }
        let env_add = e.id.clone();
        rows = rows
            .child(
                div().mt(px(4.)).flex().flex_row().child(add_row("envvar-add", p, "Add variable").on_click(cx.listener(move |this, _, _, cx| {
                    this.pg.focus_var = this.s.add_env_var(&env_add);
                    cx.notify();
                }))),
            )
            .child(
                div()
                    .mt(px(18.))
                    .flex()
                    .flex_row()
                    .gap(px(7.))
                    .child(icon("braces", 12., p.accent).mt(px(2.)))
                    .child(key_value_hint(p, "Reference variables anywhere with {{name}}. Secret values are hidden on screen but still sent in requests.").flex_1()),
            );
        let scroll = self.pg.var_scroll.clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(div().relative().flex_1().min_h_0().flex().flex_col().child(rows).vertical_scrollbar(&scroll))
            .into_any_element()
    }

    // Workspaces.

    pub fn workspaces_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let many = self.s.data.workspaces.len() > 1;
        let mut col = div()
            .w_full()
            .max_w(px(1000.))
            .flex()
            .flex_col()
            .pt(px(22.))
            .px(px(24.))
            .pb(px(28.))
            .gap(px(12.))
            .child(para("Each workspace keeps its own collections, environments, open tabs and history.", 10.8, p.muted));
        for ws in &self.s.data.workspaces {
            let active = ws.id == self.s.data.active_workspace;
            let meta = format!(
                "{} collections \u{b7} {} requests \u{b7} {} environments",
                ws.collections.len(),
                count_requests(ws),
                ws.environments.len()
            );
            let (open_id, rename_id, del_id, del_name) = (ws.id.clone(), ws.id.clone(), ws.id.clone(), ws.name.clone());
            let name_row = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .min_w_0()
                .child(label_trunc(ws.name.clone(), 13., 650., p.text))
                .when(active, |d| d.child(badge("active", p.good)));
            col = col.child(
                card(&p)
                    .id(eid("workspace", &ws.id))
                    .w_full()
                    .h(px(74.))
                    .flex_row()
                    .items_center()
                    .px(px(16.))
                    .gap(px(12.))
                    .when(active, |d| d.border_color(hx(p.accent.alpha(0.28))))
                    .child(
                        div()
                            .size(px(38.))
                            .flex_none()
                            .rounded(px(10.))
                            .bg(hx(p.accent.alpha(0.14)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(label(first_letter(&ws.name), 15., 750., p.accent)),
                    )
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(name_row).child(label_trunc(meta, 9.8, 400., p.muted)))
                    .when(!active, |d| {
                        d.child(plain_button(eid("ws-open", &ws.id), &p, "Open", "").on_click(cx.listener(move |this, _, _, cx| {
                            this.s.switch_workspace(&open_id);
                            cx.notify();
                        })))
                    })
                    .child(icon_button(eid("ws-rename", &ws.id), &p, "edit", "Rename workspace", 30.).on_click(cx.listener(move |this, _, _, cx| {
                        this.s.open_rename_workspace(&rename_id);
                        cx.notify();
                    })))
                    .when(many, |d| {
                        d.child(icon_button(eid("ws-delete", &ws.id), &p, "trash", "Delete workspace", 30.).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let id = del_id.clone();
                                this.s.open_confirm(
                                    "Delete workspace?",
                                    &format!("{} and everything inside it will be removed.", quote(&del_name)),
                                    move |s| s.delete_workspace(&id),
                                );
                                cx.notify();
                            },
                        )))
                    }),
            );
        }
        div().id("workspaces-page").flex_1().min_h_0().size_full().child(col).overflow_y_scrollbar().into_any_element()
    }

    // History.

    pub fn history_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let Some(w) = self.s.ws() else { return div().into_any_element() };
        let total = w.history.len();
        let weak = cx.weak_entity();
        let search = div()
            .w(px(300.))
            .h(px(32.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(10.))
            .gap(px(7.))
            .rounded(px(8.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .child(icon("search", 13., p.muted))
            .child(
                div().flex_1().min_w_0().h(px(30.)).child(
                    Input::new(&self.pg.filter)
                        .context_menu(field_menu(weak, self.pg.filter.clone()))
                        .appearance(false)
                        .w_full()
                        .h_full()
                        .px(px(0.))
                        .text_size(px(12.)),
                ),
            )
            .when(!self.s.history_filter.is_empty(), |d| {
                d.child(icon_button("history-clear-filter", &p, "x", "Clear filter", 22.).on_click(cx.listener(|this, _, _, cx| {
                    this.s.history_filter.clear();
                    cx.notify();
                })))
            });
        let bar = div()
            .h(px(50.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(18.))
            .gap(px(10.))
            .border_b_1()
            .border_color(hx(p.border))
            .child(search)
            .child(label(format!("{total} calls"), 10.5, 400., p.muted));

        let shown = self.s.filtered_history();
        let mut list = div().w_full().max_w(px(1100.)).flex().flex_col().pt(px(14.)).px(px(16.)).pb(px(22.)).gap(px(2.));
        let hover = p.field;
        for h in &shown {
            let id = h.id.clone();
            list = list.child(
                div()
                    .id(eid("hist", &h.id))
                    .w_full()
                    .h(px(46.))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(12.))
                    .gap(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hx(hover)))
                    .child(method_chip(&p, &h.method, 54.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(label_trunc(h.url.clone(), 11., 400., p.text).font_family(MONO))
                            .child(label(pretty_history_time(&h.at), 9.5, 400., p.muted)),
                    )
                    .when(h.status > 0, |d| d.child(status_pill(&p, h.status)))
                    .child(label(core::short_duration(h.duration_ms), 9.5, 400., p.muted).w(px(54.)).flex_none().flex().justify_end())
                    .child(label(core::short_size(h.size), 9.5, 400., p.muted).w(px(52.)).flex_none().flex().justify_end())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.s.replay_history(&id);
                        cx.notify();
                    })),
            );
        }
        if shown.is_empty() {
            list = list.child(empty_state(&p, "history", "No matching calls", "Send a request, or clear the filter to see older calls.", None));
        }
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(div().id("history-list").flex_1().min_h_0().child(list).overflow_y_scrollbar())
            .into_any_element()
    }
}
