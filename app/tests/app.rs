//! The app on the real engine, headless: a sample vault in a temp folder,
//! opened as if it was the vault of the last run.

use std::{fs, path::PathBuf, time::Duration};

use nsh_core::{
    EventKind, EventPayload, MouseButton, MouseEvent,
    platform::{Idiom, Os},
};
use nsh_engine::{EngineConfig, Point, Points, Root, Size};
use nsh_testing::{Headless, MemoryStorage};

fn temp_vault(sample: bool) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("corvi-test-{}", uuid_like()));
    if sample {
        nsh_app_corvi::sample::write(&dir).unwrap();
    } else {
        fs::create_dir_all(&dir).unwrap();
    }
    dir
}

fn uuid_like() -> String {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!(
        "{}-{}-{n}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

fn start(vault: Option<&PathBuf>, wide: bool) -> Headless {
    start_with(vault, wide).0
}

/// The app, and the storage it keeps between runs.
fn start_with(vault: Option<&PathBuf>, wide: bool) -> (Headless, std::sync::Arc<MemoryStorage>) {
    let storage = vault.map(|v| {
        (
            "corvi.last-vault".to_owned(),
            v.to_string_lossy().into_owned(),
        )
    });
    let storage = MemoryStorage::new(storage);
    (relaunch(storage.clone(), wide), storage)
}

fn relaunch(storage: std::sync::Arc<MemoryStorage>, wide: bool) -> Headless {
    Headless::start(EngineConfig {
        viewport: if wide {
            Size::new(Points(1280.0), Points(800.0))
        } else {
            Size::new(Points(390.0), Points(844.0))
        },
        storage: Some(storage),
        // Wide: a Mac window (menus, tabs, shortcuts); narrow: a phone.
        environment: if wide {
            nsh_engine::Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            }
        } else {
            Default::default()
        },
        // nsh.json's `schemes`, as the generated code sets them.
        ..EngineConfig::new(Root::of::<nsh_app_corvi::App>().url_schemes(["corvi"]))
    })
    .unwrap()
}

/// The app on the desktop `os`, its first note open.
fn start_on(os: Os, vault: &std::path::Path) -> Result<Headless, String> {
    let kept = (
        "corvi.last-vault".to_owned(),
        vault.to_string_lossy().into_owned(),
    );
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(1280.0), Points(800.0)),
        storage: Some(MemoryStorage::new([kept])),
        environment: nsh_engine::Environment {
            os,
            idiom: Idiom::Desktop,
            ..Default::default()
        },
        ..EngineConfig::new(Root::of::<nsh_app_corvi::App>())
    })
    .unwrap();
    app.wait_for_within("id:note-editor", LONG)?;
    Ok(app)
}

const LONG: Duration = Duration::from_secs(10);

trait OnDisk {
    fn wait_on_disk(
        &mut self,
        what: &str,
        timeout: Duration,
        done: impl Fn() -> bool,
    ) -> Result<(), String>;
}

impl OnDisk for Headless {
    /// Waits for what the screen does not show: a file, the storage.
    /// `wait_until` looks again only when the app draws, and would sit out
    /// its timeout on a write that lands after the last frame.
    fn wait_on_disk(
        &mut self,
        what: &str,
        timeout: Duration,
        done: impl Fn() -> bool,
    ) -> Result<(), String> {
        let end = std::time::Instant::now() + timeout;
        while !done() {
            if std::time::Instant::now() >= end {
                let what = format!("{what} (waited {timeout:?})");
                return self.wait_until(&what, Duration::ZERO, |_| done());
            }
            self.idle(Duration::from_millis(20))?;
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

/// Waits until the file at `path` reads as `ok` wants, without the app:
/// for writes that finish off the UI thread after the screen has settled.
fn wait_file(path: &std::path::Path, ok: impl Fn(&str) -> bool) -> Result<(), String> {
    let start = std::time::Instant::now();
    while start.elapsed() < LONG {
        if fs::read_to_string(path).is_ok_and(|t| ok(&t)) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(format!(
        "{} never matched: {}",
        path.display(),
        fs::read_to_string(path).unwrap_or_default()
    ))
}

#[test]
fn first_run_offers_to_open_or_create_a_vault() -> Result<(), String> {
    let mut app = start(None, true);
    app.wait_for("text:Mở thư mục làm kho…")?;
    app.wait_for("text:Tạo kho mẫu để thử")?;
    Ok(())
}

#[test]
fn typing_saves_to_the_file() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    app.press("text:Chào mừng đến Corvi")?;
    app.wait_for_within("id:note-editor", LONG)?;
    app.type_text("id:note-editor", "Ghi thêm một dòng")?;
    app.wait_for_within("label:Đã lưu", LONG)?;
    // The debounce is 300 ms; wait for the write itself.
    app.wait_on_disk("file written", LONG, || {
        fs::read_to_string(vault.join("Chào mừng.md"))
            .is_ok_and(|t| t.contains("Ghi thêm một dòng"))
    })?;
    let text = fs::read_to_string(vault.join("Chào mừng.md")).unwrap();
    assert!(
        text.contains("note_id: \"0b8f8a52-6c2e-4b8e-9a50-000000000001\""),
        "front matter kept: {text}"
    );
    // Written from the WYSIWYG editor, the note keeps its own syntax.
    assert!(
        text.contains("[[Kế hoạch Corvi]]")
            && text.contains("`[[Tên note]]`")
            && text.contains("#corvi #bắt-đầu"),
        "syntax kept: {text}"
    );
    Ok(())
}

#[test]
fn search_finds_notes_without_accents() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    app.press("label:Tìm kiếm")?;
    app.type_text("text:Tìm trong mọi note…", "do bo nhap")?;
    app.wait_for_within("role:option[Đo bộ nhập liệu]", LONG)?;
    Ok(())
}

/// The one Untitled note in `folder`.
fn untitled(folder: &std::path::Path) -> Option<PathBuf> {
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.to_string_lossy().contains("Untitled "))
}

/// ⌘N makes a note at once, at the root, ready to type in; its first line
/// names it everywhere, its file keeps its name, and a name given by hand
/// is never overwritten.
#[test]
fn a_new_note_takes_its_first_line_as_its_title() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Kế hoạch Corvi")?;
    // From inside the editor, which has the keyboard.
    app.type_text("id:note-editor", "x")?;
    app.press_key("Meta+N")?;
    app.wait_for_within("text:Untitled", LONG)?;
    let file = untitled(&vault).expect("made at the root");
    app.wait_for_within("text:/Viết gì đó, hoặc gõ/", LONG)?;
    app.type_text("id:note-editor", "Tôi đang gõ tiếng Việt")?;
    // The tab, the header and the sidebar.
    app.wait_until("title follows", LONG, |s| {
        s.count("text:Tôi đang gõ tiếng Việt").unwrap_or(0) >= 3
    })?;
    file_has(&mut app, file.clone(), "Tôi đang gõ tiếng Việt")?;
    assert!(file.exists(), "the file kept its name");
    more(&mut app, "Đổi tên…")?;
    app.clear("id:rename-field")?;
    app.type_text("id:rename-field", "Tên tôi đặt\n")?;
    let named = vault.join("Tên tôi đặt.md");
    file_has(&mut app, named.clone(), "title:")?;
    app.wait_for_within("text:Tên tôi đặt", LONG)?;
    app.type_text("id:note-editor", " thêm")?;
    file_has(&mut app, named, "thêm")?;
    assert!(app.shows("Tên tôi đặt"));
    // Nothing made folders of its own.
    assert!(!vault.join("Daily").exists() && !vault.join("Inbox").exists());
    Ok(())
}

/// What an input method is still composing survives an autosave of the words
/// before it, reaches no file, and ends as what is committed, once.
#[test]
fn composing_vietnamese_survives_an_autosave() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("id:note-editor", LONG)?;
    app.press_key("Meta+N")?;
    app.wait_for_within("text:/Viết gì đó, hoặc gõ/", LONG)?;
    app.type_text("id:note-editor", "Tôi viết ")?;
    let file = untitled(&vault).expect("made at the root");
    for step in ["t", "ti", "tie", "tiê", "tiên", "tiêng", "tiếng"] {
        app.compose("id:note-editor", step)?;
    }
    file_has(&mut app, file.clone(), "Tôi viết")?;
    assert!(!fs::read_to_string(&file).unwrap().contains("tiếng"));
    app.type_text("id:note-editor", "tiếng Việt")?;
    file_has(&mut app, file.clone(), "Tôi viết tiếng Việt")?;
    assert_eq!(
        fs::read_to_string(&file).unwrap().matches("tiếng").count(),
        1
    );
    Ok(())
}

#[test]
fn a_note_made_in_a_folder_lives_there() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Projects", LONG)?;
    app.press("label:Note mới trong thư mục >> nth=0")?;
    app.wait_on_disk("made in the folder", LONG, || {
        untitled(&vault.join("Projects")).is_some()
    })?;
    // A folder of the user's own, empty until a note comes.
    app.press("label:Thư mục mới")?;
    app.type_text("id:folder-name", "Ý tưởng\n")?;
    app.wait_for_within("text:Ý tưởng", LONG)?;
    assert!(vault.join("Ý tưởng").is_dir());
    Ok(())
}

/// Quit and open again: the tabs, their order, the open note, its words
/// typed just before, and the page's state are back.
/// The session the app keeps for its vault.
fn saved(s: &MemoryStorage) -> Option<serde_json::Value> {
    s.entries()
        .into_iter()
        .find(|(k, _)| k.starts_with("corvi.session."))
        .map(|(_, v)| serde_json::from_str(&v).unwrap())
}

#[test]
fn a_session_comes_back() -> Result<(), String> {
    let vault = temp_vault(true);
    let (mut app, storage) = start_with(Some(&vault), true);
    // The first note opens by itself in a new vault.
    app.wait_for_within("id:note-editor", LONG)?;
    keep_note(&mut app, "Chào mừng đến Corvi")?;
    keep_note(&mut app, "Sao lưu và phục hồi")?;
    app.wait_for_within("text:Projects / Sao lưu và phục hồi", LONG)?;
    keep_note(&mut app, "Kế hoạch Corvi")?;
    app.wait_for_within("text:Projects / Kế hoạch Corvi", LONG)?;
    app.press_key("Meta+N")?;
    app.wait_on_disk("made", LONG, || untitled(&vault).is_some())?;
    app.wait_for_within("text:/Viết gì đó, hoặc gõ/", LONG)?;
    app.type_text("id:note-editor", "Chưa có thư mục")?;
    file_has(&mut app, untitled(&vault).unwrap(), "Chưa có thư mục")?;
    app.press("role:toolbar[Các note đang mở] >> label:Kế hoạch Corvi")?;
    app.wait_for_within("text:Projects / Kế hoạch Corvi", LONG)?;
    // The one pane of the one window.
    let one_pane = |v: &serde_json::Value| {
        let panes = v["windows"][0]["panes"].as_object().unwrap();
        assert_eq!(panes.len(), 1);
        panes.values().next().unwrap().clone()
    };
    let st = storage.clone();
    app.wait_on_disk("session kept", LONG, move || {
        saved(&st).is_some_and(|v| one_pane(&v)["open"] == "Projects/Kế hoạch Corvi.md")
    })?;
    let before = one_pane(&saved(&storage).unwrap())["tabs"].clone();
    assert_eq!(before.as_array().unwrap().len(), 4, "{before}");
    drop(app);

    let mut app = relaunch(storage.clone(), true);
    app.wait_for_within("text:Projects / Kế hoạch Corvi", LONG)?;
    app.wait_until("every tab is back", LONG, |s| {
        s.count("label:Đóng tab").unwrap_or(0) == 4
    })?;
    assert_eq!(one_pane(&saved(&storage).unwrap())["tabs"], before);
    app.wait_for_within("text:Chưa có thư mục", LONG)?;
    // Closing a tab leaves its note.
    app.press_key("Meta+W")?;
    app.wait_until("tab closed", LONG, |s| {
        s.count("label:Đóng tab").unwrap_or(0) == 3
    })?;
    assert!(vault.join("Projects/Kế hoạch Corvi.md").exists());
    Ok(())
}

/// Closing the last window quits on every desktop, a second vault's window
/// too, and keeps the words typed just before.
#[test]
fn closing_the_last_window_quits_and_saves() -> Result<(), String> {
    fn written(dir: &std::path::Path) -> bool {
        fs::read_dir(dir).unwrap().flatten().any(|e| {
            let p = e.path();
            if p.is_dir() {
                written(&p)
            } else {
                fs::read_to_string(&p).is_ok_and(|t| t.contains("Lời cuối"))
            }
        })
    }
    for os in [Os::MacOs, Os::Windows, Os::Linux] {
        let vault = temp_vault(true);
        let mut app = start_on(os, &vault)?;
        app.type_text("id:note-editor", "Lời cuối")?;
        app.press_window_close("main")?;
        assert!(app.quit(), "{os:?}");
        drop(app);
        assert!(written(&vault), "{os:?}");

        let (vault, other) = (temp_vault(true), temp_vault(true));
        let mut app = start_on(os, &vault)?;
        app.on_open_dialog(vec![other.clone()])?;
        let mod_key = if os == Os::MacOs { "Meta" } else { "Control" };
        app.press_key(&format!("{mod_key}+P"))?;
        app.type_text("text:Gõ tên lệnh…", "cua so moi")?;
        app.press("text:/Mở kho.*cửa sổ/")?;
        app.wait_until("two windows", LONG, |s| s.count("id:note-editor") == Ok(2))?;
        app.press_window_close("main")?;
        assert!(!app.quit(), "{os:?}: a window is still open");
        app.type_text("id:note-editor", "Lời cuối")?;
        let id = app.window_ids()?.remove(0);
        app.press_window_close(&id)?;
        assert!(app.quit(), "{os:?}");
        drop(app);
        assert!(written(&other), "{os:?}: the other vault");
    }
    Ok(())
}

