//! Floating panels over the shell: search, quick switcher, command palette,
//! version history, trash and rename. One at a time
//! (`Store::overlay`); Escape or a press outside closes it.

use crate::lang::{self, tr};
use std::time::Duration;

use nsh_base::{CommandEntry, CommandItem, DiffLayout, command, dialog, diff_view, theme};
use nsh_core::{element::ModalAnimation, prelude::*};

use corvi_core::index::Hit;
use corvi_core::vault::{TrashEntry, Version};

use crate::{
    commands,
    store::{Overlay, stem_of, store},
    ui::{self, Size, Variant},
};

/// A dialog over a dimmed window. The dimming covers the whole window from
/// its first frame and fades in where it is: only the panel on it moves.
fn modal(close: impl Fn() + 'static) -> Dialog {
    dialog()
        .animation(ModalAnimation::Fade)
        .on_cancel(close)
        .flex_1()
        .bg(ui::scrim)
}

pub fn overlays() -> impl IntoElement {
    let store = store();
    when(
        move || store.overlay.get() != Overlay::None,
        move || {
            let close = move || store.overlay.set(Overlay::None);
            let wide = move || is_desktop() && window().width.0 >= 640.0;
            modal(close)
                .child(
                    // A press on the scrim closes; one on the panel does not reach it.
                    view()
                        .absolute()
                        .inset(px(0.0))
                        .on_press(close)
                        .accessible(false),
                )
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .pt(move || {
                            px(if wide() {
                                window().height.0 * 0.12
                            } else {
                                0.0
                            })
                        })
                        .p_safe_area()
                        .child(
                            ui::popup_surface()
                                .w_full()
                                .max_w(move || {
                                    px(match store.overlay.get() {
                                        Overlay::History => 1000.0,
                                        Overlay::Search => 680.0,
                                        _ => 600.0,
                                    })
                                })
                                .max_h(percentage(0.72))
                                .style_with(move |s| {
                                    if wide() {
                                        s
                                    } else {
                                        s.flex_1().max_h(percentage(1.0)).rounded_none()
                                    }
                                })
                                .bind_motion(&motion().entering(ui::motion::popup_enter()))
                                .child(dynamic(move || match store.overlay.get() {
                                    Overlay::Switcher => switcher().into_element(),
                                    Overlay::Palette => palette().into_element(),
                                    Overlay::Search => search().into_element(),
                                    Overlay::NewFolder => new_folder().into_element(),
                                    Overlay::Move => move_note().into_element(),
                                    Overlay::History => history().into_element(),
                                    Overlay::Trash => trash().into_element(),
                                    Overlay::Rename => rename().into_element(),
                                    Overlay::Template => templates().into_element(),
                                    Overlay::Settings => settings().into_element(),
                                    Overlay::Extract => extract().into_element(),
                                    Overlay::Merge => merge().into_element(),
                                    Overlay::SaveWorkspace => save_workspace().into_element(),
                                    Overlay::Workspaces => workspaces().into_element(),
                                    Overlay::Keys => keys().into_element(),
                                    Overlay::None => view().into_element(),
                                })),
                        ),
                )
        },
    )
}

const ITEM_CLASS: &str = "flex-row items-center px-3 py-2 mx-2 rounded-md text-sm text-popover-foreground focus:bg-sidebar-accent focus:text-sidebar-accent-foreground hover:bg-accent";
const GROUP_CLASS: &str =
    "px-4 pt-3 pb-1 text-xs font-semibold tracking-wide text-muted-foreground";
const SEARCH_CLASS: &str = "h-12 px-4 text-base text-foreground";

/// Notes by title, accents optional; Enter on no match creates the note.
fn switcher() -> impl IntoElement {
    let store = store();
    let query = signal(String::new());
    let items = signal(Vec::<CommandItem>::new());
    effect(move || {
        let q = query.get();
        if q.trim().is_empty() {
            let recent = store.recent.get_untracked();
            let list = store.notes.with_untracked(|n| {
                recent
                    .iter()
                    .filter_map(|p| n.iter().find(|r| r.path == *p))
                    .map(|r| {
                        CommandItem::new(format!("open:{}", r.path), r.title.clone())
                            .keywords([r.path.clone()])
                            .group(tr("Gần đây"))
                    })
                    .collect::<Vec<_>>()
            });
            if !list.is_empty() {
                items.set(list);
                return;
            }
        }
        spawn(async move {
            let rows = store.switch(q.clone()).await;
            if query.get_untracked() != q {
                return;
            }
            let mut list: Vec<CommandItem> = rows
                .into_iter()
                .map(|r| CommandItem::new(format!("open:{}", r.path), r.title).keywords([r.path]))
                .collect();
            if !q.trim().is_empty() {
                list.push(
                    CommandItem::new(
                        format!("new:{}", q.trim()),
                        tf!("Tạo note “{a}”", a = q.trim()),
                    )
                    .group(tr("Mới")),
                );
            }
            items.set(list);
        });
    });
    let list = command()
        .items(move || items.get())
        .filterable(false)
        .placeholder(tr("Mở note… (gõ không dấu cũng được)"))
        .auto_focus(true)
        .accessibility_label(tr("Mở nhanh"))
        .search_class(SEARCH_CLASS)
        .item_class(ITEM_CLASS)
        .group_class(GROUP_CLASS)
        .on_query_change(move |q: &SharedString| query.set(q.to_string()))
        .on_select(move |id: &SharedString| {
            store.overlay.set(Overlay::None);
            if let Some(path) = id.strip_prefix("open:") {
                store.open(path.to_owned());
            } else if let Some(title) = id.strip_prefix("new:") {
                store.create_note(String::new(), title.to_owned());
            }
        })
        .on_cancel(move || store.overlay.set(Overlay::None))
        .empty(ui::muted(tr("Không có note nào khớp.")).p_4())
        .max_h(px(380.0));
    with_hints(list)
}

