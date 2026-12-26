# Dùng ứng dụng RAG Studio trên Windows

Hướng dẫn này dành cho người muốn hỏi kho kiến thức trong Claude Code trên máy của mình. Ứng dụng giúp chọn Hub, ghép máy, chọn thư mục và thu hồi quyền.

Muốn gửi tài liệu từ thư mục lên Hub, xem [Gửi nháp từ thư mục](folder-sync.md). Kết nối AI không gửi file nào của bạn.

Ứng dụng là tùy chọn. Trang Web của Hub và `rag-bridge.exe` làm được cùng việc đó ([hướng dẫn](claude.md)). Bạn hỏi trong Claude Code, không hỏi trong ứng dụng.

## 1. Cần có

- `rag-studio.exe`, `rag-mcp.exe` và `rag-bridge.exe` cùng phiên bản, đặt **cùng một thư mục**. Không cần quyền quản trị.
- Địa chỉ Hub, dạng `https://…`. Nếu quản trị viên đưa kèm một file CA (`.pem`), hãy lưu file đó.
- Tài khoản trên Hub, có quyền đọc project. Quản trị project đã mở kênh **Claude cloud** và chia sẻ tài liệu cho kênh đó.
- Claude Code đã cài.

## 2. Thêm Hub

1. Mở **Cài đặt**, nhập địa chỉ Hub. Chọn file CA nếu có.
2. Bấm **Kiểm tra Hub**.
3. Nếu dùng file CA, so dấu vân tay trên màn hình với dấu vân tay quản trị viên cung cấp. Khớp thì mới bấm **Tin cậy Hub này**.

Nếu ứng dụng báo máy không tin chứng chỉ của Hub, hãy hỏi quản trị viên. Ứng dụng không có cách bỏ qua bước này.

## 3. Kết nối một thư mục

1. Trên trang Web của Hub, mở **Kết nối AI**, chọn project và kênh **Claude cloud**, tạo mã ghép. Mã dùng được trong 5 phút.
2. Trong ứng dụng, mở **Kết nối AI** → **Thêm kết nối**, chọn Hub rồi chọn Claude Code.
3. Dán lệnh hiện trên trang Web để điền sẵn project và tên máy, rồi gõ mã ghép.
4. Quay lại trang Web, kiểm tra tên máy và bấm **Xác nhận**.
5. Chọn thư mục bạn mở bằng Claude Code. Bấm **Xem trước** và đọc thư mục, project, lệnh sẽ chạy. Bước này chưa thay đổi gì.
6. Bấm kết nối. Ứng dụng kiểm tra đường đọc và cho biết số tài liệu đọc được.
7. Mở **hội thoại mới** trong Claude Code tại thư mục đó, gõ `/mcp` để thấy `rag-studio`.

Ứng dụng ghi “Claude Code: chưa xác minh” vì nó chỉ kiểm tra được đường đọc, không kiểm tra được chính Claude Code. Bước 7 mới là phép kiểm đó.

Hai project có thể trùng tên. Ứng dụng luôn hiện thêm 8 ký tự đầu của mã project. Hãy so với mã trên trang Web.

## 4. Hằng ngày

| Bạn muốn | Làm ở đâu |
|---|---|
| Xem Hub có hoạt động không, project có bao nhiêu tài liệu | **Tổng quan** |
| Đọc, sửa, công bố tài liệu, xem quyền | **Mở Web** (mở trong trình duyệt của bạn) |
| Kiểm tra lại một thư mục | **Kết nối AI** → **Kiểm tra** |
| Thôi dùng một thư mục | **Kết nối AI** → **Ngắt kết nối** |
| Bỏ hẳn quyền của máy với một project | **Kết nối AI** → **Thu hồi kết nối** |

Bạn có thể đóng ứng dụng. Claude Code vẫn đọc được kho. Muốn ứng dụng ở lại khay hệ thống khi đóng cửa sổ, bật tùy chọn trong **Cài đặt**.

## 5. Khi có lỗi

| Thông báo | Bạn làm gì |
|---|---|
| Không kết nối được Hub | Kiểm tra mạng LAN và địa chỉ. Số liệu cũ được ẩn đi, không phải bị mất. |
| Mã này dành cho kênh khác | Tạo mã mới trên kênh Claude cloud. |
| Chưa ai xác nhận thiết bị | Tạo mã mới và bấm **Xác nhận** trên trang Web trong 2 phút. |
| Thư mục đã nối tới cùng project qua kết nối khác | Ngắt kết nối cũ trước. |
| Claude Code đã có một server cùng tên | Đặt tên khác ở bước chọn thư mục. Không có gì bị thay đổi. |
| Không tìm thấy Claude Code | Mở terminal trong thư mục đó và chạy lệnh ứng dụng đưa ra. |
| Quyền đã bị thu hồi hoặc hết hạn | Ghép lại (mục 3). Quyền có hạn 30 ngày. |
| Không thu hồi được vì mất mạng | Kết nối vẫn còn trong danh sách. Thử lại khi có mạng, hoặc thu hồi trên trang Web. |

## 6. Dữ liệu trên máy bạn

Ứng dụng lưu danh sách Hub, danh sách kết nối và quyền đọc đã mã hóa theo tài khoản Windows, trong `%LOCALAPPDATA%\RAGStudio`. Nó không lưu tài liệu, không giữ mật khẩu Hub, và không đọc file trong thư mục bạn kết nối với AI. Chỉ thư mục bạn thêm ở **Nguồn đồng bộ** mới được đọc.

Trước khi bỏ ứng dụng khỏi máy, hãy thu hồi các kết nối.
