//! Spoilers: text under a soft veil until it is pressed or the caret is in
//! it, `||text||` in the file. The text itself is transparent then; the veil
//! ([`Veils`]) lies over it, so nothing in the note moves.
//!
//! The editor's Markdown knows no such mark: [`read`] takes the bars out of
//! the document it read, [`write`] and [`bars`] put them back.

use std::{sync::Arc, time::Duration};

use nsh_base::rich_editor::{
    commands::{get_mark_range, toggle_mark},
    extensions::{
        Extension, input_rules::mark_input_rule, kit, paste_rules::mark_paste_rule, starter::marks,
    },
    model::{DomOutputSpec, Fragment, MarkSpec, MarkType, Node, ParseRule},
    state::{
        ClickEvent, Decoration, DecorationSet, EditorState, EditorStateConfig, PluginKey,
        PluginSpec, PluginState, TextSelection, Transaction,
    },
    transform::Transform,
    view::{EditorSession, SessionEventKind},
};
use nsh_core::prelude::*;
use regex::Regex;
use serde_json::{Value, json};

use corvi_core::md;

use crate::{
    lang::tr,
    table_ui::{clip, put},
    ui,
};

/// The mark's name.
pub const NAME: &str = "spoiler";

/// Its look under the veil, and without it.
pub const HIDDEN: &str = "bg-accent text-transparent no-underline rounded-sm";
const SHOWN: &str = "bg-muted text-foreground";

/// The plugin's key, and that of what it is told: `{"show": pos}`,
/// `{"hide": pos}`, `{"press": pos}` or `{}` (what faded is gone).
const KEY: &str = "corviSpoilers";
/// How long a press on shown text may still become a double press or a drag,
/// which select it, before it hides the text.
const PRESS: Duration = Duration::from_millis(200);

const BAR: &str = "||";
/// The bars while the document is written: as they are, and in a table's
/// cell, which a bare `|` ends (private-use characters, so never a note's own).
const IN_TEXT: char = '\u{E002}';
const IN_CELL: char = '\u{E003}';

pub fn extension() -> Extension {
    let rule = |end: &str| {
        Regex::new(&format!(
            r"(?:^|\s)(\|\|([^|\s](?:[^|\n]*[^|\s])?)\|\|){end}"
        ))
        .expect("a valid pattern")
    };
    Extension::mark(NAME, |_| {
        let mut spec = MarkSpec::default();
        spec.to_dom = Some(DomOutputSpec::tag("span").attr("class", NAME).hole());
        spec.parse_dom = vec![ParseRule::tag("span.spoiler")];
        spec
    })
    .add_keyboard_shortcuts(|cx| {
        let ty = cx.schema.mark_type(NAME);
        ty.map(|ty| ("Mod-Shift-p".to_owned(), toggle_mark(ty, None, true)))
            .into_iter()
            .collect()
    })
    .add_input_rules(move |cx| {
        let ty = cx.schema.mark_type(NAME);
        ty.map(|ty| mark_input_rule(rule("$"), ty, None))
            .into_iter()
            .collect()
    })
    .add_paste_rules(move |cx| {
        let ty = cx.schema.mark_type(NAME);
        ty.map(|ty| mark_paste_rule(rule(""), ty, None))
            .into_iter()
            .collect()
    })
    .add_plugins(|_| vec![Arc::new(Reveal)])
}

/// The kit's inline code, which excludes every other mark, but this one: a
/// password is often both.
pub fn code() -> Extension {
    kit::code().with_mark_spec(|_| {
        let mut spec = marks::code().1;
        spec.excludes = Some("code bold italic strike link".into());
        spec
    })
}

fn is(node: &Node, mark: &str) -> bool {
    node.marks().iter().any(|m| m.ty().name() == mark)
}

/// Where a spoiler starts and ends.
type Range = (usize, usize);

/// The spoilers whose text shows.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shown {
    /// Pressed open: until pressed again.
    kept: Vec<Range>,
    /// Those, and the one the caret is in.
    now: Vec<Range>,
    /// Hidden just now: their text stays until the veil is over it.
    fading: Vec<Range>,
    /// Where shown text was pressed, until that is known to be a click.
    pressed: Option<usize>,
}

