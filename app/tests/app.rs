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
        // nsh.json's `schemes`, as the generated code sets them.
        ..EngineConfig::new(Root::of::<nsh_app_corvi::App>().url_schemes(["corvi"]))
    })
    .unwrap()
}

const LONG: Duration = Duration::from_secs(10);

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
    Err(format!("{} never matched: {}", path.display(), fs::read_to_string(path).unwrap_or_default()))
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

#[test]
fn inspector_edits_adds_and_removes_properties() -> Result<(), String> {
    let vault = temp_vault(true);
    let file = vault.join("Projects/Kế hoạch Corvi.md");
    let read = || fs::read_to_string(&file).unwrap_or_default();
    let mut app = start(Some(&vault), true);
    app.wait_for_within("text:Kế hoạch Corvi >> nth=0", LONG)?;
    app.press("text:Kế hoạch Corvi >> nth=0")?;
    app.wait_for_within("id:prop-status", LONG)?;
    app.clear("id:prop-status")?;
    app.type_text("id:prop-status", "done\n")?;
    app.wait_until("status written", LONG, |_| read().contains("status: done"))?;
    app.type_text("id:prop-new-key", "priority")?;
    app.type_text("id:prop-new-value", "2\n")?;
    app.wait_until("property added", LONG, |_| read().contains("priority: 2\n---"))?;
    // A number property refuses text and leaves the file alone.
    app.wait_for_within("id:prop-priority", LONG)?;
    app.clear("id:prop-priority")?;
    app.type_text("id:prop-priority", "cao\n")?;
    app.wait_for_within("text:/cần số/", LONG)?;
    app.wait_for_gone("text:cao", LONG)?;
    app.press("label:Xóa thuộc tính due")?;
    app.wait_until("property removed", LONG, |_| !read().contains("due:"))?;
    let text = read();
    assert!(text.contains("priority: 2") && text.contains("tags: [rust, nsh]"), "{text}");
    assert!(text.contains("# Kế hoạch Corvi\n\n- [ ] Đo bộ nhập liệu"), "body kept: {text}");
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
    app.wait_until("cell written", LONG, |_| read().contains("status: doing-blocked"))?;
    assert_eq!(read(), before.replace("status: doing", "status: doing-blocked"));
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
    app.wait_for_within("text:3 note", LONG)?;
    // A filter added in the UI narrows the rows and is saved in the view.
    app.press("text:+ Lọc")?;
    app.type_text("id:filter-key", "status")?;
    app.type_text("id:filter-value", "doing\n")?;
    app.wait_for_within("text:1 note", LONG)?;
    wait_file(&view_file, |t| t.contains("\"op\": \"is\"") && t.contains("\"value\": \"doing\""))?;
    // A new record gets what the filter asks for, so it shows in the view.
    app.press("text:+ Note mới")?;
    app.type_text("id:view-new-title", "Việc mới\n")?;
    app.wait_until("record created", LONG, |_| read("Projects/Việc mới.md").contains("status: doing"))?;
    app.press("text:Dự án · Bảng")?;
    app.wait_for_within("text:2 note", LONG)?;
    // Removing the filter brings every row back.
    app.press("label:Bỏ lọc status")?;
    app.wait_for_within("text:4 note", LONG)?;
    // Select every row and set one property on all of them.
    app.press("label:Chọn mọi hàng")?;
    app.wait_for_within("text:4 đã chọn", LONG)?;
    app.type_text("id:bulk-key", "priority")?;
    app.type_text("id:bulk-value", "2\n")?;
    app.wait_until("bulk written", LONG, |_| {
        ["Projects/Kế hoạch Corvi.md", "Projects/Đo bộ nhập liệu.md", "Projects/Sao lưu và phục hồi.md", "Projects/Việc mới.md"]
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
    app.wait_for_within("text:Thuộc tính", LONG)?;
    app.press("label:Thuộc tính")?;
    app.wait_for_within("text:due", LONG)?;
    app.press("text:Đổi tên… >> nth=0")?;
    app.wait_for_within("id:prop-rename", LONG)?;
    app.clear("id:prop-rename")?;
    app.type_text("id:prop-rename", "deadline\n")?;
    app.wait_for_within("text:/Sẽ đổi trong 3 note/", LONG)?;
    app.press("text:Xác nhận đổi tên")?;
    app.wait_until("renamed", LONG, |_| read("Projects/Đo bộ nhập liệu.md").contains("deadline: 2027-01-20"))?;
    assert_eq!(read("Projects/Đo bộ nhập liệu.md"), before.replace("due:", "deadline:"));
    app.wait_for_within("text:/Đã đổi “due” thành “deadline” trong 3 note/", LONG)?;
    app.press("text:Hoàn tác")?;
    app.wait_until("undone", LONG, |_| read("Projects/Đo bộ nhập liệu.md") == before)?;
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
    app.wait_for_within("text:Việc cần làm", LONG)?;
    app.press("label:Việc cần làm")?;
    app.wait_for_within("text:Gọi An", LONG)?;
    app.wait_for("text:Sau này")?;
    app.wait_for("text:⏫")?;
    app.press("id:tasks-Hôm nay")?;
    app.wait_for_gone("text:Sau này", LONG)?;
    app.wait_for("text:Gọi An")?;
    // Moving the reminder edits that line only.
    app.press(&format!("text:⏰ {today} 08:00"))?;
    app.press("text:Bỏ nhắc")?;
    app.wait_until("reminder cleared", LONG, |_| {
        fs::read_to_string(&note).is_ok_and(|t| t.contains(&format!("- [ ] Gọi An ⏫ 📅 {today}\n- [ ] Sau này")))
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
    app.wait_for_within("id:prop-status", LONG)?;
    app.wait_for("text:tạo lúc")?;
    app.wait_for("text:ĐỒ THỊ CỤC BỘ")?;
    // status is a select: the values other notes use are offered.
    app.press("label:Chọn giá trị đã dùng cho status")?;
    app.press("text:/^\\s*todo$/")?;
    app.wait_until("chosen", LONG, |_| read().contains("status: todo\n"))?;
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
    app.wait_until("dragged", LONG, |_| fs::read_to_string(&file).is_ok_and(|t| t.contains("status: doing")))?;
    assert_eq!(fs::read_to_string(&file).unwrap(), before.replace("status: todo", "status: doing"));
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
    app.wait_for_within("id:prop-status", LONG)?;
    // A link that writes waits for a yes.
    app.send_url_scheme("corvi://new?title=T%E1%BB%AB%20link&text=xin+ch%C3%A0o");
    app.wait_for_within("text:Cho phép liên kết corvi://?", LONG)?;
    assert!(!vault.join("Từ link.md").exists());
    app.press("text:Cho phép")?;
    app.wait_until("created", LONG, |_| {
        fs::read_to_string(vault.join("Từ link.md")).is_ok_and(|t| t.contains("# Từ link\n\nxin chào"))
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
