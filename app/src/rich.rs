//! The WYSIWYG note: the file's Markdown read into a rich editor's document
//! and written back. The frontmatter never enters the document; wikilinks
//! travel as `wiki:` links (`md::to_rich` / `md::from_rich`).

use crate::lang::tr;
use std::sync::{Arc, OnceLock};

use nsh_base::rich_editor::{
    commands::{
        BoxCommand, chain, command, get_mark_range, set_block_type,
        tiptap::{clear_nodes, toggle_list},
        wrap_in, wrap_in_list,
    },
    extensions::{
        Extension, ExtensionManager, GlobalAttributes,
        code_block::CodeBlockHighlightOptions,
        kit,
        link::{LinkOptions, link, unset_link},
        markdown::markdown,
        suggestion::{
            SuggestionOptions, SuggestionTrigger, replace_suggestion, suggestion, suggestion_state,
        },
    },
    formats::{DocFormat, MarkdownFormat},
    model::{AttrSpec, Fragment, Mark, Node, ResolvedPos, Schema, Slice},
    state::{
        ADD_TO_HISTORY, Decoration, DecorationKind, DecorationSet, EditorState, EditorStateConfig,
        PluginKey, PluginSpec, PluginState, TextSelection, Transaction,
    },
    tables::commands::insert_table,
    transform::MarkMatch,
    view::{EditorSession, NodeViews},
};
use serde_json::json;

use corvi_core::{md, views::Layout};

use crate::{spoiler, tables};

/// The starter kit without what Markdown cannot store (underline, colors,
/// alignment, sub/superscript) or would rewrite as typed (smart quotes),
/// plus tables.
fn manager() -> &'static ExtensionManager {
    static M: OnceLock<ExtensionManager> = OnceLock::new();
    M.get_or_init(|| {
        let starter = kit::starter_kit().configure(json!({
            "underline": false, "highlight": false, "subscript": false, "superscript": false,
            "textStyle": false, "textAlign": false, "typography": false,
            "codeBlockHighlight": false, "code": false,
            // In the text, where the note has it: a block would split its
            // paragraph when the note is written back.
            "image": { "inline": true },
        }));
        // Code blocks are colored by their language; one that names none (the
        // `/` menu's) by the one its code seems to be in, which is only shown,
        // never written to the note.
        let mut highlight = CodeBlockHighlightOptions::default();
        highlight.detect_language = Some(Arc::new(|code| {
            corvi_core::code::guess_language(code).map(str::to_owned)
        }));
        let highlight = kit::code_block_highlight_with(highlight);
        // A table column's alignment (`:--:`) is its cells' paragraphs'
        // `textAlign`; with no keys, so other paragraphs (which Markdown
        // cannot align) never get one.
        let cell_align = Extension::new("cellAlign").add_global_attributes(|_| {
            let mut attr = AttrSpec::default();
            attr.default = Some(serde_json::Value::Null);
            let mut callout = AttrSpec::default();
            callout.default = Some(serde_json::Value::Null);
            vec![
                GlobalAttributes::new(vec!["paragraph".into()], vec![("textAlign".into(), attr)]),
                // The family of a `> [!kind]` callout, kept by `Callouts`.
                GlobalAttributes::new(vec!["blockquote".into()], vec![("callout".into(), callout)]),
            ]
        });
        // As wide as the text: a new table has room to write in.
        let table_kit = kit::table_kit().configure(json!({
            "table": { "fullWidth": true, "cellMinWidth": 64 },
        }));
        let looks = tables::extension();
        ExtensionManager::with_core(vec![
            starter,
            table_kit,
            cell_align,
            looks,
            highlight,
            spoiler::code(),
            spoiler::extension(),
        ])
        .expect("the kits resolve")
    })
}

fn schema() -> &'static Schema {
    manager().schema()
}

fn parse(body: &str) -> Node {
    let src = md::to_rich(&md::fold_table_looks(body));
    let doc = MarkdownFormat::default()
        .parse(schema(), &src)
        .unwrap_or_else(|e| {
            log::warn!("Markdown not read: {e}");
            MarkdownFormat::default()
                .parse(schema(), "")
                .expect("an empty document")
        });
    tables::read(spoiler::read(&src, doc))
}

/// An editor over the body of `text`. `open` gets a link's target and its
/// position when one is pressed with Mod held (or read-only).
#[cfg(test)]
pub fn session(text: &str, open: impl Fn(String, usize) + Send + Sync + 'static) -> EditorSession {
    session_with(text, open, NodeViews::new())
}

/// [`session`] with the app's own views of some node types.
pub fn session_with(
    text: &str,
    open: impl Fn(String, usize) + Send + Sync + 'static,
    views: NodeViews,
) -> EditorSession {
    let mut links = LinkOptions::default();
    // Any scheme a note may link to, but none that runs code when pressed.
    links.is_allowed_uri = Some(Arc::new(safe_uri));
    links.open = Some(Arc::new(move |p| {
        open(p.href.clone(), p.pos);
        true
    }));
    // First: while a `/query` is open, its keys are the menu's, not the keymap's.
    let mut plugins = vec![suggestion({
        let mut o = SuggestionOptions::default();
        o.key = SLASH.into();
        let mut t = SuggestionTrigger::default();
        t.char = "/".into();
        o.trigger = t;
        o.decoration_class = Some("text-primary".into());
        o.capture_keys = ["ArrowUp", "ArrowDown", "Enter", "Tab"]
            .map(String::from)
            .to_vec();
        o
    })];
    // `[[query` lists notes to link to (`WIKI`), titles with spaces included.
    plugins.push(suggestion({
        let mut o = SuggestionOptions::default();
        o.key = WIKI.into();
        let mut t = SuggestionTrigger::default();
        t.char = "[[".into();
        t.allow_spaces = true;
        t.allowed_prefixes = None;
        o.trigger = t;
        o.decoration_class = Some("text-primary".into());
        o.capture_keys = ["ArrowUp", "ArrowDown", "Enter", "Tab"]
            .map(String::from)
            .to_vec();
        o
    }));
    plugins.extend(markdown(Default::default()));
    plugins.extend(manager().plugins());
    plugins.extend(link(links));
    plugins.push(Arc::new(Callouts));
    plugins.push(Arc::new(tables::Tables));
    plugins.push(Arc::new(Folds));
    let config = EditorStateConfig::new(schema().clone())
        .doc(parse(md::split_frontmatter(text).1))
        .plugins(plugins);
    let state = EditorState::create(config).expect("valid plugins and document");
    let session = EditorSession::new(state.clone(), views);
    if let Some(tr) = sync_callouts(&state) {
        let _ = session.dispatch(tr);
    }
    session
}

/// The `/` menu's plugin key.
pub const SLASH: &str = "slash";

/// A block the `/` menu makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Text,
    Heading(u8),
    Bullets,
    Numbers,
    Tasks,
    Quote,
    Callout,
    Code,
    Table,
    /// Pictures and videos picked from the computer (`commands`).
    Media,
    /// The note's subpages as a table, a board or a calendar
    /// (`Store::embed_view`).
    View(Layout),
    Divider,
    Footnote,
}

/// The `/` menu: each block, its label, the words it is found by (accents
/// and case aside, `text::fold`) and what it makes.
pub const BLOCKS: [(Block, &str, &str, &str); 18] = [
    (
        Block::Text,
        "Văn bản",
        "text paragraph doan",
        "Đoạn văn thường",
    ),
    (
        Block::Heading(1),
        "Tiêu đề 1",
        "h1 heading",
        "Tiêu đề lớn của phần",
    ),
    (Block::Heading(2), "Tiêu đề 2", "h2 heading", "Tiêu đề vừa"),
    (Block::Heading(3), "Tiêu đề 3", "h3 heading", "Tiêu đề nhỏ"),
    (
        Block::Heading(4),
        "Tiêu đề 4",
        "h4 heading",
        "Tiêu đề nhỏ nhất",
    ),
    (
        Block::Bullets,
        "Danh sách",
        "bullet list ul",
        "Các mục có dấu chấm đầu dòng",
    ),
    (
        Block::Numbers,
        "Danh sách số",
        "number ordered list ol",
        "Các mục đánh số thứ tự",
    ),
    (
        Block::Tasks,
        "Việc cần làm",
        "task todo checkbox",
        "Danh sách có ô đánh dấu",
    ),
    (
        Block::Quote,
        "Trích dẫn",
        "quote blockquote",
        "Lời trích, thụt vào",
    ),
    (
        Block::Callout,
        "Callout",
        "ghi chu note tip canh bao",
        "Khung nhấn mạnh một ý",
    ),
    (
        Block::Code,
        "Khối code",
        "code block",
        "Mã nguồn, giữ nguyên khoảng trắng",
    ),
    (
        Block::Table,
        "Bảng",
        "table",
        "Bảng 3 × 3, thêm hàng và cột sau",
    ),
    (
        Block::Media,
        "Ảnh hoặc video",
        "image picture photo video movie hinh phim",
        "Chọn tệp; cũng có thể dán hoặc kéo thả",
    ),
    (
        Block::View(Layout::Kanban),
        "Kanban",
        "board project du an trang thai",
        "Trang con xếp cột theo trạng thái",
    ),
    (
        Block::View(Layout::Calendar),
        "Lịch",
        "calendar project du an ngay",
        "Trang con xếp theo ngày hạn",
    ),
    (
        Block::View(Layout::Table),
        "Bảng dữ liệu",
        "database project du an",
        "Trang con và thuộc tính của chúng",
    ),
    (
        Block::Divider,
        "Đường kẻ",
        "divider hr rule",
        "Ngăn hai phần của note",
    ),
    (
        Block::Footnote,
        "Chú thích cuối trang",
        "footnote",
        "Số chú thích và lời ở cuối note",
    ),
];

