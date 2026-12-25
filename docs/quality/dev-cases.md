# Bộ 45 ca dev · bảng tóm tắt để duyệt

| Trường | Giá trị |
|---|---|
| Manifest | [`dev-manifest.json`](dev-manifest.json) (`dev-45-v1`). Manifest là nhãn chính thức; bảng dưới đây sinh từ manifest, nếu lệch thì manifest đúng. |
| SHA-256 đã khóa | `e3e481857ab6f7638c94ae85e4057f077fa24799279d1cf3dc995dc54baa21c5` |
| Trạng thái | **Đã duyệt và khóa** 2026-12-24T22:33+07:00 (D20 trong [STATUS](../implementation/STATUS.md#blockers)). Hash khóa nằm trong [`dev-manifest.sha256`](dev-manifest.sha256); `scripts/eval.ps1` không đo khi hash lệch. Sửa nhãn phải tạo phiên bản mới, ghi hash mới và lý do. |
| Người soạn | Claude Code (S005), theo D19. Với tập dev, điều này thay dòng “Người soạn: U1” ở mục 8 của [eval-spec](eval-spec.md); holdout vẫn do người dùng soạn và giữ. |
| Kiểm cấu trúc | `pwsh.exe -NoProfile -File .\scripts\check-eval-manifest.ps1 -Manifest .\docs\quality\dev-manifest.json` |

## 1. Cách dựng

- **Một kho chung**: 56 nguồn giả lập của một cửa hàng và văn phòng hư cấu, nạp vào một project. Mọi ca tìm trên cả kho, như người dùng thật. Người đọc `reader-lab`, kênh `internal`, thời điểm `2026-12-01T00:00:00Z`, mọi nguồn published, hiệu lực từ 2026-01-01.
- Mỗi nguồn có dòng 1 là tiêu đề, dòng 3 là nội dung. Đường dẫn trung tính `kb/dNN.md`. Mọi nhóm bằng chứng trỏ dòng 3, revision `r1`.
- **Năm nhóm × 9 ca**. Mã kỹ thuật: mỗi mã có một mã gần giống lệch một ký tự trong kho, luật `top1`. Cách nói khác: câu hỏi dùng từ khác tài liệu (P04 và P07 cùng con số 90 ngày nhưng khác chủ đề). Việt–Anh: hỏi tiếng Anh, tài liệu tiếng Việt, hoặc ngược lại (E06, E07). Nhiều điều kiện: 2–3 nhóm ở các file khác nhau, vừa k=3; 6 ca có quan hệ `requires` đã duyệt (quy tắc kéo ngoại lệ theo), 3 ca không có (M02, M05, M08) để đo riêng việc tìm đủ. Không có bằng chứng: câu hỏi không có đáp án nhưng kho có nguồn gần giống (cùng từ khác sản phẩm, mã lệch một ký tự, cùng chủ đề khác câu hỏi).
- Mẫu số: Hit@5 và MRR@5 trên 36 ca có đáp án; Complete@3 trên 9 ca nhiều điều kiện; ca không có bằng chứng (9) báo riêng, loại khỏi mẫu số Hit và Complete.

## 2. Ca

| ID | Nhóm · họ | Yêu cầu | Nhóm bằng chứng (nguồn: chữ hoặc mã bắt buộc) | Luật, nguồn gần giống | Trạng thái |
|---|---|---|---|---|---|
| X01 | Mã kỹ thuật · FAM-WMS | Lỗi WH-311 khi nhập kho nghĩa là gì? | G1 D01: “quét lại mã kệ” + `WH-311` | `top1` = D01; gần giống: WH-3110 | `ok` |
| X02 | Mã kỹ thuật · FAM-RATE | Gặp RL-02 thì phải chờ bao lâu mới gửi lại? | G1 D03: “30 giây” + `RL-02` | `top1` = D03; gần giống: RL-20 | `ok` |
| X03 | Mã kỹ thuật · FAM-VOUCHER | Voucher báo VC-17B là sao? | G1 D05: “hết lượt dùng” + `VC-17B` | `top1` = D05; gần giống: VC-17 | `ok` |
| X04 | Mã kỹ thuật · FAM-COD | Đơn bị COD-45 thì xử lý thế nào? | G1 D07: “chờ đối chiếu” + `COD-45` | `top1` = D07; gần giống: COD-54 | `ok` |
| X05 | Mã kỹ thuật · FAM-EINVOICE | Hóa đơn lỗi INV-2207 sửa ra sao? | G1 D09: “sửa mã số thuế” + `INV-2207` | `top1` = D09; gần giống: INV-2270 | `ok` |
| X06 | Mã kỹ thuật · FAM-SSO | AUTH-8A là lỗi gì? | G1 D11: “8 giờ” + `AUTH-8A` | `top1` = D11; gần giống: AUTH-8 | `ok` |
| X07 | Mã kỹ thuật · FAM-LABELPRINT | PRN-500 | G1 D13: “ruy băng” + `PRN-500` | `top1` = D13; gần giống: PRN-050 | `ok` |
| X08 | Mã kỹ thuật · FAM-BACKUP | Sao lưu báo BK-7 thì phải làm gì? | G1 D15: “ổ đĩa đầy” + `BK-7` | `top1` = D15; gần giống: BK-77 | `ok` |
| X09 | Mã kỹ thuật · FAM-GIFTCARD | Thẻ GC-1001 bị từ chối khi thanh toán là vì sao? | G1 D17: “số dư” + `GC-1001` | `top1` = D17; gần giống: GC-101 | `ok` |
| P01 | Cách nói khác · FAM-LEAVE | Nhân viên được nghỉ phép bao nhiêu ngày một năm? | G1 D19: “12 ngày” |  | `ok` |
| P02 | Cách nói khác · FAM-DEVICE-LOSS | Làm mất laptop của công ty thì phải làm gì? | G1 D20: “24 giờ” |  | `ok` |
| P03 | Cách nói khác · FAM-ROOM | Có thể đặt phòng họp trước bao lâu? | G1 D21: “14 ngày” |  | `ok` |
| P04 | Cách nói khác · FAM-LOG-RETENTION | Nhật ký hệ thống được giữ bao lâu thì xóa? | G1 D22: “90 ngày” | `top1` = D22 | `ok` |
| P05 | Cách nói khác · FAM-VENDOR | Muốn thêm nhà cung cấp mới cần những giấy tờ gì? | G1 D23: “giấy phép kinh doanh” |  | `ok` |
| P06 | Cách nói khác · FAM-WEEKEND-PAY | Đi làm thứ Bảy được trả lương thế nào? | G1 D24: “200%” |  | `ok` |
| P07 | Cách nói khác · FAM-PASSWORD | Bao lâu phải đổi password một lần? | G1 D25: “90 ngày” | `top1` = D25 | `ok` |
| P08 | Cách nói khác · FAM-TRAVEL | Đi công tác về thì nộp hóa đơn trong mấy ngày? | G1 D26: “10 ngày” |  | `ok` |
| P09 | Cách nói khác · FAM-BREACH | Phát hiện rò rỉ dữ liệu khách thì báo cho ai? | G1 D27: “Trưởng nhóm An ninh” |  | `ok` |
| E01 | Việt–Anh · FAM-SHIPFEE | What is the minimum order for free shipping? | G1 D28: “300.000 đồng” |  | `ok` |
| E02 | Việt–Anh · FAM-WARRANTY | How long is the warranty on headphones? | G1 D29: “12 tháng” |  | `ok` |
| E03 | Việt–Anh · FAM-ONCALL | How fast must the weekend on-call person respond? | G1 D30: “15 phút” |  | `ok` |
| E04 | Việt–Anh · FAM-LOYALTY | How many loyalty points do I earn per 10,000 VND spent? | G1 D31: “1 điểm” |  | `ok` |
| E05 | Việt–Anh · FAM-REMOTE | Can staff work from home, and for how many days a week? | G1 D32: “2 ngày” |  | `ok` |
| E06 | Việt–Anh · FAM-FREEZE | Đợt ngừng triển khai lên production cuối năm bắt đầu từ ngày nào? | G1 D33: “25 December” |  | `ok` |
| E07 | Việt–Anh · FAM-APIKEY | Khóa API hết hạn sau bao lâu? | G1 D34: “180 days” |  | `ok` |
| E08 | Việt–Anh · FAM-CHARGEBACK | How many days do we have to answer a card chargeback? | G1 D35: “7 ngày” |  | `ok` |
| E09 | Việt–Anh · FAM-BADGE | I lost my office access badge, what should I do? | G1 D36: “lễ tân” |  | `ok` |
| M01 | Nhiều điều kiện · FAM-SIZE-EXCHANGE | Đổi size áo trong bao lâu, hàng giảm giá có được đổi không? | G1 D37: “15 ngày” · G2 D38: “giảm giá trên 50%” | D37 `requires` D38 | `ok` |
| M02 | Nhiều điều kiện · FAM-NIGHT-SHIFT | Ca đêm kết thúc lúc mấy giờ và phụ cấp bao nhiêu? | G1 D39: “6 giờ sáng” · G2 D40: “30%” | không có quan hệ | `ok` |
| M03 | Nhiều điều kiện · FAM-DISCOUNT | Nhân viên bán hàng được giảm giá tối đa bao nhiêu, giảm nhiều hơn thì ai duyệt? | G1 D41: “10%” · G2 D42: “Quản lý cửa hàng” · G3 D43: “Giám đốc vùng” | D41 `requires` D42, D43 | `ok` |
| M04 | Nhiều điều kiện · FAM-PROBATION | Thử việc bao lâu và trong lúc thử việc có được nghỉ phép không? | G1 D44: “60 ngày” · G2 D45: “nghỉ không lương” | D44 `requires` D45 | `ok` |
| M05 | Nhiều điều kiện · FAM-PURCHASE | Mua hàng dưới 20 triệu có cần báo giá không, trên mức đó thì sao? | G1 D46: “không cần lấy báo giá” · G2 D47: “3 báo giá” | không có quan hệ | `ok` |
| M06 | Nhiều điều kiện · FAM-VISITOR | Khách đến văn phòng cần thủ tục gì, có vào phòng máy chủ được không? | G1 D48: “trước 1 ngày” · G2 D49: “nhân viên IT đi kèm” | D48 `requires` D49 | `ok` |
| M07 | Nhiều điều kiện · FAM-PRICE-CHANGE | Đổi giá sản phẩm áp dụng từ khi nào, đơn đã đặt có bị đổi giá không? | G1 D50: “0 giờ ngày hôm sau” · G2 D51: “giữ nguyên giá cũ” | D50 `requires` D51 | `ok` |
| M08 | Nhiều điều kiện · FAM-INSTALLMENT | Trả góp 0% cần đơn tối thiểu bao nhiêu và trả trong tối đa mấy tháng? | G1 D52: “3 triệu đồng” · G2 D53: “12 tháng” | không có quan hệ | `ok` |
| M09 | Nhiều điều kiện · FAM-STOCKTAKE | Kiểm kê kho khi nào, chênh lệch bao nhiêu thì phải báo, hôm đó có xuất hàng không? | G1 D54: “cuối cùng của mỗi quý” · G2 D55: “2%” · G3 D56: “14 giờ” | D54 `requires` D55, D56 | `ok` |
| N01 | Không có bằng chứng · FAM-WMS | Mã lỗi WH-312 nghĩa là gì? | — | `max_hits` 0; cấm D01 (gần giống, không phải bằng chứng); cấm D02 (gần giống, không phải bằng chứng) | `no_match` |
| N02 | Không có bằng chứng · FAM-BONUS | Chính sách thưởng Tết năm nay thế nào? | — | `max_hits` 0; cấm D24 (nói về lương ngày nghỉ, không phải thưởng) | `no_match` |
| N03 | Không có bằng chứng · FAM-LEAVE | What is the parental leave policy? | — | `max_hits` 0; cấm D19 (phép năm, không phải nghỉ thai sản) | `no_match` |
| N04 | Không có bằng chứng · FAM-SHIPFEE | Phí giao hàng ra huyện đảo là bao nhiêu? | — | `max_hits` 0; cấm D28 (chỉ nói miễn phí nội thành) | `no_match` |
| N05 | Không có bằng chứng · FAM-VOUCHER | Voucher VC-99 còn dùng được không? | — | `max_hits` 0; cấm D05 (gần giống, không phải bằng chứng); cấm D06 (gần giống, không phải bằng chứng) | `no_match` |
| N06 | Không có bằng chứng · FAM-DEVICE-LOSS | Xin cấp thêm màn hình thứ hai thì làm thế nào? | — | `max_hits` 0; cấm D20 (nói về thiết bị thất lạc) | `no_match` |
| N07 | Không có bằng chứng · FAM-WARRANTY | Loa bluetooth được bảo hành bao lâu? | — | `max_hits` 0; cấm D29 (cùng từ bảo hành, khác sản phẩm) | `no_match` |
| N08 | Không có bằng chứng · FAM-DISCOUNT | Khách doanh nghiệp mua số lượng lớn được chiết khấu bao nhiêu? | — | `max_hits` 0; cấm D41 (hạn mức của nhân viên bán hàng) | `no_match` |
| N09 | Không có bằng chứng · FAM-PASSWORD | How do I change the office Wi-Fi password? | — | `max_hits` 0; cấm D25 (mật mã đăng nhập, không phải Wi-Fi) | `no_match` |

## 3. Kho nguồn

| Nguồn | Tiêu đề (dòng 1) | Nội dung (dòng 3) |
|---|---|---|
| D01 | Mã lỗi kho WH-311 | WH-311: mã vạch kệ không khớp phiếu nhập; quét lại mã kệ trước khi xác nhận nhập kho. |
| D02 | Mã lỗi kho WH-3110 | WH-3110: kệ đích đã đầy; chuyển hàng sang kệ dự phòng gần nhất. |
| D03 | Giới hạn tốc độ API RL-02 | Khi API trả mã RL-02, client chờ 30 giây rồi gửi lại, tối đa 3 lần. |
| D04 | Khóa API bị tạm ngưng RL-20 | Mã RL-20: khóa API bị tạm ngưng do vượt hạn mức trong ngày; liên hệ quản trị viên để mở lại. |
| D05 | Voucher VC-17B | VC-17B: voucher đã hết lượt dùng trong ngày; khách thử lại sau 0 giờ hôm sau. |
| D06 | Voucher VC-17 | VC-17: voucher không áp dụng cho đơn dưới 100.000 đồng. |
| D07 | Trạng thái thu hộ COD-45 | COD-45: shipper chưa nộp đủ tiền thu hộ; đơn chuyển sang trạng thái chờ đối chiếu. |
| D08 | Trạng thái thu hộ COD-54 | COD-54: khách từ chối nhận hàng; hàng hoàn về kho trong 3 ngày. |
| D09 | Lỗi hóa đơn INV-2207 | INV-2207: mã số thuế người mua sai định dạng; sửa mã số thuế rồi phát hành lại hóa đơn. |
| D10 | Lỗi hóa đơn INV-2270 | INV-2270: hóa đơn đã ký số nên không được sửa; lập hóa đơn điều chỉnh. |
| D11 | Đăng nhập AUTH-8A | AUTH-8A: phiên đăng nhập một lần hết hạn sau 8 giờ; người dùng đăng nhập lại. |
| D12 | Đăng nhập AUTH-8 | AUTH-8: tài khoản bị khóa sau 5 lần nhập sai mật khẩu; liên hệ IT để mở khóa. |
| D13 | Máy in nhãn PRN-500 | PRN-500: máy in nhãn hết ruy băng mực; thay cuộn ruy băng mới rồi in lại. |
| D14 | Máy in nhãn PRN-050 | PRN-050: máy in nhãn mất kết nối mạng; kiểm tra cáp và địa chỉ IP. |
| D15 | Sao lưu BK-7 | BK-7: bản sao lưu đêm thất bại vì ổ đĩa đầy; dọn thư mục tạm rồi chạy lại tác vụ. |
| D16 | Sao lưu BK-77 | BK-77: bản sao lưu bị gián đoạn do mất điện; hệ thống tự chạy lại lúc 3 giờ. |
| D17 | Thẻ quà tặng GC-1001 | GC-1001: số dư thẻ quà tặng không đủ; khách thanh toán phần còn lại bằng phương thức khác. |
| D18 | Thẻ quà tặng GC-101 | GC-101: thẻ quà tặng đã hết hạn và không được gia hạn. |
| D19 | Chế độ nghỉ hằng năm | Mỗi người lao động có 12 ngày nghỉ hưởng nguyên lương trong một năm, cộng thêm 1 ngày cho mỗi 5 năm gắn bó. |
| D20 | Thiết bị được cấp bị thất lạc | Thiết bị công ty cấp bị thất lạc phải được báo cho bộ phận IT trong 24 giờ để khóa từ xa. |
| D21 | Giữ chỗ phòng họp | Phòng họp chỉ được giữ chỗ tối đa 14 ngày trước buổi họp, qua lịch dùng chung. |
| D22 | Lưu trữ log ứng dụng | Log ứng dụng được lưu 90 ngày rồi tự động tiêu hủy. |
| D23 | Tiếp nhận đối tác cung ứng | Đối tác cung ứng mới phải nộp giấy phép kinh doanh và thông tin tài khoản ngân hàng trước khi ký hợp đồng. |
| D24 | Tiền công ngày nghỉ cuối tuần | Giờ làm vào thứ Bảy và Chủ nhật được tính 200% đơn giá lương giờ. |
| D25 | Thay mật mã đăng nhập | Mật mã đăng nhập hệ thống nội bộ phải thay mới sau mỗi 90 ngày. |
| D26 | Quyết toán chuyến công tác | Chứng từ chi phí chuyến đi phải gửi kế toán chậm nhất 10 ngày sau khi trở về. |
| D27 | Sự cố lộ thông tin khách hàng | Mọi sự cố lộ thông tin khách hàng phải báo ngay Trưởng nhóm An ninh qua kênh khẩn cấp. |
| D28 | Miễn phí vận chuyển | Đơn hàng từ 300.000 đồng được miễn phí vận chuyển trong nội thành. |
| D29 | Bảo hành tai nghe | Tai nghe được bảo hành 12 tháng kể từ ngày mua, cần giữ hóa đơn. |
| D30 | Lịch trực cuối tuần | Cuối tuần nhóm Vận hành trực theo lịch xoay vòng; người trực phải phản hồi cảnh báo trong 15 phút. |
| D31 | Tích điểm thành viên | Mỗi 10.000 đồng chi tiêu được tích 1 điểm thành viên. |
| D32 | Làm việc từ xa | Nhân viên được làm việc từ xa tối đa 2 ngày mỗi tuần khi quản lý trực tiếp đồng ý. |
| D33 | Year-end deployment freeze | Production deployments are frozen from 25 December to 2 January every year. |
| D34 | API key rotation | API keys expire after 180 days and must be rotated by their owner. |
| D35 | Phản hồi yêu cầu bồi hoàn | Bằng chứng phản hồi yêu cầu bồi hoàn thẻ phải gửi ngân hàng trong 7 ngày kể từ khi nhận thông báo. |
| D36 | Mất thẻ ra vào | Mất thẻ ra vào phải báo lễ tân để hủy thẻ và nhận thẻ tạm trong ngày. |
| D37 | Đổi size quần áo | Khách được đổi size trong 15 ngày nếu sản phẩm còn nguyên tem. |
| D38 | Ngoại lệ đổi size hàng giảm giá | Hàng giảm giá trên 50% không được đổi size. |
| D39 | Giờ ca đêm | Ca đêm làm việc từ 22 giờ đến 6 giờ sáng hôm sau. |
| D40 | Phụ cấp ca đêm | Phụ cấp ca đêm bằng 30% đơn giá lương giờ. |
| D41 | Hạn mức giảm giá của nhân viên bán hàng | Nhân viên bán hàng được tự giảm tối đa 10% trên hóa đơn. |
| D42 | Duyệt giảm giá vượt hạn mức | Giảm trên 10% đến 30% cần Quản lý cửa hàng duyệt trên hệ thống. |
| D43 | Duyệt giảm giá lớn | Giảm trên 30% cần Giám đốc vùng duyệt bằng văn bản. |
| D44 | Thời gian thử việc | Thời gian thử việc là 60 ngày kể từ ngày nhận việc. |
| D45 | Nghỉ trong thời gian thử việc | Người đang thử việc chưa có phép năm, chỉ được nghỉ không lương khi quản lý duyệt. |
| D46 | Mua sắm không cần báo giá | Khoản mua dưới 20 triệu đồng không cần lấy báo giá. |
| D47 | Báo giá cho khoản mua lớn | Khoản mua từ 20 triệu đồng trở lên cần 3 báo giá từ các nhà cung cấp khác nhau. |
| D48 | Đăng ký khách đến văn phòng | Khách đến văn phòng phải được đăng ký trước 1 ngày và luôn đeo thẻ khách. |
| D49 | Phòng máy chủ | Khách không được vào phòng máy chủ nếu không có nhân viên IT đi kèm. |
| D50 | Hiệu lực giá mới | Giá mới áp dụng từ 0 giờ ngày hôm sau kể từ khi được duyệt. |
| D51 | Đơn đặt trước khi đổi giá | Đơn đã xác nhận trước thời điểm đổi giá được giữ nguyên giá cũ. |
| D52 | Điều kiện trả góp 0% | Trả góp 0% áp dụng cho đơn từ 3 triệu đồng. |
| D53 | Kỳ hạn trả góp | Kỳ hạn trả góp tối đa 12 tháng và chỉ áp dụng cho thẻ của ngân hàng liên kết. |
| D54 | Lịch kiểm kê kho | Kiểm kê toàn bộ kho vào ngày làm việc cuối cùng của mỗi quý. |
| D55 | Báo cáo chênh lệch kiểm kê | Chênh lệch kiểm kê trên 2% giá trị phải báo Kế toán trưởng trong 24 giờ. |
| D56 | Xuất hàng ngày kiểm kê | Trong ngày kiểm kê, kho ngừng xuất hàng từ 14 giờ. |

## 4. Điều người dùng đã duyệt (D20)

1. Câu hỏi và nhãn của từng ca có đúng ý nghiệp vụ không; ca nào mơ hồ cần sửa hoặc thay.
2. Chín ca “không có bằng chứng” có thật sự không có đáp án trong kho không (ví dụ N07: kho chỉ có bảo hành tai nghe, không có loa).
3. Đồng ý khóa hash bản này làm tập dev của L07–L13. Sau khi khóa, mọi sửa nhãn tạo phiên bản mới, ghi hash mới và lý do.
4. Holdout 15 ca: người dùng soạn và giữ ngoài repo, dùng họ khác mọi họ ở bảng trên và ở 12 ca mẫu; nguồn của holdout cũng nằm ngoài repo và chỉ nạp thêm vào kho ở L16.
