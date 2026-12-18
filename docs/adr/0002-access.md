# ADR 0002 · HTTPS, tài khoản, phiên Web và xét quyền của Hub

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đề xuất** (Claude Code, S004, L02). Áp dụng cho L02 cho tới khi người dùng duyệt hoặc thay bằng ADR mới. Không sửa ngược; đổi quyết định bằng ADR mới. |
| Ngày | 2026-12-19 (S004) |
| Nguồn | [PLAN.md L02](../../PLAN.md#l02), [3.2–3.4](../../PLAN.md#arch), [ADR 0001](0001-lan.md), OWASP [REST](https://cheatsheetseries.owasp.org/cheatsheets/REST_Security_Cheat_Sheet.html), [mật khẩu](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html), [phiên](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html), [phân quyền](https://cheatsheetseries.owasp.org/cheatsheets/Authorization_Cheat_Sheet.html) |
| Liên quan | [ADR 0004](0004-hub-windows-layout.md) · [runbook service](../runbooks/hub-service.md) · [STATUS L02](../implementation/STATUS.md#tasks-l02) · ADR 0003 (OAuth, L09) |

## Bối cảnh

Trước khi đưa tài liệu vào mạng (L03–L04), Hub cần một ranh giới quyền rõ ràng:

- TLS đúng chứng thư;
- chỉ trả lời cho tên và mạng được phép;
- tài khoản cục bộ an toàn và phiên Web chống CSRF;
- dịch vụ xét quyền dùng chung cho Web, REST và về sau là MCP.

CS329Z L02 nhấn mạnh rằng một lỗi truy xuất có thể làm lộ dữ liệu ngay từ tiêu đề, URL hoặc số đếm. Vì vậy quyền phải được xét theo người, project và tài nguyên, và được xét lại ở mỗi lần dùng.

## Quyết định

### 1. Hai profile mạng

| | `dev` (mặc định) | `lan` |
|---|---|---|
| Giao thức | HTTP | HTTPS, Hub tự kết thúc TLS (rustls) |
| Địa chỉ nghe | Chỉ loopback (`require_loopback`, sai → exit 4) | Theo `--bind`; kết nối bị lọc theo `--allow-subnet` |
| Host được nhận | `127.0.0.1:<port>`, `localhost:<port>`, `[::1]:<port>` | Đúng tên trong `--public-origin` |
| Origin cho request thay đổi trạng thái | `http://` + một trong các Host trên | Đúng `--public-origin` |
| Cookie | `rag_session`, `rag_csrf` (không `Secure` vì là HTTP loopback) | `__Host-rag_session`, `__Host-rag_csrf`, có `Secure` |
| HSTS | Không | `max-age=31536000` |

- Lý do chọn TLS trực tiếp thay vì reverse proxy: một tiến trình và một cổng. Danh tính client không đi qua header do proxy gắn vào.
- `lan` cần đủ `--tls-cert`, `--tls-key`, `--tls-ca`, `--public-origin` và ít nhất một `--allow-subnet`.
  - Subnet `/0` bị từ chối.
  - Các tùy chọn của `lan` dùng với `dev` bị từ chối.

### 2. Kiểm tra trước khi phục vụ

Hub dừng với exit 4 trước khi tạo dữ liệu hay nghe cổng khi gặp một trong các trường hợp sau:

- chuỗi chứng thư không xác minh được với CA đã cấu hình, cho tên công bố, tại thời điểm hiện tại (dùng chính bộ xác minh WebPKI của rustls);
- khóa riêng không khớp chứng thư;
- tệp thiếu hoặc rỗng;
- origin hoặc subnet sai.

Ngoài ra, `lan` mở store trước khi nghe. Khi chưa có Hub operator hoạt động, Hub cũng dừng với exit 4 (`NoOperator`).

Hub không đọc hay sửa kho chứng thư Windows. Test và smoke sinh CA lab tạm (rcgen trong Rust, .NET `CertificateRequest` trong PowerShell) rồi xóa.

Smoke mở cả giao diện Web thật bằng Edge headless với hồ sơ tạm:

- Edge không có cờ ghim từ chối chứng thư lab (`net::ERR_CERT_AUTHORITY_INVALID`), tức là không có gì được cài vào kho chứng thư.
- Lần mở thứ hai chỉ tin đúng khóa máy chủ lab qua `--ignore-certificate-errors-spki-list` (SHA-256 của SPKI) và chỉ phân giải tên lab, mọi tên khác `~NOTFOUND`. Cờ này chỉ dùng trong smoke, không phải cách triển khai cho người dùng.

### 3. Thư viện TLS

Dùng rustls 0.23 với provider **aws-lc-rs**, ưu tiên trao đổi khóa lai X25519MLKEM768, rồi đến X25519 và P-256/P-384. Hub chấp nhận TLS 1.3 và 1.2 với bộ mã mặc định của rustls, và quảng bá ALPN `http/1.1`.

Lý do: rustls 0.23.48 đánh dấu provider `ring` là deprecated vì không có thuật toán hậu lượng tử. aws-lc-rs build được trên máy DEV bằng MSVC mà không cần cmake hay nasm. Việc build trên máy Windows sạch sẽ được kiểm lại ở L15.

### 4. Vòng accept của Hub

Hub tự viết vòng accept bằng hyper-util thay cho `axum::serve`. Vòng này:

- lọc địa chỉ peer theo subnet ngay sau `accept`, trước mọi công việc TLS;
- giới hạn bắt tay TLS 10 s và thời gian đọc header 10 s;
- giới hạn header 16 KiB (vượt → 431);
- giới hạn 256 kết nối mở;
- truyền địa chỉ peer cho router để giới hạn đăng nhập theo IP;
- dừng êm, đợi request đang chạy tối đa 20 s.

Hub chỉ nghe một cổng. SQLite là tệp cục bộ, không có cổng. Model và worker (L07) sẽ chạy trong tiến trình hoặc qua kênh nội bộ không mở ra mạng.

### 5. Kiểm tra mỗi request

| Kiểm tra | Phạm vi | Khi sai |
|---|---|---|
| Host thuộc danh sách của profile | Mọi request | 421 `invalid_host` (chống DNS rebinding) |
| `Origin` đúng và không có `Sec-Fetch-Site: cross-site` | Route API đã đăng ký, phương thức khác GET, HEAD, OPTIONS | 403 `origin_rejected`, có ghi audit |
| `X-CSRF-Token` khớp SHA-256 lưu với phiên | Request thay đổi trạng thái đã đăng nhập | 403 `csrf_rejected`, có ghi audit |
| Thân request | Mọi request | Tối đa 64 KiB, vượt → 413 `payload_too_large` |

- Lỗi JSON trả thông báo chung, không lặp lại dữ liệu client gửi.
- Không bao giờ gửi header CORS. Preflight không nhận `Access-Control-Allow-*`.

### 6. Tài khoản cục bộ

- **Mật khẩu**
  - Dài 15–128 ký tự, không chứa ký tự điều khiển, không chứa login, ít nhất 4 ký tự khác nhau. Ngưỡng 15 theo OWASP và NIST SP 800-63B khi không có MFA.
  - Lưu bằng Argon2id m=19456 KiB, t=2, p=1, salt ngẫu nhiên 16 byte, dạng PHC.
- **Đăng nhập hai pha**
  - Pha 1: đọc tài khoản.
  - Bước giữa: xác minh Argon2 ngoài writer duy nhất. Login không tồn tại, tài khoản bị khóa hoặc bị vô hiệu vẫn chạy xác minh giả để thời gian phản hồi như nhau.
  - Pha 2: ghi kết quả, sau khi kiểm lại trạng thái, khóa và hash.
- **Chống dò mật khẩu**
  - Sai 5 lần thì khóa tài khoản 15 phút, lưu trong DB.
  - Mỗi IP được 20 lần thử mỗi phút, lưu trong bộ nhớ, vượt → 429 kèm `Retry-After`.
  - Mọi thất bại trả cùng một lỗi `invalid_credentials`.
- **Operator đầu tiên**
  - Tạo bằng `rag-hub admin create-operator` từ console cục bộ khi Hub đã dừng. Lệnh cần khóa data root; khi Hub đang chạy → exit 3.
  - Mật khẩu nhập không hiện ký tự (hoặc qua `--password-stdin` cho script).
  - Không có tài khoản hay mật khẩu mặc định.

### 7. Phiên Web

- Token phiên và token CSRF là 256 bit ngẫu nhiên. DB chỉ lưu SHA-256; so sánh token CSRF theo thời gian hằng.
- Phiên hết hạn tuyệt đối sau 12 giờ và hết hạn khi nhàn rỗi 30 phút. Thời điểm hoạt động được cập nhật tối đa mỗi 60 giây.
- Mỗi lần đăng nhập cấp phiên mới (chống cố định phiên).
- Các trường hợp kết thúc phiên:
  - đăng xuất thu hồi phiên hiện tại;
  - đổi mật khẩu thu hồi các phiên khác;
  - vô hiệu hóa tài khoản thu hồi mọi phiên;
  - xác thực phiên luôn đòi tài khoản đang hoạt động (lớp kiểm thứ hai).
- Cookie phiên có `HttpOnly; SameSite=Strict; Path=/`, thêm `Secure` ở `lan`. Cookie CSRF có cùng thuộc tính nhưng không `HttpOnly` để trang đọc và gửi lại trong header.

### 8. Vai trò và xét quyền (PLAN 3.3)

- **Hub operator**
  - Quản lý tài khoản và tạo project.
  - Không đọc nội dung project nếu không phải thành viên.
  - Không tự làm quản trị project mình tạo (`self_grant`).
- **Vai trò trong project**: `reader` < `editor` < `project_admin`. Vai trò hiệu lực là vai trò cao nhất qua membership trực tiếp và qua nhóm.
- **Mã trả về**
  - 404 khi tài nguyên không tồn tại hoặc người gọi không được biết nó tồn tại. ID đoán đúng và ID ngẫu nhiên nhận cùng câu trả lời.
  - 403 khi thấy được tài nguyên nhưng không được làm thao tác.
  - 401 khi tài khoản hoặc phiên không còn hiệu lực.
  - 503 `unavailable` khi tra quyền lỗi (từ chối, không cho qua).
- **Tài liệu hạn chế** chỉ hiện với quản trị project và người được grant. Editor sửa tài liệu thường; tài liệu hạn chế cần grant `write`.
- **Bản nháp**
  - Quản trị project thấy mọi bản nháp.
  - Editor thấy bản nháp của mình hoặc được grant ghi.
  - Reader không biết bản nháp tồn tại (404).
- **Quản lý thành viên**
  - Không ai đổi membership của chính mình.
  - Project luôn còn ít nhất một quản trị.
  - Mỗi thay đổi membership, grant hoặc trạng thái tài khoản tăng `policy_rev` của project liên quan.
- **Không cache quyền**: mỗi request đọc lại phiên và quyền từ DB, nên thu hồi có hiệu lực ngay ở request kế tiếp.

### 9. Audit

- Bảng audit chỉ cho thêm, không cho sửa (trigger). Mỗi sự kiện ghi:
  - thời điểm, request ID;
  - người thực hiện hoặc `anonymous`;
  - hành động, project, đối tượng;
  - kết quả `ok`, `denied` hoặc `error`, kèm mã lý do.
- Hub ghi cả lượt bị từ chối: đăng nhập sai, Origin sai, CSRF sai, xem project hoặc thành viên ngoài quyền, thao tác quản trị bị chặn.
- Không bao giờ ghi mật khẩu, cookie, token, chuỗi login người dùng gõ khi đăng nhập thất bại, hay truy vấn gốc.
- Log tiến trình chỉ có metadata. Test quét log mức `trace` để xác nhận không có bí mật.

### 10. Phạm vi REST ở L02

- **Đăng nhập và phiên**: `POST /api/v1/auth/login`, `POST /api/v1/auth/logout`, `GET /api/v1/me`, `POST /api/v1/me/password`.
- **Người dùng** (chỉ operator): `GET|POST /api/v1/users`, `PATCH /api/v1/users/{id}` (trạng thái).
- **Project**: `GET|POST /api/v1/projects`, `GET|PATCH /api/v1/projects/{id}`.
- **Thành viên**: `GET|POST /api/v1/projects/{id}/members`, `PUT|DELETE /api/v1/projects/{id}/members/{user_id}`.
- Engine đã hỗ trợ nhóm và grant tài liệu. REST và UI quản lý nhóm, grant để sau, khi có tài liệu (L03–L04). Test hiện dùng fixture DB.
- Web chỉ thêm form đăng nhập, người dùng hiện tại, danh sách project được cấp và nút đăng xuất. Không có ô chat, ô hỏi hay vùng soạn thảo.

## Hệ quả

- Hợp đồng verify L01 “trang không có ô nhập nào” được nới thành:
  - không có `textarea` hoặc `contenteditable`;
  - ô nhập chỉ được nằm trong `form[data-testid=login-form]`.
- Mở `lan` trên mạng thật vẫn cần người dùng cho phép theo CLAUDE.md:
  - chứng thư do tổ chức cấp, DNS, subnet được phép;
  - quy tắc firewall do quản trị viên đặt.

  L02 chỉ kiểm `lan` trên loopback với CA lab.
- Giới hạn theo IP nằm trong bộ nhớ nên mất khi Hub khởi động lại. Khóa tài khoản trong DB vẫn còn.
- Audit có thể bị một client trong subnet làm phình bằng request sai. Theo dõi lại ở L13–L14 (tải và backup).

## Chưa xác minh

- `lan` trên địa chỉ LAN thật với máy B và chứng thư tổ chức (L04, L16).
- Build aws-lc-rs trên máy Windows sạch (L15).
- Đăng nhập bằng thiết bị hoặc OAuth cho kênh AI (L05, L09, ADR 0003).
