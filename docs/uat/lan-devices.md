# UAT L05 · Thiết bị AI trên máy khác đọc Hub qua REST

Phép thử này nghiệm thu phần thiết bị thật của [cổng L05](../../PLAN.md#l05): tách hai người, hai thiết bị và hai project, và cho thấy một AI riêng được phép dùng được API mà không cần MCP. Phép thử gồm một phần của LAN05 và LAN06 ([PLAN 5.1](../../PLAN.md)). Nó cần **mạng LAN thật**:

- Hub chạy trên máy H.
- B1 và B2 là **hai máy Windows khác H** của người B. C dùng một máy khác, hoặc một tài khoản Windows riêng trên B2.
- Không được thay bằng nhiều thư mục `RAG_BRIDGE_HOME` trên cùng một máy.

`scripts/smoke-device.ps1 -Profile lab` kiểm cùng hành vi trên loopback của một máy. Kết quả đó **không** thay cho phép thử này.

Thiết kế liên quan: [ADR 0007](../adr/0007-device-pairing-and-ai-read.md) và [API chỉ đọc](../api/read-only.md). Ghi kết quả vào hàng cổng L05 trong [STATUS](../implementation/STATUS.md).

## 1. Chuẩn bị

| Việc | Ai làm | Ghi chú |
|---|---|---|
| Hub profile `lan` chạy trên H. B1, B2 và máy của C mở được trang Web của H. | Người vận hành H | Giống [UAT L04](lan-web.md) mục 1. Không hạ TLS, không bật truy cập ẩn danh. |
| Mỗi máy thiết bị tin chứng thư của H | Chủ máy, sau khi được phép | Dùng CA nội bộ có sẵn, hoặc `--ca-file` trỏ tới CA lab. Ghi rõ đã dùng cách nào. |
| Chép `rag-bridge.exe` cùng build với Hub vào B1, B2 và máy của C | Người điều phối | Không cài DB, model, agent hay bản sao tài liệu. |
| Tài khoản giả lập: `admin1` (P1), `admin2` (P2), `editora` (A, editor P1), `readerb` (B, reader P1), `readerc` (C, reader P2). P1 có tài liệu chứa `ALPHA731 … 24 giờ`. P2 có tài liệu chứa `BRAVO942`. | Người vận hành H | Không ghi mật khẩu, mã ghép hay token vào sổ hoặc ảnh chụp. |
| Ghi build: phiên bản Hub, SHA commit, profile | Người điều phối | Ghi mỗi lần chạy. |

## 2. Cách ghi bằng chứng

Mỗi bước ghi một dòng gồm:

- mã lần chạy, ví dụ `UAT-L05-<ngày>-01`;
- mã máy (H, B1, B2, C) và tài khoản theo vai trò;
- thời điểm có múi giờ;
- lệnh đã chạy và mã exit;
- kết quả rút gọn, `PASS` hoặc `FAIL`.

Ảnh chụp không được chứa mã ghép, token hay đường dẫn cá nhân.

## 3. Các bước

Lệnh ghép trên máy thiết bị (trang **Kết nối AI** hiện đúng lệnh này, không chứa mã):

```powershell
.\rag-bridge.exe pair --hub https://<H>:<port> --project <P1> --device-name <tên máy>
```

| Bước | LAN / task | Thao tác | Mong đợi |
|---|---|---|---|
| D1 | T01 | B mở trang **Kết nối AI** trên Web, chọn P1 và kênh nội bộ, bấm cấp mã. Trên B1, chạy lệnh ghép rồi gõ mã khi được hỏi. B kiểm tên máy và địa chỉ hiện trên trang, rồi bấm **Xác nhận**. | `rag-bridge` exit 0, in `"status":"paired"`. Trang hiện đúng tên máy B1. |
| D2 | T01 | Trong lúc lệnh ghép đang chờ, mở `Get-CimInstance Win32_Process -Filter "Name='rag-bridge.exe'"` và xem `CommandLine`. | Không có mã ghép trong command line hay URL. |
| D3 | T01 | Thử lần lượt: mã sai; mã quá 5 phút; mã đã dùng; xác nhận trên trang của project khác. | Cả bốn đều thất bại. Không có binding mới. |
| D4 | T02 | Trên B1: `Get-ChildItem $env:LOCALAPPDATA\RAGStudio\bridge -Recurse -File \| Select-String rgd_` | Không có dòng nào: token chỉ nằm trong blob DPAPI. |
| D5 | T03 | Trên B1: `status`, `search --query ALPHA731`, rồi `chunk` với `snapshot` và `chunk_id` của hit đầu. | Exit 0. Đúng project P1, cùng revision với trang Web của B. |
| D6 | Cổng | B ghép B2 cho P1. C ghép máy của C cho P2. Trên máy C: `search --query ALPHA731`, rồi `status --project <P1>`. | Máy C không nhận hit nào của P1. Lệnh thứ hai exit 4 vì không có binding P1. |
| D7 | LAN05 | A sửa thành `48 giờ` và công bố qua Web. Sau khi job `published`, chạy `search --query ALPHA731` trên B1 và B2. | Cả hai chỉ thấy `48 giờ`, cùng revision với Web. |
| D8 | T02 | Khởi động lại Hub trên H. Chạy `status` trên B1, B2 và máy C. | Cả ba exit 0, không phải ghép lại. |
| D9 | LAN06 | B thu hồi B1 trên trang **Kết nối AI**. Chạy `status` trên B1, B2 và máy C. | B1 exit 4 `credential_revoked`. B2 và C vẫn exit 0. |
| D10 | Cổng | Một AI riêng được người dùng cho phép, chạy trên B2, gọi `rag-bridge search` hoặc REST theo [API chỉ đọc](../api/read-only.md). | AI nhận đúng hit của P1, không cần MCP. Ghi tên AI và cách gọi. Chưa chọn được AI thì ghi `NOT_RUN`. |
| D11 | Cổng | Kiểm B1, B2 và máy C. | Chỉ có `rag-bridge.exe` và thư mục `RAGStudio\bridge`. Không có DB, model hay bản sao tài liệu. |

Không có bước nào yêu cầu mở token ở dạng rõ. Phần “credential thiết bị bị từ chối ghi, publish, quản trị, đổi project” được kiểm bằng test HTTP và `smoke-device.ps1`, vì `rag-bridge` không có lệnh ghi.

## 4. Kết quả

Cổng L05 chỉ `PASS` khi D1–D9 và D11 đều `PASS` trên máy thật, và D10 đã chạy hoặc người dùng ghi rõ quyết định bỏ qua. Ghi kết quả vào sổ, kèm mã lần chạy.
