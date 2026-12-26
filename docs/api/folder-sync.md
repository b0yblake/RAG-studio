# API gửi nháp từ thư mục

Tài liệu này dành cho người bảo trì ứng dụng RAG Studio hoặc viết công cụ gửi nháp khác. Thiết kế: [ADR 0013](../adr/0013-folder-sync.md). Ghép thiết bị, gia hạn token, mã lỗi chung và quy tắc gửi lại giống [API chỉ đọc](read-only.md).

## 1. Credential

Cấp mã bằng `POST /api/v1/pairings` với `purpose: "sync"` và `channel: "internal"`. Người cấp phải là Editor hoặc quản trị project. Thiết bị gửi lại `purpose: "sync"` khi nhận mã; sai mục đích thì ghép bị hủy (`purpose_mismatch`).

Token có dạng `rgu_a_…` và `rgu_r_…`. Nó chỉ dùng được cho hai endpoint dưới đây, gia hạn và tự thu hồi. Dùng ở ba endpoint đọc, hoặc dùng token đọc ở đây, đều trả `403 wrong_credential_purpose`.

## 2. Hỏi trạng thái

`POST /api/v1/projects/{project_id}/sync/compare` với `{paths: […]}`, tối đa 500 đường dẫn. Phản hồi `{files: […]}` cùng thứ tự, mỗi mục có `path` và `standing`:

| `standing` | Nghĩa |
|---|---|
| `free` | Chưa có tài liệu ở đường dẫn này |
| `document` | Có, và người này ghi được. Kèm `document_id`, `head {revision_id, sha256}`, `draft {id, etag, sha256, base_revision_id, state, git?}` là nháp của chính họ |
| `withdrawn` | Đã thu hồi, không nhận nháp mới |
| `not_yours` | Có, nhưng người này không ghi được |

Không có nội dung nào trong phản hồi.

## 3. Lưu một nháp

`POST /api/v1/projects/{project_id}/sync/drafts`

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `path`, `content`, `sha256` | Có | Markdown, TypeScript hoặc JavaScript, UTF-8, tối đa 512 KB. `sha256` của `content` |
| `git` | Không | `{commit, modified?}`. `commit` là mã đầy đủ. Không gửi tên nhánh |
| `document_id` | Khi tài liệu đã có | Bỏ trống để tạo tài liệu mới |
| `base_revision_id` | Khi tạo nháp trên bản đã công bố | Bản công bố mà file dựa vào |
| `draft` | Khi lưu tiếp vào nháp của mình | `{id, etag}` nhận từ lần trước |

Thành công trả `200 {document_id, draft}`. Gửi lại cùng yêu cầu sau khi mất phản hồi sẽ nhận đúng nháp đã tạo.

| Mã | Client nên |
|---|---|
| `409 path_exists`, `409 base_changed`, `412 etag_mismatch`, `409 draft_closed`, `409 publish_in_progress` | Hỏi lại trạng thái rồi để người dùng quyết định. Không tự gửi đè |
| `409 document_withdrawn` | Dừng gửi file này |
| `422 secret_detected` và các mã nội dung khác | Dừng gửi file này cho tới khi nội dung đổi |

Hub ghi audit mỗi lần gửi và mỗi lần từ chối với mã thiết bị, không ghi nội dung. Không có endpoint nào trong nhóm này công bố hay thu hồi tài liệu.
