# ADR 0016 · Sao lưu, khôi phục và nguồn đối chiếu quyền

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đã duyệt** bởi người dùng 2026-12-27T09:08+07:00 ([STATUS D44](../implementation/STATUS.md#blockers)). Soạn bởi Claude Code (S005, L14). Muốn đổi quyết định thì viết ADR mới. |
| Ngày | 2026-12-27 (S005) |
| Nguồn | [PLAN.md L14](../../PLAN.md#l14), LAN13, [K07](../../PLAN.md#k07), [CS329Z L14](../../CS329Z-PHASES.md#l14) và mục 6 điểm 4 |
| Liên quan | [Vận hành](../operations/recovery.md) · [Báo cáo đo](../quality/reports/l14-recovery.md) · [UAT](../uat/recovery.md) · [ADR 0004](0004-hub-windows-layout.md) |

## Bối cảnh

Mọi tài liệu, phiên bản và quyền chỉ nằm trên H. Sao lưu cơ sở dữ liệu thì dễ, nhưng một bản sao lưu luôn cũ hơn hiện tại. Nếu chỉ chép lại, người vừa bị gỡ khỏi project sẽ đọc được trở lại, tài liệu vừa thu hồi sẽ hiện lại, và thiết bị đã mất sẽ dùng lại được.

PLAN yêu cầu đối chiếu các lệnh thu hồi xảy ra sau bản sao lưu. CS329Z yêu cầu chọn rõ nguồn đối chiếu và thử cả khi nguồn đó cũng mất.

## Quyết định

### 1. Sao lưu tại một thời điểm, trong lúc Hub chạy

- Một tiến trình riêng mở thư viện chỉ để đọc, giữ một giao dịch đọc và chép bằng SQLite Backup API. Giao dịch đó giữ cho không trang nào bị dọn trong lúc chép. Nội dung tài liệu nằm trong cùng cơ sở dữ liệu, nên một điểm cắt đủ cho cả nội dung lẫn thông tin quản lý.
- Trước khi ghi file, Hub kiểm mọi trang, băm lại từng nội dung và dò mọi nơi tham chiếu tới nội dung. Một nội dung hỏng thì **không** có bản sao lưu: ghi đè một bản tốt bằng một bản hỏng là cách mất dữ liệu phổ biến.
- File được ghi dưới tên tạm, đọc lại, so mã băm rồi mới đổi tên. Bản cũ không bao giờ bị ghi đè.
- File model, chứng thư TLS và cấu hình service không nằm trong bản sao lưu. Bản sao lưu ghi tên model đang dùng để biết phải nhập lại model nào.

### 2. Khóa trên H chỉ khóa được, không mở được

- Bản sao lưu được mã hóa bằng khóa công khai (HPKE: X25519, HKDF-SHA256, AES-256-GCM). Khóa sao lưu ở H, khóa khôi phục ở nơi khác. Ai lấy được H cũng không đọc được các bản sao lưu cũ.
- Khóa sao lưu còn mang một bí mật để đóng dấu file. Người chỉ có khóa công khai không tạo được bản sao lưu giả mà lệnh khôi phục chấp nhận. Người chiếm được H thì tạo được, và điều đó không tránh được bằng cách này.
- Mất khóa khôi phục là mất mọi bản sao lưu. Tài liệu vận hành yêu cầu giữ hai bản khóa ở hai nơi.

### 3. Quyền sau bản sao lưu lấy từ đâu

Người khôi phục phải nêu đúng một nguồn. Không có giá trị mặc định.

| Nguồn | Khi nào có | Kết quả |
|---|---|---|
| Cơ sở dữ liệu của H cũ | Đĩa còn đọc được | Biết đủ mọi thay đổi. Quyền có ở cả hai bên có hiệu lực ngay |
| `rag-access.ragb`, xuất vài phút một lần | H mất hẳn | Biết tới lần xuất cuối. Quyền là phần giao của hai bên, rồi **chờ người duyệt** |
| Không còn gì | Mất cả hai | Mọi quyền chờ duyệt, mọi mật khẩu không còn được tin, kênh cloud đóng, liên kết danh tính bị bỏ |

- Phần giao chỉ có thể làm quyền hẹp đi. Quyền cấp thêm sau bản sao lưu phải được cấp lại.
- File quyền cũ hơn bản sao lưu bị từ chối.
- Người duyệt xem danh sách rồi xác nhận từng project hoặc tất cả. Trước đó tài khoản không đăng nhập được, và profile `lan` không khởi động nếu chưa có tài khoản vận hành nào.

### 4. Mọi thứ đang mở đều kết thúc

Phiên đăng nhập, mã ghép, thiết bị, token và job dở dang đều hết hiệu lực. Mỗi project nhận snapshot có mã mới. Mã của Hub cũ không bao giờ khớp lại, nên bộ nhớ đệm và con trỏ phân trang cũ không dùng được.

### 5. Hết chỗ và lỗi kho được nói rõ

- Ổ đầy trả `503 storage_full`, không gộp vào lỗi chung. Trang soạn thảo giữ nội dung và bảo người dùng báo người phụ trách Hub.
- Kho không đọc hoặc ghi được thì từ chối. Hub không trả nội dung từ bộ nhớ đệm và không bỏ qua bước kiểm quyền.
- Log ở chế độ console đi qua hàng đợi. Trước đây, nếu không ai đọc đầu ra lỗi của Hub thì sau vài trăm dòng log, Hub đứng lại hoàn toàn. Service ghi log ra file nên không gặp lỗi này.

## Hệ quả

- Có hai lịch phải đặt trên H: sao lưu hằng ngày và xuất quyền vài phút một lần. Thiếu lịch thứ hai thì một lần mất H hẳn sẽ buộc mọi người đặt lại mật khẩu.
- Một quyền bị thu hồi trong khoảng từ lần xuất cuối tới lúc hỏng vẫn có thể nằm trong danh sách chờ duyệt. Vì vậy bước duyệt có người không được bỏ.
- Sau khi khôi phục, mọi người đăng nhập lại và ghép lại máy.
- Khôi phục không gộp hai thư viện. Thay đổi sau bản sao lưu được liệt kê để làm lại bằng tay, kể cả khi còn ổ đĩa cũ. Nếu ổ cũ còn tốt nguyên thì nên chuyển nguyên data root thay vì khôi phục.
- Trong lúc sao lưu, file nhật ký ghi trước của SQLite lớn thêm bằng lượng dữ liệu ghi trong lúc đó.

## Phương án đã loại

- **Chép file `.sqlite`:** thiếu phần còn nằm trong nhật ký ghi trước. PLAN cấm.
- **Dừng Hub để chép:** an toàn nhưng người dùng sẽ bỏ sao lưu ban ngày.
- **Mã hóa bằng mật khẩu hoặc DPAPI:** DPAPI gắn với H nên mất H là mất bản sao lưu. Mật khẩu phải nằm trên H để chạy tự động, nên ai vào được H đều đọc được mọi bản cũ.
- **Nhân bản liên tục sang máy thứ hai:** giảm khoảng mất dữ liệu nhưng thêm một máy giữ toàn bộ nội dung đọc được. Để dành cho E02 nếu cần.
- **Tin quyền trong bản sao lưu và chỉ cảnh báo:** trả lại quyền đã thu hồi cho tới khi có người đọc cảnh báo.
