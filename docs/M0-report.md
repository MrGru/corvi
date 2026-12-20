# Báo cáo M0 — Corvi trên NSH

Ngày 2026-12-20. Theo bước 5 của "M0 theo thứ tự thực hiện" trong `NSH-Notes-Plan.md`: dữ liệu máy, kết quả từng đích,
số đo, lỗi tái hiện, quyết định về bộ nhập, phần bị chặn và việc M1.

## Máy và công cụ

| | |
|---|---|
| Máy | MacBook Pro 17,1 · Apple M1 · 16 GiB · màn hình trong 60 Hz · cắm sạc |
| OS | macOS 27.2.1 |
| Công cụ | rustc 1.100.1 · nsh 0.9.0 (24aaed6) · Xcode, iOS 27.2 Simulator · Android NDK 27.1, emulator API 36 arm64 · cargo-xwin · Docker `rust:1-trixie` (Linux arm64, GTK 4) |
| Bản dựng | release; dữ liệu seed 42 (`corvi-bench gen`) |

Máy đang chạy song song phiên làm editor trực quan, nên một số lần đo có tải nền (load average lúc bắt đầu đo app thật: 12).
Số đo dùng để so sánh tương đối, chưa phải ngưỡng phát hành.

## Kết quả từng đích

"Gõ" trên mobile là gõ bằng bàn phím giả lập (chỉ ký tự ASCII); gõ tiếng Việt có dấu bằng Telex/IME thật vẫn là việc thủ công (cuối báo cáo).

| Đích | Build | Mở app | Gõ → lưu ra tệp | Mở lại offline | Ghi chú |
|---|---|---|---|---|---|
| macOS (AppKit) | ✓ `nsh package` | ✓ | ✓ (test + app thật) | ✓ | 10/10 test app, 28/28 test core |
| Linux arm64 (GTK 4) | ✓ Docker, 22 phút | ✓ dưới Xvfb, mở kho S | ✓ test headless | ✓ test headless | 10/10 test app, 28/28 test core trong container; chưa thử trên desktop Linux thật |
| Windows x86_64 (MSVC) | ✓ build chéo bằng cargo-xwin, `.exe` GUI 41 MB | — | — | — | Không có máy Windows; cần LLVM 22 (`llvm-lib`) trong PATH để build `ring` |
| iOS Simulator (iPhone 17, iOS 27.2) | ✓ `nsh package --target ios-simulator`, 29 phút | ✓ | ✓ đã đọc tệp trong container | ✓ | Trang chào thiếu lề hai bên (đã sửa, chưa build lại để xem) |
| Android arm64 (emulator API 36) | ✓ `nsh package --target android`, APK 16 MB (khóa debug) | ✓ hiện sau 1,6 s | ✓ sau bản sửa lỗi 1 (còn giới hạn ở nsh-base) | ✓ | AVD 6 GB đầy, phải dùng AVD 12 GB; gói không debuggable nên kiểm tra qua giao diện |

Máy thật iOS/Android chưa thử. Kết luận hiệu năng mobile phải chờ máy thật (theo kế hoạch).

## Lỗi tái hiện

1. **Android, editor trực quan mất chữ đang ghép** — đã sửa phần làm được ở tầng app, đã kiểm chứng.
   Gõ `Zeta`, phím cách, `77`, phím cách, chờ 6 s rồi `am force-stop`: lúc đầu tệp chỉ còn "Zeta 7" (gõ liền "Go tren Android 2026"
   chỉ lưu được "Go tren An"). Nguyên nhân (theo phiên editor trực quan): `RichEditor` của nsh-base 0.9.0 giữ chữ IME đang ghép
   ngoài tài liệu cho tới khi IME chốt, nên `store.edited` không nhận được. Bản vá: khi app vào nền mà còn chữ đang ghép thì blur
   để IME chốt, rồi lưu. Kiểm chứng trên APK mới: Home rồi kill lưu đủ "Kappa 55"; kill thẳng ở foreground sau 6 s cũng lưu đủ
   "Sigma 33" (GBoard đã tự chốt). **Giới hạn còn lại:** nếu app bị kill khi vẫn ở foreground và IME chưa chốt từ đang ghép thì
   từ đó vẫn mất, vì `RichEditor` không cho đọc hay ép chốt composition. Phải sửa ở nsh-base; chế độ Markdown nguồn không bị.
