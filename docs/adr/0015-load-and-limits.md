# ADR 0015 · Nhiều người dùng cùng lúc: đo, xếp lượt, giới hạn và reranker

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đã duyệt** bởi người dùng 2026-12-26T19:43+07:00 ([STATUS D41](../implementation/STATUS.md#blockers)). Soạn bởi Claude Code (S005, L13). Muốn đổi quyết định thì viết ADR mới. |
| Ngày | 2026-12-26 (S005) |
| Nguồn | [PLAN.md L13](../../PLAN.md#l13), mục 7.2, [K05](../../PLAN.md#k05), [K06](../../PLAN.md#k06), [CS329Z L13](../../CS329Z-PHASES.md#l13) |
| Liên quan | [ADR 0010](0010-reranker.md) (reranker) · [ADR 0011](0011-index-runs-and-read-budget.md) (ngân sách đọc) · [Báo cáo đo](../quality/reports/l13-load.md) · [API đo lường](../api/measurements.md) · [UAT](../uat/load.md) |

## Bối cảnh

Tới L12, Hub chỉ được đo với một người. Lần đo tải đầu tiên có 10 client đọc 10.113 đoạn trong lúc quản trị công bố liên tục. Kết quả không đạt: tìm ở chế độ `auto` mất 6,5 giây ở p95, 18 trên 100 câu nhận lỗi, và một client mở nhiều câu cùng lúc làm người khác phải chờ 6 giây.

Số đo từng bước cho thấy chỗ nghẽn là bước tìm từ khóa và tìm vector. Reranker không phải nguyên nhân chính như dự đoán ban đầu.

## Quyết định

### 1. Đo từng bước, không giữ nội dung

- Mỗi lượt đọc được tính thời gian xác thực, chờ tới lượt, tạo vector câu hỏi, kiểm tra quyền, tìm từ khóa, tìm vector, chờ và chạy reranker. Hub giữ tối đa một số lượt gần nhất cho mỗi hàng, trong bộ nhớ.
- Lượt lùi về từ khóa là một hàng riêng, không gộp với hybrid. Lượt bị từ chối nằm ở bảng riêng. Nhờ vậy, từ chối nhanh không làm số p95 đẹp lên.
- Không lưu câu hỏi, nội dung, người hỏi hay mã dấu vết trong số liệu. Chỉ quản trị project xem được số của project mình.

### 2. Tìm nhanh hơn, kết quả giữ nguyên

- Bước xếp hạng chỉ đọc số đếm từ. Văn bản của đoạn chỉ được đọc khi đoạn đó có khả năng được trả về.
- Hub giữ vector của các tài liệu vừa được tìm trong bộ nhớ, tối đa 128 MiB. Kho 10.113 đoạn chiếm khoảng 16 MB. Tập không ai dùng trong 10 phút sẽ bị bỏ.
- Bộ nhớ này không quyết định ai được xem gì. Mỗi lượt tìm vẫn đọc quyền, snapshot và phiên bản từ cơ sở dữ liệu, rồi mới lấy vector của đúng những tài liệu đó.
- Kết quả giống từng byte với bản trước trên 320 câu trả lời đối chiếu.

### 3. Xếp lượt theo người

| Mức | Giá trị | Lý do |
|---|---|---|
| Lượt chạy cùng lúc trên Hub | Nửa số nhân logic, từ 2 đến 8 | Phần còn lại cho model, việc công bố và các lượt đọc nhỏ |
| Lượt đang chạy của một người | 2 | Đủ cho hai cửa sổ hoặc hai tác vụ phụ của một AI |
| Lượt đang chờ của một người | 6 | Cộng với 2 lượt chạy là 8, bằng giới hạn sẵn có của một kết nối MCP |
| Lượt đang chờ của cả Hub | 32 | Hàng đợi hữu hạn |
| Chờ tới lượt | 3 giây | Lâu hơn thì người hỏi đã bỏ đi |
| Chạy sau khi tới lượt | 10 giây | Chặn một câu hỏng chiếm chỗ mãi |

- Tính theo **người**, không theo thiết bị. Ghép thêm máy không được thêm phần.
- Người đã đủ hai lượt thì bị vượt qua, không chặn hàng. Trong lúc chờ reranker, lượt tìm nhường chỗ cho lượt kế tiếp.
- Client đóng kết nối thì Hub dừng việc đang làm cho câu đó.
- Quá tải có mã riêng: `search_busy` (503, gửi lại được) và `search_timeout` (504, không tự gửi lại). Không mã nào được hiểu là “kho không có tài liệu”.

### 4. Giữ các mức đọc của ADR 0011

120 lượt mỗi phút cho một kết nối, 240 lượt mỗi phút cho một người và 1 MiB mỗi phút đều **giữ nguyên**. Trong bài đo, một client hỏi 100 câu liền trong 6 giây vẫn được trả lời đủ. Chỉ client gửi quá 120 câu trong một phút mới phải chờ, đúng với mục đích của mức đó. Các mức này không còn là tạm.

### 5. Công bố nhường cho người đang hỏi

Việc tạo vector sau khi công bố chia thành phần nhỏ. Giữa hai phần, nếu có người đang tìm thì chờ tối đa 0,25 giây rồi làm tiếp. Việc này chậm đi nhưng không bao giờ dừng hẳn.

### 6. Hủy được job đang chờ

Người yêu cầu hoặc quản trị project hủy được một lượt công bố hay đồng bộ chưa hoàn tất. Bản đang công bố không đổi, nháp mở lại. Thu hồi tài liệu thì không hủy được: quyền đã bị cắt ngay khi yêu cầu, job chỉ còn phần dọn dẹp.

### 7. Giữ reranker

- Đo cùng snapshot, cùng vector câu hỏi, trên tập dev đã khóa: MRR@5 tăng từ 0,708 lên 0,944, Hit@5 từ 26 lên 34 trên 36, Complete@3 từ 25 lên 34, nhận nhầm giảm từ 2 xuống 0. Số byte trả về không tăng. PLAN đòi MRR@5 tăng ít nhất 0,02.
- Giữ 10 ứng viên và hạn 2,2 giây của ADR 0010. PLAN cho phép tới 15.
- **Thay đổi so với ADR 0010:** Hub ước tính thời gian chấm từ các câu vừa chấm. Câu chắc chắn không kịp thì trả ngay thứ tự RRF kèm `rerank_busy`, thay vì chờ hết hạn rồi mới trả cùng thứ tự đó.

### 8. Khóa cấu hình truy xuất

Mọi giá trị quyết định đoạn nào được trả về nằm trong `tests/eval/retrieval-config.json`: cách chia đoạn, trọng số, ngưỡng, số ứng viên, model và hash của chúng. Một test so file này với mã nguồn. Đổi một giá trị thì test hỏng cho tới khi đo lại. File được khóa trước khi mở tập giữ kín.

## Hệ quả

- Khi 10 người hỏi liên tục không nghỉ, máy DEV chỉ xếp hạng lại được khoảng một phần tư số câu. Các câu còn lại có thứ tự RRF kèm cảnh báo. Câu trả lời khi đó kém hơn: trên tập dev, RRF tìm thấy 26 trên 36 thay vì 34. Máy H nhanh hơn sẽ giảm phần này; cần đo trên máy thật.
- Trong vài giây sau mỗi lần công bố, project đó tìm bằng từ khóa cho tới khi vector mới xong (`embedding_pending`). Hành vi này có từ ADR 0009.
- Sau khi Hub khởi động lại, câu hỏi đầu tiên trên một kho lớn chậm hơn một chút vì phải đọc vector vào bộ nhớ.

## Phương án đã loại

- **Chỉ mục vector gần đúng hoặc tiện ích SQLite khác:** với 10.000 đoạn, so hết mất khoảng 10 ms. Kết quả gần đúng còn làm khó việc lọc quyền trước khi chọn.
- **Lưu lại câu trả lời của các câu hỏi giống nhau:** dễ trả bản cũ hoặc sai quyền, và phải giữ câu hỏi của người dùng.
- **Một hàng đợi chung, ai đến trước chạy trước:** một client mở nhiều câu sẽ chiếm cả hàng.
- **Tắt reranker khi đông người:** mất phần chất lượng lớn nhất ngay cả lúc còn thời gian.
- **Tăng hạn trả lời của reranker:** vượt mục tiêu 2,5 giây của PLAN.
