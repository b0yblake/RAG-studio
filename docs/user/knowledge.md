# Quản lý quy định, lịch sử và lỗi đã xác minh

Hướng dẫn này dành cho người biên tập và quản trị project dùng trang Web của RAG Studio. Bạn làm mọi việc ở mục **Thư viện**.

## 1. Khi nào cần hồ sơ

Tài liệu thường không cần hồ sơ. Công bố xong là cả nhóm và AI tìm thấy.

Dùng hồ sơ khi tài liệu là một quy định có người phụ trách, có ngày áp dụng, thay một quy định cũ hoặc có ngoại lệ phải đọc cùng. Mỗi file nên mang một quy định.

## 2. Viết một quy định mới

1. Bấm **Tạo tài liệu**, chọn **Loại tài liệu**. Trang điền sẵn các mục cần viết.
2. Đặt đường dẫn, viết nội dung rồi bấm **Lưu nháp**. Chưa ai khác đọc được nội dung.
3. Đóng trình sửa. Ở dòng của tài liệu, bấm **Hồ sơ**, rồi **Đề xuất hồ sơ**.
4. Điền mã, phạm vi, nguồn và thời điểm có hiệu lực. Giờ bạn nhập là giờ của máy bạn; trang hiện cả giờ UTC.
5. Nếu quy định này thay một tài liệu cũ, chọn tài liệu đó ở **Thay cho**. Mã và phạm vi phải giống tài liệu cũ.
6. Nếu có ngoại lệ ở file khác, chọn file đó ở **Ngoại lệ bắt buộc**.
7. Bấm **Gửi đề xuất** và báo quản trị project.
8. Sau khi được duyệt, mở lại tài liệu, bấm **Sửa** rồi **Công bố**.

Bạn có thể công bố trước ngày áp dụng. Tới đúng thời điểm, Hub tự chuyển từ bản cũ sang bản mới, không cần ai công bố lại.

## 3. Duyệt một đề xuất (quản trị project)

Dòng có chữ **Hồ sơ chờ duyệt** cần bạn xem. Mở **Hồ sơ**, kiểm tra:

- Nội dung nháp có đúng với nguồn đã ghi không. Hub không kiểm được điều này.
- Tài liệu bị thay và thời điểm chuyển có đúng không.
- Có dòng cảnh báo rằng một tài liệu cũ sẽ có hiệu lực lại không, và bạn có muốn vậy không.
- Với tài liệu loại **Lỗi**: nguồn đã đối chiếu có còn là bản hiện hành không.

Bấm **Duyệt**, hoặc ghi lý do rồi bấm **Từ chối**.

## 4. Đọc trạng thái trong thư viện

| Trạng thái | Nghĩa |
|---|---|
| Còn hiệu lực | AI và ô tìm kiếm trả tài liệu này |
| Có hiệu lực từ … | Đã công bố, chưa tới ngày. Chưa được trả |
| Đã được thay | Bản khác đang có hiệu lực. Mở **Hồ sơ** để xem bản nào |
| Đã hết hiệu lực | Quá ngày hết hạn, không được trả nữa |
| Tạm ẩn khỏi tìm kiếm | Thiếu ngoại lệ bắt buộc, hoặc bản thay không dùng được hay bạn không xem được |

## 5. Xem ai đã đổi gì và lấy lại bản cũ

Mở tài liệu, chọn **Lịch sử**. Bảng ghi người viết, người công bố và thời điểm của từng bản. Chọn hai bản để so từng dòng.

Muốn dùng lại nội dung cũ, bấm **Tạo nháp từ bản này**. Trang mở phần so sánh với bản đang công bố. Kiểm tra rồi bấm **Công bố**. Lịch sử có thêm một bản mới; bản cũ vẫn nằm nguyên chỗ. Quyền xem và chia sẻ giữ như hiện nay.

Nếu bạn đang có một nháp khác, trang hỏi trước khi bỏ nháp đó.

## 6. Khi AI trả lời sai

1. Tìm nguồn trong thư viện, mở **Hồ sơ** và **Lịch sử** để biết AI đọc nhầm bản cũ, thiếu ngoại lệ hay nguồn sai thật.
2. Nếu nguồn sai, sửa nguồn trước theo mục 2.
3. Tạo tài liệu loại **Lỗi**. Ghi hiện tượng, kết luận đúng và cách kiểm tra lại bằng lời của bạn. Đừng dán cả cuộc hội thoại.
4. Trong hồ sơ, chọn **Nguồn đã đối chiếu** và ghi tên test liên quan. Cả hai đều bắt buộc.
5. Sau khi được duyệt và công bố, mở tài liệu, bấm **Kiểm tra bản mà AI đọc**. Chép câu mẫu vào một phiên **mới** của Claude Code. Nguồn AI dẫn phải có đúng revision trang đang hiện.

## 7. Chia sẻ và thu hồi (quản trị project)

Mở tài liệu, chọn **Quản trị**.

- **Chia sẻ cho AI chạy ngoài LAN**: mặc định tắt. Bật một kênh nghĩa là đoạn trích của tài liệu được gửi tới nhà cung cấp của kênh đó. Claude Code dùng kênh Claude cloud.
- **Thu hồi tài liệu**: ghi lý do, bấm hai lần. Từ lượt đọc kế tiếp không ai mở được nữa. Không hoàn tác được.

Thu hồi một quy định **không** làm quy định cũ có hiệu lực lại. Muốn dùng lại nội dung cũ, tạo tài liệu mới có hồ sơ mới.

## 8. Thông báo thường gặp

| Thông báo | Cách xử lý |
|---|---|
| Tài liệu loại này cần hồ sơ được duyệt | Làm bước 3–7 của mục 2 |
| Có đề xuất hồ sơ đang chờ duyệt | Chờ quản trị, hoặc bấm **Rút đề xuất** |
| Mã này đã có một tài liệu khác hiệu lực | Chọn tài liệu cũ ở **Thay cho**, hoặc sửa mã, phạm vi hay ngày |
| Hồ sơ đã được người khác đổi | Phần bạn điền vẫn còn. Chép lại phần cần giữ, đóng biểu mẫu, xem bản mới rồi đề xuất lại |
| Nguồn đối chiếu đã có bản mới | Đọc lại nguồn rồi gửi lại đề xuất |
