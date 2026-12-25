//! A vault is a folder of Markdown files. This module is the only writer of
//! them: every write checks the revision it started from, goes through a temp
//! file in the same folder, is flushed and then renamed over the original.
//!
//! Corvi's own data lives in `.notes/` inside the vault: views, templates,
//! trash, history and drafts. Nothing there is needed to read the notes.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use chrono::Local;

use crate::{md, text};

pub const META: &str = ".notes";
const HISTORY_GAP_MS: u128 = 10 * 60 * 1000;

/// What a file held when it was read: its length and checksum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rev {
    pub len: u64,
    pub hash: u64,
}

impl Rev {
    pub fn of(bytes: &[u8]) -> Rev {
        Rev {
            len: bytes.len() as u64,
            hash: text::fnv64(bytes),
        }
    }
}

/// A note as read: text without its BOM, and the revision of the bytes on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Doc {
    pub text: String,
    pub rev: Rev,
}

#[derive(Debug)]
pub enum SaveError {
    /// The file changed on disk since `expected`. Both versions are kept: the
    /// caller decides, nothing is overwritten.
    Conflict {
        disk: Option<Doc>,
    },
    ReadOnly,
    Io(io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Conflict { .. } => write!(f, "the file changed on disk"),
            SaveError::ReadOnly => write!(f, "the vault is open read-only"),
            SaveError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        SaveError::Io(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Relative path with `/`, NFC.
    pub path: String,
    pub len: u64,
    pub mtime_ns: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashEntry {
    pub id: String,
    /// The file, or the folder when several went at once.
    pub path: String,
    pub files: usize,
    pub deleted_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub ms: i64,
    file: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupReport {
    pub dir: PathBuf,
    pub files: usize,
    pub bytes: u64,
    pub mismatched: Vec<String>,
}

#[derive(Debug)]
pub struct Vault {
    root: PathBuf,
    exclude: Vec<String>,
    read_only: bool,
    _lock: Option<File>,
}

/// A fresh `note_id`.
pub fn new_note_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl Vault {
    /// Opens (and if needed creates) a vault. A second Corvi process on the
    /// same vault gets it read-only.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Vault> {
        let root: PathBuf = root.into();
        fs::create_dir_all(root.join(META))?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join(META).join("lock"))?;
        let read_only = lock.try_lock().is_err();
        let exclude = fs::read_to_string(root.join(META).join("config.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| {
                v.get("exclude")?.as_array().map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str())
                        .map(|s| s.trim_end_matches('/').to_owned())
                        .collect()
                })
            })
            .unwrap_or_default();
        Ok(Vault {
            root,
            exclude,
            read_only,
            _lock: (!read_only).then_some(lock),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map_or_else(|| "Vault".into(), |n| n.to_string_lossy().into_owned())
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    fn meta(&self, sub: &str) -> PathBuf {
        self.root.join(META).join(sub)
    }

    /// The absolute path of `rel`, refusing anything that leaves the vault.
    pub fn abs(&self, rel: &str) -> io::Result<PathBuf> {
        let p = Path::new(rel);
        if rel.is_empty() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a path inside the vault: {rel}"),
            ));
        }
        Ok(self.root.join(p))
    }

    /// Every Markdown note, sorted by path. Hidden files and folders, `.notes`,
    /// excluded folders and links that point outside the vault are skipped.
    pub fn list(&self) -> Vec<FileEntry> {
        let mut out = Vec::new();
        let canon = fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        self.walk(&self.root, "", &canon, &mut |rel, meta| {
            if rel.ends_with(".md") {
                out.push(FileEntry {
                    path: rel.to_owned(),
                    len: meta.len(),
                    mtime_ns: mtime_ns(meta),
                });
            }
        });
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    fn walk(&self, dir: &Path, prefix: &str, canon: &Path, f: &mut dyn FnMut(&str, &fs::Metadata)) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = text::nfc(&entry.file_name().to_string_lossy());
            if name.starts_with('.') {
                continue;
            }
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if self
                .exclude
                .iter()
                .any(|x| rel == *x || rel.starts_with(&format!("{x}/")))
            {
                continue;
            }
            let path = entry.path();
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                match fs::canonicalize(&path) {
                    Ok(target) if target.starts_with(canon) => {}
                    _ => continue,
                }
            }
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                if !ft.is_symlink() {
                    self.walk(&path, &rel, canon, f);
                }
            } else if meta.is_file() {
                f(&rel, &meta);
            }
        }
    }

    /// Folders under the root: those with a note somewhere inside, and the
    /// empty ones. A folder of attachments only is not a place for notes.
    pub fn folders(&self) -> Vec<String> {
        /// (a note inside, any file inside)
        fn go(v: &Vault, dir: &Path, prefix: &str, out: &mut Vec<String>) -> (bool, bool) {
            let (mut note, mut file) = (false, false);
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = text::nfc(&e.file_name().to_string_lossy());
                let Ok(ft) = e.file_type() else { continue };
                if name.starts_with('.') {
                    continue;
                }
                if !ft.is_dir() {
                    file = true;
                    note |= name.ends_with(".md");
                    continue;
                }
                let rel = if prefix.is_empty() {
                    name
                } else {
                    format!("{prefix}/{name}")
                };
                if v.exclude.contains(&rel) {
                    continue;
                }
                let at = out.len();
                let (n, f) = go(v, &e.path(), &rel, out);
                if n || !f {
                    out.insert(at, rel);
                }
                note |= n;
                file |= f;
            }
            (note, file)
        }
        let mut out = Vec::new();
        go(self, &self.root, "", &mut out);
        out.sort();
        out
    }

    /// Makes the folder `rel` (its names cleaned up); returns its path.
    pub fn create_folder(&self, rel: &str) -> Result<String, SaveError> {
        if self.read_only {
            return Err(SaveError::ReadOnly);
        }
        let rel = rel
            .split('/')
            .filter(|p| !p.trim().is_empty())
            .map(sanitize_name)
            .collect::<Vec<_>>()
            .join("/");
        fs::create_dir_all(self.abs(&rel)?)?;
        Ok(rel)
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.abs(rel).is_ok_and(|p| p.exists())
    }

    pub fn read(&self, rel: &str) -> io::Result<Doc> {
        let bytes = fs::read(self.abs(rel)?)?;
        decode(&bytes)
    }

    /// Writes `text` if the file is still at `expected` (`None`: must not exist).
    /// Keeps the file's BOM and CRLF line endings. Returns the new revision.
    pub fn save(&self, rel: &str, text: &str, expected: Option<Rev>) -> Result<Rev, SaveError> {
        if self.read_only {
            return Err(SaveError::ReadOnly);
        }
        let path = self.abs(rel)?;
        let current = match fs::read(&path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let current_rev = current.as_deref().map(Rev::of);
        if current_rev != expected {
            return Err(SaveError::Conflict {
                disk: current.as_deref().and_then(|b| decode(b).ok()),
            });
        }
        let mut out = String::with_capacity(text.len() + 3);
        if let Some(old) = &current {
            if old.starts_with(b"\xEF\xBB\xBF") && !text.starts_with('\u{feff}') {
                out.push('\u{feff}');
            }
            if old.windows(2).any(|w| w == b"\r\n") && !text.contains('\r') {
                out.push_str(&text.replace('\n', "\r\n"));
            } else {
                out.push_str(text);
            }
        } else {
            out.push_str(text);
        }
        let bytes = out.into_bytes();
        if current.as_deref() == Some(bytes.as_slice()) {
            return Ok(Rev::of(&bytes));
        }
        if let Some(old) = &current {
            self.snapshot(rel, old)?;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_atomic(&path, &bytes)?;
        self.clear_draft(rel);
        Ok(Rev::of(&bytes))
    }

    /// Creates a note with a unique name in `folder` and a fresh `note_id`.
    pub fn create_note(&self, folder: &str, title: &str, body: &str) -> Result<String, SaveError> {
        let name = sanitize_name(title);
        let rel = self.unique_path(folder, &name);
        let text = format!(
            "---\nnote_id: \"{}\"\n---\n# {}\n\n{}",
            uuid::Uuid::new_v4(),
            title.trim(),
            body
        );
        self.save(&rel, &text, None)?;
        Ok(rel)
    }

    /// Creates an empty note nobody has named yet in `folder` ("" is the
    /// root). Its file is named by the time, so a name is never used twice,
    /// here or on another synced machine; people see its first line instead
    /// ([`md::parse`]).
    pub fn create_untitled(&self, folder: &str) -> Result<String, SaveError> {
        let name = Local::now().format("%Y-%m-%d %H%M%S");
        let rel = self.unique_path(folder, &format!("{} {name}", md::UNTITLED));
        let text = format!("---\nnote_id: \"{}\"\n---\n", uuid::Uuid::new_v4());
        self.save(&rel, &text, None)?;
        Ok(rel)
    }

    /// `folder/name.md`, or `name 2.md`, `name 3.md`... if taken (compared
    /// case- and Unicode-insensitively, as macOS and Windows would).
    pub fn unique_path(&self, folder: &str, name: &str) -> String {
        let folder = folder.trim_matches('/');
        let join = |n: &str| {
            if folder.is_empty() {
                format!("{n}.md")
            } else {
                format!("{folder}/{n}.md")
            }
        };
        let here: std::collections::HashSet<String> = fs::read_dir(self.root.join(folder))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| text::fold(&text::nfc(&e.file_name().to_string_lossy())))
            .collect();
        let taken = |rel: &str| {
            self.exists(rel) || here.contains(&text::fold(rel.rsplit('/').next().unwrap_or(rel)))
        };
        let mut rel = join(name);
        let mut n = 2;
        while taken(&rel) {
            rel = join(&format!("{name} {n}"));
            n += 1;
        }
        rel
    }

    /// Moves a note. Refuses to overwrite; a case-only rename goes via a temp name.
    pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        if self.read_only {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "read-only vault",
            ));
        }
        let (a, b) = (self.abs(from)?, self.abs(to)?);
        let case_only = from != to && text::fold(from) == text::fold(to);
        if b.exists() && !case_only {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{to} already exists"),
            ));
        }
        if let Some(p) = b.parent() {
            fs::create_dir_all(p)?;
        }
        if case_only {
            let tmp = a.with_extension(format!("corvi-rename-{}", std::process::id()));
            fs::rename(&a, &tmp)?;
            fs::rename(&tmp, &b)?;
        } else {
            fs::rename(&a, &b)?;
        }
        let (ha, hb) = (
            self.meta("history").join(encode(from)),
            self.meta("history").join(encode(to)),
        );
        if ha.exists() && !hb.exists() {
            let _ = fs::rename(ha, hb);
        }
        Ok(())
    }

    /// The path of the folder `from` once it is called `name` (cleaned up).
    pub fn folder_path(&self, from: &str, name: &str) -> String {
        let name = sanitize_name(name);
        match from.rsplit_once('/') {
            Some((parent, _)) => format!("{parent}/{name}"),
            None => name,
        }
    }

    /// Gives the folder `from` the name `name`, where it is; returns its new
    /// path. The history of its notes goes with it.
    pub fn rename_folder(&self, from: &str, name: &str) -> io::Result<String> {
        let to = self.folder_path(from, name);
        if to == from {
            return Ok(to);
        }
        self.rename(from, &to)?;
        let (old, new) = (encode(&format!("{from}/")), encode(&format!("{to}/")));
        for e in fs::read_dir(self.meta("history"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let kept = text::nfc(&e.file_name().to_string_lossy());
            if let Some(rest) = kept.strip_prefix(&old) {
                let dest = self.meta("history").join(format!("{new}{rest}"));
                if !dest.exists() {
                    let _ = fs::rename(e.path(), dest);
                }
            }
        }
        Ok(to)
    }

    // -- trash ------------------------------------------------------------

    /// Moves a note, or a folder with all in it, to `.notes/trash`, restorable.
    pub fn trash(&self, rel: &str) -> io::Result<TrashEntry> {
        if self.read_only {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "read-only vault",
            ));
        }
        let ms = now_ms();
        let mut id = ms.to_string();
        let mut n = 1;
        while self.meta("trash").join(&id).exists() {
            id = format!("{ms}-{n}");
            n += 1;
        }
        let dest = self.meta("trash").join(&id).join(rel);
        fs::create_dir_all(dest.parent().expect("has parent"))?;
        fs::rename(self.abs(rel)?, &dest)?;
        let mut files = Vec::new();
        collect_files(&dest, "", &mut files);
        Ok(TrashEntry {
            id,
            path: rel.to_owned(),
            files: files.len().max(1),
            deleted_ms: ms,
        })
    }

    pub fn list_trash(&self) -> Vec<TrashEntry> {
        let mut out = Vec::new();
        let Ok(dirs) = fs::read_dir(self.meta("trash")) else {
            return out;
        };
        for d in dirs.flatten() {
            let id = d.file_name().to_string_lossy().into_owned();
            let deleted_ms = id
                .split('-')
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let mut files = Vec::new();
            collect_files(&d.path(), "", &mut files);
            let path = match files.as_slice() {
                [] => continue,
                [file] => file.clone(),
                [first, rest @ ..] => {
                    let mut dir = first.rsplit_once('/').map_or("", |(d, _)| d);
                    while !dir.is_empty() && !rest.iter().all(|f| moved_path(f, dir, "").is_some())
                    {
                        dir = dir.rsplit_once('/').map_or("", |(d, _)| d);
                    }
                    dir.to_owned()
                }
            };
            out.push(TrashEntry {
                id,
                path,
                files: files.len(),
                deleted_ms,
            });
        }
        out.sort_by(|a, b| b.deleted_ms.cmp(&a.deleted_ms));
        out
    }

    /// Puts a trashed note or folder back; if its path is taken now, under a
    /// new name.
    pub fn restore(&self, entry: &TrashEntry) -> io::Result<String> {
        let src = self.meta("trash").join(&entry.id).join(&entry.path);
        let rel = if !self.exists(&entry.path) {
            entry.path.clone()
        } else if let Some(stem) = entry.path.strip_suffix(".md") {
            let (folder, name) = stem.rsplit_once('/').unwrap_or(("", stem));
            self.unique_path(folder, name)
        } else {
            // A folder, or a view's `.json`.
            let (stem, ext) = match entry.path.strip_suffix(".json") {
                Some(stem) => (stem, ".json"),
                None => (entry.path.as_str(), ""),
            };
            (2..)
                .map(|n| format!("{stem} {n}{ext}"))
                .find(|p| !self.exists(p))
                .expect("some number is free")
        };
        let dest = self.abs(&rel)?;
        if let Some(p) = dest.parent() {
            fs::create_dir_all(p)?;
        }
        fs::rename(&src, &dest)?;
        let _ = remove_empty_dirs(&self.meta("trash").join(&entry.id));
        Ok(rel)
    }

    // -- history ----------------------------------------------------------

    fn snapshot(&self, rel: &str, old: &[u8]) -> io::Result<()> {
        let dir = self.meta("history").join(encode(rel));
        let now = now_ms();
        let newest = self.history(rel).first().map(|v| v.ms);
        if newest.is_some_and(|ms| (now - ms) as u128 <= HISTORY_GAP_MS) {
            return Ok(());
        }
        fs::create_dir_all(&dir)?;
        write_atomic(&dir.join(format!("{now}.md")), old)
    }

    /// Saved versions of a note, newest first.
    pub fn history(&self, rel: &str) -> Vec<Version> {
        let mut out: Vec<Version> = fs::read_dir(self.meta("history").join(encode(rel)))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                Some(Version {
                    ms: name.strip_suffix(".md")?.parse().ok()?,
                    file: e.path(),
                })
            })
            .collect();
        out.sort_by(|a, b| b.ms.cmp(&a.ms));
        out
    }

    pub fn read_version(&self, v: &Version) -> io::Result<String> {
        Ok(decode(&fs::read(&v.file)?)?.text)
    }

    /// Restores an old version as a new save (the current text goes to history).
    pub fn restore_version(&self, rel: &str, v: &Version) -> Result<Rev, SaveError> {
        let text = self.read_version(v)?;
        let current = self.read(rel).ok().map(|d| d.rev);
        // Always keep what is replaced, even inside the history gap.
        if let Ok(bytes) = fs::read(self.abs(rel)?) {
            let dir = self.meta("history").join(encode(rel));
            fs::create_dir_all(&dir)?;
            write_atomic(&dir.join(format!("{}.md", now_ms())), &bytes)?;
        }
        self.save(rel, &text, current)
    }

    // -- drafts -----------------------------------------------------------

    /// Keeps unsaved text where a restart can find it.
    pub fn write_draft(&self, rel: &str, text: &str) -> io::Result<()> {
        let dir = self.meta("drafts");
        fs::create_dir_all(&dir)?;
        write_atomic(&dir.join(format!("{}.md", encode(rel))), text.as_bytes())
    }

    pub fn clear_draft(&self, rel: &str) {
        let _ = fs::remove_file(self.meta("drafts").join(format!("{}.md", encode(rel))));
    }

    /// Drafts left by a run that did not finish saving: (path, text).
    pub fn drafts(&self) -> Vec<(String, String)> {
        fs::read_dir(self.meta("drafts"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let rel = decode_name(name.strip_suffix(".md")?);
                let text = fs::read_to_string(e.path()).ok()?;
                Some((rel, text))
            })
            .collect()
    }

    // -- templates --------------------------------------------------------

    pub fn template(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.meta("templates").join(format!("{name}.md"))).ok()
    }

    pub fn templates(&self) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(self.meta("templates"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                e.file_name()
                    .to_string_lossy()
                    .strip_suffix(".md")
                    .map(str::to_owned)
            })
            .collect();
        out.sort();
        out
    }

    // -- properties and tasks ---------------------------------------------

    /// Rewrites a note that is still at `expected` with `f`, which refuses
    /// with a reason. Every property and task edit goes through here.
    pub fn edit(
        &self,
        rel: &str,
        expected: Rev,
        f: impl FnOnce(&str) -> Result<String, String>,
    ) -> Result<Rev, SaveError> {
        let doc = self.read(rel)?;
        if doc.rev != expected {
            return Err(SaveError::Conflict { disk: Some(doc) });
        }
        let text = f(&doc.text).map_err(|e| SaveError::Io(io::Error::other(e)))?;
        self.save(rel, &text, Some(expected))
    }

    /// Sets one frontmatter key of a note that is still at `expected`.
    pub fn set_property(
        &self,
        rel: &str,
        key: &str,
        value: &md::Value,
        expected: Rev,
    ) -> Result<Rev, SaveError> {
        self.edit(rel, expected, |t| md::set_field(t, key, value))
    }

    pub fn remove_property(&self, rel: &str, key: &str, expected: Rev) -> Result<Rev, SaveError> {
        self.edit(rel, expected, |t| md::remove_field(t, key))
    }

    pub fn rename_property(
        &self,
        rel: &str,
        from: &str,
        to: &str,
        expected: Rev,
    ) -> Result<Rev, SaveError> {
        self.edit(rel, expected, |t| md::rename_field(t, from, to))
    }

    pub fn toggle_task(&self, rel: &str, line: usize, expected: Rev) -> Result<Rev, SaveError> {
        self.edit(rel, expected, |t| {
            md::toggle_task(t, line).ok_or_else(|| "no checkbox on that line".into())
        })
    }

    pub fn set_task_remind(
        &self,
        rel: &str,
        line: usize,
        at: Option<&str>,
        expected: Rev,
    ) -> Result<Rev, SaveError> {
        self.edit(rel, expected, |t| {
            md::set_task_remind(t, line, at).ok_or_else(|| "no checkbox on that line".into())
        })
    }

    // -- backup -----------------------------------------------------------

    /// Copies notes, assets, views, templates and history to a new folder
    /// under `dest` (outside the vault), writes a manifest and reads every
    /// copy back against it.
    pub fn backup(&self, dest: &Path) -> io::Result<BackupReport> {
        let canon_root = fs::canonicalize(&self.root)?;
        fs::create_dir_all(dest)?;
        if fs::canonicalize(dest)?.starts_with(&canon_root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the backup folder must be outside the vault",
            ));
        }
        let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
        let mut dir = dest.join(format!("{}-{stamp}", self.name()));
        let mut n = 2;
        while dir.exists() {
            dir = dest.join(format!("{}-{stamp}-{n}", self.name()));
            n += 1;
        }
        let mut files = Vec::new();
        self.walk(&self.root, "", &canon_root, &mut |rel, _| {
            files.push(rel.to_owned())
        });
        // Other apps' settings travel with the notes (an Obsidian vault keeps its own).
        for dir in [".obsidian"] {
            collect_files(&self.root.join(dir), dir, &mut files);
        }
        for sub in [
            "views",
            "templates",
            "history",
            "config.json",
            "favorites.json",
        ] {
            let p = self.meta(sub);
            if p.is_file() {
                files.push(format!("{META}/{sub}"));
            } else {
                let mut inner = Vec::new();
                collect_files(&p, &format!("{META}/{sub}"), &mut inner);
                files.extend(inner);
            }
        }
        let mut manifest = Vec::new();
        let mut report = BackupReport {
            dir: dir.clone(),
            ..BackupReport::default()
        };
        for rel in &files {
            let bytes = fs::read(self.root.join(rel))?;
            let to = dir.join(rel);
            fs::create_dir_all(to.parent().expect("has parent"))?;
            fs::write(&to, &bytes)?;
            report.files += 1;
            report.bytes += bytes.len() as u64;
            manifest.push(serde_json::json!({ "path": rel, "len": bytes.len(), "fnv64": format!("{:016x}", text::fnv64(&bytes)) }));
        }
        let manifest =
            serde_json::json!({ "vault": self.name(), "created_ms": now_ms(), "files": manifest });
        write_atomic(
            &dir.join("corvi-backup.json"),
            serde_json::to_string_pretty(&manifest)?.as_bytes(),
        )?;
        report.mismatched = verify_backup(&dir)?;
        Ok(report)
    }
}

