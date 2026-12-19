# UAT L04 · Hai máy cùng đọc và sửa qua Web

Phép thử này nghiệm thu [L04-T04](../../PLAN.md#l04), gồm phần Web của LAN01–LAN04 và LAN06 ([PLAN 5.1](../../PLAN.md)). Nó cần **mạng LAN thật**:

- Hub chạy trên máy H. A có thể dùng chính máy H.
- B dùng **một máy khác**, chỉ có trình duyệt.
- Không được thay bằng hai tab trên cùng một máy hoặc hai trình duyệt trỏ `localhost`.

`scripts/smoke-web.ps1 -Profile lab` kiểm cùng hành vi trên loopback của một máy. Kết quả đó **không** thay cho phép thử này.

Thiết kế liên quan: [ADR 0006](../adr/0006-web-library-and-sync.md). Kết quả ghi vào hàng L04-T04 trong [STATUS](../implementation/STATUS.md#tasks-l04).

## 1. Chuẩn bị

| Việc | Ai làm | Ghi chú |
|---|---|---|
| Cài và chạy Hub profile `lan` trên H theo [runbook](../runbooks/hub-service.md) | Người vận hành H | Hub dùng chứng thư cho tên máy H trong LAN. Không hạ TLS, không bật truy cập ẩn danh. |
| Mở cổng Hub trên tường lửa của H, chỉ cho subnet lab | Chủ máy H, sau khi được phép | Script của dự án không tự mở tường lửa. |
| B tin chứng thư của H (CA nội bộ có sẵn, hoặc CA lab cài vào kho của người dùng B) | Chủ máy B, sau khi được phép | Ghi rõ đã dùng cách nào. Không dùng `--ignore-certificate-errors`. |
| Tạo tài khoản: `admin1` (quản trị P1), `editora` (A), `editore` (E), `readerb` (B), `outsider` (C, không thuộc P1) | Người vận hành H | Chỉ dùng dữ liệu giả lập. Không ghi mật khẩu vào sổ hay ảnh chụp. |
| Tạo project P1 và, nếu có thể, project P2 để đối chứng | `admin1` | Thêm A, E làm editor và B làm reader của P1. |
| Ghi build: phiên bản ở thẻ Hub, SHA commit, profile | Người điều phối | Ghi mỗi lần chạy. |

Trên B: **không** cài Hub, cơ sở dữ liệu, model, agent hay bản sao tài liệu. Kiểm lại ở cuối buổi.

## 2. Cách ghi bằng chứng

Mỗi bước ghi một dòng:

- mã lần chạy, ví dụ `UAT-L04-<ngày>-01`;
- máy (H/A/B/C) và tài khoản theo vai trò;
- thời điểm có múi giờ;
- revision 8 ký tự đầu trong cột “Revision”;
- `request_id` khi có lỗi (trong thân phản hồi JSON);
- kết quả `PASS`, `FAIL` hoặc `BLOCKED`.

Ảnh chụp phải che dữ liệu nhạy cảm. Không chụp hoặc ghi cookie, token, mật khẩu hay khóa chống lặp.

Khi cần xem request, dùng DevTools của trình duyệt (F12 → Network). Chỉ ghi mã trạng thái, `request_id` và các trường đã nêu.

## 3. Các bước

Tài liệu mẫu `nghiep-vu/doi-soat.md`:

```markdown
# Đối soát

## Nội bộ
ALPHA731 được xử lý sau 24 giờ.
```

| Bước | Ca | Thao tác | Kỳ vọng |
|---|---|---|---|
| U1 | LAN01 | A tạo tài liệu mẫu và bấm **Công bố**. B đăng nhập từ máy B và gõ `ALPHA731` vào ô **Tìm trong nội dung thư viện**. | B thấy tài liệu với revision, tác giả và trạng thái “Đã công bố”. Đoạn khớp chỉ dòng 4, bấm vào thì mở đúng dòng 4 có đánh dấu. B không có nút **Sửa** hay **Tạo tài liệu**. |
| U2 | LAN02 | B bấm **Xem** để mở tài liệu và để nguyên tab. A bấm **Sửa**, đổi thành `48 giờ` rồi bấm **Lưu nháp**. Chờ ít nhất 10 giây. | Tab của B vẫn hiện 24 giờ và revision cũ, vì nháp chưa phải bản công bố. |
| U3 | LAN02 | A bấm **Công bố** và ghi thời điểm trạng thái chuyển sang “Đã công bố”. Ghi thêm `updated_at` của job: DevTools → phản hồi `GET …/jobs/<id>`. Người ở B ghi thời điểm tab đổi sang 48 giờ, không bấm tải lại trang. | Tab B đổi sang 48 giờ và revision mới trong **≤ 5 giây** sau `updated_at`. B tìm lại thì thấy 48 giờ. Tài liệu ở P2 (nếu có) không đổi. |
| U4 | LAN03 | A và E cùng bấm **Sửa** trên cùng revision. E đổi thành `60 giờ` và công bố trước. A đổi thành `72 giờ` rồi bấm **Công bố**. | A thấy “Xung đột”, bảng so sánh có cả 60 giờ và 72 giờ. A bấm **Tạo nháp mới từ bản mới nhất**, xem lại rồi **Công bố**. Hub phục vụ 72 giờ của A, B thấy bản này trong ≤ 5 giây. Không mất nội dung nào. |
| U5 | LAN03 | A sửa tiếp. Ngay sau khi bấm **Công bố**, ngắt mạng của A khoảng 5 giây rồi nối lại. Nếu trang báo mất kết nối, bấm **Công bố** lần nữa. | Nội dung đang soạn vẫn còn. Lần gửi lại dùng cùng khóa. Trong DevTools, phản hồi publish lần sau có `"replayed": true` nếu lần đầu đã tới Hub. Chỉ có một revision mới. |
| U6 | LAN03 | B mở DevTools → Console và gọi `fetch` POST tới `/api/v1/projects/<P1>/documents/<id>/drafts`, kèm header `X-CSRF-Token` lấy từ cookie `__Host-rag_csrf`. | Hub trả 403. B không sửa được, kể cả qua API. |
| U7 | LAN04 | C (`outsider`) đăng nhập trên máy B hoặc máy C. Mở `https://<H>/api/v1/projects/<P1>/documents` và `…/documents/<id>` trên thanh địa chỉ. | C không thấy P1 trong danh sách. Hai URL trả cùng một lỗi 404 với project không tồn tại, không lộ tên, số lượng hay nội dung. |
| U8 | LAN04 | `admin1` công bố một tài liệu **hạn chế** chưa cấp cho B. B tìm một từ chỉ có trong tài liệu đó, rồi mở URL tài liệu bằng ID. | B không thấy tài liệu trong thư viện hay trong kết quả tìm. URL trả 404. |
| U9 | LAN06 | Tab B đang mở tài liệu. `admin1` bấm thu hồi tài liệu qua REST, hoặc qua giao diện quản trị khi có. | Trong ≤ 5 giây, tab B bỏ tài liệu khỏi danh sách và trình xem. Mở lại ID cũ thì nhận 404. |
| U10 | LAN06 | Tab B đang mở. `admin1` gỡ B khỏi P1. | Trong ≤ 5 giây, trang B báo không còn quyền và không còn dữ liệu của P1. Mọi request tiếp theo của B tới P1 nhận 404. |
| U11 | T03 | Ngắt mạng của B khoảng 15 giây rồi nối lại. | Khi mất kết nối, B thấy thông báo và dữ liệu thư viện bị ẩn. Khi nối lại, danh sách và tài liệu đang mở được lấy lại, có revision mới nhất. |
| U12 | T03 | B bấm **Đăng xuất**. | Trang về form đăng nhập, không còn gì của thư viện. |
| U13 | Cổng | Kiểm máy B. | Không có dịch vụ, cơ sở dữ liệu, model, agent hay bản sao tài liệu nào được cài cho RAG Studio. Chỉ có trình duyệt. |

## 4. Kết quả

| Mã lần chạy | Bước | Máy / vai trò | Thời điểm | Revision | Kết quả | Bằng chứng (đã lọc) |
|---|---|---|---|---|---|---|
| | | | | | | |

L04-T04 chỉ đạt khi U1–U13 đều `PASS`. Nếu một bước `FAIL`, giữ nguyên dòng đó, ghi `request_id` và mô tả. Không chạy lại rồi xóa lần hỏng.

Người điều phối gửi bằng chứng đã lọc để ghi vào hàng L04-T04 và cổng L04 trong STATUS.
