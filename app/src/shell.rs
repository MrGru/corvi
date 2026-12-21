//! The frame around a vault: sidebar, the main area and the inspector on
//! wide windows; one page at a time with a back button on narrow ones.

use std::time::Duration;

use nsh_base::theme;
use nsh_core::{platform::SizeClass, prelude::*};

use crate::{
    commands, editor_pane, overlays, pages,
    store::{Main, Overlay, store},
    ui::{self, Size, Variant},
};

pub fn shell() -> impl IntoElement {
    let store = store();
    commands::install_menu(store);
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
    // The tabs for next time.
    effect(move || {
        store.tabs.with(|_| ());
        store.loaded.with(|_| ());
        store.save_session();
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
                    .w(px(238.0))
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
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .h(px(48.0))
                        .px_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(ui::btn(
                            "‹ Danh sách",
                            Variant::Ghost,
                            Size::Md,
                            move || {
                                store.show_editor.set(false);
                                store.main.set(Main::Note);
                            },
                        ))
                        .child(view().flex_1())
                        .child(ui::icon_btn(ui::Icon::More, "Lệnh", move || {
                            store.overlay.set(Overlay::Palette)
                        })),
                )
                .child(main_area())
        })
        .otherwise(|| sidebar().flex_1()),
    )
}

fn main_area() -> impl IntoElement {
    let store = store();
    view()
        .flex_1()
        .child(dynamic(move || match store.main.get() {
            Main::Note => editor_pane::pane().into_element(),
            Main::Search => pages::search().into_element(),
            Main::Tasks => pages::tasks().into_element(),
            Main::Unresolved => pages::unresolved().into_element(),
            Main::Properties => pages::properties().into_element(),
            Main::View(file) => crate::views_ui::view_page(file).into_element(),
        }))
}

/// One row of the note tree.
#[derive(Clone, PartialEq)]
struct TreeRow {
    key: String,
    depth: usize,
    label: String,
    folder: bool,
}

fn tree_rows(
    notes: &[corvi_core::index::NoteRow],
    collapsed: &std::collections::BTreeSet<String>,
) -> Vec<TreeRow> {
    let mut paths: Vec<&corvi_core::index::NoteRow> = notes.iter().collect();
    paths.sort_by(|a, b| corvi_core::text::fold(&a.path).cmp(&corvi_core::text::fold(&b.path)));
    // A folder beside a note of its name holds that note's subpages: it
    // shows as the note, with them under it.
    let page = |folder: &str| -> Option<&corvi_core::index::NoteRow> {
        let file = format!("{folder}.md");
        notes.iter().find(|n| n.path == file)
    };
    let mut rows = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    for n in paths {
        if n.path.strip_suffix(".md").is_some_and(|stem| {
            notes
                .iter()
                .any(|o| o.path.starts_with(&format!("{stem}/")))
        }) {
            // Shown as its folder's row.
            continue;
        }
        let parts: Vec<&str> = n.path.split('/').collect();
        let folders = &parts[..parts.len() - 1];
        let mut same = 0;
        while same < open.len() && same < folders.len() && open[same] == folders[same] {
            same += 1;
        }
        open.truncate(same);
        for (d, f) in folders.iter().enumerate().skip(same) {
            open.push(f);
            let key = folders[..=d].join("/");
            if !folders[..d]
                .iter()
                .enumerate()
                .any(|(i, _)| collapsed.contains(&folders[..=i].join("/")))
            {
                rows.push(match page(&key) {
                    Some(p) => TreeRow {
                        key: p.path.clone(),
                        depth: d,
                        label: label_of(p),
                        folder: false,
                    },
                    None => TreeRow {
                        key,
                        depth: d,
                        label: (*f).to_owned(),
                        folder: true,
                    },
                });
            }
        }
        let hidden = (0..folders.len()).any(|i| collapsed.contains(&folders[..=i].join("/")));
        if !hidden {
            rows.push(TreeRow {
                key: n.path.clone(),
                depth: folders.len(),
                label: label_of(n),
                folder: false,
            });
        }
    }
    rows
}

