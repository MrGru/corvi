//! Corvi: local-first Markdown notes on Native Shell. `nsh.json` `"root"`
//! names [`App`].

#[macro_use]
mod lang;
mod actions;
mod code_block;
mod commands;
mod editor_pane;
mod format_bar;
mod layout;
mod media;
mod overlays;
mod pages;
mod panes;
mod rich;
#[doc(hidden)]
pub mod sample;
mod settings;
mod shell;
mod spoiler;
mod store;
mod table_ui;
mod tables;
mod ui;
mod updates;
mod views_ui;

use crate::lang::tr;
use nsh_base::theme;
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
    let store = Store::new();
    provide_context(store);
    // The chosen colors. They ship in the binary, so `cargo run` and tests
    // draw the same.
    let chosen = computed(move || store.settings.with(|s| s.theme.clone()));
    effect(move || {
        if let Some(t) = ui::themes::of(&chosen.get()) {
            set_tokens(t.theme.clone().into_tokens());
        }
    });
    // The system's own words (edit menu, dialogs) follow the language too.
    let language = computed(move || store.settings.with(|s| s.language.clone()));
    effect(move || {
        let tag = language.with(|l| nsh_core::platform::Locale::parse(l));
        nsh_core::i18n::set_locale(tag)
    });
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
    store.watch_session();
    store.watch_reminders();
    store.watch_links();
    store.updates.watch(store);
    // Quitting waits for the last words typed.
    use nsh_core::element::desktop::{on_app_quit, on_quit_request, quit, set_quit_mode};
    on_quit_request(move || {
        store.spawn(async move {
            commands::leave_all(store).await;
            quit();
        });
    });
    // Closing the last window quits, on macOS too: with no window left the
    // Dock icon has nothing to show. That close asks for no quit, so the last
    // words are saved as the app goes (`QUIT_TIMEOUT` at most).
    set_quit_mode(nsh_core::desktop::QuitMode::LastWindowClosed);
    on_app_quit(move || commands::leave_all(store));
    app_window()
        .id("main")
        .title("Corvi")
        .attributes(own_title_bar())
        .restore_bounds(true)
        .content(move || content(store))
}

/// The app draws its title bar: the tabs, and the sidebar's head.
fn own_title_bar() -> nsh_core::desktop::WindowAttributes {
    use nsh_core::desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes};
    let mut bar = TitleBarOptions::default();
    bar.style = TitleBarStyle::Hidden;
    bar.height = Some(px(ui::TOP_BAR));
    let mut a = WindowAttributes::default();
    a.title_bar = Some(bar);
    a
}

/// `make`'s element, made afresh when the language changes: labels are read
/// once. The store keeps the note, its words and the caret meanwhile.
fn in_language<E: IntoElement + 'static>(
    store: Store,
    make: impl Fn() -> E + 'static,
) -> impl IntoElement {
    let language = computed(move || store.settings.with(|s| s.language.clone()));
    view().flex_1().child(dynamic(move || {
        language.with(|_| ());
        untracked(|| make().into_element())
    }))
}

/// A window's page: the vault's shell, or the welcome page without one.
fn content(store: Store) -> impl IntoElement {
    let here = nsh_core::element::desktop::current_window();
    here.on_focus_change(move |focused| {
        if focused {
            store.window_focused();
            store.updates.on_focus(store);
        }
    });
    store.window_ref.replace(Some(here));
    cleanup(move || {
        store.window_ref.replace(None);
    });
    in_language(store, move || page(store))
}

fn page(store: Store) -> impl IntoElement {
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
pub(crate) fn open_vault_window(from: Store, root: std::path::PathBuf) {
    use nsh_core::element::desktop::open_window;
    let store = from.another();
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| tr("Kho").into());
    let id = format!(
        "vault-{:016x}",
        corvi_core::text::fnv64(root.to_string_lossy().as_bytes())
    );
    store.window.replace(id.clone());
    store.watch_session();
    open_window(
        app_window()
            .id(id)
            .title(format!("Corvi — {name}"))
            .attributes(own_title_bar())
            .content(move || {
                provide_context(store);
                store.open_vault(root.clone());
                content(store)
            }),
    );
}

/// Where a window of `size` goes that is let go at `at`: its first tab under
/// the pointer, all of it on that screen, clear of its menu bar and dock.
pub(crate) fn window_origin(at: Point<Points>, size: Size<Points>) -> Point<Points> {
    let to = Point::new(at.x - px(140.0), at.y - px(ui::TOP_BAR / 2.0));
    let all = nsh_core::element::desktop::displays();
    let here = all.iter().find(|d| {
        let b = d.bounds;
        (b.origin.x.0..b.origin.x.0 + b.size.width.0).contains(&at.x.0)
            && (b.origin.y.0..b.origin.y.0 + b.size.height.0).contains(&at.y.0)
    });
    let Some(room) = here.or(all.first()).map(|d| d.visible_bounds) else {
        return to;
    };
    let keep = |to: Points, from: Points, all: Points, size: Points| {
        px(to.0.min(from.0 + all.0 - size.0).max(from.0))
    };
    Point::new(
        keep(to.x, room.origin.x, room.size.width, size.width),
        keep(to.y, room.origin.y, room.size.height, size.height),
    )
}

/// Shows the window `pane` is in: the vault's shell again, its sidebar away.
/// At `at` on the screen, where it was the last time, or where the system puts
/// it (desktops).
pub(crate) fn open_pane_window(pane: Store, at: Option<Point<Points>>) {
    use nsh_core::{desktop::WindowPosition, element::desktop::open_window};
    let size = Size::new(px(panes::WINDOW.0), px(panes::WINDOW.1));
    let mut window = app_window()
        .id(pane.window.get())
        .title(move || {
            let pane = pane.at();
            pane.open_path()
                .and_then(|p| pane.title_of(&p))
                .unwrap_or_else(|| "Corvi".into())
        })
        .attributes(own_title_bar())
        .default_size(size)
        .restore_bounds(true);
    if let Some(at) = at {
        window = window.default_position(WindowPosition::At(window_origin(at, size)));
    }
    open_window(
        window
            .on_open_change(move |e| {
                if !e.open {
                    pane.window_closed();
                }
            })
            .content(move || {
                provide_context(pane);
                content(pane)
            }),
    );
}
