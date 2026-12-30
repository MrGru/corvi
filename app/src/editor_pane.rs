//! The open note: tabs, banners (conflict, drafts, read-only), the editor
//! (WYSIWYG by default, the Markdown source on request or while finding)
//! and its status line; and the inspector beside it.

use crate::lang::tr;
use std::collections::BTreeMap;

use nsh_base::{
    TextViewLinkPressEvent, editor,
    editor::{
        EditorCommand, EditorCompletionItem, EditorCompletionKind, EditorCompletionRequest,
        EditorSearch, EditorSearchResult, EditorTextPressEvent,
    },
    rich_editor::view::{
        RichEditorChange, RichEditorClasses, RichEditorEvent, RichEditorPastedFiles,
        RichEditorSelection, RichEditorTableMenu, rich_editor,
    },
    text_view,
    text_view::MarkdownPlugins,
    theme,
};
use nsh_core::{
    element::{Style, StyleRefinement},
    platform::SizeClass,
    prelude::*,
};

use corvi_core::{index::Resolved, md};

use crate::{
    commands, format_bar, rich, spoiler,
    store::{FileEdit, Main, Overlay, SaveState, Settings, Spot, Store, stem_of, store},
    table_ui,
    tables::{self, Line},
    ui::{self, Size, Variant},
};

pub fn pane() -> impl IntoElement {
    let store = store();
    // Only a change of lock remakes the editor, not every inspector refresh.
    let locked = computed(move || store.locked());
    view()
        .flex_1()
        .bg(move || theme().background)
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
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(ui::muted(tr("Chưa mở note nào.")))
                    .child(ui::btn_icon(
                        ui::Icon::Plus,
                        tr("Note mới"),
                        Variant::Secondary,
                        Size::Md,
                        move || commands::run(store, "new-note"),
                    ))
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
    // The caret and the scroll as they were left.
    let (spot, at) = (store.spot(&path), stored(path.clone()));
    if spot != Spot::default() {
        spawn(async move {
            // The api answers once the editor is mounted and laid out.
            timer(std::time::Duration::from_millis(60)).await;
            if let Some(api) = store.editor.api::<nsh_base::EditorApi>() {
                if let Some((line, column)) = spot.source {
                    let pos = nsh_base::EditorPosition::new(line, column);
                    api.set_selections(vec![nsh_base::editor::EditorSelection::new(pos, pos)]);
                }
                api.set_scroll_offset(Point::new(px(0.0), px(spot.scroll)));
            }
        });
    }
    let text_now = signal(initial.clone());
    let heads = signal(heading_lines(&initial));
    let width = signal(0.0_f32);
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
        .line_numbers(move || store.settings.with(|s| s.line_numbers))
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
        .placeholder(tr("Viết gì đó… [[ để liên kết, # để gắn thẻ"))
        .on_selection_change(move |s: &Vec<nsh_base::editor::EditorSelection>| {
            if let Some(s) = s.first() {
                at.with(|p| store.set_spot(p, |o| o.source = Some((s.head.line, s.head.column))));
            }
        })
        .on_scroll(move |e: &nsh_base::editor::EditorEvent| {
            if let nsh_base::editor::EditorEvent::Scroll(o, ..) = e {
                at.with(|p| store.set_spot(p, |s| s.scroll = o.y.0));
            }
        })
        // While finding, the find field has the keyboard.
        .auto_focus(is_desktop() && !store.finding.get_untracked())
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
                        let link = link_target(store, &r.path);
                        let link = if link == r.title {
                            link
                        } else {
                            format!("{link}|{}", r.title)
                        };
                        let mut item = EditorCompletionItem::new(r.title.clone());
                        item.kind = Some(EditorCompletionKind::File);
                        item.detail = Some(r.path.clone().into());
                        item.insert_text =
                            Some(if closes { link } else { format!("{link}]]") }.into());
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
        .accessibility_label(tr("Nội dung note"))
        .flex_1()
        .w_full()
        .styles({
            let room = move || px(store.settings.with(|s| side_room(width.get(), s)));
            let mut styles = nsh_base::EditorStyles::default();
            styles.gutter = Some(Style::from(StyleRefinement::default().pl(room)).into());
            styles.content = Some(Style::from(StyleRefinement::default().pr(room)).into());
            styles
        })
        .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
}

/// The room at each side of the text in an editor `width` wide. The editor
/// itself fills the pane, so its scroll bar is at the pane's edge and a
/// press beside a narrow column still lands in the text.
fn side_room(width: f32, s: &Settings) -> f32 {
    let column = if s.wide { width } else { s.font_size * 46.0 };
    ((width - column) / 2.0).max(0.0) + 24.0
}

/// A line number as shown: its number, top and height.
type Mark = (usize, f32, f32);

/// The lines between `from` and `to` (points of the text) that are laid
/// out, each with where it is. `near` is a line that was in view last time,
/// and comes back as one that is now.
fn marks(
    session: &nsh_base::rich_editor::view::EditorSession,
    lines: &[rich::Line],
    from: f32,
    to: f32,
    near: &mut usize,
) -> Vec<Mark> {
    // The top and bottom of a line's block, when it reaches into the range.
    let place = |i: usize| {
        let r = session.node_rect(lines[i].block.1)?;
        let (top, bottom) = (r.origin.y.0, r.origin.y.0 + r.size.height.0);
        (bottom >= from && top <= to).then_some((top, bottom))
    };
    let block = |i: usize| lines[i].block.0;
    // The lines around `at` whose blocks follow one another in the range,
    // and the height they take. A long note lays out only the blocks near
    // the view; the others answer with where they last were.
    let run = |at: usize| {
        let (top, bottom) = place(at)?;
        let (mut start, mut end) = (at, at + 1);
        let (mut above, mut below) = (top, bottom);
        while start > 0 {
            if block(start - 1) != block(start) {
                match place(start - 1) {
                    Some((top, bottom)) if bottom <= above + 1.0 => above = top,
                    _ => break,
                }
            }
            start -= 1;
        }
        while end < lines.len() {
            if block(end) != block(end - 1) {
                match place(end) {
                    Some((top, bottom)) if top + 1.0 >= below => below = bottom,
                    _ => break,
                }
            }
            end += 1;
        }
        Some((start..end, above, below))
    };
    // Scrolling and typing stay near the last lines; a jump looks at all.
    let (view_top, view_bottom) = (from + (to - from) / 3.0, to - (to - from) / 3.0);
    let last = lines.len().saturating_sub(1);
    let found = (!lines.is_empty())
        .then(|| run((*near).min(last)))
        .flatten()
        .filter(|(r, above, below)| {
            (*above <= view_top || r.start == 0) && (*below >= view_bottom || r.end == lines.len())
        })
        .or_else(|| {
            let mut best = None::<(std::ops::Range<usize>, f32, f32)>;
            let mut i = 0;
            while i < lines.len() {
                let Some(r) = run(i) else {
                    i += 1;
                    continue;
                };
                i = r.0.end;
                if best.as_ref().is_none_or(|b| r.2 - r.1 > b.2 - b.1) {
                    best = Some(r);
                }
            }
            best
        });
    let Some((range, ..)) = found else {
        return Vec::new();
    };
    *near = (range.start + range.end) / 2;
    let mark = |l: &rich::Line| {
        let r = if l.text {
            session.coords_at_pos(l.at)
        } else {
            session.node_rect(l.at)
        }?;
        Some((l.number, r.origin.y.0, r.size.height.0))
    };
    // Lines go down the page, and one block can be thousands of them.
    let lines = &lines[range];
    let start = lines.partition_point(|l| mark(l).is_none_or(|m| m.1 + m.2 < from));
    lines[start..]
        .iter()
        .map_while(mark)
        .take_while(|m| m.1 <= to)
        .collect()
}

