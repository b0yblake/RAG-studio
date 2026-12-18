# ADR 0004 · Bố cục build, dữ liệu và service của Hub trên Windows

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đề xuất** (Claude Code, S004, L01). Áp dụng cho L01–L02 cho tới khi người dùng duyệt hoặc thay bằng ADR mới. Không sửa ngược; đổi quyết định bằng ADR mới. |
| Ngày | 2026-12-18 (S004) |
| Nguồn | [PLAN.md L01](../../PLAN.md#l01), [3.2, 3.4](../../PLAN.md#arch), [ADR 0001](0001-lan.md) quyết định 1 và 5, rủi ro A2 |
| Liên quan | [Runbook service](../runbooks/hub-service.md) · [STATUS V02, D05](../implementation/STATUS.md#blockers) · ADR 0002 (quyền, L02) · ADR 0003 (OAuth, L09) |

## Bối cảnh

L01 dựng Hub là dịch vụ duy nhất giữ dữ liệu. Cần chốt bốn điều trước L02:

- nơi đặt đầu ra build và dữ liệu thử;
- data root mặc định và luật kiểm tra;
- cách đảm bảo chỉ có một writer;
- cách cài Hub thành Windows Service với quyền tối thiểu.

Rủi ro A2 của ADR 0001 (OneDrive, ổ mạng) cần câu trả lời cụ thể.

## Quyết định

1. **Repo và đầu ra build.** Repo nằm ở ổ cục bộ cố định, ngoài OneDrive (`D:\RAG-Studio-Start`, doctor `repo-location OK`).
   - Cargo dùng `target\` mặc định trong repo. npm dùng `apps\web\node_modules\` và `apps\web\dist\`. Cả ba đều bị `.gitignore`.
   - Kết quả verify nằm trong `artifacts\`, cũng bị `.gitignore`, và đã lọc tên người dùng, tên máy, đường dẫn tuyệt đối.
   - Toolchain ghim bằng `rust-toolchain.toml` (1.100.1 MSVC), `Cargo.lock` và `package-lock.json` (`save-exact`).
2. **Tách cấu hình dev khỏi dữ liệu thật.**
   - Test và verify luôn dùng data root tạm riêng trong `%TEMP%` (tempfile hoặc thư mục ngẫu nhiên) và xóa khi xong.
   - Chế độ console `rag-hub run` nhận `--data-root` hoặc `RAG_HUB_DATA_ROOT`.
   - Không có giá trị mặc định nào trỏ vào repo.
3. **Data root.** Mặc định là `%ProgramData%\RAGStudio\Hub`.
   - Bố cục: `hub.lock`, `db\hub.sqlite3` (WAL), `logs\hub.YYYY-MM-DD.log` (14 ngày).
   - Hub từ chối: đường dẫn tương đối, có `..`, UNC, `\\?\UNC`, đường dẫn thiết bị, ổ không phải Fixed (mạng, ổ rời), thư mục trong OneDrive. Từ chối thì thoát mã `4`.
   - Kiểm trên thư mục tổ tiên sâu nhất đang tồn tại, sau khi chuẩn hóa.
4. **Một writer.** Hub giữ khóa hệ điều hành trên `hub.lock` suốt thời gian chạy. Tiến trình thứ hai trên cùng data root thoát mã `3` trước khi mở DB. Trong tiến trình, mọi lượt ghi đi qua một luồng writer với hàng đợi giới hạn. Đọc dùng kết nối chỉ đọc.
5. **Thư mục cài.** Mặc định là `%ProgramFiles%\RAGStudio\Hub`, gồm `rag-hub.exe` và `web\`; Hub tự tìm `web\` cạnh file chạy. Data root và thư mục cài không được chứa nhau.
6. **Service và quyền tối thiểu.**
   - Tên mặc định `RAGStudioHub`, chạy dưới tài khoản ảo `NT SERVICE\RAGStudioHub`.
   - SID service `unrestricted`. Chỉ giữ `SeChangeNotifyPrivilege`. Khởi động tự động trễ.
   - Recovery: khởi động lại sau 5/30/60 s, đặt lại sau 1 ngày, áp dụng cả khi thoát mã khác 0.
   - ACL: service chỉ đọc và chạy thư mục cài, Modify data root. Data root bỏ kế thừa, chỉ cấp cho SYSTEM, Administrators và service.
   - Quyền cài (Administrators, một lần, qua UAC) tách khỏi quyền chạy.
7. **Mạng.** Bind mặc định là `127.0.0.1:8640`. Địa chỉ không phải loopback bị từ chối với mã `4`, cả ở Hub lẫn script cài, cho tới profile LAN ở L02. Script không đụng tới firewall.
8. **Dừng.** SCM Stop và Shutdown đi cùng đường `Hub::shutdown` với Ctrl+C và Ctrl+Break của console.
   - Hub báo StopPending với wait hint 35 s, chờ writer tối đa 30 s, đóng DB, nhả khóa rồi mới báo Stopped.
   - Khi tắt máy, Windows chỉ cho service một khoảng thời gian giới hạn. Dữ liệu đã commit vẫn bền nhờ SQLite WAL với `synchronous=FULL`; lượt ghi dở sẽ rollback.
   - Việc đăng ký PRESHUTDOWN để kéo dài thời gian chờ xét lại ở L15 khi đã có job thật.
9. **Mã thoát** dùng chung cho console, service và script:

   | Mã | Ý nghĩa |
   |---|---|
   | 0 | Thành công |
   | 1 | Lỗi |
   | 2 | Sai cách dùng (ví dụ chạy chế độ service ngoài SCM) |
   | 3 | Data root đang bị Hub khác giữ |
   | 4 | Cấu hình không hợp lệ |
   | 5 | Không mở được cổng nghe |

   Service báo mã của Hub dưới dạng service-specific exit code.

## Phương án đã cân nhắc

| Phương án | Lý do không chọn |
|---|---|
| LocalSystem | Quyền quá rộng cho dịch vụ có cổng mạng |
| LocalService | Dùng chung danh tính với các service khác, nên không cấp được ACL riêng cho data root |
| Tài khoản người dùng có mật khẩu | Phải quản lý và xoay mật khẩu; tài khoản ảo đủ dùng cho máy đơn lẻ |
| Trình bọc service bên ngoài | Thêm phụ thuộc; crate `windows-service` đã đáp ứng start, stop và báo trạng thái |
| Data root trong thư mục cài | Service sẽ cần quyền ghi lên chính chương trình của nó, và cập nhật bản cài dễ đụng dữ liệu |
| DB trên ổ mạng hoặc OneDrive | Trái ADR 0001: khóa và WAL của SQLite không an toàn qua SMB hoặc đồng bộ đám mây |

## Hệ quả

- A2 của ADR 0001 được trả lời bằng luật kiểm data root (quyết định 3), kiểm cả ở Hub lẫn script cài. Vị trí `target\` và dữ liệu thử đã ghi ở quyết định 1–2. Như vậy V02 đóng hoàn toàn.
- Người dùng khác trên máy H không đọc được DB trực tiếp; mọi truy cập phải đi qua API của Hub. Sao lưu cần quyền admin hoặc đi qua Hub (L14).
- Đổi tên service thì đổi luôn tài khoản ảo và ACL; script cài và gỡ xử lý theo tên.
- Chưa kiểm khởi động lại máy thật (tự khởi động mới kiểm bằng cấu hình). Kiểm trên H ở L15/L16 cùng bộ cài.
