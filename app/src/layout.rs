//! How a window is split into panes: a tree of splits, as plain data. Places
//! are fractions of the area the panes share, so nothing here is measured.

use serde::{Deserialize, Serialize};

/// A place in the panes' area: fractions of its width and height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const ALL: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    /// The two parts of it a split makes.
    fn cut(self, below: bool, ratio: f32) -> (Rect, Rect) {
        let mut a = self;
        let mut b = self;
        if below {
            a.h = self.h * ratio;
            b.y = self.y + a.h;
            b.h = self.h - a.h;
        } else {
            a.w = self.w * ratio;
            b.x = self.x + a.w;
            b.w = self.w - a.w;
        }
        (a, b)
    }

    /// The part of it a pane put at `side` takes (all of it without one).
    pub fn half(self, side: Option<Side>) -> Rect {
        match side {
            None => self,
            Some(Side::Left) => self.cut(false, 0.5).0,
            Some(Side::Right) => self.cut(false, 0.5).1,
            Some(Side::Top) => self.cut(true, 0.5).0,
            Some(Side::Bottom) => self.cut(true, 0.5).1,
        }
    }

    pub fn holds(self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// The side of it (x, y) is near, none in its middle.
    pub fn side_at(self, x: f32, y: f32) -> Option<Side> {
        let (x, y) = ((x - self.x) / self.w, (y - self.y) / self.h);
        [
            (x, Side::Left),
            (1.0 - x, Side::Right),
            (y, Side::Top),
            (1.0 - y, Side::Bottom),
        ]
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(d, _)| *d < 0.25)
        .map(|(_, s)| s)
    }
}

/// Where a new pane goes beside one there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Layout {
    Pane(u32),
    Split {
        /// `b` under `a` instead of to its right.
        below: bool,
        /// The share `a` takes.
        ratio: f32,
        a: Box<Layout>,
        b: Box<Layout>,
    },
}

/// The line between two parts, dragged to resize them.
#[derive(Debug, Clone, PartialEq)]
pub struct Divider {
    /// The way to its split from the root: true for `b`.
    pub path: Vec<bool>,
    pub below: bool,
    pub ratio: f32,
    /// What the two parts take together.
    pub area: Rect,
}

