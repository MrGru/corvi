//! The toolbar over what is selected in the WYSIWYG note: what the blocks
//! turn into, the marks of the text, its link; in a table, the cells' colors.

use std::{sync::Arc, time::Duration};

use nsh_base::{
    menu, popover,
    rich_editor::{
        commands::toggle_mark,
        view::{EditorSession, SessionEventKind},
    },
    theme,
};
use nsh_core::prelude::*;

use crate::{
    editor_pane::block_icon,
    lang::tr,
    rich, spoiler,
    store::{Overlay, store},
    table_ui::{self, colors, put},
    tables::{self, INK, TINT},
    ui::{self, Size, Variant},
    views_ui::{icon_item, popup, popup_look},
};

/// How long a selection rests before the bar comes: not under a drag.
const SETTLE: Duration = Duration::from_millis(180);

/// By when a popup that opened is in its panel (no event says so).
const PANEL: Duration = Duration::from_millis(50);

/// Over what the bar is.
#[derive(Clone, Copy, PartialEq)]
enum Over {
    Nothing,
    Text,
    Table,
}

fn over(s: &EditorSession) -> Over {
    let state = s.state();
    let sel = state.selection();
    if !s.is_editable() || sel.empty() || sel.as_node().is_some() {
        Over::Nothing
    } else if tables::selection(s).is_none() {
        Over::Text
    } else if tables::has_picked(s) {
        Over::Table
    } else {
        // A whole row or column has its own menu.
        Over::Nothing
    }
}

pub fn bar(session: &EditorSession, tables: &table_ui::Controls) -> impl IntoElement {
    let store = store();
    let rev = signal(0_u32);
    let shown = signal(Over::Nothing);
    let sub = session.on(
        SessionEventKind::Transaction,
        Arc::new(move |_| rev.update(|n| *n += 1)),
    );
    let off = session.clone();
    cleanup(move || off.off(sub));
    let listen = session.clone();
    effect(move || {
        let now = rev.get();
        let to = over(&listen);
        // Gone at once; there once the selection rests.
        if to == Over::Nothing || shown.get_untracked() != Over::Nothing {
            put(shown, to);
            return;
        }
        let listen = listen.clone();
        spawn(async move {
            timer(SETTLE).await;
            if rev.get_untracked() == now {
                put(shown, over(&listen));
            }
        });
    });
    let (session, tables) = (session.clone(), tables.clone());
    // Under a dialog it would lie over it.
    let place = computed(move || {
        if tables.menu_open() || store.overlay.get() != Overlay::None {
            Over::Nothing
        } else {
            shown.get()
        }
    });
    when(
        move || place.get() != Over::Nothing,
        move || {
            let s = &session;
            let (cells, blocks) = (s.clone(), s.clone());
            let (lit, clear) = (s.clone(), s.clone());
            let (is_lit, linked) = (stored(s.clone()), stored(s.clone()));
            let is_lit = move || {
                rev.get();
                is_lit.with(|s| rich::is_highlighted(s))
            };
            let has_link = move || {
                rev.get();
                linked.with(|s| rich::selected_link(&s.state()).is_some())
            };
            ui::popup_surface()
                .flex_row()
                .items_center()
                .gap_0p5()
                .p_1()
                .role(AccessibilityRole::Toolbar)
                .label(tr("Định dạng chữ đã chọn"))
                .bind_motion(&motion().entering(ui::motion::popup_enter()))
                .child(when(
                    move || place.get() == Over::Table,
                    move || cell_colors(&cells, rev),
                ))
                .child(when(
                    move || place.get() == Over::Text,
                    move || turn_menu(&blocks, rev),
                ))
                .child(mark(s, rev, ui::Icon::Bold, tr("Đậm"), "bold"))
                .child(mark(s, rev, ui::Icon::Italic, tr("Nghiêng"), "italic"))
                .child(mark(s, rev, ui::Icon::Strike, tr("Gạch ngang"), "strike"))
                .child(mark(
                    s,
                    rev,
                    ui::Icon::Spoiler,
                    tr("Che chữ (spoiler)"),
                    spoiler::NAME,
                ))
                .child(mark(s, rev, ui::Icon::Code, tr("Code"), "code"))
                .child(
                    lights(
                        tool(ui::Icon::Highlight, tr("Tô sáng"), move || {
                            rich::toggle_highlight(&lit)
                        }),
                        is_lit,
                    )
                    .disabled(has_link),
                )
                .child(link_button(s, has_link))
                .child(tool(
                    ui::Icon::Unformat,
                    tr("Bỏ định dạng"),
                    move || rich::clear_marks(&clear),
                ))
        },
    )
}

/// An icon button of the bar. None of its buttons takes the keyboard: macOS
/// gives the focus to the first view of a panel that can have it as the panel
/// shows, and typing over the selection must go on. The keyboard has the
/// marks' own shortcuts, and `/` for blocks.
fn tool(glyph: ui::Icon, label: &'static str, run: impl Fn() + 'static) -> nsh_base::ButtonElement {
    ui::icon_btn(glyph, label, run).focusable(false)
}

