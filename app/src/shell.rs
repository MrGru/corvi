//! The frame around a vault: sidebar, the main area and the inspector on
//! wide windows; one page at a time with a back button on narrow ones.

use crate::lang::tr;
use std::time::Duration;

use nsh_base::theme;
use nsh_core::{platform::SizeClass, prelude::*};

use crate::{
    commands, editor_pane, overlays, pages,
    store::{Main, Overlay, store},
    ui::{self, Size, Variant},
    updates::Stage,
};

pub fn shell() -> impl IntoElement {
    let store = store();
    commands::install_menu(store);
    commands::bind_keys(store);
    commands::register(store);
    // The menu bar follows the window in front (each vault window has its store).
    commands::set_active(store);
    nsh_core::element::desktop::current_window().on_focus_change(move |focused| {
        if focused {
            commands::set_active(store);
        }
    });
    // Changes made outside Corvi (sync tools, other editors) show up within 10 s.
    // ponytail: polling, not a file watcher; add `notify` if 10 s feels slow.
    let busy = stored(false);
    set_interval(Duration::from_secs(10), move || {
        if busy.get() {
            return;
        }
        busy.replace(true);
        spawn(async move {
            store.reconcile().await;
            busy.replace(false);
        });
    });
    // The tabs, the panes and the carets for next time.
    effect(move || {
        store.tabs.with(|_| ());
        store.temp.with(|_| ());
        store.loaded.with(|_| ());
        store.main.with(|_| ());
        store.side.with(|_| ());
        store.side_below.get();
        store.sidebar_open.get();
        store.inspector_open.get();
        store.source.get();
        store.collapsed.with(|_| ());
        store.session_changed();
    });
    let narrow = move || horizontal_size_class() == SizeClass::Compact;
    view()
        .flex_1()
        .child(when(narrow, narrow_layout).otherwise(wide_layout))
        .child(overlays::overlays())
}

fn wide_layout() -> impl IntoElement {
    let store = store();
    let show_inspector = move || {
        store.inspector_open.get()
            && window().width.0 >= 980.0
            && store.main.with(|m| *m == Main::Note)
            && store.loaded.with(Option::is_some)
    };
    view()
        .flex_1()
        .flex_row()
        .child(when(
            move || store.sidebar_open.get(),
            || {
                sidebar()
                    .w(px(240.0))
                    .border_r_1()
                    .border_color(move || theme().border)
            },
        ))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .style_with(move |s| {
                    if store.side_below.get() {
                        s
                    } else {
                        s.flex_row()
                    }
                })
                .child(view().flex_1().min_w(px(0.0)).child(main_area()))
                .child(when(
                    move || {
                        store.side.with(Option::is_some) && store.main.with(|m| *m == Main::Note)
                    },
                    move || {
                        editor_pane::side_pane()
                            .border_color(move || theme().border)
                            .style_with(move |s| {
                                if store.side_below.get() {
                                    s.border_t_1()
                                } else {
                                    s.border_l_1()
                                }
                            })
                    },
                )),
        )
        .child(when(show_inspector, || {
            editor_pane::inspector()
                .w(px(272.0))
                .border_l_1()
                .border_color(move || theme().border)
        }))
}

fn narrow_layout() -> impl IntoElement {
    let store = store();
    // The list, or one page over it with a way back.
    let on_page = move || store.main.with(|m| *m != Main::Note) || store.show_editor.get();
    view().flex_1().p_safe_area().child(
        when(on_page, move || {
            view()
                .flex_1()
                .child(ui::top_bar(
                    view()
                        .flex_1()
                        .flex_row()
                        .items_center()
                        .child(ui::btn(
                            tr("‹ Danh sách"),
                            Variant::Ghost,
                            Size::Md,
                            move || {
                                store.show_editor.set(false);
                                store.main.set(Main::Note);
                            },
                        ))
                        .child(view().flex_1())
                        .child(ui::icon_btn(ui::Icon::More, tr("Lệnh"), move || {
                            store.overlay.set(Overlay::Palette)
                        })),
                ))
                .child(main_area())
        })
        .otherwise(|| sidebar().flex_1()),
    )
}

