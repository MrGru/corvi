//! The panes of a window: split by a command or by the side a tab is dropped
//! on, resized by the line between them; and tabs dragged between panes,
//! between windows, or out into a window of their own.

use crate::lang::tr;
use nsh_base::theme;
use nsh_core::{
    TouchEvent, TouchPhase, desktop::WindowFrame, element::desktop::WindowRef, geometry::Axis,
    prelude::*,
};

use crate::{
    editor_pane::TAB_WIDTH,
    layout::{Divider, Layout, Rect, Side},
    shell,
    store::{Drag, DropAt, Main, Store, store},
    ui,
};

/// The least room a pane is given.
const MIN_W: f32 = 240.0;
const MIN_H: f32 = 160.0;

/// The size a window of a note's own opens at.
pub(crate) const WINDOW: (f32, f32) = (760.0, 640.0);

impl Store {
    // -- panes ------------------------------------------------------------

    /// Commands and the sidebar act on this pane from now on.
    pub fn activate(&self) {
        if self.active.get_untracked() != self.id {
            self.active.set(self.id);
        }
        self.doc.get_untracked().show_mirror();
    }

    pub fn is_active(&self) -> bool {
        self.active.get_untracked() == self.id
    }

    /// The window's panes move to their new places instead of jumping there.
    fn ease(&self) {
        if !reduce_motion() {
            self.area.animate_layout(nsh_core::LayoutTransition::new(
                nsh_core::LayoutCurve::EaseInEaseOut,
                ui::motion::FAST,
            ));
        }
    }

    /// Whether this pane, cut in two at `side`, leaves room for both.
    fn has_room(&self, side: Side) -> bool {
        let all = self.area_at.get().size;
        let mine = self.layout.with_untracked(|l| l.place(self.id));
        // Not laid out yet: nothing says no.
        mine.is_none_or(|r| {
            let half = r.half(Some(side));
            all.width.0 <= 0.0 || (half.w * all.width.0 >= MIN_W && half.h * all.height.0 >= MIN_H)
        })
    }

    /// A new pane beside this one, which commands act on from now on.
    fn split(&self, side: Side) -> Store {
        let new = self.new_pane();
        self.ease();
        batch(|| {
            self.layout.update(|l| l.split(self.id, side, new.id));
            self.active.set(new.id);
        });
        new
    }

    /// Shows the note `path` in a new pane beside this one.
    pub fn split_with(&self, side: Side, path: Option<String>) {
        if !self.has_room(side) {
            self.say(tr("Pane này quá nhỏ để chia thêm."), false);
            return;
        }
        let new = self.split(side);
        if let Some(p) = path {
            new.open_kept(p);
        }
    }

    /// Takes this pane away, its tabs with it, once its note is saved.
    pub fn close_pane_now(&self) {
        let this = *self;
        self.spawn(async move {
            this.leave().await;
            let tabs = this.tabs.get_untracked();
            if this.close_pane() {
                this.closed_tabs(tabs);
            }
        });
    }

    /// Takes this pane away, its neighbor growing into its place; the last one
    /// of a window takes the window with it. False for the last of the vault's
    /// own window, which stays.
    pub(crate) fn close_pane(&self) -> bool {
        if self.pane(self.id).is_none() {
            return true;
        }
        let ids = self.layout.with_untracked(Layout::ids);
        if ids.len() < 2 {
            if self.is_root() {
                return false;
            }
            self.close_window();
            return true;
        }
        let at = ids.iter().position(|i| *i == self.id).unwrap_or(0);
        let next = ids[if at == 0 { 1 } else { at - 1 }];
        self.ease();
        batch(|| {
            self.layout.update(|l| l.remove(self.id));
            self.panes.with(|p| p.retain(|p| p.id != self.id));
            if self.active.get_untracked() == self.id {
                self.active.set(next);
            }
            self.keep_pinned();
            self.let_go(self.doc.get_untracked());
        });
        if let Some(p) = self.pane(next).filter(Store::is_active) {
            p.focus_editor();
        }
        true
    }