fn shown(state: &EditorState) -> Arc<Shown> {
    PluginKey::new(KEY).get_state(state).unwrap_or_default()
}

/// The spoiler at `pos`.
fn at(doc: &Node, pos: usize) -> Option<Range> {
    let ty = doc.ty().schema().mark_type(NAME)?;
    get_mark_range(&doc.resolve(pos).ok()?, &ty, None)
}

/// The spoiler the caret is in, or some of which is selected: not the one it
/// is before (a note just opened) nor one selected whole (just made).
fn at_caret(state: &EditorState) -> Option<Range> {
    let sel = state.selection();
    let (a, b) = (sel.from(), sel.to());
    let (from, to) = at(state.doc(), a)?;
    let inside = if a == b {
        from < a
    } else {
        from <= a && b <= to && (from, to) != (a, b)
    };
    inside.then_some((from, to))
}

/// Which spoilers show.
struct Reveal;

impl PluginSpec for Reveal {
    fn key(&self) -> PluginKey {
        PluginKey::new(KEY)
    }

    fn init_state(&self, _: &EditorStateConfig, _: &EditorState) -> Option<PluginState> {
        Some(Arc::new(Shown::default()))
    }

    fn apply_state(
        &self,
        tr: &Transaction,
        value: &PluginState,
        _: &EditorState,
        new: &EditorState,
    ) -> PluginState {
        let Some(old) = value.downcast_ref::<Shown>() else {
            return value.clone();
        };
        let told = tr.get_meta(KEY);
        let told_at = |what: &str| Some(told?.get(what)?.as_u64()? as usize);
        let find = |what: &str| at(new.doc(), told_at(what)?);
        let moved = |list: &[Range]| -> Vec<Range> {
            list.iter()
                .filter_map(|r| at(new.doc(), tr.mapping.map(r.0, 1)))
                .collect()
        };
        let mut kept = moved(&old.kept);
        kept.extend(find("show"));
        if let Some(r) = find("hide") {
            kept.retain(|k| *k != r);
        }
        let mut now = kept.clone();
        now.extend(at_caret(new));
        let mut fading = moved(&old.now);
        if told.is_none() {
            fading.extend(moved(&old.fading));
        }
        for list in [&mut kept, &mut now, &mut fading] {
            list.sort_unstable();
            list.dedup();
        }
        fading.retain(|r| !now.contains(r));
        let pressed = match told {
            Some(_) => told_at("press"),
            None => old.pressed.map(|p| tr.mapping.map(p, 1)),
        };
        Arc::new(Shown {
            kept,
            now,
            fading,
            pressed,
        })
    }

    fn decorations(&self, state: &EditorState) -> Option<DecorationSet> {
        let shown = shown(state);
        let look = || [("class".to_owned(), json!(SHOWN))].into();
        let all: Vec<_> = shown
            .now
            .iter()
            .chain(&shown.fading)
            .map(|r| Decoration::inline(r.0, r.1, look()))
            .collect();
        (!all.is_empty()).then(|| DecorationSet::create(state.doc(), all))
    }

    /// A press on shown text: [`Veils`] hides it if it was a click. One on
    /// hidden text is the veil's.
    fn handle_click(
        &self,
        state: &EditorState,
        pos: usize,
        event: &ClickEvent,
        dispatch: &mut dyn FnMut(Transaction),
    ) -> bool {
        let Some(r) = at(state.doc(), pos) else {
            return false;
        };
        // The room beside the text counts as its ends.
        let inside = r.0 < pos && pos < r.1 || r.1 - r.0 == 1;
        let link = event.read_only && state.doc().node_at(pos).is_some_and(|n| is(&n, "link"));
        if inside && !link && !event.shift && !event.mod_key && shown(state).now.contains(&r) {
            dispatch(tell(state, json!({ "press": pos })));
        }
        false
    }
}

fn tell(state: &EditorState, what: Value) -> Transaction {
    let mut tr = state.tr();
    tr.set_meta(KEY, what);
    tr
}

