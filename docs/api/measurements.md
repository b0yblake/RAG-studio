# API đo lường và hủy job

Tài liệu này dành cho người bảo trì trang Web hoặc viết công cụ quản trị cho Hub. Thiết kế: [ADR 0015](../adr/0015-load-and-limits.md).

Cả hai endpoint dùng phiên đăng nhập của người dùng. Token của thiết bị và của AI nhận `401 session_required`. `P` là `/api/v1/projects/{project_id}`.

## 1. Số đo của một project

`GET P/measurements`, chỉ dành cho quản trị project. Người khác trong project nhận `403`, người ngoài nhận `404`.

| Trường | Ý nghĩa |
|---|---|
| `counted_seconds` | Số giây từ khi Hub khởi động. Mọi số đếm bắt đầu lại khi Hub khởi động lại |
| `recent` | Thời gian được tính trên tối đa ngần này lượt gần nhất của mỗi hàng |
| `models` | `embedding` và `reranker`: `off`, `loading` (nguội), `ready` (nóng) hoặc `failed` |
| `answers` | Các lượt được trả lời, một hàng cho mỗi kênh, thao tác và chế độ |
| `failures` | Các lượt không được trả lời: `channel`, `tool`, `code`, `calls` |

Mỗi hàng của `answers` có:

| Trường | Ý nghĩa |
|---|---|
| `channel` | `web`, `internal`, `claude_cloud`, `chatgpt_cloud` |
| `tool`, `mode` | `search` với `keyword`, `hybrid`, `vector` hoặc `fallback`; `get_chunk` với `open` hoặc `more`; `status` |
| `calls`, `passages`, `response_bytes`, `query_embeddings` | Tổng số lượt, đoạn, byte đã gửi và vector truy vấn đã tạo |
| `statuses`, `notes` | Số lượt theo kết quả và theo ghi chú, ví dụ `reranked`, `rerank_busy`, `model_loading` |
| `timed`, `steps` | Số lượt được tính giờ, và `{step, p50_ms, p95_ms, max_ms}` của từng bước |

`fallback` là lượt muốn dùng vector nhưng phải lùi về từ khóa. Hàng này tách riêng, đừng cộng vào hybrid khi báo cáo độ trễ.

| Bước | Thời gian của |
|---|---|
| `auth` | Xác thực và kiểm tra ngân sách đọc |
| `queue` | Chờ tới lượt tìm |
| `embedding` | Tạo vector câu hỏi |
| `access` | Đọc quyền, snapshot và hiệu lực |
| `keyword`, `vector` | Hai nhánh tìm |
| `rerank_queue`, `rerank` | Chờ và chạy xếp hạng lại |
| `other`, `total` | Phần còn lại, và tổng trên Hub |

Hub không biết thời gian mạng và phần việc của máy khách. Mỗi phản hồi đọc có header `Server-Timing` với tổng thời gian trên Hub và `X-Request-Id`. `rag-mcp` dùng hai header đó để ghi riêng thời gian mạng vào stderr.

Số đo không chứa câu hỏi, nội dung, đường dẫn, người hỏi hay mã yêu cầu.

## 2. Hủy một job

`POST P/jobs/{job_id}/cancel`, không cần body. Cần `Origin` và `X-CSRF-Token` như các endpoint ghi khác. Người đã tạo job hoặc quản trị project được hủy.

| Trả về | Nghĩa |
|---|---|
| `200 {job}` với `state: "cancelled"` | Đã hủy, hoặc đã hủy từ trước. Bản đang công bố không đổi, nháp mở lại |
| `409 job_finished` | Job đã xong trước khi kịp hủy |
| `409 job_not_cancellable` | Job thu hồi. Tài liệu đã ngừng hiển thị từ lúc nhận yêu cầu |
| `404 not_found` | Không có job này, hoặc người gọi không được thấy |

Gửi lại yêu cầu hủy là an toàn. Job bị hủy có `error_code: "cancelled_on_request"`.
