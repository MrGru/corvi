//! Every command once: the application menu, the command palette, the
//! shortcuts and the buttons all run these by id.

use crate::lang::tr;
use nsh_core::{
    element::desktop::{MenuItem, set_application_menu},
    prelude::*,
};

use crate::layout::Side;
use crate::store::{Main, Overlay, Store};

thread_local! {
    /// The store of the window last focused: the menu bar's commands and
    /// shortcuts act on its vault, never on another window's.
    static ACTIVE: std::cell::Cell<Option<Store>> = const { std::cell::Cell::new(None) };
    /// The stores of the windows open now, by window.
    static OPEN: std::cell::RefCell<Vec<(u64, Store)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Counts the window around the caller among those to save before quitting.
pub fn register(store: Store) {
    let id = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let id = o.last().map_or(0, |(i, _)| i + 1);
        o.push((id, store));
        id
    });
    cleanup(move || OPEN.with(|o| o.borrow_mut().retain(|(i, _)| *i != id)));
}

/// `main` and the stores of the other windows.
pub fn open_stores(main: Store) -> Vec<Store> {
    let mut all = vec![main];
    OPEN.with(|o| all.extend(o.borrow().iter().map(|(_, s)| *s)));
    all
}

/// Before the app goes: every window's last words are saved.
pub async fn leave_all(main: Store) {
    for s in open_stores(main) {
        s.leave_every().await;
        s.end_session();
    }
}

/// Makes `store` the one the menu bar acts on.
pub fn set_active(store: Store) {
    ACTIVE.with(|a| a.set(Some(store)));
}

fn active_or(store: Store) -> Store {
    ACTIVE.with(|a| a.get()).unwrap_or(store)
}

pub struct Cmd {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub shortcut: Option<&'static str>,
    /// Needs an open note.
    pub needs_note: bool,
}

const fn cmd(
    id: &'static str,
    label: &'static str,
    group: &'static str,
    shortcut: Option<&'static str>,
    needs_note: bool,
) -> Cmd {
    Cmd {
        id,
        label,
        group,
        shortcut,
        needs_note,
    }
}

