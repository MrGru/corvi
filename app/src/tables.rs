//! Tables of the WYSIWYG note: what Markdown cannot say of one (colors, a
//! header column, no header row) as attributes, read from and written to the
//! comment after it (`md::fold_table_looks`), and what its menus do.
//!
//! The first row is always header cells and the others plain ones, as a pipe
//! table wants, whatever is moved, inserted or deleted (`sync`); a header
//! column, or a first row that is none, is only a look (`head`).

use nsh_base::rich_editor::{
    commands::BoxCommand,
    extensions::{Extension, GlobalAttributes},
    model::{AttrSpec, Fragment, Node, Schema},
    state::{EditorState, PluginKey, PluginSpec, Selection, TextSelection, Transaction},
    tables::{
        CellSelection, Rect, colspan, commands as cmd, is_in_table, rowspan, selected_rect,
        table_at,
    },
    transform::Transform,
    view::EditorSession,
};
use serde_json::Value;

use corvi_core::md::LOOK_MARKS;

/// The colors of the menus: the theme's `ink-*` (text) and `tint-*`
/// (background) tokens, and their names.
pub const COLORS: [(&str, &str); 9] = [
    ("gray", "Xám"),
    ("brown", "Nâu"),
    ("orange", "Cam"),
    ("yellow", "Vàng"),
    ("green", "Xanh lá"),
    ("blue", "Xanh dương"),
    ("purple", "Tím"),
    ("pink", "Hồng"),
    ("red", "Đỏ"),
];

/// A cell's text color and background: an attribute, and its name in the comment.
pub const INK: &str = "ink";
pub const TINT: &str = "tint";
const PAINTS: [(&str, &str); 2] = [(TINT, "bg"), (INK, "text")];

/// Whether a cell looks other than its type: a header (`on`) or not (`off`).
const HEAD: &str = "head";
/// The table's header row: `off`, or [`FOREIGN`].
const HEAD_ROW: &str = "headRow";
const HEAD_COL: &str = "headCol";
/// A table that came as HTML in a shape pipes have no room for (merged
/// cells, headers elsewhere): left in it.
const FOREIGN: &str = "html";

/// The attributes above, for the schema.
pub fn extension() -> Extension {
    Extension::new("tableLook").add_global_attributes(|_| {
        let attr = |name: &str, values: Vec<String>| {
            let mut a = AttrSpec::default();
            a.default = Some(Value::Null);
            a.allowed_values = Some(values);
            (name.to_owned(), a)
        };
        let colors = || COLORS.iter().map(|c| c.0.to_owned()).collect::<Vec<_>>();
        let mut head = attr(HEAD, vec!["on".into(), "off".into()]);
        // Follows from the cell's place.
        head.1.rendered = false;
        let switch = || vec!["on".to_owned(), "off".to_owned()];
        vec![
            GlobalAttributes::new(
                vec!["tableCell".into(), "tableHeader".into()],
                vec![attr(INK, colors()), attr(TINT, colors()), head],
            ),
            GlobalAttributes::new(
                vec!["table".into()],
                vec![attr(HEAD_ROW, switch()), attr(HEAD_COL, switch())],
            ),
        ]
    })
}

fn get<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
    node.attrs().get(key)?.as_str()
}

fn value(v: Option<&str>) -> Value {
    v.map_or(Value::Null, Value::from)
}

fn is_table(node: &Node) -> bool {
    node.ty().name() == "table"
}

/// A table's cells by row, each with its place from the table's start; none
/// for a table with merged cells or rows of unequal length.
fn grid(table: &Node) -> Option<Vec<Vec<(usize, Node)>>> {
    let mut rows: Vec<Vec<(usize, Node)>> = Vec::new();
    let mut regular = true;
    table.for_each(&mut |row, row_at, _| {
        let mut cells = Vec::new();
        row.for_each(&mut |cell, at, _| {
            regular &= colspan(cell) == 1 && rowspan(cell) == 1;
            cells.push((row_at + 2 + at, cell.clone()));
        });
        regular &= rows.first().is_none_or(|r| r.len() == cells.len());
        rows.push(cells);
    });
    (regular && rows.first().is_some_and(|r| !r.is_empty())).then_some(rows)
}