/// A focused editor takes every ⌘+letter: the app's own come first.
#[test]
fn shortcuts_work_while_writing() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Kế hoạch Corvi")?;
    app.type_text("id:note-editor", "x")?;
    app.press_key("Meta+Shift+F")?;
    app.wait_for_within("text:Tìm trong mọi note…", LONG)?;
    app.press_key("Escape")?;
    app.wait_for_gone("text:Tìm trong mọi note…", LONG)?;
    app.type_text("id:note-editor", "y")?;
    app.press_key("Meta+F")?;
    app.wait_for_within("text:Tìm trong note", LONG)?;
    app.press_key("Escape")?;
    app.wait_for_gone("text:Tìm trong note", LONG)?;
    // Back and forward follow the notes visited.
    open_note(&mut app, "Sao lưu và phục hồi")?;
    app.wait_for_within("text:Projects / Sao lưu và phục hồi", LONG)?;
    app.press("label:Lùi")?;
    app.wait_for_within("text:/Projects \\/ .*Kế hoạch Corvi/", LONG)?;
    app.press("label:Tới")?;
    app.wait_for_within("text:Projects / Sao lưu và phục hồi", LONG)?;
    Ok(())
}

#[test]
fn narrow_screens_show_the_list_then_the_note() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), false);
    // The list first; a note covers it, and the back button returns.
    app.wait_for_within("text:Kế hoạch Corvi", LONG)?;
    app.press("text:Kế hoạch Corvi")?;
    app.wait_for_within("id:note-editor", LONG)?;
    app.press("text:‹ Danh sách")?;
    app.wait_for_within("text:Sao lưu và phục hồi", LONG)?;
    Ok(())
}

#[test]
fn kanban_moves_a_card_by_editing_status() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Dự án · Kanban", LONG)?;
    app.press("text:Dự án · Kanban")?;
    // The cards, not the sidebar row of the same title.
    app.wait_for_within("text:Chuyển sang… >> nth=0", LONG)?;
    app.press("text:Chuyển sang… >> nth=0")?;
    app.press("text:Xong")?;
    app.wait_on_disk("status written", LONG, || {
        ["Projects/Đo bộ nhập liệu.md", "Projects/Kế hoạch Corvi.md"]
            .iter()
            .any(|p| fs::read_to_string(vault.join(p)).is_ok_and(|t| t.contains("status: done")))
    })?;
    Ok(())
}

#[test]
fn reading_mode_keeps_typed_text_and_favorites_persist() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    app.press("text:Kế hoạch Corvi")?;
    app.wait_for_within("id:note-editor", LONG)?;
    app.type_text("id:note-editor", "Dòng mới ")?;
    more(&mut app, "Đọc")?;
    app.wait_for_gone("id:note-editor", LONG)?;
    more(&mut app, "Trực quan")?;
    app.wait_for_within("text:/Dòng mới/", LONG)?;
    app.press("label:Đánh dấu yêu thích")?;
    app.wait_for_within("text:Yêu thích", LONG)?;
    wait_file(&vault.join(".notes/favorites.json"), |t| {
        t.contains("Projects/Kế hoạch Corvi.md")
    })?;
    app.wait_on_disk("typed text saved", LONG, || {
        fs::read_to_string(vault.join("Projects/Kế hoạch Corvi.md"))
            .is_ok_and(|t| t.contains("Dòng mới"))
    })?;
    Ok(())
}

#[test]
fn rename_into_a_folder_moves_the_file_and_fixes_links() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Đo bộ nhập liệu", LONG)?;
    app.press("text:Đo bộ nhập liệu")?;
    app.wait_for_within("text:Projects / Đo bộ nhập liệu", LONG)?;
    more(&mut app, "Đổi tên…")?;
    app.clear("id:rename-field")?;
    app.type_text("id:rename-field", "Lưu trữ/Đo nhập liệu\n")?;
    app.wait_on_disk("moved", LONG, || {
        vault.join("Lưu trữ/Đo nhập liệu.md").exists()
    })?;
    assert!(!vault.join("Projects/Đo bộ nhập liệu.md").exists());
    app.wait_on_disk("link fixed", LONG, || {
        fs::read_to_string(vault.join("Projects/Kế hoạch Corvi.md"))
            .is_ok_and(|t| t.contains("[[Đo nhập liệu]]"))
    })?;
    Ok(())
}

/// Presses `item` of the note's "⋯" menu.
fn more(app: &mut Headless, item: &str) -> Result<(), String> {
    app.press("label:Thêm")?;
    app.press(&format!("role:menuitem >> text:{item}"))
}

fn details(app: &mut Headless) -> Result<(), String> {
    more(app, "Chi tiết & thuộc tính")
}

fn palette(app: &mut Headless, query: &str, item: &str) -> Result<(), String> {
    app.press_key("Meta+P")?;
    app.type_text("text:Gõ tên lệnh…", query)?;
    app.press(&format!("text:{item}"))?;
    Ok(())
}

#[test]
fn a_pinned_tab_survives_close_tab() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    app.press("text:Sao lưu và phục hồi")?;
    app.wait_for_within("text:Projects / Sao lưu và phục hồi", LONG)?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_within("text:Projects / Kế hoạch Corvi", LONG)?;
    palette(&mut app, "ghim", "Ghim / bỏ ghim tab")?;
    app.wait_for_within("label:Bỏ ghim tab", LONG)?;
    palette(&mut app, "dong tab", "Đóng tab")?;
    app.wait_for_within("text:Tab đang ghim: bỏ ghim trước khi đóng.", LONG)?;
    app.wait_for("label:Bỏ ghim tab")?;
    app.press("label:Bỏ ghim tab")?;
    app.wait_for_gone("label:Bỏ ghim tab", LONG)?;
    Ok(())
}

/// `button` released over the view `selector` names, as the desktop hosts
/// report it (`Headless` has no step for the middle button).
fn release(app: &Headless, selector: &str, button: MouseButton) -> Result<(), String> {
    let id = app.screen().id(selector)?;
    let e = MouseEvent::released(
        Default::default(),
        Default::default(),
        Default::default(),
        button,
    );
    app.engine()
        .control()
        .dispatch_event(id, EventKind::MouseUp, EventPayload::Mouse(e));
    Ok(())
}

#[test]
fn a_middle_click_closes_the_tab_under_it_unless_pinned() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    app.wait_for_within("id:tab", LONG)?;
    app.press_key("Meta+N")?;
    app.wait_until("2 tabs", LONG, |s| s.count("id:tab") == Ok(2))?;
    // The other tab, not the open one; the other buttons close nothing.
    release(&app, "id:tab >> nth=0", MouseButton::Left)?;
    release(&app, "id:tab >> nth=0", MouseButton::Right)?;
    release(&app, "id:tab >> nth=0", MouseButton::Middle)?;
    app.wait_until("1 tab", LONG, |s| s.count("id:tab") == Ok(1))?;
    app.wait_for_gone("label:Chào mừng đến Corvi (mở tạm)", LONG)?;
    app.wait_for("id:note-editor")?;
    // Pinned: it stays and says why.
    palette(&mut app, "ghim", "Ghim / bỏ ghim tab")?;
    app.wait_for_within("label:Bỏ ghim tab", LONG)?;
    release(&app, "id:tab", MouseButton::Middle)?;
    app.wait_for_within("text:Tab đang ghim: bỏ ghim trước khi đóng.", LONG)?;
    app.press("label:Bỏ ghim tab")?;
    app.wait_for_gone("label:Bỏ ghim tab", LONG)?;
    // The open one, the last.
    release(&app, "id:tab", MouseButton::Middle)?;
    app.wait_for_gone("id:tab", LONG)?;
    Ok(())
}

