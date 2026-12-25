//! Saved views over notes: a table, a Kanban board or a calendar of the same
//! files. A view is JSON in `.notes/views/`; its rows are notes, its cells are
//! frontmatter values. Editing a cell edits that one key in that one file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{index::Index, vault::Vault};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    Table,
    List,
    Kanban,
    Calendar,
    Gallery,
}

/// How much a calendar shows at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Span {
    #[default]
    Month,
    Week,
    Day,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Is,
    IsNot,
    Contains,
    Empty,
    NotEmpty,
    Before,
    After,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub key: String,
    pub op: Op,
    #[serde(default)]
    pub value: String,
    /// Filters in one group must all hold; a record shows when one group
    /// holds (`(a AND b) OR c`). One group, `0`, is plain AND.
    #[serde(default, skip_serializing_if = "is_default")]
    pub group: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sort {
    pub key: String,
    #[serde(default)]
    pub desc: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ViewDef {
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub layout: Layout,
    /// Notes in this folder (and below).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub sort: Vec<Sort>,
    /// Table columns (property keys; `title` and `path` are built in).
    #[serde(default)]
    pub columns: Vec<String>,
    /// Kanban: the property that makes the columns, and their order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
    #[serde(default)]
    pub groups: Vec<String>,
    /// Calendar: the date property.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_field: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub span: Span,
    /// Table column widths in points, by key (`title` included).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub widths: BTreeMap<String, f32>,
    /// Kanban: the most cards a column should hold, by group.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub limits: BTreeMap<String, usize>,
    /// Gallery: the property holding a card's cover image (a vault path or URL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    /// Table: how many leading columns stay put when it scrolls sideways
    /// (1: the title; 2: the title and the first column; 0: none).
    #[serde(default, skip_serializing_if = "is_default")]
    pub pin: usize,
    /// A note in `.notes/templates` that new records of this view start from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

pub const DEFAULT_WIDTH: f32 = 140.0;

impl ViewDef {
    pub fn width(&self, key: &str) -> f32 {
        self.widths
            .get(key)
            .copied()
            .unwrap_or(if key == "title" { 260.0 } else { DEFAULT_WIDTH })
    }

    /// The properties a new record gets so it shows in this view: the
    /// values its `is` filters ask for, a board's first column, `today` on a
    /// calendar.
    pub fn new_record_props(&self, today: &str) -> Vec<(String, String)> {
        let first = self.filters.first().map_or(0, |f| f.group);
        let mut props: Vec<(String, String)> = self
            .filters
            .iter()
            .filter(|f| {
                f.group == first
                    && f.op == Op::Is
                    && !f.value.is_empty()
                    && f.key != "title"
                    && f.key != "path"
            })
            .map(|f| (f.key.clone(), f.value.clone()))
            .collect();
        let placed = match self.layout {
            Layout::Kanban => self
                .groups
                .first()
                .map(|g| (self.group_by.as_deref().unwrap_or("status"), g.as_str())),
            Layout::Calendar => Some((self.date_field.as_deref().unwrap_or("due"), today)),
            _ => None,
        };
        if let Some((k, v)) =
            placed.filter(|(k, v)| !v.is_empty() && !props.iter().any(|(p, _)| p == k))
        {
            props.push((k.to_owned(), v.to_owned()));
        }
        props
    }
}

/// A view's records as a Markdown table (title as a link, then its
/// columns), at most `limit` rows: what `![[view:Name]]` shows in a note.
/// `title` heads the first column and `more` says how many rows are left out.
pub fn as_markdown(
    def: &ViewDef,
    records: &[Record],
    limit: usize,
    title: &str,
    more: &dyn Fn(usize) -> String,
) -> String {
    let cols: Vec<&String> = def.columns.iter().filter(|c| *c != "title").collect();
    let cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
    let mut out = format!(
        "| {title} |{}\n|---|{}\n",
        cols.iter()
            .map(|c| format!(" {} |", cell(c)))
            .collect::<String>(),
        "---|".repeat(cols.len())
    );
    for r in records.iter().take(limit) {
        let stem = r.path.strip_suffix(".md").unwrap_or(&r.path);
        out.push_str(&format!("| [[{stem}|{}]] |", cell(&r.title)));
        for c in &cols {
            out.push_str(&format!(" {} |", cell(r.get(c))));
        }
        out.push('\n');
    }
    if records.len() > limit {
        out.push_str(&format!("\n{}\n", more(records.len() - limit)));
    }
    out
}

/// Whether `r` passes the filters: every filter of some one group.
pub fn passes(r: &Record, filters: &[Filter]) -> bool {
    let mut groups: Vec<u32> = filters.iter().map(|f| f.group).collect();
    groups.sort_unstable();
    groups.dedup();
    groups.is_empty()
        || groups.iter().any(|g| {
            filters
                .iter()
                .filter(|f| f.group == *g)
                .all(|f| matches(r, f))
        })
}

/// How a filter reads in the UI.
pub fn op_label(op: Op) -> &'static str {
    match op {
        Op::Is => "là",
        Op::IsNot => "không là",
        Op::Contains => "chứa",
        Op::Empty => "trống",
        Op::NotEmpty => "có giá trị",
        Op::Before => "trước",
        Op::After => "sau",
    }
}

pub const OPS: [Op; 7] = [
    Op::Is,
    Op::IsNot,
    Op::Contains,
    Op::Empty,
    Op::NotEmpty,
    Op::Before,
    Op::After,
];

/// Whether a filter with `op` needs a value.
pub fn needs_value(op: Op) -> bool {
    !matches!(op, Op::Empty | Op::NotEmpty)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub path: String,
    pub title: String,
    /// key → (kind, value as text).
    pub props: BTreeMap<String, (String, String)>,
}

impl Record {
    pub fn get(&self, key: &str) -> &str {
        match key {
            "title" => &self.title,
            "path" => &self.path,
            _ => self.props.get(key).map_or("", |(_, v)| v.as_str()),
        }
    }
}

/// The views saved in a vault: (file name, definition). Unreadable files are
/// returned as errors so the UI can say which one.
pub fn load(vault: &Vault) -> Vec<(String, Result<ViewDef, String>)> {
    let dir = vault.root().join(crate::vault::META).join("views");
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.ends_with(".json").then(|| {
                let def = std::fs::read_to_string(e.path())
                    .map_err(|e| e.to_string())
                    .and_then(|s| serde_json::from_str::<ViewDef>(&s).map_err(|e| e.to_string()))
                    .and_then(|d| {
                        if d.version > VERSION {
                            Err(format!("view version {} is newer than this app", d.version))
                        } else {
                            Ok(d)
                        }
                    });
                (name, def)
            })
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn save(vault: &Vault, file: &str, def: &ViewDef) -> std::io::Result<()> {
    if vault.read_only() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "read-only vault",
        ));
    }
    let dir = vault.root().join(crate::vault::META).join("views");
    std::fs::create_dir_all(&dir)?;
    let file = crate::vault::sanitize_name(file.trim_end_matches(".json"));
    crate::vault::write_atomic(
        &dir.join(format!("{file}.json")),
        serde_json::to_string_pretty(def)?.as_bytes(),
    )
}