    /// A pinned tab is always somewhere: those of a closed pane go to another.
    fn keep_pinned(&self) {
        let panes = self.all_panes();
        let lost: Vec<String> = self.pinned.with_untracked(|all| {
            let shown = |p: &String| {
                panes
                    .iter()
                    .any(|s| s.tabs.with_untracked(|t| t.contains(p)))
            };
            all.iter().filter(|p| !shown(p)).cloned().collect()
        });
        if let Some(to) = panes.first().filter(|_| !lost.is_empty()) {
            to.tabs.update(|t| t.extend(lost));
            to.order_tabs();
        }
    }

    /// Gives every pane of a split the same room.
    pub fn even_panes(&self) {
        self.ease();
        self.layout.update(Layout::even);
    }

    /// Puts the caret back in this pane's editor.
    pub fn focus_editor(&self) {
        if let Some(s) = self.rich.get() {
            s.focus();
        } else if let Some(api) = self.editor.api::<nsh_base::EditorApi>() {
            api.focus();
        }
    }

    /// The pane after this one in the window, going around.
    pub fn next_pane(&self) {
        let ids = self.layout.with_untracked(Layout::ids);
        let at = ids.iter().position(|i| *i == self.id).unwrap_or(0);
        if let Some(p) = self.pane(ids[(at + 1) % ids.len()]) {
            p.activate();
            p.focus_editor();
        }
    }

    // -- windows ----------------------------------------------------------

    /// The system's window this pane is in, while it is open.
    fn system_window(&self) -> Option<WindowRef> {
        self.window_ref.get()
    }

    /// Takes this window away, with its panes; what they show is saved by now.
    pub(crate) fn close_window(&self) {
        let window = self.window_ref.replace(None);
        self.forget_window();
        if let Some(w) = window {
            w.close();
        }
    }

    /// The person closed this window of a note's own: its tabs go with it. The
    /// app going, or its vault, takes windows that are to come back.
    pub(crate) fn window_closed(&self) {
        let id = self.window.get();
        let gone = self
            .windows
            .with_untracked(|w| w.iter().all(|w| w.window.get() != id));
        if gone || !self.keeps_session() || self.is_root() {
            return;
        }
        let this = *self;
        let panes = self.panes.get();
        self.spawn(async move {
            for p in &panes {
                p.leave().await;
            }
            this.closed_tabs(panes.iter().flat_map(|p| p.tabs.get_untracked()).collect());
            this.forget_window();
        });
    }

    fn forget_window(&self) {
        let id = self.window.get();
        batch(|| {
            self.windows.update(|w| w.retain(|w| w.window.get() != id));
            self.order.with(|o| o.retain(|w| *w != id));
            self.keep_pinned();
            for p in self.panes.get() {
                self.let_go(p.doc.get_untracked());
            }
        });
        // Where the system kept it: no window has this id again.
        let _ = nsh_core::storage::Storage::remove_item(&format!("nsh.window:{id}"));
    }

    /// This window came to the front.
    pub(crate) fn window_focused(&self) {
        let id = self.window.get();
        self.order.with(|o| {
            o.retain(|w| *w != id);
            o.insert(0, id);
        });
    }

    /// Whether this window looks after the vault for the others: the first one
    /// open.
    pub(crate) fn leads(&self) -> bool {
        self.windows.with_untracked(|w| {
            w.iter()
                .find(|w| w.window_ref.get().is_some())
                .is_some_and(|w| w.window.get() == self.window.get())
        })
    }

    /// Shows the note `path` in a window of its own, beside what shows it here.
    pub fn open_in_window(&self, path: String) {
        if !is_desktop() {
            self.split_with(Side::Right, Some(path));
            return;
        }
        let pane = self.another_window();
        pane.open_kept(path);
        crate::open_pane_window(pane, None);
    }

    fn another_window(&self) -> Store {
        // Never one used before: the system keeps a window's place by its id.
        self.new_window(format!(
            "note-{:x}-{:x}",
            nsh_core::time::unix_ms() as u64,
            self.next_id()
        ))
    }

