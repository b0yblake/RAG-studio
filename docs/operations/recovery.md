# Sao lưu và khôi phục Hub

Tài liệu này dành cho người phụ trách máy H. Nó chỉ cách giữ một bản sao lưu dùng được, và cách đưa thư viện trở lại khi H hỏng mà không trả lại quyền đã bị thu hồi.

Lý do của từng lựa chọn nằm trong [ADR 0016](../adr/0016-backup-and-restore.md). Bài thử trên máy thật nằm trong [UAT](../uat/recovery.md).

## 1. Cần có trước khi H hỏng

| Thứ cần có | Nằm ở đâu | Mất thì sao |
|---|---|---|
| Bản sao lưu `rag-backup-….ragb` | Ngoài máy H | Mất mọi thay đổi từ bản gần nhất còn lại |
| File quyền `rag-access.ragb` mới nhất | Cùng chỗ với bản sao lưu | Mọi quyền phải chờ người duyệt lại, mọi mật khẩu phải đặt lại |
| **Khóa khôi phục** | Nơi thứ ba: không ở H, không cạnh bản sao lưu | **Không đọc được bản sao lưu nào** |
| Khóa sao lưu | Trên H | Tạo cặp khóa mới; bản cũ vẫn đọc được bằng khóa khôi phục cũ |
| File model đã tải, chứng thư TLS và cách cài service | Nơi lưu riêng của tổ chức | Phải tải lại, cấp lại hoặc cài lại; không nằm trong bản sao lưu |

Khóa ở H chỉ tạo được bản sao lưu, không mở được. Người lấy được cả máy H cũng không đọc được các bản cũ.

## 2. Tạo khóa, một lần

Cắm một ổ rời rồi chạy trên H, bằng tài khoản quản trị:

```powershell
pwsh.exe -NoProfile -File .\scripts\backup.ps1 -NewKeys `
  -Key "$env:ProgramData\RAGStudio\backup.key" -RestoreKey E:\rag-restore.key
```

Cất ổ rời ngoài phòng máy, và giữ thêm một bản của khóa khôi phục ở nơi khác. Nếu file khóa đã tồn tại, lệnh từ chối và không ghi đè.

## 3. Sao lưu hằng ngày và xuất quyền vài phút một lần

Hub vẫn chạy trong lúc sao lưu. Người biên tập vẫn công bố được.

```powershell
# Mỗi ngày: cả thư viện, rồi quyền hiện tại
pwsh.exe -NoProfile -File .\scripts\backup.ps1 -Key "$env:ProgramData\RAGStudio\backup.key" `
  -To D:\rag-backup -CopyTo \\may-khac\rag-backup

# Mỗi 5 phút: chỉ quyền và các lệnh thu hồi, vài KB
pwsh.exe -NoProfile -File .\scripts\backup.ps1 -Key "$env:ProgramData\RAGStudio\backup.key" `
  -To D:\rag-backup -CopyTo \\may-khac\rag-backup -AccessOnly
```

Đặt hai lệnh này trong Task Scheduler. Repo không tự đặt lịch. Tài khoản chạy lịch phải đọc được data root và ghi được hai thư mục đích.

- **Khoảng dữ liệu có thể mất** bằng tuổi của bản sao lưu gần nhất. Muốn mất ít hơn thì sao lưu dày hơn.
- **Quyền bị thu hồi có thể sống lại** chỉ trong khoảng từ lần xuất quyền cuối tới lúc H hỏng. Người duyệt ở mục 5 xem lại khoảng này.
- Mã thoát `0` là xong. Mã khác `0` là **chưa có** bản sao lưu mới. Bản cũ vẫn nguyên. Cho Task Scheduler báo khi mã khác `0`.
- Script không xóa gì. Tự đặt lịch dọn bản cũ và luôn giữ ít nhất hai bản gần nhất.
- Đích cần đủ chỗ cho một bản sao lưu. H cần chỗ trống bằng cỡ thư viện, cộng 512 MiB. Thiếu chỗ thì lệnh dừng trước khi ghi.

Hub chỉ tạo bản sao lưu sau khi kiểm từng trang dữ liệu và từng nội dung được lưu. Nếu có một nội dung hỏng, lệnh dừng và nêu số nội dung hỏng: hãy giữ bản sao lưu cũ và xem mục 7.

## 4. Diễn tập, mỗi quý một lần

Bản sao lưu chưa từng khôi phục thì chưa được coi là đạt. Trên một máy **không phải H**, có khóa khôi phục và file `rag-hub.exe` cùng phiên bản:

```powershell
pwsh.exe -NoProfile -File .\scripts\restore-lab.ps1 -Isolated `
  -From <bản sao lưu> -Key E:\rag-restore.key -Access <rag-access.ragb> -HubExe <rag-hub.exe>
```