/// The views over the folder `from`, or one in it, are over `to` now.
pub fn follow_folder(vault: &Vault, from: &str, to: &str) {
    for (file, def) in load(vault) {
        let Ok(mut def) = def else { continue };
        let folder = def.folder.as_deref();
        if let Some(moved) = folder.and_then(|f| crate::vault::moved_path(f, from, to)) {
            def.folder = Some(moved);
            let _ = save(vault, &file, &def);
        }
    }
}

/// The name of the plain view of `folder` in `layout` (a table, a board or a
/// calendar), saved now when the vault has none: what a note embeds for its
/// own subpages. A new one is called “`title` · `label`”.
pub fn ensure(
    vault: &Vault,
    folder: &str,
    title: &str,
    layout: Layout,
    label: &str,
) -> std::io::Result<String> {
    let saved = load(vault);
    let known = || saved.iter().filter_map(|(_, d)| d.as_ref().ok());
    if let Some(d) = known().find(|d| {
        d.layout == layout
            && d.folder.as_deref() == Some(folder)
            && d.tag.is_none()
            && d.filters.is_empty()
    }) {
        return Ok(d.name.clone());
    }
    // Embeds find a view by its name, so the name is its own and has none of
    // the characters a `[[link]]` gives a meaning.
    let title: String = crate::vault::sanitize_name(title)
        .chars()
        .take(80)
        .collect();
    let fold = crate::text::fold;
    let name = (1..)
        .map(|n| match n {
            1 => format!("{title} · {label}"),
            n => format!("{title} · {label} {n}"),
        })
        .find(|name| {
            !known().any(|d| fold(&d.name) == fold(name))
                && !saved
                    .iter()
                    .any(|(f, _)| fold(f) == fold(&format!("{name}.json")))
        })
        .expect("some number is free");
    let def = ViewDef {
        name: name.clone(),
        folder: Some(folder.to_owned()),
        // Reading mode shows any view as a table of these.
        columns: vec!["status".into(), "due".into()],
        ..starter_views()
            .into_iter()
            .map(|(_, d)| d)
            .find(|d| d.layout == layout)
            .unwrap_or_default()
    };
    save(vault, &name, &def)?;
    Ok(name)
}

