//! A table's controls in the WYSIWYG note: the bars that add a row or a
//! column, the menu of a row's or column's grip, the toolbar over what is
//! selected in it; and the same table drawn for reading.

use std::sync::Arc;

use nsh_base::{
    MenuEvent, menu, menu_item,
    rich_editor::{
        commands::{BoxCommand, tiptap::unset_all_marks, toggle_mark},
        view::{EditorSession, NodeViews, SessionEventKind, rich_editor},
    },
    submenu,
    text_view::{Block, CustomNode, MarkdownPlugin, ParseContext, mdast},
    theme,
};
use nsh_core::prelude::*;

use corvi_core::md::LOOK_MARKS;

use crate::{
    editor_pane::{open_href, rich_classes},
    lang::tr,
    rich,
    store::store,
    tables::{self, COLORS, INK, Line, TINT},
    ui,
    views_ui::{icon_item, menu_rule, popup},
};

/// The bars that add a row or column: how thick, and how far from the table.
/// Both fit the note's side margin and the room `rich_classes` leaves below.
const BAR: f32 = 16.0;
const BAR_GAP: f32 = 4.0;

/// Where a table is drawn, in the content's points: its box, what shows of
/// it (a wide one scrolls sideways), and whether the caret is in it.
#[derive(Clone, Copy, PartialEq)]
struct Spot {
    table: usize,
    bounds: Bounds<Points>,
    active: bool,
}

/// The row or column whose menu is open, and its grip's middle.
#[derive(Clone, Copy, PartialEq)]
struct Target {
    table: usize,
    line: Line,
    at: Point<Points>,
}

/// The controls of the tables of one editor.
#[derive(Clone)]
pub struct Controls {
    session: EditorSession,
    spots: Signal<Vec<Spot>>,
    /// Around the caret's cell, or the selected ones.
    frame: Signal<Option<Bounds<Points>>>,
    menu: Signal<Option<Target>>,
    /// Text or cells are selected in a table.
    picked: Signal<bool>,
    /// Moves on when the layout may have: the controls are placed again.
    moved: Signal<u32>,
}

impl Controls {
    pub fn new(session: &EditorSession) -> Self {
        let this = Self {
            session: session.clone(),
            spots: signal(Vec::new()),
            frame: signal(None),
            menu: signal(None),
            picked: signal(false),
            moved: signal(0),
        };
        for kind in [
            SessionEventKind::Transaction,
            SessionEventKind::Focus,
            SessionEventKind::Blur,
        ] {
            let moved = this.moved;
            let sub = session.on(kind, Arc::new(move |_| moved.update(|n| *n += 1)));
            let off = session.clone();
            cleanup(move || off.off(sub));
        }
        let place = this.clone();
        effect(move || {
            place.moved.get();
            untracked(|| place.place());
            // Again once what changed is laid out.
            let place = place.clone();
            spawn(async move {
                timer(std::time::Duration::from_millis(30)).await;
                place.place();
            });
        });
        this
    }

    /// The layout changed without a change of the document.
    pub fn relayout(&self) {
        self.moved.update(|n| *n += 1);
    }

    fn place(&self) {
        let s = &self.session;
        let selection = tables::selection(s);
        let spots: Vec<Spot> = tables::places(s)
            .into_iter()
            .filter_map(|table| {
                Some(Spot {
                    table,
                    bounds: self.shown(table)?,
                    active: s.is_editable() && selection.as_ref().is_some_and(|(t, _)| *t == table),
                })
            })
            .collect();
        let held = s.is_focused() || self.menu.get_untracked().is_some();
        let frame = selection.filter(|_| held).and_then(|(table, cells)| {
            let all = cells
                .into_iter()
                .filter_map(|c| s.node_rect(c))
                .reduce(|a, b| a.union(&b))?;
            Some(clip(all, self.shown(table)?)).filter(|b| b.size.width.0 > 0.0)
        });
        batch(|| {
            put(self.spots, spots);
            put(self.frame, frame);
            put(self.picked, tables::has_picked(s));
        });
    }

