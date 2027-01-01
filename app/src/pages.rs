//! Full pages: the welcome screen, search, tasks, broken links and properties.

use crate::lang::tr;
use std::path::PathBuf;

use nsh_base::{menu, menu_item, theme};
use nsh_core::prelude::*;

use corvi_core::index::{Resolved, TaskRow};

use crate::{
    commands,
    store::{FileEdit, store},
    ui::{self, Size, Variant},
};

pub(crate) const LOGO: ImageAsset = asset!("corvi@2x.png");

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
                text(tr("Ghi chú Markdown nằm ngay trong thư mục của bạn. Không cần tài khoản, không cần mạng; xóa app thì các tệp vẫn còn nguyên."))
                    .text_sm()
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                view()
                    .gap_2()
                    .child(ui::btn(tr("Mở thư mục làm kho…"), Variant::Primary, Size::Md, move || {
                        commands::spawn_pick(store, tr("Chọn thư mục kho"), |store, dir| store.open_vault(dir))
                    }))
                    .child(ui::btn(tr("Tạo kho mẫu để thử"), Variant::Secondary, Size::Md, move || {
                        let dir = default_home().join(tr("Corvi mẫu"));
                        store.create_sample(dir);
                    }))
                    .child(ui::btn(tr("Tạo kho trống"), Variant::Ghost, Size::Md, move || {
                        let dir = default_home().join("Corvi");
                        if let Err(e) = std::fs::create_dir_all(&dir) {
                            store.say(tf!("Không tạo được {a}: {e}", a = dir.display(), e = e), true);
                        } else {
                            store.open_vault(dir);
                        }
                    })),
            )
            .child(ui::muted(move || SharedString::from(tf!("Kho mới được tạo trong {a}", a = default_home().display()))))
            .child(view().flex_row().gap_1().children(crate::lang::LANGUAGES.map(|(id, name)| {
                ui::btn(name, Variant::Ghost, Size::Sm, move || {
                    store.set_settings(|s| s.language = id.into())
                })
                .selected(move || store.settings.with(|s| s.language == id))
            }))),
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

#[derive(Clone, Copy, PartialEq)]
enum TaskFilter {
    Open,
    Today,
    All,
}

