//! Remembers where each window was (MyGo's WindowOptions.StateKey), in
//! window-state.json next to the data, in the Go build's format.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use gpui::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
struct WinState {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    maximized: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    fullscreen: bool,
}

#[derive(Default)]
struct Store {
    file: Option<PathBuf>,
    states: BTreeMap<String, WinState>,
    dirty: bool,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::new(Store::default());
}

/// Loads the states kept in `dir`.
pub fn init(dir: PathBuf) {
    let file = dir.join("window-state.json");
    let states = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    STORE.with(|s| *s.borrow_mut() = Store { file: Some(file), states, dirty: false });
}

/// Where the window under `key` opens: where it was left if that is still on
/// a screen, otherwise `default` centered.
pub fn bounds(key: &str, default: Size<Pixels>, min: Size<Pixels>, cx: &App) -> WindowBounds {
    let saved = STORE.with(|s| s.borrow().states.get(key).copied());
    if let Some(st) = saved.filter(|st| st.width > 0 && st.height > 0) {
        let b = Bounds::new(
            point(px(st.x as f32), px(st.y as f32)),
            size(px(st.width as f32).max(min.width), px(st.height as f32).max(min.height)),
        );
        // At least a title bar's worth must land on a display.
        let visible = cx.displays().iter().any(|d| {
            let i = d.bounds().intersect(&b);
            i.size.width >= px(80.) && i.size.height >= px(40.)
        });
        if visible {
            return if st.fullscreen {
                WindowBounds::Fullscreen(b)
            } else if st.maximized {
                WindowBounds::Maximized(b)
            } else {
                WindowBounds::Windowed(b)
            };
        }
    }
    WindowBounds::Windowed(Bounds::centered(None, default, cx))
}

/// Records the window's bounds under `key` whenever they change.
pub fn track<V: 'static>(key: &'static str, window: &mut Window, cx: &mut Context<V>) {
    record(key, window);
    cx.observe_window_bounds(window, move |_, window, _| record(key, window)).detach();
}

fn record(key: &str, window: &Window) {
    let (b, maximized, fullscreen) = match window.window_bounds() {
        WindowBounds::Windowed(b) => (b, false, false),
        WindowBounds::Maximized(b) => (b, true, false),
        WindowBounds::Fullscreen(b) => (b, false, true),
    };
    let st = WinState {
        x: f32::from(b.origin.x).round() as i32,
        y: f32::from(b.origin.y).round() as i32,
        width: f32::from(b.size.width).round() as i32,
        height: f32::from(b.size.height).round() as i32,
        maximized,
        fullscreen,
    };
    // A minimized window parks far off screen; keep where it was.
    if st.width <= 0 || st.height <= 0 || st.x <= -30000 || st.y <= -30000 {
        return;
    }
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        if s.states.get(key) != Some(&st) {
            s.states.insert(key.to_string(), st);
            s.dirty = true;
        }
    });
}

/// Writes the states if any changed.
pub fn flush() {
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(file) = s.file.clone().filter(|_| s.dirty) else { return };
        match serde_json::to_string_pretty(&s.states) {
            Ok(json) => {
                if let Err(e) = std::fs::write(&file, json) {
                    eprintln!("window state: {e}");
                }
                s.dirty = false;
            }
            Err(e) => eprintln!("window state: {e}"),
        }
    });
}