/// A list overlay with the keys that work in it, under the list.
fn with_hints(list: impl IntoElement) -> View {
    let hint = |keys: &'static str, what: &'static str| {
        view()
            .flex_row()
            .items_center()
            .gap_1()
            .child(ui::muted(keys).font_weight(FontWeight::SEMIBOLD))
            .child(ui::muted(what))
    };
    view().child(list).child(
        view()
            .flex_row()
            .items_center()
            .gap_4()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(move || theme().border)
            .child(hint("↑↓", tr("Di chuyển")))
            .child(hint("↵", tr("Chọn")))
            .child(hint("Esc", tr("Đóng"))),
    )
}

/// Every command, with its shortcut.
fn palette() -> impl IntoElement {
    let store = store();
    let has_note = store.loaded.with_untracked(Option::is_some);
    let items: Vec<CommandItem> = commands::ALL
        .iter()
        .map(|c| {
            let mut item = CommandItem::new(c.id, tr(c.label))
                .group(tr(c.group))
                .disabled(c.needs_note && !has_note);
            if let Some(k) = commands::shortcut_of(c) {
                item = item.shortcut(k);
            }
            item.keywords([corvi_core::text::fold(tr(c.label))])
        })
        .collect();
    let list = command()
        .items(items)
        .placeholder(tr("Gõ tên lệnh…"))
        .auto_focus(true)
        .accessibility_label(tr("Bảng lệnh"))
        .search_class(SEARCH_CLASS)
        .item_class(ITEM_CLASS)
        .group_class(GROUP_CLASS)
        .on_select(move |id: &SharedString| commands::run(store, id))
        .on_cancel(move || store.overlay.set(Overlay::None))
        .empty(ui::muted(tr("Không có lệnh nào khớp.")).p_4())
        .max_h(px(380.0));
    with_hints(list)
}

fn header(title: &'static str) -> View {
    let store = store();
    view()
        .flex_row()
        .items_center()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            text(title)
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .role(AccessibilityRole::Header),
        )
        .child(ui::icon_btn(ui::Icon::Close, tr("Đóng"), move || {
            store.overlay.set(Overlay::None)
        }))
}

/// Searches every note as it is typed; Enter or a press opens a hit.
fn search() -> impl IntoElement {
    let store = store();
    let query = store.search_query;
    let hits = signal(Vec::<Hit>::new());
    // The query `hits` answers: until then nothing says "not found".
    let answered = signal(String::new());
    // 120 ms after the last key; an older answer never replaces a newer one.
    effect(move || {
        let q = query.get();
        spawn(async move {
            let now = || query.get_untracked() == q;
            if !q.trim().is_empty() {
                timer(Duration::from_millis(120)).await;
            }
            if !now() {
                return;
            }
            let found = if q.trim().is_empty() {
                Vec::new()
            } else {
                store.search(q.clone()).await
            };
            if now() {
                batch(|| {
                    hits.set(found);
                    answered.set(q);
                });
            }
        });
    });
    // Escape closes at once, whatever is typed.
    on_key_with(
        "escape",
        KeyOptions {
            when: nsh_core::keymap::When::Always,
            over_focused: nsh_core::keymap::OverFocused::Always,
            ..Default::default()
        },
        move |_| store.overlay.set(Overlay::None),
    );
    let blank = move || query.with(|q| q.trim().is_empty());
    let items = move || -> Vec<CommandItem> {
        if blank() {
            // What was open lately, before anything is typed.
            return store
                .recent
                .get()
                .into_iter()
                .filter_map(|p| {
                    let title = store.title_of(&p)?;
                    Some(CommandItem::new(p, title).group(tr("Gần đây")))
                })
                .collect();
        }
        hits.with(|h| {
            h.iter()
                .map(|h| CommandItem::new(h.path.clone(), h.title.clone()))
                .collect()
        })
    };
    let saved = move || {
        store
            .favorites
            .with(|f| f.contains(&format!("?{}", query.get().trim())))
    };
    let list = command()
        .items(items)
        .filterable(false)
        .query(move || Some(SharedString::from(query.get())))
        .on_query_change(move |q: &SharedString| query.set(q.to_string()))
        .placeholder(tr("Tìm trong mọi note…"))
        .auto_focus(true)
        .loading(move || answered.with(|a| query.with(|q| a != q)))
        .accessibility_label(tr("Tìm trong kho"))
        .search_bar_class("flex-row items-center pl-4 pr-3 border-b border-border")
        .search_class("flex-1 h-12 px-3 text-base text-foreground")
        .search_prefix(
            ui::icon(ui::Icon::Search).text_color(move || theme().muted_foreground),
        )
        .search_suffix(when(
            move || !blank(),
            move || {
                ui::star(saved, tr("Lưu truy vấn"), move || {
                    store.toggle_bookmark(format!("?{}", query.get_untracked().trim()))
                })
            },
        ))
        .item_class(ITEM_CLASS)
        .group_class(GROUP_CLASS)
        .render_item(move |e: &CommandEntry| {
            let path = e.id.to_string();
            let hit = hits.with_untracked(|h| h.iter().find(|h| h.path == path).cloned());
            let folder = path
                .rsplit_once('/')
                .map(|(f, _)| f.replace('/', " / "))
                .unwrap_or_default();
            view()
                .flex_1()
                .flex_row()
                .gap_2p5()
                .child(
                    ui::icon(ui::Icon::File)
                        .size(px(16.0))
                        .mt(px(2.0))
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_0p5()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(ui::row_label(e.label.clone()).font_weight(FontWeight::MEDIUM))
                                .child(ui::muted(folder).number_of_lines(1)),
                        )
                        .children(
                            hit.filter(|h| !h.snippet.is_empty())
                                .map(|h| ui::marked(h.snippet, h.marks).into_element()),
                        ),
                )
        })
        .on_select(move |id: &SharedString| {
            store.overlay.set(Overlay::None);
            store.open(id.to_string());
        })
        .on_cancel(move || store.overlay.set(Overlay::None))
        .empty(
            ui::muted(move || {
                if blank() {
                    tr("Gõ để tìm trong tên và nội dung, có dấu hay không dấu. Lọc bằng tag:, path:, title:, task:, \"cụm từ\", -loại trừ, /regex/.")
                } else {
                    tr("Không tìm thấy gì.")
                }
            })
            .p_4(),
        )
        .max_h(px(460.0));
    with_hints(list)
}

