# Corvi

Ghi chú Markdown local-first viết bằng Rust và Native Shell (NSH 0.9). Mỗi note là một
tệp `.md` trong thư mục của bạn; chỉ mục SQLite chỉ là cache, xóa đi sẽ được dựng lại.

Kế hoạch: [NSH-Notes-Plan.md](NSH-Notes-Plan.md) · Backlog và trạng thái: [NSH-Notes-Backlog.csv](NSH-Notes-Backlog.csv)
· Thiết kế và motion: [app/DESIGN.md](app/DESIGN.md)

## Cấu trúc

| Thư mục | Nội dung |
|---|---|
| `core/` | `corvi-core`: kho (ghi nguyên tử, kiểm tra revision, khóa một phiên ghi, thùng rác, lịch sử, nháp, backup có manifest), parser Markdown giữ nguyên byte, chỉ mục FTS5 bỏ dấu tiếng Việt, liên kết/backlink/tag/task/thuộc tính, views. Kèm CLI `corvi`. |
| `bench/` | `corvi-bench`: sinh kho cố định seed 42 (S/M/L, file dài), đo A (Rust thuần), kiểm tra manifest. Kết quả trong `bench-results/`. |
| `app/` | Ứng dụng NSH (Rust mode): sidebar, editor trực quan kiểu Notion (tệp vẫn là Markdown; ⌘⇧M chuyển sang Markdown nguồn), inspector, tìm kiếm, Today, Inbox, views bảng/Kanban/lịch, lớp `ui` riêng. |

Trong kho, Corvi chỉ dùng thêm thư mục `.notes/` (views, templates, trash, history, drafts,
favorites). Chỉ mục nằm trong thư mục cache của app, không nằm trong kho.

## Chạy

```bash
cargo test --workspace
```

```bash
nsh run
```

(chạy trong `app/`). Đóng gói macOS:

```bash
nsh package --target macos
```

CLI:

```bash
cargo run -p corvi-core --bin corvi -- search "<kho>" ke hoach
```

Bench (kho S, bản release):

```bash
cargo run -p corvi-bench --release -- gen S fixtures/S
```

```bash
cargo run -p corvi-bench --release -- run fixtures/S bench-results/A-S.json
```

Đo B/C trong app (headless) và app macOS thật:

```bash
cargo test -p nsh-app-corvi --release --test perf -- --ignored --nocapture --test-threads=1
```

```bash
python3 bench/real_mac.py S M
```

Đối chiếu một kho với bản sao/bản xuất của nó:

```bash
cargo run -p corvi-core --release --bin corvi -- compare <kho nguồn> <bản sao>
```

## Phím tắt (desktop)

| Phím | Lệnh |
|---|---|
| ⌘O / Ctrl+O | Mở nhanh (gõ không dấu được; Enter khi không khớp sẽ tạo note, “Thư mục/Tên” tạo trong thư mục) |
| ⌘P | Bảng lệnh (mọi lệnh, cùng mã với menu) |
| ⌘⇧F | Tìm toàn kho: từ, `"cụm từ"`, `-loại`, `OR`, `tag:`, `path:`, `title:` |
| ⌘F | Tìm và thay trong note |
| ⌘⇧D / ⌘⇧I | Note hôm nay / Ghi nhanh vào Inbox |
| ⌘[ / ⌘] | Lùi / tới |
| ⌘⇧E | Chế độ đọc ↔ sửa |
| ⌘⇧M | Soạn trực quan ↔ Markdown nguồn |
| ⌘W / ⌘⇧T | Đóng tab / mở lại tab vừa đóng |
| ⌘⇧V | Dán ảnh / tệp từ clipboard vào `attachments/` (kéo thả tệp vào note cũng được) |
| ⌘-click (chạm đúp trên mobile) | Mở `[[liên kết]]` |
| ⌘, | Cài đặt hiển thị |

## Kiểm chứng

Đã chạy trên máy tham chiếu (MacBook Pro M1, macOS); báo cáo đầy đủ ở [docs/M0-report.md](docs/M0-report.md):

- `corvi-core`: 28 test (ghi nguyên tử, xung đột, đổi tên + sửa link, trùng tên không đoán, YAML lỗi, BOM/CRLF,
  backup kèm `.obsidian`, đối chiếu bản sao, lập chỉ mục theo lô).
- App: 10 test headless trên engine NSH thật (thêm: ghim tab, kéo thả ảnh vào `attachments/` với tên trùng).
- Bench A (Rust thuần), B (NSH tối giản) và C (app đầy đủ, headless và app macOS thật) trong `bench-results/`.
- Build cả năm đích: macOS, Windows (build chéo), Linux arm64 GTK 4 (Docker, test đạt, app mở dưới Xvfb),
  iOS Simulator và Android emulator (mở, gõ, lưu, mở lại).

Chưa kiểm chứng (cần làm tiếp, xem cột trạng thái trong backlog):

- Android: nếu app bị kill khi IME còn đang ghép chữ ở editor trực quan, từ đó có thể mất (cần sửa ở nsh-base).
- Chạy trên Windows; mọi máy thật iOS/Android.
- Gõ tiếng Việt bằng bộ gõ thật (Telex/IME), VoiceOver/TalkBack, focus/clipboard thủ công, kéo thả trên AppKit thật.
- Motion và checklist hoàn thiện giao diện trên ảnh chụp sáng/tối của app đang chạy.