#[test]
fn a_dropped_image_is_copied_into_attachments_and_linked() -> Result<(), String> {
    let vault = temp_vault(true);
    let outside = std::env::temp_dir().join(format!("corvi-drop-{}", uuid_like()));
    fs::create_dir_all(&outside).unwrap();
    let png = outside.join("sơ đồ.png");
    // A 1×1 PNG.
    fs::write(&png, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\rIDATx\x9cc\xf8\x0f\0\0\x01\x01\0\x05\x18\xd8N\0\0\0\0IEND\xaeB`\x82").unwrap();
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    app.press("text:Kế hoạch Corvi")?;
    app.wait_for_within("id:note-editor", LONG)?;
    let url = nsh_core::platform::clipboard::file_url(&png.to_string_lossy());
    app.drop_files("id:note-editor", vec![url])?;
    app.wait_on_disk("copied", LONG, || {
        vault.join("attachments/sơ đồ.png").exists()
    })?;
    app.wait_on_disk("linked", LONG, || {
        fs::read_to_string(vault.join("Projects/Kế hoạch Corvi.md"))
            .is_ok_and(|t| t.contains("![sơ đồ](<../attachments/sơ đồ.png>)"))
    })?;
    // The same name again gets a number, never overwrites.
    let url = nsh_core::platform::clipboard::file_url(&png.to_string_lossy());
    app.drop_files("id:note-editor", vec![url])?;
    app.wait_on_disk("second copy", LONG, || {
        vault.join("attachments/sơ đồ 2.png").exists()
    })?;
    Ok(())
}

#[test]
fn a_note_shows_its_pictures_and_videos_and_keeps_their_markdown() -> Result<(), String> {
    let vault = temp_vault(true);
    fs::create_dir_all(vault.join("attachments")).unwrap();
    let image = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let (_, png) =
        nsh_core::platform::clipboard::decode_data_uri(&format!("data:image/png;base64,{image}"))
            .unwrap();
    fs::write(vault.join("attachments/a b.png"), png).unwrap();
    fs::write(vault.join("attachments/clip.mp4"), b"x").unwrap();
    let file = vault.join("Projects/Kế hoạch Corvi.md");
    let body =
        "# Kế hoạch\n\n![Sơ đồ](<../attachments/a b.png>)\n\n![[clip.mp4]]\n\n![[gone.png|300]]\n";
    fs::write(&file, body).unwrap();
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Kế hoạch Corvi >> nth=0", LONG)?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_within("id:note-image", LONG)?;
    app.wait_for_within("id:note-video", LONG)?;
    app.wait_for_within("text:Không thấy tệp “gone.png”.", LONG)?;
    // Typing saves the note: what shows them is written as it was.
    app.type_text("id:note-editor", "z")?;
    app.wait_on_disk("saved", LONG, || {
        fs::read_to_string(&file).is_ok_and(|t| {
            t.contains('z')
                && t.contains("](<../attachments/a b.png>)")
                && t.contains("![[clip.mp4]]")
                && t.contains("![[gone.png|300]]")
        })
    })?;
    palette(&mut app, "che do doc", "Chế độ đọc / sửa")?;
    app.wait_for_gone("id:note-editor", LONG)?;
    app.wait_for_within("id:note-image", LONG)?;
    app.wait_for_within("id:note-video", LONG)?;
    Ok(())
}

#[test]
fn a_pasted_picture_lands_in_attachments_and_shows() -> Result<(), String> {
    let vault = temp_vault(true);
    let file = vault.join("Projects/Kế hoạch Corvi.md");
    let read = || fs::read_to_string(&file).unwrap_or_default();
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Kế hoạch Corvi >> nth=0", LONG)?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_within("id:note-editor", LONG)?;
    let png = nsh_core::PastedFile::new("image.png", "image/png", vec![1, 2, 3]);
    let mut paste = nsh_core::PasteEvent::new(String::new());
    paste.files.push(png.clone());
    app.paste("id:note-editor", &paste)?;
    app.wait_for_within("id:note-image", LONG)?;
    app.wait_on_disk("linked", LONG, || {
        read().contains("](<../attachments/Ảnh dán ")
    })?;
    let kept = fs::read_dir(vault.join("attachments")).unwrap().count();
    // Word puts a picture of the text beside it: the text is what was copied.
    let mut paste = nsh_core::PasteEvent::new("chữ từ Word".to_owned());
    paste.files.push(png);
    app.paste("id:note-editor", &paste)?;
    app.wait_on_disk("text", LONG, || read().contains("chữ từ Word"))?;
    assert_eq!(
        fs::read_dir(vault.join("attachments")).unwrap().count(),
        kept
    );
    // The `/` menu offers both.
    app.type_text("id:note-editor", " /video")?;
    app.wait_for_within("text:Ảnh hoặc video", LONG)?;
    Ok(())
}

#[test]
fn inspector_edits_adds_and_removes_properties() -> Result<(), String> {
    let vault = temp_vault(true);
    let file = vault.join("Projects/Kế hoạch Corvi.md");
    let read = || fs::read_to_string(&file).unwrap_or_default();
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Kế hoạch Corvi >> nth=0", LONG)?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_within("id:note-editor", LONG)?;
    details(&mut app)?;
    app.wait_for_within("id:prop-status", LONG)?;
    app.clear("id:prop-status")?;
    app.type_text("id:prop-status", "done\n")?;
    app.wait_on_disk("status written", LONG, || read().contains("status: done"))?;
    app.type_text("id:prop-new-key", "priority")?;
    app.type_text("id:prop-new-value", "2\n")?;
    app.wait_on_disk("property added", LONG, || {
        read().contains("priority: 2\n---")
    })?;
    // A number property refuses text and leaves the file alone.
    app.wait_for_within("id:prop-priority", LONG)?;
    app.clear("id:prop-priority")?;
    app.type_text("id:prop-priority", "cao\n")?;
    app.wait_for_within("text:/cần số/", LONG)?;
    app.wait_for_gone("text:cao", LONG)?;
    app.press("label:Xóa thuộc tính due")?;
    app.wait_on_disk("property removed", LONG, || !read().contains("due:"))?;
    let text = read();
    assert!(
        text.contains("priority: 2") && text.contains("tags: [rust, nsh]"),
        "{text}"
    );
    assert!(
        text.contains("# Kế hoạch Corvi\n\n- [ ] Đo bộ nhập liệu"),
        "body kept: {text}"
    );
    Ok(())
}

#[test]
fn table_cells_edit_one_field_and_show_totals() -> Result<(), String> {
    let vault = temp_vault(true);
    let file = vault.join("Projects/Kế hoạch Corvi.md");
    let read = || fs::read_to_string(&file).unwrap_or_default();
    let before = read();
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Dự án · Bảng", LONG)?;
    app.press("text:Dự án · Bảng")?;
    app.wait_for_within("text:doing", LONG)?;
    app.wait_for("text:3 có giá trị")?;
    // Typing goes at the end of what the cell holds; return writes it.
    app.type_text("text:doing", "-blocked\n")?;
    app.wait_on_disk("cell written", LONG, || {
        read().contains("status: doing-blocked")
    })?;
    assert_eq!(
        read(),
        before.replace("status: doing", "status: doing-blocked")
    );
    // A date column refuses what is not a date.
    app.type_text("text:2027-01-12", "x\n")?;
    app.wait_for_within("text:/cần ngày/", LONG)?;
    assert!(read().contains("due: 2027-01-12"));
    // ...and the cell shows what the file holds again.
    app.wait_for_gone("text:2027-01-12x", LONG)?;
    Ok(())
}

#[test]
fn view_filters_bulk_edits_and_new_records() -> Result<(), String> {
    let vault = temp_vault(true);
    let view_file = vault.join(".notes/views/Projects - Bảng.json");
    let read = |p: &str| fs::read_to_string(vault.join(p)).unwrap_or_default();
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Dự án · Bảng", LONG)?;
    app.press("text:Dự án · Bảng")?;
    app.wait_for_within("text:3 ghi chú", LONG)?;
    // A filter added in the UI narrows the rows and is saved in the view.
    app.press("text:Lọc")?;
    app.type_text("id:filter-key", "status")?;
    app.type_text("id:filter-value", "doing\n")?;
    app.wait_for_within("text:1 ghi chú", LONG)?;
    wait_file(&view_file, |t| {
        t.contains("\"op\": \"is\"") && t.contains("\"value\": \"doing\"")
    })?;
    // A new record gets what the filter asks for, so it shows in the view.
    app.press("text:Note mới")?;
    app.type_text("id:view-new-title", "Việc mới\n")?;
    app.wait_on_disk("record created", LONG, || {
        read("Projects/Việc mới.md").contains("status: doing")
    })?;
    // The new record opens (off the UI thread): go back to the view after.
    app.wait_for_within("text:Projects / Việc mới", LONG)?;
    app.press("text:Dự án · Bảng")?;
    app.wait_for_within("text:2 ghi chú", LONG)?;
    // Removing the filter brings every row back.
    app.press("label:Bỏ lọc status")?;
    app.wait_for_within("text:4 ghi chú", LONG)?;
    // Select every row and set one property on all of them.
    app.press("label:Chọn mọi hàng")?;
    app.wait_for_within("text:4 đã chọn", LONG)?;
    app.type_text("id:bulk-key", "priority")?;
    app.type_text("id:bulk-value", "2\n")?;
    app.wait_on_disk("bulk written", LONG, || {
        [
            "Projects/Kế hoạch Corvi.md",
            "Projects/Đo bộ nhập liệu.md",
            "Projects/Sao lưu và phục hồi.md",
            "Projects/Việc mới.md",
        ]
        .iter()
        .all(|p| read(p).contains("priority: 2\n"))
    })?;
    // Only that key changed in a note that had frontmatter.
    let text = read("Projects/Đo bộ nhập liệu.md");
    assert!(text.starts_with("---\nnote_id: \"0b8f8a52-6c2e-4b8e-9a50-000000000003\"\nstatus: todo\ndue: 2027-01-20\ntags: [bench]\npriority: 2\n---\n"), "{text}");
    Ok(())
}

#[test]
fn a_property_renames_across_the_vault_and_back() -> Result<(), String> {
    let vault = temp_vault(true);
    let read = |p: &str| fs::read_to_string(vault.join(p)).unwrap_or_default();
    let before = read("Projects/Đo bộ nhập liệu.md");
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    palette(&mut app, "thuoc tinh trong kho", "Thuộc tính trong kho")?;
    app.wait_for_within("text:due", LONG)?;
    app.press("text:Đổi tên… >> nth=0")?;
    app.wait_for_within("id:prop-rename", LONG)?;
    app.clear("id:prop-rename")?;
    app.type_text("id:prop-rename", "deadline\n")?;
    app.wait_for_within("text:/Sẽ đổi trong 3 note/", LONG)?;
    app.press("text:Xác nhận đổi tên")?;
    app.wait_on_disk("renamed", LONG, || {
        read("Projects/Đo bộ nhập liệu.md").contains("deadline: 2027-01-20")
    })?;
    assert_eq!(
        read("Projects/Đo bộ nhập liệu.md"),
        before.replace("due:", "deadline:")
    );
    app.wait_for_within("text:/Đã đổi “due” thành “deadline” trong 3 note/", LONG)?;
    app.press("text:Hoàn tác")?;
    app.wait_on_disk("undone", LONG, || {
        read("Projects/Đo bộ nhập liệu.md") == before
    })?;
    Ok(())
}

#[test]
fn tasks_have_priorities_today_and_reminders() -> Result<(), String> {
    let vault = temp_vault(true);
    let note = vault.join("Việc.md");
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    fs::write(
        &note,
        format!("# Việc\n\n- [ ] Gọi An ⏫ 📅 {today} ⏰ {today} 08:00\n- [ ] Sau này 🔽 📅 2099-01-01\n"),
    )
    .unwrap();
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    palette(&mut app, "viec can lam", "Việc cần làm")?;
    app.wait_for_within("text:Gọi An", LONG)?;
    app.wait_for("text:Sau này")?;
    app.wait_for("text:Cao")?;
    app.press("id:tasks-Hôm nay")?;
    app.wait_for_gone("text:Sau này", LONG)?;
    app.wait_for("text:Gọi An")?;
    // Moving the reminder edits that line only.
    app.press(&format!("text:{today} 08:00"))?;
    app.press("text:Bỏ nhắc")?;
    app.wait_on_disk("reminder cleared", LONG, || {
        fs::read_to_string(&note)
            .is_ok_and(|t| t.contains(&format!("- [ ] Gọi An ⏫ 📅 {today}\n- [ ] Sau này")))
    })?;
    Ok(())
}

#[test]
fn inspector_offers_used_values_and_file_times() -> Result<(), String> {
    let vault = temp_vault(true);
    let file = vault.join("Projects/Sao lưu và phục hồi.md");
    let read = || fs::read_to_string(&file).unwrap_or_default();
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Sao lưu và phục hồi >> nth=0", LONG)?;
    app.press("text:Sao lưu và phục hồi >> nth=0")?;
    app.wait_for_within("id:note-editor", LONG)?;
    details(&mut app)?;
    app.wait_for_within("id:prop-status", LONG)?;
    app.wait_for("text:Tạo lúc")?;
    app.wait_for("text:ĐỒ THỊ CỤC BỘ")?;
    // status is a select: the values other notes use are offered.
    app.press("label:Chọn giá trị đã dùng cho status")?;
    app.press("text:/^\\s*todo$/")?;
    app.wait_on_disk("chosen", LONG, || read().contains("status: todo\n"))?;
    Ok(())
}

#[test]
fn kanban_drags_a_card_and_keeps_column_limits() -> Result<(), String> {
    let vault = temp_vault(true);
    let file = vault.join("Projects/Đo bộ nhập liệu.md");
    let before = fs::read_to_string(&file).unwrap();
    let view_file = vault.join(".notes/views/Projects - Kanban.json");
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Dự án · Kanban", LONG)?;
    app.press("text:Dự án · Kanban")?;
    app.wait_for_within("text:Đo bộ nhập liệu >> nth=1", LONG)?;
    // One column to the right: todo → doing, and only that line changes.
    app.drag(
        "text:Đo bộ nhập liệu >> nth=1",
        nsh_engine::Point::new(Points(272.0), Points(0.0)),
        Default::default(),
    )?;
    app.wait_on_disk("dragged", LONG, || {
        fs::read_to_string(&file).is_ok_and(|t| t.contains("status: doing"))
    })?;
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        before.replace("status: todo", "status: doing")
    );
    app.press("label:Giới hạn cột >> nth=1")?;
    app.press("text:Giới hạn 3 thẻ")?;
    app.wait_for_within("text:2/3", LONG)?;
    // The write runs off the UI: wait for the file itself.
    wait_file(&view_file, |t| t.contains("\"doing\": 3"))?;
    Ok(())
}

#[test]
fn calendar_switches_to_a_week() -> Result<(), String> {
    let vault = temp_vault(true);
    let view_file = vault.join(".notes/views/Projects - Lịch.json");
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Dự án · Lịch", LONG)?;
    app.press("text:Dự án · Lịch")?;
    app.wait_for_within("text:/^Tháng \\d\\d\\/\\d{4}$/", LONG)?;
    app.press("text:Tuần")?;
    app.wait_for_within("text:/^\\d\\d\\/\\d\\d – \\d\\d\\/\\d\\d\\/\\d{4}$/", LONG)?;
    wait_file(&view_file, |t| t.contains("\"span\": \"week\""))?;
    Ok(())
}

#[test]
fn corvi_links_open_and_ask_before_writing() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Kế hoạch Corvi >> nth=0", LONG)?;
    app.send_url_scheme("corvi://open?path=Projects/K%E1%BA%BF%20ho%E1%BA%A1ch%20Corvi.md");
    app.wait_for_within("text:Projects / Kế hoạch Corvi", LONG)?;
    // A link that writes waits for a yes.
    app.send_url_scheme("corvi://new?title=T%E1%BB%AB%20link&text=xin+ch%C3%A0o");
    app.wait_for_within("text:Cho phép liên kết corvi://?", LONG)?;
    assert!(!vault.join("Từ link.md").exists());
    app.press("text:Cho phép")?;
    app.wait_on_disk("created", LONG, || {
        fs::read_to_string(vault.join("Từ link.md"))
            .is_ok_and(|t| t.contains("# Từ link\n\nxin chào"))
    })?;
    // Refused: nothing is written.
    let welcome = vault.join("Chào mừng.md");
    let before = fs::read_to_string(&welcome).unwrap();
    app.send_url_scheme("corvi://append?path=Ch%C3%A0o%20m%E1%BB%ABng.md&text=spam");
    app.wait_for_within("text:Từ chối", LONG)?;
    app.press("text:Từ chối")?;
    app.wait_for_gone("text:Cho phép liên kết corvi://?", LONG)?;
    assert_eq!(fs::read_to_string(&welcome).unwrap(), before);
    // A link outside the vault is refused outright.
    app.send_url_scheme("corvi://open?path=../../etc/passwd");
    app.wait_for_within("text:/Bỏ qua liên kết/", LONG)?;
    Ok(())
}

#[test]
fn calendar_weeks_keep_sunday_on_the_monday_row() -> Result<(), String> {
    use chrono::{Datelike, Days};
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Dự án · Lịch", LONG)?;
    app.press("text:Dự án · Lịch")?;
    let today = chrono::Local::now().date_naive();
    let monday = today - Days::new(today.weekday().num_days_from_monday() as u64);
    let sunday = monday + Days::new(6);
    app.wait_for_within(&format!("id:day-{sunday}"), LONG)?;
    let at = |app: &Headless, d: chrono::NaiveDate| {
        app.screen()
            .layout(&format!("id:day-{d}"))
            .unwrap()
            .unwrap()
            .bounds
    };
    let (mon, sun) = (at(&app, monday), at(&app, sunday));
    assert_eq!(mon.origin.y, sun.origin.y, "Sunday wrapped to another row");
    assert!(sun.origin.x > mon.origin.x);
    Ok(())
}

#[test]
fn escape_closes_every_overlay_even_from_a_text_area() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    for (keys, title) in [
        ("Meta+Shift+F", "text:Tìm trong mọi note…"),
        ("Meta+O", "text:Mở note… (gõ không dấu cũng được)"),
        ("Meta+P", "text:Gõ tên lệnh…"),
    ] {
        app.press_key(keys)?;
        app.wait_for_within(title, LONG)?;
        app.press_char("x")?;
        app.press_key("Escape")?;
        app.wait_for_gone(title, LONG)?;
    }
    Ok(())
}

fn note_vault(name: &str, text: &str) -> PathBuf {
    let vault = temp_vault(true);
    fs::write(vault.join(format!("{name}.md")), text).unwrap();
    vault
}

fn open_note(app: &mut Headless, title: &str) -> Result<(), String> {
    app.wait_for_within(&format!("text:{title}"), LONG)?;
    app.press(&format!("text:{title}"))?;
    app.wait_for_within("id:note-editor", LONG)
}

/// Double-presses a note's row: its tab stays.
fn keep_note(app: &mut Headless, title: &str) -> Result<(), String> {
    let row = format!("text:{title} >> nth=0");
    let kept = format!("role:toolbar[Các note đang mở] >> label:{title}");
    app.wait_for_within(&row, LONG)?;
    // Two presses too far apart on a busy machine are not a double one.
    for _ in 0..5 {
        app.press(&row)?;
        app.press(&row)?;
        if app.wait_for_within(&kept, Duration::from_secs(1)).is_ok() {
            return Ok(());
        }
    }
    Err(format!("{title} keeps no tab"))
}

fn file_has(app: &mut Headless, path: PathBuf, want: &str) -> Result<(), String> {
    let w = want.to_owned();
    // Writes queue behind indexing on the blocking pool the 30 parallel apps share.
    app.wait_on_disk(&format!("{want:?} written"), LONG * 3, move || {
        fs::read_to_string(&path).is_ok_and(|t| t.contains(&w))
    })
}

#[test]
fn the_slash_menu_turns_a_line_into_a_block() -> Result<(), String> {
    let vault = note_vault("Nháp", "Đầu dòng\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Nháp")?;
    app.type_text("id:note-editor", "/h2")?;
    app.wait_for_within("role:menuitem[Tiêu đề 2]", LONG)?;
    app.press_key("Enter")?;
    file_has(&mut app, vault.join("Nháp.md"), "## Đầu dòng")?;
    // All blocks on a bare `/`; arrows move the choice.
    app.type_text("id:note-editor", "/")?;
    app.wait_for_within("role:menuitem[Văn bản]", LONG)?;
    app.press_key("ArrowDown")?;
    app.press_key("Enter")?;
    file_has(&mut app, vault.join("Nháp.md"), "# Đầu dòng")?;
    // Escape leaves the typed text.
    app.type_text("id:note-editor", "/k")?;
    app.wait_for_within("role:menuitem[Khối code]", LONG)?;
    app.press_key("Escape")?;
    app.wait_for_gone("role:menuitem[Khối code]", LONG)?;
    file_has(&mut app, vault.join("Nháp.md"), "/k")?;
    Ok(())
}

/// Code is colored in the editor and in reading mode, its language named or
/// not, and a guessed language is never written to the file.
#[test]
fn code_blocks_are_colored() -> Result<(), String> {
    let text = "```rust\nfn named() {}\n```\n\n```\nfn guessed() {}\n```\n\n```\nchữ thường\n```\n";
    let vault = note_vault("Mã", text);
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Mã")?;
    let colored = |app: &mut Headless| {
        app.wait_until("code colored", LONG, |s| {
            let color = |t: &str| s.span_style(&format!("text:{t}")).map(|s| s.color).ok();
            let plain = color("chữ thường");
            plain.is_some()
                && ["fn named", "fn guessed"]
                    .iter()
                    .all(|t| color(t).is_some_and(|c| Some(c) != plain))
        })
    };
    colored(&mut app)?;
    app.type_text("id:note-editor", "Mở đầu ")?;
    file_has(&mut app, vault.join("Mã.md"), "Mở đầu")?;
    file_has(&mut app, vault.join("Mã.md"), "```\nfn guessed")?;
    more(&mut app, "Đọc")?;
    app.wait_for_gone("id:note-editor", LONG)?;
    colored(&mut app)
}

/// A code block shows the language it is colored as, guessed or named, and
/// a choice in its menu is the fence's in the file.
#[test]
fn a_code_blocks_language_is_shown_and_chosen() -> Result<(), String> {
    let vault = note_vault("Mã", "```\nfn main() {}\n```\n");
    let file = vault.join("Mã.md");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Mã")?;
    app.wait_for_within("role:button[Ngôn ngữ: Rust]", LONG)?;
    let faded = |app: &mut Headless| {
        let style = app.screen().view_style("id:code-bar").unwrap();
        style.is_some_and(|s| s.opacity == 0.0)
    };
    assert!(faded(&mut app), "hidden until the pointer comes");
    app.hover("id:code-block")?;
    assert!(!faded(&mut app), "shown under the pointer");
    app.press("role:button[Ngôn ngữ: Rust]")?;
    app.wait_for_within("role:menuitemcheckbox[SQL]", LONG)?;
    app.press("role:menuitemcheckbox[SQL]")?;
    app.wait_for_within("role:button[Ngôn ngữ: SQL]", LONG)?;
    file_has(&mut app, file.clone(), "```sql\nfn main() {}\n```")?;
    app.press("role:button[Ngôn ngữ: SQL]")?;
    app.wait_for_within("role:menuitemcheckbox[Tự nhận diện]", LONG)?;
    app.press("role:menuitemcheckbox[Tự nhận diện]")?;
    app.wait_for_within("role:button[Ngôn ngữ: Rust]", LONG)?;
    file_has(&mut app, file, "```\nfn main() {}\n```")?;
    app.press("role:button[Chép mã]")?;
    app.wait_for_within("text:Đã chép mã.", LONG)
}

/// `/kanban` puts a board of the note's subpages in the note: cards are made
/// and moved there, and the file keeps one `![[view:…]]` line.
#[test]
fn the_slash_menu_puts_a_board_and_a_calendar_in_a_note() -> Result<(), String> {
    let vault = note_vault("Nhà mới", "Mở đầu\n\n");
    let note = vault.join("Nhà mới.md");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Nhà mới")?;
    app.press_key("Meta+ArrowDown")?;
    app.press_key("Enter")?;
    app.type_text("id:note-editor", "/kanban")?;
    app.wait_for_within("role:menuitem[Kanban]", LONG)?;
    app.press_key("Enter")?;
    file_has(&mut app, note.clone(), "![[view:Nhà mới · Kanban]]")?;
    assert!(!fs::read_to_string(&note).unwrap().contains("/kanban"));
    app.wait_for_within("id:embed-view >> text:Cần làm", LONG)?;
    // A card made here lands in the first column, and the note stays open.
    app.press("id:embed-view >> text:Note mới")?;
    app.wait_for_within("id:embed-new-title", LONG)?;
    app.type_text("id:embed-new-title", "Sơn tường")?;
    app.press("id:embed-view >> text:Tạo")?;
    let card = vault.join("Nhà mới/Sơn tường.md");
    file_has(&mut app, card.clone(), "status: todo")?;
    app.wait_for_within("id:embed-view >> text:Sơn tường", LONG * 3)?;
    let (tall, card_y) = (
        frame(&app, "id:embed-view"),
        frame(&app, "id:embed-view >> text:Sơn tường"),
    );
    assert!(
        card_y.1 + card_y.3 <= tall.1 + tall.3,
        "the board shows its cards: {tall:?} {card_y:?}"
    );
    app.wait_for("id:note-editor")?;
    app.drag(
        "id:embed-view >> text:Sơn tường",
        nsh_engine::Point::new(Points(272.0), Points(0.0)),
        Default::default(),
    )?;
    file_has(&mut app, card, "status: doing")?;
    // What was typed for the card never reached the note.
    let text = fs::read_to_string(&note).unwrap();
    assert!(text.contains("Mở đầu") && !text.contains("Sơn"), "{text}");
    // A calendar goes in another note the same way.
    open_note(&mut app, "Chào mừng đến Corvi")?;
    app.wait_for_within("text:Bắt đầu", LONG)?;
    app.type_text("id:note-editor", "/calendar")?;
    app.wait_for_within("role:menuitem[Lịch]", LONG)?;
    app.press_key("Enter")?;
    app.wait_for_within("id:embed-view >> text:Hôm nay", LONG)?;
    // The full page is one press away.
    app.press("id:embed-view >> text:Mở view")?;
    app.wait_for_gone("id:note-editor", LONG)?;
    app.wait_for_within("text:Hôm nay", LONG)
}

#[test]
fn a_table_from_the_slash_menu_grows_and_aligns() -> Result<(), String> {
    let vault = note_vault("Bảng", "x\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Bảng")?;
    app.type_text("id:note-editor", "/table")?;
    app.wait_for_within("role:menuitem[Bảng]", LONG)?;
    app.press_key("Enter")?;
    // The bars along its right and bottom edges.
    app.wait_for_within("role:button[Thêm cột]", LONG)?;
    app.press("role:button[Thêm cột]")?;
    app.press("role:button[Thêm hàng]")?;
    // The menu of the caret's column, from the keyboard: its grip's too.
    palette(&mut app, "menu cột", "Menu cột của bảng")?;
    app.wait_for_within("role:menuitem[Cột tiêu đề]", LONG)?;
    app.press("text:Cột tiêu đề")?;
    palette(&mut app, "menu cột", "Menu cột của bảng")?;
    app.wait_for_within("role:menuitem[Căn lề]", LONG)?;
    app.press("text:Căn lề")?;
    app.wait_for_within("role:menuitem[Căn giữa]", LONG)?;
    app.press("text:Căn giữa")?;
    palette(&mut app, "menu hàng", "Menu hàng của bảng")?;
    app.wait_for_within("role:menuitem[Màu nền]", LONG)?;
    app.press("text:Màu nền")?;
    app.wait_for_within("label:Đỏ: nền", LONG)?;
    app.press("label:Đỏ: nền")?;
    let file = vault.join("Bảng.md");
    file_has(&mut app, file.clone(), "bg=red")?;
    let text = fs::read_to_string(&file).unwrap();
    let lines: Vec<_> = text.lines().filter(|l| l.starts_with('|')).collect();
    assert_eq!(lines.len(), 5, "four rows and the rule: {text}");
    assert!(lines.iter().all(|l| l.matches('|').count() == 5), "{text}");
    assert!(lines[1].starts_with("| :---: | --- |"), "{text}");
    assert!(
        text.contains("<!-- corvi:table header-col r1:bg=red -->"),
        "{text}"
    );
    Ok(())
}

/// The bar over selected text: what its blocks turn into, marks and a link.
#[test]
fn selected_text_gets_a_bar_to_format_it() -> Result<(), String> {
    let vault = note_vault("Chữ", "nh sáng\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Chữ")?;
    let bar = "role:toolbar[Định dạng chữ đã chọn]";
    let file = vault.join("Chữ.md");
    app.wait_for_within("id:note-editor", LONG)?;
    // Typed, so that the editor has the keyboard before ⌘A.
    app.type_text("id:note-editor", "Á")?;
    app.wait_for_within("text:Ánh sáng", LONG)?;
    assert!(!app.screen().matches(bar)?, "nothing is selected");
    app.press_key("Meta+A")?;
    app.wait_for_within(bar, LONG)?;
    app.press(&format!("{bar} >> label:Đậm"))?;
    file_has(&mut app, file.clone(), "**Ánh sáng**")?;
    assert!(app.screen().selected(&format!("{bar} >> label:Đậm"))?);
    // The selection stays, and with it the bar.
    app.press(&format!("{bar} >> label:Chuyển thành: Văn bản"))?;
    app.wait_for_within("role:menuitem[Danh sách số]", LONG)?;
    app.press("role:menuitem[Danh sách số]")?;
    file_has(&mut app, file.clone(), "1. **Ánh sáng**")?;
    app.wait_for_within(&format!("{bar} >> label:Chuyển thành: Danh sách số"), LONG)?;
    app.press(&format!("{bar} >> label:Tô sáng"))?;
    file_has(&mut app, file.clone(), "==")?;
    app.press(&format!("{bar} >> label:Che chữ (spoiler)"))?;
    file_has(&mut app, file.clone(), "||==**Ánh sáng**==||")?;
    app.press(&format!("{bar} >> label:Bỏ định dạng"))?;
    file_has(&mut app, file.clone(), "1. Ánh sáng\n")?;
    // Its link: typed, then taken off.
    app.press(&format!("{bar} >> label:Gắn link"))?;
    app.wait_for_within("id:link-field", LONG)?;
    app.type_text("id:link-field", "corvi.app\n")?;
    file_has(&mut app, file.clone(), "1. [Ánh sáng](https://corvi.app)")?;
    app.wait_for_gone("id:link-field", LONG)?;
    assert!(!app.screen().enabled(&format!("{bar} >> label:Tô sáng"))?);
    app.press(&format!("{bar} >> label:Gắn link"))?;
    app.wait_for_within("label:Bỏ link", LONG)?;
    assert_eq!(
        app.screen().input_text("id:link-field")?,
        Some("https://corvi.app")
    );
    app.press("label:Bỏ link")?;
    file_has(&mut app, file, "1. Ánh sáng\n")?;
    // No bar over a dialog, or over a caret.
    app.press_key("Meta+P")?;
    app.wait_for_gone(bar, LONG)?;
    app.press_key("Escape")?;
    app.wait_for_within(bar, LONG)?;
    app.press_key("ArrowRight")?;
    app.wait_for_gone(bar, LONG)
}

/// `||text||` typed is a spoiler, written as such.
#[test]
fn a_spoiler_typed_is_hidden_and_kept() -> Result<(), String> {
    let vault = note_vault("Che", "\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Che")?;
    app.wait_for_within("id:note-editor", LONG)?;
    app.type_text("id:note-editor", "Mã ||bí mật|| hết")?;
    // The bars are gone from the text, not from the file.
    app.wait_for_within("text:Mã bí mật hết", LONG)?;
    file_has(&mut app, vault.join("Che.md"), "Mã ||bí mật|| hết")?;
    // Its veil goes when pressed, here and while reading, and a press on
    // the text brings it back; the line stays as it is.
    let veil = "role:button[Hiện chữ bị che]";
    let line = "text:Mã bí mật hết";
    for reading in [false, true] {
        if reading {
            more(&mut app, "Đọc")?;
        }
        app.wait_for_within(veil, LONG)?;
        let at = |what: &str| app.screen().layout(what).unwrap().unwrap().bounds;
        let (over, text) = (at(veil), at(line));
        let middle = over.origin.x + over.size.width * 0.5 - text.origin.x;
        app.press(veil)?;
        app.wait_for_gone(veil, LONG)?;
        assert_eq!(app.screen().layout(line)?.unwrap().bounds, text, "still");
        app.press_at(line, Point::new(middle, Points(10.0)))?;
        app.wait_for_within(veil, LONG)?;
    }
    Ok(())
}

/// Read, a table is the editor's own, colors and all.
#[test]
fn a_table_reads_as_it_is_written() -> Result<(), String> {
    let vault = note_vault(
        "Bảng",
        "| Việc | Ai |\n| --- | --- |\n| [[Nháp]] xong | **An** |\n\n<!-- corvi:table header-col c2:bg=green -->\n",
    );
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Bảng")?;
    more(&mut app, "Đọc")?;
    app.wait_for_within("text:Việc", LONG)?;
    app.wait_for_within("text:An", LONG)?;
    assert!(
        !app.screen().matches("role:button[Thêm cột]")?,
        "nothing to add while reading"
    );
    assert!(
        !app.screen().matches("text:/corvi:table/")?,
        "the comment stays out of sight"
    );
    Ok(())
}

#[test]
fn an_unlinked_mention_becomes_a_link() -> Result<(), String> {
    let vault = note_vault("Nháp", "Đọc kế hoạch corvi tối nay\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Kế hoạch Corvi")?;
    details(&mut app)?;
    app.wait_for_within("text:Đọc kế hoạch corvi tối nay", LONG)?;
    app.press("text:Liên kết")?;
    file_has(
        &mut app,
        vault.join("Nháp.md"),
        "Đọc [[kế hoạch corvi]] tối nay",
    )?;
    app.wait_for_gone("text:Đọc kế hoạch corvi tối nay", LONG)?;
    Ok(())
}

#[test]
fn search_takes_a_regex_and_tasks() -> Result<(), String> {
    let vault = note_vault("Nháp", "mã số AB-1234\n- [ ] gọi thợ sửa ống nước\n");
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Tìm kiếm", LONG)?;
    app.press("text:Tìm kiếm")?;
    app.type_text("text:Tìm trong mọi note…", "/[A-Z]{2}-\\d{4}/")?;
    app.wait_for_within("text:/AB-1234/", LONG)?;
    app.press_key("Escape")?;
    Ok(())
}

#[test]
fn embeds_show_their_section_and_never_loop() -> Result<(), String> {
    let vault = note_vault(
        "Đích",
        "# Đích\nđầu\n## Mục hai\nnội dung mục hai\n## Mục ba\nkhác ^k1\n",
    );
    fs::write(
        vault.join("Nguồn.md"),
        "Xem [[Đích#Mục hai]]\n\n![[Đích#Mục hai]]\n\n![[Nguồn]]\n",
    )
    .unwrap();
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Nguồn")?;
    more(&mut app, "Đọc")?;
    // The embed shows the section; the note embedding itself stays a link.
    app.wait_for_within("text:nội dung mục hai", LONG)?;
    assert!(!app.shows("Mục ba"), "only the section");
    Ok(())
}

#[test]
fn queries_and_headings_can_be_bookmarked() -> Result<(), String> {
    let vault = note_vault("Đích", "# Đích\nđầu\n## Mục hai\nnội dung\n");
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Tìm kiếm", LONG)?;
    app.press("text:Tìm kiếm")?;
    app.type_text("text:Tìm trong mọi note…", "tag:corvi")?;
    app.press("label:Lưu truy vấn")?;
    file_has(&mut app, vault.join(".notes/favorites.json"), "?tag:corvi")?;
    app.press_key("Escape")?;
    app.wait_for_gone("text:Tìm trong mọi note…", LONG)?;
    open_note(&mut app, "Đích")?;
    details(&mut app)?;
    app.wait_for_within("label:Đánh dấu tiêu đề >> nth=1", LONG)?;
    // The inspector refreshes twice as a note opens (load, then the index
    // catching up); a press while it does can miss, so press until it holds.
    let fav = vault.join(".notes/favorites.json");
    for _ in 0..3 {
        app.press("label:Đánh dấu tiêu đề >> nth=0")?;
        let f = fav.clone();
        if app
            .wait_on_disk("starred", Duration::from_secs(3), move || {
                fs::read_to_string(&f).is_ok_and(|t| t.contains("Đích.md#Đích"))
            })
            .is_ok()
        {
            break;
        }
    }
    file_has(
        &mut app,
        vault.join(".notes/favorites.json"),
        "Đích.md#Đích",
    )?;
    // The saved query opens the search with it.
    app.press("text:tag:corvi")?;
    app.wait_for_within("role:option[Chào mừng đến Corvi]", LONG)?;
    Ok(())
}

#[test]
fn a_locked_page_reads_only_until_unlocked() -> Result<(), String> {
    let vault = note_vault("Khoá", "# Khoá\nnội dung\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Khoá")?;
    palette(&mut app, "khoa trang", "Khoá / mở khoá trang")?;
    app.wait_for_within("label:Trang đang khoá, chỉ đọc", LONG)?;
    file_has(&mut app, vault.join("Khoá.md"), "locked: true")?;
    app.press("label:Thêm")?;
    app.wait_for_within("text:Mở khoá", LONG)?;
    assert!(!app.shows("Trực quan"), "no edit toggle while locked");
    app.press("text:Mở khoá")?;
    app.wait_for_gone("label:Trang đang khoá, chỉ đọc", LONG)?;
    app.wait_on_disk("unlocked on disk", LONG, || {
        fs::read_to_string(vault.join("Khoá.md")).is_ok_and(|t| t == "# Khoá\nnội dung\n")
    })?;
    Ok(())
}

#[test]
fn a_note_embeds_a_view_and_a_query() -> Result<(), String> {
    let vault = note_vault(
        "Bảng điều khiển",
        "![[view:Dự án · Bảng]]\n\n![[query:tag:corvi]]\n",
    );
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Bảng điều khiển")?;
    more(&mut app, "Đọc")?;
    // The view's table and the query's list, each a quoted block.
    app.wait_for_within("text:Tên", LONG)?;
    app.wait_until("query listed", LONG, |s| s.shows("Chào mừng đến Corvi"))?;
    Ok(())
}

#[test]
fn the_title_column_can_be_pinned() -> Result<(), String> {
    let vault = temp_vault(true);
    // Wide columns, so the table scrolls sideways.
    for e in fs::read_dir(vault.join(".notes/views")).unwrap().flatten() {
        let mut v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(e.path()).unwrap()).unwrap();
        if v["name"] == "Dự án · Bảng" {
            let cols: Vec<String> = v["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c.as_str().unwrap().to_owned())
                .collect();
            v["widths"] = cols
                .iter()
                .map(|c| (c.clone(), serde_json::json!(480.0)))
                .collect::<serde_json::Map<_, _>>()
                .into();
            fs::write(e.path(), serde_json::to_string(&v).unwrap()).unwrap();
        }
    }
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Dự án · Bảng", LONG)?;
    app.press("text:Dự án · Bảng")?;
    app.wait_for_within("label:Cột Tên", LONG)?;
    app.press("label:Cột Tên")?;
    app.press("text:Ghim cột Tên")?;
    app.wait_for_within("label:Cột Tên", LONG)?;
    // Saved with the view; the shift itself (a transform) is checked on screenshots,
    // as layout bounds here leave transforms out.
    let views = vault.join(".notes/views");
    app.wait_on_disk("pin saved", LONG, move || {
        fs::read_dir(&views)
            .unwrap()
            .flatten()
            .any(|e| fs::read_to_string(e.path()).is_ok_and(|t| t.contains("\"pin\": 1")))
    })?;
    app.scroll("label:Cột Tên", Points(300.0))?;
    Ok(())
}

#[test]
fn a_section_splits_off_and_a_note_merges_back() -> Result<(), String> {
    let vault = note_vault(
        "Gốc",
        "# Gốc\n\nđầu\n\n## Chi tiết\n\nphần riêng\n\n## Cuối\n\nhết\n",
    );
    fs::write(vault.join("Trỏ.md"), "Xem [[Gốc#Chi tiết]].\n").unwrap();
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Gốc")?;
    details(&mut app)?;
    app.wait_for_within("label:Tách mục thành note >> nth=1", LONG)?;
    app.press("label:Tách mục thành note >> nth=1")?;
    // The preview names the note whose link follows the section.
    app.wait_for_within("text:• Trỏ.md", LONG)?;
    app.press("text:Tách")?;
    file_has(&mut app, vault.join("Chi tiết.md"), "phần riêng")?;
    // As the editor writes it: the text before that is there for a moment only.
    file_has(&mut app, vault.join("Gốc.md"), "[[Chi tiết]]\n\n## Cuối")?;
    file_has(&mut app, vault.join("Trỏ.md"), "Xem [[Chi tiết]].")?;
    assert!(
        !fs::read_to_string(vault.join("Gốc.md"))
            .unwrap()
            .contains("phần riêng")
    );

    palette(&mut app, "gop note", "Gộp note khác vào đây…")?;
    app.type_text("text:Gộp note nào vào note này?", "Chi tiết")?;
    app.wait_for_within("role:option[Chi tiết]", LONG)?;
    app.press("role:option[Chi tiết]")?;
    app.wait_for_within("text:• Gốc.md", LONG)?;
    app.wait_for_within("text:• Trỏ.md", LONG)?;
    app.press("text:Gộp")?;
    file_has(&mut app, vault.join("Gốc.md"), "phần riêng")?;
    file_has(&mut app, vault.join("Trỏ.md"), "Xem [[Gốc]].")?;
    app.wait_on_disk("merged note trashed", LONG, || {
        !vault.join("Chi tiết.md").exists()
    })?;
    Ok(())
}

#[test]
fn a_folded_section_stays_folded_for_that_note() -> Result<(), String> {
    let vault = note_vault(
        "Gập",
        "# Gập\n\n## Mở\n\nchữ còn thấy\n\n## Đóng\n\nchữ ||bị|| gập\n",
    );
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Gập")?;
    app.wait_for_within("text:chữ bị gập", LONG)?;
    details(&mut app)?;
    app.wait_for_within("label:Gập mục >> nth=2", LONG)?;
    app.press("label:Gập mục >> nth=2")?;
    let hidden = |s: &nsh_testing::Screen| {
        s.layout("text:chữ bị gập")
            .ok()
            .flatten()
            .is_none_or(|l| l.hidden)
    };
    app.wait_until("section hidden", LONG, hidden)?;
    app.wait_for_gone("role:button[Hiện chữ bị che]", LONG)?;
    assert!(app.shows("chữ còn thấy"));
    // Another note and back: the fold is the note's.
    open_note(&mut app, "Kế hoạch Corvi")?;
    app.press("text:Gập >> nth=0")?;
    app.wait_for_within("text:chữ còn thấy", LONG)?;
    app.wait_until("still hidden", LONG, hidden)?;
    // The Markdown source folds the same section.
    more(&mut app, "Markdown")?;
    let source = |s: &nsh_testing::Screen| {
        s.layout("text:chữ ||bị|| gập")
            .ok()
            .flatten()
            .is_none_or(|l| l.hidden)
    };
    app.wait_until("source folded", LONG, source)?;
    app.wait_for_within("label:Gập mục >> nth=2", LONG)?;
    app.press("label:Gập mục >> nth=2")?;
    app.wait_for_within("text:chữ ||bị|| gập", LONG)?;
    Ok(())
}

#[test]
fn a_block_moves_up_in_one_step() -> Result<(), String> {
    let vault = note_vault("Khối", "một\n\nhai\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Khối")?;
    // The caret starts in the first block; the end of the text is in "hai".
    // The key can land before the editor has focus: try again (moving the
    // first block up changes nothing, so a second try is harmless).
    let file = vault.join("Khối.md");
    for _ in 0..3 {
        app.press("text:hai")?;
        app.press_key("End")?;
        palette(&mut app, "chuyen khoi len", "Chuyển khối lên")?;
        let f = file.clone();
        if app
            .wait_on_disk("khối chuyển lên", LONG, move || {
                fs::read_to_string(&f).is_ok_and(|t| t.contains("hai\n\nmột"))
            })
            .is_ok()
        {
            return Ok(());
        }
    }
    let shown: Vec<String> = app
        .screen()
        .texts()
        .into_iter()
        .filter(|t| *t == "một" || *t == "hai")
        .map(str::to_owned)
        .collect();
    Err(format!(
        "the block never moved up: file {:?}, editor {shown:?}",
        fs::read_to_string(&file)
    ))
}

#[test]
fn resting_on_a_note_previews_it() -> Result<(), String> {
    let vault = note_vault("Xem trước", "# Xem trước\n\ndòng đầu của note\n");
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Xem trước", LONG)?;
    app.hover("text:Xem trước")?;
    app.wait_for_within("text:dòng đầu của note", LONG)?;
    // One right click closes the preview and opens the row's menu.
    app.right_click("text:Xem trước >> nth=0")?;
    app.wait_for_within("role:menuitem >> text:Chuyển vào thùng rác", LONG)?;
    app.wait_for_gone("text:dòng đầu của note", LONG)?;
    Ok(())
}

/// The tab of `title` in the pane or window that is the `nth`.
fn tab_of(title: &str, nth: usize) -> String {
    format!("role:toolbar[Các note đang mở] >> label:{title} >> nth={nth}")
}

/// Drags the tab `tab` by `x`, `y`.
fn drag(app: &mut Headless, tab: &str, x: f32, y: f32) -> Result<(), String> {
    app.drag(
        tab,
        nsh_engine::Point::new(Points(x), Points(y)),
        Default::default(),
    )
}

fn panes(app: &mut Headless, n: usize) -> Result<(), String> {
    app.wait_until(&format!("{n} panes"), LONG, |s| s.count("id:pane") == Ok(n))
}

/// A note shown twice is one note: what is typed in a pane shows in the
/// other, and the file gets it once.
#[test]
fn a_note_in_two_panes_stays_the_same() -> Result<(), String> {
    let vault = note_vault("Đôi", "# Đôi\n\nđoạn đầu\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Đôi")?;
    app.wait_for_within("text:đoạn đầu", LONG)?;
    app.press_key("Meta+\\")?;
    panes(&mut app, 2)?;
    app.wait_until("shown twice", LONG, |s| s.count("text:đoạn đầu") == Ok(2))?;
    app.type_text("id:note-editor >> nth=1", "từ phải ")?;
    app.wait_until("typed in the other too", LONG, |s| {
        s.count("text:/từ phải/").unwrap_or(0) >= 2
    })?;
    file_has(&mut app, vault.join("Đôi.md"), "từ phải")?;
    app.type_text("id:note-editor >> nth=0", "từ trái ")?;
    app.wait_until("and back", LONG, |s| {
        s.count("text:/từ trái/").unwrap_or(0) >= 2
    })?;
    file_has(&mut app, vault.join("Đôi.md"), "từ trái")?;
    let text = fs::read_to_string(vault.join("Đôi.md")).unwrap();
    assert_eq!(text.matches("từ phải").count(), 1, "{text}");
    // The Markdown source in one of them follows too.
    palette(
        &mut app,
        "markdown nguon",
        "Soạn trực quan / Markdown nguồn",
    )?;
    app.type_text("id:note-editor >> nth=0", "từ nguồn ")?;
    file_has(&mut app, vault.join("Đôi.md"), "từ nguồn")?;
    Ok(())
}

/// The pane last used is the one in use after a restart, whichever note shows
/// last; a tab on its way goes back on Escape.
#[test]
fn a_pane_in_use_stays_so_and_escape_puts_a_tab_back() -> Result<(), String> {
    let vault = note_vault("Bên", "nội dung pane bên\n");
    let (mut app, storage) = start_with(Some(&vault), true);
    app.wait_for_within("id:note-editor", LONG)?;
    keep_note(&mut app, "Bên")?;
    app.press_key("Meta+\\")?;
    panes(&mut app, 2)?;
    app.wait_until("shown twice", LONG, |s| s.count("id:note-editor") == Ok(2))?;
    // Back to the first one.
    app.press_key("Meta+Alt+\\")?;
    let first = |v: &serde_json::Value| {
        let w = &v["windows"][0];
        w["active"] == w["layout"]["Split"]["a"]["Pane"]
    };
    let st = storage.clone();
    app.wait_on_disk("the first is in use", LONG, move || {
        saved(&st).is_some_and(|v| first(&v))
    })?;
    drop(app);
    let mut app = relaunch(storage.clone(), true);
    app.wait_until("both are back", LONG, |s| {
        s.count("id:note-editor") == Ok(2)
    })?;
    app.idle(Duration::from_millis(500))?;
    assert!(first(&saved(&storage).unwrap()), "{:?}", saved(&storage));

    app.drag_and_hold(
        &tab_of("Bên", 1),
        nsh_engine::Point::new(Points(0.0), Points(700.0)),
        Default::default(),
    )?;
    app.wait_for_within("id:drop-part", LONG)?;
    app.press_key("Escape")?;
    app.wait_for_gone("id:drop-part", LONG)?;
    app.drop_held()?;
    app.idle(Duration::from_millis(200))?;
    panes(&mut app, 2)
}

/// Where a tab is let go says what happens: the edge of a pane splits it,
/// its middle or its row of tabs takes the tab. What is left empty goes, and
/// the panes come back with the app.
#[test]
fn a_dragged_tab_splits_moves_and_comes_back() -> Result<(), String> {
    let vault = note_vault("Bên", "# Bên\n\nnội dung pane bên\n");
    let (mut app, storage) = start_with(Some(&vault), true);
    app.wait_for_within("id:note-editor", LONG)?;
    keep_note(&mut app, "Chào mừng đến Corvi")?;
    keep_note(&mut app, "Kế hoạch Corvi")?;
    keep_note(&mut app, "Bên")?;
    app.wait_for_within(&tab_of("Bên", 0), LONG)?;
    panes(&mut app, 1)?;

    // To the right edge: beside.
    let (x, ..) = frame(&app, &tab_of("Bên", 0));
    drag(&mut app, &tab_of("Bên", 0), 1180.0 - x, 400.0)?;
    panes(&mut app, 2)?;
    let (left, right) = (
        frame(&app, "id:pane >> nth=0"),
        frame(&app, "id:pane >> nth=1"),
    );
    assert_eq!((left.0, left.1, left.3), (240.0, 0.0, 800.0));
    assert_eq!((right.0, right.1, right.2), (760.0, 0.0, 520.0));
    app.wait_for_within("text:nội dung pane bên", LONG)?;

    // To the bottom of the left pane: below.
    let (x, ..) = frame(&app, &tab_of("Kế hoạch Corvi", 0));
    drag(&mut app, &tab_of("Kế hoạch Corvi", 0), 500.0 - x, 720.0)?;
    panes(&mut app, 3)?;
    app.wait_until("half as high", LONG, |s| {
        (0..3).any(|i| {
            let at = s.layout(&format!("id:pane >> nth={i}")).ok().flatten();
            at.is_some_and(|l| l.bounds.origin.y.0 == 400.0 && l.bounds.origin.x.0 == 240.0)
        })
    })?;

    // Kept, and back with the next run.
    let st = storage.clone();
    app.wait_on_disk("the panes are kept", LONG, move || {
        saved(&st).is_some_and(|v| {
            v["windows"][0]["panes"].as_object().is_some_and(|p| {
                p.len() == 3 && p.values().all(|p| p["tabs"].as_array().unwrap().len() == 1)
            })
        })
    })?;
    drop(app);
    let mut app = relaunch(storage, true);
    panes(&mut app, 3)?;
    app.wait_for_within("text:nội dung pane bên", LONG)?;
    app.wait_until("every note", LONG, |s| s.count("id:note-editor") == Ok(3))?;

    // Into the other pane's row of tabs: its pane was left empty, and goes.
    let from = frame(&app, &tab_of("Bên", 0));
    drag(&mut app, &tab_of("Bên", 0), 440.0 - from.0, 0.0)?;
    panes(&mut app, 2)?;
    app.wait_until("moved", LONG, |s| {
        let at = s.layout(&tab_of("Bên", 0)).ok().flatten();
        at.is_some_and(|l| l.bounds.origin.x.0 < 760.0)
    })?;
    app.press_key("Meta+W")?;
    app.press_key("Meta+W")?;
    panes(&mut app, 1)?;
    assert!(vault.join("Bên.md").exists());
    Ok(())
}

/// A tab let go outside the window gets one of its own, kept between runs;
/// its tab goes back where it is dropped.
#[test]
fn a_tab_dragged_out_has_a_window_of_its_own() -> Result<(), String> {
    let vault = note_vault("Riêng", "một mình\n");
    let (mut app, storage) = start_with(Some(&vault), true);
    app.wait_for_within("id:note-editor", LONG)?;
    keep_note(&mut app, "Chào mừng đến Corvi")?;
    keep_note(&mut app, "Riêng")?;
    app.wait_for_within("text:một mình", LONG)?;
    drag(&mut app, &tab_of("Riêng", 0), 1400.0, 200.0)?;
    app.wait_until("two windows", LONG, |s| s.count("id:note-editor") == Ok(2))?;
    let id = app.window_ids()?.into_iter().find(|w| w != "main").unwrap();
    app.wait_until("its tab left the first one", LONG, |s| {
        s.count("label:Đóng tab") == Ok(2)
    })?;
    // One note, whichever window it is typed in.
    app.type_text("id:note-editor >> nth=1", "gõ ở cửa sổ riêng ")?;
    file_has(&mut app, vault.join("Riêng.md"), "gõ ở cửa sổ riêng")?;

    // Dragged back over the first window, it is a tab there again; and out.
    let at = |app: &mut Headless, id: &str| -> Result<(f32, f32), String> {
        let b = app.window_state(id)?.ok_or("closed")?.content_bounds;
        Ok((b.origin.x.0, b.origin.y.0))
    };
    let (x, y) = at(&mut app, &id)?;
    drag(&mut app, &tab_of("Riêng", 0), 700.0 - x, 400.0 - y)?;
    app.wait_until("one window", LONG, |s| s.count("id:note-editor") == Ok(1))?;
    assert_eq!(app.window_ids()?, ["main"]);
    app.wait_for_within("text:/gõ ở cửa sổ riêng/", LONG)?;
    drag(&mut app, &tab_of("Riêng", 0), 1400.0, 200.0)?;
    app.wait_until("out again", LONG, |s| s.count("id:note-editor") == Ok(2))?;
    let id = app.window_ids()?.into_iter().find(|w| w != "main").unwrap();

    let st = storage.clone();
    app.wait_on_disk("the window is kept", LONG, move || {
        saved(&st).is_some_and(|v| v["windows"].as_array().unwrap().len() == 2)
    })?;
    drop(app);
    let mut app = relaunch(storage.clone(), true);
    app.wait_until("both are back", LONG, |s| {
        s.count("id:note-editor") == Ok(2)
    })?;
    assert!(app.window_ids()?.contains(&id));

    // Its last tab gone back, the window goes.
    app.type_text("id:note-editor >> nth=1", "rồi về ")?;
    palette(&mut app, "pane ke tiep", "Chuyển tab sang pane kế tiếp")?;
    app.wait_until("one window", LONG, |s| s.count("id:note-editor") == Ok(1))?;
    assert_eq!(app.window_ids()?, ["main"]);
    app.wait_for_within("text:/rồi về/", LONG)?;
    file_has(&mut app, vault.join("Riêng.md"), "rồi về")?;

    // Closed by its button, it does not come back.
    palette(&mut app, "cua so moi", "Chuyển tab sang cửa sổ mới")?;
    app.wait_until("out again", LONG, |s| s.count("id:note-editor") == Ok(2))?;
    let id = app.window_ids()?.into_iter().find(|w| w != "main").unwrap();
    app.press_window_close(&id)?;
    app.wait_on_disk("forgotten", LONG, move || {
        saved(&storage).is_some_and(|v| v["windows"].as_array().unwrap().len() == 1)
    })
}

#[test]
fn a_shortcut_that_is_taken_is_refused() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    palette(&mut app, "phim tat", "Phím tắt…")?;
    app.press("text:Đóng pane này")?;
    app.clear("id:key-field")?;
    app.type_text("id:key-field", "mod+o")?;
    app.press("text:Đặt")?;
    app.wait_for_within(
        "text:Trùng với “Mở nhanh…”. Đổi phím của lệnh đó trước.",
        LONG,
    )?;
    app.clear("id:key-field")?;
    app.type_text("id:key-field", "mod+alt+w")?;
    app.press("text:Đặt")?;
    app.wait_for_within("text:mod+alt+w", LONG)?;
    Ok(())
}

