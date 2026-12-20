//! Every command once: the application menu, the command palette, the
//! shortcuts and the buttons all run these by id.

use nsh_core::{
    element::desktop::{MenuItem, set_application_menu},
    file_dialog::OpenDialog,
    prelude::*,
};

use crate::store::{Main, Overlay, Store};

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
    cmd(
        "today",
        "Mở note hôm nay",
        "Ghi chú",
        Some("mod+shift+d"),
        false,
    ),
    cmd(
        "capture",
        "Ghi nhanh vào Inbox",
        "Ghi chú",
        Some("mod+shift+i"),
        false,
    ),
    cmd("save", "Lưu ngay", "Ghi chú", Some("mod+s"), true),
    cmd("rename", "Đổi tên note…", "Ghi chú", None, true),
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
    cmd(
        "reopen-tab",
        "Mở lại tab vừa đóng",
        "Ghi chú",
        Some("mod+shift+t"),
        false,
    ),
    cmd("favorite", "Thêm/bỏ yêu thích", "Ghi chú", None, true),
    cmd("duplicate", "Nhân bản note", "Ghi chú", None, true),
    cmd("template", "Chèn mẫu…", "Ghi chú", None, true),
    cmd("attach", "Chèn tệp đính kèm…", "Ghi chú", None, true),
    cmd(
        "paste-attachment",
        "Dán ảnh / tệp từ clipboard",
        "Ghi chú",
        Some("mod+shift+v"),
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
    cmd("properties", "Thuộc tính trong kho", "Điều hướng", None, false),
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
        "Ẩn/hiện bảng thông tin",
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
    cmd("export-html", "Xuất note ra HTML (để in)…", "Ghi chú", None, true),
    cmd("import", "Nhập tệp (CSV, HTML, Markdown, PDF)…", "Kho", None, false),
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
    cmd("close-vault", "Đóng kho", "Kho", None, false),
    cmd("diagnostics", "Báo cáo chẩn đoán", "Kho", None, false),
];

pub fn run(store: Store, id: &str) {
    store.overlay.set(Overlay::None);
    match id {
        "new-note" => {
            let folder = store
                .open_path()
                .and_then(|p| p.rsplit_once('/').map(|(f, _)| f.to_owned()))
                .unwrap_or_default();
            let n = chrono::Local::now()
                .format("Note %Y-%m-%d %H%M%S")
                .to_string();
            store.create_note(folder, n);
        }
        "today" => store.open_today(),
        "capture" => store.overlay.set(Overlay::Capture),
        "save" => {
            store.spawn(async move { store.flush().await });
        }
        "rename" => store.overlay.set(Overlay::Rename),
        "history" => store.overlay.set(Overlay::History),
        "trash-note" => store.trash_open(),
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
        "duplicate" => store.duplicate_open(),
        "template" => store.overlay.set(Overlay::Template),
        "attach" => {
            store.spawn(async move {
                match pick_paths(
                    OpenDialog::files()
                        .multiple(true)
                        .title("Chọn tệp để đính kèm"),
                )
                .await
                {
                    Ok(Some(files)) => store.attach(
                        files
                            .into_iter()
                            .map(crate::store::Incoming::File)
                            .collect(),
                    ),
                    Ok(None) => {}
                    Err(e) => store.say(format!("Không mở được hộp chọn tệp: {e}"), true),
                }
            });
        }
        "paste-attachment" => store.paste_attachment(),
        "find" => {
            store.reading.set(false);
            store.finding.set(true);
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
        "search" => store.main.set(Main::Search),
        "tasks" => store.main.set(Main::Tasks),
        "unresolved" => store.main.set(Main::Unresolved),
        "properties" => store.main.set(Main::Properties),
        "export-html" => store.export_html(),
        "import" => {
            store.spawn(async move {
                let dialog = OpenDialog::files()
                    .multiple(true)
                    .title("Chọn tệp để nhập vào kho");
                match pick_paths(dialog).await {
                    Ok(Some(paths)) => store.import_files(paths),
                    Ok(None) => {}
                    Err(e) => store.say(format!("Không mở được hộp chọn tệp: {e}"), true),
                }
            });
        }
        "import-notion" => spawn_pick(
            store,
            "Chọn thư mục bản xuất Notion (đã giải nén)",
            |store, dir| store.import_notion(dir),
        ),
        "toggle-sidebar" => store.sidebar_open.update(|o| *o = !*o),
        "toggle-inspector" => store.inspector_open.update(|o| *o = !*o),
        "trash" => store.overlay.set(Overlay::Trash),
        "backup" => spawn_pick(
            store,
            "Chọn thư mục sao lưu (ngoài kho)",
            |store, dir| store.backup(dir),
        ),
        "compare" => spawn_pick(
            store,
            "Chọn bản sao hoặc bản xuất để đối chiếu",
            |store, dir| store.compare_with(dir),
        ),
        "reindex" => {
            store.spawn(async move {
                store.reindex().await;
                store.say("Chỉ mục đã khớp với các tệp.", false);
            });
        }
        "reveal" => {
            if let Some(root) = store.vault_root.get_untracked() {
                store.spawn(async move {
                    if let Err(e) = reveal_path(root).await {
                        store.say(format!("Không mở được trình quản lý tệp: {e}"), true);
                    }
                });
            }
        }
        "open-vault" => spawn_pick(store, "Chọn thư mục kho", |store, dir| {
            store.open_vault(dir)
        }),
        other => log::warn!("unknown command {other}"),
    }
}

/// Asks for a folder, then runs `then` with it.
pub fn spawn_pick(
    store: Store,
    title: &'static str,
    then: impl FnOnce(Store, std::path::PathBuf) + 'static,
) {
    store.spawn(async move {
        match pick_paths(OpenDialog::folders().title(title)).await {
            Ok(Some(paths)) => {
                if let Some(dir) = paths.into_iter().next() {
                    then(store, dir);
                }
            }
            Ok(None) => {}
            Err(e) => store.say(format!("Không mở được hộp chọn thư mục: {e}"), true),
        }
    });
}

/// The menu bar on the desktops: the same commands, with their shortcuts.
pub fn install_menu(store: Store) {
    let item = move |c: &'static Cmd| {
        let mut m = MenuItem::new(c.label).on_select(move || run(store, c.id));
        if let Some(k) = c.shortcut {
            m = m.shortcut(k);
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
        MenuItem::submenu("Ghi chú", group("Ghi chú")),
        MenuItem::submenu("Sửa", edit),
        MenuItem::submenu("Điều hướng", group("Điều hướng")),
        MenuItem::submenu("Hiển thị", group("Hiển thị")),
        MenuItem::submenu("Kho", group("Kho")),
        MenuItem::submenu(
            "Cửa sổ",
            vec![
                MenuItem::role(MenuRole::Minimize),
                MenuItem::role(MenuRole::Zoom),
            ],
        ),
    ]);
    // Linux shows no menu bar yet: bind the keys directly there.
    if os() == nsh_core::platform::Os::Linux {
        for c in ALL {
            if let Some(k) = c.shortcut {
                on_key(k, move |_| run(store, c.id));
            }
        }
    }
}