/// The tables of the document, with the place before each.
fn all(doc: &Node) -> Vec<(usize, Node)> {
    let mut out = Vec::new();
    doc.descendants(&mut |n, pos, _, _| {
        if is_table(n) {
            out.push((pos, n.clone()));
        }
        !n.is_textblock()
    });
    out
}

/// Where each table of the document starts.
pub fn places(session: &EditorSession) -> Vec<usize> {
    all(session.state().doc())
        .into_iter()
        .map(|t| t.0)
        .collect()
}

/// Brings the cells of `doc`'s tables in line with their place: header cells
/// in the first row only, the `head` look, one alignment per column.
fn sync(doc: &Node, tr: &mut Transform) {
    let schema = doc.ty().schema();
    let (Some(header), Some(plain)) = (
        schema.node_type("tableHeader"),
        schema.node_type("tableCell"),
    ) else {
        return;
    };
    for (pos, table) in all(doc) {
        if get(&table, HEAD_ROW) == Some(FOREIGN) {
            continue;
        }
        let Some(rows) = grid(&table) else { continue };
        let (row_on, col_on) = (
            get(&table, HEAD_ROW) != Some("off"),
            get(&table, HEAD_COL) == Some("on"),
        );
        let align = |cell: &Node| {
            cell.first_child()
                .and_then(|p| get(p, "textAlign"))
                .map(str::to_owned)
        };
        let aligns: Vec<Option<String>> = (0..rows[0].len())
            .map(|c| rows.iter().find_map(|r| align(&r[c].1)))
            .collect();
        for (r, row) in rows.iter().enumerate() {
            for (c, (at, cell)) in row.iter().enumerate() {
                let at = pos + at;
                let ty = if r == 0 { &header } else { &plain };
                let head = (r == 0 && row_on) || (c == 0 && col_on);
                let head = match (r == 0, head) {
                    (true, false) => Some("off"),
                    (false, true) => Some("on"),
                    _ => None,
                };
                // None of these change a size: every place stays right.
                if cell.ty() != ty || get(cell, HEAD) != head {
                    let mut attrs = cell.attrs().clone();
                    attrs.insert(HEAD.into(), value(head));
                    let _ = tr.set_node_markup(at, Some(ty.clone()), Some(attrs), None);
                }
                if cell
                    .first_child()
                    .is_some_and(|p| p.ty().name() == "paragraph")
                    && align(cell) != aligns[c]
                {
                    let _ = tr.set_node_attribute(at + 1, "textAlign", value(aligns[c].as_deref()));
                }
            }
        }
    }
}

/// Keeps [`sync`] true after every change, in the change's own undo step.
pub struct Tables;

impl PluginSpec for Tables {
    fn key(&self) -> PluginKey {
        PluginKey::new("corviTables")
    }

    fn append_transaction(
        &self,
        trs: &[Transaction],
        _old: &EditorState,
        new: &EditorState,
    ) -> Option<Transaction> {
        if !trs.iter().any(|t| t.doc_changed()) {
            return None;
        }
        let mut tr = new.tr();
        sync(new.doc(), &mut tr);
        tr.doc_changed().then_some(tr)
    }
}

// -- the comment -------------------------------------------------------------