#[test]
fn a_subpage_nests_under_its_note_which_can_be_home() -> Result<(), String> {
    let vault = note_vault("Gốc", "---\nicon: 📘\n---\n# Gốc\n\ntrang gốc\n");
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:📘 Gốc", LONG)?;
    open_note(&mut app, "📘 Gốc")?;
    palette(&mut app, "trang con", "Tạo trang con")?;
    app.wait_on_disk("trang con trong thư mục Gốc/", LONG, || {
        fs::read_dir(vault.join("Gốc")).is_ok_and(|mut d| d.next().is_some())
    })?;
    // The subpage is listed (the tree's unit test checks where it nests).
    app.wait_until("trang con trong cây", LONG, |screen| {
        screen.texts().iter().any(|t| *t == "Untitled")
    })?;
    open_note(&mut app, "📘 Gốc")?;
    palette(&mut app, "lam trang chu", "Đặt note này làm trang chủ")?;
    open_note(&mut app, "Kế hoạch Corvi")?;
    palette(&mut app, "ve trang chu", "Về trang chủ")?;
    app.wait_for_within("text:trang gốc", LONG)?;
    Ok(())
}

#[test]
fn a_block_and_a_folder_can_be_bookmarked() -> Result<(), String> {
    let vault = note_vault("Khối dấu", "đoạn đầu\n\nđoạn được đánh dấu\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Khối dấu")?;
    let file = vault.join("Khối dấu.md");
    // The block gets an id at its end; the bookmark points at it.
    for _ in 0..3 {
        app.press("text:đoạn được đánh dấu")?;
        palette(&mut app, "danh dau khoi", "Đánh dấu khối ở con trỏ")?;
        let f = file.clone();
        if app
            .wait_on_disk("id added", LONG, move || {
                fs::read_to_string(&f).is_ok_and(|t| t.contains("đoạn được đánh dấu ^"))
            })
            .is_ok()
        {
            break;
        }
    }
    let text = fs::read_to_string(&file).unwrap();
    let id = text.rsplit_once(" ^").unwrap().1.trim().to_owned();
    file_has(
        &mut app,
        vault.join(".notes/favorites.json"),
        &format!("Khối dấu.md#^{id}"),
    )?;
    app.wait_for_within(&format!("text:Khối dấu › ^{id}"), LONG)?;
    // A folder bookmark opens the tree at it.
    open_note(&mut app, "Kế hoạch Corvi")?;
    palette(
        &mut app,
        "thu muc cua note",
        "Đánh dấu / bỏ thư mục của note này",
    )?;
    file_has(
        &mut app,
        vault.join(".notes/favorites.json"),
        "\"Projects/\"",
    )?;
    // The bookmark row, beside the tree's own folder row.
    app.wait_until("folder bookmarked", LONG, |s| {
        s.count("text:Projects").unwrap_or(0) >= 2
    })?;
    Ok(())
}