    /// The part of the table at `table` its sideways scroll shows.
    fn shown(&self, table: usize) -> Option<Bounds<Points>> {
        let all = self.session.node_rect(table)?;
        Some(match self.session.table_viewport(table) {
            Some(v) => clip(all, v),
            None => all,
        })
    }

    /// Opens the menu of `line`, which gets selected.
    pub fn open_menu(&self, table: usize, line: Line) {
        let s = &self.session;
        if !s.is_editable() || !tables::select(s, table, line) {
            return;
        }
        let (Some(all), Some((_, cells))) = (self.shown(table), tables::selection(s)) else {
            return;
        };
        let Some(cell) = cells.first().and_then(|c| s.node_rect(*c)) else {
            return;
        };
        let cell = clip(cell, all);
        let at = match line {
            Line::Col(_) => Point::new(cell.origin.x + cell.size.width * 0.5, all.origin.y),
            Line::Row(_) => Point::new(all.origin.x, cell.origin.y + cell.size.height * 0.5),
        };
        self.menu.set(Some(Target { table, line, at }));
        self.relayout();
    }

    /// Opens the menu of the caret's row or column (the keyboard's way in).
    pub fn open_menu_at_caret(&self, column: bool) {
        if let Some((table, row, col)) = tables::at_caret(&self.session) {
            self.open_menu(table, if column { col } else { row });
        }
    }

    /// What lies over the document: the frame, the bars, the menu.
    pub fn layer(&self) -> impl IntoElement {
        let this = self.clone();
        let count = {
            let spots = self.spots;
            computed(move || (0..spots.with(Vec::len)).collect::<Vec<_>>())
        };
        let frame = self.frame;
        let at = move |f: fn(&Bounds<Points>) -> Points| {
            move || Length::from(frame.with(|b| b.as_ref().map_or(px(0.0), f)))
        };
        view()
            .absolute()
            .inset_0()
            .pointer_events(PointerEvents::BoxNone)
            .child(when(
                move || frame.with(Option::is_some),
                move || {
                    view()
                        .absolute()
                        .left(at(|b| b.origin.x - px(1.0)))
                        .top(at(|b| b.origin.y - px(1.0)))
                        .w(at(|b| b.size.width + px(1.0)))
                        .h(at(|b| b.size.height + px(1.0)))
                        .border(px(2.0))
                        .border_color(move || theme().primary)
                        .pointer_events(PointerEvents::None)
                },
            ))
            .child(each(
                count,
                |i| *i,
                move |i, _| this.bars(i.get_untracked()),
            ))
            .child(self.menu_layer())
    }

    /// The bars right of and below the `nth` table.
    fn bars(&self, nth: usize) -> impl IntoElement + use<> {
        let spots = self.spots;
        let spot = computed(move || spots.with(|s| s.get(nth).copied()));
        let shown = move || spot.get().is_some_and(|s| s.active);
        let at = move |f: fn(&Bounds<Points>) -> Points| {
            move || Length::from(spot.get().map_or(px(0.0), |s| f(&s.bounds)))
        };
        let add = |column: bool| {
            let s = self.session.clone();
            move || {
                let Some(table) = spot.get_untracked().map(|t| t.table) else {
                    return;
                };
                let Some((rows, cols)) = tables::size(&s, table) else {
                    return;
                };
                let last = if column {
                    Line::Col(cols - 1)
                } else {
                    Line::Row(rows - 1)
                };
                tables::insert(&s, table, last, true);
            }
        };
        // Without a pointer to hover, only where the caret is.
        let there = move || is_desktop() || shown();
        let (col, row) = (add(true), add(false));
        view()
            .absolute()
            .inset_0()
            .pointer_events(PointerEvents::BoxNone)
            .child(when(there, move || {
                let (col, row) = (col.clone(), row.clone());
                vec![
                    ui::add_bar(tr("Thêm cột"), shown, col)
                        .absolute()
                        .left(at(|b| b.right() + px(BAR_GAP)))
                        .top(at(|b| b.origin.y))
                        .w(px(BAR))
                        .h(at(|b| b.size.height))
                        .into_element(),
                    ui::add_bar(tr("Thêm hàng"), shown, row)
                        .absolute()
                        .left(at(|b| b.origin.x))
                        .top(at(|b| b.bottom() + px(BAR_GAP)))
                        .w(at(|b| b.size.width))
                        .h(px(BAR))
                        .into_element(),
                ]
            }))
    }