/// A table's look as its comment holds it (`header-col c2:bg=red`), the
/// fewest words for it; none for a plain table.
fn look(table: &Node) -> Option<String> {
    let rows = grid(table)?;
    let mut out = Vec::new();
    if get(table, HEAD_ROW) == Some("off") {
        out.push("header-row=off".to_owned());
    }
    if get(table, HEAD_COL) == Some("on") {
        out.push("header-col".to_owned());
    }
    let (h, w) = (rows.len(), rows[0].len());
    for (key, name) in PAINTS {
        let at = |r: usize, c: usize| get(&rows[r][c].1, key);
        let mut done = vec![vec![false; w]; h];
        for c in 0..w {
            if let Some(v) = at(0, c).filter(|v| (0..h).all(|r| at(r, c) == Some(v))) {
                out.push(format!("c{}:{name}={v}", c + 1));
                done.iter_mut().for_each(|r| r[c] = true);
            }
        }
        for r in 0..h {
            if done[r].iter().all(|d| *d) {
                continue;
            }
            if let Some(v) = at(r, 0).filter(|v| (0..w).all(|c| at(r, c) == Some(v))) {
                out.push(format!("r{}:{name}={v}", r + 1));
                continue;
            }
            for c in 0..w {
                if let Some(v) = at(r, c).filter(|_| !done[r][c]) {
                    out.push(format!("r{}c{}:{name}={v}", r + 1, c + 1));
                }
            }
        }
    }
    (!out.is_empty()).then(|| out.join(" "))
}

/// The row and column a word names (`r2`, `c3`, `r2c3`), from 0.
fn cell_ref(s: &str) -> Option<(Option<usize>, Option<usize>)> {
    let n = |s: &str| s.parse::<usize>().ok()?.checked_sub(1);
    match s.strip_prefix('r') {
        Some(rest) => match rest.split_once('c') {
            Some((r, c)) => Some((Some(n(r)?), Some(n(c)?))),
            None => Some((Some(n(rest)?), None)),
        },
        None => Some((None, Some(n(s.strip_prefix('c')?)?))),
    }
}

/// Sets on the table at `pos` what `look` says; words it does not know are
/// left out.
fn apply_look(tr: &mut Transform, pos: usize, table: &Node, look: &str) {
    let Some(rows) = grid(table) else { return };
    for word in look.split_whitespace() {
        match word {
            "header-row=off" => drop(tr.set_node_attribute(pos, HEAD_ROW, "off".into())),
            "header-col" => drop(tr.set_node_attribute(pos, HEAD_COL, "on".into())),
            _ => {
                let Some(((row, col), (name, color))) = word
                    .split_once(':')
                    .and_then(|(at, set)| Some((cell_ref(at)?, set.split_once('=')?)))
                else {
                    continue;
                };
                let Some((key, _)) = PAINTS.iter().find(|p| p.1 == name) else {
                    continue;
                };
                if !COLORS.iter().any(|c| c.0 == color) {
                    continue;
                }
                for (r, cells) in rows.iter().enumerate() {
                    for (c, (at, _)) in cells.iter().enumerate() {
                        if row.is_none_or(|x| x == r) && col.is_none_or(|x| x == c) {
                            let _ = tr.set_node_attribute(pos + at, key, color.into());
                        }
                    }
                }
            }
        }
    }
}

/// `doc` as read, its tables' looks taken out of their first cells.
pub fn read(doc: Node) -> Node {
    let mut tr = Transform::new(doc.clone());
    // From the last: what is cut moves no table before it.
    for (pos, table) in all(&doc).into_iter().rev() {
        let pipes = grid(&table).is_some_and(|rows| {
            rows.iter().enumerate().all(|(r, row)| {
                row.iter()
                    .all(|(_, c)| (c.ty().name() == "tableHeader") == (r == 0))
            })
        });
        if !pipes {
            let _ = tr.set_node_attribute(pos, HEAD_ROW, FOREIGN.into());
            continue;
        }
        let first = table.child(0).child(0).text_content();
        let Some((look, rest)) = first
            .strip_prefix(LOOK_MARKS.0)
            .and_then(|t| t.split_once(LOOK_MARKS.1))
        else {
            continue;
        };
        // ASCII between the marks: a unit each.
        let spaces = rest.len() - rest.trim_start_matches(' ').len();
        let _ = tr.delete(pos + 4, pos + 4 + look.len() + 2 + spaces);
        if let Some(table) = tr.doc().node_at(pos) {
            apply_look(&mut tr, pos, &table, look);
        }
    }
    let now = tr.doc().clone();
    sync(&now, &mut tr);
    tr.doc().clone()
}