/// The blocks whose label or words hold `query`, with their descriptions.
pub fn slash_matches(query: &str) -> Vec<(Block, &'static str, &'static str)> {
    let q = corvi_core::text::fold(query.trim());
    BLOCKS
        .iter()
        .filter(|(_, label, words, _)| {
            // Found by the words of either language.
            corvi_core::text::fold(&format!("{label} {} {words}", tr(label))).contains(&q)
        })
        .map(|(b, label, _, about)| (*b, tr(label), tr(about)))
        .collect()
}

/// The `view:Name` / `query:…` a paragraph embeds when it holds just
/// `![[view:Name]]` or `![[query:…]]` (a `wiki:!` link, `md::to_rich`).
pub fn embedded(node: &Node) -> Option<String> {
    if node.ty().name() != "paragraph" || node.child_count() != 1 {
        return None;
    }
    let text = node.child(0);
    let href = text
        .marks()
        .iter()
        .find(|m| m.ty().name() == "link")?
        .attrs()
        .get("href")?
        .as_str()?
        .to_owned();
    let target = href.strip_prefix("wiki:!")?;
    (target.starts_with("view:") || target.starts_with("query:")).then(|| target.to_owned())
}

/// The `[[` link menu's plugin key.
pub const WIKI: &str = "wiki";

/// The active `/` query and where it starts, or `None`.
pub fn slash_query(state: &EditorState) -> Option<(String, usize, Option<String>, u64)> {
    menu_query(state, SLASH)
}

/// The active query of the menu `key` (`SLASH`, `WIKI`): its text, where it
/// starts, the last key the menu took and how many it took.
pub fn menu_query(state: &EditorState, key: &str) -> Option<(String, usize, Option<String>, u64)> {
    let s = suggestion_state(state, key)?;
    s.active.then(|| {
        (
            s.query.clone().unwrap_or_default(),
            s.range.from,
            s.last_key.clone(),
            s.key_count,
        )
    })
}

/// Replaces the `[[query` with a link to `target` (shown as `label`), as
/// `[[target|label]]` reads.
pub fn apply_link(session: &EditorSession, target: &str, label: &str) {
    let wiki = if target == label {
        format!("[[{target}]] ")
    } else {
        format!("[[{target}|{label}]] ")
    };
    let doc = parse(&wiki);
    let content = doc
        .maybe_child(0)
        .map(|p| p.content().clone())
        .unwrap_or_else(Fragment::empty);
    session.run(&replace_suggestion(WIKI, content));
}

/// Takes the `/query` out of the text.
pub fn clear_slash(session: &EditorSession) {
    session.run(&replace_suggestion(SLASH, Fragment::empty()));
}

/// Replaces the `/query` with `block`, the caret inside it.
pub fn apply_block(session: &EditorSession, block: Block) {
    clear_slash(session);
    let ty = |n: &str| schema().node_type(n).expect("the kit has it");
    let run = |c: BoxCommand| session.run(&c);
    match block {
        Block::Text => run(set_block_type(ty("paragraph"), None)),
        Block::Heading(l) => run(set_block_type(
            ty("heading"),
            Some([("level".to_owned(), serde_json::Value::from(l))].into()),
        )),
        Block::Bullets => run(wrap_in_list(ty("bulletList"), None)),
        Block::Numbers => run(wrap_in_list(ty("orderedList"), None)),
        Block::Tasks => run(wrap_in_list(ty("taskList"), None)),
        Block::Quote => run(wrap_in(ty("blockquote"), None)),
        Block::Callout => {
            if run(wrap_in(ty("blockquote"), None)) {
                let mut tr = session.state().tr();
                tr.insert_text("[!note] ", None, None);
                let _ = session.dispatch(tr);
            }
            true
        }
        Block::Code => run(set_block_type(ty("codeBlock"), None)),
        Block::Table => {
            let before = session.state().selection().from();
            if run(insert_table(3, 3, true)) {
                // The caret into the new table's first cell.
                let state = session.state();
                let mut cell = None;
                state.doc().descendants(&mut |n, pos, _, _| {
                    if cell.is_none() && pos >= before && n.ty().name() == "tableHeader" {
                        cell = Some(pos + 2);
                    }
                    cell.is_none()
                });
                if let Some(at) = cell {
                    let mut tr = state.tr();
                    tr.set_selection(TextSelection::create(state.doc(), at, None));
                    let _ = session.dispatch(tr);
                }
            }
            true
        }
        // Its view is saved first, off the UI thread: the menu asks the store.
        // So is a file: a dialog picks it.
        Block::View(_) | Block::Media => return,
        Block::Divider => {
            insert(session, "---\n");
            true
        }
        Block::Footnote => {
            add_footnote(session);
            true
        }
    };
    session.focus();
}

// -- formatting what is selected --------------------------------------------

/// The `href` a highlight travels as (`md::to_rich`).
const HIGHLIGHT: &str = "hl:";

/// The blocks a selection turns into; the others of [`BLOCKS`] are inserted.
pub fn turns_into() -> impl Iterator<Item = (Block, &'static str)> {
    BLOCKS
        .iter()
        .filter(|(b, ..)| {
            !matches!(
                b,
                Block::Table | Block::Media | Block::View(_) | Block::Divider | Block::Footnote
            )
        })
        .map(|(b, label, ..)| (*b, tr(label)))
}

/// What the text block at `at` is, by the innermost node that says.
fn kind_at(at: &ResolvedPos) -> Block {
    (1..=at.depth)
        .rev()
        .find_map(|d| {
            let node = at.node(d);
            Some(match node.ty().name() {
                "heading" => Block::Heading(node.attrs().get("level")?.as_u64()? as u8),
                "codeBlock" => Block::Code,
                "bulletList" => Block::Bullets,
                "orderedList" => Block::Numbers,
                "taskList" => Block::Tasks,
                "blockquote" if callout_family(node).is_some() => Block::Callout,
                "blockquote" => Block::Quote,
                _ => return None,
            })
        })
        .unwrap_or(Block::Text)
}

/// The selected text blocks, each by where its selected text starts and ends.
/// One with none of it selected is left out: the empty line kept last in a
/// note, the block after one selected by its whole line. None in or over a
/// table: a Markdown cell holds only text.
fn selected_blocks(state: &EditorState) -> Vec<(usize, usize)> {
    let sel = state.selection();
    let (from, to) = (sel.from(), sel.to());
    let mut blocks = Vec::new();
    let mut table = false;
    state.doc().nodes_between(from, to, &mut |n, pos, _, _| {
        table |= n.ty().name() == "table";
        if n.is_textblock() {
            let (start, end) = (from.max(pos + 1), to.min(pos + n.node_size() - 1));
            if start < end {
                blocks.push((start, end));
            }
        }
        !n.is_textblock()
    });
    if table { Vec::new() } else { blocks }
}