pub fn tasks() -> impl IntoElement {
    let store = store();
    let filter = signal(TaskFilter::Open);
    let rows = signal(Vec::<TaskRow>::new());
    let today = move || chrono::Local::now().format("%Y-%m-%d").to_string();
    let reload = move || {
        spawn(async move {
            let f = filter.get_untracked();
            let mut found = store.tasks(f == TaskFilter::All).await;
            if f == TaskFilter::Today {
                let t = today();
                found.retain(|r| {
                    r.due.as_deref().is_some_and(|d| d <= t.as_str())
                        || r.remind.as_deref().is_some_and(|d| &d[..10] <= t.as_str())
                });
            }
            rows.set(found);
        });
    };
    effect(move || {
        let _ = filter.get();
        // Also once indexing lists the notes, and after any edit.
        store.notes.with(|_| ());
        store.doc().save_state.with(|_| ());
        reload();
    });
    let choice = move |label: &'static str, f: TaskFilter| {
        ui::btn(label, Variant::Ghost, Size::Sm, move || filter.set(f))
            .test_id(&format!("tasks-{label}"))
            .selected(move || filter.get() == f)
            .style_with(move |s| {
                if filter.get() == f {
                    s.bg(theme().secondary)
                } else {
                    s
                }
            })
    };
    page(tr("Việc cần làm"))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .px_6()
                .pb_2()
                .role(AccessibilityRole::Radiogroup)
                .child(choice(tr("Chưa xong"), TaskFilter::Open))
                .child(choice(tr("Hôm nay"), TaskFilter::Today))
                .child(choice(tr("Tất cả"), TaskFilter::All))
                .child(view().flex_1())
                .child(ui::muted(tr(
                    "Ưu tiên 🔺⏫🔼🔽⏬ · hạn 📅 2027-01-31 · nhắc ⏰ 2027-01-31 09:00",
                ))),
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
                    let snooze = move |at: Option<String>| {
                        let Some(t) = task.get_untracked() else {
                            return;
                        };
                        store.spawn(async move {
                            if store.snooze(t, at).await {
                                reload();
                            }
                        });
                    };
                    let in_minutes = move |m: i64| {
                        (chrono::Local::now() + chrono::Duration::minutes(m))
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    };
                    let tomorrow = move || {
                        (chrono::Local::now() + chrono::Duration::days(1))
                            .format("%Y-%m-%d 09:00")
                            .to_string()
                    };
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_6()
                        .py_1()
                        .child(ui::check(done, tr("Xong"), move || {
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
                                        SharedString::from(crate::actions::clean_task_text(&get(
                                            |t| t.text.clone(),
                                        )))
                                    })
                                    .style_with(move |s| {
                                        if done() {
                                            s.line_through().opacity(0.55)
                                        } else {
                                            s
                                        }
                                    }),
                                )
                                .child({
                                    let level =
                                        move || task.with(|t| t.as_ref().and_then(|t| t.priority));
                                    text(move || {
                                        SharedString::from(match level() {
                                            Some(1) => tr("Khẩn"),
                                            Some(2) => tr("Cao"),
                                            Some(3) => tr("Vừa"),
                                            Some(4) => tr("Thấp"),
                                            Some(5) => tr("Rất thấp"),
                                            _ => "",
                                        })
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || {
                                        if level().is_some_and(|l| l <= 2) {
                                            ui::warning()
                                        } else {
                                            theme().muted_foreground
                                        }
                                    })
                                })
                                .child(when(
                                    move || {
                                        task.with(|t| t.as_ref().is_some_and(|t| t.due.is_some()))
                                    },
                                    move || {
                                        let late = move || {
                                            task.with(|t| {
                                                t.as_ref().is_some_and(|t| {
                                                    !t.done
                                                        && t.due
                                                            .as_deref()
                                                            .is_some_and(|d| d < today().as_str())
                                                })
                                            })
                                        };
                                        let date = ui::badge(move || {
                                            SharedString::from(format!(
                                                "{}{}",
                                                task.with(|t| t
                                                    .as_ref()
                                                    .and_then(|t| t.due.clone())
                                                    .unwrap_or_default()),
                                                if late() { tr(" · quá hạn") } else { "" }
                                            ))
                                        })
                                        .style_with(move |s| {
                                            if late() {
                                                s.bg(theme().destructive.opacity(0.14))
                                            } else {
                                                s
                                            }
                                        });
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .text_color(move || theme().muted_foreground)
                                            .child(ui::icon(ui::Icon::Calendar).size(px(14.0)))
                                            .child(date)
                                    },
                                ))
                                .child(
                                    ui::muted(move || SharedString::from(get(|t| t.title.clone())))
                                        .max_w(px(200.0))
                                        .number_of_lines(1),
                                ),
                        )
                        .child(
                            menu()
                                .offset(px(4.0))
                                .popup_style(|s| {
                                    s.p_1()
                                        .rounded_lg()
                                        .bg(move || theme().popover)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .shadow_md()
                                })
                                .trigger(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2()
                                        .py_1()
                                        .text_color(move || theme().muted_foreground)
                                        .child(ui::icon(ui::Icon::Clock).size(px(14.0)))
                                        .child(ui::muted(move || {
                                            SharedString::from(
                                                match get(|t| t.remind.clone().unwrap_or_default())
                                                {
                                                    r if r.is_empty() => tr("Nhắc…").to_owned(),
                                                    r => r,
                                                },
                                            )
                                        })),
                                )
                                .child(menu_row(tr("Sau 10 phút"), move || {
                                    snooze(Some(in_minutes(10)))
                                }))
                                .child(menu_row(tr("Sau 1 giờ"), move || {
                                    snooze(Some(in_minutes(60)))
                                }))
                                .child(menu_row(tr("Sáng mai 09:00"), move || {
                                    snooze(Some(tomorrow()))
                                }))
                                .child(menu_row(tr("Bỏ nhắc"), move || snooze(None))),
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
            .empty(ui::empty(tr(
                "Không có việc nào. Viết “- [ ] việc cần làm” trong một note.",
            )))
            .flex_1(),
        )
}