/// Reads a backup's manifest and returns the paths whose copy is missing or differs.
pub fn verify_backup(dir: &Path) -> io::Result<Vec<String>> {
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("corvi-backup.json"))?)?;
    let mut bad = Vec::new();
    for f in manifest["files"].as_array().into_iter().flatten() {
        let rel = f["path"].as_str().unwrap_or_default();
        let ok = fs::read(dir.join(rel)).is_ok_and(|b| {
            format!("{:016x}", text::fnv64(&b)) == f["fnv64"].as_str().unwrap_or_default()
        });
        if !ok {
            bad.push(rel.to_owned());
        }
    }
    Ok(bad)
}

/// What differs between two folders, file by file (all files, hidden ones
/// too; paths compared after Unicode NFC, so an NFD copy is not a change).
#[derive(Debug, Default, PartialEq)]
pub struct CompareReport {
    pub same: usize,
    pub notes: usize,
    pub assets: usize,
    pub only_in_source: Vec<String>,
    pub only_in_copy: Vec<String>,
    pub changed: Vec<String>,
}

impl CompareReport {
    pub fn matches(&self) -> bool {
        self.only_in_source.is_empty() && self.only_in_copy.is_empty() && self.changed.is_empty()
    }
}

/// Compares a vault with its copy or export. Corvi's own bookkeeping
/// (`.notes/drafts`, `.notes/trash`, a backup manifest) and OS litter are left out.
pub fn compare(source: &Path, copy: &Path) -> io::Result<CompareReport> {
    let skip = |rel: &str| {
        rel == "corvi-backup.json"
            || rel == format!("{META}/lock")
            || rel.rsplit('/').next() == Some(".DS_Store")
            || [
                format!("{META}/drafts/"),
                format!("{META}/trash/"),
                format!("{META}/cache/"),
            ]
            .iter()
            .any(|p| rel.starts_with(p.as_str()))
    };
    let files = |root: &Path| -> io::Result<std::collections::BTreeMap<String, PathBuf>> {
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} is not a folder", root.display()),
            ));
        }
        let mut rels = Vec::new();
        collect_files(root, "", &mut rels);
        Ok(rels
            .into_iter()
            .filter(|r| !skip(r))
            .map(|r| (text::nfc(&r), root.join(&r)))
            .collect())
    };
    let (a, b) = (files(source)?, files(copy)?);
    let mut r = CompareReport::default();
    for (rel, pa) in &a {
        match b.get(rel) {
            None => r.only_in_source.push(rel.clone()),
            Some(pb) if fs::read(pa)? != fs::read(pb)? => r.changed.push(rel.clone()),
            Some(_) => {
                r.same += 1;
                if rel.ends_with(".md") {
                    r.notes += 1
                } else {
                    r.assets += 1
                }
            }
        }
    }
    r.only_in_copy = b.keys().filter(|k| !a.contains_key(*k)).cloned().collect();
    Ok(r)
}