/// The kinds of the selected text blocks, each once.
pub fn selected_kinds(state: &EditorState) -> Vec<Block> {
    let mut kinds = Vec::new();
    for (start, _) in selected_blocks(state) {
        if let Ok(at) = state.doc().resolve(start) {
            let kind = kind_at(&at);
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
    }
    kinds
}

/// Takes the `[!kind]` out of the callouts whose first line is selected.
fn drop_callout_markers() -> BoxCommand {
    command(|state, dispatch| {
        let sel = state.selection();
        let mut tr = state.tr();
        let mut marks = Vec::new();
        state
            .doc()
            .nodes_between(sel.from(), sel.to(), &mut |n, pos, _, _| {
                if n.ty().name() == "blockquote" && callout_family(n).is_some() {
                    let first = n.child(0);
                    if first.is_textblock() && sel.from() <= pos + 1 + first.node_size() {
                        let text = first.text_content();
                        let rest = text.split_once(']').map_or("", |(_, r)| r);
                        let rest = rest.strip_prefix(['+', '-']).unwrap_or(rest).trim_start();
                        let len = text[..text.len() - rest.len()].encode_utf16().count();
                        marks.push((pos + 2, pos + 2 + len));
                    }
                }
                true
            });
        for (from, to) in marks.into_iter().rev() {
            if tr.delete(from, to).is_err() {
                return false;
            }
        }
        if let Some(dispatch) = dispatch {
            dispatch(tr);
        }
        true
    })
}

/// Starts the selected quote with `[!note]`: a callout.
fn mark_callout() -> BoxCommand {
    command(|state, dispatch| {
        let from = state.selection().resolved_from().clone();
        let mut tr = state.tr();
        // Not `insert_text`: it would take the first word's marks.
        let marker = Fragment::from(vec![schema().text("[!note] ", vec![])]);
        if tr.insert(from.start(from.depth), marker).is_err() {
            return false;
        }
        if let Some(dispatch) = dispatch {
            dispatch(tr);
        }
        true
    })
}

/// Turns the selected blocks into `block`, their text and the selection
/// kept, in one undo step. A list that becomes another kind of list changes
/// as a whole, so its nested items stay nested.
pub fn turn_into(session: &EditorSession, block: Block) {
    let ty = |n: &str| schema().node_type(n).expect("the kit has it");
    let kinds = selected_kinds(&session.state());
    let list = |b: &Block| matches!(b, Block::Bullets | Block::Numbers | Block::Tasks);
    if !kinds.is_empty() && kinds != [block] {
        // Only the blocks counted above.
        let state = session.state();
        let blocks = selected_blocks(&state);
        if let (Some((from, _)), Some((_, to))) = (blocks.first(), blocks.last()) {
            let mut tr = state.tr();
            tr.set_selection(TextSelection::create(state.doc(), *from, Some(*to)));
            let _ = session.dispatch(tr);
        }
        let mut steps = Vec::new();
        if !(list(&block) && kinds.iter().all(list)) {
            steps = vec![drop_callout_markers(), clear_nodes()];
        }
        match block {
            Block::Heading(l) => steps.push(set_block_type(
                ty("heading"),
                Some([("level".to_owned(), json!(l))].into()),
            )),
            Block::Code => steps.push(set_block_type(ty("codeBlock"), None)),
            Block::Bullets | Block::Numbers | Block::Tasks => {
                let (list, item) = match block {
                    Block::Bullets => ("bulletList", "listItem"),
                    Block::Numbers => ("orderedList", "listItem"),
                    _ => ("taskList", "taskItem"),
                };
                steps.push(toggle_list(ty(list), ty(item), false, Default::default()));
            }
            Block::Quote => steps.push(wrap_in(ty("blockquote"), None)),
            Block::Callout => steps.extend([wrap_in(ty("blockquote"), None), mark_callout()]),
            // Cleared, they are paragraphs. The rest are not in `turns_into`.
            _ => {}
        }
        session.run(&chain(steps));
    }
    session.focus();
}

/// The marks of `href` as the document has them.
fn link_mark(href: &str) -> Option<Mark> {
    schema()
        .mark_type("link")?
        .create(Some([("href".to_owned(), json!(href))].into()))
        .ok()
}

/// The first link in the selection, highlights aside.
pub fn selected_link(state: &EditorState) -> Option<String> {
    let mut found = None;
    for range in state.selection().ranges() {
        state
            .doc()
            .nodes_between(range.from.pos, range.to.pos, &mut |n, _, _, _| {
                if found.is_none() && n.is_text() {
                    found = n
                        .marks()
                        .iter()
                        .filter(|m| m.ty().name() == "link")
                        .find_map(|m| m.attrs().get("href")?.as_str())
                        .filter(|h| *h != HIGHLIGHT)
                        .map(str::to_owned);
                }
                found.is_none()
            });
    }
    found
}

/// Whether all the selected text is highlighted.
pub fn is_highlighted(session: &EditorSession) -> bool {
    session.is_active(
        Some("link"),
        Some([("href".to_owned(), json!(HIGHLIGHT))].into()),
    )
}

/// Adds `mark` to the selected text, line by line and without the spaces
/// around: `md::from_rich` reads a line at a time, and `== x ==` is no
/// highlight.
fn mark_lines(tr: &mut Transaction, state: &EditorState, mark: &Mark) {
    for range in state.selection().ranges() {
        let (from, to) = (range.from.pos, range.to.pos);
        state.doc().nodes_between(from, to, &mut |n, pos, _, _| {
            if !n.is_textblock() {
                return true;
            }
            if n.ty().allows_mark_type(mark.ty()) {
                let start = from.max(pos + 1);
                let end = to.min(pos + n.node_size() - 1);
                // Positions count UTF-16 units; what is not text is one.
                let text = state.doc().text_between(start, end, None, Some("\n"));
                let mut at = start;
                for line in text.split('\n') {
                    let units = |s: &str| s.encode_utf16().count();
                    let lead = units(line) - units(line.trim_start());
                    let word = units(line.trim());
                    if word > 0 {
                        let _ = tr.add_mark(at + lead, at + lead + word, mark.clone());
                    }
                    at += units(line) + 1;
                }
            }
            false
        });
    }
}

/// Highlights the selection (`==text==`), or takes the highlight off. A
/// selection with a link in it stays: both travel as the one link mark.
pub fn toggle_highlight(session: &EditorSession) {
    let state = session.state();
    let Some(mark) = link_mark(HIGHLIGHT).filter(|_| selected_link(&state).is_none()) else {
        return;
    };
    let mut tr = state.tr();
    if is_highlighted(session) {
        for range in state.selection().ranges() {
            let _ = tr.remove_mark(range.from.pos, range.to.pos, MarkMatch::Mark(mark.clone()));
        }
    } else {
        mark_lines(&mut tr, &state, &mark);
    }
    let _ = session.dispatch(tr);
    session.focus();
}

/// Takes bold, italic, strike, code, highlight and spoiler off the selection; its
/// links and footnotes stay.
pub fn clear_marks(session: &EditorSession) {
    let state = session.state();
    let mut tr = state.tr();
    for range in state.selection().ranges() {
        for ty in state.schema().mark_types() {
            let what = match ty.name() {
                "link" => link_mark(HIGHLIGHT).map(MarkMatch::Mark),
                _ => Some(MarkMatch::Type(ty)),
            };
            if let Some(what) = what {
                let _ = tr.remove_mark(range.from.pos, range.to.pos, what);
            }
        }
    }
    let _ = session.dispatch(tr);
    session.focus();
}

/// What is typed for a link as its `href`: an address as it is (a bare
/// `corvi.app` gets its `https://`), anything else a note's name, with or
/// without `[[ ]]`. None for nothing, or an address that runs code.
pub fn link_href(typed: &str) -> Option<String> {
    let t = typed.trim();
    let note = t.strip_prefix("[[").and_then(|t| t.strip_suffix("]]"));
    let web = |t: &str| {
        let host = t.split(['/', '?', '#']).next().unwrap_or_default();
        let end = host
            .rsplit_once('.')
            .map(|(name, end)| (name.is_empty(), end));
        !t.contains(char::is_whitespace)
            && end.is_some_and(|(bare, end)| {
                !bare
                    && end.len() > 1
                    && end != "md"
                    && end.chars().all(|c| c.is_ascii_alphabetic())
            })
    };
    let href = match note {
        None if t.contains("://") || t.starts_with("mailto:") => t.to_owned(),
        None if web(t) => format!("https://{t}"),
        _ => {
            // What a `[[…]]` cannot hold.
            let name: String = note
                .unwrap_or(t)
                .chars()
                .filter(|c| !matches!(c, '[' | ']' | '|' | '<' | '>'))
                .collect();
            let name = name.trim();
            (!name.is_empty()).then(|| format!("wiki:{name}"))?
        }
    };
    safe_uri(&href).then_some(href)
}

/// An `href` as it is typed ([`link_href`]).
pub fn link_typed(href: &str) -> String {
    match href.strip_prefix("wiki:") {
        Some(note) => format!("[[{note}]]"),
        None => href.to_owned(),
    }
}

/// Links the selection to `href`, or unlinks it; within a link, all of it.
pub fn set_link(session: &EditorSession, href: Option<&str>) {
    let state = session.state();
    let sel = state.selection();
    let around = schema()
        .mark_type("link")
        .and_then(|ty| get_mark_range(sel.resolved_from(), &ty, None))
        .filter(|(from, to)| *from <= sel.from() && *to >= sel.to());
    if let Some((from, to)) = around {
        let mut tr = state.tr();
        tr.set_selection(TextSelection::create(state.doc(), from, Some(to)));
        let _ = session.dispatch(tr);
    }
    let state = session.state();
    match href.map(link_mark) {
        Some(Some(mark)) => {
            let mut tr = state.tr();
            mark_lines(&mut tr, &state, &mark);
            let _ = session.dispatch(tr);
        }
        Some(None) => {}
        None => {
            if let Some(ty) = schema().mark_type("link") {
                session.run(&unset_link(ty));
            }
        }
    }
    session.focus();
}

/// A new footnote: `[^n]` at the caret and `[^n]: ` as the note's last
/// paragraph, the caret in it to write the note.
fn add_footnote(session: &EditorSession) {
    let state = session.state();
    let mut n = 0;
    state.doc().descendants(&mut |node, _, _, _| {
        if let Some(id) = node
            .text()
            .and_then(|t| t.strip_prefix('^'))
            .and_then(|t| t.parse::<u32>().ok())
        {
            n = n.max(id);
        }
        true
    });
    let n = n + 1;
    insert(session, &format!("[^{n}]"));
    let state = session.state();
    let end = state.doc().content().size();
    let mut tr = state.tr();
    if tr
        .insert(
            end,
            parse(&tf!("[^{n}]: chú thích", n = n)).content().clone(),
        )
        .is_ok()
    {
        let caret = tr.doc().content().size().saturating_sub(1);
        let doc = tr.doc().clone();
        tr.set_selection(TextSelection::create(&doc, caret, None))
            .scroll_into_view();
        let _ = session.dispatch(tr);
    }
}

/// The language a code block names, if it does.
pub fn code_language(block: &Node) -> Option<String> {
    block
        .attrs()
        .get("language")
        .and_then(|l| l.as_str())
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
}

/// Names the language of the code block at `pos`, or none.
pub fn set_code_language(session: &EditorSession, pos: usize, language: Option<&str>) {
    let mut tr = session.state().tr();
    if tr
        .set_node_attribute(pos, "language", json!(language))
        .is_ok()
    {
        let _ = session.dispatch(tr);
    }
}

/// A callout's family, from its first line's `[!kind]`: what its look is
/// keyed by (`blockquote[callout=tip]`).
fn callout_family(quote: &Node) -> Option<&'static str> {
    let first = quote.first_child()?.text_content();
    let kind = first.strip_prefix("[!")?.split(']').next()?.to_lowercase();
    Some(match kind.as_str() {
        "tip" | "hint" | "important" | "success" | "check" | "done" => "tip",
        "warning" | "caution" | "attention" | "question" | "help" | "faq" => "warning",
        "danger" | "error" | "bug" | "failure" | "fail" | "missing" => "danger",
        _ => "info",
    })
}

