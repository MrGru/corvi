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
    // Only a change of lock remakes the editor, not every inspector refresh.
    let locked = computed(move || store.locked());
    view()
        .flex_1()
        .bg(move || theme().background)
        .child(tabs())
        .child(note_bar())
        .child(find_bar())
        .child(banners())
        .child(cover())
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
            if store.reading.get() || locked.get() {
                store.set_rich(None);
                return reader().into_element();
            }
            // Find and replace work on the source.
            if store.source.get() || store.finding.get() {
                store.set_rich(None);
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
    // Folds by heading, the same keys as the visual editor's.
    let sections = move |text: &str| -> Vec<(nsh_base::EditorFoldRange, String)> {
        let heads = md::parse(text, "").headings;
        let last = text.lines().count().saturating_sub(1);
        let mut seen = Vec::new();
        heads
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let end = heads[i + 1..]
                    .iter()
                    .find(|o| o.level <= h.level)
                    .map_or(last, |o| o.line.saturating_sub(1));
                let key = rich::heading_key(&h.text, &mut seen);
                (
                    nsh_base::EditorFoldRange::new(h.line as u32, end.max(h.line) as u32),
                    key,
                )
            })
            .filter(|(r, _)| r.end_line > r.start_line)
            .collect()
    };
    let fold_path = path.clone();
    let saved = store.fold_keys(&path);
    let first: Vec<_> = sections(&initial)
        .into_iter()
        .filter(|(_, k)| saved.contains(k))
        .map(|(r, _)| r)
        .collect();
    if !first.is_empty() {
        store.spawn(async move {
            // The api answers once the editor is mounted.
            timer(std::time::Duration::from_millis(30)).await;
            if let Some(api) = store.editor.api::<nsh_base::EditorApi>() {
                api.set_folds(first);
            }
        });
    }
    let text_now = signal(initial.clone());
    let heads = signal(heading_lines(&initial));
    editor()
        .default_value(Some(SharedString::from(initial)))
        .language("md")
        .fold_ranges(move || {
            Some(text_now.with(|t| sections(t).into_iter().map(|(r, _)| r).collect()))
        })
        .on_fold_change(move |folds: &Vec<nsh_base::EditorFoldRange>| {
            let keys = store.text_with(|t| {
                sections(t)
                    .into_iter()
                    .filter(|(r, _)| folds.iter().any(|f| f.start_line == r.start_line))
                    .map(|(_, k)| k)
                    .collect()
            });
            store.set_fold_keys(&fold_path, keys);
        })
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
        .on_change(move |value: &SharedString| {
            store.edited(value);
            // Heading lines move with the text; the folds' ranges follow,
            // 400 ms after the last key and only when the heading lines
            // changed: handing the editor new ranges costs a relayout.
            // Heading lines move with the text; the folds' ranges follow,
            // only when the heading lines changed: handing the editor new
            // ranges costs a relayout, and a task per key slows typing.
            let now = heading_lines(value);
            if heads.with_untracked(|h| *h != now) {
                heads.set(now);
                text_now.set(value.to_string());
            }
        })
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

/// The lines that start with `#` and what they say: when these are the
/// same, a note's heading sections are too.
fn heading_lines(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with('#'))
        .map(|(i, l)| (i, l.to_owned()))
        .collect()
}

/// The note as it reads, edited in place (Notion-style): `# `, `- `, `[ ] `,
/// `**…**` and the like become formatting as they are typed; Mod-click
/// follows a link. The file stays Markdown (`rich`).
fn rich_note(path: String, initial: String) -> impl IntoElement {
    let store = store();
    let session = rich::session_with(
        &initial,
        move |href, pos| open_href(store, href, pos),
        nsh_base::rich_editor::view::NodeViews::new()
            .with("paragraph", std::sync::Arc::new(EmbedParagraph)),
    );
    let folded = store.fold_keys(&path);
    if !folded.is_empty() {
        rich::set_folds(&session, &folded);
    }
    store.set_rich(Some(session.clone()));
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
    let slash = slash_menu(&session);
    let links = link_menu(&session);
    let grip = block_grip(&session);
    let table = session.clone();
    let editor = rich_editor()
        .editor(session.clone())
        .editable(move || !store.read_only.get())
        .placeholder(format!(
            "Viết vào “{path}”… # tiêu đề, - danh sách, [ ] việc, [[ liên kết"
        ))
        .auto_focus(is_desktop())
        .classes(rich_classes())
        .auto_correct(move || store.settings.with(|s| s.spellcheck))
        .content_layer(grip)
        // The Markdown is made when the text is read (a save, the word
        // count), not per key: a 1 MB note takes ~15 ms to write.
        .on_change(move |_: &RichEditorChange| store.rich_edited())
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
        .self_center();
    view().flex_1().w_full().child(table_bar(&table)).child(
        view()
            .flex_1()
            .w_full()
            .child(editor)
            .child(slash)
            .child(links),
    )
}

