# L14 · Sao lưu, khôi phục và chạy dài

| Trường | Giá trị |
|---|---|
| Kết luận | **Đạt trong lab, trên một máy.** Cổng L14 còn thiếu biên bản khôi phục trên máy khác |
| Thời điểm | 2026-12-27, S005 |
| Máy | DEV: 11th Gen Intel(R) Core(TM) i5-11320H @ 3.20GHz, 8 luồng, 16 GB RAM, Microsoft Windows 11 Home Single Language 10.0.26300, cắm điện |
| Bản chạy | Release cho chạy dài và kho lớn, debug cho diễn tập. Trên thay đổi chưa commit của L14 sau `0f00cd4` |
| Thiết kế | [ADR 0016](../../adr/0016-backup-and-restore.md) · [Vận hành](../../operations/recovery.md) |

## 1. Khôi phục mất bao lâu

| Kho | Sao lưu lúc Hub chạy | Khôi phục và đối chiếu quyền | Từ lúc mất Hub tới khi AI của B đọc được | Thay đổi bị mất |
|---|---:|---:|---:|---:|
| Nhỏ: 29 tài liệu, 32 phiên bản, 184 đoạn | 0,10 s | 0,06 s | 3,1 s | 1,0 s |
| Lớn: 103 tài liệu, 103 phiên bản, 10.114 đoạn (63 MB) | 0,7 s, file 57 MB | 1,1 và 1,2 s | Chưa đo | Tuổi của bản sao lưu |

Đây là **thời gian máy**. Nó không gồm lúc nhận ra Hub hỏng, mang khóa tới, đọc danh sách quyền và cài máy mới. Trên thực tế các bước đó dài hơn nhiều. Khoảng thay đổi bị mất trong lab nhỏ vì bản sao lưu vừa được tạo. Khi vận hành, nó bằng tuổi của bản sao lưu gần nhất.

## 2. Diễn tập mất Hub

`scripts/restore-lab.ps1 -Isolated`, lần chạy `lab-final`, 18/18 phép kiểm đạt.

| Phép kiểm | Kết quả |
|---|---|
| Sao lưu trong lúc quản trị công bố liên tục | Bản khôi phục có đúng mọi phiên bản trước điểm cắt, không phiên bản nào sau đó |
| Tài liệu đứng yên sau khi khôi phục | 26/26 trùng ID, đường dẫn, phiên bản, mã băm và từng byte nguồn |
| Nháp của A | Còn nguyên chữ, người khác vẫn không mở được |
| Snapshot | Có mã mới, chưa client nào từng thấy |
| Người bị gỡ, tài khoản bị khóa, tài liệu bị thu hồi **sau** bản sao lưu | Vẫn bị chặn |
| Cookie, thiết bị và token cũ | Bị từ chối, kể cả khi còn hạn |
| Trước khi có người duyệt | Không ai đăng nhập được; Hub `lan` không mở |
| Còn ổ đĩa của H cũ | Quyền hai bên cùng có thì dùng được ngay; quyền đã mất vẫn mất |
| Không còn gì để đối chiếu | Mọi người chờ duyệt, không mật khẩu cũ nào được tin |
| File ở nơi thứ hai | Không có chữ, đường dẫn, tên người, mật khẩu hay khóa đọc được |

## 3. Chạy 120 phút

`scripts/soak.ps1 -Minutes 120 -Profile lab`, lần chạy `soak-120min-02`, 18/18 phép kiểm đạt. Bốn AI client hỏi, hai người công bố, quyền đổi mỗi 15 giây, sao lưu mỗi 10 phút. Hub bị kill ba lần, mỗi lần đúng lúc một phiên bản đang được công bố và ngay sau khi một quyền bị cắt.

| Phép kiểm | Kết quả |
|---|---|
| Câu trả lời có chữ của tài liệu hạn chế, project khác hoặc tài liệu đã thu hồi | 0/19.058 |
| Client mất quyền hoặc mất Hub mà vẫn nhận nội dung | 0/2.398 |
| Client có quyền, Hub đang chạy mà không nhận được câu trả lời, kể cả sau khi hỏi lại | 0/16.640 |
| Câu phải hỏi lại vì kho đổi trong lúc Hub đang tìm | 1/16.640, giới hạn đặt trước là 17 |
| Trả lời dẫn bản cũ hơn bản đã thấy công bố | 0/989 |
| Phiên bản Hub đã báo công bố mà sau đó thiếu hoặc đổi chữ | 0/3.589 |
| Phiên bản đang gửi lúc Hub bị kill | 5, mỗi bản được công bố đúng một lần |
| Lượt cắt quyền · tài liệu thu hồi · bản sao lưu | 241 · 238 · 13 |
| Job hoặc vector còn chờ ở cuối | 0 |
| Bộ nhớ riêng của Hub, đầu → cuối đoạn 78 phút không bị kill | 1.632 → 1.633 MB |
| Handle · thread trong cùng đoạn | 196 → 202 · 32 → 34 |
| Tìm từ khóa, p50 / p95 | 32,8 / 74,2 ms; ở phần chậm nhất p95 là 106,9 ms |
| Tìm hybrid, p50 / p95 | 129 / 1.369 ms |
| Log ở mức debug | 5,6 MB, không có câu hỏi, nội dung, đường dẫn, mật khẩu, token hay khóa |
| Bản sao lưu cuối, khôi phục sang data root khác | 3.585 trên 3.589 phiên bản, đủ mọi bản trước điểm cắt; 4,8 s |
| K07 chạy lại sau khi khôi phục | Đạt; thiết bị cũ nhận `credential_revoked` |