    /// The open menu, at its grip: a lit one is drawn over the editor's.
    fn menu_layer(&self) -> impl IntoElement {
        let target = self.menu;
        let this = self.clone();
        when(
            move || target.with(Option::is_some),
            move || {
                let Some(t) = target.get_untracked() else {
                    return view().into_element();
                };
                let (w, h) = match t.line {
                    Line::Col(_) => (24.0, 14.0),
                    Line::Row(_) => (14.0, 24.0),
                };
                let s = this.session.clone();
                let grip = view()
                    .w(px(w))
                    .h(px(h))
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .bg(move || theme().primary)
                    .child(
                        text("⠿")
                            .text_xs()
                            .text_color(move || theme().primary_foreground),
                    );
                let items = this.clone();
                view()
                    .absolute()
                    .left(t.at.x - px(w / 2.0))
                    .top(t.at.y - px(h / 2.0))
                    .child(
                        popup(menu())
                            .open(true)
                            .on_open_change(move |e: &MenuEvent| {
                                if let MenuEvent::OpenChange(false, _) = e {
                                    target.set(None);
                                    s.focus();
                                }
                            })
                            .trigger(grip)
                            .child(items.items(t)),
                    )
                    .into_element()
            },
        )
    }

    fn items(&self, t: Target) -> impl IntoElement + use<> {
        let off = || false;
        let (table, line) = (t.table, t.line);
        let act = |f: fn(&EditorSession, usize, Line)| {
            let s = self.session.clone();
            move || f(&s, table, line)
        };
        let column = matches!(line, Line::Col(_));
        let headers = tables::headers(&self.session, table).filter(|_| line.index() == 0);
        view()
            .children(headers.map(|(row, col)| {
                let on = pick(column, row, col);
                icon_item(
                    pick(column, ui::Icon::HeaderRow, ui::Icon::HeaderCol),
                    pick(column, tr("Hàng tiêu đề"), tr("Cột tiêu đề")),
                    None,
                    move || on,
                    act(tables::toggle_header),
                )
                .into_element()
            }))
            .child(colors(&self.session))
            .children(column.then(|| {
                submenu()
                    .trigger(sub_row(sub_icon(ui::Icon::AlignLeft), tr("Căn lề")))
                    .child(aligns(&self.session))
                    .into_element()
            }))
            .child(menu_rule())
            .child(icon_item(
                pick(column, ui::Icon::ArrowUp, ui::Icon::ArrowLeft),
                pick(column, tr("Chèn phía trên"), tr("Chèn bên trái")),
                None,
                off,
                act(|s, t, l| tables::insert(s, t, l, false)),
            ))
            .child(icon_item(
                pick(column, ui::Icon::ArrowDown, ui::Icon::ArrowRight),
                pick(column, tr("Chèn phía dưới"), tr("Chèn bên phải")),
                None,
                off,
                act(|s, t, l| tables::insert(s, t, l, true)),
            ))
            .child(icon_item(
                ui::Icon::Copy,
                tr("Nhân đôi"),
                None,
                off,
                act(tables::duplicate),
            ))
            .child(icon_item(
                ui::Icon::Clear,
                tr("Xoá nội dung"),
                None,
                off,
                act(tables::clear),
            ))
            .child(icon_item(
                ui::Icon::Trash,
                pick(column, tr("Xoá hàng"), tr("Xoá cột")),
                None,
                off,
                act(tables::delete),
            ))
    }

