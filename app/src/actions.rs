//! Store actions for databases, tasks and the outside world: new records,
//! vault-wide property renames, reminders, imports, exports and `corvi://`
//! links. Each write goes through the vault's safe save.

use std::{path::PathBuf, time::Duration};

use corvi_core::{
    convert::{self, DeepLink},
    index::TaskRow,
    md,
    views::ViewDef,
};
use nsh_core::{file_dialog::SaveDialog, notifications::Notification, prelude::*};

use crate::store::{Main, Store, with_engine};

/// Reminders already shown, by "path:line:YYYY-MM-DD HH:MM" (wall clock,
/// so a time-zone change does not show one twice). Kept between runs.
const FIRED: &str = "corvi.reminders.fired";

/// A property rename across the vault, kept to undo it.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyRename {
    pub from: String,
    pub to: String,
    pub changed: Vec<String>,
}

impl Store {
    pub async fn property_keys(&self) -> Vec<(String, String, usize)> {
        let Some(engine) = self.engine() else { return Vec::new() };
        with_engine(engine, |e| e.index.property_keys().unwrap_or_default()).await
    }

    /// The notes within `depth` links of `path`: (path, title, distance)
    /// and edges between them.
    pub async fn local_graph(&self, path: String, depth: usize) -> (Vec<(String, String, usize)>, Vec<(usize, usize)>) {
        let Some(engine) = self.engine() else { return Default::default() };
        with_engine(engine, move |e| {
            let (nodes, edges) = e.index.local_graph(&path, depth, 40).unwrap_or_default();
            let nodes = nodes
                .into_iter()
                .map(|(p, d)| {
                    let t = e.index.title(&p).unwrap_or_else(|| p.trim_end_matches(".md").to_owned());
                    (p, t, d)
                })
                .collect();
            (nodes, edges)
        })
        .await
    }

    /// What renaming `from` to `to` would do: (notes to change, notes that
    /// already have `to` and are skipped).
    pub async fn rename_key_plan(&self, from: String, to: String) -> (Vec<String>, Vec<String>) {
        let Some(engine) = self.engine() else { return Default::default() };
        with_engine(engine, move |e| {
            let with_from = e.index.notes_with_property(&from).unwrap_or_default();
            let with_to = e.index.notes_with_property(&to).unwrap_or_default();
            with_from.into_iter().partition(|p| !with_to.contains(p))
        })
        .await
    }

    /// Renames `from` to `to` in every note that has it and not `to`. The
    /// open note goes through the editor. Returns what changed, to undo.
    pub async fn rename_key(&self, from: String, to: String) -> KeyRename {
        let (paths, _) = self.rename_key_plan(from.clone(), to.clone()).await;
        let mut changed = Vec::new();
        let open = self.open_path();
        for p in paths {
            let ok = if open.as_deref() == Some(p.as_str()) {
                self.edit_open_text(|t| md::rename_field(t, &from, &to)).await
            } else {
                let Some(engine) = self.engine() else { break };
                let (f, t, path) = (from.clone(), to.clone(), p.clone());
                with_engine(engine, move |e| {
                    let r = e.vault.read(&path).map_err(|e| e.to_string()).and_then(|d| {
                        e.vault.rename_property(&path, &f, &t, d.rev).map_err(|e| e.to_string())
                    });
                    r.is_ok()
                })
                .await
            };
            if ok {
                changed.push(p);
            }
        }
        self.reindex().await;
        KeyRename { from, to, changed }
    }

    /// Puts the old name back in the notes a rename changed.
    pub async fn undo_rename_key(&self, r: KeyRename) -> usize {
        let mut n = 0;
        let open = self.open_path();
        for p in r.changed {
            let ok = if open.as_deref() == Some(p.as_str()) {
                self.edit_open_text(|t| md::rename_field(t, &r.to, &r.from)).await
            } else {
                let Some(engine) = self.engine() else { break };
                let (f, t) = (r.to.clone(), r.from.clone());
                with_engine(engine, move |e| {
                    e.vault
                        .read(&p)
                        .ok()
                        .is_some_and(|d| e.vault.rename_property(&p, &f, &t, d.rev).is_ok())
                })
                .await
            };
            n += ok as usize;
        }
        self.reindex().await;
        n
    }