#[test]
fn typing_two_brackets_suggests_notes_to_link() -> Result<(), String> {
    let vault = note_vault("Nháp liên kết", "Xem \n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Nháp liên kết")?;
    app.type_text("id:note-editor", "[[ke hoach")?;
    // Accents aside; the folder tells notes of one name apart.
    app.wait_for_within("role:menuitem[Kế hoạch Corvi]", LONG)?;
    app.wait_for_within("text:Projects", LONG)?;
    app.press_key("Enter")?;
    app.wait_for_gone("role:menuitem[Kế hoạch Corvi]", LONG)?;
    file_has(
        &mut app,
        vault.join("Nháp liên kết.md"),
        "[[Kế hoạch Corvi]]",
    )?;
    Ok(())
}

#[test]
fn an_embedded_query_follows_new_notes_while_editing() -> Result<(), String> {
    let vault = note_vault("Bảng tin", "Danh sách:\n\n![[query:tag:chim]]\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Bảng tin")?;
    app.wait_for_within("id:embed-live", LONG)?;
    app.wait_for_within("text:Không có note nào khớp.", LONG)?;
    // A note that matches, written from outside: the list follows.
    fs::write(
        vault.join("Chim.md"),
        "# Chim cánh cụt\n\nsống ở Nam Cực #chim\n",
    )
    .unwrap();
    app.wait_for_within("id:embed-live >> text:Chim cánh cụt", LONG * 3)?;
    // The embed's line is still text in the file.
    file_has(&mut app, vault.join("Bảng tin.md"), "![[query:tag:chim]]")?;
    Ok(())
}

