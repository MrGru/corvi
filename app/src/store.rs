//! The app's state and the only code that talks to the core. The vault and
//! index sit behind one mutex and are used on blocking threads; the engine
//! thread only ever awaits results and writes signals.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use corvi_core::{
    Index, Rev, SaveError, Vault,
    index::{Hit, LinkRow, NoteRow, Resolved, TaskRow},
    md::{self, Heading},
    vault::{TrashEntry, Version},
    views::{self, Record, ViewDef},
};
use nsh_core::prelude::*;

pub struct Engine {
    pub vault: Vault,
    pub index: Index,
}

pub type Shared = Arc<Mutex<Engine>>;

/// Runs `f` with the engine on a blocking thread.
pub async fn with_engine<R: Send + 'static>(
    engine: Shared,
    f: impl FnOnce(&mut Engine) -> R + Send + 'static,
) -> R {
    blocking(move || f(&mut engine.lock().unwrap_or_else(|e| e.into_inner())))
        .await
        .expect("engine task panicked")
}

#[derive(Debug, Clone, PartialEq)]
pub enum SaveState {
    Saved,
    Dirty,
    Saving,
    /// The file changed on disk; `disk` is what is there now.
    Conflict(Option<String>),
    Error(SharedString),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overlay {
    #[default]
    None,
    Switcher,
    Palette,
    Capture,
    History,
    Trash,
    Rename,
    Template,
    Settings,
    /// Cut a section of the open note into a note of its own.
    Extract,
    /// Merge another note into the open one.
    Merge,
    /// Name and save the layout.
    SaveWorkspace,
    /// Switch to a saved layout.
    Workspaces,
    /// The shortcuts, to change.
    Keys,
}

/// How notes look; kept between runs.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// "system", "light" or "dark".
    pub appearance: String,
    pub font_size: f32,
    /// A narrow column of text, or the whole pane.
    pub wide: bool,
    pub wrap: bool,
    /// The system's spelling corrections while writing prose (never in
    /// code blocks or the Markdown source). Off by default: they can fight
    /// a Vietnamese input method.
    pub spellcheck: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            appearance: "system".into(),
            font_size: 15.0,
            wide: false,
            wrap: true,
            spellcheck: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Main {
    #[default]
    Note,
    Search,
    Tasks,
    View(String),
    Unresolved,
    Properties,
}

/// The note in the editor: its text when loaded and the revision on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub path: String,
    pub text: String,
    /// Bumped on every (re)load, so the editor is made afresh.
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Inspector {
    pub outline: Vec<Heading>,
    pub props: Vec<(String, md::Value)>,
    pub yaml_error: Option<String>,
    pub backlinks: Vec<LinkRow>,
    /// Lines that name the note without linking to it.
    pub mentions: Vec<LinkRow>,
    pub outgoing: Vec<(String, usize, Resolved)>,
    /// When the file was created and last changed, local time.
    pub times: Option<(String, String)>,
    /// The values each of the note's properties holds across the vault,
    /// most used first: a select's choices.
    pub choices: Vec<(String, Vec<String>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub text: SharedString,
    pub error: bool,
    pub id: u64,
}

/// `Copy`: closures capture it as they do a signal.
#[derive(Clone, Copy)]
pub struct Store {
    /// The app's root: tasks and timers live under it, not under the view
    /// that started them (a dialog that closes must not cancel its save).
    owner: Owner,
    engine: Stored<Option<Shared>>,
    pub vault_name: Signal<Option<SharedString>>,
    pub vault_root: Signal<Option<PathBuf>>,
    pub read_only: Signal<bool>,
    pub notes: Signal<Vec<NoteRow>>,
    pub tags: Signal<Vec<(String, usize)>>,
    pub views: Signal<Vec<(String, Result<ViewDef, String>)>>,
    pub indexing: Signal<Option<(usize, usize)>>,
    pub loaded: Signal<Option<Loaded>>,
    pub tabs: Signal<Vec<String>>,
    /// Tabs kept first and not closed by Close Tab (kept per vault).
    pub pinned: Signal<Vec<String>>,
    pub save_state: Signal<SaveState>,
    pub inspector: Signal<Inspector>,
    pub overlay: Signal<Overlay>,
    pub main: Signal<Main>,
    pub notice: Signal<Option<Notice>>,
    pub drafts: Signal<Vec<(String, String)>>,
    pub collapsed: Signal<std::collections::BTreeSet<String>>,
    /// Narrow layout: whether the editor is the page shown (else the list).
    pub show_editor: Signal<bool>,
    pub sidebar_open: Signal<bool>,
    pub inspector_open: Signal<bool>,
    pub search_query: Signal<String>,
    pub reading: Signal<bool>,
    /// Editing the note's Markdown source instead of the WYSIWYG editor.
    pub source: Signal<bool>,
    pub finding: Signal<bool>,
    pub find_query: Signal<String>,
    /// What the editor found: (count, current).
    pub found: Signal<Option<(u32, Option<u32>)>>,
    pub favorites: Signal<Vec<String>>,
    pub settings: Signal<Settings>,
    pub words: Signal<Counts>,
    pub can_back: Signal<bool>,
    /// Notes opened lately, newest first (kept per vault).
    pub recent: Signal<Vec<String>>,
    pub can_forward: Signal<bool>,
    /// A `corvi://` link that writes, waiting for the person's yes.
    pub pending_link: Signal<Option<corvi_core::convert::DeepLink>>,
    /// The heading line the Extract dialog starts on.
    pub extract_line: Signal<Option<usize>>,
    /// Bumped when a note's folds change, for the outline's markers.
    pub fold_rev: Signal<u64>,
    /// The note in the second pane; it stays while the main pane moves on.
    pub side: Signal<Option<String>>,
    /// Bumped each time the lists are read again from the index (after a
    /// reindex), for what shows index results live (embedded views).
    pub index_rev: Signal<u64>,
    /// The second pane under the first instead of beside it.
    pub side_below: Signal<bool>,
    back: Stored<Vec<String>>,
    /// `#heading` or `#^block` to go to once the note being opened shows.
    anchor: Stored<Option<String>>,
    forward: Stored<Vec<String>>,
    closed: Stored<Vec<String>>,
    errors: Stored<Vec<String>>,
    /// The editor of the open note, for edits made elsewhere (a checkbox in
    /// the tasks list, a card moved on a board) to join its undo history.
    pub editor: ComponentRef<nsh_base::Editor>,
    /// The WYSIWYG editor's session while it is the one shown; replace it
    /// with [`Store::set_rich`], which keeps what it holds.
    pub rich: Stored<Option<nsh_base::rich_editor::view::EditorSession>>,
    // Not displayed: the editor's latest text and the save machinery.
    text: Stored<String>,
    /// The WYSIWYG editor changed since `text` was last written from it:
    /// its Markdown is made when read ([`Store::sync_rich`]), not per key.
    rich_stale: Stored<bool>,
    rev: Stored<Option<Rev>>,
    save_timer: Stored<Option<Spawned<()>>>,
    dirty_since: Stored<Option<f64>>,
    saving: Stored<bool>,
    reindexing: Stored<bool>,
    reindex_again: Stored<bool>,
    generation: Stored<u64>,
    notice_id: Stored<u64>,
}

pub fn store() -> Store {
    use_context::<Store>().expect("the root provides the store")
}

const SAVE_DEBOUNCE: Duration = Duration::from_millis(300);
const SAVE_MAX_WAIT_MS: f64 = 2000.0;
const LAST_VAULT: &str = "corvi.last-vault";
const SETTINGS: &str = "corvi.settings";
const FAVORITES: &str = "favorites.json";
const WORKSPACES: &str = "workspaces.json";

/// A saved layout: the tabs, the notes in the panes and which bars show.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub name: String,
    pub tabs: Vec<String>,
    pub open: Option<String>,
    pub side: Option<String>,
    pub side_below: bool,
    pub sidebar: bool,
    pub inspector: bool,
}

/// Words and characters of the body (frontmatter left out); a character is
/// what a person sees, so line breaks and tabs do not count.
pub fn counts(text: &str) -> Counts {
    let body = md::split_frontmatter(text).1;
    Counts {
        words: body
            .split_whitespace()
            .filter(|w| w.chars().any(char::is_alphanumeric))
            .count(),
        chars: body.chars().filter(|c| !c.is_control()).count(),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Counts {
    pub words: usize,
    pub chars: usize,
}

impl Counts {
    /// Minutes to read at 230 words a minute (a Vietnamese word here is a
    /// syllable), at least 1 when there is anything to read.
    pub fn minutes(&self) -> usize {
        self.words.div_ceil(230)
    }
}

/// The first lines of a note's body (no frontmatter, no first H1), at
/// most about 400 characters.
fn preview_of(text: &str) -> String {
    let body = md::split_frontmatter(text).1;
    let mut out = String::new();
    for l in body
        .lines()
        .skip_while(|l| l.trim().is_empty() || l.starts_with("# "))
    {
        if out.chars().count() > 400 {
            out.push('…');
            break;
        }
        out.push_str(l);
        out.push('\n');
    }
    out.trim_end().to_owned()
}

fn now_ms() -> f64 {
    nsh_core::time::unix_ms()
}

impl Store {
    pub fn new() -> Self {
        Self {
            owner: Owner::current(),
            engine: stored(None),
            vault_name: signal(None),
            vault_root: signal(None),
            read_only: signal(false),
            notes: signal(Vec::new()),
            tags: signal(Vec::new()),
            views: signal(Vec::new()),
            indexing: signal(None),
            loaded: signal(None),
            tabs: signal(Vec::new()),
            pinned: signal(Vec::new()),
            save_state: signal(SaveState::Saved),
            inspector: signal(Inspector::default()),
            overlay: signal(Overlay::None),
            main: signal(Main::Note),
            notice: signal(None),
            drafts: signal(Vec::new()),
            collapsed: signal(Default::default()),
            show_editor: signal(false),
            sidebar_open: signal(true),
            inspector_open: signal(true),
            search_query: signal(String::new()),
            reading: signal(false),
            source: signal(false),
            finding: signal(false),
            find_query: signal(String::new()),
            found: signal(None),
            favorites: signal(Vec::new()),
            settings: signal(
                nsh_core::storage::Storage::get_item(SETTINGS)
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default(),
            ),
            words: signal(Counts::default()),
            can_back: signal(false),
            recent: signal(Vec::new()),
            can_forward: signal(false),
            pending_link: signal(None),
            extract_line: signal(None),
            fold_rev: signal(0),
            side: signal(None),
            index_rev: signal(0),
            side_below: signal(false),
            back: stored(Vec::new()),
            anchor: stored(None),
            forward: stored(Vec::new()),
            closed: stored(Vec::new()),
            errors: stored(Vec::new()),
            editor: component_ref::<nsh_base::Editor>(),
            rich: stored(None),
            text: stored(String::new()),
            rich_stale: stored(false),
            rev: stored(None),
            save_timer: stored(None),
            dirty_since: stored(None),
            saving: stored(false),
            reindexing: stored(false),
            reindex_again: stored(false),
            generation: stored(0),
            notice_id: stored(0),
        }
    }

    /// Runs `future` under the app's root, whatever view asked for it.
    pub fn spawn(&self, future: impl std::future::Future<Output = ()> + 'static) -> Spawned<()> {
        self.owner.run(|| spawn(future))
    }

    pub fn engine(&self) -> Option<Shared> {
        self.engine.get()
    }

    pub fn open_path(&self) -> Option<String> {
        self.loaded.with(|l| l.as_ref().map(|l| l.path.clone()))
    }

    /// The open note's text as last typed.
    pub fn current_text(&self) -> String {
        self.sync_rich();
        self.text.get()
    }

    /// The vault's saved layouts (`.notes/workspaces.json`).
    pub async fn workspaces(&self) -> Vec<Workspace> {
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        with_engine(engine, |e| {
            std::fs::read_to_string(
                e.vault
                    .root()
                    .join(corvi_core::vault::META)
                    .join(WORKSPACES),
            )
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
        })
        .await
    }

    async fn write_workspaces(&self, all: Vec<Workspace>) -> Result<(), String> {
        let Some(engine) = self.engine() else {
            return Ok(());
        };
        with_engine(engine, move |e| {
            let file = e
                .vault
                .root()
                .join(corvi_core::vault::META)
                .join(WORKSPACES);
            corvi_core::vault::write_atomic(
                &file,
                serde_json::to_string_pretty(&all)
                    .unwrap_or_default()
                    .as_bytes(),
            )
            .map_err(|e| e.to_string())
        })
        .await
    }

    /// Saves the layout as `name`, over one of that name.
    pub fn save_workspace(&self, name: String) {
        let this = *self;
        let ws = Workspace {
            name: name.clone(),
            tabs: self.tabs.get_untracked(),
            open: self.open_path(),
            side: self.side.get_untracked(),
            side_below: self.side_below.get_untracked(),
            sidebar: self.sidebar_open.get_untracked(),
            inspector: self.inspector_open.get_untracked(),
        };
        self.spawn(async move {
            let mut all = this.workspaces().await;
            all.retain(|w| w.name != name);
            all.push(ws);
            match this.write_workspaces(all).await {
                Ok(()) => this.say(format!("Đã lưu workspace “{name}”."), false),
                Err(e) => this.say(format!("Không lưu được workspace: {e}"), true),
            }
        });
    }

    /// Switches to the saved layout `name`; notes gone since are left out.
    pub fn open_workspace(&self, name: String) {
        let this = *self;
        self.spawn(async move {
            let Some(ws) = this.workspaces().await.into_iter().find(|w| w.name == name) else {
                return;
            };
            // On disk now, not as the index last saw it.
            let Some(engine) = this.engine() else { return };
            let wanted: Vec<String> = ws
                .tabs
                .iter()
                .chain(&ws.side)
                .chain(&ws.open)
                .cloned()
                .collect();
            let here: Vec<String> = with_engine(engine, move |e| {
                wanted
                    .into_iter()
                    .filter(|p| e.vault.root().join(p).is_file())
                    .collect()
            })
            .await;
            let exists = |p: &String| here.contains(p);
            let tabs: Vec<String> = ws.tabs.iter().filter(|p| exists(p)).cloned().collect();
            let missing = ws.tabs.len() - tabs.len();
            this.sidebar_open.set(ws.sidebar);
            this.inspector_open.set(ws.inspector);
            this.side_below.set(ws.side_below);
            this.side.set(ws.side.filter(|p| exists(p)));
            this.main.set(Main::Note);
            this.tabs.set(tabs.clone());
            match ws
                .open
                .filter(|p| exists(p))
                .or_else(|| tabs.first().cloned())
            {
                Some(p) => this.open(p),
                None => this.say("Các note của workspace này không còn.", false),
            }
            if missing > 0 {
                this.say(
                    format!("Workspace “{name}”: bỏ qua {missing} note không còn trong kho."),
                    false,
                );
            }
        });
    }

    /// A note's whole text: the open note's as last typed, else the file's.
    pub async fn note_text(&self, path: String) -> Option<String> {
        if self.open_path().as_deref() == Some(path.as_str()) {
            return Some(self.current_text());
        }
        let engine = self.engine()?;
        with_engine(engine, move |e| e.vault.read(&path).ok().map(|d| d.text)).await
    }

    /// A note's title and the start of its body, for a hover preview.
    pub async fn preview(&self, path: String) -> Option<(String, String)> {
        if self.open_path().as_deref() == Some(path.as_str()) {
            let t = self.current_text();
            return Some((path, preview_of(&t)));
        }
        let engine = self.engine()?;
        with_engine(engine, move |e| {
            let text = e.vault.read(&path).ok()?.text;
            let title = e.index.title(&path).unwrap_or_else(|| path.clone());
            Some((title, preview_of(&text)))
        })
        .await
    }

    /// Reads the open note's text as last typed.
    pub fn text_with<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        self.sync_rich();
        self.text.with(|t| f(t))
    }

    /// Writes the WYSIWYG editor's document into `text` if it changed since.
    fn sync_rich(&self) {
        if !self.rich_stale.get() {
            return;
        }
        self.rich_stale.replace(false);
        if let Some(s) = self.rich.get() {
            let body = crate::rich::body(&s);
            self.text.with(|t| {
                let fm_end = md::split_frontmatter(t).0.len();
                t.replace_range(fm_end.., &body);
            });
        }
    }

    /// Shows `session` as the WYSIWYG editor (or none), keeping what the
    /// one shown before held.
    pub fn set_rich(&self, session: Option<nsh_base::rich_editor::view::EditorSession>) {
        self.sync_rich();
        self.rich.replace(session);
    }

    /// Line `n` (from 0) of the open note as last typed.
    pub fn line(&self, n: usize) -> Option<String> {
        self.sync_rich();
        self.text.with(|t| t.lines().nth(n).map(str::to_owned))
    }

    /// A short message at the bottom; it goes after a few seconds.
    pub fn say(&self, text: impl Into<SharedString>, error: bool) {
        let id = self.notice_id.with(|n| {
            *n += 1;
            *n
        });
        let text: SharedString = text.into();
        if error {
            log::warn!("{text}");
            self.errors.with(|e| {
                e.push(format!("{} {text}", chrono::Local::now().format("%F %T")));
                let n = e.len().saturating_sub(50);
                e.drain(..n);
            });
        }
        self.notice.set(Some(Notice { text, error, id }));
        let notice = self.notice;
        self.owner.run(|| {
            set_timeout(Duration::from_secs(if error { 8 } else { 4 }), move || {
                if notice.with_untracked(|n| n.as_ref().is_some_and(|n| n.id == id)) {
                    notice.set(None);
                }
            })
        });
    }

    // -- vault ------------------------------------------------------------

    /// The vault opened last time, if any.
    /// `CORVI_VAULT` (benchmarks, scripted runs) wins over the remembered one.
    pub fn last_vault() -> Option<PathBuf> {
        std::env::var_os("CORVI_VAULT")
            .map(PathBuf::from)
            .or_else(|| nsh_core::storage::Storage::get_item(LAST_VAULT).map(PathBuf::from))
            .filter(|p| p.is_dir())
    }

    /// Where Corvi keeps the index of a vault: the app's cache, one per vault.
    fn index_path(root: &std::path::Path) -> PathBuf {
        let base = cache_dir_for_index()
            .unwrap_or_else(|| root.join(corvi_core::vault::META).join("cache"));
        let key = corvi_core::text::fnv64(root.to_string_lossy().as_bytes());
        base.join(format!("index-{key:016x}.sqlite"))
    }

    /// Opens a vault folder: the file list at once, the index in the background.
    pub fn open_vault(&self, root: PathBuf) {
        let this = *self;
        let index_path = Self::index_path(&root);
        self.spawn(async move {
            let opened = blocking({
                let root = root.clone();
                move || -> Result<Engine, String> {
                    let vault = Vault::open(&root).map_err(|e| e.to_string())?;
                    let index = Index::open(&index_path)
                        .or_else(|_| {
                            // A damaged cache is thrown away and rebuilt.
                            let _ = std::fs::remove_file(&index_path);
                            Index::open(&index_path)
                        })
                        .map_err(|e| e.to_string())?;
                    Ok(Engine { vault, index })
                }
            })
            .await
            .expect("open task");
            let engine = match opened {
                Ok(e) => e,
                Err(e) => {
                    this.say(format!("Không mở được kho: {e}"), true);
                    return;
                }
            };
            let name = engine.vault.name();
            let read_only = engine.vault.read_only();
            let shared: Shared = Arc::new(Mutex::new(engine));
            this.engine.replace(Some(shared.clone()));
            let _ = nsh_core::storage::Storage::set_item(
                LAST_VAULT,
                root.to_string_lossy().to_string(),
            );
            batch(|| {
                this.vault_name.set(Some(name.into()));
                this.vault_root.set(Some(root.clone()));
                this.read_only.set(read_only);
                this.loaded.set(None);
                this.tabs.set(Vec::new());
                this.main.set(Main::Note);
            });
            if read_only {
                this.say("Kho đang mở ở một cửa sổ Corvi khác: chế độ chỉ đọc.", true);
            }
            this.refresh_lists().await;
            this.load_favorites().await;
            this.reindex().await;
            let drafts = with_engine(shared, |e| {
                e.vault
                    .drafts()
                    .into_iter()
                    .filter(|(p, t)| e.vault.read(p).map(|d| &d.text != t).unwrap_or(true))
                    .collect::<Vec<_>>()
            })
            .await;
            this.drafts.set(drafts);
            // Today's note, or the newest, so the editor is never empty.
            let first = this
                .notes
                .with_untracked(|n| n.first().map(|n| n.path.clone()));
            // Last session's tabs, else the first note; opened quietly, so the
            // page the user went to meanwhile stays.
            let session: Vec<String> = nsh_core::storage::Storage::get_item(&this.session_key())
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            let recent: Vec<String> = nsh_core::storage::Storage::get_item(&this.recent_key())
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            this.recent.set(this.notes.with_untracked(|n| {
                recent
                    .into_iter()
                    .filter(|p| n.iter().any(|r| r.path == *p))
                    .collect()
            }));
            let session: Vec<String> = this.notes.with_untracked(|n| {
                session
                    .into_iter()
                    .filter(|p| n.iter().any(|r| r.path == *p))
                    .collect()
            });
            let pinned: Vec<String> = nsh_core::storage::Storage::get_item(&this.pinned_key())
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                .unwrap_or_default();
            let pinned: Vec<String> = this.notes.with_untracked(|n| {
                pinned
                    .into_iter()
                    .filter(|p| n.iter().any(|r| r.path == *p))
                    .collect()
            });
            let first = session
                .last()
                .cloned()
                .or_else(|| pinned.first().cloned())
                .or_else(|| this.home())
                .or(first);
            this.pinned.set(pinned);
            if !session.is_empty() || this.pinned.with_untracked(|p| !p.is_empty()) {
                this.tabs.set(session);
                this.order_tabs();
            }
            if let Some(p) = first {
                if this.loaded.with_untracked(Option::is_none) {
                    this.load(p, false, false).await;
                }
            }
        });
    }

    async fn refresh_lists(&self) {
        let Some(engine) = self.engine() else { return };
        let (notes, tags, views) = with_engine(engine, |e| {
            (
                e.index.notes().unwrap_or_default(),
                e.index.tags().unwrap_or_default(),
                views::load(&e.vault),
            )
        })
        .await;
        // The index is empty on a first open: list the files themselves.
        let notes = if notes.is_empty() {
            let engine = self.engine().expect("open");
            with_engine(engine, |e| {
                e.vault
                    .list()
                    .into_iter()
                    .map(|f| NoteRow {
                        title: f
                            .path
                            .rsplit('/')
                            .next()
                            .unwrap_or("")
                            .trim_end_matches(".md")
                            .to_owned(),
                        path: f.path,
                        icon: None,
                    })
                    .collect()
            })
            .await
        } else {
            notes
        };
        batch(|| {
            self.notes.set(notes);
            self.tags.set(tags);
            self.views.set(views);
            self.index_rev.update(|r| *r += 1);
        });
    }

    /// Brings the index in line with the files, showing progress. Works in
    /// batches of 500 notes, letting go of the engine between them so saves
    /// are not held up; a call while one runs makes it go once more instead.
    pub async fn reindex(&self) {
        let Some(engine) = self.engine() else { return };
        if self.reindexing.get() {
            self.reindex_again.replace(true);
            return;
        }
        self.reindexing.replace(true);
        let mut changed = 0;
        loop {
            let mut done = 0;
            loop {
                let s = with_engine(engine.clone(), |e| {
                    e.index.sync_some(&e.vault, 500, |_, _| {})
                })
                .await;
                let Ok(s) = s else { break };
                done += s.updated;
                changed += s.updated + s.removed;
                if s.remaining == 0 {
                    break;
                }
                self.indexing.set(Some((done, done + s.remaining)));
            }
            if !self.reindex_again.replace(false) {
                break;
            }
        }
        self.indexing.set(None);
        self.reindexing.replace(false);
        if changed > 0 {
            self.refresh_lists().await;
            if let Some(p) = self.open_path() {
                self.refresh_inspector(p).await;
            }
        }
    }

    /// Looks for changes made outside Corvi. An open note that changed on
    /// disk is reloaded when it has no unsaved edits.
    pub async fn reconcile(&self) {
        let Some(engine) = self.engine() else { return };
        let open = self.open_path();
        let rev = self.rev.get();
        let (changed, disk_rev) = with_engine(engine, move |e| {
            let changed = e
                .index
                .sync(&e.vault, |_, _| {})
                .map(|s| s.updated + s.removed)
                .unwrap_or(0);
            let disk_rev = open.as_deref().map(|p| e.vault.read(p).ok().map(|d| d.rev));
            (changed, disk_rev)
        })
        .await;
        if changed > 0 {
            self.refresh_lists().await;
        }
        if let (Some(path), Some(disk)) = (self.open_path(), disk_rev) {
            let clean = self.save_state.get_untracked() == SaveState::Saved && !self.saving.get();
            match disk {
                Some(d) if Some(d) != rev && clean => self.load(path, true, false).await,
                None if clean => {
                    self.say(format!("“{path}” đã bị xóa hoặc đổi tên bên ngoài."), true);
                    self.close_note(&path);
                }
                _ => {}
            }
        }
    }

    // -- notes ------------------------------------------------------------

    /// Opens a note in the editor (saving the current one first), and
    /// remembers the one it leaves for Back.
    pub fn open(&self, path: String) {
        if let Some(current) = self.open_path().filter(|c| *c != path) {
            self.back.with(|b| {
                b.push(current);
                let n = b.len().saturating_sub(100);
                b.drain(..n);
            });
            self.forward.replace(Vec::new());
            self.nav_changed();
        }
        self.go(path);
    }

    fn nav_changed(&self) {
        self.can_back.set(self.back.with(|b| !b.is_empty()));
        self.can_forward.set(self.forward.with(|f| !f.is_empty()));
    }

    pub fn go_back(&self) {
        let Some(p) = self.back.with(Vec::pop) else {
            return;
        };
        if let Some(c) = self.open_path() {
            self.forward.with(|f| f.push(c));
        }
        self.nav_changed();
        self.go(p);
    }

    pub fn go_forward(&self) {
        let Some(p) = self.forward.with(Vec::pop) else {
            return;
        };
        if let Some(c) = self.open_path() {
            self.back.with(|b| b.push(c));
        }
        self.nav_changed();
        self.go(p);
    }

    fn recent_key(&self) -> String {
        self.session_key().replace("corvi.tabs.", "corvi.recent.")
    }

    /// Opens a note without touching Back and Forward.
    fn go(&self, path: String) {
        self.recent.update(|r| {
            r.retain(|p| *p != path);
            r.insert(0, path.clone());
            r.truncate(20);
        });
        let _ = nsh_core::storage::Storage::set_item(
            &self.recent_key(),
            serde_json::to_string(&self.recent.get_untracked()).unwrap_or_default(),
        );
        let this = *self;
        self.spawn(async move {
            this.flush().await;
            this.load(path, false, true).await;
        });
    }

    /// `reload`: the same note again (no new tab); `show`: bring the note page up.
    async fn load(&self, path: String, reload: bool, show: bool) {
        let Some(engine) = self.engine() else { return };
        let p = path.clone();
        let doc = with_engine(engine, move |e| e.vault.read(&p)).await;
        // The quiet first open (startup) never replaces a note opened meanwhile.
        if !reload && !show && self.loaded.with_untracked(Option::is_some) {
            return;
        }
        match doc {
            Ok(doc) => {
                let generation = self.generation.with(|g| {
                    *g += 1;
                    *g
                });
                self.text.replace(doc.text.clone());
                self.rich_stale.replace(false);
                self.rev.replace(Some(doc.rev));
                self.words.set(counts(&doc.text));
                batch(|| {
                    self.loaded.set(Some(Loaded {
                        path: path.clone(),
                        text: doc.text,
                        generation,
                    }));
                    self.save_state.set(SaveState::Saved);
                    if show {
                        self.main.set(Main::Note);
                        self.show_editor.set(true);
                    }
                    if !reload {
                        self.tabs.update(|t| {
                            if !t.contains(&path) {
                                t.push(path.clone());
                            }
                        });
                    }
                });
                log::info!("note shown: {path}");
                if let Some(a) = self.anchor.replace(None) {
                    // After the editor made for this note has laid out.
                    let this = *self;
                    self.spawn(async move {
                        timer(Duration::from_millis(120)).await;
                        this.jump_anchor(&a);
                    });
                }
                self.refresh_inspector(path).await;
            }
            Err(e) => self.say(format!("Không đọc được “{path}”: {e}"), true),
        }
    }

    pub(crate) async fn refresh_inspector(&self, path: String) {
        let Some(engine) = self.engine() else { return };
        let text = self.current_text();
        let p = path.clone();
        let inspector = with_engine(engine, move |e| {
            let note = md::parse(&text, &p);
            Inspector {
                outline: note.headings,
                props: note.frontmatter.fields.clone(),
                yaml_error: note.frontmatter.error,
                backlinks: e.index.backlinks(&p).unwrap_or_default(),
                mentions: e
                    .index
                    .unlinked_mentions(&e.vault, &p, 20)
                    .unwrap_or_default(),
                outgoing: e.index.outgoing(&p).unwrap_or_default(),
                times: e
                    .vault
                    .abs(&p)
                    .ok()
                    .and_then(|a| std::fs::metadata(a).ok())
                    .map(|m| {
                        let fmt = |t: std::io::Result<std::time::SystemTime>| {
                            t.ok()
                                .map(|t| {
                                    chrono::DateTime::<chrono::Local>::from(t)
                                        .format("%Y-%m-%d %H:%M")
                                        .to_string()
                                })
                                .unwrap_or_else(|| "—".into())
                        };
                        (fmt(m.created()), fmt(m.modified()))
                    }),
                choices: note
                    .frontmatter
                    .fields
                    .iter()
                    .map(|(k, _)| {
                        let vals = e.index.property_values(k).unwrap_or_default();
                        (
                            k.clone(),
                            vals.into_iter().take(20).map(|(v, _)| v).collect(),
                        )
                    })
                    .collect(),
            }
        })
        .await;
        if self.open_path().as_deref() == Some(path.as_str()) {
            self.inspector.set(inspector);
        }
    }

    /// Closes a tab, pinned or not (the note went away). Close Tab itself
    /// goes through [`Self::close_tab`].
    pub fn close_note(&self, path: &str) {
        let path = path.to_owned();
        if self.pinned.with_untracked(|p| p.contains(&path)) {
            self.pinned.update(|p| p.retain(|x| *x != path));
            self.save_pinned();
        }
        self.closed.with(|c| c.push(path.clone()));
        let this = *self;
        self.spawn(async move {
            if this.open_path().as_deref() == Some(path.as_str()) {
                this.flush().await;
            }
            let mut next = None;
            this.tabs.update(|t| {
                if let Some(i) = t.iter().position(|p| *p == path) {
                    t.remove(i);
                    next = t.get(i.min(t.len().saturating_sub(1))).cloned();
                }
            });
            if this.open_path().as_deref() == Some(path.as_str()) {
                match next {
                    Some(n) => this.load(n, true, false).await,
                    None => {
                        this.loaded.set(None);
                        this.inspector.set(Inspector::default());
                        this.show_editor.set(false);
                    }
                }
            }
        });
    }

    /// The editor reports new text: schedule a save (300 ms after the last
    /// key, at most 2 s after the first unsaved one).
    pub fn edited(&self, text: &str) {
        if self.read_only.get_untracked() {
            return;
        }
        self.text.replace(text.to_owned());
        self.rich_stale.replace(false);
        self.mark_dirty();
    }

    /// The WYSIWYG editor's document changed: saved like [`Store::edited`],
    /// its Markdown made only when something reads the text.
    pub fn rich_edited(&self) {
        if self.read_only.get_untracked() {
            return;
        }
        self.rich_stale.replace(true);
        self.mark_dirty();
    }

    fn mark_dirty(&self) {
        if !matches!(self.save_state.get_untracked(), SaveState::Conflict(_)) {
            self.save_state.set(SaveState::Dirty);
        }
        let now = now_ms();
        let first = self.dirty_since.with(|d| *d.get_or_insert(now));
        let wait = if now - first >= SAVE_MAX_WAIT_MS - SAVE_DEBOUNCE.as_millis() as f64 {
            Duration::ZERO
        } else {
            SAVE_DEBOUNCE
        };
        if let Some(t) = self.save_timer.replace(None) {
            t.cancel();
        }
        let this = *self;
        self.save_timer.replace(Some(self.spawn(async move {
            timer(wait).await;
            // Saving now: a key typed meanwhile must not cancel the save
            // halfway (`saving` would stay set and nothing save again); what
            // it typed is saved after (`save_now` checks).
            drop(this.save_timer.replace(None));
            this.save_now().await;
        })));
    }

    /// Saves now if there is anything to save, and waits for it.
    pub async fn flush(&self) {
        if let Some(t) = self.save_timer.replace(None) {
            t.cancel();
        }
        if self.save_state.get_untracked() == SaveState::Dirty {
            self.save_now().await;
        }
    }

    async fn save_now(&self) {
        let (Some(engine), Some(path)) = (self.engine(), self.open_path()) else {
            return;
        };
        if self.saving.get() || matches!(self.save_state.get_untracked(), SaveState::Conflict(_)) {
            return;
        }
        self.saving.replace(true);
        self.dirty_since.replace(None);
        let text = self.current_text();
        let rev = self.rev.get();
        self.save_state.set(SaveState::Saving);
        let p = path.clone();
        let t = text.clone();
        let result = with_engine(engine, move |e| {
            let r = e.vault.save(&p, &t, rev);
            match &r {
                Ok(_) => {
                    let _ = e.index.update(&e.vault, &p);
                }
                Err(SaveError::Conflict { .. }) | Err(SaveError::ReadOnly) => {}
                Err(_) => {
                    // Disk full, permissions: keep the text where a restart finds it.
                    let _ = e.vault.write_draft(&p, &t);
                }
            }
            r.map_err(|e| match e {
                SaveError::Conflict { disk } => SaveState::Conflict(disk.map(|d| d.text)),
                other => SaveState::Error(other.to_string().into()),
            })
        })
        .await;
        self.saving.replace(false);
        if self.open_path().as_deref() != Some(path.as_str()) {
            return;
        }
        match result {
            Ok(rev) => {
                self.rev.replace(Some(rev));
                self.words.set(counts(&text));
                // More was typed while saving: go again.
                if self.text_with(|now| *now != text) {
                    self.save_state.set(SaveState::Dirty);
                    self.edited(&self.current_text());
                } else {
                    self.save_state.set(SaveState::Saved);
                }
                let old_title = self
                    .notes
                    .with_untracked(|n| n.iter().find(|r| r.path == path).map(|r| r.title.clone()));
                let new_title = md::parse(
                    &text,
                    path.rsplit('/')
                        .next()
                        .unwrap_or("")
                        .trim_end_matches(".md"),
                )
                .title;
                if old_title.as_deref() != Some(new_title.as_str()) {
                    self.refresh_lists().await;
                }
                self.refresh_inspector(path).await;
            }
            Err(state) => {
                if let SaveState::Error(e) = &state {
                    self.say(format!("Chưa lưu được: {e}. Bản nháp được giữ lại."), true);
                }
                self.save_state.set(state);
            }
        }
    }

    /// Conflict: keep mine over what is on disk.
    pub fn resolve_keep_mine(&self) {
        let this = *self;
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            let p = path.clone();
            let disk = with_engine(engine, move |e| e.vault.read(&p).ok().map(|d| d.rev)).await;
            this.rev.replace(disk);
            this.save_state.set(SaveState::Dirty);
            this.save_now().await;
        });
    }

