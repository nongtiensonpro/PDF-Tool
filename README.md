# PDF Tool

Ứng dụng desktop Windows (Rust, Win32 gốc qua `native-windows-gui`) dùng để:
- Chọn một thư mục chứa PDF (hoặc kéo-thả thư mục vào cửa sổ).
- Đếm số trang của từng tệp PDF (có thể quét cả thư mục con), quét song song tối
  đa 4 luồng và tự bỏ qua tệp quá 30 giây để không bao giờ treo ứng dụng.
- Đọc metadata cục bộ của từng PDF: phiên bản, mã hoá, khổ trang (A4/Letter/…),
  số trang bị xoay và số **trang A4 quy đổi** để ước tính chi phí in.
- Xem chi tiết từng tệp, tổng số trang, số tệp, tệp lỗi và tổng dung lượng.
- Tìm kiếm, lọc chỉ tệp lỗi và sắp xếp mọi cột ngay trong bảng kết quả.
- So sánh hai lần quét liên tiếp để thấy tệp thêm/mất/đổi số trang.
- Phân cấp rõ thư mục gốc và các thư mục con bằng **tiêu đề nhóm thu gọn/mở
  rộng** ngay trong bảng kết quả: mỗi thư mục có một hàng tiêu đề riêng hiển
  thị tên thư mục, cấp (GỐC/CẤP n), số tệp, tổng số trang, trang A4 và dung
  lượng — không còn gộp chung vào từng dòng tệp. Nhấn vào dấu thu gọn của
  nhóm (hoặc nút **Thu gọn hết / Mở rộng hết**) để nhanh chóng nắm bắt từng
  thư mục có bao nhiêu trang.
- Xuất báo cáo HTML (dễ in), CSV hoặc JSON ngay trong thư mục đã quét. Báo cáo
  hiển thị nổi bật tên thư mục, đường dẫn đầy đủ và cây cấu trúc thư mục.
- Ghi nhớ thư mục gần nhất, kích thước cửa sổ và các tuỳ chọn giữa các lần mở.
- Chế độ dòng lệnh (`--scan`) để chạy tự động theo lịch hoặc từ script.
- **Đọc nội dung PDF hoàn toàn cục bộ** (không mạng, không OCR): trích văn bản
  qua bản đồ `ToUnicode` của từng font, metadata, từ khóa nổi bật và **tóm tắt
  trích xuất** cho biết tệp nói về gì. Chọn một tệp là thấy ngay trong hộp
  chi tiết dưới bảng — không cần mở thêm cửa sổ nào.

## Tải bản phát hành

Vào mục **Releases** của repo GitHub để tải ZIP portable mới nhất
(`PDF-Tool-vX.Y.Z-win64.zip`): giải nén và chạy `pdf-tool.exe`, không cần cài đặt.

Kiểm tra toàn vẹn file sau khi tải:

```powershell
certutil -hashfile PDF-Tool-v0.1.0-win64.zip SHA256
```

rồi đối chiếu với `SHA256SUMS.txt` đính kèm trong release.

## Yêu cầu

- Windows 10/11.
- Rust 1.88 trở lên (dự án đã được kiểm tra với Rust 1.98, target
  `x86_64-pc-windows-gnu`).
- Không cần cài thêm runtime; bản release là một tệp `.exe` độc lập (~2,5 MB),
  có biểu tượng riêng trên thanh tiêu đề và thanh tác vụ.
- Giao diện tối (dark theme) lấy cảm hứng từ Spotify: nền near-black `#121212`,
  chữ trắng, nút pill bo tròn — nút hành động chính màu xanh lá `#1ed760`.
  Từng cấp thư mục giữ một tông màu riêng trên nền tối để phân cấp cha–con
  ngay trong bóng tối. Tuỳ chọn **Chữ tương phản cao** chuyển chữ thành trắng
  tinh cho dễ đọc tối đa.
- Giao diện tự thích ứng với tỉ lệ hiển thị (DPI) của Windows, tự giãn bố cục khi
  thay đổi kích thước hoặc phóng to cửa sổ.

## Chạy

```powershell
cargo run --release
```

Hoặc dùng tệp đã build:

```text
target\release\pdf-tool.exe
```

Có thể truyền sẵn thư mục cần quét (tuỳ chọn):

```powershell
target\release\pdf-tool.exe "D:\Tài liệu"
```

Ứng dụng sẽ chọn sẵn thư mục đó; chỉ cần nhấn **Bắt đầu đếm**.

## Chế độ dòng lệnh (không mở cửa sổ)