impl Layout {
    /// Every pane and its place, `a` before `b`: the order of reading.
    pub fn panes(&self) -> Vec<(u32, Rect)> {
        fn walk(l: &Layout, at: Rect, out: &mut Vec<(u32, Rect)>) {
            match l {
                Layout::Pane(id) => out.push((*id, at)),
                Layout::Split { below, ratio, a, b } => {
                    let (x, y) = at.cut(*below, *ratio);
                    walk(a, x, out);
                    walk(b, y, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, Rect::ALL, &mut out);
        out
    }

    /// Where the pane `id` is.
    pub fn place(&self, id: u32) -> Option<Rect> {
        self.panes()
            .into_iter()
            .find(|(p, _)| *p == id)
            .map(|(_, at)| at)
    }

    /// Gives the two parts of every split the same room.
    pub fn even(&mut self) {
        if let Layout::Split { ratio, a, b, .. } = self {
            *ratio = 0.5;
            a.even();
            b.even();
        }
    }

    pub fn ids(&self) -> Vec<u32> {
        self.panes().into_iter().map(|(id, _)| id).collect()
    }

    pub fn dividers(&self) -> Vec<Divider> {
        fn walk(l: &Layout, at: Rect, path: &mut Vec<bool>, out: &mut Vec<Divider>) {
            if let Layout::Split { below, ratio, a, b } = l {
                out.push(Divider {
                    path: path.clone(),
                    below: *below,
                    ratio: *ratio,
                    area: at,
                });
                let (x, y) = at.cut(*below, *ratio);
                for (side, part, at) in [(false, a, x), (true, b, y)] {
                    path.push(side);
                    walk(part, at, path, out);
                    path.pop();
                }
            }
        }
        let mut out = Vec::new();
        walk(self, Rect::ALL, &mut Vec::new(), &mut out);
        out
    }

    /// Splits the pane `at` in two halves, the pane `new` on its `side`.
    pub fn split(&mut self, at: u32, side: Side, new: u32) {
        match self {
            Layout::Pane(id) if *id == at => {
                let (old, new) = (Box::new(Layout::Pane(at)), Box::new(Layout::Pane(new)));
                let first = matches!(side, Side::Left | Side::Top);
                let (a, b) = if first { (new, old) } else { (old, new) };
                *self = Layout::Split {
                    below: matches!(side, Side::Top | Side::Bottom),
                    ratio: 0.5,
                    a,
                    b,
                };
            }
            Layout::Pane(_) => {}
            Layout::Split { a, b, .. } => {
                a.split(at, side, new);
                b.split(at, side, new);
            }
        }
    }

    /// Takes the pane `id` out; what was beside it takes its room. The last
    /// pane stays.
    pub fn remove(&mut self, id: u32) {
        if let Layout::Split { a, b, .. } = self {
            let gone = |l: &Layout| *l == Layout::Pane(id);
            if gone(a) {
                *self = (**b).clone();
            } else if gone(b) {
                *self = (**a).clone();
            } else {
                a.remove(id);
                b.remove(id);
            }
        }
    }

    /// Gives each pane its new id.
    pub fn rename(&mut self, ids: &std::collections::BTreeMap<u32, u32>) {
        match self {
            Layout::Pane(id) => *id = ids.get(id).copied().unwrap_or(*id),
            Layout::Split { a, b, .. } => {
                a.rename(ids);
                b.rename(ids);
            }
        }
    }

    pub fn set_ratio(&mut self, path: &[bool], to: f32) {
        if let Layout::Split { ratio, a, b, .. } = self {
            match path {
                [] => *ratio = to.clamp(0.05, 0.95),
                [side, rest @ ..] => if *side { b } else { a }.set_ratio(rest, to),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_split_and_close() {
        let mut l = Layout::Pane(1);
        l.split(1, Side::Right, 2);
        l.split(2, Side::Top, 3);
        // 1 | 3 over 2.
        assert_eq!(l.ids(), [1, 3, 2]);
        let r = |x, y, w, h| Rect { x, y, w, h };
        assert_eq!(l.panes()[1].1, r(0.5, 0.0, 0.5, 0.5));
        assert_eq!(l.panes()[2].1, r(0.5, 0.5, 0.5, 0.5));

        let d = l.dividers();
        assert_eq!(d.len(), 2);
        assert_eq!((d[1].below, d[1].area), (true, r(0.5, 0.0, 0.5, 1.0)));
        l.set_ratio(&d[1].path, 0.25);
        assert_eq!(l.panes()[1].1, r(0.5, 0.0, 0.5, 0.25));

        // The pane beside a closed one takes its room; the last one stays.
        l.remove(3);
        assert_eq!(l.panes()[1], (2, r(0.5, 0.0, 0.5, 1.0)));
        l.remove(1);
        l.remove(2);
        assert_eq!(l, Layout::Pane(2));

        l.split(2, Side::Left, 4);
        let kept: Layout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(kept, l);
    }

    #[test]
    fn a_drop_splits_at_the_nearest_edge_and_joins_in_the_middle() {
        let r = Rect {
            x: 0.5,
            y: 0.0,
            w: 0.5,
            h: 1.0,
        };
        assert_eq!(r.side_at(0.55, 0.5), Some(Side::Left));
        assert_eq!(r.side_at(0.98, 0.4), Some(Side::Right));
        assert_eq!(r.side_at(0.75, 0.1), Some(Side::Top));
        assert_eq!(r.side_at(0.75, 0.9), Some(Side::Bottom));
        assert_eq!(r.side_at(0.75, 0.5), None);
        assert_eq!(r.half(Some(Side::Bottom)).y, 0.5);
    }
}