    /// Moves the tab of `path` to a window of its own, at `at` on the screen.
    pub fn tab_to_window(&self, path: String, at: Option<Point<Points>>) {
        if !is_desktop() {
            self.split_with(Side::Right, Some(path));
            return;
        }
        // The window would be left empty: it moves there itself.
        let alone = self.layout.with_untracked(|l| l.ids().len() == 1)
            && self.tabs.with_untracked(|t| t.len() == 1);
        if alone && !self.is_root() {
            if let (Some(w), Some(at)) = (self.system_window(), at) {
                let size = w.state().map_or_else(Size::default, |s| s.bounds.size);
                let at = crate::window_origin(at, size);
                w.set_bounds(WindowFrame {
                    x: Some(at.x),
                    y: Some(at.y),
                    ..Default::default()
                });
            }
            return;
        }
        let to = self.another_window();
        self.tab_to(path, to, None);
        crate::open_pane_window(to, at);
    }

    /// Moves the tab of `path` to the pane `to`, at place `at` among its tabs.
    fn tab_to(&self, path: String, to: Store, at: Option<usize>) {
        let from = *self;
        to.tabs.update(|t| {
            if !t.contains(&path) {
                t.insert(at.unwrap_or(t.len()).min(t.len()), path.clone());
            }
        });
        to.keep_tab(&path);
        to.order_tabs();
        to.activate();
        // Shown there before it goes here: its text never leaves the screen.
        to.open_then(path.clone(), move || {
            from.forget_tab(&path);
            if let Some(w) = to
                .system_window()
                .filter(|_| to.window.get() != from.window.get())
            {
                w.focus();
            }
        });
    }

    /// Moves the open note's tab to the next pane, of any window; with one
    /// pane only, to a new one.
    pub fn tab_to_next_pane(&self) {
        let Some(path) = untracked(|| self.open_path()) else {
            return;
        };
        let all: Vec<Store> = self
            .windows
            .get_untracked()
            .iter()
            .flat_map(|w| {
                let ids = w.layout.with_untracked(Layout::ids);
                ids.into_iter().filter_map(|id| w.pane(id))
            })
            .collect();
        let at = all.iter().position(|p| p.id == self.id).unwrap_or(0);
        if all.len() > 1 {
            self.tab_to(path, all[(at + 1) % all.len()], None);
        } else if self.tabs.with_untracked(|t| t.len() > 1) && self.has_room(Side::Right) {
            self.tab_to(path, self.split(Side::Right), None);
        }
    }

    // -- a tab being dragged ------------------------------------------------

    /// A drag of the tab of `path` starts.
    pub fn drag_tab(&self, path: String) {
        let this = *self;
        self.spawn(async move {
            // Where everything is, in every window: nothing moves meanwhile.
            for w in this.windows.get_untracked() {
                if w.window_ref.get().is_none() {
                    continue;
                }
                if let Some(m) = w.area.measure().await {
                    w.area_at.replace(Bounds::new(m.page, m.frame.size));
                }
                for p in w.panes.get() {
                    if let Some(m) = p.strip.measure().await {
                        p.strip_at.replace(m.page.x.0);
                    }
                }
            }
            if this.dragging.get() {
                this.drag.set(Some(Drag {
                    path,
                    from: this.id,
                    over: None,
                    drop: None,
                }));
            }
        });
        self.dragging.replace(true);
    }

    /// The pointer is at `page`, in this window's points, wherever it is on
    /// the screen.
    pub fn drag_to(&self, page: Point<Points>) {
        let Some(mut d) = self.drag.get_untracked() else {
            return;
        };
        match self.window_under(page) {
            Some((w, at)) => {
                d.drop = w.drop_under(at, &d);
                d.over = Some((w.window.get(), at));
            }
            None => {
                let origin = self
                    .system_window()
                    .and_then(|w| w.state())
                    .map(|s| s.content_bounds.origin);
                d.drop = Some(DropAt::Window(
                    origin.map(|o| Point::new(o.x + page.x, o.y + page.y)),
                ));
                d.over = None;
            }
        }
        self.drag.set(Some(d));
    }