/// The footer's selector takes the row, and the status line stays where it
/// is while the count and the state change.
#[test]
fn footer_and_status_line_keep_their_places() -> Result<(), String> {
    let vault = std::env::temp_dir()
        .join(format!("corvi-test-{}", uuid_like()))
        .join("Kho có một cái tên dài hơn thanh bên rất là nhiều chữ");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("Một.md"), "# Một\n").unwrap();
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Một")?;
    let place = |app: &Headless, s: &str| {
        let l = app
            .screen()
            .layout(s)
            .unwrap()
            .unwrap_or_else(|| panic!("{s}"))
            .bounds;
        (l.origin.x.0, l.origin.y.0, l.size.width.0, l.size.height.0)
    };
    let selector = place(&app, "id:vault-selector");
    let settings = place(&app, "label:Cài đặt");
    assert!(
        selector.2 > 150.0 && selector.0 + selector.2 <= settings.0,
        "{selector:?} {settings:?}"
    );
    assert!(settings.0 + settings.2 <= 240.0, "{settings:?}");
    app.wait_for_within("label:Đã lưu", LONG)?;
    let before = (place(&app, "id:word-count"), place(&app, "id:save-state"));
    app.type_text("id:note-editor", &"chữ ".repeat(120))?;
    app.wait_for_within("text:/^12\\d từ$/", LONG)?;
    assert_eq!(
        before,
        (place(&app, "id:word-count"), place(&app, "id:save-state"))
    );
    app.press("id:vault-selector")?;
    app.wait_for_within("text:Đóng kho", LONG)?;
    Ok(())
}

