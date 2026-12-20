//! MyGo's toasts: inverse boxes centered near the bottom of the window. They
//! fade in, show for four seconds and fade out; three show at most.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::*;

use super::MainView;
use super::kit::*;

const LIFE: Duration = Duration::from_secs(4);
const FADE: Duration = Duration::from_millis(200);

impl MainView {
    pub fn toast_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let now = Instant::now();
        self.s.toasts.retain(|t| now.duration_since(t.born) < LIFE);
        let n = self.s.toasts.len();
        if n > 3 {
            self.s.toasts.drain(..n - 3);
        }
        if self.s.toasts.is_empty() {
            return None;
        }

        // Wake up when the next toast starts to fade or ends.
        let next = self
            .s
            .toasts
            .iter()
            .flat_map(|t| [t.born + LIFE - FADE, t.born + LIFE])
            .filter(|at| *at > now)
            .min();
        if let Some(at) = next {
            if self.toast_timer.is_none_or(|t| t != at) {
                self.toast_timer = Some(at);
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(at.saturating_duration_since(Instant::now())).await;
                    let _ = this.update(cx, |this, cx| {
                        this.toast_timer = None;
                        cx.notify();
                    });
                })
                .detach();
            }
        }

        let p = &self.pal;
        let (fill, text) = (p.field.mix(p.text, 0.04), p.text);
        let max_w = f32::from(window.viewport_size().width) - 48.0;
        let boxes = self.s.toasts.iter().map(|t| {
            let age = now.duration_since(t.born);
            let fading = age >= LIFE - FADE;
            let body = if t.description.is_empty() {
                div().child(label(t.title.clone(), 14., 400., text))
            } else {
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink(1.)
                    .gap(px(2.))
                    .child(label(t.title.clone(), 14., 600., text))
                    .child(para(t.description.clone(), 14., text.alpha(0.75)))
            };
            let el = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(16.))
                .py(px(10.))
                .px(px(16.))
                .rounded(px(8.))
                .max_w(px(max_w))
                .bg(hx(fill))
                .text_color(hx(text))
                .shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., 0.25),
                    offset: point(px(0.), px(6.)),
                    blur_radius: px(20.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(body);
            let born = t.born.duration_since(self.boot).as_millis() as u64;
            if fading {
                let left = (LIFE - age).as_secs_f32();
                el.with_animation(
                    ElementId::NamedInteger("toast-out".into(), born),
                    Animation::new(Duration::from_secs_f32(left.max(0.01))),
                    move |el, t| el.opacity((1.0 - t) * (left / FADE.as_secs_f32()).min(1.0)),
                )
                .into_any_element()
            } else {
                el.with_animation(
                    ElementId::NamedInteger("toast-in".into(), born),
                    Animation::new(FADE),
                    |el, t| el.opacity(t),
                )
                .into_any_element()
            }
        });
        Some(layer(
            window,
            4,
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .pb(px(24.))
                .children(boxes),
        ))
    }
}