    /// The toolbar over text or cells selected in a table.
    pub fn toolbar(&self) -> impl IntoElement {
        let (picked, open) = (self.picked, self.menu);
        let (session, rev) = (self.session.clone(), self.moved);
        when(
            move || picked.get() && open.with(Option::is_none),
            move || {
                let s = &session;
                let mark = |glyph: ui::Icon, label: &'static str, name: &'static str| {
                    let (run, on) = (s.clone(), s.clone());
                    let on = stored(on);
                    let on = move || {
                        rev.get();
                        on.with(|s| s.is_active(Some(name), None))
                    };
                    ui::icon_btn(glyph, label, move || {
                        if let Some(ty) = run.state().schema().mark_type(name) {
                            act(&run, toggle_mark(ty, None, true));
                        }
                    })
                    .selected(on)
                    .style_with(move |st| {
                        if on() {
                            st.text_color(theme().primary)
                        } else {
                            st
                        }
                    })
                };
                // Built again as the selection's colors change: a drag starts
                // the toolbar at its first cell.
                let (of, painted) = (stored(s.clone()), s.clone());
                let paints = computed(move || {
                    rev.get();
                    of.with(|s| vec![[INK, TINT].map(|key| tables::paint_of(s, key))])
                });
                let plain = s.clone();
                ui::popup_surface()
                    .flex_row()
                    .items_center()
                    .gap_0p5()
                    .p_1()
                    .role(AccessibilityRole::Toolbar)
                    .label(tr("Định dạng trong bảng"))
                    .bind_motion(&motion().entering(ui::motion::popup_enter()))
                    .child(
                        popup(menu())
                            .trigger(ui::icon_btn(ui::Icon::Paint, tr("Màu ô"), || {}))
                            .child(each(paints, |p| p.clone(), move |_, _| colors(&painted))),
                    )
                    .child(mark(ui::Icon::Bold, tr("Đậm"), "bold"))
                    .child(mark(ui::Icon::Italic, tr("Nghiêng"), "italic"))
                    .child(mark(ui::Icon::Strike, tr("Gạch ngang"), "strike"))
                    .child(mark(ui::Icon::Code, tr("Code"), "code"))
                    .child(ui::icon_btn(
                        ui::Icon::Unformat,
                        tr("Bỏ định dạng"),
                        move || act(&plain, unset_all_marks()),
                    ))
            },
        )
    }
}

fn act(s: &EditorSession, command: BoxCommand) {
    s.run(&command);
    s.focus();
}

fn put<T: PartialEq + 'static>(to: Signal<T>, value: T) {
    if to.with_untracked(|v| *v != value) {
        to.set(value);
    }
}

fn clip(b: Bounds<Points>, to: Bounds<Points>) -> Bounds<Points> {
    let left = b.origin.x.max(to.origin.x);
    let right = b.right().min(to.right());
    Bounds::new(
        Point::new(left, b.origin.y),
        Size::new((right - left).max(px(0.0)), b.size.height),
    )
}

fn pick<T>(column: bool, row: T, col: T) -> T {
    if column { col } else { row }
}

/// The row that opens a submenu, as `icon_item` looks.
fn sub_row(lead: impl IntoElement, label: &'static str) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .min_h(px(30.0))
        .min_w(px(240.0))
        .px_2()
        .rounded_md()
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent))
        .child(lead)
        .child(text(label).text_sm().flex_1())
        .child(sub_icon(ui::Icon::Chevron))
}

fn sub_icon(glyph: ui::Icon) -> impl IntoElement {
    ui::icon(glyph)
        .size(px(16.0))
        .text_color(move || theme().muted_foreground)
}

fn aligns(s: &EditorSession) -> impl IntoElement {
    let item = |glyph, label: &'static str, to: Option<&'static str>| {
        let s = s.clone();
        icon_item(glyph, label, None, || false, move || tables::align(&s, to))
    };
    view()
        .child(item(ui::Icon::AlignLeft, tr("Căn trái"), Some("left")))
        .child(item(ui::Icon::AlignCenter, tr("Căn giữa"), Some("center")))
        .child(item(ui::Icon::AlignRight, tr("Căn phải"), Some("right")))
        .child(item(ui::Icon::Clear, tr("Bỏ căn lề"), None))
}

