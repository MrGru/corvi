//! The open note: tabs, banners (conflict, drafts, read-only), the editor
//! (WYSIWYG by default, the Markdown source on request or while finding)
//! and its status line; and the inspector beside it.

use std::collections::BTreeMap;

use nsh_base::{
    TextViewLinkPressEvent, editor,
    editor::{
        EditorCommand, EditorCompletionItem, EditorCompletionKind, EditorCompletionRequest,
        EditorSearch, EditorSearchResult, EditorTextPressEvent,
    },
    rich_editor::view::{RichEditorChange, RichEditorClasses, rich_editor},
    text_view, theme,
};
use nsh_core::prelude::*;

use corvi_core::{index::Resolved, md};

use crate::{
    commands, rich,
    store::{FileEdit, Overlay, SaveState, Store, store},
    ui::{self, Size, Variant},
};

pub fn pane() -> impl IntoElement {
    let store = store();
    view()
        .flex_1()
        .bg(move || theme().background)
        .child(tabs())
        .child(note_bar())
        .child(find_bar())
        .child(banners())
        // Files dragged in from a file manager or a browser become attachments.
        .on_file_drop(move |e: &FileDropEvent| store.dropped(e))
        .child(dynamic(move || {
            // A new generation (another note, a reload) makes a new editor;
            // typing never comes back through here.
            // The text as last typed, not as loaded: coming back from reading
            // mode must not lose what was typed before it.
            let Some(path) = store.loaded.with(|l| l.as_ref().map(|l| l.path.clone())) else {
                return view()
                    .flex_1()
                    .child(ui::empty(
                        "Chưa mở note nào. Chọn một note bên trái, hoặc mở note hôm nay.",
                    ))
                    .child(view().items_center().pb_8().child(ui::btn(
                        "Mở note hôm nay",
                        Variant::Primary,
                        Size::Md,
                        move || store.open_today(),
                    )))
                    .into_element();
            };
            if store.reading.get() {
                store.rich.replace(None);
                return reader().into_element();
            }
            // Find and replace work on the source.
            if store.source.get() || store.finding.get() {
                store.rich.replace(None);
                return note_editor(path, store.current_text()).into_element();
            }
            rich_note(path, store.current_text()).into_element()
        }))
        .child(status_line())
}

fn note_editor(path: String, initial: String) -> impl IntoElement {
    let store = store();
    let follow_at = move |line: u32, column: u32| {
        let Some(l) = store.line(line as usize) else {
            return false;
        };
        match md::link_at(&l, md::utf16_to_byte(&l, column as usize)) {
            Some(target) => {
                store.follow(target);
                true
            }
            None => false,
        }
    };
    editor()
        .default_value(Some(SharedString::from(initial)))
        .language("md")
        .soft_wrap(move || store.settings.with(|s| s.wrap))
        .line_numbers(false)
        .font_size(move || px(store.settings.with(|s| s.font_size)))
        .line_height(move || px(store.settings.with(|s| (s.font_size * 1.6).round())))
        .search(move || {
            store
                .finding
                .get()
                .then(|| EditorSearch::new(store.find_query.get()))
        })
        .on_search_change(move |r: &EditorSearchResult| store.found.set(Some((r.count, r.current))))
        .read_only(move || store.read_only.get())
        .placeholder(format!("Viết vào “{path}”… [[ để liên kết, # để gắn thẻ"))
        .auto_focus(is_desktop())
        .completion(true)
        .completion_trigger_characters(vec!["[".into()])
        .on_change(move |value: &SharedString| store.edited(value))
        // Mod-click (or a double tap on touch screens) follows a [[link]].
        .on_text_press(move |e: &EditorTextPressEvent| {
            let wants = if is_desktop() {
                e.modifiers.cmd || e.modifiers.ctrl
            } else {
                e.clicks == 2
            };
            if wants {
                follow_at(e.position.line, e.position.column);
            }
        })
        // After `[[`: the notes whose title matches what follows.
        .on_completion_request(move |req: &EditorCompletionRequest| {
            let Some(line) = store.line(req.position.line as usize) else {
                return;
            };
            let before = &line[..md::utf16_to_byte(&line, req.position.column as usize)];
            let Some(query) = md::open_wikilink(before).map(str::to_owned) else {
                if let Some(api) = store.editor.api::<nsh_base::EditorApi>() {
                    api.present_completions(req.id, Vec::new(), None);
                }
                return;
            };
            let id = req.id;
            let start = req.position.column - query.encode_utf16().count() as u32;
            let pos = req.position;
            let closes = line[before.len()..].starts_with("]]");
            spawn(async move {
                let rows = store.switch(query).await;
                let items = rows
                    .into_iter()
                    .map(|r| {
                        let mut item = EditorCompletionItem::new(r.title.clone());
                        item.kind = Some(EditorCompletionKind::File);
                        item.detail = Some(r.path.clone().into());
                        item.insert_text = Some(
                            if closes {
                                r.title.clone()
                            } else {
                                format!("{}]]", r.title)
                            }
                            .into(),
                        );
                        item.filter_text = Some(corvi_core::text::fold(&r.title).into());
                        item.range = Some(nsh_base::EditorRange::new(
                            nsh_base::EditorPosition::new(pos.line, start),
                            pos,
                        ));
                        item
                    })
                    .collect();
                if let Some(api) = store.editor.api::<nsh_base::EditorApi>() {
                    api.present_completions(id, items, Some(true));
                }
            });
        })
        .component_ref(&store.editor)
        .test_id("note-editor")
        .accessibility_label("Nội dung note")
        .flex_1()
        .w_full()
        .max_w(move || {
            px(if store.settings.with(|s| s.wide) {
                10_000.0
            } else {
                store.settings.with(|s| s.font_size) * 46.0
            })
        })
        .self_center()
        .px_6()
}