/// `doc` to be written, each table's look in its first cell
/// (`md::unfold_table_looks` makes it the comment).
pub fn write(schema: &Schema, doc: &Node) -> Node {
    let looks: Vec<_> = all(doc)
        .into_iter()
        .filter_map(|(pos, t)| Some((pos, look(&t)?)))
        .collect();
    let mut tr = Transform::new(doc.clone());
    for (pos, look) in looks.into_iter().rev() {
        let mark = format!("{}{look}{} ", LOOK_MARKS.0, LOOK_MARKS.1);
        let _ = tr.insert(pos + 4, Fragment::from(vec![schema.text(&mark, vec![])]));
    }
    tr.doc().clone()
}

// -- what the menus do ---------------------------------------------------------

/// A row or a column of a table, from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Row(usize),
    Col(usize),
}

impl Line {
    pub fn index(self) -> usize {
        match self {
            Line::Row(i) | Line::Col(i) => i,
        }
    }
}

/// The table at `at` and its cells.
fn cells_of(state: &EditorState, at: usize) -> Option<Vec<Vec<(usize, Node)>>> {
    let mut rows = grid(&table_at(state.doc(), at)?.node)?;
    rows.iter_mut().flatten().for_each(|c| c.0 += at);
    Some(rows)
}

/// The cells of `line`, first to last.
fn cells_in(rows: &[Vec<(usize, Node)>], line: Line) -> Vec<(usize, Node)> {
    match line {
        Line::Row(r) => rows.get(r).cloned().unwrap_or_default(),
        Line::Col(c) => rows.iter().filter_map(|r| r.get(c).cloned()).collect(),
    }
}

/// How many rows and columns the table at `at` has.
pub fn size(session: &EditorSession, at: usize) -> Option<(usize, usize)> {
    let rows = cells_of(&session.state(), at)?;
    Some((rows.len(), rows[0].len()))
}

/// Selects `line` whole.
pub fn select(session: &EditorSession, at: usize, line: Line) -> bool {
    let state = session.state();
    let cells = cells_of(&state, at).map(|rows| cells_in(&rows, line));
    let Some((first, last)) = cells
        .as_ref()
        .and_then(|c| Some((c.first()?.0, c.last()?.0)))
    else {
        return false;
    };
    let Some(to) = CellSelection::create(state.doc(), first, Some(last)) else {
        return false;
    };
    let mut tr = state.tr();
    tr.set_selection(to);
    session.dispatch(tr).is_ok()
}

fn caret(tr: &mut Transaction, cell: usize) {
    let to: Selection = TextSelection::create(tr.doc(), cell + 2, None).into();
    tr.set_selection(to).scroll_into_view();
}

/// Adds a row or column next to `line`, the caret in its first cell. What
/// every cell across it shares (a colored column) it takes too.
// ponytail: Tab in the last cell adds the engine's own row, uncolored.
pub fn insert(session: &EditorSession, at: usize, line: Line, after: bool) {
    if !select(session, at, line) {
        return;
    }
    let state = session.state();
    let add: BoxCommand = match (line, after) {
        (Line::Row(_), false) => cmd::add_row_before(),
        (Line::Row(_), true) => cmd::add_row_after(),
        (Line::Col(_), false) => cmd::add_column_before(),
        (Line::Col(_), true) => cmd::add_column_after(),
    };
    let mut made = None;
    add(&state, Some(&mut |tr| made = Some(tr)));
    let Some(mut tr) = made else { return };
    let new = line.index() + usize::from(after);
    let Some(rows) = tr.doc().node_at(at).as_ref().and_then(grid) else {
        return;
    };
    let line = match line {
        Line::Row(_) => Line::Row(new),
        Line::Col(_) => Line::Col(new),
    };
    let fresh = cells_in(&rows, line);
    for (i, (cell, _)) in fresh.iter().enumerate() {
        let across = match line {
            Line::Row(_) => Line::Col(i),
            Line::Col(_) => Line::Row(i),
        };
        let mut others = cells_in(&rows, across);
        others.remove(new);
        for (key, _) in PAINTS {
            let first = get(&others[0].1, key);
            // One cell alone says nothing of its row or column.
            if first.is_some() && others.len() > 1 && others.iter().all(|o| get(&o.1, key) == first)
            {
                let _ = tr.set_node_attribute(at + cell, key, value(first));
            }
        }
    }
    if let Some((cell, _)) = fresh.first() {
        caret(&mut tr, at + cell);
    }
    let _ = session.dispatch(tr);
    session.focus();
}