fn main_area() -> impl IntoElement {
    let store = store();
    view()
        .flex_1()
        .bg(move || theme().background)
        .child(when(is_desktop(), editor_pane::tabs))
        .child(dynamic(move || match store.main.get() {
            Main::Note => editor_pane::pane().into_element(),
            Main::Tasks => pages::tasks().into_element(),
            Main::Unresolved => pages::unresolved().into_element(),
            Main::Properties => pages::properties().into_element(),
            Main::View(file) => crate::views_ui::view_page(file).into_element(),
        }))
}

/// One row of the note tree.
#[derive(Clone, PartialEq, Default)]
struct TreeRow {
    key: String,
    depth: usize,
    label: String,
    folder: bool,
    /// The folder this row opens and shuts: its own, or the one that holds
    /// a note's subpages.
    dir: Option<String>,
}

fn tree_rows(
    notes: &[corvi_core::index::NoteRow],
    folders: &[String],
    collapsed: &std::collections::BTreeSet<String>,
) -> Vec<TreeRow> {
    use std::collections::{BTreeSet, HashMap};
    // Every folder, the listed ones and those the notes are in.
    let mut dirs: BTreeSet<&str> = folders.iter().map(String::as_str).collect();
    for path in folders.iter().chain(notes.iter().map(|n| &n.path)) {
        let mut p = path.as_str();
        while let Some((dir, _)) = p.rsplit_once('/') {
            if !dirs.insert(dir) {
                break;
            }
            p = dir;
        }
    }
    let by_stem: HashMap<&str, &corvi_core::index::NoteRow> = notes
        .iter()
        .filter_map(|n| n.path.strip_suffix(".md").map(|s| (s, n)))
        .collect();
    let mut entries: Vec<(String, &str, Option<&corvi_core::index::NoteRow>)> = dirs
        .iter()
        .map(|d| (corvi_core::text::fold(&format!("{d}/")), *d, None))
        .chain(notes.iter().filter_map(|n| {
            // A note with a folder of its name shows as that folder's row.
            let stem = n.path.strip_suffix(".md").unwrap_or(&n.path);
            (!dirs.contains(stem)).then(|| (corvi_core::text::fold(&n.path), stem, Some(n)))
        }))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let hidden = |path: &str| {
        !collapsed.is_empty()
            && path
                .match_indices('/')
                .any(|(i, _)| collapsed.contains(&path[..i]))
    };
    entries
        .into_iter()
        .filter(|(_, path, _)| !hidden(path))
        .map(|(_, path, note)| {
            let dir = note.is_none().then(|| path.to_owned());
            let note = note.or_else(|| by_stem.get(path).copied());
            TreeRow {
                key: note.map_or_else(|| path.to_owned(), |n| n.path.clone()),
                depth: path.matches('/').count(),
                label: note.map_or_else(
                    || path.rsplit('/').next().unwrap_or(path).to_owned(),
                    label_of,
                ),
                folder: note.is_none(),
                dir,
            }
        })
        .collect()
}

fn label_of(n: &corvi_core::index::NoteRow) -> String {
    match &n.icon {
        Some(i) => format!("{i} {}", n.title),
        None => n.title.clone(),
    }
}