/// The note as it reads, edited in place (Notion-style): `# `, `- `, `[ ] `,
/// `**…**` and the like become formatting as they are typed; Mod-click
/// follows a link. The file stays Markdown (`rich`).
fn rich_note(path: String, initial: String) -> impl IntoElement {
    let store = store();
    let session = rich::session(&initial, move |href| open_href(store, href));
    store.rich.replace(Some(session.clone()));
    // The editor keeps an input method's composition out of the document
    // until it commits, and Android keyboards may hold the last word (and
    // what follows) composing indefinitely. Going to the background ends it
    // (blur commits), then saves.
    // ponytail: an app killed while still in the foreground mid-composition
    // loses that word; nsh-base's RichEditor exposes no composition text.
    let leaving = session.clone();
    effect(move || {
        if lifecycle() == nsh_core::platform::Lifecycle::Background && leaving.composing() {
            leaving.blur();
            store.spawn(async move {
                // The commit's change event comes a turn later.
                timer(std::time::Duration::from_millis(50)).await;
                store.flush().await;
            });
        }
    });
    let s = session.clone();
    rich_editor()
        .editor(session)
        .editable(move || !store.read_only.get())
        .placeholder(format!(
            "Viết vào “{path}”… # tiêu đề, - danh sách, [ ] việc, [[ liên kết"
        ))
        .auto_focus(is_desktop())
        .classes(rich_classes())
        .on_change(move |_: &RichEditorChange| {
            let fm = md::split_frontmatter(&store.current_text()).0.to_owned();
            store.edited(&format!("{fm}{}", rich::body(&s)));
        })
        .test_id("note-editor")
        .accessibility_label("Nội dung note")
        .text_size(move || px(store.settings.with(|s| s.font_size)))
        .line_height(move || px(store.settings.with(|s| (s.font_size * 1.6).round())))
        .text_color(move || theme().foreground)
        .flex_1()
        .w_full()
        .max_w(move || {
            px(if store.settings.with(|s| s.wide) {
                10_000.0
            } else {
                store.settings.with(|s| s.font_size) * 46.0
            })
        })
        .self_center()
}

/// The look of the note's blocks and marks, from theme tokens only.
fn rich_classes() -> RichEditorClasses {
    let map = |pairs: &[(&str, &str)]| {
        Some(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<BTreeMap<_, _>>(),
        )
    };
    let mut c = RichEditorClasses::default();
    c.content = Some("px-6 py-6 gap-2".into());
    c.task_checkbox = Some(
        "size-4 mt-1 mr-2 rounded border border-input checked:bg-primary checked:border-primary"
            .into(),
    );
    c.task_checkmark = Some("text-primary-foreground".into());
    c.bullet_marker = Some("text-muted-foreground".into());
    c.ordered_marker = Some("text-muted-foreground".into());
    c.nodes = map(&[
        ("heading", "font-semibold mt-3"),
        ("heading[level=1]", "text-3xl font-bold mt-4"),
        ("heading[level=2]", "text-2xl"),
        ("heading[level=3]", "text-xl"),
        ("heading[level=4]", "text-lg"),
        (
            "blockquote",
            "border-l-4 border-border pl-4 text-muted-foreground",
        ),
        (
            "codeBlock",
            "bg-muted rounded-lg px-4 py-3 font-mono text-sm",
        ),
        ("horizontalRule", "h-px bg-border my-3"),
        ("bulletList", "pl-6"),
        ("orderedList", "pl-6"),
        ("image", "rounded-lg"),
        ("table", "border border-border rounded-md"),
        (
            "tableHeader",
            "border border-border px-3 py-2 bg-muted font-semibold",
        ),
        ("tableCell", "border border-border px-3 py-2"),
    ]);
    c.marks = map(&[
        ("bold", "font-bold"),
        ("italic", "italic"),
        ("strike", "line-through"),
        ("code", "font-mono bg-muted rounded-sm"),
        ("link", "text-primary underline"),
    ]);
    c
}