```powershell
# Quét và xuất HTML (mặc định) vào chính thư mục đã quét
target\release\pdf-tool.exe --scan "D:\Tài liệu"

# Xuất thêm CSV và JSON cho script/tác vụ tự động
target\release\pdf-tool.exe --scan "D:\Tài liệu" --html --csv --json

# Chỉ quét thư mục gốc, ghi báo cáo ra nơi khác, không in tiến trình
target\release\pdf-tool.exe --scan "D:\Tài liệu" --no-recursive --json --out-dir "D:\Bao-cao" --quiet

# Xem trợ giúp
target\release\pdf-tool.exe --help
```

Mã thoát: `0` = thành công, `1` = lỗi tham số/thư mục/ghi báo cáo,
`2` = quét xong nhưng không có tệp PDF nào đếm được.

Báo cáo JSON (`bao-cao-pdf-tool_*_<thời gian>.json`) dùng khoá ASCII ổn định
(`pdf_count`, `total_pages`, `files[].pages`, …) để PowerShell/Python đọc trực
tiếp. Mọi hoạt động đều offline, không gọi mạng.

## Cách dùng

1. Chọn thư mục cần quét: gõ đường dẫn hoặc nhấn **Chọn…**, cũng có thể
   **kéo-thả thư mục** (hoặc một tệp PDF) vào cửa sổ — thư mục được chọn và
   quét ngay. Hộp thoại mở tại thư mục đã chọn gần nhất (nếu có); lần mở sau,
   ứng dụng tự chọn lại thư mục đã quét gần nhất.
2. Giữ tuỳ chọn **Bao gồm tất cả thư mục con** nếu muốn quét đệ quy.
3. Nhấn **Bắt đầu đếm** (hoặc nhấn **F5** để quét lại thư mục hiện tại). Có thể
   nhấn **Hủy** để dừng giữa chừng; kết quả đã quét vẫn được giữ lại và có thể
   xuất báo cáo. Mọi nút nằm gọn trên cùng một hàng với ô đường dẫn.
4. Nhấn **Xuất HTML** hoặc **Xuất CSV**. Tệp báo cáo được ghi vào chính thư mục
   vừa quét với tên dạng:

   ```text
   bao-cao-pdf-tool_<tên-thư-mục>_<YYYYMMDD_HHMMSS>.html
   bao-cao-pdf-tool_<tên-thư-mục>_<YYYYMMDD_HHMMSS>.csv
   ```

   Nếu không ghi được vào thư mục đã quét (đĩa chỉ đọc, thư mục bị bảo vệ…), báo
   cáo được lưu vào `%USERPROFILE%\Documents\PDF Tool` và hộp thoại sẽ thông báo
   đường dẫn dự phòng. Khi ô **Tự mở báo cáo HTML sau khi xuất** được chọn, báo
   cáo HTML sẽ mở trong trình duyệt mặc định sau khi xuất.
5. Nhấn **Mở thư mục** để mở thư mục đã quét trong File Explorer.
6. Trong bảng kết quả:
   - Mỗi thư mục có **tiêu đề nhóm riêng** (tên thư mục, cấp, số tệp/trang/A4)
     với nút thu gọn/mở rộng; nút **Thu gọn hết / Mở rộng hết** áp dụng cho
     tất cả.
   - Ô **tìm kiếm** lọc theo tên tệp/thư mục (gõ nhiều từ cách nhau bằng dấu
     cách để kết hợp).
   - Ô **Chỉ hiện tệp lỗi** chỉ giữ lại các hàng lỗi.
   - **Nháy vào tiêu đề cột** để sắp xếp tăng/giảm dần (nháy lại để đảo chiều,
     nháy vào STT để về thứ tự quét gốc).
   - Hai cột **Khổ trang** (A4, A4 ngang, Letter, … hoặc `W×H`, `Hỗn hợp`)
     và **A4** (số trang A4 quy đổi theo diện tích).
   - **Nháy đúp** hoặc **Enter** trên một hàng để mở tệp PDF bằng ứng dụng
     mặc định.
   - **Nháy chuột phải** để mở tệp, mở thư mục chứa tệp hoặc sao chép đường dẫn.
   - Ô **Chữ tương phản cao** chuyển toàn bộ chữ trong bảng sang trắng tinh trên
     nền tối (dễ đọc tối đa, vẫn phân biệt cấp thư mục bằng màu nền).
7. Nhấn **So sánh với lần trước…** sau lần quét thứ hai trở đi để xem tệp nào
   được thêm/mất/đổi số trang so với lần quét trước cùng thư mục. Lịch sử các
   lần quét được lưu tại `%APPDATA%\PDF Tool\history.jsonl` (tối đa 200 dòng).