    /// The window under `page` of this one, and where that is in it.
    // ponytail: where the system does not say where windows are (Wayland),
    // only this one is known; the menu's commands move a tab between windows
    // there.
    fn window_under(&self, page: Point<Points>) -> Option<(Store, Point<Points>)> {
        let place = |w: &Store| {
            let s = w.window_ref.get()?.state()?;
            (s.visible && !s.minimized).then_some(s.content_bounds)
        };
        let Some(mine) = place(self).filter(|b| b.size.width.0 > 0.0) else {
            return Some((*self, page));
        };
        let on_screen = Point::new(mine.origin.x + page.x, mine.origin.y + page.y);
        let order = self.order.get();
        let mut all = self.windows.get_untracked();
        all.sort_by_key(|w| {
            let id = w.window.get();
            order.iter().position(|o| *o == id).unwrap_or(usize::MAX)
        });
        all.into_iter().find_map(|w| {
            let own = w.window.get() == self.window.get();
            let b = if own { mine } else { place(&w)? };
            // Right over this one: it is this one that is dragged in.
            let apart = own || b.origin != mine.origin;
            let at = Point::new(on_screen.x - b.origin.x, on_screen.y - b.origin.y);
            let inside =
                at.x.0 >= 0.0 && at.y.0 >= 0.0 && at.x < b.size.width && at.y < b.size.height;
            (apart && inside).then_some((w, at))
        })
    }

    /// Where a tab let go at `at` of this window goes: none beside the panes.
    fn drop_under(&self, at: Point<Points>, d: &Drag) -> Option<DropAt> {
        let area = self.area_at.get();
        if area.size.width.0 <= 0.0 || area.size.height.0 <= 0.0 {
            return None;
        }
        let (x, y) = (
            (at.x - area.origin.x).0 / area.size.width.0,
            (at.y - area.origin.y).0 / area.size.height.0,
        );
        let (id, place) = self
            .layout
            .with_untracked(Layout::panes)
            .into_iter()
            .find(|(_, r)| r.holds(x, y))?;
        let pane = self.pane(id)?;
        if (y - place.y) * area.size.height.0 < ui::TOP_BAR {
            let x = at.x.0 - pane.strip_at.get();
            let to = pane.tabs.with_untracked(|t| {
                t.iter()
                    .enumerate()
                    .filter(|(i, p)| **p != d.path && (*i as f32 + 0.5) * TAB_WIDTH < x)
                    .count()
            });
            return Some(DropAt::Tab(id, to));
        }
        let side = place.side_at(x, y).filter(|s| pane.has_room(*s));
        Some(DropAt::Pane(id, side))
    }

    /// The tab is let go: it moves to where it is.
    pub fn drop_tab(&self) {
        self.dragging.replace(false);
        let Some(d) = self.drag.get_untracked() else {
            return;
        };
        self.drag.set(None);
        let pane = |id: u32| self.all_panes().into_iter().find(|p| p.id == id);
        match d.drop {
            None => {}
            Some(DropAt::Tab(id, at)) if id == self.id => self.move_tab(&d.path, at),
            Some(DropAt::Tab(id, at)) => {
                if let Some(to) = pane(id) {
                    self.tab_to(d.path, to, Some(at));
                }
            }
            Some(DropAt::Pane(id, None)) if id == self.id => {}
            Some(DropAt::Pane(id, None)) => {
                if let Some(to) = pane(id) {
                    self.tab_to(d.path, to, None);
                }
            }
            Some(DropAt::Pane(id, Some(side))) => {
                // A pane beside itself is where it was.
                let alone = id == self.id && self.tabs.with_untracked(|t| t.len() == 1);
                if let Some(beside) = pane(id).filter(|_| !alone) {
                    self.tab_to(d.path, beside.split(side), None);
                }
            }
            Some(DropAt::Window(at)) => self.tab_to_window(d.path, at),
        }
    }

    /// The drag ends with nothing moved.
    pub fn cancel_drag(&self) {
        self.dragging.replace(false);
        self.drag.set(None);
    }
}

