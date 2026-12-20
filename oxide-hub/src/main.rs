#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
mod core;
mod icons;
mod state;
#[allow(dead_code)]
mod theme;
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
    core::settings::migrate_legacy_data();
    application().with_assets(Assets).run(|cx: &mut App| {
        gpui_component::init(cx);
        ui::bind_keys(cx);

        // main.go: the window remembers its place (StateKey "main") next to
        // the settings.
        if let Some(dir) = core::settings::data_dir() {
            let _ = std::fs::create_dir_all(&dir);
            ui::winstate::init(dir);
        }
        let mut state = state::State::new(core::settings::load().theme);
        state.startup();

        // MyGo's 1180×760 (min 1020×680) is the outer window; GPUI sizes the
        // client, which is 16×8 smaller on Windows 11.
        let min = size(px(1004.), px(672.));
        let options = WindowOptions {
            window_bounds: Some(ui::winstate::bounds("main", size(px(1164.), px(752.)), min, cx)),
            window_min_size: Some(min),
            titlebar: Some(TitlebarOptions { title: Some("Oxide Hub".into()), appears_transparent: true, ..Default::default() }),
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
