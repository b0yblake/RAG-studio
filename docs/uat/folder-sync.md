# UAT L11 · Nháp từ thư mục trên máy thật

Phép thử này dành cho người điều phối và người thử. Nó nghiệm thu [cổng L11](../../PLAN.md#l11) ở phần tự động không kiểm được: người thật đọc màn hình, hai máy chạy cùng lúc, Claude Code thật và lệnh `codegraph` thật.

> **Trạng thái hiện tại: `NOT_RUN`.** Mục 2 và 3 chờ người thử. Mục 4 `BLOCKED`: chưa có máy H, A, B và Claude Code đã đăng nhập.

`scripts/smoke-sync.ps1 -Profile lab` đã kiểm các luồng này trên loopback. Ở đó máy A và máy B là hai bộ thư mục trên cùng một máy, chạy lần lượt. Kết quả đó **không** thay cho phép thử này.

Thiết kế: [ADR 0013](../adr/0013-folder-sync.md). Cách dùng: [hướng dẫn](../user/folder-sync.md). Ghi kết quả vào hàng L11 trong [STATUS](../implementation/STATUS.md#tasks-l11).

## 1. Chuẩn bị

- Bản build: `npm.cmd --prefix apps/desktop run build`. Ghi SHA commit và phiên bản hiện ở **Cài đặt**.
- Tạo một kho Git mới chỉ chứa dữ liệu giả lập. Không dùng kho thật của công ty. Trong `docs/rag` có `payment.md` chứa `ALPHA731 … 24 giờ`. Trong `src` có hai file, mỗi file một lớp có phương thức `close`.
- Thêm một file `.env`, một file bị `.gitignore` loại và một `AGENTS.md`, mỗi file có một từ riêng dễ tìm.
- Mỗi bước ghi mã lần chạy (`UAT-L11-<ngày>-01`), máy, vai trò, thời điểm có múi giờ, `PASS` hoặc `FAIL`.

## 2. Một máy, có người nhìn

| Bước | Thao tác | Mong đợi |
|---|---|---|
| F1 | Người chưa biết tính năng này làm theo [hướng dẫn](../user/folder-sync.md) mục 1, không được giúp. | Gửi được nháp. Người thử nói được lúc nào dữ liệu bắt đầu rời máy, và ai đọc được nháp. |
| F2 | Đọc danh sách file bị loại trong phần xem trước. | Hiểu được lý do của từng file. |
| F3 | Sửa và lưu `payment.md` bằng VS Code, rồi bằng một trình soạn thảo khác, 5 lần mỗi loại. | Mỗi lần nháp trên Hub đúng bản cuối. Bản công bố không đổi. |
| F4 | Người khác công bố một bản khác trên Web, rồi người thử lưu bản của mình. | Bảng báo “Cần bạn quyết định”. Người thử nói đúng ba cột đang khác nhau chỗ nào và chọn được. |
| F5 | Dùng bàn phím và Narrator cho toàn bộ mục **Nguồn đồng bộ**, màn hình 150%. | Không bị kẹt, trạng thái được đọc, chữ không bị cắt. |
| F6 | Cho máy ngủ 10 phút, sửa file trước khi ngủ và ngay sau khi thức. | Cả hai thay đổi tới Hub, không phải mở lại ứng dụng. |
| F7 | Rút mạng, lưu file, gỡ kết nối, cắm mạng lại, sửa file tiếp. | Không có thay đổi nào sau lúc gỡ tới Hub. Trang Web báo thiết bị đã bị thu hồi. |

## 3. CodeGraph thật

Chỉ chạy khi người thử đã tự cài `codegraph` và đồng ý lập chỉ mục cho kho giả lập.

| Bước | Thao tác | Mong đợi |
|---|---|---|
| G1 | Xem trước mã nguồn khi kho chưa có `.codegraph`. | Báo không có chỉ mục. Không có thư mục `.codegraph` nào xuất hiện. |
| G2 | Người thử tự lập chỉ mục, xem trước lại, chọn một file, bấm **Tìm file mà mã đã chọn dùng tới**. | Gợi ý đúng file được gọi tới. File trong `.codegraph` không đổi. Không có kết nối ra ngoài. |

## 4. Hai máy trong LAN

A và B cùng cài ứng dụng, mỗi máy một Editor, cùng một project. Claude Code chạy trên B với một tài khoản Reader.

| Bước | Thao tác | Mong đợi |
|---|---|---|
| Y1 | A và B clone cùng kho, cùng gửi `payment.md`. | Người gửi trước có nháp. Người gửi sau được báo xung đột, không ghi đè. |
| Y2 | A công bố trên Web. B lưu bản khác trong cùng phút đó. | B được hỏi. Mọi người vẫn đọc bản của A. |
| Y3 | A mở nhánh thử nghiệm, sửa và commit, để 10 phút. Hỏi Claude Code trên B. | B nhận bản đã công bố cùng commit của nó, không thấy nội dung nhánh. |
| Y4 | Hỏi Claude Code trên B về `close` của từng lớp. | Đúng file, lớp, số dòng và commit cho từng phương thức. |
| Y5 | Quản trị gỡ Reader khỏi project khi phiên Claude Code còn mở. Hỏi tiếp. | Lượt gọi kế tiếp bị từ chối. |
| Y6 | Tìm các từ riêng của file bị loại trong thư mục dữ liệu và log trên H. | Không có. |

## 5. Kết quả

| Phần | Lần chạy | Kết quả | Ghi chú |
|---|---|---|---|
| Mục 2 · F1–F7 | — | `NOT_RUN` | |
| Mục 3 · G1–G2 | — | `NOT_RUN` | Lệnh `codegraph` thật chưa từng chạy với bản này |
| Mục 4 · Y1–Y6 | — | `BLOCKED` | Cần máy H, A, B thật và Claude Code đã đăng nhập |