    /// Conflict: take the disk's version (mine is saved as a new note first).
    pub fn resolve_take_disk(&self, keep_copy: bool) {
        let this = *self;
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            if keep_copy {
                let mine = this.current_text();
                let p = path.clone();
                let copy = with_engine(engine, move |e| {
                    let (folder, file) = p.rsplit_once('/').unwrap_or(("", &p));
                    let rel = e.vault.unique_path(
                        folder,
                        &format!("{} (bản của tôi)", file.trim_end_matches(".md")),
                    );
                    e.vault.save(&rel, &mine, None).map(|_| rel)
                })
                .await;
                match copy {
                    Ok(rel) => this.say(format!("Bản đang sửa được lưu thành “{rel}”."), false),
                    Err(e) => {
                        this.say(format!("Không lưu được bản sao: {e}"), true);
                        return;
                    }
                }
                this.reindex().await;
            }
            this.load(path, true, false).await;
        });
    }

    /// Close Tab: a pinned tab stays.
    pub fn close_tab(&self, path: &str) {
        if self.pinned.with_untracked(|p| p.iter().any(|x| x == path)) {
            self.say("Tab đang ghim: bỏ ghim trước khi đóng.", false);
            return;
        }
        self.close_note(path);
    }

    /// Pins or unpins a note's tab.
    pub fn toggle_pin(&self, path: String) {
        self.pinned
            .update(|p| match p.iter().position(|x| *x == path) {
                Some(i) => {
                    p.remove(i);
                }
                None => p.push(path.clone()),
            });
        self.tabs.update(|t| {
            if !t.contains(&path) {
                t.push(path);
            }
        });
        self.order_tabs();
        self.save_pinned();
    }

    /// Pinned tabs first, in the order they were pinned; the rest keep theirs.
    fn order_tabs(&self) {
        let pinned = self.pinned.get_untracked();
        self.tabs.update(|t| {
            let rest: Vec<String> = t.iter().filter(|p| !pinned.contains(p)).cloned().collect();
            *t = pinned.iter().cloned().chain(rest).collect();
        });
    }

    fn pinned_key(&self) -> String {
        self.session_key().replace("corvi.tabs.", "corvi.pinned.")
    }

    fn folds_key(&self) -> String {
        self.session_key().replace("corvi.tabs.", "corvi.folds.")
    }

    /// The folded headings of the note `path` (their `rich::heading_key`s),
    /// kept per note and vault between runs.
    pub fn fold_keys(&self, path: &str) -> Vec<String> {
        nsh_core::storage::Storage::get_item(&self.folds_key())
            .and_then(|s| serde_json::from_str::<BTreeMap<String, Vec<String>>>(&s).ok())
            .and_then(|mut m| m.remove(path))
            .unwrap_or_default()
    }

    pub fn set_fold_keys(&self, path: &str, keys: Vec<String>) {
        let key = self.folds_key();
        let mut all: BTreeMap<String, Vec<String>> = nsh_core::storage::Storage::get_item(&key)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if keys.is_empty() {
            all.remove(path);
        } else {
            all.insert(path.to_owned(), keys);
        }
        let _ = nsh_core::storage::Storage::set_item(
            &key,
            serde_json::to_string(&all).unwrap_or_default(),
        );
        self.fold_rev.update(|r| *r += 1);
    }

    /// Folds or unfolds the open note's `nth` heading, in either editor.
    pub fn toggle_fold(&self, nth: usize) {
        let Some(path) = self.open_path() else { return };
        if let Some(s) = self.rich.get() {
            let keys = crate::rich::toggle_fold(&s, nth);
            self.set_fold_keys(&path, keys);
        } else if let Some(api) = self.editor.api::<nsh_base::EditorApi>() {
            let heads = md::parse(&self.current_text(), "").headings;
            if let Some(h) = heads.get(nth) {
                let folded = api.folds().iter().any(|f| f.start_line as usize == h.line);
                if folded {
                    api.unfold(h.line as u32);
                } else {
                    api.fold(h.line as u32);
                }
            }
        }
    }

    /// Whether the open note's `nth` heading is folded.
    pub fn is_folded(&self, nth: usize) -> bool {
        self.fold_rev.get();
        let Some(path) = self.open_path() else {
            return false;
        };
        let keys = self.fold_keys(&path);
        let mut seen = Vec::new();
        md::parse(&self.current_text(), "")
            .headings
            .iter()
            .map(|h| crate::rich::heading_key(&h.text, &mut seen))
            .nth(nth)
            .is_some_and(|k| keys.contains(&k))
    }

    fn save_pinned(&self) {
        let _ = nsh_core::storage::Storage::set_item(
            &self.pinned_key(),
            serde_json::to_string(&self.pinned.get_untracked()).unwrap_or_default(),
        );
    }

    pub fn reopen_closed(&self) {
        let exists = |p: &String| {
            self.notes
                .with_untracked(|n| n.iter().any(|r| r.path == *p))
        };
        while let Some(p) = self.closed.with(Vec::pop) {
            if exists(&p) {
                self.open(p);
                return;
            }
        }
    }

    fn home_key(&self) -> String {
        let root = self.vault_root.get_untracked().unwrap_or_default();
        format!(
            "corvi.home.{:016x}",
            corvi_core::text::fnv64(root.to_string_lossy().as_bytes())
        )
    }

    /// The vault's home page, if it is still there.
    pub fn home(&self) -> Option<String> {
        nsh_core::storage::Storage::get_item(&self.home_key()).filter(|p| {
            self.notes
                .with_untracked(|n| n.iter().any(|r| r.path == *p))
        })
    }

    pub fn set_home(&self, path: Option<String>) {
        let key = self.home_key();
        match path {
            Some(p) => {
                let _ = nsh_core::storage::Storage::set_item(&key, p);
            }
            None => nsh_core::storage::Storage::remove_item(&key),
        }
    }

    fn session_key(&self) -> String {
        let root = self.vault_root.get_untracked().unwrap_or_default();
        format!(
            "corvi.tabs.{:016x}",
            corvi_core::text::fnv64(root.to_string_lossy().as_bytes())
        )
    }

    /// Keeps the open tabs (the open note last) for the next run.
    pub fn save_session(&self) {
        let mut tabs = self.tabs.get_untracked();
        if let Some(p) = self.open_path() {
            tabs.retain(|t| *t != p);
            tabs.push(p);
        }
        let _ = nsh_core::storage::Storage::set_item(
            &self.session_key(),
            serde_json::to_string(&tabs).unwrap_or_default(),
        );
    }

    pub fn set_settings(&self, f: impl FnOnce(&mut Settings)) {
        self.settings.update(f);
        let s = self.settings.get_untracked();
        let _ = nsh_core::storage::Storage::set_item(
            SETTINGS,
            serde_json::to_string(&s).unwrap_or_default(),
        );
    }

    async fn load_favorites(&self) {
        let Some(engine) = self.engine() else { return };
        let favs = with_engine(engine, |e| {
            std::fs::read_to_string(e.vault.root().join(corvi_core::vault::META).join(FAVORITES))
                .ok()
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                .unwrap_or_default()
        })
        .await;
        self.favorites.set(favs);
    }

    /// Stars or unstars the open note.
    pub fn toggle_favorite(&self) {
        if let Some(path) = self.open_path() {
            self.toggle_bookmark(path);
        }
    }

    /// Bookmarks the block the caret is in as `note#^id`, giving the block
    /// an id at its end when it has none.
    pub fn bookmark_block(&self) {
        let Some(path) = self.open_path() else { return };
        let fresh: String = corvi_core::vault::new_note_id()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(6)
            .collect();
        let id = if let Some(s) = self.rich.get() {
            crate::rich::block_id_at_caret(&s, &fresh)
        } else if let Some(api) = self.editor.api::<nsh_base::EditorApi>() {
            let line = api.selections().first().map_or(0, |s| s.head.line);
            let text = api.value();
            let row = text.lines().nth(line as usize).unwrap_or("");
            match md::block_id(row) {
                Some(id) => Some(id.to_owned()),
                None if row.trim().is_empty() => None,
                None => {
                    let end = nsh_base::editor::EditorPosition::new(
                        line,
                        row.encode_utf16().count() as u32,
                    );
                    api.edit(vec![nsh_base::editor::EditorEdit::new(
                        nsh_base::editor::EditorRange::new(end, end),
                        format!(" ^{fresh}"),
                    )]);
                    Some(fresh)
                }
            }
        } else {
            None
        };
        match id {
            Some(id) => {
                let item = format!("{path}#^{id}");
                if !self.favorites.with_untracked(|f| f.contains(&item)) {
                    self.toggle_bookmark(item);
                }
                self.say("Đã đánh dấu khối này.", false);
            }
            None => self.say("Đặt con trỏ vào một đoạn có chữ để đánh dấu.", false),
        }
    }

    /// Bookmarks (or un-bookmarks) the open note's folder as `folder/`.
    pub fn bookmark_folder(&self) {
        match self
            .open_path()
            .and_then(|p| p.rsplit_once('/').map(|(f, _)| format!("{f}/")))
        {
            Some(folder) => self.toggle_bookmark(folder),
            None => self.say("Note này nằm ở gốc kho, không trong thư mục nào.", false),
        }
    }

    /// Opens a favorite: a note, `note#heading`, `note#^block`, `folder/`
    /// (shown in the tree, its parents opened), or `?query` (the search page).
    pub fn open_bookmark(&self, item: String) {
        if let Some(folder) = item.strip_suffix('/') {
            let parts: Vec<&str> = folder.split('/').collect();
            self.collapsed.update(|c| {
                for i in 1..=parts.len() {
                    c.remove(&parts[..i].join("/"));
                }
            });
            self.sidebar_open.set(true);
            self.main.set(Main::Note);
            return;
        }
        if let Some(q) = item.strip_prefix('?') {
            self.search_query.set(q.to_owned());
            self.main.set(Main::Search);
        } else if let Some((path, anchor)) = item.split_once('#') {
            if self.open_path().as_deref() == Some(path) {
                self.main.set(Main::Note);
                self.jump_anchor(anchor);
            } else {
                self.anchor.replace(Some(anchor.to_owned()));
                self.open(path.to_owned());
            }
        } else {
            self.open(item);
        }
    }

    /// Stars or unstars a favorite (kept in `.notes/favorites.json`): a
    /// note's path, `path#heading`, or `?query`.
    pub fn toggle_bookmark(&self, path: String) {
        let Some(engine) = self.engine() else {
            return;
        };
        self.favorites
            .update(|f| match f.iter().position(|p| *p == path) {
                Some(i) => {
                    f.remove(i);
                }
                None => f.push(path),
            });
        let favs = self.favorites.get_untracked();
        let this = *self;
        self.spawn(async move {
            let r = with_engine(engine, move |e| {
                let file = e.vault.root().join(corvi_core::vault::META).join(FAVORITES);
                corvi_core::vault::write_atomic(
                    &file,
                    serde_json::to_string_pretty(&favs)
                        .unwrap_or_default()
                        .as_bytes(),
                )
            })
            .await;
            if let Err(e) = r {
                this.say(format!("Không lưu được danh sách yêu thích: {e}"), true);
            }
        });
    }

    /// Back to the welcome screen; the files stay where they are.
    pub fn close_vault(&self) {
        let this = *self;
        self.spawn(async move {
            this.flush().await;
            this.save_session();
            this.engine.replace(None);
            let _ = nsh_core::storage::Storage::remove_item(LAST_VAULT);
            batch(|| {
                this.vault_name.set(None);
                this.vault_root.set(None);
                this.loaded.set(None);
                this.tabs.set(Vec::new());
                this.pinned.set(Vec::new());
                this.notes.set(Vec::new());
                this.favorites.set(Vec::new());
                this.overlay.set(Overlay::None);
            });
            this.back.replace(Vec::new());
            this.forward.replace(Vec::new());
            this.nav_changed();
        });
    }

    /// A copy of the open note beside it, with an id of its own.
    pub fn duplicate_open(&self) {
        let this = *self;
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            this.flush().await;
            let text = this.current_text();
            let r = with_engine(engine, move |e| {
                let (folder, file) = path.rsplit_once('/').unwrap_or(("", &path));
                let rel = e.vault.unique_path(
                    folder,
                    &format!("{} (bản sao)", file.trim_end_matches(".md")),
                );
                let note = md::parse(&text, "");
                let text = if note.frontmatter.fields.iter().any(|(k, _)| k == "note_id") {
                    md::set_field(&text, "note_id", &md::Value::Text(uuid_v4())).unwrap_or(text)
                } else {
                    text
                };
                e.vault
                    .save(&rel, &text, None)
                    .map(|_| rel)
                    .map_err(|e| e.to_string())
            })
            .await;
            match r {
                Ok(rel) => {
                    this.reindex().await;
                    this.open(rel);
                }
                Err(e) => this.say(format!("Không nhân bản được: {e}"), true),
            }
        });
    }

    /// Fills a template from `.notes/templates` and inserts it at the caret.
    pub fn insert_template(&self, name: String) {
        let this = *self;
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            let title = this
                .notes
                .with_untracked(|n| n.iter().find(|r| r.path == path).map(|r| r.title.clone()))
                .unwrap_or_default();
            let filled = with_engine(engine, move |e| {
                e.vault.template(&name).map(|t| {
                    corvi_core::vault::fill_template(
                        &t,
                        &chrono::Local::now().format("%Y-%m-%d").to_string(),
                        &title,
                    )
                })
            })
            .await;
            match filled {
                Some(t) if this.insert_at_caret(&t) => {}
                _ => this.say("Không chèn được mẫu.", true),
            }
        });
    }

    /// Copies files (picked, dropped, pasted) into `attachments/` and links
    /// them at the caret; dropped web links are linked as they are.
    pub fn attach(&self, items: Vec<Incoming>) {
        let this = *self;
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            if this.read_only.get_untracked() {
                this.say("Kho đang ở chế độ chỉ đọc.", true);
                return;
            }
            let depth = path.matches('/').count();
            let r = with_engine(engine, move |e| -> Result<Vec<String>, String> {
                let mut links = Vec::new();
                for item in items {
                    let name = match &item {
                        Incoming::Link(url) => {
                            links.push(format!("<{url}>"));
                            continue;
                        }
                        Incoming::File(f) => {
                            if f.is_dir() {
                                continue;
                            }
                            f.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .ok_or("tệp không có tên")?
                        }
                        Incoming::Bytes { name, .. } => name.clone(),
                    };
                    // Names come from outside (a drag, the clipboard): keep them inside attachments/.
                    let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
                    let stem = corvi_core::vault::sanitize_name(stem);
                    let ext = corvi_core::vault::sanitize_name(ext).replace(' ', "");
                    let file = |n: Option<u32>| match (n, ext.is_empty()) {
                        (None, true) => stem.clone(),
                        (None, false) => format!("{stem}.{ext}"),
                        (Some(n), true) => format!("{stem} {n}"),
                        (Some(n), false) => format!("{stem} {n}.{ext}"),
                    };
                    let mut rel = format!("attachments/{}", file(None));
                    let mut n = 2;
                    while e.vault.abs(&rel).map_err(|e| e.to_string())?.exists() {
                        rel = format!("attachments/{}", file(Some(n)));
                        n += 1;
                    }
                    let dest = e.vault.abs(&rel).map_err(|e| e.to_string())?;
                    std::fs::create_dir_all(dest.parent().expect("in attachments"))
                        .map_err(|e| e.to_string())?;
                    match item {
                        Incoming::File(f) => std::fs::copy(&f, &dest).map(|_| ()),
                        Incoming::Bytes { data, .. } => {
                            corvi_core::vault::write_atomic(&dest, &data)
                        }
                        Incoming::Link(_) => unreachable!(),
                    }
                    .map_err(|e| e.to_string())?;
                    let image = [
                        "png", "jpg", "jpeg", "gif", "webp", "svg", "heic", "tiff", "bmp",
                    ]
                    .contains(&ext.to_lowercase().as_str());
                    let target = format!("{}{}", "../".repeat(depth), rel);
                    links.push(format!(
                        "{}[{stem}](<{target}>)",
                        if image { "!" } else { "" }
                    ));
                }
                Ok(links)
            })
            .await;
            match r {
                Ok(links) if links.is_empty() => {}
                Ok(links) if this.insert_at_caret(&links.join("\n")) => {}
                Ok(links) => {
                    // Reading mode: append to the text instead.
                    let text =
                        format!("{}\n{}\n", this.current_text().trim_end(), links.join("\n"));
                    this.edited(&text);
                    this.flush().await;
                    if let Some(p) = this.open_path() {
                        this.load(p, true, false).await;
                    }
                }
                Err(e) => this.say(format!("Không chèn được tệp: {e}"), true),
            }
        });
    }

    /// Inserts Markdown at the caret of whichever editor is shown.
    fn insert_at_caret(&self, text: &str) -> bool {
        if let Some(s) = self.rich.get() {
            crate::rich::insert(&s, text);
        } else if let Some(api) = self.editor.api::<nsh_base::EditorApi>() {
            api.insert(text.to_owned());
        } else {
            return false;
        }
        true
    }

    /// Files or web links dropped on the note.
    pub fn dropped(&self, e: &FileDropEvent) {
        let mut items: Vec<Incoming> = e
            .uris
            .iter()
            .filter_map(|u| nsh_core::access::file_url_path(u))
            .map(Incoming::File)
            .collect();
        items.extend(e.files.iter().map(|f| Incoming::Bytes {
            name: f.name.clone(),
            data: f.data.bytes().to_vec(),
        }));
        items.extend(e.links.iter().cloned().map(Incoming::Link));
        if !items.is_empty() {
            self.attach(items);
        }
    }

    /// Pastes the clipboard's text as it is, nothing read as formatting.
    pub fn paste_plain(&self) {
        let this = *self;
        self.spawn(async move {
            let text = clipboard_text().await;
            if text.is_empty() {
                return;
            }
            if let Some(s) = this.rich.get() {
                crate::rich::paste_plain(&s, &text);
            } else if let Some(api) = this.editor.api::<nsh_base::EditorApi>() {
                api.insert(text);
            }
        });
    }

    /// Pastes the clipboard's files, else its image, as attachments.
    pub fn paste_attachment(&self) {
        let this = *self;
        self.spawn(async move {
            let files = clipboard_files().await;
            let files: Vec<Incoming> = files
                .iter()
                .filter_map(|u| nsh_core::access::file_url_path(u))
                .map(Incoming::File)
                .collect();
            if !files.is_empty() {
                this.attach(files);
                return;
            }
            let image = clipboard_image().await.and_then(|i| {
                nsh_core::platform::clipboard::decode_data_uri(&i.url)
                    .map(|(mime, data)| (mime.to_owned(), data))
            });
            match image {
                Some((mime, data)) => {
                    let ext = mime
                        .strip_prefix("image/")
                        .unwrap_or("png")
                        .replace("jpeg", "jpg")
                        .replace("svg+xml", "svg");
                    let name = format!(
                        "Ảnh dán {}.{ext}",
                        chrono::Local::now().format("%Y-%m-%d %H%M%S")
                    );
                    this.attach(vec![Incoming::Bytes { name, data }]);
                }
                None => this.say("Clipboard không có ảnh hay tệp.", false),
            }
        });
    }

    pub fn open_random(&self) {
        let n = self.notes.with_untracked(Vec::len);
        if n == 0 {
            return;
        }
        let i = (now_ms() as u64 as usize).wrapping_mul(2654435761) % n;
        if let Some(p) = self
            .notes
            .with_untracked(|v| v.get(i).map(|r| r.path.clone()))
        {
            self.open(p);
        }
    }

    /// Writes what helps to understand a problem (no note text) and shows it.
    pub fn diagnostics(&self) {
        let this = *self;
        self.spawn(async move {
            let errors = this.errors.get();
            let root = this.vault_root.get_untracked();
            let report = match this.engine() {
                Some(engine) => {
                    with_engine(engine, move |e| {
                        format!(
                            "Corvi {}\nOS: {} {}\nKho: {}\nChỉ đọc: {}\nSố tệp: {}\nSố note trong chỉ mục: {}\nSố liên kết: {}\nSố việc: {}\n",
                            env!("CARGO_PKG_VERSION"),
                            std::env::consts::OS,
                            std::env::consts::ARCH,
                            root.map(|r| r.display().to_string()).unwrap_or_default(),
                            e.vault.read_only(),
                            e.vault.list().len(),
                            e.index.count().unwrap_or(0),
                            e.index.link_count().unwrap_or(0),
                            e.index.task_count().unwrap_or(0),
                        )
                    })
                    .await
                }
                None => format!("Corvi {}\nChưa mở kho\n", env!("CARGO_PKG_VERSION")),
            };
            let text = format!("{report}\nLỗi gần đây:\n{}\n", errors.join("\n"));
            let file = cache_dir_for_index().unwrap_or_default().join("corvi-diagnostics.txt");
            match corvi_core::vault::write_atomic(&file, text.as_bytes()) {
                Ok(()) => {
                    this.say(format!("Đã ghi báo cáo chẩn đoán: {}", file.display()), false);
                    let _ = reveal_path(file).await;
                }
                Err(e) => this.say(format!("Không ghi được báo cáo: {e}"), true),
            }
        });
    }

    /// `title` may name a folder too ("Dự án/Ý mới"), made if missing.
    pub fn create_note(&self, folder: String, title: String) {
        let (folder, title) = match title.rsplit_once('/') {
            Some((dir, t)) => {
                let dir: Vec<String> = dir
                    .split('/')
                    .filter(|p| !p.trim().is_empty())
                    .map(corvi_core::vault::sanitize_name)
                    .collect();
                let base = if folder.is_empty() {
                    dir.join("/")
                } else {
                    format!("{folder}/{}", dir.join("/"))
                };
                (base.trim_matches('/').to_owned(), t.trim().to_owned())
            }
            None => (folder, title),
        };
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let t = title.clone();
            match with_engine(engine, move |e| e.vault.create_note(&folder, &t, "")).await {
                Ok(rel) => {
                    this.reindex().await;
                    this.open(rel);
                }
                Err(e) => this.say(format!("Không tạo được note: {e}"), true),
            }
        });
    }

    pub fn open_today(&self) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let today = chrono::Local::now().date_naive();
            match with_engine(engine, move |e| e.vault.daily(today)).await {
                Ok(rel) => {
                    this.reindex().await;
                    this.open(rel);
                }
                Err(e) => this.say(format!("Không tạo được note hôm nay: {e}"), true),
            }
        });
    }

    pub fn capture(&self, body: String) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            match with_engine(engine, move |e| e.vault.capture(&body)).await {
                Ok(rel) => {
                    this.say(format!("Đã lưu vào Inbox: {rel}"), false);
                    this.reindex().await;
                }
                Err(e) => this.say(format!("Chưa ghi được: {e}"), true),
            }
        });
    }

    pub fn trash_open(&self) {
        let this = *self;
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            this.flush().await;
            let p = path.clone();
            match with_engine(engine, move |e| e.vault.trash(&p)).await {
                Ok(_) => {
                    this.say(format!("Đã chuyển “{path}” vào thùng rác."), false);
                    this.close_note(&path);
                    this.reindex().await;
                }
                Err(e) => this.say(format!("Không xóa được: {e}"), true),
            }
        });
    }

    pub async fn trash_list(&self) -> Vec<TrashEntry> {
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        with_engine(engine, |e| e.vault.list_trash()).await
    }

    pub fn restore_trash(&self, entry: TrashEntry) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            match with_engine(engine, move |e| e.vault.restore(&entry)).await {
                Ok(rel) => {
                    this.say(format!("Đã khôi phục “{rel}”."), false);
                    this.reindex().await;
                    this.open(rel);
                }
                Err(e) => this.say(format!("Không khôi phục được: {e}"), true),
            }
        });
    }

    pub async fn history(&self) -> Vec<(Version, String)> {
        let (Some(engine), Some(path)) = (self.engine(), self.open_path()) else {
            return Vec::new();
        };
        with_engine(engine, move |e| {
            e.vault
                .history(&path)
                .into_iter()
                .map(|v| {
                    let t = e.vault.read_version(&v).unwrap_or_default();
                    (v, t)
                })
                .collect()
        })
        .await
    }

    pub fn restore_version(&self, v: Version) {
        let this = *self;
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            this.flush().await;
            let p = path.clone();
            match with_engine(engine, move |e| {
                let r = e.vault.restore_version(&p, &v);
                let _ = e.index.update(&e.vault, &p);
                r
            })
            .await
            {
                Ok(_) => {
                    this.say(
                        "Đã khôi phục phiên bản cũ (bản hiện tại vẫn nằm trong lịch sử).",
                        false,
                    );
                    this.load(path, true, false).await;
                }
                Err(e) => this.say(format!("Không khôi phục được: {e}"), true),
            }
        });
    }

    /// Renames the open note and rewrites the links that pointed at it.
    pub fn rename_open(&self, new_name: String) {
        let this = *self;
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            this.flush().await;
            let from = path.clone();
            let result = with_engine(engine, move |e| -> Result<(String, usize), String> {
                // "Tên" keeps the folder; "Thư mục/Tên" moves the note there.
                let to = match new_name.rsplit_once('/') {
                    Some((dir, name)) => {
                        let dir: Vec<String> = dir
                            .split('/')
                            .filter(|p| !p.trim().is_empty())
                            .map(corvi_core::vault::sanitize_name)
                            .collect();
                        let name = corvi_core::vault::sanitize_name(name);
                        if dir.is_empty() {
                            format!("{name}.md")
                        } else {
                            format!("{}/{name}.md", dir.join("/"))
                        }
                    }
                    None => {
                        let folder = from.rsplit_once('/').map_or("", |(f, _)| f);
                        let name = corvi_core::vault::sanitize_name(&new_name);
                        if folder.is_empty() {
                            format!("{name}.md")
                        } else {
                            format!("{folder}/{name}.md")
                        }
                    }
                };
                if to == from {
                    return Ok((to, 0));
                }
                let plan = e
                    .index
                    .rename_plan(&e.vault, &from, &to)
                    .map_err(|e| e.to_string())?;
                e.vault.rename(&from, &to).map_err(|e| e.to_string())?;
                let mut changed = 0;
                for (p, text) in &plan {
                    let rev = e.vault.read(p).map(|d| d.rev).map_err(|e| e.to_string())?;
                    e.vault
                        .save(p, text, Some(rev))
                        .map_err(|e| e.to_string())?;
                    changed += 1;
                }
                let _ = e.index.sync(&e.vault, |_, _| {});
                Ok((to, changed))
            })
            .await;
            match result {
                Ok((to, changed)) => {
                    this.tabs.update(|t| {
                        t.iter_mut()
                            .filter(|p| **p == path)
                            .for_each(|p| *p = to.clone())
                    });
                    if this.pinned.with_untracked(|p| p.contains(&path)) {
                        this.pinned.update(|t| {
                            t.iter_mut()
                                .filter(|p| **p == path)
                                .for_each(|p| *p = to.clone())
                        });
                        this.save_pinned();
                    }
                    this.say(
                        format!("Đã đổi tên, cập nhật liên kết trong {changed} note."),
                        false,
                    );
                    this.refresh_lists().await;
                    this.load(to, true, false).await;
                }
                Err(e) => this.say(format!("Không đổi tên được: {e}"), true),
            }
        });
    }

    /// Follows a `[[link]]` from the open note; a missing target is created.
    /// Opens `[[target]]`; `target#heading` and `target#^block` go on to
    /// that place, `#heading` alone stays in the open note.
    pub fn follow(&self, target: String) {
        let (target, anchor) = match target.split_once('#') {
            Some((t, a)) => (t.to_owned(), Some(a.to_owned()).filter(|a| !a.is_empty())),
            None => (target, None),
        };
        if target.is_empty() {
            if let Some(a) = anchor {
                self.jump_anchor(&a);
            }
            return;
        }
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let from = this.open_path().unwrap_or_default();
            let t = target.clone();
            let r = with_engine(engine, move |e| {
                e.index.resolve(&from, &t).unwrap_or(Resolved::Missing)
            })
            .await;
            match r {
                Resolved::One(p) if Some(&p) == this.open_path().as_ref() => {
                    if let Some(a) = anchor {
                        this.jump_anchor(&a);
                    }
                }
                Resolved::One(p) => {
                    this.anchor.replace(anchor);
                    this.open(p)
                }
                Resolved::Ambiguous(ps) => this.say(
                    format!(
                        "“{target}” trùng tên: {}. Hãy ghi rõ đường dẫn.",
                        ps.join(", ")
                    ),
                    true,
                ),
                Resolved::Missing => this.create_note(String::new(), target),
            }
        });
    }

    /// The open note's text with its `![[embeds]]` shown ([`md::expand_embeds`]).
    pub async fn expand_embeds(&self, text: String) -> Option<String> {
        let engine = self.engine()?;
        let from = self.open_path().unwrap_or_default();
        Some(
            with_engine(engine, move |e| {
                let read = |t: &str| {
                    if let Some(q) = t.strip_prefix("query:") {
                        let hits = e.index.search(&e.vault, q, 50).ok()?;
                        if hits.is_empty() {
                            return Some("Không có note nào khớp.".into());
                        }
                        return Some(
                            hits.iter()
                                .map(|h| {
                                    format!(
                                        "- [[{}|{}]]\n",
                                        h.path.strip_suffix(".md").unwrap_or(&h.path),
                                        h.title
                                    )
                                })
                                .collect(),
                        );
                    }
                    if let Some(name) = t.strip_prefix("view:") {
                        let def = views::load(&e.vault)
                            .into_iter()
                            .filter_map(|(_, d)| d.ok())
                            .find(|d| {
                                corvi_core::text::fold(&d.name)
                                    == corvi_core::text::fold(name.trim())
                            })?;
                        let rows = views::records(&e.index, &def).ok()?;
                        return Some(views::as_markdown(&def, &rows, 50));
                    }
                    match e.index.resolve(&from, t) {
                        Ok(Resolved::One(p)) if p.ends_with(".md") => {
                            e.vault.read(&p).ok().map(|d| d.text)
                        }
                        _ => None,
                    }
                };
                md::expand_embeds(&text, &read)
            })
            .await,
        )
    }

    /// Opens a file a property names: a note in Corvi, anything else (a
    /// PDF, an image) with the system's app for it.
    pub fn open_vault_file(&self, target: String) {
        let is_note = target
            .rsplit_once('.')
            .is_none_or(|(_, e)| e.eq_ignore_ascii_case("md"));
        if is_note {
            self.follow(target);
            return;
        }
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let t = target.clone();
            let abs = with_engine(engine, move |e| {
                // As written, else a file of that name anywhere in the vault.
                e.vault.abs(&t).ok().filter(|p| p.exists()).or_else(|| {
                    let name = std::path::Path::new(&t).file_name()?.to_owned();
                    walk_find(e.vault.root(), &name)
                })
            })
            .await;
            match abs {
                Some(p) => {
                    let url = format!(
                        "file://{}",
                        p.to_string_lossy().replace('%', "%25").replace(' ', "%20")
                    );
                    if !nsh_core::prelude::open_url(url).await {
                        this.say(format!("Không mở được “{target}”."), true);
                    }
                }
                None => this.say(format!("Không thấy tệp “{target}” trong kho."), true),
            }
        });
    }

    /// Puts the caret at `#heading` or `#^block` of the open note.
    pub fn jump_anchor(&self, anchor: &str) {
        let text = self.current_text();
        let Some(line) = md::anchor_line(&text, anchor) else {
            self.say(format!("Không thấy “#{anchor}” trong note này."), false);
            return;
        };
        if let Some(s) = self.rich.get() {
            match anchor.strip_prefix('^') {
                Some(id) => crate::rich::go_to_text(&s, &format!("^{id}")),
                None => {
                    let nth = md::parse(&text, "")
                        .headings
                        .iter()
                        .position(|h| h.line == line);
                    crate::rich::go_to_heading(&s, nth.unwrap_or(0));
                }
            }
        } else if let Some(api) = self.editor.api::<nsh_base::EditorApi>() {
            api.go_to_line(line as u32 + 1);
            api.focus();
        }
    }

    /// A newer search stops an older one still reading files (a regex
    /// over the whole vault).
    pub async fn search(&self, query: String) -> Vec<Hit> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static LATEST: AtomicU64 = AtomicU64::new(0);
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        let me = LATEST.fetch_add(1, Ordering::Relaxed) + 1;
        with_engine(engine, move |e| {
            let cancelled = || LATEST.load(Ordering::Relaxed) != me;
            e.index
                .search_until(&e.vault, &query, 50, &cancelled)
                .unwrap_or_default()
        })
        .await
    }

    pub async fn switch(&self, query: String) -> Vec<NoteRow> {
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        with_engine(engine, move |e| {
            e.index.switch(&query, 30).unwrap_or_default()
        })
        .await
    }

    pub async fn tasks(&self, all: bool) -> Vec<TaskRow> {
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        with_engine(engine, move |e| e.index.tasks(all).unwrap_or_default()).await
    }

    pub async fn unresolved(&self) -> Vec<(String, String, usize, Resolved)> {
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        with_engine(engine, |e| e.index.unresolved().unwrap_or_default()).await
    }

    pub async fn records(&self, def: ViewDef) -> Vec<Record> {
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        with_engine(engine, move |e| {
            views::records(&e.index, &def).unwrap_or_default()
        })
        .await
    }

    /// Edits one task or property in another file. When that file is the
    /// open note, the change goes through the editor's text instead, so
    /// unsaved edits and undo stay intact.
    pub async fn edit_file(&self, path: String, edit: FileEdit) -> bool {
        let Some(engine) = self.engine() else {
            return false;
        };
        if self.open_path().as_deref() == Some(path.as_str()) {
            let current = self.current_text();
            let new = match &edit {
                FileEdit::Toggle(line) => md::toggle_task(&current, *line)
                    .ok_or_else(|| "không có checkbox ở dòng đó".to_owned()),
                FileEdit::Set(k, v) => md::set_field(&current, k, v),
                FileEdit::Remove(k) => md::remove_field(&current, k),
            };
            return match new {
                Ok(new) => {
                    self.replace_open_text(new).await;
                    true
                }
                Err(e) => {
                    self.say(format!("Không sửa được “{path}”: {e}"), true);
                    false
                }
            };
        }
        let p = path.clone();
        let r = with_engine(engine, move |e| {
            let rev = e.vault.read(&p).map_err(|e| e.to_string())?.rev;
            let r = match &edit {
                FileEdit::Toggle(line) => e.vault.toggle_task(&p, *line, rev),
                FileEdit::Set(k, v) => e.vault.set_property(&p, k, v, rev),
                FileEdit::Remove(k) => e.vault.remove_property(&p, k, rev),
            };
            let _ = e.index.update(&e.vault, &p);
            r.map_err(|e| e.to_string())
        })
        .await;
        match r {
            Ok(_) => true,
            Err(e) => {
                self.say(format!("Không sửa được “{path}”: {e}"), true);
                false
            }
        }
    }

    /// Replaces the open note's text through the editor: it reports the
    /// change, which saves, and undo stays intact.
    pub async fn replace_open_text(&self, new: String) {
        // The reader (reading mode, a locked page) has no editor to go through.
        let reader = self.reading.get_untracked() || untracked(|| self.locked());
        if let Some(s) = self.rich.get() {
            self.edited(&new);
            crate::rich::set_body(&s, md::split_frontmatter(&new).1);
        } else if let Some(api) = self.editor.api::<nsh_base::EditorApi>().filter(|_| !reader) {
            api.set_value(new);
        } else {
            self.edited(&new);
            self.flush().await;
        }
    }

    pub fn save_view(&self, file: String, def: ViewDef) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            if let Err(e) = with_engine(engine, move |e| views::save(&e.vault, &file, &def)).await {
                this.say(format!("Không lưu được view: {e}"), true);
            }
            this.refresh_lists().await;
        });
    }

    pub fn backup(&self, dest: PathBuf) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            this.flush().await;
            match with_engine(engine, move |e| e.vault.backup(&dest)).await {
                Ok(r) if r.mismatched.is_empty() => this.say(
                    format!(
                        "Đã sao lưu {} tệp ({} KB) và kiểm tra lại: {}",
                        r.files,
                        r.bytes / 1024,
                        r.dir.display()
                    ),
                    false,
                ),
                Ok(r) => this.say(
                    format!(
                        "Sao lưu có {} tệp không khớp: {:?}",
                        r.mismatched.len(),
                        r.mismatched
                    ),
                    true,
                ),
                Err(e) => this.say(format!("Sao lưu thất bại: {e}"), true),
            }
        });
    }

    /// Compares the vault with a copy or an export of it, file by file.
    pub fn compare_with(&self, copy: PathBuf) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            this.flush().await;
            match with_engine(engine, move |e| corvi_core::vault::compare(e.vault.root(), &copy)).await {
                Ok(r) if r.matches() => this.say(format!("Khớp hoàn toàn: {} tệp ({} note, {} tệp khác).", r.same, r.notes, r.assets), false),
                Ok(r) => {
                    let first = r.only_in_source.iter().chain(&r.only_in_copy).chain(&r.changed).take(3).cloned().collect::<Vec<_>>().join(", ");
                    this.say(
                        format!(
                            "Khác biệt: {} chỉ có trong kho, {} chỉ có ở bản sao, {} khác nội dung ({first}…). Chi tiết: corvi compare.",
                            r.only_in_source.len(),
                            r.only_in_copy.len(),
                            r.changed.len()
                        ),
                        true,
                    )
                }
                Err(e) => this.say(format!("Không đối chiếu được: {e}"), true),
            }
        });
    }

    pub fn restore_draft(&self, path: String, text: String) {
        let this = *self;
        self.spawn(async move {
            this.drafts.update(|d| d.retain(|(p, _)| *p != path));
            this.load(path.clone(), false, true).await;
            this.text.replace(text.clone());
            this.rich_stale.replace(false);
            let generation = this.generation.with(|g| {
                *g += 1;
                *g
            });
            this.loaded.set(Some(Loaded {
                path,
                text: text.clone(),
                generation,
            }));
            this.edited(&text);
        });
    }

    pub fn discard_draft(&self, path: String) {
        let this = *self;
        self.spawn(async move {
            this.drafts.update(|d| d.retain(|(p, _)| *p != path));
            if let Some(engine) = this.engine() {
                with_engine(engine, move |e| e.vault.clear_draft(&path)).await;
            }
        });
    }

    /// Writes the sample vault into `root` and opens it.
    pub fn create_sample(&self, root: PathBuf) {
        let this = *self;
        self.spawn(async move {
            let r = blocking({
                let root = root.clone();
                move || crate::sample::write(&root)
            })
            .await
            .expect("sample task");
            match r {
                Ok(()) => this.open_vault(root),
                Err(e) => this.say(format!("Không tạo được kho mẫu: {e}"), true),
            }
        });
    }
}