/// The sidebar: search on top and the vault and settings below stay put,
/// the favorites, the collections and the notes scroll between them.
pub fn sidebar() -> View {
    let store = store();
    let rows = computed(move || {
        store.collapsed.with(|c| {
            store
                .folders
                .with(|f| store.notes.with(|n| tree_rows(n, f, c)))
        })
    });
    // One highlighted destination: a page while it shows, a note only while
    // the note pane does.
    let on_note = move |path: &str| {
        store.main.with(|m| *m == Main::Note)
            && store
                .loaded
                .with(|l| l.as_ref().is_some_and(|l| l.path == path))
    };
    let top = view()
        .child(ui::top_bar(view().flex_1().flex_row().justify_end().child(
            when(is_desktop(), move || {
                ui::icon_btn(ui::Icon::Sidebar, tr("Ẩn thanh bên"), move || {
                    store.sidebar_open.set(false)
                })
            }),
        )))
        .child(
            view().px_2().pb_1().child(
                ui::nav_row(
                    ui::Icon::Search,
                    tr("Tìm kiếm"),
                    || false,
                    move || commands::run(store, "search"),
                )
                .child(when(is_desktop(), move || {
                    dynamic(move || {
                        store.keys_rev.get();
                        commands::keys_of("search").map(|k| ui::kbd(&k).into_element())
                    })
                })),
            ),
        );
    let header = view()
        .px_2()
        .child(when(
            move || store.favorites.with(|f| !f.is_empty()),
            favorites,
        ))
        .child(when(
            move || store.views.with(|v| !v.is_empty()),
            move || {
                view().child(ui::section(tr("Bộ sưu tập"))).child(each(
                    move || store.views.get(),
                    |(file, _)| file.clone(),
                    |v, _| view_row(v),
                ))
            },
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .pt_3()
                .pb_0p5()
                .child(ui::section(tr("Ghi chú")).flex_1().pt_0().pb_0())
                .child(ui::icon_btn(
                    ui::Icon::FolderPlus,
                    tr("Thư mục mới"),
                    move || commands::run(store, "new-folder"),
                ))
                .child(ui::icon_btn(ui::Icon::Plus, tr("Note mới"), move || {
                    commands::run(store, "new-note")
                })),
        );

    let tree = list(
        move || rows.with(Vec::len),
        move |at| {
            let row =
                computed(move || rows.with(|r| r.get(at.index()).cloned().unwrap_or_default()));
            tree_row(row, on_note)
        },
    )
    .keys(move || rows.with(|r| r.iter().map(|r| r.key.clone()).collect::<Vec<_>>()))
    .estimated_item_size(px(ROW))
    .header(header)
    .empty(ui::muted(tr("Chưa có note nào.")).px_4().py_2())
    .flex_1();

    let footer = view()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py_1p5()
        .border_t_1()
        .border_color(move || theme().sidebar_border)
        .child(vault_menu())
        .child(when(
            move || store.updates.stage().is_some(),
            move || {
                let label = move || SharedString::from(store.updates.label());
                let ready = computed(move || store.updates.stage() == Some(Stage::Ready));
                let button = move |glyph| {
                    ui::icon_btn(glyph, "", move || store.updates.press(store))
                        .test_id("update")
                        .accessibility_label(move || Some(label()))
                        .tooltip(ui::tip(label))
                        // New here: in the primary color, unlike its neighbours.
                        .text_color(move || theme().primary)
                        .disabled(move || {
                            matches!(store.updates.stage(), Some(Stage::Downloading(_)))
                        })
                };
                // Downloaded, it asks for something else: a restart.
                when(move || ready.get(), move || button(ui::Icon::Restart))
                    .otherwise(move || button(ui::Icon::Update))
            },
        ))
        .child(ui::icon_btn(
            ui::Icon::Settings,
            tr("Cài đặt"),
            move || commands::run(store, "settings"),
        ));
    // Over the footer, not in it: the footer never moves.
    let downloading = when(
        move || matches!(store.updates.stage(), Some(Stage::Downloading(_))),
        move || {
            ui::muted(move || store.updates.label())
                .number_of_lines(1)
                .tabular_nums()
                .px_4()
                .py_1()
        },
    );
    let indexing = when(
        move || store.indexing.with(Option::is_some),
        move || {
            ui::muted(move || match store.indexing.get() {
                Some((d, t)) if t > 0 => tf!("Đang lập chỉ mục {d}/{t}…", d = d, t = t),
                _ => tr("Đang lập chỉ mục…").to_owned(),
            })
            .number_of_lines(1)
            .tabular_nums()
            .px_4()
            .py_1()
            .accessibility_live_region(|| nsh_core::LiveRegion::Polite)
        },
    );

    view()
        .bg(move || theme().sidebar)
        .text_color(move || theme().sidebar_foreground)
        .child(top)
        .child(tree)
        .child(indexing)
        .child(downloading)
        .child(footer)
}

/// A saved view in the sidebar; its menu renames and deletes it.
fn view_row(
    v: ReadSignal<(String, Result<corvi_core::views::ViewDef, String>)>,
) -> impl IntoElement {
    use crate::views_ui::{icon_item, popup_look};
    let store = store();
    let file = move || v.with(|(f, _)| f.clone());
    let readable = move || v.with(|(_, d)| d.is_ok());
    let label = move || {
        v.with(|(f, d)| match d {
            Ok(d) => SharedString::from(d.name.clone()),
            Err(_) => tf!("{f} (lỗi)", f = f).into(),
        })
    };
    let glyph = v.with_untracked(|(_, d)| match d {
        Ok(d) => crate::views_ui::layout_icon(d.layout),
        Err(_) => ui::Icon::Warning,
    });
    popup_look!(nsh_base::context_menu())
        .trigger(ui::nav_row(
            glyph,
            label,
            move || store.main.with(|m| *m == Main::View(file())),
            move || store.show_page(Main::View(file())),
        ))
        .child(when(readable, move || {
            icon_item(
                ui::Icon::Text,
                tr("Đổi tên…"),
                None,
                || false,
                move || {
                    store.subject.set(file());
                    store.overlay.set(Overlay::RenameView);
                },
            )
        }))
        .child(icon_item(
            ui::Icon::Trash,
            tr("Chuyển vào thùng rác"),
            None,
            || false,
            move || store.trash_view(file()),
        ))
}

/// A tree row's height and its indent per level.
const ROW: f32 = 26.0;
const INDENT: f32 = 12.0;

/// A folder or a note of the tree. A folder opens and shuts; its `+` and its
/// menu make notes and folders inside it.
fn tree_row(
    row: Memo<TreeRow>,
    on_note: impl Fn(&str) -> bool + Copy + 'static,
) -> impl IntoElement {
    use crate::views_ui::{icon_item, menu_rule, popup_look};
    let store = store();
    let key = move || row.with(|r| r.key.clone());
    let is_folder = move || row.with(|r| r.folder);
    let dir = move || row.with(|r| r.dir.clone());
    let open = move || dir().is_some_and(|d| !store.collapsed.with(|c| c.contains(&d)));
    let toggle = move || {
        if let Some(d) = dir() {
            store.collapsed.update(|c| {
                if !c.remove(&d) {
                    c.insert(d);
                }
            });
        }
    };
    // Where "new" makes things: in the folder, or among the note's subpages.
    let inside = move || {
        let k = key();
        dir().unwrap_or_else(|| k.trim_end_matches(".md").to_owned())
    };
    let selected = move || !is_folder() && on_note(&key());
    let label = move || {
        let k = key();
        SharedString::from(match store.typed_title(&k) {
            Some(t) if !is_folder() => t,
            _ => row.with(|r| r.label.clone()),
        })
    };
    let slot = move || {
        view()
            .size(px(16.0))
            .items_center()
            .justify_center()
            .child(dynamic(move || {
                let (d, note) = row.with(|r| (r.dir.is_some(), !r.folder));
                if !d {
                    return ui::icon(ui::Icon::File).size(px(15.0)).into_element();
                }
                let chevron = ui::icon(if open() {
                    ui::Icon::Down
                } else {
                    ui::Icon::Chevron
                })
                .size(px(14.0));
                if note {
                    // The row opens the note; its chevron, the subpages.
                    ui::icon_btn(
                        if open() {
                            ui::Icon::Down
                        } else {
                            ui::Icon::Chevron
                        },
                        tr("Trang con"),
                        toggle,
                    )
                    .size(px(16.0))
                    .into_element()
                } else {
                    chevron.into_element()
                }
            }))
    };
    let line = view()
        .group()
        .flex_row()
        .items_center()
        .mx_2()
        .child(
            ui::row(selected, move || {
                if is_folder() {
                    toggle();
                } else {
                    store.open_pressed(key());
                }
            })
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(ROW))
            .gap_1p5()
            .px_1p5()
            .accessibility_label(move || Some(label()))
            .style_with(move |s| s.pl(px(6.0 + row.with(|r| r.depth) as f32 * INDENT)))
            .child(
                view()
                    .text_color(move || theme().muted_foreground)
                    .child(slot()),
            )
            .child(ui::row_label(label).style_with(move |s| {
                if is_folder() || selected() {
                    s.font_weight(FontWeight::MEDIUM)
                } else {
                    s
                }
            })),
        )
        .child(when(
            move || is_folder() && is_desktop(),
            move || {
                view()
                    .absolute()
                    .right(px(2.0))
                    .opacity(0.0)
                    .group_hover(|s| s.opacity(1.0))
                    .focus_within(|s| s.opacity(1.0))
                    .transition_opacity()
                    .duration(ui::motion::INSTANT)
                    .child(
                        ui::icon_btn(
                            ui::Icon::Plus,
                            tr("Note mới trong thư mục"),
                            move || store.new_note(inside()),
                        )
                        .size(px(22.0))
                        .bg(move || theme().accent),
                    )
            },
        ));
    popup_look!(nsh_base::context_menu())
        .trigger(note_preview(line, move || (!is_folder()).then(key)))
        .child(when(
            move || !is_folder(),
            move || {
                view()
                    .child(icon_item(
                        ui::Icon::Panel,
                        tr("Mở ở pane bên"),
                        None,
                        || false,
                        move || store.side.set(Some(key())),
                    ))
                    .child(icon_item(
                        ui::Icon::External,
                        tr("Mở trong cửa sổ mới"),
                        None,
                        || false,
                        move || crate::open_note_window(store, key()),
                    ))
            },
        ))
        .child(icon_item(
            ui::Icon::Plus,
            move || {
                SharedString::from(if is_folder() {
                    tr("Note mới ở đây")
                } else {
                    tr("Trang con mới")
                })
            },
            None,
            || false,
            move || store.new_note(inside()),
        ))
        .child(when(
            move || !is_folder(),
            move || {
                view()
                    .child(menu_rule())
                    .child(editor_pane::note_items(key))
            },
        ))
        .child(when(is_folder, move || {
            view()
                .child(icon_item(
                    ui::Icon::FolderPlus,
                    tr("Thư mục con mới…"),
                    None,
                    || false,
                    move || {
                        store.subject.set(inside());
                        store.overlay.set(Overlay::NewFolder);
                    },
                ))
                .child(icon_item(
                    ui::Icon::Star,
                    tr("Thêm/bỏ yêu thích"),
                    None,
                    || false,
                    move || store.toggle_bookmark(format!("{}/", inside())),
                ))
                .child(menu_rule())
                .child(icon_item(
                    ui::Icon::Text,
                    tr("Đổi tên…"),
                    None,
                    || false,
                    move || {
                        store.subject.set(inside());
                        store.overlay.set(Overlay::RenameFolder);
                    },
                ))
                .child(icon_item(
                    ui::Icon::Trash,
                    tr("Chuyển vào thùng rác"),
                    None,
                    || false,
                    move || store.trash(inside()),
                ))
        }))
}

