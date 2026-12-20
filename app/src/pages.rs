//! Full pages: the welcome screen, search, tasks and broken links.

use std::{path::PathBuf, time::Duration};

use nsh_base::theme;
use nsh_core::prelude::*;

use corvi_core::index::{Hit, Resolved, TaskRow};

use crate::{
    commands,
    store::{FileEdit, Main, store},
    ui::{self, Size, Variant},
};

const LOGO: ImageAsset = asset!("corvi@2x.png");

/// Where a new vault goes when the user does not pick a folder.
fn default_home() -> PathBuf {
    if is_desktop() {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home).join("Documents");
        }
    }
    nsh_core::data_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn welcome() -> impl IntoElement {
    let store = store();
    // The safe area outside, the page's own margin inside: one padding call
    // replaces the other.
    view().flex_1().p_safe_area().child(view().flex_1().items_center().justify_center().p_8().child(
        view()
            .w_full()
            .max_w(px(440.0))
            .gap_4()
            .child(image(LOGO).size(px(72.0)).rounded_xl().label("Corvi"))
            .child(ui::title("Corvi"))
            .child(
                text("Ghi chú Markdown nằm ngay trong thư mục của bạn. Không cần tài khoản, không cần mạng; xóa app thì các tệp vẫn còn nguyên.")
                    .text_sm()
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                view()
                    .gap_2()
                    .child(ui::btn("Mở thư mục làm kho…", Variant::Primary, Size::Md, move || {
                        commands::spawn_pick(store, "Chọn thư mục kho", |store, dir| store.open_vault(dir))
                    }))
                    .child(ui::btn("Tạo kho mẫu để thử", Variant::Secondary, Size::Md, move || {
                        let dir = default_home().join("Corvi mẫu");
                        store.create_sample(dir);
                    }))
                    .child(ui::btn("Tạo kho trống", Variant::Ghost, Size::Md, move || {
                        let dir = default_home().join("Corvi");
                        if let Err(e) = std::fs::create_dir_all(&dir) {
                            store.say(format!("Không tạo được {}: {e}", dir.display()), true);
                        } else {
                            store.open_vault(dir);
                        }
                    })),
            )
            .child(ui::muted(move || SharedString::from(format!("Kho mới được tạo trong {}", default_home().display())))),
    ))
}

fn page(title: &'static str) -> View {
    view().flex_1().bg(move || theme().background).child(
        view()
            .flex_row()
            .items_center()
            .h(px(48.0))
            .px_6()
            .child(ui::title(title)),
    )
}

pub fn search() -> impl IntoElement {
    let store = store();
    let query = store.search_query;
    let hits = signal(Vec::<Hit>::new());
    let busy = signal(false);
    let generation = stored(0u64);
    // 120 ms after the last key; an older answer never replaces a newer one.
    effect(move || {
        let q = query.get();
        let g = generation.with(|g| {
            *g += 1;
            *g
        });
        spawn(async move {
            timer(Duration::from_millis(120)).await;
            if generation.get() != g {
                return;
            }
            if q.trim().is_empty() {
                hits.set(Vec::new());
                return;
            }
            busy.set(true);
            let found = store.search(q).await;
            if generation.get() == g {
                hits.set(found);
                busy.set(false);
            }
        });
    });
    page("Tìm trong kho")
        .child(
            view()
                .px_6()
                .gap_1()
                .child(ui::field("Tìm… (bỏ dấu cũng được: “ke hoach”), \"cụm từ\", -loại, tag:, path:, title:", query).auto_focus(true).test_id("search-field"))
                .child(ui::muted(move || {
                    SharedString::from(if busy.get() {
                        "Đang tìm…".to_owned()
                    } else if query.with(|q| q.trim().is_empty()) {
                        "Gõ để tìm trong mọi note.".to_owned()
                    } else {
                        format!("{} kết quả", hits.with(Vec::len))
                    })
                })),
        )
        .child(
            list(
                move || hits.with(Vec::len),
                move |at| {
                    let hit = computed(move || hits.with(|h| h.get(at.index()).cloned()));
                    let get = move |f: fn(&Hit) -> String| hit.with(|h| h.as_ref().map(f).unwrap_or_default());
                    ui::row(|| false, move || store.open(get(|h| h.path.clone())))
                        .flex_col()
                        .items_stretch()
                        .gap_1()
                        .py_2()
                        .mx_4()
                        .accessibility_label(move || Some(SharedString::from(get(|h| h.title.clone()))))
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(ui::row_label(move || SharedString::from(get(|h| h.title.clone()))))
                                .child(ui::muted(move || SharedString::from(get(|h| h.path.clone()))).number_of_lines(1)),
                        )
                        .child(dynamic(move || hit.with(|h| h.as_ref().map(|h| ui::marked(h.snippet.clone(), h.marks.clone())))))
                },
            )
            .keys(move || hits.with(|h| h.iter().map(|h| h.path.clone()).collect::<Vec<_>>()))
            .estimated_item_size(px(64.0))
            .empty(when(move || query.with(|q| !q.trim().is_empty()) && !busy.get(), || ui::empty("Không tìm thấy gì.")))
            .flex_1(),
        )
}

