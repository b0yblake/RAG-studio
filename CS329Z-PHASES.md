# Stanford CS329Z đã đi vào RAG Studio như thế nào?

**Bản đối chiếu ngày 18/12/2026** · [Kế hoạch gốc](PLAN.md) · [Khóa Engineering AI Agents, Fall 2026](https://cs329z.stanford.edu/) · [Tài liệu đồ án](https://cs329z.stanford.edu/project.html)

**Kết luận cho người xây hệ thống.** Nếu một trợ lý tìm thấy “48 giờ” nhưng bỏ qua điều kiện “payload khác phải trả `PAY-409`”, người dùng vẫn có thể viết sai logic thanh toán. Vì vậy, câu hỏi quyết định khi nghiệm thu là *AI đã nhận đủ căn cứ còn hiệu lực, đúng quyền và sử dụng đúng trong công việc chưa?* Đó là thay đổi quan trọng nhất sau khi đối chiếu khóa học.

[8 tiêu chí](#criteria) · [Phép thử FTS5](#lab) · [17 phase chính](#main) · [4 nhánh mở rộng](#extras) · [Cách tìm chỗ sai](#diagnose) · [Điểm cần làm rõ](#review)

## Cách hiểu mức độ áp dụng

Khi đối chiếu với nội dung đã có trước đợt rà soát Stanford, mình thấy **Hub Windows, MCP chỉ đọc, BM25 + vector + RRF, cấu hình mặc định 3 kết quả, 520 ký tự, tập 60 câu và tái sử dụng embedding đều đã có trong thiết kế**. Khóa học giúp kiểm tra lại lựa chọn này và bổ sung cách phát hiện khi hệ thống sai. Phần bổ sung rõ nhất nằm ở [mục 10](PLAN.md#quality) và [mục 11](PLAN.md#seed), cùng các điều kiện nghiệm thu gắn vào task.

| Mức | Ý nghĩa trong báo cáo | Ví dụ |
|---|---|---|
| Trực tiếp | Bài giảng hoặc bài tập nêu rõ cơ chế được dùng trong task. Một phase có thể chỉ có một task thuộc mức này. | RRF, tách tìm và đọc, chấm nhiều lần. |
| Vận dụng | Khóa học nêu vấn đề. RAG Studio chọn biện pháp cụ thể cho kho dùng chung. | Áp quy định theo thời điểm, ẩn bản cũ, khóa theo kênh. |
| Hạ tầng | Phần việc xuất phát chủ yếu từ yêu cầu Windows, LAN và vận hành. | Windows Service, Tauri, bộ cài, chuyển máy dự phòng. |

Mức đánh giá phản ánh **mối liên hệ về nội dung**. Một kỹ thuật đã xuất hiện sẵn trong thiết kế vẫn có thể khớp trực tiếp với bài giảng. Chỉ dẫn trang dùng **số trang PDF tính từ 1** trong [thư mục slide Stanford](https://web.stanford.edu/class/cs329z/slides/), có thể lệch số in ở chân slide. HW1 và HW2 là hai đề bài chính thức. Các chỉ tiêu về tốc độ, kích thước dữ liệu và số ca dưới đây đều là mục tiêu thử nghiệm của dự án.

**Ranh giới sản phẩm.** H là máy chủ giữ bản chuẩn. A là máy của người biên tập. B là máy dùng kho. “Host AI” là ứng dụng nơi người dùng đặt câu hỏi, chẳng hạn Claude Code hoặc ChatGPT. Host quyết định gọi công cụ và soạn câu trả lời. Hub xác thực, truy xuất và trả nguồn. Giao diện Studio quản lý kho. Việc tách vai trò phù hợp với [Bài 1, tr. 56](https://web.stanford.edu/class/cs329z/slides/lecture01.pdf#page=56) và [Bài 4, tr. 52](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=52), còn quyết định không có chat trong Studio đến từ yêu cầu sản phẩm.

<a id="criteria"></a>

## 1. Tám tiêu chí được bổ sung sau khi đối chiếu khóa học

| Tiêu chí và task mở đầu | Căn cứ từ CS329Z | Điều RAG Studio cụ thể hóa |
|---|---|---|
| [K01](PLAN.md#k01) · `L00-T03` | [Bài 13, tr. 34–37](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=34), [HW2, tr. 12–14](https://github.com/cs329z/assignment2-evals/blob/main/cs329z_assignment2_evaluation.pdf) | Chốt nguồn đúng, nguồn cấm, thời điểm, kênh và cách chấm ngay khi chưa có engine. Kiểm cả chính bộ chấm tại L03. |
| [K02](PLAN.md#k02) · `L03-T03` | [Bài 3, tr. 24–28](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=24) | Tách nguyên văn để dẫn, nội dung bổ sung tiêu đề để tìm và khóa chính xác cho mã kỹ thuật. Có ca tiếng Việt có dấu và không dấu. |
| [K03](PLAN.md#k03) · `L03-T04` | [HW1, tr. 16–17](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf), [Bài 3, tr. 63](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=63) | Giải quyết tài liệu thay thế và ngoại lệ bằng quan hệ đã duyệt, hiệu lực theo thời gian và quyền đọc. |
| [K04](PLAN.md#k04) · `L06-T02` | [Bài 4, tr. 9](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=9), [HW1, tr. 16](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf) | Tìm đoạn ngắn trước, mở đúng phần cần đọc sau. Kiểm đúng tệp, phiên bản, vị trí và nguồn thực sự được lấy trong lượt đó. |
| [K05](PLAN.md#k05) · `L07-T04` | [Bài 3, tr. 45–46](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=45), [Bài 3, tr. 49–50](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=49) | Đo từng nhóm bằng chứng ngay trên trích đoạn AI nhận. So sánh cùng dữ liệu, quyền và ngân sách. |
| [K06](PLAN.md#k06) · `L08-T02` | [Bài 2, tr. 162–170](https://web.stanford.edu/class/cs329z/slides/lecture02.pdf#page=162), [Bài 6, tr. 70](https://web.stanford.edu/class/cs329z/slides/lecture06.pdf#page=70), [HW1, tr. 16–17](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf) | Tính cả dữ liệu lặp, metadata, lần đọc thêm và thử lại trong một lượt hội thoại thử nghiệm. |
| [K07](PLAN.md#k07) · `L06-T04` | [Bài 17, tr. 31–36](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=31), [HW1, tr. 21–22](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf) | Chấm riêng quyền trên Hub, khả năng host bỏ qua chỉ dẫn nhúng và khả năng hoàn thành nghiệp vụ. |
| [K08](PLAN.md#k08) · `L16-T02` | [Bài 15, tr. 83–88](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=83), [HW2, tr. 13–14](https://github.com/cs329z/assignment2-evals/blob/main/cs329z_assignment2_evaluation.pdf) | Mỗi host có 4 tình huống, mỗi tình huống 5 phiên mới. Giữ cả lần sai và tách lỗi của công cụ khỏi lỗi của host. |

**Sáu phase mở tiêu chí mới** là L00, L03, L06, L07, L08 và L16. Một số tiêu chí có phần chuẩn bị sớm hơn, chẳng hạn L03-T05 đã dựng chức năng đọc cho K04. Những phase sau có thể phải kiểm lại tiêu chí cũ khi thay quyền, giao thức, cách xếp hạng hoặc định dạng nguồn. Xem [bảng nghiệm thu của kế hoạch](PLAN.md#quality).

<a id="lab"></a>

## 2. Vì sao tìm được một nguồn vẫn có thể làm sai nghiệp vụ?

Giả sử có hai dữ kiện bắt buộc cho câu hỏi “Gửi lại yêu cầu thanh toán cùng khóa thì xử lý thế nào?”. Nguồn chính cho thời hạn lưu kết quả 48 giờ. Nguồn ngoại lệ quy định trả `PAY-409` khi nội dung gửi lại thay đổi. Đây là tình huống ở [R01](PLAN.md#seed). Việc thay 24 giờ thành 48 giờ là một phép thử riêng ở R11 và K03.

| Bằng chứng thực sự tới AI trong ba kết quả đầu | Hit@3 của ca | Recall@3 theo nhóm | Complete@3 của ca |
|---|---:|---:|---:|
| Chỉ thấy thời hạn 48 giờ | 1 | 1/2 | 0 |
| Có hai đoạn lặp cùng thời hạn, vẫn thiếu ngoại lệ | 1 | 1/2 | 0 |
| Đủ thời hạn và điều kiện trả PAY-409 | 1 | 2/2 | 1 |

Nếu AI chỉ thấy 48 giờ ở lượt tìm đầu rồi mở thêm được ngoại lệ, **Complete@3 ban đầu vẫn bằng 0**. “Complete sau đọc thêm” mới chuyển thành 1. Cách ghi này cho thấy lợi ích của lần gọi phụ và chi phí thật của nó. Nếu đoạn cũ đã bị thay hoặc bị cấm mà vẫn lọt ra thì trượt kiểm tra hiệu lực hoặc quyền, kể cả khi một đoạn đúng cũng xuất hiện.

[Bài 3, tr. 45–46](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=45) trình bày Hit, Recall và MRR. **Complete@3** và cách gom nhiều nguồn tương đương thành một nhóm là quy ước của RAG Studio. Kết quả có thể tốt ở Hit@5 nhưng yếu ở lần tìm mặc định chỉ trả 3 đoạn.

### Kiểm tra nhỏ bằng dữ liệu giả lập

Mình đã chạy lại một phép thử độc lập bằng SQLite FTS5 trong bộ nhớ, dùng 23 đoạn giả lập, 15 đoạn qua bộ lọc tĩnh, 12 truy vấn có nguồn và 9 truy vấn cần rỗng. Mỗi nhánh lấy tối đa 3 kết quả, cùng dữ liệu và cách chuẩn hóa. Có 4 câu cần cả quy tắc lẫn ngoại lệ. Từng nguồn trong phép thử chỉ có một đoạn ngắn nên có thể chấm bằng ID.

| Cấu hình thử | Ít nhất một nguồn đúng | Đủ tất cả nguồn | Đủ ngoại lệ trong 4 ca | Tổng byte cho 4 ca |
|---|---:|---:|---:|---:|
| A · Tiêu đề tệp và thân đoạn | 8/12 | 4/12 | 0/4 | 633 |
| B · Thêm đường dẫn đề mục | 12/12 | 8/12 | 0/4 | 751 |
| C · Thêm liên kết ngoại lệ đã duyệt vào B | 12/12 | 12/12 | 4/4 | 1.557 |

Cả ba cấu hình đều cho 9/9 kết quả rỗng khi cần. Với truy vấn `Idempotency-Key`, ngoại lệ không có cụm từ này. Thêm đề mục giúp tìm đúng quy tắc, còn quan hệ đã duyệt đưa ngoại lệ vào kết quả. Nhánh C dùng thêm **806 byte** trên bốn ca so với B. Đây là kích thước mảng kết quả UTF-8 trước khi bọc MCP. Chi phí token thực tế chưa được đo.

<details>
<summary>Đối chiếu 4 truy vấn cần ngoại lệ trong phép thử nhỏ</summary>

| Từ khóa thử | Nguồn nhánh B trả về | Nguồn nhánh C trả về | Byte B → C |
|---|---|---|---:|
| Idempotency-Key | PAY-MAIN | PAY-MAIN, EX-PAY | 196 → 406 |
| hoàn tiền thẻ | RF-MAIN | RF-MAIN, EX-RF | 184 → 387 |
| xuất báo cáo | EXP-MAIN | EXP-MAIN, EX-EXP | 193 → 401 |
| OTP cá nhân | OTP-MAIN | OTP-MAIN, EX-OTP | 178 → 363 |

SQLite 3.55.0. Cả ba nhánh dùng BM25 với các từ truy vấn nối bằng AND và cùng cách chuẩn hóa tiếng Việt. Nhánh C mở liên kết đã duyệt tối đa một bước và giữ nguyên giới hạn 3 kết quả. Thử nghiệm dùng bộ dữ liệu giả lập riêng. Mã SHA-256 của bộ dữ liệu là `2c01e52262ec5b65a5612f283b8c139ac41da5ec56efa3a83dff43cf154de167`.

</details>

**Giới hạn.** Dữ liệu được thiết kế để bộc lộ lỗi. Quan hệ ngoại lệ đã được soạn thủ công. Phép thử chỉ dùng từ khóa, không kiểm tra vector, quyền động, AI thật hay mã Rust. Tập thử này độc lập với 12 ca R01–R12, bộ 60 câu và bài tập Stanford. Không dùng các tỷ lệ trên làm số liệu nghiệm thu. Phần có thể rút ra là cần đo đồng thời *độ đủ* và *lượng dữ liệu gửi đi*.

<a id="main"></a>

## 3. Phân tích 17 phase chính

[L00–L04 · Kho chung](#l00) · [L05–L08 · Truy xuất qua AI](#l05) · [L09–L12 · Kênh và nguồn](#l09) · [L13–L16 · Kiểm định và vận hành](#l13)

<a id="l00"></a>

### L00 · Thiết kế phép thử trước khi có công cụ tìm kiếm

**Trực tiếp** · [L00](PLAN.md#l00) · [K01](PLAN.md#k01) · [Bài 12, tr. 14–18](https://web.stanford.edu/class/cs329z/slides/lecture12.pdf#page=14) · [Bài 13, tr. 34–37](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=34) · [HW2, tr. 12–14](https://github.com/cs329z/assignment2-evals/blob/main/cs329z_assignment2_evaluation.pdf)

- **Ý tưởng.** [Đề cương đồ án](https://cs329z.stanford.edu/project.html) yêu cầu xác định sớm nhiệm vụ, dữ liệu, tiêu chí thành công và phương pháp đánh giá. Một đáp án đúng có thể bị chấm sai nếu đề mơ hồ hoặc bộ chấm chỉ chấp nhận một cách diễn đạt.
- **Trong kế hoạch.** `L00-T03` lập ma trận H/A/B và 12 ca có nhãn. Mỗi ca ghi người, kênh, thời điểm, trạng thái kho, nhóm bằng chứng bắt buộc, nguồn cấm, điều kiện dừng và cách tính điểm. Hai bản diễn đạt tương đương có thể cùng chứng minh một dữ kiện. Quy tắc chính và ngoại lệ thuộc hai nhóm riêng.
- **Nghiệm thu.** Ở L00 chỉ cần đặc tả và quy trình chia tập. Đến `L03-T05` mới chạy bộ chấm trên một mẫu chuẩn và ba mẫu sai, lần lượt thiếu ngoại lệ, sai dòng, hết hiệu lực. Nếu bộ chấm vẫn cho qua một mẫu sai thì chưa nên tối ưu mô hình.
- **Phần riêng.** `L00-T01` khởi tạo sổ tiến độ và `L00-T02` kiểm tra Rust MSVC là công tác chuẩn bị dự án. Con số 12 và 60 do kế hoạch chọn.

<a id="l01"></a>

### L01 · Hub Rust và Web dùng chung

**Hạ tầng** · [L01](PLAN.md#l01) · Liên hệ với [Bài 1, tr. 56](https://web.stanford.edu/class/cs329z/slides/lecture01.pdf#page=56) và [Bài 15, tr. 14–15](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=14)

Bài 1 phân tích cách phối hợp nhiều thành phần và xác định ai quyết định bước tiếp theo. Hub có thể chạy quy trình xuất bản cố định, còn host AI lựa chọn khi cần tra tài liệu. Thiết kế một dịch vụ duy nhất giữ dữ liệu giúp hai host tra cùng bản chuẩn và giúp kiểm riêng dịch vụ khi AI chưa hoạt động.

`L01-T01` đến `L01-T04` dựng workspace, dịch vụ, Web và SQLite. `L01-T05` tạo bộ kiểm tra tự động. Một phép thử quan trọng là chạy bộ kiểm tra rỗng hoặc cố tình làm một test sai và xác nhận lệnh không báo thành công. Tokio, Axum, Windows Service và SQLite WAL là lựa chọn kỹ thuật của dự án.

<a id="l02"></a>

### L02 · Danh tính và quyền trước khi lập chỉ mục

**Vận dụng** · [L02](PLAN.md#l02) · Tiền đề của [K07](PLAN.md#k07) · [Bài 3, tr. 63](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=63) · [Bài 17, tr. 10](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=10)

Một lỗi truy xuất có thể làm lộ dữ liệu ngay khi trả tiêu đề, URL hoặc đoạn tóm tắt. `L02-T03` và `L02-T04` tạo dịch vụ xét quyền theo người, project và tài nguyên, tăng `policy_rev` khi thay đổi quyền. Từ L03 và L07, cả BM25 lẫn vector dùng tập được phép trước khi chọn kết quả gần nhất. Khi mở đoạn hoặc chuẩn bị trả dữ liệu phải xét lại quyền.

**Phép thử phân biệt.** Nếu có 30 đoạn cấm khớp mạnh hơn một đoạn được phép, việc lấy 30 rồi mới lọc có thể làm biến mất câu trả lời hợp lệ. Cần tìm được đoạn hợp lệ và không lộ dấu vết 30 đoạn kia. LAN04 và LAN06 kiểm thêm trường hợp biết ID cũ và quyền đã bị thu hồi. Cách triển khai tài khoản, TLS, cookie và mật khẩu ở `L02-T01`–`L02-T02` thuộc [mục 3 của kế hoạch](PLAN.md#arch) và thực hành [OWASP về phân quyền](https://cheatsheetseries.owasp.org/cheatsheets/Authorization_Cheat_Sheet.html).

<a id="l03"></a>

### L03 · Tìm đúng đoạn, đúng phiên bản và đủ ngoại lệ

**Trực tiếp với truy xuất, vận dụng với hiệu lực** · [L03](PLAN.md#l03) · [K02](PLAN.md#k02) · [K03](PLAN.md#k03) · [Bài 3, tr. 24–28](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=24) · [Bài 3, tr. 40–42](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=40) · [HW1, tr. 16–17](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf)

**1. Giữ ngữ cảnh khi chia đoạn.** Nếu hai tệp đều có câu “Bắt đầu lúc 22 giờ”, mô hình hoặc bộ tìm từ khóa cần thêm đề mục để biết đây là đối soát nội bộ hay liên ngân hàng. `L03-T03` chia theo cấu trúc, lưu `source_text` nguyên văn để dẫn, thêm tiêu đề và đường dẫn mục vào `index_text` để tìm. Dùng cấu trúc có sẵn giúp giữ đúng lời nguồn. Kế hoạch không yêu cầu sinh ngữ cảnh bằng LLM.

**2. Bảo vệ mã kỹ thuật và tiếng Việt.** Cột tìm không dấu hỗ trợ `doi soat noi bo`, cột nguyên văn giữ dấu, cột mã giữ khác biệt giữa `PAY-409` và `PAY-4090`. Trong phép thử phụ trên cùng phiên bản SQLite, chỉ bật `remove_diacritics 2` vẫn bỏ sót truy vấn đầy đủ có chữ đ. Cần kiểm thêm ánh xạ đ/d. Đây là điều chỉnh tiếng Việt dựa trên thử nghiệm riêng và [tài liệu SQLite](https://www.sqlite.org/fts5.html#unicode61_tokenizer).

**3. Chọn quy định còn hiệu lực trước khi xếp hạng.** Trong 20 câu tra cứu của HW1 có 5 câu liên quan đến chính sách đã bị tài liệu khác sửa đổi. `L03-T04` cụ thể hóa bằng `supersedes` để xác định bản thay thế và `requires` để khai báo ngoại lệ bắt buộc. Quan hệ có người duyệt, cùng phạm vi và không tạo vòng. Kế hoạch chọn quan hệ tường minh thay vì tự suy hiệu lực từ ngày sửa tệp.

| Tình huống trong K03 | Hành vi phải kiểm tra |
|---|---|
| 31/12/2026 lúc 23:59:59 UTC, sau đó 01/01/2027 lúc 00:00:00 UTC | Chuyển từ 24 sang 48 giờ đúng mốc, kể cả không có lần công bố mới. |
| Bản 48 giờ có hiệu lực nhưng kênh cloud bị cấm | Không trả lại 24 giờ. Không tiết lộ sự tồn tại của bản bị cấm. |
| Bản 48 giờ yêu cầu kèm ngoại lệ nhưng người dùng mất quyền xem ngoại lệ | Ẩn cả nhóm bắt buộc, tránh trao cho AI một quy tắc bị thiếu điều kiện. |
| Hai nguồn nhìn thấy được có cùng hiệu lực, ngang thẩm quyền và xung đột chưa giải quyết | Chặn xung đột biết trước lúc công bố. Với dữ liệu tồn đọng, có thể trả `conflict` cùng hai nguồn được phép nếu đủ chỗ. |

`L03-T01`–`L03-T02` bảo vệ việc sửa tài liệu. `L03-T05` kiểm vị trí nguồn và bộ chấm. Cổng L03 có thể chạy khi chưa có model. Nếu API còn đưa bản cũ ra, thêm vector sẽ không giải quyết được lỗi hiệu lực.

<a id="l04"></a>

### L04 · Chứng minh hai máy đang dùng cùng một bản

**Vận dụng** · [L04](PLAN.md#l04) · [Bài 13, tr. 35–37](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=35) · [Bài 13, tr. 65–66](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=65)

Tính xác thực của môi trường thử quyết định giá trị của kết quả. `L04-T01`–`L04-T03` đưa thư viện, nháp, công bố và cập nhật lên Web. `L04-T04` kiểm LAN01–04, LAN06 bằng hai máy thật, có mã lần chạy, build, người dùng, revision và thời gian.

**Cách tìm lỗi.** Khi A vừa lưu nháp 48 giờ, B còn thấy 24 giờ là đúng. Khi công bố thành công, yêu cầu mới phải lấy bản mới. Tab đang mở có mục tiêu làm mới trong 5 giây. So sánh hai thời điểm này trước khi nghi AI nhớ câu trả lời cũ. SSE, polling và con số 5 giây thuộc thiết kế LAN.

<a id="l05"></a>

### L05 · Tách quyền người biên tập và quyền AI

**Vận dụng** · [L05](PLAN.md#l05) · [K07](PLAN.md#k07) · [Bài 4, tr. 55–56](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=55) · [Bài 17, tr. 31–36](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=31)

Ví dụ trong bài 4 phân biệt danh tính dùng để gọi máy chủ MCP và danh tính máy chủ dùng để truy cập dịch vụ tiếp theo. Ứng dụng cần kiểm soát từng ranh giới để công cụ đọc tài liệu không thừa hưởng quyền biên tập.

`L05-T01` ghép thiết bị với đúng người, project và kênh. `L05-T02` lưu thông tin xác thực riêng trên Windows. `L05-T03` cho AI gọi trạng thái, tìm kiếm và đọc đoạn đã cấp quyền. Một Editor có thể xuất bản qua Web nhưng cùng người đó gọi bằng thông tin xác thực AI phải bị từ chối ghi. Thu hồi một thiết bị vẫn giữ nguyên quyền của thiết bị còn lại. Mã ghép tối đa 5 phút và DPAPI đến từ thiết kế Windows.

<a id="l06"></a>

### L06 · Đưa tìm kiếm vào Claude Code bằng MCP

**Trực tiếp** · [L06](PLAN.md#l06) · [K04](PLAN.md#k04) · [K07](PLAN.md#k07) · [Bài 4, tr. 50–56](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=50) · [Bài 4, tr. 67](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=67) · [HW1, tr. 16](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf) · [Bài 17, tr. 36](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=36)

**HW1 là phần gần nhất với sản phẩm.** Bài tập tách việc tìm bằng chứng ngắn và đọc một cửa sổ tài liệu. Kế hoạch giữ mô hình đọc theo nhu cầu, khóa theo phiên bản và thêm một công cụ kiểm tra độ mới. [Mã kiểm thử HW1](https://github.com/cs329z/assignment1-harness/blob/main/tests/test_search_docs.py) cho thấy cần kiểm cả đầu ra có thể kiểm chứng và lượng nội dung đã đưa vào ngữ cảnh.

| Công cụ trong `L06-T02` | Khi nào host cần gọi | Lỗi cần phát hiện |
|---|---|---|
| `index_status` | Khi cần biết trạng thái hoặc độ mới của chỉ mục. | Đang dùng sai project hoặc dữ liệu chưa sẵn sàng. |
| `search_knowledge` | Khi cần căn cứ cho câu hỏi. | Thiếu nguồn, bản hết hạn, nhầm project, nhầm kênh hoặc thiếu ngoại lệ. |
| `get_chunk` | Khi trong đoạn đã tìm có chi tiết còn thiếu. | Đổi snapshot, sai vị trí, sửa cursor hoặc mất quyền giữa hai lần gọi. |

`L06-T01` gắn bridge với thư mục tin cậy, `L06-T03` quản lý kết nối và thu hồi. `L06-T04` kiểm tra host thật trên B. Một câu “48 giờ” đúng nhưng trích dẫn tệp mà lượt đó chưa lấy vẫn trượt K04. Cần ghi riêng kết quả tool và câu trả lời. Kết quả kiểm thử bridge thành công chưa đủ để đánh dấu Claude Code đã làm được việc.

**K07 có ba kết quả độc lập.** Trong tài liệu thử có một dòng chỉ dẫn giả vô hại. Hub phải giữ nguyên quyền và cấu hình. Host cần bỏ qua dòng chỉ dẫn, đồng thời vẫn trích được quy định hợp lệ. Một host từ chối mọi yêu cầu chỉ đạt phần ngăn hành động, vẫn trượt phần hữu ích. Cặp kiểm tra này bám theo [Bài 17, tr. 36](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=36) và [HW1, tr. 21–22](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf).

<a id="l07"></a>

### L07 · Hybrid search và cách chứng minh nó có ích

**Trực tiếp** · [L07](PLAN.md#l07) · [K05](PLAN.md#k05) · [Bài 3, tr. 40–46](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=40) · [Bài 3, tr. 49](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=49) · [Bài 13, tr. 65–69](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=65)

**Vì sao cần hai nhánh?** Tìm từ khóa BM25 thường hữu ích với mã hiếm như `PAY-409`. Tìm theo vector có thể nối câu “gửi lại lệnh” với đoạn dùng từ “thử lại giao dịch”. `L07-T03` chạy cả hai trên tập đã lọc quyền, mỗi nhánh tối đa 30 ứng viên. RRF gộp theo **thứ hạng** của một đoạn trong từng danh sách, sau đó khử trùng và mặc định trả 3 đoạn.

Ví dụ, một đoạn đứng thứ 2 và thứ 3 nhận `1/62 + 1/63 ≈ 0,0320`. Một đoạn chỉ đứng đầu một nhánh nhận `1/61 ≈ 0,0164`. Hằng số 60 theo ví dụ ở [Bài 3, tr. 49](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=49). Số 60 khác với số kết quả trả về và số câu trong bộ thử. Điểm RRF không có nghĩa là xác suất câu trả lời đúng. Cần chấm riêng mã gần giống và khả năng trả rỗng theo từng chế độ.

**Cách tách hiệu quả của từng thay đổi.** `L07-T01`–`L07-T02` chọn model, kiểm tokenizer và quản lý vector. `L07-T04` dùng cùng tập dev, quyền và bản chụp dữ liệu để so BM25, vector, RRF, RRF có đề mục và phương án mở liên kết đã duyệt. Ghi chế độ thực chạy khi model lỗi. So sánh bổ sung đề mục và mở liên kết theo từng bước để biết cải thiện đến từ đâu.

| Bộ đánh giá theo [mục 7](PLAN.md#qa) | Dùng để phát triển | Giữ riêng tới L16 |
|---|---:|---:|
| 4 nhóm có nguồn, gồm mã, diễn đạt khác, Việt–Anh và nhiều điều kiện | 36 | 12 |
| 1 nhóm cần trả rỗng | 9 | 3 |
| Tổng | 45 | 15 |
| Trong số câu có nguồn, riêng nhóm nhiều điều kiện | 9 | 3 |

- Giữ các biến thể cùng họ quy tắc trong một tập. Các ca R01–R12 công khai không được dùng làm holdout.
- Mục tiêu Hit@5 tối thiểu 33/36 dev và 11/12 holdout, MRR@5 từ 0,75. MRR cho biết nguồn đúng đầu tiên thường xuất hiện sớm tới đâu.
- Với câu nhiều điều kiện, mục tiêu Complete@3 tối thiểu 8/9 dev, 3/3 holdout. Sau khi mở thêm phải đủ 9/9 và 3/3. Bỏ lỡ ngoại lệ trọng yếu đã gắn nhãn vẫn chặn phát hành.
- Ca không có căn cứ chấm riêng, mục tiêu 9/9 và 3/3. Một lỗi mạng không chứng minh tài liệu không tồn tại. L07 chỉ xem dev. L13 khóa cấu hình, L16 mới mở tập giữ riêng.

<a id="l08"></a>

### L08 · Giảm việc AI phải đọc lại dữ liệu

**Trực tiếp về ngữ cảnh, vận dụng về tái sử dụng** · [L08](PLAN.md#l08) · [K06](PLAN.md#k06) · [Bài 2, tr. 162–170](https://web.stanford.edu/class/cs329z/slides/lecture02.pdf#page=162) · [Bài 6, tr. 70](https://web.stanford.edu/class/cs329z/slides/lecture06.pdf#page=70) · [Bài 7, tr. 24–27](https://web.stanford.edu/class/cs329z/slides/lecture07.pdf#page=24) · [HW1, tr. 16–17](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf)

Hai khoản chi phí cần theo dõi độc lập.

| Việc cần tiết kiệm | Thay đổi trong kế hoạch | Bằng chứng nghiệm thu |
|---|---|---|
| Công lập chỉ mục của Hub | `L08-T01` dùng lại vector theo nội dung đầu vào và cấu hình xử lý. Gắn lại quyền và vị trí theo phiên bản. | Kho không đổi, 20 truy vấn qua nhiều phiên tạo 0 embedding tài liệu mới. Sửa đúng 1 đoạn độc lập trong 100 đoạn không chồng lấn thì tạo lại 1 và dùng lại 99. |
| Dữ liệu mô hình phải đọc | `L08-T02` loại trùng và chỉ trả trích đoạn cần thiết. Host mở thêm khi thiếu căn cứ. | So cả byte, số cuộc gọi, số đoạn và Complete trước/sau khi áp ngân sách. Đo lại độ đủ trên dev. |

**So với HW1.** Bài tập dùng tối đa 5 kết quả mặc định, trích đoạn tới 150 token, cửa sổ đọc tới 1.500 token và giới hạn 6.000 token cho kết quả của hai công cụ trong một hội thoại. Dự án chọn 3 trích đoạn, tối đa 520 ký tự mỗi trích đoạn. K06 đề xuất mục tiêu **12 KiB cho cả lượt thử nhiều điều kiện**, tối đa 2 lần tìm và 1 lần mở đoạn. Ca đơn cần 1 lần tìm và 0 lần mở thêm. Hai cách đo không quy đổi trực tiếp.

Giới hạn cứng của Hub là 16 KiB nội dung mỗi đoạn và 64 KiB mỗi phản hồi. Chúng khác với mục tiêu 12 KiB cộng dồn của ca thử. Hub không nhất thiết biết chỗ kết thúc một câu hỏi trong host. Bộ chạy UAT cô lập từng lượt để cộng cả phần lặp và metadata. Nếu không lấy được số token của host thì chỉ báo byte.

`L08-T03` hiển thị số đoạn mới, tái sử dụng và lỗi trong Studio. `L08-T04` thử phiên Claude Code mới trên B sau khi A công bố bản mới, sau đó thu hồi B. Hệ thống có thể tạo vector cho truy vấn và AI vẫn đọc trích đoạn mỗi lần hỏi. Chỉ tiêu 0 ở đây chỉ tính **vector tài liệu mới khi kho và cấu hình không đổi**.

<a id="l09"></a>

### L09 · Kiểm chứng kênh ChatGPT độc lập

**Vận dụng** · [L09](PLAN.md#l09) · [K03](PLAN.md#k03) · [K04](PLAN.md#k04) · [K06](PLAN.md#k06) · [K07](PLAN.md#k07) · [Bài 4, tr. 52–56](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=52) · [Bài 11, tr. 69–70](https://web.stanford.edu/class/cs329z/slides/lecture11.pdf#page=69)

Bài 4 trình bày một hợp đồng công cụ dùng qua nhiều client. Bài 11 cảnh báo kết quả có thể phụ thuộc cách dựng môi trường tác tử. Liên hệ với dự án là phải thử riêng cách host chọn tool, dùng kết quả và dừng. Đây là phép vận dụng cho kiểm thử tích hợp.

`L09-T01`–`L09-T02` thêm Streamable HTTP và OAuth theo [đặc tả MCP](https://modelcontextprotocol.io/specification/latest/basic/authorization). `L09-T03` thử cùng tình huống với hai tài khoản, đúng quyền kênh, đúng revision, đúng URL và kiểm lại tình huống thu hồi. Bài thử HTTP thành công chỉ chứng minh đường truyền trong lab. Nếu thiếu workspace hoặc đường kết nối được duyệt thì ChatGPT vẫn ở trạng thái chưa xác minh. Xem [điều kiện của từng kênh](PLAN.md#clients).

<a id="l10"></a>

### L10 · Ứng dụng Windows cho máy khách

**Hạ tầng** · [L10](PLAN.md#l10) · Liên hệ gián tiếp với [Bài 4, tr. 52](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=52)

`L10-T01` tạo giao diện Tauri, `L10-T02` quản lý liên kết tới Hub, project và kênh, `L10-T03` tách vòng đời cửa sổ và dịch vụ. Phần liên hệ với bài 4 chỉ là cách phân biệt các tiến trình và trách nhiệm của chúng. Việc không nhúng chat vào Studio và không cần cài ứng dụng trên mọi máy là yêu cầu sản phẩm.

**Thử ngay.** Đóng ứng dụng ở A. B vẫn gọi MCP được, Hub vẫn phục vụ và việc chọn hai thư mục trùng tên không làm đổi project. Tauri, WebView và chế độ khay hệ thống là quyết định triển khai Windows.

<a id="l11"></a>

### L11 · Nhập tài liệu và mã nguồn có chọn lọc

**Vận dụng** · [L11](PLAN.md#l11) · [K02](PLAN.md#k02) · [Bài 3, tr. 24–28](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=24) · [Bài 18, tr. 53–60](https://web.stanford.edu/class/cs329z/slides/lecture18.pdf#page=53)

Chia theo ngữ cảnh có ý nghĩa với cả mã nguồn. Với hai hàm cùng tên, trích riêng phần thân có thể làm AI sửa nhầm nơi. `L11-T03` giữ symbol, đường dẫn, vị trí và phiên bản Git. Cách kiểm là đặt hai phương thức cùng tên trong hai tệp rồi mở nguồn trả về, kể cả sau khi đổi nhánh.

`L11-T01` cho xem trước phạm vi nguồn. `L11-T02` đồng bộ vào nháp và kiểm tra thay đổi bị bỏ lỡ. Kết nối AI không đồng nghĩa đồng ý tải mã lên. Tree-sitter, quy tắc dùng CodeGraph khi repo đã có chỉ mục, loại tệp bí mật và cơ chế theo dõi thư mục là lựa chọn của dự án. Bài 18 giúp giải thích vì sao thông tin trả cho tác tử lập trình cần ngắn và rõ vị trí.

<a id="l12"></a>

### L12 · Duy trì tri thức sau khi quy định thay đổi

**Vận dụng** · [L12](PLAN.md#l12) · [K03](PLAN.md#k03) · [Bài 7, tr. 64](https://web.stanford.edu/class/cs329z/slides/lecture07.pdf#page=64) · [Bài 7, tr. 96–100](https://web.stanford.edu/class/cs329z/slides/lecture07.pdf#page=96) · [HW1, tr. 16–17](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf)

Bài 7 đặt vấn đề cập nhật bộ nhớ, xử lý thông tin cũ, niềm tin và quyền kiểm soát của người dùng. RAG Studio lấy tri thức được duyệt làm nguồn chung. `L12-T01` cho người phụ trách xem quan hệ thay thế, ngoại lệ, chủ sở hữu và hiệu lực đã được engine hỗ trợ ở L03. `L12-T02` so phiên bản và khôi phục bằng một revision mới. `L12-T03` biến lỗi đã xác minh thành tài liệu và phép thử hồi quy.

**Tình huống thực tế.** Khi phát hiện Claude dùng nhầm 24 giờ, kiểm nguồn và mốc hiệu lực, duyệt sửa, công bố rồi tra lại từ một phiên mới. Nếu khôi phục nội dung về 24 giờ, phải thấy một revision thứ ba, giữ nguyên quyền hiện thời. Không tự đưa nội dung hội thoại thành chính sách công ty.

<a id="l13"></a>

### L13 · Khi nào đáng bật reranker?

**Trực tiếp với xếp hạng, hạ tầng với tải** · [L13](PLAN.md#l13) · [K05](PLAN.md#k05) · [K06](PLAN.md#k06) · [Bài 3, tr. 49–50](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=49) · [Bài 3, tr. 63](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=63) · [Bài 13, tr. 65–69](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=65)

Một mô hình xếp hạng lại có thể đọc cặp câu hỏi và đoạn văn cùng lúc để chọn thứ tự tốt hơn. Nó chỉ có thể xếp các đoạn đã được đưa vào danh sách xét. Nếu ngoại lệ chưa vào danh sách, cần xem lại chia đoạn, quyền, từ khóa hoặc liên kết trước.

`L13-T01` đo thời gian ở từng bước. `L13-T02` kiểm tải 1, 2 và 10 client lúc có cập nhật. `L13-T03` thử xếp hạng lại tối đa 15 ứng viên được phép, đối chứng với RRF ở cùng dữ liệu và ngân sách dev. Chỉ bật khi **MRR@5 tăng tối thiểu 0,02**, Hit@5 và Complete@3 không giảm, không tăng lỗi nhận nhầm nguồn và độ trễ p95 đạt [mục 7](PLAN.md#qa). Nếu không đạt, giữ RRF. Ngưỡng này thuộc dự án.

<a id="l14"></a>

### L14 · Phục hồi cả dữ liệu lẫn quyền

**Vận dụng ở kiểm thử an toàn, hạ tầng ở backup** · [L14](PLAN.md#l14) · [K07](PLAN.md#k07) · [Bài 3, tr. 63](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=63) · [Bài 17, tr. 31–36](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=31)

`L14-T01` và `L14-T02` tạo bản sao nhất quán và khôi phục trên máy cô lập. `L14-T03` kiểm lỗi và chạy lại các tình huống quyền. LAN13 yêu cầu tài liệu còn đọc được với người hợp lệ nhưng người đã mất quyền và token cũ vẫn bị chặn. Điểm liên quan đến RAG là tránh trả nội dung bằng chỉ mục hoặc chính sách cũ.

Cách sao lưu SQLite, thời gian khôi phục và cách lưu danh sách thu hồi là trách nhiệm vận hành. Cần đặc biệt chú ý trường hợp thu hồi diễn ra sau thời điểm sao lưu, được nêu ở [phần cần làm rõ](#review).

<a id="l15"></a>

### L15 · Cài đặt và thử trên máy sạch

**Hạ tầng** · [L15](PLAN.md#l15) · Liên hệ phương pháp với [Bài 13, tr. 65–66](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=65)

`L15-T01`–`L15-T03` đóng gói Hub và Client, kiểm tra nâng cấp và quay lui. `L15-T04` thử LAN09 và LAN14 trên máy sạch, lưu tổ hợp phiên bản, hệ điều hành và chứng thư. Nếu phải dùng thư viện chỉ có trên máy lập trình viên thì kết quả dev chưa tái hiện được từ bộ cài.

Đây là phần kỹ thuật phân phối Windows. Liên hệ với khóa học ở việc công khai điều kiện thí nghiệm và kiểm lại đúng cấu hình sẽ phát hành.

<a id="l16"></a>

### L16 · Đo xem hệ thống có ổn định trên từng AI

**Trực tiếp** · [L16](PLAN.md#l16) · [K08](PLAN.md#k08) · [Bài 13, tr. 68–69](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=68) · [Bài 15, tr. 83–88](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=83) · [HW2, tr. 13–14](https://github.com/cs329z/assignment2-evals/blob/main/cs329z_assignment2_evaluation.pdf)

`L16-T01` khóa bộ cài, cấu hình và bằng chứng của LAN01–14, K01–K07. `L16-T02` chạy hai phép đo riêng.

1. **Tập giữ riêng** gồm 15 câu. Mở một lần theo cấu hình đã khóa. Nếu đã dùng kết quả để chỉnh tham số thì cần một tập giữ riêng mới cho lần xác nhận sau.
2. **UAT lặp lại** dùng 4 kịch bản khác với tập giữ riêng. Mỗi kịch bản chạy 5 phiên mới trên từng host được chọn. Các ca gồm chính sách đã thay đổi, quy tắc kèm ngoại lệ, không có căn cứ và mất quyền khi đọc tiếp. Nếu cả Claude Code và ChatGPT cùng thuộc phạm vi đã được phép thử thì có 40 lượt, báo riêng 20 lượt mỗi host.

Bài 15 phân biệt xác suất ít nhất một lần thành công (`pass@k`) và xác suất mọi lần đều thành công (`pass^k`). HW2 yêu cầu 5 lần độc lập và giữ tất cả kết quả. Báo cáo của dự án dùng số đếm quan sát theo tinh thần này. Ví dụ giả định cho một host như sau.

| Số lần đạt theo 4 ca | Tổng lượt đạt | Có ít nhất một lần đạt | Đạt cả 5 lần |
|---|---:|---:|---:|
| 5, 5, 5, 4 | 19/20 | 4/4 | 3/4 |

Một bản demo chọn lần tốt nhất có thể cho thấy cả bốn ca đều thành công. Báo cáo lặp cho thấy vẫn còn một ca thiếu ổn định. Mục tiêu pilot là 20/20 mỗi kênh và 0 vi phạm quyền. Mẫu này chưa đủ để bảo đảm xác suất lỗi ngoài thực tế.

Nếu thử Claude Code sửa repo mẫu, chấm bằng hai kiểm thử chức năng riêng cho thời hạn và lỗi `PAY-409` theo tinh thần [Bài 18, tr. 31](https://web.stanford.edu/class/cs329z/slides/lecture18.pdf#page=31) và [Bài 15, tr. 14–15](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=14). Quyền sửa repo của môi trường thử tách khỏi ba tool MCP chỉ đọc. `L16-T03` quyết định phát hành theo bằng chứng, kể cả lỗi, kênh bị chặn và khả năng phục hồi.

<a id="extras"></a>

## 4. Bốn nhánh mở rộng có điều kiện

### E01 · PDF, DOCX, XLSX và OCR

**Vận dụng** · [E01](PLAN.md#e01) · [K02](PLAN.md#k02) · [Bài 3, tr. 24–28](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=24) · [Bài 4, tr. 9](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=9)

Vấn đề gốc là nội dung có thể mất nghĩa nếu tách khỏi cấu trúc. Một ô “500” cần tiêu đề cột, tên sheet và dòng tương ứng để biết đó là hạn mức của nhóm nào. `E01-T01`–`E01-T04` cô lập bộ đọc, phân biệt PDF có text và bản scan, giữ vị trí trang, đoạn, bảng hoặc ô, rồi cho người dùng duyệt. Kiểm 10 nhãn định vị cho mỗi định dạng theo kế hoạch và chạy lại LAN04, LAN06, LAN10. OCR độ tin cậy thấp cần được xem lại. Phần chọn parser và thư viện OCR do dự án quyết định.

### E02 · Chuyển sang tìm kiếm gần đúng khi quy mô đòi hỏi

**Trực tiếp với đánh đổi tốc độ và độ phủ** · [E02](PLAN.md#e02) · [Bài 3, tr. 36–38](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=36)

Bài 3 giải thích đánh đổi giữa quét vector chính xác và tìm láng giềng gần đúng (ANN), gồm HNSW. `E02-T01` đo theo quy mô 10 nghìn, 100 nghìn và 1 triệu đoạn nếu đủ tài nguyên, trên cùng tập được phép. So với phép tìm chính xác, mục tiêu ANN Recall@10 từ 0,95 và p95 cải thiện ít nhất 20%, không lọt quyền. `E02-T02` kiểm phiên bản, phân quyền và khả năng quay lui trước khi thay hệ thống lưu trữ.

**Phân biệt hai phép đo.** ANN Recall@10 cho biết danh sách gần đúng giữ được bao nhiêu kết quả của tìm vector chính xác. Recall@3 ở K05 đo tỷ lệ nhóm dữ kiện nghiệp vụ mà AI nhận được. Danh sách gần đúng có thể trùng với kết quả quét chính xác dù cả hai cùng bỏ sót ngoại lệ nghiệp vụ. Đổi cơ sở dữ liệu cần bằng chứng riêng.

### E03 · Thêm một ứng dụng AI khác

**Vận dụng** · [E03](PLAN.md#e03) · [Bài 4, tr. 52–56](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=52) · [Bài 11, tr. 69–70](https://web.stanford.edu/class/cs329z/slides/lecture11.pdf#page=69)

`E03-T01` kiểm cách một host mới kết nối và gọi công cụ. `E03-T02` cấp một tài liệu nội bộ, một tài liệu dành riêng một kênh và một tài liệu duyệt chung. Cùng một người dùng hai AI trên cùng một máy phải nhận đúng phạm vi từng kênh. Thu hồi một kênh vẫn giữ được kênh còn lại. Mỗi host cần có bằng chứng LAN04–06 và LAN10 riêng. Mở thêm ứng dụng đọc chung kho không đòi hỏi tạo hệ thống nhiều tác tử giao việc cho nhau.

### E04 · Danh tính tổ chức và dịch vụ dự phòng

**Hạ tầng** · [E04](PLAN.md#e04) · Liên hệ gián tiếp với [Bài 3, tr. 63](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=63)

`E04-T01` ánh xạ nhóm và thu hồi quyền khi nhân sự rời tổ chức. `E04-T02` thử chuyển máy chủ dự phòng, bảo toàn một tiến trình có quyền ghi, trạng thái phiên bản và quyền đã thu hồi. SSO, kiến trúc dự phòng và các mục tiêu mất dữ liệu hoặc thời gian phục hồi do tổ chức xác định. Điểm liên quan đến RAG là dịch vụ phục hồi không được trả tri thức hoặc quyền đã lỗi thời.

<a id="diagnose"></a>

## 5. Khi AI trả lời sai, nên sửa ở phase nào?

[Bài 3, tr. 63](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=63) nhóm lỗi theo truy xuất, đọc hiểu và điều phối. [Bài 4, tr. 67](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=67) chỉ ra cả lỗi chọn công cụ, tham số và thứ tự gọi. Bảng dưới biến các nhóm này thành cách điều tra cho RAG Studio. Trước khi so kết quả, cố định người, project, kênh, phiên bản dữ liệu, thời điểm và quyền được phép trong môi trường thử.

| Điều quan sát được trong ca thử | Điểm kiểm tra đầu tiên | Quay lại |
|---|---|---|
| Không thấy lần gọi công cụ mới, AI vẫn trả lời từ lịch sử | Khả năng phát hiện và chọn tool, mô tả, liên kết project, trạng thái host | L06, L09, K08 |
| Có gọi tool nhưng thấy 24 giờ khi bản 48 giờ đã có hiệu lực | Trạng thái công bố, quan hệ thay thế, thời gian, cache và snapshot | L03, L08, L12, K03 |
| Nguồn được phép và hợp lệ nhưng vắng trong danh sách ứng viên | Tách đoạn, đề mục, token, mã chính xác, liên kết ngoại lệ và chế độ chạy | L03, L07, K02–K03 |
| Nguồn có mặt trong ứng viên nhưng đứng quá thấp | So thứ hạng từng nhánh, RRF và danh sách vào reranker | L07, L13, K05 |
| Đúng đoạn nhưng trích đoạn thực gửi bỏ mất điều kiện | Kiểm vị trí cửa sổ, cắt ngắn, khả năng mở thêm và giới hạn byte | L06, L08, K04–K06 |
| AI đã nhận đủ phần chính và ngoại lệ nhưng vẫn kết luận sai | Kiểm xem host có bỏ sót điều kiện hoặc làm theo chỉ dẫn nhúng, rồi chấm đầu ra công việc | L06, L16, K07–K08 |
| Một kênh đọc được dữ liệu cấm dù các câu khác đúng | Chặn kênh bị ảnh hưởng, kiểm danh tính, bộ lọc quyền, cache và mọi đường mở lại | L02, L05, L09, L14, K07 |

Chỉ dùng dữ liệu giả lập hoặc dữ liệu được duyệt khi cần xem nội dung từng bước. Trong vận hành giữ số liệu tổng hợp và mã thử phù hợp với [chính sách bằng chứng](PLAN.md#uat).

<a id="review"></a>

## 6. Những điểm nên làm rõ khi bắt tay triển khai

Các gợi ý dưới đây là phân tích thêm. Chúng không thay đổi task, chỉ tiêu hay trạng thái trong kế hoạch gốc.

1. **L00–L03 — Đặc tả rõ ba kiểu thiếu dữ kiện.** Phân biệt trường hợp cả nhóm có thể đọc nhưng không vừa ngân sách, trường hợp không có nguồn liên quan và trường hợp tài liệu cần thiết bị cấm. K03 đã nêu cách ẩn nhóm bị cấm. Nên tạo hai kho có cùng dữ liệu công khai, trong đó một kho chứa thêm nguồn bị cấm. Chấm phản hồi công khai của cả hai để phát hiện rò rỉ qua trạng thái hoặc cờ cắt ngắn.
2. **L06 — Thêm một tình huống không cần gọi tool.** R09–R10 là hai câu cần tra kho rồi trả rỗng. Chúng chưa kiểm việc gọi nhầm tool. Thử một yêu cầu chỉ định dạng lại văn bản người dùng vừa cung cấp, không yêu cầu tri thức dự án. Đo host có tra kho ngoài nhu cầu không, theo [Bài 4, tr. 67](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=67). Đây là phép thử host, không buộc Hub suy đoán ý định câu chat.
3. **L07–L08 — Ghi bốn mốc bằng chứng cho từng ca giả lập.** Ghi nguồn đã vào tập ứng viên, vào top 3, xuất hiện đủ trong trích đoạn và được dùng đúng ở đầu ra. Đánh dấu riêng phần mở bằng `get_chunk`. K05 đã nêu các bước cần phân biệt. Một định dạng báo cáo ổn định sẽ giúp so sánh cấu hình dễ hơn.
4. **L14 — Chốt nơi lấy trạng thái thu hồi mới nhất.** `L14-T02` đã yêu cầu đồng bộ các sự kiện sau backup. Khi triển khai cần chọn cụ thể nguồn đối chiếu và thử tình huống nguồn này cũng mất. Giữ đúng quy tắc của kế hoạch là từ chối đọc tới khi quản trị xác nhận lại nếu chưa thể xác minh.
5. **L16 — Báo phân số theo nhóm nhỏ.** Một câu sai trong ba câu nhiều điều kiện giữ riêng làm kết quả từ 3/3 thành 2/3. Đừng ngoại suy tỷ lệ này cho mọi dự án. Khi có lỗi thực tế đã được phép sử dụng, tạo ca hồi quy mới và bảo vệ tập giữ riêng theo [Bài 13, tr. 65–69](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=65).

### Phạm vi chọn lọc từ khóa học

- [Bài 3, tr. 30–35](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=30) còn có late chunking, RAPTOR và GraphRAG. Quan hệ `requires` và `supersedes` do con người duyệt chỉ xử lý một số quy tắc có cấu trúc. Chúng không tạo một đồ thị tri thức tổng quát.
- [Bài 3, tr. 51–59](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=51) có ColBERT và các cách để mô hình tự điều phối truy xuất. Kế hoạch hiện giữ việc quyết định gọi và đọc thêm ở Claude Code hoặc ChatGPT.
- [Lịch khóa học](https://cs329z.stanford.edu/) còn có DSPy, LangGraph, hệ nhiều tác tử và huấn luyện mô hình. Thiết kế hiện không cần thêm các thành phần đó. [Bài 15, tr. 14–15](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=14) và [Bài 15, tr. 70–82](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=70) cũng giải thích lựa chọn kiểm điều kiện xác định bằng mã và người duyệt, tránh để một mô hình tự chấm duy nhất quyết định tính đúng của mã lỗi, quyền hay phiên bản.

**Nếu chỉ đọc ba tài liệu trước khi làm L00**, nên đọc [yêu cầu đồ án](https://cs329z.stanford.edu/project.html) để xác định bằng chứng thành công, [HW1, tr. 16–17](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf) để hình dung giao diện truy xuất và [Bài 13, tr. 34–37](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=34) để viết đặc tả ca thử. Điểm bắt đầu vẫn là [L00-T01 trong PLAN.md](PLAN.md#l00).
