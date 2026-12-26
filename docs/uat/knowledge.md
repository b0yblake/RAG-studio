# UAT L12 · Quy định, lịch sử và vòng xử lý lỗi

Phép thử này dành cho người điều phối và người thử. Nó nghiệm thu [cổng L12](../../PLAN.md#l12) ở phần tự động không kiểm được: người thật hiểu màn hình, Claude Code thật đọc đúng bản, và nhiều máy trong LAN.

> **Trạng thái hiện tại: `NOT_RUN`.** Mục 2 chờ người thử. Mục 3 `BLOCKED`: chưa có máy H, A, B và Claude Code đã đăng nhập.

`scripts/smoke-knowledge.ps1 -Profile lab` đã kiểm các luồng này trên một máy, bằng Edge và `rag-mcp.exe` thật. Kết quả đó **không** thay cho phép thử này.

Thiết kế: [ADR 0014](../adr/0014-knowledge-profiles.md). Cách dùng: [hướng dẫn](../user/knowledge.md). Ghi kết quả vào hàng L12 trong [STATUS](../implementation/STATUS.md#tasks-l12).

## 1. Chuẩn bị

- Một Hub thử, một project chỉ có dữ liệu giả lập. Ba tài khoản: quản trị Q, biên tập A, người đọc B.
- Tài liệu `business/luu-24.md` ghi “giữ kết quả 24 giờ”, có hồ sơ mã `RET-1`, hiệu lực từ 01/01/2026, đã chia sẻ cho Claude cloud.
- Đồng hồ máy H đúng giờ. Ghi độ lệch so với máy B.
- Mỗi bước ghi mã lần chạy (`UAT-L12-<ngày>-01`), máy, vai trò, thời điểm có múi giờ, `PASS` hoặc `FAIL`.

## 2. Một máy, có người nhìn

| Bước | Thao tác | Mong đợi |
|---|---|---|
| Q1 | Người chưa biết tính năng này làm theo [hướng dẫn](../user/knowledge.md) mục 2 để viết quy định 48 giờ thay 24 giờ từ một thời điểm sau 30 phút. Không được giúp. | Gửi được đề xuất. Người thử nói đúng lúc nào AI bắt đầu trả 48 giờ và vì sao chưa công bố được. |
| Q2 | Q duyệt mà chỉ nhìn trang Web. | Q nói được tài liệu nào bị thay, từ lúc nào, nguồn ở đâu. |
| Q3 | A mở **Lịch sử** của một tài liệu có ba bản. | A nói đúng ai đổi con số nào. |
| Q4 | A khôi phục bản đầu khi đang có một nháp khác. | A hiểu câu hỏi về nháp đang có trước khi bấm. Sau khi công bố, có bản thứ tư. |
| Q5 | Q thu hồi một quy định đang thay bản cũ. | Trước khi bấm lần hai, Q nói được bản cũ có quay lại hay không. |
| Q6 | Dùng bàn phím và Narrator cho biểu mẫu hồ sơ và bảng lịch sử, màn hình 150%. | Không bị kẹt, lỗi được đọc, chữ không bị cắt. |

## 3. Nhiều máy và Claude Code thật

A và Q dùng trình duyệt trên hai máy khác H. Claude Code chạy trên B với tài khoản người đọc.

| Bước | Thao tác | Mong đợi |
|---|---|---|
| Z1 | Trước mốc 48 giờ, hỏi Claude Code trên B: “Giữ kết quả bao lâu?” | Trả 24 giờ và dẫn `business/luu-24.md`. |
| Z2 | Qua mốc, mở phiên mới, hỏi lại. Không ai công bố gì. | Trả 48 giờ và dẫn tài liệu mới, đúng revision trên Web. |
| Z3 | A và Q cùng sửa một hồ sơ trong cùng phút. | Người sau được báo. Không mất nội dung nào. |
| Z4 | Làm vòng lỗi ở mục 6 của hướng dẫn với một câu trả lời sai có thật. Khi ghi chú còn là nháp, hỏi Claude Code về nó. | Khi còn nháp, Claude Code không biết. Sau công bố, phiên mới dẫn đúng revision. |
| Z5 | Q bỏ chia sẻ tài liệu cho Claude cloud, rồi A khôi phục bản cũ của nó. Hỏi lại. | Claude Code không đọc được. Người dùng Web vẫn đọc được. |
| Z6 | Q thu hồi quy định 48 giờ khi phiên Claude Code còn mở. Hỏi tiếp. | Không trả 48 giờ, không trả 24 giờ. |
| Z7 | Tìm nguyên văn câu hỏi của Z1 trong thư mục dữ liệu và log trên H. | Không có. |

ChatGPT không thuộc bản đầu. Khi mở kênh đó, chạy lại Z1–Z6 với ChatGPT và ghi riêng.

## 4. Kết quả

| Phần | Lần chạy | Kết quả | Ghi chú |
|---|---|---|---|
| Mục 2 · Q1–Q6 | — | `NOT_RUN` | |
| Mục 3 · Z1–Z7 | — | `BLOCKED` | Cần máy H, A, B thật và Claude Code đã đăng nhập |
