<p align="center">
  <img src="app/assets/corvi@2x.png" width="96" alt="Corvi">
</p>

<h1 align="center">Corvi</h1>

<p align="center">
  <strong>Nghĩ tự do. Viết tức thì. Ghi chú là của bạn.</strong>
</p>

<p align="center">
  Ứng dụng ghi chú local-first, nhanh và nhẹ,<br>
  viết bằng Rust và <a href="https://nsh.dev">NSH</a>.
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>Tiếng Việt</strong>
</p>

<p align="center">
  <img src="docs/preview.png" width="900" alt="Corvi">
</p>

Mỗi note là một tệp `.md` trong thư mục bạn chọn. Chỉ mục SQLite chỉ là cache: xóa đi thì Corvi tự dựng lại.

Giao diện của app có tiếng Việt và tiếng Anh.

## Tính năng

- Soạn thảo trực quan trên tệp Markdown thuần, chuyển sang Markdown nguồn bất cứ lúc nào
- Ảnh và video ngay trong note: dán, kéo thả hoặc gõ `/`; `![[tệp.png|300]]` đặt chiều rộng
- `[[Liên kết]]`, backlink, tag, việc cần làm và thuộc tính
- Tìm toàn văn, gõ không dấu vẫn ra
- Chia pane ngang hoặc dọc, mở note trong cửa sổ riêng: kéo tab qua lại giữa chúng; mở lại Corvi thì bố cục trở về như cũ
- Lưu các cách xem note: bảng, danh sách, Kanban, lịch và thư viện; gõ `/` để đặt Kanban, lịch hay bảng dữ liệu ngay trong note
- Ghi tệp nguyên tử, lịch sử phiên bản, thùng rác, bản nháp và sao lưu có kiểm tra
- Tự cập nhật: có bản mới là hiện nút
- Nhập từ CSV, HTML, Markdown, PDF và bản xuất Notion; xuất ra HTML và CSV

## Tải về

