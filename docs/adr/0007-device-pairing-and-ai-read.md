# ADR 0007 · Ghép thiết bị AI và credential chỉ đọc qua REST

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đề xuất** (Claude Code, S004, L05). Áp dụng từ L05 cho tới khi người dùng duyệt hoặc thay bằng ADR mới. Không sửa ngược; đổi quyết định bằng ADR mới. |
| Ngày | 2026-12-20 (S004) |
| Nguồn | [PLAN.md L05](../../PLAN.md#l05), [4.2](../../PLAN.md#api), 4.4–4.5, [K03](../../PLAN.md#k03), [K07](../../PLAN.md#k07), LAN05–LAN06, [CS329Z L05](../../CS329Z-PHASES.md#l05), [Windows DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata), [RFC 6750](https://www.rfc-editor.org/rfc/rfc6750) (Bearer, `WWW-Authenticate`) |
| Liên quan | [ADR 0001](0001-lan.md) mục 3–4 (kênh, `internal_only`) · [ADR 0002](0002-access.md) (phiên, CSRF, audit) · [ADR 0005](0005-documents-and-search.md) (search, chunk, K03) · [API chỉ đọc](../api/read-only.md) · [STATUS L05](../implementation/STATUS.md#tasks-l05) |

> **Số ADR.** ADR 0001, 0002 và 0004 nhắc “ADR 0003 (OAuth, L09)”, và PLAN L09 đặt đầu ra `docs/adr/0003-oauth.md`. Số 0003 vẫn để dành cho L09. Quyết định của L05 lấy số trống tiếp theo, 0007.

## Bối cảnh

L05 cho AI trên máy B đọc nguồn của một project qua REST, không dùng mật khẩu, cookie Web hay token admin. CS329Z L05 tách danh tính AI dùng để gọi Hub khỏi danh tính người biên tập. Mỗi ranh giới phải được kiểm riêng, để công cụ đọc không thừa hưởng quyền biên tập. Một Editor publish được qua Web, nhưng credential AI của chính người đó phải bị từ chối ghi. Thu hồi một thiết bị không ảnh hưởng thiết bị khác. Mã ghép sống tối đa 5 phút. Credential lưu bằng DPAPI theo tài khoản Windows.

## Quyết định

### 1. Ghép bằng pairing, không có `POST /bindings`

PLAN 4.2 ghi `POST /bindings`. L05 tách việc ghép thành bốn bước, để mã không bao giờ đủ để lấy credential:

| Bước | Route | Ai gọi |
|---|---|---|
| Cấp mã | `POST /api/v1/pairings` `{project_id, channel, device_label}` | Người dùng, bằng phiên Web và CSRF |
| Nhận mã | `POST /api/v1/pairings/claim` `{code, project_id, device_name, claim_challenge}` | Thiết bị, không có phiên |
| Xác nhận | `POST /api/v1/pairings/{id}/confirm` `{project_id}` | Người dùng, sau khi thấy tên thiết bị và địa chỉ |
| Nhận credential | `POST /api/v1/pairings/{id}/redeem` `{claim_secret}` | Thiết bị |

- Mã gồm 10 ký tự Crockford (`XXXXX-XXXXX`, 50 bit), dùng một lần, sống 300 giây. Hub chỉ lưu SHA-256 của mã.
- `claim_challenge` là SHA-256 của bí mật 32 byte do thiết bị tạo và giữ trong tiến trình. Người nhìn thấy mã nhưng không có bí mật vẫn không lấy được credential.
- Xác nhận với project khác project của mã sẽ hủy pairing.
- Sau khi xác nhận, binding ở trạng thái `pending` cho tới khi thiết bị redeem, tối đa 120 giây. Quá hạn thì binding hết hiệu lực.
- Giới hạn:
  - mỗi người tối đa 3 mã đang mở và 10 mã trong 600 giây;
  - sai bí mật 5 lần thì hủy pairing;
  - mỗi IP: claim 20/phút, redeem 60/phút, refresh 30/phút;
  - đọc: 120/phút cho mỗi binding.
- Không có bí mật trong URL hay command line. `rag-bridge pair` đọc mã từ stdin và từ chối `--code`.
- Trang Web chỉ giữ mã trong state của trang và bỏ mã khi pairing kết thúc. Web không dùng browser storage hay service worker cache.

`GET /api/v1/bindings` và `POST /api/v1/bindings/{id}/revoke` giữ đúng tên trong PLAN. Mỗi người chỉ thấy và thu hồi binding của chính mình. Admin của project thu hồi được mọi binding của project đó.

### 2. Credential

- Access token `rgd_a_` + 64 hex, sống 1 giờ. Refresh token `rgd_r_` + 64 hex, sống tới hạn binding (30 ngày) và xoay vòng ở mỗi lần dùng. Hub chỉ lưu SHA-256 của token.
- Dùng lại một refresh token đã dùng sẽ thu hồi cả binding (`refresh_reused`).
- Khi gia hạn, access token cũ bị thay ngay. Gọi bằng token đã bị thay trả `credential_revoked`, giống token của binding đã thu hồi. Client có nhiều tiến trình phải đọc lại kho dưới khóa và thử token mới trước khi kết luận cần ghép lại. `rag-bridge` làm đúng như vậy.
- Mã lỗi 401:
  - `invalid_credential`: token sai dạng hoặc không tồn tại;
  - `token_expired`: access token quá hạn, cần gia hạn;
  - `credential_revoked`: binding bị thu hồi hoặc token đã bị thay;
  - `credential_expired`: binding quá 30 ngày, cần ghép lại.

  Các mã này mang `WWW-Authenticate: Bearer realm="rag-hub"`.

### 3. Một cửa cho thiết bị: `Reader`

- Chỉ ba route nhận Bearer:
  - `GET P/status`
  - `POST P/search`
  - `GET P/snapshots/{s}/chunks/{c}`

  Ba route này dùng extractor `Reader`, nhận phiên Web hoặc Bearer, không nhận cả hai.
- Project và kênh lấy từ binding, không lấy từ request:
  - project khác project của binding → 404 chung, audit `binding_project`;
  - gửi cả Bearer lẫn cookie → 400 `ambiguous_credentials`.
- Hub kiểm lại người, thành viên, binding và kênh ở mỗi request. Thu hồi chặn ngay request kế tiếp.
- Mọi route khác dùng `Auth`. Bearer ở đó trả 401 `session_required` kèm audit, không có `WWW-Authenticate`. Danh sách bị chặn gồm:
  - tài liệu, nguồn, nháp, publish, withdraw, job;
  - người dùng, project, thành viên;
  - pairing, binding, kênh;
  - `/me` và `/projects`.

  PLAN 4.2 cho thiết bị gọi `/me` và `/projects` trong phạm vi được cấp. L05 chặn hẳn hai route này, vì thiết bị đã biết project của mình từ binding và `status`. Khi thêm `index-runs` ở L07, route đó phải đặt sau `Auth`, không được đặt sau `Reader`.
- `source_url` trong hit là link Web. Link chỉ mở bằng phiên người dùng hợp lệ. Bearer gọi link này trả 401.

### 4. Kênh

- Hai kênh được ghép thiết bị: `internal` (mặc định) và `claude_cloud`. ChatGPT không ghép thiết bị. Kênh `chatgpt` sẽ đi qua OAuth ở L09 (ADR 0003).
- Kênh cloud cần đủ hai điều kiện:
  - admin mở kênh cho project (`PUT P/channels`);
  - tài liệu được chia sẻ riêng cho kênh đó (`PUT P/documents/{id}/channels`).

  Thiếu một trong hai thì phạm vi rỗng, search trả `no_match`. Mặc định vẫn là `internal_only` (D06).
- Ở L05, chia sẻ tài liệu theo kênh chỉ có qua REST. Từ L12, quản trị project chia sẻ từng tài liệu trên Web ([ADR 0014](0014-knowledge-profiles.md)).
- K03 áp trên tập thiết bị được thấy:
  - **Bản thay thế:** quan hệ `supersedes` tính theo mọi bản đã publish, không phụ thuộc kênh. Nếu bản thay thế không được chia sẻ cho kênh cloud, thiết bị cloud không nhận bản cũ và không biết bản mới tồn tại.
  - **Ngoại lệ bắt buộc:** quy tắc thiếu ngoại lệ trong tập thấy được bị ẩn cả nhóm. Phản hồi có cùng dạng với `no_match`, kể cả `truncated` và `warnings`, nên thiết bị không đoán được phần bị ẩn.

### 5. Client minh họa `rag-bridge`

- Lưu credential bằng DPAPI theo tài khoản Windows tại `%LOCALAPPDATA%\RAGStudio\bridge\secrets\<binding>.dpapi`, entropy là binding id. `bindings.json` không chứa bí mật.
- Một khóa file theo binding cho việc gia hạn.
- Mã exit:

  | Mã | Ý nghĩa |
  |---|---|
  | 0 | Thành công |
  | 1 | Hub từ chối hoặc lỗi cục bộ |
  | 2 | Sai tham số |
  | 3 | Lỗi mạng, TLS hoặc 502–504 |
  | 4 | Cần ghép lại |

- Gửi lại tối đa 3 lần, chờ 0,5, 1 rồi 2 giây, hoặc theo `Retry-After` (kẹp trong 1–30 giây).
- Claim, redeem và refresh chỉ gửi lại khi chắc Hub chưa xử lý: lỗi kết nối, 429 hoặc 503. Nếu đứt kết nối đúng lúc chờ phản hồi refresh, client **không** gửi lại refresh cũ, vì Hub sẽ coi là dùng lại và thu hồi binding. Thiết bị khi đó phải ghép lại. Chấp nhận đánh đổi này để giữ phát hiện refresh bị đánh cắp.
- Client HTTP/1.1 tự viết trên rustls. Kho crate offline có rustls nhưng không có client của hyper.
- Bản `http://` chỉ cho địa chỉ loopback. Địa chỉ LAN phải dùng `https://`. Có thể nạp CA lab qua `--ca-file` và gắn tên lab với một địa chỉ qua `--resolve`.
- `RAG_BRIDGE_TEST_RENEW_AT_MS` và `RAG_BRIDGE_TEST_READ_AT_MS` là mốc dừng có giờ tuyệt đối, chỉ có trong bản debug. Test đồng thời dùng chúng để có kết quả xác định. Bản release bỏ qua.

## Hệ quả

- AI riêng gọi được Hub qua REST mà không cần MCP ([API chỉ đọc](../api/read-only.md)). MCP ở L06 sẽ gọi đúng ba route trên, qua `rag-bridge`.
- Phần kiểm được trên một máy:
  - test HTTP (`apps/hub/tests/devices_http.rs`) chạy với đồng hồ thử;
  - test tích hợp bridge (`apps/bridge/tests/bridge_hub.rs`) chạy với Hub `dev` trong cùng tiến trình;
  - `scripts/smoke-device.ps1 -Profile lab` chạy `rag-hub` profile `lan` và `rag-bridge` thật trên loopback, với CA lab tạm.
- Một thiết bị có nhiều tiến trình phải phối hợp gia hạn qua kho chung. Client khác `rag-bridge` cũng cần làm như vậy, hoặc mỗi tiến trình dùng một binding riêng.
- Mất đúng phản hồi gia hạn thì phải ghép lại (mục 5).

## Chưa xác minh

- Thiết bị trên máy B thật đọc Hub H qua LAN, với chứng thư cài đúng cách thay cho `--ca-file` ([V04](../implementation/STATUS.md#blockers)). Thủ tục: [UAT L05](../uat/lan-devices.md).
- AI thật (Claude Code ở L06) gọi qua bridge. Chưa có lần chạy AI nào.
- DPAPI khi người dùng đổi mật khẩu Windows, dùng hồ sơ roaming hoặc khôi phục máy.
- Hạn mức đọc 120/phút trên tải thật (L13).