/// A grip beside the block the caret is in: dragged, the block (a list
/// item with what is nested in it) moves to where it is let go. By
/// keyboard: Alt+Shift+↑/↓ (Chuyển khối lên/xuống).
fn block_grip(session: &nsh_base::rich_editor::view::EditorSession) -> impl IntoElement {
    use nsh_base::rich_editor::view::SessionEventKind;
    let at = signal(None::<(usize, f32)>);
    let listen = session.clone();
    let place = std::sync::Arc::new(move || {
        let place = rich::block_at_caret(&listen)
            .and_then(|p| listen.node_rect(p).map(|r| (p, r.origin.y.0)));
        if at.get_untracked() != place {
            at.set(place);
        }
    });
    let on_tr = place.clone();
    let sub = session.on(
        SessionEventKind::Transaction,
        std::sync::Arc::new(move |_| on_tr()),
    );
    // Once laid out, before the first edit or caret move.
    spawn(async move {
        timer(std::time::Duration::from_millis(60)).await;
        place();
    });
    let off = session.clone();
    cleanup(move || off.off(sub));
    let s = stored(session.clone());
    when(
        move || at.get().is_some(),
        move || {
            view()
                .absolute()
                .left(px(2.0))
                .top(move || px(at.get().map_or(0.0, |a| a.1) + 2.0))
                .size(px(20.0))
                .items_center()
                .justify_center()
                .rounded(move || theme().radius)
                .hover(|st| st.bg(move || theme().accent))
                .label("Kéo để chuyển khối")
                .claim_touches(TouchClaim::on_start())
                .on_responder_grant(move |e: &ResponderEvent| {
                    if let Some((p, _)) = at.get_untracked() {
                        s.get().drag_block(p, e.page);
                    }
                })
                .on_responder_move(move |e: &ResponderEvent| s.get().drag_to(e.page))
                .on_responder_release(move |_: &ResponderEvent| s.get().end_drag())
                .on_responder_terminate(move |_: &ResponderEvent| s.get().end_drag())
                .child(
                    text("⠿")
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                )
        },
    )
}

/// While the caret is in a table: rows, columns and the column's alignment
/// (what `| :-: |` stores). The grips on the table move rows and columns.
fn table_bar(session: &nsh_base::rich_editor::view::EditorSession) -> impl IntoElement {
    use nsh_base::rich_editor::{
        commands::BoxCommand,
        tables::commands::{add_column_after, add_row_after, delete_column, delete_row},
        view::SessionEventKind,
    };
    let inside = signal(false);
    let listen = session.clone();
    let sub = session.on(
        SessionEventKind::Transaction,
        std::sync::Arc::new(move |_| inside.set(rich::in_table(&listen))),
    );
    let off = session.clone();
    cleanup(move || off.off(sub));
    let s = stored(session.clone());
    let act = move |label: &'static str, c: fn() -> BoxCommand| {
        ui::btn(label, Variant::Ghost, Size::Sm, move || {
            let s = s.get();
            s.run(&c());
            s.focus();
        })
    };
    let align = move |label: &'static str, name: &'static str, to: Option<&'static str>| {
        ui::icon_btn(label, name, move || rich::align_columns(&s.get(), to))
    };
    when(
        move || inside.get(),
        move || {
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .px_6()
                .py_1()
                .border_b_1()
                .border_color(move || theme().border)
                .role(AccessibilityRole::Toolbar)
                .label("Bảng")
                .bind_motion(&motion().entering(ui::motion::popup_enter()))
                .child(ui::muted("Bảng").mr_2())
                .child(act("+ Hàng", add_row_after))
                .child(act("+ Cột", add_column_after))
                .child(act("− Hàng", delete_row))
                .child(act("− Cột", delete_column))
                .child(
                    view()
                        .w(px(1.0))
                        .h(px(16.0))
                        .mx_2()
                        .bg(move || theme().border),
                )
                .child(align("⇤", "Căn trái", Some("left")))
                .child(align("↔", "Căn giữa", Some("center")))
                .child(align("⇥", "Căn phải", Some("right")))
                .child(align("–", "Bỏ căn lề", None))
        },
    )
}

/// The `/` menu: while a `/query` is typed, the blocks it matches, by the
/// caret; arrows move the choice, Enter or Tab (or a press) makes it.
fn slash_menu(session: &nsh_base::rich_editor::view::EditorSession) -> impl IntoElement {
    use nsh_base::rich_editor::{
        extensions::suggestion::set_suggestion_open, view::SessionEventKind,
    };
    let open = signal(None::<(String, f32, f32)>);
    let pick = signal(0_usize);
    let seen = signal(0_u64);
    let chosen = signal(None::<rich::Block>);
    let listen = session.clone();
    let sub = session.on(
        SessionEventKind::Transaction,
        std::sync::Arc::new(move |_| {
            let Some((q, from, key, count)) = rich::slash_query(&listen.state()) else {
                if open.with_untracked(Option::is_some) {
                    open.set(None);
                }
                return;
            };
            let items = rich::slash_matches(&q);
            let was = open.get_untracked();
            if was.as_ref().map(|w| &w.0) != Some(&q) {
                pick.set(0);
            }
            let (x, y) = listen.coords_at_pos(from).map_or((24.0, 24.0), |b| {
                (b.origin.x.0, b.origin.y.0 + b.size.height.0 + 4.0)
            });
            open.set(Some((q, x, y)));
            if was.is_none() {
                // A count from an earlier `/` is not a key for this one.
                seen.set(count);
            } else if count != seen.get_untracked() {
                seen.set(count);
                let n = items.len().max(1);
                match key.as_deref() {
                    Some("ArrowDown") => pick.update(|p| *p = (*p + 1) % n),
                    Some("ArrowUp") => pick.update(|p| *p = (*p + n - 1) % n),
                    Some("Enter" | "Tab") => {
                        chosen.set(items.get(pick.get_untracked()).map(|(b, _)| *b))
                    }
                    _ => {}
                }
            }
        }),
    );
    let off = session.clone();
    cleanup(move || off.off(sub));
    let run = session.clone();
    effect(move || {
        if let Some(b) = chosen.get() {
            chosen.set(None);
            rich::apply_block(&run, b);
        }
    });
    // With nothing to pick, Enter and the arrows go back to the text.
    let tell = session.clone();
    effect(move || {
        let has = open.with(|o| {
            o.as_ref()
                .map(|(q, _, _)| !rich::slash_matches(q).is_empty())
        });
        if let Some(has) = has {
            tell.run(&set_suggestion_open(rich::SLASH, has));
        }
    });
    let items = move || {
        open.with(|o| {
            o.as_ref()
                .map(|(q, _, _)| rich::slash_matches(q))
                .unwrap_or_default()
        })
    };
    when(
        move || !items().is_empty(),
        move || {
            ui::popup_surface()
                .absolute()
                .left(move || px(open.with(|o| o.as_ref().map_or(0.0, |o| o.1))))
                .top(move || px(open.with(|o| o.as_ref().map_or(0.0, |o| o.2))))
                .w(px(240.0))
                .py_1()
                .role(AccessibilityRole::Menu)
                .label("Chèn khối")
                .bind_motion(&motion().entering(ui::motion::popup_enter()))
                .child(each(
                    items,
                    |(b, _)| format!("{b:?}"),
                    move |item, index| {
                        let selected = move || index.get() == pick.get();
                        ui::row(selected, move || chosen.set(Some(item.get().0)))
                            .mx_1()
                            .role(AccessibilityRole::Menuitem)
                            .child(ui::row_label(move || SharedString::from(item.get().1)))
                    },
                ))
        },
    )
}

