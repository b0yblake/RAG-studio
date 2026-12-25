# ADR 0009 · Model embedding nạp từ tệp cục bộ đã kiểm SHA-256

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đã duyệt** bởi người dùng 2026-12-25T20:09+07:00 ([STATUS D25](../implementation/STATUS.md#blockers)). Soạn bởi Claude Code (S005, L07-T01), áp dụng từ L07. Không sửa ngược; đổi quyết định bằng ADR mới. |
| Ngày | 2026-12-24 (S005) |
| Nguồn | [PLAN.md L07](../../PLAN.md#l07), 4.2 (`mode`, `mode_used`), 7.3 (model lỗi vẫn tìm từ khóa), [K05](../../PLAN.md#k05), [CS329Z L07](../../CS329Z-PHASES.md#l07), [fastembed 8.1.1](https://docs.rs/fastembed/8.1.1), [ort 2.0.0-rc.15](https://docs.rs/ort/2.0.0-rc.15), [multilingual-e5-small](https://huggingface.co/intfloat/multilingual-e5-small) |
| Liên quan | [ADR 0004](0004-hub-windows-layout.md) (data root) · [ADR 0005](0005-documents-and-search.md) (chunk, search) · [STATUS L07](../implementation/STATUS.md#tasks-l07) · D18 trong sổ (được phép tải model về DEV) |

## Bối cảnh

L07 thêm nhánh vector cho tìm kiếm. Model chạy tập trung ở H, máy khách không giữ model hay vector. PLAN yêu cầu kiểm license, SHA-256, tokenizer, prefix, pooling và số chiều; import offline có preview; công bố sau khi xác minh. Model thật phải nạp được sau restart khi không có Internet. Hash sai, thiếu runtime, NaN hay lệch số chiều phải bị phát hiện. Không gửi chuỗi tài liệu ra ngoài.

## Quyết định

### 1. Không có mã tải về trong Hub

- Crate mới `crates/models` (`rag-models`) dùng `fastembed` 8.1.1 với `default-features = false` và các feature `onnx`, `ort-load-dynamic`, `fancy-regex`. Không có `hf-hub`, tức không có mã tải model. Không có `ort-download-binaries`, tức build không tải binary.
- `ort` 2.0.0-rc.15 dùng `load-dynamic`. Hub chỉ nạp `onnxruntime.dll` sau khi SHA-256 của file khớp manifest. Nếu tạo session khi chưa nạp runtime, `ort` sẽ tự tìm DLL theo `PATH` hoặc `ORT_DYLIB_PATH`. Code không có đường nào tạo session trước bước nạp có kiểm tra đó.
- `cargo tree -p rag-models -e normal` không có hf-hub, ureq, reqwest, hyper, thư viện TLS hay tokio (108 crate, đo 2026-12-24).
- `fancy-regex` là regex viết bằng Rust thuần. Tokenizer XLM-R (của E5) cần nó cho bước tách từ. Nếu thiếu, nạp model báo `model_load_failed`.

### 2. Manifest và fingerprint

- `rag-studio/model@1` khai báo: tên, nguồn, revision, license, số chiều, giới hạn token, pooling (`mean` hoặc `cls`), `normalize` (bắt buộc `true`), prefix query và passage, cùng SHA-256 của đúng 5 file (`model.onnx`, `tokenizer.json`, `tokenizer_config.json`, `special_tokens_map.json`, `config.json`). Trường lạ bị từ chối, để một lỗi gõ không tắt được phép kiểm.
- `rag-studio/runtime@1` khai báo phiên bản, nền tảng, license và SHA-256 của `onnxruntime.dll`.
- License được chấp nhận: MIT, Apache-2.0, BSD-3-Clause. License khác cần ADR mới.
- `fingerprint` là SHA-256 của chuỗi pipeline (`rag-embed-v1`), hash các file, pooling, chuẩn hóa, số chiều, giới hạn token và hai prefix. ID model là `m` cộng 31 ký tự đầu của fingerprint. Mọi thay đổi có thể đổi vector của cùng một đoạn văn đều đổi fingerprint, nên vector của hai model không thể trùng khóa.
- Manifest mẫu có hash thật nằm ở `docs/models/`. Bản thân file model **không** nằm trong repo.

### 3. Import hai bước bằng console trên H

- `rag-hub model import --model-dir … --runtime-dir … [--manifest …] [--runtime-manifest …]` là bước preview. Lệnh kiểm mọi hash, nạp runtime, tạo session và chạy probe. Không ghi gì, không tạo data root.
- Thêm `--apply` thì lệnh giữ khóa data root (Hub phải dừng), chạy lại preview, chép file vào `models/<id>/model` và `models/<id>/runtime` qua một thư mục tạm, kiểm lại bản chép, rồi ghi model ở trạng thái `verified`. Import lần hai cùng model không đổi gì.
- `model publish <id>` nạp model từ data root, kiểm theo hash đã ghi trong DB, rồi mới chuyển sang `active`. Model `active` trước đó chuyển sang `retired`. Có `model retire <id>` và `model list`.
- Web và REST không nhận file model. Operator chỉ xem, công bố và ngừng dùng qua `GET /api/v1/admin/models`, `POST …/{id}/publish` và `POST …/{id}/retire`. Các route này cần phiên của Hub operator và có kiểm Origin/CSRF. Thao tác được ghi audit, cả khi bị từ chối hoặc lỗi.
- **Probe** chạy ở mọi lần nạp: một câu query, một đoạn liên quan và một đoạn không liên quan, viết bằng tiếng Việt. Probe kiểm số chiều, vector hữu hạn, chuẩn khác 0 (sau đó chuẩn hóa về 1), hai đầu ra khác nhau, và đoạn liên quan có cosine cao hơn đoạn không liên quan. Probe là phép thử khói, không phải phép đo chất lượng; chất lượng đo ở L07-T04.

### 4. Bảng, trạng thái và một model active

- Migration 0005 bỏ bảng `vectors` của 0001. Bảng này không có project và chưa từng được ghi.
- Migration thêm `embedding_models` (`verified`, `active`, `retired`, có unique index để mỗi lúc chỉ một model `active`; lưu cả hai manifest) và `embeddings`. Khóa của `embeddings` là project, model và `input_key`; vector là f32 little-endian. Bảng `embeddings` không lưu revision, đường dẫn hay ACL: những thứ này nằm ở chunk và được quyết định ở mỗi request. L07-T02 thêm `chunk_embeddings` (mục 6).
- Mỗi tiến trình chỉ có một runtime ONNX (`ort` giữ nó ở dạng global). Nạp một DLL khác trong cùng tiến trình trả `runtime_failed` và yêu cầu khởi động lại. Không âm thầm dùng lại DLL cũ.

### 5. Khi Hub khởi động: model lỗi thì vẫn tìm bằng từ khóa

- Hub mở store, báo sẵn sàng, rồi nạp model `active` trong nền. Trong lúc nạp, và khi nạp lỗi, Hub vẫn phục vụ; tìm kiếm chỉ dùng từ khóa (`modes: ["keyword"]`). Operator thấy mã lỗi ổn định, ví dụ `hash_mismatch`, `file_missing`, `runtime_missing`, `runtime_failed`, `dimension_mismatch`, `probe_failed`.
- Một file bị sửa trong data root sẽ bị phát hiện ở lần nạp kế tiếp, vì Hub kiểm theo manifest lưu trong DB chứ không theo file JSON nằm cạnh model.
- Từ L07-T03, `mode_used` trong kết quả search ghi chế độ thực chạy. Lượt chạy keyword do fallback không bao giờ được ghi là hybrid.

### 6. Job embedding (L07-T02)

- Bảng `chunk_embeddings` nối mỗi chunk với khóa vector của nó theo từng model. Khóa tái dùng là `sha256(fingerprint, chunker, NFC(index_text))`, tính trong một project. Vì vậy đổi số revision, đổi kênh hay nhãn ACL không tạo vector mới; đổi tên mục cha chỉ tính lại các chunk dưới mục đó.
- Worker nền trong Hub embed theo batch 32 **ngoài** transaction ghi, rồi ghi trong một transaction ngắn sau khi kiểm lại model vẫn `active`. Nếu model đổi giữa chừng, batch bị bỏ và không lưu gì.
- Bộ đếm `GET /api/v1/admin/models` → `embedding`: số embedding tài liệu, số dùng lại, số batch, số batch bị bỏ, số chunk còn chờ. Embedding truy vấn đếm riêng (`query_embeddings`, `query_failures`).

### 7. Hybrid và fallback (L07-T03)

- Hub tính vector truy vấn bằng model đang nạp (ngoài luồng async), rồi chuyển vector cho `rag-search`. `rag-search` không phụ thuộc `rag-models` hay ONNX: nó tự giải mã vector f32 đã lưu, giữ đúng kiểm tra phụ thuộc của L03.
- **Nhánh vector**: cosine chính xác (tích vô hướng của vector đơn vị) với mọi chunk **trong phạm vi người gọi** có vector của cùng model. Bỏ chunk dưới ngưỡng tương đồng. Lấy tối đa 30. Phạm vi được quyết định trước, nên tài liệu bị cấm không chiếm chỗ trong top 30.
- **Ngưỡng tương đồng** chặn việc trả “đoạn gần nhất” cho câu hỏi không có căn cứ. Cosine của E5 cao cả với văn bản không liên quan (probe: 0,91 và 0,81), nên ngưỡng tạm là 0,85 và được hiệu chỉnh trên tập dev ở L07-T04.
- **Mã gần giống**: khi truy vấn có mã, nhánh vector bỏ chunk mang mã khác mà không mang mã được hỏi. `PAY-4090` không quay lại cho câu hỏi `PAY-409` chỉ vì gần nghĩa.
- **RRF**: nhánh từ khóa (BM25F trên phạm vi, tối đa 30) và nhánh vector gộp bằng `1/(60 + hạng)`, khử trùng theo chunk; hòa thì xếp theo đường dẫn rồi thứ tự chunk. Chỉ dùng thứ tự. Tổng RRF và độ tương đồng không bao giờ rời Hub; JSON trả về giống hệt khi tìm từ khóa.
- **LAN08**: `auto` chạy hybrid khi model đã nạp, vector truy vấn tính được, và mọi chunk trong phạm vi người gọi đã có vector. Thiếu một điều kiện thì `auto` tìm bằng từ khóa trên snapshot hiện tại, ghi `mode_used: "keyword"` kèm cảnh báo `model_unavailable`, `query_embedding_failed` hoặc `embedding_pending`. `hybrid` tường minh trả **503 `hybrid_unavailable`** thay vì trả kết quả từ khóa. Quyết định này thay mục 6 của [ADR 0005](0005-documents-and-search.md) (“`mode = hybrid` khi chưa có model: trả kết quả từ khóa kèm cảnh báo”), vì PLAN LAN08 yêu cầu “Hybrid tường minh báo lỗi khi chưa sẵn sàng”. Bridge và MCP chuyển mã lỗi này cho AI kèm hướng dẫn gọi lại với `auto`.
- `GET P/status` chỉ liệt kê `hybrid` trong `modes` khi đúng điều kiện trên đúng phạm vi người gọi. `embedding` ghi ID model đang nạp.
- `mode = vector` (chỉ nhánh vector) chỉ mở cho bộ đánh giá L07-T04 bằng cờ trong crate. API của Hub chỉ nhận `auto`, `keyword`, `hybrid`.

### 8. Ngưỡng "không khớp" theo từng mode (L07-T04)

- **Từ khóa**: nhánh từ khóa chỉ trả kết quả khi có đoạn chứa mã được hỏi, hoặc đoạn phủ nhiều nhất chứa ít nhất **0,20** số từ của câu hỏi theo trọng số từ hiếm (`MIN_COVERAGE`). Đây là quyết định cho cả truy vấn. Lọc từng đoạn đã thử và bị bỏ, vì làm mất nguồn thứ hai của câu nhiều điều kiện. Trọng số tính như thể phạm vi có tối thiểu 50 đoạn, để project mới chỉ có vài tài liệu không bị từ chối oan.
- **Vector**: giữ ngưỡng tương đồng **0,85**, là giá trị **tạm**. Không giá trị nào đạt cả bốn mục tiêu K05 với `multilingual-e5-small`; xem [báo cáo dev](../quality/reports/l07-t04-dev.md).
- **Hybrid**: mỗi nhánh tự quyết định theo ngưỡng của nó rồi mới gộp RRF. Cả hai nhánh rỗng thì trả `no_match`.
- **Mã gần giống** áp dụng cho cả hai nhánh, thay mô tả ở mục 7. Chỉ mã có cả chữ lẫn số mới loại đoạn khác: giờ, số tiền và từ ghép không loại. Truy vấn `lỗi:PAY-409` hay `PAY-409/PAY-410` cũng tìm các mã bên trong.
- Các mục tiêu K05 trong PLAN 7.1 **không đổi**.

## Điểm lệch và rủi ro

- **Chỉ với model embedding, K05 không đạt trên tập dev** (hybrid: Hit@5 26/36, MRR@5 0,708, Complete@3 8/9, từ chối đúng 7/9). Hỏi khác ngôn ngữ với tài liệu thường bị trả `no_match` dù kho có đáp án. Có thêm reranker thì đạt: xem [ADR 0010](0010-reranker.md). Khi reranker chưa công bố, bận hoặc quá hạn, Hub trở lại mức này.
- `unicode-normalization` hạ yêu cầu từ `^0.1.26` xuống `^0.1.25` ở 4 crate, vì `tokenizers` 1.0.0 ghim `=0.1.25`. Hành vi NFC mà dự án dùng không đổi giữa hai bản.
- `ort` đang là release candidate (2.0.0-rc.15, ONNX Runtime 1.31.0). Phiên bản được ghim chính xác. Đổi phiên bản phải chạy lại test model thật.
- Mỗi lần khởi động, Hub tính hash 470 MB. Bản debug mất khoảng 7–12 s trên DEV; bản release cần đo ở L15. Tìm kiếm từ khóa không phải chờ bước này.
- Chưa đo trên máy H thật, và chưa chạy khi ngắt mạng thật. Bằng chứng hiện có: cây phụ thuộc không có crate mạng, và khi theo dõi socket lúc nạp model thì tiến trình chỉ có listener loopback.

## Kiểm chứng

- `cargo test -p rag-models`: test manifest, vector (NaN, vô hạn, chuẩn 0, sai độ dài) và `runtime_failures` (thiếu runtime, DLL hỏng, hash runtime sai, file model bị đổi).
- `cargo test -p rag-models --test real_model -- --ignored`, với `RAG_TEST_MODEL_DIR` và `RAG_TEST_RUNTIME_DIR` trỏ tới tệp ngoài repo: kiểm model thật đầu–cuối gồm preview, vector, lệch số chiều, runtime thứ hai, install, publish, mở lại DB, nạp lại ra cùng vector, file bị sửa và retire.
- `cargo test -p rag-hub --test models_http`: Hub chạy khi model không nạp được, chỉ operator quản lý model, model không nạp được thì không công bố, retire tắt nhánh vector, và audit.
- `cargo test -p rag-hub --test embeddings_http`: chỉ đầu vào đổi mới tạo vector, kể cả sau restart; model không trộn; batch của model bị retire không lưu gì; hybrid với fallback LAN08 qua HTTP; phiên Web và credential thiết bị nhận cùng chunk ID; embedding truy vấn đếm riêng.
- `cargo test -p rag-search --test hybrid`: lọc quyền trước top-k ở nhánh vector (31 tài liệu cấm trùng hẳn truy vấn), ngưỡng, mã gần giống, hòa điểm, không lộ điểm, LAN08 ở mức crate. Thử ngược ba mutation (bỏ lọc mã, bỏ kiểm đủ vector, bỏ ngưỡng) đều bị bắt.