pub const ALL: &[Cmd] = &[
    cmd("new-note", "Note mới", "Ghi chú", Some("mod+n"), false),
    cmd("new-subpage", "Tạo trang con", "Ghi chú", None, true),
    cmd("new-folder", "Thư mục mới…", "Ghi chú", None, false),
    cmd(
        "bookmark-block",
        "Đánh dấu khối ở con trỏ",
        "Điều hướng",
        None,
        true,
    ),
    cmd(
        "bookmark-folder",
        "Đánh dấu / bỏ thư mục của note này",
        "Điều hướng",
        None,
        true,
    ),
    cmd(
        "home",
        "Về trang chủ",
        "Điều hướng",
        Some("mod+shift+h"),
        false,
    ),
    cmd(
        "set-home",
        "Đặt note này làm trang chủ",
        "Điều hướng",
        None,
        true,
    ),
    cmd("save", "Lưu ngay", "Ghi chú", Some("mod+s"), true),
    cmd("rename", "Đổi tên note…", "Ghi chú", None, true),
    cmd("move", "Chuyển note vào thư mục…", "Ghi chú", None, true),
    cmd("history", "Lịch sử phiên bản…", "Ghi chú", None, true),
    cmd(
        "trash-note",
        "Chuyển note vào thùng rác",
        "Ghi chú",
        None,
        true,
    ),
    cmd("close-tab", "Đóng tab", "Ghi chú", Some("mod+w"), true),
    cmd("pin-tab", "Ghim / bỏ ghim tab", "Ghi chú", None, true),
    cmd("tab-left", "Chuyển tab sang trái", "Ghi chú", None, true),
    cmd("tab-right", "Chuyển tab sang phải", "Ghi chú", None, true),
    cmd(
        "reopen-tab",
        "Mở lại tab vừa đóng",
        "Ghi chú",
        Some("mod+shift+t"),
        false,
    ),
    cmd("favorite", "Thêm/bỏ yêu thích", "Ghi chú", None, true),
    cmd("lock", "Khoá / mở khoá trang", "Ghi chú", None, true),
    cmd("duplicate", "Nhân bản note", "Ghi chú", None, true),
    cmd("extract", "Tách mục thành note…", "Ghi chú", None, true),
    cmd("fold", "Gập / mở mục ở con trỏ", "Ghi chú", None, true),
    cmd(
        "move-up",
        "Chuyển khối lên",
        "Ghi chú",
        Some("alt+shift+up"),
        true,
    ),
    cmd(
        "move-down",
        "Chuyển khối xuống",
        "Ghi chú",
        Some("alt+shift+down"),
        true,
    ),
    cmd("table-column", "Menu cột của bảng", "Ghi chú", None, true),
    cmd("table-row", "Menu hàng của bảng", "Ghi chú", None, true),
    cmd("merge", "Gộp note khác vào đây…", "Ghi chú", None, true),
    cmd("template", "Chèn mẫu…", "Ghi chú", None, true),
    cmd(
        "insert-media",
        "Chèn ảnh hoặc video…",
        "Ghi chú",
        None,
        true,
    ),
    cmd("attach", "Chèn tệp đính kèm…", "Ghi chú", None, true),
    cmd(
        "paste-attachment",
        "Dán ảnh / tệp từ clipboard",
        "Ghi chú",
        Some("mod+shift+v"),
        true,
    ),
    cmd(
        "paste-plain",
        "Dán dạng văn bản thô",
        "Ghi chú",
        Some("mod+alt+shift+v"),
        true,
    ),
    cmd(
        "find",
        "Tìm và thay trong note",
        "Ghi chú",
        Some("mod+f"),
        true,
    ),
    cmd(
        "reading",
        "Chế độ đọc / sửa",
        "Ghi chú",
        Some("mod+shift+e"),
        true,
    ),
    cmd(
        "source",
        "Soạn trực quan / Markdown nguồn",
        "Ghi chú",
        Some("mod+shift+m"),
        true,
    ),
    cmd(
        "split",
        "Chia đôi sang phải",
        "Hiển thị",
        Some("mod+\\"),
        true,
    ),
    cmd(
        "split-below",
        "Chia đôi xuống dưới",
        "Hiển thị",
        Some("mod+shift+\\"),
        true,
    ),
    cmd(
        "next-pane",
        "Sang pane kế tiếp",
        "Hiển thị",
        Some("mod+alt+\\"),
        false,
    ),
    cmd(
        "tab-next-pane",
        "Chuyển tab sang pane kế tiếp",
        "Hiển thị",
        None,
        true,
    ),
    cmd("even-panes", "Chia đều các pane", "Hiển thị", None, false),
    cmd("close-side", "Đóng pane này", "Hiển thị", None, false),
    cmd("keys", "Phím tắt…", "Hiển thị", None, false),
    cmd(
        "note-window",
        "Chuyển tab sang cửa sổ mới",
        "Hiển thị",
        None,
        true,
    ),
    cmd("switcher", "Mở nhanh…", "Điều hướng", Some("mod+o"), false),
    cmd("palette", "Bảng lệnh…", "Điều hướng", Some("mod+p"), false),
    cmd(
        "search",
        "Tìm trong kho",
        "Điều hướng",
        Some("mod+shift+f"),
        false,
    ),
    cmd("tasks", "Việc cần làm", "Điều hướng", None, false),
    cmd(
        "unresolved",
        "Liên kết chưa phân giải",
        "Điều hướng",
        None,
        false,
    ),
    cmd(
        "properties",
        "Thuộc tính trong kho",
        "Điều hướng",
        None,
        false,
    ),
    cmd("back", "Lùi", "Điều hướng", Some("mod+["), false),
    cmd("forward", "Tới", "Điều hướng", Some("mod+]"), false),
    cmd("random", "Mở note ngẫu nhiên", "Điều hướng", None, false),
    cmd(
        "toggle-sidebar",
        "Ẩn/hiện thanh bên",
        "Hiển thị",
        Some("mod+shift+s"),
        false,
    ),
    cmd(
        "toggle-inspector",
        "Chi tiết & thuộc tính",
        "Hiển thị",
        Some("mod+shift+b"),
        false,
    ),
    cmd(
        "settings",
        "Cài đặt hiển thị…",
        "Hiển thị",
        Some("mod+,"),
        false,
    ),
    cmd(
        "export-html",
        "Xuất note ra HTML (để in)…",
        "Ghi chú",
        None,
        true,
    ),
    cmd(
        "import",
        "Nhập tệp (CSV, HTML, Markdown, PDF)…",
        "Kho",
        None,
        false,
    ),
    cmd("import-notion", "Nhập bản xuất Notion…", "Kho", None, false),
    cmd("trash", "Thùng rác…", "Kho", None, false),
    cmd("backup", "Sao lưu kho…", "Kho", None, false),
    cmd(
        "compare",
        "Đối chiếu kho với một bản sao…",
        "Kho",
        None,
        false,
    ),
    cmd("reindex", "Dựng lại chỉ mục", "Kho", None, false),
    cmd(
        "reveal",
        "Hiện kho trong trình quản lý tệp",
        "Kho",
        None,
        false,
    ),
    cmd("open-vault", "Mở kho khác…", "Kho", None, false),
    cmd(
        "open-vault-window",
        "Mở kho trong cửa sổ mới…",
        "Kho",
        None,
        false,
    ),
    cmd("close-vault", "Đóng kho", "Kho", None, false),
    cmd("diagnostics", "Báo cáo chẩn đoán", "Kho", None, false),
];

