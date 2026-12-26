# Gửi nháp từ thư mục lên Hub

Hướng dẫn này dành cho Editor muốn viết tài liệu trong thư mục dự án bằng trình soạn thảo quen thuộc, thay vì chép lên trang Web. Ứng dụng RAG Studio gửi các file bạn chọn lên Hub dưới dạng **nháp**. Người khác chỉ đọc được sau khi bạn công bố trên trang Web.

Chưa có ứng dụng hoặc chưa thêm Hub thì xem [hướng dẫn ứng dụng Windows](desktop.md) mục 1 và 2.

## 1. Gửi lần đầu

1. Mở **Nguồn đồng bộ** → **Thêm thư mục**.
2. Chọn loại:
   - **Tài liệu Markdown**: chỉ các file `.md` trong `docs/rag` của thư mục bạn chọn.
   - **Mã nguồn**: file TypeScript và JavaScript. Không có file nào được chọn sẵn.
3. Chọn thư mục dự án, bấm **Xem trước**. Lúc này chưa có gì được gửi.
4. Nếu kho có `AGENTS.md` hoặc `CLAUDE.md`, đọc phần được hiện ra rồi đánh dấu đã đọc. Hai loại file này không được gửi.
5. Bỏ chọn những file bạn không muốn gửi, rồi bấm **Tiếp tục**.
6. Trên trang Web, mở **Kết nối AI**, chọn project, chọn **Dùng để: Gửi nháp từ thư mục**, tạo mã ghép. Dán lệnh và gõ mã vào ứng dụng, rồi bấm **Xác nhận thiết bị** trên trang Web.
7. Bấm **Gửi … file làm nháp**.

Từ đó, mỗi lần bạn lưu file, nháp trên Hub được cập nhật sau vài giây. Muốn mọi người đọc được, mở trang Web, xem lại nháp và bấm **Công bố**.

## 2. Đọc bảng trạng thái

Mỗi file có ba cột: **Trên máy**, **Nháp của bạn trên Hub**, **Bản công bố**.

| Trạng thái | Nghĩa là | Bạn làm gì |
|---|---|---|
| Chờ gửi | Có thay đổi trên máy, Hub chưa nhận | Chờ, hoặc bấm **Kiểm tra ngay** |
| Đã gửi nháp, chờ công bố | Chỉ bạn đọc được bản này | Công bố trên trang Web |
| Đã công bố | Mọi người đang đọc đúng bản trên máy bạn | Không cần làm gì |
| Hub có bản mới hơn | Người khác, hoặc bạn trên Web, đã sửa tiếp | Lấy bản đó về máy nếu bạn cần |
| Cần bạn quyết định | Cả hai bên cùng thay đổi. Chưa có gì bị ghi đè | So hai bản trên trang Web, rồi chọn gửi bản trên máy hoặc giữ bản trên Hub |
| Không còn trong thư mục | File đã bị xóa hoặc đổi tên. Hub không đổi gì | Nhờ quản trị project thu hồi nếu tài liệu không còn dùng |
| Đang bị loại | File vừa có nội dung giống khóa, hoặc bị `.gitignore` loại | Sửa file. Bản trên Hub giữ nguyên |
| Hub không nhận | Lý do hiện ngay bên dưới | Sửa theo lý do |

File mới trong thư mục được liệt kê riêng và **không tự gửi**. Bấm **Chọn lại file…** để thêm.

## 3. Khi dùng Git

- Nguồn chỉ gửi từ nhánh đang mở lúc bạn chọn file. Chuyển sang nhánh khác thì ứng dụng dừng gửi. Quay lại nhánh cũ thì nó tự chạy tiếp.
- Muốn gửi từ nhánh khác, bấm **Xem và chọn lại theo nhánh đang mở…**.
- Trang Web và AI thấy mã commit của phiên bản đã công bố. Hãy commit trước khi công bố để mã đó chỉ đúng nội dung.

## 4. Mã nguồn

- AI tìm được theo tên hàm, lớp, hoặc `Lớp.phương_thức`, kèm đường dẫn, số dòng và commit.
- Đừng gửi cả kho. Hãy chọn những file nhóm thường hỏi tới.
- Nếu kho đã có chỉ mục CodeGraph và máy có lệnh `codegraph`, nút **Tìm file mà mã đã chọn dùng tới** gợi ý thêm file. Ứng dụng không tạo chỉ mục này cho bạn.

## 5. Những gì không bao giờ được gửi

File `.env`, khóa và chứng chỉ, file có chuỗi giống khóa hoặc token, file ẩn, file bị `.gitignore` loại, `node_modules` và thư viện khác, file sinh tự động, liên kết tới nơi khác, file trên 512 KB. Phần xem trước cho biết lý do của từng file.

Ứng dụng nhận ra khóa theo hình dạng, nên không thấy được mật khẩu viết như câu văn. Hãy đọc lại nội dung trước khi chọn.

## 6. Dừng gửi

| Bạn muốn | Bấm |
|---|---|
| Dừng một lúc | **Tạm dừng** |
| Bỏ một thư mục, giữ các thư mục khác | **Ngừng gửi thư mục này** |
| Bỏ hẳn quyền gửi của máy với project | **Gỡ kết nối…** |

Gỡ kết nối có tác dụng ngay trên máy, kể cả khi mất mạng. Nháp và tài liệu trên Hub giữ nguyên. Nếu lúc đó Hub đang tắt, ứng dụng sẽ báo Hub thu hồi quyền khi có mạng. Bạn cũng thu hồi được trên trang Web.

Thoát ứng dụng thì việc gửi dừng. Lần mở sau, ứng dụng tự tìm những thay đổi trong lúc nó tắt.