    /// Rewrites the open note's text through the editor (undo and unsaved
    /// edits stay intact).
    async fn edit_open_text(&self, f: impl FnOnce(&str) -> Result<String, String>) -> bool {
        let current = self.current_text();
        match f(&current) {
            Ok(new) => {
                self.replace_open_text(new).await;
                true
            }
            Err(_) => false,
        }
    }

    /// A new note for a view: in its folder, from its template, with the
    /// values its `is` filters ask for, so it shows in the view at once.
    pub fn new_record(&self, def: ViewDef, title: String) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let r = with_engine(engine, move |e| -> Result<String, String> {
                let folder = def.folder.clone().unwrap_or_default();
                let today = chrono::Local::now().format("%Y-%m-%d").to_string();
                let body = def
                    .template
                    .as_deref()
                    .and_then(|t| e.vault.template(t))
                    .map(|t| corvi_core::vault::fill_template(&t, &today, &title))
                    .unwrap_or_default();
                // A template's own frontmatter and title give way to the note's.
                let body = md::split_frontmatter(&body).1;
                let body = body.strip_prefix(&format!("# {title}\n")).unwrap_or(body).trim_start_matches('\n');
                let rel = e.vault.create_note(&folder, &title, body).map_err(|e| e.to_string())?;
                for (k, v) in def.new_record_props() {
                    let value = md::parse_input("null", &v).unwrap_or(md::Value::Text(v));
                    let rev = e.vault.read(&rel).map_err(|e| e.to_string())?.rev;
                    e.vault.set_property(&rel, &k, &value, rev).map_err(|e| e.to_string())?;
                }
                Ok(rel)
            })
            .await;
            match r {
                Ok(rel) => {
                    this.reindex().await;
                    this.open(rel);
                }
                Err(e) => this.say(format!("Không tạo được note: {e}"), true),
            }
        });
    }

    // -- tasks ------------------------------------------------------------

    /// Moves a task's reminder (or with `None` clears it).
    pub async fn snooze(&self, task: TaskRow, at: Option<String>) -> bool {
        let Some(engine) = self.engine() else { return false };
        if self.open_path().as_deref() == Some(task.path.as_str()) {
            let ok = self.edit_open_text(|t| {
                md::set_task_remind(t, task.line, at.as_deref()).ok_or_else(|| "no task".to_owned())
            });
            return ok.await;
        }
        let r = with_engine(engine, move |e| {
            let rev = e.vault.read(&task.path).map_err(|e| e.to_string())?.rev;
            let r = e.vault.set_task_remind(&task.path, task.line, at.as_deref(), rev);
            let _ = e.index.update(&e.vault, &task.path);
            r.map_err(|e| e.to_string())
        })
        .await;
        if let Err(e) = &r {
            self.say(format!("Không dời được nhắc việc: {e}"), true);
        }
        r.is_ok()
    }

    /// Shows the reminders that are due: every 30 s while the app runs, and
    /// those missed while it was closed as one notice on open.
    pub fn watch_reminders(&self) {
        let this = *self;
        self.spawn(async move {
            let mut first = true;
            loop {
                this.fire_due_reminders(first).await;
                first = false;
                timer(Duration::from_secs(30)).await;
            }
        });
    }

    async fn fire_due_reminders(&self, on_open: bool) {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        let due: Vec<TaskRow> = self
            .tasks(false)
            .await
            .into_iter()
            .filter(|t| t.remind.as_deref().is_some_and(|r| r <= now.as_str()))
            .collect();
        let mut fired: Vec<String> = nsh_core::storage::Storage::get_item(FIRED)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let key = |t: &TaskRow| format!("{}:{}:{}", t.path, t.line, t.remind.clone().unwrap_or_default());
        let new: Vec<&TaskRow> = due.iter().filter(|t| !fired.contains(&key(t))).collect();
        if new.is_empty() {
            return;
        }
        if on_open && new.len() > 1 {
            self.say(format!("{} nhắc việc đã đến giờ khi Corvi đóng. Xem ở Việc cần làm.", new.len()), false);
        } else {
            for t in &new {
                let body = format!("{} · {}", t.title, t.remind.clone().unwrap_or_default());
                let n = Notification::new(key(t), clean_task_text(&t.text), body.clone());
                if !show_notification(n).await {
                    self.say(format!("⏰ {} ({body})", clean_task_text(&t.text)), false);
                }
            }
        }
        fired.extend(new.iter().map(|t| key(t)));
        // Only the reminders still pending need remembering.
        let pending: Vec<String> = due.iter().map(key).collect();
        fired.retain(|k| pending.contains(k));
        let _ = nsh_core::storage::Storage::set_item(FIRED, serde_json::to_string(&fired).unwrap_or_default());
    }

    // -- import and export --------------------------------------------------

    /// Imports files picked by the person: CSV rows become notes, HTML and
    /// Markdown pages become notes, PDFs and others become attachments
    /// with a note that links them. Nothing existing is overwritten.
    pub fn import_files(&self, paths: Vec<PathBuf>) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let r = with_engine(engine, move |e| -> Result<(Vec<String>, Vec<String>), String> {
                let (mut created, mut notes) = (Vec::new(), Vec::new());
                for p in paths {
                    let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let ext = p.extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
                    let title = corvi_core::vault::sanitize_name(&name);
                    match ext.as_str() {
                        "csv" => {
                            let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
                            let r = convert::import_csv(&e.vault, &text, &format!("Import/{title}")).map_err(|e| e.to_string())?;
                            if !r.untyped.is_empty() {
                                notes.push(format!("{name}: cột giữ dạng chữ vì lẫn kiểu: {}", r.untyped.join(", ")));
                            }
                            created.extend(r.created);
                        }
                        "html" | "htm" | "md" | "markdown" | "txt" => {
                            let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
                            let body = if ext.starts_with("htm") { convert::html_to_md(&text) } else { text };
                            let body = if body.trim_start().starts_with("# ") || body.starts_with("---") {
                                body
                            } else {
                                format!("# {name}\n\n{body}")
                            };
                            let rel = e.vault.unique_path("Import", &title);
                            e.vault.save(&rel, &body, None).map_err(|e| e.to_string())?;
                            created.push(rel);
                        }
                        _ => {
                            let file = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                            let att = format!("attachments/{}", corvi_core::vault::sanitize_name(&file));
                            let mut att_rel = att.clone();
                            let mut n = 2;
                            while e.vault.abs(&att_rel).map(|a| a.exists()).unwrap_or(false) {
                                att_rel = format!("{att} {n}");
                                n += 1;
                            }
                            let abs = e.vault.abs(&att_rel).map_err(|e| e.to_string())?;
                            if let Some(dir) = abs.parent() {
                                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                            }
                            std::fs::copy(&p, &abs).map_err(|e| e.to_string())?;
                            let link = format!("![[{}]]", att_rel.trim_start_matches("attachments/"));
                            let rel = e.vault.create_note("Import", &name, &format!("{link}\n")).map_err(|e| e.to_string())?;
                            created.push(rel);
                        }
                    }
                }
                Ok((created, notes))
            })
            .await;
            match r {
                Ok((created, notes)) => {
                    this.reindex().await;
                    let mut msg = format!("Đã nhập {} note vào thư mục Import.", created.len());
                    for n in notes {
                        msg.push(' ');
                        msg.push_str(&n);
                    }
                    this.say(msg, false);
                    if let [one] = created.as_slice() {
                        this.open(one.clone());
                    }
                }
                Err(e) => this.say(format!("Không nhập được: {e}"), true),
            }
        });
    }

    /// Imports an unzipped Notion export folder into `Notion/`.
    pub fn import_notion(&self, dir: PathBuf) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let r = with_engine(engine, move |e| convert::import_notion(&e.vault, &dir, "Notion")).await;
            match r {
                Ok(r) => {
                    this.reindex().await;
                    let mut msg = format!(
                        "Đã nhập {} note, {} tệp và {} view từ Notion.",
                        r.notes, r.files, r.views
                    );
                    if !r.missing.is_empty() {
                        msg.push_str(&format!(" {} liên kết tới trang không có trong bản xuất.", r.missing.len()));
                    }
                    if !r.broken.is_empty() {
                        msg.push_str(&format!(" {} liên kết tệp hỏng.", r.broken.len()));
                    }
                    if !r.rows_without_page.is_empty() {
                        msg.push_str(&format!(" {} hàng không có trang, tạo từ CSV.", r.rows_without_page.len()));
                    }
                    if !r.untyped.is_empty() {
                        let cols: Vec<String> = r.untyped.iter().map(|(d, c)| format!("{d}/{c}")).collect();
                        msg.push_str(&format!(" Cột giữ dạng chữ: {}.", cols.join(", ")));
                    }
                    let error = !(r.missing.is_empty() && r.broken.is_empty());
                    this.say(msg, error);
                    if error {
                        // The whole list, where the person can read it later.
                        let mut report = String::from("# Báo cáo nhập Notion\n\n");
                        for (n, t) in r.missing.iter().chain(&r.broken) {
                            report.push_str(&format!("- [[{}]]: {t}\n", n.trim_end_matches(".md")));
                        }
                        if let Some(engine) = this.engine() {
                            let _ = with_engine(engine, move |e| {
                                let rel = e.vault.unique_path("Notion", "Báo cáo nhập");
                                e.vault.save(&rel, &report, None)
                            })
                            .await;
                            this.reindex().await;
                        }
                    }
                }
                Err(e) => this.say(format!("Không nhập được bản xuất Notion: {e}"), true),
            }
        });
    }

    /// Asks where to save, then writes `bytes` there.
    async fn save_as(&self, name: String, ext: &'static str, bytes: Vec<u8>) {
        let dialog = SaveDialog::new()
            .file_name(name)
            .filter(nsh_core::file_dialog::FileFilter::new(ext.to_uppercase(), [ext]));
        match pick_save_path(dialog).await {
            Ok(Some(path)) => match std::fs::write(&path, bytes) {
                Ok(()) => self.say(format!("Đã xuất {}", path.display()), false),
                Err(e) => self.say(format!("Không ghi được {}: {e}", path.display()), true),
            },
            Ok(None) => {}
            Err(e) => self.say(format!("Không mở được hộp lưu tệp: {e}"), true),
        }
    }

    /// The open note as an HTML page, styled for screen and print.
    pub fn export_html(&self) {
        let this = *self;
        self.spawn(async move {
            let Some(path) = this.open_path() else { return };
            this.flush().await;
            let stem = path.rsplit('/').next().unwrap_or(&path).trim_end_matches(".md").to_owned();
            let html = convert::note_to_html(&this.current_text(), &stem);
            this.save_as(format!("{stem}.html"), "html", html.into_bytes()).await;
        });
    }

    /// A view's rows, as filtered and sorted, as CSV.
    pub fn export_csv(&self, def: ViewDef) {
        let this = *self;
        self.spawn(async move {
            let records = this.records(def.clone()).await;
            let csv = convert::records_to_csv(&def.columns, &records);
            this.save_as(format!("{}.csv", corvi_core::vault::sanitize_name(&def.name)), "csv", csv.into_bytes()).await;
        });
    }

    // -- corvi:// links -----------------------------------------------------

    /// Listens for `corvi://` links. Reading ones act at once; writing ones
    /// wait for the person's yes (`Store::pending_link`).
    pub fn watch_links(&self) {
        let this = *self;
        self.spawn(async move {
            loop {
                let url = next_url_scheme_open().await;
                match convert::parse_deep_link(&url) {
                    Ok(link) if link.writes() => this.pending_link.set(Some(link)),
                    Ok(link) => this.follow_link(link),
                    Err(e) => this.say(format!("Bỏ qua liên kết {url}: {e}"), true),
                }
            }
        });
    }

    pub fn follow_link(&self, link: DeepLink) {
        if self.engine().is_none() {
            self.say("Mở một kho trước khi dùng liên kết corvi://.", true);
            return;
        }
        match link {
            DeepLink::Open { path, title } => {
                let found = self.notes.with_untracked(|n| {
                    n.iter()
                        .find(|r| {
                            path.as_deref().is_some_and(|p| r.path == p)
                                || title.as_deref().is_some_and(|t| corvi_core::text::fold(&r.title) == corvi_core::text::fold(t))
                        })
                        .map(|r| r.path.clone())
                });
                match found {
                    Some(p) => self.open(p),
                    None => self.say("Liên kết corvi:// trỏ tới note không có trong kho.", true),
                }
            }
            DeepLink::Search(q) => {
                self.search_query.set(q);
                self.main.set(Main::Search);
            }
            DeepLink::New { folder, title, text } => {
                let this = *self;
                self.spawn(async move {
                    let Some(engine) = this.engine() else { return };
                    match with_engine(engine, move |e| e.vault.create_note(&folder, &title, &text)).await {
                        Ok(rel) => {
                            this.reindex().await;
                            this.open(rel);
                        }
                        Err(e) => this.say(format!("Không tạo được note: {e}"), true),
                    }
                });
            }
            DeepLink::Append { path, text } => {
                let this = *self;
                self.spawn(async move {
                    let Some(engine) = this.engine() else { return };
                    if this.open_path().as_deref() == Some(path.as_str()) {
                        let t = text.clone();
                        this.edit_open_text(move |cur| Ok(append(cur, &t))).await;
                        return;
                    }
                    let p = path.clone();
                    let r = with_engine(engine, move |e| {
                        let doc = e.vault.read(&p).map_err(|e| e.to_string())?;
                        e.vault.save(&p, &append(&doc.text, &text), Some(doc.rev)).map_err(|e| e.to_string())
                    })
                    .await;
                    match r {
                        Ok(_) => {
                            this.reindex().await;
                            this.say(format!("Đã nối vào {path}"), false);
                        }
                        Err(e) => this.say(format!("Không nối được vào {path}: {e}"), true),
                    }
                });
            }
        }
    }
}