2. **Lưu kẹt vĩnh viễn nếu gõ đúng lúc đang lưu** — đã sửa, đã kiểm chứng. Lúc đầu tài liệu 1 MB ở chế độ trực quan không được lưu.
   Nguyên nhân ở `Store::edited`: mỗi phím gọi `save_timer.cancel()`, mà chính task đó đang chạy `save_now`. Hủy giữa `await` làm
   `saving` kẹt ở true, nên cả phiên không lưu nữa. Lỗi có cả ở chế độ nguồn, chỉ hiếm hơn. Bản vá: task bỏ handle của chính nó trước
   khi lưu. Test hồi quy `app/tests/big_note.rs` đạt, và `measure_c` giờ lưu được 1 MB ở cả hai editor.
3. **Trang chào trên iPhone dính sát mép trái**: `.p_8().p_safe_area()` trên cùng một view thì lệnh sau đè lệnh trước.
   Đã sửa (`app/src/pages.rs`: lề an toàn ở view ngoài, `p_8` ở view trong); chưa build lại iOS để xem.
4. **Windows build chéo**: `ring` cần `llvm-lib`. Cách chạy: `PATH=/opt/homebrew/opt/llvm@22/bin:$PATH cargo xwin build --release --target x86_64-pc-windows-msvc -p nsh-app-corvi`.

## Số đo

Đầy đủ trong `bench-results/`: `A-S-mac-m1.json`, `A-M-mac-m1.json`, `B-mac-m1.json`, `C-mac-m1.json`, `C-real-mac-m1.json`.

### A — Rust thuần (corvi-core, không UI)

| | S (1 000 note) | M |
|---|---|---|
| Lập chỉ mục lạnh | 205 ms | 2 398 ms |
| Mở lại chỉ mục p95 | 4,5 ms | 36,5 ms |
| Cập nhật một note p95 | 5,2 ms | 10,5 ms |
| Mở note 8 KiB p95 | 0,13 ms | 0,15 ms |
| Lưu 100 KB p95 | 21,2 ms | 22,3 ms |
| Tìm (câu có đáp án) p95 / tìm rộng p95 | 0,19 / 32,7 ms | 0,22 / 33,1 ms |
| Chèn ký tự + parse p95: 10 KB / 100 KB / 1 MB | 0,06 / 0,53 / 3,34 ms | 0,07 / 0,60 / 3,38 ms |
| RSS | 19 MiB | 36 MiB |

### B — NSH tối giản (headless, proxy)

Headless chạy khung 60 Hz thật nhưng không có layout/vẽ/trình bày native, nên đây là số proxy, không phải độ trễ màn hình.

| | p50 | p95 | p99 |
|---|---|---|---|
| Gõ phím, tài liệu 10 KB | 1,2 ms | 2,2 ms | 6,9 ms |
| Gõ phím, 100 KB | 1,2 ms | 2,1 ms | 2,9 ms |
| Gõ phím, 1 MB | 1,9 ms | 2,8 ms | 4,2 ms |

Mở tài liệu: 10 KB 70,7 ms · 100 KB 8,6 ms · 1 MB 31,2 ms (một lần mỗi cỡ; lần đầu gồm khởi động engine).
Cuộn list ảo (dòng cao 52/28) 1k/10k/100k dòng × 600 khung: khung p50 khoảng 10 ms, 3/20 mẫu quá 16,7 ms,
**0 view được tạo khi cuộn ở mọi quy mô** (đạt NT-006). RSS cuối tiến trình đo 119 MiB.

Lần đo B đầu tiên chạy lúc máy đang build song song (load average 99) và cho p95 29–64 ms; số trên là lần đo lại khi máy rảnh
(load 1,4). Mỗi lần gõ có một hai phím khoảng 100 ms (max) ở mọi cỡ, nên đó là chi phí định kỳ của engine, không do cỡ tài liệu.

### C — App đầy đủ

Headless, bản release, editor Markdown nguồn (bộ nhập chuẩn của NSH); tài liệu dài đo thêm bằng editor trực quan. Các số "lưu" và "tìm" gồm cả debounce của app
(lưu 300 ms, tìm 120 ms).

| | S (1 000 note) | M (10 000 note) |
|---|---|---|
| Mở kho lần đầu (xóa chỉ mục): danh sách hiện / chỉ mục xong | 3,4 ms / 474 ms | 5,9 ms / 4 569 ms |
| Gõ phím trong lúc lập chỉ mục, p50 / p95 | 1,3 / 1,7 ms | 0,6 / 0,8 ms |
| Khởi động ấm tới editor, p50 / p95 (10 lần) | 33 / 33 ms | 176 / 179 ms |
| Tìm toàn kho: phím cuối tới kết quả đúng, p50 / p95 (20 truy vấn manifest) | 129 / 132 ms | 132 / 133 ms |
| Cuộn cây note 300 khung: khung p50 / p95, số khung quá 16,7 ms | 15,2 / 21,9 ms, 2 | 7,6 / 22,5 ms, 2 |
| View được tạo khi cuộn | 0 | 5 |

