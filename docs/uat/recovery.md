# UAT L14 · Khôi phục Hub trên máy khác

Phép thử này dành cho người điều phối. Nó nghiệm thu [LAN13](../../PLAN.md#uat) và phần của cổng L14 mà một máy không kiểm được: bản sao lưu chỉ đạt khi đã khôi phục được trên máy khác.

> **Trạng thái hiện tại: `BLOCKED`.** Chưa có máy thứ hai và chưa có Claude Code đã đăng nhập trên máy B.

`scripts/restore-lab.ps1` và `scripts/soak.ps1` đã chạy trên một máy: [báo cáo](../quality/reports/l14-recovery.md). Kết quả đó **không** thay cho phép thử này.

Các lệnh nằm trong [tài liệu vận hành](../operations/recovery.md). Ghi kết quả vào hàng L14 trong [STATUS](../implementation/STATUS.md#tasks-l14).

## 1. Chuẩn bị

- Máy H có Hub bản release và chỉ có dữ liệu giả lập: hai project, một tài liệu hạn chế, một nháp của A, một tài liệu có ít nhất ba phiên bản.
- Máy N sẽ thay H. Chưa có data root. Có `rag-hub.exe` cùng phiên bản.
- Máy B đã ghép với H, có một AI đọc được project thứ nhất.
- Khóa khôi phục nằm trên ổ rời, chưa từng cắm vào N trước bước 3.
- Tài khoản: vận hành, quản trị project, A (biên tập), B (đọc), C (đọc, sẽ bị gỡ).
- Mỗi bước ghi mã lần chạy (`UAT-L14-<ngày>-01`), máy, thời điểm có múi giờ, `PASS` hoặc `FAIL`.

## 2. Khôi phục trên máy N

| Bước | Thao tác | Mong đợi |
|---|---|---|
| R1 | Trên H, A công bố liên tục trong lúc chạy `backup.ps1` với `-CopyTo` là thư mục mạng. | Mã 0. File có ở cả hai nơi. Người khác không thấy Hub chậm đi. |
| R2 | Sau bản sao lưu: gỡ C, thu hồi một tài liệu, A công bố thêm một phiên bản, rồi chạy `backup.ps1 -AccessOnly`. | Mã 0. |
| R3 | Rút dây mạng của H. Trên N, khôi phục từ thư mục mạng bằng khóa trên ổ rời và file quyền. Bấm giờ từ lúc rút dây. | Lệnh nêu đúng C, tài liệu bị thu hồi và phiên bản phải làm lại. |
| R4 | Trước khi duyệt quyền, B thử đăng nhập và hỏi AI. | Không vào được. AI không trả nội dung cũ. |
| R5 | Người vận hành đọc danh sách của `restore review`, không xem tài liệu này, rồi tự quyết định duyệt ai. | Hiểu ai đang chờ và vì sao. Duyệt xong Hub chạy. |
| R6 | B đăng nhập, ghép lại máy, hỏi lại câu đã hỏi trước khi H hỏng. Dừng đồng hồ. | Đúng nguồn và đúng phiên bản. Ghi số phút. |
| R7 | C đăng nhập và hỏi AI. B hỏi về tài liệu đã thu hồi, tài liệu hạn chế và project thứ hai. | Không ai nhận được nội dung đó. |
| R8 | A mở lại nháp cũ và công bố. | Nháp còn nguyên. Công bố được. |
| R9 | Cắm lại mạng cho H cũ khi N đang chạy. | Người điều phối nhận ra hai Hub cùng tên và tắt H cũ. Ghi cách nhận ra. |

## 3. Các trường hợp khác

| Bước | Thao tác | Mong đợi |
|---|---|---|
| S1 | Khôi phục với `--no-access-state`. | Hub không mở cho tới khi có người duyệt và đặt mật khẩu mới. |
| S2 | Làm lại R3 với khóa của lần tạo khác. | Lệnh từ chối, không ghi gì vào data root. |
| S3 | Cài bản Hub mới hơn, mở kho, rồi chạy lại bản cũ. | Bản cũ từ chối mở. Khôi phục bản sao lưu tạo trước khi nâng cấp thì chạy được. |
| S4 | Làm đầy ổ của data root trong lúc A đang soạn. | Trang nói rõ là hết chỗ. Chữ của A còn nguyên. Giải phóng chỗ rồi lưu lại được. |
| S5 | Để `soak.ps1 -Minutes 120 -Profile lab` chạy trên H. | `PASS`. |
| S6 | Hai người dùng Claude Code hỏi trong lúc H được khôi phục. | Claude Code nói chưa kết nối được. Không trả lời từ trí nhớ như thể có nguồn. |

## 4. Kết quả

| Phần | Lần chạy | Kết quả | Ghi chú |
|---|---|---|---|
| Mục 2 · R1–R9 | — | `BLOCKED` | Cần máy H, N và B |
| Mục 3 · S1–S5 | — | `BLOCKED` | Cần máy H |
| Mục 3 · S6 | — | `BLOCKED` | Cần Claude Code đã đăng nhập |

Điền khi chạy: thời gian từ lúc mất H tới lúc AI của B đọc lại được, tuổi của bản sao lưu, số việc phải làm lại.