/// The starred notes, headings, folders and searches.
fn favorites() -> impl IntoElement {
    let store = store();
    view().child(ui::section(tr("Yêu thích"))).child(each(
        move || store.favorites.get(),
        |p| p.clone(),
        move |p, _| {
            let title = move || {
                let item = p.get();
                if let Some(q) = item.strip_prefix('?') {
                    return SharedString::from(q.to_owned());
                }
                if let Some(f) = item.strip_suffix('/') {
                    return SharedString::from(f.replace('/', " › "));
                }
                let (path, anchor) = item.split_once('#').unwrap_or((&item, ""));
                let name = store.title_of(path).unwrap_or_else(|| path.to_owned());
                SharedString::from(if anchor.is_empty() {
                    name
                } else {
                    format!("{name} › {anchor}")
                })
            };
            let item = p.get_untracked();
            let glyph = if item.starts_with('?') {
                ui::Icon::Search
            } else if item.ends_with('/') {
                ui::Icon::Folder
            } else if item.contains('#') {
                ui::Icon::Link
            } else {
                ui::Icon::Star
            };
            ui::nav_row(
                glyph,
                title,
                move || {
                    store.main.with(|m| *m == Main::Note)
                        && store
                            .loaded
                            .with(|l| l.as_ref().is_some_and(|l| p.with(|p| *p == l.path)))
                },
                move || {
                    let item = p.get();
                    // A starred note answers as its row in the tree does.
                    if item.starts_with('?') || item.ends_with('/') || item.contains('#') {
                        store.open_bookmark(item);
                    } else {
                        store.open_pressed(item);
                    }
                },
            )
        },
    ))
}