/// Names a folder and makes it, in the folder the command was given on.
fn new_folder() -> impl IntoElement {
    let store = store();
    let parent = store.folder_in.get_untracked();
    let name = signal(String::new());
    let into = parent.clone();
    let apply = move || {
        let n = name.get_untracked();
        if n.trim().is_empty() {
            return;
        }
        store.overlay.set(Overlay::None);
        store.create_folder(into.clone(), n.trim().to_owned());
    };
    let submit = apply.clone();
    view().child(header(tr("Thư mục mới"))).child(
        view()
            .p_4()
            .gap_3()
            .child(
                ui::field(tr("Tên thư mục"), name)
                    .test_id("folder-name")
                    .auto_focus(true)
                    .on_submit(move |_: &str| submit()),
            )
            .child(ui::muted(if parent.is_empty() {
                tr("Tạo ở gốc kho.").to_owned()
            } else {
                tf!("Tạo trong {a}.", a = parent.replace('/', " / "))
            }))
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(ui::btn(tr("Hủy"), Variant::Ghost, Size::Md, move || {
                        store.overlay.set(Overlay::None)
                    }))
                    .child(
                        ui::btn(tr("Tạo"), Variant::Primary, Size::Md, apply)
                            .disabled(move || name.with(|n| n.trim().is_empty())),
                    ),
            ),
    )
}

/// Picks the folder the open note moves to.
fn move_note() -> impl IntoElement {
    let store = store();
    let path = store.open_path().unwrap_or_default();
    let here = path.rsplit_once('/').map_or("", |(f, _)| f).to_owned();
    let stem = stem_of(&path).to_owned();
    let items: Vec<CommandItem> = std::iter::once((String::new(), tr("Gốc kho").to_owned()))
        .chain(
            store
                .folders
                .get_untracked()
                .into_iter()
                .map(|f| (f.clone(), f.replace('/', " / "))),
        )
        .filter(|(f, _)| *f != here)
        .map(|(f, label)| {
            let fold = corvi_core::text::fold(&label);
            CommandItem::new(format!("{f}/"), label).keywords([fold])
        })
        .collect();
    with_hints(
        command()
            .items(items)
            .placeholder(tr("Chuyển note vào thư mục…"))
            .auto_focus(true)
            .accessibility_label(tr("Chọn thư mục"))
            .search_class(SEARCH_CLASS)
            .item_class(ITEM_CLASS)
            .on_select(move |folder: &SharedString| {
                store.overlay.set(Overlay::None);
                store.rename_open(format!("{folder}{stem}"));
            })
            .on_cancel(move || store.overlay.set(Overlay::None))
            .empty(
                ui::muted(tr(
                    "Chưa có thư mục nào khác. Tạo một thư mục trong thanh bên trước.",
                ))
                .p_4(),
            )
            .max_h(px(380.0)),
    )
}

