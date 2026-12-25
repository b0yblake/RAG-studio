# L07-T04 · Đo thử reranker `bge-reranker-v2-m3`

| Trường | Giá trị |
|---|---|
| Kết luận | Reranker **đạt đủ bốn mục tiêu K05** trên tập dev, và bản int8 nằm trong hạn 2,5 giây trên DEV. Chỉ nên bật kèm quy tắc dự phòng cho câu hỏi không dấu (mục 3). Đây là kết quả thử, trước khi reranker được đưa vào Hub. **Số đang áp dụng nằm ở [báo cáo K05](l07-t04-k05.md)**: 10 đoạn, chấm từng đoạn một. |
| Thời điểm | 2026-12-25, S005, máy DEV (Core i5-11320H, chạy CPU) |
| Phạm vi được phép | D21: tải về DEV và đo thử |
| Tập đo | `dev-45-v1`, SHA-256 `e3e481857ab6f7638c94ae85e4057f077fa24799279d1cf3dc995dc54baa21c5`, không đổi. Holdout không mở. |
| Model | `BAAI/bge-reranker-v2-m3`, Apache-2.0. File ONNX do `onnx-community` chuyển đổi, revision `6f5ff65298512715a1e669753bc754d2bc8f367b`. Manifest và SHA-256 trong [`docs/models/`](../../models/) (chỉ bản int8). Bản đầy đủ đã thử: `onnx/model.onnx` `faae32b124a9d54afb7e89b5e9896e03c18a9552d56d1d6b273a709a83012486`, `onnx/model.onnx_data` `f009aa6c6cf21986fd7e0021fa66b20ccce27abc6900a57c7109c8496811bcbe` |
| Cách nối | Hybrid gộp RRF như hiện tại trên đoạn người hỏi được đọc, lấy 15 đoạn đầu. Reranker chấm tên mục và nội dung của từng đoạn. Đoạn đứng đầu phải đạt ngưỡng, nếu không thì trả `no_match`. |

Khi nạp, điểm của model được so với ba điểm mẫu BAAI công bố. Bản đầy đủ lệch không quá 0,1; bản int8 lệch không quá 1,0. Lệch hơn thì từ chối nạp.

## 1. Chất lượng trên tập dev

| Chỉ số K05 | Mục tiêu | Hybrid hiện tại | Reranker int8, ngưỡng 0 | Reranker int8, ngưỡng −2,5 |
|---|---:|---:|---:|---:|
| Hit@5 | ≥ 33/36 | 26/36 | 33/36 | 35/36 |
| MRR@5 | ≥ 0,75 | 0,708 | 0,917 | 0,972 |
| Complete@3, nhiều điều kiện | ≥ 8/9 | 8/9 | 8/9 | 9/9 |
| Từ chối đúng | 9/9 | 7/9 | 9/9 | 9/9 |
| Ca đạt | | 32/45 | 41/45 | 44/45 |

- Với bản int8, bốn mục tiêu đạt ở **mọi ngưỡng đã thử từ 0 đến −3**, không phải ở một điểm riêng lẻ. Ngưỡng 0 là mốc giữa sẵn có của model, chưa chỉnh theo tập dev.
- Nguồn đúng đứng hạng 1 ở cả 36 ca có đáp án, với cả hai bản.
- Khoảng cách giữa hai nhóm (int8): ca có đáp án thấp nhất −2,60 (E09), ca không có đáp án cao nhất −3,49 (N07, loa bluetooth).
- Bản đầy đủ và bản int8 tách hai nhóm gần như nhau. Riêng ở ngưỡng 0, bản đầy đủ chỉ đạt Complete@3 7/9 vì nguồn thứ hai của M08 được −0,01.

## 2. Chi phí trên DEV

Thời gian chấm 15 đoạn cho một câu hỏi, một người dùng. PLAN 7 đặt p95 của hybrid qua LAN ≤ 2,5 giây.

| Độ dài mỗi đoạn | Bản đầy đủ (2,27 GB) | Bản int8 (0,57 GB) |
|---:|---:|---:|
| 79 ký tự | 1,4 s | 0,3 s |
| 414 ký tự | 2,8 s | 0,8–0,9 s |
| 816 ký tự | 4,9 s | 1,6–1,8 s |
| 1.620 ký tự (dài hơn đoạn tối đa) | 9,9 s | 4,0–4,1 s |

- Đoạn dài nhất của Hub là 1.200 byte, khoảng 900 ký tự tiếng Việt. Bản đầy đủ **vượt hạn**; bản int8 còn trong hạn nhưng sát.
- Bản int8 dùng khoảng 1,5 GB RAM khi chạy.
- Hai người hỏi cùng lúc phải xếp hàng, nên có thể vượt hạn. Chưa đo (thuộc L13-T02), và chưa đo trên máy H.
- Giảm số đoạn: 10 hoặc 8 đoạn vẫn đạt K05 (33/36, 9/9). 5 đoạn thì không (29/36).

## 3. Điểm yếu: câu hỏi gõ không dấu

Tập dev không có ca nào gõ không dấu. Ca mẫu R08 (`doi soat noi bo`) cho thấy vấn đề, nên tôi đo thêm bằng 35 câu của tập dev đã bỏ dấu. Đây là phép chẩn đoán, không tính vào K05.

| Cấu hình | Dev, ca đạt | 12 ca mẫu (15 lượt) | Không dấu, Hit@5 | Không dấu, ca đạt |
|---|---:|---:|---:|---:|
| Hybrid hiện tại | 32/45 | 15/15 | 23/28 | 26/35 |
| Reranker, ngưỡng −2,5 | 44/45 | 13/15 | 11/28 | 17/35 |
| Reranker và dự phòng | 44/45 | 15/15 | 23/28 | 25/35 |

- Quy tắc dự phòng: khi reranker từ chối mà câu hỏi không có dấu, dùng quyết định của hybrid hiện tại.
- Hàng cuối dùng ngưỡng −2,5 cho đoạn đứng đầu và −7 cho các đoạn còn lại. Ngưỡng thứ hai chặt hơn làm R01 mất nguồn thứ hai.
- Hàng cuối là **kết quả ghép ngoại tuyến** từ hai lượt chạy thật. Quy tắc này chưa có trong code.
- Phản hồi ở k=3 của cấu hình này trung bình 1.257 byte, so với 1.283 byte hiện tại.

## 4. Giới hạn của kết quả

- Ngưỡng −2,5 và −7 được chọn khi đã xem tập dev và 12 ca mẫu. Chỉ holdout ở L16 mới cho con số độc lập.
- Kho thử chỉ có 56 đoạn, đoạn nào cũng ngắn. Kho lớn hơn có thể đẩy nguồn đúng ra ngoài 15 đoạn đầu.
- Mỗi nhóm chỉ có 9 ca.

## 5. Cách chạy lại

Các lượt đo thử dùng bộ chạy tạm, nay đã thay. Cách đo hiện tại: [báo cáo K05, mục 6](l07-t04-k05.md#6-cách-chạy-lại).