/// More tabs than fit: the open note's is always in sight, and Back and `+`
/// stay where they are.
#[test]
fn many_tabs_keep_the_open_one_and_the_buttons_in_sight() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("id:note-editor", LONG)?;
    let at = |s: &nsh_testing::Screen, what: &str| s.layout(what).unwrap().unwrap().bounds;
    let bar = "role:toolbar[Các note đang mở]";
    let (back, plus) = (format!("{bar} >> label:Lùi"), "label:Note mới (tab)");
    let first = format!("{bar} >> label:Chào mừng đến Corvi (mở tạm)");
    app.wait_for_within(&first, LONG)?;
    let start = at(&app.screen(), &back);
    for n in 2..=14 {
        app.press_key("Meta+N")?;
        app.wait_until("another tab", LONG, |s| {
            s.count("label:Đóng tab").unwrap_or(0) == n
        })?;
    }
    let seen = move |s: &nsh_testing::Screen, tab: &str| {
        let (tab, back, plus) = (at(s, tab), at(s, &back), at(s, plus));
        back == start
            && plus.origin.x.0 + plus.size.width.0 <= 1280.0
            && tab.origin.x.0 >= back.origin.x.0 + back.size.width.0
            && tab.origin.x.0 + tab.size.width.0 <= plus.origin.x.0
    };
    let last = format!("{bar} >> label:Đóng tab >> nth=13");
    let see = seen.clone();
    app.wait_until("the last tab in sight", LONG, move |s| see(s, &last))?;
    assert!(
        !seen(&app.screen(), &first),
        "the tabs fit: nothing to test"
    );
    app.press("text:Chào mừng đến Corvi >> nth=0")?;
    app.wait_until("the first tab in sight", LONG, move |s| seen(s, &first))?;
    Ok(())
}

/// One press only looks at a note: the next takes its tab. A double press
/// or typing keeps it.
#[test]
fn a_note_only_looked_at_gives_its_tab_to_the_next() -> Result<(), String> {
    let vault = temp_vault(true);
    let (mut app, storage) = start_with(Some(&vault), true);
    app.wait_for_within("text:Sao lưu và phục hồi", LONG)?;
    app.press("text:Sao lưu và phục hồi")?;
    app.wait_for_within("label:Sao lưu và phục hồi (mở tạm)", LONG)?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_within("label:Kế hoạch Corvi (mở tạm)", LONG)?;
    app.wait_for_gone("label:Sao lưu và phục hồi (mở tạm)", LONG)?;
    app.wait_until("1 tabs", LONG, |s| s.count("label:Đóng tab") == Ok(1))?;
    // Twice: it stays, and the next note gets a tab of its own.
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_gone("label:Kế hoạch Corvi (mở tạm)", LONG)?;
    app.press("text:Sao lưu và phục hồi")?;
    app.wait_for_within("label:Sao lưu và phục hồi (mở tạm)", LONG)?;
    app.wait_until("2 tabs", LONG, |s| s.count("label:Đóng tab") == Ok(2))?;
    // Which one is temporary outlives the run.
    app.wait_on_disk("session kept", LONG, || {
        storage
            .entries()
            .iter()
            .any(|(k, v)| k.contains("session") && v.contains("\"temp\":\"Projects/Sao lưu"))
    })?;
    // Written in, it stays too.
    app.type_text("id:note-editor", "Thêm chữ")?;
    app.wait_for_gone("label:Sao lưu và phục hồi (mở tạm)", LONG)?;
    app.press("text:Chào mừng đến Corvi")?;
    app.wait_for_within("label:Chào mừng đến Corvi (mở tạm)", LONG)?;
    app.wait_until("3 tabs", LONG, |s| s.count("label:Đóng tab") == Ok(3))?;
    Ok(())
}

/// The sidebar's menu acts on the note it was asked for, not the open one.
#[test]
fn a_notes_row_has_the_more_menu() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Kế hoạch Corvi >> nth=0", LONG)?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_within("text:Projects / Kế hoạch Corvi", LONG)?;
    // Renaming needs the note open: it opens first.
    app.right_click("text:Sao lưu và phục hồi")?;
    app.press("text:Đổi tên…")?;
    app.wait_for_within("id:rename-field", LONG)?;
    app.wait_for("text:Projects / Sao lưu và phục hồi")?;
    app.press("text:Hủy")?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_within("text:Projects / Kế hoạch Corvi", LONG)?;
    // Deleting does not leave the open one.
    app.right_click("text:Sao lưu và phục hồi")?;
    app.press("text:Chuyển vào thùng rác")?;
    app.wait_on_disk("trashed", LONG, || {
        !vault.join("Projects/Sao lưu và phục hồi.md").exists()
    })?;
    app.wait_for("text:Projects / Kế hoạch Corvi")?;
    assert!(vault.join("Projects/Kế hoạch Corvi.md").exists());
    Ok(())
}

/// Windows draws its buttons over the window's top right corner: whichever
/// pane is there keeps its own buttons left of them.
#[test]
fn panes_keep_clear_of_the_window_buttons() -> Result<(), String> {
    let vault = note_vault("Bên", "# Bên\n\nnội dung pane bên\n");
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Bên")?;
    // As Windows reports them, to the window: the first node on screen.
    let window = app.screen().layout_nodes()[0].id;
    app.engine().control().dispatch_event(
        window,
        nsh_core::EventKind::Window,
        nsh_core::EventPayload::Window(Box::new(nsh_core::desktop::WindowEvent::TitleBar(
            nsh_core::Edges {
                top: Points(40.0),
                right: Points(138.0),
                ..Default::default()
            },
        ))),
    );
    let clear = |app: &mut Headless, button: &str| {
        app.wait_until("left of the window's buttons", LONG, |s| {
            s.layout(button).ok().flatten().is_some_and(|l| {
                let right = l.bounds.origin.x.0 + l.bounds.size.width.0;
                l.bounds.origin.y.0 < 40.0 && right <= 1280.0 - 138.0
            })
        })
    };
    palette(&mut app, "chia doi", "Chia đôi sang phải")?;
    clear(&mut app, "label:Note mới (tab) >> nth=1")?;
    palette(&mut app, "dong pane", "Đóng pane này")?;
    app.wait_until("one pane", LONG, |s| s.count("id:pane") == Ok(1))?;
    details(&mut app)?;
    clear(&mut app, "label:Ẩn bảng chi tiết")?;
    // The tabs reach that corner too, once they fill the bar.
    app.press("label:Ẩn bảng chi tiết")?;
    for _ in 0..9 {
        app.press_key("Meta+N")?;
        app.idle(Duration::from_millis(50))?;
    }
    app.wait_until("many tabs", LONG, |s| s.count("id:tab").unwrap_or(0) > 8)?;
    clear(&mut app, "label:Note mới (tab)")
}

/// Where `selector` is: its left, top, width and height.
fn frame(app: &Headless, selector: &str) -> (f32, f32, f32, f32) {
    let l = app
        .screen()
        .layout(selector)
        .unwrap()
        .unwrap_or_else(|| panic!("{selector}"))
        .bounds;
    (l.origin.x.0, l.origin.y.0, l.size.width.0, l.size.height.0)
}