/// The steps that bring each blockquote's `callout` in line with its text;
/// none when they all are. Not an undo step: it follows the typing.
fn sync_callouts(state: &EditorState) -> Option<Transaction> {
    let mut tr = state.tr();
    let mut changed = false;
    state.doc().descendants(&mut |n, pos, _, _| {
        if n.is_textblock() {
            return false;
        }
        if n.ty().name() == "blockquote" {
            let want = callout_family(n).map_or(serde_json::Value::Null, serde_json::Value::from);
            if n.attrs().get("callout") != Some(&want)
                && tr.set_node_attribute(pos, "callout", want).is_ok()
            {
                changed = true;
            }
        }
        true
    });
    changed.then(|| {
        tr.set_meta(ADD_TO_HISTORY, serde_json::Value::Bool(false));
        tr
    })
}

struct Callouts;

impl PluginSpec for Callouts {
    fn key(&self) -> PluginKey {
        PluginKey::new("corviCallouts")
    }

    fn append_transaction(
        &self,
        trs: &[Transaction],
        _old: &EditorState,
        new: &EditorState,
    ) -> Option<Transaction> {
        trs.iter()
            .any(|t| t.doc_changed())
            .then(|| sync_callouts(new))
            .flatten()
    }
}

// -- folding ---------------------------------------------------------------

const FOLD_META: &str = "corviFolds";

/// What names a heading for its fold, the same in the editor and in the
/// Markdown source: its folded text (markup left out), with `#n` from the
/// second heading of that text on.
pub fn heading_key(text: &str, seen: &mut Vec<String>) -> String {
    let base: String = corvi_core::text::fold(text)
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ')
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let n = seen.iter().filter(|k| **k == base).count();
    seen.push(base.clone());
    if n == 0 { base } else { format!("{base}#{n}") }
}

/// The document's top-level headings: (position, level, key).
fn headings(doc: &Node) -> Vec<(usize, u64, String)> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    doc.for_each(&mut |n, at, _| {
        if n.ty().name() == "heading" {
            let level = n.attrs().get("level").and_then(|l| l.as_u64()).unwrap_or(1);
            out.push((at, level, heading_key(&n.text_content(), &mut seen)));
        }
    });
    out
}

/// Folded headings, by key: their sections hide (a view state, never an
/// edit or an undo step).
struct Folds;

impl PluginSpec for Folds {
    fn key(&self) -> PluginKey {
        PluginKey::new(FOLD_META)
    }

    fn init_state(&self, _: &EditorStateConfig, _: &EditorState) -> Option<PluginState> {
        Some(Arc::new(Vec::<String>::new()))
    }

    fn apply_state(
        &self,
        tr: &Transaction,
        value: &PluginState,
        _: &EditorState,
        _: &EditorState,
    ) -> PluginState {
        match tr.get_meta(FOLD_META).and_then(|v| v.as_array()) {
            Some(keys) => Arc::new(
                keys.iter()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect::<Vec<_>>(),
            ),
            None => value.clone(),
        }
    }

    fn decorations(&self, state: &EditorState) -> Option<DecorationSet> {
        let folded = folds_of(state);
        if folded.is_empty() {
            return None;
        }
        let doc = state.doc();
        let heads = headings(doc);
        let mut decos = Vec::new();
        let mut hide_until: Option<u64> = None;
        doc.for_each(&mut |n, at, _| {
            let end = at + n.node_size();
            if let Some(&(_, level, ref key)) = heads.iter().find(|h| h.0 == at) {
                if hide_until.is_some_and(|l| level <= l) {
                    hide_until = None;
                }
                if hide_until.is_none() && folded.contains(key) {
                    hide_until = Some(level);
                    let mut a = std::collections::BTreeMap::new();
                    a.insert(
                        "class".into(),
                        json!("border-b border-dashed border-border pb-1"),
                    );
                    decos.push(Decoration::node(at, end, a));
                    return;
                }
            }
            if hide_until.is_some() {
                let mut a = std::collections::BTreeMap::new();
                a.insert("class".into(), json!("hidden"));
                decos.push(Decoration::node(at, end, a));
            }
        });
        Some(DecorationSet::create(doc, decos))
    }
}

/// A line of the note as it reads: a paragraph, a heading, a list item, a
/// line of a code block, a table's row, a rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub number: usize,
    /// Where it starts.
    pub at: usize,
    /// Text, with a caret at `at`; otherwise a block drawn as a whole.
    pub text: bool,
    /// The top-level block it is in: its index and position.
    pub block: (usize, usize),
}

/// The note's lines. Those a fold hides are counted and left out.
pub fn lines(state: &EditorState) -> Vec<Line> {
    fn walk(n: &Node, at: usize, block: (usize, usize), out: &mut Vec<Line>) {
        let mut push = |at, text| {
            let number = out.len() + 1;
            out.push(Line {
                number,
                at,
                text,
                block,
            });
        };
        if n.is_textblock() {
            push(at + 1, true);
            n.for_each(&mut |c, offset, _| {
                let at = at + 1 + offset;
                if c.ty().name() == "hardBreak" {
                    push(at + 1, true);
                } else if let Some(t) = c.text().filter(|t| t.contains('\n')) {
                    // Positions count UTF-16 units.
                    for (i, _) in t.encode_utf16().enumerate().filter(|(_, u)| *u == 10) {
                        push(at + i + 1, true);
                    }
                }
            });
        } else if n.is_leaf() {
            push(at, false);
        } else if n.ty().name() == "tableRow" {
            // One line, at the text of its first cell.
            let mut cells = Vec::new();
            n.for_each(&mut |c, offset, _| walk(c, at + 1 + offset, block, &mut cells));
            if let Some(first) = cells.first() {
                push(first.at, first.text);
            }
        } else {
            n.for_each(&mut |c, offset, _| walk(c, at + 1 + offset, block, out));
        }
    }
    let mut out = Vec::new();
    state
        .doc()
        .for_each(&mut |n, at, i| walk(n, at, (i, at), &mut out));
    if let Some(folds) = Folds.decorations(state) {
        let hidden: std::collections::HashSet<_> = folds
            .iter()
            .filter(|d| match &d.kind {
                DecorationKind::Node { attrs } => attrs.get("class") == Some(&json!("hidden")),
                _ => false,
            })
            .map(|d| d.from)
            .collect();
        out.retain(|l| !hidden.contains(&l.block.1));
    }
    out
}

fn folds_of(state: &EditorState) -> Vec<String> {
    PluginKey::new(FOLD_META)
        .get_state::<Vec<String>>(state)
        .map(|v| (*v).clone())
        .unwrap_or_default()
}