| Tài liệu dài | 10 KB | 100 KB | 1 MB |
|---|---|---|---|
| Gõ phím p50 / p95 / p99, Markdown nguồn (200 phím) | 1,0 / 2,2 / 2,7 ms | 1,2 / 2,2 / 3,4 ms | 1,7 / 3,8 / 102 ms |
| Gõ phím p50 / p95 / p99, editor trực quan | 0,4 / 0,6 / 25 ms | 1,5 / 2,8 / 27 ms | 11,7 / 14,7 / 59 ms |
| Phím cuối tới chữ nằm trên đĩa p50 / p95, Markdown nguồn | 341 / 354 ms | 349 / 363 ms | 413 / 427 ms |
| Như trên, editor trực quan | 323 / 339 ms | 341 / 355 ms | 418 / 423 ms |

Mở note 8 KiB qua Mở nhanh chỉ đo được một lần (34 ms): từ lần thứ hai, bộ điều khiển headless không bấm được dòng kết quả,
nên cần làm lại phần tự động này. RSS cuối tiến trình đo khoảng 190 MiB, nhưng đó là cả tiến trình test đã mở nhiều app liên tiếp,
không phải RSS của một app.

App macOS thật (AppKit), đo từ ngoài tiến trình bằng `bench/real_mac.py`: thời gian từ lúc khởi chạy tới log "note shown"
(note đầu tiên đã nạp vào editor, chưa phải khung hình đầu được trình bày); CPU và RSS từ `ps`, mỗi giây một mẫu, 60 s nghỉ.

| | S | M |
|---|---|---|
| Khởi động tới note, p50 / p95 (10 lần ấm) | 271 / 289 ms | 425 / 479 ms |
| CPU khi nghỉ, trung bình / đỉnh (% một nhân) | 0,15 / 3,6 % | 0,37 / 6,3 % |
| RSS nghỉ, trung bình / tăng trong 60 s | 164 MiB / +0,1 MiB | 165 MiB / +1,5 MiB |

### Đọc số

- Chi phí văn bản (A) nhỏ: chèn + parse 1 MB p95 3,4 ms. Chưa cần rope hay piece table.
- Gõ ở B và C gần như không tăng theo cỡ tài liệu (p95 2,1 → 2,8 ms từ 100 KB lên 1 MB), nên chưa thấy chi phí sao chép
  toàn bộ chuỗi mỗi phím. Đây vẫn là số headless; cần đo lại với khung hình thật (`nsh run --fps`) trước khi kết luận.
- Trong app đầy đủ (C) với Markdown nguồn, gõ phím p95 dưới 4 ms ở cả ba cỡ; chỉ p99 của 1 MB lên khoảng 100 ms (khoảng 2 phím trên 200, nhiều khả năng
  trùng lúc lưu hoặc cập nhật inspector). Lưu 1 MB mất khoảng 110 ms sau debounce, 10 KB khoảng 40 ms.
- Editor trực quan tốn khoảng 12 ms mỗi phím ở tài liệu 1 MB (chuyển cả tài liệu sang Markdown mỗi lần đổi), sát ngân sách
  16,7 ms của một khung. Tài liệu lớn cần chỉ chuyển phần đổi, hoặc tự mở bằng Markdown nguồn.
- Lập chỉ mục M lần đầu mất 4,6 s nhưng danh sách hiện ngay và gõ không bị chậm trong lúc đó (NT-009).
- RSS app thật 164 MiB cho cả S và M: phần lớn là backend AppKit/GPU và engine, không phải dữ liệu kho. Bộ nhớ không tăng khi nghỉ.

## Quyết định về bộ nhập liệu

**Giữ bộ nhập chuẩn của NSH, chưa làm adapter native.** Lý do: chi phí xử lý văn bản không tăng theo cỡ tài liệu tới mức thành
điểm nghẽn, gõ ở B không tăng tuyến tính theo cỡ, và trên macOS/iOS/Linux không thấy sai chữ.
Điều kiện xem lại: nsh-base có cho chốt composition của `RichEditor` không (lỗi 1); kết quả Telex/IME thật; độ trễ khung hình thật.
Nếu lỗi nằm trong NSH, giữ ca tái hiện nhỏ độc lập và thử adapter riêng cho Android.

