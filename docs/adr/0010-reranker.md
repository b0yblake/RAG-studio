# ADR 0010 · Reranker cục bộ quyết định thứ tự và bằng chứng của tìm kiếm hybrid

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đã duyệt** bởi người dùng 2026-12-25T20:09+07:00 ([STATUS D25](../implementation/STATUS.md#blockers)). Soạn bởi Claude Code (S005, L07-T04) sau khi người dùng đồng ý đưa reranker int8 vào Hub (D22). Không sửa ngược; đổi quyết định bằng ADR mới. |
| Ngày | 2026-12-25 (S005) |
| Nguồn | [PLAN.md L07](../../PLAN.md#l07), [L13-T03](../../PLAN.md#l13), [K05](../../PLAN.md#k05), mục 7 (p95 hybrid ≤ 2,5 giây), [CS329Z L13](../../CS329Z-PHASES.md#l13), [bge-reranker-v2-m3](https://huggingface.co/BAAI/bge-reranker-v2-m3) |
| Liên quan | [ADR 0009](0009-embedding-models.md) (model embedding, RRF) · [báo cáo K05](../quality/reports/l07-t04-k05.md) · [báo cáo đo thử](../quality/reports/l07-t04-reranker-trial.md) |

## Bối cảnh

Với `multilingual-e5-small`, không ngưỡng nào đạt cả bốn mục tiêu K05 trên tập dev. Điểm tương đồng không tách được "cùng chủ đề" khỏi "có câu trả lời", và câu hỏi tiếng Anh trên tài liệu tiếng Việt bị loại hết. Reranker đọc câu hỏi cùng từng đoạn nên tách được hai nhóm này. PLAN dự kiến thử reranker ở L13-T03; phần bật được kéo sớm về L07 theo D22. Phần tải nhiều người vẫn thuộc L13.

## Quyết định

### 1. Model và cách quản lý

- Dùng `bge-reranker-v2-m3` bản int8 (Apache-2.0, 561 MB). Bản đầy đủ (2,27 GB) vượt hạn thời gian trên CPU laptop.
- Vòng đời giống model embedding ở ADR 0009: `rag-hub reranker import` xem trước, `--apply` để chép và ghi nhận, rồi `publish`, `retire`, `list`. Chỉ nhận tệp cục bộ, kiểm SHA-256 từng tệp, không có mã tải về. Web và REST chỉ công bố hoặc ngừng, và chỉ dành cho Hub operator.
- Mỗi lần nạp, Hub so điểm của model với ba điểm mẫu BAAI công bố. Lệch quá 1,0 thì từ chối (`probe_failed`).
- Manifest khai cả hai ngưỡng (`min_best`, `min_each`). Ngưỡng nằm trong fingerprint, nên đổi ngưỡng là một reranker mới, phải import và công bố lại.
- Bảng `rerankers` (migration 0006), mỗi lúc chỉ một bản `active`. Reranker là **tùy chọn**: không công bố thì tìm kiếm chạy như ADR 0009 và không có cảnh báo.

### 2. Trong một lượt tìm

- Chỉ chạy ở mode hybrid. Reranker nhận **10 đoạn đầu** của RRF, tất cả đã nằm trong phạm vi người gọi được đọc. Đoạn bị cấm không bao giờ tới reranker.
- Khi có reranker, hai nhánh góp ứng viên mà không áp ngưỡng 0,20 và 0,85. Reranker quyết định bằng chứng: đoạn đứng đầu phải đạt **−2,5**, nếu không thì `no_match`; các đoạn còn lại phải đạt **−7**.
- Mỗi đoạn được chấm riêng. Với bản int8, chấm nhiều đoạn chung một batch làm điểm của một đoạn đổi theo các đoạn đi cùng (tới khoảng 0,3). Chấm riêng cho điểm lặp lại được.
- **Câu hỏi gõ không dấu**: model chấm rất thấp cả khi đoạn đúng. Nếu reranker từ chối và câu hỏi không có dấu nào, kết quả RRF với ngưỡng cũ được dùng. Câu tiếng Anh cũng không có dấu, nên cũng theo quy tắc này.
- Điểm không rời Hub: không có trong REST, MCP hay log.

### 3. Thời gian

- Ngân sách **2.200 ms** tính từ đầu request, gồm cả thời gian chờ và embedding câu hỏi. PLAN cho hybrid 2,5 giây ở p95 qua LAN.
- Một luồng giữ model và chấm lần lượt. Tối đa 4 câu hỏi được chờ; câu tiếp theo bị từ chối ngay thay vì chờ tới quá hạn. Việc không còn ai đợi dừng sau đoạn đang chấm.
- Nếu đoạn kế tiếp có nguy cơ quá hạn mà đã có điểm của **ít nhất 8 đoạn**, Hub trả lời bằng các điểm đã có, kèm cảnh báo `rerank_partial`. Mức 8 vẫn đạt K05 trên dev.
- Dưới 8 đoạn thì giữ thứ tự RRF với ngưỡng cũ, kèm cảnh báo:

| Cảnh báo | Nghĩa |
|---|---|
| `rerank_partial` | Đã xếp hạng lại, nhưng 1–2 đoạn cuối chưa được đọc |
| `rerank_timeout` | Quá hạn, giữ thứ tự RRF |
| `rerank_busy` | Hàng đợi đầy, giữ thứ tự RRF |
| `rerank_failed` | Model lỗi hoặc trả điểm không hợp lệ, giữ thứ tự RRF |
| `reranker_unavailable` | Có reranker đã công bố nhưng đang nạp hoặc không nạp được |

- Tìm kiếm không bao giờ lỗi vì reranker. Nhưng thứ tự RRF yếu hơn: câu tiếng Anh có thể nhận `no_match` dù kho có đáp án. Vì vậy mô tả tool MCP dặn AI **tìm lại một lần** khi gặp `no_match` kèm các cảnh báo này, và Web hiện ghi chú.
- Suy luận dùng mọi nhân logic và tắt chế độ quay chờ của ONNX Runtime. Khi dùng 6 trên 8 luồng, có những đợt mỗi đoạn mất gấp đôi thời gian.

### 4. Quyền khi việc chấm mất thời gian

Không có câu lệnh hay transaction DB nào mở trong lúc chấm. Sau khi chấm, Hub xét lại tài khoản, project, tài liệu và cả phiên hoặc credential thiết bị rồi mới trả lời. Thu hồi trong lúc chấm chặn được chính lượt đó.

## Phương án đã loại

- **15 đoạn** (mức tối đa PLAN cho phép): tốt hơn một ca trên dev, nhưng trên kho toàn đoạn dài mọi câu hỏi đều quá hạn. Bộ 45 ca không cho thấy điều này vì đoạn trong đó ngắn; phép thử đầu–cuối mới lộ ra.
- **Luôn dùng điểm chấm dở, bất kể bao nhiêu đoạn**: với 5 đoạn, K05 không đạt (29/36).
- **Đổi sang model embedding lớn hơn**: phải tính lại mọi vector, và chưa có bằng chứng sẽ đạt K05.

## Rủi ro còn lại

- **Nhiều người hỏi cùng lúc.** Trên DEV với 10 đoạn dài, khi 8 câu tới cùng lúc thì chỉ 1 câu được xếp hạng lại; 7 câu còn lại có kết quả RRF kèm cảnh báo. Cần đo và quyết định ở L13-T02.
- **Máy H chưa được đo.** Lệnh import in thời gian của câu hỏi chậm nhất trên chính máy đó và cảnh báo nếu vượt ngân sách.
- Hub cần thêm RAM: đỉnh khoảng 1,7 GB khi giữ cả hai model.
- Ngưỡng −2,5 và −7, và số 10, được chọn khi đã xem tập dev. Chỉ holdout ở L16 cho con số độc lập.
- Kho lớn có thể đẩy nguồn đúng ra ngoài 10 đoạn đầu.

## Kiểm chứng

- `cargo test -p rag-search --test hybrid`: phạm vi quyền, ngưỡng, tối đa 10 đoạn, đủ 8 đoạn, câu không dấu, cảnh báo, không giữ transaction.
- `cargo test -p rag-hub --lib rerank` và `--test embeddings_http`: hạn thời gian, hàng đợi đầy, dừng khi đóng, thu hồi trong lúc chấm, công bố và ngừng qua REST.
- Thử ngược 10 thay đổi phá từng chốt trên: cả 10 bị test bắt.
- `scripts/eval.ps1 -Mode hybrid -Split dev -RequireK05`: K05 bằng đúng đường chạy của Hub.
- `scripts/smoke-models.ps1`: binary thật và model thật từ lúc import tới khi tệp bị sửa, trên loopback của DEV.