fn when_label(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%d/%m/%Y %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// Earlier versions of the open note, newest first, with a preview.
fn history() -> impl IntoElement {
    let store = store();
    let versions = signal(Vec::<(Version, String)>::new());
    let chosen = signal(0usize);
    let loaded = signal(false);
    spawn(async move {
        let v = store.history().await;
        versions.set(v);
        loaded.set(true);
    });
    let current = store.current_text();
    let old = move || {
        versions.with(|v| {
            v.get(chosen.get())
                .map(|(_, t)| SharedString::from(t.clone()))
        })
    };
    view()
        .flex_1()
        .child(header(tr("Lịch sử phiên bản")))
        .child(when(
            move || loaded.get() && versions.with(Vec::is_empty),
            || {
                ui::empty(tr(
                    "Chưa có phiên bản cũ. Corvi giữ một bản sau mỗi 10 phút sửa.",
                ))
            },
        ))
        .child(when(
            move || versions.with(|v| !v.is_empty()),
            move || {
                view()
                    .flex_1()
                    .flex_row()
                    .min_h(px(320.0))
                    .child(
                        scroll()
                            .w(px(200.0))
                            .border_r_1()
                            .border_color(move || theme().border)
                            .child(view().p_1().child(each(
                                move || {
                                    versions.with(|v| {
                                        v.iter()
                                            .enumerate()
                                            .map(|(i, (v, _))| (i, v.ms))
                                            .collect::<Vec<_>>()
                                    })
                                },
                                |(_, ms)| *ms,
                                move |v, _| {
                                    let i = move || v.with(|(i, _)| *i);
                                    ui::row(move || chosen.get() == i(), move || chosen.set(i()))
                                        .child(ui::row_label(move || {
                                            SharedString::from(when_label(v.with(|(_, ms)| *ms)))
                                        }))
                                },
                            ))),
                    )
                    .child(
                        view()
                            .flex_1()
                            .child(
                                ui::muted(tr(
                                    "Bên trái: phiên bản đã chọn · bên phải: bản hiện tại",
                                ))
                                .px_4()
                                .pt_2(),
                            )
                            .child(
                                diff_view()
                                    .old_value(old)
                                    .new_value(Some(SharedString::from(current.clone())))
                                    .language("md")
                                    .layout(if window().width.0 >= 900.0 {
                                        DiffLayout::Split
                                    } else {
                                        DiffLayout::Unified
                                    })
                                    .context_lines(3)
                                    .flex_1()
                                    .min_h(px(280.0)),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .justify_end()
                                    .p_3()
                                    .border_t_1()
                                    .border_color(move || theme().border)
                                    .child(ui::btn(
                                        tr("Khôi phục bản này"),
                                        Variant::Primary,
                                        Size::Md,
                                        move || {
                                            if let Some((v, _)) =
                                                versions.with(|vs| vs.get(chosen.get()).cloned())
                                            {
                                                store.overlay.set(Overlay::None);
                                                store.restore_version(v);
                                            }
                                        },
                                    )),
                            ),
                    )
            },
        ))
}

/// Notes moved to the trash; restoring never overwrites.
fn trash() -> impl IntoElement {
    let store = store();
    let entries = signal(Vec::<TrashEntry>::new());
    spawn(async move {
        let e = store.trash_list().await;
        entries.set(e);
    });
    view()
        .flex_1()
        .child(header(tr("Thùng rác")))
        .child(when(move || entries.with(Vec::is_empty), || ui::empty(tr("Thùng rác trống."))))
        .child(scroll().flex_1().child(view().p_2().child(each(
            move || entries.get(),
            |e| e.id.clone(),
            move |e, _| {
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .child(ui::row_label(move || SharedString::from(e.with(|e| e.path.clone()))))
                    .child(ui::muted(move || SharedString::from(when_label(e.with(|e| e.deleted_ms)))))
                    .child(ui::btn(tr("Khôi phục"), Variant::Outline, Size::Sm, move || {
                        store.overlay.set(Overlay::None);
                        store.restore_trash(e.get());
                    }))
            },
        ))))
        .child(ui::muted(tr("Các tệp nằm trong .notes/trash của kho; xóa hẳn bằng trình quản lý tệp khi bạn chắc chắn.")).p_4())
}

/// A `corvi://` link from outside that would write: says what it would do
/// and waits for a yes. Anyone can make such a link, so nothing is written
/// before the person agrees.
pub fn link_confirm() -> impl IntoElement {
    use corvi_core::convert::DeepLink;
    let store = store();
    when(
        move || store.pending_link.with(Option::is_some),
        move || {
            let what = move || {
                store.pending_link.with(|l| match l {
                    Some(DeepLink::New {
                        folder,
                        title,
                        text,
                    }) => tf!(
                        "Một liên kết bên ngoài muốn tạo note “{title}”{a} với {b} ký tự nội dung.",
                        title = title,
                        a = if folder.is_empty() {
                            String::new()
                        } else {
                            format!(" trong {folder}")
                        },
                        b = text.chars().count()
                    ),
                    Some(DeepLink::Append { path, text }) => {
                        tf!(
                            "Một liên kết bên ngoài muốn nối {a} ký tự vào cuối “{path}”.",
                            a = text.chars().count(),
                            path = path
                        )
                    }
                    _ => String::new(),
                })
            };
            let body = move || {
                store.pending_link.with(|l| match l {
                    Some(DeepLink::New { text, .. } | DeepLink::Append { text, .. }) => {
                        text.chars().take(400).collect::<String>()
                    }
                    _ => String::new(),
                })
            };
            let deny = move || store.pending_link.set(None);
            modal(deny).items_center().justify_center().child(
                ui::popup_surface()
                    .w_full()
                    .max_w(px(480.0))
                    .p_4()
                    .gap_3()
                    .role(AccessibilityRole::Alert)
                    .child(ui::title(tr("Cho phép liên kết corvi://?")))
                    .child(text(move || SharedString::from(what())).text_sm())
                    .child(
                        text(move || SharedString::from(body()))
                            .text_xs()
                            .font_family("monospace")
                            .p_2()
                            .rounded(move || theme().radius)
                            .bg(move || theme().muted)
                            .number_of_lines(8),
                    )
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(ui::btn(tr("Từ chối"), Variant::Ghost, Size::Md, deny))
                            .child(ui::btn(
                                tr("Cho phép"),
                                Variant::Primary,
                                Size::Md,
                                move || {
                                    if let Some(l) = store.pending_link.get_untracked() {
                                        store.pending_link.set(None);
                                        store.follow_link(l);
                                    }
                                },
                            )),
                    ),
            )
        },
    )
}

