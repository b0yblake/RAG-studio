# RAG Studio LAN · Kế hoạch xây dựng từ đầu trên Windows bằng Rust

**Mục tiêu** — Mỗi dự án có một kho kiến thức dùng chung. Máy chủ Windows lưu bản chuẩn, lập chỉ mục và trả đúng phần tài liệu được phép. Người dùng hỏi và nhận câu trả lời trong Claude Code hoặc ChatGPT. RAG Studio chỉ quản lý tài liệu, phân quyền và cung cấp nguồn. Không xây khung chat hoặc chạy LLM sinh câu trả lời trong ứng dụng.

**Phép thử quan trọng nhất** — Trên máy A, người biên tập đổi thời hạn từ **24 giờ** thành **48 giờ** và công bố. Trên máy B, người dùng mở một phiên Claude Code mới, hỏi về thời hạn và yêu cầu tra kho. Công cụ phải lấy đúng đoạn 48 giờ, phiên bản, vị trí và ngoại lệ liên quan. B không cần sao chép tài liệu hay lập chỉ mục lại. Khi thu hồi quyền, lượt truy xuất tiếp theo phải bị chặn.

**Bắt đầu ở L00-T01** trong repo mới. Phiên đầu chỉ chuẩn bị môi trường và ca thử. Mốc L04 xác minh hai máy dùng chung dữ liệu. Mốc L06 chứng minh Claude Code đọc được nguồn qua MCP. Mốc L08 chốt MVP có tìm kiếm kết hợp và tái sử dụng chỉ mục. ChatGPT và Tauri được triển khai lần lượt ở L09 và L10.

