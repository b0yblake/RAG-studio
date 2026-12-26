# ADR 0013 · Nháp từ thư mục và mã nguồn

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đã duyệt** bởi người dùng 2026-12-26T13:12+07:00 ([STATUS D35](../implementation/STATUS.md#blockers)). Soạn bởi Claude Code (S005, L11). Muốn đổi quyết định thì viết ADR mới. |
| Ngày | 2026-12-26 (S005) |
| Nguồn | [PLAN.md L11](../../PLAN.md#l11), mục 3.1–3.4, K02, [CS329Z L11](../../CS329Z-PHASES.md#l11) |
| Liên quan | [ADR 0005](0005-documents-and-search.md) (nháp, phiên bản, locator) · [ADR 0007](0007-device-pairing-and-ai-read.md) (ghép thiết bị) · [ADR 0012](0012-desktop-app.md) (ứng dụng Windows) · [API](../api/folder-sync.md) · [Hướng dẫn](../user/folder-sync.md) · [UAT](../uat/folder-sync.md) |

## Bối cảnh

Tài liệu của nhóm thường nằm trong kho mã, sửa bằng trình soạn thảo quen thuộc. Chép tay lên Web thì bản trên Hub sớm cũ đi. Nhưng một công cụ tự tải thư mục lên kho chung lại dễ gây hại hơn: lộ khóa trong file `.env`, đưa nội dung nhánh thử nghiệm cho cả nhóm đọc, hoặc ghi đè bản của người khác.

## Quyết định

### 1. Gửi nháp là một quyền riêng

- Binding có mục đích: `read` cho AI đọc, `sync` để gửi nháp. Hai loại token có tiền tố khác nhau (`rgd_`, `rgu_`). Hub từ chối token dùng sai mục đích.
- Token `sync` chỉ gọi được hai endpoint: hỏi vài đường dẫn đang ở trạng thái nào, và lưu một file thành nháp. Nó không đọc nội dung nào, không công bố, không thu hồi tài liệu. `rag-mcp` không dùng được token này, nên AI không bao giờ có quyền ghi.
- Chỉ Editor trở lên ghép được loại `sync`. Vai trò được xét lại ở mỗi lần gửi.
- Loại `sync` luôn ở kênh `internal`. Muốn AI trên cloud đọc một tài liệu, quản trị project vẫn phải chia sẻ tài liệu đó như trước.

### 2. Người dùng chọn từng file

- Mỗi nguồn là một thư mục và một danh sách file đã duyệt. Loại **tài liệu** chỉ nhận `docs/rag/**/*.md`. Loại **mã nguồn** chỉ nhận TypeScript và JavaScript, và không chọn sẵn file nào.
- Xem trước chỉ đọc trên máy. File mới xuất hiện sau đó được liệt kê, không tự gửi, và Hub không biết tên của chúng.
- Luôn loại, kể cả khi người dùng muốn: file `.env`, khóa và chứng chỉ, văn bản có chuỗi giống khóa hoặc token, file ẩn, file bị `.gitignore` loại, thư viện phụ thuộc, file sinh tự động, kho Git nằm bên trong, symlink, junction, hard link, file trên 512 KB, file không phải UTF-8.
- `AGENTS.md`, `CLAUDE.md` của kho được hiện cho người dùng đọc trước khi chọn và không được gửi. Ứng dụng không tự diễn giải các quy tắc đó.
- Mọi quy tắc được kiểm lại trên chính file đang mở ngay trước khi gửi. Hub kiểm lại một lần nữa phần khóa và token.

### 3. Đồng bộ chỉ tạo nháp

- Sự kiện của `notify` chỉ là lời nhắc. Mỗi lượt đều quét lại thư mục và so SHA-256 với Hub. Có một lượt quét mỗi 5 phút, khi mở ứng dụng và khi máy vừa thức dậy, nên mất sự kiện chỉ làm chậm.
- Chờ thư mục yên 1,5 giây rồi mới gửi, tối đa 30 giây sau thay đổi đầu tiên.
- Mỗi file nhớ `document_id`, bản công bố nó dựa vào và ETag của nháp. Hub từ chối khi một trong ba đã khác. Khi đó ứng dụng dừng ở file ấy và để người dùng chọn: gửi bản trên máy thành nháp mới, hoặc giữ bản trên Hub.
- Không có nút công bố trong ứng dụng. Xóa hay đổi tên file trên máy không đổi gì trên Hub, chỉ hiện lời nhắc.

### 4. Một nguồn gắn với một nhánh Git

- Nhánh lúc người dùng duyệt được ghi lại. Ở nhánh khác, ở detached HEAD hoặc khi Git đang chạy dở, nguồn dừng gửi và nói lý do.
- Nháp mang mã commit và cờ “có thay đổi chưa commit”. Tên nhánh, thông điệp commit và đường dẫn trên máy không được gửi. Khi công bố, dấu này gắn cố định vào phiên bản.
- Ứng dụng đọc `HEAD` và refs như file. Lệnh Git duy nhất nó chạy là `ls-tree`, không chạy hook hay bộ lọc của kho.

### 5. Gỡ kết nối dừng ngay trên máy

Lệnh gỡ được ghi xuống đĩa trước, rồi mới báo Hub. Nếu Hub đang tắt, ứng dụng không gửi gì nữa, kể cả sau khi khởi động lại, và báo Hub khi có mạng.

### 6. Mã nguồn được chia theo symbol

- `rag-parser` dùng tree-sitter cho TypeScript, TSX, JavaScript. Mỗi hàm, lớp, phương thức là một đoạn riêng, với `section_path` dạng `RefundService > close`, dòng đầu và dòng cuối. Tìm `RefundService.close` ra đúng phương thức.
- Kết quả đọc cho AI có thêm `git.commit` của phiên bản đã công bố, vì bản đang mở trên máy người hỏi có thể khác.
- Bộ chia tài liệu Markdown giữ khóa `md-lines-v1`, bộ chia mã có khóa riêng `code-symbols-v1`. Tài liệu đã có không phải lập chỉ mục lại.
- tree-sitter là mã C đọc văn bản do người khác viết. Hai mẫu văn bản đã làm nó tràn stack hoặc dùng hết bộ nhớ khi thử. Vì vậy nó chạy trên luồng riêng có stack 128 MB và dừng khi đã xin 128 MB. Không đọc được thì file vẫn được lập chỉ mục theo dòng.

### 7. CodeGraph chỉ được đọc

Nếu kho đã có `.codegraph` và máy đã cài lệnh `codegraph`, người dùng bấm được “Tìm file mà mã đã chọn dùng tới”. Ứng dụng chỉ chạy `codegraph callees`, trên máy, có giới hạn thời gian. Kết quả là gợi ý để chọn thêm file. Ứng dụng không tạo, không cập nhật chỉ mục và không gửi nó lên Hub.

## Phương án đã loại

- **Dùng token của AI để gửi**: một token bị lộ sẽ vừa đọc vừa ghi.
- **Tự gửi mọi file khớp mẫu**: file mới có thể chứa thứ người dùng chưa nhìn tới.
- **Tự công bố khi ở nhánh chính**: một lần lưu dở sẽ tới cả nhóm.
- **Hub tự kéo từ kho Git**: Hub phải giữ credential của kho mã và đọc được mọi file trong đó.
- **Gửi chỉ mục CodeGraph lên Hub**: chỉ mục chứa cả phần mã người dùng không chọn.

## Bằng chứng

`scripts/smoke-sync.ps1 -Profile lab` chạy ứng dụng, Hub HTTPS và `rag-mcp.exe` thật trên loopback, với một kho Git tạm có đánh dấu trong từng loại file bị loại. `crates/sync/tests/sync_hub.rs` kiểm thêm đầu vào của model embedding. Kết quả ghi ở [STATUS](../implementation/STATUS.md#tasks-l11).

## Rủi ro còn lại

- Chưa thử trên hai máy thật và chưa chạy lệnh `codegraph` thật ([UAT](../uat/folder-sync.md)).
- Phép nhận khóa và token dựa trên hình dạng. Mật khẩu viết như câu văn không bị phát hiện. Bước xem trước và danh sách chọn file là lớp chính.
- Editor khác trong project thấy tên của tài liệu mới trước khi nó được công bố, như với nháp tạo trên Web. Họ không đọc được nội dung.
- Chỉ Hub có quyền thu hồi tài liệu. Trang Web có nút đó từ L12 ([ADR 0014](0014-knowledge-profiles.md)).
- Watcher chỉ chạy khi ứng dụng đang mở hoặc ở khay hệ thống.