fn rename() -> impl IntoElement {
    let store = store();
    let current = store
        .open_path()
        .map(|p| p.trim_end_matches(".md").to_owned())
        .unwrap_or_default();
    // A note nobody named yet is offered what it is called now.
    let name = signal(match store.open_path() {
        Some(p) if corvi_core::md::is_untitled(stem_of(&p)) => {
            let title = untracked(|| store.title_of(&p)).unwrap_or_default();
            let folder = p.rsplit_once('/').map(|(f, _)| format!("{f}/"));
            folder.unwrap_or_default() + &title.replace('/', "-")
        }
        _ => current.clone(),
    });
    let apply = move || {
        let n = name.get_untracked();
        if n.trim().is_empty() {
            return;
        }
        store.overlay.set(Overlay::None);
        store.rename_open(n.trim().to_owned());
    };
    view().child(header(tr("Đổi tên note"))).child(
        view()
            .p_4()
            .gap_3()
            .child(ui::field(tr("Tên mới"), name).test_id("rename-field").auto_focus(true).on_submit(move |_: &str| apply()))
            .child(ui::muted(tr("Gõ “Thư mục/Tên” để chuyển note sang thư mục khác. Các liên kết [[…]] trỏ tới note này được sửa theo; liên kết có bí danh giữ nguyên chữ hiển thị.")))
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(ui::btn(tr("Hủy"), Variant::Ghost, Size::Md, move || store.overlay.set(Overlay::None)))
                    .child(ui::btn(tr("Đổi tên"), Variant::Primary, Size::Md, apply).disabled(move || name.with(|n| n.trim().is_empty() || *n == current))),
            ),
    )
}

/// The notes a split or merge rewrites, before it does.
fn link_preview(paths: Signal<Option<Vec<String>>>) -> impl IntoElement {
    view()
        .gap_1()
        .child(ui::muted(move || {
            SharedString::from(match paths.with(|p| p.as_ref().map(Vec::len)) {
                None => tr("Đang xem các liên kết sẽ đổi…").to_owned(),
                Some(0) => tr("Không note nào khác cần sửa liên kết.").to_owned(),
                Some(n) => tf!("Liên kết sẽ được sửa trong {n} note:", n = n),
            })
        }))
        .child(each(
            move || paths.get().unwrap_or_default(),
            |p| p.clone(),
            |p, _| ui::muted(move || SharedString::from(format!("• {}", p.get()))).pl_2(),
        ))
}

/// Cuts a heading's section into a note beside this one, a link left in
/// its place; links to that heading follow it.
fn extract() -> impl IntoElement {
    let store = store();
    let outline = store.inspector.get_untracked().outline;
    let first = store
        .extract_line
        .get_untracked()
        .or(outline.first().map(|h| h.line));
    let line = signal(first);
    let name = signal(
        outline
            .iter()
            .find(|h| Some(h.line) == first)
            .map(|h| h.text.clone())
            .unwrap_or_default(),
    );
    let plan = signal(None::<Vec<String>>);
    effect(move || {
        let Some(l) = line.get() else { return };
        plan.set(None);
        store.spawn(async move { plan.set(Some(store.extract_plan(l).await)) });
    });
    let apply = move || {
        let (Some(l), n) = (line.get_untracked(), name.get_untracked()) else {
            return;
        };
        if n.trim().is_empty() {
            return;
        }
        store.overlay.set(Overlay::None);
        store.extract_section(l, n.trim().to_owned());
    };
    let heads = outline.clone();
    view().child(header(tr("Tách mục thành note"))).child(
        scroll().max_h(px(480.0)).child(
            view()
                .p_4()
                .gap_3()
                .child(ui::muted(tr("Mục")))
                .child(
                    view()
                        .gap_1()
                        .role(AccessibilityRole::Radiogroup)
                        .label(tr("Mục cần tách"))
                        .children(heads.into_iter().map(move |h| {
                            let (l, text) = (h.line, h.text.clone());
                            let pad = (h.level.saturating_sub(1)) as f32 * 12.0;
                            ui::row(
                                move || line.get() == Some(l),
                                move || {
                                    line.set(Some(l));
                                    name.set(text.clone());
                                },
                            )
                            .role(AccessibilityRole::Radio)
                            .child(view().w(px(pad)))
                            .child(ui::row_label(h.text.clone()))
                        })),
                )
                .child(when(
                    move || outline.is_empty(),
                    || ui::muted(tr("Note này chưa có tiêu đề để tách.")),
                ))
                .child(
                    ui::field(tr("Tên note mới"), name)
                        .test_id("extract-name")
                        .on_submit(move |_: &str| apply()),
                )
                .child(link_preview(plan))
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(ui::btn(tr("Hủy"), Variant::Ghost, Size::Md, move || {
                            store.overlay.set(Overlay::None)
                        }))
                        .child(
                            ui::btn(tr("Tách"), Variant::Primary, Size::Md, apply).disabled(
                                move || line.get().is_none() || name.with(|n| n.trim().is_empty()),
                            ),
                        ),
                ),
        ),
    )
}