## Đã làm thêm trong đợt này (M2/M3 còn dở)

- NT-048 ghim tab: 📌 trên thanh tab và lệnh "Ghim / bỏ ghim tab"; tab ghim đứng đầu, không đóng bằng ⌘W, lưu theo kho.
- NT-029 kéo thả và dán: thả tệp/ảnh/link vào note → chép vào `attachments/`, tên trùng thành "tên 2.ext"; ⌘⇧V dán ảnh/tệp từ clipboard.
- NT-103 đối chiếu: `vault::compare` và `corvi compare <nguồn> <bản sao>` (mã thoát 1 khi lệch); sao lưu nay gồm `.obsidian/` và `favorites.json`.
- NT-009 hàng đợi nền: lập chỉ mục theo lô 500 (`Index::sync_some`), nhả engine giữa các lô, gộp yêu cầu chồng nhau.

## Bị chặn hoặc chưa làm được trên máy này

- Chạy app trên Windows (không có máy); máy thật iOS/Android; desktop Linux thật.
- Gõ tiếng Việt có dấu trên simulator/emulator (công cụ chỉ gõ được ASCII); pin và bộ nhớ khi có áp lực trên mobile.
- Khung hình trình bày thật và I/O (NT-003): cần `nsh run --release --fps` có người nhìn, hoặc Instruments.
- Kéo thả trên AppKit thật: chỉ kiểm bằng headless; `NSTextView` có thể tự nhận tệp thả trước handler của app.
- Dán ảnh bằng ⌘V ngay trong editor: editor chưa có hook, nên dùng lệnh riêng ⌘⇧V.
- Linux: tên tệp NFD từ hệ khác so với đường dẫn NFC trong sao lưu/đối chiếu chưa thử trên ổ phân biệt chuẩn hóa.

## Danh sách thủ công cho bạn

Mỗi mục ghi kết quả vào cột trạng thái của backlog.

- [ ] **Telex/VNI thật** (NT-005): trên macOS, gõ "Tiếng Việt có dấu, ươ ưở, Nguyễn" bằng bộ gõ hệ thống, cả khi đang lập chỉ mục kho M;
      thêm emoji 👍🏽 và ký tự tổ hợp; con trỏ không nhảy, tệp lưu đúng. Lặp lại trên iOS và Android máy thật.
- [ ] **VoiceOver/TalkBack** (NT-008): đi hết danh sách, mở note, đổi chế độ đọc, bảng lệnh chỉ bằng trình đọc màn hình.
- [ ] **Focus và clipboard** (NT-007): đóng/mở cửa sổ và tab 100 lượt, ⌘C/⌘V/⌘X giữa Corvi và app khác, không mất phím.
- [ ] **Kéo thả thật** (NT-029): kéo ảnh từ Finder vào note trên macOS; nếu editor tự chèn đường dẫn thay vì chép vào `attachments/`, ghi lại.
- [ ] **Android lỗi 1 trên máy thật**: gõ tiếng Việt bằng GBoard/Laban Key ở chế độ trực quan, vuốt app khỏi đa nhiệm, mở lại, xác nhận đủ chữ.
- [ ] **Dùng thử 7 ngày trên Mac** (M3): dùng Corvi trên một kho phụ (không phải ghi chú chính), ghi lỗi gặp phải; chỉ chuyển ghi chú chính khi phục hồi độc lập thành công.

## Việc M1 tiếp theo

1. Đề xuất sửa ở nsh-base: cho app đọc hoặc ép chốt composition của `RichEditor` (giới hạn còn lại của lỗi 1), kèm ca tái hiện nhỏ.
   Giảm chi phí mỗi phím của editor trực quan ở tài liệu lớn.
2. Build lại iOS để xem trang chào đã có lề; chạy checklist hoàn thiện giao diện sáng/tối trên ảnh chụp từng đích.
3. Đo khung hình thật trên macOS (`nsh run --release --fps`) cho gõ 1 MB và cuộn 100k dòng; so với proxy B.
4. Tìm nguyên nhân RSS 164 MiB của app thật (đo app rỗng cùng backend) trước khi đặt ngưỡng bộ nhớ.
5. Sửa phần tự động mở note qua Mở nhanh trong `app/tests/perf.rs` để có số mở 8 KiB của C.
6. Chạy trên Windows thật và desktop Linux thật; đo S trên từng đích, lưu JSON riêng theo thiết bị.