pub fn fill_template(template: &str, date: &str, title: &str) -> String {
    let now = Local::now();
    template
        .replace("{{date}}", date)
        .replace("{{title}}", title)
        .replace("{{time}}", &now.format("%H:%M").to_string())
        .replace("{{week}}", &now.format("%G-W%V").to_string())
        .replace("{{month}}", &now.format("%Y-%m").to_string())
}

fn decode(bytes: &[u8]) -> io::Result<Doc> {
    let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = std::str::from_utf8(body).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "not UTF-8 text; open it in another editor",
        )
    })?;
    Ok(Doc {
        text: text.to_owned(),
        rev: Rev::of(bytes),
    })
}

fn mtime_ns(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as i64)
}

/// Temp file in the same folder, flushed, permissions kept, renamed over.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(".{name}.corvi-{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        if let Ok(meta) = fs::metadata(path) {
            let _ = fs::set_permissions(&tmp, meta.permissions());
        }
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn collect_files(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        match e.file_type() {
            Ok(t) if t.is_dir() => collect_files(&e.path(), &rel, out),
            Ok(t) if t.is_file() => out.push(rel),
            _ => {}
        }
    }
}

fn remove_empty_dirs(dir: &Path) -> io::Result<()> {
    for e in fs::read_dir(dir)?.flatten() {
        if e.file_type()?.is_dir() {
            remove_empty_dirs(&e.path())?;
        }
    }
    fs::remove_dir(dir)
}