/// Opens what a link in the note points at: another note (`wiki:` target
/// or a relative `.md` path) or, for a web address, the browser.
fn open_href(store: Store, url: String) {
    if let Some(t) = url.strip_prefix("wiki:") {
        store.follow(t.trim_start_matches('!').to_owned());
    } else if url.contains("://") || url.starts_with("mailto:") {
        store.spawn(async move {
            let _ = open_url(url).await;
        });
    } else if !url.starts_with('#') {
        store.follow(url.trim_end_matches(".md").to_owned());
    }
}

/// The note rendered, links live; a press on `[[link]]` opens it.
fn reader() -> impl IntoElement {
    let store = store();
    let source = md::for_reading(&store.current_text());
    scroll().flex_1().child(
        text_view()
            .markdown(Some(SharedString::from(source)))
            .selectable(true)
            .on_link_press(move |e: &TextViewLinkPressEvent| open_href(store, e.url.to_string()))
            .gap_3()
            .text_size(move || px(store.settings.with(|s| s.font_size)))
            .line_height(move || px(store.settings.with(|s| (s.font_size * 1.6).round())))
            .text_color(move || theme().foreground)
            .w_full()
            .max_w(move || {
                px(if store.settings.with(|s| s.wide) {
                    10_000.0
                } else {
                    store.settings.with(|s| s.font_size) * 46.0
                })
            })
            .self_center()
            .px_6()
            .py_6(),
    )
}

/// Back, forward, where the note is, and its actions.
fn note_bar() -> impl IntoElement {
    let store = store();
    let crumbs = move || {
        let p = store.open_path().unwrap_or_default();
        let title = store
            .notes
            .with(|n| n.iter().find(|r| r.path == p).map(|r| r.title.clone()))
            .unwrap_or_default();
        let folder = p
            .rsplit_once('/')
            .map(|(f, _)| f.replace('/', " › "))
            .unwrap_or_default();
        SharedString::from(if folder.is_empty() {
            title
        } else {
            format!("{folder} › {title}")
        })
    };
    let starred = move || {
        store
            .open_path()
            .is_some_and(|p| store.favorites.with(|f| f.contains(&p)))
    };
    when(
        move || store.loaded.with(Option::is_some),
        move || {
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .h(px(40.0))
                .px_2()
                .child(
                    ui::icon_btn("‹", "Lùi", move || store.go_back())
                        .disabled(move || !store.can_back.get()),
                )
                .child(
                    ui::icon_btn("›", "Tới", move || store.go_forward())
                        .disabled(move || !store.can_forward.get()),
                )
                .child(
                    text(crumbs)
                        .flex_1()
                        .min_w(px(0.0))
                        .number_of_lines(1)
                        .px_2()
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                )
                .child(ui::check(starred, "Yêu thích", move || {
                    store.toggle_favorite()
                }))
                .child(ui::icon_btn("⌕", "Tìm trong note", move || {
                    store.finding.update(|f| *f = !*f)
                }))
                .child(
                    ui::btn(
                        move || {
                            SharedString::from(if store.source.get() {
                                "Trực quan"
                            } else {
                                "Markdown"
                            })
                        },
                        Variant::Ghost,
                        Size::Sm,
                        move || commands::run(store, "source"),
                    )
                    .accessibility_label("Chuyển giữa soạn trực quan và Markdown nguồn"),
                )
                .child(
                    ui::btn(
                        move || {
                            SharedString::from(if store.reading.get() {
                                "Sửa"
                            } else {
                                "Đọc"
                            })
                        },
                        crate::ui::Variant::Ghost,
                        crate::ui::Size::Sm,
                        move || store.reading.update(|r| *r = !*r),
                    )
                    .accessibility_label("Chuyển chế độ đọc"),
                )
        },
    )
}

