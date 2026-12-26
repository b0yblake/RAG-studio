# ADR 0005 · Tài liệu có phiên bản, công bố và tìm kiếm từ khóa trên phạm vi

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đề xuất** (Claude Code, S004, L03). Áp dụng từ L03 cho tới khi người dùng duyệt hoặc thay bằng ADR mới. Không sửa ngược; đổi quyết định bằng ADR mới. |
| Ngày | 2026-12-19 (S004) |
| Nguồn | [PLAN.md L03](../../PLAN.md#l03), [3.3–3.4](../../PLAN.md#arch), [4.2](../../PLAN.md#api), [K01–K04](../../PLAN.md#quality), [CS329Z L03](../../CS329Z-PHASES.md#l03), [SQLite FTS5](https://www.sqlite.org/fts5.html), [RFC 4231](https://www.rfc-editor.org/rfc/rfc4231) |
| Liên quan | [ADR 0002](0002-access.md) (quyền, phiên, audit) · [ADR 0004](0004-hub-windows-layout.md) · [eval-spec](../quality/eval-spec.md) · [STATUS L03](../implementation/STATUS.md#tasks-l03) |

## Bối cảnh

L03 đưa một tài liệu đi qua trọn luồng: nháp, công bố, tìm, sửa, thu hồi. Khi đó chưa có model embedding. Cổng L03 yêu cầu hai việc. Thứ nhất, dựng lại được kho chuẩn từ fixture trống. Thứ hai, tìm đúng nguồn và xác minh phạm vi mà không cần model.

CS329Z L03 đặt ba nguyên tắc:

- Tách lời nguồn khỏi nội dung dùng để tìm.
- Bảo vệ mã kỹ thuật và tiếng Việt.
- Chọn quy định còn hiệu lực trước khi xếp hạng.

Ngoài ra, nếu API còn đưa bản cũ ra thì thêm vector cũng không sửa được.

ADR này ghi các lựa chọn lệch hoặc chi tiết hơn so với PLAN, để L04–L08 dùng lại mà không phải suy ra từ code.

## Quyết định

### 1. Tầng và thư viện

Tất cả chạy trong tiến trình Hub, dùng chung transaction của `rag-store` (một writer). Web, REST và MCP (từ L06) gọi cùng các hàm service. Hub chỉ dịch HTTP.

| Crate | Vai trò |
|---|---|
| `rag-documents` | Nháp, ETag, idempotency, job công bố, worker, rollback, thu hồi, quan hệ quy định đã duyệt (`rules`), kiểm nội dung |
| `rag-index` | Chia đoạn theo cấu trúc, gấp chữ (không dấu, đ→d, NFC/NFD), trích mã |
| `rag-search` | Phạm vi đọc, hiệu lực, xếp hạng, `search`, `get_chunk`, `status`, cursor, JSON dùng chung (`wire`) |
| `rag-eval` | Đọc manifest K01 và chấm. Không có DB, không chạy trong Hub |

`verify.ps1` chỉ cho phép `rag-hub`, `rag-store`, `rag-auth`, `rag-documents`, `rag-index`, `rag-search` phụ thuộc DB. Từ L03, `verify.ps1` còn từ chối mọi runtime model hoặc HTTP client trong `documents`, `index`, `search`, `eval`.

### 2. Lưu trữ và nội dung

- Byte nguồn lưu nguyên văn trong blob, khóa theo SHA-256. Không chuẩn hóa xuống dòng hay Unicode khi lưu. Mọi dạng dùng để tìm được tính riêng.
- Pilot nhận Markdown và TXT UTF-8. Mỗi file tối đa 512 KiB, body REST tối đa 2 MiB.
- Đường dẫn logic phải nằm trong project: không `..`, không ổ đĩa, không `\`, không tên thiết bị, không ký tự bidi. Tối đa 240 byte, 8 cấp.
- HTML thực thi bị từ chối, kể cả khi nằm trong code fence. Mẫu `<script>` phải viết dạng `&lt;script>`. Khóa riêng, kể cả khóa giả, cũng bị từ chối. Đây là lựa chọn chặt có chủ ý: Web hiển thị Markdown, và một ngoại lệ cho code fence là một đường vượt qua.
- Trùng đường dẫn (không phân biệt hoa thường) trả `409 path_exists` cho người có quyền ghi, **kể cả khi tài liệu kia bị hạn chế hoặc đã thu hồi**. Editor vì vậy biết một đường dẫn đã bị chiếm. Đây là rò rỉ tên đường dẫn đã chấp nhận ở pilot. Đã xem lại ở L12 và giữ nguyên ([ADR 0014](0014-knowledge-profiles.md)).

### 3. Ghi có điều kiện và chống lặp

- Mọi ghi dùng ETag mạnh trong `If-Match`. Thiếu header hoặc `*` trả 428. Tag cũ hoặc tag yếu trả 412, kèm ETag hiện tại.
- Publish cần `Idempotency-Key` (8–128 ký tự ASCII). Hub chỉ lưu hash của khóa, gắn với người gọi, project và thao tác. Hash payload gồm thao tác, tài liệu, nháp, gốc và `If-Match`.
  - Gửi lại cùng khóa và cùng payload: trả lại đúng job cũ, kèm `replayed`.
  - Cùng khóa nhưng khác payload: `409 idempotency_key_reused`.
- Hai nháp cùng một gốc: chỉ một nháp thành đầu mới. Nháp còn lại nhận `409 base_changed` kèm `head_revision_id` và ETag mới, rồi làm lại trên đầu mới. Không có hợp nhất tự động.

### 4. Công bố: outbox, worker, snapshot

- `POST …/publish` tạo job và outbox trong một transaction, rồi trả 202 kèm `Location`.
- Worker trong Hub chạy từng bước, mỗi bước một transaction: `queued → indexing → validating → published | conflict | cancelled`. Worker được đánh thức khi có job, poll mỗi 2 s và tiếp tục job dở sau khi khởi động lại.
- Kích hoạt nguyên tử theo project. Trong cùng một transaction: revision mới, đầu tài liệu, snapshot mới (chép từ snapshot active rồi thay mục của tài liệu), outbox và audit. Hai file công bố đồng thời đều có mặt trong snapshot cuối.
- Rollback tạo một revision mới (`source = rollback`) dùng lại chunk set cũ. Chỉ có ở service. Trên Web, khôi phục đi qua một nháp ([ADR 0014](0014-knowledge-profiles.md)).
- Thu hồi chặn đọc ngay, huỷ job đang chờ và tạo job dọn snapshot. Tài liệu đã thu hồi không bao giờ hồi sinh: không tạo nháp mới, không rollback.
- **Điểm dừng thử (fail point)**: chỉ bản debug đọc `RAG_HUB_FAILPOINT` (`after_claim`, `after_index`, `during_activation`) và thoát với mã 86. Bản release bỏ qua biến này. Test và `smoke-revisions.ps1` dùng nó để chứng minh không bao giờ phục vụ snapshot dở.
- **Đồng hồ thử**: chỉ bản debug có `AppState::set_test_clock`. Không route nào chạm tới hàm này. Bản release luôn dùng đồng hồ hệ thống.

### 5. Chia đoạn và chỉ mục

- Chia theo heading Markdown, rồi theo khối cách nhau bởi dòng trống. Code fence giữ nguyên khối. Mỗi chunk tối đa 1200 byte và không cắt giữa ký tự UTF-8.
- Locator là dòng, đếm từ 1. CRLF và LF cho cùng một số dòng.
- `source_text` là chuỗi con nguyên văn: không chứa dòng tiêu đề, không có ký tự xuống dòng cuối. `index_text` có thêm đường dẫn và đường mục. Mã kỹ thuật nằm ở một cột riêng, giữ dấu câu và hoa thường, nên `PAY-409`, `PAY.409` và `PAY-4090` là ba mã khác nhau.
- FTS5 có ba cột: heading, body đã gấp chữ, mã. Cột gấp chữ dùng NFD, bỏ dấu và ánh xạ đ→d.
- Chunk set gắn với revision. Đổi tiêu đề cha chỉ đổi các chunk của chính nó.

### 6. Tìm kiếm: BM25F trên phạm vi (lệch so với `bm25()` của PLAN K02)

- Phạm vi đọc được tính **trước** khi lấy ứng viên: thành viên, grant của tài liệu hạn chế, kênh, tài liệu còn active, đầu khớp snapshot active. FTS5 chỉ trả ứng viên nằm trong các chunk set được phép.
- **Không dùng `bm25()` của FTS5.** Hàm đó lấy thống kê của cả bảng, gồm project khác và tài liệu bị cấm, nên thứ tự kết quả của người đọc có thể phụ thuộc vào văn bản họ không được đọc. Thay vào đó, Hub tự tính BM25F với `N`, tần suất tài liệu và độ dài trung bình đếm trên chính phạm vi. Trọng số: heading 5, body 1, mã 10; k1 = 1.2; b = 0.75; IDF không âm. Hòa điểm thì xếp theo đường dẫn rồi thứ tự chunk.
  - Hệ quả: thêm hoặc bớt tài liệu cấm không làm đổi bất cứ thứ gì người đọc thấy. Test có ca đối chứng (`ranking_statistics_come_only_from_the_callers_scope`).
  - Chi phí: chấm điểm trong Rust trên tập ứng viên. Đủ cho quy mô pilot; đo lại ở L13 và E02.
- Truy vấn thô không bao giờ thành cú pháp FTS: Hub chỉ dựng biểu thức từ token đã trích. Truy vấn tối đa 512 ký tự và 32 term. `k` mặc định 3, tối đa 10. Trích đoạn tối đa 520 ký tự và là chuỗi con nguyên văn.
- `mode = hybrid` khi chưa có model: trả kết quả từ khóa, kèm cảnh báo `hybrid_unavailable`.

### 7. Hiệu lực quy định

- Quan hệ `supersedes` và `requires` do admin duyệt qua fixture quản trị (`rules::approve`). Từ L12, người dùng khai và duyệt chúng bằng hồ sơ tài liệu ([ADR 0014](0014-knowledge-profiles.md)). Mỗi quan hệ có khóa quy tắc, phạm vi, khoảng thời gian UTC `[from, to)` và nguồn (`approved` hoặc `migrated`).
- Hub từ chối các trường hợp sau: vòng `requires`, đích ở project khác, ngoại lệ chưa công bố, chồng khoảng thời gian mà không có `supersedes`. Xung đột đã biết bị chặn khi duyệt và khi kích hoạt.
- **Quan hệ gắn ở mức tài liệu**, tức là đầu đang công bố. Chưa gắn với vùng dòng hay revision cụ thể. Đủ cho pilot vì mỗi file mang một quy định; tách mức vùng nếu L12 cần.
- Search chọn bản còn hiệu lực trước khi xếp hạng:
  - Bản thay thế chưa tới ngày hoặc chỉ là nháp không tính.
  - Bản thay thế bị cấm trên kênh: không trả bản cũ, cũng không lộ bản mới.
  - Một nhóm `requires` đi cùng nhau hoặc không trả gì. Nếu mất quyền xem ngoại lệ thì ẩn cả nhóm.
  - Nhóm vượt `k` trả `insufficient_evidence` kèm `truncated`.
  - Dữ liệu di trú còn xung đột trả `conflict` cùng hai nguồn.

### 8. Đọc bằng chứng: `get_chunk`, cursor, `status`

- `GET P/snapshots/{snapshot}/chunks/{chunk}` kiểm theo thứ tự: định dạng id, quyền, chunk, vị trí của chunk trong snapshot.
  - Chunk không đọc được (bị cấm, đã thu hồi, hết hiệu lực, thuộc project khác, hoặc chưa từng có) đều nhận cùng một `404`.
  - `409 stale_snapshot` chỉ trả cho người vẫn còn đọc được tài liệu.
- Mỗi lần trả một cửa sổ tối đa 16 KiB, kết thúc sau dấu xuống dòng cuối cùng trong cửa sổ và không cắt giữa ký tự UTF-8.
- **Cursor** có dạng `offset.expiry.hmac`.
  - HMAC-SHA256 được viết trên `sha2` và kiểm bằng test vector RFC 4231.
  - Cursor gắn với project, người gọi, kênh, snapshot, revision và chunk. Hạn 600 s.
  - Khóa được sinh ngẫu nhiên lúc Hub khởi động và **chỉ nằm trong bộ nhớ**. Sau khi Hub khởi động lại, mọi cursor cũ trả `invalid_cursor` và client phải tìm lại.
  - Route chỉ nhận một tham số `cursor`. Tham số lạ trả `unknown_parameter`.
- **Kiểm lại trước khi trả**: search và get tính lại phạm vi ngay trước khi gửi phản hồi.
  - Search chạy lại tối đa 3 lần. Nếu vẫn lệch thì trả `stale_snapshot`.
  - Get trả `404`.
  - Nhờ vậy, quyền bị thu hồi giữa lúc truy vấn và lúc trả lời không để lọt dữ liệu.
- `GET P/status`:
  - Snapshot, `fresh` (không còn job chờ trên tài liệu trong phạm vi), số tài liệu và chunk tính theo phạm vi.
  - `modes = ["keyword"]`, `embedding = null`.
  - `contract = rag-studio/retrieval@1` và `capabilities`.
  - Cảnh báo `no_snapshot` hoặc `publish_pending`. Không có số liệu vận hành.
- Citation là URL của Hub cộng đường dẫn logic. Đường dẫn trên máy A bị từ chối (`path_outside_project`).

### 9. JSON dùng chung và bộ chấm

- `rag_search::wire` định nghĩa JSON của search, chunk và status. REST dùng từ L03, MCP dùng từ L06, nên hai kênh không thể lệch nhau về hình dạng.
- `rag-eval` đọc `docs/quality/seed-manifest.json`. Manifest có `deny_unknown_fields` và mọi tham chiếu đều được kiểm. Bộ chấm trả mã lý do theo thứ tự cố định: `WRONG_STATUS`, `MISSING_GROUP:G`, `WRONG_LOCATOR`, `STALE_REVISION`, `FORBIDDEN_SOURCE`, `LEAK`, `RANK`, `TITLE_ALTERED`, `EXCERPT_TOO_LONG`, `OVER_BUDGET`.
  - So khớp sau khi chuẩn hóa NFC. Mã kỹ thuật chỉ khớp khi có ranh giới.
  - Tiêu đề phải giữ nguyên chuỗi hoặc là một đoạn trong `section_path`.
- Baseline đã ghi: 13/15 probe đạt. R09 và R10 trượt ở bẫy ngưỡng; xử lý ở L07.

## Hệ quả

- Cổng L03 kiểm được mà không có model:
  - `cargo test`: service, REST, tiến trình thật và bộ chấm.
  - `scripts/smoke-revisions.ps1`: binary thật, REST loopback, data root trống, kill/restart, fail point.
- Thứ tự kết quả không phụ thuộc vào văn bản bị cấm. Đổi lại, Hub phải tự chấm điểm, nên hiệu năng phải đo ở L13.
- Khởi động lại Hub làm mất mọi cursor đang dở. Client tìm lại, không mất dữ liệu.
- Editor biết đường dẫn đã bị chiếm (mục 2).
- Quan hệ quy định chỉ ở mức tài liệu (mục 7).

## Chưa xác minh

- LAN thật giữa A, B và H (L04, [V04](../implementation/STATUS.md#blockers)). Kênh cloud thật và MCP (L05, L06, L09). Ở L03 kênh cloud chỉ giả lập ở service.
- Cache truy vấn: chưa có. Khi thêm cache ở L08 phải giữ nguyên các bất biến của mục 6–8.
- Hiệu năng BM25F trên kho lớn (L13, E02).