/// Picks a note, shows the links that will follow it, then appends it to
/// the open note and moves it to the trash.
fn merge() -> impl IntoElement {
    let store = store();
    let chosen = signal(None::<String>);
    let plan = signal(None::<Vec<String>>);
    let items = signal(Vec::<CommandItem>::new());
    let open = store.open_path().unwrap_or_default();
    items.set(
        store
            .notes
            .get_untracked()
            .into_iter()
            .filter(|n| n.path != open)
            .map(|n| CommandItem::new(n.path.clone(), n.title.clone()))
            .collect(),
    );
    dynamic(move || match chosen.get() {
        None => command()
            .items(move || items.get())
            .placeholder(tr("Gộp note nào vào note này?"))
            .auto_focus(true)
            .accessibility_label(tr("Chọn note để gộp"))
            .search_class(SEARCH_CLASS)
            .item_class(ITEM_CLASS)
            .on_select(move |id: &SharedString| {
                let from = id.to_string();
                chosen.set(Some(from.clone()));
                store.spawn(async move { plan.set(Some(store.merge_plan(from).await)) });
            })
            .on_cancel(move || store.overlay.set(Overlay::None))
            .h(px(320.0))
            .into_element(),
        Some(from) => {
            let f = from.clone();
            view()
                .child(header(tr("Gộp note")))
                .child(
                    view()
                        .p_4()
                        .gap_3()
                        .child(ui::row_label(tf!("Nội dung của “{from}” được nối vào cuối note này, rồi “{from}” vào thùng rác (khôi phục được).", from = from)))
                        .child(link_preview(plan))
                        .child(
                            view()
                                .flex_row()
                                .justify_end()
                                .gap_2()
                                .child(ui::btn(tr("Chọn note khác"), Variant::Ghost, Size::Md, move || {
                                    chosen.set(None);
                                    plan.set(None);
                                }))
                                .child(ui::btn(tr("Gộp"), Variant::Primary, Size::Md, move || {
                                    store.overlay.set(Overlay::None);
                                    store.merge_into_open(f.clone());
                                })),
                        ),
                )
                .into_element()
        }
    })
}

/// Names the current layout and saves it.
fn save_workspace() -> impl IntoElement {
    let store = store();
    let name = signal(String::new());
    let apply = move || {
        let n = name.get_untracked();
        if n.trim().is_empty() {
            return;
        }
        store.overlay.set(Overlay::None);
        store.save_workspace(n.trim().to_owned());
    };
    view().child(header(tr("Lưu workspace"))).child(
        view()
            .p_4()
            .gap_3()
            .child(
                ui::field(tr("Tên workspace"), name)
                    .test_id("workspace-name")
                    .auto_focus(true)
                    .on_submit(move |_: &str| apply()),
            )
            .child(ui::muted(tr(
                "Giữ các tab, note đang mở, pane bên và thanh nào đang hiện. Cùng tên thì ghi đè.",
            )))
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(ui::btn(tr("Hủy"), Variant::Ghost, Size::Md, move || {
                        store.overlay.set(Overlay::None)
                    }))
                    .child(
                        ui::btn(tr("Lưu"), Variant::Primary, Size::Md, apply)
                            .disabled(move || name.with(|n| n.trim().is_empty())),
                    ),
            ),
    )
}

/// The saved layouts; choosing one switches to it.
fn workspaces() -> impl IntoElement {
    let store = store();
    let items = signal(Vec::<CommandItem>::new());
    store.spawn(async move {
        let all = store.workspaces().await;
        items.set(
            all.into_iter()
                .map(|w| {
                    let n = w.tabs.len();
                    CommandItem::new(w.name.clone(), format!("{} · {n} tab", w.name))
                })
                .collect(),
        );
    });
    command()
        .items(move || items.get())
        .placeholder(tr("Chuyển sang workspace…"))
        .auto_focus(true)
        .accessibility_label(tr("Chọn workspace"))
        .search_class(SEARCH_CLASS)
        .item_class(ITEM_CLASS)
        .on_select(move |id: &SharedString| {
            store.overlay.set(Overlay::None);
            store.open_workspace(id.to_string());
        })
        .on_cancel(move || store.overlay.set(Overlay::None))
        .empty(ui::muted(tr("Chưa lưu workspace nào. Dùng lệnh “Lưu workspace…”.")).p_4())
        .h(px(320.0))
}