fn append(text: &str, add: &str) -> String {
    let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    format!("{text}{sep}{}\n", add.trim_end_matches('\n'))
}

/// A task's text without its date, priority and reminder markers.
pub fn clean_task_text(text: &str) -> String {
    let mut t = text.to_owned();
    for (m, _) in md::PRIORITIES {
        t = t.replace(m, "");
    }
    for marker in ["⏰", "📅"] {
        if let Some(at) = t.find(marker) {
            let rest = &t[at + marker.len()..];
            let trimmed = rest.trim_start();
            let mut cut = rest.len() - trimmed.len();
            if trimmed.get(..10).is_some_and(md::is_date) {
                cut += 10;
                let r = trimmed[10..].trim_start();
                if marker == "⏰" && r.len() >= 5 && r.as_bytes().get(2) == Some(&b':') {
                    cut = rest.len() - r.len() + 5;
                }
            }
            t.replace_range(at..at + marker.len() + cut, "");
        }
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_text_drops_its_markers() {
        assert_eq!(clean_task_text("Gọi An ⏫ 📅 2027-01-02 ⏰ 2027-01-01 08:30 #work"), "Gọi An #work");
        assert_eq!(clean_task_text("Trả ⏰ 2027-01-01"), "Trả");
        assert_eq!(append("a", "b"), "a\nb\n");
        assert_eq!(append("a\n", "b\n"), "a\nb\n");
    }
}