/// The `[[` menu: while `[[query` is typed, the notes it names (as the
/// quick switcher finds them), each with its folder so two notes of one
/// name tell apart; Enter, Tab or a press links the chosen one.
fn link_menu(session: &nsh_base::rich_editor::view::EditorSession) -> impl IntoElement {
    use nsh_base::rich_editor::{
        extensions::suggestion::set_suggestion_open, view::SessionEventKind,
    };
    let store = store();
    let open = signal(None::<(String, f32, f32)>);
    let found = signal(Vec::<corvi_core::index::NoteRow>::new());
    let pick = signal(0_usize);
    let seen = signal(0_u64);
    let chosen = signal(None::<corvi_core::index::NoteRow>);
    let listen = session.clone();
    let sub = session.on(
        SessionEventKind::Transaction,
        std::sync::Arc::new(move |_| {
            let Some((q, from, key, count)) = rich::menu_query(&listen.state(), rich::WIKI) else {
                if open.with_untracked(Option::is_some) {
                    open.set(None);
                }
                return;
            };
            let was = open.get_untracked();
            if was.as_ref().map(|w| &w.0) != Some(&q) {
                pick.set(0);
                let query = q.clone();
                store.spawn(async move {
                    let rows = store.switch(query.clone()).await;
                    // A newer query may have come meanwhile.
                    if open.with_untracked(|o| o.as_ref().is_some_and(|o| o.0 == query)) {
                        found.set(rows.into_iter().take(8).collect());
                    }
                });
            }
            let (x, y) = listen.coords_at_pos(from).map_or((24.0, 24.0), |b| {
                (b.origin.x.0, b.origin.y.0 + b.size.height.0 + 4.0)
            });
            open.set(Some((q, x, y)));
            if was.is_none() {
                seen.set(count);
            } else if count != seen.get_untracked() {
                seen.set(count);
                let n = found.with_untracked(Vec::len).max(1);
                match key.as_deref() {
                    Some("ArrowDown") => pick.update(|p| *p = (*p + 1) % n),
                    Some("ArrowUp") => pick.update(|p| *p = (*p + n - 1) % n),
                    Some("Enter" | "Tab") => {
                        chosen.set(found.with_untracked(|f| f.get(pick.get_untracked()).cloned()))
                    }
                    _ => {}
                }
            }
        }),
    );
    let off = session.clone();
    cleanup(move || off.off(sub));
    let run = session.clone();
    effect(move || {
        if let Some(row) = chosen.get() {
            chosen.set(None);
            let stem = row
                .path
                .rsplit('/')
                .next()
                .unwrap_or(&row.path)
                .trim_end_matches(".md");
            // The file's name is enough unless another note has it too.
            let twins = store.notes.with_untracked(|n| {
                n.iter()
                    .filter(|r| {
                        r.path.rsplit('/').next().map(|f| f.trim_end_matches(".md")) == Some(stem)
                    })
                    .count()
            });
            let target = if twins > 1 {
                row.path.trim_end_matches(".md")
            } else {
                stem
            };
            rich::apply_link(&run, target, &row.title);
        }
    });
    let shown = move || open.with(Option::is_some) && found.with(|f| !f.is_empty());
    let tell = session.clone();
    effect(move || {
        if open.with(Option::is_some) {
            tell.run(&set_suggestion_open(rich::WIKI, shown()));
        }
    });
    when(shown, move || {
        ui::popup_surface()
            .absolute()
            .left(move || px(open.with(|o| o.as_ref().map_or(0.0, |o| o.1))))
            .top(move || px(open.with(|o| o.as_ref().map_or(0.0, |o| o.2))))
            .w(px(300.0))
            .py_1()
            .role(AccessibilityRole::Menu)
            .label("Liên kết tới note")
            .bind_motion(&motion().entering(ui::motion::popup_enter()))
            .child(each(
                move || found.get(),
                |r| r.path.clone(),
                move |row, index| {
                    let selected = move || index.get() == pick.get();
                    ui::row(selected, move || chosen.set(Some(row.get())))
                        .mx_1()
                        .role(AccessibilityRole::Menuitem)
                        .accessibility_label(move || {
                            Some(SharedString::from(row.with(|r| r.title.clone())))
                        })
                        .child(
                            ui::row_label(move || {
                                SharedString::from(row.with(|r| r.title.clone()))
                            })
                            .flex_1(),
                        )
                        .child(ui::muted(move || {
                            SharedString::from(row.with(|r| {
                                r.path
                                    .rsplit_once('/')
                                    .map(|(f, _)| f.to_owned())
                                    .unwrap_or_default()
                            }))
                        }))
                },
            ))
    })
}