/// Waits until line `n`'s number is left of `text`, on its line.
fn numbered(app: &mut Headless, n: usize, text: &str) -> Result<(), String> {
    let (number, text) = (
        format!("id:line-{n}"),
        format!("id:note-editor >> text:{text}"),
    );
    let seen = std::cell::Cell::new(None);
    app.wait_until("the number is by its line", LONG, |s| {
        let at = |sel: &str| s.layout(sel).ok().flatten().map(|l| l.bounds);
        seen.set(Some((at(&number), at(&text))));
        let Some((Some(n), Some(t))) = seen.get() else {
            return false;
        };
        let middle = n.origin.y.0 + n.size.height.0 / 2.0;
        middle > t.origin.y.0
            && middle < t.origin.y.0 + t.size.height.0
            && n.origin.x.0 + n.size.width.0 <= t.origin.x.0
    })
    .map_err(|e| format!("{e}: {number} {text} {:?}", seen.get()))
}

#[test]
fn the_editor_fills_the_pane_and_numbers_its_lines() -> Result<(), String> {
    let vault = note_vault("Dòng", "# Đầu trang\n\ndòng hai\n\n- mục ba\n");
    let (mut app, storage) = start_with(Some(&vault), true);
    open_note(&mut app, "Dòng")?;
    numbered(&mut app, 1, "Đầu trang")?;
    numbered(&mut app, 2, "dòng hai")?;
    numbered(&mut app, 3, "mục ba")?;
    // The scroll bar is the editor's: it reaches the window's edge.
    let whole = |app: &Headless| {
        let (x, _, w, _) = frame(app, "id:note-editor");
        assert_eq!((x, x + w), (240.0, 1280.0));
    };
    whole(&app);
    // A new line above moves the numbers of those under it.
    app.press("id:note-editor >> text:Đầu trang")?;
    app.press_key("End")?;
    app.press_key("Enter")?;
    numbered(&mut app, 4, "mục ba")?;

    // A narrow column keeps the editor, and its scroll bar, as wide.
    let left = frame(&app, "text:dòng hai").0;
    app.press_key("Meta+,")?;
    app.wait_for_within("label:Soạn thảo", LONG)?;
    app.press("label:Soạn thảo")?;
    app.wait_for_within("role:switch[Toàn khung]", LONG)?;
    app.press("role:switch[Toàn khung]")?;
    app.wait_until("a narrow column", LONG, |s| {
        s.layout("text:dòng hai")
            .ok()
            .flatten()
            .is_some_and(|l| l.bounds.origin.x.0 > left + 50.0)
    })?;
    whole(&app);
    numbered(&mut app, 4, "mục ba")?;
    app.press("role:switch[Số dòng]")?;
    app.wait_for_gone("id:line-1", LONG)?;
    let kept = storage.entries()["corvi.settings"].clone();
    assert!(
        kept.contains("\"line_numbers\":false") && kept.contains("\"full_width\":false"),
        "{kept}"
    );
    app.press("role:switch[Số dòng]")?;
    numbered(&mut app, 4, "mục ba")?;
    app.press("label:Đóng")?;

    // The source has numbers of its own, for the file's lines.
    more(&mut app, "Markdown")?;
    app.wait_for_gone("id:line-1", LONG)?;
    app.wait_for_within("id:note-editor >> text:/^\\s*5\\s*$/", LONG)?;
    whole(&app);
    Ok(())
}

/// A table's row is a line, and a row its bar adds moves the lines below:
/// the numbers and the table's controls both follow the same layout.
#[test]
fn a_tables_rows_are_numbered_as_it_grows() -> Result<(), String> {
    let vault = note_vault(
        "Bảng",
        "đầu\n\n| Việc | Ai |\n| --- | --- |\n| gộp | An |\n\ncuối\n",
    );
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Bảng")?;
    numbered(&mut app, 2, "Việc")?;
    numbered(&mut app, 3, "gộp")?;
    numbered(&mut app, 4, "cuối")?;
    app.press("id:note-editor >> text:gộp")?;
    app.wait_for_within("role:button[Thêm hàng]", LONG)?;
    app.press("role:button[Thêm hàng]")?;
    numbered(&mut app, 3, "gộp")?;
    numbered(&mut app, 5, "cuối")
}

/// A long note lays out only what is near the view: the numbers keep to
/// their lines wherever it is scrolled.
#[test]
fn a_long_note_keeps_its_line_numbers_while_it_scrolls() -> Result<(), String> {
    let text: String = (1..=400)
        .map(|i| format!("đoạn {i}.{}\n\n", " chữ".repeat(i % 7 * 60)))
        .collect();
    let vault = note_vault("Dài", &text);
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Dài")?;
    numbered(&mut app, 1, "/^đoạn 1\\./")?;
    // What opening the note still had to say does not renumber it later.
    app.idle(Duration::from_millis(100))?;
    for by in [6000.0, 9000.0, -7000.0] {
        app.wheel(
            "id:note-editor",
            nsh_engine::Point::new(Points(0.0), Points(by)),
        )?;
        app.idle(Duration::from_millis(100))?;
        let shown: Vec<usize> = (1..=400)
            .filter(|i| {
                app.screen()
                    .layout(&format!("id:note-editor >> text:/^đoạn {i}\\./"))
                    .ok()
                    .flatten()
                    .is_some_and(|l| {
                        let y = l.bounds.origin.y.0;
                        !l.hidden && (100.0..700.0).contains(&y)
                    })
            })
            .collect();
        assert!(!shown.is_empty(), "nothing in view after {by}");
        for i in shown {
            numbered(&mut app, i, &format!("/^đoạn {i}\\./"))?;
        }
    }
    Ok(())
}

/// The settings: each control is in use and kept at once, on a desktop and
/// on a phone.
#[test]
fn settings_apply_and_are_kept_at_once() -> Result<(), String> {
    for wide in [true, false] {
        let vault = temp_vault(true);
        let (mut app, storage) = start_with(Some(&vault), wide);
        let kept = move |app: &mut Headless, part: &str| {
            let storage = storage.clone();
            app.wait_until(part, LONG, |_| {
                (storage.entries().get("corvi.settings")).is_some_and(|s| s.contains(part))
            })
        };
        app.wait_for_within("label:Cài đặt", LONG)?;
        app.press("label:Cài đặt")?;
        app.wait_for_within("text:Ngôn ngữ", LONG)?;

        app.press("text:Giao diện")?;
        app.wait_for_within("role:radio[Rừng]", LONG)?;
        app.press("role:radio[Rừng]")?;
        kept(&mut app, "\"theme\":\"forest\"")?;
        app.press("role:radio[Tối]")?;
        kept(&mut app, "\"appearance\":\"dark\"")?;

        app.press("text:Soạn thảo")?;
        app.wait_for_within("role:spinbutton[Cỡ chữ]", LONG)?;
        app.press("text:+")?;
        kept(&mut app, "\"font_size\":17.0")?;
        app.press("text:−")?;
        kept(&mut app, "\"font_size\":16.0")?;
        app.press("role:switch[Tự sửa chính tả]")?;
        kept(&mut app, "\"spellcheck\":true")?;
    }
    Ok(())
}

/// `+` stands right after the last tab: whatever the titles, and when the
/// strip, scrolled to its end, gets wider or loses tabs.
#[test]
fn the_plus_stays_beside_the_last_tab() -> Result<(), String> {
    let long = "Ứng dụng quản lý công việc hằng ngày cho cả nhóm phát triển";
    let vault = note_vault(long, &format!("# {long}\n\nx\n"));
    fs::write(vault.join("Ngắn.md"), "# Ngắn\n").unwrap();
    let mut app = start(Some(&vault), true);
    let plus = |s: &nsh_testing::Screen| s.layout("label:Note mới (tab)").unwrap().unwrap().bounds;
    let beside = move |s: &nsh_testing::Screen| {
        let n = s.count("id:tab").unwrap_or(0);
        let last = s.layout(&format!("id:tab >> nth={}", n.max(1) - 1));
        last.ok().flatten().is_some_and(|l| {
            let gap = plus(s).origin.x.0 - (l.bounds.origin.x.0 + l.bounds.size.width.0);
            (0.0..=8.0).contains(&gap)
        })
    };
    open_note(&mut app, "Ngắn")?;
    app.wait_until("beside a short title", LONG, beside)?;
    let at = plus(&app.screen()).origin.x.0;
    open_note(&mut app, long)?;
    app.wait_until("beside a long title", LONG, beside)?;
    assert_eq!(
        plus(&app.screen()).origin.x.0,
        at,
        "it moved with the title"
    );
    for n in 2..=9 {
        app.press_key("Meta+N")?;
        app.wait_until("another tab", LONG, |s| s.count("id:tab") == Ok(n))?;
    }
    app.wait_until("beside the last of many", LONG, beside)?;
    app.press("label:Ẩn thanh bên")?;
    app.wait_until("beside it in a wider strip", LONG, beside)?;
    for n in (6..=8).rev() {
        app.press_key("Meta+W")?;
        app.wait_until("a tab less", LONG, |s| s.count("id:tab") == Ok(n))?;
        app.wait_until("beside it after a close", LONG, beside)?;
    }
    Ok(())
}

/// A folder's row renames it: the open note in it stays open, what is typed
/// next goes to its new place, links and views follow. The trash takes it
/// whole and gives it back.
#[test]
fn a_folder_is_renamed_trashed_and_restored() -> Result<(), String> {
    let vault = temp_vault(true);
    fs::write(
        vault.join("Ngoài.md"),
        "# Ngoài\n\n[[Projects/Kế hoạch Corvi]]\n",
    )
    .unwrap();
    let mut app = start(Some(&vault), true);
    open_note(&mut app, "Kế hoạch Corvi")?;
    app.wait_for_within("text:Projects / Kế hoạch Corvi", LONG)?;
    app.right_click("text:Projects >> nth=0")?;
    app.press("role:menuitem >> text:Đổi tên…")?;
    app.wait_for_within("id:rename-field", LONG)?;
    app.clear("id:rename-field")?;
    app.type_text("id:rename-field", "Dự án\n")?;
    app.wait_for_within("text:Dự án / Kế hoạch Corvi", LONG)?;
    assert!(!vault.join("Projects").exists());
    app.type_text("id:note-editor", "gõ tiếp")?;
    file_has(&mut app, vault.join("Dự án/Kế hoạch Corvi.md"), "gõ tiếp")?;
    assert!(!vault.join("Projects").exists(), "saved to the old place");
    let read = |p: &str| fs::read_to_string(vault.join(p)).unwrap();
    assert!(read("Ngoài.md").contains("[[Dự án/Kế hoạch Corvi]]"));
    let views = || -> String {
        fs::read_dir(vault.join(".notes/views"))
            .unwrap()
            .flatten()
            .map(|e| fs::read_to_string(e.path()).unwrap())
            .collect()
    };
    assert!(views().contains("\"Dự án\"") && !views().contains("\"Projects\""));

    app.right_click("text:Dự án >> nth=0")?;
    app.press("role:menuitem >> text:Chuyển vào thùng rác")?;
    app.wait_for_gone("text:Dự án / Kế hoạch Corvi", LONG)?;
    app.wait_until("its tab closed", LONG, |s| s.count("id:tab") == Ok(0))?;
    assert!(!vault.join("Dự án").exists());
    palette(&mut app, "thung rac", "Thùng rác…")?;
    app.wait_for_within("text:/^Dự án \\(/", LONG)?;
    app.press("text:Khôi phục")?;
    app.wait_for_within("text:Đo bộ nhập liệu", LONG)?;
    assert!(read("Dự án/Kế hoạch Corvi.md").contains("gõ tiếp"));
    Ok(())
}

/// A collection's row renames it, with the notes that embed it, and moves
/// it to the trash without its notes.
#[test]
fn a_collection_is_renamed_and_trashed() -> Result<(), String> {
    let vault = temp_vault(true);
    let views = corvi_core::views::load(&corvi_core::Vault::open(&vault).unwrap());
    let name = views[0].1.as_ref().unwrap().name.clone();
    fs::write(
        vault.join("Nhúng.md"),
        format!("# Nhúng\n\n![[view:{name}]]\n"),
    )
    .unwrap();
    let mut app = start(Some(&vault), true);
    let row = format!("label:{name} >> nth=0");
    app.wait_for_within(&row, LONG)?;
    app.press(&row)?;
    app.right_click(&row)?;
    app.press("role:menuitem >> text:Đổi tên…")?;
    app.wait_for_within("id:rename-field", LONG)?;
    app.clear("id:rename-field")?;
    app.type_text("id:rename-field", "Việc nhà\n")?;
    app.wait_for_within("label:Việc nhà", LONG)?;
    app.wait_for_gone(&format!("label:{name}"), LONG)?;
    file_has(&mut app, vault.join("Nhúng.md"), "![[view:Việc nhà]]")?;
    app.right_click("label:Việc nhà >> nth=0")?;
    app.press("role:menuitem >> text:Chuyển vào thùng rác")?;
    app.wait_for_gone("label:Việc nhà", LONG)?;
    assert!(vault.join("Projects/Kế hoạch Corvi.md").exists());
    palette(&mut app, "thung rac", "Thùng rác…")?;
    app.wait_for_within("text:Bộ sưu tập Việc nhà", LONG)?;
    app.press("text:Khôi phục")?;
    app.wait_for_within("label:Việc nhà", LONG)?;
    Ok(())
}
