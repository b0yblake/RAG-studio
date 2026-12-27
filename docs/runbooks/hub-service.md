# Runbook · Cài và vận hành Hub dạng Windows Service

| Trường | Giá trị |
|---|---|
| Áp dụng | L01 trở đi, **chỉ loopback**. Profile LAN (TLS, ACL mạng, firewall) thuộc L02. Bộ cài chính thức thuộc L15. |
| Người dùng runbook | Quản trị máy lab H (vai trò ADM/H trong [ADR 0001](../adr/0001-lan.md)), trên máy đã được phép cài. |
| Quyết định liên quan | [ADR 0004](../adr/0004-hub-windows-layout.md) · [STATUS D05](../implementation/STATUS.md#blockers) |
| Script | `scripts/service/install-hub-service.ps1`, `uninstall-hub-service.ps1`, `check-hub-service.ps1` (cùng dùng `ServiceLib.ps1`) |

## 1. Tách quyền cài khỏi quyền chạy

| | Quyền cài | Quyền chạy |
|---|---|---|
| Ai | Một tài khoản trong Administrators, chạy script một lần qua UAC | Tài khoản ảo `NT SERVICE\RAGStudioHub`, không mật khẩu, không đăng nhập được |
| Thư mục cài `%ProgramFiles%\RAGStudio\Hub` | Toàn quyền | Chỉ đọc và chạy (không sửa được chính chương trình của mình) |
| Data root `%ProgramData%\RAGStudio\Hub` | Toàn quyền | Modify (không đổi ACL, không lấy quyền sở hữu). Users, Everyone, Authenticated Users **không** có quyền |
| Đặc quyền Windows | — | Chỉ `SeChangeNotifyPrivilege` |
| Mạng | — | Chỉ `127.0.0.1` cho đến L02 |

Không chạy service dưới LocalSystem hoặc tài khoản người dùng. Không đặt data root trên ổ mạng, UNC, ổ rời hoặc OneDrive; cả script và Hub đều từ chối.

## 2. Chuẩn bị (không cần admin)

Chạy từ gốc repo bằng PowerShell 7:

```powershell
cargo build --release --locked -p rag-hub
npm.cmd --prefix apps/web ci
npm.cmd --prefix apps/web run build
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L01   # mong đợi exit 0, AUTO_PASS
```

## 3. Cài (cần admin)

Mở **PowerShell 7 bằng Run as administrator** tại gốc repo:

```powershell
pwsh.exe -NoProfile -File .\scripts\service\install-hub-service.ps1 `
  -SourceExe .\target\release\rag-hub.exe -WebDist .\apps\web\dist
```

Tham số tùy chọn: `-ServiceName` (mặc định `RAGStudioHub`), `-InstallDir`, `-DataRoot`, `-Bind` (mặc định `127.0.0.1:8640`, chỉ loopback), `-NoStart`.

Script làm theo thứ tự:

1. Kiểm đầu vào: tên service, bind loopback, ổ cục bộ cố định, thư mục cài trống, data root trống hoặc chỉ chứa file của Hub, cổng trống, `rag-hub.exe --version` chạy được.
2. Chép `rag-hub.exe` và `web\` vào thư mục cài.
3. Tạo service khởi động tự động (trễ), chuyển sang tài khoản ảo, SID service `unrestricted`, chỉ một đặc quyền.
4. Đặt recovery: khởi động lại sau 5 s, 30 s, 60 s; đặt lại bộ đếm sau 1 ngày; áp dụng cả khi Hub thoát với mã lỗi.
5. Đặt ACL như bảng mục 1.
6. Khởi động và chờ `/readyz` trả 200.

Lỗi ở bước 2–5 thì script gỡ mọi thứ nó vừa tạo. Mã thoát: `0` đã cài và sẵn sàng, `1` lỗi, `2` đầu vào hoặc môi trường không hợp lệ.

## 4. Kiểm tra sau khi cài

```powershell
Get-Service RAGStudioHub                                  # Running
sc.exe qc RAGStudioHub                                    # AUTO_START (DELAYED), NT SERVICE\RAGStudioHub
sc.exe qfailure RAGStudioHub                              # RESTART 5000/30000/60000
Invoke-WebRequest http://127.0.0.1:8640/healthz -NoProxy  # {"status":"ok"}
Invoke-WebRequest http://127.0.0.1:8640/readyz -NoProxy   # {"status":"ready"}
```

Mở `http://127.0.0.1:8640/` trên chính máy H: trang quản lý hiện phiên bản và trạng thái “Sẵn sàng”. Health không trả đường dẫn, phiên bản hay cấu hình. Readiness trả 503 kèm `db_starting`, `db_unavailable` hoặc `shutting_down` khi chưa phục vụ được.

## 5. Vận hành

- **Dừng/khởi động:** `Stop-Service RAGStudioHub` / `Start-Service RAGStudioHub`. Khi dừng, Hub ngừng nhận request mới, chờ lượt ghi đang chạy (tối đa 30 s), đóng DB rồi mới báo Stopped.
- **Log:** `<data root>\logs\hub.YYYY-MM-DD.log`, xoay theo ngày, giữ 14 file. Biến `RAG_HUB_LOG` (ví dụ `debug`) đặt ở cấu hình môi trường của service nếu cần chi tiết hơn.
- **Một writer:** Hub giữ khóa `<data root>\hub.lock` suốt thời gian chạy. Chạy `rag-hub run` trên cùng data root khi service đang chạy sẽ thoát với mã `3`; đây là hành vi đúng, không phải sự cố.
- **Tự khởi động:** service khởi động trễ sau khi Windows lên. Nếu tiến trình chết, SCM tự khởi động lại theo recovery (sự kiện System 7031).
- **Sao lưu:** theo [tài liệu sao lưu và khôi phục](../operations/recovery.md). Hub vẫn chạy trong lúc sao lưu. Không chép tay file trong `db\` khi service đang chạy: phần mới nhất nằm ở file khác và bản chép sẽ thiếu.
- **Tài khoản vận hành đầu tiên (L02):** không có mật khẩu mặc định. Dừng service, rồi tạo tài khoản từ console cục bộ trên H, nhập mật khẩu hai lần hoặc qua stdin:

  ```powershell
  Stop-Service RAGStudioHub
  rag-hub.exe admin create-operator --login <tên> --data-root <data root>
  Start-Service RAGStudioHub
  ```

  Mã thoát: `0` đã tạo, `2` mật khẩu yếu hoặc tên đã có (15–128 ký tự, không chứa tên đăng nhập), `3` Hub đang chạy trên cùng data root. Tài khoản vận hành quản lý người dùng và project nhưng không đọc được nội dung project. Profile `lan` từ chối khởi động (mã `4`) khi chưa có tài khoản vận hành nào.

## 6. Gỡ (cần admin)

```powershell
pwsh.exe -NoProfile -File .\scripts\service\uninstall-hub-service.ps1 -ServiceName RAGStudioHub
```

Script đọc thư mục cài và data root từ chính cấu hình service, dừng service, xóa service và thư mục cài. **Data root được giữ lại.** Chỉ thêm `-RemoveData` khi chắc chắn muốn xóa dữ liệu; kể cả khi có cờ này, script chỉ xóa data root nếu nó chỉ chứa `hub.lock`, `db`, `logs`.

## 7. Kiểm thử nghiệm thu L01-T03

Từ PowerShell 7 bằng quyền admin, tại gốc repo, sau bước 2:

```powershell
pwsh.exe -NoProfile -File .\scripts\service\check-hub-service.ps1 `
  -OutDir .\artifacts\checks\L01-service\$(Get-Date -Format yyyyMMdd-HHmmss)
```

Script dùng service riêng `RAGStudioHubTest`, cổng `127.0.0.1:8641`, thư mục cài và data root riêng, nên không đụng tới Hub thật. Script kiểm:

- cấu hình service;
- danh tính tiến trình (session 0, không UI);
- health, readiness, phiên bản và trang Web;
- ACL;
- log;
- writer thứ hai thoát mã 3;
- dừng khi đang có request;
- khởi động lại;
- kill tiến trình để SCM tự khởi động lại.

Cuối cùng, script **luôn gỡ** service và xóa dữ liệu thử. Kết quả nằm trong `result.json` và `check.log`, đã lọc tên người dùng và tên máy. Mã thoát: `0` PASS, `1` FAIL, `2` không đủ điều kiện chạy.

## 8. Sự cố thường gặp

| Dấu hiệu | Kiểm tra | Cách xử lý |
|---|---|---|
| Service dừng ngay sau khi khởi động | `sc.exe query RAGStudioHub` → `SERVICE_EXIT_CODE`; log trong data root | `3` data root đang bị Hub khác giữ; `4` cấu hình sai (bind không phải loopback ở profile `dev`, data root không hợp lệ; ở profile `lan` thêm: chứng thư hết hạn, không khớp tên, không nối tới CA, khóa không khớp, subnet `/0`, chưa có tài khoản vận hành); `5` cổng đã dùng |
| Lỗi 1053 khi khởi động | Data root không hợp lệ nên Hub thoát trước khi gặp SCM | Sửa `--data-root` bằng cách gỡ rồi cài lại với đường dẫn đúng |
| `/readyz` trả `db_unavailable` | Log: lỗi mở DB, migration hoặc `quick_check` | Không xóa DB. Dừng service, giữ nguyên `db\`, rồi [khôi phục](../operations/recovery.md#5-khôi-phục-sau-khi-h-hỏng) vào một data root khác |
| Trang Web báo Hub hết chỗ trống | Dung lượng trống của ổ chứa data root; log có `the disk is full` | Giải phóng chỗ ngoài `db\`. Lần lưu bị từ chối chưa được ghi; người dùng lưu lại từ trang còn mở |
| Cài báo cổng đã dùng | `Get-NetTCPConnection -LocalPort 8640 -State Listen` | Dừng tiến trình đang chiếm cổng hoặc cài với `-Bind 127.0.0.1:<cổng khác>` |
| Gỡ báo “marked for deletion” | Có cửa sổ services.msc hoặc công cụ khác đang mở service | Đóng chúng rồi chạy lại script gỡ |

## 9. Ngoài phạm vi runbook này

Mở firewall, bind địa chỉ LAN, cấp chứng thư TLS thật cho H, tạo tài khoản người dùng thật, đăng ký thiết bị AI, bật OAuth cho MCP qua HTTPS và cấu hình tunnel ([UAT ChatGPT](../uat/chatgpt.md)). Profile `lan` và chứng thư lab đã được kiểm ở L02 chỉ trên loopback (`scripts/smoke-auth.ps1`, [ADR 0002](../adr/0002-access.md)). Script cài service hiện vẫn chặn bind không phải loopback. Đưa Hub ra LAN thuộc L04 và cần người dùng cho phép riêng.