/// Find and replace in the open note.
fn find_bar() -> impl IntoElement {
    let store = store();
    when(
        move || store.finding.get() && !store.reading.get(),
        move || {
            let query = store.find_query;
            let found = store.found;
            let replace = signal(String::new());
            let api = move || store.editor.api::<nsh_base::EditorApi>();
            let status = move || {
                SharedString::from(match found.get() {
                    Some((0, _)) | None if query.with(String::is_empty) => String::new(),
                    Some((0, _)) | None => "Không thấy".to_owned(),
                    Some((n, Some(i))) => format!("{}/{n}", i + 1),
                    Some((n, None)) => format!("{n} chỗ"),
                })
            };
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    ui::field("Tìm trong note", query)
                        .w(px(220.0))
                        .auto_focus(true)
                        .on_submit(move |_: &str| {
                            if let Some(a) = api() {
                                a.run(EditorCommand::FindNext);
                            }
                        }),
                )
                .child(ui::muted(status).w(px(72.0)))
                .child(ui::icon_btn("↑", "Kết quả trước", move || {
                    if let Some(a) = api() {
                        a.run(EditorCommand::FindPrevious);
                    }
                }))
                .child(ui::icon_btn("↓", "Kết quả sau", move || {
                    if let Some(a) = api() {
                        a.run(EditorCommand::FindNext);
                    }
                }))
                .child(ui::field("Thay bằng", replace).w(px(180.0)))
                .child(ui::btn(
                    "Thay",
                    crate::ui::Variant::Outline,
                    crate::ui::Size::Sm,
                    move || {
                        if let Some(a) = api() {
                            a.replace(replace.get_untracked());
                        }
                    },
                ))
                .child(ui::btn(
                    "Thay tất cả",
                    crate::ui::Variant::Outline,
                    crate::ui::Size::Sm,
                    move || {
                        if let Some(a) = api() {
                            let n = a.replace_all(replace.get_untracked()).count;
                            store.say(format!("Đã thay {n} chỗ."), false);
                        }
                    },
                ))
                .child(view().flex_1())
                .child(ui::icon_btn("✕", "Đóng thanh tìm", move || {
                    store.finding.set(false)
                }))
        },
    )
}

fn tabs() -> impl IntoElement {
    let store = store();
    when(
        move || {
            (store.tabs.with(|t| t.len() > 1) || store.pinned.with(|p| !p.is_empty()))
                && is_desktop()
        },
        move || {
            scroll()
                .horizontal()
                .flex_shrink_0()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .h(px(36.0))
                        .items_center()
                        .gap_1()
                        .px_2()
                        .child(each(
                            move || store.tabs.get(),
                            |p| p.clone(),
                            move |p, _| {
                                let path = move || p.get();
                                let active = move || {
                                    store
                                        .loaded
                                        .with(|l| l.as_ref().is_some_and(|l| l.path == path()))
                                };
                                let pinned = move || store.pinned.with(|t| t.contains(&path()));
                                let title = move || {
                                    let p = path();
                                    SharedString::from(
                                        store
                                            .notes
                                            .with(|n| {
                                                n.iter()
                                                    .find(|r| r.path == p)
                                                    .map(|r| r.title.clone())
                                            })
                                            .unwrap_or(p),
                                    )
                                };
                                view()
                                    .flex_row()
                                    .items_center()
                                    .rounded(move || theme().radius)
                                    .style_with(
                                        move |s| if active() { s.bg(theme().secondary) } else { s },
                                    )
                                    .child(
                                        ui::row(active, move || store.open(path()))
                                            .max_w(px(220.0))
                                            .accessibility_label(title)
                                            .child(ui::row_label(title)),
                                    )
                                    .child(
                                        when(pinned, move || {
                                            ui::icon_btn("📌", "Bỏ ghim tab", move || {
                                                store.toggle_pin(path())
                                            })
                                        })
                                        .otherwise(
                                            move || {
                                                ui::icon_btn("✕", "Đóng tab", move || {
                                                    store.close_tab(&path())
                                                })
                                            },
                                        ),
                                    )
                            },
                        )),
                )
        },
    )
}

fn banners() -> impl IntoElement {
    let store = store();
    let conflict = move || matches!(store.save_state.get(), SaveState::Conflict(_));
    view()
        .child(when(
            move || store.read_only.get(),
            || {
                ui::banner(
                    "Kho đang được một cửa sổ Corvi khác giữ: bạn chỉ xem, không sửa được ở đây.",
                    false,
                )
            },
        ))
        .child(when(conflict, move || {
            ui::banner(
                "Note này vừa đổi trên đĩa trong lúc bạn sửa. Chưa có gì bị ghi đè.",
                true,
            )
            .child(ui::btn(
                "Giữ bản của tôi",
                Variant::Primary,
                Size::Sm,
                move || store.resolve_keep_mine(),
            ))
            .child(ui::btn(
                "Lưu bản của tôi thành note mới",
                Variant::Outline,
                Size::Sm,
                move || store.resolve_take_disk(true),
            ))
            .child(ui::btn(
                "Dùng bản trên đĩa",
                Variant::Ghost,
                Size::Sm,
                move || store.resolve_take_disk(false),
            ))
        }))
        .child(each(
            move || store.drafts.get(),
            |(p, _)| p.clone(),
            move |d, _| {
                let path = move || d.with(|(p, _)| p.clone());
                ui::banner(
                    move || {
                        SharedString::from(format!(
                            "Có bản nháp chưa lưu của “{}” từ lần trước.",
                            path()
                        ))
                    },
                    false,
                )
                .child(ui::btn(
                    "Khôi phục",
                    Variant::Primary,
                    Size::Sm,
                    move || {
                        let (p, t) = d.get();
                        store.restore_draft(p, t);
                    },
                ))
                .child(ui::btn(
                    "Bỏ bản nháp",
                    Variant::Ghost,
                    Size::Sm,
                    move || store.discard_draft(path()),
                ))
            },
        ))
}