/// The keys of the folded headings.
pub fn folds(session: &EditorSession) -> Vec<String> {
    folds_of(&session.state())
}

/// Folds exactly the headings `keys` names.
pub fn set_folds(session: &EditorSession, keys: &[String]) {
    let mut tr = session.state().tr();
    tr.set_meta(FOLD_META, json!(keys));
    tr.set_meta(ADD_TO_HISTORY, json!(false));
    let _ = session.dispatch(tr);
}

/// Folds or unfolds the `nth` heading (in document order); the keys after.
pub fn toggle_fold(session: &EditorSession, nth: usize) -> Vec<String> {
    let Some((_, _, key)) = headings(session.state().doc()).into_iter().nth(nth) else {
        return folds(session);
    };
    let mut keys = folds(session);
    match keys.iter().position(|k| *k == key) {
        Some(i) => {
            keys.remove(i);
        }
        None => keys.push(key),
    }
    set_folds(session, &keys);
    keys
}

/// Which heading the caret is under (the last one before it), in order.
pub fn heading_at_caret(session: &EditorSession) -> Option<usize> {
    let state = session.state();
    let from = state.selection().from();
    headings(state.doc()).iter().rposition(|h| h.0 <= from)
}

/// The text of the text node at `pos`.
fn link_run(doc: &Node, pos: usize) -> Option<String> {
    let mut found = None;
    doc.descendants(&mut |n, at, _, _| {
        if found.is_some() {
            return false;
        }
        if n.is_text() && at <= pos && pos < at + n.node_size() {
            found = n.text().map(str::to_owned);
        }
        true
    });
    found
}

/// Moves to the other end of a footnote: from a reference (`fn:`) to its
/// definition (`fnd:`), and back to the first reference.
pub fn jump_footnote(session: &EditorSession, pos: usize, href: &str) {
    let state = session.state();
    let doc = state.doc();
    let Some(id) = link_run(doc, pos) else { return };
    let want = if href == "fn:" { "fnd:" } else { "fn:" };
    let mut to = None;
    doc.descendants(&mut |n, at, _, _| {
        if to.is_some() {
            return false;
        }
        let linked = n.marks().iter().any(|m| {
            m.ty().name() == "link" && m.attrs().get("href").and_then(|h| h.as_str()) == Some(want)
        });
        if n.is_text() && linked && n.text() == Some(id.as_str()) {
            to = Some(at);
        }
        true
    });
    let Some(at) = to else { return };
    let mut tr = state.tr();
    tr.set_selection(TextSelection::create(doc, at, None))
        .scroll_into_view();
    let _ = session.dispatch(tr);
    session.focus();
}

/// The document as the note's Markdown body, ending in one newline (the
/// editor keeps an empty paragraph last to type into).
/// Not `javascript:`, `vbscript:` or an HTML `data:` URI (spaces and case
/// ignored, as browsers do).
fn safe_uri(uri: &str) -> bool {
    let u: String = uri
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect::<String>()
        .to_ascii_lowercase();
    !(u.starts_with("javascript:") || u.starts_with("vbscript:") || u.starts_with("data:text/html"))
}