/// Copies `line` after itself.
pub fn duplicate(session: &EditorSession, at: usize, line: Line) {
    let state = session.state();
    let Some(rows) = cells_of(&state, at) else {
        return;
    };
    let cells = cells_in(&rows, line);
    let mut tr = state.tr();
    let made = match line {
        Line::Row(r) => {
            let Some((last, cell)) = cells.last() else {
                return;
            };
            let row = table_at(state.doc(), at).map(|t| t.node.child(r).clone());
            let end = last + cell.node_size() + 1;
            let made = tr.insert(end, Fragment::from(row.into_iter().collect::<Vec<_>>()));
            made.is_ok().then_some(end + 1)
        }
        Line::Col(_) => {
            for (pos, cell) in cells.iter().rev() {
                let _ = tr.insert(pos + cell.node_size(), Fragment::from(vec![cell.clone()]));
            }
            cells.first().map(|(pos, cell)| pos + cell.node_size())
        }
    };
    if let Some(cell) = made {
        caret(&mut tr, cell);
    }
    let _ = session.dispatch(tr);
    session.focus();
}

/// Empties the cells of `line`; their colors and alignment stay.
pub fn clear(session: &EditorSession, at: usize, line: Line) {
    let state = session.state();
    let Some(rows) = cells_of(&state, at) else {
        return;
    };
    let mut tr = state.tr();
    for (pos, cell) in cells_in(&rows, line).iter().rev() {
        let empty = cell
            .first_child()
            .map(|p| p.copy(Fragment::empty()))
            .filter(|p| p.ty().name() == "paragraph")
            .or_else(|| {
                state.schema().node_type("paragraph")?.create_and_fill(
                    None,
                    Fragment::empty(),
                    vec![],
                )
            });
        if let Some(p) = empty {
            let _ = tr.replace_with(pos + 1, pos + cell.node_size() - 1, Fragment::from(vec![p]));
        }
    }
    let _ = session.dispatch(tr);
    session.focus();
}

/// Deletes `line`; the table with its last one.
pub fn delete(session: &EditorSession, at: usize, line: Line) {
    let Some((h, w)) = size(session, at) else {
        return;
    };
    if select(session, at, line) {
        session.run(&match line {
            Line::Row(_) if h > 1 => cmd::delete_row(),
            Line::Col(_) if w > 1 => cmd::delete_column(),
            _ => cmd::delete_table(),
        });
    }
    session.focus();
}

/// Whether the table at `at` shows its first row and column as headers; none
/// for one whose headers are its HTML's.
pub fn headers(session: &EditorSession, at: usize) -> Option<(bool, bool)> {
    let table = table_at(session.state().doc(), at)?.node;
    let row = get(&table, HEAD_ROW);
    (row != Some(FOREIGN)).then(|| (row != Some("off"), get(&table, HEAD_COL) == Some("on")))
}

/// Turns the header row or column (which `line` is in) on or off.
pub fn toggle_header(session: &EditorSession, at: usize, line: Line) {
    let Some((row, col)) = headers(session, at) else {
        return;
    };
    let (key, to) = match line {
        Line::Row(_) => (HEAD_ROW, row.then_some("off")),
        Line::Col(_) => (HEAD_COL, (!col).then_some("on")),
    };
    let mut tr = session.state().tr();
    let _ = tr.set_node_attribute(at, key, value(to));
    let _ = session.dispatch(tr);
}