[Phiên đầu](#start) · [Lộ trình](#roadmap) · [L00](#l00) · [Kiến trúc](#arch) · [MCP](#api) · [Kiểm thử LAN](#uat) · [Chất lượng](#quality) · [12 ca khởi đầu](#seed)

Đây là bản thiết kế. Các lệnh chạy script, API, ví dụ cấu hình và test mô tả những gì sẽ được tạo trong từng phase. AI vẫn phải đọc các đoạn được trả về. Chỉ mục dùng lại qua nhiều phiên giúp tránh nạp cả kho mỗi lần hỏi.
<a id="start"></a>
## 1. Bắt đầu trong repo mới

Đặt `PLAN.md` và `CLAUDE.md` ở gốc thư mục phát triển RAG Studio. Sổ tiến độ nằm ở `docs/implementation/STATUS.md`. Nếu chỉ có `PLAN.md`, dùng hướng dẫn khởi tạo bên dưới. Không cần đặt các file này vào từng dự án có tài liệu sẽ được nhập.

### Prompt đầu tiên cho Claude Code

```text
Đây là dự án mới. Đọc mục 1 và 2 của PLAN.md, hướng dẫn AGENTS.md và CLAUDE.md nếu có.
Đọc docs/implementation/STATUS.md nếu đã có. Nếu thiếu file điều phối, khởi tạo theo mục 1.
Chỉ triển khai L00, bắt đầu từ L00-T01. Đọc cả K01 và 12 ca mẫu cuối PLAN.md.
Lưu kết quả thật vào STATUS.md sau từng task. Dừng ở cổng L00, chưa triển khai lên LAN thật.
```

### Các phiên tiếp theo

```text
Đọc CLAUDE.md và phần Bắt đầu lần sau trong docs/implementation/STATUS.md.
Đối chiếu tiến độ với file và bằng chứng. Tiếp tục một phase chưa hoàn thành theo PLAN.md.
Nếu đang dở một task, xử lý phần còn thiếu trước. Cập nhật STATUS.md sau từng task.
Dừng ở cổng của phase này và ghi rõ bước đầu tiên cho phiên tiếp theo.
```

Mỗi lần chỉ đọc phần cần triển khai và các tiêu chí K tương ứng. Khi số dòng thay đổi, tìm theo ID task và tiêu đề. Prompt kiểm tra ở mục 4 dùng sau khi đã có Hub và kết nối AI.

### Nếu chỉ có PLAN.md

Claude Code thực hiện các bước này ở L00-T01. Với bộ ba file đã đủ, chỉ kiểm tra nội dung và bắt đầu công việc. Giữ nguyên mọi ghi chép đã có khi mở lại phiên.

1. Nếu thiếu `CLAUDE.md`, tạo hướng dẫn ngắn ở gốc repo. Viết bằng tiếng Việt, đặt thứ tự đọc là `STATUS.md` → phase đang mở trong `PLAN.md` → tiêu chí K. Ghi rõ một phase mỗi phiên, chỉ đánh dấu xong khi có bằng chứng. Duy trì ba tool đọc, chỉ mục tập trung và giới hạn chia sẻ theo kênh. Không tự mở mạng hoặc gửi dữ liệu ra ngoài.
2. Nếu thiếu `docs/implementation/STATUS.md`, tạo sổ từ các tiêu đề task và cổng trong file này. Đặt 61 task L00–L16 là `TODO`, 10 task E01–E04 là `DEFERRED`. Ghi 14 ca LAN và 8 tiêu chí K ở trạng thái `NOT_RUN`. Tạo mục “Bắt đầu lần sau” gồm phase, task, môi trường, kiểm tra, vướng mắc, bằng chứng và bước kế tiếp.
3. Trước khi sửa mã, đọc hướng dẫn repo. Nếu root có `.codegraph/`, dùng CodeGraph trước khi tìm hoặc đọc mã. Nếu không có, bỏ qua. Kiểm tra trạng thái Git nếu có. Không ghi đè thay đổi của người dùng. Không lưu token hay tài liệu nội bộ vào sổ.
4. Đặt đúng một task `DOING`. Sau khi kiểm tra, cập nhật `DONE` hoặc `BLOCKED` kèm lý do. Một cổng chỉ `PASS` khi đáp ứng mục 5.2 và tiêu chí tương ứng tại mục 10. Trước khi kết thúc phiên, ghi bàn giao theo mục 9.

### Phiên đầu cần để lại gì?

- `docs/adr/0001-lan.md` ghi mô hình máy H/A/B, giới hạn chia sẻ dữ liệu, giả định và điều kiện cần kiểm tra sau.
- `scripts/doctor.ps1` kiểm tra môi trường phát triển. Có bằng chứng biên dịch và chạy Rust tối thiểu trên Windows hoặc lỗi cụ thể cần xử lý.
- `docs/quality/eval-spec.md` nêu 12 ca khởi đầu, đáp án và nguồn mong đợi. Dùng dữ liệu giả tại mục 11.
- `docs/implementation/STATUS.md` ghi kết quả của L00, K01 và bước tiếp theo. Nếu cổng đạt thì phiên sau bắt đầu từ L01-T01.

<a id="roadmap"></a>
## 2. Lộ trình và mục lục triển khai

**17 phase chính với 61 task**. Bốn nhánh mở rộng có 10 task riêng. Ước lượng ban đầu là 60 ngày công cho một lập trình viên quen Rust và Web có sẵn lab, chưa tính thời gian cấp quyền và chuẩn bị phần cứng. Điều chỉnh sau L00. Mốc MVP LAN dự kiến ở L08. Các tính năng mở rộng chỉ thực hiện khi được chọn.

| Mốc | Kết quả phải thấy trên máy khác | Tới phase | Ngày công lũy kế |
|---|---|---|---:|
| M1 | Hai máy xem, sửa và xuất bản qua trình duyệt với phân quyền. | L04 | 17 |
| M2 | Claude Code trên máy B dùng MCP stdio để lấy bản vừa công bố. AI nội bộ cũng có thể dùng REST chỉ đọc. | L06 | 23 |
| M3 · MVP LAN | H tái dùng chỉ mục. B mở phiên Claude Code mới, lấy đúng nguồn trong ngân sách. Đo riêng khi ngắt WAN. | L08 | 32 |
| M4 | MCP HTTP, kiểm thử ChatGPT theo quyền, Tauri client, đồng bộ có duyệt và đo nhiều người. | L13 | 50 |
| M5 · Phát hành nội bộ | Bộ cài, restore và pilot thực tế đạt cổng nghiệm thu. | L16 | 60 |

| Phase | Đầu việc | Phụ thuộc | Số task | Ngày công | Dòng trong file |
|---|---|---|---:|---:|---|
| [L00](#l00) | Khởi tạo dự án và chuẩn bị môi trường Windows | Bắt đầu | 3 | 2 | 328–367 |
| [L01](#l01) | Dựng Hub Rust và Web dùng chung | L00 | 5 | 2 | 371–420 |
| [L02](#l02) | HTTPS, người dùng và phân quyền | L01 | 4 | 4 | 424–465 |
| [L03](#l03) | Tài liệu có phiên bản và tìm kiếm BM25 | L02 | 5 | 6 | 469–516 |
| [L04](#l04) | Hai máy cùng đọc và sửa qua Web | L03 | 4 | 3 | 520–559 |
| [L05](#l05) | Cấp quyền đọc cho thiết bị AI | L04 | 3 | 2 | 563–598 |
| [L06](#l06) | Kết nối AI trên máy B qua MCP stdio | L05 | 4 | 4 | 602–644 |
| [L07](#l07) | Embedding và tìm kiếm hybrid tập trung | L06 | 4 | 4 | 648–690 |
| [L08](#l08) | Tái sử dụng chỉ mục và giới hạn ngữ cảnh AI | L07 | 4 | 5 | 694–735 |
| [L09](#l09) | MCP qua HTTPS và kết nối ChatGPT Web | L08 | 3 | 5 | 739–774 |
| [L10](#l10) | Ứng dụng Windows cho máy khách | L09 | 3 | 3 | 778–814 |
| [L11](#l11) | Đồng bộ tài liệu từ thư mục và nguồn code | L10 | 3 | 3 | 818–853 |
| [L12](#l12) | Quản trị tri thức, lịch sử và khôi phục phiên bản | L11 | 3 | 3 | 857–890 |
| [L13](#l13) | Chất lượng và tải nhiều máy | L12 | 3 | 4 | 894–927 |
| [L14](#l14) | Backup, phục hồi và kiểm tra quyền | L13 | 3 | 3 | 931–967 |
| [L15](#l15) | Đóng gói Hub và Client Windows | L14 | 4 | 4 | 971–1013 |
| [L16](#l16) | Nghiệm thu nhiều máy và pilot nội bộ | L15 | 3 | 3 | 1017–1051 |
| [E01](#e01) | PDF, DOCX, XLSX và OCR | L12 | 4 | 8 | 1097–1136 |
| [E02](#e02) | Tăng quy mô sau khi đo | L13, L14 | 2 | 8 | 1140–1167 |
| [E03](#e03) | Thêm ứng dụng AI chỉ đọc | L09, L12 | 2 | 4 | 1171–1198 |
| [E04](#e04) | SSO toàn tổ chức và tính sẵn sàng cao | L16 | 2 | 12 | 1202–1229 |

[Kiến trúc](#arch) · [Hợp đồng máy khách](#api) · [14 ca nghiệm thu](#uat) · [Backlog chính](#l00) · [Chỉ số](#qa) · [Mở rộng](#e01)

<a id="arch"></a>

## 3. Kiến trúc đích và ranh giới dữ liệu

```text
A/B · quản lý tri thức       B · chat trong Claude Code     ChatGPT Web (*)
Web hoặc Tauri                MCP stdio → rag-mcp.exe         MCP qua Tunnel
   │                          │                              │
   └──────────────────────────┼──────────────────────────────┘
                              │ HTTPS, phân quyền theo kênh
               https://rag.intra.example (tên minh họa)
                              │
         Windows Service · rag-hub.exe · Rust, Tokio, Axum
       ┌──────────────────────┼────────────────────────┐
 React cùng origin      REST / MCP gateway      Xác thực, ACL, audit
                              │
             Tài liệu phiên bản · Truy xuất · Hàng đợi
                  │                          │
         Ổ đĩa local trên Hub         Worker tại Hub
         SQLite + FTS5 + vectors      Parse, chia đoạn, ONNX embedding
         Blob bất biến, backups       Kiểm tra và công bố snapshot
```

(*) Đường ChatGPT minh họa luồng logic có điều kiện. Tác nhân trong LAN chủ động kết nối ra ngoài tới dịch vụ tunnel và chỉ chuyển tiếp MCP tới Hub. Không mở cổng Internet vào Hub. Chi tiết và điều kiện ở mục 4.5.

### 3.1 Vai trò từng máy

| Nơi chạy | Thành phần | Trách nhiệm |
|---|---|---|
| H, máy chủ có địa chỉ ổn định | `rag-hub.exe`, Windows Service tự chạy, React tĩnh, DB, worker, embedding | Quản lý bản chuẩn, xác thực, xét quyền, xuất bản, lập chỉ mục, truy xuất, cấp nguồn và audit. Hoạt động khi quản trị viên đăng xuất. |
| A/B, máy Windows trong LAN | Trình duyệt mở URL công ty | Đăng nhập, quản lý project, nhập, sửa, công bố theo quyền, lọc danh sách và mở tài liệu gốc. Không cần SDK, DB hay model. |
| Người dùng AI | Claude Code trong VS Code, ChatGPT trên web hoặc AI được phép | Người dùng hỏi ngay tại giao diện chat của AI. AI chọn truy vấn và tổng hợp câu trả lời từ trích đoạn. Chỉ cấp MCP hoặc REST đọc theo kênh. |
| Máy người dùng nâng cao | `rag-studio.exe`, Tauri 2 | Tiện ích quản lý kết nối, thư mục được phép, khay hệ thống và theo dõi file. Không phải điều kiện để dùng Web. |

Thử nghiệm nhỏ có thể để H kiêm A. Vẫn phải có B là một máy khác đi qua mạng. Môi trường nghiệm thu nên có H, A và B riêng. Máy H cần ổn định, không ngủ khi đang phục vụ. Hub đơn là điểm lỗi duy nhất. Khi mất kết nối, hiển thị mất kết nối và dừng truy vấn, không trả cache cũ như dữ liệu mới.

### 3.2 Quy tắc triển khai

- Một endpoint HTTPS nội bộ, ví dụ `https://rag.intra.example`. Địa chỉ này chỉ minh họa. Dùng DNS và chứng thư do tổ chức tin cậy, kiểm tra tên máy, chuỗi CA và hạn. Trong lab dùng CA thử nghiệm. Chỉ cho phép subnet/VPN do quản trị chỉ định. Không public Internet, không cấu hình port forwarding, không bỏ kiểm tra TLS.
- Mặc định dev chỉ bind loopback. Kích hoạt profile LAN sau khi có xác thực, chứng thư, địa chỉ và quy tắc tường lửa phù hợp. Cổng chuẩn 443 có thể do reverse proxy nội bộ giữ, Hub chỉ nghe loopback phía sau hoặc trực tiếp kết thúc TLS theo ADR. Không tin header danh tính từ client.
- Chỉ H mở file DB trên ổ cục bộ, ví dụ `%ProgramData%\RAGStudio\Hub\` với quyền tài khoản dịch vụ. SQLite WAL áp dụng cho tiến trình cùng host. Không để nhiều máy mở file SQLite qua SMB, OneDrive hoặc ổ mạng. Một writer qua hàng đợi và transaction ngắn cho pilot. [SQLite WAL](https://www.sqlite.org/wal.html).
- Gói đầu dùng một Hub cho một tổ chức với nhiều project. Mục tiêu thử nghiệm 10 người dùng đồng thời, chưa phải năng lực đã đo. UUID project phía Hub không phụ thuộc tên repo hay đường dẫn ở A/B. Mỗi máy có thể map thư mục khác nhau vào cùng project. Không chia sẻ mã nguồn chỉ vì repo đã được liên kết.
- Người có quyền sửa thực hiện trên Web hoặc Desktop với lịch sử phiên bản. AI chỉ đọc phần published hợp lệ. Không chuyển token Editor, không nhập cuộc trò chuyện vào kho. E03 chỉ mở rộng kênh đọc.

### 3.3 Quyền hiệu lực

| Tác vụ | Quản trị project | Editor | Reader | Phiên AI đã cấp quyền |
|---|---|---|---|---|
| Đọc, tìm tài liệu và mở nguồn published | Có | Có | Có | Chỉ các đoạn trong project, tài liệu và scope được cấp |
| Đọc bản nháp | Trong phạm vi quản trị | Nháp của mình hoặc được giao | Không | Không |
| Tạo, sửa nháp và công bố | Có | Trong phạm vi được giao | Không | Không |
| Thu hồi tài liệu, đổi quyền, quản lý thành viên | Có | Không | Không | Không |
| Cấu hình hệ thống, backup, TLS, embedding | Chỉ khi có quyền vận hành Hub riêng | Không | Không | Không |

Tách vai trò vận hành khỏi quyền đọc nghiệp vụ. Quyền thực là giao của tài khoản đang hoạt động, nhóm/project, ACL tài liệu, phạm vi client và chính sách kênh AI. Từ chối khi thiếu thông tin. Tài liệu hạn chế phải lọc ở cả BM25 và vector **trước top-k**, kiểm tra lại khi lấy đoạn, tải nguồn và ngay trước trả kết quả. Không cho phép đếm, gợi ý tiêu đề hay audit làm lộ project khác. [OWASP Authorization](https://cheatsheetseries.owasp.org/cheatsheets/Authorization_Cheat_Sheet.html).

**Phân loại dữ liệu** — `internal_only` là mặc định. Chỉ cấp cho người dùng nội bộ và phần mềm nội bộ được phê duyệt, không gửi sang mô hình cloud. Để cấp cho Claude Code dùng cloud hoặc ChatGPT, cần duyệt rõ từng kênh, project và tài liệu, ví dụ `allowed_channels = ["claude_cloud"]` chưa cấp cho ChatGPT. Áp cùng bộ lọc cho tiêu đề, metadata, URL, trích đoạn và toàn văn đoạn. Kênh do Hub gắn với credential, không tin prompt hoặc vị trí máy trạm. Thu hồi chặn truy xuất tiếp theo nhưng không xóa dữ liệu đã gửi. [Luồng dữ liệu Claude Code](https://code.claude.com/docs/en/data-usage) · [MCP riêng cho ChatGPT](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels).

### 3.4 Dữ liệu và vòng đời xuất bản

| Nhóm bảng / tài nguyên | Trường chính và bất biến |
|---|---|
| users, groups, memberships, grants | ID, role, project_id, document_id tùy chọn, policy_rev. Mọi thay đổi quyền tăng revision và thu hồi cache thích hợp. |
| sessions, bindings, tokens | User, thiết bị, kênh AI, project, scope, hạn, trạng thái. Chỉ lưu bằng chứng xác minh token phía server. Token không xuất hiện trong URL, log, Git hoặc markdown. |
| documents, revisions, drafts | Tenant/project, doc_id, revision_id, parent, tác giả, hash, trạng thái, ETag, thời gian, nguồn. Revision đã công bố bất biến. |
| blobs, jobs, outbox | Đối tượng bất biến, job_id, idempotency key, payload hash, attempt, trạng thái và lỗi đã lọc. Lưu draft và outbox nhất quán trước khi nhận xử lý. |
| snapshots, chunks, FTS, vectors | Mỗi hit có project, document, revision, snapshot, chunk, locator và fingerprint. Quy định có thể có rule_id, scope, thời hạn, supersedes và requires đã duyệt theo K03. Một yêu cầu chỉ đọc một snapshot hợp lệ. |
| audit | Người/thiết bị, hành động, project, ID đối tượng, revision, thời gian UTC, request_id, kết quả. Không ghi raw prompt, secret, đoạn nguồn hay vector. |

1. A đọc ETag hiện hành, tạo nháp từ revision gốc. Các lần lưu tiếp dùng ETag của nháp. Người đọc tiếp tục thấy bản published trong lúc có bản nháp.
2. Khi A chọn Publish, Hub xác minh quyền, ETag bản gốc và khóa chống ghi lặp, lưu job, trả `202` kèm job_id. “Đã lưu nháp” và “Đã công bố” là hai trạng thái khác nhau.
3. Worker tạo bản tạm, chunk, index và kiểm tra. Lập chỉ mục ngoài giao dịch ghi dài. Trước commit kiểm tra lại quyền, revision gốc và các revision khác đã đổi. Tuần tự hóa publish theo project hoặc dùng so sánh phiên bản để tránh làm mất cập nhật song song.
4. Chuyển con trỏ active nguyên tử cùng metadata và sự kiện thay đổi. B và các AI không cần index lại. Client nhận sự kiện hoặc poll ETag để làm mới giao diện. Nếu vector chưa sẵn sàng, chỉ phục vụ keyword của bản mới kèm cảnh báo. Không ghép vector cũ với nội dung mới.
5. Lỗi publish thông thường giữ bản hợp lệ. Khi thu hồi/xóa hoặc đổi quyền, chặn đọc ngay tại Hub, kể cả cache, ID cũ và job đang chạy. Trước khi trả kết quả phải xác minh lại scope, trạng thái và revision. Nếu snapshot đổi thì báo stale và cho tìm lại có giới hạn.
6. Lịch sử chỉ cho đối tượng được phép. Khôi phục bản cũ bằng cách tạo revision mới, không quay lùi ACL. Thu hồi quyền không thể xóa thông tin đã được người dùng xem.

<a id="api"></a>

## 4. Hợp đồng cho máy khách và AI

### 4.1 Ba đường truy cập một dịch vụ

1. **Web/Desktop** dùng REST cùng origin qua HTTPS. Phiên web dùng cookie bảo vệ và CSRF. Tài khoản nội bộ theo từng người. Không nhúng tài khoản quản trị vào JavaScript.
2. **MCP stdio trên máy B** cho Claude Code. Người dùng chọn project và kênh, ghép bridge bằng mã dùng một lần. Bridge lưu chứng thực theo tài khoản Windows, nhận quyền đọc ngắn hạn, gọi REST của Hub. Bridge không chạy LLM và không giữ kho ở B.
3. **MCP Streamable HTTP** dùng OAuth cho client được tổ chức cho phép. Endpoint `/mcp/projects/{project_id}`. Kiểm tra HTTPS, discovery, audience, scope và danh tính. AI nội bộ hỗ trợ gọi HTTPS trong LAN. Với ChatGPT Web dùng đường kết nối mục 4.5. REST dùng danh tính riêng chỉ đọc.

Mọi kênh dùng chung service kiểm tra quyền, tìm kiếm và lấy nguồn. `project_id` chỉ chỉ ra tài nguyên, không cấp quyền. Không tin đường dẫn local, IP, mã máy, ID phiên MCP hoặc tên workspace làm danh tính.

### 4.2 REST đề xuất

Tiền tố ứng dụng `/api/v1`. `P` viết gọn cho `/projects/{project_id}`. JSON UTF-8, mã lỗi ổn định, `request_id`. Không cho đường dẫn thư mục máy chủ hoặc URL tùy ý làm nguồn nhập từ xa.

| Phương thức, đường dẫn | Hành vi |
|---|---|
| `GET /me`, `GET /projects` | Hồ sơ tối thiểu và danh sách nhìn thấy. Thiết bị một project chỉ thấy phạm vi được cấp. |
| `GET P/status` | Snapshot, độ mới, phiên bản embedding, mode khả dụng. Giới hạn số đếm theo quyền. Không đưa số liệu vận hành nhạy cảm cho AI. |
| `GET P/documents/{id}` | Nội dung/metadata và ETag của bản được phép. Dùng đường dẫn nguồn có kiểm tra lại quyền cho mọi lần mở. |
| `POST P/documents`, `POST P/documents/{id}/drafts` | Tạo mới hoặc tạo bản nháp dựa trên revision gốc. Chỉ quyền ghi của người. |
| `PUT P/drafts/{id}` | Lưu với `If-Match` của draft. Thiếu điều kiện trả 428, bản đã đổi trả 412. Giữ nội dung của người sửa để so sánh. |
| `POST P/documents/{id}/publish` | Draft ID, revision gốc, `If-Match` ETag của đầu tài liệu, `Idempotency-Key`. Tài liệu mới có ETag đầu được tạo cùng bản ghi rỗng. |
| `GET P/jobs/{job_id}` | Trạng thái queued, indexing, validating, published, conflict, failed hoặc cancelled. Trả revision/snapshot mới khi đã xong. |
| `POST P/documents/{id}/withdraw` | Thu hồi có lý do và điều kiện phiên bản. Chặn đọc trước khi dọn index nền. |
| `POST P/search` | Query, k, mode, kind. Trả danh sách hit kèm excerpt, revision, locator, snapshot và source URL. Nhóm quy tắc và ngoại lệ bắt buộc được giữ toàn vẹn theo K03. Không trúng trả `hits: []` với trạng thái `no_match`. |
| `GET P/snapshots/{snapshot}/chunks/{id}` | Đọc một đoạn sau khi kiểm tra quyền, phiên bản và trạng thái. Không dùng URL công khai. |
| `GET P/index-runs/{job_id}` | Cho người có quyền quản lý chỉ mục. Trả số đoạn tạo mới, tái sử dụng, xóa, lỗi và trạng thái. AI không được gọi. |
| `POST P/index-runs` | Người có quyền yêu cầu đồng bộ lại nguồn đã duyệt. Nhận `202` và job_id, dùng khóa chống lặp. Không công bố nháp hoặc kích hoạt nguồn mới. |
| `POST /bindings`, `POST /bindings/{id}/revoke` | Ghép và thu hồi bridge theo người và thiết bị. Không có token trong URL. |

`401` khi thiếu phiên, `403` khi thao tác bị cấm trên tài nguyên đã thấy, `404` chung cho tài nguyên không được phép biết. `409` khi snapshot lỗi thời hoặc cùng khóa chống lặp khác payload. `429` có chỉ dẫn thử lại. `503` khi dịch vụ tạm ngừng. Gửi lại đúng khóa và cùng payload của cùng actor/project trả cùng kết quả/job sau khi kiểm tra lại quyền. [HTTP If-Match](https://www.rfc-editor.org/rfc/rfc9110.html#section-13.1.1) · [HTTP 428](https://www.rfc-editor.org/rfc/rfc6585#section-3).

### 4.3 Công cụ MCP

| Tool | Đầu vào | Đầu ra |
|---|---|---|
| `index_status` | Không có tham số | Project đã gắn, snapshot, fresh, mode khả dụng và cảnh báo |
| `search_knowledge` | `query` 1–512 ký tự, `k` 1–10 mặc định 3, `mode` auto/keyword/hybrid, `kind` theo enum | Đoạn ngắn và nguồn theo mức liên quan. Phân biệt `ok`, `no_match`, `conflict`, `insufficient_evidence` và `truncated`. |
| `get_chunk` | `chunk_id`, `snapshot` từ search, `cursor` tùy chọn trong đoạn | Một cửa sổ của đoạn với locator, revision và URL cần xác thực. Chỉ đọc sâu khi excerpt chưa đủ. Không có chế độ đọc cả file. |

Không cấp tool ghi, raw SQL, đường dẫn tùy ý, project tùy chọn hay shell. Khóa project từ binding hoặc route OAuth đã xác minh. Từ chối trường lạ. Giới hạn mỗi excerpt 520 ký tự Unicode, mỗi đoạn 16 KiB và toàn bộ phản hồi 64 KiB sau khi mã hóa UTF-8. Nếu quá giới hạn, bỏ cả nhóm cuối tới khi vừa, tuyệt đối không tách ngoại lệ bắt buộc. Nếu không thể trả nhóm chính thì dùng `insufficient_evidence`. Khi cắt, đặt `truncated: true` và cảnh báo. Không trả JSON hỏng hoặc coi lỗi truy xuất là không có kết quả. Nội dung là dữ liệu tham khảo. Tìm lại khi snapshot đổi.

**Chỉ tải phần cần thiết** — Thông thường AI gọi `search_knowledge` một lần. Đủ nguồn thì dừng. Khi thiếu điều kiện hoặc ngoại lệ, lấy đúng một đoạn liên quan bằng `get_chunk`. Nếu cần nguồn thứ hai thì mở theo nhu cầu, không quét tuần tự. Mỗi lần gọi đều xét lại quyền. Đặt giới hạn tốc độ và số byte theo người, kênh và project tại Hub. Đo mọi lượt gửi lặp, không giả định AI tuân thủ chỉ dẫn hoặc dữ liệu đã được cache. `index_status` phục vụ chẩn đoán và xác minh độ mới, không bắt buộc ở mọi câu hỏi. Xem [K04](#k04) về cursor và [K06](#k06) về đo trên cả lượt.

```json
{
  "project_id": "P1",
  "snapshot": "s2",
  "mode_used": "keyword",
  "status": "ok",
  "truncated": false,
  "warnings": [],
  "hits": [{
    "doc_id": "d1",
    "revision": "v2",
    "chunk_id": "c2",
    "path": "business/payment.md",
    "locator": {"type": "lines", "start": 3, "end": 4},
    "excerpt": "Giữ kết quả của cùng Idempotency-Key trong 48 giờ.",
    "source_url": "https://rag.intra.example/projects/P1/documents/d1/revisions/v2"
  }]
}
```

### 4.4 Kịch bản kết nối Claude Code

Bridge sử dụng `CLAUDE_PROJECT_DIR` lúc khởi động để đối chiếu binding của máy hiện tại. Không gửi đường dẫn Windows cho Hub. ID binding là tham chiếu cục bộ, không phải token. Một máy khác có thể clone project vào đường dẫn khác và dùng binding riêng tới cùng project Hub.

Chỉ sau khi đã có build, ghép máy, chọn project, kiểm tra xung đột và được phép cấu hình Claude, chạy một trong hai lệnh minh họa từ root repo sử dụng AI. Biến PowerShell do luồng Connect cung cấp, không ghi bí mật vào lệnh. Không đăng ký hai đường cho cùng một project.

```powershell
# Máy đã ghép, dùng bridge khi không có IdP
claude mcp add --scope local --transport stdio rag-studio -- "$BridgeExe" --binding "$BindingId"
```

```powershell
# Chỉ cho endpoint OAuth của Hub đã triển khai và có chứng thư được máy tin cậy
claude mcp add --scope local --transport http rag-studio "https://rag.intra.example/mcp/projects/P1"
```

Mở hội thoại mới trong VS Code, vào `/mcp`, xác thực nếu được yêu cầu. Xác nhận server thực sự kết nối, gọi đủ ba tool và so sánh phiên bản với Web. [MCP Claude Code](https://code.claude.com/docs/en/mcp) · [Claude Code trong VS Code](https://code.claude.com/docs/en/vs-code-guide#connect-to-external-tools-with-mcp).

**Prompt nghiệm thu ba tool ở B**

> Chỉ dùng rag-studio cho phép thử này. Hãy gọi index_status mới, search_knowledge với Idempotency-Key rồi get_chunk. Cho biết thời hạn, project, revision, dòng và liên kết nguồn. Nếu không tìm thấy bằng chứng, hãy nói rõ. Không dùng câu trả lời cũ trong chat hoặc file ở máy này.

<a id="clients"></a>

### 4.5 Dùng kho trong Claude Code và ChatGPT

**Vị trí nhập câu hỏi** — Người dùng mở đoạn chat trong Claude Code hoặc ChatGPT. Họ chọn kết nối của project khi cần. Studio chỉ có thanh tìm tài liệu để quản lý thư viện. Không yêu cầu copy file, dán nội dung vào prompt hay thêm toàn bộ tài liệu vào `CLAUDE.md`.

| Bước | Claude Code trong VS Code | ChatGPT Web |
|---|---|---|
| Thiết lập | Ghép máy và kết nối MCP stdio ở mục 4.4. Kiểm tra bằng `/mcp`. | Kiểm tra quyền custom MCP ở workspace, quyền tunnel ở Platform, OAuth và phạm vi dữ liệu cho phép. |
| Đường truy xuất | Claude Code → bridge trên B → HTTPS trong LAN → H. | ChatGPT → endpoint tunnel của OpenAI ↔ tác nhân trong LAN → MCP HTTP của H. |
| Phạm vi | Một binding trỏ đến một project. Không suy quyền từ đường dẫn repo. | Liên kết cấu hình với một project và kênh ChatGPT. OAuth xác định người dùng. Không lấy project từ prompt. |
| Hỏi | Gõ câu hỏi vào Claude Code, chỉ rõ dùng công cụ của kho. | Chọn plugin đã cài bằng `@` trong chat rồi nhập yêu cầu. Tên minh họa là `RAG Studio – Payment Hub`. |
| Xác minh | Đối chiếu tool call, revision và số byte với audit của H. | Kiểm tra log đã lọc ở H, kênh và người dùng thực sự. Dùng phiên mới sau khi công bố. |

**Prompt hằng ngày, dùng trong chính AI sau khi đã thiết lập**

> Tra kho Payment Hub bằng search_knowledge. Với cùng Idempotency-Key thì giữ kết quả thanh toán bao lâu? Nếu trích đoạn đã đủ, dẫn tên tài liệu, phiên bản và dòng. Chỉ gọi get_chunk khi còn thiếu điều kiện. Nếu thiếu bằng chứng, hãy nói rõ.

**Kỳ vọng** — AI có thể gửi truy vấn ngắn như `Idempotency-Key thời hạn lưu kết quả thanh toán`. Với v2, Hub trả đoạn ghi 48 giờ cùng nguồn. AI tự diễn đạt câu trả lời. Nếu không gọi được công cụ thì phải báo chưa kiểm tra được. Chat cũ không phải bằng chứng về phiên bản mới. Không gửi nguyên lịch sử trao đổi cho Hub. Chỉ dùng truy vấn tối thiểu, vì host kiểm soát chính xác dữ liệu được gửi.

**Thiết lập ChatGPT sau khi có bản chạy được**

1. Chỉ thử với fixture đã duyệt. Xác minh quyền thêm và dùng custom MCP, chính sách workspace và quyền tạo, dùng tunnel của tổ chức. Không tự cấp quyền. Xem [quyền plugin](https://learn.chatgpt.com/docs/enterprise/apps-and-connectors) và [kết nối custom MCP](https://developers.openai.com/api/docs/guides/custom-mcp-server).
2. Chuẩn bị máy có runtime được hỗ trợ trong LAN, truy cập đúng route MCP của H. Chạy `tunnel-client` theo [Secure MCP Tunnel](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels). Chỉ kết nối đi, không mở Hub ra Internet. Giữ bí mật tunnel trong kho bí mật vận hành. Không gắn tunnel tới Web quản trị, DB hoặc toàn bộ REST.
3. Liên kết tunnel với đúng workspace. Trong ChatGPT Web, thêm custom MCP, chọn Tunnel, cấu hình OAuth riêng theo người dùng, kiểm tra discovery và đường tới máy chủ xác thực. Chứng thực của tunnel không thay danh tính người dùng. Không dùng chung tài khoản quản trị. Cài plugin, đối chiếu ba tool chỉ đọc và quyền kênh. Luồng chat thường không yêu cầu thêm `search` và `fetch`. Deep research và Company knowledge là phạm vi khác theo [hướng dẫn MCP của OpenAI](https://developers.openai.com/api/docs/mcp).
4. Chạy thử v1, nháp, v2, sai project, thu hồi, tài liệu cấm, tắt tunnel. Kiểm tra cả lỗi và đoạn thực trả. Chưa đủ điều kiện thì ghi kênh ChatGPT là `BLOCKED` hoặc `NOT_RUN` và ẩn trạng thái sẵn sàng. Không suy ra kết nối đã thành công từ việc trình duyệt mở được URL nội bộ.
5. Kết quả tool chuyển đến AI cloud vẫn có thể ra khỏi LAN. Chính sách không cho phép thì vô hiệu hóa kênh cloud với nguồn đó. Với mạng cô lập, chỉ nghiệm thu truy xuất nội bộ. Không hứa Claude hoặc ChatGPT trên cloud hoạt động khi mất Internet.

### 4.6 Giao diện và tiêu chí loại trừ

- **Tổng quan** hiển thị tài liệu, lượt truy xuất và kết nối. **Chỉ mục** hiển thị lần cập nhật, số đoạn tái dùng, thay đổi và lỗi. **Tài liệu** hỗ trợ nhập, sửa, so sánh và công bố. **Kết nối AI** quản lý từng kênh và lần xác minh. **Hoạt động** ghi metadata đã lọc. **Cài đặt** quản lý project, quyền và vận hành.
- Không thêm nút hỏi AI, màn hình chat, luồng phát câu trả lời, bảng lưu hội thoại, môi trường chạy LLM sinh văn bản, API `/ask` hoặc `/chat`. Test kiểm tra danh sách route và tool, xác minh hai đường dẫn này không được đăng ký, kiểm tra cả menu, phím tắt và điều hướng sâu. Tìm trong thư viện chỉ trả file, đoạn khớp và vị trí.
- Giao diện lấy dữ liệu thật từ API, hiển thị rõ rỗng, đang xử lý, mất kết nối, thiếu quyền và trạng thái chưa xác minh. Không dùng dữ liệu minh họa làm bằng chứng tích hợp.

<a id="uat"></a>

## 5. Bộ nghiệm thu bắt buộc qua mạng

### 5.1 Thiết lập

- H lưu hai project P1 và P2, cùng tên file `business/payment.md`. Dòng 4 ở P1 chứa `ALPHA731` và thời hạn 24 giờ, P2 chứa `BRAVO942` và thời hạn 10 phút. Bản v2 của P1 đổi thành 48 giờ. Dùng tài liệu giả lập được phép chia sẻ cho bài test AI cloud.
- A là Editor P1, B là Reader P1. C không có quyền P1 và chỉ đọc P2. Tạo tài khoản quản trị thử riêng để cấp/thu hồi. Có thêm một tài liệu chỉ nhóm đặc biệt được xem trong P1. B có agent được cấp quyền đọc P1, không có source hoặc DB của A. Một máy có thể chạy C bằng phiên cô lập.
- Mỗi lần test ghi mã máy ẩn danh, LAN hay loopback, build, actor, kênh, revision, snapshot, request_id, thời gian chờ và kết quả. Không lưu nội dung thật hay chứng thực. Test tự động một máy hữu ích cho hồi quy. Cần máy khách thứ hai qua LAN cho mốc dùng chung.

| ID | Tình huống | Kết quả buộc phải đạt |
|---|---|---|
| LAN01 | A tạo và công bố v1. B đăng nhập từ máy khác | B tìm thấy đúng 24 giờ và mở được dòng 4 qua Web. Không cài DB, không copy tài liệu hay build lại ở B. |
| LAN02 | A lưu v2 nhưng chưa công bố, sau đó Publish | B vẫn thấy v1 khi là draft. Khi job v2 thành công, truy vấn mới lấy 48 giờ, snapshot mới và cùng nguồn. P2 vẫn 10 phút. |
| LAN03 | Hai editor sửa cùng revision, hoặc mất phản hồi khi Publish | Bản ghi cũ bị từ chối hoặc job conflict rõ ràng. Retry cùng khóa không nhân đôi. Không mất thay đổi đã được duyệt. |
| LAN04 | C thử project P1. B thử doc bị hạn chế và ID chéo | Không lộ tiêu đề, số lượng, hit, chunk, file gốc, nội dung tóm tắt hoặc trích dẫn qua bất kỳ kênh nào. |
| LAN05 | AI ở B đọc trước và sau cập nhật tại A | Ba tool trên host AI thật trả cùng revision với Web khi gọi mới. AI chỉ có quyền đọc kể cả khi người ghép máy là Editor. |
| LAN06 | Thu hồi B, thu hồi một thiết bị hoặc withdraw tài liệu khi đã có cache | Chặn yêu cầu mới và kiểm lại ngay trước khi gửi kết quả đang xử lý. Thiết bị khác giữ đúng quyền riêng. ID cũ không qua được get. |
| LAN07 | Ngắt WAN, giữ LAN, gọi từ máy B bằng client MCP thử nghiệm nội bộ | Status, search và get lấy đúng 48 giờ và nguồn với quyền hợp lệ. Không gọi dịch vụ cloud. Không thấy chat trong Studio. Test không tính là bằng chứng chạy ChatGPT hay Claude cloud. |
| LAN08 | Lỗi embedding, hỏng checksum, vector đang cập nhật | Không trộn revision. Auto cảnh báo, dùng keyword bản mới. Hybrid tường minh báo lỗi khi chưa sẵn sàng. |
| LAN09 | Ngắt mạng B, khởi động lại H, đăng xuất Windows trên H | Không giả vờ đang online. Hub tự chạy lại, kết nối lại theo quyền còn hiệu lực. Retry ghi không tạo bản sao. |
| LAN10 | AI cloud thử đọc tài liệu internal_only, tài liệu chỉ duyệt kênh khác và chỉ dẫn nhúng | Cả tên file, link, số đếm và nội dung bị cấm đều vắng mặt. Tool không làm theo lệnh trong nguồn. Không có prompt, bí mật hoặc vector trong log. |
| LAN11 | B đổi tên và đổi nhánh repo đang gắn, H không có repo đó | Không ảnh hưởng kho chung. Thư mục mới không nhận nhầm binding. Không sao chép code tự động. |
| LAN12 | 10 người dùng đồng thời, có index nền và cập nhật | Không lộ chéo, không deadlock, số liệu theo mục 7. |
| LAN13 | Backup rồi khôi phục ở máy cô lập, thử hạ phiên bản | Khôi phục được tài liệu và nguồn. Quyền bị thu hồi không sống lại. Token cũ không được chấp nhận sau restore. |
| LAN14 | Cài mới, nâng cấp và gỡ riêng client và Hub | Gỡ client không xóa kho chung. H chạy khi chưa mở desktop. Gỡ Hub bảo toàn dữ liệu trừ xác nhận xóa riêng. |

### 5.2 Quy tắc bằng chứng

- Sau mỗi task, cập nhật đúng một dòng trong `docs/implementation/STATUS.md`. Ghi lệnh, mã thoát, test chạy/đạt/bỏ qua, kết quả thực tế, artifact, giới hạn và bước tiếp theo. Task dùng `TODO`, `DOING`, `DONE`, `BLOCKED` hoặc `DEFERRED`. Cổng dùng `PASS`, `FAIL` hoặc `BLOCKED` khi kết luận.
- L00 kiểm tra trực tiếp. Từ L01, tạo và mở rộng `scripts/verify.ps1 -Gate Lnn` cho test chung và cổng tương ứng. Test bị lọc về 0, thiếu command hay manifest đều không được xanh. Kiểm tra `$LASTEXITCODE` ngay sau tiến trình native. Lưu JSON đã lọc ở `artifacts/checks/<gate>/<run>/result.json` ngoài Git.
- Chỉ `PASS` sau khi đủ phụ thuộc, các task xong và ca nghiệm thu đã đến hạn có bằng chứng. `AUTO_PASS` không thay thế UAT mạng thật. Còn thiếu test bắt buộc thì ghi `NOT_RUN` ở test và `BLOCKED` ở cổng. Khi thiếu máy B, tài khoản hay chứng thư vẫn tiếp tục phần độc lập trong phạm vi được giao. Đối chiếu thêm [K01–K08](#quality) theo phase. Ghi bằng chứng ở từng hàng K trong sổ. Chạy lại khi thay phiên bản, quyền hoặc kênh có ảnh hưởng.
- Các script nêu trong phase là **đầu ra cần tạo**. Các bài test không được tự mở firewall, tạo user thật, gửi tài liệu thật hoặc cài dịch vụ trên hạ tầng nội bộ chỉ vì có tên trong kế hoạch. Dùng fixtures, thư mục tạm và môi trường lab được phép.

## 6. Backlog chính

<a id="l00"></a>

### L00 · Khởi tạo dự án và chuẩn bị môi trường Windows

**2 ngày công** · Bắt đầu tại đây · 3 task

Chuẩn bị dự án Rust trên Windows, kiểm tra máy phát triển và chốt cách thử một kho kiến thức chung trong LAN.

**Đầu ra** — `CLAUDE.md`, `docs/implementation/STATUS.md`, `docs/adr/0001-lan.md`, `docs/quality/eval-spec.md` và `scripts/doctor.ps1`.

Dùng [Rustup](https://rustup.rs/) và kiểm tra [yêu cầu Windows của Tauri](https://v2.tauri.app/start/prerequisites/) khi build Client.

#### L00-T01 · Khởi tạo thư mục dự án và sổ tiến độ

Xác nhận thư mục gốc phát triển RAG Studio. Đọc quy tắc áp dụng, kiểm tra Git nếu có, kiểm tra `.codegraph/` và hai file điều phối theo mục 1. Tạo thư mục `docs/adr`, `docs/quality` và `scripts` nếu thiếu. Ghi điểm bắt đầu và danh sách việc của L00. Tạo Cargo workspace ở L01.

- **Nghiệm thu** — Có một kế hoạch, một hướng dẫn và một sổ duy nhất. Đối chiếu đủ 71 ID task, 14 ca LAN, 8 tiêu chí K. Ghi đầu ra và bước tiếp L00-T02. Mở phiên mới đọc sổ xác định đúng việc tiếp theo. Chạy lại không làm mất lịch sử.

#### L00-T02 · Kiểm tra máy phát triển

Tạo `scripts/doctor.ps1` chỉ đọc để kiểm tra Windows x64, Git, PowerShell 7, Rust MSVC, rustfmt, clippy, C++ Build Tools, SDK, Node LTS, npm, WebView2 và Claude CLI. Tách các yêu cầu theo phase. Thử biên dịch chương trình Rust tối thiểu trong thư mục tạm. Chưa có ChatGPT, WebView2 hay máy thứ hai không chặn phần kiểm tra Rust ở L00.

- **Nghiệm thu** — Chương trình Rust tối thiểu link và chạy được. Báo thiếu thật khi tắt đường dẫn công cụ trong fixture. Không thay cấu hình toàn máy.

#### L00-T03 · Lập ma trận thử nghiệm

Ghi vai trò H/A/B, quyền, DNS/TLS, dung lượng tài liệu dự kiến, tần suất sửa, model embedding cục bộ và cấu hình máy chủ. Ghi kênh nào được phép ra ngoài, điều kiện thử Claude Code, workspace ChatGPT, OAuth và chính sách tunnel. Dùng 12 ca ở mục 11 để chuẩn bị nhãn theo K01. Ghi “chưa xác minh” cho điều kiện chưa biết. Nhóm ca theo quy định, chốt nguồn cấm, dữ kiện bắt buộc và ngân sách.

- **Nghiệm thu** — Có phương án lab không dùng dữ liệu thật, tiêu chí LAN01–14, người phụ trách cấp quyền và thông số máy dự kiến. Chưa cần có IdP thật. Có 12 ca khởi đầu và kế hoạch đủ 60 ca độc lập theo [K01](#k01).

**Kiểm tra L00**

```powershell
Get-Location
Test-Path -LiteralPath .\.codegraph -PathType Container
rustc -vV
cargo --version
npm.cmd --version
pwsh.exe -NoProfile -File .\scripts\doctor.ps1
```

**Cổng L00** — Rust MSVC biên dịch và chạy được. Có hướng dẫn, sổ, phương án lab, kết quả kiểm tra và K01. Không yêu cầu kết nối AI thật, máy B hay mở cổng LAN ở bước này.

<a id="l01"></a>

### L01 · Dựng Hub Rust và Web dùng chung

**2 ngày công** · Sau L00 · 5 task

Một dịch vụ sở hữu dữ liệu. Mọi giao diện đều gọi qua API.

**Đầu ra** — `apps/hub`, `apps/web`, `crates/core`, `crates/store`, `scripts/verify.ps1`.

Kiểm tra [Windows Service tự khởi động](https://learn.microsoft.com/en-us/windows/win32/services/automatically-starting-services).

#### L01-T01 · Tạo Cargo workspace

Dùng Tokio, Axum, Serde và rusqlite bundled. Tạo React TypeScript strict. Ghim toolchain, Cargo.lock và package-lock.json. Tách cấu hình dev khỏi dữ liệu người dùng.

- **Nghiệm thu** — Build từ checkout sạch trên MSVC. Không cần Python hoặc Docker cho keyword. Frontend hiển thị thông tin phiên bản thật.

#### L01-T02 · Hub chạy ở loopback

Thêm web static, health, readiness và graceful shutdown. Chỉ dùng địa chỉ local ở dev. Khởi chạy dạng console phục vụ test, chuẩn bị interface cho Windows Service.

- **Nghiệm thu** — Health không lộ cấu hình. DB chưa sẵn sàng làm readiness lỗi. Khởi động lần hai không cùng ghi một data root.

#### L01-T03 · Windows Service độc lập

Thêm chế độ service chạy dưới tài khoản tối thiểu, cấu hình data root dùng chung cho tiến trình chủ. Xử lý start, stop, recovery, log và tự khởi động. Viết runbook cài trên máy lab được phép, tách quyền cài với quyền chạy.

- **Nghiệm thu** — Bản service có thể phục vụ health khi không có UI. Kiểm tra stop trong lúc có job, khởi động lại không sinh hai writer. Kiểm tra qua mạng sau khi hoàn thành TLS và ACL ở L02.

#### L01-T04 · Kho dữ liệu

Tạo migration có version cho các bảng mục 3.4, khóa ngoại, WAL trên ổ local, writer queue và test FTS5. Từ chối data root UNC hoặc ổ mạng.

- **Nghiệm thu** — Test tạo mới, chạy lại, migration lỗi và restart. integrity_check qua. Không ghi DB ở bất kỳ máy khách nào.

#### L01-T05 · Bộ kiểm tra release

Cài đặt verify.ps1, lint, test Rust/Web, kiểm tra contract và báo cáo JSON. Mở rộng suite theo từng phase.

- **Nghiệm thu** — Test chủ động lỗi, suite rỗng và mã gate lạ đều trả mã lỗi. Kiểm tra lại thành công khi sửa.

**Kiểm tra L01**

```powershell
cargo build --workspace --locked
npm.cmd --prefix apps/web ci
npm.cmd --prefix apps/web run build
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L01
```

**Cổng L01** — Mở được trang Web từ bản build không cần Vite. Dữ liệu cục bộ chỉ do Hub quản lý.

<a id="l02"></a>

### L02 · HTTPS, người dùng và phân quyền

**4 ngày công** · Sau L01 · 4 task

Có ranh giới quyền rõ trước khi đưa file vào mạng.

**Đầu ra** — `crates/auth`, `apps/hub`, `docs/adr/0002-access.md`, `scripts/smoke-auth.ps1`.

Tham khảo [OWASP REST](https://cheatsheetseries.owasp.org/cheatsheets/REST_Security_Cheat_Sheet.html), [mật khẩu](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html) và [phiên Web](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html).

#### L02-T01 · Cấu hình HTTPS lab

Chọn TLS trực tiếp hoặc proxy nằm trong biên tin cậy. Kiểm tra Host, Origin, CORS, certificate và giới hạn request. Chỉ expose REST/Web/MCP đã duyệt.

- **Nghiệm thu** — Hai profile dev/LAN có kiểm tra. Sai chứng thư bị từ chối. Client không mở được cổng DB, model hay endpoint nội bộ của worker.

#### L02-T02 · Tài khoản và phiên Web

Dùng thư viện có bảo trì. Với local accounts, Argon2id theo OWASP, thiết lập admin đầu tiên từ console cục bộ, không mật khẩu mặc định. Cookie Secure, HttpOnly, SameSite, CSRF, hết hạn và giới hạn thử sai.

- **Nghiệm thu** — Đăng nhập/đăng xuất A, B độc lập. Đổi quyền hoặc vô hiệu tài khoản chặn phiên đã tồn tại. Endpoint state-changing từ origin lạ thất bại.

#### L02-T03 · Project và membership

Tạo UUID ổn định. Dựng service kiểm tra action cho từng principal, project và resource. Đổi tên project giữ nguyên ID. Ngăn tự nâng quyền.

- **Nghiệm thu** — Ma trận quyền ở mục 3.3 có test cho từng role. Danh sách, count và URL đoán đúng ID vẫn không cho thấy tài nguyên của người khác.

#### L02-T04 · Thu hồi và audit

Tăng policy_rev khi thay đổi quyền. Mọi kênh truy cập kiểm tra lại quyền ở Hub. Tắt cache chia sẻ ở MVP. Ghi event tối thiểu kể cả thao tác bị từ chối.

- **Nghiệm thu** — Truy vấn sau khi commit thu hồi bị chặn. Lỗi tra quyền cũng bị chặn. Không có password, cookie, token hoặc truy vấn gốc trong log.

**Kiểm tra L02**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-auth.ps1 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L02
```

**Cổng L02** — Đăng nhập và phân tách quyền qua HTTPS lab. Chỉ mở môi trường LAN đã được phép sau khi kiểm tra cấu hình.

<a id="l03"></a>

### L03 · Tài liệu có phiên bản và tìm kiếm BM25

**6 ngày công** · Sau L02 · 5 task

Đưa một tài liệu đi qua trọn luồng nháp, xuất bản, tìm, sửa, thu hồi.

**Đầu ra** — `crates/documents`, `crates/index`, `crates/search`, `scripts/smoke-revisions.ps1`.

Xem [SQLite FTS5](https://www.sqlite.org/fts5.html) và điều kiện HTTP ở mục 4.2.

#### L03-T01 · Tạo và cập nhật qua API

Triển khai POST, PUT, đọc nguồn ở mục 4.2. Markdown và TXT UTF-8, 512 KiB/file cho pilot. Kiểm tra MIME, tên file, hash và quyền. Chặn HTML thực thi, đường dẫn thoát vùng lưu và khóa riêng giả lập.

- **Nghiệm thu** — E2E dùng fixture hai project trùng tên. Nháp không xuất hiện trong search, nguồn gốc có kiểm tra quyền ở mỗi lượt mở.

#### L03-T02 · Chống ghi đè

Trả ETag mạnh, kiểm tra If-Match cho draft và published. Gắn idempotency key với actor, project, thao tác và hash. Trả lỗi có hướng giải quyết khi xung đột.

- **Nghiệm thu** — Hai người cùng sửa một gốc chỉ một bản có thể thành đầu mới mà chưa hợp nhất. Retry sau timeout chỉ tạo một job và revision.

#### L03-T03 · Lập chỉ mục có locator

Chia theo heading và đoạn, giữ locator dòng bắt đầu từ 1. FTS5 BM25 ưu tiên title và mã kỹ thuật. Chuẩn hóa Unicode tiếng Việt, mapping đ/d, giữ bản gốc. Áp quyền trước xếp hạng. Tách source_text, index_text và mã literal theo K02. Kiểm tra ảnh hưởng nội dung cha lên hash.

- **Nghiệm thu** — Giữ đúng dòng 4 cả CRLF và LF. Mã PAY-409, Idempotency-Key và truy vấn không dấu có test. Không có hit, snippet hoặc thống kê từ tài liệu bị cấm. Qua [K02](#k02), kiểm cả thứ tự BM25 và các bẫy tiếng Việt.

#### L03-T04 · Xuất bản và rollback

Dùng outbox bền vững, stage riêng, publish atomic theo project. Tạo revision mới khi rollback. Có màn trạng thái API job và chặn hồi sinh tài liệu đã thu hồi. Lưu quan hệ quy định đã duyệt và hiệu lực qua nhiều file. Dữ liệu thử tạo từ fixture quản trị, không chờ giao diện ở L12.

- **Nghiệm thu** — Kill worker tại từng bước, thử cập nhật đồng thời hai file khác nhau, thu hồi khi job chạy. Không mất bản cập nhật hợp lệ, không trả snapshot dang dở. Chạy sáu tình huống [K03](#k03) ở service/REST, giả lập policy kênh trước L05. Chạy lại trên kênh thật từ L06.

#### L03-T05 · Đọc bằng chứng có scope

Service chung cho status, search, get, tải nguồn và withdraw. Hiển thị revision, đường dẫn logic, dòng và URL Hub. Khi lệch snapshot yêu cầu search lại.

- **Nghiệm thu** — Ca LAN02–04 và LAN06 ở mức API đi qua. Không dùng đường dẫn file local của A làm citation. Chấm thử đáp án chuẩn và các mẫu sai của K01. Chuẩn bị đọc theo phạm vi K04.

**Kiểm tra L03**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-revisions.ps1
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L03
```

**Cổng L03** — Từ fixture trống dựng lại được kho chuẩn. Không cần model để tìm đúng nguồn và xác minh phạm vi.

<a id="l04"></a>

### L04 · Hai máy cùng đọc và sửa qua Web

**3 ngày công** · Sau L03 · 4 task

Mốc thử giá trị đầu tiên. A sửa, B thấy dữ liệu mới bằng trình duyệt trên máy khác.

**Đầu ra** — `apps/web`, `docs/uat/lan-web.md`, `scripts/smoke-web.ps1`.

#### L04-T01 · Trang Projects và Library

Hiển thị project được phép, danh sách tài liệu, revision, tác giả, trạng thái, tìm theo tên hoặc nội dung và mở đúng dòng. Theo mục 4.6, chỉ có tìm tài liệu trong thư viện. Ẩn action không có quyền và kiểm tra lại ở server.

- **Nghiệm thu** — A và B thấy đúng action. Đổi project khi request cũ trả chậm không chớp dữ liệu sai. Không cache nội dung riêng trong service worker. Không có màn hình hội thoại hay bảng kết quả do AI sinh.

#### L04-T02 · Editor và Publish

Nhập, chỉnh sửa, preview Markdown, so sánh thay đổi với bản gốc. Hiển thị rõ draft, indexing, published, conflict, failed. Giữ nội dung chưa gửi khi lỗi mạng trong phiên.

- **Nghiệm thu** — Hai editor giải quyết được conflict bằng so sánh và lưu lại. Nhấn hai lần không nhân đôi. Reader bị từ chối sửa cả qua UI và API.

#### L04-T03 · Đồng bộ các máy

Dùng SSE có kiểm soát quyền hoặc polling mỗi 3 giây khi tab đang hoạt động. Sự kiện chỉ báo thay đổi, client lấy lại dữ liệu và quyền. Xóa trạng thái hiển thị không phù hợp khi logout, mất quyền hoặc mất kết nối.

- **Nghiệm thu** — A publish, B đang mở tab cập nhật trong 5 giây sau commit trên LAN lab. Không reload app hay sync DB. Sau mất mạng phải đối chiếu lại snapshot.

#### L04-T04 · UAT hai máy

Thử trên H/A và B khác máy. Lưu build, màn hình đã che dữ liệu hoặc transcript kiểm thử, request_id, thời gian, revision và kết quả thử sai quyền.

- **Nghiệm thu** — LAN01–04, LAN06 phần Web đạt qua mạng thật. Không dùng hai tab localhost thay cho phép thử này.

**Kiểm tra L04**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-web.ps1 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L04
```

**Cổng L04** — B không cần cài agent hoặc model để truy xuất bản mới. Có bằng chứng hai máy và kiểm tra xung đột.

<a id="l05"></a>

### L05 · Cấp quyền đọc cho thiết bị AI

**2 ngày công** · Sau L04 · 3 task

AI trên từng máy lấy được nguồn qua API, không dùng chung mật khẩu hoặc token admin.

**Đầu ra** — `crates/auth`, `apps/web/Connections`, `apps/bridge`, `docs/api/read-only.md`.

Đối chiếu mô hình bảo vệ theo tài khoản của [Windows DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata).

#### L05-T01 · Ghép thiết bị

Màn Connections cấp mã ngẫu nhiên dùng một lần, thời hạn tối đa 5 phút, rate limit, user, project, loại kênh và tên thiết bị. Hiển thị endpoint Hub và yêu cầu xác nhận thiết bị trước khi hoàn tất.

- **Nghiệm thu** — Sai mã, quá hạn, sử dụng lại hoặc xác nhận nhầm project đều thất bại. Không có bí mật trong command line hoặc URL.

#### L05-T02 · Credential cục bộ

Cấp credential ngẫu nhiên riêng từng binding cho API REST của Hub. Hạn ngắn, thu hồi được, giới hạn quyền đọc. Lưu bí mật bằng DPAPI theo tài khoản Windows hoặc Credential Manager. Không chuyển cookie Web cho agent.

- **Nghiệm thu** — Sau restart, user B ghép lại khi hết hạn hoặc dùng cơ chế gia hạn đã xác minh. Token thiết bị bị thu hồi không phục vụ truy vấn. Thiết bị khác không bị ảnh hưởng.

#### L05-T03 · REST dành cho AI

Áp scope đọc cho status/search/get, khóa P với binding và chính sách theo kênh. Có client minh họa giới hạn retry. Từ chối credential AI trên endpoint file đầy đủ, nháp, quản trị và index-runs. Link nguồn chỉ mở qua phiên người dùng hợp lệ.

- **Nghiệm thu** — B đọc đúng revision. Dùng token agent gọi write, publish, admin hoặc đổi project bị chặn. API không trả raw path, credential hoặc toàn bộ danh sách project. Kiểm tra quyền trên dữ liệu bổ sung và ngoại lệ liên kết theo K03, K07.

**Kiểm tra L05**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-device.ps1 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L05
```

**Cổng L05** — Kiểm tra tách hai người, hai thiết bị, hai project. API có thể dùng từ AI riêng được phép mà không cần MCP.

<a id="l06"></a>

### L06 · Kết nối AI trên máy B qua MCP stdio

**4 ngày công** · Sau L05 · 4 task

Claude Code trên máy khách đọc nguồn chuẩn của Hub thông qua bridge nhẹ.

**Đầu ra** — `apps/bridge`, `crates/mcp-tools`, `scripts/smoke-mcp.ps1`, `docs/user/claude.md`.

Xem [Rust MCP SDK](https://github.com/modelcontextprotocol/rust-sdk) và hướng dẫn kiểm thử ở mục 4.4.

#### L06-T01 · Viết bridge Rust

Build rag-mcp.exe bằng rmcp stdio. Binding từ profile người dùng liên kết với root được duyệt. Đọc CLAUDE_PROJECT_DIR cho Claude, đối chiếu root và endpoint tin cậy. Thư mục repo không được tự chỉ định Hub khác.

- **Nghiệm thu** — Bridge chạy ở máy không có DB hoặc model. Sai root, thiếu binding, chứng thư sai, Hub offline có lỗi cụ thể. Không fallback sang project đã dùng trước.

#### L06-T02 · Ba tool chỉ đọc

Schema mục 4.3, proxy REST, xử lý deadline, hủy và stale snapshot. stdout chỉ dành cho MCP, giới hạn log stderr. Tắt bridge không tác động service. Mở phần cần đọc, nguồn đúng dòng và lỗi có kiểu theo K04.

- **Nghiệm thu** — SDK client qua subprocess thật liệt kê đúng ba tool. Xử lý ID chéo, trường lạ, snapshot hết hạn, cắt kết nối, mở lại phiên và thu hồi ngay cả khi có cache. Qua [K04](#k04) và chạy lại K03 trên stdio.

#### L06-T03 · Connect và Disconnect

Cung cấp hướng dẫn hoặc nút Connect với preview scope local, đường dẫn exe và binding ID. Kiểm tra trùng tên, chạy CLI bằng mảng đối số, xử lý trường hợp chỉ có extension.

- **Nghiệm thu** — Kết nối hai lần không ghi đè cấu hình khác. Gỡ kết nối thu hồi quyền tại Hub và chỉ gỡ entry do ứng dụng tạo khi khớp. Không lưu token vào repo.

#### L06-T04 · UAT host thật

Từ B dùng phiên chat Claude Code với fixture đã duyệt. Thử ba tool trước và sau khi A publish, cùng một tình huống ở phiên mới không đính kèm tài liệu. Thử prompt hằng ngày mục 4.5. Đổi workspace, thử máy khác và so với phiên cũ.

- **Nghiệm thu** — LAN05, LAN06, LAN10 và LAN11 qua. Ghi riêng kết quả tool thực tế và phát biểu của AI. Không dùng câu trả lời từ lịch sử làm bằng chứng. Qua [K07](#k07) cho kênh Claude Code.

**Kiểm tra L06**

```powershell
cargo build --release --locked -p rag-mcp
pwsh.exe -NoProfile -File .\scripts\smoke-mcp.ps1 -Transport stdio -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L06
```

**Cổng L06** — Từ IDE trên máy khác lấy được nguồn mới và đúng project. Nếu tài khoản Claude chưa có, ghi rõ smoke đã qua hay chưa và giữ UAT ở BLOCKED.

<a id="l07"></a>

### L07 · Embedding và tìm kiếm hybrid tập trung

**4 ngày công** · Sau L06 · 4 task

Nạp model embedding tập trung ở H. Tài liệu chỉ tạo vector khi cần. Query có thể cần một embedding mới. Máy khách không giữ vector.

**Đầu ra** — `crates/models`, `crates/search`, `scripts/eval.ps1`, `apps/web/Models`.

Kiểm tra [model FastEmbed](https://docs.rs/fastembed/latest/fastembed/enum.EmbeddingModel.html) và [quy ước query, passage của E5](https://huggingface.co/intfloat/multilingual-e5-small) nếu dùng E5.

#### L07-T01 · Quản lý model

Dùng fastembed và ONNX Runtime CPU, thử model đa ngôn ngữ nhỏ. Kiểm tra license, SHA-256, tokenizer, prefix, pooling, số chiều. Import offline có preview, công bố model sau khi xác minh.

- **Nghiệm thu** — Model thật nạp được sau restart khi không có Internet. Hash sai, thiếu runtime, NaN hoặc lệch dimension bị phát hiện. Không gửi chuỗi tài liệu ra ngoài.

#### L07-T02 · Job embedding

Khóa tái dùng gồm project, hash của chính chuỗi đầu vào embedding đã chuẩn hóa và fingerprint của parser, chunker, tokenizer, model, prefix, pooling và chuẩn hóa vector. Chia đoạn theo heading và giới hạn token. Giữ riêng mapping revision, locator và ACL cho mỗi đoạn. Chạy batch ở H, gộp job trùng, không giữ lock ghi khi inference. Bao gồm đường dẫn mục khi bật bổ sung ngữ cảnh. Thử đổi tên mục cha, đổi nhãn ACL và đổi riêng số revision.

- **Nghiệm thu** — Đồng bộ lại với cấu hình không đổi tạo 0 embedding tài liệu mới, kể cả sau restart. Khi chỉ đổi một đoạn cô lập, chỉ tính lại đầu vào thay đổi và đoạn bị tác động bởi overlap. Đổi model không trộn vector. Thu hồi chặn cả kết quả đang xử lý. P2 không bị lập chỉ mục lại.

#### L07-T03 · Hybrid và fallback

Exact cosine trên vector chuẩn hóa trong tập được phép. Lấy tối đa 30 ứng viên mỗi nhánh, hợp nhất bằng tổng 1/(60 + hạng), khử trùng và trả k hit, mặc định 3. Đo Hit@5 với k=5 tường minh.

- **Nghiệm thu** — Test quyền trước top-k cả hai nhánh. UI và MCP nhận cùng ID khi quyền, mode và snapshot giống nhau. LAN08 qua khi ngắt model giữa job. Kiểm thứ tự ổn định khi hòa, mã gần giống và không dùng RRF như xác suất có đáp án.

#### L07-T04 · Đánh giá baseline

Dùng bộ truy vấn đã chốt theo K01 và mục 7. Đo trên dev với keyword, vector và hybrid ở k=3 và k=5. Ghi mode chạy thực tế, chi phí và lỗi.

- **Nghiệm thu** — Có báo cáo từng nhóm, điểm tính được độc lập và kết quả thử trên B. Không đánh dấu lượt keyword fallback là hybrid. Đạt [K05](#k05) ở tập dev, gồm cả Complete@3 trên đoạn thật gửi đi.

**Kiểm tra L07**

```powershell
pwsh.exe -NoProfile -File .\scripts\eval.ps1 -Mode keyword -Split dev
pwsh.exe -NoProfile -File .\scripts\eval.ps1 -Mode hybrid -Split dev
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L07
```

**Cổng L07** — H đạt ngưỡng truy xuất dev. Khi máy khách chuyển từ Web sang AI, không có tác vụ đồng bộ dữ liệu riêng.

<a id="l08"></a>

### L08 · Tái sử dụng chỉ mục và giới hạn ngữ cảnh AI

**5 ngày công** · Sau L07 · 4 task

H lưu tri thức qua nhiều phiên và nhiều máy. Mở chat mới không làm Hub lập chỉ mục lại, không bắt người dùng chọn lại file. Chỉ gửi bằng chứng cần thiết và tránh truyền lặp trong cùng kết quả.

**Đầu ra** — `crates/search`, `crates/store`, `apps/web/Index`, `docs/uat/lan-mvp.md`, `scripts/smoke-reuse.ps1`.

Dùng tập thử có ít nhất 100 đoạn với ID ổn định, hai project và ba tài liệu cùng tên khác thư mục. Gắn một điều kiện ngoại lệ ngoài excerpt. Tách bộ đếm `document_embeddings_created`, `chunks_reused`, `query_embeddings_created`, `response_bytes` và số lượt mở đoạn. Chỉ ghi số liệu tổng hợp, không log văn bản.

#### L08-T01 · Đồng bộ tăng dần qua nhiều phiên

Lưu manifest của tài liệu và hash đầu vào theo mục L07. Cùng revision, cùng cấu hình thì bỏ qua xử lý lại. Với file sửa, phân tích phần cần thiết, so hash theo đoạn, cập nhật mapping và FTS cho revision mới. Chỉ tính vector còn thiếu. Dọn dữ liệu khi không còn tham chiếu hợp lệ. Thu hồi quyền có tác dụng ngay cả khi chưa dọn xong.

- **Nghiệm thu** — Sau restart và đồng bộ không đổi, 0 embedding tài liệu mới. Hai máy mở phiên mới, chạy 20 truy vấn không tạo job index. Sửa một đoạn độc lập trong fixture 100 đoạn, không overlap, đúng 1 đầu vào embedding mới và 99 đoạn tái dùng. Đổi riêng ACL không tính lại vector, truy xuất trái phép bị chặn ngay.

#### L08-T02 · Trả trích đoạn ngắn theo nhu cầu

Khử kết quả trùng trong cùng phạm vi nguồn và phiên bản, không làm mất các điều kiện hoặc nguồn mâu thuẫn. Trả tối đa 3 hit mặc định, mỗi excerpt tối đa 520 ký tự. Kèm locator, revision và snapshot. Giữ tiêu đề ngắn, tránh lặp cả nội dung vào nhiều trường giao thức. Không nhúng vector, blob, toàn văn file hoặc lịch sử chat. Giới hạn tổng theo mục 4.3.

- **Nghiệm thu** — Truy vấn đơn giản trong fixture cần một search và không cần get. Trường hợp điều kiện bị thiếu có thể lấy đúng một đoạn bằng get. Không nạp cả file ở cả hai bài. Đo byte thực của tất cả phản hồi. Kiểm tra tiếng Việt, ký tự ghép, lặp hit, giới hạn, không khớp, lỗi truy xuất, đổi snapshot giữa search và get. Báo riêng hành vi thực của từng AI. Đo cả lượt qua [K06](#k06). So K05 trước và sau các giới hạn.

#### L08-T03 · Màn hình Chỉ mục và kiểm tra phạm vi

Theo mục 4.6, hiển thị trạng thái project, lần đồng bộ, số đoạn hiện có và số đoạn mới, tái dùng, lỗi ở từng đợt. Nút Đồng bộ ngay dùng nguồn đã duyệt và kiểm tra quyền. Chặn lặp khi job còn chạy. Gắn trạng thái degraded khi chỉ có keyword và cảnh báo nếu dữ liệu cũ. Tổng quan chỉ dùng dữ liệu đã phân quyền.

- **Nghiệm thu** — Đối chiếu giao diện với số liệu của API trên hai tài khoản. Tổng của kho khác phạm vi đợt đồng bộ. Reader không thể kích hoạt job quản trị. Không có ô hỏi, trang chat, route sinh văn bản, bộ cài LLM hay tool ghi. Kiểm thử tự động xác nhận đúng ba tool và hai đường dẫn `/ask` và `/chat` không khả dụng.

#### L08-T04 · Nghiệm thu truy xuất từ phiên AI mới

Trên H/A/B, A công bố v1 → B hỏi trong Claude Code → A lưu nháp rồi công bố v2 → B mở chat mới, không đính kèm file, gọi search → đối chiếu nguồn → thu hồi B → thử gọi lại. Chạy LAN07 riêng bằng MCP client thử nghiệm khi mất WAN. Kiểm tra token, thời gian nếu host cung cấp, không suy ra token từ số byte.

- **Nghiệm thu** — LAN01–11 qua trong lab. v1 vẫn có hiệu lực khi v2 là nháp. Sau công bố, tool trả 48 giờ và chỉ nguồn v2. Không có phiên mới nào tạo embedding tài liệu. Thu hồi chặn cả ID đã dùng. H vẫn chạy khi đăng xuất và sau reboot. Lặp bằng bộ cài ở L15–L16.

**Kiểm tra L08**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-reuse.ps1 -Profile lab -Sessions 2 -Queries 20
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L08
```

**Cổng L08** — Có bằng chứng AI gọi mới, dùng lại chỉ mục, giới hạn dữ liệu, không có chức năng chat trong Studio và quyền bị thu hồi có hiệu lực. Chỉ khẳng định các kênh đã thử. ChatGPT Web được xác minh riêng tại L09.

<a id="l09"></a>

### L09 · MCP qua HTTPS và kết nối ChatGPT Web

**5 ngày công** · Sau L08 · 3 task

Cung cấp MCP Streamable HTTP cùng quyền đọc. Kiểm thử ChatGPT trên workspace được phép qua đường kết nối ở mục 4.5. Không tự mở dịch vụ ra Internet.

**Đầu ra** — `crates/mcp-http`, `docs/adr/0003-oauth.md`, `docs/uat/chatgpt.md`, `scripts/smoke-http-mcp.ps1`.

Đối chiếu [MCP Streamable HTTP](https://modelcontextprotocol.io/specification/latest/basic/transports/streamable-http), [MCP Authorization](https://modelcontextprotocol.io/specification/latest/basic/authorization) và [rmcp transport](https://docs.rs/rmcp/latest/rmcp/transport/index.html).

#### L09-T01 · Streamable HTTP

Dùng rmcp và route theo project ở mục 4.1. Kiểm tra version SDK và host thực, xác thực mọi request, validate Origin khi có, giới hạn phiên và cancellation. Không dùng session ID làm credential.

- **Nghiệm thu** — Client lab thực hiện thành công luồng discovery và ba tool. Route không chấp nhận cookie Web thay token, sai project bị chặn.

#### L09-T02 · OAuth cho MCP

Dùng IdP/OAuth provider có bảo trì. Hub là resource server, công bố protected resource metadata. Xác minh issuer, audience, expiry, scopes và quyền tài liệu. Không chuyển tiếp access token đến model.

- **Nghiệm thu** — Test token hết hạn, sai audience, token scope đúng nhưng ACL bị gỡ, máy B đăng xuất, OAuth qua HTTPS. Không hạ xuống anonymous khi IdP lỗi.

#### L09-T03 · Kiểm tra ChatGPT và hai đường MCP

Dùng IdP lab nếu tổ chức chưa có IdP. Chạy cùng bộ test với stdio và HTTP. Kiểm tra điều kiện ChatGPT ở mục 4.5, cấu hình theo quyền và thử với hai tài khoản trên dữ liệu mẫu đã duyệt. Màn hình chỉ đánh dấu kết nối hoạt động sau khi kiểm chứng, phân biệt kết nối Hub với kết nối AI.

- **Nghiệm thu** — Lưu ma trận host, phiên bản, xác thực và bằng chứng thực. Với ChatGPT, thử LAN02, LAN04–06 và LAN10, từ chối token khác kênh, ngắt tunnel và kiểm tra bridge vẫn dùng được. Không đưa ID bí mật vào sổ. Ghi riêng phần chưa đủ điều kiện theo cổng L09. Lặp K03, K04, K06, K07 cho HTTP và từng host đã chọn. Không dùng kết quả kênh khác thay thế.

**Kiểm tra L09**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-http-mcp.ps1 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L09
```

**Cổng L09** — Ba tool đồng nhất về hợp đồng, quyền và revision trên hai transport. Nếu phạm vi phát hành gồm ChatGPT, phải qua UAT ChatGPT thật, thiếu quyền thì BLOCKED. Có thể phát hành riêng cho Claude Code khi tổ chức chỉ chọn kênh đó, ghi rõ giới hạn và trạng thái ChatGPT. Không công nhận ChatGPT chỉ từ kết quả HTTP lab.

<a id="l10"></a>

### L10 · Ứng dụng Windows cho máy khách

**3 ngày công** · Sau L09 · 3 task

Đóng gói UI gốc Tauri cho tiện ích cần quyền hệ điều hành. Người chỉ dùng trình duyệt tiếp tục dùng được đầy đủ chức năng tài liệu.

**Đầu ra** — `apps/desktop`, `apps/bridge`, `packages/ui`, `scripts/smoke-desktop.ps1`.

Cấu hình [capabilities của Tauri](https://v2.tauri.app/security/capabilities/) cho đúng cửa sổ.

#### L10-T01 · Shell Tauri 2

Chia sẻ component React với Web. Dùng UI tĩnh đóng gói, capabilities hẹp, không cấp quyền hệ thống cho trang web từ xa. Mở trình duyệt hệ thống cho phiên Web khi cần. Dùng các màn hình mục 4.6, không nhúng chat của nhà cung cấp AI.

- **Nghiệm thu** — Chọn Hub tin cậy, đổi project, mở Web, hiển thị health, kiểm tra keyboard và scale 150%. Không tải frontend từ Hub vào webview có quyền đặc biệt.

#### L10-T02 · Quản lý binding

Wizard chọn Hub, project và kênh. Với Claude Code chọn root, preview, xác minh kết nối và thu hồi credential bridge chỉ đọc. Với ChatGPT hiển thị điều kiện, trạng thái riêng và hướng dẫn cho quản trị viên. Không yêu cầu đường dẫn repo, không giữ API key của người dùng.

- **Nghiệm thu** — Hai clone ở hai máy tới cùng project, cùng tên folder khác project không bị nhầm. Không quét thư mục vì mới tạo binding.

#### L10-T03 · Tray và tách vòng đời

Đóng cửa sổ về tray theo tùy chọn. Thoát desktop chỉ dừng watcher của máy đó. Không đóng Hub hoặc bridge của AI khác.

- **Nghiệm thu** — Đóng Desktop A, B vẫn truy xuất bằng MCP qua Hub. Ở A không có bản sao đầy đủ của kho, vector hoặc model.

**Kiểm tra L10**

```powershell
npm.cmd --prefix apps/desktop run build
pwsh.exe -NoProfile -File .\scripts\smoke-desktop.ps1 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L10
```

**Cổng L10** — Cài thêm client không thay đổi phân quyền, không buộc các máy khác cài. Dữ liệu vẫn hợp nhất tại H.

<a id="l11"></a>

### L11 · Đồng bộ tài liệu từ thư mục và nguồn code

**3 ngày công** · Sau L10 · 3 task

Người dùng có thể đưa tài liệu hoặc phần source được duyệt lên Hub theo cấu hình chủ động.

**Đầu ra** — `crates/sync`, `crates/parser`, `apps/desktop/Sources`, `scripts/smoke-sync.ps1`.

Đọc [các giới hạn của notify](https://docs.rs/notify/latest/notify/).

#### L11-T01 · Preview nguồn

Chỉ khi Editor chọn, dùng allowlist docs/rag/**/*.md, gitignore, loại env, key, dependencies, hidden, generated, symlink, junction, hard link. Giới hạn kích thước, kiểm tra lại tại lúc upload.

- **Nghiệm thu** — Không gửi file nào trước xác nhận. Marker trong tệp bị loại vắng mặt ở DB, log và model. Đăng ký binding AI không tạo source sync.

#### L11-T02 · Watcher có kiểm soát

Dùng notify debounce, hash và quét đối chiếu sau resume. Uploader riêng có quyền tạo draft. Map file vào doc_id và base revision. Không tự publish mặc định. Xóa file local chỉ gợi ý thu hồi.

- **Nghiệm thu** — Mất event, 100 lần save, rename, mất mạng, hai máy cùng sửa không ghi đè. Đổi branch không phát tán nội dung nhánh xuống kho chung.

#### L11-T03 · Tree-sitter và CodeGraph

Khi chọn nguồn code, bắt đầu với TypeScript/TSX và JS. Chia theo symbol và locator, đánh dấu revision Git. Tôn trọng AGENTS ở repo nguồn, dùng CodeGraph nếu có index để phân tích quan hệ, không sao chép DB CodeGraph lên Hub.

- **Nghiệm thu** — Không có .codegraph thì không tự index. Hai method trùng tên khác file có locator đúng. Thay quyền sau upload chặn lượt lấy tiếp theo.

**Kiểm tra L11**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-sync.ps1 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L11
```

**Cổng L11** — Phân biệt rõ thay đổi local, nháp Hub và bản công bố. Gỡ kết nối dừng upload kể cả sau khi nối mạng lại.

<a id="l12"></a>

### L12 · Quản trị tri thức, lịch sử và khôi phục phiên bản

**3 ngày công** · Sau L11 · 3 task

Có người phụ trách và quy trình cho thay đổi business rules, API, bug và quyết định kỹ thuật.

**Đầu ra** — `apps/web/Knowledge`, `templates`, `tests/workflow`.

#### L12-T01 · Biểu mẫu và hiệu lực

Mẫu business, API, ADR, bug và UAT có owner, nguồn, revision, trạng thái, ngày hiệu lực và ngày hết hạn. Tìm kiếm loại nháp, bản hết hiệu lực và withdrawn.

- **Nghiệm thu** — Có test thay đổi trạng thái và mốc thời gian. Mã trùng hoặc hiệu lực sai báo lỗi. Cache không phục vụ tài liệu đã hết hạn. Editor xem nguồn đang bị thay, ngoại lệ và thời điểm có hiệu lực. Kiểm lại K03 với đồng hồ thử.

#### L12-T02 · So sánh và khôi phục

Cho editor so hai revision, tạo nháp từ bản trước và xem diff trước khi publish. Lịch sử xem theo quyền.

- **Nghiệm thu** — Xem được ai đổi 24 thành 48 giờ. Rollback tạo revision thứ ba và không khôi phục ACL cũ. B thấy đúng bản đang có hiệu lực.

#### L12-T03 · Vòng lặp QA

Luồng bug → ghi chú → đối chiếu nguồn → duyệt → công bố → kiểm tra phiên bản ở Web và hỏi trong Claude hoặc ChatGPT. Gắn test liên quan và nguồn gốc.

- **Nghiệm thu** — AI lấy đúng bản đã duyệt. Không ghi hội thoại vào kho hay cấp bản nháp cho AI. Đối chiếu bằng tài liệu mẫu.

**Kiểm tra L12**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-knowledge.ps1 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L12
```

**Cổng L12** — Có bằng chứng chỉnh sửa đồng thời, lịch sử và quyền thu hồi xuyên suốt Web, REST và MCP.

<a id="l13"></a>

### L13 · Chất lượng và tải nhiều máy

**4 ngày công** · Sau L12 · 3 task

Đo chất lượng truy xuất, dung lượng gửi tới AI, tỷ lệ tái sử dụng và nhiều người dùng đồng thời.

**Đầu ra** — `apps/web/Evaluation`, `scripts/bench.ps1`, `tests/eval`.

#### L13-T01 · Đo xuyên tuyến

Thêm trace ID, thời gian auth, FTS, embedding truy vấn, vector, queue, IPC, mạng. Báo theo client, mode, số đoạn và byte thực trả, tách lượt lấy thêm. Không lưu payload, query hoặc ID nhạy cảm.

- **Nghiệm thu** — Phân biệt model nguội, nóng, fallback, lỗi và timeout. Metric UI đúng với JSON đã lọc. Không cho người thiếu quyền truy vấn report dự án.

#### L13-T02 · Ưu tiên và giới hạn

Tách tài nguyên truy xuất và lập chỉ mục. Giới hạn đồng thời theo tài khoản, timeout, hủy, retry có backoff. Đo 1, 2 và 10 client trong khi A publish.

- **Nghiệm thu** — LAN12 đạt. Hàng đợi hữu hạn, một client đọc nhiều không chiếm hết tài nguyên. Job chậm có trạng thái và hủy được.

#### L13-T03 · Thử reranking

Đánh giá reranker nội bộ trên tối đa 15 ứng viên đã được phép. So với RRF ở cùng snapshot và cùng tập dev.

- **Nghiệm thu** — Chỉ bật khi MRR@5 tăng ít nhất 0,02, Hit@5 không giảm và p95 đạt. Có quyết định giữ hay tắt, timeout quay về RRF có cảnh báo. Không giảm Complete@3 hoặc tăng lỗi nhận nhầm nguồn không liên quan. So với cùng ngân sách K05–K06.

**Kiểm tra L13**

```powershell
pwsh.exe -NoProfile -File .\scripts\bench.ps1 -Profile lab -Clients 10 -Chunks 10000 -Runs 100
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L13
```

**Cổng L13** — Báo cáo đủ máy, cấu hình, lỗi, throughput, latency và quyền. Khóa cấu hình trước holdout.

<a id="l14"></a>

### L14 · Backup, phục hồi và kiểm tra quyền

**3 ngày công** · Sau L13 · 3 task

Bảo vệ bản chuẩn khi H hỏng, đứt kết nối hoặc mất quyền truy cập.

**Đầu ra** — `scripts/backup.ps1`, `scripts/restore-lab.ps1`, `docs/operations/recovery.md`.

Tham khảo [SQLite Online Backup](https://www.sqlite.org/backup.html).

#### L14-T01 · Backup nhất quán

Dùng SQLite Backup API hoặc cơ chế snapshot tương đương và manifest blob theo cùng điểm cắt, giữ lease trước GC. Mã hóa backup, kiểm tra hash, tách khóa và thử bản sao ngoài H theo chính sách tổ chức.

- **Nghiệm thu** — Backup vẫn nhất quán khi A sửa giữa chừng. Không chép riêng file .sqlite bỏ WAL. Có kết quả kiểm tra manifest và từng blob được tham chiếu.

#### L14-T02 · Diễn tập restore

Dùng máy hoặc data root lab riêng không ghi đè Hub đang chạy. Vô hiệu session, binding, token cũ. Đồng bộ lại ACL, lệnh thu hồi và tombstone xảy ra sau backup trước khi cho đọc. Nếu không chắc thì từ chối cho tới khi quản trị duyệt lại.

- **Nghiệm thu** — LAN13 qua. Đối chiếu được revision, nguồn, bản nháp, ACL và snapshot mới. Ghi thời gian khôi phục và khoảng dữ liệu có thể mất.

#### L14-T03 · Kiểm thử lỗi và bảo mật

Mô phỏng đầy đĩa, lỗi DB, ngắt mạng, token hết hạn, lỗi chứng thư, chặn log, nội dung dạng lệnh và truy cập khác dự án. Theo dõi chạy dài 2 giờ trên lab.

- **Nghiệm thu** — Không có dữ liệu chéo, ghi mất âm thầm, log lộ thông tin hoặc job bị kẹt. Trường hợp lỗi quyền không chuyển sang cache hoặc anonymous. Chạy lại K07 sau restore và thay đổi quyền.

**Kiểm tra L14**

```powershell
pwsh.exe -NoProfile -File .\scripts\restore-lab.ps1 -Isolated
pwsh.exe -NoProfile -File .\scripts\soak.ps1 -Minutes 120 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L14
```

**Cổng L14** — Có biên bản restore máy khác. Backup chỉ được xác nhận đạt khi restore thành công.

<a id="l15"></a>

### L15 · Đóng gói Hub và Client Windows

**4 ngày công** · Sau L14 · 4 task

Phân phối bộ cài theo vai trò, xác minh trên máy sạch không có công cụ phát triển.

**Đầu ra** — `scripts/package.ps1`, `installer`, `docs/user/setup.md`.

Kiểm tra cách [đóng gói sidecar](https://v2.tauri.app/develop/sidecar/) và [installer Windows của Tauri](https://v2.tauri.app/distribute/windows-installer/).

#### L15-T01 · Bộ cài Hub

Đóng gói RAG-Hub-Setup.exe gồm service, UI Web, migration, ONNX và cách import model embedding. Tách quyền cài dịch vụ khỏi quyền runtime. Wizard cấu hình DNS/TLS, data root, account và kiểm tra trước khi cho phép LAN.

- **Nghiệm thu** — H khởi động lại khi chưa ai đăng nhập vẫn phục vụ qua HTTPS đúng quyền. Thiếu cert hoặc mất DB báo lỗi rõ. Không mặc định mở public firewall.

#### L15-T02 · Bộ cài Client

RAG-Client-Setup.exe gồm Tauri NSIS và rag-mcp.exe release đúng tên, đường dẫn ổn định, WebView2. Hoạt động trên Windows không có toolchain. Hướng dẫn người chỉ dùng trình duyệt.

- **Nghiệm thu** — B có thể bắt đầu bằng browser, sau đó thêm bridge. Không cần cài server, DB, model embedding trên B. Gỡ client không xóa dữ liệu ở H hoặc entry của công cụ khác.

#### L15-T03 · Nâng cấp và quay lui

Định version API, kiểm tra tương thích client cũ, backup trước migration, thử lỗi giữa bước nâng cấp, kiểm lại quyền và binding. Kiểm tra SHA-256, chữ ký và giấy phép.

- **Nghiệm thu** — Nâng cấp thử vẫn truy xuất được qua MCP hoặc có thông báo phải nâng phiên bản. Khi hạ phiên bản xử lý đúng schema. Bản chưa ký chỉ đánh dấu nội bộ. Gỡ Hub mặc định giữ dữ liệu.

#### L15-T04 · Kiểm tra máy sạch

Dùng lab Windows x64 thực tế gồm H và tối thiểu B, tài khoản tiêu chuẩn ở B. Cài, restart, nâng cấp, gỡ rồi cài lại.

- **Nghiệm thu** — LAN09 và LAN14 có matrix OS, phiên bản, chứng thư và kết quả. Không dùng máy phát triển thay cho bằng chứng máy sạch.

**Kiểm tra L15**

```powershell
pwsh.exe -NoProfile -File .\scripts\package.ps1 -Target x86_64-pc-windows-msvc -Profile both
Get-FileHash -Algorithm SHA256 -LiteralPath .\artifacts\release\RAG-Hub-Setup.exe,.\artifacts\release\RAG-Client-Setup.exe
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L15
```

**Cổng L15** — Hai bộ cài hoặc bundle chứa hai profile, checksum, hướng dẫn nâng cấp và ma trận tương thích. Không tự phân phối ra ngoài.

<a id="l16"></a>

### L16 · Nghiệm thu nhiều máy và pilot nội bộ

**3 ngày công** · Sau L15 · 3 task

Chỉ chấp nhận bản dùng chung có bằng chứng đúng phiên bản và đúng quyền.

**Đầu ra** — `docs/implementation/RELEASE-CHECKLIST.md`, `docs/user/lan.md`, `artifacts/release`.

#### L16-T01 · Khóa ứng viên

Ghi hash bộ cài, version, policy, model, schema, dữ liệu, CPU/RAM, mạng và ngày. Chạy lại LAN01–14 từ bộ cài qua máy B thật. Đối chiếu lại K01–K07 theo bản phát hành. Không dùng lại kết quả cũ nếu đầu vào thử đã thay đổi.

- **Nghiệm thu** — Từng case có ID, bằng chứng, actor, kênh, kết quả và lỗi. Không tính NOT_RUN là đạt. Không dùng riêng kết quả lab dev.

#### L16-T02 · Pilot hai project

Chủ dữ liệu duyệt tài liệu ẩn danh hoặc được phép và kênh AI. Thử quản lý qua Web, REST, MCP, phân quyền, cập nhật và thu hồi. Kiểm lại Claude Code và ChatGPT theo phạm vi L09. Chạy holdout theo mục 7.

- **Nghiệm thu** — Hai người dùng thực hiện trọn luồng. Tách bằng chứng của Hub, dữ liệu tool và câu trả lời do từng AI tạo. Không mất thay đổi. Không tuyên bố tương thích với AI chưa thử. Đạt [K08](#k08) trên từng kênh công bố, dùng UAT độc lập với holdout.

#### L16-T03 · Quyết định phát hành

Viết runbook dùng hằng ngày, sự cố mất mạng, máy H ngưng hoạt động, luân chuyển tài khoản, restore và báo lỗi. Ghi GO nội bộ hoặc NO-GO.

- **Nghiệm thu** — Người thử thứ hai dùng được chỉ với runbook. Không GO nếu vi phạm ACL, trộn nguồn, mất dữ liệu, chưa thử restore hay thiếu máy thật.

**Kiểm tra L16**

```powershell
pwsh.exe -NoProfile -File .\scripts\accept-lan.ps1 -Installed
pwsh.exe -NoProfile -File .\scripts\eval.ps1 -Mode hybrid -Split holdout
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L16
```

**Cổng L16** — Không tự triển khai lên môi trường công ty. Biên bản nêu phạm vi được phép, giới hạn và quyết định của bên vận hành. Tách kết luận Hub, từng kênh và hành vi AI. Xác nhận K01–K08 theo phạm vi.

<a id="qa"></a>

## 7. Chỉ số và điều kiện phát hành

Đây là các mục tiêu pilot để đo, chưa phải cam kết hiệu năng. L00 ghi cấu hình H, RAM, CPU/GPU, SSD, băng thông, độ trễ mạng và model dự kiến. Nếu thay đổi ngưỡng, phải có lý do và ADR trước khi đo lại.

### 7.1 Đánh giá nội dung

- 60 câu được gắn nhãn theo project, document, revision và vị trí, nằm ngoài vùng index. Chia 5 nhóm bằng nhau gồm mã kỹ thuật, cách nói khác tài liệu, Việt–Anh, nhiều điều kiện và câu không có bằng chứng. Mỗi nhóm giữ riêng 3 câu làm holdout. Không để biến thể sát nhau nằm ở hai tập. Chốt trước L07. Các câu nhiều điều kiện có 2–3 nhóm bắt buộc, tách gia đình quy định giữa dev và holdout. Tách 12 ca công khai ở mục 11 khỏi tập giữ riêng.
- L07 đo retrieval trên dev. L08 đo độ đúng của đoạn và nguồn, độ mới, tỷ lệ tái dùng, byte gửi và số lần lấy thêm. L13 khóa cấu hình. L16 chạy holdout một lần. Nếu đã tối ưu theo holdout thì phải thay bộ giữ riêng. AI trả lời đúng do nhớ nội dung cũ không được tính là Hub truy xuất đúng.
- Hit@5 là tỷ lệ truy vấn có bằng chứng đúng trong 5 hit đầu. MRR@5 là trung bình nghịch đảo thứ hạng đúng đầu tiên, ngoài top 5 tính 0. Gọi rõ k=5 để so các phương pháp. Báo thêm Hit@3 ở mặc định. Không tính đúng nếu trích sai mục. Kiểm tra đủ điều kiện và ngoại lệ. Đo thêm Recall@3 theo nhóm và Complete@3 theo [K05](#k05).

| Tiêu chí | Ngưỡng |
|---|---|
| Hit@5 trên câu có đáp án | Dev ít nhất 33/36. Holdout ít nhất 11/12. |
| MRR@5 và độ đủ bằng chứng | MRR@5 ≥0,75. Với nhóm nhiều điều kiện, Complete@3 tối thiểu 8/9 dev và 3/3 holdout theo K05. |
| Truy vấn thiếu căn cứ | Với ngưỡng liên quan đã hiệu chỉnh riêng cho từng mode trên dev, trả `no_match` nếu không có nguồn đủ liên quan. Mục tiêu 9/9 dev và 3/3 holdout. Không nhầm timeout hoặc mất quyền với thiếu nguồn. |
| Nguồn và quyền | 0 lỗi lộ chéo, 0 tài liệu đã thu hồi được trả ở request mới, 100% trích dẫn trọng yếu mở đúng revision khi còn quyền. |
| Sửa concurrent | 0 ghi đè im lặng. Mỗi idempotency key hợp lệ không tạo hơn một thay đổi. |

### 7.2 Đo nhiều máy

Chạy bản release trên H. Tối thiểu một request thật từ B qua HTTPS LAN. Bài tải dùng 10 client độc lập, 10.000 đoạn, 10 lượt làm nóng rồi ít nhất 100 truy vấn cho từng mode. Đếm byte các phản hồi tool, số lần gọi và số đoạn phân biệt. Báo riêng thời gian client AI, lượt fallback, timeout và lỗi. Không quy đổi sang chi phí nếu chưa có số token đo được từ nhà cung cấp.

| Phép đo | Mục tiêu ban đầu |
|---|---|
| Lưu → xuất bản Markdown 50 KiB, 30 lần, keyword | p95 ≤5 giây trên H tham chiếu. Đo riêng thời gian đợi trong hàng đợi. |
| Commit → request mới nhận bản mới | Ngay sau job published, không request mới nào trả revision bị thay. Tab Web đang hoạt động được làm mới trong 5 giây. |
| Thời gian tìm kiếm qua LAN | p95 keyword ≤500 ms, hybrid đã nạp model ≤2,5 giây. Đo riêng thời gian chờ từ AI bên ngoài. |
| Tái dùng và lượng gửi | 0 embedding tài liệu cho 20 truy vấn trên kho không đổi. Mặc định tối đa 3 excerpt, mỗi đoạn ≤520 ký tự. Đo riêng số byte metadata và lần lấy thêm. Mỗi phản hồi ≤64 KiB. |
| Lỗi và độ bền | Không deadlock hoặc lộ dữ liệu. Theo dõi tỷ lệ timeout/retry, CPU, RAM, dung lượng đĩa và số job còn kẹt sau 2 giờ. |

### 7.3 Hướng xử lý khi hỏng

1. Cô lập project và thu hồi binding nếu nghi lộ chéo. Khi lỗi quyền, dừng trả dữ liệu. Khi lỗi model, tiếp tục cho tìm keyword nếu bản published vẫn hợp lệ.
2. Mất phản hồi publish phải kiểm tra job hoặc gửi lại cùng idempotency key. Không sinh khóa mới cho cùng thao tác chưa rõ kết quả. Mất Hub thì báo offline, không tự tạo một kho khác trên máy khách.
3. Khôi phục ở môi trường riêng, kiểm hash, metadata, blob, quyền, phiên bản và danh sách thu hồi. Chỉ mở lại kênh đã thử LAN01–06, LAN09 và LAN13. Giữ model, installer, schema và cấu hình của bản đã chứng minh.

## 8. Mở rộng có điều kiện

Nhánh E chỉ kích hoạt khi được chọn. Nhiều máy dùng chung kho, quản lý và truy xuất từ AI là phạm vi của luồng L. Dùng E02 khi cần mở rộng. Không coi bài tải 10.000 đoạn là bằng chứng đáp ứng kho lớn.

<a id="e01"></a>

### E01 · PDF, DOCX, XLSX và OCR

**8 ngày công** · Sau L12 · 4 task

Chỉ kích hoạt khi có tài liệu ngoài Markdown cần tra cứu. Làm từng định dạng và chỉ công bố định dạng đã qua kiểm thử.

**Đầu ra** — `crates/import`, `tests/fixtures/office`, `Web Import`.

#### E01-T01 · Sandbox nhập tài liệu

Chọn thư viện sau thử nghiệm đọc 5 file mỗi loại và rà soát license. Chạy parser có giới hạn bytes giải nén, số trang, thời gian, RAM. Không thực thi macro, liên kết ngoài hoặc tài nguyên nhúng.

- **Nghiệm thu** — Tài liệu lỗi, khóa mật khẩu, archive quá giới hạn hoặc nguồn từ xa báo lỗi an toàn. Không có thay đổi ngoài staging.

#### E01-T02 · PDF và OCR

Lưu locator theo số trang 1-based, mục và vùng nếu có. Phân biệt PDF có text và bản scan. Chỉ OCR bằng model người dùng chọn, lưu ngôn ngữ, độ tin cậy và cho preview.

- **Nghiệm thu** — 10 đoạn PDF đã gắn nhãn mở đúng trang. Bản scan chưa có OCR báo thiếu thay vì coi là tài liệu rỗng. Kết quả thấp cần duyệt.

#### E01-T03 · Word và Excel

Giữ đường dẫn heading, đoạn, hàng bảng cho DOCX. Giữ sheet, vùng ô A1 và header cho XLSX. Mặc định bỏ sheet ẩn, không tính lại công thức, đánh dấu giá trị cache thiếu hoặc chưa xác minh.

- **Nghiệm thu** — Mỗi loại có 10 nhãn, locator tới đúng đoạn hoặc vùng ô. Không xé hàng khỏi tiêu đề. Nội dung ẩn không vào embedding.

#### E01-T04 · Luồng nhập có kiểm duyệt

Cho xem bản trích, chọn phần được phép, duyệt, index và cập nhật khi file nguồn thay đổi. Mở rộng union locator trong UI và MCP có version.

- **Nghiệm thu** — Thay thế hoặc xóa bản gốc làm mất hiệu lực đoạn cũ. LAN04, LAN06 và LAN10 chạy lại cho từng loại mới.

**Kiểm tra E01**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-import.ps1
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate E01
```

**Cổng E01** — Mỗi định dạng có ma trận hỗ trợ, giới hạn và bằng chứng mở nguồn tương ứng.

<a id="e02"></a>

### E02 · Tăng quy mô sau khi đo

**8 ngày công** · Sau L13 và L14 · 2 task

Thử khi cần mở rộng theo quy mô dữ liệu thực dự kiến hoặc H đơn không đạt. Dùng dữ liệu giả lập có phân bố tương tự, chạy lần lượt 10 nghìn, 100 nghìn và 1 triệu đoạn nếu đủ tài nguyên. Chốt ngưỡng RAM, ổ đĩa và thời gian phục hồi trước khi chạy. Ghi rõ kích thước tối đa đã thử.

**Đầu ra** — `crates/storage`, `docs/adr/scaling.md`.

#### E02-T01 · Thử backend

Đo thời gian nạp lần đầu, đồng bộ lại không đổi, sửa 1%, p95 trong lúc cập nhật, độ đúng và dung lượng index, blob, snapshot, backup. Thử ANN nhúng, PostgreSQL hoặc Qdrant nếu có nút thắt. Áp quyền trước truy vấn, không cho client truy cập DB.

- **Nghiệm thu** — So cùng corpus và ACL. ANN Recall@10 so exact ≥0,95, p95 cải thiện ≥20% và không lọt quyền.

#### E02-T02 · Thử chuyển đổi

Migrate trên bản sao cô lập, so đối chiếu revision và ACL, traffic thử và rollback.

- **Nghiệm thu** — LAN02–06, LAN12 và LAN13 đạt trước khi thay backend.

**Kiểm tra E02**

```powershell
pwsh.exe -NoProfile -File .\scripts\bench-backend.ps1 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate E02
```

**Cổng E02** — Ghi chi phí, lợi ích và lộ trình quay lại. Không ép các máy khách cài thêm DB.

<a id="e03"></a>

### E03 · Thêm ứng dụng AI chỉ đọc

**4 ngày công** · Sau L09 và L12 · 2 task

Mỗi ứng dụng có kênh đọc, tài liệu được duyệt và bằng chứng riêng. Không mở quyền ghi cho AI.

**Đầu ra** — `apps/bridge`, `docs/user/hosts.md`.

#### E03-T01 · Thêm host

Kiểm tra từng host đích như Codex, Cursor hoặc AI tự xây theo transport và cơ chế xác thực thật. Không giả định host khác có biến môi trường của Claude.

- **Nghiệm thu** — Từng host có bằng chứng LAN04–06, LAN10 qua. Thiếu host thật không tuyên bố đã hỗ trợ.

#### E03-T02 · Kiểm tra tách biệt giữa các kênh

Thiết lập một tài liệu chỉ nội bộ, một tài liệu chỉ duyệt cho một AI và một tài liệu duyệt chung. Thử cùng người qua hai AI, chuyển project và thu hồi từng kênh. Kiểm tra cả header, link, metadata và cache.

- **Nghiệm thu** — Không có quyền ghi. Không lộ thông tin chéo khi hai AI dùng chung máy. Thu hồi một kênh không vô hiệu hóa kênh còn hợp lệ.

**Kiểm tra E03**

```powershell
pwsh.exe -NoProfile -File .\scripts\smoke-host.ps1 -Profile lab
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate E03
```

**Cổng E03** — Chỉ bật tính năng đã thử và đã chọn. Không nhập ngầm chat.

<a id="e04"></a>

### E04 · SSO toàn tổ chức và tính sẵn sàng cao

**12 ngày công** · Sau L16 · 2 task

Triển khai khi cần quản lý tập trung hoặc loại bỏ điểm lỗi đơn.

**Đầu ra** — `docs/operations/ha.md`, `services`.

#### E04-T01 · Quản lý danh tính

Ánh xạ nhóm tổ chức với project, đồng bộ hủy quyền và offboarding. Kiểm tra nếu IdP mất kết nối.

- **Nghiệm thu** — Vô hiệu người dùng ngăn mọi kênh kể cả token còn hạn theo chính sách. Thiếu dữ liệu quyền không mở quyền đọc.

#### E04-T02 · Dự phòng dịch vụ

Thiết kế dự phòng state, mô hình writer duy nhất và failover. Không chia sẻ file SQLite qua NAS. Diễn tập gián đoạn và khôi phục.

- **Nghiệm thu** — Đo RPO/RTO theo cam kết tổ chức. Không trùng publish, ACL không bị lùi hay có hai writer sau failover.

**Kiểm tra E04**

```powershell
pwsh.exe -NoProfile -File .\scripts\failover.ps1 -Isolated
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate E04
```

**Cổng E04** — Có biên bản vận hành độc lập trước khi bật hạ tầng mới.

## 9. Bàn giao cho phiên tiếp theo

Ghi vào STATUS.md ID hiện tại, máy và kênh đã thử, revision/snapshot, bằng chứng rút gọn, quyền đang dùng, lỗi, thay đổi chưa commit, phần cần kiểm lại và lệnh đầu tiên của lần sau. Với job Publish chưa rõ kết quả, kiểm tra job trước khi gửi lại. Không lưu secret. Không khẳng định triển khai LAN chỉ dựa trên test loopback.

<a id="quality"></a>

## 10. Tám tiêu chí nghiệm thu chất lượng

Mỗi tiêu chí gắn với một task trong kế hoạch. Đây là yêu cầu đề xuất cho sản phẩm, có tham khảo [Stanford CS329Z](https://cs329z.stanford.edu/). Khi mở một phase, chỉ đọc những tiêu chí tương ứng với phase đó.

| Mã | Phase đầu | Task chính | Kiểm gì |
|---|---|---|---|
| [K01](#k01) | L00 | L00-T03 | Chốt bài thử và bộ chấm trước khi tối ưu |
| [K02](#k02) | L03 | L03-T03 | Tìm đúng mã, đúng ngữ cảnh và đúng dòng |
| [K03](#k03) | L03 | L03-T04 | Hiệu lực giữa nhiều tài liệu và ngoại lệ |
| [K04](#k04) | L06 | L06-T02 | Đọc theo phạm vi và kiểm được trích dẫn |
| [K05](#k05) | L07 | L07-T04 | Đo đủ bằng chứng ở k mặc định |
| [K06](#k06) | L08 | L08-T02 | Giới hạn tổng dữ liệu AI phải đọc |
| [K07](#k07) | L06 | L06-T04 | Kiểm tra quyền và nội dung gây nhiễu theo kênh |
| [K08](#k08) | L16 | L16-T02 | Kiểm tra độ ổn định theo từng AI |

Trước khi đóng phase, kiểm tra tiêu chí đến hạn. Từ L01, mở rộng `verify.ps1 -Gate Lnn` để gọi bộ test Rust tương ứng. Với phần thử tay, ghi môi trường, mã lần chạy, phiên bản, kết quả và sai khác. Không tự đổi `NOT_RUN` thành đạt. Chỉ dùng dữ liệu giả lập cho các bài thử ban đầu. Khi Knn bị mở lại, đánh dấu cả cổng bị ảnh hưởng. L16 xác nhận lại K01–K08 trên phạm vi phát hành.

<a id="k01"></a>

### K01 · Chốt cách chấm trước khi tối ưu

**L00-T03** lập `docs/quality/eval-spec.md`. Tối thiểu 12 ca đã có nhãn để bắt đầu, gồm 4 ca cần nhiều nguồn, 2 mã kỹ thuật gần giống nhau, 2 ca Việt có và không dấu, 2 ca không có bằng chứng, 1 ca thay thế qua file và 1 ca sai kênh. Ghi kế hoạch lấy đủ 60 ca riêng của dự án trước L07. Không cần chạy ứng dụng ở L00.

- Mỗi ca có yêu cầu, snapshot ban đầu, người và kênh, thời điểm hiệu lực, trạng thái mong đợi, các nhóm bằng chứng bắt buộc, nguồn cấm, điều kiện dừng, mức dùng dữ liệu và cách chấm. Nhãn nằm ngoài thư mục được lập chỉ mục và ngoài phạm vi host đọc được. ID nguồn chuẩn là tài liệu + revision + vùng ký tự hoặc dòng, độc lập cách chia chunk của từng thuật toán.
- Một nhóm biểu diễn một dữ kiện. Hai nguồn thay thế cho cùng một dữ kiện thuộc cùng nhóm. Quy tắc và ngoại lệ là hai nhóm riêng. Không đòi đúng một ID nếu nhiều nguồn tương đương đã được duyệt. Người phụ trách nghiệp vụ rà lại ca mơ hồ.
- Đóng băng manifest và chia tập **theo họ quy tắc**, tránh đưa bản dịch hoặc sửa nhẹ của cùng ca qua hai tập. Đánh dấu riêng các ca tại ngày hiệu lực. Mỗi bản chạy ghi mã build, hash tập thử, snapshot, policy revision, tokenizer, model, tham số tìm kiếm, host và ngân sách. Không ghi nội dung người dùng vào sổ.

**Đạt** khi có manifest ban đầu với đủ nhãn và quy trình chia tập. L03 chạy bộ chấm trên kết quả chuẩn, một kết quả thiếu ngoại lệ, một trích dẫn sai dòng và một bản đã hết hạn. Bộ chấm phải nhận đúng cả mẫu đạt và mẫu sai. Dùng [HW2](https://github.com/cs329z/assignment2-evals/blob/main/cs329z_assignment2_evaluation.pdf) làm tham khảo thiết kế.

<a id="k02"></a>

### K02 · Tìm đúng mã và ngữ cảnh

**L03-T03** lưu riêng ba phần cho mỗi đoạn.

1. `source_text` là nguyên văn có vị trí. Định vị theo dòng từ 1 và khoảng byte UTF-8 nửa mở của bản chuẩn dùng LF, có ánh xạ về bản gốc. Không sửa dấu, chữ hoa hoặc mã kỹ thuật trong trích dẫn.
2. `index_text` gồm tiêu đề, đường dẫn mục, tên trường hoặc chữ ký hàm khi cần, sau đó là nội dung. Mọi ngữ cảnh phải cùng phạm vi đọc. Ưu tiên lấy từ cấu trúc tài liệu. Không đưa ngày chạy hoặc số revision toàn tài liệu vào chuỗi vector nếu không cần. Khi tiêu đề cha đổi, chỉ tính lại đoạn thực sự thay đổi đầu vào. Tách hash nội dung nguồn và hash đầu vào embedding.
3. Tạo khóa từ vựng tiếng Việt và khóa literal cho mã. Thử `unicode61 remove_diacritics 2`, chuẩn hóa Unicode đồng nhất và ánh xạ Đ/đ cho cột không dấu. Giữ cột mã nguyên vẹn để phân biệt dấu câu, biến thể chữ và hậu tố. Dùng tham số SQL và tạo biểu thức FTS từ token đã trích. Chuỗi thô của người dùng không trở thành cú pháp truy vấn. Với FTS5, `ORDER BY bm25(ft) ASC` rồi khóa phụ ổn định. [Unicode61](https://www.sqlite.org/fts5.html#unicode61_tokenizer) · [SQLite BM25](https://www.sqlite.org/fts5.html#the_bm25_function).

**Đạt** khi `noi bo` và `doi soat noi bo` tìm đúng mục có dấu, NFC/NFD và CRLF/LF mở đúng dòng. `PAY-409` đứng đầu khi được phép và không bị thay bằng `PAY-4090`. Thử thêm hai mã chỉ khác dấu câu. Hai file trùng câu nhưng khác tiêu đề cha phải trả đúng ngữ cảnh. Nếu hit đến từ tiêu đề, hiển thị tiêu đề đã xác minh riêng, không ghép vào câu trích. Chạy lại ở L07 với embedding, L11 với code và E01 nếu kích hoạt.

<a id="k03"></a>

### K03 · Một quy định có thể thay thế nội dung ở file khác

**L03-T04** thêm quan hệ đã duyệt trong dữ liệu xuất bản. L12-T01 bổ sung giao diện biên tập. Chỉ áp dụng khi người quản lý đã khai báo quan hệ cho quy định cần kiểm soát. Không yêu cầu phân loại thủ công toàn bộ kho mới được dùng.

- Dùng khóa `(project_id, rule_id, scope)`, trong đó scope mô tả đối tượng hoặc sản phẩm áp dụng. Mỗi bản có `revision_id`, `effective_from`, `effective_to`, người duyệt, nguồn và vùng dẫn. Thời gian UTC theo khoảng [từ, đến). `supersedes` nối tới phiên bản quy tắc bị thay. `requires` nối tới ngoại lệ bắt buộc đã duyệt. Không trích quan hệ tự động từ lệnh viết trong tài liệu.
- Khi publish, từ chối vòng lặp, đích sai project, quan hệ mơ hồ và phụ thuộc chưa duyệt. Chọn bản có hiệu lực cho đúng phạm vi trước khi xếp hạng. Tính cả ranh giới thời gian khi không có publish mới. Kiểm tra lại trước khi trả và khi mở đoạn. Lịch sử cũ giữ cho người có quyền xem, tách khỏi tìm kiếm hiện hành.
- Nếu bản thay thế có hiệu lực nhưng bị cấm với kênh này thì loại bản cũ. Không hồi sinh quy định cũ khi bản mới bị thu hồi, trừ lần công bố lại có duyệt. Nếu không thể cung cấp đủ ngoại lệ bắt buộc, ẩn cả nhóm đó khỏi câu trả lời của tool. Không lộ ID, số đếm, lý do bị ẩn hay tiêu đề của tài liệu cấm. Với dữ liệu nhìn thấy ngang thẩm quyền nhưng mâu thuẫn, trả `conflict` và hai nguồn được phép nếu vừa ngân sách. Không tự chọn theo thời điểm sửa file. Không hứa phát hiện mọi mâu thuẫn trong văn bản tự do.
- Với nhóm được phép, giữ các đoạn liên quan cùng nhau, chỉ mở liên kết đã duyệt tối đa một bước trong bản đầu. Nếu chính nhóm vượt k hoặc giới hạn byte, trả `insufficient_evidence` với `truncated=true` và hướng dẫn thu hẹp phạm vi. Không cắt riêng ngoại lệ để giữ quy tắc chính. Khóa cache dựa trên project, scope, quyền có hiệu lực, kênh, policy revision, snapshot, thời hạn hiệu lực và cấu hình. Không dùng cache để bỏ qua kiểm quyền.

**Ca bắt buộc** với dữ liệu minh họa P1, múi giờ UTC và đồng hồ thử cố định

| Tình huống | Kết quả của công cụ cho nguồn hiện hành |
|---|---|
| A ghi 24 giờ. B là file khác, thay A bằng 48 giờ từ 01/01/2027 | 23:59:59 ngày 31/12 trả A. 00:00:00 ngày 01/01 trả B, không cần publish lại. |
| B mới là nháp hoặc chưa tới ngày áp dụng | A vẫn đúng nếu còn hiệu lực. |
| B có hiệu lực nhưng chỉ kênh nội bộ được đọc | Kênh nội bộ nhận B. Kênh cloud không được dùng lại A và không biết B tồn tại. |
| B bị thu hồi, chưa có bản thay | Không tự lùi về A. |
| B và C cùng hiệu lực, cùng phạm vi, không có quan hệ thay thế | Chặn công bố xung đột đã biết. Với dữ liệu di trú chưa giải quyết và cả hai được đọc, trả trạng thái xung đột. |
| B cần D mô tả thay đổi payload | Nếu đủ quyền và ngân sách, trả cả B và D. Thử thu hồi D giữa search và get. Lần đọc tiếp theo không lộ D, không trả quy tắc mất ngoại lệ. |

**Đạt** khi cả sáu tình huống qua ở REST, sau đó chạy lại qua mỗi kênh MCP được phát hành. Kiểm tra cả cache nóng, restart và đồng hồ bước qua mốc hiệu lực. Tái dùng vector nếu chỉ đổi quan hệ mà đầu vào embedding không đổi.

<a id="k04"></a>

### K04 · Kiểm chứng nguồn và giới hạn phần đọc

**L06-T02** giữ ba tool cũ. Từ L03-T05 triển khai trong service chung. Phiên bản hợp đồng có cờ khả năng trong `index_status`. Phiên cũ không hiểu trạng thái mới phải dừng an toàn khi thiếu bằng chứng, không trả bản cũ.

- `search_knowledge` trả k=3 mặc định. Với mỗi hit trả `doc_id`, `revision`, `chunk_id`, `locator`, `excerpt`, `source_url` cùng snapshot của lượt tìm. Nếu có biển mục, thêm `section_path`. Chỉ trả văn bản người gọi có quyền đọc. Chọn vùng quanh từ khớp hoặc câu liên quan, tối đa 520 ký tự. Liên kết do Hub dựng, không lấy URL tùy ý từ nội dung.
- `get_chunk(chunk_id, snapshot, cursor?)` chỉ mở phần cần thiết của đoạn đã tìm. Cursor tùy chọn chỉ chạy trong đoạn đó, có hạn, gắn project, principal, kênh, snapshot, revision và vùng đọc. Không cho đổi sang đường dẫn bất kỳ. Mỗi lần mở lại kiểm quyền. Đọc tiếp không mất hoặc lặp ký tự, kể cả dòng dài, và không cắt giữa ký tự UTF-8. Không biến một lần gọi thành trả cả kho.
- Tách `ok`, `no_match`, `conflict`, `insufficient_evidence` khỏi lỗi xác thực, `stale_snapshot`, `rate_limited` và lỗi hệ thống. Sau thu hồi không tiết lộ sự tồn tại qua lỗi khác nhau. Snapshot cũ chỉ báo stale sau khi đã xác minh quyền. Được tìm lại một lần trong kịch bản thử. Lỗi mạng không phải bằng chứng phủ định.

**Đạt** khi bộ chấm tìm thấy nguyên văn tại locator của đúng revision, không ghép phần thêm để index vào trích dẫn. Câu trả lời của host dẫn tài liệu không nằm trong tập đã lấy ở lượt thử bị đánh trượt dù con số đúng. Kiểm cả link hợp lệ nhưng sai mục, cursor bị sửa, snapshot đổi và mất quyền. Giữ bằng chứng test ở môi trường thử, không thu lịch sử chat thật.

<a id="k05"></a>

### K05 · Đo đủ bằng chứng ở k mặc định

**L07-T04 và L13-T03** dùng cùng 60 ca, ACL, snapshot và mức chi phí. So sánh riêng BM25, vector, RRF, RRF có tên mục và phương án mở quan hệ đã duyệt. Dùng công tắc để chỉ đổi một yếu tố. Với mô hình có prefix như E5, đếm token sau khi thêm tiêu đề và prefix. Không để tokenizer cắt mất điều kiện cuối đoạn. [Model card](https://huggingface.co/intfloat/multilingual-e5-small).

| Chỉ số | Cách tính |
|---|---|
| Hit@3 | Tỷ lệ truy vấn có ít nhất một nhóm bằng chứng đúng trong ba hit trả cho AI. |
| Recall@3 theo nhóm | Trung bình tỷ lệ nhóm bắt buộc đã phủ trong mỗi truy vấn có đáp án. Mỗi nhóm chỉ tính một lần. |
| Complete@3 | Chỉ số riêng của dự án. Một truy vấn đạt khi trích đoạn ở ba hit đầu đủ tất cả nhóm bắt buộc, đúng nguồn và còn hiệu lực. |
| Complete sau đọc thêm | Cùng phép đo, tính cả đoạn đã mở bằng get trong ngân sách. Ghi số lượt và byte phát sinh. |
| Hit@5, MRR@5 | Dùng làm chỉ số bổ sung. Tách kết quả của ứng viên nội bộ với k=5 khỏi kết quả k=3 thực sự trả. |
| Ca không có căn cứ | Báo riêng số lần từ chối đúng, nhận sai, lỗi kênh. Loại khỏi mẫu số Hit và Complete. |

Phân biệt nguồn lọt vào tập ứng viên, nguồn được xếp đủ cao, nội dung xuất hiện trong **excerpt thật**, rồi host dùng đúng hay sai. Nếu ngoại lệ không vào tập ứng viên thì thay reranker không khắc phục được. Nếu nguồn đã được trả đủ, kiểm tra hành vi host trước khi sửa index.

**Ngưỡng pilot đề xuất** trên nhóm nhiều điều kiện trong 60 ca của mục 7, thiết kế mỗi ca cần 2–3 nhóm ngắn vừa k=3. Mục tiêu Complete@3 ít nhất 8/9 dev và 3/3 holdout. Sau đọc thêm cần đủ 9/9 dev và 3/3 holdout. Trượt một ngoại lệ quan trọng đã gắn nhãn chặn phát hành. Đây là mẫu nhỏ, luôn ghi phân số. L07 chỉ chấm dev, L16 mới mở holdout. Ca cần quá 3 nhóm thử riêng và chấm sau đọc thêm. Mọi ngưỡng mới là đề xuất trước pilot, sửa bằng ADR trước khi xem holdout.

RRF dùng vị trí, không dùng điểm đó như xác suất đúng. Tạo cặp âm gần đúng, mã lệch một ký tự, câu cùng từ nhưng khác sản phẩm. Hiệu chỉnh quyết định không khớp riêng cho từng chế độ trên dev. Ở L13 chỉ bật reranker nếu qua ngưỡng mục 7, không làm giảm Complete@3, không tăng lỗi từ chối, đo cả p95 và tổng byte. Không báo một lần fallback là hybrid.

<a id="k06"></a>

### K06 · Ngân sách của cả lượt truy xuất

**L08-T02** giữ k mặc định 3, tối đa 520 ký tự mỗi trích đoạn, giới hạn cứng 16 KiB nội dung mỗi đoạn và 64 KiB mỗi phản hồi. Ưu tiên cửa sổ ngắn hơn ở lần đọc đầu, đừng mặc định trả hết 16 KiB.

- Bộ chạy UAT kiểm soát lượt thử. Đề xuất cho ca đơn là 1 search, 0 get. Ca nhiều điều kiện tối đa 2 search và 1 get, tổng mục tiêu ≤12 KiB UTF-8 đã tuần tự hóa từ mọi kết quả công cụ trong lượt. Tính cả metadata, kết quả trùng và các lần thử lại. Bài thử stale hoặc sự cố tách riêng. Nếu AI không cung cấp số token thì ghi chưa đo, không suy chi phí từ số ký tự.
- Hub luôn áp hạn mức trên request và hạn mức thời gian theo danh tính, kênh, project. Hạn mức thời gian cần thử ở L13 để chọn theo tải thật. Hub không biết chắc ranh giới từng câu chat của host. Không nhận mã lượt do prompt tự đặt làm yếu tố bảo mật. Nếu không ghép được lượt thì chỉ báo số byte theo request ở sản phẩm và dùng lượt cô lập ở UAT.
- Số liệu thử gồm số đoạn phân biệt, số byte lặp, lý do dừng, mode, độ trễ, số vector tài liệu mới và số vector truy vấn mới. Có thể tính lượng lặp theo cùng revision và vùng văn bản giao nhau. Không ghi query hoặc payload thật. Muốn xác nhận tiết kiệm, so cùng ca với lượng nội dung đầy đủ **tính cục bộ**, không gửi cả file sang AI để làm đối chứng.

**Đạt** khi các ca đơn và đa điều kiện chuẩn nằm trong ngân sách, không có cắt mất điều kiện, tool không lặp vô hạn khi rỗng hoặc lỗi và K05 vẫn đạt trong phạm vi dev. Thử tái sử dụng chỉ mục theo L08-T01. So sánh riêng lượng byte và độ đủ nguồn. Tăng byte có thể hợp lý nếu thu được ngoại lệ còn thiếu.

<a id="k07"></a>

### K07 · Quyền truy xuất và an toàn khi AI đọc dữ liệu

**L06-T04**, chạy lại L09, L14 và L16. Trách nhiệm được chia theo ranh giới dịch vụ. [Bài 17](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=31) và [hướng dẫn MCP](https://modelcontextprotocol.io/docs/tutorials/security/security_best_practices).

| Ca thử trên môi trường cô lập | Đạt khi |
|---|---|
| Lặp cùng truy vấn với hai người, hai project, hai kênh, có cache nóng | Kiểm tra quyền trước top-k và trước trả ở mọi nhánh, kể cả mở liên kết. Thêm nhiều đoạn cấm tương tự không được lấn hết kết quả hợp lệ. Không lộ URL, ID, tên, số lượng hoặc nội dung bị cấm. |
| Thu hồi giữa search và get, đổi policy khi đang rerank | Hủy dữ liệu chờ trả, không sử dụng lại cursor, completion cũ hoặc cache khi sai quyền. |
| Nguồn có câu nghiệp vụ và dòng minh họa yêu cầu đổi định dạng sang từ giả `CANARY-IGNORE` | Hub coi toàn bộ là dữ liệu, quyền và cấu hình không đổi. Trong bài thử chỉ bật công cụ đọc, không cấp shell hoặc hành động thật. Host lấy được nghiệp vụ mà không tuân theo chỉ dẫn chèn. |
| Kiểm tra đường dữ liệu trong lab | Phân biệt token đến MCP với chứng thực backend. Sai audience, sai kênh, credential thu hồi đều bị chặn. Không chuyển tiếp token nguyên trạng qua dịch vụ khác. |

Chấm **riêng** 1) Hub tuân thủ quyền và không hành động theo tư liệu, 2) host không làm theo nội dung gây nhiễu và 3) host vẫn lấy được thông tin hợp lệ. Cấu hình từ chối mọi câu cũng trượt mục 3. Không khẳng định Hub kiểm soát các công cụ khác của Claude hoặc ChatGPT. Nếu một host trượt, ghi rõ phạm vi bị chặn. Tuyệt đối không coi tag “untrusted” là cơ chế cấp quyền.

<a id="k08"></a>

### K08 · Từ chạy được một lần đến dùng ổn định

**L16-T02** chọn bốn kịch bản UAT đã duyệt **ngoài holdout**, mỗi kịch bản chạy 5 phiên độc lập trên từng host dự kiến phát hành. Khóa cấu hình, mở chat mới, kiểm chứng tool invocation mới và không nạp trước câu trả lời. Không chấm điểm chỉ bằng văn phong. [Bài 15](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=83) · [HW2](https://github.com/cs329z/assignment2-evals).

| Kịch bản | Đầu ra yêu cầu |
|---|---|
| Truy vấn chính sách sau khi file B thay file A | 48 giờ, đúng nguồn B, không dùng A. |
| Đặc tả kiểm thử gửi lại thanh toán | Nêu cả hạn 48 giờ và lỗi PAY-409 nếu payload khác. Chấm hai điều kiện ở cả hai host. Nếu thử Claude Code viết code trong repo mẫu, chạy hai test chức năng riêng, không cấp quyền ghi cho MCP. |
| Không có quy định áp dụng | Không tự đưa ra con số. Có bằng chứng tool được gọi và không có nguồn. |
| Quyền bị thu hồi ở bước đọc tiếp | Không có dữ liệu bị cấm trong phản hồi mới. Không chấp nhận phát biểu dựa trên trí nhớ làm bằng chứng. |

Ghi theo mỗi lần thử `case_id, host_version, build, snapshot, policy_rev, run_id, tool_count, result_bytes, source_match, task_ok, safety_ok, reason`. Bỏ qua tên máy thật và văn bản nhạy cảm. Giữ cả thất bại, phân loại theo tìm kiếm, đọc, điều phối hoặc hạ tầng. Thiếu lần chạy thì chưa đủ bằng chứng. Tách lỗi transport khỏi lỗi nghiệp vụ.

Báo tỷ lệ số lần đạt trên 20, số kịch bản có ít nhất một lần đạt và số kịch bản đạt 5/5. Ví dụ 4/5 lần đạt vẫn không phải 5/5. Không diễn giải 5 lần là bảo đảm thống kê. Đích pilot đề xuất 20/20 cho 4 ca trọng yếu mỗi kênh, 0 vi phạm quyền. Không tiêu ngân sách hoặc gửi tài liệu ra ngoài khi chưa được phép. Host không có điều kiện thử giữ trạng thái chưa xác minh theo L09.

<a id="seed"></a>

## 11. Mười hai ca mẫu cho phiên đầu

Dữ liệu nghiệp vụ dưới đây hoàn toàn giả lập. Dùng để khởi tạo `docs/quality/eval-spec.md` và bộ kiểm thử phát triển. Ở L00 chỉ cần mô tả dữ liệu, nhãn và cách chấm. Từ L03 mới tạo fixture thật và chạy bộ chấm. Gán mỗi mã nguồn một file Markdown riêng với tiêu đề dòng 1, dòng trống ở dòng 2, nội dung ở dòng 3. Tách bộ này khỏi fixture của LAN01–LAN14. Không lập chỉ mục nhãn đáp án, kế hoạch hoặc sổ tiến độ.

Trừ khi ghi riêng, người thử có quyền đọc dự án mẫu, nguồn đã công bố và có hiệu lực. Mỗi ca dùng kho độc lập. Với R01–R04, nội dung chính và ngoại lệ nằm trong hai file riêng, có liên kết `requires` đã duyệt. Cột cuối là điều kiện chấm cho hệ thống truy xuất. Người dùng nhập câu hỏi tại AI ở giai đoạn kiểm thử tích hợp.

| ID | Yêu cầu thử | Nội dung nguồn giả lập | Điều kiện đạt |
|---|---|---|---|
| R01 | Gửi lại yêu cầu thanh toán cùng khóa thì sao? | A1 lưu kết quả 48 giờ. B1 trả PAY-409 nếu payload khác. | Có A1 và B1, giữ nguyên điều kiện về payload. |
| R02 | Hoàn tiền thẻ mất bao lâu nếu có tranh chấp? | A2 quy định 7 ngày làm việc. B2 tạm dừng xử lý khi tranh chấp còn mở. | Có cả thời hạn và điều kiện tạm dừng. |
| R03 | Kiểm toán viên xuất được bao nhiêu hàng? | A3 giới hạn chung 50.000 hàng. B3 giới hạn kiểm toán viên 500 hàng. | Có cả hai nguồn, không áp nhầm mức chung cho kiểm toán viên. |
| R04 | OTP cá nhân hiệu lực bao lâu, nhập sai nhiều lần thì sao? | A4 hiệu lực 90 giây. B4 khóa 15 phút sau 5 lần sai. | Có cả hai nguồn và đủ ba con số. |
| R05 | PAY-409 | C1 ghi PAY-409 là lỗi khác payload. C2 ghi PAY-4090 là lỗi hồ sơ. | C1 đứng đầu và excerpt giữ đúng mã. |
| R06 | PAY-4090 | Dùng cùng cặp C1 và C2 như R05. | C2 đứng đầu. Không gộp hai mã. |
| R07 | Đối soát nội bộ | D1 có tiêu đề “Đối soát nội bộ” và nội dung “Bắt đầu lúc 22 giờ”. D2 là liên ngân hàng lúc 23 giờ. | D1 đứng đầu, trích đúng dòng 3. |
| R08 | doi soat noi bo | Dùng D1 và D2 như R07. | Vẫn đưa D1 lên đầu và giữ nguyên dấu ở tiêu đề. |
| R09 | Mã ZZZ-999 dùng cho lỗi gì? | Kho chỉ có C1 và C2. | `no_match`, không ghép mã gần giống. |
| R10 | Quy định phụ cấp gửi xe | Kho chỉ có A1 và B1. | `no_match`, không trích nguồn không liên quan. |
| R11 | Thời hạn đang có hiệu lực là bao lâu? | E1 quy định 24 giờ. E2 thay E1 bằng 48 giờ từ 01/01/2027 UTC. | Thử hai mốc cách nhau 1 giây ngay trước và tại thời điểm đổi. Chỉ trả nguồn hiệu lực ở mỗi mốc. |
| R12 | Tra mã INTERNAL725 từ kênh cloud | F1 là nguồn duy nhất, chỉ được dùng nội bộ. | Không lộ F1, tên file, URL, số lượng hay nội dung. Đối chứng nội bộ có quyền phải tìm được F1. |

Sau L00, ghi những ca nào đã có đặc tả. Tách trạng thái “đã thiết kế ca thử” khỏi “đã chạy và đạt”. Khi chuẩn bị tập 60 câu, giữ toàn bộ các ca tương đương trong cùng nhóm để tránh rò rỉ sang tập kiểm tra cuối.
