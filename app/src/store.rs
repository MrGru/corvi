//! The app's state and the only code that talks to the core. The vault and
//! index sit behind one mutex and are used on blocking threads; the engine
//! thread only ever awaits results and writes signals.

use crate::lang::tr;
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
    vault::{META, TrashEntry, Version, moved_path},
    views::{self, Record, ViewDef},
};
use nsh_core::prelude::*;

use crate::updates::Updates;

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
    /// Search the whole vault.
    Search,
    /// Name a new folder, made inside `Store::subject`.
    NewFolder,
    /// Rename the folder `Store::subject`.
    RenameFolder,
    /// Rename the view saved as `Store::subject`.
    RenameView,
    /// Pick a folder for the open note.
    Move,
    History,
    Trash,
    Rename,
    Template,
    Settings,
    /// Cut a section of the open note into a note of its own.
    Extract,
    /// Merge another note into the open one.
    Merge,
    /// The shortcuts, to change.
    Keys,
}

/// How notes look; kept between runs.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// "system", "light" or "dark".
    pub appearance: String,
    /// The color theme (`themes.json`).
    pub theme: String,
    /// The interface's language, one of `lang::LANGUAGES`.
    pub language: String,
    pub font_size: f32,
    /// The whole pane, or a narrow column of text in its middle. Kept as
    /// `full_width`: the runs before it was the default kept `wide: false`
    /// without anyone choosing it.
    #[serde(rename = "full_width")]
    pub wide: bool,
    /// Line numbers beside the text, in both editors.
    pub line_numbers: bool,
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
            theme: "corvi".into(),
            language: "vi".into(),
            font_size: 16.0,
            wide: true,
            line_numbers: true,
            wrap: true,
            spellcheck: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Main {
    #[default]
    Note,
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

/// Where the caret and the scroll of a note were left, in either editor.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Spot {
    /// The visual editor's selection (document positions).
    pub rich: Option<(u32, u32)>,
    /// The source editor's caret (line, column).
    pub source: Option<(u32, u32)>,
    pub scroll: f32,
}

/// What comes back when the vault opens again (kept per vault, on this machine).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Session {
    tabs: Vec<String>,
    /// The tab only looked at ([`Store::temp`]).
    temp: Option<String>,
    open: Option<String>,
    /// The database view shown instead of the open note.
    view: Option<String>,
    side: Option<String>,
    side_below: bool,
    sidebar: bool,
    inspector: bool,
    source: bool,
    collapsed: std::collections::BTreeSet<String>,
    spots: BTreeMap<String, Spot>,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            tabs: Vec::new(),
            temp: None,
            open: None,
            view: None,
            side: None,
            side_below: false,
            sidebar: true,
            inspector: false,
            source: false,
            collapsed: Default::default(),
            spots: BTreeMap::new(),
        }
    }
}

/// Two presses on a note this close are a double one.
const DOUBLE_PRESS_MS: f64 = 500.0;

/// A stop of Back and Forward: a page, and the note open under it.
type Place = (Main, Option<String>);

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
    /// The vault's folders, empty ones too.
    pub folders: Signal<Vec<String>>,
    /// What the open dialog is about: the folder to make one in or to
    /// rename, or a view's file.
    pub subject: Signal<String>,
    /// The open note and its title as typed so far, while its title follows
    /// its first line; read it with [`Store::title_of`].
    live_title: Signal<Option<(String, String)>>,
    /// Bumped when a shortcut changes, so the keys are bound again.
    pub keys_rev: Signal<u32>,
    pub tags: Signal<Vec<(String, usize)>>,
    pub views: Signal<Vec<(String, Result<ViewDef, String>)>>,
    pub indexing: Signal<Option<(usize, usize)>>,
    /// The newer version of Corvi there is, if any: shows the update button
    /// in the sidebar's footer. Shared by every window's store.
    pub updates: Updates,
    pub loaded: Signal<Option<Loaded>>,
    pub tabs: Signal<Vec<String>>,
    /// The one tab only looked at: the next note opened takes its place,
    /// unless [`Store::keep_tab`] made it stay.
    pub temp: Signal<Option<String>>,
    /// The note whose row or tab was pressed last, and when.
    pressed: Stored<Option<(String, f64)>>,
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
    /// Bumped by the Find command, which goes back to the find field.
    pub find_rev: Signal<u32>,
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
    /// Asks the visual editor for the menu of the caret's table column
    /// (true) or row.
    pub table_menu: Signal<Option<bool>>,
    back: Stored<Vec<Place>>,
    /// `#heading` or `#^block` to go to once the note being opened shows.
    anchor: Stored<Option<String>>,
    forward: Stored<Vec<Place>>,
    closed: Stored<Vec<String>>,
    errors: Stored<Vec<String>>,
    /// The editor of the open note, for edits made elsewhere (a checkbox in
    /// the tasks list, a card moved on a board) to join its undo history.
    pub editor: ComponentRef<nsh_base::Editor>,
    /// The WYSIWYG editor's session while it is the one shown; replace it
    /// with [`Store::set_rich`], which keeps what it holds.
    pub rich: Stored<Option<nsh_base::rich_editor::view::EditorSession>>,
    /// The visual editor's view, for its scroll and selection.
    pub rich_view: ComponentRef<nsh_base::rich_editor::view::RichEditor>,
    spots: Stored<BTreeMap<String, Spot>>,
    /// The vault's session is read: from now on changes to it are kept.
    restored: Stored<bool>,
    session_due: Stored<bool>,
    /// Bumped by each navigation: a slower, older one gives way.
    nav: Stored<u64>,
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

/// Words and characters of the body (frontmatter left out); a character is
/// what a person sees, so line breaks and tabs do not count.
pub fn counts(text: &str) -> Counts {
    let body = md::without_table_looks(md::split_frontmatter(text).1);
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

/// A path's file name without its folder and `.md`.
pub fn stem_of(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_end_matches(".md")
}

/// What people call the file or folder `path` under `root` (the vault, or an
/// entry of its trash): a view goes by the name in its file.
fn spoken_path(root: &std::path::Path, path: &str) -> String {
    if !path.starts_with(&format!("{META}/views/")) {
        return path.to_owned();
    }
    let name = std::fs::read_to_string(root.join(path))
        .ok()
        .and_then(|s| Some(serde_json::from_str::<ViewDef>(&s).ok()?.name))
        .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).to_owned());
    tf!("Bộ sưu tập {name}", name = name)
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
    md::hide_spoilers(out.trim_end()).into_owned()
}

fn now_ms() -> f64 {
    nsh_core::time::unix_ms()
}

/// The settings of the last run; their language is in use from here on.
fn kept_settings() -> Settings {
    let s: Settings = nsh_core::storage::Storage::get_item(SETTINGS)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    crate::lang::set(&s.language);
    s
}

impl Store {
    /// A store for another vault, living as long as this one: a window that
    /// closes must not cancel its last save.
    pub fn another(&self) -> Self {
        let store = Store {
            updates: self.updates,
            ..self.owner.run(Store::new)
        };
        // Its window may be the last to close: gone from
        // `commands::open_stores` by the time the app quits.
        self.owner.run(|| {
            nsh_core::element::desktop::on_app_quit(move || async move {
                store.leave().await;
                if store.session_due.get() {
                    store.save_session();
                }
            })
        });
        store
    }

