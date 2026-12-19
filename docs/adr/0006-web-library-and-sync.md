# ADR 0006 · Thư viện trên Web, sửa và công bố, đồng bộ các tab bằng polling

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đề xuất** (Claude Code, S004, L04). Áp dụng từ L04 cho tới khi người dùng duyệt hoặc thay bằng ADR mới. Không sửa ngược; đổi quyết định bằng ADR mới. |
| Ngày | 2026-12-19 (S004) |
| Nguồn | [PLAN.md L04](../../PLAN.md#l04), [4.2](../../PLAN.md#api), [4.6](../../PLAN.md#api), 5.1 (LAN01–LAN04, LAN06), [CS329Z L04](../../CS329Z-PHASES.md#l04), [RFC 9110 §13](https://www.rfc-editor.org/rfc/rfc9110#section-13) (ETag, If-None-Match, If-Match) |
| Liên quan | [ADR 0002](0002-access.md) (quyền, phiên, CSRF) · [ADR 0005](0005-documents-and-search.md) (tài liệu, nháp, công bố, tìm kiếm) · [STATUS L04](../implementation/STATUS.md#tasks-l04) · [UAT hai máy](../uat/lan-web.md) |

## Bối cảnh

L04 cho A sửa và công bố qua Web, còn B ở máy khác đọc được bản mới mà không cài gì ngoài trình duyệt. PLAN cho chọn SSE có kiểm quyền hoặc polling 3 giây khi tab đang hoạt động. Tab đang mở phải cập nhật trong 5 giây sau commit. Khi logout, mất quyền hoặc mất kết nối, trang phải xóa trạng thái không còn phù hợp.

CS329Z L04 tách ba thời điểm: A lưu nháp, A công bố thành công, tab của B làm mới. B còn thấy 24 giờ khi A mới lưu 48 giờ là đúng. Yêu cầu mới sau khi công bố phải lấy bản mới. Phải so hai thời điểm sau trước khi nghi ngờ AI nhớ câu trả lời cũ.

## Quyết định

### 1. Liệt kê tài liệu: `GET /api/v1/projects/{p}/documents`

- Mỗi dòng đi qua đúng quyết định của lượt mở tài liệu (`visible_document`). Danh sách không bao giờ nêu tên một tài liệu mà lượt mở sẽ giấu.
- Mỗi dòng trả:
  - metadata và ETag tài liệu;
  - head: revision, tác giả, thời điểm công bố, kích thước, và `head_author_name`;
  - `can_write`, `can_withdraw` theo policy;
  - `my_draft`: nháp `open` hoặc `publishing` mới nhất *của chính người gọi*, kèm job cuối cùng người gọi yêu cầu trên nháp đó.
- Cấp project trả `role` và `can_create`.
- Người ngoài và project không tồn tại cùng nhận 404, không có ETag. Lượt bị từ chối được audit (`document.list`).
- Tên hiển thị của tác giả revision được trả cho mọi người đọc tài liệu, vì PLAN L04-T01 yêu cầu hiện tác giả. Danh sách thành viên vẫn chỉ dành cho admin.
- Chi phí: mỗi dòng gọi policy vài lần (O(N) truy vấn SQLite trong tiến trình). Chấp nhận ở pilot. Đo lại ở L13 cùng các chỉ số hiệu năng khác.

### 2. Đồng bộ: polling 3 giây có ETag, không dùng SSE

- Tab poll `GET P/documents` mỗi 3 giây, chỉ khi `document.visibilityState` là `visible`. Tab vừa hiển thị lại thì poll ngay.
- Lượt poll gửi `If-None-Match` với ETag lần trước. ETag là băm của chính phản hồi, nên mọi thay đổi người gọi được thấy đều làm ETag đổi: công bố, thu hồi, đổi vai trò, grant, trạng thái nháp và job của chính họ. Nháp người khác vừa lưu không làm đổi.
- Hub kiểm lại phiên và quyền ở mọi lượt, kể cả lượt trả 304.
- Khi có thay đổi, client lấy lại danh sách, tài liệu đang mở và lượt tìm gần nhất. Tín hiệu chỉ báo có thay đổi. Dữ liệu và quyền luôn lấy lại từ Hub.
- Lý do không dùng SSE:
  - Polling dùng lại đúng đường REST, cookie phiên và luật quyền đã có.
  - Không giữ kết nối dài qua proxy hay khi H khởi động lại.
  - 3 giây cộng thời gian một lượt gọi vẫn nằm trong giới hạn 5 giây.
- Số đo loopback (smoke L04): B cập nhật 1,1–1,9 giây sau commit. Nếu sau này cần nhanh hơn hoặc giảm tải, thêm SSE chỉ để báo “có thay đổi”, vẫn kèm kiểm quyền. Hành vi lấy lại dữ liệu giữ nguyên.

### 3. Trạng thái trên trình duyệt

- Không có service worker, IndexedDB, Cache Storage, localStorage hay sessionStorage. Request dùng `cache: 'no-store'`, Hub gửi `Cache-Control: no-store`. `verify.ps1` kiểm tĩnh, smoke kiểm trên Edge thật.
- Mỗi project hiển thị trong một component riêng, có `key` theo project. Đổi project thì component cũ bị gỡ và mọi phản hồi trễ của nó bị bỏ. Không bao giờ hiện dữ liệu của project vừa rời.
- 401: trang quay về form đăng nhập, mọi thứ đã hiện bị gỡ.
- 404 trên project: xóa thư viện và editor, tải lại danh sách project.
- Tài liệu đang sửa không còn trong danh sách (thu hồi, mất grant): editor bị gỡ cùng nội dung.
- Mất kết nối: ẩn dữ liệu thư viện nhưng *giữ* nội dung đang soạn trong bộ nhớ trang (T02). Lượt poll đầu sau mất kết nối không gửi ETag, tức lấy lại từ đầu và đối chiếu snapshot mới.

### 4. Sửa và công bố trên Web

- Bản nháp chỉ được tạo khi lưu lần đầu (`POST drafts {content}`), không tạo khi mới mở editor.
- Lưu bằng `PUT` kèm `If-Match` của nháp. Gặp 412, trang so sánh bản trên Hub với bản đang soạn, người dùng chọn giữ bản nào.
- Công bố:
  - lưu trước nếu còn thay đổi;
  - đọc ETag tài liệu ngay trước khi gửi;
  - `Idempotency-Key` tạo một lần cho mỗi ý định công bố, dùng lại khi gửi lại sau lỗi mạng, bỏ khi nội dung đổi hoặc job kết thúc;
  - nút bị khóa trong lúc gửi;
  - theo dõi job tới `published`, `conflict` hoặc `failed`.
- Xung đột (409 `base_changed`, 412 trên tài liệu, hoặc job `conflict`):
  - trang so sánh head mới nhất với bản đang soạn;
  - người dùng bấm “Tạo nháp mới từ bản mới nhất” (`POST drafts {content}` trên head mới), xem lại rồi công bố;
  - không gộp tự động, giống ADR 0005 mục 3.
- Xem trước Markdown là một tập con tự viết, chỉ tạo text node của React. HTML trong tài liệu không bao giờ được diễn giải, liên kết không được mở. So sánh dòng dùng thuật toán Myers tự viết. Không thêm dependency.
- Nới [ADR 0002](0002-access.md) mục 10 (Web L02 “không có vùng soạn thảo”). Từ L04, Web có một `textarea` duy nhất: nội dung tài liệu trong editor, chỉ hiện sau khi đăng nhập và với người có quyền sửa. Ô nhập khác chỉ gồm form đăng nhập, ô lọc tên, ô tìm trong thư viện và đường dẫn tài liệu mới. Vẫn không có ô hỏi hay ô chat. `verify.ps1` kiểm: `textarea` chỉ có trong `Editor.tsx`, không có `contenteditable`, trang chưa đăng nhập không có `textarea`.
- Tìm trong thư viện trả file và đoạn khớp. Bấm một đoạn mở đúng dòng (đánh dấu và cuộn tới). Nếu head đã đổi từ lúc tìm, trang báo dòng có thể đã khác. Không có ô hỏi, chat hay câu trả lời sinh ra (PLAN 4.6).

## Hệ quả

- Các cổng từ L04 kiểm được trên một máy:
  - `cargo test` (REST liệt kê);
  - `vitest` (thư viện, editor, so sánh, xem trước);
  - `scripts/smoke-web.ps1 -Profile lab` (Hub lan trên loopback, hai Edge thật).
- Bằng chứng hai máy vẫn là UAT riêng ([docs/uat/lan-web.md](../uat/lan-web.md)).
- Mỗi tab hiển thị tạo một lượt gọi mỗi 3 giây. Lượt 304 nhỏ, nhưng Hub vẫn kiểm quyền cho từng tài liệu.
- Tác giả revision lộ tên hiển thị với người đọc tài liệu (mục 1).

## Chưa xác minh

- Tab của B cập nhật trong 5 giây trên LAN thật giữa hai máy (L04-T04, [V04](../implementation/STATUS.md#blockers)).
- Tải của polling khi có nhiều tab và kho lớn (L13).
- Hành vi trên trình duyệt khác Edge.
