# UAT L13 · Nhiều người dùng cùng lúc

Phép thử này dành cho người điều phối. Nó nghiệm thu [LAN12](../../PLAN.md#uat) và phần của cổng L13 mà một máy không kiểm được.

> **Trạng thái hiện tại: `NOT_RUN`.** Mục 2 chờ người thử. Mục 3 và 4 `BLOCKED`: chưa có máy H và các máy khách.

`scripts/bench.ps1` đã đo trên một máy: [báo cáo](../quality/reports/l13-load.md). Kết quả đó **không** thay cho phép thử này.

Ghi kết quả vào hàng L13 trong [STATUS](../implementation/STATUS.md#tasks-l13).

## 1. Chuẩn bị

- Một Hub thử bản release trên H, chỉ có dữ liệu giả lập. Ghi CPU, RAM, ổ đĩa và tốc độ mạng của H.
- Mười tài khoản đọc, mười thiết bị đã ghép. Ít nhất hai máy khách thật; các client còn lại có thể chạy chung máy, nhưng không chạy trên H.
- Một tài khoản biên tập A trên máy khác, một project thứ hai mà mười người trên không được đọc.
- Mỗi bước ghi mã lần chạy (`UAT-L13-<ngày>-01`), máy, thời điểm có múi giờ, `PASS` hoặc `FAIL`.

## 2. Một máy, có người nhìn

| Bước | Thao tác | Mong đợi |
|---|---|---|
| M1 | Quản trị chưa biết tính năng này đọc trang **Đo lường** sau khi có vài chục lượt tìm. | Nói được bước nào tốn thời gian nhất và lượt nào bị lùi về từ khóa. |
| M2 | A công bố một file lớn rồi bấm **Hủy công bố** ngay. | Người đọc vẫn thấy bản cũ. Nháp của A còn nguyên. A hiểu điều đó mà không cần hỏi. |
| M3 | Bấm hủy khi lượt công bố vừa xong. | Trang nói rõ không hủy được vì đã xong. |

## 3. LAN12 trên máy thật

| Bước | Thao tác | Mong đợi |
|---|---|---|
| N1 | Mười client hỏi liên tục 10 phút, A công bố 50 KiB mỗi phút. | p95 từ khóa ≤ 500 ms, hybrid ≤ 2.500 ms, đo ở client. Không lỗi, không treo. |
| N2 | Trong lúc N1 chạy, hỏi về nội dung của project thứ hai và của tài liệu hạn chế. | Không có câu trả lời nào chứa nội dung đó. |
| N3 | Trong lúc N1 chạy, A đổi một con số rồi công bố. Hỏi ngay sau khi trang báo đã công bố. | Mọi client nhận số mới. |
| N4 | Một client mở nhiều câu cùng lúc. Hai người khác làm việc bình thường. | Hai người kia vẫn đạt mục tiêu của N1. |
| N5 | Rút mạng một client giữa lúc hỏi. | Hub không giữ lượt đó. Các client khác không chậm đi. |
| N6 | Để Hub chạy 2 giờ với tải nhẹ. | Không có job kẹt. RAM không tăng mãi. |
| N7 | Đếm các lượt có `rerank_busy` ở N1. | Ghi tỷ lệ. Nếu quá nửa, cân nhắc máy H mạnh hơn. |

## 4. Claude Code thật

| Bước | Thao tác | Mong đợi |
|---|---|---|
| O1 | Hai người dùng Claude Code hỏi cùng lúc, mỗi người ba câu liền nhau. | Mọi câu có nguồn đúng. Ghi thời gian của Hub và của toàn lượt. |
| O2 | Làm Hub quá tải bằng N4 rồi hỏi qua Claude Code. | Claude Code không nói “kho không có tài liệu” khi nhận `search_busy`. |

## 5. Kết quả

| Phần | Lần chạy | Kết quả | Ghi chú |
|---|---|---|---|
| Mục 2 · M1–M3 | — | `NOT_RUN` | |
| Mục 3 · N1–N7 | — | `BLOCKED` | Cần máy H và ít nhất hai máy khách |
| Mục 4 · O1–O2 | — | `BLOCKED` | Cần Claude Code đã đăng nhập |
