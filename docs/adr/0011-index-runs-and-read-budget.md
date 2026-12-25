# ADR 0011 · Đợt lập chỉ mục, đồng bộ, dọn dữ liệu và ngân sách đọc

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đã duyệt** bởi người dùng 2026-12-25T21:45+07:00 ([STATUS D26](../implementation/STATUS.md#blockers)). Soạn bởi Claude Code (S005, L08). Muốn đổi quyết định thì viết ADR mới. |
| Ngày | 2026-12-25 (S005) |
| Nguồn | [PLAN.md L08](../../PLAN.md#l08), mục 4.2–4.3, [K06](../../PLAN.md#k06), [CS329Z L08](../../CS329Z-PHASES.md#l08) |
| Liên quan | [ADR 0005](0005-documents-and-search.md) (chunk set, snapshot, cursor) · [ADR 0009](0009-embedding-models.md) (khóa tái dùng vector) |

## Bối cảnh

Hai chi phí phải đo riêng: công tạo vector tài liệu trên Hub, và dữ liệu AI phải đọc. Từ L03 và L07, đoạn và vector đã được dùng lại theo nội dung và cấu hình. Còn thiếu: số liệu từng đợt để đối chiếu, cách yêu cầu đồng bộ lại, việc dọn dữ liệu không còn ai đọc, và giới hạn số byte theo danh tính.

## Quyết định

### 1. Đợt lập chỉ mục

- Bảng `index_runs` (migration 0007). Mỗi job công bố, quay lại bản cũ, thu hồi hoặc đồng bộ có một đợt cùng ID. Mỗi lần đổi model embedding cũng tạo một đợt `model` cho từng project đang có nội dung.
- Một đoạn là **mới** khi đầu vào của nó (đường dẫn, đường dẫn mục, văn bản) chưa có trong chunk set nào khác đang được lưu của project. Còn lại là **dùng lại**. **Bị bỏ** là đoạn đang phục vụ trước đợt đó và không còn sau đợt đó.
- Số vector được cộng dần khi worker embedding chạy, tính vào đợt mới nhất phục vụ đoạn đó. Batch lỗi được đếm và giữ mã lỗi cuối.
- Chỉ lưu số đếm. Không lưu văn bản hay truy vấn.

### 2. Đồng bộ

- `POST P/index-runs` cần quyền `project_admin` và `Idempotency-Key`, trả `202` kèm job. Mỗi project chỉ có một đồng bộ chạy tại một thời điểm (`409 sync_in_progress`).
- Nguồn là **bản đang công bố** của mọi tài liệu. Không đọc nháp, không kích hoạt nguồn mới.
- Chỉ dựng lại chunk set thiếu hoặc hỏng, ví dụ sau khi bản Hub mới đổi cách chia đoạn. Không có gì thay đổi thì giữ nguyên snapshot, nên ID đoạn và cursor AI đang giữ vẫn dùng được.
- `GET P/index-runs` và `GET P/index-runs/{job_id}` cũng chỉ dành cho `project_admin`. Credential thiết bị nhận `401 session_required`.

### 3. Dọn dữ liệu

- Chạy khi Hub khởi động và mỗi 10 phút, từng transaction ngắn.
- Giữ lại: snapshot đang phục vụ, snapshot bị thay chưa quá **24 giờ** (để ID cũ trả `stale_snapshot` thay vì `not_found`), và toàn bộ dữ liệu của project đang có job chạy.
- Tài liệu đã thu hồi được dọn ngay, không chờ 24 giờ.
- Bản công bố cũ và nội dung của chúng là **lịch sử**, không bị dọn. Quay lại một bản quá 24 giờ thì Hub lập chỉ mục lại các đoạn đã dọn.
- Dọn dữ liệu chỉ giải phóng chỗ. Quyền và trạng thái tài liệu được xét ở mỗi request, nên thu hồi có hiệu lực trước khi dọn.

### 4. Đếm và giới hạn việc đọc

- Hub đếm theo project, kênh và công cụ: số lượt, lỗi, byte phản hồi, số truy vấn được tạo vector. Số đếm nằm trong bộ nhớ, tính từ lúc Hub khởi động. Lượt bị từ chối quyền được ghi audit, không tính vào đây.
- Hub không biết ranh giới một câu hỏi trong AI, nên chỉ báo theo request. Ngân sách 12 KiB mỗi câu hỏi (K06) được đo bằng bộ thử cô lập.

| Giới hạn | Mức tạm | Theo |
|---|---|---|
| Lượt đọc của một binding | 120/phút | Thiết bị (có từ L05) |
| Lượt đọc của một người trên Web | 240/phút | Người |
| Byte phản hồi | 1 MiB/phút | Người + kênh + project |

- Vượt mức trả `429 rate_limited` kèm `Retry-After`, trước khi tìm hay tạo vector. Phản hồi vượt mốc vẫn được trả đủ; lượt kế tiếp phải chờ.
- Các mức là tạm, L13 chốt theo tải thật.

### 5. Trích đoạn

- Trích đoạn lấy **nguyên dòng** quanh dòng khớp nhất, tối đa 520 ký tự, ưu tiên dòng phía sau vì điều kiện và ngoại lệ thường đứng sau quy tắc. Locator ghi đúng khoảng dòng đã trích. Chỉ khi một dòng dài hơn 520 ký tự mới cắt trong dòng, và không cắt giữa một chữ có dấu ghép.
- Hit có `partial: true` khi đoạn còn văn bản ngoài trích đoạn. Không có cờ này nghĩa là trích đoạn đã là cả đoạn, mở thêm không được gì. Mô tả tool MCP nói rõ điều này để AI biết khi nào gọi `get_chunk`.
- Cùng văn bản, cùng mục, cùng phiên bản tài liệu chỉ thành một hit. Cùng văn bản dưới tiêu đề khác hoặc ở tài liệu khác thì giữ.
- Tiêu đề hiển thị tối đa 120 ký tự, đường dẫn mục tối đa 240 ký tự (giữ phần cuối, gần văn bản nhất).
- Phản hồi MCP bỏ `heading` (đã là phần cuối của `section_path`) và `heading_match`. REST giữ nguyên.
- Đoạn của bộ chia hiện tại dài tối đa 1.200 byte, nên cửa sổ đầu của `get_chunk` luôn ngắn. Mức 16 KiB chỉ là giới hạn cứng.

Đo trên DEV qua `rag-mcp` thật (loopback, chỉ từ khóa), tính mọi byte của dòng kết quả JSON-RPC:

| Ca | Tìm | Mở đoạn | Byte |
|---|---|---|---|
| Một dữ kiện, có dấu hoặc không dấu | 1 | 0 | 1.972 |
| Hỏi theo mã trong tài liệu 100 mục | 1 | 0 | 2.660 |
| Quy tắc và ngoại lệ ở hai dòng liền nhau | 1 | 0 | 2.536 |
| Ngoại lệ nằm ngoài trích đoạn | 1 | 1 | 4.294 |
| Không có trong kho | 1 | 0 | 299 |
| Nặng nhất: hai lượt tìm toàn đoạn dài, một lượt mở | 2 | 1 | 9.811 |

Mục tiêu K06 là 12.288 byte. K05 trên bộ dev không đổi so với trước: Hit@5 34/36, MRR@5 0,944, đủ nguồn 9/9, từ chối đúng 9/9.

### 6. Trang Chỉ mục

- Trang có hai phạm vi và luôn tách nhau. **Phần bạn được đọc** lấy từ `GET P/status`, mọi thành viên đều thấy và chỉ tính tài liệu người đó được đọc. **Cả kho đang phục vụ**, **Từng đợt lập chỉ mục** và **Lượt đọc** lấy từ `GET P/index-runs`, chỉ quản trị project thấy. Ẩn nút chỉ là cách trình bày, Hub mới là nơi từ chối.
- Trang báo mức giảm (degraded) kèm lý do khi chỉ tìm được bằng từ khóa, và báo dữ liệu có thể cũ khi còn job của tài liệu trong phạm vi.
- Trang đọc lại mỗi 3 giây khi có việc đang chạy, mỗi 15 giây khi rảnh, và dừng khi tab bị ẩn. Mất kết nối thì ẩn mọi con số.
- Gửi lại sau khi mất phản hồi dùng cùng `Idempotency-Key`, nên không tạo đợt thứ hai.
- Đo ngày 2026-12-25 bằng `scripts/smoke-reuse.ps1` với model thật và Edge: 106 đoạn, 20 câu hỏi qua hai phiên và một lần khởi động lại Hub tạo 0 vector tài liệu, 20 vector truy vấn; kết quả tool trung bình 1.958 byte.

## Phương án đã loại

- **Tính số liệu từ bảng vector khi cần**: không phân biệt được đợt nào tạo, đợt nào dùng lại.
- **Dọn ngay khi snapshot bị thay**: AI đang giữ ID đoạn sẽ nhận `not_found` và hiểu là tài liệu không tồn tại.
- **Chỉ trích một dòng như trước**: ngoại lệ ở ngay dòng sau cũng buộc AI phải gọi `get_chunk`.
- **Lưu số lượt đọc vào DB**: mỗi lượt đọc thành một lượt ghi. Chưa cần cho L08.

## Rủi ro còn lại

- Ngoại lệ nằm ở đoạn khác của cùng mục không được báo bằng `partial`. AI phải tìm thêm, hoặc quản trị khai quan hệ bắt buộc (K03).
- Bảng trên đo phía sản phẩm bằng client thử. Hành vi của Claude Code thật đo ở L08-T04.
- Hai máy của một người trên cùng kênh và project dùng chung ngân sách byte.
- Khởi động lại Hub đặt lại số đếm và ngân sách.
- Chưa đo trên LAN nhiều máy (L13).