/// Pastes `text` as it is: a paragraph per line, nothing read as Markdown
/// or HTML.
pub fn paste_plain(session: &EditorSession, text: &str) {
    let esc = |l: &str| {
        l.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let html: String = text.lines().map(|l| format!("<p>{}</p>", esc(l))).collect();
    session.paste_html(&html);
}

pub fn body(session: &EditorSession) -> String {
    let doc = spoiler::write(&tables::write(schema(), session.state().doc()));
    let md = MarkdownFormat::default()
        .serialize(&doc)
        .unwrap_or_default();
    let md = md::from_rich(&spoiler::bars(&md));
    let md = md::unfold_table_looks(&md);
    let md = md.trim_end();
    if md.is_empty() {
        String::new()
    } else {
        format!("{md}\n")
    }
}

/// The document's first line with any text, as a title (`md::line_title`).
pub fn first_line(session: &EditorSession) -> Option<String> {
    let state = session.state();
    let mut found = None;
    state.doc().descendants(&mut |n, _, _, _| {
        if found.is_none() && n.is_textblock() {
            found = md::line_title(&n.text_content());
        }
        found.is_none() && !n.is_textblock()
    });
    found
}

/// Replaces the document with `body`, as one change undo takes back.
pub fn set_body(session: &EditorSession, body: &str) {
    become_doc(session, &parse(body), true);
}

/// Shows `body`, which another editor wrote: undo here leaves it alone.
pub fn mirror_body(session: &EditorSession, body: &str) {
    become_doc(session, &parse(body), false);
}

/// Shows in `to` what `from`, another editor of the same note, holds.
pub fn mirror(to: &EditorSession, from: &EditorSession) {
    become_doc(to, from.state().doc(), false);
}

/// Makes the document `doc`, changing it only where the two differ: the caret
/// and the folds elsewhere stay.
// ponytail: compares whole documents (shared blocks by pointer); replay the
// other editor's steps if typing in a huge note shown twice ever lags.
fn become_doc(session: &EditorSession, doc: &Node, undo: bool) {
    let state = session.state();
    let (old, new) = (state.doc().content(), doc.content());
    let Some(start) = old.find_diff_start(new, 0) else {
        return;
    };
    let (mut a, mut b) = diff_end(old, new, old.size(), new.size()).unwrap_or((start, start));
    // The same letter twice: the ends may reach back past the start.
    let over = start.saturating_sub(a.min(b));
    a += over;
    b += over;
    let begin = || {
        let mut tr = state.tr();
        if !undo {
            tr.set_add_to_history(false);
        }
        tr
    };
    let mut tr = begin();
    let fits = doc
        .slice(start, b, false)
        .is_ok_and(|part| tr.replace(start, a, part).is_ok())
        && tr.doc().content() == new;
    if !fits {
        tr = begin();
        if tr.replace_with(0, old.size(), new.clone()).is_err() {
            return;
        }
    }
    if let Err(e) = session.dispatch(tr) {
        log::warn!("the editor refused another one's change: {e}");
    }
}

/// Where `a` and `b` start to be the same up to their ends (ProseMirror's
/// `findDiffEnd`, counted from `at_a` and `at_b`); none when they are equal.
fn diff_end(a: &Fragment, b: &Fragment, at_a: usize, at_b: usize) -> Option<(usize, usize)> {
    let (mut at_a, mut at_b) = (at_a, at_b);
    let (mut i, mut j) = (a.child_count(), b.child_count());
    loop {
        if i == 0 || j == 0 {
            return (i != j).then_some((at_a, at_b));
        }
        (i, j) = (i - 1, j - 1);
        let (x, y) = (a.child(i), b.child(j));
        if x != y {
            if !x.same_markup(y) {
                return Some((at_a, at_b));
            }
            if let (Some(x), Some(y)) = (x.text(), y.text()) {
                let same: usize = x
                    .chars()
                    .rev()
                    .zip(y.chars().rev())
                    .take_while(|(x, y)| x == y)
                    .map(|(c, _)| c.len_utf16())
                    .sum();
                return Some((at_a - same, at_b - same));
            }
            let inside = diff_end(x.content(), y.content(), at_a - 1, at_b - 1);
            if inside.is_some() {
                return inside;
            }
        }
        at_a -= x.node_size();
        at_b -= y.node_size();
    }
}

/// Inserts Markdown at the selection (a template, links to attachments).
pub fn insert(session: &EditorSession, markdown: &str) {
    let state = session.state();
    let content = parse(markdown).content().clone();
    let mut tr = state.tr();
    tr.replace_selection(Slice::new(content, 0, 0))
        .scroll_into_view();
    let _ = session.dispatch(tr);
    session.focus();
}

/// Puts the caret in the `nth` heading (from 0) and scrolls to it.
pub fn go_to_heading(session: &EditorSession, nth: usize) {
    let state = session.state();
    let doc = state.doc();
    let mut seen = 0;
    let mut at = None;
    doc.descendants(&mut |n, pos, _, _| {
        if at.is_some() {
            return false;
        }
        if n.ty().name() == "heading" {
            if seen == nth {
                at = Some(pos + 1);
            }
            seen += 1;
            return false;
        }
        true
    });
    if let Some(at) = at {
        caret_to(session, at);
    }
}

/// Puts the caret at the first `needle` in the text and scrolls to it.
pub fn go_to_text(session: &EditorSession, needle: &str) {
    let state = session.state();
    let mut at = None;
    state.doc().descendants(&mut |n, pos, _, _| {
        if at.is_none() {
            at = n
                .text()
                .and_then(|t| t.find(needle))
                .map(|i| pos + n.text().unwrap()[..i].chars().count());
        }
        at.is_none()
    });
    if let Some(at) = at {
        caret_to(session, at);
    }
}

/// Moves the blocks the selection touches one place up or down among their
/// siblings: list items with everything nested in them inside a list, else
/// the document's blocks. One transaction, so one undo puts it back.
pub fn move_blocks(session: &EditorSession, up: bool) -> bool {
    let state = session.state();
    let doc = state.doc();
    let sel = state.selection();
    let (Ok(a), Ok(b)) = (doc.resolve(sel.from()), doc.resolve(sel.to())) else {
        return false;
    };
    let is_list = |n: &Node| matches!(n.ty().name(), "bulletList" | "orderedList" | "taskList");
    let mut d = a.shared_depth(sel.to());
    while d > 0 && !is_list(a.node(d)) {
        d -= 1;
    }
    let parent = a.node(d);
    let (i0, i1) = (a.index(d), b.index(d));
    if (up && i0 == 0) || (!up && i1 + 1 >= parent.child_count()) {
        return false;
    }
    let start = a.pos_at_index(i0, d);
    let end = a.pos_at_index(i1 + 1, d);
    let Ok(moved) = doc.slice(start, end, false) else {
        return false;
    };
    let mut tr = state.tr();
    let (at, shift): (usize, isize) = if up {
        let prev = parent.child(i0 - 1).node_size();
        (start - prev, -(prev as isize))
    } else {
        let next = parent.child(i1 + 1).node_size();
        (end + next - (end - start), next as isize)
    };
    if tr.delete(start, end).is_err() || tr.insert(at, moved.content).is_err() {
        return false;
    }
    let map = |p: usize| (p as isize + shift).max(0) as usize;
    let sel = TextSelection::create(tr.doc(), map(sel.anchor()), Some(map(sel.head())));
    tr.set_selection(sel).scroll_into_view();
    session.dispatch(tr).is_ok()
}

/// The `^id` of the text block the caret is in, given one at its end first
/// when it has none (`"text ^id"`, as Obsidian writes block ids).
pub fn block_id_at_caret(session: &EditorSession, fresh: &str) -> Option<String> {
    let state = session.state();
    let r = state.doc().resolve(state.selection().from()).ok()?;
    if !r.parent().is_textblock() {
        return None;
    }
    let text = r.parent().text_content();
    if let Some(id) = corvi_core::md::block_id(&text) {
        return Some(id.to_owned());
    }
    let mut tr = state.tr();
    let end = r.end(r.depth);
    tr.insert_text(&format!(" ^{fresh}"), Some(end), Some(end));
    session.dispatch(tr).ok()?;
    Some(fresh.to_owned())
}

/// The position of the top-level block the caret is in.
pub fn block_at_caret(session: &EditorSession) -> Option<usize> {
    let state = session.state();
    let from = state.selection().from();
    let r = state.doc().resolve(from).ok()?;
    (r.depth >= 1).then(|| r.before(1))
}

fn caret_to(session: &EditorSession, at: usize) {
    let state = session.state();
    let mut tr = state.tr();
    tr.set_selection(TextSelection::create(state.doc(), at, None))
        .scroll_into_view();
    let _ = session.dispatch(tr);
    session.focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a note looks like after a trip through the editor: the syntax
    /// Corvi relies on (frontmatter aside) comes back as it was.
    #[test]
    fn pasted_html_keeps_no_code_and_plain_paste_keeps_marks_as_text() {
        let s = session("", |_, _| {});
        s.paste_html(
            "<p>An <b>toàn</b><script>alert(1)</script> <a href=\"javascript:alert(1)\">x</a> <a href=\"https://a.vn\">y</a></p><style>p{}</style>",
        );
        let out = body_of(&s);
        assert!(out.contains("**toàn**"), "{out}");
        assert!(
            !out.contains("alert") && !out.contains("javascript"),
            "{out}"
        );
        assert!(out.contains("[y](https://a.vn)"), "{out}");
        let s = session("", |_, _| {});
        paste_plain(&s, "**không đậm**\n<b>thẻ</b>");
        let out = body_of(&s);
        // Raw: the file gets the text as it was, a paragraph per line.
        assert_eq!(out.trim_end(), "**không đậm**\n\n<b>thẻ</b>");
    }

    #[test]
    fn a_folded_heading_hides_its_section_up_to_the_next_one_as_high() {
        let s = session(
            "# A\n\na\n\n## B\n\nb\n\n### B1\n\nb1\n\n## C\n\nc\n",
            |_, _| {},
        );
        assert_eq!(toggle_fold(&s, 1), ["b"]);
        let state = s.state();
        let plugin = state
            .plugins()
            .iter()
            .find(|p| p.key().name() == FOLD_META)
            .cloned()
            .unwrap();
        let set = plugin.decorations(&state).unwrap();
        let hidden: Vec<String> = set
            .iter()
            .filter(|d| format!("{:?}", d.kind).contains("hidden"))
            .map(|d| state.doc().text_between(d.from, d.to, Some("\n"), None))
            .collect();
        assert_eq!(hidden, ["b", "B1", "b1"]);
        assert_eq!(toggle_fold(&s, 1), Vec::<String>::new());
        // Duplicate headings get keys of their own.
        let mut seen = Vec::new();
        assert_eq!(heading_key("**Ghi** chú", &mut seen), "ghi chu");
        assert_eq!(heading_key("Ghi chú", &mut seen), "ghi chu#1");
    }

    #[test]
    fn lines_count_as_they_read_and_keep_their_number_past_a_fold() {
        let s = session(
            "# A\n\nmột\n\n- x\n- y\n  - z\n\n```\nâ1\n2\n```\n\n| a | b |\n|---|---|\n| c | d |\n\n---\n\n# B\n\nhai",
            |_, _| {},
        );
        let all = lines(&s.state());
        let numbers: Vec<_> = all.iter().map(|l| l.number).collect();
        // A, một, x, y, z, â1, 2, two rows, the rule, B, hai.
        assert_eq!(numbers, (1..=12).collect::<Vec<_>>(), "{all:?}");
        let doc = s.state().doc().clone();
        let at = |n: usize| doc.resolve(all[n - 1].at).unwrap();
        assert_eq!(at(5).parent().text_content(), "z");
        assert_eq!(at(7).parent().text_content(), "â1\n2");
        assert_eq!(all[6].at - all[5].at, 3);
        assert_eq!(at(9).parent().text_content(), "c");
        assert!(!all[9].text);
        set_folds(&s, &["a".into()]);
        let left: Vec<_> = lines(&s.state()).iter().map(|l| l.number).collect();
        assert_eq!(left, [1, 11, 12]);
    }

    #[test]
    fn two_brackets_open_the_link_menu_and_a_choice_links() {
        let s = session("Xem \n", |_, _| {});
        go_to_text(&s, "Xem");
        let mut tr = s.state().tr();
        let end = s.state().doc().content().size() - 1;
        tr.set_selection(TextSelection::create(s.state().doc(), end, None));
        s.dispatch(tr).unwrap();
        for ch in ["[", "[", "k", "e", " ", "h"] {
            let mut tr = s.state().tr();
            tr.insert_text(ch, None, None);
            s.dispatch(tr).unwrap();
        }
        let q = menu_query(&s.state(), WIKI).map(|q| q.0);
        assert_eq!(q.as_deref(), Some("ke h"));
        apply_link(&s, "Kế hoạch Corvi", "Kế hoạch Corvi");
        assert!(
            body_of(&s).contains("Xem[[Kế hoạch Corvi]]")
                || body_of(&s).contains("Xem [[Kế hoạch Corvi]]")
        );
    }

    #[test]
    fn blocks_move_with_their_children_in_one_undo() {
        use nsh_base::rich_editor::extensions::history::undo;
        // Lines without the blank ones: what moved where.
        let lines = |s: &EditorSession| {
            body_of(s)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .collect::<Vec<_>>()
                .join("|")
        };
        let s = session("# T\n\nmột\n\nhai\n\n- a\n  - a1\n- b\n", |_, _| {});
        go_to_text(&s, "hai");
        assert!(move_blocks(&s, true));
        assert_eq!(lines(&s), "# T|hai|một|- a|  - a1|- b");
        // The caret came along: up again goes past the heading.
        assert!(move_blocks(&s, true));
        assert!(lines(&s).starts_with("hai|# T"));
        // A list item moves with its nested items.
        go_to_text(&s, "b");
        assert!(move_blocks(&s, true));
        assert!(lines(&s).ends_with("- b|- a|  - a1"), "{}", lines(&s));
        assert!(!move_blocks(&s, true), "the first item stays");
        // A selection over two paragraphs moves both.
        let s = session("x\n\ny\n\nz\n", |_, _| {});
        let doc = s.state().doc().clone();
        let mut tr = s.state().tr();
        tr.set_selection(TextSelection::create(&doc, 1, Some(5)));
        s.dispatch(tr).unwrap();
        assert!(move_blocks(&s, false));
        assert_eq!(lines(&s), "z|x|y");
        let st = s.state();
        assert!(undo(
            &st,
            Some(&mut |tr| {
                s.dispatch(tr).unwrap();
            })
        ));
        assert_eq!(lines(&s), "x|y|z");
    }

    #[test]
    fn a_note_survives_the_editor() {
        let body = "# Đo bộ nhập liệu\n\n- [ ] Thử gõ #telex 📅 2027-01-10\n- [x] Xong\n\nXem [[Kịch bản benchmark]] và [[Dự án#Mục tiêu|đây]], ![[ảnh.png]]\ndòng hai snake_case\n\n#tag ở đầu\n\n```rust\nlet x = [[1]];\n```\n\n| a | b |\n| - | - |\n| 1 | 2 |\n";
        let s = session(&format!("---\nstatus: doing\n---\n{body}"), |_, _| {});
        let out = body_of(&s);
        assert!(
            out.contains("[[Kịch bản benchmark]] và [[Dự án#Mục tiêu|đây]], ![[ảnh.png]]"),
            "{out}"
        );
        assert!(out.contains("snake_case\n\n#tag ở đầu"), "{out}");
        assert!(
            out.contains("- [ ] Thử gõ #telex 📅 2027-01-10\n- [x] Xong"),
            "{out}"
        );
        assert!(out.contains("let x = [[1]];"), "{out}");
        assert!(out.contains("| a | b |"), "a table stays a table: {out}");
        assert!(!out.contains("status"), "the frontmatter stays out: {out}");

        set_body(&s, "- [x] một\n");
        assert_eq!(body_of(&s), "- [x] một\n");
        insert(&s, "Xem [[A]]");
        assert!(body_of(&s).contains("[[A]]"));
    }

    /// Two editors of one note: what one types shows in the other, whose
    /// caret stays in the words it was in and whose undo is its own.
    #[test]
    fn a_change_shows_in_another_editor_of_the_note() {
        let text = "# Đầu\n\nmột hai hai ba\n\n- a\n- b\n";
        let (a, b) = (session(text, |_, _| {}), session(text, |_, _| {}));
        let caret = |s: &EditorSession| s.state().selection().from();
        // After "ba" in `b`.
        let at = {
            let mut at = 0;
            b.state().doc().descendants(&mut |n, pos, _, _| {
                if let Some(i) = n.text().and_then(|t| t.find("ba")) {
                    at = pos + n.text().unwrap()[..i].encode_utf16().count() + 2;
                }
                true
            });
            at
        };
        {
            let state = b.state();
            let mut tr = state.tr();
            tr.set_selection(TextSelection::create(state.doc(), at, None));
            b.dispatch(tr).unwrap();
        }
        assert_eq!(caret(&b), at);
        for next in [
            "# Đầu 🎉\n\nmột hai hai hai ba\n\n- a\n- b\n",
            "# Đầu 🎉\n\nmột hai hai hai ba\n\n- a\n  - c\n- b\n\n```rust\nlet x;\n```\n",
            "một hai hai hai ba\n",
            "",
            "| a | b |\n| --- | --- |\n| 1 | 2 |\n",
        ] {
            set_body(&a, next);
            mirror(&b, &a);
            assert_eq!(body_of(&b), body_of(&a), "{next:?}");
            if next.contains("ba\n\n- a") {
                let (state, from) = (b.state(), caret(&b));
                let before = state.doc().text_between(0, from, None, None);
                assert!(before.ends_with("hai ba"), "{before:?}");
            }
        }
        let undo: BoxCommand = Arc::new(nsh_base::rich_editor::extensions::history::undo);
        b.run(&undo);
        assert_eq!(body_of(&b), body_of(&a), "undo leaves the other's words");
    }

    /// Syntax the editor's Markdown has no node for still comes back as typed.
    #[test]
    fn callouts_footnotes_highlights_html_and_alignment_survive() {
        let body = "> [!note]- Tiêu đề\n> Nội dung callout\n\nCó ==tô sáng== và chú thích[^1].\n\n[^1]: Chú thích một.\n\nĐoạn có id ^abc123\n\n![[Note khác#Mục]]\n\n<details><summary>Gập</summary>\n\nẨn bên trong\n\n</details>\n\n| a \\| b | c |\n| :--- | ---: |\n|  | 2 |\n";
        let s = session(body, |_, _| {});
        assert_eq!(body_of(&s), body);
    }

    #[test]
    fn callouts_get_their_family_and_footnotes_jump_both_ways() {
        let s = session(
            "> [!warning] Cẩn thận\n\n> trích dẫn thường\n\nA[^n] B.\n\n[^n]: Định nghĩa.\n",
            |_, _| {},
        );
        let state = s.state();
        let doc = state.doc();
        let families: Vec<_> = (0..doc.child_count())
            .map(|i| doc.child(i))
            .filter(|n| n.ty().name() == "blockquote")
            .map(|n| n.attrs().get("callout").cloned())
            .collect();
        assert_eq!(
            families,
            [
                Some(serde_json::json!("warning")),
                Some(serde_json::Value::Null)
            ]
        );
        let at = |s: &EditorSession, text: &str| {
            let mut found = 0;
            s.state().doc().descendants(&mut |n, pos, _, _| {
                if n.text().is_some_and(|t| t.contains(text)) && found == 0 {
                    found = pos;
                }
                true
            });
            found
        };
        let reference = at(&s, "^n");
        jump_footnote(&s, reference, "fn:");
        let def = s.state().selection().from();
        assert!(def > reference, "moved to the definition");
        jump_footnote(&s, def, "fnd:");
        assert_eq!(s.state().selection().from(), reference, "and back");
    }

    /// Selects from the first `from` to the end of the first `to` after it.
    fn select(s: &EditorSession, from: &str, to: &str) {
        let state = s.state();
        let find = |what: &str| {
            let mut at = None;
            state.doc().descendants(&mut |n, pos, _, _| {
                if let (None, Some(t)) = (at, n.text()) {
                    at = t.find(what).map(|i| pos + t[..i].encode_utf16().count());
                }
                at.is_none()
            });
            at.unwrap_or_else(|| panic!("no {what}"))
        };
        let end = find(to) + to.encode_utf16().count();
        let mut tr = state.tr();
        tr.set_selection(TextSelection::create(state.doc(), find(from), Some(end)));
        s.dispatch(tr).unwrap();
    }

    fn selected(s: &EditorSession) -> String {
        let state = s.state();
        let sel = state.selection();
        state
            .doc()
            .text_between(sel.from(), sel.to(), Some("\n"), None)
    }

    #[test]
    fn selected_blocks_turn_into_each_other_in_one_undo() {
        use nsh_base::rich_editor::extensions::history::undo;
        let turned = |body: &str, from: &str, to: &str, block: Block| {
            let s = session(body, |_, _| {});
            select(&s, from, to);
            let (was, text) = (body_of(&s), selected(&s));
            turn_into(&s, block);
            let out = body_of(&s);
            assert_eq!(selected(&s), text, "the selection stays: {out}");
            assert_eq!(selected_kinds(&s.state()), [block], "{out}");
            // What is written reads back as the same blocks.
            assert_eq!(body_of(&session(&out, |_, _| {})), out);
            let st = s.state();
            undo(&st, Some(&mut |tr| s.dispatch(tr).unwrap()));
            assert_eq!(body_of(&s), was, "one undo");
            out
        };
        let one = |body: &str, block| turned(body, "một", "một", block);
        // Every kind into every other, and back to text without a trace.
        for (b, _) in turns_into() {
            let out = one("một\n", b);
            for (to, _) in turns_into().filter(|(to, _)| *to != b) {
                one(&out, to);
            }
            if b != Block::Text {
                assert_eq!(one(&out, Block::Text), "một\n", "{b:?}");
            }
        }
        assert_eq!(one("một\n", Block::Heading(4)), "#### một\n");
        assert_eq!(one("**một**\n", Block::Callout), "> [!note] **một**\n");
        // Out of the middle of a list, the rest stays one.
        let out = one("1. a\n2. một\n3. c\n", Block::Text);
        assert!(out.contains("\nmột\n") && out.contains("1. a"), "{out}");
        // From list to list, what is nested stays nested.
        assert_eq!(
            one("- một\n  - con\n- hai\n", Block::Tasks).replace("\n\n", "\n"),
            "- [ ] một\n  - [ ] con\n- [ ] hai\n"
        );
        // Several blocks at once.
        let out = turned("# một\n\nhai\n", "một", "hai", Block::Bullets);
        assert_eq!(out.replace("\n\n", "\n"), "- một\n- hai\n");
        // All of a note, its last empty line too: that one stays as it is.
        let s = session("- một\n- hai\n", |_, _| {});
        let mut tr = s.state().tr();
        tr.set_selection(nsh_base::rich_editor::state::AllSelection::new(s.state().doc()).into());
        s.dispatch(tr).unwrap();
        assert_eq!(selected_kinds(&s.state()), [Block::Bullets]);
        turn_into(&s, Block::Numbers);
        assert_eq!(body_of(&s), "1. một\n2. hai\n");
        // Not in a table: its cells hold only text.
        let s = session("| một | b |\n| --- | --- |\n| c | d |\n", |_, _| {});
        select(&s, "một", "một");
        assert!(selected_kinds(&s.state()).is_empty());
        let was = body_of(&s);
        turn_into(&s, Block::Heading(1));
        assert_eq!(body_of(&s), was);
    }

    #[test]
    fn highlights_and_links_are_written_as_markdown_reads_them() {
        let s = session("Có tô sáng này.\ndòng hai **đậm** 😀 hết\n", |_, _| {});
        // The spaces around stay out; a line is a highlight of its own.
        select(&s, " tô", "hai ");
        toggle_highlight(&s);
        let lit = "Có ==tô sáng này.==\n==dòng hai== **đậm** 😀 hết\n";
        assert_eq!(body_of(&s), lit);
        select(&s, "tô", "này.");
        assert!(is_highlighted(&s));
        toggle_highlight(&s);
        assert_eq!(
            body_of(&s),
            lit.replacen("==tô sáng này.==", "tô sáng này.", 1)
        );
        // Clearing takes the marks, not a link or a footnote.
        let s = session(
            "**a** ==b== [c](https://c.vn) [[D]] ~~e~~[^1] `f`\n",
            |_, _| {},
        );
        select(&s, "a", "f");
        toggle_highlight(&s);
        assert!(body_of(&s).contains("==b=="), "links in it: left alone");
        clear_marks(&s);
        assert_eq!(body_of(&s), "a b [c](https://c.vn) [[D]] e[^1] f\n");
        // A link is set, changed from a part of it, and taken off.
        let s = session("Xem kế hoạch nhé 😀\n", |_, _| {});
        select(&s, "kế", "hoạch");
        set_link(&s, link_href("corvi.app/a").as_deref());
        assert_eq!(body_of(&s), "Xem [kế hoạch](https://corvi.app/a) nhé 😀\n");
        select(&s, "hoạch", "hoạch");
        assert_eq!(
            selected_link(&s.state()).as_deref(),
            Some("https://corvi.app/a")
        );
        set_link(&s, link_href("[[Dự án]]").as_deref());
        assert_eq!(body_of(&s), "Xem [[Dự án|kế hoạch]] nhé 😀\n");
        set_link(&s, None);
        assert_eq!(body_of(&s), "Xem kế hoạch nhé 😀\n");
    }

    #[test]
    fn spoilers_are_read_written_and_mixed_with_the_other_marks() {
        let body = "Mã ||bí mật 😀|| và ||**đậm** `pa|ss` [[A]]||, a **||b||** ==||c||==\n||dòng hai||\n\n- [ ] ||# việc||\n\n| a | \\|\\|ô\\|\\| |\n| --- | --- |\n| 1 | \\|\\|`x`\\|\\| c |\n";
        let s = session(body, |_, _| {});
        let mut hidden = Vec::new();
        let mut all = String::new();
        s.state().doc().descendants(&mut |n, _, _, _| {
            if let Some(t) = n.text() {
                all.push_str(t);
                if n.marks().iter().any(|m| m.ty().name() == spoiler::NAME) {
                    hidden.push(t.to_owned());
                }
            }
            true
        });
        assert_eq!(
            hidden,
            [
                "bí mật 😀",
                "đậm",
                " ",
                "pa|ss",
                " ",
                "A",
                "b",
                "c",
                "dòng hai",
                "# việc",
                "ô",
                "x"
            ]
        );
        assert!(!all.contains("||"), "{all}");
        let out = body_of(&s);
        // The bars go around the other marks.
        assert_eq!(
            out,
            body.replace("**||b||**", "||**b**||")
                .replace("==||c||==", "||==c==||")
        );
        assert_eq!(body_of(&session(&out, |_, _| {})), out);
        // What is no spoiler stays none.
        for body in ["`a||b||c`\n", "```\n||x||\n```\n"] {
            assert_eq!(body_of(&session(body, |_, _| {})), body);
        }
    }

    #[test]
    fn spoilers_are_toggled_typed_and_shown_around_the_caret() {
        let shown = |s: &EditorSession| {
            let state = s.state();
            let plugins = state.plugins();
            let p = plugins
                .iter()
                .find(|p| p.key().name() == "corviSpoilers")
                .unwrap();
            p.decorations(&state).is_some()
        };
        let caret = |s: &EditorSession, at: usize| {
            let mut tr = s.state().tr();
            tr.set_selection(TextSelection::create(s.state().doc(), at, None));
            s.dispatch(tr).unwrap();
        };
        let toggle = |s: &EditorSession| {
            let ty = schema().mark_type(spoiler::NAME).unwrap();
            s.run(&nsh_base::rich_editor::commands::toggle_mark(
                ty, None, true,
            ));
        };
        let s = session("Có bí mật này.\ndòng `hai` hết\n", |_, _| {});
        select(&s, " bí", "hai");
        toggle(&s);
        assert_eq!(
            body_of(&s),
            "Có ||bí mật này.||\n||dòng `hai`|| hết\n",
            "a line each, without the spaces around"
        );
        assert!(!shown(&s), "just made: hidden");
        select(&s, "mật", "mật");
        assert!(shown(&s));
        select(&s, "bí", "hai");
        toggle(&s);
        assert_eq!(body_of(&s), "Có bí mật này.\ndòng `hai` hết\n");
        // The caret before it, as in a note just opened, does not show it.
        let s = session("||ẩn|| x\n", |_, _| {});
        let tell = |s: &EditorSession, what: serde_json::Value| {
            let mut tr = s.state().tr();
            tr.set_meta("corviSpoilers", what);
            s.dispatch(tr).unwrap();
        };
        for (at, want) in [(1, false), (2, true), (3, true), (4, false)] {
            caret(&s, at);
            if at == 4 {
                assert!(shown(&s), "until the veil is over it");
                tell(&s, json!({}));
            }
            assert_eq!(shown(&s), want, "{at}");
        }
        // Pressed open, it stays so wherever the caret goes, and moves with
        // the text before it, until it is pressed again.
        tell(&s, json!({ "show": 1 }));
        caret(&s, 5);
        tell(&s, json!({}));
        assert!(shown(&s));
        let mut tr = s.state().tr();
        let plain = schema().text("Đã ", vec![]);
        tr.insert(1, Fragment::from(vec![plain])).unwrap();
        s.dispatch(tr).unwrap();
        assert_eq!(body_of(&s), "Đã ||ẩn|| x\n");
        assert!(shown(&s));
        tell(&s, json!({ "hide": 5 }));
        tell(&s, json!({}));
        assert!(!shown(&s));
        select(&s, "ẩn", "x");
        clear_marks(&s);
        assert_eq!(body_of(&s), "Đã ẩn x\n");
        // As a tag, on the clipboard and in a table that has to be HTML.
        let s = session("", |_, _| {});
        s.paste_html("<p>a <span class=\"spoiler\">b</span></p>");
        assert_eq!(body_of(&s), "a ||b||\n");
        let table = "<table><tbody><tr><td colspan=\"2\"><p>a <span class=\"spoiler\">b</span></p></td></tr></tbody></table>\n";
        let out = body_of(&session(table, |_, _| {}));
        assert!(out.contains("<span class=\"spoiler\">b</span>"), "{out}");
        assert!(!out.contains('|') && !out.contains('\u{E003}'), "{out}");
    }

    #[test]
    fn what_is_typed_for_a_link_is_an_address_or_a_note() {
        for (typed, href) in [
            (" https://a.vn/x y ", Some("https://a.vn/x y")),
            ("mailto:a@b.vn", Some("mailto:a@b.vn")),
            ("a.vn", Some("https://a.vn")),
            ("Kế hoạch", Some("wiki:Kế hoạch")),
            ("[[Dự án#Mục tiêu]]", Some("wiki:Dự án#Mục tiêu")),
            ("ghi chú.md", Some("wiki:ghi chú.md")),
            ("v1.2", Some("wiki:v1.2")),
            ("  ", None),
            ("[[]]", None),
        ] {
            assert_eq!(link_href(typed).as_deref(), href, "{typed}");
        }
        // A scheme that runs code is only ever a note's name.
        assert!(link_href("javascript:alert(1)").is_none_or(|h| h.starts_with("wiki:")));
        assert!(link_href("javascript://a.vn/%0Aalert(1)").is_none());
        assert_eq!(link_typed("wiki:Dự án"), "[[Dự án]]");
    }

    fn body_of(s: &EditorSession) -> String {
        body(s)
    }
}