pub fn run(store: Store, id: &str) {
    // On the pane in use, whoever asks.
    let store = untracked(|| store.at());
    store.overlay.set(Overlay::None);
    match id {
        "new-note" => store.new_note(String::new()),
        "new-subpage" => {
            // Subpages of `X.md` live in the folder `X/` beside it.
            if let Some(stem) = store
                .open_path()
                .and_then(|p| p.strip_suffix(".md").map(str::to_owned))
            {
                store.new_note(stem);
            }
        }
        "new-folder" => {
            store.subject.set(String::new());
            store.overlay.set(Overlay::NewFolder);
        }
        "home" => match store.home() {
            Some(p) => store.open(p),
            None => store.say(
                tr("Chưa đặt trang chủ. Mở một note rồi chọn “Đặt note này làm trang chủ”."),
                false,
            ),
        },
        "bookmark-block" => store.bookmark_block(),
        "bookmark-folder" => store.bookmark_folder(),
        "set-home" => {
            store.set_home(store.open_path());
            store.say(tr("Đã đặt làm trang chủ của kho."), false);
        }
        "save" => {
            store.spawn(async move { store.flush().await });
        }
        "rename" => store.overlay.set(Overlay::Rename),
        "move" => store.overlay.set(Overlay::Move),
        "tab-left" => store.shift_tab(-1),
        "tab-right" => store.shift_tab(1),
        "history" => store.overlay.set(Overlay::History),
        "trash-note" => {
            if let Some(p) = store.open_path() {
                store.trash(p);
            }
        }
        "close-tab" => {
            if let Some(p) = store.open_path() {
                store.close_tab(&p);
            }
        }
        "reopen-tab" => store.reopen_closed(),
        "pin-tab" => {
            if let Some(p) = store.open_path() {
                store.toggle_pin(p);
            }
        }
        "favorite" => store.toggle_favorite(),
        "table-column" => store.table_menu.set(Some(true)),
        "table-row" => store.table_menu.set(Some(false)),
        "lock" => store.toggle_lock(),
        "duplicate" => {
            if let Some(p) = store.open_path() {
                store.duplicate(p);
            }
        }
        "extract" => {
            store.extract_line.set(None);
            store.overlay.set(Overlay::Extract);
        }
        "merge" => store.overlay.set(Overlay::Merge),
        "move-up" | "move-down" => {
            let up = id == "move-up";
            if let Some(s) = store.rich.get() {
                crate::rich::move_blocks(&s, up);
            } else if let Some(api) = store.editor.api::<nsh_base::EditorApi>() {
                api.run(if up {
                    nsh_base::EditorCommand::MoveLinesUp
                } else {
                    nsh_base::EditorCommand::MoveLinesDown
                });
            }
        }
        "fold" => {
            if let Some(n) = store
                .rich
                .get()
                .and_then(|s| crate::rich::heading_at_caret(&s))
            {
                store.toggle_fold(n);
            } else if let Some(api) = store.editor.api::<nsh_base::EditorApi>() {
                // The source editor folds at its caret itself.
                api.run(nsh_base::EditorCommand::Fold);
            }
        }
        "template" => store.overlay.set(Overlay::Template),
        "attach" | "insert-media" => {
            let mut dialog = file_dialog();
            dialog = if id == "attach" {
                dialog.title(tr("Chọn tệp để đính kèm"))
            } else {
                dialog.title(tr("Chọn ảnh hoặc video")).filter(
                    nsh_core::file_dialog::FileFilter::new(
                        tr("Ảnh hoặc video"),
                        corvi_core::md::IMAGES
                            .into_iter()
                            .chain(corvi_core::md::VIDEOS),
                    ),
                )
            };
            store.spawn(async move {
                match dialog.open_files().await {
                    // None: cancelled.
                    Ok(files) if files.is_empty() => {}
                    Ok(files) => store.attach(
                        files
                            .into_iter()
                            .map(crate::store::Incoming::File)
                            .collect(),
                    ),
                    Err(e) => store.say(tf!("Không mở được hộp chọn tệp: {e}", e = e), true),
                }
            });
        }
        "paste-attachment" => store.paste_attachment(),
        "paste-plain" => store.paste_plain(),
        "find" => {
            store.reading.set(false);
            store.finding.set(true);
            store.find_rev.update(|r| *r += 1);
        }
        "reading" => store.reading.update(|r| *r = !*r),
        "source" => {
            store.reading.set(false);
            store.source.update(|s| *s = !*s);
        }
        "back" => store.go_back(),
        "forward" => store.go_forward(),
        "random" => store.open_random(),
        "settings" => store.overlay.set(Overlay::Settings),
        "close-vault" => store.close_vault(),
        "diagnostics" => store.diagnostics(),
        "switcher" => store.overlay.set(Overlay::Switcher),
        "palette" => store.overlay.set(Overlay::Palette),
        "search" => {
            store.search_query.set(String::new());
            store.overlay.set(Overlay::Search);
        }
        "tasks" => store.show_page(Main::Tasks),
        "unresolved" => store.show_page(Main::Unresolved),
        "properties" => store.show_page(Main::Properties),
        "export-html" => {
            if let Some(p) = store.open_path() {
                store.export_html(p);
            }
        }
        "import" => {
            store.spawn(async move {
                let dialog = file_dialog().title(tr("Chọn tệp để nhập vào kho"));
                match dialog.open_files().await {
                    Ok(paths) if paths.is_empty() => {}
                    Ok(paths) => store.import_files(paths),
                    Err(e) => store.say(tf!("Không mở được hộp chọn tệp: {e}", e = e), true),
                }
            });
        }
        "import-notion" => spawn_pick(
            store,
            tr("Chọn thư mục bản xuất Notion (đã giải nén)"),
            |store, dir| store.import_notion(dir),
        ),
        "split" => store.split_with(Side::Right, store.open_path()),
        "split-below" => store.split_with(Side::Bottom, store.open_path()),
        "close-side" => store.close_pane_now(),
        "even-panes" => store.even_panes(),
        "next-pane" => store.next_pane(),
        "tab-next-pane" => store.tab_to_next_pane(),
        "keys" => store.overlay.set(Overlay::Keys),
        "note-window" => {
            if let Some(p) = store.open_path() {
                store.tab_to_window(p, None);
            }
        }
        "toggle-sidebar" => store.sidebar_open.update(|o| *o = !*o),
        "toggle-inspector" => store.inspector_open.update(|o| *o = !*o),
        "trash" => store.overlay.set(Overlay::Trash),
        "backup" => spawn_pick(
            store,
            tr("Chọn thư mục sao lưu (ngoài kho)"),
            |store, dir| store.backup(dir),
        ),
        "compare" => spawn_pick(
            store,
            tr("Chọn bản sao hoặc bản xuất để đối chiếu"),
            |store, dir| store.compare_with(dir),
        ),
        "reindex" => {
            store.spawn(async move {
                store.reindex().await;
                store.say(tr("Chỉ mục đã khớp với các tệp."), false);
            });
        }
        "reveal" => {
            if let Some(root) = store.vault_root.get_untracked() {
                store.spawn(async move {
                    if let Err(e) = reveal_path(root).await {
                        store.say(tf!("Không mở được trình quản lý tệp: {e}", e = e), true);
                    }
                });
            }
        }
        "open-vault" => spawn_pick(store, tr("Chọn thư mục kho"), |store, dir| {
            store.open_vault(dir)
        }),
        "open-vault-window" => spawn_pick(
            store,
            tr("Chọn thư mục kho để mở cạnh kho này"),
            |store, dir| {
                if store.vault_root.get_untracked().as_deref() == Some(dir.as_path()) {
                    store.say(tr("Kho này đang mở trong cửa sổ này."), false);
                } else if is_desktop() {
                    crate::open_vault_window(store, dir);
                } else {
                    store.open_vault(dir);
                }
            },
        ),
        other => log::warn!("unknown command {other}"),
    }
}