fn status_line() -> impl IntoElement {
    let store = store();
    let state = move || match store.save_state.get() {
        SaveState::Saved => "Đã lưu".into(),
        SaveState::Dirty => "Chưa lưu…".into(),
        SaveState::Saving => "Đang lưu…".into(),
        SaveState::Conflict(_) => "Xung đột: chưa ghi".into(),
        SaveState::Error(e) => SharedString::from(format!("Lỗi lưu: {e}")),
    };
    let dot = move || match store.save_state.get() {
        SaveState::Saved => ui::success(),
        SaveState::Dirty | SaveState::Saving => ui::warning(),
        _ => theme().destructive,
    };
    when(
        move || store.loaded.with(Option::is_some),
        move || {
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .h(px(28.0))
                .px_4()
                .border_t_1()
                .border_color(move || theme().border)
                .child(
                    ui::muted(move || SharedString::from(store.open_path().unwrap_or_default()))
                        .flex_1()
                        .number_of_lines(1),
                )
                .child(
                    view()
                        .size(px(6.0))
                        .rounded_full()
                        .bg(dot)
                        .transition_colors()
                        .duration(ui::motion::FAST),
                )
                .child(ui::muted(move || {
                    let c = store.words.get();
                    SharedString::from(format!(
                        "{} từ · {} ký tự · {} phút đọc",
                        c.words,
                        c.chars,
                        c.minutes()
                    ))
                }))
                .child(ui::muted(state).accessibility_live_region(|| nsh_core::LiveRegion::Polite))
                .child(when(
                    move || matches!(store.save_state.get(), SaveState::Error(_)),
                    move || {
                        ui::btn(
                            "Thử lại",
                            crate::ui::Variant::Outline,
                            crate::ui::Size::Sm,
                            move || {
                                let t = store.current_text();
                                store.edited(&t);
                            },
                        )
                    },
                ))
                .child(ui::icon_btn("⟲", "Lịch sử phiên bản", move || {
                    store.overlay.set(Overlay::History)
                }))
                .child(ui::icon_btn("✎", "Đổi tên", move || {
                    store.overlay.set(Overlay::Rename)
                }))
                .child(ui::icon_btn(
                    "🗑",
                    "Chuyển vào thùng rác",
                    move || commands::run(store, "trash-note"),
                ))
        },
    )
}

/// Vietnamese name of a property kind, for hints and errors.
pub(crate) fn kind_name(kind: &str) -> &'static str {
    match kind {
        "number" => "số",
        "date" => "ngày (YYYY-MM-DD)",
        "checkbox" => "true hoặc false",
        "list" => "danh sách, cách nhau bằng dấu phẩy",
        _ => "chữ",
    }
}

/// Sets or removes one property of the open note, through the editor.
fn edit_prop(store: Store, edit: FileEdit) {
    let Some(path) = store.open_path() else { return };
    store.spawn(async move {
        store.edit_file(path, edit).await;
    });
}