/// An expanded embed without its quote and its `**name**` line: the line
/// above it in the editor already names it, and the box frames it.
fn unquote_embed(expanded: &str) -> String {
    let lines: Vec<&str> = expanded
        .lines()
        .map(|l| {
            l.strip_prefix("> ")
                .or_else(|| l.strip_prefix('>'))
                .unwrap_or(l)
        })
        .collect();
    let skip = usize::from(lines.first().is_some_and(|l| l.starts_with("**")));
    lines[skip..].join("\n").trim().to_owned()
}

/// Paragraphs as the editor draws them; one that holds only
/// `![[view:Name]]` or `![[query:…]]` also shows the view's rows or the
/// query's notes under it, read again whenever the index changes, so they
/// follow edits made anywhere.
struct EmbedParagraph;

impl nsh_base::rich_editor::view::NodeView for EmbedParagraph {
    fn create(
        &self,
        cx: &nsh_base::rich_editor::view::NodeViewCx,
        _node: &nsh_base::rich_editor::model::Node,
    ) -> AnyElement {
        let content = cx.take_content();
        let node = cx.node();
        // Kept across edits (`update`): the embed follows the node.
        let target = computed(move || rich::embedded(&node.get()));
        let store = store();
        let source = signal(None::<String>);
        effect(move || {
            store.index_rev.get();
            let Some(t) = target.get() else {
                return;
            };
            store.spawn(async move {
                if let Some(x) = store.expand_embeds(format!("![[{t}]]")).await {
                    source.set(Some(md::for_reading(&unquote_embed(&x))));
                }
            });
        });
        view()
            .flex_1()
            .gap_2()
            .children(content)
            .child(when(
                move || target.with(Option::is_some),
                move || {
                    text_view()
                        .markdown(move || source.get().map(SharedString::from))
                        .selectable(true)
                        .on_link_press(move |e: &TextViewLinkPressEvent| {
                            open_href(store, e.url.to_string(), 0)
                        })
                        .gap_2()
                        .text_sm()
                        .text_color(move || theme().foreground)
                        .p_3()
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().muted.opacity(0.3))
                        .test_id("embed-live")
                },
            ))
            .into_element()
    }

    fn update(
        &self,
        _node: &nsh_base::rich_editor::model::Node,
        _decorations: &[nsh_base::rich_editor::state::Decoration],
    ) -> bool {
        true
    }

    fn editable_content_slot(&self) -> bool {
        true
    }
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
    c.content = Some("px-6 pt-10 pb-8 gap-2".into());
    c.task_checkbox = Some(
        "size-4 mt-1 mr-2 rounded border border-input checked:bg-primary checked:border-primary"
            .into(),
    );
    c.task_checkmark = Some("text-primary-foreground".into());
    c.bullet_marker = Some("text-muted-foreground".into());
    c.ordered_marker = Some("text-muted-foreground".into());
    c.nodes = map(&[
        ("heading", "font-semibold mt-3"),
        ("heading[level=1]", "text-3xl font-bold mt-2 mb-1"),
        ("heading[level=2]", "text-2xl mt-5"),
        ("heading[level=3]", "text-xl"),
        ("heading[level=4]", "text-lg"),
        (
            "blockquote",
            "border-l-4 border-border pl-4 text-muted-foreground",
        ),
        // `> [!kind]` callouts, by family (`rich::callout_family`).
        (
            "blockquote[callout=info]",
            "border-primary bg-primary/10 text-foreground rounded-r-md py-2 pr-4",
        ),
        (
            "blockquote[callout=tip]",
            "border-success bg-success/10 text-foreground rounded-r-md py-2 pr-4",
        ),
        (
            "blockquote[callout=warning]",
            "border-warning bg-warning/10 text-foreground rounded-r-md py-2 pr-4",
        ),
        (
            "blockquote[callout=danger]",
            "border-destructive bg-destructive/10 text-foreground rounded-r-md py-2 pr-4",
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
        (
            "link[href=hl:]",
            "no-underline bg-mark text-mark-foreground rounded-sm",
        ),
        ("link[href=fn:]", "no-underline text-xs font-semibold"),
        ("link[href=fnd:]", "no-underline text-xs font-semibold"),
    ]);
    c
}