/// The vault this window shows, and the way to others.
fn vault_menu() -> impl IntoElement {
    use crate::views_ui::{icon_item, popup};
    let store = store();
    let run = move |id: &'static str| move || commands::run(store, id);
    let off = || false;
    let name = move || SharedString::from(store.vault_name.get().unwrap_or_default());
    popup(nsh_base::menu())
        .trigger(
            ui::row(off, || {})
                .test_id("vault-selector")
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(28.0))
                .tooltip(ui::tip(name))
                .accessibility_label(move || Some(format!("{}: {}", tr("Kho"), name()).into()))
                .child(
                    image(crate::pages::LOGO)
                        .size(px(20.0))
                        .flex_shrink_0()
                        .accessible(false),
                )
                .child(ui::row_label(name).font_weight(FontWeight::MEDIUM))
                .child(
                    ui::icon(ui::Icon::Down)
                        .size(px(16.0))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            text(name)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1)
                .px_2()
                .py_1p5(),
        )
        .child(icon_item(
            ui::Icon::Folder,
            tr("Mở kho khác…"),
            None,
            off,
            run("open-vault"),
        ))
        .child(icon_item(
            ui::Icon::External,
            tr("Mở kho trong cửa sổ mới…"),
            None,
            off,
            run("open-vault-window"),
        ))
        .child(icon_item(
            ui::Icon::Command,
            tr("Bảng lệnh…"),
            commands::keys_of("palette"),
            off,
            run("palette"),
        ))
        .child(icon_item(
            ui::Icon::Trash,
            tr("Thùng rác…"),
            None,
            off,
            run("trash"),
        ))
        .child(icon_item(
            ui::Icon::Close,
            tr("Đóng kho"),
            None,
            off,
            run("close-vault"),
        ))
}