fn uuid_v4() -> String {
    // The core's note ids are UUIDs: make one the same way.
    corvi_core::vault::new_note_id()
}

/// Something to put in `attachments/` (or, for a link, only to link).
pub enum Incoming {
    File(PathBuf),
    Bytes { name: String, data: Vec<u8> },
    Link(String),
}

pub enum FileEdit {
    Toggle(usize),
    Set(String, md::Value),
    Remove(String),
}

fn cache_dir_for_index() -> Option<PathBuf> {
    // Never inside the vault: sync tools would copy a cache around.
    Some(nsh_core::cache_dir().unwrap_or_else(|| std::env::temp_dir().join("corvi")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_body_only() {
        let c = counts("---\nstatus: todo\n---\n# Tôi đang ghi chú\n\n- [ ] việc 😀\n");
        assert_eq!((c.words, c.chars), (5, 30));
        assert_eq!(c.minutes(), 1);
        assert_eq!(counts("").minutes(), 0);
        assert_eq!(
            Counts {
                words: 231,
                chars: 0
            }
            .minutes(),
            2
        );
    }
}

/// The first file named `name` under `dir`, hidden folders skipped.
// ponytail: a plain walk on each press; an index of attachments if vaults get big.
fn walk_find(dir: &std::path::Path, name: &std::ffi::OsStr) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if let Some(f) = walk_find(&p, name) {
                return Some(f);
            }
        } else if p.file_name() == Some(name) {
            return Some(p);
        }
    }
    None
}
