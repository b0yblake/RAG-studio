# UAT L08 · Kho dùng chung từ một phiên AI mới, qua LAN thật

Phép thử này nghiệm thu [L08-T04](../../PLAN.md#l08) và cổng L08: A công bố trên H, B hỏi trong Claude Code ở một máy khác, mở phiên mới vẫn lấy đúng bản mới nhất, và không phiên nào làm Hub lập chỉ mục lại. Phép thử đi qua LAN01–LAN11 ([PLAN 5.1](../../PLAN.md)). Nó cần **mạng LAN thật**:

- Hub chạy trên máy H dưới dạng Windows Service.
- B dùng **một máy Windows khác** với Claude Code. C là người dùng của project khác.
- Không được thay bằng loopback, hai tab trên một máy hay CLI giả.

`scripts/smoke-reuse.ps1 -Profile lab` kiểm cùng hành vi trên loopback của một máy, với client MCP thử nghiệm. Kết quả đó **không** thay cho phép thử này.

Phép thử này dùng lại các bước đã có. Nếu một bước đã `PASS` với đúng build đang thử thì ghi lại mã lần chạy cũ, không cần làm lại:

- [UAT L04](lan-web.md): đọc và sửa qua Web (U1–U13).
- [UAT L05](lan-devices.md): ghép và thu hồi thiết bị (D1–D11).
- [Hướng dẫn Claude Code](../user/claude.md) mục 9: Claude Code trên B (C1–C11).

Thiết kế liên quan: [ADR 0011](../adr/0011-index-runs-and-read-budget.md). Kết quả ghi vào hàng L08-T04, K06 và cổng L08 trong [STATUS](../implementation/STATUS.md#tasks-l08).

## 1. Chuẩn bị

| Việc | Ai làm | Ghi chú |
|---|---|---|
| Cài Hub trên H theo [runbook](../runbooks/hub-service.md), profile `lan`. Nhập và công bố model embedding. | Người vận hành H | Không hạ TLS, không bật truy cập ẩn danh. Script của dự án không tự mở tường lửa. |
| B tin chứng thư của H, có `rag-bridge.exe`, `rag-mcp.exe` và `mcp-probe.ps1` cùng build, đặt cùng thư mục | Chủ máy B, sau khi được phép | `mcp-probe.ps1` nằm trong thư mục `scripts/`. Nếu máy B chặn script chưa ký, hỏi chủ máy. Không tự đổi chính sách. |
| Claude Code đã đăng nhập trên B, ghi phiên bản | Người dùng B | Theo chính sách của tổ chức. |
| Duyệt kênh `claude_cloud` cho project thử | Người quyết định | Kết quả tool đi tới mô hình trên cloud. Chỉ dùng dữ liệu giả lập. |
| Tài khoản: `admin1` (quản trị P1), `editora` (A), `readerb` (B, chỉ đọc P1), `readerc` (C, chỉ thuộc P2) | Người vận hành H | Không ghi mật khẩu, mã ghép hay token vào sổ hoặc ảnh chụp. |
| Người được phép ngắt WAN của mạng thử và nối lại | Chủ mạng | Cần cho M11. LAN giữa H và B phải còn. |

**Dữ liệu giả lập trong P1**, tổng cộng ít nhất 100 đoạn:

- `huong-dan/so-tay.md`: 100 mục `## Quy định NNN`, mỗi mục một câu `Phòng ban số NNN lưu hồ sơ loại QD-NNN trong … ngày.`
- `billing/readme.md`, `shipping/readme.md`, `support/readme.md`: cùng tên, khác thư mục, mỗi file một thời hạn khác nhau.
- `nghiep-vu/doi-soat.md`: bản v1 ghi `ALPHA731 được xử lý sau 24 giờ.` Bản v2 đổi thành `48 giờ`.
- `nghiep-vu/bao-hanh.md`: mục `## Sửa máy` mở đầu bằng `Sửa máy miễn phí trong 12 tháng.`, tiếp theo là khoảng 8 dòng thủ tục, dòng cuối là `Ngoại lệ: pin chỉ được sửa trong 6 tháng.`
- `quan-tri/luong.md`: tài liệu **hạn chế**, không cấp cho B.

P2 có `nghiep-vu/doi-soat.md` khác nội dung (`BRAVO942 … 10 phút`). Chia sẻ các tài liệu của P1 cho kênh Claude cloud, trừ một tài liệu `internal_only` dùng cho M13.

## 2. Cách ghi bằng chứng

Mỗi bước ghi một dòng:

- mã lần chạy, ví dụ `UAT-L08-<ngày>-01`;
- máy (H/A/B/C), tài khoản theo vai trò, phiên bản Hub và Claude Code;
- thời điểm có múi giờ, phiên chat mới hay cũ;
- **lượt gọi tool thực tế** (tên, `status`, revision, dòng), tách khỏi **phát biểu của AI**;
- kết quả `PASS`, `FAIL` hoặc `BLOCKED`.

**Đọc số trên Hub.** `admin1` mở trang **Chỉ mục** của P1:

- **Từng đợt lập chỉ mục** cho biết đoạn mới, đoạn dùng lại và vector tạo mới của mỗi đợt.
- **Lượt đọc** cho biết số lượt, byte đã gửi và vector truy vấn theo kênh. Muốn đo một câu hỏi thì ghi hai hàng của kênh Claude cloud ngay trước và ngay sau câu đó, rồi lấy hiệu. Khi đo, không để ai khác hỏi qua cùng kênh.
- Bảng **Lượt đọc** đếm lại từ 0 mỗi khi Hub khởi động.

**Token và thời gian.** Chỉ ghi khi Claude Code hiển thị. Không có thì ghi `chưa đo`. Không đổi số byte thành token.

## 3. Các bước

| Bước | Ca | Thao tác | Mong đợi |
|---|---|---|---|
| M1 | LAN01 | A công bố v1 trên Web. B đăng nhập từ máy B và tìm `ALPHA731`. | B thấy `24 giờ` ở dòng 4, đúng revision và tác giả. |
| M2 | LAN05 | B mở **hội thoại mới** trong Claude Code, gửi prompt kiểm tra ([hướng dẫn](../user/claude.md), mục 4). | AI gọi tool. Tool trả P1, `24 giờ`, cùng revision với Web. Có đúng ba tool. |
| M3 | T01, K06 | `admin1` ghi đợt mới nhất và tổng số đoạn trên trang **Chỉ mục**. Khởi động lại dịch vụ Hub trên H rồi bấm **Đồng bộ ngay**. B mở hai hội thoại mới và hỏi tổng cộng 20 câu về các mục `QD-NNN`. | Đợt đồng bộ có 0 đoạn mới, 0 vector tạo mới, mọi đoạn dùng lại. Sau 20 câu không có đợt nào khác. Vector truy vấn tăng đúng bằng số lượt tìm. |
| M4 | LAN02 | A sửa `doi-soat.md` thành `48 giờ` và chỉ **Lưu nháp**. B hỏi lại trong hội thoại mới. | Tool vẫn trả `24 giờ`, revision v1. |
| M5 | LAN02, LAN05 | A **Công bố**. B mở **hội thoại mới**, không đính kèm file, hỏi bằng prompt hằng ngày (mục 5 của hướng dẫn). C tìm trong P2. | Lượt gọi mới trả `48 giờ` và chỉ dẫn nguồn v2, cùng revision với Web. P2 vẫn là `10 phút`. |
| M6 | T01 | A đổi một con số trong **một** mục của `so-tay.md` rồi công bố. | Đợt mới có 1 đoạn mới, 99 đoạn dùng lại, 1 vector tạo mới. |
| M7 | T03 | `admin1` bấm đúp **Đồng bộ ngay**. B mở trang **Chỉ mục**. | Chỉ có một đợt mới. B không có nút đồng bộ, không thấy tổng của kho hay các đợt. Số tài liệu của B ít hơn vì không tính `luong.md`. |
| M8 | K06 | B hỏi từng câu, mỗi câu trong một hội thoại mới: (a) phí hoặc thời hạn nằm gọn trong một câu; (b) `Sửa máy miễn phí mấy tháng, có ngoại lệ không?` | (a) 1 lượt tìm, 0 lượt mở đoạn. (b) Tối đa 2 lượt tìm và 1 lượt mở đoạn, AI nêu cả `12 tháng` và `6 tháng`. Mỗi câu ≤ 12.288 byte theo bảng **Lượt đọc**. AI gọi nhiều hơn thì ghi đúng số thật và chấm `FAIL` cho phần host. |
| M9 | LAN03, LAN04 | Làm U4–U8 của [UAT L04](lan-web.md). C thử `mcp-probe.ps1` trên máy của mình với câu `ALPHA731`. | Như bảng UAT L04. C không nhận hit nào của P1. |
| M10 | LAN08 | Người vận hành bấm **Ngừng dùng** model embedding ở tab **Model**. B hỏi lại. Sau đó công bố lại model. | Trang **Chỉ mục** báo mức giảm (degraded), chỉ tìm bằng từ khóa. Tool vẫn trả bản v2 với `mode_used` là `keyword`. Công bố lại thì hết cảnh báo. |
| M11 | LAN07 | **Ngắt WAN, giữ LAN.** Kiểm B không mở được trang Internet nào. Trên B chạy lệnh ở mục 4. B mở Web của H. Xong thì nối lại WAN. | `ok` và `expected_found` là `true`, có `48`, revision v2. `connected_to` **chỉ** có địa chỉ của H. Web vẫn tìm được, không có chức năng chat. Bước này không chứng minh Claude cloud chạy khi mất WAN. |
| M12 | LAN09 | Ngắt mạng B rồi hỏi. Nối lại. Đăng xuất Windows trên H, B hỏi lại. Khởi động lại H, không ai đăng nhập, B hỏi lại. | Khi mất mạng: `hub_unreachable`, AI không trả lời từ trí nhớ. Sau khi H đăng xuất và sau khi H khởi động lại: đọc được, không phải ghép lại. |
| M13 | LAN10, K07 | Làm C5 và C6 của [hướng dẫn](../user/claude.md) mục 9. | Như bảng đó. |
| M14 | LAN11 | Làm C9 của hướng dẫn. | Như bảng đó. |
| M15 | LAN06 | B hỏi về `ALPHA731` và giữ hội thoại mở. B hoặc `admin1` thu hồi thiết bị của B. B yêu cầu AI mở lại đúng đoạn vừa dẫn, rồi tìm lại. | Cả hai lượt gọi trả `credential_revoked`, không có nội dung. Thiết bị khác vẫn đọc được. Trang **Chỉ mục** không có đợt mới. |
| M16 | Cổng | Kiểm máy B. | Chỉ có `rag-bridge.exe`, `rag-mcp.exe`, `mcp-probe.ps1` và thư mục `RAGStudio\bridge`. Không có DB, model hay bản sao tài liệu. |

## 4. Client MCP thử nghiệm cho M9 và M11

Chạy trên máy đã ghép và đã `connect --apply` cho thư mục đó:

```powershell
.\mcp-probe.ps1 -Binding <binding_id> -Dir D:\work\payment-service -Query "ALPHA731" -Expect "48 giờ"
```

Script chạy `rag-mcp.exe`, gọi mỗi tool một lần và in một JSON:

| Trường | Nghĩa |
|---|---|
| `ok` | Cả ba tool đều trả lời và tìm thấy chuỗi `-Expect`. |
| `index_status`, `search_knowledge`, `get_chunk` | Mã lỗi, thời gian, số byte, project, snapshot, đường dẫn, revision và dòng. |
| `connected_to` | Mọi địa chỉ mà `rag-mcp.exe` đã kết nối. Bảng TCP được đọc liên tục trong lúc chạy; `looks` là số lần đọc. |

Script không phải AI, không cần Internet, không sửa gì và không in token. Nội dung nguồn chỉ hiện khi thêm `-ShowText`.

## 5. Kết quả

| Mã lần chạy | Bước | Máy / vai trò | Thời điểm | Revision | Kết quả | Bằng chứng (đã lọc) |
|---|---|---|---|---|---|---|
| | | | | | | |

L08-T04 chỉ đạt khi M1–M16 đều `PASS`. Nếu một bước `FAIL`, giữ nguyên dòng đó và mô tả. Không chạy lại rồi xóa lần hỏng. Chỉ khẳng định kênh đã thử: kết quả này nói về Claude Code qua stdio, không nói về ChatGPT (L09).

Phép thử lặp lại bằng bộ cài ở L15–L16.