Tải bản mới nhất ở trang [Releases](https://github.com/MrGru/corvi/releases).

| Hệ điều hành | Tệp |
|---|---|
| Windows 10 1809 trở lên (64-bit) | `Corvi-<phiên bản>-windows-x64-setup.exe`, hoặc bản `.zip` chạy không cần cài |
| macOS 14 trở lên (chip Apple M) | `Corvi-<phiên bản>-macos-arm64.zip` |
| Linux x86_64 (Ubuntu 24.04 trở lên, hoặc glibc 2.39+ và GTK 4.14+) | `Corvi-<phiên bản>-linux-x64.deb`, hoặc bản `.tar.gz` |

Bản Android và iOS sẽ có sau.

Bản macOS được ký bằng Developer ID và đã qua Apple notarize: giải nén, chuyển Corvi vào Applications rồi mở.
Bản Windows chưa được ký nên SmartScreen có thể cảnh báo nhà phát hành không xác định. Chọn
**More info → Run anyway**.

Trên Debian và Ubuntu, `apt` cài luôn các thư viện Corvi cần:

```bash
sudo apt install ./Corvi-<phiên bản>-linux-x64.deb
```

### Cập nhật

Corvi kiểm tra bản mới khi mở app, khi bạn quay lại app, và mỗi giờ khi app đang mở. Khi có, một nút hiện ở cuối
thanh bên: bấm để tải, bấm lần nữa để khởi động lại vào bản mới (hoặc bản mới tự cài khi bạn thoát app). Bản `.deb`,
và bản nằm trong thư mục bạn không có quyền ghi, sẽ mở trang tải về.

## Tệp của bạn

Trong thư mục ghi chú, Corvi giữ dữ liệu riêng (view, mẫu, thùng rác, lịch sử, bản nháp, yêu thích) ở `.notes/` và
tệp dán hoặc kéo thả ở `attachments/`. Chỉ mục nằm trong thư mục cache của app, ngoài thư mục ghi chú.

## Phím tắt

Có thể đổi phím tắt trong app.

| macOS | Windows / Linux | Lệnh |
|---|---|---|
| `⌘N` | `Ctrl+N` | Note mới |
| `⌘O` | `Ctrl+O` | Mở nhanh (gõ không dấu được) |
| `⌘P` | `Ctrl+P` | Bảng lệnh |
| `⌘⇧F` | `Ctrl+Shift+F` | Tìm toàn kho: từ, `"cụm từ"`, `-loại`, `OR`, `tag:`, `path:`, `title:` |
| `⌘F` | `Ctrl+F` | Tìm và thay trong note |
| `⌘[` / `⌘]` | `Ctrl+[` / `Ctrl+]` | Lùi / tới |
| `⌘⇧H` | `Ctrl+Shift+H` | Trang chủ |
| `⌘⇧E` | `Ctrl+Shift+E` | Chế độ đọc ↔ sửa |
| `⌘⇧M` | `Ctrl+Shift+M` | Soạn trực quan ↔ Markdown nguồn |
| `⌘\` / `⌘⇧\` | `Ctrl+\` / `Ctrl+Shift+\` | Chia pane sang phải / xuống dưới |
| `⌘⌥\` | `Ctrl+Alt+\` | Sang pane kế tiếp |
| Kéo một tab | Kéo một tab | Dọc thanh tab: đổi chỗ. Vào mép pane: chia đôi. Vào giữa pane hoặc hàng tab: chuyển sang đó. Ra ngoài cửa sổ: thành cửa sổ riêng (`Esc` để trả về chỗ cũ) |
| `⌘W` / `⌘⇧T` | `Ctrl+W` / `Ctrl+Shift+T` | Đóng tab / mở lại tab vừa đóng |
| Bấm chuột giữa vào tab | Bấm chuột giữa vào tab | Đóng tab đó |
| `⌘V` | `Ctrl+V` | Dán; ảnh hoặc tệp được chép vào `attachments/` (`⌘⇧V` / `Ctrl+Shift+V` trong Markdown nguồn) |
| `⌘-click` | `Ctrl-click` | Mở `[[liên kết]]` |
| `⌘⇧S` / `⌘⇧B` | `Ctrl+Shift+S` / `Ctrl+Shift+B` | Ẩn/hiện thanh bên / bảng chi tiết |
| `⌘,` | `Ctrl+,` | Cài đặt hiển thị |

## Phát triển

| Thư mục | Nội dung |
|---|---|
| `core/` | `corvi-core`: kho, parser Markdown, chỉ mục, tìm kiếm và view, kèm lệnh `corvi` |
| `app/` | Ứng dụng NSH. Xem [app/README.md](app/README.md) và [app/DESIGN.md](app/DESIGN.md) |
| `bench/` | `corvi-bench`: kho thử cố định và các phép đo; kết quả ở `bench-results/` |

Cần có Rust và [NSH 0.12.0](https://nsh.dev/docs/installation). Build trên Linux cần thêm `clang libgtk-4-dev`; trên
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
phiên bản đó rồi đăng thành GitHub Release. Tag có hậu tố, ví dụ `v1.1.0-beta.1`, sẽ thành bản pre-release
và không được báo cho app đã cài.

Release còn kèm `latest.json` và mỗi hệ điều hành một gói (`-macos-aarch64.tar.gz`, `-windows-x86_64.zip`,
`-linux-x86_64.tar.gz`): app đã cài cập nhật từ đó, nên đừng xóa.

App macOS được ký và notarize bằng các secret sau của repo (Settings → Secrets and variables → Actions).
Thiếu secret thì bản phát hành dừng lại:

| Secret | Giá trị |
|---|---|
| `MACOS_CERTIFICATE` | Chứng chỉ *Developer ID Application* kèm private key, xuất ra `.p12`, mã hoá base64 |
| `MACOS_CERTIFICATE_PWD` | Mật khẩu đặt khi xuất `.p12` |
| `MACOS_NOTARY_API_KEY` | API key loại **team** của App Store Connect, `AuthKey_<Key ID>.p8`, mã hoá base64 |
| `MACOS_NOTARY_API_KEY_ID` | Key ID của key đó |
| `MACOS_NOTARY_API_ISSUER_ID` | Issuer ID hiện phía trên danh sách key |

```bash
git tag v1.0.1
```

```bash
git push origin v1.0.1
```