Script khôi phục vào thư mục tạm, mở trên loopback, so với bản kê trong file rồi xóa. Báo cáo chỉ có số đếm và thời gian. Ghi lại số giây trong [UAT](../uat/recovery.md#4-kết-quả).

## 5. Khôi phục sau khi H hỏng

Dừng máy H cũ trước, hoặc rút mạng của nó. Hai Hub cùng một tên sẽ làm người dùng ghi vào chỗ sai.

**Bước 1. Cài Hub** trên máy mới theo [runbook](../runbooks/hub-service.md), dùng đúng tên máy chủ và chứng thư. Dừng service. Data root phải trống.

**Bước 2. Khôi phục.** Chọn đúng **một** nguồn để đối chiếu quyền:

| Còn lại gì | Thêm vào lệnh | Sau khi khôi phục |
|---|---|---|
| Ổ đĩa của H cũ, cơ sở dữ liệu còn mở được | `--old-library <data root cũ>` | Quyền mà cả hai bên đều có thì dùng được ngay |
| File quyền mới nhất | `--access <rag-access.ragb>` | Mọi quyền chờ người duyệt. Quyền đã thu hồi không có trong danh sách |
| Không còn gì | `--no-access-state` | Mọi quyền chờ duyệt, mọi mật khẩu phải đặt lại, kênh cloud đóng |

```powershell
rag-hub.exe restore apply --data-root <data root mới> --backup <bản sao lưu> --key E:\rag-restore.key --access <rag-access.ragb>
```

Lệnh in ra hai danh sách. **“taken away again”** là những gì đã bị thu hồi sau bản sao lưu và nay bị thu hồi lại. **“not in the backup, to be done again”** là những việc đã làm sau bản sao lưu và phải làm lại. Bản đầy đủ nằm ở `<data root>\restore-report.json`. File này có tên người và tên tài liệu nên đừng gửi ra ngoài.

**Bước 3. Xem và duyệt quyền.** Bỏ qua bước này nếu lệnh trên không báo có ai đang chờ.

```powershell
rag-hub.exe restore review  --data-root <data root mới>
rag-hub.exe restore approve --data-root <data root mới> --all --without <tên người đã nghỉ>
```

Hãy hỏi quản trị của từng project trước khi duyệt. Có thể duyệt từng phần bằng `--project <id>` hoặc `--only <tên>`. Người chưa được duyệt không đăng nhập được, và AI của họ không đọc được gì.

Nếu lệnh báo tài khoản cần mật khẩu mới, đặt lại cho từng người rồi giao mật khẩu trực tiếp:

```powershell
rag-hub.exe admin set-password --login <tên> --data-root <data root mới>
```

**Bước 4. Nhập lại model** nếu lệnh ở bước 2 liệt kê model. Trước khi có model, Hub tìm bằng từ khóa.

**Bước 5. Mở lại.** Khởi động service rồi kiểm tra theo thứ tự:

1. Trang quản lý báo “Sẵn sàng”.
2. Một người đọc đăng nhập và mở được tài liệu quen thuộc.
3. Một người đã bị thu hồi quyền **không** vào được.
4. Người đọc ghép lại máy của mình, AI trên máy đó trả lời có nguồn.

**Bước 6. Báo cho mọi người** ba điều: phải đăng nhập lại, phải ghép lại máy, và mọi thay đổi từ thời điểm của bản sao lưu đến lúc hỏng phải làm lại.

## 6. Điều gì xảy ra với quyền

- Mọi phiên đăng nhập, mã ghép, thiết bị và token cũ đều ngừng dùng được, kể cả khi còn hạn.
- Người bị gỡ, tài khoản bị khóa, tài liệu bị thu hồi sau bản sao lưu: vẫn bị chặn nếu có một trong hai nguồn đối chiếu.
- Không có nguồn đối chiếu thì Hub không đoán. Mọi quyền chờ người duyệt.
- File quyền cũ hơn bản sao lưu bị từ chối, vì nó không nói được gì về những gì xảy ra sau đó.
- Snapshot của mỗi project được cấp mã mới, nên client không dùng lại được bộ nhớ đệm từ trước.

## 7. Sự cố

| Dấu hiệu | Nghĩa là | Cách xử lý |
|---|---|---|
| Trang Web báo Hub hết chỗ trống | Ổ của data root đầy. Lần lưu đó **không** được ghi | Giải phóng chỗ. Không xóa gì trong `db\`. Người dùng giữ trang mở rồi lưu lại |
| `backup create` báo thiếu chỗ | Không đủ chỗ cho bản tạm trên H hoặc cho đích | Giải phóng chỗ rồi chạy lại |
| `backup create` báo nội dung hỏng | Dữ liệu trên đĩa đã thay đổi ngoài ý muốn | Giữ nguyên mọi bản cũ. Kiểm tra ổ đĩa. Khôi phục từ bản gần nhất còn tốt |
| `/readyz` trả `db_unavailable` | Hub không mở được cơ sở dữ liệu nên không phục vụ ai | Dừng service, chép riêng `db\` để điều tra, rồi khôi phục theo mục 5 |
| `restore apply` báo khóa không đúng | Bản sao lưu được tạo bằng cặp khóa khác | So mã khóa trong file `.json` cạnh bản sao lưu với mã in khi tạo khóa |
| `restore apply` báo bản sao lưu mới hơn chương trình | Bản sao lưu từ phiên bản Hub mới hơn | Cài `rag-hub.exe` cùng phiên bản hoặc mới hơn |
| Hub thoát mã `4` sau khi khôi phục | Chưa có tài khoản vận hành nào được duyệt | Làm bước 3 |
| Không hạ được phiên bản Hub | Hub cũ không mở kho đã nâng cấp | Khôi phục bản sao lưu tạo **trước** khi nâng cấp, bằng chương trình cũ |

Trước mỗi lần nâng cấp Hub, hãy sao lưu. Đó là đường lùi duy nhất.
