# API chỉ đọc cho thiết bị AI

Tài liệu này dành cho người kết nối một AI riêng với Hub qua REST, không cần MCP ([L05](../../PLAN.md#l05), cổng L05). Thiết kế và các điểm lệch so với kế hoạch: [ADR 0007](../adr/0007-device-pairing-and-ai-read.md). Client minh họa: `rag-bridge` (`apps/bridge`), xem mục 7.

Credential của thiết bị chỉ **đọc** một project, qua một kênh, thay mặt một người. Nó không phải phiên Web, không mang quyền biên tập của người đó và không thay được mật khẩu hay token quản trị.

## 1. Ghép thiết bị

| Bước | Ai | Gọi |
|---|---|---|
| 1. Cấp mã | Người dùng, trên trang **Kết nối AI** của Web | `POST /api/v1/pairings` (phiên Web). Trang hiện mã `XXXXX-XXXXX`, địa chỉ Hub và lệnh `rag-bridge pair` **không chứa mã**. |
| 2. Nhận mã | Thiết bị | `POST /api/v1/pairings/claim` với `{code, project_id, device_name, claim_challenge}`. `claim_challenge` là SHA-256 (hex chữ thường) của một bí mật 32 byte ngẫu nhiên mà thiết bị giữ lại. Hub chỉ lưu SHA-256 của mã và của bí mật. |
| 3. Xác nhận | Người dùng | Trang hiện tên và địa chỉ của thiết bị đã nhận mã. Người dùng bấm **Xác nhận thiết bị** (`POST /api/v1/pairings/{id}/confirm`) hoặc **Hủy ghép**. |
| 4. Lấy credential | Thiết bị | `POST /api/v1/pairings/{id}/redeem` với `{claim_secret}`. Trong lúc chờ xác nhận, Hub trả `202 {status:"pending", expires_at, retry_after_secs}` kèm `Retry-After`. Sau khi người dùng xác nhận, Hub trả `200` và credential **một lần duy nhất**. |

Mã chỉ dùng được một lần và hết hạn sau 5 phút. Mã sai, quá hạn, đã dùng, hoặc mã của project khác đều bị từ chối. Mỗi người có tối đa 3 mã đang mở và 10 mã trong 10 phút. Sau khi xác nhận, thiết bị có 120 giây để lấy credential, quá hạn thì binding bị thu hồi. Sai bí mật 5 lần thì Hub hủy lần ghép đó.

Ba endpoint claim, redeem và token **không nhận cookie phiên**. Gửi kèm cookie sẽ bị trả `400 ambiguous_credentials`.

## 2. Credential

| Loại | Dạng | Thời hạn | Ghi chú |
|---|---|---|---|
| Access token | `rgd_a_` + 64 ký tự hex | 1 giờ | Gửi trong `Authorization: Bearer …`. Hết hạn, bị thay khi gia hạn, hoặc binding bị thu hồi thì token không còn dùng được. |
| Refresh token | `rgd_r_` + 64 ký tự hex | Tới hạn của binding | Mỗi token **chỉ dùng một lần**. `POST /api/v1/device/token` với `{refresh_token}` trả cặp token mới. Nếu một refresh token đã dùng được gửi lại, Hub coi đó là bị sao chép và thu hồi cả binding. |
| Binding | `binding_id` (UUID) | 30 ngày | Gắn một người, một project, một kênh. Hết hạn thì thiết bị phải ghép lại. |

Tài liệu này nói về credential mục đích `read`, giá trị mặc định khi ghép. Từ L11 còn có mục đích `sync` với token `rgu_…`, chỉ để gửi nháp ([API gửi nháp](folder-sync.md)). Hai loại không dùng thay nhau.

Phản hồi credential có dạng `{status:"issued", token_type:"Bearer", binding_id, project_id, project_name, channel, device_label, access_token, access_expires_at, refresh_token, refresh_expires_at}`. `project_name` chỉ để hiển thị; hai project có thể trùng tên, nên luôn dùng `project_id` để phân biệt.

Hub không lưu token dạng rõ, không ghi token vào log hay audit. Client phải giữ token ngoài dòng lệnh, URL và log. Trên Windows nên bảo vệ bằng DPAPI theo tài khoản người dùng, như `rag-bridge` đang làm.

## 3. Ba endpoint đọc

| Gọi | Dùng để | Chi tiết |
|---|---|---|
| `GET /api/v1/projects/{project_id}/status` | Trạng thái chỉ mục trong phạm vi được đọc | `snapshot`, `documents`, `chunks`, `fresh`, `modes`, `embedding` (null trước L07) |
| `POST /api/v1/projects/{project_id}/search` | Tìm đoạn khớp | Body `{query, k?, mode?, kind?}`. Trả `snapshot`, `status` (`ok`, `no_match`, `conflict`, `insufficient_evidence`), `truncated`, `warnings`, `hits` |
| `GET /api/v1/projects/{project_id}/snapshots/{snapshot}/chunks/{chunk_id}?cursor=` | Đọc một cửa sổ của đoạn trả về từ search | Văn bản nguyên văn, `locator` dòng, `next_cursor` nếu đoạn còn tiếp |

Ý nghĩa của từng trường giống API của người dùng ([ADR 0005](../adr/0005-documents-and-search.md)). Riêng thiết bị có các khác biệt sau:

- **Project lấy từ binding.** Gọi một project khác trả `404 not_found`, giống một project không tồn tại.
- **Kênh lấy từ binding**, request không chọn được kênh. Kênh `claude_cloud` chỉ thấy tài liệu khi admin project đã mở kênh đó **và** tài liệu đã được chia sẻ với kênh đó. Ngoài ra, phản hồi giống hệt một kho không có kết quả (`no_match`), không có số đếm, không có lý do và không trả `403`.
- **Quy tắc thay thế và ngoại lệ (K03)** cũng xét theo kênh. Nếu bản thay thế có hiệu lực nhưng kênh không được đọc, kênh đó không nhận lại bản cũ. Nếu ngoại lệ bắt buộc không đọc được, cả nhóm bị ẩn.
- **Quyền được xét lại ở mỗi request.** Một tài liệu bị thu hồi chia sẻ giữa search và get sẽ trả `404` ở get. Snapshot cũ trả `409 stale_snapshot`, khi đó cần tìm lại.

Mỗi hit có `excerpt` gồm các dòng nguyên văn quanh dòng khớp nhất, tối đa 520 ký tự, và `locator` ghi đúng khoảng dòng đó. `partial: true` nghĩa là đoạn còn văn bản ngoài trích đoạn; chỉ khi đó gọi `chunks/{chunk_id}` mới có thêm nội dung.

Với mã nguồn (L11), `section_path` là tên symbol, ví dụ `RefundService > close`. Nếu phiên bản được gửi từ một kho Git, hit và chunk có thêm `git {commit, modified?}`; `modified: true` nghĩa là nội dung khác với commit đó. `status` có thêm `code_chunker` khi kho có mã nguồn. Bản đang mở trên máy người hỏi có thể khác bản được trả về.

Phản hồi không chứa đường dẫn file trên Hub, credential, danh sách project hay dữ liệu của project khác.

### Cảnh báo khi Hub tìm yếu hơn bình thường (L07)

`mode_used` ghi chế độ thực chạy (`keyword` hoặc `hybrid`). Các mã sau trong `warnings` cho biết lượt đó thiếu một phần:

| Mã | Lượt tìm đó |
|---|---|
| `model_unavailable`, `query_embedding_failed`, `embedding_pending` | Chỉ tìm bằng từ khóa: model chưa sẵn sàng, lỗi khi đọc câu hỏi, hoặc có tài liệu chưa có vector |
| `rerank_partial` | Đã xếp hạng lại, trừ một hoặc hai đoạn cuối |
| `rerank_timeout`, `rerank_busy`, `rerank_failed`, `reranker_unavailable` | Không xếp hạng lại, giữ thứ tự gộp của hai nhánh |

`no_match` kèm một trong các mã này **chưa chứng minh kho không có đáp án**. Client nên tìm lại một lần sau vài giây; nếu vẫn vậy thì nói rõ lượt tìm bị giới hạn. Thiết kế: [ADR 0010](../adr/0010-reranker.md).

### Thiết bị tự thu hồi (L06)

`POST /api/v1/device/revoke` với `Authorization: Bearer <access token>`, không cần body. Hub thu hồi **đúng binding của token đó** cùng mọi token của nó, ghi audit `binding.revoke` với tác nhân là thiết bị, rồi trả `200 {binding:{id, status:"revoked"}}`. Binding khác của cùng người, cùng project không bị ảnh hưởng. `rag-bridge disconnect` dùng endpoint này khi gỡ thư mục cuối cùng (mục 7).

- Không có Bearer: `401 device_credential_required`. Phiên Web thu hồi thiết bị ở trang **Kết nối AI**, không qua endpoint này.
- Gửi kèm cookie: `400 ambiguous_credentials`. Refresh token, token sai dạng: `401 invalid_credential`.
- Gọi lại sau khi đã thu hồi: `401 credential_revoked`. Client coi đây là đã xong.
- Tính vào giới hạn đọc 120/phút/binding.

## 4. Những gì credential thiết bị không làm được

Mọi endpoint khác đều trả `401 session_required` khi nhận credential thiết bị. Hub ghi audit cho các lần bị chặn này. Gồm:

- file đầy đủ và nguồn theo revision, kể cả `source_url` trong kết quả tìm kiếm (link nguồn chỉ mở được qua phiên Web hợp lệ);
- danh sách tài liệu, nháp, tạo hoặc sửa tài liệu, publish, withdraw, trạng thái job;
- các đợt lập chỉ mục và yêu cầu đồng bộ (`…/index-runs`), kể cả khi người ghép thiết bị là quản trị project ([ADR 0011](../adr/0011-index-runs-and-read-budget.md));
- người dùng, project, thành viên, kênh của project hoặc tài liệu;
- ghép, xác nhận, liệt kê thiết bị hoặc thu hồi thiết bị khác (chỉ tự thu hồi được chính binding của mình); `me`, đăng xuất.

Gửi cùng lúc `Authorization: Bearer` và cookie phiên ở bất kỳ endpoint nào sẽ bị trả `400 ambiguous_credentials`.

## 5. Mã lỗi và cách client xử lý

| HTTP · `error.code` | Ý nghĩa | Client nên |
|---|---|---|
| `401 token_expired` | Access token hết hạn | Gia hạn bằng refresh token rồi gửi lại một lần |
| `401 credential_revoked` | Token đã bị thay khi gia hạn, hoặc binding bị thu hồi | Nếu kho có access token mới hơn (một tiến trình khác vừa gia hạn) thì dùng token đó. Nếu không, ghép lại |
| `401 credential_expired` | Binding quá 30 ngày | Ghép lại |
| `401 invalid_credential` | Token sai dạng hoặc không tồn tại | Ghép lại |
| `401 session_required` | Endpoint chỉ dành cho phiên Web | Không gửi lại |
| `401 device_credential_required` | Gọi `device/revoke` mà không có Bearer | Gửi access token của thiết bị |
| `400 ambiguous_credentials` | Gửi cả token lẫn cookie | Chỉ gửi một loại |
| `403 wrong_credential_purpose` | Token được cấp để gửi nháp, không để đọc | Ghép lại với mục đích đọc |
| `404 not_found` | Không có, hoặc không được đọc | Không gửi lại |
| `409 stale_snapshot` | Snapshot đã đổi | Tìm lại |
| `429 rate_limited` | Vượt giới hạn, hoặc người này đang có quá nhiều lượt tìm chưa xong | Chờ theo `Retry-After` |
| `503 search_busy` | Hàng chờ tìm kiếm đã đầy, hoặc lượt tìm đã chờ quá 3 giây | Chờ theo `Retry-After` rồi gửi lại |
| `503` khác | Hub đang khởi động hoặc bận | Chờ theo `Retry-After`, hoặc lùi dần |
| `504 search_timeout` | Lượt tìm chạy quá 10 giây nên Hub đã dừng | **Không** tự gửi lại ngay. Tìm lại một lần với câu ngắn hơn |

Khi chính credential bị từ chối (`token_expired`, `credential_revoked`, `credential_expired`, `invalid_credential`), phản hồi 401 có header `WWW-Authenticate: Bearer realm="rag-hub"`. `session_required` thì không có header này: credential vẫn hợp lệ, chỉ là endpoint đó không dành cho nó.

Giới hạn tốc độ: claim 20/phút/IP, redeem 60/phút/IP, gia hạn 30/phút/IP, đọc 120/phút/binding.

Ngoài số lượt, Hub giới hạn **1 MiB phản hồi mỗi phút** cho mỗi bộ người, kênh và project. Hai thiết bị của một người trên cùng kênh và project dùng chung mức này. Phản hồi làm vượt mức vẫn được trả đủ, lượt sau nhận `429` kèm `Retry-After`. Các mức này giữ nguyên sau khi đo tải ở L13 ([ADR 0015](../adr/0015-load-and-limits.md)).

### Lượt tìm chạy đồng thời (L13)

Hub chỉ chạy một số lượt tìm cùng lúc, bằng nửa số nhân logic của máy (từ 2 đến 8). Các lượt khác xếp hàng.

| Mức | Giá trị | Vượt mức thì |
|---|---|---|
| Lượt đang chạy của một người | 2 | Xếp hàng. Người khác được đi trước |
| Lượt đang chờ của một người | 6 | `429 rate_limited` |
| Lượt đang chờ của mọi người | 32 | `503 search_busy` |
| Thời gian chờ tới lượt | 3 giây | `503 search_busy` |
| Thời gian chạy sau khi tới lượt | 10 giây | `504 search_timeout` |

Các mức tính theo **người**: nhiều thiết bị, nhiều phiên AI của một người dùng chung một phần. Nếu client đóng kết nối, Hub dừng lượt tìm đó.

`search_busy` và `search_timeout` nghĩa là **chưa đọc được kho**, không phải “không có tài liệu”.

## 6. Quy tắc gửi lại

- Gửi lại tối đa 3 lần, chờ 0,5 s, 1 s rồi 2 s. Nếu có `Retry-After` thì theo đó, tối đa 30 s.
- Ba endpoint đọc được gửi lại khi không kết nối được, khi kết nối đứt, hoặc khi nhận `429`/`503`.
- Claim, redeem và gia hạn chỉ được gửi lại khi Hub **chưa thể** xử lý: không kết nối được, hoặc nhận `429`/`503`. **Không** gửi lại một lần gia hạn sau khi kết nối đứt giữa chừng, vì Hub có thể đã dùng refresh token đó. Nếu mất đúng phản hồi gia hạn, lần sau Hub sẽ thu hồi binding và thiết bị phải ghép lại. Đây là cái giá chấp nhận để phát hiện token bị sao chép.
- Nhiều tiến trình dùng chung một credential phải gia hạn **lần lượt**: lấy khóa, đọc lại kho, rồi chỉ gia hạn nếu token trong kho vẫn là token vừa bị từ chối.

## 7. Client minh họa: `rag-bridge`

| Lệnh | Việc |
|---|---|
| `rag-bridge pair --hub https://… --project … --device-name "…" [--ca-file lab-ca.pem] [--resolve IP]` | Đọc mã ghép từ **stdin**, nhận mã, chờ xác nhận, lưu credential. Truyền mã qua tham số (`--code`) bị từ chối |
| `rag-bridge status` · `search [--query …] [--k N]` · `chunk --snapshot … --chunk … [--cursor …]` | Đọc. Nếu không có `--query`, câu truy vấn được đọc từ stdin |
| `rag-bridge renew` · `list` · `forget --binding …` | Gia hạn ngay · liệt kê binding (không có bí mật) · xóa binding trên máy (việc thu hồi trên Hub làm ở trang Web) |
| `rag-bridge connect --binding … [--dir …] [--apply]` | Xem trước rồi kết nối một thư mục với Claude Code (scope local): duyệt thư mục cho binding, chạy `claude mcp add` bằng mảng đối số. Xem [hướng dẫn Claude Code](../user/claude.md) |
| `rag-bridge disconnect --binding … [--dir …] [--keep-binding]` | Gỡ entry do `connect` tạo, bỏ duyệt thư mục; khi không còn thư mục nào thì tự thu hồi tại Hub và xóa binding trên máy |

Kết quả in ra stdout dạng JSON. Lỗi in ra stderr. Mã thoát: `0` thành công, `1` Hub từ chối, `2` sai tham số, `3` lỗi mạng hoặc TLS, `4` cần ghép lại.

Nơi lưu: `%LOCALAPPDATA%\RAGStudio\bridge`, hoặc thư mục trong biến `RAG_BRIDGE_HOME`. `bindings.json` không chứa bí mật. Token nằm trong `secrets\<binding_id>.dpapi`, được bảo vệ bằng DPAPI theo tài khoản Windows, với binding id làm entropy. `http://` chỉ được dùng cho Hub trên chính máy đó. Trong LAN phải dùng `https://` với chứng thư mà máy tin, từ kho Windows hoặc từ `--ca-file`.

## 8. Chưa có trong L05

- MCP cho Claude Code dùng bridge này: có từ L06 (`rag-mcp.exe`, [hướng dẫn](../user/claude.md), [ADR 0008](../adr/0008-claude-code-mcp-stdio.md)).
- ChatGPT không ghép thiết bị. Kênh ChatGPT dùng `POST /mcp/projects/{project_id}` với OAuth, có từ L09 ([ADR 0003](../adr/0003-oauth.md)). ChatGPT thật chưa được nghiệm thu ([UAT](../uat/chatgpt.md)).
- Chia sẻ tài liệu với kênh cloud hiện chỉ làm được qua REST (`PUT …/documents/{id}/channels`, cần admin project), chưa có trên Web.
- Chưa có phép thử trên hai máy thật hay với AI thật. Các test L05 chạy trên loopback với dữ liệu giả lập.