/// The selected cells (the caret's, without a cell selection), in place.
fn selected(state: &EditorState) -> Vec<usize> {
    selected_rect(state).map_or(Vec::new(), |r| {
        r.map
            .cells_in_rect(r.rect)
            .into_iter()
            .map(|c| r.table_start + c)
            .collect()
    })
}

/// The table the selection is in and its selected cells.
pub fn selection(session: &EditorSession) -> Option<(usize, Vec<usize>)> {
    let state = session.state();
    let table = selected_rect(&state)?.table_start - 1;
    Some((table, selected(&state)))
}

/// The row and column of the caret's cell.
pub fn at_caret(session: &EditorSession) -> Option<(usize, Line, Line)> {
    let r = selected_rect(&session.state())?;
    Some((
        r.table_start - 1,
        Line::Row(r.rect.top),
        Line::Col(r.rect.left),
    ))
}

/// Whether text, or some cells, are selected in a table: what the floating
/// toolbar is for. A whole row or column has its own menu.
pub fn has_picked(session: &EditorSession) -> bool {
    let state = session.state();
    let s = state.selection();
    !s.empty()
        && is_in_table(&state)
        && s.as_custom::<CellSelection>()
            .is_none_or(|c| !c.is_col_selection() && !c.is_row_selection())
}

/// The color all the selected cells share.
pub fn paint_of(session: &EditorSession, key: &str) -> Option<String> {
    let state = session.state();
    let colors: Vec<_> = selected(&state)
        .into_iter()
        .map(|at| {
            state
                .doc()
                .node_at(at)
                .and_then(|c| get(&c, key).map(str::to_owned))
        })
        .collect();
    let first = colors.first()?.clone();
    colors
        .iter()
        .all(|c| *c == first)
        .then_some(first)
        .flatten()
}

/// Colors the selected cells; none puts back the default.
pub fn paint(session: &EditorSession, key: &str, color: Option<&str>) {
    let state = session.state();
    let mut tr = state.tr();
    for at in selected(&state) {
        let _ = tr.set_node_attribute(at, key, value(color));
    }
    let _ = session.dispatch(tr);
    session.focus();
}