## Thiết lập được lưu

Ứng dụng tự lưu vào `%APPDATA%\PDF Tool\settings.json` khi đóng cửa sổ:

- Thư mục đã chọn gần nhất.
- Trạng thái **Bao gồm tất cả thư mục con** và **Tự mở báo cáo HTML sau khi xuất**.
- Kích thước cửa sổ (không gồm trạng thái phóng to) và trạng thái phóng to.

Nếu tệp thiết lập bị hỏng hoặc bị xoá, ứng dụng tự dùng giá trị mặc định và không
báo lỗi. Không có dữ liệu nào được gửi ra khỏi máy.

## Phân cấp và màu sắc

Bảng kết quả nhóm các tệp theo thư mục: mỗi thư mục có một **tiêu đề nhóm
riêng** với **tên thư mục in hoa nổi bật**, theo sau là số trang, số tệp,
trang A4 và dung lượng (ví dụ `▣ TÀI-LIỆU — 8 trang · 5 tệp …`). Thư mục con
lồng nhau thụt lề dần (`└─▣ …`) nên nhìn là biết thư mục nào chứa thư mục nào —
không cần nhãn cấp, không chữ thừa.

Mỗi cấp có một màu nền riêng (xanh ngọc → vàng → xanh dương → tím), tệp lỗi
nền đỏ nhạt. Cột **Thư mục** chỉ còn một chấm màu `●` ăn theo màu hàng — không
còn dải chú thích nào vì màu sắc và ký hiệu nhóm đã tự giải thích.

Dòng trạng thái gom gọn tất cả con số trong một dòng duy nhất
(`Đã quét xong 23 tệp · 4 thư mục · 1.519 trang · 0 lỗi · 153,7 MB · 1206,9 A4`),
ngay dưới là chi tiết tệp đang chọn kèm hộp tóm tắt nội dung cuộn được. Nhấn
**Ẩn tổng quan ▲** để ẩn cả dải, dồn chỗ cho bảng kết quả; nhấn
**Hiện tổng quan ▼** để hiện lại.

Nhấn vào một hàng là thấy ngay trong dải phía trên: tên tệp, số trang, A4,
dung lượng cùng hộp tóm tắt — tệp nói về gì, từ khóa nổi bật và các câu trích
tiêu biểu — được trích ngầm dưới nền rồi lưu đệm, nên click qua lại giữa các
tệp gần như hiện ngay. Giữ `Ctrl` (hoặc `Shift`) để bôi đen nhiều tệp — panel
sẽ cộng dồn tổng số trang/A4/dung lượng của đúng vùng đang chọn. Chi tiết của
cả thư mục nằm ngay trên tiêu đề nhóm (tên in hoa + số trang/tệp/A4/dung
lượng).

Nhấn **Thu gọn hết / Mở rộng hết** để thu gọn mọi nhóm (chỉ còn tiêu đề nhóm
kèm tổng số trang của từng thư mục) khi cần nắm bắt nhanh, rồi mở rộng lại để
xem chi tiết.

## Nội dung báo cáo

- Tên thư mục và đường dẫn đầy đủ (phần đầu báo cáo HTML).
- Thời điểm quét, phạm vi quét (có/không đệ quy), trạng thái hoàn tất/hủy.
- Tổng số trang, **trang A4 quy đổi** (tổng diện tích các trang / diện tích A4),
  số tệp PDF, số tệp đếm thành công, số tệp lỗi, **số tệp mã hoá**, tổng dung
  lượng, số trang trung bình.
- Cây cấu trúc thư mục với số tệp và số trang của từng nhánh (di chuột vào
  chấm tròn để xem đó là thư mục nào).
- Các nhóm chi tiết theo thư mục: tiêu đề nhóm hiển thị **tên thư mục kèm
  tổng số trang/trang A4/dung lượng**, nhãn loại thư mục, màu riêng cho từng
  cấp; nhấn vào tiêu đề để thu gọn/mở rộng ngay trong trình duyệt.
- Bảng từng tệp: tên tệp, đường dẫn đầy đủ (kèm phiên bản PDF, cờ mã hoá 🔒 và
  số trang bị xoay), số trang, dung lượng, **khổ trang**, **trang A4 quy đổi**,
  thời điểm sửa đổi, trạng thái và thông báo lỗi.
- Các cảnh báo khi không đọc được thư mục con.

