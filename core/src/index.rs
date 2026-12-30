//! The index: SQLite with FTS5 over folded text, plus links, tags, tasks and
//! properties. It is a cache: delete it and `sync` rebuilds it from the files.

use std::{collections::HashMap, ops::Range, path::Path};

use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    md,
    text::{fold, fold_with_map, nfc, words},
    vault::{Vault, moved_path},
};

const SCHEMA_VERSION: i64 = 6; // 6: a given `title`, and unnamed notes' first line

pub type Result<T> = rusqlite::Result<T>;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NoteRow {
    pub path: String,
    pub title: String,
    /// The frontmatter's `icon` (an emoji or a short text), in [`Index::notes`].
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub title: String,
    pub snippet: String,
    /// Byte ranges in `snippet` to highlight.
    pub marks: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkRow {
    pub src: String,
    pub src_title: String,
    pub line: usize,
    pub context: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Resolved {
    One(String),
    Ambiguous(Vec<String>),
    Missing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskRow {
    pub path: String,
    pub title: String,
    pub line: usize,
    pub done: bool,
    pub text: String,
    pub due: Option<String>,
    pub priority: Option<u8>,
    pub remind: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncStats {
    pub scanned: usize,
    pub updated: usize,
    pub removed: usize,
    pub unreadable: Vec<String>,
    /// Changed notes left for the next call ([`Index::sync_some`]).
    pub remaining: usize,
}

pub struct Index {
    db: Connection,
}

/// Notes with their distance from the first, and edges between them as
/// indexes into that list ([`Index::local_graph`]).
pub type Graph = (Vec<(String, usize)>, Vec<(usize, usize)>);

fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".md").unwrap_or(file)
}

fn path_key(path: &str) -> String {
    fold(path.strip_suffix(".md").unwrap_or(path))
}

/// Joins a relative link onto the folder of `from`, resolving `.` and `..`.
fn join_rel(from: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = from
        .rsplit_once('/')
        .map_or(vec![], |(d, _)| d.split('/').collect());
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

impl Index {
    pub fn open(path: &Path) -> Result<Index> {
        if let Some(p) = path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let db = Connection::open(path)?;
        Self::init(db)
    }

    pub fn open_in_memory() -> Result<Index> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(db: Connection) -> Result<Index> {
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            // A cache: an old layout is dropped and rebuilt by the next sync.
            db.execute_batch(
                "DROP TABLE IF EXISTS notes; DROP TABLE IF EXISTS fts; DROP TABLE IF EXISTS links;
                 DROP TABLE IF EXISTS tags; DROP TABLE IF EXISTS tasks; DROP TABLE IF EXISTS properties;
                 DROP TABLE IF EXISTS aliases;",
            )?;
        }
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS notes(
                id INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL, note_id TEXT, title TEXT NOT NULL,
                stem_key TEXT NOT NULL, path_key TEXT NOT NULL, title_key TEXT NOT NULL,
                mtime_ns INTEGER NOT NULL, len INTEGER NOT NULL, yaml_error TEXT);
             CREATE INDEX IF NOT EXISTS notes_stem ON notes(stem_key);
             CREATE INDEX IF NOT EXISTS notes_pathkey ON notes(path_key);
             CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(title, body, tokenize = 'unicode61');
             CREATE TABLE IF NOT EXISTS links(src INTEGER NOT NULL, raw_target TEXT NOT NULL, target_key TEXT NOT NULL,
                rel_key TEXT, anchor TEXT, embed INTEGER NOT NULL, line INTEGER NOT NULL, context TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS links_src ON links(src);
             CREATE INDEX IF NOT EXISTS links_target ON links(target_key);
             CREATE INDEX IF NOT EXISTS links_rel ON links(rel_key);
             CREATE TABLE IF NOT EXISTS aliases(note INTEGER NOT NULL, key TEXT NOT NULL, alias TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS aliases_key ON aliases(key);
             CREATE TABLE IF NOT EXISTS tags(note INTEGER NOT NULL, tag TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS tags_note ON tags(note);
             CREATE INDEX IF NOT EXISTS tags_tag ON tags(tag);
             CREATE TABLE IF NOT EXISTS tasks(note INTEGER NOT NULL, line INTEGER NOT NULL, done INTEGER NOT NULL,
                text TEXT NOT NULL, due TEXT, priority INTEGER, remind TEXT);
             CREATE INDEX IF NOT EXISTS tasks_note ON tasks(note);
             CREATE TABLE IF NOT EXISTS properties(note INTEGER NOT NULL, key TEXT NOT NULL, kind TEXT NOT NULL,
                value TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS properties_note ON properties(note);",
        )?;
        db.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Index { db })
    }

    /// Brings the index in line with the files: new and changed notes are
    /// read (`progress(done, total)` between batches), removed ones dropped.
    pub fn sync(&mut self, vault: &Vault, progress: impl FnMut(usize, usize)) -> Result<SyncStats> {
        self.sync_some(vault, usize::MAX, progress)
    }

    /// [`Index::sync`] of at most `limit` changed notes (and every removal):
    /// callers that share the index release it between calls, so a save
    /// never waits for a whole vault to be indexed. Call again while
    /// `remaining > 0`.
    pub fn sync_some(
        &mut self,
        vault: &Vault,
        limit: usize,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<SyncStats> {
        let files = vault.list();
        let known: HashMap<String, (i64, i64)> = {
            let mut st = self.db.prepare("SELECT path, mtime_ns, len FROM notes")?;
            st.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))?
                .collect::<Result<_>>()?
        };
        let mut stats = SyncStats {
            scanned: files.len(),
            ..SyncStats::default()
        };
        let changed: Vec<_> = files
            .iter()
            .filter(|f| known.get(&f.path) != Some(&(f.mtime_ns, f.len as i64)))
            .collect();
        let present: std::collections::HashSet<&str> =
            files.iter().map(|f| f.path.as_str()).collect();
        let gone: Vec<&String> = known
            .keys()
            .filter(|p| !present.contains(p.as_str()))
            .collect();
        stats.remaining = changed.len().saturating_sub(limit);
        let changed = &changed[..changed.len().min(limit)];
        let total = changed.len();
        for chunk in changed.chunks(500) {
            // Read and parse outside the transaction; write in one.
            let parsed: Vec<_> = chunk
                .iter()
                .map(|f| (f, vault.read(&f.path).map(|d| d.text)))
                .collect();
            let tx = self.db.transaction()?;
            for (f, text) in parsed {
                match text {
                    Ok(text) => {
                        put(&tx, &f.path, &text, f.mtime_ns, f.len as i64)?;
                        stats.updated += 1;
                    }
                    Err(_) => stats.unreadable.push(f.path.clone()),
                }
            }
            tx.commit()?;
            progress(stats.updated, total);
        }
        let tx = self.db.transaction()?;
        for p in gone {
            delete(&tx, p)?;
            stats.removed += 1;
        }
        tx.commit()?;
        Ok(stats)
    }

    /// Re-reads one note after a save.
    pub fn update(&mut self, vault: &Vault, rel: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        match (vault.read(rel), std::fs::metadata(vault.root().join(rel))) {
            (Ok(doc), Ok(meta)) => {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos() as i64);
                put(&tx, rel, &doc.text, mtime, meta.len() as i64)?
            }
            _ => delete(&tx, rel)?,
        }
        tx.commit()
    }

    pub fn remove(&mut self, rel: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        delete(&tx, rel)?;
        tx.commit()
    }

    pub fn count(&self) -> Result<usize> {
        self.db
            .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
    }

    /// All notes by path.
    pub fn notes(&self) -> Result<Vec<NoteRow>> {
        let mut st = self
            .db
            .prepare_cached(
                "SELECT path, title, (SELECT value FROM properties p WHERE p.note = notes.id AND p.key = 'icon' LIMIT 1)
                 FROM notes ORDER BY path",
            )?;
        st.query_map([], |r| {
            Ok(NoteRow {
                path: r.get(0)?,
                title: r.get(1)?,
                icon: r
                    .get::<_, Option<String>>(2)?
                    .filter(|i| !i.trim().is_empty()),
            })
        })?
        .collect()
    }

    pub fn title(&self, rel: &str) -> Option<String> {
        self.db
            .query_row("SELECT title FROM notes WHERE path = ?", [rel], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn yaml_error(&self, rel: &str) -> Option<String> {
        self.db
            .query_row("SELECT yaml_error FROM notes WHERE path = ?", [rel], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten()
            .flatten()
    }

    /// Quick switcher: notes whose title or path contains the folded query,
    /// exact title first, then title prefix, then shorter paths.
    pub fn switch(&self, query: &str, limit: usize) -> Result<Vec<NoteRow>> {
        let q = fold(query.trim());
        if q.is_empty() {
            let mut st = self
                .db
                .prepare_cached("SELECT path, title FROM notes ORDER BY mtime_ns DESC LIMIT ?")?;
            return st
                .query_map([limit as i64], |r| {
                    Ok(NoteRow {
                        path: r.get(0)?,
                        title: r.get(1)?,
                        icon: None,
                    })
                })?
                .collect();
        }
        let like = format!("%{}%", q.replace('%', "\\%").replace('_', "\\_"));
        let mut st = self.db.prepare_cached(
            "SELECT path, title FROM notes WHERE title_key LIKE ?1 ESCAPE '\\' OR path_key LIKE ?1 ESCAPE '\\'
             ORDER BY (title_key = ?2) DESC, (title_key LIKE ?3 ESCAPE '\\') DESC, (stem_key = ?2) DESC,
                      length(path), path LIMIT ?4",
        )?;
        let prefix = format!("{}%", q.replace('%', "\\%").replace('_', "\\_"));
        st.query_map(params![like, q, prefix, limit as i64], |r| {
            Ok(NoteRow {
                path: r.get(0)?,
                title: r.get(1)?,
                icon: None,
            })
        })?
        .collect()
    }

    /// Full-text search. Plain words must all match (as prefixes), accents
    /// optional. Also: `"a phrase"`, `-word`, `a OR b`, `path:Folder`,
    /// `tag:name`, `title:word`. Matches that keep the query's accents rank first.
    pub fn search(&self, vault: &Vault, query: &str, limit: usize) -> Result<Vec<Hit>> {
        self.search_until(vault, query, limit, &|| false)
    }

    /// [`Index::search`], also with `/regex/` (case aside; read literally
    /// when it does not compile) and `task:word` (notes with a task holding
    /// the word, the task as snippet). Stops early, with what it found,
    /// once `cancelled()` (a newer query was typed).
    pub fn search_until(
        &self,
        vault: &Vault,
        query: &str,
        limit: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<Hit>> {
        let q = parse_query(query);
        let re = q.regex.as_ref().map(|r| {
            regex::RegexBuilder::new(r)
                .case_insensitive(true)
                .build()
                .unwrap_or_else(|_| {
                    regex::RegexBuilder::new(&regex::escape(r))
                        .case_insensitive(true)
                        .build()
                        .unwrap()
                })
        });
        let mut sql = String::from("SELECT n.path, n.title FROM notes n");
        let mut args: Vec<String> = Vec::new();
        let mut clauses = Vec::new();
        if let Some(fts) = &q.fts {
            sql.push_str(" JOIN fts ON fts.rowid = n.id");
            clauses.push("fts MATCH ?".to_owned());
            args.push(fts.clone());
        }
        for p in &q.paths {
            clauses.push("n.path_key LIKE ? ESCAPE '\\'".into());
            args.push(format!("{}%", p.replace('%', "\\%").replace('_', "\\_")));
        }
        for t in &q.tags {
            clauses.push("EXISTS (SELECT 1 FROM tags t WHERE t.note = n.id AND (lower(t.tag) = ? OR lower(t.tag) LIKE ?))".into());
            args.push(t.clone());
            args.push(format!("{t}/%"));
        }
        if !q.tasks.is_empty() {
            clauses.push("EXISTS (SELECT 1 FROM tasks k WHERE k.note = n.id)".into());
        }
        if clauses.is_empty() && re.is_none() {
            return Ok(Vec::new());
        }
        if clauses.is_empty() {
            clauses.push("1".into());
        }
        sql.push_str(" WHERE ");
        sql.push_str(&clauses.join(" AND "));
        // A regex or task filter reads every candidate, so none is cut here.
        let cap = if re.is_some() || !q.tasks.is_empty() {
            ""
        } else {
            " LIMIT 100"
        };
        sql.push_str(if q.fts.is_some() {
            " ORDER BY bm25(fts, 8.0, 1.0)"
        } else {
            " ORDER BY n.path"
        });
        sql.push_str(cap);
        let mut st = self.db.prepare(&sql)?;
        let rows: Vec<(String, String)> = st
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<Result<_>>()?;

        let accented = query.to_lowercase();
        let accent_words: Vec<&str> = accented
            .split_whitespace()
            .filter(|w| !w.contains(':') && !w.starts_with('-') && fold(w) != *w)
            .collect();
        let mut task_text = self.db.prepare_cached(
            "SELECT k.text FROM tasks k JOIN notes n ON n.id = k.note WHERE n.path = ? ORDER BY k.line",
        )?;
        let mut hits: Vec<(i32, usize, Hit)> = Vec::new();
        for (rank, (path, title)) in rows.into_iter().enumerate() {
            if cancelled() || hits.len() >= limit && (re.is_some() || !q.tasks.is_empty()) {
                break;
            }
            let body = vault.read(&path).map(|d| d.text).unwrap_or_default();
            let special = if let Some(re) = &re {
                let Some(m) = re.find(&body) else { continue };
                Some(around(&body, m.range()))
            } else {
                None
            };
            let special = if q.tasks.is_empty() {
                special
            } else {
                let texts: Vec<String> = task_text
                    .query_map([&path], |r| r.get(0))?
                    .collect::<Result<_>>()?;
                let Some(t) = texts.into_iter().find(|t| {
                    let f = fold(t);
                    q.tasks.iter().all(|w| f.contains(w.as_str()))
                }) else {
                    continue;
                };
                Some(snippet(&t, &q.tasks))
            };
            hits.push({
                let lower_title = title.to_lowercase();
                let mut bonus = 0;
                if !accent_words.is_empty() {
                    let lower = body.to_lowercase();
                    bonus += accent_words
                        .iter()
                        .filter(|w| lower.contains(*w) || lower_title.contains(*w))
                        .count() as i32
                        * 2;
                }
                if fold(&title) == fold(&q.terms.join(" ")) {
                    bonus += 10;
                }
                let (snippet, marks) = special.unwrap_or_else(|| snippet(&body, &q.terms));
                (
                    bonus,
                    rank,
                    Hit {
                        path,
                        title,
                        snippet,
                        marks,
                    },
                )
            });
        }
        hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        Ok(hits.into_iter().take(limit).map(|h| h.2).collect())
    }

    /// Where a link from `from` to `target` goes. Same name in two folders is
    /// ambiguous, never guessed.
    pub fn resolve(&self, from: &str, target: &str) -> Result<Resolved> {
        let target = nfc(target.trim());
        let target = target.strip_suffix(".md").unwrap_or(&target);
        if target.is_empty() {
            return Ok(Resolved::One(from.to_owned()));
        }
        let paths = |sql: &str, key: &str| -> Result<Vec<String>> {
            let mut st = self.db.prepare_cached(sql)?;
            st.query_map([key], |r| r.get(0))?.collect()
        };
        if target.contains('/') {
            if let Some(rel) = join_rel(from, target) {
                let found = paths("SELECT path FROM notes WHERE path_key = ?", &fold(&rel))?;
                if found.len() == 1 {
                    return Ok(Resolved::One(found[0].clone()));
                }
            }
            let found = paths("SELECT path FROM notes WHERE path_key = ?", &fold(target))?;
            return Ok(match found.len() {
                0 => Resolved::Missing,
                1 => Resolved::One(found[0].clone()),
                _ => Resolved::Ambiguous(found),
            });
        }
        let key = fold(target);
        let found = paths(
            "SELECT path FROM notes WHERE stem_key = ? ORDER BY path",
            &key,
        )?;
        Ok(match found.len() {
            1 => Resolved::One(found[0].clone()),
            0 => {
                let found = paths(
                    "SELECT DISTINCT n.path FROM aliases a JOIN notes n ON n.id = a.note WHERE a.key = ?",
                    &key,
                )?;
                match found.len() {
                    0 => Resolved::Missing,
                    1 => Resolved::One(found[0].clone()),
                    _ => Resolved::Ambiguous(found),
                }
            }
            _ => Resolved::Ambiguous(found),
        })
    }

    /// Lines in other notes that name `rel` (its title, file name or an
    /// alias, accents aside, as whole words) without linking to it.
    pub fn unlinked_mentions(
        &self,
        vault: &Vault,
        rel: &str,
        limit: usize,
    ) -> Result<Vec<LinkRow>> {
        let names = self.mention_names(rel)?;
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let linked: Vec<String> = self.backlinks(rel)?.into_iter().map(|b| b.src).collect();
        let fts = names
            .iter()
            .map(|n| format!("\"{}\"", words(n).collect::<Vec<_>>().join(" ")))
            .collect::<Vec<_>>()
            .join(" OR ");
        let mut st = self.db.prepare_cached(
            "SELECT n.path, n.title FROM fts JOIN notes n ON n.id = fts.rowid WHERE fts MATCH ? ORDER BY n.path LIMIT 200",
        )?;
        let rows: Vec<(String, String)> = st
            .query_map([fts], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        let mut out = Vec::new();
        for (path, title) in rows {
            if path == rel || linked.contains(&path) {
                continue;
            }
            let body = vault.read(&path).map(|d| d.text).unwrap_or_default();
            let skip = crate::md::split_frontmatter(&body).0.lines().count();
            if let Some((i, line)) = body
                .lines()
                .enumerate()
                .skip(skip)
                .find(|(_, l)| mention_in(l, &names).is_some())
            {
                out.push(LinkRow {
                    src: path.clone(),
                    src_title: title.clone(),
                    line: i + 1,
                    context: line.trim().to_owned(),
                });
            }
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// Turns the mention of `rel` on line `line` (1-based) of `src` into a
    /// link: `[[Name]]`, or `[[Name|text as written]]`.
    pub fn link_mention(
        &mut self,
        vault: &Vault,
        src: &str,
        line: usize,
        rel: &str,
    ) -> std::result::Result<(), String> {
        let names = self.mention_names(rel).map_err(|e| e.to_string())?;
        let doc = vault.read(src).map_err(|e| e.to_string())?;
        let mut lines: Vec<String> = doc.text.split('\n').map(str::to_owned).collect();
        let l = lines
            .get_mut(line.wrapping_sub(1))
            .ok_or("dòng không còn")?;
        let r = mention_in(l, &names).ok_or("chỗ nhắc đến đã đổi")?;
        let name = stem(rel);
        let written = &l[r.clone()];
        let link = if fold(written) == fold(name) {
            format!("[[{written}]]")
        } else {
            format!("[[{name}|{written}]]")
        };
        l.replace_range(r, &link);
        vault
            .save(src, &lines.join("\n"), Some(doc.rev))
            .map_err(|e| e.to_string())?;
        self.update(vault, src).map_err(|e| e.to_string())
    }

    /// The folded names a note goes by: file name, title, aliases (3+ chars).
    fn mention_names(&self, rel: &str) -> Result<Vec<String>> {
        let mut names: Vec<String> = vec![fold(stem(rel))];
        if let Some(t) = self.title(rel) {
            names.push(fold(&t));
        }
        let mut st = self.db.prepare_cached(
            "SELECT a.key FROM aliases a JOIN notes n ON n.id = a.note WHERE n.path = ?",
        )?;
        names.extend(
            st.query_map([rel], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>>>()?,
        );
        names.retain(|n| n.chars().count() >= 3);
        // Longest first, so "dự án lớn" wins over "dự án".
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        names.dedup();
        Ok(names)
    }

    /// Notes linking to `rel` (links that resolve to it, and only to it).
    pub fn backlinks(&self, rel: &str) -> Result<Vec<LinkRow>> {
        let pk = path_key(rel);
        let sk = fold(stem(rel));
        let mut st = self.db.prepare_cached(
            "SELECT s.path, s.title, l.line, l.context, l.raw_target FROM links l JOIN notes s ON s.id = l.src
             WHERE l.target_key IN (?1, ?2) OR l.rel_key = ?1
                OR l.target_key IN (SELECT a.key FROM aliases a JOIN notes n ON n.id = a.note WHERE n.path = ?3)
             ORDER BY s.path, l.line",
        )?;
        let rows: Vec<(LinkRow, String)> = st
            .query_map(params![pk, sk, rel], |r| {
                Ok((
                    LinkRow {
                        src: r.get(0)?,
                        src_title: r.get(1)?,
                        line: r.get::<_, i64>(2)? as usize,
                        context: r.get(3)?,
                    },
                    r.get(4)?,
                ))
            })?
            .collect::<Result<_>>()?;
        let mut out = Vec::new();
        for (row, target) in rows {
            if self.resolve(&row.src, &target)? == Resolved::One(rel.to_owned()) && row.src != rel {
                out.push(row);
            }
        }
        Ok(out)
    }

    /// Links out of `rel`: (target as written, line, where it goes).
    pub fn outgoing(&self, rel: &str) -> Result<Vec<(String, usize, Resolved)>> {
        let mut st = self.db.prepare_cached(
            "SELECT l.raw_target, l.line FROM links l JOIN notes s ON s.id = l.src WHERE s.path = ? ORDER BY l.line",
        )?;
        let rows: Vec<(String, i64)> = st
            .query_map([rel], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        rows.into_iter()
            .map(|(t, line)| Ok((t.clone(), line as usize, self.resolve(rel, &t)?)))
            .collect()
    }

    /// Every link that resolves to nothing or to several notes: (from, target, line).
    pub fn unresolved(&self) -> Result<Vec<(String, String, usize, Resolved)>> {
        let mut st = self.db.prepare(
            "SELECT s.path, l.raw_target, l.line FROM links l JOIN notes s ON s.id = l.src ORDER BY s.path, l.line",
        )?;
        let rows: Vec<(String, String, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_>>()?;
        let mut out = Vec::new();
        for (src, t, line) in rows {
            // A picture or a video is a file, not a note to be made.
            if crate::md::media(&t).is_some() {
                continue;
            }
            let r = self.resolve(&src, &t)?;
            if !matches!(r, Resolved::One(_)) {
                out.push((src, t, line as usize, r));
            }
        }
        Ok(out)
    }

    pub fn link_count(&self) -> Result<usize> {
        self.db
            .query_row("SELECT COUNT(*) FROM links", [], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
    }

    /// Tags with how many notes carry them.
    pub fn tags(&self) -> Result<Vec<(String, usize)>> {
        let mut st = self.db.prepare_cached(
            "SELECT tag, COUNT(DISTINCT note) FROM tags GROUP BY tag ORDER BY lower(tag)",
        )?;
        st.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))?
            .collect()
    }

    /// Checkboxes across the vault: open ones only unless `all`.
    pub fn tasks(&self, all: bool) -> Result<Vec<TaskRow>> {
        let mut st = self.db.prepare_cached(
            "SELECT n.path, n.title, t.line, t.done, t.text, t.due, t.priority, t.remind FROM tasks t JOIN notes n ON n.id = t.note
             WHERE ?1 OR t.done = 0 ORDER BY t.due IS NULL, t.due, coalesce(t.priority, 3), n.path, t.line",
        )?;
        st.query_map([all], |r| {
            Ok(TaskRow {
                path: r.get(0)?,
                title: r.get(1)?,
                line: r.get::<_, i64>(2)? as usize,
                done: r.get(3)?,
                text: r.get(4)?,
                due: r.get(5)?,
                priority: r.get(6)?,
                remind: r.get(7)?,
            })
        })?
        .collect()
    }

    pub fn task_count(&self) -> Result<usize> {
        self.db
            .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
    }

    /// Notes under `folder` (or all) with their properties: (path, title, [(key, kind, value)]).
    pub fn records(
        &self,
        folder: Option<&str>,
        tag: Option<&str>,
    ) -> Result<Vec<(String, String, Vec<(String, String, String)>)>> {
        let mut st = self.db.prepare_cached(
            "SELECT n.id, n.path, n.title FROM notes n
             WHERE (?1 IS NULL OR n.path LIKE ?1 || '/%')
               AND (?2 IS NULL OR EXISTS (SELECT 1 FROM tags t WHERE t.note = n.id AND (t.tag = ?2 OR t.tag LIKE ?2 || '/%')))
             ORDER BY n.path",
        )?;
        let notes: Vec<(i64, String, String)> = st
            .query_map(params![folder, tag], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_>>()?;
        let mut props = self
            .db
            .prepare_cached("SELECT key, kind, value FROM properties WHERE note = ?")?;
        notes
            .into_iter()
            .map(|(id, path, title)| {
                let p = props
                    .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Result<_>>()?;
                Ok((path, title, p))
            })
            .collect()
    }

    /// Property names in use, with their most common kind and count.
    pub fn property_keys(&self) -> Result<Vec<(String, String, usize)>> {
        let mut st = self.db.prepare_cached(
            "SELECT key, kind, COUNT(*) c FROM properties GROUP BY key, kind ORDER BY key, c DESC",
        )?;
        let rows: Vec<(String, String, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_>>()?;
        let mut out: Vec<(String, String, usize)> = Vec::new();
        for (k, kind, c) in rows {
            match out.last_mut() {
                Some(last) if last.0 == k => last.2 += c as usize,
                _ => out.push((k, kind, c as usize)),
            }
        }
        Ok(out)
    }

    /// The values `key` holds across the vault, most used first, list items
    /// one by one: the choices of a select.
    pub fn property_values(&self, key: &str) -> Result<Vec<(String, usize)>> {
        let mut st = self
            .db
            .prepare_cached("SELECT kind, value FROM properties WHERE key = ? AND value <> ''")?;
        let mut counts: HashMap<String, usize> = HashMap::new();
        for row in st.query_map([key], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (kind, value) = row?;
            if kind == "list" {
                for v in value.split(", ") {
                    *counts.entry(v.to_owned()).or_default() += 1;
                }
            } else if kind != "raw" {
                *counts.entry(value).or_default() += 1;
            }
        }
        let mut out: Vec<_> = counts.into_iter().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| fold(&a.0).cmp(&fold(&b.0))));
        Ok(out)
    }

    /// Notes that set `key`, by path.
    pub fn notes_with_property(&self, key: &str) -> Result<Vec<String>> {
        let mut st = self.db.prepare_cached(
            "SELECT DISTINCT n.path FROM properties p JOIN notes n ON n.id = p.note WHERE p.key = ? ORDER BY n.path",
        )?;
        st.query_map([key], |r| r.get(0))?.collect()
    }

    /// The notes within `depth` links of `rel`, either way, at most `limit`:
    /// (nodes with their distance, edges as indexes into nodes).
    pub fn local_graph(&self, rel: &str, depth: usize, limit: usize) -> Result<Graph> {
        let mut nodes: Vec<(String, usize)> = vec![(rel.to_owned(), 0)];
        let mut edges = Vec::new();
        let mut at = 0;
        while at < nodes.len() {
            let (path, d) = nodes[at].clone();
            let mut near: Vec<String> = self
                .outgoing(&path)?
                .into_iter()
                .filter_map(|(_, _, r)| match r {
                    Resolved::One(p) => Some(p),
                    _ => None,
                })
                .collect();
            near.extend(self.backlinks(&path)?.into_iter().map(|l| l.src));
            for p in near {
                if p == path {
                    continue;
                }
                let j = match nodes.iter().position(|(n, _)| *n == p) {
                    Some(j) => j,
                    None if d < depth && nodes.len() < limit => {
                        nodes.push((p, d + 1));
                        nodes.len() - 1
                    }
                    None => continue,
                };
                let e = (at.min(j), at.max(j));
                if !edges.contains(&e) {
                    edges.push(e);
                }
            }
            at += 1;
        }
        Ok((nodes, edges))
    }

    /// The edits a rename needs in other notes: (path, new text). Links by
    /// alias and ambiguous links are left alone.
    pub fn rename_plan(
        &self,
        vault: &Vault,
        from: &str,
        to: &str,
    ) -> Result<Vec<(String, String)>> {
        let mut edits: HashMap<String, String> = HashMap::new();
        let old_stem = fold(stem(from));
        let new_stem = stem(to).to_owned();
        let new_path = to.strip_suffix(".md").unwrap_or(to).to_owned();
        // Missing for a rename; the note itself when merging into it.
        let unique_stem = self.resolve(from, &new_stem).map(|r| match r {
            Resolved::Missing => true,
            Resolved::One(p) => p == to,
            _ => false,
        })?;
        for row in self.backlinks(from)? {
            let Ok(doc) = vault.read(&row.src) else {
                continue;
            };
            let text = edits.remove(&row.src).unwrap_or(doc.text);
            let replacement = if unique_stem {
                new_stem.clone()
            } else {
                new_path.clone()
            };
            let out = rewrite_links(&text, row.line, |t| {
                let bare = t.strip_suffix(".md").unwrap_or(t);
                // Links by alias keep working after a rename: leave them.
                if !bare.contains('/') && fold(bare) != old_stem {
                    return None;
                }
                let r = self.resolve(&row.src, bare).ok();
                (r == Some(Resolved::One(from.to_owned()))).then(|| {
                    if t.contains('/') || t.ends_with(".md") {
                        format!("{new_path}.md")
                    } else {
                        replacement.clone()
                    }
                })
            });
            edits.insert(row.src.clone(), out);
        }
        let mut edits: Vec<_> = edits.into_iter().collect();
        edits.sort();
        Ok(edits)
    }
}

impl Index {
    /// Gives the folder `from` the name `name`: its notes move with it, the
    /// links and views that name it follow. Returns its new path, how many
    /// notes had links to change and how many of those could not be written.
    pub fn rename_folder(
        &mut self,
        vault: &Vault,
        from: &str,
        name: &str,
    ) -> std::result::Result<(String, usize, usize), String> {
        let edits = |to: &str| {
            self.edit_links(vault, "%/%", |src, target| {
                // By name alone a link still finds its note.
                if !target.contains('/') {
                    return None;
                }
                let Ok(Resolved::One(note)) = self.resolve(src, target) else {
                    return None;
                };
                let note = moved_path(&note, from, to)?;
                let src = moved_path(src, from, to).unwrap_or_else(|| src.to_owned());
                let bare = target.strip_suffix(".md").unwrap_or(target);
                // Still right, seen from where its own note is.
                if join_rel(&src, bare).is_some_and(|p| fold(&p) == path_key(&note)) {
                    return None;
                }
                Some(if target.ends_with(".md") {
                    note
                } else {
                    note.strip_suffix(".md").unwrap_or(&note).to_owned()
                })
            })
        };
        let to = vault.folder_path(from, name);
        let plan = edits(&to).map_err(|e| e.to_string())?;
        vault.rename_folder(from, name).map_err(|e| e.to_string())?;
        // It moved: from here on nothing stops halfway.
        let plan: Vec<_> = plan
            .into_iter()
            .map(|(p, text)| (moved_path(&p, from, &to).unwrap_or(p), text))
            .collect();
        let changed = write_all(vault, &plan);
        crate::views::follow_folder(vault, from, &to);
        let _ = self.sync(vault, |_, _| {});
        Ok((to, plan.len(), plan.len() - changed))
    }

    /// Points the `![[view:from]]` of every note at the view's new name;
    /// returns how many notes changed.
    pub fn rename_view_embeds(&mut self, vault: &Vault, from: &str, to: &str) -> Result<usize> {
        let plan = self.edit_links(vault, "view:%", |_, target| {
            let name = target.strip_prefix("view:")?;
            (fold(name.trim()) == fold(from)).then(|| format!("view:{to}"))
        })?;
        let changed = write_all(vault, &plan);
        self.sync(vault, |_, _| {})?;
        Ok(changed)
    }

    /// The notes with a link whose target is `LIKE` `like` that `map` (the
    /// note the link is in, its target) changes: (path, new text).
    fn edit_links(
        &self,
        vault: &Vault,
        like: &str,
        map: impl Fn(&str, &str) -> Option<String>,
    ) -> Result<Vec<(String, String)>> {
        let mut st = self.db.prepare(
            "SELECT DISTINCT s.path, l.line FROM links l JOIN notes s ON s.id = l.src
             WHERE l.raw_target LIKE ? ORDER BY s.path, l.line",
        )?;
        let rows: Vec<(String, i64)> = st
            .query_map([like], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        let mut out = Vec::new();
        for lines in rows.chunk_by(|a, b| a.0 == b.0) {
            let path = &lines[0].0;
            let Ok(doc) = vault.read(path) else { continue };
            let text = lines.iter().fold(doc.text.clone(), |text, (_, line)| {
                rewrite_links(&text, *line as usize, |t| map(path, t))
            });
            if text != doc.text {
                out.push((path.clone(), text));
            }
        }
        Ok(out)
    }
}

/// Writes the notes of a plan; returns how many it could.
fn write_all(vault: &Vault, plan: &[(String, String)]) -> usize {
    plan.iter()
        .filter(|(path, text)| {
            vault
                .read(path)
                .is_ok_and(|doc| vault.save(path, text, Some(doc.rev)).is_ok())
        })
        .count()
}

/// Points `[[from#heading]]` links at `to` instead (its stem, an alias
/// kept): (path, new text) for each note that changes. Markdown links
/// with anchors are left alone.
impl Index {
    pub fn anchor_plan(
        &self,
        vault: &Vault,
        from: &str,
        heading: &str,
        to: &str,
    ) -> Result<Vec<(String, String)>> {
        let want = fold(heading);
        let to_stem = stem(to).to_owned();
        let mut edits: Vec<(String, String)> = Vec::new();
        for row in self.backlinks(from)? {
            let at = edits.iter().position(|(p, _)| *p == row.src);
            let text = match at {
                Some(i) => edits.remove(i).1,
                None => match vault.read(&row.src) {
                    Ok(d) => d.text,
                    Err(_) => continue,
                },
            };
            let mut out = String::with_capacity(text.len());
            for (i, l) in text.split_inclusive('\n').enumerate() {
                if i != row.line {
                    out.push_str(l);
                    continue;
                }
                let mut rest = l;
                while let Some(w) = rest.find("[[") {
                    let Some(end) = rest[w + 2..].find("]]") else {
                        break;
                    };
                    let inner = &rest[w + 2..w + 2 + end];
                    let (target, tail) = inner.split_once('#').unwrap_or((inner, ""));
                    let (anchor, alias) = tail.split_once('|').unwrap_or((tail, ""));
                    out.push_str(&rest[..w + 2]);
                    let ours = fold(anchor.trim()) == want
                        && self.resolve(&row.src, target.trim()).ok()
                            == Some(Resolved::One(from.to_owned()));
                    if ours {
                        out.push_str(&to_stem);
                        if !alias.is_empty() {
                            out.push('|');
                            out.push_str(alias);
                        }
                    } else {
                        out.push_str(inner);
                    }
                    out.push_str("]]");
                    rest = &rest[w + 2 + end + 2..];
                }
                out.push_str(rest);
            }
            if out != text || at.is_some() {
                edits.push((row.src.clone(), out));
            }
        }
        edits.retain(|(p, t)| vault.read(p).map_or(true, |d| d.text != *t));
        edits.sort();
        Ok(edits)
    }
}

/// Rewrites link targets on one line, keeping anchors and aliases.
fn rewrite_links(text: &str, line: usize, mut map: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for (i, l) in text.split_inclusive('\n').enumerate() {
        if i != line {
            out.push_str(l);
            continue;
        }
        let mut rest = l;
        loop {
            let wiki = rest.find("[[");
            let mdl = rest.find("](");
            match (wiki, mdl) {
                (Some(w), m) if m.is_none_or(|m| w < m) => {
                    let Some(end) = rest[w + 2..].find("]]") else {
                        break;
                    };
                    let inner = &rest[w + 2..w + 2 + end];
                    let cut = inner.find(['#', '|']).unwrap_or(inner.len());
                    out.push_str(&rest[..w + 2]);
                    match map(inner[..cut].trim()) {
                        Some(new) => {
                            out.push_str(&new);
                            out.push_str(&inner[cut..]);
                        }
                        None => out.push_str(inner),
                    }
                    out.push_str("]]");
                    rest = &rest[w + 2 + end + 2..];
                }
                (_, Some(m)) => {
                    let Some(end) = rest[m + 2..].find(')') else {
                        break;
                    };
                    let dest = &rest[m + 2..m + 2 + end];
                    let cut = dest.find('#').unwrap_or(dest.len());
                    out.push_str(&rest[..m + 2]);
                    match (!dest.contains("://"))
                        .then(|| map(&dest[..cut].replace("%20", " ")))
                        .flatten()
                    {
                        Some(new) => {
                            out.push_str(&new.replace(' ', "%20"));
                            out.push_str(&dest[cut..]);
                        }
                        None => out.push_str(dest),
                    }
                    out.push(')');
                    rest = &rest[m + 2 + end + 1..];
                }
                _ => break,
            }
        }
        out.push_str(rest);
    }
    out
}

fn put(tx: &rusqlite::Transaction, rel: &str, text: &str, mtime_ns: i64, len: i64) -> Result<()> {
    delete(tx, rel)?;
    let note = md::parse(text, stem(rel));
    let note_id = match note.frontmatter.get("note_id") {
        Some(md::Value::Text(s)) => Some(s.clone()),
        _ => None,
    };
    tx.prepare_cached(
        "INSERT INTO notes(path, note_id, title, stem_key, path_key, title_key, mtime_ns, len, yaml_error)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?
    .execute(params![
        rel,
        note_id,
        note.title,
        fold(stem(rel)),
        path_key(rel),
        fold(&note.title),
        mtime_ns,
        len,
        note.frontmatter.error
    ])?;
    let id = tx.last_insert_rowid();
    let body = note
        .frontmatter
        .range
        .as_ref()
        .map_or(text, |r| &text[r.end..]);
    tx.prepare_cached("INSERT INTO fts(rowid, title, body) VALUES (?, ?, ?)")?
        .execute(params![
            id,
            fold(&note.title),
            fold(&crate::md::without_table_looks(body))
        ])?;
    let mut ins = tx.prepare_cached(
        "INSERT INTO links(src, raw_target, target_key, rel_key, anchor, embed, line, context) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )?;
    for l in &note.links {
        let t = nfc(&l.target);
        let bare = t.strip_suffix(".md").unwrap_or(&t);
        let rel_key = bare
            .contains('/')
            .then(|| join_rel(rel, bare))
            .flatten()
            .map(|p| fold(&p));
        let context: String = l.context.chars().take(200).collect();
        ins.execute(params![
            id,
            t,
            fold(bare),
            rel_key,
            l.anchor,
            l.embed,
            l.line as i64,
            context
        ])?;
    }
    let mut ins = tx.prepare_cached("INSERT INTO tags(note, tag) VALUES (?, ?)")?;
    for t in &note.tags {
        ins.execute(params![id, t])?;
    }
    let mut ins = tx.prepare_cached("INSERT INTO tasks(note, line, done, text, due, priority, remind) VALUES (?, ?, ?, ?, ?, ?, ?)")?;
    for t in &note.tasks {
        ins.execute(params![
            id,
            t.line as i64,
            t.done,
            t.text,
            t.due,
            t.priority,
            t.remind
        ])?;
    }
    let mut ins =
        tx.prepare_cached("INSERT INTO properties(note, key, kind, value) VALUES (?, ?, ?, ?)")?;
    for (k, v) in &note.frontmatter.fields {
        ins.execute(params![id, k, v.kind(), v.display()])?;
        if k == "aliases" || k == "alias" {
            let list = match v {
                md::Value::List(l) => l.clone(),
                md::Value::Text(s) => vec![s.clone()],
                _ => vec![],
            };
            for a in list {
                tx.prepare_cached("INSERT INTO aliases(note, key, alias) VALUES (?, ?, ?)")?
                    .execute(params![id, fold(&a), a])?;
            }
        }
    }
    Ok(())
}

fn delete(tx: &rusqlite::Transaction, rel: &str) -> Result<()> {
    let Some(id): Option<i64> = tx
        .query_row("SELECT id FROM notes WHERE path = ?", [rel], |r| r.get(0))
        .optional()?
    else {
        return Ok(());
    };
    for sql in [
        "DELETE FROM fts WHERE rowid = ?",
        "DELETE FROM links WHERE src = ?",
        "DELETE FROM tags WHERE note = ?",
        "DELETE FROM tasks WHERE note = ?",
        "DELETE FROM properties WHERE note = ?",
        "DELETE FROM aliases WHERE note = ?",
        "DELETE FROM notes WHERE id = ?",
    ] {
        tx.prepare_cached(sql)?.execute([id])?;
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq)]
struct Query {
    fts: Option<String>,
    /// Plain words, folded, for snippets.
    terms: Vec<String>,
    paths: Vec<String>,
    tags: Vec<String>,
    /// `/pattern/`.
    regex: Option<String>,
    /// `task:word`, folded.
    tasks: Vec<String>,
}

/// Where in `line` (bytes) one of `names` (folded) stands as whole words,
/// outside headings and lines that already link.
fn mention_in(line: &str, names: &[String]) -> Option<Range<usize>> {
    if line.trim_start().starts_with('#') || line.contains("[[") || line.contains("](") {
        return None;
    }
    let (f, map) = fold_with_map(line);
    names.iter().find_map(|n| {
        f.match_indices(n.as_str()).find_map(|(at, m)| {
            let before = f[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
            let after = f[at + m.len()..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric());
            (before && after).then(|| map[at]..map[at + m.len()])
        })
    })
}

/// About 160 bytes of `body` around `m`, with `m` marked.
fn around(body: &str, m: Range<usize>) -> (String, Vec<Range<usize>>) {
    let mut start = m.start.saturating_sub(60);
    while !body.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (m.end + 100).min(body.len());
    while !body.is_char_boundary(end) {
        end += 1;
    }
    let s = crate::md::hide_spoilers(body)[start..end].replace('\n', " ");
    (s, vec![m.start - start..m.end - start])
}

fn parse_query(q: &str) -> Query {
    let mut out = Query::default();
    let mut tokens = Vec::new();
    let mut chars = q.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut tok = String::new();
        let mut quoted = false;
        while let Some(&c) = chars.peek() {
            if c == '"' {
                quoted = !quoted;
                tok.push(c);
                chars.next();
            } else if c.is_whitespace() && !quoted {
                break;
            } else {
                tok.push(c);
                chars.next();
            }
        }
        tokens.push(tok);
    }
    let mut parts: Vec<String> = Vec::new();
    let mut pending_or = false;
    let mut negatives = Vec::new();
    for tok in tokens {
        if tok == "OR" {
            pending_or = !parts.is_empty();
            continue;
        }
        if let Some(r) = tok
            .strip_prefix('/')
            .and_then(|t| t.strip_suffix('/'))
            .filter(|r| !r.is_empty())
        {
            out.regex = Some(r.to_owned());
            continue;
        }
        if let Some(t) = tok.strip_prefix("task:").filter(|t| !t.is_empty()) {
            out.tasks
                .extend(words(&fold(t.trim_matches('"'))).map(str::to_owned));
            continue;
        }
        let (neg, tok) = match tok.strip_prefix('-') {
            Some(t) if !t.is_empty() => (true, t.to_owned()),
            _ => (false, tok),
        };
        let (field, value) = match tok.split_once(':') {
            Some((f, v)) if ["path", "tag", "title", "file"].contains(&f) && !v.is_empty() => {
                (Some(f), v.to_owned())
            }
            _ => (None, tok.clone()),
        };
        let value = value.trim_matches('"');
        match field {
            Some("path") | Some("file") => out.paths.push(fold(value.trim_matches('/'))),
            Some("tag") => out.tags.push(value.trim_start_matches('#').to_lowercase()),
            _ => {
                let folded = fold(value);
                let ws: Vec<&str> = words(&folded).collect();
                if ws.is_empty() {
                    continue;
                }
                let expr = if tok.starts_with('"') || (field.is_none() && tok.contains('"')) {
                    format!("\"{}\"", ws.join(" "))
                } else {
                    ws.iter()
                        .map(|w| format!("\"{w}\"*"))
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                let expr = if field == Some("title") {
                    format!("title : ({expr})")
                } else {
                    expr
                };
                if neg {
                    negatives.push(expr);
                } else {
                    out.terms.extend(ws.iter().map(|w| (*w).to_owned()));
                    if pending_or {
                        let last = parts.pop().unwrap_or_default();
                        parts.push(format!("({last} OR {expr})"));
                    } else {
                        parts.push(format!("({expr})"));
                    }
                }
                pending_or = false;
            }
        }
    }
    if !parts.is_empty() {
        let mut fts = parts.join(" AND ");
        for n in negatives {
            fts = format!("({fts}) NOT ({n})");
        }
        out.fts = Some(fts);
    }
    out
}

/// A window of the body around the first match, with the matched words marked.
fn snippet(body: &str, terms: &[String]) -> (String, Vec<Range<usize>>) {
    let body = body
        .strip_prefix("---")
        .and_then(|b| b.find("\n---").map(|e| &b[e + 4..]))
        .unwrap_or(body);
    let body = &*crate::md::without_table_looks(body);
    let (folded, map) = fold_with_map(body);
    // Found by what it hides, never shown.
    let shown = &*crate::md::hide_spoilers(body);
    let first = terms.iter().filter_map(|t| folded.find(t.as_str())).min();
    let Some(at) = first else {
        let s: String = shown.trim_start().chars().take(140).collect();
        return (s.replace('\n', " "), Vec::new());
    };
    let orig_at = map[at];
    let mut start = orig_at.saturating_sub(60);
    while !body.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (orig_at + 100).min(body.len());
    while !body.is_char_boundary(end) {
        end += 1;
    }
    let window = &shown[start..end];
    let mut marks = Vec::new();
    for t in terms {
        let mut from = 0;
        while let Some(p) = folded[from..].find(t.as_str()) {
            let f = from + p;
            let (a, b) = (map[f], map[f + t.len()]);
            if a >= start && b <= end {
                marks.push(a - start..b - start);
            }
            from = f + t.len();
            if map[f] > end {
                break;
            }
        }
    }
    marks.sort_by_key(|r| r.start);
    let prefix = if start > 0 { "…" } else { "" };
    let shift = prefix.len();
    let text = format!("{prefix}{}", window.replace('\n', " "));
    (
        text,
        marks
            .into_iter()
            .map(|r| r.start + shift..r.end + shift)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::Vault;

    fn vault(name: &str) -> Vault {
        let dir = std::env::temp_dir().join(format!(
            "corvi-idx-{name}-{}-{}",
            std::process::id(),
            crate::vault::now_ms()
        ));
        Vault::open(dir).unwrap()
    }

    fn seeded(name: &str) -> (Vault, Index) {
        let v = vault(name);
        v.save("Dự án.md", "---\naliases: [Project]\nstatus: doing\n---\n# Dự án\nTiếng Việt đẹp\n- [ ] việc một 📅 2027-01-02\n", None).unwrap();
        v.save(
            "Ideas/Ý tưởng.md",
            "# Ý tưởng\nXem [[Dự án#Mục tiêu]] và [[Project]] #idea ![[ảnh.png]]\n- [x] xong\n",
            None,
        )
        .unwrap();
        v.save("Ideas/Trùng.md", "# A\n", None).unwrap();
        v.save(
            "Other/Trùng.md",
            "# B\nLink [[Trùng]] và [rel](../Ideas/Ý%20tưởng.md) và [[Ideas/Trùng]]\n",
            None,
        )
        .unwrap();
        let mut idx = Index::open_in_memory().unwrap();
        idx.sync(&v, |_, _| {}).unwrap();
        (v, idx)
    }

    #[test]
    fn a_snippet_shows_no_spoiler() {
        let body = "Mã ||bí mật|| ở đây";
        let (text, marks) = snippet(body, &["mat".into()]);
        assert_eq!(text, "Mã ||*********|| ở đây");
        assert_eq!(marks.len(), 1);
        assert!(text.get(marks[0].clone()).is_some());
        assert!(!snippet(body, &["xyz".into()]).0.contains("mật"));
        let at = body.find("bí").unwrap();
        assert!(!around(body, at..at + 3).0.contains("bí"));
    }

    #[test]
    fn searches_with_and_without_accents() {
        let (v, idx) = seeded("search");
        for q in ["tieng viet", "Tiếng Việt", "TIENG", "dep"] {
            let hits = idx.search(&v, q, 10).unwrap();
            assert_eq!(
                hits.first().map(|h| h.path.as_str()),
                Some("Dự án.md"),
                "{q}"
            );
        }
        let h = &idx.search(&v, "viet", 10).unwrap()[0];
        let marked: Vec<&str> = h.marks.iter().map(|r| &h.snippet[r.clone()]).collect();
        assert_eq!(marked, ["Việt"]);
        assert!(
            idx.search(&v, "tag:idea", 10)
                .unwrap()
                .iter()
                .all(|h| h.path == "Ideas/Ý tưởng.md")
        );
        assert_eq!(idx.search(&v, "path:Other", 10).unwrap().len(), 1);
        assert!(idx.search(&v, "viet -dep", 10).unwrap().is_empty());
        assert_eq!(idx.search(&v, "xem OR link", 10).unwrap().len(), 2);
    }

    #[test]
    fn regex_and_task_searches_and_cancel() {
        let (v, idx) = seeded("regex");
        let hits = idx.search(&v, r"/việ?t\s+đẹp/", 10).unwrap();
        assert_eq!(
            hits.iter().map(|h| h.path.as_str()).collect::<Vec<_>>(),
            ["Dự án.md"]
        );
        assert_eq!(&hits[0].snippet[hits[0].marks[0].clone()], "Việt đẹp");
        // A pattern that does not compile is read literally.
        assert!(
            idx.search(&v, "/[[/", 10)
                .unwrap()
                .iter()
                .all(|h| h.path == "Ideas/Ý tưởng.md" || h.path == "Other/Trùng.md")
        );
        let hits = idx.search(&v, "task:viec", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("việc một"), "{}", hits[0].snippet);
        assert!(idx.search(&v, "task:khong-co", 10).unwrap().is_empty());
        assert!(
            idx.search_until(&v, "/./", 10, &|| true)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn links_to_a_heading_and_a_merge_follow_the_moved_text() {
        let (v, mut idx) = seeded("anchors");
        v.save("Gốc.md", "# Gốc\n\n## Mục\n\nx\n", None).unwrap();
        v.save("Đích.md", "# Đích\n", None).unwrap();
        v.save(
            "Trỏ.md",
            "Xem [[Gốc#Mục]] và [[Gốc#mục|đây]], [[Gốc#Khác]], [[Gốc]].\n",
            None,
        )
        .unwrap();
        idx.sync(&v, |_, _| {}).unwrap();
        let plan = idx.anchor_plan(&v, "Gốc.md", "Mục", "Mới.md").unwrap();
        assert_eq!(
            plan,
            [(
                "Trỏ.md".to_owned(),
                "Xem [[Mới]] và [[Mới|đây]], [[Gốc#Khác]], [[Gốc]].\n".to_owned()
            )]
        );
        // Merging Gốc into Đích: links to Gốc go to Đích, anchors kept.
        let plan = idx.rename_plan(&v, "Gốc.md", "Đích.md").unwrap();
        assert_eq!(
            plan[0].1,
            "Xem [[Đích#Mục]] và [[Đích#mục|đây]], [[Đích#Khác]], [[Đích]].\n"
        );
    }

    #[test]
    fn unlinked_mentions_skip_linked_notes() {
        let (v, mut idx) = seeded("mentions");
        v.save(
            "Nhật ký.md",
            "# Nhật ký
Hôm nay làm dự án tiếp.
project mới
",
            None,
        )
        .unwrap();
        idx.update(&v, "Nhật ký.md").unwrap();
        let m = idx.unlinked_mentions(&v, "Dự án.md", 10).unwrap();
        assert_eq!(
            m.iter()
                .map(|r| (r.src.as_str(), r.line))
                .collect::<Vec<_>>(),
            [("Nhật ký.md", 2)]
        );
        // Ý tưởng links to it, so it is not listed though it names it.
        assert!(m.iter().all(|r| r.src != "Ideas/Ý tưởng.md"));
        idx.link_mention(&v, "Nhật ký.md", 2, "Dự án.md").unwrap();
        assert_eq!(
            v.read("Nhật ký.md").unwrap().text,
            "# Nhật ký\nHôm nay làm [[dự án]] tiếp.\nproject mới\n"
        );
        assert!(
            idx.unlinked_mentions(&v, "Dự án.md", 10)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            idx.backlinks("Dự án.md")
                .unwrap()
                .iter()
                .filter(|b| b.src == "Nhật ký.md")
                .count(),
            1
        );
    }

    #[test]
    fn resolves_links_without_guessing() {
        let (_v, idx) = seeded("links");
        assert_eq!(
            idx.resolve("x.md", "du an").unwrap(),
            Resolved::One("Dự án.md".into())
        );
        assert_eq!(
            idx.resolve("x.md", "Project").unwrap(),
            Resolved::One("Dự án.md".into())
        );
        assert!(
            matches!(idx.resolve("x.md", "Trùng").unwrap(), Resolved::Ambiguous(v) if v.len() == 2)
        );
        assert_eq!(
            idx.resolve("x.md", "Ideas/Trùng").unwrap(),
            Resolved::One("Ideas/Trùng.md".into())
        );
        let back: Vec<_> = idx
            .backlinks("Dự án.md")
            .unwrap()
            .into_iter()
            .map(|b| b.src)
            .collect();
        assert_eq!(back, ["Ideas/Ý tưởng.md", "Ideas/Ý tưởng.md"]);
        let back: Vec<_> = idx
            .backlinks("Ideas/Ý tưởng.md")
            .unwrap()
            .into_iter()
            .map(|b| b.src)
            .collect();
        assert_eq!(back, ["Other/Trùng.md"]);
        assert_eq!(idx.unresolved().unwrap().len(), 1);
    }

    #[test]
    fn edits_drop_old_edges_and_deletes_are_seen() {
        let (v, mut idx) = seeded("edges");
        let doc = v.read("Ideas/Ý tưởng.md").unwrap();
        v.save(
            "Ideas/Ý tưởng.md",
            "# Ý tưởng\nkhông còn link\n",
            Some(doc.rev),
        )
        .unwrap();
        idx.update(&v, "Ideas/Ý tưởng.md").unwrap();
        assert!(idx.backlinks("Dự án.md").unwrap().is_empty());
        v.trash("Other/Trùng.md").unwrap();
        let s = idx.sync(&v, |_, _| {}).unwrap();
        assert_eq!(s.removed, 1);
        assert_eq!(
            idx.resolve("x.md", "Trùng").unwrap(),
            Resolved::One("Ideas/Trùng.md".into())
        );
    }

    #[test]
    fn tasks_tags_properties_and_switcher() {
        let (_v, idx) = seeded("misc");
        let open = idx.tasks(false).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].due.as_deref(), Some("2027-01-02"));
        assert_eq!(idx.tasks(true).unwrap().len(), 2);
        assert_eq!(idx.tags().unwrap(), [("idea".to_owned(), 1)]);
        let recs = idx.records(None, None).unwrap();
        assert!(recs.iter().any(|(_, _, p)| p.contains(&(
            "status".into(),
            "text".into(),
            "doing".into()
        ))));
        let sw = idx.switch("trung", 10).unwrap();
        assert_eq!(sw.len(), 2);
        assert_eq!(idx.switch("du an", 10).unwrap()[0].path, "Dự án.md");
    }

    #[test]
    fn rename_plan_rewrites_only_matching_links() {
        let (v, idx) = seeded("rename");
        let edits = idx
            .rename_plan(&v, "Dự án.md", "Projects/Kế hoạch.md")
            .unwrap();
        assert_eq!(edits.len(), 1);
        assert!(edits[0].1.contains("[[Kế hoạch#Mục tiêu]]"));
        assert!(edits[0].1.contains("[[Project]]"));
        let edits = idx
            .rename_plan(&v, "Ideas/Ý tưởng.md", "Ideas/Mới.md")
            .unwrap();
        assert!(edits[0].1.contains("[rel](Ideas/Mới.md)"), "{}", edits[0].1);
    }

    #[test]
    fn a_renamed_folder_takes_its_links_views_and_history_along() {
        let (v, mut idx) = seeded("rename-folder");
        v.save(
            "Cũ/a.md",
            "[[Cũ/Sâu/b]] [b](Sâu/b.md) [[b]] [[../Cũ/a]]\n",
            None,
        )
        .unwrap();
        let rev = v.save("Cũ/Sâu/b.md", "1", None).unwrap();
        v.save("Cũ/Sâu/b.md", "2", Some(rev)).unwrap();
        v.save("Cũ 2/c.md", "c", None).unwrap();
        let out = "[[Cũ/a#Mục|đây]] [a](Cũ/a.md) [[Cũ 2/c]] ![[view:bảng cũ]]\n";
        v.save("Ngoài.md", out, None).unwrap();
        let view = |folder: &str| crate::views::ViewDef {
            version: 1,
            name: "Bảng cũ".into(),
            folder: Some(folder.into()),
            ..Default::default()
        };
        crate::views::save(&v, "x", &view("Cũ/Sâu")).unwrap();
        crate::views::save(&v, "y", &view("Cũ 2")).unwrap();
        idx.sync(&v, |_, _| {}).unwrap();

        assert!(idx.rename_folder(&v, "Cũ", "cũ 2").is_err(), "it is taken");
        assert_eq!(
            idx.rename_folder(&v, "Cũ", "Mới/Tinh").unwrap(),
            ("Mới Tinh".into(), 2, 0)
        );
        assert!(!v.exists("Cũ"));
        assert_eq!(
            v.read("Mới Tinh/a.md").unwrap().text,
            "[[Mới Tinh/Sâu/b]] [b](Sâu/b.md) [[b]] [[Mới Tinh/a]]\n"
        );
        assert_eq!(
            v.read("Ngoài.md").unwrap().text,
            "[[Mới Tinh/a#Mục|đây]] [a](Mới%20Tinh/a.md) [[Cũ 2/c]] ![[view:bảng cũ]]\n"
        );
        assert_eq!(v.history("Mới Tinh/Sâu/b.md").len(), 1);
        let folders: Vec<_> = crate::views::load(&v)
            .into_iter()
            .map(|(_, d)| d.unwrap().folder.unwrap())
            .collect();
        assert_eq!(folders, ["Mới Tinh/Sâu", "Cũ 2"]);

        assert_eq!(
            idx.rename_view_embeds(&v, "Bảng cũ", "Bảng mới").unwrap(),
            1
        );
        assert!(
            v.read("Ngoài.md")
                .unwrap()
                .text
                .contains("![[view:Bảng mới]]")
        );
        // Only its letters' case changes.
        assert_eq!(
            idx.rename_folder(&v, "Mới Tinh", "mới tinh").unwrap().0,
            "mới tinh"
        );
        assert!(v.folders().contains(&"mới tinh".to_owned()));
    }

    #[test]
    fn query_parser() {
        let q = parse_query("tiếng \"việt nam\" -x OR y path:A/b tag:#T");
        assert_eq!(q.paths, ["a/b"]);
        assert_eq!(q.tags, ["t"]);
        assert!(q.fts.unwrap().contains("\"viet nam\""));
    }

    #[test]
    fn sync_some_indexes_in_steps_and_finishes() {
        let dir = std::env::temp_dir().join(format!(
            "corvi-test-steps-{}-{}",
            std::process::id(),
            crate::vault::now_ms()
        ));
        let v = Vault::open(&dir).unwrap();
        for i in 0..5 {
            v.save(&format!("n{i}.md"), &format!("# N{i}"), None)
                .unwrap();
        }
        let mut idx = Index::open_in_memory().unwrap();
        let remaining: Vec<usize> = (0..3)
            .map(|_| idx.sync_some(&v, 2, |_, _| {}).unwrap().remaining)
            .collect();
        assert_eq!(remaining, [3, 1, 0]);
        assert_eq!(idx.count().unwrap(), 5);
        assert_eq!(idx.sync_some(&v, 2, |_, _| {}).unwrap().updated, 0);
    }

    #[test]
    fn property_values_and_a_local_graph() {
        let (v, mut idx) = seeded("graph");
        v.save(
            "Projects/x.md",
            "---\nstatus: doing\ntags: [a, b]\n---\n",
            None,
        )
        .unwrap();
        v.save("Projects/y.md", "---\nstatus: todo\ntags: [a]\n---\n", None)
            .unwrap();
        idx.sync(&v, |_, _| {}).unwrap();
        assert_eq!(
            idx.property_values("status").unwrap(),
            [("doing".into(), 2), ("todo".into(), 1)]
        );
        assert_eq!(
            idx.property_values("tags").unwrap(),
            [("a".into(), 2), ("b".into(), 1)]
        );
        assert_eq!(
            idx.notes_with_property("status").unwrap(),
            ["Dự án.md", "Projects/x.md", "Projects/y.md"]
        );

        let (nodes, edges) = idx.local_graph("Dự án.md", 1, 50).unwrap();
        let names: Vec<_> = nodes.iter().map(|(p, d)| (p.as_str(), *d)).collect();
        assert_eq!(names, [("Dự án.md", 0), ("Ideas/Ý tưởng.md", 1)]);
        assert_eq!(edges, [(0, 1)]);
        let (nodes, _) = idx.local_graph("Dự án.md", 2, 50).unwrap();
        assert!(nodes.iter().any(|(p, d)| p == "Other/Trùng.md" && *d == 2));
        assert_eq!(idx.local_graph("Dự án.md", 2, 2).unwrap().0.len(), 2);
    }
}