fn label_of(n: &corvi_core::index::NoteRow) -> String {
    match &n.icon {
        Some(i) => format!("{i} {}", n.title),
        None => n.title.clone(),
    }
}

pub fn sidebar() -> View {
    let store = store();
    let rows = computed(move || {
        store
            .collapsed
            .with(|c| store.notes.with(|n| tree_rows(n, c)))
    });
    // One highlighted destination: a page while it shows, a note only while
    // the note pane does.
    let on_note = move |path: &str| {
        store.main.with(|m| *m == Main::Note)
            && store
                .loaded
                .with(|l| l.as_ref().is_some_and(|l| l.path == path))
    };
    let nav = |glyph: ui::Icon, label: &'static str, keys: Option<&'static str>, main: Main| {
        let m2 = stored(main.clone());
        ui::nav_row(
            glyph,
            label,
            move || m2.with(|m2| store.main.with(|m| m == m2)),
            move || {
                store.main.set(main.clone());
                store.show_editor.set(false);
            },
        )
        .child(when(is_desktop() && keys.is_some(), move || {
            ui::kbd(keys.unwrap_or_default())
        }))
    };
    let action = |glyph: ui::Icon, label: &'static str, keys: &'static str, id: &'static str| {
        ui::nav_row(glyph, label, || false, move || commands::run(store, id))
            .child(when(is_desktop(), move || ui::kbd(keys)))
    };
    let header = view()
        .px_2()
        .pb_2()
        .child(workspace_switcher())
        .child(nav(
            ui::Icon::Search,
            "Tìm kiếm",
            Some("mod+shift+f"),
            Main::Search,
        ))
        .child(action(ui::Icon::Plus, "Ghi chú mới", "mod+n", "new-note"))
        .child(action(
            ui::Icon::Calendar,
            "Hôm nay",
            "mod+shift+d",
            "today",
        ))
        .child(action(
            ui::Icon::Inbox,
            "Ghi nhanh",
            "mod+shift+i",
            "capture",
        ))
        .child(action(ui::Icon::File, "Mở nhanh", "mod+o", "switcher"))
        .child(nav(ui::Icon::Check, "Việc cần làm", None, Main::Tasks))
        .child(when(
            move || store.favorites.with(|f| !f.is_empty()),
            move || {
                view().child(ui::section("YÊU THÍCH")).child(each(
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
                            let name = store
                                .notes
                                .with(|n| {
                                    n.iter().find(|r| r.path == path).map(|r| r.title.clone())
                                })
                                .unwrap_or_else(|| path.to_owned());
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
                            title(),
                            move || on_note(&p.get()),
                            move || store.open_bookmark(p.get()),
                        )
                        .accessibility_label(move || Some(title()))
                    },
                ))
            },
        ))
        .child(ui::section("KHÔNG GIAN LÀM VIỆC"))
        .child(each(
            move || store.views.get(),
            |(file, _)| file.clone(),
            move |v, _| {
                let file = move || v.with(|(f, _)| f.clone());
                let label = move || {
                    v.with(|(f, d)| match d {
                        Ok(d) => SharedString::from(d.name.clone()),
                        Err(_) => format!("{f} (lỗi)").into(),
                    })
                };
                let glyph = v.with_untracked(|(_, d)| match d {
                    Ok(d) => crate::views_ui::layout_icon(d.layout),
                    Err(_) => ui::Icon::Warning,
                });
                ui::nav_row(
                    glyph,
                    label(),
                    move || store.main.with(|m| *m == Main::View(file())),
                    move || {
                        store.main.set(Main::View(file()));
                        store.show_editor.set(false);
                    },
                )
            },
        ));

    let tree =
        list(
            move || rows.with(Vec::len),
            move |at| {
                let row = computed(move || rows.with(|r| r.get(at.index()).cloned()));
                let get = move |f: fn(&TreeRow) -> String| {
                    row.with(|r| r.as_ref().map(f).unwrap_or_default())
                };
                let is_folder = move || row.with(|r| r.as_ref().is_some_and(|r| r.folder));
                let open = move || {
                    is_folder()
                        && !store
                            .collapsed
                            .with(|c| c.contains(&get(|r| r.key.clone())))
                };
                let selected = move || !is_folder() && on_note(&get(|r| r.key.clone()));
                let tint = move || {
                    if selected() {
                        theme().sidebar_accent_foreground
                    } else {
                        theme().muted_foreground
                    }
                };
                note_preview(
                    ui::row(selected, move || {
                        let key = get(|r| r.key.clone());
                        if is_folder() {
                            store.collapsed.update(|c| {
                                if !c.remove(&key) {
                                    c.insert(key);
                                }
                            });
                        } else {
                            store.open(key);
                        }
                    })
                    .mx_2()
                    .gap_1p5()
                    .accessibility_label(move || Some(SharedString::from(get(|r| r.label.clone()))))
                    .child(view().w(move || {
                        px(row.with(|r| r.as_ref().map_or(0, |r| r.depth)) as f32 * 14.0)
                    }))
                    .child(
                        view()
                            .w(px(14.0))
                            .items_center()
                            .text_color(move || theme().muted_foreground)
                            .child(when(is_folder, move || {
                                dynamic(move || {
                                    ui::icon(if open() {
                                        ui::Icon::Down
                                    } else {
                                        ui::Icon::Chevron
                                    })
                                    .size(px(14.0))
                                })
                            })),
                    )
                    .child(view().text_color(tint).child(dynamic(move || {
                        ui::icon(if is_folder() {
                            ui::Icon::Folder
                        } else {
                            ui::Icon::File
                        })
                        .size(px(16.0))
                    })))
                    .child(
                        ui::row_label(move || get(|r| r.label.clone())).style_with(move |s| {
                            if is_folder() || selected() {
                                s.font_weight(FontWeight::MEDIUM)
                            } else {
                                s
                            }
                        }),
                    ),
                    move || (!is_folder()).then(|| get(|r| r.key.clone())),
                )
            },
        )
        .keys(move || rows.with(|r| r.iter().map(|r| r.key.clone()).collect::<Vec<_>>()))
        .estimated_item_size(px(32.0))
        .header(header)
        .footer(tools())
        .empty(ui::muted("Kho chưa có note nào.").p_4())
        .flex_1();

    let footer = view()
        .px_2()
        .py_2()
        .border_t_1()
        .border_color(move || theme().sidebar_border)
        .child(ui::nav_row(
            ui::Icon::Settings,
            "Cài đặt",
            || false,
            move || commands::run(store, "settings"),
        ))
        .child(when(
            move || store.indexing.get().is_some(),
            move || {
                ui::muted(move || match store.indexing.get() {
                    Some((d, t)) if t > 0 => format!("Đang lập chỉ mục {d}/{t}…"),
                    _ => "Đang lập chỉ mục…".to_owned(),
                })
                .px_2()
                .pt_1()
                .accessibility_live_region(|| nsh_core::LiveRegion::Polite)
            },
        ));

    view()
        .bg(move || theme().sidebar)
        .text_color(move || theme().sidebar_foreground)
        .child(tree)
        .child(footer)
}

