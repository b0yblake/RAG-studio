# ADR 0012 · Ứng dụng Windows cho máy khách

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đã duyệt** bởi người dùng 2026-12-26T10:13+07:00 ([STATUS D31](../implementation/STATUS.md#blockers)). Soạn bởi Claude Code (S005, L10). Muốn đổi quyết định thì viết ADR mới. |
| Ngày | 2026-12-26 (S005) |
| Nguồn | [PLAN.md L10](../../PLAN.md#l10), mục 4.1, 4.4, 4.6, [CS329Z L10](../../CS329Z-PHASES.md#l10) |
| Liên quan | [ADR 0007](0007-device-pairing-and-ai-read.md) (ghép thiết bị) · [ADR 0008](0008-claude-code-mcp-stdio.md) (Claude Code qua stdio) · [Hướng dẫn](../user/desktop.md) · [UAT](../uat/desktop.md) |

## Bối cảnh

Người dùng đã nối được Claude Code với Hub bằng trang Web và `rag-bridge.exe`. Ứng dụng Windows chỉ làm việc đó dễ hơn: chọn Hub, ghép máy, chọn thư mục, thu hồi. Nó không được trở thành nơi thứ hai giữ kho, không được bắt máy khác cài theo, và không được mở quyền hệ điều hành cho một trang web từ xa.

## Quyết định

### 1. Ba tiến trình, ba vòng đời

| Tiến trình | Chạy khi | Làm gì |
|---|---|---|
| `rag-hub.exe` trên H | Luôn chạy (service) | Kho, quyền, chỉ mục |
| `rag-mcp.exe` trên máy khách | Claude Code khởi động nó | Đọc kho cho AI |
| `rag-studio.exe` trên máy khách | Người dùng mở | Cài đặt kết nối. Không nằm trên đường AI đọc kho |

- Thoát `rag-studio.exe` không dừng hai tiến trình kia. Máy không cài ứng dụng vẫn dùng đủ chức năng bằng Web và `rag-bridge.exe`.
- Đóng cửa sổ thì thoát. Giữ ứng dụng ở khay hệ thống là một tùy chọn, mặc định tắt.
- Mỗi người dùng Windows chỉ chạy một bản. Mở lần nữa thì cửa sổ đang có hiện lại.
- Ở L10 ứng dụng chưa theo dõi file nào. Watcher thuộc L11 và sẽ dừng cùng ứng dụng.

### 2. Cửa sổ chỉ là giao diện đóng gói

- Tauri 2, ghim `tauri` 2.13.1. Bản 3 còn alpha.
- Cửa sổ chỉ nạp file có sẵn trong chương trình. Không nạp trang của Hub, không có dev server, kể cả ở bản debug. Web được mở bằng trình duyệt hệ thống, chỉ với địa chỉ của Hub đã tin cậy.
- Trang trong cửa sổ gọi được đúng 20 lệnh của ứng dụng. Không cấp quyền nào của Tauri hay plugin. Không có lệnh nào chạy một dòng lệnh do trang đưa vào, mở một URL tùy ý hoặc trả về credential.
- CSP `default-src 'none'`, chỉ cho phép script, style, ảnh đóng gói và kênh lệnh nội bộ.
- **Webview không có mạng.** Mọi yêu cầu ngoài file đóng gói và kênh lệnh đi tới một proxy không tồn tại. Chỉ dùng `on_navigation` là chưa đủ: phép thử ngày 2026-12-26 cho thấy WebView2 đã gửi yêu cầu trước khi nhận lệnh hủy, và trang cảnh báo chứng chỉ của nó chiếm cửa sổ.
- Webview chạy ở chế độ ẩn danh. Trang không lưu gì qua các lần mở.

### 3. Phần việc nằm trong crate không có cửa sổ

- `rag-desktop-core` chứa mọi quy tắc và được test với Hub HTTPS thật trong tiến trình. `rag-desktop` chỉ có cửa sổ, khay và phần nối lệnh.
- Ghép máy, lưu credential bằng DPAPI, sửa cấu hình Claude Code đều dùng lại mã của `rag-bridge`. Hai công cụ đọc và ghi cùng một danh sách binding, nên dùng lẫn được.
- `packages/ui` chứa phần giao diện giống nhau giữa Web và ứng dụng.

### 4. Tin cậy một Hub

- Địa chỉ phải là `https://`. Chứng chỉ được Windows tin, hoặc khớp file CA do quản trị viên cung cấp. Không có nút bỏ qua.
- Khi dùng file CA, cửa sổ hiện dấu vân tay SHA-256 để người dùng đối chiếu. Hub chỉ được lưu sau khi họ xác nhận.
- Ứng dụng giữ một bản sao của file CA. File có khóa riêng bị từ chối.

### 5. Kết nối một thư mục

- Binding gắn với `project_id` do Hub cấp. Tên project chỉ để hiển thị, luôn kèm 8 ký tự đầu của ID, nên hai project hay hai thư mục trùng tên không bị nhầm.
- Hub trả thêm `project_name` khi cấp credential, vì thiết bị không có quyền liệt kê project.
- Bước xem trước không thay đổi gì. Ứng dụng không đọc, không liệt kê và không ghi file trong thư mục được chọn.
- Sau khi kết nối, ứng dụng chạy đúng `rag-mcp.exe` mà Claude Code sẽ chạy và kiểm tra project, ba công cụ, số tài liệu. Kết quả này nói về đường đọc. Cửa sổ ghi rõ Claude Code **chưa xác minh**.
- Mã ghép dành cho kênh khác bị từ chối trước khi đổi lấy credential.
- ChatGPT có bước riêng chỉ hiện điều kiện và trạng thái. Không hỏi thư mục, không hỏi khóa API. ChatGPT nằm ngoài bản đầu ([D30](../implementation/STATUS.md#blockers)).

### 6. Dữ liệu trên máy khách

`%LOCALAPPDATA%\RAGStudio\desktop` có cài đặt, bản sao CA và thư mục làm việc của WebView2. `%LOCALAPPDATA%\RAGStudio\bridge` có binding và credential đã mã hóa. Không có nội dung tài liệu, vector, model hay token dạng rõ.

## Phương án đã loại

- **Nạp trang Web của Hub vào cửa sổ**: nhanh hơn, nhưng Hub bị chiếm sẽ có đường tới quyền hệ điều hành của mọi máy khách.
- **Đăng nhập tài khoản Hub trong ứng dụng**: máy khách sẽ giữ phiên có quyền sửa. Người dùng vẫn đăng nhập trên Web, ứng dụng chỉ giữ credential chỉ đọc.
- **Để ứng dụng làm trung gian cho AI**: tắt ứng dụng thì AI mất kho.
- **Tauri CLI và bộ cài**: để L14.

## Bằng chứng

`scripts/smoke-desktop.ps1 -Profile lab` chạy `rag-studio.exe` thật bên cạnh một bộ thư mục đóng vai máy không cài ứng dụng, với Hub HTTPS trên loopback và Claude Code CLI giả. Kết quả ghi ở [STATUS](../implementation/STATUS.md#tasks-l10).

## Rủi ro còn lại

- Chưa thử trên hai máy thật, với Claude Code thật, và chưa có người kiểm khay hệ thống, hộp chọn thư mục, màn hình 150% ([UAT](../uat/desktop.md)).
- WebView2 vẫn tự ghi khoảng 6 MB file làm việc của nó.
- Cờ dòng lệnh cắt mạng của WebView2 là hành vi của Chromium, không phải API được cam kết. Smoke có một cổng bẫy để phát hiện khi hành vi này đổi.
- Chương trình chưa được ký số (L14).