/// The open note's frontmatter, editable by kind. Every edit changes one key
/// and keeps the other bytes (`md::set_field` / `md::remove_field`).
fn properties() -> impl IntoElement {
    let store = store();
    let i = store.inspector;
    let locked = move || store.read_only.get() || i.with(|i| i.yaml_error.is_some());
    let new_key = signal(String::new());
    let new_value = signal(String::new());
    let add = move || {
        let key = new_key.get_untracked().trim().to_owned();
        if key.is_empty() {
            return;
        }
        if !md::is_key(&key) {
            store.say(format!("“{key}” không dùng được làm tên thuộc tính (không chứa “:”, không bắt đầu bằng ký hiệu)."), true);
            return;
        }
        if i.with_untracked(|i| i.props.iter().any(|(k, _)| *k == key)) {
            store.say(format!("Note đã có thuộc tính “{key}”."), true);
            return;
        }
        let value = md::parse_input("null", &new_value.get_untracked()).unwrap_or(md::Value::Null);
        edit_prop(store, FileEdit::Set(key, value));
        new_key.set(String::new());
        new_value.set(String::new());
    };
    view()
        .child(when(
            move || i.with(|i| i.yaml_error.is_some()),
            move || {
                text(move || {
                    SharedString::from(format!(
                        "YAML lỗi, giữ nguyên tệp: {}",
                        i.with(|i| i.yaml_error.clone().unwrap_or_default())
                    ))
                })
                .text_xs()
                .px_2()
                .text_color(move || theme().destructive)
            },
        ))
        .child(when(
            move || i.with(|i| i.props.is_empty() && i.yaml_error.is_none()),
            || ui::muted("Không có.").px_2(),
        ))
        .child(each(
            move || i.with(|i| i.props.clone()),
            // The value is part of the key: a row is made again when its value
            // changes, so its draft never outlives what it was a draft of.
            |(k, v)| (k.clone(), v.kind(), v.display()),
            move |p, _| prop_row(store, p.get_untracked(), locked),
        ))
        .child(when(
            move || i.with(|i| i.times.is_some()),
            move || {
                let t = move |f: fn(&(String, String)) -> String| {
                    i.with(|i| i.times.as_ref().map(f).unwrap_or_default())
                };
                view()
                    .px_2()
                    .py_0p5()
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(ui::muted("tạo lúc").w(px(84.0)))
                            .child(ui::muted(move || SharedString::from(t(|t| t.0.clone())))),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(ui::muted("sửa lúc").w(px(84.0)))
                            .child(ui::muted(move || SharedString::from(t(|t| t.1.clone())))),
                    )
            },
        ))
        .child(when(
            move || !locked(),
            move || {
                view()
                    .flex_row()
                    .gap_1()
                    .px_2()
                    .pt_1()
                    .child(
                        ui::field("Tên mới", new_key)
                            .flex_1()
                            .min_w(px(0.0))
                            .h_7()
                            .px_2()
                            .text_xs()
                            .test_id("prop-new-key")
                            .on_submit(move |_: &str| add()),
                    )
                    .child(
                        ui::field("Giá trị", new_value)
                            .flex_1()
                            .min_w(px(0.0))
                            .h_7()
                            .px_2()
                            .text_xs()
                            .test_id("prop-new-value")
                            .on_submit(move |_: &str| add()),
                    )
                    .child(ui::icon_btn("+", "Thêm thuộc tính", add))
            },
        ))
}

fn prop_row(
    store: Store,
    (key, value): (String, md::Value),
    locked: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let kind = value.kind();
    let editor = match &value {
        md::Value::Bool(on) => {
            let (on, k) = (*on, key.clone());
            ui::check(
                move || on,
                "Bật/tắt",
                move || edit_prop(store, FileEdit::Set(k.clone(), md::Value::Bool(!on))),
            )
            .accessibility_label(key.clone())
            .disabled(locked)
            .into_element()
        }
        md::Value::Raw(_) => ui::muted("Cấu trúc YAML lồng, sửa trong nguồn (⌘⇧M).")
            .flex_1()
            .into_element(),
        v => {
            let shown = v.display();
            let draft = signal(shown.clone());
            let committed = signal(shown.clone());
            let key2 = key.clone();
            let commit = move || {
                let text = draft.get_untracked();
                if text == committed.get_untracked() {
                    return;
                }
                committed.set(text.clone());
                match md::parse_input(kind, &text) {
                    Some(v) => edit_prop(store, FileEdit::Set(key2.clone(), v)),
                    None => {
                        // Back to what the file holds, so the field never shows an unsaved value.
                        draft.set(shown.clone());
                        committed.set(shown.clone());
                        store.say(
                            format!("“{key2}” cần {}: “{text}” không hợp lệ.", kind_name(kind)),
                            true,
                        );
                    }
                }
            };
            let commit2 = commit.clone();
            ui::field(
                match kind {
                    "date" => "YYYY-MM-DD",
                    "list" => "a, b, c",
                    _ => "Trống",
                },
                draft,
            )
            .flex_1()
            .min_w(px(0.0))
            .h_7()
            .px_2()
            .text_xs()
            .test_id(&format!("prop-{key}"))
            .disabled(locked)
            .on_submit(move |_: &str| commit())
            .on_blur(commit2)
            .into_element()
        }
    };
    let k = key.clone();
    let link = match &value {
        md::Value::Text(t) => md::link_of(t),
        _ => None,
    };
    let list = match &value {
        md::Value::List(l) => Some(l.clone()),
        _ => None,
    };
    let current = value.display();
    let choices = {
        let key = key.clone();
        move || {
            store.inspector.with(|i| {
                i.choices
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default()
            })
        }
    };
    let selectable = matches!(kind, "text" | "list" | "null");
    let pick = stored((key.clone(), list.clone(), current.clone()));
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .py_0p5()
        .child(ui::muted(SharedString::from(key.clone())).w(px(84.0)).number_of_lines(1))
        .child(editor)
        .child(when({
            let has = link.is_some();
            move || has
        }, {
            let link = link.clone();
            move || {
                let url = link.clone().unwrap_or_default();
                let what = if url.starts_with("mailto:") {
                    "Gửi email"
                } else if url.starts_with("tel:") {
                    "Gọi số này"
                } else {
                    "Mở trang web"
                };
                ui::icon_btn("↗", what, move || {
                    let url = url.clone();
                    store.spawn(async move {
                        if !open_url(url.clone()).await {
                            store.say(format!("Không mở được {url}"), true);
                        }
                    });
                })
            }
        }))
        .child(when(
            {
                let choices = choices.clone();
                move || selectable && !locked() && !choices().is_empty()
            },
            move || {
                let choices = choices.clone();
                nsh_base::menu()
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
                        ui::muted("▾")
                            .w(px(20.0))
                            .text_center()
                            .label(format!("Chọn giá trị đã dùng cho {}", pick.with(|p| p.0.clone()))),
                    )
                    .child(each(
                        choices,
                        |c| c.clone(),
                        move |c, _| {
                            let on = move || {
                                pick.with(|(_, list, cur)| match list {
                                    Some(l) => l.contains(&c.get()),
                                    None => *cur == c.get(),
                                })
                            };
                            nsh_base::menu_item()
                                .on_select(move || {
                                    let (key, list, _) = pick.get();
                                    let v = c.get();
                                    let value = match list {
                                        // A list is a multi-select: a choice goes in or out.
                                        Some(mut l) => {
                                            if let Some(i) = l.iter().position(|x| *x == v) {
                                                l.remove(i);
                                            } else {
                                                l.push(v);
                                            }
                                            md::Value::List(l)
                                        }
                                        None => md::parse_input("null", &v).unwrap_or(md::Value::Text(v)),
                                    };
                                    edit_prop(store, FileEdit::Set(key, value));
                                })
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .hover(|s| s.bg(move || theme().accent))
                                .focus(|s| s.bg(move || theme().accent))
                                .child(
                                    text(move || SharedString::from(format!("{} {}", if on() { "✓" } else { "  " }, c.get())))
                                        .text_sm(),
                                )
                        },
                    ))
            },
        ))
        .child(when(
            move || !locked(),
            move || {
                let k = k.clone();
                ui::icon_btn("×", format!("Xóa thuộc tính {k}"), move || {
                    edit_prop(store, FileEdit::Remove(k.clone()))
                })
            },
        ))
}

