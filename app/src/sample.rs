//! The sample vault: a few linked notes, a project folder with its three
//! views, and templates. Written only into an empty or new folder.

use std::{fs, io, path::Path};

use corvi_core::{Vault, views};

const NOTES: &[(&str, &str)] = &[
    (
        "Chào mừng.md",
        "---\nnote_id: \"0b8f8a52-6c2e-4b8e-9a50-000000000001\"\ntags: [corvi]\n---\n# Chào mừng đến Corvi\n\nCorvi lưu mỗi ghi chú thành một tệp Markdown trong thư mục này. Không cần tài khoản, không cần mạng.\n\n## Bắt đầu\n- [ ] Mở [[Hôm nay]] bằng nút Hôm nay hoặc ⌘⇧D\n- [ ] Tìm nhanh một note bằng ⌘O, tìm toàn kho bằng ⌘⇧F\n- [ ] Xem [[Kế hoạch Corvi]] ở dạng bảng, Kanban và lịch\n- [x] Gõ thử tiếng Việt: Tôi đang ghi chú tiếng Việt\n\nLiên kết hai chiều: viết `[[Tên note]]`. Bảng bên phải liệt kê các note trỏ tới note này.\n\n#corvi #bắt-đầu\n",
    ),
    (
        "Ý tưởng/Liên kết ý tưởng.md",
        "# Liên kết ý tưởng\n\nMột ý tưởng tốt thường nối với [[Chào mừng|trang chào mừng]] và với [[Kế hoạch Corvi]].\n\n> Ghi chú là để quay lại, không phải để cất đi.\n\n#ý-tưởng\n",
    ),
    (
        "Projects/Kế hoạch Corvi.md",
        "---\nnote_id: \"0b8f8a52-6c2e-4b8e-9a50-000000000002\"\nstatus: doing\ndue: 2027-01-12\ntags: [rust, nsh]\n---\n# Kế hoạch Corvi\n\n- [ ] Đo bộ nhập liệu khi đang lập chỉ mục 📅 2027-01-08\n- [ ] Kiểm thử phục hồi sau sự cố\n- [x] Dựng lõi Rust\n\nXem thêm [[Đo bộ nhập liệu]].\n",
    ),
    (
        "Projects/Đo bộ nhập liệu.md",
        "---\nnote_id: \"0b8f8a52-6c2e-4b8e-9a50-000000000003\"\nstatus: todo\ndue: 2027-01-20\ntags: [bench]\n---\n# Đo bộ nhập liệu\n\n- [ ] Thử gõ Telex khi đang lập chỉ mục\n- [ ] So sánh A, B và C trên cùng trace\n",
    ),
    (
        "Projects/Sao lưu và phục hồi.md",
        "---\nnote_id: \"0b8f8a52-6c2e-4b8e-9a50-000000000004\"\nstatus: done\ndue: 2026-12-18\n---\n# Sao lưu và phục hồi\n\nSao lưu ra thư mục ngoài kho, kiểm tra lại từng tệp theo manifest.\n",
    ),
];

const TEMPLATES: &[(&str, &str)] = &[
    (
        "Daily.md",
        "# {{date}}\n\n## Việc cần làm\n- [ ] \n\n## Ghi chép\n\n",
    ),
    (
        "Project.md",
        "---\nstatus: todo\ndue: \n---\n# {{title}}\n\n## Mục tiêu\n\n## Việc cần làm\n- [ ] \n",
    ),
];

pub fn write(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let busy = fs::read_dir(root)?
        .flatten()
        .any(|e| !e.file_name().to_string_lossy().starts_with('.'));
    if busy {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "thư mục đã có nội dung; chọn một thư mục trống",
        ));
    }
    let vault = Vault::open(root)?;
    for (path, text) in NOTES {
        vault
            .save(path, text, None)
            .map_err(|e| io::Error::other(e.to_string()))?;
    }
    let templates = root.join(corvi_core::vault::META).join("templates");
    fs::create_dir_all(&templates)?;
    for (name, text) in TEMPLATES {
        fs::write(templates.join(name), text)?;
    }
    for (file, def) in views::starter_views() {
        views::save(&vault, file, &def)?;
    }
    Ok(())
}
