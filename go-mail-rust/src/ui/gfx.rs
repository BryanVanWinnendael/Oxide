//! The chrome gradient and its grain (theme.go paintChromeGradient and
//! paintGrain). Bitmaps are rendered once per look and cached, since every
//! new `RenderImage` takes a fresh slot in the sprite atlas.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::*;
use image::{Frame, RgbaImage};

use crate::theme::{GradientPoint, Palette, clamp01, grain_tile, render_gradient_bitmap};

thread_local! {
    static GRADIENTS: RefCell<HashMap<String, Arc<RenderImage>>> = RefCell::new(HashMap::new());
    static GRAIN: RefCell<Option<Arc<RenderImage>>> = const { RefCell::new(None) };
}

fn render_image(w: u32, h: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let buf = RgbaImage::from_raw(w, h, bgra)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buf)])))
}

/// The opaque mesh for an area of the given aspect. Opacity is applied by
/// the element, which keeps the bitmap independent of alpha handling.
fn gradient_image(points: &[GradientPoint], aspect: f32) -> Option<Arc<RenderImage>> {
    // Aspects are bucketed so a resize does not render a bitmap per pixel.
    let aspect = ((aspect.clamp(0.25, 8.0) * 20.0).round() / 20.0).max(0.25);
    let mut key = format!("{aspect}");
    for p in points {
        key.push_str(&format!("|{}:{:.3}:{:.3}", p.color.to_hex(), p.x, p.y));
    }
    GRADIENTS.with(|g| {
        let mut g = g.borrow_mut();
        if let Some(img) = g.get(&key) {
            return Some(img.clone());
        }
        if g.len() > 48 {
            g.clear();
        }
        let (w, h, px) = render_gradient_bitmap(points, 1.0, aspect, true);
        let img = render_image(w, h, px)?;
        g.insert(key, img.clone());
        Some(img)
    })
}

fn grain_image() -> Option<Arc<RenderImage>> {
    GRAIN.with(|g| {
        let mut g = g.borrow_mut();
        if g.is_none() {
            // White noise, premultiplied so it blends as a light speckle.
            let mut px = grain_tile();
            for c in px.chunks_exact_mut(4) {
                let a = c[3];
                c[0] = a;
                c[1] = a;
                c[2] = a;
            }
            *g = render_image(128, 128, px);
        }
        g.clone()
    })
}

/// Fills its parent with the palette's gradient and grain, or nothing when
/// the palette has no gradient. `radius` rounds the corners, for previews.
pub fn chrome_fill(p: &Palette, scale: f32, radius: f32) -> Option<Div> {
    if !p.has_gradient || p.gradient.is_empty() {
        return None;
    }
    let alpha = clamp01(p.gradient_alpha * scale);
    if alpha <= 0.0 {
        return None;
    }
    let points = p.gradient.clone();
    let grain = clamp01(p.gradient_grain) * 0.22;
    let corners = Corners::all(px(radius));
    let full = || div().absolute().top_0().left_0().size_full();
    let gradient = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let aspect = f32::from(b.size.width) / f32::from(b.size.height).max(1.0);
            if let Some(img) = gradient_image(&points, aspect) {
                let _ = window.paint_image(b, b, corners, img, 0, false);
            }
        },
    )
    .size_full();
    let grain_layer = (grain > 0.0).then(|| {
        full().opacity(grain).child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let Some(img) = grain_image() else { return };
                    if radius > 0.0 {
                        // Corners round each sprite, so a preview takes one.
                        let _ = window.paint_image(b, b, corners, img, 0, false);
                        return;
                    }
                    let step = px(128.);
                    let mut y = b.origin.y;
                    while y < b.bottom() {
                        let mut x = b.origin.x;
                        while x < b.right() {
                            let tile = Bounds::new(point(x, y), size(step, step));
                            let _ = window.paint_image(b, tile, Corners::default(), img.clone(), 0, false);
                            x += step;
                        }
                        y += step;
                    }
                },
            )
            .size_full(),
        )
    });
    Some(full().child(full().opacity(alpha).child(gradient)).children(grain_layer))
}