/// The panes of this window, the lines between them, and what shows where a
/// dragged tab goes.
pub fn panes() -> View {
    let store = store();
    let size = signal(Size::<Points>::default());
    // Escape puts a dragged tab back.
    let dragging = computed(move || store.drag.with(Option::is_some));
    effect(move || {
        if dragging.get() {
            use nsh_core::keymap::{OverFocused, When};
            on_key_with(
                "escape",
                KeyOptions {
                    when: When::Always,
                    over_focused: OverFocused::Always,
                    ..Default::default()
                },
                move |_| store.cancel_drag(),
            );
        }
    });
    view()
        .flex_1()
        .min_w(px(0.0))
        .element_ref(&store.area)
        .on_layout(move |b: &Bounds<Points>| {
            size.set(b.size);
            store.area_at.with(|a| a.size = b.size);
        })
        .child(each(
            move || store.layout.with(Layout::ids),
            |id| *id,
            |id, _| frame(id.get_untracked()),
        ))
        .child(each(
            move || store.layout.with(Layout::dividers),
            |d| d.path.clone(),
            move |d, _| divider(d, size),
        ))
        .child(drop_mark())
}

/// The pane `id` in its place.
fn frame(id: u32) -> View {
    let window = store();
    let Some(pane) = window.pane(id) else {
        return view();
    };
    provide_context(pane);
    let at = computed(move || window.layout.with(|l| l.place(id)).unwrap_or(Rect::ALL));
    let root = element_ref();
    root.on_focus_in(move || pane.activate());
    view()
        .test_id("pane")
        .element_ref(&root)
        .absolute()
        .left(move || percentage(at.get().x))
        .top(move || percentage(at.get().y))
        .w(move || percentage(at.get().w))
        .h(move || percentage(at.get().h))
        .border_color(move || theme().border)
        .style_with(move |s| {
            let at = at.get();
            let s = if at.x > 0.0 { s.border_l_1() } else { s };
            if at.y > 0.0 { s.border_t_1() } else { s }
        })
        .overflow_hidden()
        .on_touch(move |e: &TouchEvent| {
            if e.phase == TouchPhase::Start {
                pane.activate();
            }
        })
        .child(shell::main_area())
}

/// The line between two parts of a split, dragged to resize them.
fn divider(d: ReadSignal<Divider>, size: Signal<Size<Points>>) -> impl IntoElement {
    let store = store();
    let Divider { path, below, .. } = d.get_untracked();
    let path = stored(path);
    let started = stored(0.5_f32);
    // What the two parts take together, and the least one takes of it.
    let span = move || {
        let (d, size) = (d.get_untracked(), size.get_untracked());
        if below {
            (d.area.h * size.height.0, MIN_H)
        } else {
            (d.area.w * size.width.0, MIN_W)
        }
    };
    let resize = move |by: Points| {
        let (all, least) = span();
        if all <= 0.0 {
            return;
        }
        let least = (least / all).min(0.5);
        let to = (started.get() + by.0 / all).clamp(least, 1.0 - least);
        store.layout.update(|l| path.with(|p| l.set_ratio(p, to)));
    };
    view()
        .test_id("divider")
        .absolute()
        .left(move || {
            d.with(|d| {
                percentage(if below {
                    d.area.x
                } else {
                    d.area.x + d.area.w * d.ratio
                })
            })
        })
        .top(move || {
            d.with(|d| {
                percentage(if below {
                    d.area.y + d.area.h * d.ratio
                } else {
                    d.area.y
                })
            })
        })
        .style_with(move |s| {
            d.with(|d| {
                if below {
                    s.w(percentage(d.area.w)).h(px(1.0))
                } else {
                    s.h(percentage(d.area.h)).w(px(1.0))
                }
            })
        })
        .child(
            nsh_base::resize_handle()
                .axis(if below {
                    Axis::Vertical
                } else {
                    Axis::Horizontal
                })
                .accessibility_label(tr("Đổi cỡ hai pane"))
                .group()
                .on_drag_start(move || {
                    started.replace(d.get_untracked().ratio);
                })
                .on_drag_move(move |by: &Points| resize(*by))
                .on_drag_end(move |by: &Points| resize(*by))
                .child(
                    view()
                        .absolute()
                        .style_with(move |s| {
                            if below {
                                s.left(px(0.0)).right(px(0.0)).top(px(4.0)).h(px(2.0))
                            } else {
                                s.top(px(0.0)).bottom(px(0.0)).left(px(4.0)).w(px(2.0))
                            }
                        })
                        .bg(move || theme().ring)
                        .opacity(0.0)
                        .transition_opacity()
                        .duration(ui::motion::INSTANT)
                        .group_hover(|s| s.opacity(0.6))
                        .group_active(|s| s.opacity(1.0)),
                ),
        )
}

