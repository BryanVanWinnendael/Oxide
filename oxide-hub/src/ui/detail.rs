//! The product page for one app (detail.go) and its screenshot lightbox
//! (lightbox.go).

use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::scroll::ScrollableElement;

use super::MainView;
use super::kit::*;
use crate::core::catalog::App as CatalogApp;
use crate::icons::app_glyph;
use crate::theme::Color;

impl MainView {
    pub(super) fn detail_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let Some(app) = self.s.app_by_id(&self.s.detail_id).cloned() else {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .child(label("App not found", 15., 650., p.text))
                .child(quiet_button("detail-missing-back", &p, "Back to store", "back", false).on_click(cx.listener(|this, _, _, cx| this.go_store(cx))))
                .into_any_element();
        };

        let back = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_none()
            .items_start()
            .child(link_button("link:Back to store", &p, "Back to store", "back", self.hovered == "link:back").on_hover(self.track_hover("link:back", cx)).on_click(cx.listener(|this, _, _, cx| this.go_store(cx))));

        let head = div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(16.))
            .child(self.app_tile(&app, 56.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .child(tracked(&app.name, 22., 720., p.text, -0.4))
                            .children(self.state_pill(&app))
                            .child(div().flex_1())
                            .child(div().flex().flex_row().flex_none().items_center().gap(px(8.)).children(self.actions(&app, false, "detail", cx))),
                    )
                    .child(para(app.tagline.clone(), 12.5, p.muted, 2))
                    .child(div().flex().flex_row().flex_none().gap(px(6.)).mt(px(2.)).children(app.facts.iter().map(|f| chip(&p, f))))
                    .child(label_trunc(self.s.meta_line(&app, true), 10.5, 400., p.muted).mt(px(4.)))
                    .children(self.error_line(&app)),
            );

        let refs = app.screenshot_refs(p.dark).len();
        let shots = self.s.shot_thumbs(&app, p.dark);
        let frames: Vec<AnyElement> = (0..refs)
            .map(|i| {
                let frame = button_base(eid("shot", &format!("{}:{i}", app.id)))
                    .w(px(288.))
                    .h(px(172.))
                    .mr(px(8.))
                    .rounded(px(10.))
                    .overflow_hidden()
                    .bg(hx(p.bg))
                    .border_1()
                    .border_color(hx(p.border))
                    .shadow(vec![BoxShadow {
                        color: hx(Color::rgba(0, 0, 0, 0.28)),
                        offset: point(px(0.), px(10.)),
                        blur_radius: px(12.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.s.open_shot(i);
                        cx.notify();
                    }));
                match shots.get(i) {
                    Some(pic) => frame.child(img(pic.clone()).size_full().object_fit(ObjectFit::Cover).rounded(px(9.))),
                    None => frame.child(icon(app_glyph(&app.id), 22., p.muted)),
                }
                .into_any_element()
            })
            .collect();
        let gallery = (refs > 0).then(|| {
            div()
                .id(eid("shots", &app.id))
                .w_full()
                .h(px(184.))
                .flex_none()
                .child(div().h_full().flex().flex_row().items_center().children(frames))
                .overflow_x_scrollbar()
        });

        let accent = if app.accent.is_empty() { p.accent } else { Color::hex(&app.accent) };
        let features = div().w_full().flex().flex_col().gap(px(5.)).children(app.features.iter().map(|f| {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(9.))
                .child(dot(accent, 5.).mt(px(6.)))
                .child(para(f.clone(), 12., p.text, 2).flex_1().min_w_0())
        }));

        let mut details = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.fact("Version", &app.version))
            .child(self.fact("Identifier", &app.identifier));
        if let Some(info) = self.s.installs.get(&app.id) {
            details = details.child(self.fact("Installed", &info.version));
            if !info.location.is_empty() {
                details = details.child(self.fact("Location", &info.location));
            }
        }
        let size = self.s.size_of(&app.id);
        let size = if size.is_empty() { "Downloaded when you install" } else { size };
        details = details.child(self.fact("Setup size", size));

        let gap = || div().h(px(12.)).flex_none();
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(back)
            .child(div().h(px(10.)).flex_none())
            .child(head)
            .child(gap())
            .child(section_label(&p, "SCREENS", ""))
            .children(gallery)
            .child(gap())
            .child(section_label(&p, "FEATURES", ""))
            .child(features)
            .child(gap())
            .child(section_label(&p, "DETAILS", ""))
            .child(details)
            .into_any_element()
    }

    /// One screenshot large over a dimmed window. A click outside, Esc or
    /// the close button dismisses it; the arrows step through the gallery.
    pub(super) fn lightbox(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.s.shot_open || self.s.page != crate::state::Page::Detail {
            return None;
        }
        let p = self.pal.clone();
        let app: CatalogApp = self.s.app_by_id(&self.s.detail_id)?.clone();
        let count = app.screenshot_refs(p.dark).len();
        if count == 0 {
            self.s.shot_open = false;
            return None;
        }
        if self.s.shot_index >= count {
            self.s.shot_index = 0;
        }
        let index = self.s.shot_index;
        let shots = self.s.shots(&app, p.dark);
        let vp = window.viewport_size();
        let (pw, ph) = ((f32::from(vp.width) * 0.82).min(960.), (f32::from(vp.height) * 0.84).min(660.));

        let picture = match shots.get(index) {
            Some(pic) => img(pic.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
            None => icon(app_glyph(&app.id), 28., p.muted).into_any_element(),
        };
        let picture = div().size_full().flex().items_center().justify_center().child(picture).with_animation(
            eid("shot-image", &index.to_string()),
            Animation::new(Duration::from_millis(220)).with_easing(ease_out),
            |el, t| el.opacity(t),
        );

        let header = div()
            .w_full()
            .h(px(44.))
            .flex_none()
            .pr(px(12.))
            .pl(px(16.))
            .gap(px(10.))
            .flex()
            .flex_row()
            .items_center()
            .child(label_trunc(app.name.clone(), 12.5, 650., p.text).flex_1())
            .child(label(format!("{} / {count}", index + 1), 11., 400., p.muted))
            .child(icon_button("shot-close", &p, "x", "Close screenshot").on_click(cx.listener(|this, _, _, cx| {
                this.s.shot_open = false;
                cx.notify();
            })));
        let footer = div()
            .w_full()
            .h(px(48.))
            .flex_none()
            .pr(px(12.))
            .pl(px(16.))
            .gap(px(10.))
            .flex()
            .flex_row()
            .items_center()
            .child(icon_button("shot-prev", &p, "back", "Previous screenshot").on_click(cx.listener(move |this, _, _, cx| {
                this.s.step_shot(-1, count);
                cx.notify();
            })))
            .child(icon_button("shot-next", &p, "next", "Next screenshot").on_click(cx.listener(move |this, _, _, cx| {
                this.s.step_shot(1, count);
                cx.notify();
            })))
            .child(div().flex_1())
            .child(label("← → to browse · Esc to close", 10.5, 400., p.muted));

        let panel = div()
            .id("shot-panel")
            .w(px(pw))
            .h(px(ph))
            .flex()
            .flex_col()
            .rounded(px(16.))
            .bg(hx(p.panel))
            .border_1()
            .border_color(hx(p.border))
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hx(Color::rgba(0, 0, 0, 0.42)),
                offset: point(px(0.), px(24.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(hdivider(&p))
            .child(div().flex_1().min_h_0().py(px(12.)).px(px(16.)).child(picture))
            .child(hdivider(&p))
            .child(footer);

        let scrim = div()
            .id("shot-scrim")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hx(Color::rgba(4, 4, 6, 0.78)))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.s.shot_open = false;
                    cx.notify();
                }),
            )
            .child(panel)
            .with_animation("shot-scrim-in", Animation::new(Duration::from_millis(170)).with_easing(ease_out), |el, t| el.opacity(t));
        Some(layer(window, 10, scrim).into_any_element())
    }
}