/// Runs the note command `id` on the note at `path`, open or not. What only
/// works on the note in view opens it first.
pub fn run_on(store: Store, path: String, id: &'static str) {
    let store = untracked(|| store.at());
    match id {
        "pin-tab" => store.toggle_pin(path),
        "duplicate" => store.duplicate(path),
        "export-html" => store.export_html(path),
        "trash-note" => store.trash(path),
        "settings" => run(store, id),
        _ if store.shows(&path) => run(store, id),
        _ => store.open_then(path, move || match id {
            // Asked of another note: its details show, never hide.
            "toggle-inspector" => store.inspector_open.set(true),
            _ => run(store, id),
        }),
    }
}

/// Asks for a folder, then runs `then` with it.
pub fn spawn_pick(
    store: Store,
    title: &'static str,
    then: impl FnOnce(Store, std::path::PathBuf) + 'static,
) {
    store.spawn(async move {
        match file_dialog().title(title).open_folder().await {
            Ok(Some(dir)) => then(store, dir),
            Ok(None) => {}
            Err(e) => store.say(tf!("Không mở được hộp chọn thư mục: {e}", e = e), true),
        }
    });
}

/// The menu bar on the desktops: the same commands, with their shortcuts.
pub fn install_menu(store: Store) {
    let item = move |c: &'static Cmd| {
        let mut m = MenuItem::new(tr(c.label)).on_select(move || run(active_or(store), c.id));
        if let Some(k) = shortcut_of(c) {
            m = m.shortcut(&k);
        }
        m
    };
    let group = |name: &str| {
        ALL.iter()
            .filter(|c| c.group == name)
            .map(item)
            .collect::<Vec<_>>()
    };
    use nsh_core::desktop::MenuRole;
    let edit = vec![
        MenuItem::role(MenuRole::Undo),
        MenuItem::role(MenuRole::Redo),
        MenuItem::separator(),
        MenuItem::role(MenuRole::Cut),
        MenuItem::role(MenuRole::Copy),
        MenuItem::role(MenuRole::Paste),
        MenuItem::role(MenuRole::SelectAll),
    ];
    set_application_menu(vec![
        MenuItem::submenu(
            "Corvi",
            vec![
                MenuItem::role(MenuRole::About),
                MenuItem::separator(),
                MenuItem::role(MenuRole::Hide),
                MenuItem::role(MenuRole::Quit),
            ],
        ),
        MenuItem::submenu(tr("Ghi chú"), group("Ghi chú")),
        MenuItem::submenu(tr("Sửa"), edit),
        MenuItem::submenu(tr("Điều hướng"), group("Điều hướng")),
        MenuItem::submenu(tr("Hiển thị"), group("Hiển thị")),
        MenuItem::submenu(tr("Kho"), group("Kho")),
        MenuItem::submenu(
            tr("Cửa sổ"),
            vec![
                MenuItem::role(MenuRole::Minimize),
                MenuItem::role(MenuRole::Zoom),
            ],
        ),
    ]);
}

