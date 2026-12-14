# PDF Tool

Ứng dụng desktop Windows (Rust, Win32 gốc qua `native-windows-gui`) dùng để:

- Chọn một thư mục chứa PDF (hoặc kéo-thả thư mục vào cửa sổ).
- Đếm số trang của từng tệp PDF (có thể quét cả thư mục con), quét song song tối
  đa 4 luồng và tự bỏ qua tệp quá 30 giây để không bao giờ treo ứng dụng.
- Xem chi tiết từng tệp, tổng số trang, số tệp, tệp lỗi và tổng dung lượng.
- Phân cấp rõ thư mục gốc và các thư mục con bằng nhãn **GỐC / CẤP 1 / CẤP 2…**,
  màu riêng cho từng cấp và màu riêng cho tệp lỗi.
- Xuất báo cáo HTML (dễ in) hoặc CSV ngay trong thư mục đã quét. Báo cáo hiển thị
  nổi bật tên thư mục, đường dẫn đầy đủ và cây cấu trúc thư mục.
- Ghi nhớ thư mục gần nhất, kích thước cửa sổ và các tuỳ chọn giữa các lần mở.

## Yêu cầu

- Windows 10/11.
- Rust 1.88 trở lên (dự án đã được kiểm tra với Rust 1.98, target
  `x86_64-pc-windows-gnu`).
- Không cần cài thêm runtime; bản release là một tệp `.exe` độc lập.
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

## Cách dùng

1. Nhấn **Chọn thư mục…** và chọn thư mục cần quét. Hộp thoại mở tại thư mục
   đã chọn gần nhất (nếu có). Nếu đã truyền thư mục ở dòng lệnh, bước này có thể
   bỏ qua. Lần mở sau, ứng dụng tự chọn lại thư mục đã quét gần nhất.
   Cũng có thể **kéo-thả thư mục** (hoặc một tệp PDF) vào cửa sổ: thư mục sẽ được
   chọn và quét ngay.
2. Giữ tuỳ chọn **Bao gồm tất cả thư mục con** nếu muốn quét đệ quy.
3. Nhấn **Bắt đầu đếm** (hoặc nhấn **F5** để quét lại thư mục hiện tại). Có thể
   nhấn **Hủy** để dừng giữa chừng; kết quả đã quét vẫn được giữ lại và có thể
   xuất báo cáo.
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
   - **Nháy đúp** một hàng để mở tệp PDF bằng ứng dụng mặc định.
   - **Nháy chuột phải** để mở tệp, mở thư mục chứa tệp hoặc sao chép đường dẫn.

## Thiết lập được lưu

Ứng dụng tự lưu vào `%APPDATA%\PDF Tool\settings.json` khi đóng cửa sổ:

- Thư mục đã chọn gần nhất.
- Trạng thái **Bao gồm tất cả thư mục con** và **Tự mở báo cáo HTML sau khi xuất**.
- Kích thước cửa sổ (không gồm trạng thái phóng to) và trạng thái phóng to.

Nếu tệp thiết lập bị hỏng hoặc bị xoá, ứng dụng tự dùng giá trị mặc định và không
báo lỗi. Không có dữ liệu nào được gửi ra khỏi máy.

## Phân cấp và màu sắc

Bảng kết quả có cột **Thư mục** hiển thị cấp của từng tệp, kèm chú thích màu ngay
phía trên bảng:

| Cấp | Nhãn | Màu hàng |
| --- | --- | --- |
| Thư mục được chọn | `GỐC` | Xanh ngọc |
| Thư mục con cấp 1 | `CẤP 1` | Vàng hổ phách |
| Thư mục con cấp 2 | `CẤP 2` | Xanh dương |
| Thư mục con cấp 3 trở lên | `CẤP 3+` | Tím |
| Tệp không đọc được | `LỖI` | Đỏ nhạt |

Tệp trong thư mục gốc luôn được xếp trước, sau đó đến từng thư mục con theo thứ
tự tên. Cột **Thư mục** thụt lề dần theo cấp để dễ nhìn ra thư mục cha – con.

## Nội dung báo cáo

- Tên thư mục và đường dẫn đầy đủ (phần đầu báo cáo HTML).
- Thời điểm quét, phạm vi quét (có/không đệ quy), trạng thái hoàn tất/hủy.
- Tổng số trang, số tệp PDF, số tệp đếm thành công, số tệp lỗi, tổng dung lượng,
  số trang trung bình.
- Cây cấu trúc thư mục với nhãn cấp, số tệp và số trang của từng nhánh.
- Các nhóm chi tiết theo thư mục: nhãn **THƯ MỤC GỐC** hoặc
  **THƯ MỤC CON · CẤP n**, màu riêng cho từng cấp, kèm số tệp/trang/dung lượng
  của nhóm.
- Bảng từng tệp: tên tệp, đường dẫn đầy đủ, số trang, dung lượng, thời điểm sửa
  đổi, trạng thái và thông báo lỗi.
- Các cảnh báo khi không đọc được thư mục con.

Báo cáo CSV có thêm các cột **Cấp thư mục**, **Loại thư mục** (Gốc/Con),
**Thư mục chứa tệp** và **Tên tệp** để lọc hoặc tổng hợp theo cấp.

PDF được đọc cục bộ bằng thư viện Rust `pdf`; ứng dụng không tải tệp lên mạng.

## Giới hạn

- PDF bị mã hoá, hỏng hoặc có cấu trúc bất thường có thể không đọc được số trang.
  Những tệp này vẫn xuất hiện trong danh sách và báo cáo với trạng thái lỗi.
- Mỗi tệp PDF có tối đa **30 giây** để đọc cấu trúc trang. Tệp vượt quá thời gian
  này được đánh dấu lỗi “Quá thời gian đọc PDF” và quá trình quét tiếp tục.
- Ứng dụng chỉ đếm tệp có phần mở rộng `.pdf` (không phân biệt hoa/thường).
- Liên kết tượng trưng (symlink) được bỏ qua để tránh vòng lặp thư mục.
- Ứng dụng chỉ đếm trang (không OCR, không đọc nội dung) và không dùng bất kỳ
  dịch vụ trực tuyến nào.

## Kiểm thử

```powershell
cargo test
```

- Unit test trong `src/` kiểm tra quét đệ quy, quét song song, timeout/hủy, xử lý
  PDF hỏng, phân cấp thư mục, nội dung cây/nhóm trong HTML, CSV, tên tệp báo cáo
  duy nhất, thư mục dự phòng, đọc/ghi thiết lập và màu/nhãn trong giao diện.
- `tests/scan_report_flow.rs` kiểm tra luồng tích hợp quét → xuất báo cáo qua API
  công khai của thư viện.
- `scripts/e2e.ps1` (Windows PowerShell) chạy thử giao diện thật: quét, F5, xuất
  báo cáo, lưu/khôi phục thiết lập, kéo-thả, menu chuột phải và nháy đúp:

  ```powershell
  cargo build
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\e2e.ps1
  ```

  Script dùng thư mục tạm trong `%TEMP%`, tự sao lưu/khôi phục thiết lập hiện có
  và tạm di chuyển chuột vài giây để kiểm tra menu/nháy đúp.
