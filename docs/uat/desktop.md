# UAT L10 · Ứng dụng Windows trên máy thật

Phép thử này dành cho người điều phối và người thử. Nó nghiệm thu [cổng L10](../../PLAN.md#l10) ở phần máy tự động không kiểm được: hai máy thật, Claude Code thật, và những gì phải có người nhìn trên màn hình.

> **Trạng thái hiện tại: `NOT_RUN`.** Phần một máy (mục 2) chờ người thử. Phần hai máy (mục 3) `BLOCKED`: chưa có máy H, B và Claude Code đã đăng nhập trên máy B.

`scripts/smoke-desktop.ps1 -Profile lab` đã kiểm cùng các luồng trên loopback, một máy, với Claude Code CLI giả. Kết quả đó **không** thay cho phép thử này.

Thiết kế: [ADR 0012](../adr/0012-desktop-app.md). Cách dùng: [hướng dẫn](../user/desktop.md). Ghi kết quả vào hàng L10 trong [STATUS](../implementation/STATUS.md#tasks-l10).

## 1. Chuẩn bị

- Bản build: `npm.cmd --prefix apps/desktop run build`. Ghi SHA commit và phiên bản hiện ở **Cài đặt**.
- Chỉ dùng dữ liệu giả lập: hai project cùng tên “Thanh toán”. P1 có tài liệu chứa `ALPHA731 … 24 giờ`, P2 có tài liệu chứa `BRAVO942`.
- Muốn thử mà không đụng tới cài đặt đang dùng, đặt `RAG_DESKTOP_HOME` và `RAG_BRIDGE_HOME` tới thư mục tạm trước khi mở ứng dụng. Riêng bước kết nối vẫn ghi vào cấu hình Claude Code của người thử, nên chỉ chạy khi họ đồng ý.
- Mỗi bước ghi mã lần chạy (`UAT-L10-<ngày>-01`), máy, vai trò, thời điểm có múi giờ, `PASS` hoặc `FAIL`. Ảnh chụp không chứa mã ghép hay đường dẫn cá nhân.

## 2. Một máy, có người nhìn

| Bước | Thao tác | Mong đợi |
|---|---|---|
| W1 | Đặt màn hình ở 150% trong Windows, mở ứng dụng. Kéo cửa sổ nhỏ nhất và lớn nhất, đi qua các mục và wizard. | Chữ rõ, không bị cắt, không có thanh cuộn ngang. |
| W2 | Chỉ dùng bàn phím từ lúc mở tới lúc kết nối xong một thư mục. | Luôn thấy đang đứng ở đâu. Không bị kẹt. |
| W3 | Bật Narrator, đi qua các mục và gây một lỗi (sai địa chỉ Hub). | Đọc đúng tên nút, ô nhập, và đọc lỗi khi nó xuất hiện. |
| W4 | Dùng **Chọn thư mục…** và **Chọn file CA…**, gồm một thư mục có dấu tiếng Việt và khoảng trắng. | Hộp chọn của Windows mở trước cửa sổ. Đường dẫn vào đúng ô. Bấm hủy thì không đổi gì. |
| W5 | Bật tùy chọn khay, đóng cửa sổ. Tìm biểu tượng ở khay, mở lại, rồi thoát từ menu của biểu tượng. | Biểu tượng rõ. Mở lại đúng cửa sổ. Thoát thì biểu tượng biến mất. |
| W6 | Bấm **Mở Web**. | Trình duyệt mặc định mở trang của Hub. Trang đăng nhập nằm trong trình duyệt, không nằm trong ứng dụng. |
| W7 | Đăng xuất Windows hoặc tắt máy khi ứng dụng đang ở khay. | Windows không bị giữ lại. |

## 3. Hai máy trong LAN

A cài ứng dụng. B **không** cài, chỉ có `rag-bridge.exe` và `rag-mcp.exe`. Hub chạy trên H. Không thay bằng hai thư mục trên một máy.

| Bước | Thao tác | Mong đợi |
|---|---|---|
| X1 | A thêm Hub bằng file CA. Trước đó thử không chọn file CA. | Không có CA thì bị từ chối, không có nút bỏ qua. Có CA thì dấu vân tay khớp với bản quản trị viên đưa. |
| X2 | A nối thư mục `app` thứ nhất tới P1, thư mục `app` thứ hai tới P2. B nối clone của mình tới P1 bằng `rag-bridge`. | Ứng dụng phân biệt hai project cùng tên. |
| X3 | Hỏi trong Claude Code thật ở cả ba thư mục về `ALPHA731` và `BRAVO942`. | A thư mục 1 và B trả lời từ P1, cùng tài liệu và phiên bản. A thư mục 2 trả lời từ P2 và không thấy `ALPHA731`. |
| X4 | Thoát ứng dụng trên A trong lúc phiên Claude Code của A và B còn mở. Hỏi tiếp ở cả hai. | Cả hai vẫn đọc được. Hub trên H không bị ảnh hưởng. |
| X5 | Công bố bản `48 giờ` khi ứng dụng trên A đang tắt. Hỏi lại ở A và B. | Cả hai dẫn bản mới, cùng phiên bản với Web. |
| X6 | Tắt hẳn máy A. Hỏi trên B. | B vẫn đọc được. |
| X7 | Mở lại A, thu hồi kết nối P1 trong ứng dụng. | Phiên của A với P1 bị từ chối ở lượt gọi kế tiếp. P2 của A và B không bị ảnh hưởng. |
| X8 | Kiểm `%LOCALAPPDATA%\RAGStudio` trên A và danh sách thành viên của P1, P2 trên Web. | Không có tài liệu, vector, model trên A. Quyền và kênh của hai project giống trước khi cài. |

## 4. Kết quả

| Phần | Lần chạy | Kết quả | Ghi chú |
|---|---|---|---|
| Mục 2 · W1–W7 | — | `NOT_RUN` | |
| Mục 3 · X1–X8 | — | `BLOCKED` | Cần máy H, A, B thật và Claude Code đã đăng nhập |