/// `button` in the accent while `on`.
fn lights(
    button: nsh_base::ButtonElement,
    on: impl Fn() -> bool + Copy + 'static,
) -> nsh_base::ButtonElement {
    button.selected(on).style_with(move |st| {
        if on() {
            st.text_color(theme().primary)
        } else {
            st
        }
    })
}

/// Puts the mark `name` on the selection, or takes it off.
fn mark(
    s: &EditorSession,
    rev: Signal<u32>,
    glyph: ui::Icon,
    label: &'static str,
    name: &'static str,
) -> impl IntoElement + use<> {
    let (run, on) = (s.clone(), stored(s.clone()));
    lights(
        tool(glyph, label, move || {
            if let Some(ty) = run.state().schema().mark_type(name) {
                run.run(&toggle_mark(ty, None, true));
                run.focus();
            }
        }),
        move || {
            rev.get();
            on.with(|s| s.is_active(Some(name), None))
        },
    )
}

/// Built again as the selection's colors change: a drag starts the bar at
/// its first cell.
fn cell_colors(s: &EditorSession, rev: Signal<u32>) -> impl IntoElement + use<> {
    let (of, painted) = (stored(s.clone()), s.clone());
    let paints = computed(move || {
        rev.get();
        of.with(|s| vec![[INK, TINT].map(|key| tables::paint_of(s, key))])
    });
    popup(menu())
        .trigger(tool(ui::Icon::Paint, tr("Màu ô"), || {}))
        .child(each(paints, |p| p.clone(), move |_, _| colors(&painted)))
}

/// What the selected blocks are, and the menu of what they turn into.
fn turn_menu(s: &EditorSession, rev: Signal<u32>) -> impl IntoElement + use<> {
    let of = stored(s.clone());
    let kinds = computed(move || {
        rev.get();
        of.with(|s| rich::selected_kinds(&s.state()))
    });
    // One kind goes by its name; several, or one the menu lacks, do not.
    let name = move || {
        let kinds = kinds.get();
        let now = rich::turns_into().find(|(b, _)| kinds == [*b]);
        SharedString::from(now.map_or(tr("Chuyển thành"), |(_, label)| label))
    };
    let s = s.clone();
    // A table in the selection: nothing it turns into as a whole.
    when(
        move || !kinds.with(Vec::is_empty),
        move || {
            let s = s.clone();
            view()
                .flex_row()
                .items_center()
                .child(
                    popup(menu())
                        .trigger(
                            ui::btn(name, Variant::Ghost, Size::Sm, || {})
                                .focusable(false)
                                .accessibility_label(move || {
                                    Some(SharedString::from(format!(
                                        "{}: {}",
                                        tr("Chuyển thành"),
                                        name()
                                    )))
                                })
                                .child(
                                    ui::icon(ui::Icon::Down)
                                        .size(px(14.0))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(view().children(rich::turns_into().map(move |(b, label)| {
                            let s = s.clone();
                            icon_item(
                                block_icon(b),
                                label,
                                None,
                                move || kinds.with(|k| *k == [b]),
                                move || rich::turn_into(&s, b),
                            )
                            .into_element()
                        }))),
                )
                .child(
                    view()
                        .w(px(1.0))
                        .h(px(18.0))
                        .mx_1()
                        .bg(move || theme().border)
                        .accessible(false),
                )
        },
    )
}

/// The link of the selection: an address or a note to type, Enter links.
fn link_button<L: Fn() -> bool + Copy + 'static>(
    s: &EditorSession,
    linked: L,
) -> impl IntoElement + use<L> {
    let open = signal(false);
    let typed = signal(String::new());
    let shown = signal(false);
    let (read, apply, remove) = (s.clone(), s.clone(), s.clone());
    let m = popover()
        .open(move || Some(open.get()))
        // The field comes once the popup is in its panel: macOS gives a field
        // that comes with it the focus of the panel, not the keyboard, and
        // NSH then takes it for focused already. What is typed would replace
        // the selected text.
        .on_open(move || {
            spawn(async move {
                timer(PANEL).await;
                shown.set(true);
            });
        })
        .on_open_change(move |e: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(to, _) = e {
                if *to {
                    let now = rich::selected_link(&read.state());
                    shown.set(false);
                    typed.set(now.map(|h| rich::link_typed(&h)).unwrap_or_default());
                }
                open.set(*to);
            }
        })
        .trigger(lights(tool(ui::Icon::Link, tr("Gắn link"), || {}), linked));
    popup_look!(m.offset(px(8.0))).child(view().min_w(px(260.0)).min_h_8().child(when(
        move || open.get() && shown.get(),
        move || {
            let (apply, remove) = (apply.clone(), remove.clone());
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    ui::field(tr("Địa chỉ web hoặc tên note"), typed)
                        .w(px(260.0))
                        .test_id("link-field")
                        .auto_focus(true)
                        .on_submit(move |_: &str| {
                            if let Some(href) = rich::link_href(&typed.get_untracked()) {
                                open.set(false);
                                rich::set_link(&apply, Some(&href));
                            }
                        }),
                )
                .children(untracked(linked).then(|| {
                    ui::icon_btn(ui::Icon::Trash, tr("Bỏ link"), move || {
                        open.set(false);
                        rich::set_link(&remove, None);
                    })
                    .into_element()
                }))
        },
    )))
}