/// Opens what a link in the note points at: another note (`wiki:` target
/// or a relative `.md` path) or, for a web address, the browser.
fn open_href(store: Store, url: String, pos: usize) {
    if url == "fn:" || url == "fnd:" {
        if let Some(s) = store.rich.get() {
            rich::jump_footnote(&s, pos, &url);
        }
    } else if url == "hl:" {
        // A highlight, not a link.
    } else if let Some(t) = url.strip_prefix("wiki:") {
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
    let text = store.current_text();
    let source = signal(md::for_reading(&text));
    // `![[note]]` lines show the note (or its `#section`), read off the UI thread.
    if text.contains("![[") {
        store.spawn(async move {
            if let Some(expanded) = store.expand_embeds(text).await {
                source.set(md::for_reading(&expanded));
            }
        });
    }
    scroll().flex_1().child(
        text_view()
            .markdown(move || Some(SharedString::from(source.get())))
            .selectable(true)
            .on_link_press(move |e: &TextViewLinkPressEvent| open_href(store, e.url.to_string(), 0))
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

/// The second pane: the same note as the main pane shares its editor's
/// document (typing in either shows in both), another note reads as the
/// reader shows it. It keeps its note while the main pane moves on.
pub fn side_pane() -> View {
    let store = store();
    let title = move || {
        let p = store.side.get().unwrap_or_default();
        store
            .notes
            .with(|n| n.iter().find(|r| r.path == p).map(|r| r.title.clone()))
            .unwrap_or(p)
    };
    let bar = view()
        .flex_row()
        .items_center()
        .gap_1()
        .h(px(40.0))
        .px_3()
        .border_b_1()
        .border_color(move || theme().border)
        .role(AccessibilityRole::Toolbar)
        .label("Pane bên")
        .child(ui::row_label(move || SharedString::from(title())).flex_1())
        .child(ui::icon_btn(
            "⇄",
            "Đổi chỗ với pane chính",
            move || {
                let (Some(side), Some(main)) = (store.side.get_untracked(), store.open_path())
                else {
                    return;
                };
                store.side.set(Some(main));
                store.open(side);
            },
        ))
        .child(ui::icon_btn("⇅", "Chia ngang / dọc", move || {
            store.side_below.update(|b| *b = !*b)
        }))
        .child(ui::icon_btn(
            ui::Icon::Close,
            "Đóng pane bên",
            move || store.side.set(None),
        ));
    view()
        .flex_1()
        .min_w(px(0.0))
        .bg(move || theme().background)
        .test_id("side-pane")
        .child(bar)
        .child(note_view(store.side))
}

/// A note in a pane or window of its own: editable on the open note's
/// document when it is the same note, read otherwise.
pub fn note_view(which: Signal<Option<String>>) -> impl IntoElement {
    let store = store();
    dynamic(move || {
        let Some(path) = which.get() else {
            return view().into_element();
        };
        let same = store.open_path().as_deref() == Some(path.as_str());
        let live = same
            .then(|| store.rich.get())
            .flatten()
            .filter(|_| !store.reading.get() && !store.locked());
        if let Some(session) = live {
            return rich_editor()
                .editor(session)
                .editable(move || !store.read_only.get())
                .classes(rich_classes())
                .on_change(move |_: &RichEditorChange| store.rich_edited())
                .accessibility_label("Nội dung note (pane bên)")
                .text_size(move || px(store.settings.with(|s| s.font_size)))
                .line_height(move || px(store.settings.with(|s| (s.font_size * 1.6).round())))
                .text_color(move || theme().foreground)
                .flex_1()
                .w_full()
                .into_element();
        }
        let source = signal(String::new());
        effect(move || {
            // The open note's text as it changes; another note once.
            if same {
                store.words.with(|_| ());
                store.save_state.with(|_| ());
            }
            let p = path.clone();
            store.spawn(async move {
                if let Some(t) = store.note_text(p).await {
                    source.set(md::for_reading(&t));
                }
            });
        });
        scroll()
            .flex_1()
            .child(
                text_view()
                    .markdown(move || Some(SharedString::from(source.get())))
                    .selectable(true)
                    .on_link_press(move |e: &TextViewLinkPressEvent| {
                        open_href(store, e.url.to_string(), 0)
                    })
                    .gap_3()
                    .text_size(move || px(store.settings.with(|s| s.font_size)))
                    .line_height(move || px(store.settings.with(|s| (s.font_size * 1.6).round())))
                    .text_color(move || theme().foreground)
                    .w_full()
                    .px_6()
                    .py_6(),
            )
            .into_element()
    })
}

/// The frontmatter's `cover` image (a vault file or a web address) as a
/// band over the note, as the note was opened.
fn cover() -> impl IntoElement {
    let store = store();
    let src = computed(move || {
        let path = store.loaded.with(|l| l.as_ref().map(|l| l.path.clone()))?;
        store.save_state.with(|_| ());
        let text = store.current_text();
        let fm = md::parse(&text, &path).frontmatter;
        crate::views_ui::cover_src(&fm.get("cover")?.display())
    });
    when(
        move || src.with(Option::is_some),
        move || {
            image(move || SharedString::from(src.get().unwrap_or_default()))
                .w_full()
                .h(px(160.0))
                .object_fit(nsh_core::ResizeMode::Cover)
                .bg(move || theme().muted)
                .fade_duration(150.0)
                .accessible(false)
        },
    )
}

/// Back, forward, where the note is, and its actions.
fn note_bar() -> impl IntoElement {
    let store = store();
    let crumbs = move || {
        let p = store.open_path().unwrap_or_default();
        let title = store
            .notes
            .with(|n| {
                n.iter().find(|r| r.path == p).map(|r| match &r.icon {
                    Some(i) => format!("{i} {}", r.title),
                    None => r.title.clone(),
                })
            })
            .unwrap_or_default();
        let folder = p
            .rsplit_once('/')
            .map(|(f, _)| f.replace('/', " / "))
            .unwrap_or_default();
        SharedString::from(if folder.is_empty() {
            title
        } else {
            format!("{folder} / {title}")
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
            let editing = move || !store.reading.get();
            // Below this the mode labels would crowd out the breadcrumb.
            let bar_w = signal(1000.0_f32);
            let wide = move || bar_w.get() >= 640.0;
            view()
                .on_layout(move |b: &Bounds<Points>| bar_w.set(b.size.width.0))
                .flex_row()
                .items_center()
                .gap_1()
                .h_12()
                .px_3()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    ui::icon_btn(ui::Icon::ChevronLeft, "Lùi", move || store.go_back())
                        .disabled(move || !store.can_back.get()),
                )
                .child(
                    ui::icon_btn(ui::Icon::Chevron, "Tới", move || store.go_forward())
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
                .child(ui::star(starred, "Yêu thích", move || {
                    store.toggle_favorite()
                }))
                .child(ui::icon_btn(
                    ui::Icon::Search,
                    "Tìm trong note",
                    move || store.finding.update(|f| *f = !*f),
                ))
                .child(when(
                    move || store.locked(),
                    move || {
                        ui::btn_icon(
                            ui::Icon::Lock,
                            "Mở khoá",
                            Variant::Ghost,
                            Size::Sm,
                            move || store.toggle_lock(),
                        )
                        .accessibility_label("Trang đang khoá, chỉ đọc. Bấm để mở khoá")
                    },
                ))
                // Three ways to show the note; the file is the same Markdown.
                .child(when(
                    move || !store.locked(),
                    move || {
                        ui::segmented()
                            .mx_1()
                            .child(ui::segment(
                                ui::Icon::Edit,
                                "Trực quan",
                                wide,
                                move || editing() && !store.source.get(),
                                move || {
                                    store.reading.set(false);
                                    store.source.set(false);
                                },
                            ))
                            .child(ui::segment(
                                ui::Icon::Code,
                                "Markdown",
                                wide,
                                move || editing() && store.source.get(),
                                move || {
                                    store.reading.set(false);
                                    store.source.set(true);
                                },
                            ))
                            .child(ui::segment(
                                ui::Icon::Book,
                                "Đọc",
                                wide,
                                move || store.reading.get(),
                                move || store.reading.set(true),
                            ))
                    },
                ))
                .child(
                    ui::icon_btn(ui::Icon::Panel, "Bảng chi tiết", move || {
                        commands::run(store, "toggle-inspector")
                    })
                    .selected(move || store.inspector_open.get()),
                )
        },
    )
}

/// Find and replace in the open note.
fn find_bar() -> impl IntoElement {
    let store = store();
    when(
        move || store.finding.get() && !store.reading.get() && !store.locked(),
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
                .child(ui::icon_btn(
                    ui::Icon::Close,
                    "Đóng thanh tìm",
                    move || store.finding.set(false),
                ))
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
                        .h_10()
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
                                    .pr_0p5()
                                    .rounded(move || theme().radius)
                                    .style_with(
                                        move |s| if active() { s.bg(theme().secondary) } else { s },
                                    )
                                    .child(
                                        ui::row(|| false, move || store.open(path()))
                                            .max_w(px(220.0))
                                            .min_h(px(28.0))
                                            .selected(active)
                                            .tooltip(ui::tip(move || {
                                                let p = path();
                                                SharedString::from(p)
                                            }))
                                            .accessibility_label(title)
                                            .child(ui::row_label(title).style_with(move |s| {
                                                if active() {
                                                    s.text_color(theme().foreground)
                                                } else {
                                                    s.text_color(theme().muted_foreground)
                                                }
                                            })),
                                    )
                                    .child(
                                        when(pinned, move || {
                                            ui::icon_btn(
                                                ui::Icon::Pin,
                                                "Bỏ ghim tab",
                                                move || store.toggle_pin(path()),
                                            )
                                        })
                                        .otherwise(
                                            move || {
                                                ui::icon_btn(
                                                    ui::Icon::Close,
                                                    "Đóng tab",
                                                    move || store.close_tab(&path()),
                                                )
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
                .child(ui::icon_btn(
                    ui::Icon::History,
                    "Lịch sử phiên bản",
                    move || store.overlay.set(Overlay::History),
                ))
                .child(ui::icon_btn(ui::Icon::Edit, "Đổi tên", move || {
                    store.overlay.set(Overlay::Rename)
                }))
                .child(ui::icon_btn(
                    ui::Icon::Trash,
                    "Chuyển vào thùng rác",
                    move || commands::run(store, "trash-note"),
                ))
        },
    )
}

/// The frontmatter key Corvi writes once and never edits from the UI.
const NOTE_ID: &str = "note_id";

/// How the inspector names a property: the common keys in Vietnamese, the
/// rest as written. The file keeps its own key.
pub(crate) fn prop_label(key: &str) -> &str {
    match key {
        "status" => "Trạng thái",
        "due" => "Hạn",
        "tags" => "Thẻ",
        "priority" => "Ưu tiên",
        "aliases" => "Tên khác",
        "cover" => "Ảnh bìa",
        _ => key,
    }
}

/// The note's `note_id`, read-only, with a copy button.
fn note_id() -> impl IntoElement {
    let store = store();
    let id = move || {
        store.inspector.with(|i| {
            i.props
                .iter()
                .find(|(k, _)| k == NOTE_ID)
                .map(|(_, v)| v.display())
        })
    };
    when(
        move || id().is_some(),
        move || {
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .child(ui::muted(NOTE_ID).w(px(84.0)))
                .child(
                    text(move || SharedString::from(id().unwrap_or_default()))
                        .flex_1()
                        .min_w(px(0.0))
                        .number_of_lines(1)
                        .text_xs()
                        .font_family("monospace")
                        .text_color(move || theme().muted_foreground)
                        .selectable(true),
                )
                .child(ui::icon_btn(ui::Icon::Copy, "Chép note_id", move || {
                    if let Some(v) = id() {
                        drop(set_clipboard_text(v));
                        store.say("Đã chép note_id.".to_owned(), false);
                    }
                }))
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
    let Some(path) = store.open_path() else {
        return;
    };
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
            move || i.with(|i| i.props.iter().all(|(k, _)| k == NOTE_ID) && i.yaml_error.is_none()),
            || ui::muted("Không có.").px_2(),
        ))
        .child(each(
            // `note_id` is the system's: shown read-only under the details.
            move || {
                i.with(|i| {
                    i.props
                        .iter()
                        .filter(|(k, _)| k != NOTE_ID)
                        .cloned()
                        .collect::<Vec<_>>()
                })
            },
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
                    .pt_2()
                    .gap_1()
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(ui::muted("Tạo lúc").w(px(84.0)))
                            .child(ui::muted(move || SharedString::from(t(|t| t.0.clone())))),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(ui::muted("Sửa lúc").w(px(84.0)))
                            .child(ui::muted(move || SharedString::from(t(|t| t.1.clone())))),
                    )
            },
        ))
        .child(note_id())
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
                    .child(ui::icon_btn(ui::Icon::Plus, "Thêm thuộc tính", add))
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
            ui::inline_field(
                match kind {
                    "date" => "YYYY-MM-DD",
                    "list" => "a, b, c",
                    _ => "Trống",
                },
                draft,
            )
            .flex_1()
            .min_w(px(0.0))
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
        .gap_1()
        .px_2()
        .min_h(px(36.0))
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            text(SharedString::from(prop_label(&key).to_owned()))
                .text_sm()
                .w(px(84.0))
                .number_of_lines(1)
                .text_color(move || theme().muted_foreground),
        )
        .child(editor)
        .child(when(
            {
                let has = link.is_some();
                move || has
            },
            {
                let link = link.clone();
                move || {
                    let url = link.clone().unwrap_or_default();
                    let what = if url.starts_with("mailto:") {
                        "Gửi email"
                    } else if url.starts_with("tel:") {
                        "Gọi số này"
                    } else if url.starts_with("vault:") {
                        "Mở tệp"
                    } else {
                        "Mở trang web"
                    };
                    ui::icon_btn(ui::Icon::External, what, move || {
                        let url = url.clone();
                        if let Some(t) = url.strip_prefix("vault:") {
                            store.open_vault_file(t.to_owned());
                            return;
                        }
                        store.spawn(async move {
                            if !open_url(url.clone()).await {
                                store.say(format!("Không mở được {url}"), true);
                            }
                        });
                    })
                }
            },
        ))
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
                        view()
                            .w(px(20.0))
                            .h(px(20.0))
                            .items_center()
                            .justify_center()
                            .text_color(move || theme().muted_foreground)
                            .label(format!(
                                "Chọn giá trị đã dùng cho {}",
                                pick.with(|p| p.0.clone())
                            ))
                            .child(ui::icon(ui::Icon::Down).size(px(14.0))),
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
                                        None => md::parse_input("null", &v)
                                            .unwrap_or(md::Value::Text(v)),
                                    };
                                    edit_prop(store, FileEdit::Set(key, value));
                                })
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .hover(|s| s.bg(move || theme().accent))
                                .focus(|s| s.bg(move || theme().accent))
                                .child(
                                    text(move || {
                                        SharedString::from(format!(
                                            "{} {}",
                                            if on() { "✓" } else { "  " },
                                            c.get()
                                        ))
                                    })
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
                ui::icon_btn(
                    ui::Icon::Close,
                    format!("Xóa thuộc tính {k}"),
                    move || edit_prop(store, FileEdit::Remove(k.clone())),
                )
            },
        ))
}