/// The view's rows: filtered and sorted.
pub fn records(index: &Index, def: &ViewDef) -> rusqlite::Result<Vec<Record>> {
    let rows = index.records(
        def.folder.as_deref().map(|f| f.trim_matches('/')),
        def.tag.as_deref(),
    )?;
    let mut out: Vec<Record> = rows
        .into_iter()
        .map(|(path, title, props)| Record {
            path,
            title,
            props: props
                .into_iter()
                .map(|(k, kind, v)| (k, (kind, v)))
                .collect(),
        })
        .filter(|r| passes(r, &def.filters))
        .collect();
    out.sort_by(|a, b| {
        for s in &def.sort {
            let ord = compare(a.get(&s.key), b.get(&s.key));
            let ord = if s.desc { ord.reverse() } else { ord };
            if ord.is_ne() {
                return ord;
            }
        }
        a.path.cmp(&b.path)
    });
    Ok(out)
}

/// Kanban columns in the view's order, then any other values found, then
/// the empty group (named "").
pub fn group<'a>(def: &ViewDef, records: &'a [Record]) -> Vec<(String, Vec<&'a Record>)> {
    let key = def.group_by.as_deref().unwrap_or("status");
    let mut groups: Vec<(String, Vec<&Record>)> =
        def.groups.iter().map(|g| (g.clone(), Vec::new())).collect();
    for r in records {
        let v = r.get(key).to_owned();
        match groups.iter_mut().find(|(g, _)| *g == v) {
            Some((_, list)) => list.push(r),
            None => groups.push((v, vec![r])),
        }
    }
    if let Some(i) = groups.iter().position(|(g, _)| g.is_empty()) {
        let empty = groups.remove(i);
        groups.push(empty);
    }
    groups
}

/// One summary per column: the sum when every filled cell is a number,
/// otherwise how many cells are filled.
pub fn totals(columns: &[String], records: &[Record]) -> Vec<Total> {
    columns
        .iter()
        .map(|c| {
            let filled: Vec<&str> = records
                .iter()
                .map(|r| r.get(c))
                .filter(|v| !v.is_empty())
                .collect();
            let nums: Option<Vec<f64>> = filled
                .iter()
                .map(|v| v.parse::<f64>().ok().filter(|n| n.is_finite()))
                .collect();
            match nums {
                Some(n) if !n.is_empty() => Total::Sum(n.iter().sum()),
                _ => Total::Filled(filled.len()),
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Total {
    Sum(f64),
    Filled(usize),
}

fn matches(r: &Record, f: &Filter) -> bool {
    let v = r.get(&f.key);
    let lower = |s: &str| crate::text::fold(s);
    match f.op {
        Op::Is => lower(v) == lower(&f.value) || v.split(", ").any(|x| lower(x) == lower(&f.value)),
        Op::IsNot => {
            !(lower(v) == lower(&f.value) || v.split(", ").any(|x| lower(x) == lower(&f.value)))
        }
        Op::Contains => lower(v).contains(&lower(&f.value)),
        Op::Empty => v.is_empty(),
        Op::NotEmpty => !v.is_empty(),
        Op::Before => !v.is_empty() && compare(v, &f.value).is_lt(),
        Op::After => !v.is_empty() && compare(v, &f.value).is_gt(),
    }
}

/// Numbers as numbers, empty last, otherwise text without accents.
fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, false) => return std::cmp::Ordering::Greater,
        (false, true) => return std::cmp::Ordering::Less,
        _ => {}
    }
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => x.total_cmp(&y),
        _ => crate::text::fold(a)
            .cmp(&crate::text::fold(b))
            .then(a.cmp(b)),
    }
}

