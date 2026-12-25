# L07-T04 · Kết quả đo truy xuất trên tập dev

| Trường | Giá trị |
|---|---|
| Kết luận | **K05 chưa đạt** ở cả ba mode. Chỉnh ngưỡng không đủ để đạt với model hiện tại (mục 3). Sau đó K05 đạt khi thêm reranker: [báo cáo K05](l07-t04-k05.md). |
| Thời điểm | 2026-12-24, 22:35–22:50 (+07:00), S005, máy DEV |
| Tập đo | `dev-45-v1`, 45 ca, SHA-256 `e3e481857ab6f7638c94ae85e4057f077fa24799279d1cf3dc995dc54baa21c5`, khóa trước khi đo (D20) |
| Kho | 56 tài liệu giả lập, 56 đoạn, chunker `md-lines-v1`, một project, kênh `internal` |
| Model | `multilingual-e5-small`, 384 chiều, ONNX Runtime 1.31.0, CPU (`m3bdb4b7d354707c6eb30b6e2592053c`) |
| Cấu hình | tối đa 30 ứng viên mỗi nhánh, RRF `1/(60 + hạng)`, ngưỡng từ khóa 0,20, ngưỡng tương đồng 0,85 |
| Lệnh | `pwsh.exe -NoProfile -File .\scripts\eval.ps1 -Mode <mode> -Split dev -ModelDir <dir> -RuntimeDir <dir>` |

Holdout không được mở. Mọi câu trả lời chạy đúng mode được hỏi: 45/45 ở mỗi mode, không có lượt fallback và không có lỗi.

## 1. Kết quả với cấu hình hiện tại

| Chỉ số K05 | Mục tiêu | Keyword | Vector | Hybrid |
|---|---:|---:|---:|---:|
| Hit@5 | ≥ 33/36 | 24/36 | 24/36 | 26/36 |
| MRR@5 | ≥ 0,75 | 0,639 | 0,667 | 0,708 |
| Complete@3, nhiều điều kiện | ≥ 8/9 | 7/9 | **8/9** | **8/9** |
| Từ chối đúng khi không có bằng chứng | 9/9 | 7/9 | 8/9 | 7/9 |
| Hit@3 | | 24/36 | 24/36 | 26/36 |
| Nhóm bằng chứng phủ được ở k=3 | | 33/47 | 34/47 | 36/47 |
| Ca đạt theo bộ chấm K01 | | 29/45 | 31/45 | 32/45 |

Hit@5 theo nhóm:

| Nhóm | Keyword | Vector | Hybrid |
|---|---:|---:|---:|
| Mã kỹ thuật | 9/9 | 8/9 | 9/9 |
| Cách nói khác | 6/9 | 7/9 | 8/9 |
| Việt–Anh | 0/9 | 0/9 | 0/9 |
| Nhiều điều kiện | 9/9 | 9/9 | 9/9 |

Ca trượt ở hybrid: P04, E01–E09, M07 (thiếu một nhóm), N05, N07 (đáng lẽ phải từ chối).

Chi phí của hybrid, đo khi chạy một mình:

- Embedding tài liệu: 56 đoạn, 481 ms.
- Embedding truy vấn: p50 5,7 ms, p95 9,2 ms.
- Tìm kiếm: p50 7,3 ms, p95 8,7 ms.
- Phản hồi ở k=3: trung bình 1.283 byte, lớn nhất 2.216 byte.

## 2. Thay đổi so với lần đo đầu

Lần đo đầu chạy ngay sau khi khóa hash, trước khi sửa. Khi đó nhánh từ khóa chưa có ngưỡng.

| | Keyword trước | Keyword sau | Hybrid trước | Hybrid sau |
|---|---:|---:|---:|---:|
| Từ chối đúng | 0/9 | 7/9 | 0/9 | 7/9 |
| Hit@5 | 26/36 | 24/36 | 27/36 | 26/36 |
| Ca đạt | 24/45 | 29/45 | 26/45 | 32/45 |
| 12 ca mẫu (15 lượt) | 13/15 | 15/15 | 13/15 | 15/15 |
| Byte trung bình ở k=3 | 1.986 | 1.270 | 1.985 | 1.283 |

