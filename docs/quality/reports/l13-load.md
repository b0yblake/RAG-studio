# L13 · Đo tải và quyết định reranker

| Trường | Giá trị |
|---|---|
| Kết luận | **Đạt mục tiêu PLAN 7.2 trong lab, trên một máy.** Chưa phải LAN12: chưa có máy H và 10 máy thật |
| Thời điểm | 2026-12-26, S005 |
| Máy | DEV: Intel Core i5-11320H, 4 nhân, 8 luồng, 16 GB RAM, Windows 11, cắm điện, chỉ dùng CPU |
| Bản chạy | Release, trên thay đổi chưa commit của L13 sau `baefe42` |
| Lệnh | `scripts/bench.ps1 -Profile lab -Clients 10 -Chunks 10000 -Runs 100` |
| Thiết kế | [ADR 0015](../../adr/0015-load-and-limits.md) |

## 1. Cách đo

- 10 người đọc, mỗi người một tài khoản, một thiết bị đã ghép và một tiến trình `rag-mcp.exe`. Thêm một người ở project khác. Tất cả nói chuyện với Hub qua HTTPS loopback.
- Kho có 102 tài liệu, 10.113 đoạn giả lập. Có một tài liệu hạn chế và một project thứ hai để bắt lộ chéo.
- Trong suốt bài đo, quản trị lưu và công bố một file 50 KiB, cứ 3 giây một lần.
- Client hỏi câu tiếp theo ngay khi có câu trả lời, không nghỉ. Người thật hỏi thưa hơn nhiều.
- Client, Hub và hai model dùng chung CPU của một máy.

## 2. Thời gian trả lời

Đo tại client, đơn vị mili giây. Mục tiêu p95: từ khóa 500, `auto` 2.500.

| Tải | Chế độ | Trước khi sửa, p95 | Sau khi sửa, p50 | Sau khi sửa, p95 | Câu mỗi giây |
|---|---|---:|---:|---:|---:|
| 1 client | từ khóa | 450 | 56 | **61** | 17,4 |
| 1 client | auto | 2.230 | 926 | **2.220** | 0,9 |
| 2 client | từ khóa | 232 | 75 | **181** | 20,9 |
| 2 client | auto | 2.618 ✗ | 1.519 | **1.848** | 1,5 |
| 10 client | từ khóa | 927 ✗ | 211 | **321** | 43,3 |
| 10 client | auto | 6.499 ✗ | 507 | **1.811** | 11,2 |
| 2 client, cạnh một client mở 6 câu cùng lúc | từ khóa | 902 ✗ | 177 | **321** | 10,1 |
| 2 client, cạnh một client mở 6 câu cùng lúc | auto | 6.042 ✗ | 237 | **2.117** | 3,3 |

Dấu ✗ là vượt mục tiêu. Mạng loopback chiếm tối đa 6 ms ở p95. Hai lần chạy là `20261226-170034-a69bc7` và `20261226-185322-341529`.

## 3. Lỗi, quyền và độ mới

| Phép kiểm | Kết quả |
|---|---|
| Câu hỏi không được trả lời hoặc nhận lỗi | 0/606 (trước khi sửa: 18/100 câu ở mức 10 client `auto`) |
| Trả lời chứa chữ của tài liệu hạn chế hoặc project khác | 0/652 |
| Trả lời dẫn bản cũ hơn bản đã thấy công bố | 0/108 |
| Lưu và công bố 50 KiB trong lúc tải | 35 lần, p50 136 ms, p95 270 ms (mục tiêu 5.000) |
| Job hoặc vector còn chờ sau khi hết tải | 0 |
| Vector tài liệu tạo thêm khi hỏi trên kho không đổi | 0 |
| Phản hồi lớn nhất | 3.586 byte (giới hạn 64 KiB) |
| Câu hỏi, nội dung hoặc mật khẩu trong log của Hub | Không có |
| CPU của Hub, p50 / p95 | 62% / 85% |
| RAM của Hub | 1,6 GB, gồm hai model |

## 4. Bao nhiêu câu được xếp hạng lại

Thời gian trả lời đạt một phần vì Hub bỏ bước xếp hạng lại khi biết trước là không kịp. Câu đó có thứ tự RRF và một cảnh báo.

| Tải | Câu `auto` | Lùi về từ khóa vì vector mới chưa xong | Không kịp xếp hạng lại |
|---|---:|---:|---:|
| 1 client | 40 | 7 | 9 |
| 2 client | 40 | 4 | 14 |
| 10 client | 100 | 14 | 76 |

Hai cột cuối có thể trùng câu. Máy này chấm được khoảng một câu mỗi giây. Đây là giới hạn chính khi nhiều người hỏi cùng lúc, và là số cần đo lại trên máy H.

## 5. Reranker so với RRF

`scripts/eval.ps1 -Mode hybrid -Split dev -Compare -RequireK05`, lần chạy `20261226-185801-dev-hybrid`. Mỗi câu được hỏi hai lần trên cùng snapshot với cùng vector câu hỏi. Tập dev 45 câu, SHA-256 `e3e48185…21c5`, không đổi. Tập giữ kín không mở.

| Điều kiện của L13-T03 | RRF | Có reranker | Đạt |
|---|---:|---:|---|
| MRR@5 tăng ít nhất 0,02 | 0,708 | 0,944 | Có |
| Hit@5 không giảm | 26/36 | 34/36 | Có |
| Complete@3 không giảm | 25/36 | 34/36 | Có |
| Từ chối đúng không giảm | 7/9 | 9/9 | Có |
| Nhận nhầm nguồn không tăng | 2 | 0 | Có |
| Byte trả về lớn nhất, tối đa 12 KiB | 2.216 | 2.216 | Có |
| Thời gian chấm p95, tối đa 2.200 ms | — | 537 ms | Có |

**Quyết định:** giữ reranker. Đoạn trong tập dev ngắn hơn đoạn trong kho đo tải, nên thời gian chấm ở đây thấp hơn mục 2.

## 6. Chưa đo

- LAN12: máy H thật, 10 máy trong LAN, mạng thật. Cách làm: [UAT](../../uat/load.md).
- Job còn kẹt sau 2 giờ và RAM khi chạy lâu.
- Claude Code thật. Bài đo dùng `rag-mcp.exe` thật nhưng câu hỏi do script gửi.
- Tập giữ kín, chỉ chạy một lần ở L16.