/// Outline, properties, backlinks and the links out of the open note.
pub fn inspector() -> View {
    let store = store();
    let i = store.inspector;
    view().bg(move || theme().sidebar).child(
        scroll().flex_1().child(
            view()
                .px_2()
                .pb_6()
                .child(ui::section("MỤC LỤC"))
                .child(when(
                    move || i.with(|i| i.outline.is_empty()),
                    || ui::muted("Chưa có tiêu đề.").px_2(),
                ))
                .child(each(
                    move || i.with(|i| i.outline.clone()),
                    |h| (h.line, h.text.clone()),
                    move |h, _| {
                        ui::row(
                            || false,
                            move || {
                                let line = h.with(|h| h.line);
                                if let Some(s) = store.rich.get() {
                                    rich::go_to_heading(
                                        &s,
                                        i.with(|i| i.outline.iter().position(|o| o.line == line))
                                            .unwrap_or(0),
                                    );
                                } else if let Some(api) = store.editor.api::<nsh_base::EditorApi>()
                                {
                                    api.go_to_line(h.with(|h| h.line as u32 + 1));
                                    api.focus();
                                }
                            },
                        )
                        .child(
                            view().w(move || {
                                px((h.with(|h| h.level).saturating_sub(1)) as f32 * 10.0)
                            }),
                        )
                        .child(ui::row_label(move || {
                            SharedString::from(h.with(|h| h.text.clone()))
                        }))
                    },
                ))
                .child(ui::section("THUỘC TÍNH"))
                .child(properties())
                .child(ui::section(move || {
                    SharedString::from(format!(
                        "LIÊN KẾT NGƯỢC ({})",
                        i.with(|i| i.backlinks.len())
                    ))
                }))
                .child(when(
                    move || i.with(|i| i.backlinks.is_empty()),
                    || ui::muted("Chưa note nào trỏ tới đây.").px_2(),
                ))
                .child(each(
                    move || i.with(|i| i.backlinks.clone()),
                    |b| (b.src.clone(), b.line),
                    move |b, _| {
                        ui::row(|| false, move || store.open(b.with(|b| b.src.clone())))
                            .flex_col()
                            .items_start()
                            .py_1()
                            .child(ui::row_label(move || {
                                SharedString::from(b.with(|b| b.src_title.clone()))
                            }))
                            .child(
                                ui::muted(move || {
                                    SharedString::from(b.with(|b| b.context.clone()))
                                })
                                .number_of_lines(2),
                            )
                    },
                ))
                .child(ui::section("LIÊN KẾT RA"))
                .child(each(
                    move || i.with(|i| i.outgoing.clone()),
                    |(t, line, _)| (t.clone(), *line),
                    move |o, _| {
                        let label = move || {
                            o.with(|(t, _, r)| match r {
                                Resolved::One(_) => SharedString::from(t.clone()),
                                Resolved::Ambiguous(_) => format!("{t} — trùng tên").into(),
                                Resolved::Missing => format!("{t} — chưa có, bấm để tạo").into(),
                            })
                        };
                        ui::row(
                            || false,
                            move || store.follow(o.with(|(t, _, _)| t.clone())),
                        )
                        .child(ui::row_label(label))
                    },
                ))
                .child(local_graph()),
        ),
    )
}