/// The views a new vault starts with.
pub fn starter_views() -> Vec<(&'static str, ViewDef)> {
    let base = ViewDef {
        version: VERSION,
        folder: Some("Projects".into()),
        ..ViewDef::default()
    };
    vec![
        (
            "Projects - Bảng",
            ViewDef {
                name: "Dự án · Bảng".into(),
                layout: Layout::Table,
                columns: vec!["status".into(), "due".into(), "tags".into()],
                sort: vec![Sort {
                    key: "due".into(),
                    desc: false,
                }],
                ..base.clone()
            },
        ),
        (
            "Projects - Kanban",
            ViewDef {
                name: "Dự án · Kanban".into(),
                layout: Layout::Kanban,
                group_by: Some("status".into()),
                groups: vec!["todo".into(), "doing".into(), "done".into()],
                ..base.clone()
            },
        ),
        (
            "Projects - Lịch",
            ViewDef {
                name: "Dự án · Lịch".into(),
                layout: Layout::Calendar,
                date_field: Some("due".into()),
                ..base
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::md::Value;

    #[test]
    fn one_file_three_views_and_a_drag_edits_one_field() {
        let dir = std::env::temp_dir().join(format!(
            "corvi-views-{}-{}",
            std::process::id(),
            crate::vault::now_ms()
        ));
        let v = Vault::open(&dir).unwrap();
        v.save(
            "Projects/a.md",
            "---\nstatus: doing\ndue: 2027-01-12\nowner: An\n---\n# A\n",
            None,
        )
        .unwrap();
        v.save(
            "Projects/b.md",
            "---\nstatus: todo\ndue: 2027-01-03\n---\n# B\n",
            None,
        )
        .unwrap();
        v.save("Projects/c.md", "# C no props\n", None).unwrap();
        v.save("Other/d.md", "---\nstatus: doing\n---\n", None)
            .unwrap();
        for (file, def) in starter_views() {
            save(&v, file, &def).unwrap();
        }
        let views = load(&v);
        assert_eq!(views.len(), 3);
        let mut idx = Index::open_in_memory().unwrap();
        idx.sync(&v, |_, _| {}).unwrap();

        let table = views
            .iter()
            .find(|(f, _)| f.contains("Bảng"))
            .unwrap()
            .1
            .clone()
            .unwrap();
        let rows = records(&idx, &table).unwrap();
        let titles: Vec<_> = rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, ["B", "A", "C no props"]);

        let kanban = views
            .iter()
            .find(|(f, _)| f.contains("Kanban"))
            .unwrap()
            .1
            .clone()
            .unwrap();
        let rows = records(&idx, &kanban).unwrap();
        let groups = group(&kanban, &rows);
        let shape: Vec<_> = groups.iter().map(|(g, l)| (g.as_str(), l.len())).collect();
        assert_eq!(shape, [("todo", 1), ("doing", 1), ("done", 0), ("", 1)]);

        // Drag B to doing: only `status` changes.
        let before = v.read("Projects/b.md").unwrap();
        v.set_property(
            "Projects/b.md",
            "status",
            &Value::Text("doing".into()),
            before.rev,
        )
        .unwrap();
        assert_eq!(
            v.read("Projects/b.md").unwrap().text,
            before.text.replace("todo", "doing")
        );
        idx.update(&v, "Projects/b.md").unwrap();
        let rows = records(&idx, &kanban).unwrap();
        assert_eq!(group(&kanban, &rows)[1].1.len(), 2);

        let filtered = ViewDef {
            filters: vec![Filter {
                key: "due".into(),
                op: Op::Before,
                value: "2027-01-10".into(),
                group: 0,
            }],
            ..table
        };
        assert_eq!(records(&idx, &filtered).unwrap().len(), 1);
    }

    #[test]
    fn a_view_reads_as_a_markdown_table() {
        let def = ViewDef {
            columns: vec!["title".into(), "s".into()],
            ..Default::default()
        };
        let r = |p: &str, t: &str, s: &str| Record {
            path: p.into(),
            title: t.into(),
            props: [("s".to_string(), ("text".to_string(), s.to_string()))].into(),
        };
        let md = as_markdown(
            &def,
            &[r("P/a.md", "A", "x|y"), r("b.md", "B", "")],
            1,
            "Tên",
            &|n| format!("… và {n} note nữa."),
        );
        assert_eq!(
            md,
            "| Tên | s |\n|---|---|\n| [[P/a|A]] | x\\|y |\n\n… và 1 note nữa.\n"
        );
    }

    #[test]
    fn filter_groups_or_together() {
        let rec = |s: &str, p: &str| Record {
            path: String::new(),
            title: String::new(),
            props: [("s", s), ("p", p)]
                .iter()
                .map(|(k, v)| (k.to_string(), ("text".into(), v.to_string())))
                .collect(),
        };
        let f = |key: &str, value: &str, group| Filter {
            key: key.into(),
            op: Op::Is,
            value: value.into(),
            group,
        };
        // (s = todo AND p = high) OR s = doing
        let fs = [f("s", "todo", 0), f("p", "high", 0), f("s", "doing", 1)];
        assert!(passes(&rec("todo", "high"), &fs));
        assert!(!passes(&rec("todo", "low"), &fs));
        assert!(passes(&rec("doing", "low"), &fs));
        assert!(passes(&rec("x", "y"), &[]));
        let json = serde_json::to_string(&fs[0]).unwrap();
        assert!(
            !json.contains("group"),
            "group 0 is left out of the file: {json}"
        );
    }

    #[test]
    fn totals_sum_numbers_and_count_the_rest() {
        let rec = |p: &[(&str, &str)]| Record {
            path: String::new(),
            title: String::new(),
            props: p
                .iter()
                .map(|(k, v)| (k.to_string(), ("text".into(), v.to_string())))
                .collect(),
        };
        let rows = [
            rec(&[("h", "2"), ("s", "todo")]),
            rec(&[("h", "1.5")]),
            rec(&[("s", "x"), ("h", "")]),
        ];
        let cols = ["h".to_string(), "s".into(), "none".into()];
        assert_eq!(
            totals(&cols, &rows),
            [Total::Sum(3.5), Total::Filled(2), Total::Filled(0)]
        );
    }

    #[test]
    fn a_view_keeps_its_own_config() {
        let dir = std::env::temp_dir().join(format!(
            "corvi-views-cfg-{}-{}",
            std::process::id(),
            crate::vault::now_ms()
        ));
        let v = Vault::open(&dir).unwrap();
        let mut def = starter_views().remove(0).1;
        def.filters.push(Filter {
            key: "status".into(),
            op: Op::Is,
            value: "doing".into(),
            group: 0,
        });
        def.sort = vec![
            Sort {
                key: "due".into(),
                desc: true,
            },
            Sort {
                key: "title".into(),
                desc: false,
            },
        ];
        def.widths.insert("due".into(), 180.0);
        def.limits.insert("doing".into(), 3);
        def.span = Span::Week;
        def.cover = Some("cover".into());
        save(&v, "x", &def).unwrap();
        let back = load(&v).remove(0).1.unwrap();
        assert_eq!(back, def);
        assert_eq!(
            (back.width("due"), back.width("status"), back.width("title")),
            (180.0, DEFAULT_WIDTH, 260.0)
        );
        assert_eq!(
            back.new_record_props("2026-12-24"),
            [("status".to_string(), "doing".to_string())]
        );
        // An old file without the new keys still reads.
        let old: ViewDef = serde_json::from_str(r#"{"version":1,"name":"a"}"#).unwrap();
        assert_eq!(old.span, Span::Month);
    }

    #[test]
    fn a_notes_own_views_are_made_once_and_place_new_records() {
        let dir = std::env::temp_dir().join(format!("corvi-ensure-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let v = Vault::open(&dir).unwrap();
        let make = |folder: &str, layout| ensure(&v, folder, "Nhà #1 [mới]", layout, "X").unwrap();
        let board = make("Nhà", Layout::Kanban);
        assert_eq!(board, "Nhà 1 mới · X");
        assert_eq!(make("Nhà", Layout::Kanban), board);
        // Another layout or folder under a taken name gets a name of its own.
        assert_eq!(make("Nhà", Layout::Calendar), "Nhà 1 mới · X 2");
        assert_eq!(make("Khác/Nhà", Layout::Kanban), "Nhà 1 mới · X 3");
        let saved = load(&v);
        assert_eq!(saved.len(), 3);
        let props = |name: &str| {
            let d = saved.iter().filter_map(|(_, d)| d.as_ref().ok());
            let d = d.into_iter().find(|d| d.name == name).unwrap();
            d.new_record_props("2026-12-24")
        };
        let pair = |k: &str, v: &str| vec![(k.to_owned(), v.to_owned())];
        assert_eq!(props(&board), pair("status", "todo"));
        assert_eq!(props("Nhà 1 mới · X 2"), pair("due", "2026-12-24"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