/// Hides the spoiler at `pos` again, with the caret before it.
fn hide_at(state: &EditorState, pos: usize) -> Transaction {
    let mut tr = tell(state, json!({ "hide": pos }));
    if let Some(r) = at(state.doc(), pos) {
        tr.set_selection(TextSelection::create(state.doc(), r.0, None));
    }
    tr
}

/// The part of a spoiler on one line, in the content's points: its box, and
/// where its words start and end.
#[derive(Clone, PartialEq)]
struct Row {
    start: usize,
    at: Bounds<Points>,
    words: Vec<(f32, f32)>,
    hidden: bool,
}

/// The veils over the spoilers of one editor.
#[derive(Clone)]
pub struct Veils {
    session: EditorSession,
    rows: Signal<Vec<Row>>,
    /// Moves on when the layout may have: the veils are placed again.
    moved: Signal<u32>,
    /// What waits for its time: a press, and text that fades.
    pressed: Signal<Option<usize>>,
    fading: Signal<bool>,
}

impl Veils {
    pub fn new(session: &EditorSession) -> Self {
        let this = Self {
            session: session.clone(),
            rows: signal(Vec::new()),
            moved: signal(0),
            pressed: signal(None),
            fading: signal(false),
        };
        let moved = this.moved;
        let sub = session.on(
            SessionEventKind::Transaction,
            Arc::new(move |_| moved.update(|n| *n += 1)),
        );
        let off = session.clone();
        cleanup(move || off.off(sub));
        let place = this.clone();
        effect(move || {
            place.moved.get();
            untracked(|| place.place());
            // Again once what changed is laid out.
            let place = place.clone();
            spawn(async move {
                timer(Duration::from_millis(30)).await;
                place.place();
            });
        });
        let (s, pressed) = (session.clone(), this.pressed);
        effect(move || {
            let Some(pos) = pressed.get() else { return };
            let s = s.clone();
            spawn(async move {
                timer(PRESS).await;
                let state = s.state();
                if shown(&state).pressed != Some(pos) {
                    return;
                }
                let _ = s.dispatch(if state.selection().empty() {
                    hide_at(&state, pos)
                } else {
                    tell(&state, json!({}))
                });
            });
        });
        let (s, fading) = (session.clone(), this.fading);
        effect(move || {
            if !fading.get() {
                return;
            }
            let s = s.clone();
            spawn(async move {
                timer(Duration::from_millis(ui::motion::BASE as u64)).await;
                let _ = s.dispatch(tell(&s.state(), json!({})));
            });
        });
        this
    }

    /// The layout changed without a change of the document.
    pub fn relayout(&self) {
        self.moved.update(|n| *n += 1);
    }

    fn place(&self) {
        let state = self.session.state();
        let shown = shown(&state);
        let mut rows = Vec::new();
        state.doc().descendants(&mut |n, pos, _, _| {
            if n.is_textblock() {
                let mut end = 0;
                n.for_each(&mut |child, offset, _| {
                    let from = pos + 1 + offset;
                    if from >= end
                        && is(child, NAME)
                        && let Some(r) = at(state.doc(), from)
                    {
                        end = r.1;
                        self.rows(state.doc(), r, !shown.now.contains(&r), &mut rows);
                    }
                });
            }
            !n.is_textblock()
        });
        batch(|| {
            put(self.rows, rows);
            put(self.pressed, shown.pressed);
            put(self.fading, !shown.fading.is_empty());
        });
    }

