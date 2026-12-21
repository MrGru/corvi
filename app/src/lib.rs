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
    app_window()
        .id("main")
        .title("Corvi")
        .content(move || content(store))
}

/// A window's page: the vault's shell, or the welcome page without one.
fn content(store: Store) -> impl IntoElement {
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
}

/// Opens the vault at `root` in a window of its own, with its own tabs,
/// history and session (desktops). A vault open already comes to the front.
pub(crate) fn open_vault_window(root: std::path::PathBuf) {
    use nsh_core::element::desktop::open_window;
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Kho".into());
    let id = format!(
        "vault-{:016x}",
        corvi_core::text::fnv64(root.to_string_lossy().as_bytes())
    );
    open_window(
        app_window()
            .id(id)
            .title(format!("Corvi — {name}"))
            .content(move || {
                let store = Store::new();
                provide_context(store);
                store.open_vault(root.clone());
                content(store)
            }),
    );
}

/// Shows the note `path` in a window of its own, beside the main one: the
/// same pane as the second pane (desktops).
pub(crate) fn open_note_window(store: Store, path: String) {
    use nsh_core::element::desktop::open_window;
    let title = store
        .notes
        .with_untracked(|n| n.iter().find(|r| r.path == path).map(|r| r.title.clone()))
        .unwrap_or_else(|| path.clone());
    let id = format!("note-{:016x}", corvi_core::text::fnv64(path.as_bytes()));
    if !is_desktop() {
        store.side.set(Some(path));
        return;
    }
    open_window(app_window().id(id).title(title).content(move || {
        provide_context(store);
        let which = signal(Some(path.clone()));
        view()
            .flex_1()
            .bg(move || theme().background)
            .text_color(move || theme().foreground)
            .child(editor_pane::note_view(which))
    }));
}