/// Where `path` is once the note or folder `from` is at `to`: itself, a place
/// in it (`note.md#heading`) or something under it. None: it did not move.
pub fn moved_path(path: &str, from: &str, to: &str) -> Option<String> {
    let rest = path.strip_prefix(from)?;
    (rest.is_empty() || rest.starts_with(['/', '#'])).then(|| format!("{to}{rest}"))
}

fn encode(rel: &str) -> String {
    rel.replace('%', "%25").replace('/', "%2F")
}

fn decode_name(s: &str) -> String {
    s.replace("%2F", "/").replace("%25", "%")
}

/// A file name that is valid on macOS, Windows, Linux, iOS and Android.
pub fn sanitize_name(title: &str) -> String {
    let mut s: String = text::nfc(title.trim())
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|#^[]"#.contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_end_matches(['.', ' ']).trim_start_matches('.');
    let mut s: String = s.chars().take(120).collect();
    let reserved = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3",
    ];
    if reserved.contains(&s.to_uppercase().as_str()) {
        s.push('_');
    }
    if s.is_empty() {
        "Không tên".into()
    } else {
        s
    }
}

/// Problems a path would have on another platform (for imports).
pub fn portability_issues(rel: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    for part in rel.split('/') {
        if part
            .chars()
            .any(|c| r#"\:*?"<>|"#.contains(c) || c.is_control())
        {
            out.push("ký tự không hợp lệ trên Windows");
        }
        if part.ends_with('.') || part.ends_with(' ') {
            out.push("tên kết thúc bằng dấu chấm hoặc khoảng trắng");
        }
        let stem = part.split('.').next().unwrap_or("").to_uppercase();
        if ["CON", "PRN", "AUX", "NUL", "COM1", "LPT1"].contains(&stem.as_str()) {
            out.push("tên dành riêng của Windows");
        }
    }
    if rel.len() > 240 {
        out.push("đường dẫn quá dài");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn temp_vault(name: &str) -> (PathBuf, Vault) {
        let dir = std::env::temp_dir().join(format!(
            "corvi-test-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        let v = Vault::open(&dir).unwrap();
        (dir, v)
    }

    #[test]
    fn save_checks_revision_and_keeps_both_versions() {
        let (_d, v) = temp_vault("rev");
        let r1 = v.save("a.md", "one", None).unwrap();
        assert!(matches!(
            v.save("a.md", "x", None),
            Err(SaveError::Conflict { .. })
        ));
        let r2 = v.save("a.md", "two", Some(r1)).unwrap();
        // Someone else writes.
        fs::write(v.abs("a.md").unwrap(), "outside").unwrap();
        match v.save("a.md", "mine", Some(r2)) {
            Err(SaveError::Conflict { disk: Some(d) }) => assert_eq!(d.text, "outside"),
            other => panic!("{other:?}"),
        }
        assert_eq!(v.read("a.md").unwrap().text, "outside");
    }

    #[test]
    fn keeps_bom_and_crlf_and_untouched_bytes() {
        let (_d, v) = temp_vault("bytes");
        let raw = b"\xEF\xBB\xBF# T\r\nline\r\n";
        fs::write(v.abs("b.md").unwrap(), raw).unwrap();
        let doc = v.read("b.md").unwrap();
        assert_eq!(doc.text, "# T\r\nline\r\n");
        v.save("b.md", "# T\nline\nmore\n", Some(doc.rev)).unwrap();
        assert_eq!(
            fs::read(v.abs("b.md").unwrap()).unwrap(),
            b"\xEF\xBB\xBF# T\r\nline\r\nmore\r\n"
        );
    }

    #[test]
    fn refuses_paths_outside() {
        let (_d, v) = temp_vault("paths");
        assert!(v.abs("../x.md").is_err());
        assert!(v.abs("/etc/passwd").is_err());
        assert!(v.save("a/../../x.md", "x", None).is_err());
    }

    #[test]
    fn trash_restore_does_not_overwrite() {
        let (_d, v) = temp_vault("trash");
        v.save("n.md", "old", None).unwrap();
        let e = v.trash("n.md").unwrap();
        assert!(!v.exists("n.md"));
        v.save("n.md", "new", None).unwrap();
        let back = v.restore(&e).unwrap();
        assert_eq!(back, "n 2.md");
        assert_eq!(v.read("n.md").unwrap().text, "new");
        assert_eq!(v.read("n 2.md").unwrap().text, "old");
        assert!(v.list_trash().is_empty());
    }

    #[test]
    fn a_folder_goes_to_the_trash_and_back_whole() {
        let (d, v) = temp_vault("trash-folder");
        v.save("P/Q/a.md", "a", None).unwrap();
        v.save("P/Q/R/b.md", "b", None).unwrap();
        fs::create_dir_all(d.join("P/Q/Trống")).unwrap();
        v.trash("P/Q").unwrap();
        assert!(!v.exists("P/Q") && v.exists("P"));
        let list = v.list_trash();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].path.as_str(), list[0].files), ("P/Q", 2));
        // Its place is taken: beside it, never into it.
        v.save("P/Q/a.md", "new", None).unwrap();
        assert_eq!(v.restore(&list[0]).unwrap(), "P/Q 2");
        assert_eq!(v.read("P/Q/a.md").unwrap().text, "new");
        assert_eq!(v.read("P/Q 2/R/b.md").unwrap().text, "b");
        assert!(d.join("P/Q 2/Trống").is_dir());
        assert!(v.list_trash().is_empty());
    }

    #[test]
    fn history_and_restore_make_a_new_version() {
        let (_d, v) = temp_vault("hist");
        let r = v.save("h.md", "v1", None).unwrap();
        v.save("h.md", "v2", Some(r)).unwrap();
        let h = v.history("h.md");
        assert_eq!(h.len(), 1);
        assert_eq!(v.read_version(&h[0]).unwrap(), "v1");
        v.restore_version("h.md", &h[0]).unwrap();
        assert_eq!(v.read("h.md").unwrap().text, "v1");
        assert_eq!(v.history("h.md").len(), 2);
    }

    #[test]
    fn unnamed_notes_and_empty_folders() {
        let (d, v) = temp_vault("untitled");
        let a = v.create_untitled("").unwrap();
        let b = v.create_untitled("").unwrap();
        assert!(
            a != b && !a.contains('/') && a.starts_with("Untitled "),
            "{a} {b}"
        );
        for p in [&a, &b] {
            let title = md::parse("Dòng đầu", p.trim_end_matches(".md")).title;
            assert_eq!(title, "Dòng đầu", "{p}");
        }
        assert_eq!(v.create_folder(" Dự án / Quý: 1 ").unwrap(), "Dự án/Quý 1");
        assert!(v.create_folder("..").is_ok_and(|f| f == "Không tên"));
        let c = v.create_untitled("Dự án/Quý 1").unwrap();
        assert!(c.starts_with("Dự án/Quý 1/Untitled "));
        fs::create_dir_all(d.join("attachments/ảnh")).unwrap();
        fs::write(d.join("attachments/ảnh/i.png"), [0u8]).unwrap();
        assert_eq!(v.folders(), ["Dự án", "Dự án/Quý 1", "Không tên"]);
    }

    #[test]
    fn second_open_is_read_only() {
        let (d, v) = temp_vault("lock");
        assert!(!v.read_only());
        let second = Vault::open(&d).unwrap();
        assert!(second.read_only());
        assert!(matches!(
            second.save("x.md", "x", None),
            Err(SaveError::ReadOnly)
        ));
    }

    #[test]
    fn backup_round_trips_and_detects_damage() {
        let (d, v) = temp_vault("backup");
        v.save("Projects/p.md", "# P", None).unwrap();
        fs::create_dir_all(d.join("assets")).unwrap();
        fs::write(d.join("assets/i.png"), [0u8, 1, 2]).unwrap();
        let dest = d.with_extension("backups");
        let r = v.backup(&dest).unwrap();
        assert_eq!(r.files, 2);
        assert!(r.mismatched.is_empty());
        fs::write(r.dir.join("Projects/p.md"), "tampered").unwrap();
        assert_eq!(verify_backup(&r.dir).unwrap(), ["Projects/p.md"]);
        assert!(v.backup(&d.join("inside")).is_err());
    }

    #[test]
    fn an_obsidian_copy_exports_whole_and_compares_clean() {
        let (d, v) = temp_vault("obsidian");
        v.save("Notes/a.md", "# A [[b]]", None).unwrap();
        fs::create_dir_all(d.join(".obsidian/plugins/x")).unwrap();
        fs::write(d.join(".obsidian/app.json"), "{}").unwrap();
        fs::write(d.join(".obsidian/plugins/x/data.json"), "{\"k\":1}").unwrap();
        fs::create_dir_all(d.join("assets")).unwrap();
        fs::write(d.join("assets/i.png"), [9u8, 8, 7]).unwrap();
        let r = v.backup(&d.with_extension("exports")).unwrap();
        let report = compare(&d, &r.dir).unwrap();
        assert!(report.matches(), "{report:?}");
        assert_eq!((report.notes, report.assets), (1, 3));
        // A change on either side is named, not hidden.
        fs::write(r.dir.join("Notes/a.md"), "# A edited").unwrap();
        fs::remove_file(r.dir.join(".obsidian/app.json")).unwrap();
        fs::write(r.dir.join("new.md"), "").unwrap();
        let report = compare(&d, &r.dir).unwrap();
        assert_eq!(report.changed, ["Notes/a.md"]);
        assert_eq!(report.only_in_source, [".obsidian/app.json"]);
        assert_eq!(report.only_in_copy, ["new.md"]);
    }

    #[test]
    fn list_skips_hidden_meta_and_excluded() {
        let (d, v) = temp_vault("list");
        v.save("a.md", "", None).unwrap();
        v.save(".hidden/b.md", "", None).unwrap();
        v.save("Archive/c.md", "", None).unwrap();
        v.write_draft("a.md", "draft").unwrap();
        fs::write(
            d.join(META).join("config.json"),
            r#"{"exclude":["Archive/"]}"#,
        )
        .unwrap();
        drop(v);
        let v = Vault::open(&d).unwrap();
        let paths: Vec<_> = v.list().into_iter().map(|e| e.path).collect();
        assert_eq!(paths, ["a.md"]);
        assert_eq!(v.drafts(), [("a.md".to_owned(), "draft".to_owned())]);
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_name("a/b:c?"), "a b c");
        assert_eq!(sanitize_name("con"), "con_");
        assert_eq!(sanitize_name("  ..  "), "Không tên");
        assert!(!portability_issues("x/aux.md").is_empty());
    }
}