    /// The lines of the spoiler `r`, as they are laid out.
    fn rows(&self, doc: &Node, r: Range, hidden: bool, out: &mut Vec<Row>) -> Option<()> {
        let s = &self.session;
        let place = doc.resolve(r.0).ok()?;
        let block = place.before(place.depth);
        // A folded part of the note has no room.
        s.node_rect(block).filter(|b| b.size.height.0 > 0.0)?;
        let first = out.len();
        let (mut pos, mut word, mut wide) = (place.start(place.depth), false, 0.0);
        for c in flat(place.parent(), |_, c| c).chars() {
            let from = pos;
            pos += c.len_utf16();
            if from < r.0 || from >= r.1 {
                continue;
            }
            if c.is_whitespace() {
                word = false;
                continue;
            }
            let (a, b) = (s.coords_at_pos(from, 1)?, s.coords_at_pos(pos, 1)?);
            // The caret after a line's last character may be on the next:
            // it is taken to be as wide as the one before.
            if a.origin.y == b.origin.y {
                wide = b.origin.x.0 - a.origin.x.0;
            }
            let (x, end) = (a.origin.x.0, a.origin.x.0 + wide);
            let (x, end) = (x.min(end), x.max(end));
            if out.len() == first || out.last()?.at.origin.y != a.origin.y {
                word = false;
                out.push(Row {
                    start: r.0,
                    at: Bounds::new(a.origin, Size::new(px(0.0), a.size.height)),
                    words: Vec::new(),
                    hidden,
                });
            }
            let row = out.last_mut()?;
            match row.words.last_mut() {
                Some(w) if word => *w = (w.0.min(x), w.1.max(end)),
                _ => row.words.push((x, end)),
            }
            word = true;
        }
        // What shows of a table that scrolls sideways.
        let table = (1..place.depth)
            .find(|d| place.node(*d).ty().name() == "table")
            .and_then(|d| s.table_viewport(place.before(d)));
        for row in &mut out[first..] {
            let left = row.words.iter().fold(f32::MAX, |x, w| x.min(w.0));
            let right = row.words.iter().fold(f32::MIN, |x, w| x.max(w.1));
            row.at = ui::veil_box(Bounds::new(
                Point::new(px(left), row.at.origin.y),
                Size::new(px(right - left), row.at.size.height),
            ));
            // Text at the very edge of the content (the reader's), too.
            if row.at.origin.x < px(0.0) {
                row.at.size.width = row.at.right();
                row.at.origin.x = px(0.0);
            }
            if let Some(table) = table {
                row.at = clip(row.at, table);
            }
        }
        Some(())
    }

    /// What lies over the document.
    pub fn layer(&self) -> impl IntoElement + use<> {
        let this = self.clone();
        let rows = self.rows;
        let count = computed(move || (0..rows.with(Vec::len)).collect::<Vec<_>>());
        view()
            .absolute()
            .inset_0()
            .pointer_events(PointerEvents::BoxNone)
            .child(each(
                count,
                |i| *i,
                move |i, _| this.veil(i.get_untracked()),
            ))
    }

    fn veil(&self, nth: usize) -> impl IntoElement + use<> {
        let rows = self.rows;
        let row = computed(move || rows.with(|r| r.get(nth).cloned()));
        let at = move |f: fn(&Bounds<Points>) -> Points| {
            move || Length::from(row.with(|r| r.as_ref().map_or(px(0.0), |r| f(&r.at))))
        };
        let words = computed(move || {
            row.with(|r| {
                r.as_ref().map_or(Vec::new(), |r| {
                    let left = r.at.origin.x.0;
                    r.words.iter().map(|w| (w.0 - left, w.1 - w.0)).collect()
                })
            })
        });
        let s = self.session.clone();
        ui::veil(
            tr("Hiện chữ bị che"),
            move || row.with(|r| r.as_ref().is_some_and(|r| r.hidden)),
            words,
            move || {
                let Some(row) = row.get_untracked() else {
                    return;
                };
                let state = s.state();
                let mut tr = tell(&state, json!({ "show": row.start }));
                if s.is_editable()
                    && let Some(r) = self::at(state.doc(), row.start)
                {
                    tr.set_selection(TextSelection::create(state.doc(), r.1, None));
                }
                let _ = s.dispatch(tr);
                if s.is_editable() {
                    s.focus();
                }
            },
        )
        .absolute()
        .left(at(|b| b.origin.x))
        .top(at(|b| b.origin.y))
        .w(at(|b| b.size.width))
        .h(at(|b| b.size.height))
    }
}