/// Aligns the selected columns' cells: `left`, `center`, `right`, or
/// `None` for the default (`| --- |`).
pub fn align(session: &EditorSession, align: Option<&str>) {
    let state = session.state();
    let Some(r) = selected_rect(&state) else {
        return;
    };
    let whole = Rect::new(r.rect.left, 0, r.rect.right, r.map.height);
    let mut tr = state.tr();
    for cell in r.map.cells_in_rect(whole) {
        let at = r.table_start + cell;
        let Some(node) = state.doc().node_at(at) else {
            continue;
        };
        node.for_each(&mut |child, offset, _| {
            if child.ty().name() == "paragraph" {
                let _ = tr.set_node_attribute(at + 1 + offset, "textAlign", value(align));
            }
        });
    }
    let _ = session.dispatch(tr);
    session.focus();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich::{body, session};
    use nsh_base::rich_editor::extensions::history;
    use std::sync::Arc;

    const PLAIN: &str = "| a | b | c |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n| 4 | 5 | 6 |\n";

    fn open(text: &str) -> (EditorSession, usize) {
        let s = session(text, |_, _| {});
        let at = places(&s)[0];
        (s, at)
    }

    fn undo(s: &EditorSession) {
        let undo: BoxCommand = Arc::new(history::undo);
        s.run(&undo);
    }

    #[test]
    fn colors_and_headers_live_in_a_comment() {
        let (s, at) = open(PLAIN);
        assert_eq!(body(&s), PLAIN, "a plain table gets none");
        select(&s, at, Line::Col(1));
        paint(&s, TINT, Some("red"));
        select(&s, at, Line::Row(2));
        paint(&s, INK, Some("blue"));
        toggle_header(&s, at, Line::Col(0));
        toggle_header(&s, at, Line::Row(0));
        let text = body(&s);
        assert_eq!(
            text,
            format!(
                "{PLAIN}\n<!-- corvi:table header-row=off header-col c2:bg=red r3:text=blue -->\n"
            )
        );
        // Read back, it is the same table: written again, the same text.
        let (again, at) = open(&text);
        assert_eq!(body(&again), text);
        assert_eq!(headers(&again, at), Some((false, true)));
        select(&again, at, Line::Col(1));
        assert_eq!(paint_of(&again, TINT).as_deref(), Some("red"));
        // In a quote, and with a bold first cell, too.
        let quoted = "> | **(a)** | b |\n> | --- | --- |\n> | c | d |\n>\n> <!-- corvi:table r2c2:bg=gray -->\n";
        assert_eq!(body(&open(quoted).0), quoted);
    }

    #[test]
    fn a_table_stays_pipes_whatever_is_done_to_it() {
        // Above the header, the new row becomes the header.
        let (s, at) = open(PLAIN);
        insert(&s, at, Line::Row(0), false);
        assert!(
            body(&s).starts_with("|  |  |  |\n| --- | --- | --- |\n| a | b | c |\n"),
            "{}",
            body(&s)
        );
        undo(&s);
        assert_eq!(body(&s), PLAIN, "one undo step");
        // The header deleted, the next row takes its place.
        delete(&s, at, Line::Row(0));
        assert_eq!(
            body(&s),
            "| 1 | 2 | 3 |\n| --- | --- | --- |\n| 4 | 5 | 6 |\n"
        );
        // The header dragged down, as the grips do.
        let (s, at) = open(PLAIN);
        s.run(&cmd::move_table_row(Some(at), 0, 2, true));
        assert!(
            body(&s).starts_with("| 1 | 2 | 3 |\n| --- |"),
            "{}",
            body(&s)
        );
        let (s, at) = open(PLAIN);
        duplicate(&s, at, Line::Row(0));
        assert!(
            body(&s).contains("| --- |\n| a | b | c |\n| 1 |"),
            "{}",
            body(&s)
        );
        duplicate(&s, at, Line::Col(2));
        assert!(body(&s).starts_with("| a | b | c | c |\n"), "{}", body(&s));
        clear(&s, at, Line::Col(3));
        assert!(body(&s).starts_with("| a | b | c |  |\n"), "{}", body(&s));
        for _ in 0..4 {
            delete(&s, at, Line::Col(0));
        }
        assert!(places(&s).is_empty(), "the last column takes the table");
    }

    #[test]
    fn a_new_line_takes_its_columns_color_and_alignment() {
        let (s, at) = open(PLAIN);
        select(&s, at, Line::Col(1));
        paint(&s, TINT, Some("green"));
        select(&s, at, Line::Col(1));
        align(&s, Some("center"));
        insert(&s, at, Line::Row(2), true);
        let text = body(&s);
        assert!(text.contains("| --- | :---: | --- |"), "{text}");
        assert!(text.contains("corvi:table c2:bg=green -->"), "{text}");
        insert(&s, at, Line::Col(2), true);
        assert!(body(&s).contains("corvi:table c2:bg=green -->"));
        clear(&s, at, Line::Col(1));
        assert!(
            body(&s).contains("| :---: |"),
            "alignment outlives the text"
        );
    }

    #[test]
    fn a_merged_html_table_is_left_as_it_is() {
        let html = "<table><tbody><tr><td colspan=\"2\"><p>a</p></td></tr><tr><td><p>b</p></td><td><p>c</p></td></tr></tbody></table>\n";
        let (s, at) = open(html);
        assert_eq!(headers(&s, at), None);
        s.paste_text("x");
        let text = body(&s);
        assert!(
            text.contains("colspan=\"2\"") && !text.contains("<th"),
            "{text}"
        );
    }
}
