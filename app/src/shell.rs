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
                    .w(px(264.0))
                    .border_r_1()
                    .border_color(move || theme().border)
            },
        ))
        .child(view().flex_1().min_w(px(0.0)).child(main_area()))
        .child(when(show_inspector, || {
            editor_pane::inspector()
                .w(px(280.0))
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
                        .child(ui::icon_btn("⋯", "Lệnh", move || {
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
    let mut rows = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    for n in paths {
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
                rows.push(TreeRow {
                    key,
                    depth: d,
                    label: (*f).to_owned(),
                    folder: true,
                });
            }
        }
        let hidden = (0..folders.len()).any(|i| collapsed.contains(&folders[..=i].join("/")));
        if !hidden {
            rows.push(TreeRow {
                key: n.path.clone(),
                depth: folders.len(),
                label: n.title.clone(),
                folder: false,
            });
        }
    }
    rows
}

pub fn sidebar() -> View {
    let store = store();
    let rows = computed(move || {
        store
            .collapsed
            .with(|c| store.notes.with(|n| tree_rows(n, c)))
    });
    let nav = |glyph: &'static str, label: &'static str, main: Main| {
        let m2 = stored(main.clone());
        ui::row(
            move || m2.with(|m2| store.main.with(|m| m == m2)),
            move || {
                store.main.set(main.clone());
                store.show_editor.set(false);
            },
        )
        .accessibility_label(label)
        .child(
            text(glyph)
                .w(px(18.0))
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
        .child(ui::row_label(label))
    };
    let action =
        |glyph: &'static str, label: &'static str, keys: &'static str, id: &'static str| {
            ui::row(|| false, move || commands::run(store, id))
                .accessibility_label(label)
                .child(
                    text(glyph)
                        .w(px(18.0))
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                )
                .child(ui::row_label(label))
                .child(when(is_desktop(), move || ui::kbd(keys)))
        };
    let header = view()
        .px_2()
        .pb_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .h(px(40.0))
                .px_1()
                .child(
                    text(move || store.vault_name.get().unwrap_or_default())
                        .flex_1()
                        .number_of_lines(1)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().sidebar_foreground)
                        .role(AccessibilityRole::Header),
                )
                .child(ui::icon_btn("⌘", "Bảng lệnh", move || {
                    store.overlay.set(Overlay::Palette)
                }))
                .child(ui::icon_btn("＋", "Note mới", move || {
                    commands::run(store, "new-note")
                })),
        )
        .child(action("◷", "Hôm nay", "mod+shift+d", "today"))
        .child(action("✎", "Ghi nhanh", "mod+shift+i", "capture"))
        .child(action("↗", "Mở nhanh", "mod+o", "switcher"))
        .child(nav("⌕", "Tìm kiếm", Main::Search))
        .child(nav("☐", "Việc cần làm", Main::Tasks))
        .child(nav("⚠", "Liên kết hỏng", Main::Unresolved))
        .child(nav("≡", "Thuộc tính", Main::Properties))
        .child(when(
            move || store.favorites.with(|f| !f.is_empty()),
            move || {
                view().child(ui::section("YÊU THÍCH")).child(each(
                    move || store.favorites.get(),
                    |p| p.clone(),
                    move |p, _| {
                        let title = move || {
                            let path = p.get();
                            SharedString::from(
                                store
                                    .notes
                                    .with(|n| {
                                        n.iter().find(|r| r.path == path).map(|r| r.title.clone())
                                    })
                                    .unwrap_or(path),
                            )
                        };
                        ui::row(
                            move || {
                                store
                                    .loaded
                                    .with(|l| l.as_ref().is_some_and(|l| l.path == p.get()))
                            },
                            move || store.open(p.get()),
                        )
                        .child(text("★").w(px(18.0)).text_sm().text_color(ui::warning))
                        .child(ui::row_label(title))
                    },
                ))
            },
        ))
        .child(when(
            move || store.views.with(|v| !v.is_empty()),
            move || {
                view().child(ui::section("VIEWS")).child(each(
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
                        ui::row(
                            move || store.main.with(|m| *m == Main::View(file())),
                            move || {
                                store.main.set(Main::View(file()));
                                store.show_editor.set(false);
                            },
                        )
                        .child(
                            text("▦")
                                .w(px(18.0))
                                .text_sm()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(ui::row_label(label))
                    },
                ))
            },
        ))
        .child(ui::section("GHI CHÚ"));

    let tree = list(
        move || rows.with(Vec::len),
        move |at| {
            let row = computed(move || rows.with(|r| r.get(at.index()).cloned()));
            let get = move |f: fn(&TreeRow) -> String| {
                row.with(|r| r.as_ref().map(f).unwrap_or_default())
            };
            let is_folder = move || row.with(|r| r.as_ref().is_some_and(|r| r.folder));
            let selected = move || {
                let key = get(|r| r.key.clone());
                !is_folder()
                    && store
                        .loaded
                        .with(|l| l.as_ref().is_some_and(|l| l.path == key))
            };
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
            .accessibility_label(move || Some(SharedString::from(get(|r| r.label.clone()))))
            .child(
                view().w(move || px(row.with(|r| r.as_ref().map_or(0, |r| r.depth)) as f32 * 12.0)),
            )
            .child(
                text(move || {
                    if !is_folder() {
                        "·"
                    } else if store
                        .collapsed
                        .with(|c| c.contains(&get(|r| r.key.clone())))
                    {
                        "▸"
                    } else {
                        "▾"
                    }
                })
                .w(px(12.0))
                .text_xs()
                .text_color(move || theme().muted_foreground),
            )
            .child(
                ui::row_label(move || get(|r| r.label.clone())).style_with(move |s| {
                    if is_folder() {
                        s.font_weight(FontWeight::MEDIUM)
                    } else {
                        s
                    }
                }),
            )
        },
    )
    .keys(move || rows.with(|r| r.iter().map(|r| r.key.clone()).collect::<Vec<_>>()))
    .estimated_item_size(px(30.0))
    .header(header)
    .empty(ui::muted("Kho chưa có note nào.").p_4())
    .flex_1();

    let footer = when(
        move || store.indexing.get().is_some(),
        move || {
            ui::muted(move || match store.indexing.get() {
                Some((d, t)) if t > 0 => format!("Đang lập chỉ mục {d}/{t}…"),
                _ => "Đang lập chỉ mục…".to_owned(),
            })
            .px_4()
            .py_2()
            .accessibility_live_region(|| nsh_core::LiveRegion::Polite)
        },
    );

    view()
        .bg(move || theme().sidebar)
        .text_color(move || theme().sidebar_foreground)
        .child(tree)
        .child(when(move || store.tags.with(|t| !t.is_empty()), tags))
        .child(footer)
}

/// The most used tags; a press searches for the tag.
fn tags() -> impl IntoElement {
    let store = store();
    view().px_2().pb_2().child(ui::section("THẺ")).child(
        view().flex_row().flex_wrap().gap_1().px_2().child(each(
            move || {
                store
                    .tags
                    .with(|t| t.iter().take(24).cloned().collect::<Vec<_>>())
            },
            |(t, _)| t.clone(),
            move |t, _| {
                ui::btn(
                    move || SharedString::from(t.with(|(tag, n)| format!("#{tag} {n}"))),
                    Variant::Secondary,
                    Size::Sm,
                    move || {
                        store
                            .search_query
                            .set(t.with(|(tag, _)| format!("tag:{tag}")));
                        store.main.set(Main::Search);
                    },
                )
            },
        )),
    )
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
                        .child(ui::icon_btn("✕", "Đóng thông báo", move || {
                            store.notice.set(None)
                        })),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use corvi_core::index::NoteRow;

    #[test]
    fn tree_hides_collapsed_folders() {
        let n = |p: &str| NoteRow {
            path: p.into(),
            title: p.rsplit('/').next().unwrap().trim_end_matches(".md").into(),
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