/// The message at the bottom of the window.
pub fn notice_bar() -> impl IntoElement {
    let store = store();
    let enter = || {
        if reduce_motion() {
            MotionSpec::from(MotionPreset::FadeIn)
        } else {
            MotionSpec::new(KeyframeTiming::new(ui::motion::BASE).easing(Easing::EaseOut))
                .values(MotionChannel::Opacity, [0.0, 1.0])
                .values(MotionChannel::TranslateY, [12.0, 0.0])
        }
    };
    when(
        move || store.notice.with(Option::is_some),
        move || {
            let error = move || store.notice.with(|n| n.as_ref().is_some_and(|n| n.error));
            view()
                .absolute()
                .bottom(px(16.0))
                .left(px(0.0))
                .right(px(0.0))
                .items_center()
                .child(
                    ui::popup_surface()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .max_w(px(560.0))
                        .bind_motion(&motion().entering(enter()))
                        .accessibility_live_region(|| nsh_core::LiveRegion::Polite)
                        .child(view().size(px(8.0)).rounded_full().bg(move || {
                            if error() {
                                theme().destructive
                            } else {
                                ui::success()
                            }
                        }))
                        .child(
                            text(move || {
                                store.notice.with(|n| {
                                    n.as_ref().map(|n| n.text.clone()).unwrap_or_default()
                                })
                            })
                            .flex_1()
                            .text_sm(),
                        )
                        .child(ui::icon_btn(
                            ui::Icon::Close,
                            tr("Đóng thông báo"),
                            move || store.notice.set(None),
                        )),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use corvi_core::index::NoteRow;

    #[test]
    fn a_folder_beside_its_note_shows_as_subpages() {
        let n = |p: &str, icon: Option<&str>| NoteRow {
            path: p.into(),
            title: p.rsplit('/').next().unwrap().trim_end_matches(".md").into(),
            icon: icon.map(Into::into),
        };
        let notes = vec![n("A.md", Some("📘")), n("A/b.md", None), n("C/d.md", None)];
        let rows = tree_rows(&notes, &[], &Default::default());
        let got: Vec<_> = rows
            .iter()
            .map(|r| (r.key.as_str(), r.depth, r.folder, r.label.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("A.md", 0, false, "📘 A"),
                ("A/b.md", 1, false, "b"),
                ("C", 0, true, "C"),
                ("C/d.md", 1, false, "d"),
            ]
        );
    }

    #[test]
    fn tree_hides_collapsed_folders() {
        let n = |p: &str| NoteRow {
            path: p.into(),
            title: p.rsplit('/').next().unwrap().trim_end_matches(".md").into(),
            icon: None,
        };
        let notes = vec![n("a.md"), n("P/x.md"), n("P/Q/y.md"), n("Z/z.md")];
        let rows = tree_rows(&notes, &["Empty/In".into()], &Default::default());
        let keys: Vec<_> = rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "a.md", "Empty", "Empty/In", "P", "P/Q", "P/Q/y.md", "P/x.md", "Z", "Z/z.md"
            ]
        );
        let collapsed = ["P".to_owned()].into_iter().collect();
        let keys: Vec<_> = tree_rows(&notes, &[], &collapsed)
            .into_iter()
            .map(|r| r.key)
            .collect();
        assert_eq!(keys, ["a.md", "P", "Z", "Z/z.md"]);
    }
}

/// A hover card of the note at `path()`: its title and first lines.
pub fn note_preview<E: IntoElement + 'static>(
    trigger: E,
    path: impl Fn() -> Option<String> + Copy + 'static,
) -> impl IntoElement {
    let store = store();
    ui::hover_preview(
        trigger,
        move || path().is_some(),
        move || {
            let shown = signal(None::<(String, String)>);
            if let Some(p) = path() {
                store.spawn(async move { shown.set(store.preview(p).await) });
            }
            view()
                .gap_1()
                .child(ui::row_label(move || {
                    SharedString::from(
                        shown.with(|s| s.as_ref().map(|s| s.0.clone()).unwrap_or_default()),
                    )
                }))
                .child(
                    ui::muted(move || {
                        SharedString::from(shown.with(|s| match s {
                            None => "…".to_owned(),
                            Some((_, b)) if b.is_empty() => tr("(note trống)").to_owned(),
                            Some((_, b)) => b.clone(),
                        }))
                    })
                    .number_of_lines(10),
                )
        },
    )
}
