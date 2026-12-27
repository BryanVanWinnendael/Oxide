#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code, unused_imports)]
mod core;
mod connection;
#[allow(dead_code)]
mod editor;
mod icons;
#[allow(dead_code)]
mod state;
#[allow(dead_code)]
mod theme;
#[allow(dead_code)]
mod ui;

use std::borrow::Cow;

use gpui::*;
use gpui_component::Root;
use gpui_platform::application;

/// Serves the app's icons as `icons/<name>.svg`.
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg"));
        Ok(name.and_then(icons::svg).map(|s| Cow::Owned(s.into_bytes())))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

fn main() {
    core::migrate_legacy_data();
    application().with_assets(Assets).run(|cx: &mut App| {
        gpui_component::init(cx);
        ui::bind_keys(cx);

        let store = match core::Store::open() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cannot open the data folder: {e}");
                cx.quit();
                return;
            }
        };
        let missing = !store.file().exists();
        let (data, err) = store.load();
        let fresh = missing || err.is_some();
        if let Some(e) = err {
            eprintln!("starting with default data: {e}");
        }
        ui::winstate::init(store.dir().to_path_buf());
        let mut state = state::State::new(store, data);
        if fresh {
            state.forget_base();
        }
        state.save();

        let min = size(px(960.), px(640.));
        let options = WindowOptions {
            window_bounds: Some(ui::winstate::bounds("main", size(px(1280.), px(820.)), min, cx)),
            window_min_size: Some(min),
            titlebar: Some(TitlebarOptions { title: Some("Oxide Post".into()), appears_transparent: true, ..Default::default() }),
            window_background: WindowBackgroundAppearance::Opaque,
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| {
                ui::winstate::track("main", window, cx);
                ui::MainView::new(state, window, cx)
            });
            view.update(cx, |v, cx| v.focus_root(window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        })
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| {
            ui::winstate::flush();
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