/// Every command with its shortcut; one at a time takes a new one, which
/// must not be another command's.
fn keys() -> impl IntoElement {
    let store = store();
    let rev = signal(0_u32);
    let editing = signal(None::<&'static str>);
    let draft = signal(String::new());
    let problem = signal(None::<String>);
    let shown = move |c: &'static commands::Cmd| {
        rev.get();
        commands::shortcut_of(c).unwrap_or_else(|| "—".into())
    };
    let save = move |key: Option<String>| {
        let Some(id) = editing.get_untracked() else {
            return;
        };
        if let Some(k) = key.as_deref().filter(|k| !k.is_empty()) {
            match commands::check_key(id, k) {
                Err(e) => return problem.set(Some(tf!("Không phải tổ hợp phím: {e}", e = e))),
                Ok(Some(other)) => {
                    return problem.set(Some(tf!(
                        "Trùng với “{a}”. Đổi phím của lệnh đó trước.",
                        a = tr(other.label)
                    )));
                }
                Ok(None) => {}
            }
        }
        commands::set_key(store, id, key);
        problem.set(None);
        editing.set(None);
        rev.update(|r| *r += 1);
    };
    view()
        .child(header(tr("Phím tắt")))
        .child(
            scroll()
                .max_h(px(520.0))
                .child(view().p_2().children(commands::ALL.iter().map(move |c| {
                    let id = c.id;
                    view()
                        .child(
                            ui::row(
                                move || editing.get() == Some(id),
                                move || {
                                    editing.set(Some(id));
                                    draft.set(commands::shortcut_of(c).unwrap_or_default());
                                    problem.set(None);
                                },
                            )
                            .child(ui::row_label(tr(c.label)).flex_1())
                            .child(ui::muted(move || SharedString::from(shown(c)))),
                        )
                        .child(when(
                            move || editing.get() == Some(id),
                            move || {
                                view()
                                    .px_3()
                                    .py_2()
                                    .gap_2()
                                    .child(
                                        ui::field("vd. mod+shift+k", draft)
                                            .test_id("key-field")
                                            .auto_focus(true)
                                            .on_submit(move |_: &str| {
                                                save(Some(draft.get_untracked().trim().to_owned()))
                                            }),
                                    )
                                    .child(when(
                                        move || problem.with(Option::is_some),
                                        move || {
                                            ui::banner(
                                                move || {
                                                    SharedString::from(
                                                        problem.get().unwrap_or_default(),
                                                    )
                                                },
                                                true,
                                            )
                                        },
                                    ))
                                    .child(
                                        view()
                                            .flex_row()
                                            .gap_2()
                                            .justify_end()
                                            .child(ui::btn(
                                                tr("Mặc định"),
                                                Variant::Ghost,
                                                Size::Sm,
                                                move || save(None),
                                            ))
                                            .child(ui::btn(
                                                tr("Bỏ phím"),
                                                Variant::Ghost,
                                                Size::Sm,
                                                move || save(Some(String::new())),
                                            ))
                                            .child(ui::btn(
                                                tr("Đặt"),
                                                Variant::Primary,
                                                Size::Sm,
                                                move || {
                                                    save(Some(
                                                        draft.get_untracked().trim().to_owned(),
                                                    ))
                                                },
                                            )),
                                    )
                            },
                        ))
                }))),
        )
}

/// The vault's templates; the chosen one goes in at the caret.
fn templates() -> impl IntoElement {
    let store = store();
    let items = signal(Vec::<CommandItem>::new());
    store.spawn(async move {
        let Some(engine) = store.engine() else { return };
        let names = crate::store::with_engine(engine, |e| e.vault.templates()).await;
        items.set(
            names
                .into_iter()
                .map(|n| CommandItem::new(n.clone(), n))
                .collect(),
        );
    });
    command()
        .items(move || items.get())
        .placeholder(tr("Chèn mẫu… (.notes/templates)"))
        .auto_focus(true)
        .accessibility_label(tr("Chèn mẫu"))
        .search_class(SEARCH_CLASS)
        .item_class(ITEM_CLASS)
        .on_select(move |id: &SharedString| {
            store.overlay.set(Overlay::None);
            store.insert_template(id.to_string());
        })
        .on_cancel(move || store.overlay.set(Overlay::None))
        .empty(
            ui::muted(tr(
                "Chưa có mẫu. Thêm tệp .md vào .notes/templates của kho.",
            ))
            .p_4(),
        )
        .h(px(320.0))
}