/// The text and background colors of the selected cells: a submenu each, as
/// both lists in one are taller than a small window.
fn colors(s: &EditorSession) -> impl IntoElement + use<> {
    let list = |key: &'static str, title: &'static str| {
        let now = tables::paint_of(s, key).unwrap_or_default();
        let all = || std::iter::once(("", "Mặc định")).chain(COLORS);
        let lead = all().find(|(id, _)| *id == now).map_or("", |(id, _)| id);
        let s = s.clone();
        submenu()
            .trigger(sub_row(swatch(key, lead).size(px(16.0)), title))
            .child(view().children(all().map(move |(id, name)| {
                let (s, on) = (s.clone(), now == id);
                let kind = if key == INK { tr("chữ") } else { tr("nền") };
                menu_item()
                    .on_select(move || tables::paint(&s, key, (!id.is_empty()).then_some(id)))
                    .checked(on.then_some(true))
                    .accessibility_label(SharedString::from(format!("{}: {kind}", tr(name))))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .min_h(px(30.0))
                    .min_w(px(180.0))
                    .px_2()
                    .rounded_md()
                    .hover(|s| s.bg(move || theme().accent))
                    .focus(|s| s.bg(move || theme().accent))
                    .child(swatch(key, id))
                    .child(text(tr(name)).text_sm().flex_1())
                    .children(on.then(|| ui::icon(ui::Icon::Tick).size(px(16.0)).into_element()))
                    .into_element()
            })))
    };
    view()
        .child(list(INK, tr("Màu chữ")))
        .child(list(TINT, tr("Màu nền")))
}

fn swatch(key: &'static str, id: &'static str) -> View {
    let box_ = view()
        .size(px(20.0))
        .items_center()
        .justify_center()
        .rounded_sm()
        .border_1()
        .border_color(move || theme().input)
        .accessible(false);
    if key == TINT {
        return box_.when(!id.is_empty(), |v| v.bg(move || ui::paint(TINT, id)));
    }
    box_.child(
        text("A")
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(move || {
                if id.is_empty() {
                    theme().foreground
                } else {
                    ui::paint(INK, id)
                }
            }),
    )
}

// -- reading -------------------------------------------------------------------

const READ_TABLE: &str = "corvi-table";

/// Draws a note's tables for reading with the editor itself, so that they
/// look as they do while written.
pub struct ReadTables;

/// What only the reader's own table shows: formulas, pictures, HTML and
/// footnotes in a cell.
fn readers_own(node: &mdast::Node) -> bool {
    use mdast::Node::{FootnoteReference, Html, Image, ImageReference, InlineMath};
    matches!(
        node,
        InlineMath(_) | Image(_) | ImageReference(_) | Html(_) | FootnoteReference(_)
    ) || node.children().is_some_and(|c| c.iter().any(readers_own))
}

impl MarkdownPlugin for ReadTables {
    fn name(&self) -> &str {
        READ_TABLE
    }

    fn block(&self, node: &mdast::Node, cx: &mut ParseContext<'_>) -> Option<Block> {
        let source = match node {
            mdast::Node::Table(_) => {
                let source = cx.node_source(node)?;
                if !source.contains(LOOK_MARKS.0) && readers_own(node) {
                    return None;
                }
                // In a quote, its lines still have their marks.
                source
                    .lines()
                    .map(|l| l.trim_start_matches([' ', '\t', '>']))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            mdast::Node::Html(h)
                if h.value.trim_start().starts_with("<table") && !h.value.contains("<img") =>
            {
                h.value.clone()
            }
            _ => return None,
        };
        let mut table = CustomNode::new(READ_TABLE);
        table.text = source;
        Some(Block::Custom(table))
    }

    fn render(&self, node: &CustomNode) -> Option<AnyElement> {
        (node.name == READ_TABLE).then(|| read_table(&node.text).into_element())
    }
}

fn read_table(source: &str) -> impl IntoElement {
    let store = store();
    let session = rich::session_with(
        source,
        move |href, pos| open_href(store, href, pos),
        NodeViews::new(),
    );
    let mut classes = rich_classes();
    classes.content = None;
    // No bar to add a row here, so no room for one.
    if let Some(nodes) = &mut classes.nodes {
        nodes.remove("table");
    }
    rich_editor()
        .editor(session)
        .editable(false)
        .classes(classes)
        .accessibility_label(tr("Bảng"))
        .text_size(move || px(store.settings.with(|s| s.font_size)))
        .line_height(move || px(store.settings.with(|s| (s.font_size * 1.6).round())))
        .text_color(move || theme().foreground)
        .w_full()
}