- **Ngưỡng từ khóa.** Nhánh từ khóa chỉ trả kết quả khi đoạn khớp nhất chứa ít nhất 20% số từ của câu hỏi, tính theo trọng số từ hiếm. Quyết định áp dụng cho cả câu hỏi, không cho từng đoạn. Lọc từng đoạn làm mất nguồn thứ hai của câu nhiều điều kiện.
- **Mã gần giống.** Nhánh từ khóa nay cũng bỏ đoạn chỉ nói về mã khác. Giờ (`22:00`) và số tiền (`300.000`) không còn bị coi là mã, nên không loại nhầm đoạn đúng.

## 3. Vì sao chỉnh ngưỡng không đủ

Hybrid khi đổi ngưỡng tương đồng, ngưỡng từ khóa giữ 0,20:

| Ngưỡng tương đồng | Hit@5 | MRR@5 | Complete@3, nhiều điều kiện | Từ chối đúng | Việt–Anh Hit@5 |
|---:|---:|---:|---:|---:|---:|
| 0,77 | 32/36 | 0,847 | 9/9 | 1/9 | 6/9 |
| 0,79 | 31/36 | 0,833 | 9/9 | 1/9 | 5/9 |
| 0,82 | 30/36 | 0,819 | 9/9 | 3/9 | 4/9 |
| 0,84 | 27/36 | 0,718 | 8/9 | 6/9 | 0/9 |
| **0,85** (đang dùng) | 26/36 | 0,708 | 8/9 | 7/9 | 0/9 |
| 0,87 | 24/36 | 0,639 | 8/9 | 7/9 | 0/9 |

Không dòng nào đạt cả bốn mục tiêu. Hai nguyên nhân:

1. **Model không tách được "cùng chủ đề" khỏi "có câu trả lời".** N07 hỏi bảo hành loa bluetooth, kho chỉ có bảo hành tai nghe. Độ tương đồng là 0,865, cao hơn các ca có đáp án P02 (0,849), P09 (0,855) và P05 (0,860). Xét thêm độ lệch so với trung bình của câu hỏi và độ phủ từ, N07 vẫn cao hơn 8 ca có đáp án ở mọi tín hiệu. Vì vậy không tổ hợp ngưỡng nào trên các tín hiệu này giữ được cả 8 ca đó mà vẫn từ chối N07.
2. **Câu hỏi và tài liệu khác ngôn ngữ có độ tương đồng thấp hơn.** Trung bình là khoảng 0,72–0,77 khi hỏi tiếng Anh trên kho gần như toàn tiếng Việt, so với 0,76–0,82 khi hỏi tiếng Việt. Ngưỡng 0,85 vì thế cắt hết nhóm Việt–Anh. Bỏ hẳn ngưỡng thì E06, E07, E09 vẫn nằm ngoài 5 vị trí đầu.

Đã kiểm thêm cách ghép đầu vào embedding, mỗi lần đổi một yếu tố. Đây là ước lượng ngoại tuyến từ độ tương đồng thật, dùng tổ hợp ngưỡng tốt nhất tìm được trên chính tập dev, nên là số lạc quan:

| Đầu vào | Nhánh vector, không ngưỡng: Hit@5 | Hit@5 tốt nhất khi từ chối đủ 9/9 |
|---|---:|---:|
| Đường dẫn, tên mục, nội dung (đang dùng) | 33/36 | 25/36 |
| Tên mục, nội dung | 33/36 | 25/36 |
| Chỉ nội dung | 33/36 | 26/36 |

Cách ghép đầu vào không phải nguyên nhân, nên giữ nguyên.

## 4. Phần chưa đo

- Bật và tắt quan hệ đã duyệt, bật và tắt tên mục (K05): đã đo sau khi chốt cấu hình, xem [mục 5 của báo cáo K05](l07-t04-k05.md).
- Kết quả trên máy B: `BLOCKED` (V04), chưa có máy.
- Tập dev nhỏ (9 ca mỗi nhóm) và đã dùng để chọn ngưỡng 0,20. Con số trên dev không dự báo được kết quả holdout.