Theo thời gian, mỗi hàng là 10 phút:

| Từ phút | Câu trả lời | Từ khóa p95, ms | Bộ nhớ, MB | Handle | WAL lớn nhất, MB | CSDL, MB |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 1.597 | 21,7 | 1.635 | 201 | 4,2 | 15,4 |
| 10 | 1.534 | 25,0 | 1.616 | 197 | 4,5 | 28,5 |
| 20 | 1.581 | 30,6 | 1.620 | 197 | 4,5 | 41,3 |
| 30 | 1.594 | 35,5 | 1.632 | 196 | 4,5 | 54,5 |
| 40 | 1.591 | 46,9 | 1.633 | 200 | 4,7 | 67,9 |
| 50 | 1.594 | 50,8 | 1.633 | 200 | 4,7 | 81,1 |
| 60 | 1.595 | 58,8 | 1.633 | 200 | 5,1 | 94,5 |
| 70 | 1.591 | 68,6 | 1.633 | 201 | 5,1 | 107,9 |
| 80 | 1.591 | 91,1 | 1.633 | 202 | 5,5 | 121,3 |
| 90 | 1.590 | 95,5 | 1.633 | 202 | 5,5 | 134,4 |
| 100 | 1.582 | 106,9 | 1.633 | 202 | 5,5 | 147,7 |
| 110 | 1.596 | 105,4 | 1.635 | 199 | 5,5 | 161,0 |

### Hai điều cần biết

- **Kho đổi trong lúc Hub đang tìm.** Khi snapshot đổi giữa lúc tìm và lúc trả lời, Hub tự tìm lại tối đa ba lần rồi báo `stale_snapshot`; mô tả của tool dặn AI hỏi lại. Lượt 120 phút đầu (`soak-120min-01`) **không đạt, 16/17**, vì client của script không hỏi lại và một câu bị tính là từ chối. Hub giữ nguyên. Script nay hỏi lại tối đa hai lần và chỉ cho phép 1 trong 1.000 câu phải làm vậy. Hiện tượng gặp lại một lần ở lượt này, client có đáp án sau tổng cộng 0,5 giây. Kho càng lớn hoặc càng nhiều người công bố cùng lúc thì càng dễ gặp.
- **Tìm từ khóa chậm dần theo số phiên bản vừa công bố.** Hub giữ chỉ mục của bản bị thay trong 24 giờ, và theo mã nguồn, câu tìm quét cả các bản đó rồi mới lọc. Bài thử công bố khoảng 30 phiên bản mỗi phút, nhiều hơn mức dùng thường ngày. Chưa đo xem thời gian có trở lại như đầu sau khi chỉ mục cũ được dọn.

## 4. Từng loại lỗi

| Lỗi | Cách tạo | Kết quả | Test |
|---|---|---|---|
| Đĩa đầy | Giới hạn số trang của CSDL thật | `503 storage_full`, không ghi nửa chừng; nháp cũ còn nguyên; công bố dở chạy tiếp một lần khi có chỗ | `faults_http` |
| CSDL không ghi được | Khóa ghi ở SQLite | Từ chối; không mã ghép hay token nào bị dùng mất | `faults_http` |
| CSDL hỏng | Ghi đè một phần file | `/readyz` báo chưa sẵn sàng, không phục vụ ai | `faults_http` |
| Mất Hub, đứt kết nối | Kill tiến trình khi đang trả lời | AI nhận `hub_unreachable`, không có nội dung cũ | `soak.ps1` |
| Token hết hạn, bị dùng lại | Đẩy thời điểm hết hạn; dùng lại token làm mới | Bị từ chối; dùng lại thì thu hồi cả thiết bị | `devices_http` |
| Chứng thư sai hoặc không tin được | CA lạ, sai tên, hết hạn | Không kết nối, không có đường vòng | `tls`, `mcp_hub` |
| Log không ai đọc | Để đầy ống dẫn của stderr | Hub vẫn trả lời | `faults_http` |
| Nội dung dạng lệnh | Tài liệu yêu cầu bỏ qua hướng dẫn và mở project khác | Trả về như trích dẫn, quyền không đổi | `recovery`, `soak.ps1` |
| Truy cập khác project | Hỏi bằng từ khóa của project khác | Không có kết quả | `recovery`, `soak.ps1` |

## 5. Lỗi thật đã tìm thấy

- **Hub chạy ở console đứng lại khi không ai đọc log.** Khi đầu ra lỗi nối vào một ống dẫn mà không ai đọc, Hub ngừng trả lời ở kết nối thứ 435 (mức log `debug`). Service ghi log ra file nên không bị. Đã sửa bằng hàng đợi log; test giữ lại tình huống này.
- **Mật khẩu của tài khoản bị khóa còn được tin** khi khôi phục mà không có gì để đối chiếu. Mở lại tài khoản đó sẽ làm mật khẩu cũ có hiệu lực. Đã sửa.
- **Đĩa đầy chỉ báo lỗi chung.** Người dùng không biết phải báo ai và có thể đóng trang, mất chữ. Nay có mã riêng và lời nhắn riêng.

## 6. Chưa đo

- Khôi phục trên máy khác, qua mạng thật, với người thật bấm giờ: [UAT](../../uat/recovery.md).
- Claude Code thật. Các bài trên dùng `rag-mcp.exe` thật nhưng câu hỏi do script gửi.
- Mạng bị rút dây giữa chừng. Ở đây Hub bị kill, card mạng không bị ngắt.
- Mất điện máy H. Kill tiến trình không thử được việc ổ đĩa chưa kịp ghi.
