//! Corvi: local-first Markdown notes on Native Shell. `nsh.json` `"root"`
//! names [`App`].

mod actions;
mod commands;
mod editor_pane;
mod overlays;
mod pages;
mod rich;
#[doc(hidden)]
pub mod sample;
mod shell;
mod store;
mod ui;
mod views_ui;

use nsh_base::{Theme, theme};
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

use crate::store::Store;

#[native_module("corvi/native")]
fn native(registry: &mut Registry) {
    registry.assets(assets!());
    registry.register::<App>();
}

/// The root: one window on the desktops, the app's screen elsewhere.
#[component]
pub fn App() -> impl IntoElement {
    // The theme ships in the binary, so `cargo run` and tests draw the same.
    if let Ok(t) = Theme::from_json(include_str!("../theme.json")) {
        set_tokens(t.into_tokens());
    }
    let store = Store::new();
    provide_context(store);
    // The chosen appearance, on every screen.
    effect(move || {
        set_color_scheme(
            match store.settings.with(|s| s.appearance.clone()).as_str() {
                "light" => nsh_core::platform::Appearance::Light,
                "dark" => nsh_core::platform::Appearance::Dark,
                _ => nsh_core::platform::Appearance::System,
            },
        )
    });
    if let Some(root) = Store::last_vault() {
        store.open_vault(root);
    }
    store.watch_reminders();
    store.watch_links();
    let content = move || {
        view()
            .flex_1()
            .bg(move || theme().background)
            .text_color(move || theme().foreground)
            .child(
                when(move || store.vault_name.with(Option::is_some), shell::shell)
                    .otherwise(pages::welcome),
            )
            .child(shell::notice_bar())
            .child(overlays::link_confirm())
    };
    app_window().id("main").title("Corvi").content(content)
}