/// The text of `block` as long as its positions count (UTF-16 units), each
/// character as `see` has it; what is not text is one character.
fn flat(block: &Node, see: impl Fn(&Node, char) -> char) -> String {
    let mut out = String::new();
    block.for_each(&mut |n, _, _| match n.text() {
        Some(t) => {
            for c in t.chars() {
                match see(n, c) {
                    s if s == c => out.push(c),
                    s => out.extend(std::iter::repeat_n(s, c.len_utf16())),
                }
            }
        }
        None if n.ty().name() == "hardBreak" => out.push('\n'),
        None => out.push(see(n, '\u{fffc}')),
    });
    out
}

/// Calls `f` with the start and text of each line of the text blocks of
/// `doc` as [`flat`] gives them, and whether it is in a table's cell.
fn lines(doc: &Node, see: impl Fn(&Node, char) -> char, mut f: impl FnMut(usize, &str, bool)) {
    doc.descendants(&mut |n, pos, parent, _| {
        if n.is_textblock() && !n.ty().is_code() {
            let cell = parent.is_some_and(|p| p.ty().name().starts_with("table"));
            let mut at = pos + 1;
            for line in flat(n, &see).split('\n') {
                f(at, line, cell);
                at += units(line) + 1;
            }
        }
        !n.is_textblock()
    });
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `doc`, read from `src`, with its `||text||` marked and the bars gone.
// ponytail: read after the escapes are gone, so `\|\|text\|\|` hides too,
// as it must in a table.
pub fn read(src: &str, doc: Node) -> Node {
    let Some(ty) = doc.ty().schema().mark_type(NAME) else {
        return doc;
    };
    if !src.contains(BAR) && !src.contains("\\|\\|") {
        return doc;
    }
    let mut found = Vec::new();
    // The bars of inline code are its own.
    let see = |n: &Node, c| if c == '|' && is(n, "code") { ' ' } else { c };
    lines(&doc, see, |at, line, _| {
        for r in md::spoilers(line, BAR) {
            let start = at + units(&line[..r.start]);
            found.push((start, start + units(&line[r])));
        }
    });
    let mut tr = Transform::new(doc);
    // From the last: what is cut moves none before it.
    for (from, to) in found.into_iter().rev() {
        let _ = hide(&mut tr, &ty, from, to);
    }
    tr.doc().clone()
}

/// Marks `from..to` and cuts the bars around it.
fn hide(tr: &mut Transform, ty: &MarkType, from: usize, to: usize) -> Option<()> {
    let bar = BAR.len();
    tr.add_mark(from, to, ty.create(None).ok()?).ok()?;
    tr.delete(to, to + bar).ok()?;
    tr.delete(from - bar, from).ok()?;
    Some(())
}

/// `doc` to be written, with the place of each bar (see [`bars`]): around
/// each line of a spoiler, without the spaces at its ends, as it is read.
pub fn write(doc: &Node) -> Node {
    let mut at = Vec::new();
    let see = |n: &Node, c| if is(n, NAME) { c } else { '\n' };
    lines(doc, see, |start, line, cell| {
        let text = line.trim();
        if !text.is_empty() {
            let from = start + units(&line[..line.len() - line.trim_start().len()]);
            let mark = if cell { IN_CELL } else { IN_TEXT };
            at.extend([(from, mark), (from + units(text), mark)]);
        }
    });
    let mut tr = Transform::new(doc.clone());
    for (pos, mark) in at.into_iter().rev() {
        let mark = doc.ty().schema().text(&mark.to_string(), vec![]);
        let _ = tr.insert(pos, Fragment::from(vec![mark]));
    }
    tr.doc().clone()
}

/// The Markdown of a document from [`write`] with its bars. A table that had
/// to be HTML has the mark as a tag already.
pub fn bars(md: &str) -> String {
    md.split_inclusive('\n')
        .map(|line| {
            let html = line.contains(IN_CELL) && line.replace("\\<", "").contains("<table");
            let cell = if html { "" } else { "\\|\\|" };
            line.replace(IN_TEXT, BAR).replace(IN_CELL, cell)
        })
        .collect()
}