/// Binds every command's shortcut in this window, ahead of what holds the
/// keyboard focus: a focused editor takes each ⌘/Ctrl+letter for itself, so
/// the menu bar alone never hears them while a note is being written. An
/// input method's composition still comes first (the keymap waits for it).
pub fn bind_keys(store: Store) {
    use nsh_core::keymap::{OverFocused, When};
    if !is_desktop() {
        return;
    }
    effect(move || {
        store.keys_rev.get();
        for c in ALL {
            if let Some(k) = shortcut_of(c) {
                on_key_with(
                    &k,
                    KeyOptions {
                        when: When::Always,
                        over_focused: OverFocused::Always,
                        ..Default::default()
                    },
                    move |_| run(store, c.id),
                );
            }
        }
    });
}

const KEYS: &str = "corvi.keys";

/// The person's own shortcuts by command id ("" for none), over the defaults.
pub fn custom_keys() -> std::collections::BTreeMap<String, String> {
    nsh_core::storage::Storage::get_item(KEYS)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// A command's shortcut as the person set it, else its default.
pub fn shortcut_of(c: &Cmd) -> Option<String> {
    match custom_keys().get(c.id) {
        Some(k) if k.is_empty() => None,
        Some(k) => Some(k.clone()),
        None => c.shortcut.map(str::to_owned),
    }
}

/// The shortcut of the command `id`.
pub fn keys_of(id: &str) -> Option<String> {
    ALL.iter().find(|c| c.id == id).and_then(shortcut_of)
}

/// Whether `key` can be `id`'s shortcut: not a keystroke (the reason), or
/// the command that has it already.
pub fn check_key(id: &str, key: &str) -> Result<Option<&'static Cmd>, String> {
    use nsh_core::desktop::Shortcut;
    let want = Shortcut::parse(key, false).map_err(|e| e.0)?;
    Ok(ALL.iter().find(|c| {
        c.id != id
            && shortcut_of(c)
                .and_then(|k| Shortcut::parse(&k, false).ok())
                .is_some_and(|k| k == want)
    }))
}

/// Sets `id`'s shortcut (`None`: its default; `Some("")`: none) and puts
/// the menu bar right.
pub fn set_key(store: Store, id: &str, key: Option<String>) {
    let mut all = custom_keys();
    match key {
        Some(k) => all.insert(id.to_owned(), k),
        None => all.remove(id),
    };
    let _ =
        nsh_core::storage::Storage::set_item(KEYS, serde_json::to_string(&all).unwrap_or_default());
    install_menu(store);
    store.keys_rev.update(|r| *r += 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A menu with a bad keystroke panics, and two commands on one key
    /// would leave one unreachable.
    #[test]
    fn default_shortcuts_parse_and_never_collide() {
        use nsh_core::desktop::Shortcut;
        let mut seen = Vec::new();
        for c in ALL {
            if let Some(k) = c.shortcut {
                let s =
                    Shortcut::parse(k, false).unwrap_or_else(|e| panic!("{}: {k}: {}", c.id, e.0));
                assert!(!seen.contains(&s), "{} reuses {k}", c.id);
                seen.push(s);
            }
        }
    }
}
