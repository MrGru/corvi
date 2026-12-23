# Corvi

[English](README.md) · **Tiếng Việt**

Ứng dụng ghi chú Markdown local-first, viết bằng Rust trên [Native Shell](https://nsh.dev) (NSH 0.9). Mỗi note là
một tệp `.md` trong thư mục bạn chọn. Chỉ mục SQLite chỉ là cache: xóa đi thì Corvi tự dựng lại.

Giao diện của app hiện là tiếng Việt.

## Tính năng

- Soạn thảo trực quan trên tệp Markdown thuần, chuyển sang Markdown nguồn bất cứ lúc nào
- `[[Liên kết]]`, backlink, tag, việc cần làm và thuộc tính
- Tìm toàn văn, gõ không dấu vẫn ra
- Lưu các cách xem note: bảng, danh sách, Kanban, lịch và thư viện
- Ghi tệp nguyên tử, lịch sử phiên bản, thùng rác, bản nháp và sao lưu có kiểm tra
- Nhập từ CSV, HTML, Markdown, PDF và bản xuất Notion; xuất ra HTML và CSV

## Tải về

Tải bản mới nhất ở trang [Releases](https://github.com/MrGru/corvi/releases).

| Hệ điều hành | Tệp |
|---|---|
| Windows 10 1809 trở lên (64-bit) | `Corvi-<phiên bản>-windows-x64-setup.exe`, hoặc bản `.zip` chạy không cần cài |
| macOS 14 trở lên (chip Apple M) | `Corvi-<phiên bản>-macos-arm64.zip` |
| Linux x86_64 (Ubuntu 24.04 trở lên, hoặc glibc 2.39+ và GTK 4.14+) | `Corvi-<phiên bản>-linux-x64.deb`, hoặc bản `.tar.gz` |

Bản Android và iOS sẽ có sau.

Các bản này chưa được ký bằng chứng chỉ nhà phát triển:

- **macOS** chặn lần mở đầu tiên. Chuyển Corvi vào Applications, mở thử một lần, rồi chọn **Open Anyway** (Vẫn mở)
  trong System Settings → Privacy & Security.
- **Windows** SmartScreen có thể cảnh báo nhà phát hành không xác định. Chọn **More info → Run anyway**.

Trên Debian và Ubuntu, `apt` cài luôn các thư viện Corvi cần:

```bash
sudo apt install ./Corvi-<phiên bản>-linux-x64.deb
```

## Tệp của bạn

Trong thư mục ghi chú, Corvi giữ dữ liệu riêng (view, mẫu, thùng rác, lịch sử, bản nháp, yêu thích) ở `.notes/` và
tệp dán hoặc kéo thả ở `attachments/`. Chỉ mục nằm trong thư mục cache của app, ngoài thư mục ghi chú.

## Phím tắt

Trên Windows và Linux dùng Ctrl thay cho ⌘. Có thể đổi phím tắt trong app.

| Phím | Lệnh |
|---|---|
| ⌘N | Note mới |
| ⌘O | Mở nhanh (gõ không dấu được) |
| ⌘P | Bảng lệnh |
| ⌘⇧F | Tìm toàn kho: từ, `"cụm từ"`, `-loại`, `OR`, `tag:`, `path:`, `title:` |
| ⌘F | Tìm và thay trong note |
| ⌘[ / ⌘] | Lùi / tới |
| ⌘⇧H | Trang chủ |
| ⌘⇧E | Chế độ đọc ↔ sửa |
| ⌘⇧M | Soạn trực quan ↔ Markdown nguồn |
| ⌘\ | Giữ note này ở pane bên |
| ⌘W / ⌘⇧T | Đóng tab / mở lại tab vừa đóng |
| ⌘⇧V | Dán ảnh hoặc tệp vào `attachments/` |
| ⌘-click | Mở `[[liên kết]]` |
| ⌘⇧S / ⌘⇧B | Ẩn/hiện thanh bên / bảng chi tiết |
| ⌘, | Cài đặt hiển thị |

## Phát triển

| Thư mục | Nội dung |
|---|---|
| `core/` | `corvi-core`: kho, parser Markdown, chỉ mục, tìm kiếm và view, kèm lệnh `corvi` |
| `app/` | Ứng dụng NSH. Xem [app/README.md](app/README.md) và [app/DESIGN.md](app/DESIGN.md) |
| `bench/` | `corvi-bench`: kho thử cố định và các phép đo; kết quả ở `bench-results/` |

Cần có Rust và [NSH 0.9.0](https://nsh.dev/docs/installation). Build trên Linux cần thêm `clang libgtk-4-dev`; trên
Windows cần Visual Studio C++ Build Tools.

Chạy test:

```bash
cargo test --workspace
```

Chạy app, trong thư mục `app/`:

```bash
nsh run
```

Đóng gói cho hệ điều hành đang dùng (`macos`, `windows` hoặc `linux`), cũng trong `app/`. Kết quả nằm ở `app/.nsh/out`:

```bash
nsh package --target macos
```

Dùng dòng lệnh trên một thư mục ghi chú (chạy không tham số để xem mọi lệnh):

```bash
cargo run -p corvi-core --bin corvi -- search "<thư mục>" ke hoach
```

Số đo hiệu năng và những gì đã thử trên từng nền tảng có trong [báo cáo M0](docs/M0-report.md).

## Phát hành

Đẩy một tag phiên bản. [GitHub Actions](.github/workflows/release.yml) build app Windows, macOS và Linux với đúng
phiên bản đó rồi đăng thành GitHub Release. Tag có hậu tố, ví dụ `v1.1.0-beta.1`, sẽ thành bản pre-release.

```bash
git tag v1.0.1
```

```bash
git push origin v1.0.1
```