pub fn menu_row(label: &'static str, on_select: impl Fn() + 'static) -> impl IntoElement {
    menu_item()
        .on_select(on_select)
        .px_3()
        .py_1p5()
        .rounded_md()
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent))
        .child(text(label).text_sm())
}

/// Every property name in the vault: its kind, how many notes use it, and a
/// rename across all of them with a preview, a confirmation and an undo.
pub fn properties() -> impl IntoElement {
    let store = store();
    let keys = signal(Vec::<(String, String, usize)>::new());
    let reload = move || {
        spawn(async move {
            let k = store.property_keys().await;
            keys.set(k);
        });
    };
    // Again once indexing lists the notes, and after every save.
    effect(move || {
        store.notes.with(|_| ());
        store.doc().save_state.with(|_| ());
        reload();
    });
    let editing = signal(None::<String>);
    let new_name = signal(String::new());
    let plan = signal(None::<(Vec<String>, Vec<String>)>);
    let last = signal(None::<crate::actions::KeyRename>);
    let busy = signal(false);
    let preview = move || {
        let (Some(from), to) = (
            editing.get_untracked(),
            new_name.get_untracked().trim().to_owned(),
        ) else {
            return;
        };
        if !corvi_core::md::is_key(&to) || to == from {
            store.say(
                tf!("“{to}” không dùng được làm tên thuộc tính.", to = to),
                true,
            );
            return;
        }
        spawn(async move {
            let p = store.rename_key_plan(from, to).await;
            plan.set(Some(p));
        });
    };
    let apply = move || {
        let (Some(from), to) = (
            editing.get_untracked(),
            new_name.get_untracked().trim().to_owned(),
        ) else {
            return;
        };
        busy.set(true);
        store.spawn(async move {
            let r = store.rename_key(from, to).await;
            busy.set(false);
            editing.set(None);
            plan.set(None);
            last.set(Some(r));
            reload();
        });
    };
    page(tr("Thuộc tính"))
        .child(ui::muted(tr("Mọi tên thuộc tính trong frontmatter của kho. Đổi tên một thuộc tính sửa đúng khóa đó trong từng note, giữ nguyên giá trị.")).px_6().pb_2())
        .child(when(
            move || last.with(Option::is_some),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .mx_6()
                    .mb_2()
                    .px_3()
                    .py_2()
                    .rounded(move || theme().radius)
                    .bg(move || theme().muted)
                    .role(AccessibilityRole::Alert)
                    .child(
                        text(move || {
                            SharedString::from(last.with(|l| {
                                l.as_ref()
                                    .map(|l| tf!("Đã đổi “{a}” thành “{b}” trong {c} note.", a = l.from, b = l.to, c = l.changed.len()))
                                    .unwrap_or_default()
                            }))
                        })
                        .text_sm()
                        .flex_1(),
                    )
                    .child(ui::btn(tr("Hoàn tác"), Variant::Outline, Size::Sm, move || {
                        let Some(r) = last.get_untracked() else { return };
                        last.set(None);
                        store.spawn(async move {
                            let (from, to) = (r.from.clone(), r.to.clone());
                            let n = store.undo_rename_key(r).await;
                            store.say(tf!("Đã trả “{to}” về “{from}” trong {n} note.", to = to, from = from, n = n), false);
                            reload();
                        });
                    }))
                    .child(ui::icon_btn(ui::Icon::Close, tr("Đóng thông báo"), move || last.set(None)))
            },
        ))
        .child(
            scroll().flex_1().child(
                view().px_6().pb_6().child(each(
                    move || keys.get(),
                    |k| k.0.clone(),
                    move |k, _| {
                        let key = move || k.with(|k| k.0.clone());
                        let open = move || editing.with(|e| e.as_deref() == Some(k.with(|k| k.0.clone()).as_str()));
                        view()
                            .py_1()
                            .border_b_1()
                            .border_color(move || theme().border)
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .min_h(px(36.0))
                                    .child(text(move || SharedString::from(key())).text_sm().font_weight(FontWeight::MEDIUM).flex_1())
                                    .child(ui::badge(move || SharedString::from(crate::editor_pane::kind_name(&k.with(|k| k.1.clone())))))
                                    .child(ui::muted(move || SharedString::from(format!("{} note", k.with(|k| k.2)))).w(px(72.0)).text_right())
                                    .child(
                                        ui::btn(tr("Đổi tên…"), Variant::Ghost, Size::Sm, move || {
                                            new_name.set(key());
                                            plan.set(None);
                                            editing.set(Some(key()));
                                        })
                                        .disabled(move || store.read_only.get()),
                                    ),
                            )
                            .child(when(open, move || {
                                view()
                                    .gap_2()
                                    .pb_3()
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                ui::field(tr("Tên mới"), new_name)
                                                    .test_id("prop-rename")
                                                    .auto_focus(true)
                                                    .flex_1()
                                                    .on_change(move |_: &str| plan.set(None))
                                                    .on_submit(move |_: &str| preview()),
                                            )
                                            .child(ui::btn(tr("Xem trước"), Variant::Secondary, Size::Sm, preview))
                                            .child(ui::btn(tr("Hủy"), Variant::Ghost, Size::Sm, move || {
                                                editing.set(None);
                                                plan.set(None);
                                            })),
                                    )
                                    .child(when(
                                        move || plan.with(Option::is_some),
                                        move || {
                                            let summary = move || {
                                                plan.with(|p| {
                                                    let Some((change, skip)) = p else { return String::new() };
                                                    let mut names: Vec<&str> = change.iter().take(5).map(|p| p.trim_end_matches(".md")).collect();
                                                    if change.len() > 5 {
                                                        names.push("…");
                                                    }
                                                    let mut s = tf!("Sẽ đổi trong {a} note: {b}.", a = change.len(), b = names.join(", "));
                                                    if !skip.is_empty() {
                                                        s.push_str(&tf!(" Bỏ qua {a} note đã có “{b}”.", a = skip.len(), b = new_name.get_untracked().trim()));
                                                    }
                                                    s
                                                })
                                            };
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .child(ui::muted(move || SharedString::from(summary())).flex_1())
                                                .child(
                                                    ui::btn(tr("Xác nhận đổi tên"), Variant::Primary, Size::Sm, apply)
                                                        .disabled(move || busy.get() || plan.with(|p| p.as_ref().is_none_or(|p| p.0.is_empty()))),
                                                )
                                        },
                                    ))
                            }))
                    },
                )),
            ),
        )
        .child(when(move || keys.with(Vec::is_empty), || ui::empty(tr("Chưa note nào có frontmatter."))))
}