/// Appearance, text size, column width and wrapping.
fn settings() -> impl IntoElement {
    let store = store();
    let s = store.settings;
    let choice = |label: &'static str, on: Box<dyn Fn() -> bool>, set: Box<dyn Fn()>| {
        let on = std::rc::Rc::new(on);
        let on2 = on.clone();
        ui::btn(label, Variant::Ghost, Size::Sm, move || set())
            .selected(move || on())
            .style_with(move |st| if on2() { st.bg(theme().secondary) } else { st })
    };
    let row = |label: &'static str| {
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .py_2()
            .child(text(label).w(px(140.0)).text_sm())
    };
    let languages = lang::LANGUAGES.map(|(id, name)| {
        choice(
            name,
            Box::new(move || s.with(|s| s.language == id)),
            Box::new(move || store.set_settings(|s| s.language = id.into())),
        )
    });
    // Each theme with a dot of its own color.
    let themes = ui::themes::all().iter().map(|t| {
        ui::btn(tr(&t.name), Variant::Ghost, Size::Sm, move || {
            store.set_settings(|s| s.theme.clone_from(&t.id))
        })
        .selected(move || s.with(|s| s.theme == t.id))
        .style_with(move |st| {
            if s.with(|s| s.theme == t.id) {
                st.bg(theme().secondary)
            } else {
                st
            }
        })
        .gap_1p5()
        .child(view().size(px(10.0)).rounded_full().bg(t.theme.primary))
    });
    view().child(header(tr("Cài đặt"))).child(
        view()
            .p_4()
            .child(row(tr("Ngôn ngữ")).children(languages))
            .child(row(tr("Bảng màu"))
                    .child(view().flex_1().flex_row().flex_wrap().gap_1().children(themes)))
            .child(
                row(tr("Giao diện"))
                    .child(choice(
                        tr("Theo hệ thống"),
                        Box::new(move || s.with(|s| s.appearance == "system")),
                        Box::new(move || store.set_settings(|s| s.appearance = "system".into())),
                    ))
                    .child(choice(
                        tr("Sáng"),
                        Box::new(move || s.with(|s| s.appearance == "light")),
                        Box::new(move || store.set_settings(|s| s.appearance = "light".into())),
                    ))
                    .child(choice(
                        tr("Tối"),
                        Box::new(move || s.with(|s| s.appearance == "dark")),
                        Box::new(move || store.set_settings(|s| s.appearance = "dark".into())),
                    )),
            )
            .child(
                row(tr("Cỡ chữ"))
                    .child(ui::icon_btn("−", tr("Nhỏ hơn"), move || {
                        store.set_settings(|s| s.font_size = (s.font_size - 1.0).max(11.0))
                    }))
                    .child(
                        text(move || SharedString::from(format!("{} pt", s.with(|s| s.font_size))))
                            .w(px(48.0))
                            .text_center()
                            .text_sm()
                            .tabular_nums(),
                    )
                    .child(ui::icon_btn("+", tr("Lớn hơn"), move || {
                        store.set_settings(|s| s.font_size = (s.font_size + 1.0).min(28.0))
                    })),
            )
            .child(
                row(tr("Độ rộng dòng"))
                    .child(choice(
                        tr("Vừa đọc"),
                        Box::new(move || s.with(|s| !s.wide)),
                        Box::new(move || store.set_settings(|s| s.wide = false)),
                    ))
                    .child(choice(
                        tr("Toàn khung"),
                        Box::new(move || s.with(|s| s.wide)),
                        Box::new(move || store.set_settings(|s| s.wide = true)),
                    )),
            )
            .child(
                row(tr("Số dòng"))
                    .child(choice(
                        tr("Hiện"),
                        Box::new(move || s.with(|s| s.line_numbers)),
                        Box::new(move || store.set_settings(|s| s.line_numbers = true)),
                    ))
                    .child(choice(
                        tr("Ẩn"),
                        Box::new(move || s.with(|s| !s.line_numbers)),
                        Box::new(move || store.set_settings(|s| s.line_numbers = false)),
                    )),
            )
            .child(
                row(tr("Xuống dòng"))
                    .child(choice(
                        tr("Tự xuống dòng"),
                        Box::new(move || s.with(|s| s.wrap)),
                        Box::new(move || store.set_settings(|s| s.wrap = true)),
                    ))
                    .child(choice(
                        tr("Giữ dòng dài"),
                        Box::new(move || s.with(|s| !s.wrap)),
                        Box::new(move || store.set_settings(|s| s.wrap = false)),
                    )),
            )
            .child(
                row(tr("Chính tả"))
                    .child(choice(
                        tr("Tự sửa khi gõ"),
                        Box::new(move || s.with(|s| s.spellcheck)),
                        Box::new(move || store.set_settings(|s| s.spellcheck = true)),
                    ))
                    .child(choice(
                        tr("Tắt"),
                        Box::new(move || s.with(|s| !s.spellcheck)),
                        Box::new(move || store.set_settings(|s| s.spellcheck = false)),
                    )),
            )
            .child(ui::muted(tr("Dùng bộ sửa chính tả của hệ thống khi soạn trực quan; luôn tắt trong khối code và Markdown nguồn. Có thể vướng bộ gõ tiếng Việt, nên mặc định tắt."))),
    )
}