/// The numbers of the lines, in the room left of the text; they scroll with
/// it. `ask` counts what may have moved them.
fn line_numbers(
    session: nsh_base::rich_editor::view::EditorSession,
    ask: Signal<u64>,
    view_at: Signal<(f32, f32)>,
    digits: Signal<usize>,
    room: Memo<f32>,
) -> impl IntoElement {
    use nsh_base::rich_editor::view::SessionEventKind;
    let store = store();
    let shown = signal(Vec::<Mark>::new());
    let edits = signal(0_u64);
    let sub = session.on(
        SessionEventKind::Transaction,
        std::sync::Arc::new(move |_| edits.update(|n| *n += 1)),
    );
    let (off, s) = (session.clone(), session);
    cleanup(move || off.off(sub));
    // The lines, and the document and folds they are of.
    let lines = stored((None, Vec::<rich::Line>::new()));
    let near = stored(0_usize);
    let left = std::rc::Rc::new(std::cell::Cell::new(0_u8));
    let layer = element_ref();
    let owner = Owner::current();
    effect(move || {
        edits.get();
        ask.get();
        view_at.get();
        room.get();
        // A block scrolled into view is laid out in one commit and tells
        // where its text is in a later one. Often the note's height stays
        // the same, so nothing asks again: look until those have passed.
        if left.replace(3) > 0 {
            return;
        }
        let (s, left) = (s.clone(), left.clone());
        owner.run(|| {
            spawn(async move {
                while left.get() > 0 {
                    // Once a frame, and after a commit's layout however late.
                    next_frame().await;
                    layer.measure().await;
                    left.set(left.get() - 1);
                    let now = Some((s.state().doc().clone(), rich::folds(&s)));
                    if lines.with(|l| l.0 != now) {
                        let all = rich::lines(&s.state());
                        let last = all.last().map_or(1, |l| l.number);
                        lines.replace((now, all));
                        digits.set(last.ilog10() as usize + 1);
                    }
                    let (top, height) = view_at.get_untracked();
                    let mut at = near.get();
                    let next =
                        lines.with(|l| marks(&s, &l.1, top - height, top + height * 2.0, &mut at));
                    near.replace(at);
                    if shown.with_untracked(|was| *was != next) {
                        shown.set(next);
                    }
                }
            })
        });
    });
    view()
        .element_ref(&layer)
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .accessibility_elements_hidden(true)
        .child(each(
            move || shown.get(),
            |m: &Mark| m.0,
            move |m, _| {
                view()
                    .absolute()
                    .left(px(0.0))
                    .top(move || px(m.get().1))
                    .h(move || px(m.get().2))
                    .w(move || px(room.get() - 24.0))
                    .justify_center()
                    .child(
                        text(m.get_untracked().0.to_string())
                            .test_id(&format!("line-{}", m.get_untracked().0))
                            .text_right()
                            .tabular_nums()
                            .text_size(move || px(number_size(store)))
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
}

/// The size of the line numbers, smaller than the text.
fn number_size(store: Store) -> f32 {
    (store.settings.with(|s| s.font_size) * 0.75).round()
}

/// What `[[…]]` names the note at `path` by: its file's name, or its whole
/// path when another note has that name too.
fn link_target(store: Store, path: &str) -> String {
    let stem = stem_of(path);
    let twins = store
        .notes
        .with_untracked(|n| n.iter().filter(|r| stem_of(&r.path) == stem).count());
    if twins > 1 {
        path.trim_end_matches(".md").to_owned()
    } else {
        stem.to_owned()
    }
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
            .with("paragraph", std::sync::Arc::new(EmbedParagraph))
            .with("image", std::sync::Arc::new(crate::media::MediaNode))
            .with(
                "codeBlock",
                std::sync::Arc::new(crate::code_block::CodeBlock),
            ),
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
    // The caret and the scroll as they were left.
    let (spot, at) = (store.spot(&path), stored(path.clone()));
    if spot != Spot::default() {
        let end = session.state().doc().content().size() as u32;
        spawn(async move {
            // Once the editor is mounted and laid out.
            timer(std::time::Duration::from_millis(60)).await;
            if let Some(api) = store
                .rich_view
                .api::<nsh_base::rich_editor::view::RichEditorApi>()
            {
                if let Some((anchor, head)) = spot.rich {
                    api.set_selection(anchor.min(end), head.min(end));
                }
                api.set_scroll_offset(Point::new(px(0.0), px(spot.scroll)));
            }
        });
    }
    // The editor's height: a menu with no room below opens above the caret.
    let room = signal(600.0_f32);
    let slash = slash_menu(&session, room);
    let links = link_menu(&session, room);
    // The room beside the text, with the line numbers in it when shown.
    let (width, digits) = (signal(0.0_f32), signal(2_usize));
    let (ask, view_at) = (signal(0_u64), signal((0.0_f32, 1000.0_f32)));
    // The places of the lines are those of the pane made last: with the same
    // note in the side pane too, they are not this one's.
    let numbered = computed(move || {
        store.settings.with(|s| s.line_numbers) && store.side.get() != store.open_path()
    });
    let side = computed(move || {
        let room = store.settings.with(|s| side_room(width.get(), s));
        if numbered.get() {
            // The digits, 8 points before them and the grip's 24 after.
            room.max(digits.get().max(2) as f32 * number_size(store) * 0.65 + 32.0)
        } else {
            room
        }
    });
    provide_context(crate::media::TextWidth(computed(move || {
        width.get() - 2.0 * side.get()
    })));
    let tables = table_ui::Controls::new(&session);
    // The keyboard's way to a row's or column's menu (`commands`).
    let by_key = tables.clone();
    effect(move || {
        if let Some(column) = store.table_menu.get() {
            store.table_menu.set(None);
            untracked(|| by_key.open_menu_at_caret(column));
        }
    });
    let veils = spoiler::Veils::new(&session);
    let over = (tables.clone(), veils.clone());
    let relayout = move || {
        over.0.relayout();
        over.1.relayout();
    };
    let (grown, scrolled, resized) = (relayout.clone(), relayout.clone(), relayout);
    let pressed = tables.clone();
    let numbers = session.clone();
    let layer = view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        .child(when(
            move || numbered.get(),
            move || line_numbers(numbers.clone(), ask, view_at, digits, side),
        ))
        .child(veils.layer())
        .child(block_grip(&session, side))
        .child(tables.layer());
    let editor = rich_editor()
        .editor(session.clone())
        .editable(move || !store.read_only.get())
        .component_ref(&store.rich_view)
        .on_selection_change(move |s: &RichEditorSelection| {
            let caret = (s.anchor as u32, s.head as u32);
            at.with(|p| store.set_spot(p, |o| o.rich = Some(caret)));
        })
        .on_scroll(move |e: &RichEditorEvent| {
            if let RichEditorEvent::Scroll(o, _, size) = e {
                at.with(|p| store.set_spot(p, |s| s.scroll = o.y.0));
                view_at.set((o.y.0, size.height.0));
            }
        })
        .on_content_size_change(move |_: &RichEditorEvent| {
            ask.update(|n| *n += 1);
            grown();
        })
        .placeholder(tr("Viết gì đó, hoặc gõ / để chèn khối"))
        .auto_focus(is_desktop())
        .classes({
            // `px-6` would win over the bound room below.
            let mut classes = rich_classes();
            classes.content = Some("pt-6 pb-24 gap-2".into());
            classes
        })
        .styles({
            let room = StyleRefinement::default().px(move || px(side.get()));
            let mut styles = nsh_base::rich_editor::view::RichEditorStyles::default();
            styles.content = Some(Style::from(room).into());
            styles
        })
        .auto_correct(move || store.settings.with(|s| s.spellcheck))
        .content_layer(layer)
        .bubble_menu(format_bar::bar(&session, &tables))
        // Touch systems put their own menu (copy, paste) above it.
        .bubble_menu_placement(if is_desktop() {
            Placement::Top
        } else {
            Placement::Bottom
        })
        .on_table_menu(move |m: &RichEditorTableMenu| {
            let line = match (m.row, m.column) {
                (Some(r), _) => Line::Row(r as usize),
                (_, Some(c)) => Line::Col(c as usize),
                _ => return,
            };
            pressed.open_menu(m.table as usize, line);
        })
        .on_table_scroll(scrolled)
        // The Markdown is made when the text is read (a save, the word
        // count), not per key: a 1 MB note takes ~15 ms to write.
        .on_change(move |_: &RichEditorChange| store.rich_edited())
        .on_paste_files(move |e: &RichEditorPastedFiles| store.pasted(e))
        .test_id("note-editor")
        .accessibility_label(tr("Nội dung note"))
        .text_size(move || px(store.settings.with(|s| s.font_size)))
        .line_height(move || px(store.settings.with(|s| (s.font_size * 1.6).round())))
        .text_color(move || theme().foreground)
        .flex_1()
        .w_full();
    view().flex_1().w_full().child(
        view()
            .flex_1()
            .w_full()
            // Around the menus too: they are placed in the editor's space.
            .on_layout(move |b: &Bounds<Points>| {
                room.set(b.size.height.0);
                width.set(b.size.width.0);
                resized();
            })
            .child(editor)
            .child(slash)
            .child(links),
    )
}

/// A grip beside the block the caret is in: dragged, the block (a list
/// item with what is nested in it) moves to where it is let go. By
/// keyboard: Alt+Shift+↑/↓ (Chuyển khối lên/xuống).
fn block_grip(
    session: &nsh_base::rich_editor::view::EditorSession,
    room: Memo<f32>,
) -> impl IntoElement {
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
                .left(move || px(room.get() - 22.0))
                .top(move || px(at.get().map_or(0.0, |a| a.1) + 2.0))
                .size(px(20.0))
                .items_center()
                .justify_center()
                .rounded(move || theme().radius)
                .hover(|st| st.bg(move || theme().accent))
                .label(tr("Kéo để chuyển khối"))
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

/// Where a caret menu `height` tall starts: under the caret's line, or above
/// it when only that has room.
fn menu_top((top, bottom): (f32, f32), height: f32, room: f32) -> f32 {
    if bottom + 4.0 + height > room && top - 4.0 - height >= 0.0 {
        top - 4.0 - height
    } else {
        bottom + 4.0
    }
}

/// The icon of a block in the `/` and the turn-into menus.
pub(crate) fn block_icon(b: rich::Block) -> ui::Icon {
    use rich::Block;
    match b {
        Block::Text => ui::Icon::Text,
        Block::Heading(1) => ui::Icon::Heading1,
        Block::Heading(2) => ui::Icon::Heading2,
        Block::Heading(3) => ui::Icon::Heading3,
        Block::Heading(_) => ui::Icon::Heading4,
        Block::Bullets => ui::Icon::List,
        Block::Numbers => ui::Icon::Numbers,
        Block::Tasks => ui::Icon::Check,
        Block::Quote => ui::Icon::Quote,
        Block::Callout => ui::Icon::Callout,
        Block::Code => ui::Icon::Code,
        Block::Table => ui::Icon::Table,
        Block::Media => ui::Icon::Image,
        Block::View(l) => crate::views_ui::layout_icon(l),
        Block::Divider => ui::Icon::Divider,
        Block::Footnote => ui::Icon::Footnote,
    }
}

/// A row of the `/` menu, and how much of the list shows at once.
const SLASH_ROW: f32 = 44.0;
const SLASH_MAX: f32 = 312.0;

/// The `/` menu: while a `/query` is typed, the blocks it matches, by the
/// caret; arrows move the choice, Enter or Tab (or a press) makes it.
fn slash_menu(
    session: &nsh_base::rich_editor::view::EditorSession,
    room: Signal<f32>,
) -> impl IntoElement {
    use nsh_base::rich_editor::{
        extensions::suggestion::set_suggestion_open, view::SessionEventKind,
    };
    let open = signal(None::<(String, f32, (f32, f32))>);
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
            let (x, y) = listen.coords_at_pos(from).map_or((24.0, (0.0, 20.0)), |b| {
                let top = b.origin.y.0;
                (b.origin.x.0, (top, top + b.size.height.0))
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
                        chosen.set(items.get(pick.get_untracked()).map(|i| i.0))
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
            match b {
                rich::Block::View(layout) => store().embed_view(&run, layout),
                rich::Block::Media => {
                    rich::clear_slash(&run);
                    commands::run(store(), "insert-media");
                }
                b => rich::apply_block(&run, b),
            }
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
    let height = move || (items().len() as f32 * SLASH_ROW).min(SLASH_MAX) + 10.0;
    when(
        move || !items().is_empty(),
        move || {
            // The arrows keep the choice in view.
            let list = element_ref();
            let scrolled = stored(0.0_f32);
            effect(move || {
                let at = pick.get() as f32 * SLASH_ROW;
                let now = scrolled.get();
                let to = now.clamp((at + SLASH_ROW - SLASH_MAX).max(0.0), at.max(0.0));
                if to != now {
                    scrolled.replace(to);
                    list.scroll_to(Point::new(px(0.0), px(to)), false);
                }
            });
            ui::popup_surface()
                .absolute()
                .left(move || px(open.with(|o| o.as_ref().map_or(0.0, |o| o.1))))
                .top(move || {
                    px(open.with(|o| {
                        o.as_ref()
                            .map_or(0.0, |o| menu_top(o.2, height(), room.get()))
                    }))
                })
                .w(px(320.0))
                .py_1()
                .role(AccessibilityRole::Menu)
                .label(tr("Chèn khối"))
                .bind_motion(&motion().entering(ui::motion::popup_enter()))
                .child(
                    scroll()
                        .element_ref(&list)
                        .max_h(px(SLASH_MAX))
                        .on_scroll(move |e: &ScrollEvent| {
                            scrolled.replace(e.offset.y.0);
                        })
                        .child(view().child(each(
                            items,
                            |i| format!("{:?}", i.0),
                            move |item, index| {
                                let selected = move || index.get() == pick.get();
                                ui::row(selected, move || chosen.set(Some(item.get().0)))
                                    .h(px(SLASH_ROW))
                                    .mx_1()
                                    .gap_2p5()
                                    .role(AccessibilityRole::Menuitem)
                                    .accessibility_label(move || {
                                        Some(SharedString::from(item.get().1))
                                    })
                                    .child(
                                        view()
                                            .size(px(28.0))
                                            .items_center()
                                            .justify_center()
                                            .rounded(move || theme().radius)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .bg(move || theme().popover)
                                            .child(
                                                ui::icon(block_icon(item.get_untracked().0))
                                                    .size(px(16.0)),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .child(
                                                text(move || SharedString::from(item.get().1))
                                                    .text_sm(),
                                            )
                                            .child(
                                                ui::muted(move || SharedString::from(item.get().2))
                                                    .number_of_lines(1),
                                            ),
                                    )
                            },
                        ))),
                )
        },
    )
}

/// The `[[` menu: while `[[query` is typed, the notes it names (as the
/// quick switcher finds them), each with its folder so two notes of one
/// name tell apart; Enter, Tab or a press links the chosen one.
fn link_menu(
    session: &nsh_base::rich_editor::view::EditorSession,
    room: Signal<f32>,
) -> impl IntoElement {
    use nsh_base::rich_editor::{
        extensions::suggestion::set_suggestion_open, view::SessionEventKind,
    };
    let store = store();
    let open = signal(None::<(String, f32, (f32, f32))>);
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
            let (x, y) = listen.coords_at_pos(from).map_or((24.0, (0.0, 20.0)), |b| {
                let top = b.origin.y.0;
                (b.origin.x.0, (top, top + b.size.height.0))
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
            let target = link_target(store, &row.path);
            rich::apply_link(&run, &target, &row.title);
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
            .top(move || {
                let height = found.with(Vec::len) as f32 * 32.0 + 10.0;
                px(open.with(|o| {
                    o.as_ref()
                        .map_or(0.0, |o| menu_top(o.2, height, room.get()))
                }))
            })
            .w(px(300.0))
            .py_1()
            .role(AccessibilityRole::Menu)
            .label(tr("Liên kết tới note"))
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
/// `![[view:Name]]` or `![[query:…]]` also shows the view itself, to work
/// in, or the query's notes under it, read again whenever the index
/// changes, so they follow edits made anywhere.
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
        let embed = computed(move || rich::embedded(&node.get()));
        let name = computed(move || {
            embed.with(|t| Some(t.as_ref()?.strip_prefix("view:")?.trim().to_owned()))
        });
        let target = computed(move || embed.get().filter(|t| t.starts_with("query:")));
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
                        .render_image(crate::media::in_reader(store.open_path()))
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
            .child(dynamic(move || match name.get() {
                Some(n) => crate::views_ui::embedded_view(n).into_element(),
                None => view().into_element(),
            }))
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
pub(crate) fn rich_classes() -> RichEditorClasses {
    let map = |pairs: &[(&str, &str)]| {
        Some(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<BTreeMap<_, _>>(),
        )
    };
    let mut c = RichEditorClasses::default();
    c.content = Some("px-6 pt-6 pb-24 gap-2".into());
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
        // A table column's `:---:` and `---:`, on its cells' paragraphs.
        ("paragraph[textAlign=center]", "text-center"),
        ("paragraph[textAlign=right]", "text-right"),
        (
            "codeBlock",
            "bg-muted rounded-lg px-4 py-3 font-mono text-sm",
        ),
        ("horizontalRule", "h-px bg-border my-3"),
        ("bulletList", "pl-6"),
        ("orderedList", "pl-6"),
        // The editor draws the lines between cells; below is room for the
        // bar that adds a row (`table_ui`).
        ("table", "mb-5"),
        ("tableHeader", "px-3 py-2 bg-muted font-semibold"),
        ("tableHeader[head=off]", "bg-transparent font-normal"),
        ("tableCell", "px-3 py-2 bg-transparent"),
        ("tableCell[head=on]", "bg-muted font-semibold"),
    ]);
    // After `head`, by name: a color wins over the header's.
    if let Some(nodes) = &mut c.nodes {
        for cell in ["tableHeader", "tableCell"] {
            for (color, _) in tables::COLORS {
                for (key, class) in [("ink", "text-ink"), ("tint", "bg-tint")] {
                    nodes.insert(format!("{cell}[{key}={color}]"), format!("{class}-{color}"));
                }
            }
        }
    }
    c.marks = map(&[
        ("bold", "font-bold"),
        ("italic", "italic"),
        ("strike", "line-through"),
        (spoiler::NAME, spoiler::HIDDEN),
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
pub(crate) fn open_href(store: Store, url: String, pos: usize) {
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

/// A note's text for a reader with [`table_ui::ReadTables`].
fn read_source(text: &str) -> String {
    md::fold_table_looks(&md::for_reading(text))
}

/// The note rendered, links live; a press on `[[link]]` opens it.
fn reader() -> impl IntoElement {
    let store = store();
    provide_context(MarkdownPlugins::new().with(table_ui::ReadTables));
    let text = store.current_text();
    let source = signal(read_source(&text));
    // `![[note]]` lines show the note (or its `#section`), read off the UI thread.
    if text.contains("![[") {
        store.spawn(async move {
            if let Some(expanded) = store.expand_embeds(text).await {
                source.set(read_source(&expanded));
            }
        });
    }
    scroll().flex_1().child(
        text_view()
            .markdown(move || Some(SharedString::from(source.get())))
            .render_image(crate::media::in_reader(store.open_path()))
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
        store.title_of(&p).unwrap_or(p)
    };
    let row = view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap_1()
        .px_1()
        .role(AccessibilityRole::Toolbar)
        .label(tr("Pane bên"))
        .child(ui::row_label(move || SharedString::from(title())).flex_1())
        .child(ui::icon_btn(
            "⇄",
            tr("Đổi chỗ với pane chính"),
            move || {
                let (Some(side), Some(main)) = (store.side.get_untracked(), store.open_path())
                else {
                    return;
                };
                store.side.set(Some(main));
                store.open(side);
            },
        ))
        .child(ui::icon_btn("⇅", tr("Chia ngang / dọc"), move || {
            store.side_below.update(|b| *b = !*b)
        }))
        .child(ui::icon_btn(
            ui::Icon::Close,
            tr("Đóng pane bên"),
            move || store.side.set(None),
        ));
    view()
        .flex_1()
        .min_w(px(0.0))
        .bg(move || theme().background)
        .test_id("side-pane")
        .child(
            ui::top_bar(row)
                .h(px(ui::TOP_BAR))
                .border_b_1()
                .border_color(move || theme().border),
        )
        .child(note_view(store.side))
}

/// A note in a pane or window of its own: editable on the open note's
/// document when it is the same note, read otherwise.
pub fn note_view(which: Signal<Option<String>>) -> impl IntoElement {
    let store = store();
    provide_context(MarkdownPlugins::new().with(table_ui::ReadTables));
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
            let width = signal(0.0_f32);
            // Less the `px-6` of `rich_classes`.
            provide_context(crate::media::TextWidth(computed(move || {
                width.get() - 48.0
            })));
            return rich_editor()
                .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
                .editor(session)
                .editable(move || !store.read_only.get())
                .classes(rich_classes())
                .on_change(move |_: &RichEditorChange| store.rich_edited())
                .on_paste_files(move |e: &RichEditorPastedFiles| store.pasted(e))
                .accessibility_label(tr("Nội dung note (pane bên)"))
                .text_size(move || px(store.settings.with(|s| s.font_size)))
                .line_height(move || px(store.settings.with(|s| (s.font_size * 1.6).round())))
                .text_color(move || theme().foreground)
                .flex_1()
                .w_full()
                .into_element();
        }
        let source = signal(String::new());
        let from = Some(path.clone());
        effect(move || {
            // The open note's text as it changes; another note once.
            if same {
                store.words.with(|_| ());
                store.save_state.with(|_| ());
            }
            let p = path.clone();
            store.spawn(async move {
                if let Some(t) = store.note_text(p).await {
                    source.set(read_source(&t));
                }
            });
        });
        scroll()
            .flex_1()
            .child(
                text_view()
                    .markdown(move || Some(SharedString::from(source.get())))
                    .render_image(crate::media::in_reader(from))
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

/// Where the note is, its star, and the menu with everything else.
fn note_bar() -> impl IntoElement {
    let store = store();
    let crumbs = move || {
        let p = store.open_path().unwrap_or_default();
        let title = store.title_of(&p).unwrap_or_default();
        SharedString::from(match p.rsplit_once('/') {
            Some((folder, _)) => format!("{} / {title}", folder.replace('/', " / ")),
            None => title,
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
                .px_3()
                .child(when(
                    move || store.locked(),
                    || {
                        view()
                            .label(tr("Trang đang khoá, chỉ đọc"))
                            .pl_1()
                            .text_color(move || theme().muted_foreground)
                            .child(ui::icon(ui::Icon::Lock).size(px(14.0)))
                    },
                ))
                .child(
                    text(crumbs)
                        .flex_1()
                        .min_w(px(0.0))
                        .number_of_lines(1)
                        .px_1()
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                )
                .child(ui::star(
                    starred,
                    tr("Đánh dấu yêu thích"),
                    move || store.toggle_favorite(),
                ))
                .child(more_menu())
        },
    )
}

/// What can be done with the note at `path`, in groups: the note's own menu
/// and its row's in the sidebar share them.
pub(crate) fn note_items(path: impl Fn() -> String + Copy + 'static) -> impl IntoElement {
    use crate::views_ui::{icon_item, menu_rule};
    let store = store();
    let run = move |id: &'static str| move || commands::run_on(store, path(), id);
    let act = move |glyph, label: &'static str, id: &'static str| {
        icon_item(glyph, label, commands::keys_of(id), || false, run(id))
    };
    view()
        .child(icon_item(
            ui::Icon::Panel,
            tr("Chi tiết & thuộc tính"),
            commands::keys_of("toggle-inspector"),
            move || store.inspector_open.get() && store.shows(&path()),
            run("toggle-inspector"),
        ))
        .child(act(ui::Icon::Settings, tr("Cài đặt hiển thị…"), "settings"))
        .child(act(ui::Icon::Search, tr("Tìm trong note"), "find"))
        .child(menu_rule())
        .child(act(ui::Icon::Text, tr("Đổi tên…"), "rename"))
        .child(act(ui::Icon::Folder, tr("Chuyển vào thư mục…"), "move"))
        .child(act(ui::Icon::Copy, tr("Nhân bản"), "duplicate"))
        .child(icon_item(
            ui::Icon::Pin,
            tr("Ghim tab"),
            None,
            move || store.pinned.with(|t| t.contains(&path())),
            run("pin-tab"),
        ))
        .child(icon_item(
            ui::Icon::Lock,
            move || {
                SharedString::from(if !store.shows(&path()) {
                    // Only the note in view is known to be locked or not.
                    tr("Khoá / mở khoá trang")
                } else if store.locked() {
                    tr("Mở khoá")
                } else {
                    tr("Khoá trang")
                })
            },
            None,
            || false,
            run("lock"),
        ))
        .child(menu_rule())
        .child(act(ui::Icon::History, tr("Lịch sử phiên bản…"), "history"))
        .child(act(ui::Icon::Download, tr("Xuất HTML…"), "export-html"))
        .child(act(
            ui::Icon::Trash,
            tr("Chuyển vào thùng rác"),
            "trash-note",
        ))
}

/// How the note shows, its details, and what can be done with it.
fn more_menu() -> impl IntoElement {
    use crate::views_ui::{icon_item, menu_rule, popup};
    let store = store();
    let mode = move |reading: bool, source: bool| {
        move || {
            batch(|| {
                store.finding.set(false);
                store.reading.set(reading);
                store.source.set(source);
            })
        }
    };
    popup(nsh_base::menu().align(Align::End))
        .trigger(ui::icon_btn(ui::Icon::More, tr("Thêm"), || {}))
        .child(when(
            move || !store.locked(),
            move || {
                view()
                    .child(icon_item(
                        ui::Icon::Edit,
                        tr("Trực quan"),
                        None,
                        move || !store.reading.get() && !store.source.get(),
                        mode(false, false),
                    ))
                    .child(icon_item(
                        ui::Icon::Code,
                        "Markdown",
                        None,
                        move || !store.reading.get() && store.source.get(),
                        mode(false, true),
                    ))
                    .child(icon_item(
                        ui::Icon::Book,
                        tr("Đọc"),
                        None,
                        move || store.reading.get(),
                        move || store.reading.set(true),
                    ))
                    .child(menu_rule())
            },
        ))
        .child(note_items(move || store.open_path().unwrap_or_default()))
        .child(menu_rule())
        .child(
            ui::muted(move || {
                let c = store.words.get();
                SharedString::from(tf!(
                    "{a} từ · {b} ký tự · {c} phút đọc",
                    a = c.words,
                    b = c.chars,
                    c = c.minutes()
                ))
            })
            .px_2()
            .py_1(),
        )
        .children(store.inspector.with_untracked(|i| {
            i.times.as_ref().map(|(_, changed)| {
                ui::muted(tf!("Sửa lần cuối {changed}", changed = changed))
                    .px_2()
                    .pb_1()
                    .into_element()
            })
        }))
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
            on_key_with(
                "escape",
                KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    ..Default::default()
                },
                move |_| store.finding.set(false),
            );
            let status = move || {
                SharedString::from(match found.get() {
                    Some((0, _)) | None if query.with(String::is_empty) => String::new(),
                    Some((0, _)) | None => tr("Không thấy").to_owned(),
                    Some((n, Some(i))) => format!("{}/{n}", i + 1),
                    Some((n, None)) => tf!("{n} chỗ", n = n),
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
                // Asked for again, the field takes the keyboard again.
                .child(dynamic(move || {
                    store.find_rev.get();
                    ui::field(tr("Tìm trong note"), query)
                        .w(px(220.0))
                        .auto_focus(true)
                        .on_submit(move |_: &str| {
                            if let Some(a) = api() {
                                a.run(EditorCommand::FindNext);
                            }
                        })
                }))
                .child(ui::muted(status).w(px(72.0)))
                .child(ui::icon_btn("↑", tr("Kết quả trước"), move || {
                    if let Some(a) = api() {
                        a.run(EditorCommand::FindPrevious);
                    }
                }))
                .child(ui::icon_btn("↓", tr("Kết quả sau"), move || {
                    if let Some(a) = api() {
                        a.run(EditorCommand::FindNext);
                    }
                }))
                .child(ui::field(tr("Thay bằng"), replace).w(px(180.0)))
                .child(ui::btn(
                    tr("Thay"),
                    crate::ui::Variant::Outline,
                    crate::ui::Size::Sm,
                    move || {
                        if let Some(a) = api() {
                            a.replace(replace.get_untracked());
                        }
                    },
                ))
                .child(ui::btn(
                    tr("Thay tất cả"),
                    crate::ui::Variant::Outline,
                    crate::ui::Size::Sm,
                    move || {
                        if let Some(a) = api() {
                            let n = a.replace_all(replace.get_untracked()).count;
                            store.say(tf!("Đã thay {n} chỗ.", n = n), false);
                        }
                    },
                ))
                .child(view().flex_1())
                .child(ui::icon_btn(
                    ui::Icon::Close,
                    tr("Đóng thanh tìm"),
                    move || store.finding.set(false),
                ))
        },
    )
}

/// How far the strip of tabs fades at an edge that hides more of them.
const TAB_FADE: f32 = 44.0;
/// Every tab is this wide, whatever its title: `+` moves when a tab comes or
/// goes, not when another note shows in one or a title is typed.
const TAB_WIDTH: f32 = 176.0;
/// Kept free after `+` when the tabs fill the bar: to drag the window by, and
/// between `+` and the buttons Windows and Linux draw at that end.
const TAB_BAR_END: f32 = 40.0;

/// Where to scroll a strip `width` wide, now at `now`, to show the tab at
/// `(x, w)` clear of the faded edges. None: it shows already.
fn tab_reveal((x, w): (f32, f32), now: f32, width: f32) -> Option<f32> {
    let to = if x - TAB_FADE < now || w + 2.0 * TAB_FADE > width {
        x - TAB_FADE
    } else if x + w + TAB_FADE > now + width {
        x + w + TAB_FADE - width
    } else {
        return None;
    };
    Some(to.max(0.0))
}

/// The top row: Back, Forward, the open notes and `+`. Always there, over
/// every page.
pub fn tabs() -> impl IntoElement {
    let store = store();
    // Each tab's place in the strip: to drop a dragged one, to show the open one.
    let places = signal(BTreeMap::<String, (f32, f32)>::new());
    let strip = element_ref();
    let width = signal(0.0_f32);
    let content = signal(0.0_f32);
    let offset = signal(0.0_f32);
    // The open note's tab stays in sight: when another opens, when it moves
    // or grows, when the strip narrows. Not while the person scrolls.
    let open = computed(move || {
        let p = store.open_path()?;
        places.with(|m| m.get(&p).copied())
    });
    effect(move || {
        let (Some(_), _) = (open.get(), width.get()) else {
            return;
        };
        spawn(async move {
            // The new width of the content is in place by then.
            next_frame().await;
            let Some(at) = open.get_untracked() else {
                return;
            };
            if let Some(to) = tab_reveal(at, offset.get_untracked(), width.get_untracked()) {
                strip.scroll_to(Point::new(px(to), px(0.0)), false);
            }
        });
    });
    // How far the strip scrolls. One scrolled to its end that gets wider (the
    // sidebar hides, the window grows) or loses a tab goes back with it:
    // Windows leaves it past its end, with a gap before `+`.
    let room = computed(move || (content.get() - width.get()).max(0.0));
    effect(move || {
        let room = room.get();
        if offset.get_untracked() > room + 0.5 {
            strip.scroll_to(Point::new(px(room), px(0.0)), false);
        }
    });
    // Whether tabs hide past the left and the right edge.
    let hides = computed(move || {
        let room = room.get();
        let at = offset.get().min(room);
        (at > 1.0, at < room - 1.0)
    });
    // The mask is on a view around the strip: it stays while the tabs
    // scroll under it.
    let fading = view()
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .mask_linear(deg(90.0), move || {
            let (left, right) = hides.get();
            if !left && !right {
                return Vec::new();
            }
            let edge = |hides| if hides { transparent_black() } else { black() };
            let w = width.get();
            vec![
                ColorStop::from((edge(left), px(0.0))),
                ColorStop::from((black(), px(TAB_FADE))),
                ColorStop::from((black(), px(w - TAB_FADE))),
                ColorStop::from((edge(right), px(w))),
            ]
        })
        .child(
            scroll()
                .horizontal()
                .scrollbar(false)
                .element_ref(&strip)
                .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
                .on_scroll(move |e: &ScrollEvent| offset.set(e.offset.x.0))
                .min_w(px(0.0))
                .child(
                    view()
                        .flex_row()
                        .on_layout(move |b: &Bounds<Points>| content.set(b.size.width.0))
                        .child(each(
                            move || store.tabs.get(),
                            |p| p.clone(),
                            move |p, _| tab(p.get_untracked(), places),
                        )),
                ),
        );
    let bar = ui::top_bar(
        view()
            .flex_1()
            .min_w(px(0.0))
            .flex_row()
            .items_center()
            .gap_0p5()
            .role(AccessibilityRole::Toolbar)
            .label(tr("Các note đang mở"))
            .child(when(
                move || !store.sidebar_open.get() && horizontal_size_class() != SizeClass::Compact,
                move || {
                    ui::icon_btn(ui::Icon::Sidebar, tr("Hiện thanh bên"), move || {
                        store.sidebar_open.set(true)
                    })
                },
            ))
            .child(
                ui::icon_btn(ui::Icon::ChevronLeft, tr("Lùi"), move || store.go_back())
                    .disabled(move || !store.can_back.get()),
            )
            .child(
                ui::icon_btn(ui::Icon::Chevron, tr("Tới"), move || store.go_forward())
                    .disabled(move || !store.can_forward.get()),
            )
            .child(
                view()
                    .flex_row()
                    .flex_shrink(1.0)
                    .min_w(px(0.0))
                    .h(px(ui::TOP_BAR))
                    .ml_1p5()
                    .border_l_1()
                    .border_color(move || theme().border)
                    .child(fading),
            )
            .child(
                ui::icon_btn(ui::Icon::Plus, tr("Note mới (tab)"), move || {
                    commands::run(store, "new-note")
                })
                .flex_shrink_0()
                .ml_1()
                .mr(px(TAB_BAR_END)),
            ),
    );
    // The line under the bar is behind the tabs: the open note's covers it
    // and runs into the page below.
    view()
        .bg(move || theme().sidebar)
        .child(
            view()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .h(px(1.0))
                .bg(move || theme().border),
        )
        .child(bar)
}

/// The tab of the note `path`: pressed, it opens; dragged, it moves. Every
/// state has the same box: only colors change.
fn tab(path: String, places: Signal<BTreeMap<String, (f32, f32)>>) -> impl IntoElement {
    let store = store();
    // The row's own state is gone when it is cleaned up, and a last layout
    // can still come: those two keep the path themselves.
    let (gone, placed) = (path.clone(), path.clone());
    let p = stored(path);
    let path = move || p.get();
    let active = move || {
        store.main.with(|m| *m == Main::Note)
            && store
                .loaded
                .with(|l| l.as_ref().is_some_and(|l| p.with(|p| *p == l.path)))
    };
    let pinned = move || store.pinned.with(|t| p.with(|p| t.contains(p)));
    // Only looked at: in italics, the next note opened takes its place.
    let temp = move || store.temp.with(|t| p.with(|p| t.as_ref() == Some(p)));
    let title = move || SharedString::from(store.title_of(&path()).unwrap_or_else(path));
    let x = animated_value(0.0);
    let dragged = signal(false);
    // The strip's places are gone before its tabs when the whole strip goes
    // (another language): there is nothing left to keep then.
    let place = move |f: &dyn Fn(&mut BTreeMap<String, (f32, f32)>)| {
        if let Some(mut m) = untracked(|| places.try_get()) {
            f(&mut m);
            places.try_set(m);
        }
    };
    cleanup(move || {
        place(&|m| {
            m.remove(&gone);
        })
    });
    view()
        .test_id("tab")
        .group()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .h(px(ui::TOP_BAR))
        .w(px(TAB_WIDTH))
        .pr_1p5()
        .border_r_1()
        .border_b_1()
        .border_r_color(move || theme().border)
        .on_layout(move |b: &Bounds<Points>| {
            let at = (b.origin.x.0, b.size.width.0);
            place(&|m| {
                m.insert(placed.clone(), at);
            });
        })
        // The open one does not answer the pointer: it is where one is.
        .hover(|s| {
            s.bg(move || {
                if active() {
                    theme().background
                } else {
                    theme().accent
                }
            })
        })
        .transition_colors()
        .duration(ui::motion::INSTANT)
        .z_index(move || if dragged.get() { 10 } else { 0 })
        .style_with(move |s| {
            let s = if active() {
                s.bg(theme().background).border_b_color(theme().background)
            } else {
                s.border_b_color(theme().border)
            };
            if dragged.get() {
                s.bg(theme().popover).shadow_md()
            } else {
                s
            }
        })
        .pan_values(Some(&x), None)
        .bind_translate_x(&x)
        .pan_enabled(is_desktop)
        .on_pan_start(move |_: &PanEvent| dragged.set(true))
        .on_pan_end(move |e: &PanEvent| {
            dragged.set(false);
            x.set(0.0);
            if e.cancelled {
                return;
            }
            let me = path();
            let to = places.with_untracked(|m| {
                let (at, w) = m.get(&me).copied().unwrap_or_default();
                let middle = at + w / 2.0 + e.translation.x.0;
                m.iter()
                    .filter(|(p, (x, w))| **p != me && x + w / 2.0 < middle)
                    .count()
            });
            store.move_tab(&me, to);
        })
        // As in a browser; a pinned tab stays and says why.
        .on_mouse_up(move |e: &MouseEvent| {
            if e.button == Some(MouseButton::Middle) {
                store.close_tab(&path());
            }
        })
        .child(
            nsh_base::button()
                .on_press(move || store.open_pressed(path()))
                .selected(active)
                .flex_row()
                .items_center()
                .h_full()
                .flex_grow(1.0)
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .pl_3()
                .pr_1p5()
                .active(|s| s.opacity(0.7))
                // Inside: the strip clips what is around a tab.
                .focus_visible(|s| {
                    s.outline(px(2.0))
                        .outline_offset(px(-2.0))
                        .outline_color(move || theme().ring)
                })
                .tooltip(ui::tip(move || SharedString::from(path())))
                .accessibility_label(move || {
                    Some(if temp() {
                        tf!("{a} (mở tạm)", a = title()).into()
                    } else {
                        title()
                    })
                })
                .child(
                    text(title)
                        .style_with(move |s| if temp() { s.italic() } else { s })
                        .number_of_lines(1)
                        .flex_shrink(1.0)
                        .min_w(px(0.0))
                        .text_sm()
                        .text_color(move || {
                            if active() {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        .child(
            when(pinned, move || {
                ui::icon_btn(ui::Icon::Pin, tr("Bỏ ghim tab"), move || {
                    store.toggle_pin(path())
                })
                .size(px(20.0))
            })
            .otherwise(move || {
                ui::icon_btn(ui::Icon::Close, tr("Đóng tab"), move || {
                    store.close_tab(&path())
                })
                .size(px(20.0))
                .opacity(move || if active() { 1.0_f32 } else { 0.0 })
                .group_hover(|s| s.opacity(1.0))
                .focus_visible(|s| s.opacity(1.0))
            }),
        )
}

#[cfg(test)]
mod tab_tests {
    use super::tab_reveal;

    #[test]
    fn a_tab_is_revealed_only_when_it_is_cut() {
        // In sight: the strip stays where it is.
        assert_eq!(tab_reveal((200.0, 100.0), 100.0, 400.0), None);
        // Past the right edge, past the left one, the first tab.
        assert_eq!(tab_reveal((600.0, 100.0), 0.0, 400.0), Some(344.0));
        assert_eq!(tab_reveal((200.0, 100.0), 300.0, 400.0), Some(156.0));
        assert_eq!(tab_reveal((0.0, 100.0), 300.0, 400.0), Some(0.0));
        // A strip narrower than the tab shows where it starts.
        assert_eq!(tab_reveal((200.0, 100.0), 0.0, 90.0), Some(156.0));
    }
}

fn banners() -> impl IntoElement {
    let store = store();
    let conflict = move || matches!(store.save_state.get(), SaveState::Conflict(_));
    view()
        .child(when(
            move || store.read_only.get(),
            || {
                ui::banner(
                    tr("Kho đang được một cửa sổ Corvi khác giữ: bạn chỉ xem, không sửa được ở đây."),
                    false,
                )
            },
        ))
        .child(when(conflict, move || {
            ui::banner(
                tr("Note này vừa đổi trên đĩa trong lúc bạn sửa. Chưa có gì bị ghi đè."),
                true,
            )
            .child(ui::btn(
                tr("Giữ bản của tôi"),
                Variant::Primary,
                Size::Sm,
                move || store.resolve_keep_mine(),
            ))
            .child(ui::btn(
                tr("Lưu bản của tôi thành note mới"),
                Variant::Outline,
                Size::Sm,
                move || store.resolve_take_disk(true),
            ))
            .child(ui::btn(
                tr("Dùng bản trên đĩa"),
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
                        SharedString::from(tf!("Có bản nháp chưa lưu của “{a}” từ lần trước.", a = path()))
                    },
                    false,
                )
                .child(ui::btn(
                    tr("Khôi phục"),
                    Variant::Primary,
                    Size::Sm,
                    move || {
                        let (p, t) = d.get();
                        store.restore_draft(p, t);
                    },
                ))
                .child(ui::btn(
                    tr("Bỏ bản nháp"),
                    Variant::Ghost,
                    Size::Sm,
                    move || store.discard_draft(path()),
                ))
            },
        ))
}

/// Under the note: its words, and whether it is saved. Nothing here moves:
/// the count has its own width, the state is a dot, and "try again" comes in
/// on the free side.
fn status_line() -> impl IntoElement {
    let store = store();
    let state = move || match store.save_state.get() {
        SaveState::Saved => tr("Đã lưu").into(),
        SaveState::Dirty => tr("Chưa lưu…").into(),
        SaveState::Saving => tr("Đang lưu…").into(),
        SaveState::Conflict(_) => tr("Xung đột: chưa ghi").into(),
        SaveState::Error(e) => SharedString::from(tf!("Lỗi lưu: {e}", e = e)),
    };
    let color = move || match store.save_state.get() {
        SaveState::Saved => ui::success(),
        SaveState::Dirty | SaveState::Saving => ui::pending(),
        SaveState::Conflict(_) | SaveState::Error(_) => theme().destructive,
    };
    let failed = move || matches!(store.save_state.get(), SaveState::Error(_));
    when(
        move || store.loaded.with(Option::is_some),
        move || {
            view()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                // As tall as the sidebar's footer, whose line it continues.
                .h(px(40.0))
                .px_4()
                .child(when(failed, move || {
                    ui::btn(tr("Thử lại"), Variant::Outline, Size::Sm, move || {
                        store.spawn(async move { store.flush().await });
                    })
                }))
                .child(
                    ui::muted(move || {
                        SharedString::from(tf!("{a} từ", a = store.words.get().words))
                    })
                    .test_id("word-count")
                    // Room for six digits.
                    .min_w(px(96.0))
                    .number_of_lines(1)
                    .text_right()
                    .tabular_nums(),
                )
                .child(ui::dot(color, state).test_id("save-state"))
        },
    )
}

/// The frontmatter key Corvi writes once and never edits from the UI.
const NOTE_ID: &str = "note_id";

/// How the inspector names a property: the common keys in Vietnamese, the
/// rest as written. The file keeps its own key.
pub(crate) fn prop_label(key: &str) -> &str {
    match key {
        "status" => tr("Trạng thái"),
        "due" => tr("Hạn"),
        "tags" => tr("Thẻ"),
        "priority" => tr("Ưu tiên"),
        "aliases" => tr("Tên khác"),
        "cover" => tr("Ảnh bìa"),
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
                .child(ui::icon_btn(
                    ui::Icon::Copy,
                    tr("Chép note_id"),
                    move || {
                        if let Some(v) = id() {
                            drop(set_clipboard_text(v));
                            store.say(tr("Đã chép note_id.").to_owned(), false);
                        }
                    },
                ))
        },
    )
}

/// Vietnamese name of a property kind, for hints and errors.
pub(crate) fn kind_name(kind: &str) -> &'static str {
    match kind {
        "number" => tr("số"),
        "date" => tr("ngày (YYYY-MM-DD)"),
        "checkbox" => tr("true hoặc false"),
        "list" => tr("danh sách, cách nhau bằng dấu phẩy"),
        _ => tr("chữ"),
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
            store.say(tf!("“{key}” không dùng được làm tên thuộc tính (không chứa “:”, không bắt đầu bằng ký hiệu).", key = key), true);
            return;
        }
        if i.with_untracked(|i| i.props.iter().any(|(k, _)| *k == key)) {
            store.say(tf!("Note đã có thuộc tính “{key}”.", key = key), true);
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
                    SharedString::from(tf!(
                        "YAML lỗi, giữ nguyên tệp: {a}",
                        a = i.with(|i| i.yaml_error.clone().unwrap_or_default())
                    ))
                })
                .text_xs()
                .px_2()
                .text_color(move || theme().destructive)
            },
        ))
        .child(when(
            move || i.with(|i| i.props.iter().all(|(k, _)| k == NOTE_ID) && i.yaml_error.is_none()),
            || ui::muted(tr("Không có.")).px_2(),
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
                            .child(ui::muted(tr("Tạo lúc")).w(px(84.0)))
                            .child(ui::muted(move || SharedString::from(t(|t| t.0.clone())))),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(ui::muted(tr("Sửa lúc")).w(px(84.0)))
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
                        ui::field(tr("Tên mới"), new_key)
                            .flex_1()
                            .min_w(px(0.0))
                            .h_7()
                            .px_2()
                            .text_xs()
                            .test_id("prop-new-key")
                            .on_submit(move |_: &str| add()),
                    )
                    .child(
                        ui::field(tr("Giá trị"), new_value)
                            .flex_1()
                            .min_w(px(0.0))
                            .h_7()
                            .px_2()
                            .text_xs()
                            .test_id("prop-new-value")
                            .on_submit(move |_: &str| add()),
                    )
                    .child(ui::icon_btn(ui::Icon::Plus, tr("Thêm thuộc tính"), add))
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
                tr("Bật/tắt"),
                move || edit_prop(store, FileEdit::Set(k.clone(), md::Value::Bool(!on))),
            )
            .accessibility_label(key.clone())
            .disabled(locked)
            .into_element()
        }
        md::Value::Raw(_) => ui::muted(tr("Cấu trúc YAML lồng, sửa trong nguồn (⌘⇧M)."))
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
                            tf!(
                                "“{key2}” cần {a}: “{text}” không hợp lệ.",
                                key2 = key2,
                                a = kind_name(kind),
                                text = text
                            ),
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
                    _ => tr("Trống"),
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
                        tr("Gửi email")
                    } else if url.starts_with("tel:") {
                        tr("Gọi số này")
                    } else if url.starts_with("vault:") {
                        tr("Mở tệp")
                    } else {
                        tr("Mở trang web")
                    };
                    ui::icon_btn(ui::Icon::External, what, move || {
                        let url = url.clone();
                        if let Some(t) = url.strip_prefix("vault:") {
                            store.open_vault_file(t.to_owned());
                            return;
                        }
                        store.spawn(async move {
                            if !open_url(url.clone()).await {
                                store.say(tf!("Không mở được {url}", url = url), true);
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
                            .label(tf!(
                                "Chọn giá trị đã dùng cho {a}",
                                a = pick.with(|p| p.0.clone())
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
                    tf!("Xóa thuộc tính {k}", k = k),
                    move || edit_prop(store, FileEdit::Remove(k.clone())),
                )
            },
        ))
}

/// Outline, properties, backlinks and the links out of the open note.
pub fn inspector() -> View {
    let store = store();
    let i = store.inspector;
    // Above the scroll, not in it: the system's window buttons may be over
    // this corner, and nothing may scroll under them.
    let head = ui::top_bar(
        view()
            .flex_1()
            .min_w(px(0.0))
            .flex_row()
            .items_center()
            .pl_3()
            .child(
                text(tr("Chi tiết"))
                    .flex_1()
                    .number_of_lines(1)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .role(AccessibilityRole::Header),
            )
            .child(ui::icon_btn(
                ui::Icon::Close,
                tr("Ẩn bảng chi tiết"),
                move || store.inspector_open.set(false),
            )),
    );
    view().bg(move || theme().background).child(head).child(
        scroll().flex_1().child(
            view()
                .px_3()
                .pb_6()
                .child(ui::section(tr("THUỘC TÍNH")).pt_2())
                .child(properties())
                .child(ui::section("MỤC LỤC"))
                .child(when(
                    move || i.with(|i| i.outline.is_empty()),
                    || ui::muted(tr("Chưa có tiêu đề.")).px_2(),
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
                                    .child(ui::fold(folded, tr("Gập mục"), move || {
                                        let line = h.with(|h| h.line);
                                        if let Some(n) = i
                                            .with(|i| i.outline.iter().position(|o| o.line == line))
                                        {
                                            store.toggle_fold(n);
                                        }
                                    }))
                                    .child(ui::icon_btn(
                                        ui::Icon::External,
                                        tr("Tách mục thành note"),
                                        move || {
                                            store.extract_line.set(Some(h.with(|h| h.line)));
                                            store.overlay.set(Overlay::Extract);
                                        },
                                    ))
                                    .child(ui::star(
                                        starred,
                                        tr("Đánh dấu tiêu đề"),
                                        move || store.toggle_bookmark(item()),
                                    )),
                            )
                    },
                ))
                .child(ui::section(move || {
                    SharedString::from(tf!(
                        "LIÊN KẾT NGƯỢC · {a}",
                        a = i.with(|i| i.backlinks.len())
                    ))
                }))
                .child(when(
                    move || i.with(|i| i.backlinks.is_empty()),
                    || ui::muted(tr("Chưa note nào trỏ tới đây.")).px_2(),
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
                                SharedString::from(tf!(
                                    "NHẮC ĐẾN CHƯA LIÊN KẾT · {a}",
                                    a = i.with(|i| i.mentions.len())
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
                                            tr("Liên kết"),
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
                .child(ui::section(tr("LIÊN KẾT RA")))
                .child(each(
                    move || i.with(|i| i.outgoing.clone()),
                    |(t, line, _)| (t.clone(), *line),
                    move |o, _| {
                        let label = move || {
                            o.with(|(t, _, r)| match r {
                                Resolved::One(_) => SharedString::from(t.clone()),
                                Resolved::Ambiguous(_) => tf!("{t} — trùng tên", t = t).into(),
                                Resolved::Missing => tf!("{t} — chưa có, bấm để tạo", t = t).into(),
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
                .child(ui::section(tr("ĐỒ THỊ CỤC BỘ")).flex_1())
                .child(
                    ui::btn(
                        move || SharedString::from(tf!("Độ sâu {a}", a = depth.get())),
                        Variant::Ghost,
                        Size::Sm,
                        move || depth.update(|d| *d = if *d == 1 { 2 } else { 1 }),
                    )
                    .accessibility_label(tr("Đổi độ sâu đồ thị")),
                ),
        )
        .child(when(
            move || data.with(|(n, _)| n.len() <= 1),
            || ui::muted(tr("Note này chưa liên kết với note nào.")).px_2(),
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
