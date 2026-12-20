//! The about page (about.go) and the label/value fact rows it shares with
//! the detail page.

use gpui::prelude::*;
use gpui::*;

use super::MainView;
use super::kit::*;
use crate::core::catalog;

impl MainView {
    pub(super) fn about_page(&self) -> AnyElement {
        let p = &self.pal;
        div()
            .w_full()
            .max_w(px(620.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(tracked("The home of the Go Things suite", 21., 720., p.text, -0.4))
                    .child(
                        para(
                            "Go Hub reads the app list from this project's latest GitHub release, downloads only the setup you choose, opens it when you want it, and removes it again. No account or store service is involved.",
                            12.5,
                            p.muted,
                            0,
                        )
                        .line_height(relative(1.6)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .mt(px(2.))
                    .child(self.fact("Version", catalog::VERSION))
                    .child(self.fact("Platform", "Windows 10 and 11, 64-bit"))
                    .child(self.fact("Installs to", r"%LOCALAPPDATA%\Programs, for your user only"))
                    .child(self.fact("Catalog", "catalog.json in the latest GitHub release"))
                    .child(self.fact("Network", "Reads the catalog and downloads only the setup you install.")),
            )
            .child(label("Built with Rust and GPUI. The previews are screenshots of the built apps.", 10.5, 400., p.muted).mt(px(2.)))
            .into_any_element()
    }

    /// A muted label in a fixed column beside its value.
    pub(super) fn fact(&self, name: &str, value: &str) -> Div {
        let p = &self.pal;
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(16.))
            .child(label_trunc(name.to_string(), 11., 600., p.muted).w(px(104.)).flex_none())
            .child(para(value.to_string(), 12., p.text, 2).flex_1().min_w_0())
    }
}