/// Over the panes while a tab is dragged: the part of a pane it would take,
/// and the tab under the pointer.
fn drop_mark() -> impl IntoElement {
    let store = store();
    let mine = move || {
        store.drag.get().filter(|d| {
            d.over
                .as_ref()
                .is_some_and(|(w, _)| *w == store.window.get())
        })
    };
    // The part of a pane of this window it would take.
    let part = computed(move || match mine()?.drop? {
        DropAt::Pane(id, side) => store.layout.with(|l| l.place(id)).map(|r| r.half(side)),
        _ => None,
    });
    // Away from its own row of tabs, it is drawn here.
    let loose = computed(move || {
        let d = mine()?;
        if matches!(d.drop, Some(DropAt::Tab(id, _)) if id == d.from) {
            return None;
        }
        let at = d.over?.1;
        let area = store.area_at.get().origin;
        Some((d.path, at.x - area.x, at.y - area.y))
    });
    let leaving = move || {
        store.drag.with(|d| {
            d.as_ref().is_some_and(|d| {
                matches!(d.drop, Some(DropAt::Window(_))) && store.pane(d.from).is_some()
            })
        })
    };
    view()
        .absolute()
        .inset(px(0.0))
        .pointer_events(PointerEvents::None)
        .accessible(false)
        .child(when(
            move || part.with(Option::is_some),
            move || {
                let at = move || part.get().unwrap_or(Rect::ALL);
                view()
                    .test_id("drop-part")
                    .absolute()
                    .left(move || percentage(at().x))
                    .top(move || percentage(at().y))
                    .w(move || percentage(at().w))
                    .h(move || percentage(at().h))
                    .p_1()
                    .bind_motion(&motion().entering(ui::motion::popup_enter()))
                    .child(
                        view()
                            .flex_1()
                            .rounded_lg()
                            .border_2()
                            .border_color(move || theme().ring)
                            .bg(move || theme().ring.opacity(0.14)),
                    )
            },
        ))
        .child(when(
            move || loose.with(Option::is_some),
            move || {
                view()
                    .absolute()
                    // Beside the pointer, not under it.
                    .left(move || loose.with(|l| l.as_ref().map_or(px(0.0), |l| l.1 + px(10.0))))
                    .top(move || loose.with(|l| l.as_ref().map_or(px(0.0), |l| l.2 + px(6.0))))
                    .max_w(px(TAB_WIDTH))
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().popover)
                    .shadow_md()
                    .child(ui::row_label(move || {
                        loose.with(|l| {
                            SharedString::from(
                                l.as_ref()
                                    .map(|l| store.title_of(&l.0).unwrap_or_else(|| l.0.clone()))
                                    .unwrap_or_default(),
                            )
                        })
                    }))
            },
        ))
        .child(when(leaving, || {
            view()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .top(px(ui::TOP_BAR + 12.0))
                .items_center()
                .bind_motion(&motion().entering(ui::motion::popup_enter()))
                .child(
                    view()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().popover)
                        .shadow_md()
                        .child(ui::row_label(tr("Thả để mở trong cửa sổ riêng"))),
                )
        }))
}

/// Whether the pane is on a page that has the note's own things around it.
pub fn on_note(pane: Store) -> bool {
    pane.main.with(|m| *m == Main::Note) && pane.doc().loaded.with(Option::is_some)
}
