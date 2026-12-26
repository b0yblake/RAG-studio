# ADR 0014 · Hồ sơ tri thức, lịch sử và khôi phục

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đã duyệt** bởi người dùng 2026-12-26T16:10+07:00 ([STATUS D38](../implementation/STATUS.md#blockers)). Soạn bởi Claude Code (S005, L12). Muốn đổi quyết định thì viết ADR mới. |
| Ngày | 2026-12-26 (S005) |
| Nguồn | [PLAN.md L12](../../PLAN.md#l12), [K03](../../PLAN.md#k03), [CS329Z L12](../../CS329Z-PHASES.md#l12) |
| Liên quan | [ADR 0005](0005-documents-and-search.md) (phiên bản, hiệu lực) · [ADR 0006](0006-web-library-and-sync.md) (thư viện Web) · [ADR 0007](0007-device-pairing-and-ai-read.md) (kênh AI) · [API](../api/knowledge.md) · [Hướng dẫn](../user/knowledge.md) · [UAT](../uat/knowledge.md) |

## Bối cảnh

Từ L03, Hub chọn được quy định đang có hiệu lực khi quản trị đã khai báo quan hệ thay thế và ngoại lệ. Nhưng quan hệ đó chỉ nhập được bằng công cụ thử nghiệm. Người viết quy định không có chỗ ghi ai phụ trách, nguồn ở đâu, áp dụng từ lúc nào. Khi AI trả lời sai vì nguồn cũ, cũng chưa có đường đi từ lỗi tới một tài liệu được duyệt.

## Quyết định

### 1. Thông tin quản lý nằm trong hồ sơ, không nằm trong văn bản

- Mỗi tài liệu có nhiều nhất một hồ sơ đã duyệt. Hồ sơ gồm loại (`business`, `api`, `adr`, `bug`, `uat`), mã, phạm vi, người phụ trách, nguồn, test liên quan, khoảng hiệu lực UTC `[từ, đến)`, tài liệu bị thay, ngoại lệ bắt buộc và nguồn đã đối chiếu.
- Hub không đọc các thông tin này từ nội dung tài liệu. Một câu trong file không thể tự làm file đó có hiệu lực hay thay một quy định khác.
- Mẫu trong `templates/` chỉ có phần thân bài. Chép lại ngày hiệu lực vào thân bài sẽ tạo ra hai nguồn, và chúng sẽ lệch nhau.
- Tài liệu không có hồ sơ vẫn dùng như trước: công bố xong là tìm thấy ngay. Không ai phải phân loại lại kho.

### 2. Người sửa đề xuất, quản trị project duyệt

- Ai sửa được tài liệu thì đề xuất được hồ sơ. Chỉ quản trị project duyệt hoặc từ chối. Từ chối phải có lý do. Quản trị tự duyệt được đề xuất của chính mình; lịch sử ghi cả hai tên.
- Mỗi tài liệu có tối đa một đề xuất đang chờ. Mọi thao tác phải nêu đúng ETag người đó đã thấy. Hai người cùng sửa thì người sau được báo, không ghi đè.
- Hub kiểm tra lúc đề xuất và kiểm lại toàn bộ lúc duyệt: mã trùng trong cùng thời gian và phạm vi, hiệu lực sai, vòng lặp, đích đã mất, người phụ trách đã rời project. Mã viết khác hoa thường hoặc dấu so với mã đã có cũng bị từ chối, để một quy định không tách thành hai.
- Hồ sơ được duyệt trở thành phiên bản quy tắc mà search đã dùng từ ADR 0005. Không có đường chọn nguồn thứ hai.
- Duyệt một hồ sơ mới có thể bỏ hoặc lùi quan hệ thay thế, khi đó bản cũ có hiệu lực lại. Màn hình duyệt nói trước điều này và nêu tên bản cũ. Không có đường nào khác làm bản cũ trở lại.
- Hồ sơ cũ, bị từ chối hoặc đã rút được giữ lại và không sửa được.

### 3. Chờ duyệt thì chưa công bố

- Tài liệu tạo từ mẫu không công bố được khi chưa có hồ sơ duyệt (`approval_required`). Tài liệu có đề xuất đang chờ cũng không công bố được bản mới (`approval_pending`). Hub kiểm lúc nhận yêu cầu và lúc kích hoạt.
- Nếu không chặn, một quy định dành cho năm sau sẽ có hiệu lực ngay khi công bố.

### 4. Hồ sơ không làm lộ tài liệu người xem không được thấy

- Tài liệu liên quan mà người xem không có quyền thì không xuất hiện trong hồ sơ. Khi một người sửa đề xuất thay đổi, các quan hệ họ không thấy được giữ nguyên. Một ngoại lệ không bị mất chỉ vì người sửa không nhìn thấy nó.
- Người đọc không biết có đề xuất đang chờ, kể cả qua ETag.
- Trang thư viện nói tình trạng của từng tài liệu bằng đúng phép lọc mà search của người đó dùng. Nếu bản thay bị ẩn với người xem, trang chỉ nói “tạm ẩn khỏi tìm kiếm”.

### 5. Lịch sử dành cho người sửa

- Danh sách bản đã công bố ghi người viết, người công bố, thời điểm. Người đọc chỉ có bản hiện hành.
- Với tài liệu đã thu hồi, quản trị còn thấy danh sách, không ai mở lại nội dung.

### 6. Khôi phục là một bản mới

- “Tạo nháp từ bản này” tạo một nháp trên bản hiện hành và mở phần so sánh. Công bố nháp đó tạo revision kế tiếp, có ghi khôi phục từ bản nào. Không có đường tắt đưa đầu tài liệu lùi lại; Hub không có route `rollback`.
- Quyền xem, chia sẻ kênh và hồ sơ giữ như hiện tại. Không lấy gì của bản cũ ngoài văn bản.
- Nếu người đó đang có nháp khác, Hub từ chối cho tới khi họ nêu đúng nháp cần bỏ.
- Sửa thêm chữ thì nháp không còn là bản khôi phục.

### 7. Lỗi trở thành tài liệu đã đối chiếu

- Hồ sơ loại `bug` bắt buộc có ít nhất một nguồn đã đối chiếu và tên test liên quan. Hub ghi revision của nguồn lúc đề xuất. Nếu nguồn đã đổi trước khi duyệt, phải đối chiếu lại (`checked_source_changed`).
- Trang Web hiện revision đang công bố và một câu mẫu để dán vào Claude Code trong phiên mới. Hub không nhận câu hỏi, câu trả lời hay hội thoại.

### 8. Thu hồi và chia sẻ có trên Web

Quản trị thu hồi tài liệu sau khi ghi lý do và xác nhận. Trang báo trước tài liệu nào sẽ bị ẩn theo và nhắc rằng bản cũ không tự có hiệu lực lại. Chia sẻ từng kênh cloud giữ đúng quy tắc của ADR 0007: mặc định đóng, mở từng tài liệu.

## Điểm xem lại từ ADR 0005

- **Trùng đường dẫn** vẫn trả `path_exists` cho người có quyền tạo, kể cả khi tài liệu kia bị hạn chế. Che đi thì người sửa không hiểu vì sao không tạo được. Giữ nguyên.
- **Quan hệ vẫn ở mức tài liệu.** Mỗi file một quy định. Chưa có nhu cầu thật để tách tới vùng dòng.

## Phương án đã loại

- **Ghi hiệu lực trong front matter của file**: ai sửa được file cũng đổi được hiệu lực mà không qua duyệt.
- **Tự nhận quan hệ từ câu chữ** như “thay cho quy định cũ”: không kiểm chứng được và là đường để tài liệu ra lệnh cho Hub.
- **Cho công bố rồi duyệt sau**: AI đã đọc bản chưa duyệt trong lúc chờ.
- **Đưa đầu tài liệu về revision cũ**: mất dấu lần khôi phục, và client đang giữ revision đó tưởng nguồn chưa đổi.
- **Lưu câu hỏi sai của người dùng làm bằng chứng lỗi**: đưa hội thoại vào kho chung, trái phạm vi của dự án.

## Bằng chứng

- `scripts/smoke-knowledge.ps1 -Profile lab`: hai người trên Edge thật, một người gọi REST và một `rag-mcp.exe` thật, trên một Hub HTTPS loopback.
- `crates/documents/tests/{profiles,history}.rs`, `apps/hub/tests/knowledge_http.rs`, `apps/mcp/tests/workflow.rs`: sáu tình huống K03 với đồng hồ thử, ở REST và cả hai đường MCP.
- Kết quả ghi ở [STATUS](../implementation/STATUS.md#tasks-l12).

## Rủi ro còn lại

- Chưa có người thật dùng thử, chưa chạy với Claude Code thật và chưa chạy trên hai máy ([UAT](../uat/knowledge.md)).
- Hub không kiểm nội dung có đúng với nguồn hay không. Người duyệt chịu trách nhiệm phần này.
- Người sửa có thể biết một mã đã được dùng bởi tài liệu họ không thấy, qua lỗi `rule_conflict`. Lỗi không nêu tài liệu nào.
- Dòng “tạm ẩn khỏi tìm kiếm” cho người đọc biết có một tài liệu liên quan mà họ không dùng được, nhưng không nêu tên hay lý do cụ thể. Tool của AI không nói gì về việc này.
- Khi bản thay bị thu hồi, muốn dùng lại quy định cũ thì phải tạo tài liệu mới có hồ sơ mới. Đây là chủ ý theo K03.
- Loại đã khai không bỏ được. Tài liệu tạo nhầm mẫu thì tạo lại.
- Giờ hiệu lực theo đồng hồ của máy H. Đồng hồ H sai thì quy định đổi sai lúc.