/// Outline, properties, backlinks and the links out of the open note.
pub fn inspector() -> View {
    let store = store();
    let i = store.inspector;
    view().bg(move || theme().background).child(
        scroll().flex_1().child(
            view()
                .px_3()
                .pb_6()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .h_12()
                        .px_2()
                        .child(
                            text("Chi tiết")
                                .flex_1()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .role(AccessibilityRole::Header),
                        )
                        .child(ui::icon_btn(
                            ui::Icon::Close,
                            "Ẩn bảng chi tiết",
                            move || store.inspector_open.set(false),
                        )),
                )
                .child(ui::section("THUỘC TÍNH").pt_2())
                .child(properties())
                .child(ui::section("MỤC LỤC"))
                .child(when(
                    move || i.with(|i| i.outline.is_empty()),
                    || ui::muted("Chưa có tiêu đề.").px_2(),
                ))
                .child(each(
                    move || i.with(|i| i.outline.clone()),
                    |h| (h.line, h.text.clone()),
                    move |h, _| {
                        let item = move || {
                            format!(
                                "{}#{}",
                                store.open_path().unwrap_or_default(),
                                h.with(|h| h.text.clone())
                            )
                        };
                        let folded = move || {
                            let line = h.with(|h| h.line);
                            i.with(|i| i.outline.iter().position(|o| o.line == line))
                                .is_some_and(|n| store.is_folded(n))
                        };
                        let starred = move || store.favorites.with(|f| f.contains(&item()));
                        view()
                            .flex_row()
                            .items_center()
                            .group()
                            .child(
                                ui::row(
                                    || false,
                                    move || {
                                        let line = h.with(|h| h.line);
                                        if let Some(s) = store.rich.get() {
                                            rich::go_to_heading(
                                                &s,
                                                i.with(|i| {
                                                    i.outline.iter().position(|o| o.line == line)
                                                })
                                                .unwrap_or(0),
                                            );
                                        } else if let Some(api) =
                                            store.editor.api::<nsh_base::EditorApi>()
                                        {
                                            api.go_to_line(h.with(|h| h.line as u32 + 1));
                                            api.focus();
                                        }
                                    },
                                )
                                .child(view().w(move || {
                                    px((h.with(|h| h.level).saturating_sub(1)) as f32 * 10.0)
                                }))
                                .child(ui::row_label(move || {
                                    SharedString::from(h.with(|h| h.text.clone()))
                                }))
                                .flex_1(),
                            )
                            // Row tools stay quiet until the row is hovered or reached by
                            // keyboard; a folded or starred heading keeps them shown.
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .opacity(
                                        move || if folded() || starred() { 1.0_f32 } else { 0.0 },
                                    )
                                    .group_hover(|s| s.opacity(1.0))
                                    .focus_within(|s| s.opacity(1.0))
                                    .transition_opacity()
                                    .duration(ui::motion::INSTANT)
                                    .child(ui::fold(folded, "Gập mục", move || {
                                        let line = h.with(|h| h.line);
                                        if let Some(n) = i
                                            .with(|i| i.outline.iter().position(|o| o.line == line))
                                        {
                                            store.toggle_fold(n);
                                        }
                                    }))
                                    .child(ui::icon_btn(
                                        ui::Icon::External,
                                        "Tách mục thành note",
                                        move || {
                                            store.extract_line.set(Some(h.with(|h| h.line)));
                                            store.overlay.set(Overlay::Extract);
                                        },
                                    ))
                                    .child(ui::star(
                                        starred,
                                        "Đánh dấu tiêu đề",
                                        move || store.toggle_bookmark(item()),
                                    )),
                            )
                    },
                ))
                .child(ui::section(move || {
                    SharedString::from(format!(
                        "LIÊN KẾT NGƯỢC · {}",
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
                        crate::shell::note_preview(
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
                                ),
                            move || Some(b.with(|b| b.src.clone())),
                        )
                    },
                ))
                .child(when(
                    move || i.with(|i| !i.mentions.is_empty()),
                    move || {
                        view()
                            .child(ui::section(move || {
                                SharedString::from(format!(
                                    "NHẮC ĐẾN CHƯA LIÊN KẾT · {}",
                                    i.with(|i| i.mentions.len())
                                ))
                            }))
                            .child(each(
                                move || i.with(|i| i.mentions.clone()),
                                |b| (b.src.clone(), b.line),
                                move |b, _| {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            ui::row(
                                                || false,
                                                move || store.open(b.with(|b| b.src.clone())),
                                            )
                                            .flex_1()
                                            .flex_col()
                                            .items_start()
                                            .py_1()
                                            .child(ui::row_label(move || {
                                                SharedString::from(b.with(|b| b.src_title.clone()))
                                            }))
                                            .child(
                                                ui::muted(move || {
                                                    SharedString::from(
                                                        b.with(|b| b.context.clone()),
                                                    )
                                                })
                                                .number_of_lines(2),
                                            ),
                                        )
                                        .child(ui::btn(
                                            "Liên kết",
                                            Variant::Ghost,
                                            Size::Sm,
                                            move || {
                                                let (src, line) =
                                                    b.with(|b| (b.src.clone(), b.line));
                                                store.link_mention(src, line);
                                            },
                                        ))
                                },
                            ))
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
    let data = signal((
        Vec::<(String, String, usize)>::new(),
        Vec::<(usize, usize)>::new(),
    ));
    let width = signal(220.0_f32);
    const H: f32 = 220.0;
    effect(move || {
        let d = depth.get();
        store.save_state.with(|_| ());
        let Some(path) = store.loaded.with(|l| l.as_ref().map(|l| l.path.clone())) else {
            return;
        };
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
                    let a = std::f32::consts::TAU * i / ring(n.2) - std::f32::consts::FRAC_PI_2
                        + if d == 2 { 0.4 } else { 0.0 };
                    let rr = if d == 1 && depth.get() > 1 {
                        r * 0.5
                    } else {
                        r
                    };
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
                .items_end()
                .child(ui::section("ĐỒ THỊ CỤC BỘ").flex_1())
                .child(
                    ui::btn(
                        move || SharedString::from(format!("Độ sâu {}", depth.get())),
                        Variant::Ghost,
                        Size::Sm,
                        move || depth.update(|d| *d = if *d == 1 { 2 } else { 1 }),
                    )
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
                            let (edge, dot, center) = (
                                pick(theme().border),
                                pick(theme().muted_foreground),
                                pick(theme().primary),
                            );
                            let mut p = Painter::new().stroke_color(edge).line_width(1.0);
                            data.with(|(_, edges)| {
                                for (a, b) in edges {
                                    if let (Some(a), Some(b)) = (at.get(*a), at.get(*b)) {
                                        p = std::mem::take(&mut p)
                                            .begin_path()
                                            .move_to(a.0, a.1)
                                            .line_to(b.0, b.1)
                                            .stroke();
                                    }
                                }
                            });
                            for (i, (x, y)) in at.iter().enumerate() {
                                let c = if i == 0 { center } else { dot };
                                p = p
                                    .fill_color(c)
                                    .begin_path()
                                    .arc(
                                        *x,
                                        *y,
                                        if i == 0 { 5.0 } else { 3.5 },
                                        0.0,
                                        std::f32::consts::TAU,
                                    )
                                    .fill();
                            }
                            p
                        })
                        .absolute()
                        .inset(px(0.0))
                        .accessible(false),
                    )
                    .child(each(
                        move || {
                            data.with(|(n, _)| {
                                n.iter().cloned().enumerate().skip(1).collect::<Vec<_>>()
                            })
                        },
                        |(_, n)| n.0.clone(),
                        move |n, _| {
                            let spot = move || {
                                let i = n.with(|(i, _)| *i);
                                spots().get(i).copied().unwrap_or_default()
                            };
                            ui::row(|| false, move || store.open(n.with(|(_, n)| n.0.clone())))
                                .absolute()
                                // Kept inside the box: a label near an edge slides in.
                                .left(move || {
                                    px((spot().0 - 45.0).clamp(0.0, (width.get() - 92.0).max(0.0)))
                                })
                                .top(move || px(spot().1 + 4.0))
                                .w(px(90.0))
                                .h(px(20.0))
                                .px_1()
                                .justify_center()
                                .child(
                                    text(move || SharedString::from(n.with(|(_, n)| n.1.clone())))
                                        .text_xs()
                                        .max_w(px(82.0))
                                        .number_of_lines(1)
                                        .text_color(move || theme().foreground),
                                )
                        },
                    ))
            },
        ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_embed_shows_without_its_quote_and_name() {
        assert_eq!(
            super::unquote_embed("> **query:x**\n>\n> - [[A|A]]\n> - [[B|B]]"),
            "- [[A|A]]\n- [[B|B]]"
        );
    }
}
