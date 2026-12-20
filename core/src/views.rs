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
                    .and_then(|d| if d.version > VERSION { Err(format!("view version {} is newer than this app", d.version)) } else { Ok(d) });
                (name, def)
            })
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn save(vault: &Vault, file: &str, def: &ViewDef) -> std::io::Result<()> {
    if vault.read_only() {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "read-only vault"));
    }
    let dir = vault.root().join(crate::vault::META).join("views");
    std::fs::create_dir_all(&dir)?;
    let file = crate::vault::sanitize_name(file.trim_end_matches(".json"));
    crate::vault::write_atomic(&dir.join(format!("{file}.json")), serde_json::to_string_pretty(def)?.as_bytes())
}

/// The view's rows: filtered and sorted.
pub fn records(index: &Index, def: &ViewDef) -> rusqlite::Result<Vec<Record>> {
    let rows = index.records(def.folder.as_deref().map(|f| f.trim_matches('/')), def.tag.as_deref())?;
    let mut out: Vec<Record> = rows
        .into_iter()
        .map(|(path, title, props)| Record {
            path,
            title,
            props: props.into_iter().map(|(k, kind, v)| (k, (kind, v))).collect(),
        })
        .filter(|r| def.filters.iter().all(|f| matches(r, f)))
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
    let mut groups: Vec<(String, Vec<&Record>)> = def.groups.iter().map(|g| (g.clone(), Vec::new())).collect();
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

fn matches(r: &Record, f: &Filter) -> bool {
    let v = r.get(&f.key);
    let lower = |s: &str| crate::text::fold(s);
    match f.op {
        Op::Is => lower(v) == lower(&f.value) || v.split(", ").any(|x| lower(x) == lower(&f.value)),
        Op::IsNot => !(lower(v) == lower(&f.value) || v.split(", ").any(|x| lower(x) == lower(&f.value))),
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
        _ => crate::text::fold(a).cmp(&crate::text::fold(b)).then(a.cmp(b)),
    }
}

/// The views a new vault starts with.
pub fn starter_views() -> Vec<(&'static str, ViewDef)> {
    let base = ViewDef { version: VERSION, folder: Some("Projects".into()), ..ViewDef::default() };
    vec![
        (
            "Projects - Bảng",
            ViewDef {
                name: "Dự án · Bảng".into(),
                layout: Layout::Table,
                columns: vec!["status".into(), "due".into(), "tags".into()],
                sort: vec![Sort { key: "due".into(), desc: false }],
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
            ViewDef { name: "Dự án · Lịch".into(), layout: Layout::Calendar, date_field: Some("due".into()), ..base },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::md::Value;

    #[test]
    fn one_file_three_views_and_a_drag_edits_one_field() {
        let dir = std::env::temp_dir().join(format!("corvi-views-{}-{}", std::process::id(), crate::vault::now_ms()));
        let v = Vault::open(&dir).unwrap();
        v.save("Projects/a.md", "---\nstatus: doing\ndue: 2027-01-12\nowner: An\n---\n# A\n", None).unwrap();
        v.save("Projects/b.md", "---\nstatus: todo\ndue: 2027-01-03\n---\n# B\n", None).unwrap();
        v.save("Projects/c.md", "# C no props\n", None).unwrap();
        v.save("Other/d.md", "---\nstatus: doing\n---\n", None).unwrap();
        for (file, def) in starter_views() {
            save(&v, file, &def).unwrap();
        }
        let views = load(&v);
        assert_eq!(views.len(), 3);
        let mut idx = Index::open_in_memory().unwrap();
        idx.sync(&v, |_, _| {}).unwrap();

        let table = views.iter().find(|(f, _)| f.contains("Bảng")).unwrap().1.clone().unwrap();
        let rows = records(&idx, &table).unwrap();
        let titles: Vec<_> = rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, ["B", "A", "C no props"]);

        let kanban = views.iter().find(|(f, _)| f.contains("Kanban")).unwrap().1.clone().unwrap();
        let rows = records(&idx, &kanban).unwrap();
        let groups = group(&kanban, &rows);
        let shape: Vec<_> = groups.iter().map(|(g, l)| (g.as_str(), l.len())).collect();
        assert_eq!(shape, [("todo", 1), ("doing", 1), ("done", 0), ("", 1)]);

        // Drag B to doing: only `status` changes.
        let before = v.read("Projects/b.md").unwrap();
        v.set_property("Projects/b.md", "status", &Value::Text("doing".into()), before.rev).unwrap();
        assert_eq!(v.read("Projects/b.md").unwrap().text, before.text.replace("todo", "doing"));
        idx.update(&v, "Projects/b.md").unwrap();
        let rows = records(&idx, &kanban).unwrap();
        assert_eq!(group(&kanban, &rows)[1].1.len(), 2);

        let filtered = ViewDef {
            filters: vec![Filter { key: "due".into(), op: Op::Before, value: "2027-01-10".into() }],
            ..table
        };
        assert_eq!(records(&idx, &filtered).unwrap().len(), 1);
    }
}