/// The notes near the open one, drawn as a small graph: the note in the
/// middle, its links around it, theirs further out. A press on a name opens it.
fn local_graph() -> impl IntoElement {
    let store = store();
    let depth = signal(1_usize);
    let data = signal((Vec::<(String, String, usize)>::new(), Vec::<(usize, usize)>::new()));
    let width = signal(220.0_f32);
    const H: f32 = 220.0;
    effect(move || {
        let d = depth.get();
        store.save_state.with(|_| ());
        let Some(path) = store.loaded.with(|l| l.as_ref().map(|l| l.path.clone())) else { return };
        spawn(async move {
            let g = store.local_graph(path, d).await;
            data.set(g);
        });
    });
    // Where each node sits: rings by distance, spread evenly.
    let spots = move || {
        let w = width.get();
        data.with(|(nodes, _)| {
            let (cx, cy) = (w / 2.0, H / 2.0);
            let r = w.min(H) / 2.0 - 18.0;
            let ring = |d: usize| nodes.iter().filter(|n| n.2 == d).count().max(1) as f32;
            let mut seen = [0usize; 3];
            nodes
                .iter()
                .map(|n| {
                    if n.2 == 0 {
                        return (cx, cy);
                    }
                    let d = n.2.min(2);
                    let i = seen[d] as f32;
                    seen[d] += 1;
                    let a = std::f32::consts::TAU * i / ring(n.2) - std::f32::consts::FRAC_PI_2 + if d == 2 { 0.4 } else { 0.0 };
                    let rr = if d == 1 && depth.get() > 1 { r * 0.5 } else { r };
                    (cx + rr * a.cos(), cy + rr * a.sin())
                })
                .collect::<Vec<_>>()
        })
    };
    let pick = |c: AdaptiveColor| if dark() { c.dark } else { c.light };
    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .child(ui::section("ĐỒ THỊ CỤC BỘ").flex_1())
                .child(
                    ui::btn(move || SharedString::from(format!("Độ sâu {}", depth.get())), Variant::Ghost, Size::Sm, move || {
                        depth.update(|d| *d = if *d == 1 { 2 } else { 1 })
                    })
                    .accessibility_label("Đổi độ sâu đồ thị"),
                ),
        )
        .child(when(
            move || data.with(|(n, _)| n.len() <= 1),
            || ui::muted("Note này chưa liên kết với note nào.").px_2(),
        ))
        .child(when(
            move || data.with(|(n, _)| n.len() > 1),
            move || {
                view()
                    .h(px(H))
                    .mx_2()
                    .rounded(move || theme().radius)
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
                    .child(
                        canvas(move || {
                            let at = spots();
                            let (edge, dot, center) = (pick(theme().border), pick(theme().muted_foreground), pick(theme().primary));
                            let mut p = Painter::new().stroke_color(edge).line_width(1.0);
                            data.with(|(_, edges)| {
                                for (a, b) in edges {
                                    if let (Some(a), Some(b)) = (at.get(*a), at.get(*b)) {
                                        p = std::mem::take(&mut p).begin_path().move_to(a.0, a.1).line_to(b.0, b.1).stroke();
                                    }
                                }
                            });
                            for (i, (x, y)) in at.iter().enumerate() {
                                let c = if i == 0 { center } else { dot };
                                p = p.fill_color(c).begin_path().arc(*x, *y, if i == 0 { 5.0 } else { 3.5 }, 0.0, std::f32::consts::TAU).fill();
                            }
                            p
                        })
                        .absolute()
                        .inset(px(0.0))
                        .accessible(false),
                    )
                    .child(each(
                        move || data.with(|(n, _)| n.iter().cloned().enumerate().skip(1).collect::<Vec<_>>()),
                        |(_, n)| n.0.clone(),
                        move |n, _| {
                            let spot = move || {
                                let i = n.with(|(i, _)| *i);
                                spots().get(i).copied().unwrap_or_default()
                            };
                            ui::row(|| false, move || store.open(n.with(|(_, n)| n.0.clone())))
                                .absolute()
                                .left(move || px((spot().0 - 45.0).max(0.0)))
                                .top(move || px(spot().1 + 4.0))
                                .w(px(90.0))
                                .h(px(20.0))
                                .px_1()
                                .justify_center()
                                .child(
                                    text(move || SharedString::from(n.with(|(_, n)| n.1.clone())))
                                        .text_xs()
                                        .number_of_lines(1)
                                        .text_color(move || theme().foreground),
                                )
                        },
                    ))
            },
        ))
}