/// The vault's name and mark; its menu opens other vaults and workspaces.
fn workspace_switcher() -> impl IntoElement {
    use crate::views_ui::{item, popup};
    let store = store();
    let name = move || SharedString::from(store.vault_name.get().unwrap_or_default());
    let initial = move || {
        SharedString::from(
            name()
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect::<String>())
                .unwrap_or_default(),
        )
    };
    let run = move |id: &'static str| move || commands::run(store, id);
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .pt_2()
        .pb_3()
        .child(
            popup(nsh_base::menu())
                .flex_1()
                .min_w(px(0.0))
                .trigger(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2p5()
                        .h_10()
                        .px_1p5()
                        .rounded(move || theme().radius)
                        .hover(|s| s.bg(move || theme().accent))
                        .label("Kho và workspace")
                        .child(
                            view()
                                .size_7()
                                .rounded_lg()
                                .items_center()
                                .justify_center()
                                .bg(move || theme().primary)
                                .child(
                                    text(initial)
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().primary_foreground),
                                ),
                        )
                        .child(
                            text(name)
                                .flex_1()
                                .min_w(px(0.0))
                                .number_of_lines(1)
                                .font_weight(FontWeight::SEMIBOLD)
                                .role(AccessibilityRole::Header),
                        )
                        .child(
                            ui::icon(ui::Icon::Down)
                                .size(px(16.0))
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(item(|| "Mở kho khác…".into(), run("open-vault")))
                .child(item(
                    || "Mở kho trong cửa sổ mới…".into(),
                    run("open-vault-window"),
                ))
                .child(item(|| "Chuyển workspace…".into(), run("workspaces")))
                .child(item(|| "Lưu workspace…".into(), run("save-workspace")))
                .child(item(|| "Đóng kho".into(), run("close-vault"))),
        )
        .child(ui::icon_btn(
            ui::Icon::Command,
            "Bảng lệnh",
            move || store.overlay.set(Overlay::Palette),
        ))
}