pub fn unresolved() -> impl IntoElement {
    let store = store();
    let rows = signal(Vec::<(String, String, usize, Resolved)>::new());
    spawn(async move {
        let found = store.unresolved().await;
        rows.set(found);
    });
    page(tr("Liên kết chưa phân giải"))
        .child(ui::muted(tr("Liên kết tới note chưa có, hoặc trùng tên với nhiều note. Corvi không đoán thay bạn.")).px_6().pb_2())
        .child(
            list(
                move || rows.with(Vec::len),
                move |at| {
                    let r = computed(move || rows.with(|r| r.get(at.index()).cloned()));
                    let src = move || r.with(|r| r.as_ref().map(|r| r.0.clone()).unwrap_or_default());
                    let target = move || r.with(|r| r.as_ref().map(|r| r.1.clone()).unwrap_or_default());
                    let what = move || {
                        r.with(|r| match r.as_ref().map(|r| &r.3) {
                            Some(Resolved::Ambiguous(ps)) => SharedString::from(tf!("trùng: {a}", a = ps.join(", "))),
                            _ => tr("chưa có note").into(),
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
                            ui::btn(tr("Tạo note"), Variant::Outline, Size::Sm, move || {
                                store.create_note(String::new(), target());
                            })
                        }))
                },
            )
            .estimated_item_size(px(36.0))
            .empty(ui::empty(tr("Mọi liên kết đều trỏ đúng một note.")))
            .flex_1(),
        )
}