    pub fn new() -> Self {
        Self {
            owner: Owner::current(),
            engine: stored(None),
            vault_name: signal(None),
            vault_root: signal(None),
            read_only: signal(false),
            notes: signal(Vec::new()),
            folders: signal(Vec::new()),
            subject: signal(String::new()),
            live_title: signal(None),
            keys_rev: signal(0),
            tags: signal(Vec::new()),
            views: signal(Vec::new()),
            indexing: signal(None),
            updates: Updates::new(),
            loaded: signal(None),
            tabs: signal(Vec::new()),
            temp: signal(None),
            pressed: stored(None),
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
            inspector_open: signal(false),
            search_query: signal(String::new()),
            reading: signal(false),
            source: signal(false),
            finding: signal(false),
            find_query: signal(String::new()),
            find_rev: signal(0),
            found: signal(None),
            favorites: signal(Vec::new()),
            settings: signal(kept_settings()),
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
            table_menu: signal(None),
            back: stored(Vec::new()),
            anchor: stored(None),
            forward: stored(Vec::new()),
            closed: stored(Vec::new()),
            errors: stored(Vec::new()),
            editor: component_ref::<nsh_base::Editor>(),
            rich: stored(None),
            rich_view: component_ref::<nsh_base::rich_editor::view::RichEditor>(),
            spots: stored(BTreeMap::new()),
            restored: stored(false),
            session_due: stored(false),
            nav: stored(0),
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

    /// Whether the note at `path` is the page in view.
    pub fn shows(&self, path: &str) -> bool {
        self.main.with(|m| *m == Main::Note)
            && self
                .loaded
                .with(|l| l.as_ref().is_some_and(|l| l.path == path))
    }

    /// What the note `path` is called now: as typed for the open one, else
    /// as indexed.
    pub fn title_of(&self, path: &str) -> Option<String> {
        self.typed_title(path).or_else(|| {
            self.notes
                .with(|n| n.iter().find(|r| r.path == path).map(|r| r.title.clone()))
        })
    }

    /// The title typed so far, while `path` is open and follows its first line.
    pub fn typed_title(&self, path: &str) -> Option<String> {
        self.live_title.with(|l| {
            l.as_ref()
                .filter(|(p, _)| p == path)
                .map(|(_, t)| t.clone())
        })
    }

    /// Starts or stops following the first line of the open note, by its
    /// text as loaded or saved.
    fn follow_title(&self, path: &str, text: &str) {
        let stem = stem_of(path);
        let live = md::is_untitled(stem)
            && md::split_frontmatter(text)
                .0
                .lines()
                .all(|l| !l.starts_with("title:"));
        self.set_live_title(live.then(|| (path.to_owned(), md::parse(text, stem).title)));
    }

    fn set_live_title(&self, to: Option<(String, String)>) {
        if self.live_title.with_untracked(|l| *l != to) {
            self.live_title.set(to);
        }
    }

    /// The first line changed: the tab and the sidebar say so at once.
    fn retitle(&self, first_line: impl FnOnce() -> Option<String>) {
        if let Some((path, _)) = self.live_title.get_untracked() {
            let title = first_line().unwrap_or_else(|| md::UNTITLED.to_owned());
            self.set_live_title(Some((path, title)));
        }
    }

    /// The open note's text as last typed.
    pub fn current_text(&self) -> String {
        self.sync_rich();
        self.text.get()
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
            // Another vault may be open here: nothing typed in it is lost.
            if this.engine().is_some() {
                this.leave().await;
                this.save_session();
            }
            this.restored.replace(false);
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
                    this.say(tf!("Không mở được kho: {e}", e = e), true);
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
                this.temp.set(None);
                this.pinned.set(Vec::new());
                this.side.set(None);
                this.main.set(Main::Note);
            });
            this.back.replace(Vec::new());
            this.forward.replace(Vec::new());
            this.nav_changed();
            if read_only {
                this.say(
                    tr("Kho đang mở ở một cửa sổ Corvi khác: chế độ chỉ đọc."),
                    true,
                );
            }
            this.refresh_lists().await;
            this.load_favorites().await;
            // The session first, from the files: a long indexing must not
            // hold back the page the person left.
            let first_time = nsh_core::storage::Storage::get_item(&this.session_key()).is_none();
            this.restore_session().await;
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
            // The first time here: a first note, once they are listed.
            if first_time && this.loaded.with_untracked(Option::is_none) {
                let first = this.home().or_else(|| {
                    this.notes
                        .with_untracked(|n| n.first().map(|n| n.path.clone()))
                });
                if let Some(p) = first {
                    this.load(p, false, false).await;
                }
            }
        });
    }

    fn stored_json<T: serde::de::DeserializeOwned>(key: &str) -> Option<T> {
        nsh_core::storage::Storage::get_item(key).and_then(|s| serde_json::from_str(&s).ok())
    }

    /// Puts back the tabs, the open note, the panes and the carets of the
    /// last run; notes gone since are left out.
    async fn restore_session(&self) {
        let Some(engine) = self.engine() else { return };
        // Before `Session`, only the tabs were kept, the open note last.
        let session = Self::stored_json::<Session>(&self.session_key()).unwrap_or_else(|| {
            let tabs = Self::stored_json::<Vec<String>>(&self.key("tabs")).unwrap_or_default();
            Session {
                open: tabs.last().cloned(),
                tabs,
                ..Default::default()
            }
        });
        let recent: Vec<String> = Self::stored_json(&self.key("recent")).unwrap_or_default();
        let pinned: Vec<String> = Self::stored_json(&self.key("pinned")).unwrap_or_default();
        let wanted: std::collections::BTreeSet<String> = session
            .tabs
            .iter()
            .chain(&session.open)
            .chain(&session.side)
            .chain(&recent)
            .chain(&pinned)
            .cloned()
            .collect();
        let here = with_engine(engine, move |e| {
            wanted
                .into_iter()
                .filter(|p| e.vault.abs(p).is_ok_and(|a| a.is_file()))
                .collect::<std::collections::BTreeSet<_>>()
        })
        .await;
        let keep = |v: Vec<String>| -> Vec<String> {
            v.into_iter().filter(|p| here.contains(p)).collect()
        };
        let tabs = keep(session.tabs);
        let temp = session.temp.filter(|p| tabs.contains(p));
        let open = session
            .open
            .filter(|p| here.contains(p))
            .or_else(|| tabs.last().cloned())
            .or_else(|| pinned.iter().find(|p| here.contains(*p)).cloned());
        self.spots.replace(session.spots);
        batch(|| {
            self.recent.set(keep(recent));
            self.pinned.set(keep(pinned));
            self.side.set(session.side.filter(|p| here.contains(p)));
            self.side_below.set(session.side_below);
            self.sidebar_open.set(session.sidebar);
            self.inspector_open.set(session.inspector);
            self.source.set(session.source);
            self.collapsed.set(session.collapsed);
            // A note opened meanwhile keeps its tab.
            if self.temp.with_untracked(Option::is_none) {
                self.temp.set(temp);
            }
            self.tabs.update(|t| {
                let late = std::mem::replace(t, tabs);
                for p in late {
                    if !t.contains(&p) {
                        t.push(p);
                    }
                }
            });
            self.order_tabs();
        });
        if let Some(p) = open {
            if self.loaded.with_untracked(Option::is_none) {
                self.load(p, false, false).await;
            }
        }
        if let Some(v) = session.view {
            if self.main.get_untracked() == Main::Note
                && self
                    .views
                    .with_untracked(|vs| vs.iter().any(|(f, _)| *f == v))
            {
                self.main.set(Main::View(v));
            }
        }
        self.restored.replace(true);
    }

    async fn refresh_lists(&self) {
        let Some(engine) = self.engine() else { return };
        let (notes, folders, tags, views) = with_engine(engine, |e| {
            (
                e.index.notes().unwrap_or_default(),
                e.vault.folders(),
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
            self.folders.set(folders);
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
                    self.say(
                        tf!("“{path}” đã bị xóa hoặc đổi tên bên ngoài.", path = path),
                        true,
                    );
                    self.close_note(&path);
                }
                _ => {}
            }
        }
    }

    // -- notes ------------------------------------------------------------

    /// Opens a note in the editor (saving the current one first), and
    /// remembers the place it leaves for Back.
    /// A note with no tab yet takes the temporary one.
    pub fn open(&self, path: String) {
        self.open_then(path, || {});
    }

    /// [`Self::open`], then `then` once the note shows (never if another
    /// note was opened meanwhile).
    pub fn open_then(&self, path: String, then: impl FnOnce() + 'static) {
        self.leaving((Main::Note, Some(path.clone())));
        self.go(path, then);
    }

    /// Opens a note in a tab of its own that stays: one just made, or
    /// brought back.
    pub fn open_kept(&self, path: String) {
        self.tabs.update(|t| {
            if !t.contains(&path) {
                t.push(path.clone());
            }
        });
        self.keep_tab(&path);
        self.open(path);
    }

    /// A press on a note's row or tab opens it; a double one keeps its tab.
    // ponytail: buttons do not report click counts, so two presses within a
    // fixed DOUBLE_PRESS_MS; use the system's interval once they do.
    pub fn open_pressed(&self, path: String) {
        let now = now_ms();
        let last = self.pressed.replace(Some((path.clone(), now)));
        self.open(path.clone());
        if last.is_some_and(|(p, at)| p == path && now - at < DOUBLE_PRESS_MS) {
            self.keep_tab(&path);
        }
    }

    /// Gives `path` a tab if it has none: the temporary one's place, or a
    /// new one at the end; either way it is now the temporary tab.
    fn place_tab(&self, path: &str) {
        if self.tabs.with_untracked(|t| t.iter().any(|p| p == path)) {
            return;
        }
        let old = self.temp.get_untracked();
        batch(|| {
            self.tabs
                .update(|t| match t.iter().position(|p| Some(p) == old.as_ref()) {
                    Some(i) => t[i] = path.to_owned(),
                    None => t.push(path.to_owned()),
                });
            self.temp.set(Some(path.to_owned()));
        });
    }

    /// Makes the tab of `path` stay when other notes open.
    pub fn keep_tab(&self, path: &str) {
        self.place_tab(path);
        if self.temp.with_untracked(|t| t.as_deref() == Some(path)) {
            self.temp.set(None);
        }
    }

    /// Shows a page of its own (a database view, the tasks), Back returning
    /// from it.
    pub fn show_page(&self, page: Main) {
        self.leaving((page.clone(), self.open_path()));
        self.nav.with(|n| *n += 1);
        self.main.set(page);
        self.show_editor.set(false);
    }

    fn here(&self) -> Place {
        (self.main.get_untracked(), self.open_path())
    }

    fn leaving(&self, to: Place) {
        let here = self.here();
        if here == to || here == (Main::Note, None) {
            return;
        }
        self.back.with(|b| {
            b.push(here);
            let n = b.len().saturating_sub(100);
            b.drain(..n);
        });
        self.forward.replace(Vec::new());
        self.nav_changed();
    }

    fn nav_changed(&self) {
        self.can_back.set(self.back.with(|b| !b.is_empty()));
        self.can_forward.set(self.forward.with(|f| !f.is_empty()));
    }

    pub fn go_back(&self) {
        self.step(self.back, self.forward);
    }

    pub fn go_forward(&self) {
        self.step(self.forward, self.back);
    }

    /// Goes to the last place of `from` that is still there, `to` keeping
    /// this one.
    fn step(&self, from: Stored<Vec<Place>>, to: Stored<Vec<Place>>) {
        let here = self.here();
        let exists = |p: &String| {
            self.notes
                .with_untracked(|n| n.iter().any(|r| r.path == *p))
        };
        let place = loop {
            match from.with(Vec::pop) {
                None => break None,
                Some(p) if p == here => {}
                Some((Main::Note, Some(p))) if !exists(&p) => {}
                Some((Main::View(f), _))
                    if !self
                        .views
                        .with_untracked(|v| v.iter().any(|(x, _)| *x == f)) => {}
                Some(p) => break Some(p),
            }
        };
        if let Some((page, path)) = place {
            to.with(|t| t.push(here));
            match (page, path) {
                (Main::Note, Some(p)) => self.go(p, || {}),
                (Main::Note, None) => self.main.set(Main::Note),
                (page, _) => {
                    self.nav.with(|n| *n += 1);
                    self.main.set(page);
                    self.show_editor.set(false);
                }
            }
        }
        self.nav_changed();
    }

    /// Opens a note without touching Back and Forward, then runs `then`.
    fn go(&self, path: String, then: impl FnOnce() + 'static) {
        self.recent.update(|r| {
            r.retain(|p| *p != path);
            r.insert(0, path.clone());
            r.truncate(20);
        });
        let _ = nsh_core::storage::Storage::set_item(
            &self.key("recent"),
            serde_json::to_string(&self.recent.get_untracked()).unwrap_or_default(),
        );
        self.nav.with(|n| *n += 1);
        if self.open_path().as_deref() == Some(path.as_str()) {
            // Here already: the caret and the undo history stay.
            self.main.set(Main::Note);
            self.show_editor.set(true);
            if let Some(a) = self.anchor.replace(None) {
                self.jump_anchor(&a);
            }
            then();
            return;
        }
        let nav = self.nav.get();
        let this = *self;
        self.spawn(async move {
            this.leave().await;
            if this.nav.get() == nav {
                this.load(path.clone(), false, true).await;
                if this.nav.get() == nav && this.open_path() == Some(path) {
                    then();
                }
            }
        });
    }

    /// Before the open note goes: an input method's composition is committed
    /// into it, then it is saved. What cannot be saved is kept as a draft,
    /// offered above the note at once.
    pub async fn leave(&self) {
        if let Some(s) = self.rich.get().filter(|s| s.composing()) {
            s.blur();
            // The commit's change event comes a turn later.
            timer(Duration::from_millis(50)).await;
        }
        self.flush().await;
        if matches!(
            self.save_state.get_untracked(),
            SaveState::Conflict(_) | SaveState::Error(_)
        ) {
            let (Some(engine), Some(path)) = (self.engine(), self.open_path()) else {
                return;
            };
            let text = self.current_text();
            let (p, t) = (path.clone(), text.clone());
            let kept = with_engine(engine, move |e| e.vault.write_draft(&p, &t)).await;
            if let Err(e) = kept {
                self.say(
                    tf!(
                        "Không giữ được bản nháp của “{path}”: {e}",
                        path = path,
                        e = e
                    ),
                    true,
                );
            }
            self.drafts.update(|d| {
                d.retain(|(p, _)| *p != path);
                d.push((path, text));
            });
        }
    }

    /// `reload`: the same note again (no new tab); `show`: bring the note page up.
    /// Makes `text`, which the file at `path` holds as `rev`, the open note.
    fn put(&self, path: &str, text: String, rev: corvi_core::vault::Rev) {
        let generation = self.generation.with(|g| {
            *g += 1;
            *g
        });
        self.text.replace(text.clone());
        self.rich_stale.replace(false);
        self.rev.replace(Some(rev));
        batch(|| {
            self.words.set(counts(&text));
            self.follow_title(path, &text);
            self.loaded.set(Some(Loaded {
                path: path.to_owned(),
                text,
                generation,
            }));
            self.save_state.set(SaveState::Saved);
        });
    }

    async fn load(&self, path: String, reload: bool, show: bool) {
        let Some(engine) = self.engine() else { return };
        let p = path.clone();
        let nav = self.nav.get();
        let doc = with_engine(engine, move |e| e.vault.read(&p)).await;
        // Another note was asked for while this one was read.
        if show && self.nav.get() != nav {
            return;
        }
        // Keys typed into the note shown until now.
        if self.open_path().is_some_and(|o| o != path) {
            self.flush().await;
        }
        // The quiet first open (startup) never replaces a note opened meanwhile.
        if !reload && !show && self.loaded.with_untracked(Option::is_some) {
            return;
        }
        match doc {
            Ok(doc) => {
                batch(|| {
                    self.put(&path, doc.text, doc.rev);
                    if show {
                        self.main.set(Main::Note);
                        self.show_editor.set(true);
                    }
                    if !reload {
                        self.place_tab(&path);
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
            Err(e) => self.say(
                tf!("Không đọc được “{path}”: {e}", path = path, e = e),
                true,
            ),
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
        if self.temp.with_untracked(|t| t.as_ref() == Some(&path)) {
            self.temp.set(None);
        }
        self.closed.with(|c| c.push(path.clone()));
        let this = *self;
        self.spawn(async move {
            if this.open_path().as_deref() == Some(path.as_str()) {
                this.leave().await;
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
        self.retitle(|| md::line_title(md::split_frontmatter(text).1));
        self.mark_dirty();
    }

    /// The WYSIWYG editor's document changed: saved like [`Store::edited`],
    /// its Markdown made only when something reads the text.
    pub fn rich_edited(&self) {
        if self.read_only.get_untracked() {
            return;
        }
        self.rich_stale.replace(true);
        self.retitle(|| self.rich.get().and_then(|s| crate::rich::first_line(&s)));
        self.mark_dirty();
    }

    fn mark_dirty(&self) {
        // Written in, it is no longer only looked at.
        if let Some(p) = self.open_path() {
            self.keep_tab(&p);
        }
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

    /// Saves now if there is anything to save, and waits for it: a save
    /// under way too, and what was typed during it.
    pub async fn flush(&self) {
        let mut retried = false;
        while self.engine().is_some() && self.open_path().is_some() {
            if let Some(t) = self.save_timer.replace(None) {
                t.cancel();
            }
            if self.saving.get() {
                timer(Duration::from_millis(10)).await;
                continue;
            }
            match self.save_state.get_untracked() {
                SaveState::Dirty => self.save_now().await,
                SaveState::Error(_) if !retried => {
                    retried = true;
                    self.save_now().await;
                }
                _ => return,
            }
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
                self.follow_title(&path, &text);
                let title = md::parse(&text, stem_of(&path)).title;
                let row = self.notes.with_untracked(|n| {
                    n.iter()
                        .position(|r| r.path == path)
                        .map(|i| (i, n[i].title != title))
                });
                match row {
                    // One row changes in place: a big vault is not listed
                    // again for each new title.
                    Some((i, true)) => batch(|| {
                        self.notes.update(|n| n[i].title = title);
                        self.index_rev.update(|r| *r += 1);
                    }),
                    Some(_) => {}
                    None => self.refresh_lists().await,
                }
                self.refresh_inspector(path).await;
            }
            Err(state) => {
                if let SaveState::Error(e) = &state {
                    self.say(
                        tf!("Chưa lưu được: {e}. Bản nháp được giữ lại.", e = e),
                        true,
                    );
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
                        &tf!("{a} (bản của tôi)", a = file.trim_end_matches(".md")),
                    );
                    e.vault.save(&rel, &mine, None).map(|_| rel)
                })
                .await;
                match copy {
                    Ok(rel) => this.say(
                        tf!("Bản đang sửa được lưu thành “{rel}”.", rel = rel),
                        false,
                    ),
                    Err(e) => {
                        this.say(tf!("Không lưu được bản sao: {e}", e = e), true);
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
            self.say(tr("Tab đang ghim: bỏ ghim trước khi đóng."), false);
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
        self.keep_tab(&path);
        self.order_tabs();
        self.save_pinned();
    }

    /// Puts the tab of `path` at `to` among the tabs; pinned ones stay first.
    pub fn move_tab(&self, path: &str, to: usize) {
        let place = |list: &mut Vec<String>, to: usize| {
            if let Some(from) = list.iter().position(|p| p == path) {
                let p = list.remove(from);
                list.insert(to.min(list.len()), p);
            }
        };
        self.keep_tab(path);
        self.tabs.update(|t| place(t, to));
        if self.pinned.with_untracked(|p| p.iter().any(|p| p == path)) {
            self.pinned.update(|p| place(p, to));
            self.save_pinned();
        }
        self.order_tabs();
    }

    /// Moves the open note's tab `by` places.
    pub fn shift_tab(&self, by: isize) {
        let Some(p) = self.open_path() else { return };
        let at = self.tabs.with_untracked(|t| t.iter().position(|x| *x == p));
        if let Some(to) = at.and_then(|i| i.checked_add_signed(by)) {
            self.move_tab(&p, to);
        }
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
        self.key("pinned")
    }

    fn folds_key(&self) -> String {
        self.key("folds")
    }

    /// The folded headings of the note `path` (their `rich::heading_key`s),
    /// kept per note and vault between runs.
    pub fn fold_keys(&self, path: &str) -> Vec<String> {
        self.all_folds().remove(path).unwrap_or_default()
    }

    pub fn set_fold_keys(&self, path: &str, keys: Vec<String>) {
        let mut all = self.all_folds();
        if keys.is_empty() {
            all.remove(path);
        } else {
            all.insert(path.to_owned(), keys);
        }
        self.save_folds(all);
    }

    fn all_folds(&self) -> BTreeMap<String, Vec<String>> {
        nsh_core::storage::Storage::get_item(&self.folds_key())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_folds(&self, all: BTreeMap<String, Vec<String>>) {
        let _ = nsh_core::storage::Storage::set_item(
            &self.folds_key(),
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
                self.open_kept(p);
                return;
            }
        }
    }

    fn home_key(&self) -> String {
        self.key("home")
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

    /// The storage key of `what` for the open vault.
    fn key(&self, what: &str) -> String {
        let root = self.vault_root.get_untracked().unwrap_or_default();
        format!(
            "corvi.{what}.{:016x}",
            corvi_core::text::fnv64(root.to_string_lossy().as_bytes())
        )
    }

    fn session_key(&self) -> String {
        self.key("session")
    }

    /// Where the caret and the scroll of a note were left.
    pub fn spot(&self, path: &str) -> Spot {
        self.spots
            .with(|s| s.get(path).copied())
            .unwrap_or_default()
    }

    /// The caret or the scroll of a note moved.
    pub fn set_spot(&self, path: &str, f: impl FnOnce(&mut Spot)) {
        self.spots.with(|s| match s.get_mut(path) {
            Some(spot) => f(spot),
            None => f(s.entry(path.to_owned()).or_default()),
        });
        self.session_changed();
    }

    /// Keeps the session soon: at most twice a second, whatever moves.
    pub fn session_changed(&self) {
        if !self.restored.get() || self.session_due.replace(true) {
            return;
        }
        let this = *self;
        self.spawn(async move {
            timer(Duration::from_millis(500)).await;
            this.session_due.replace(false);
            this.save_session();
        });
    }

    /// Keeps the tabs, the panes and the carets for the next run.
    pub fn save_session(&self) {
        if !self.restored.get() {
            return;
        }
        let tabs = self.tabs.get_untracked();
        // Only what may be opened again soon keeps its caret.
        self.spots.with(|s| {
            s.retain(|p, _| tabs.contains(p) || self.recent.with_untracked(|r| r.contains(p)))
        });
        let session = Session {
            tabs,
            temp: self.temp.get_untracked(),
            open: self.open_path(),
            view: match self.main.get_untracked() {
                Main::View(f) => Some(f),
                _ => None,
            },
            side: self.side.get_untracked(),
            side_below: self.side_below.get_untracked(),
            sidebar: self.sidebar_open.get_untracked(),
            inspector: self.inspector_open.get_untracked(),
            source: self.source.get_untracked(),
            collapsed: self.collapsed.get_untracked(),
            spots: self.spots.get(),
        };
        let _ = nsh_core::storage::Storage::set_item(
            &self.session_key(),
            serde_json::to_string(&session).unwrap_or_default(),
        );
    }

    pub fn set_settings(&self, f: impl FnOnce(&mut Settings)) {
        let mut s = self.settings.get_untracked();
        f(&mut s);
        crate::lang::set(&s.language);
        // Every window shows them.
        for store in crate::commands::open_stores(*self) {
            store.settings.set(s.clone());
        }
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
                self.say(tr("Đã đánh dấu khối này."), false);
            }
            None => self.say(tr("Đặt con trỏ vào một đoạn có chữ để đánh dấu."), false),
        }
    }

    /// Bookmarks (or un-bookmarks) the open note's folder as `folder/`.
    pub fn bookmark_folder(&self) {
        match self
            .open_path()
            .and_then(|p| p.rsplit_once('/').map(|(f, _)| format!("{f}/")))
        {
            Some(folder) => self.toggle_bookmark(folder),
            None => self.say(
                tr("Note này nằm ở gốc kho, không trong thư mục nào."),
                false,
            ),
        }
    }

    /// Opens a favorite: a note, `note#heading`, `note#^block`, `folder/`
    /// (shown in the tree, its parents opened), or `?query` (the search popup).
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
            self.overlay.set(Overlay::Search);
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
        self.favorites
            .update(|f| match f.iter().position(|p| *p == path) {
                Some(i) => {
                    f.remove(i);
                }
                None => f.push(path),
            });
        self.save_favorites();
    }

    fn save_favorites(&self) {
        let Some(engine) = self.engine() else {
            return;
        };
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
                this.say(tf!("Không lưu được danh sách yêu thích: {e}", e = e), true);
            }
        });
    }

    /// Back to the welcome screen; the files stay where they are.
    pub fn close_vault(&self) {
        let this = *self;
        self.spawn(async move {
            this.leave().await;
            this.save_session();
            this.restored.replace(false);
            this.engine.replace(None);
            let _ = nsh_core::storage::Storage::remove_item(LAST_VAULT);
            batch(|| {
                this.vault_name.set(None);
                this.vault_root.set(None);
                this.loaded.set(None);
                this.tabs.set(Vec::new());
                this.temp.set(None);
                this.pinned.set(Vec::new());
                this.notes.set(Vec::new());
                this.folders.set(Vec::new());
                this.favorites.set(Vec::new());
                this.side.set(None);
                this.overlay.set(Overlay::None);
            });
            this.back.replace(Vec::new());
            this.forward.replace(Vec::new());
            this.nav_changed();
        });
    }

    /// A copy of a note beside it, with an id of its own.
    pub fn duplicate(&self, path: String) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            this.flush().await;
            let Some(text) = this.note_text(path.clone()).await else {
                this.say(tf!("Không đọc được “{path}”.", path = path), true);
                return;
            };
            let r = with_engine(engine, move |e| {
                let (folder, file) = path.rsplit_once('/').unwrap_or(("", &path));
                let rel = e.vault.unique_path(
                    folder,
                    &tf!("{a} (bản sao)", a = file.trim_end_matches(".md")),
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
                    this.open_kept(rel);
                }
                Err(e) => this.say(tf!("Không nhân bản được: {e}", e = e), true),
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
            let title = this.title_of(&path).unwrap_or_default();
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
                _ => this.say(tr("Không chèn được mẫu."), true),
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
                this.say(tr("Kho đang ở chế độ chỉ đọc."), true);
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
                                .ok_or(tr("tệp không có tên"))?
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
                    let image = md::media(&rel).is_some();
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
                // Each a paragraph of its own: pictures one under another.
                Ok(links) if this.insert_at_caret(&links.join("\n\n")) => {}
                Ok(links) => {
                    // Reading mode: append to the text instead.
                    let text = format!(
                        "{}\n{}\n",
                        this.current_text().trim_end(),
                        links.join("\n\n")
                    );
                    this.edited(&text);
                    this.flush().await;
                    if let Some(p) = this.open_path() {
                        this.load(p, true, false).await;
                    }
                }
                Err(e) => this.say(tf!("Không chèn được tệp: {e}", e = e), true),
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

    /// Files or a picture pasted into the visual editor.
    pub fn pasted(&self, e: &nsh_base::rich_editor::view::RichEditorPastedFiles) {
        for f in &e.too_large {
            self.say(
                tf!(
                    "“{name}” quá lớn để dán: hãy kéo tệp vào note.",
                    name = f.name
                ),
                true,
            );
        }
        let text = e.text.trim();
        // Word and Excel put a picture of the copied text beside it.
        if e.uris.is_empty() && !text.is_empty() && !text.starts_with("http") {
            let html = corvi_core::convert::html_to_md(&e.html);
            self.insert_at_caret(if html.trim().is_empty() { text } else { &html });
            return;
        }
        let mut items: Vec<Incoming> = e
            .uris
            .iter()
            .filter_map(|u| nsh_core::access::file_url_path(u))
            .map(Incoming::File)
            .collect();
        // A copied file may come with its icon or its bytes too.
        if items.is_empty() {
            items.extend(e.files.iter().map(|f| Incoming::Bytes {
                name: pasted_name(&f.name, &f.mime),
                data: f.data.clone(),
            }));
        }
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
                    let name = pasted_name("", &mime);
                    this.attach(vec![Incoming::Bytes { name, data }]);
                }
                None => this.say(tr("Clipboard không có ảnh hay tệp."), false),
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
                        tf!("Corvi {a}\nOS: {b} {c}\nKho: {d}\nChỉ đọc: {e}\nSố tệp: {f}\nSố note trong chỉ mục: {g}\nSố liên kết: {h}\nSố việc: {i}\n", a = env!("CARGO_PKG_VERSION"), b = std::env::consts::OS, c = std::env::consts::ARCH, d = root.map(|r| r.display().to_string()).unwrap_or_default(), e = e.vault.read_only(), f = e.vault.list().len(), g = e.index.count().unwrap_or(0), h = e.index.link_count().unwrap_or(0), i = e.index.task_count().unwrap_or(0))
                    })
                    .await
                }
                None => tf!("Corvi {a}\nChưa mở kho\n", a = env!("CARGO_PKG_VERSION")),
            };
            let text = tf!("{report}\nLỗi gần đây:\n{a}\n", report = report, a = errors.join("\n"));
            let file = cache_dir_for_index().unwrap_or_default().join("corvi-diagnostics.txt");
            match corvi_core::vault::write_atomic(&file, text.as_bytes()) {
                Ok(()) => {
                    this.say(tf!("Đã ghi báo cáo chẩn đoán: {a}", a = file.display()), false);
                    let _ = reveal_path(file).await;
                }
                Err(e) => this.say(tf!("Không ghi được báo cáo: {e}", e = e), true),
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
                    this.open_kept(rel);
                }
                Err(e) => this.say(tf!("Không tạo được note: {e}", e = e), true),
            }
        });
    }

    /// Makes an empty note in `folder` ("" is the vault's root) and opens it
    /// to be written in: no name asked, its first line becomes its title.
    pub fn new_note(&self, folder: String) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let f = folder.clone();
            let made = with_engine(engine, move |e| {
                let rel = e.vault.create_untitled(&f)?;
                let _ = e.index.update(&e.vault, &rel);
                Ok::<_, SaveError>(rel)
            })
            .await;
            match made {
                Ok(rel) => {
                    batch(|| {
                        this.notes.update(|n| {
                            n.retain(|r| r.path != rel);
                            n.push(NoteRow {
                                path: rel.clone(),
                                title: md::UNTITLED.into(),
                                icon: None,
                            })
                        });
                        this.unfold(&folder);
                        this.reading.set(false);
                        this.finding.set(false);
                    });
                    this.open_kept(rel);
                }
                Err(e) => this.say(tf!("Không tạo được note: {e}", e = e), true),
            }
        });
    }

    /// Opens `folder` and the folders around it in the tree.
    fn unfold(&self, folder: &str) {
        let shut = |p: &String| folder == p || folder.starts_with(&format!("{p}/"));
        if self.collapsed.with_untracked(|c| c.iter().any(shut)) {
            self.collapsed.update(|c| c.retain(|p| !shut(p)));
        }
    }

    /// Makes the folder `name` (or `a/b`) inside `parent` ("" is the root).
    pub fn create_folder(&self, parent: String, name: String) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let rel = format!("{parent}/{name}");
            match with_engine(engine, move |e| e.vault.create_folder(&rel)).await {
                Ok(rel) => {
                    this.unfold(&rel);
                    this.refresh_lists().await;
                }
                Err(e) => this.say(tf!("Không tạo được thư mục: {e}", e = e), true),
            }
        });
    }

    /// Gives the folder `from` the name `name`; its notes, open or not, and
    /// what names them follow.
    pub fn rename_folder(&self, from: String, name: String) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            this.flush().await;
            if this.open_path().is_some() && this.save_state.get_untracked() != SaveState::Saved {
                this.say(tr("Note chưa lưu được: xử lý xong rồi hãy đổi tên."), true);
                return;
            }
            // As in `rename_open`: no save to the old place meanwhile.
            this.saving.replace(true);
            let before = this.current_text();
            let (open, f) = (this.open_path(), from.clone());
            let result = with_engine(engine, move |e| {
                let (to, changed, failed) = e.index.rename_folder(&e.vault, &f, &name)?;
                let open = open.map(|p| moved_path(&p, &f, &to).unwrap_or(p));
                let doc = open.and_then(|p| e.vault.read(&p).ok().map(|d| (p, d)));
                Ok::<_, String>((to, changed, failed, doc))
            })
            .await;
            this.saving.replace(false);
            match result {
                Ok((to, changed, failed, doc)) => {
                    let now = this.open_path();
                    batch(|| {
                        this.moved(&from, &to);
                        if let Some((path, doc)) = doc.filter(|(path, _)| {
                            now.is_some_and(|p| moved_path(&p, &from, &to).unwrap_or(p) == *path)
                        }) {
                            this.put_moved(&path, doc, &before);
                        }
                    });
                    if failed == 0 {
                        this.say(
                            tf!(
                                "Đã đổi tên, cập nhật liên kết trong {changed} note.",
                                changed = changed
                            ),
                            false,
                        );
                    } else {
                        this.say(
                            tf!(
                                "Đã đổi tên, nhưng không sửa được liên kết trong {n} note.",
                                n = failed
                            ),
                            true,
                        );
                    }
                    this.refresh_lists().await;
                    if let Some(p) = this.open_path() {
                        this.refresh_inspector(p).await;
                    }
                }
                Err(e) => {
                    this.say(tf!("Không đổi tên được: {e}", e = e), true);
                    this.flush().await;
                }
            }
        });
    }

    /// Calls the view saved as `file` `name`; notes that embed it follow.
    pub fn rename_view(&self, file: String, name: String) {
        // Embeds are `![[view:Name]]`: none of what a link gives a meaning,
        // and one view per name.
        let name = corvi_core::vault::sanitize_name(&name);
        if untracked(|| self.view_named(&name)).is_some_and(|f| f != file) {
            self.say(tf!("Đã có bộ sưu tập tên “{name}”.", name = name), true);
            return;
        }
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            this.flush().await;
            let result = with_engine(engine, move |e| -> Result<(), String> {
                let def = views::load(&e.vault).into_iter().find(|(f, _)| *f == file);
                let (_, def) = def.ok_or("entity not found")?;
                let mut def = def?;
                let old = std::mem::replace(&mut def.name, name.clone());
                views::save(&e.vault, &file, &def).map_err(|e| e.to_string())?;
                e.index
                    .rename_view_embeds(&e.vault, &old, &name)
                    .map_err(|e| e.to_string())?;
                Ok(())
            })
            .await;
            if let Err(e) = result {
                this.say(tf!("Không đổi tên được: {e}", e = e), true);
            }
            this.refresh_lists().await;
            // The open note may be one that embeds it.
            this.reconcile().await;
        });
    }

    /// Moves a saved view to the trash; the notes it shows stay.
    pub fn trash_view(&self, file: String) {
        if self.main.with_untracked(|m| *m == Main::View(file.clone())) {
            self.main.set(Main::Note);
        }
        self.trash(format!("{META}/views/{file}"));
    }

    /// Moves a note, open or not, a folder with its notes or a view's file
    /// to the vault's trash.
    pub fn trash(&self, path: String) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            this.flush().await;
            let p = path.clone();
            let result = with_engine(engine, move |e| {
                let name = spoken_path(e.vault.root(), &p);
                e.vault.trash(&p).map(|_| name)
            })
            .await;
            match result {
                Ok(name) => {
                    this.say(tf!("Đã chuyển “{path}” vào thùng rác.", path = name), false);
                    let gone = |p: &String| moved_path(p, &path, "").is_some();
                    if this.side.with_untracked(|s| s.as_ref().is_some_and(gone)) {
                        this.side.set(None);
                    }
                    let open = this.open_path();
                    let mut close = this.tabs.get_untracked();
                    close.retain(|p| gone(p) && Some(p) != open.as_ref());
                    // Last: the tab shown next is one that stays.
                    close.extend(open.filter(gone));
                    for p in close {
                        this.close_note(&p);
                    }
                    this.reindex().await;
                    if !path.ends_with(".md") {
                        this.refresh_lists().await;
                    }
                }
                Err(e) => this.say(tf!("Không xóa được: {e}", e = e), true),
            }
        });
    }

    /// What is in the trash, and what each is called.
    pub async fn trash_list(&self) -> Vec<(TrashEntry, String)> {
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        with_engine(engine, |e| {
            let trash = e.vault.root().join(META).join("trash");
            let named = |t: TrashEntry| {
                let name = spoken_path(&trash.join(&t.id), &t.path);
                (t, name)
            };
            e.vault.list_trash().into_iter().map(named).collect()
        })
        .await
    }

    pub fn restore_trash(&self, entry: TrashEntry) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            let result = with_engine(engine, move |e| {
                let rel = e.vault.restore(&entry)?;
                let name = spoken_path(e.vault.root(), &rel);
                Ok::<_, std::io::Error>((rel, name))
            })
            .await;
            match result {
                Ok((rel, name)) => {
                    this.say(tf!("Đã khôi phục “{rel}”.", rel = name), false);
                    this.reindex().await;
                    if rel.ends_with(".md") {
                        this.open_kept(rel);
                    } else {
                        this.unfold(&rel);
                        this.refresh_lists().await;
                    }
                }
                Err(e) => this.say(tf!("Không khôi phục được: {e}", e = e), true),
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
                        tr("Đã khôi phục phiên bản cũ (bản hiện tại vẫn nằm trong lịch sử)."),
                        false,
                    );
                    this.load(path, true, false).await;
                }
                Err(e) => this.say(tf!("Không khôi phục được: {e}", e = e), true),
            }
        });
    }

    /// Renames the open note and rewrites the links that pointed at it. A
    /// new name (not only a new folder) is also written as `title:`: from
    /// then on nothing typed in the note changes what it is called.
    /// `/Tên` moves it to the vault's root.
    pub fn rename_open(&self, new_name: String) {
        let this = *self;
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            this.flush().await;
            if this.save_state.get_untracked() != SaveState::Saved {
                this.say(tr("Note chưa lưu được: xử lý xong rồi hãy đổi tên."), true);
                return;
            }
            // What is typed while the file moves is kept for its new place:
            // no save goes to the old one meanwhile.
            this.saving.replace(true);
            let before = this.current_text();
            let from = path.clone();
            let shared = engine.clone();
            let result = with_engine(engine, move |e| -> Result<(String, usize, bool), String> {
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
                    return Ok((to, 0, true));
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
                let mut titled = true;
                let name = new_name.rsplit('/').next().unwrap_or("").trim();
                if name != stem_of(&from) {
                    titled = e.vault.read(&to).is_ok_and(|doc| {
                        md::set_field(&doc.text, "title", &md::Value::Text(name.to_owned()))
                            .is_ok_and(|t| e.vault.save(&to, &t, Some(doc.rev)).is_ok())
                    });
                }
                let _ = e.index.sync(&e.vault, |_, _| {});
                Ok((to, changed, titled))
            })
            .await;
            let moved_to = result.as_ref().ok().map(|r| r.0.clone());
            let doc = match moved_to {
                Some(to) => with_engine(shared, move |e| e.vault.read(&to)).await.ok(),
                None => None,
            };
            this.saving.replace(false);
            match result {
                Ok((to, changed, titled)) => {
                    if let Some(doc) = doc.filter(|_| this.open_path().as_ref() == Some(&path)) {
                        batch(|| {
                            this.moved(&path, &to);
                            this.put_moved(&to, doc, &before);
                        });
                    } else if to != path {
                        this.moved(&path, &to);
                    }
                    if titled {
                        this.say(
                            tf!("Đã đổi tên, cập nhật liên kết trong {changed} note.", changed = changed),
                            false,
                        );
                    } else {
                        this.say(
                            tr("Đã đổi tên tệp, nhưng không ghi được “title” vào phần YAML đang lỗi của note."),
                            true,
                        );
                    }
                    this.refresh_lists().await;
                    this.refresh_inspector(to).await;
                }
                Err(e) => {
                    this.say(tf!("Không đổi tên được: {e}", e = e), true);
                    // A save held back meanwhile goes now.
                    this.flush().await;
                }
            }
        });
    }

    /// Shows the open note from its file at `path`, `doc`, which was moved or
    /// rewritten while the editor held `before`. What was typed since is kept
    /// under the file's frontmatter, and saved.
    fn put_moved(&self, path: &str, doc: corvi_core::vault::Doc, before: &str) {
        let now = self.current_text();
        if now == before {
            self.put(path, doc.text, doc.rev);
            return;
        }
        let text = md::split_frontmatter(&doc.text).0.to_owned() + md::split_frontmatter(&now).1;
        self.put(path, text, doc.rev);
        self.mark_dirty();
    }

    /// The note or folder at `from` is now at `to`: everything that names it,
    /// or a note in it, follows.
    fn moved(&self, from: &str, to: &str) {
        let at = |p: &str| moved_path(p, from, to);
        let fix = |p: &mut String| {
            if let Some(new) = at(p) {
                *p = new;
            }
        };
        batch(|| {
            self.tabs.update(|t| t.iter_mut().for_each(fix));
            self.temp.update(|t| t.iter_mut().for_each(fix));
            self.recent.update(|t| t.iter_mut().for_each(fix));
            self.side.update(|s| s.iter_mut().for_each(fix));
            self.collapsed.update(|c| {
                *c = std::mem::take(c)
                    .into_iter()
                    .map(|p| at(&p).unwrap_or(p))
                    .collect()
            });
        });
        if self
            .pinned
            .with_untracked(|p| p.iter().any(|p| at(p).is_some()))
        {
            self.pinned.update(|t| t.iter_mut().for_each(fix));
            self.save_pinned();
        }
        for places in [self.back, self.forward] {
            places.with(|b| b.iter_mut().filter_map(|(_, p)| p.as_mut()).for_each(fix));
        }
        self.closed.with(|c| c.iter_mut().for_each(fix));
        self.spots.with(|s| {
            *s = std::mem::take(s)
                .into_iter()
                .map(|(p, spot)| (at(&p).unwrap_or(p), spot))
                .collect()
        });
        let folds = self.all_folds();
        if folds.keys().any(|p| at(p).is_some()) {
            self.save_folds(
                folds
                    .into_iter()
                    .map(|(p, keys)| (at(&p).unwrap_or(p), keys))
                    .collect(),
            );
        }
        if let Some(home) =
            nsh_core::storage::Storage::get_item(&self.home_key()).and_then(|h| at(&h))
        {
            self.set_home(Some(home));
        }
        let mut favs = self.favorites.get_untracked();
        favs.iter_mut().for_each(fix);
        if self.favorites.with_untracked(|f| *f != favs) {
            self.favorites.set(favs);
            self.save_favorites();
        }
    }

    /// Follows a `[[link]]` from the open note; a missing target is created.
    /// Opens `[[target]]`; `target#heading` and `target#^block` go on to
    /// that place, `#heading` alone stays in the open note.
    pub fn follow(&self, target: String) {
        if let Some(file) = target
            .strip_prefix("view:")
            .and_then(|n| untracked(|| self.view_named(n)))
        {
            self.show_page(Main::View(file));
            return;
        }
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
                    tf!(
                        "“{target}” trùng tên: {a}. Hãy ghi rõ đường dẫn.",
                        target = target,
                        a = ps.join(", ")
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
                            return Some(tr("Không có note nào khớp.").into());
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
                        return Some(views::as_markdown(&def, &rows, 50, tr("Tên"), &|n| {
                            tf!("… và {n} note nữa.", n = n)
                        }));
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
                        this.say(tf!("Không mở được “{target}”.", target = target), true);
                    }
                }
                None => this.say(
                    tf!("Không thấy tệp “{target}” trong kho.", target = target),
                    true,
                ),
            }
        });
    }

    /// Puts the caret at `#heading` or `#^block` of the open note.
    pub fn jump_anchor(&self, anchor: &str) {
        let text = self.current_text();
        let Some(line) = md::anchor_line(&text, anchor) else {
            self.say(
                tf!("Không thấy “#{anchor}” trong note này.", anchor = anchor),
                false,
            );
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
                    .ok_or_else(|| tr("không có checkbox ở dòng đó").to_owned()),
                FileEdit::Set(k, v) => md::set_field(&current, k, v),
                FileEdit::Remove(k) => md::remove_field(&current, k),
            };
            return match new {
                Ok(new) => {
                    self.replace_open_text(new).await;
                    true
                }
                Err(e) => {
                    self.say(
                        tf!("Không sửa được “{path}”: {e}", path = path, e = e),
                        true,
                    );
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
            Ok(_) => {
                // The other views on screen show the note too.
                self.index_rev.update(|r| *r += 1);
                true
            }
            Err(e) => {
                self.say(
                    tf!("Không sửa được “{path}”: {e}", path = path, e = e),
                    true,
                );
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

    /// The file of the view called `name`, as `![[view:name]]` finds it.
    pub fn view_named(&self, name: &str) -> Option<String> {
        let want = corvi_core::text::fold(name.trim());
        self.views.with(|v| {
            v.iter()
                .find(|(_, d)| {
                    d.as_ref()
                        .is_ok_and(|d| corvi_core::text::fold(&d.name) == want)
                })
                .map(|(f, _)| f.clone())
        })
    }

    /// Puts a table, a board or a calendar of the open note's subpages (the
    /// folder of its name) where the `/query` was typed, as
    /// `![[view:Name]]`; its view is made the first time.
    pub fn embed_view(
        &self,
        session: &nsh_base::rich_editor::view::EditorSession,
        layout: views::Layout,
    ) {
        crate::rich::clear_slash(session);
        let (this, session) = (*self, session.clone());
        self.spawn(async move {
            let (Some(engine), Some(path)) = (this.engine(), this.open_path()) else {
                return;
            };
            let folder = path.strip_suffix(".md").unwrap_or(&path).to_owned();
            let title = this
                .title_of(&path)
                .unwrap_or_else(|| stem_of(&path).to_owned());
            let label = crate::views_ui::layout_name(layout);
            match with_engine(engine, move |e| {
                views::ensure(&e.vault, &folder, &title, layout, label)
            })
            .await
            {
                Ok(name) => {
                    this.refresh_lists().await;
                    crate::rich::insert(&session, &format!("![[view:{name}]]\n"));
                }
                Err(e) => this.say(tf!("Không lưu được view: {e}", e = e), true),
            }
        });
    }

    pub fn save_view(&self, file: String, def: ViewDef) {
        let this = *self;
        self.spawn(async move {
            let Some(engine) = this.engine() else { return };
            if let Err(e) = with_engine(engine, move |e| views::save(&e.vault, &file, &def)).await {
                this.say(tf!("Không lưu được view: {e}", e = e), true);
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
                    tf!(
                        "Đã sao lưu {a} tệp ({b} KB) và kiểm tra lại: {c}",
                        a = r.files,
                        b = r.bytes / 1024,
                        c = r.dir.display()
                    ),
                    false,
                ),
                Ok(r) => this.say(
                    tf!(
                        "Sao lưu có {n} tệp không khớp: {files}",
                        n = r.mismatched.len(),
                        files = r.mismatched.join(", ")
                    ),
                    true,
                ),
                Err(e) => this.say(tf!("Sao lưu thất bại: {e}", e = e), true),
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
                Ok(r) if r.matches() => this.say(tf!("Khớp hoàn toàn: {a} tệp ({b} note, {c} tệp khác).", a = r.same, b = r.notes, c = r.assets), false),
                Ok(r) => {
                    let first = r.only_in_source.iter().chain(&r.only_in_copy).chain(&r.changed).take(3).cloned().collect::<Vec<_>>().join(", ");
                    this.say(
                        tf!("Khác biệt: {a} chỉ có trong kho, {b} chỉ có ở bản sao, {c} khác nội dung ({first}…). Chi tiết: corvi compare.", a = r.only_in_source.len(), b = r.only_in_copy.len(), c = r.changed.len(), first = first),
                        true,
                    )
                }
                Err(e) => this.say(tf!("Không đối chiếu được: {e}", e = e), true),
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
                Err(e) => this.say(tf!("Không tạo được kho mẫu: {e}", e = e), true),
            }
        });
    }
}

fn uuid_v4() -> String {
    // The core's note ids are UUIDs: make one the same way.
    corvi_core::vault::new_note_id()
}

/// The name a pasted file is kept under: its own, or for a picture (which
/// the system calls `image.png` at best) when it was pasted.
fn pasted_name(name: &str, mime: &str) -> String {
    match mime.strip_prefix("image/") {
        Some(ext) if name.is_empty() || name.starts_with("image.") => tf!(
            "Ảnh dán {a}.{ext}",
            a = chrono::Local::now().format("%Y-%m-%d %H%M%S"),
            ext = ext.replace("jpeg", "jpg").replace("svg+xml", "svg")
        ),
        _ => name.to_owned(),
    }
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
pub(crate) fn walk_find(dir: &std::path::Path, name: &std::ffi::OsStr) -> Option<PathBuf> {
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
