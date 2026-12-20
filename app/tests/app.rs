//! The app on the real engine, headless: a sample vault in a temp folder,
//! opened as if it was the vault of the last run.

use std::{fs, path::PathBuf, time::Duration};

use nsh_core::platform::{Idiom, Os};
use nsh_engine::{EngineConfig, Points, Root, Size};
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
    let storage = vault.map(|v| {
        (
            "corvi.last-vault".to_owned(),
            v.to_string_lossy().into_owned(),
        )
    });
    Headless::start(EngineConfig {
        viewport: if wide {
            Size::new(Points(1280.0), Points(800.0))
        } else {
            Size::new(Points(390.0), Points(844.0))
        },
        storage: Some(MemoryStorage::new(storage)),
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
        ..EngineConfig::new(Root::of::<nsh_app_corvi::App>())
    })
    .unwrap()
}

const LONG: Duration = Duration::from_secs(10);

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
    app.wait_for_within("text:Đã lưu", LONG)?;
    // The debounce is 300 ms; wait for the write itself.
    app.wait_until("file written", LONG, |_| {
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
    app.type_text("text:/^Tìm…/", "do bo nhap")?;
    app.wait_for_within("text:Đo bộ nhập liệu", LONG)?;
    Ok(())
}

#[test]
fn today_and_capture_write_files() -> Result<(), String> {
    let vault = temp_vault(true);
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Chào mừng đến Corvi", LONG)?;
    app.press("label:Hôm nay")?;
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    app.wait_until("daily note", LONG, |_| {
        vault.join(format!("Daily/{today}.md")).exists()
    })?;
    app.wait_for_within(&format!("text:Daily/{today}.md"), LONG)?;

    app.press("label:Ghi nhanh")?;
    app.type_text("text:Ý tưởng, việc cần làm, đường link…", "Gọi lại cho Lan")?;
    app.press("text:Lưu vào Inbox")?;
    app.wait_until("inbox note", LONG, |_| {
        fs::read_dir(vault.join("Inbox")).is_ok_and(|d| {
            d.flatten()
                .any(|e| fs::read_to_string(e.path()).is_ok_and(|t| t.contains("Gọi lại cho Lan")))
        })
    })?;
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
    app.wait_for_within("text:Chuyển sang… ▾ >> nth=0", LONG)?;
    app.press("text:Chuyển sang… ▾ >> nth=0")?;
    app.press("text:done")?;
    app.wait_until("status written", LONG, |_| {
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
    app.press("label:Chuyển chế độ đọc")?;
    app.wait_for_gone("id:note-editor", LONG)?;
    app.press("label:Chuyển chế độ đọc")?;
    app.wait_for_within("text:/Dòng mới/", LONG)?;
    app.press("label:Yêu thích")?;
    app.wait_for_within("text:YÊU THÍCH", LONG)?;
    app.wait_until("favorites file", LONG, |_| {
        fs::read_to_string(vault.join(".notes/favorites.json"))
            .is_ok_and(|t| t.contains("Projects/Kế hoạch Corvi.md"))
    })?;
    app.wait_until("typed text saved", LONG, |_| {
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
    app.wait_for_within("text:Projects/Đo bộ nhập liệu.md", LONG)?;
    app.press("label:Đổi tên")?;
    app.clear("id:rename-field")?;
    app.type_text("id:rename-field", "Lưu trữ/Đo nhập liệu\n")?;
    app.wait_until("moved", LONG, |_| {
        vault.join("Lưu trữ/Đo nhập liệu.md").exists()
    })?;
    assert!(!vault.join("Projects/Đo bộ nhập liệu.md").exists());
    app.wait_until("link fixed", LONG, |_| {
        fs::read_to_string(vault.join("Projects/Kế hoạch Corvi.md"))
            .is_ok_and(|t| t.contains("[[Đo nhập liệu]]"))
    })?;
    Ok(())
}

fn palette(app: &mut Headless, query: &str, item: &str) -> Result<(), String> {
    app.press("label:Bảng lệnh")?;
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
    app.wait_for_within("text:Projects/Sao lưu và phục hồi.md", LONG)?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_within("text:Projects/Kế hoạch Corvi.md", LONG)?;
    palette(&mut app, "ghim", "Ghim / bỏ ghim tab")?;
    app.wait_for_within("label:Bỏ ghim tab", LONG)?;
    palette(&mut app, "dong tab", "Đóng tab")?;
    app.wait_for_within("text:Tab đang ghim: bỏ ghim trước khi đóng.", LONG)?;
    app.wait_for("label:Bỏ ghim tab")?;
    app.press("label:Bỏ ghim tab")?;
    app.wait_for_gone("label:Bỏ ghim tab", LONG)?;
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
    app.wait_until("copied", LONG, |_| {
        vault.join("attachments/sơ đồ.png").exists()
    })?;
    app.wait_until("linked", LONG, |_| {
        fs::read_to_string(vault.join("Projects/Kế hoạch Corvi.md"))
            .is_ok_and(|t| t.contains("![sơ đồ](<../attachments/sơ đồ.png>)"))
    })?;
    // The same name again gets a number, never overwrites.
    let url = nsh_core::platform::clipboard::file_url(&png.to_string_lossy());
    app.drop_files("id:note-editor", vec![url])?;
    app.wait_until("second copy", LONG, |_| {
        vault.join("attachments/sơ đồ 2.png").exists()
    })?;
    Ok(())
}
