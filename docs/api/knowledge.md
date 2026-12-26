# API hồ sơ, lịch sử và khôi phục

Tài liệu này dành cho người bảo trì trang Web hoặc viết công cụ quản trị cho Hub. Thiết kế: [ADR 0014](../adr/0014-knowledge-profiles.md).

Mọi endpoint dưới đây dùng phiên đăng nhập của người dùng. Token của thiết bị và của AI không dùng được. Yêu cầu ghi cần `Origin` và `X-CSRF-Token` như các endpoint ghi khác. `P` là `/api/v1/projects/{project_id}`.

## 1. Hồ sơ

`GET P/documents/{id}/profile` trả hồ sơ người gọi được thấy, kèm `ETag`.

| Trường | Ý nghĩa |
|---|---|
| `kind` | Loại của tài liệu, `null` nếu là tài liệu thường |
| `approved`, `proposed`, `history` | Hồ sơ đang dùng, đề xuất đang chờ, các hồ sơ trước. Hai trường sau chỉ có cho người sửa được tài liệu |
| `standing` | `in_effect`, `scheduled`, `expired`, `replaced`, `withheld`; `null` khi chưa công bố hoặc chưa có hồ sơ |
| `replaced_by` | `{id, path, from, published}` của tài liệu thay nó |
| `required_by` | Tài liệu dùng nó làm ngoại lệ |
| `can_propose`, `can_decide` | Việc người gọi được làm |

`PUT P/documents/{id}/profile` gửi một đề xuất, với `If-Match` là ETag vừa đọc.

| Trường | Bắt buộc | Ý nghĩa |
|---|---|---|
| `kind` | Có | `business`, `api`, `adr`, `bug`, `uat` |
| `code` | Có | 2–40 ký tự chữ không dấu, số, `.`, `_`, `-` |
| `scope`, `source` | Có | Phạm vi áp dụng; nguồn của tri thức, tối đa 1000 ký tự |
| `effective_from` | Có | UTC, `YYYY-MM-DDTHH:MM:SSZ` |
| `effective_to` | Không | UTC. Tài liệu có hiệu lực trước thời điểm này |
| `owner_id` | Không | Bỏ trống là người gửi. Chỉ quản trị giao cho người khác |
| `tests` | Với `bug` | Tên test hoặc ca UAT |
| `supersedes` | Không | ID tài liệu bị thay, cùng mã và phạm vi |
| `requires`, `checked` | `checked` với `bug` | ID tài liệu đã công bố, mỗi loại tối đa 20 |

`POST P/documents/{id}/profile/decision` với `If-Match` và `{decision, reason?}`. `decision` là `approve`, `reject` (cần `reason`) hoặc `cancel`. Hai loại đầu dành cho quản trị project.

Cả ba endpoint trả cùng một dạng phản hồi.

## 2. Tạo tài liệu từ mẫu và công bố

`POST P/documents` nhận thêm `kind`. Tài liệu có `kind` cần hồ sơ được duyệt trước khi công bố.

`POST P/documents/{id}/publish` có thể trả `409 approval_required` hoặc `409 approval_pending`. Một job đã nhận cũng có thể kết thúc ở `conflict` với hai mã này trong `error_code`, nếu có đề xuất gửi sau lúc yêu cầu công bố.

## 3. Lịch sử và khôi phục

`GET P/documents/{id}/revisions` liệt kê tối đa 200 bản mới nhất: `revision_id`, `number`, `state`, `author_name`, `publisher_name`, `published_at`, `source`, `restored_from?`, `git?`. Kèm `head_revision_id` và `total`. Nội dung của từng bản mở riêng bằng `GET P/documents/{id}/revisions/{revision_id}/source`.

`POST P/documents/{id}/drafts` với `{from_revision_id}` tạo nháp từ một bản trước. Không gửi cùng `content`. Nếu người gọi đang có nháp khác, Hub trả `409 draft_exists`; gửi lại với `discard_draft` là ETag của nháp muốn bỏ. Công bố nháp này như mọi nháp khác.

## 4. Danh sách tài liệu

Mỗi hàng của `GET P/documents` có thêm `kind`, `profile` (mã, phạm vi, người phụ trách, hiệu lực, `approved`, `pending`, `standing`) và `channels` cho quản trị project. ETag của danh sách đổi khi `standing` đổi, nên client đang hỏi định kỳ nhận ra mốc hiệu lực mà không cần lần công bố nào.

## 5. Mã lỗi

| Mã | Client nên |
|---|---|
| `412 etag_mismatch`, `428 precondition_required` | Đọc lại hồ sơ, để người dùng xem bản mới rồi làm lại. Không tự gửi đè |
| `409 rule_conflict` | Nói rằng mã đã có tài liệu khác trong cùng thời gian. Người dùng chọn tài liệu bị thay hoặc sửa mã |
| `409 rule_key_spelling` | Viết mã và phạm vi giống tài liệu đã có |
| `409 replaced_has_other_code`, `rule_ambiguous`, `rule_cycle`, `rule_target_not_found`, `rule_dependency_unapproved`; `400 checked_itself` | Sửa quan hệ |
| `409 rule_exists`, `rule_several` | Tài liệu đã mang quy định khác từ dữ liệu cũ. Tách thành các file riêng |
| `409 owner_not_member`, `400 owner_not_member` | Chọn người phụ trách còn trong project |
| `409 no_proposal`, `document_withdrawn` | Đọc lại. Đề xuất đã được xử lý hoặc tài liệu đã thu hồi |
| `409 checked_source_changed`, `checked_not_published` | Đối chiếu lại với bản đang công bố rồi đề xuất lại |
| `400 checked_required`, `tests_required`, `source_required`, `reason_required` | Điền phần thiếu |
| `400 invalid_effective_time`, `invalid_effective_range`, `invalid_code`, `invalid_scope`, `invalid_kind`, `invalid_text`, `invalid_rule_key` | Sửa giá trị |
| `403 owner_needs_admin`, `role_required` | Nhờ quản trị project |
| `409 already_head`, `draft_exists`, `publish_in_progress` | Xem mục 3 |
| `400 content_or_revision` | Gửi `content` hoặc `from_revision_id`, không gửi cả hai |