/// Below the notes: the vault's tools and its tags, folded by default.
fn tools() -> impl IntoElement {
    let store = store();
    let tags_open = signal(false);
    let page = |glyph: ui::Icon, label: &'static str, main: Main| {
        let m2 = stored(main.clone());
        ui::nav_row(
            glyph,
            label,
            move || m2.with(|m2| store.main.with(|m| m == m2)),
            move || {
                store.main.set(main.clone());
                store.show_editor.set(false);
            },
        )
    };
    view()
        .px_2()
        .pb_3()
        .child(ui::section("CÔNG CỤ"))
        .child(page(ui::Icon::Link, "Liên kết hỏng", Main::Unresolved))
        .child(page(ui::Icon::Tag, "Thuộc tính", Main::Properties))
        .child(when(
            move || store.tags.with(|t| !t.is_empty()),
            move || {
                view()
                    .child(
                        ui::nav_row(
                            ui::Icon::Tag,
                            "Thẻ",
                            || false,
                            move || tags_open.update(|o| *o = !*o),
                        )
                        .expanded(move || tags_open.get())
                        .child(ui::muted(move || {
                            SharedString::from(store.tags.with(Vec::len).to_string())
                        }))
                        .child(
                            view()
                                .text_color(move || theme().muted_foreground)
                                .child(dynamic(move || {
                                    ui::icon(if tags_open.get() {
                                        ui::Icon::Down
                                    } else {
                                        ui::Icon::Chevron
                                    })
                                    .size(px(14.0))
                                })),
                        ),
                    )
                    .child(when(move || tags_open.get(), tags))
            },
        ))
}

/// The most used tags; a press searches for the tag.
fn tags() -> impl IntoElement {
    let store = store();
    view().pl_6().child(each(
        move || {
            store
                .tags
                .with(|t| t.iter().take(24).cloned().collect::<Vec<_>>())
        },
        |(t, _)| t.clone(),
        move |t, _| {
            let label = t.with_untracked(|(tag, _)| format!("#{tag}"));
            ui::row(
                move || false,
                move || {
                    store
                        .search_query
                        .set(t.with(|(tag, _)| format!("tag:{tag}")));
                    store.main.set(Main::Search);
                },
            )
            .accessibility_label(label.clone())
            .child(ui::row_label(label))
            .child(ui::muted(move || {
                SharedString::from(t.with(|(_, n)| n.to_string()))
            }))
        },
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
                            "Đóng thông báo",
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
        let rows = tree_rows(&notes, &Default::default());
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
        let rows = tree_rows(&notes, &Default::default());
        let keys: Vec<_> = rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(
            keys,
            ["a.md", "P", "P/Q", "P/Q/y.md", "P/x.md", "Z", "Z/z.md"]
        );
        let collapsed = ["P".to_owned()].into_iter().collect();
        let keys: Vec<_> = tree_rows(&notes, &collapsed)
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
                            Some((_, b)) if b.is_empty() => "(note trống)".to_owned(),
                            Some((_, b)) => b.clone(),
                        }))
                    })
                    .number_of_lines(10),
                )
        },
    )
}