Báo cáo CSV gồm hai phần rõ ràng: bảng **TÓM TẮT THEO THƯ MỤC** (mỗi thư mục
một hàng với số tệp/trang/A4/dung lượng) đặt trước, sau đó là phần
**CHI TIẾT THEO THƯ MỤC** — mỗi thư mục có dòng tiêu đề riêng
(`THƯ MỤC GỐC:` / `THƯ MỤC CON · CẤP n:` kèm thống kê), tiếp theo là bảng cột
chi tiết của các tệp trong thư mục đó và một dòng tổng phụ, ngăn cách nhau
bằng dòng trống để dễ đọc trong Excel. Báo cáo JSON (`--json`) dùng khoá ASCII
ổn định để script đọc trực tiếp (xem `pdf-tool.exe --help`).

PDF được đọc cục bộ bằng thư viện Rust `pdf`; ứng dụng không tải tệp lên mạng
và không dùng OCR. Module `insight` trích văn bản và tóm tắt bằng thuật toán
trích xuất câu tiêu biểu (tần suất từ khóa + vị trí mở đầu), **không phải mô
hình ngôn ngữ** — câu tóm tắt luôn là câu gốc trong tài liệu.

Để xem nhanh thông tin một tệp/thư mục từ dòng lệnh (không mở GUI):

```powershell
cargo run --release --example insight -- "C:\path\to\file.pdf"
cargo run --release --example insight -- "C:\path\to\folder"
```

## Giới hạn

- PDF bị mã hoá, hỏng hoặc có cấu trúc bất thường có thể không đọc được số trang.
  Những tệp này vẫn xuất hiện trong danh sách và báo cáo với trạng thái lỗi.
- Mỗi tệp PDF có tối đa **30 giây** để đọc cấu trúc trang. Tệp vượt quá thời gian
  này được đánh dấu lỗi “Quá thời gian đọc PDF” và quá trình quét tiếp tục.
- Ứng dụng chỉ đếm tệp có phần mở rộng `.pdf` (không phân biệt hoa/thường).
- Liên kết tượng trưng (symlink) được bỏ qua để tránh vòng lặp thư mục.
- Ứng dụng chỉ đếm trang (không OCR, không đọc nội dung) và không dùng bất kỳ
  dịch vụ trực tuyến nào.
- Biểu tượng `.ico` được nhúng vào `.exe` nên hiển thị trên thanh tiêu đề và
  thanh tác vụ. Thông tin phiên bản trong Properties > Details của Explorer
  chưa có vì toolchain GNU hiện tại không kèm `windres` (có thể bổ sung khi
  build bằng MSVC/`embed-resource`).

## Kiểm thử

```powershell
cargo test
```

- Unit test trong `src/` kiểm tra quét đệ quy, quét song song, timeout/hủy, xử lý
  PDF hỏng, phân cấp thư mục, **metadata khổ trang/A4/mã hoá**, nội dung cây/nhóm
  trong HTML, CSV, **báo cáo JSON**, **lịch sử và so sánh hai lần quét**, tên tệp
  báo cáo duy nhất, thư mục dự phòng, đọc/ghi thiết lập, **lọc/tìm kiếm/sắp xếp**,
  **tương phản cao**, **crash log** và màu/nhãn trong giao diện.
- `src/cli.rs` có test riêng cho phân tích tham số và chạy quét headless.
- `tests/scan_report_flow.rs` kiểm tra luồng tích hợp quét → xuất báo cáo qua API
  công khai của thư viện.
- `scripts/e2e.ps1` (Windows PowerShell) chạy thử giao diện thật: quét, F5, tìm
  kiếm/lọc lỗi/sắp xếp cột, so sánh hai lần quét, xuất báo cáo, CLI `--json`,
  lưu/khôi phục thiết lập, kéo-thả, menu chuột phải và nháy đúp:

  ```powershell
  cargo build
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\e2e.ps1
  ```

  Script dùng thư mục tạm trong `%TEMP%`, tự sao lưu/khôi phục thiết lập hiện có
  và tạm di chuyển chuột vài giây để kiểm tra menu/nháy đúp.

## Gói portable và CI

```powershell
# Build release + đóng gói ZIP portable vào dist\
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1
```

Kết quả: `dist\PDF-Tool-v<version>-win64.zip` gồm `pdf-tool.exe`,
`assets\app.ico` và `README.md` — giải nén ở đâu cũng chạy được, không cần cài
đặt (thiết lập lưu ở `%APPDATA%\PDF Tool`, crash log ở
`%LOCALAPPDATA%\PDF Tool\crash.log` nếu chẳng may có lỗi nghiêm trọng).

Workflow `.github/workflows/ci.yml` chạy trên mỗi push/PR: `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings`, `cargo test`, build release và
đóng gói ZIP (tải lên dạng artifact).
