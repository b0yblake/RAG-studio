# Xem Hub đang chạy nhanh hay chậm

Hướng dẫn này dành cho quản trị project dùng trang Web của RAG Studio. Phần 4 dành cho mọi người biên tập.

## 1. Mở trang Đo lường

Chọn mục **Đo lường**, rồi chọn project. Trang tự cập nhật mỗi 10 giây. Số đếm bắt đầu lại mỗi khi Hub khởi động.

Trang không có câu hỏi, câu trả lời hay tên người hỏi. Hub không lưu những thứ đó.

## 2. Đọc bảng

- **p50**: một nửa số lượt nhanh hơn số này. **p95**: 95 trên 100 lượt nhanh hơn số này.
- **Tìm · từ khóa và vector** là lượt tìm đầy đủ. Mục tiêu là p95 dưới 2.500 ms.
- **Tìm · chỉ từ khóa** nên dưới 500 ms.
- **Tìm · thiếu vector, lùi về từ khóa** xuất hiện vài giây sau mỗi lần công bố. Nếu nó tăng mãi, xem trang **Chỉ mục**.
- **Lượt không được trả lời** nằm ở bảng riêng.

## 3. Khi thấy chậm hoặc nhiều lỗi

| Dấu hiệu | Nên làm |
|---|---|
| Model ở trạng thái **Nguội, đang nạp** | Chờ nạp xong. Thường chỉ mất vài giây sau khi Hub khởi động |
| Nhiều lượt **xếp hạng lại đang bận** | Quá nhiều người hỏi cùng lúc so với sức máy H. AI vẫn có kết quả nhưng thứ tự kém chính xác hơn |
| Có `search_busy` | Hub quá tải. Kiểm tra CPU của máy H và xem có công cụ nào đang gửi câu hỏi liên tục |
| Có `rate_limited` ở một kênh AI | Một người đang mở quá nhiều câu cùng lúc. Người khác không bị ảnh hưởng |
| Trang nhanh nhưng AI trả lời chậm | Thời gian nằm ở mạng hoặc ở chính AI. Trang này không đo được phần đó |

## 4. Hủy một lượt công bố hoặc đồng bộ

- Trong trình sửa, khi trang hiện **Đang lập chỉ mục**, bấm **Hủy công bố**.
- Quản trị project hủy được trong bảng ở trang **Chỉ mục**.

Bản đang công bố giữ nguyên. Nháp vẫn còn để sửa và công bố lại. Nếu lượt đó vừa xong trước khi bạn bấm, trang sẽ báo và không có gì bị hủy.