pub fn tasks() -> impl IntoElement {
    let store = store();
    let all = signal(false);
    let rows = signal(Vec::<TaskRow>::new());
    let reload = move || {
        spawn(async move {
            let found = store.tasks(all.get_untracked()).await;
            rows.set(found);
        });
    };
    effect(move || {
        let _ = all.get();
        // Also after any edit to the open note.
        store.save_state.with(|_| ());
        reload();
    });
    page("Việc cần làm")
        .child(
            view()
                .flex_row()
                .gap_2()
                .px_6()
                .pb_2()
                .child(
                    ui::btn("Chưa xong", Variant::Secondary, Size::Sm, move || {
                        all.set(false)
                    })
                    .selected(move || !all.get()),
                )
                .child(
                    ui::btn("Tất cả", Variant::Ghost, Size::Sm, move || {
                        all.set(true)
                    })
                    .selected(move || all.get()),
                ),
        )
        .child(
            list(
                move || rows.with(Vec::len),
                move |at| {
                    let task = computed(move || rows.with(|r| r.get(at.index()).cloned()));
                    let done = move || task.with(|t| t.as_ref().is_some_and(|t| t.done));
                    let get = move |f: fn(&TaskRow) -> String| {
                        task.with(|t| t.as_ref().map(f).unwrap_or_default())
                    };
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_6()
                        .py_1()
                        .child(ui::check(done, "Xong", move || {
                            let Some(t) = task.get() else { return };
                            store.spawn(async move {
                                if store
                                    .edit_file(t.path.clone(), FileEdit::Toggle(t.line))
                                    .await
                                {
                                    rows.update(|r| {
                                        if let Some(x) = r
                                            .iter_mut()
                                            .find(|x| x.path == t.path && x.line == t.line)
                                        {
                                            x.done = !x.done;
                                        }
                                    });
                                }
                            });
                        }))
                        .child(
                            ui::row(|| false, move || store.open(get(|t| t.path.clone())))
                                .flex_1()
                                .child(
                                    ui::row_label(move || {
                                        SharedString::from(get(|t| t.text.clone()))
                                    })
                                    .style_with(move |s| {
                                        if done() {
                                            s.line_through().opacity(0.55)
                                        } else {
                                            s
                                        }
                                    }),
                                )
                                .child(when(
                                    move || {
                                        task.with(|t| t.as_ref().is_some_and(|t| t.due.is_some()))
                                    },
                                    move || {
                                        ui::badge(move || {
                                            SharedString::from(format!(
                                                "📅 {}",
                                                task.with(|t| t
                                                    .as_ref()
                                                    .and_then(|t| t.due.clone())
                                                    .unwrap_or_default())
                                            ))
                                        })
                                    },
                                ))
                                .child(
                                    ui::muted(move || SharedString::from(get(|t| t.title.clone())))
                                        .max_w(px(200.0))
                                        .number_of_lines(1),
                                ),
                        )
                },
            )
            .keys(move || {
                rows.with(|r| {
                    r.iter()
                        .map(|t| format!("{}:{}", t.path, t.line))
                        .collect::<Vec<_>>()
                })
            })
            .estimated_item_size(px(36.0))
            .empty(ui::empty(
                "Không có việc nào. Viết “- [ ] việc cần làm” trong một note.",
            ))
            .flex_1(),
        )
}

pub fn unresolved() -> impl IntoElement {
    let store = store();
    let rows = signal(Vec::<(String, String, usize, Resolved)>::new());
    spawn(async move {
        let found = store.unresolved().await;
        rows.set(found);
    });
    page("Liên kết chưa phân giải")
        .child(ui::muted("Liên kết tới note chưa có, hoặc trùng tên với nhiều note. Corvi không đoán thay bạn.").px_6().pb_2())
        .child(
            list(
                move || rows.with(Vec::len),
                move |at| {
                    let r = computed(move || rows.with(|r| r.get(at.index()).cloned()));
                    let src = move || r.with(|r| r.as_ref().map(|r| r.0.clone()).unwrap_or_default());
                    let target = move || r.with(|r| r.as_ref().map(|r| r.1.clone()).unwrap_or_default());
                    let what = move || {
                        r.with(|r| match r.as_ref().map(|r| &r.3) {
                            Some(Resolved::Ambiguous(ps)) => SharedString::from(format!("trùng: {}", ps.join(", "))),
                            _ => "chưa có note".into(),
                        })
                    };
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .px_6()
                        .py_1()
                        .child(
                            ui::row(|| false, move || store.open(src()))
                                .flex_1()
                                .child(ui::row_label(move || SharedString::from(format!("[[{}]]", target()))))
                                .child(ui::muted(what).number_of_lines(1))
                                .child(ui::muted(move || SharedString::from(src())).max_w(px(240.0)).number_of_lines(1)),
                        )
                        .child(when(move || r.with(|r| matches!(r.as_ref().map(|r| &r.3), Some(Resolved::Missing))), move || {
                            ui::btn("Tạo note", Variant::Outline, Size::Sm, move || {
                                store.create_note(String::new(), target());
                                store.main.set(Main::Note);
                            })
                        }))
                },
            )
            .estimated_item_size(px(36.0))
            .empty(ui::empty("Mọi liên kết đều trỏ đúng một note."))
            .flex_1(),
        )
}
