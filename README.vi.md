<a id="top"></a>

<div align="center">

[English](README.md) · [简体中文](README.zh-CN.md) · **Tiếng Việt**

# RAG Studio LAN

**Một kho tri thức cho mỗi dự án. Cả đội hỏi trong Claude Code<br>và tra cùng phiên bản tài liệu đã được duyệt.**

[![Trạng thái: đang phát triển](https://img.shields.io/badge/tr%E1%BA%A1ng%20th%C3%A1i-%C4%91ang%20ph%C3%A1t%20tri%E1%BB%83n-orange)](docs/implementation/STATUS.md)
![Nền tảng: Windows](https://img.shields.io/badge/n%E1%BB%81n%20t%E1%BA%A3ng-Windows-0078D4)
![Hub: Rust](https://img.shields.io/badge/hub-Rust-B7410E)
![Tìm kiếm: SQLite FTS5 + vector](https://img.shields.io/badge/t%C3%ACm%20ki%E1%BA%BFm-SQLite%20FTS5%20%2B%20vector-003B57)
![Kết nối AI: MCP](https://img.shields.io/badge/k%E1%BA%BFt%20n%E1%BB%91i%20AI-MCP-6E56CF)
![Studio: không chat](https://img.shields.io/badge/studio-kh%C3%B4ng%20chat-555555)

[Tổng quan](#overview) · [Cách hoạt động](#how) · [Kết quả đo](#results) · [Chạy thử](#run) · [Lộ trình](#roadmap) · [Đóng góp](#start) · [Tài liệu](#docs)

</div>

> [!IMPORTANT]
> **Đang phát triển, chưa có bản cài đặt và chưa đạt MVP.** Trạng thái ngày 2026-12-27.
>
> - ✅ **Đã đạt cổng ([L00](PLAN.md#l00)–[L03](PLAN.md#l03)):** môi trường Windows, Hub Rust và giao diện Web dùng chung, HTTPS với người dùng và phân quyền, tài liệu có phiên bản (nháp, công bố, rút lại) và tìm kiếm BM25. Tiêu chí [K02](PLAN.md#k02) và [K03](PLAN.md#k03) đạt ở mức tìm theo từ khóa.
> - 🧪 **Đã code, chờ thử trên máy thật ([L04](PLAN.md#l04)–[L14](PLAN.md#l14)):** hai máy đọc và sửa qua Web, ghép thiết bị AI với REST chỉ đọc, `rag-mcp` cung cấp 3 công cụ chỉ đọc qua MCP stdio cho Claude Code, embedding và tìm kiếm hybrid có xếp hạng lại chạy trên Hub, tái sử dụng chỉ mục cùng trang Chỉ mục và giới hạn dữ liệu AI phải đọc, chính 3 công cụ đó qua HTTPS với đăng nhập OAuth, ứng dụng Windows tùy chọn để ghép máy và nối thư mục với Claude Code, gửi nháp từ thư mục, gồm cả mã nguồn TypeScript và JavaScript, quy định có ngày hiệu lực được duyệt, cùng lịch sử và khôi phục phiên bản, cách chia lượt và giới hạn thời gian khi nhiều người hỏi cùng lúc, và sao lưu mã hóa kèm bước khôi phục có đối chiếu quyền trước khi ai đăng nhập được. Kiểm thử tự động đạt trên một máy qua loopback. Các cổng này chờ tới khi có máy Hub, máy khách và Claude Code thật trên máy B.
> - 🎯 **Bản đầu chỉ hỗ trợ Claude Code.** Phần Hub dành cho ChatGPT đã có code và tắt theo mặc định. Phần này chưa thử với ChatGPT thật và không thuộc bản đầu.
> - ⏳ **Tiếp theo:** thử trên máy thật [MVP LAN](docs/uat/lan-mvp.md), [ứng dụng Windows](docs/uat/desktop.md), [nháp từ thư mục](docs/uat/folder-sync.md), [quy định, lịch sử](docs/uat/knowledge.md), [nhiều người cùng lúc](docs/uat/load.md) và [khôi phục khi mất máy H](docs/uat/recovery.md), rồi tới bộ cài cho Hub và máy khách Windows ([L15](PLAN.md#l15)). Xem [lộ trình](#roadmap) và [tiến độ thực tế](docs/implementation/STATUS.md).

<a id="overview"></a>

## 🧭 RAG Studio là gì?

RAG Studio tập trung tài liệu và chỉ mục trên **một máy chủ Windows trong mạng nội bộ**. Người biên tập chỉ cần công bố thay đổi một lần. Khi đồng nghiệp mở phiên chat mới, AI tra phiên bản đang có hiệu lực, kèm nguồn và số dòng, mà không ai phải đính kèm lại cả bộ tài liệu.

Ba máy, ba vai trò:

| 📝 Máy A · Người biên tập | 🖥️ Máy H · Hub | 💬 Máy B · Người dùng AI |
|---|---|---|
| Sửa nháp và công bố trên trình duyệt. Có thể gửi các file được chọn trong thư mục thành nháp bằng ứng dụng Windows tùy chọn. | Windows Service viết bằng Rust, giữ tài liệu, phiên bản, quyền, chỉ mục và embedding. | Hỏi trong **Claude Code**. AI gọi công cụ chỉ đọc trên Hub. Có ứng dụng Windows tùy chọn giúp cài đặt kết nối. |
| Không cần DB, model hay SDK. | Máy duy nhất mở cơ sở dữ liệu. | Không cài DB, model và không lập chỉ mục lại tài liệu. |

| ✅ RAG Studio làm | ❌ RAG Studio không làm |
|---|---|
| Quản lý project, nguồn, phiên bản, chỉ mục, kết nối AI, quyền và hoạt động. | Có ô chat, mục Hỏi đáp hay tự sinh câu trả lời. Bạn hỏi ngay trong ứng dụng AI. |
| Trả file và đoạn khớp khi tìm trong thư viện. | Sao chép kho tri thức xuống từng máy. |
| Mặc định đưa AI tối đa 3 trích đoạn ngắn, mỗi đoạn kèm nguồn và dòng. | Gửi cả file cho AI. |

<a id="problem"></a>

## 🤔 Vì sao cần một Hub dùng chung?

| | Khi không có Hub | Với RAG Studio *(theo thiết kế)* |
|---|---|---|
| **Chia sẻ** | Mỗi người đính kèm file vào từng phiên chat mới. | Người biên tập công bố một lần. Mọi phiên chat mới đọc bản đang hiệu lực. |
| **Độ mới** | Bản cũ nằm rải rác trong các phiên chat và máy cá nhân. | Mỗi tài liệu có một bản published. Nháp chỉ người biên tập thấy. |
| **Lượng ngữ cảnh** | Dán cả file vào prompt. | Mặc định tối đa 3 trích đoạn ngắn, kèm nguồn, phiên bản và dòng. |
| **Lập chỉ mục** | Mỗi người hoặc công cụ tự lập chỉ mục riêng. | Hub lập chỉ mục một lần và dùng lại giữa các phiên. |
| **Quyền truy cập** | Ai có file đều dán được đi bất cứ đâu. | Người dùng, thiết bị, kênh AI và project được kiểm ở mỗi lần gọi. |

<a id="how"></a>

## ⚙️ Cách hoạt động

Trong kiến trúc [Retrieval-Augmented Generation](https://arxiv.org/abs/2005.11401), khâu truy xuất cung cấp căn cứ cho khâu sinh câu trả lời. **RAG Studio đảm nhiệm việc quản lý và truy xuất. Người dùng hỏi và nhận câu trả lời ngay trong ứng dụng AI.**

### Toàn cảnh hệ thống

Ba máy, một Hub. Nét liền là phần đã có code. Nét đứt là đường dành cho ChatGPT ([L09](PLAN.md#l09)), không thuộc bản đầu: phần Hub đã có và đã thử trong lab, nhưng chưa có ChatGPT, tunnel hay máy chủ đăng nhập thật nào dùng đường này.

![Máy A và máy B gọi một Hub trong LAN qua HTTPS. Hub kiểm quyền ở một cổng chung, giữ tài liệu và chỉ mục trong SQLite. Embedding và reranker chạy trong Hub. Ứng dụng rag-studio.exe là tùy chọn: trên máy A nó gửi file được chọn thành nháp, trên máy B nó ghép máy và nối thư mục; Claude Code đọc kho qua rag-mcp.exe, không qua ứng dụng. ChatGPT Web gọi MCP qua HTTPS và mỗi người đăng nhập ở máy chủ của tổ chức; đường này nằm ngoài bản đầu và chưa thử với dịch vụ thật.](docs/assets/diagrams/system.vi.png)

### Từ công bố đến câu trả lời

![Người biên tập công bố bản mới. Đồng nghiệp hỏi Claude Code, công cụ chỉ đọc lấy tối đa 3 trích đoạn từ Hub, AI trả lời kèm trích dẫn.](docs/assets/diagrams/ask.vi.png)

### Khi một người sửa tài liệu

![Nháp thành job queued, indexing, validating rồi published. Từ validating, job có thể kết thúc ở conflict, cancelled hoặc failed. Người yêu cầu và quản trị project hủy được job ở mọi bước trước published. Conflict và hủy đều mở lại nháp.](docs/assets/diagrams/publish.vi.png)

1. **Công bố bản chuẩn.** Nháp vẫn chỉ dành cho người có quyền biên tập. Nếu tệp mới thay quy định 24 giờ bằng 48 giờ, quan hệ `supersedes` xác định quy định nào có hiệu lực tại thời điểm tra cứu. Lượt công bố chưa xong thì hủy được: bản đang công bố giữ nguyên và nháp mở lại.
2. **Giữ ngữ cảnh, bảo toàn nguyên văn.** Hub chia theo đề mục hoặc ký hiệu trong mã nguồn. Nội dung dùng để tìm có thêm đường dẫn mục. Phần trích dẫn giữ nguyên câu gốc và vị trí. Cách làm này vận dụng ý tưởng [Contextual Retrieval](https://www.anthropic.com/engineering/contextual-retrieval) bằng cấu trúc tài liệu sẵn có.
3. **Chỉ xử lý phần thay đổi.** Hub so sánh nội dung đầu vào và cấu hình tạo vector để dùng lại những đoạn còn hợp lệ. Mở phiên chat mới không phải lý do lập chỉ mục lại tài liệu. Việc đổi quyền có hiệu lực độc lập với việc tính vector. Trang **Chỉ mục** cho biết mỗi đợt tạo mới và dùng lại bao nhiêu đoạn; quản trị project có thể bấm đồng bộ tại đó ([kết quả đo](#reuse)).

### Khi quy định thay đổi

![Người sửa viết nháp và đề xuất hồ sơ; quản trị project duyệt xong mới công bố được. Hub tự đưa quy định vào hiệu lực đúng thời điểm và ngừng trả bản bị thay. Bản cũ nằm trong lịch sử và có thể thành nháp mới. Thu hồi một quy định không làm bản cũ quay lại.](docs/assets/diagrams/rules.vi.png)

Phần lớn tài liệu không cần thêm bước nào: công bố xong là cả nhóm tìm thấy. Quy định có người phụ trách, có ngày áp dụng hoặc thay một tài liệu khác thì có thêm **hồ sơ**.

1. **Người sửa đề xuất, quản trị project duyệt.** Hồ sơ ghi người phụ trách, nguồn, thời gian hiệu lực, tài liệu bị thay và ngoại lệ bắt buộc. Tài liệu tạo từ mẫu chỉ công bố được sau khi hồ sơ được duyệt.
2. **Hub tự chuyển đúng ngày.** Quy định mới có thể công bố trước. Hub vẫn trả bản cũ cho tới thời điểm đó, rồi chỉ trả bản mới.
3. **Lịch sử giữ mọi bản đã công bố.** Người sửa thấy ai đổi dòng nào. Khôi phục nội dung cũ sẽ tạo một nháp, và công bố nháp đó thêm bản kế tiếp. Quyền xem và chia sẻ giữ như hiện nay.
4. **Lỗi đã xác minh trở thành tài liệu.** Ghi chú lỗi phải nêu nguồn đã đối chiếu và test liên quan. AI chỉ tìm thấy ghi chú sau khi nó được duyệt và công bố. Hub không lưu câu hỏi hay hội thoại.

Hub không biết nội dung có đúng với nguồn hay không. Người duyệt kiểm tra điều đó.

[Hướng dẫn](docs/user/knowledge.md) · [Thiết kế](docs/adr/0014-knowledge-profiles.md)

### Khi tài liệu nằm trong thư mục

![Ứng dụng trên máy A xem trước thư mục mà không gửi gì. Người biên tập chọn từng file, ứng dụng kiểm lại quy tắc rồi so với Hub. Nếu Hub không đổi thì file thành nháp, nếu đã đổi thì ứng dụng hỏi. Chỉ con người công bố, trên trang Web.](docs/assets/diagrams/sync.vi.png)

Editor có thể tiếp tục viết bằng trình soạn thảo quen thuộc và để ứng dụng Windows tùy chọn gửi file lên Hub thành nháp.

1. **Bạn chọn từng file.** Phần xem trước chỉ đọc thư mục trên máy bạn và nêu lý do cho mỗi file bị loại. File xuất hiện sau đó phải chờ bạn chọn.
2. **Chỉ gửi nháp.** Ứng dụng dùng một quyền riêng. Quyền này so sánh và lưu được nháp, nhưng không đọc hay công bố được tài liệu, và AI không dùng được. Bạn xem lại và công bố trên Web.
3. **Không ghi đè im lặng.** Nếu Hub có bản khác, ứng dụng hỏi bạn. Ở nhánh Git khác, ứng dụng dừng gửi. Sau khi bạn gỡ kết nối, ứng dụng không gửi gì nữa, kể cả khi lúc đó đang mất mạng.
4. **Mã nguồn giữ đúng vị trí.** TypeScript và JavaScript được chia theo hàm, lớp và phương thức. AI nhận được file, số dòng và commit Git của bản đã công bố.

[Hướng dẫn](docs/user/folder-sync.md) · [Thiết kế](docs/adr/0013-folder-sync.md)

### Khi một người khác hỏi AI

![Hub xác định phạm vi được đọc và quy định hiệu lực trước, rồi mới tìm bằng BM25 và vector, gộp và xếp hạng lại, gom ngoại lệ và kiểm lại quyền trước khi trả.](docs/assets/diagrams/retrieval.vi.png)

1. **Xác định phạm vi trước.** Hub lọc theo người, project, tài liệu, kênh AI và bản có hiệu lực *trước khi* xếp hạng. Một bản mới bị giới hạn quyền không khiến bản cũ tự có hiệu lực trở lại.
2. **Tìm bằng hai cách.** BM25 ưu tiên từ khóa và mã hiếm như `PAY-409`. Vector giúp tìm khi người dùng diễn đạt khác tài liệu. [Reciprocal Rank Fusion](https://research.google/pubs/reciprocal-rank-fusion-outperforms-condorcet-and-individual-rank-learning-methods/) gộp hai danh sách theo thứ hạng, rồi reranker chấm lại 10 đoạn đầu ([kết quả đo](#hybrid)). Khi chưa có model, Hub chỉ tìm bằng từ khóa. Khi reranker không kịp trả lời, Hub giữ thứ tự RRF và kèm cảnh báo.
3. **Trả nguồn có thể kiểm chứng.** Hub giữ quy tắc và ngoại lệ bắt buộc đi cùng nhau, kiểm lại quyền trước khi gửi. Nếu cả nhóm vượt ngân sách, công cụ báo thiếu căn cứ. Khi một ngoại lệ bị cấm, Hub ẩn cả nhóm và không tiết lộ tài liệu bị cấm.

| Công cụ MCP (có từ L06) | Khi AI cần gọi |
|---|---|
| `search_knowledge` | Tìm bằng chứng. Mặc định tối đa 3 trích đoạn, mỗi đoạn tối đa 520 ký tự. Kết quả có `partial` nghĩa là đoạn gốc còn dài hơn trích đoạn. |
| `get_chunk` | Đọc tiếp một kết quả `partial` khi còn thiếu điều kiện hoặc ngoại lệ, có kiểm tra lại quyền và phiên bản. |
| `index_status` | Kiểm tra độ mới của chỉ mục hoặc chẩn đoán tình trạng kết nối. |

**Hai đường vào, một bộ công cụ.** Claude Code gọi công cụ qua `rag-mcp` bằng stdio. Ứng dụng AI đăng nhập bằng OAuth, chẳng hạn ChatGPT, gọi MCP của Hub qua HTTPS. Đường HTTPS tắt cho tới khi người vận hành cấu hình máy chủ đăng nhập. Người vận hành cũng liên kết danh tính đăng nhập của từng người với tài khoản trên Hub, còn mỗi người tự cho phép ứng dụng AI đọc từng project ở trang **Kết nối AI**. Quyền này có hạn 30 ngày và thu hồi được bất cứ lúc nào tại đó. [Thiết kế](docs/adr/0003-oauth.md)

**Ứng dụng Windows tùy chọn.** `rag-studio.exe` giúp cài đặt kết nối trên máy khách: kiểm tra chứng chỉ của Hub, ghép máy, nối một thư mục với Claude Code và thu hồi quyền. Trang Web và `rag-bridge.exe` làm được việc này khi không có ứng dụng. Với Editor, ứng dụng còn gửi nháp từ thư mục. Nối AI với một thư mục không làm file nào trong đó được gửi đi. Ứng dụng không sửa và không lưu tài liệu. AI không đọc kho qua ứng dụng, nên đóng ứng dụng thì Claude Code vẫn đọc được. [Hướng dẫn](docs/user/desktop.md) · [Thiết kế](docs/adr/0012-desktop-app.md)

### Khi nhiều người hỏi cùng lúc

![Hub kiểm quyền, rồi cho mỗi người 2 câu chạy và 6 câu chờ. Câu chờ quá 3 giây hoặc chạy quá 10 giây nhận mã lỗi riêng, khác với không có tài liệu. Hub ước tính trước thời gian xếp hạng lại; câu không kịp được trả theo thứ tự RRF kèm cảnh báo.](docs/assets/diagrams/load.vi.png)

1. **Chia lượt theo người, không theo máy.** Mỗi người có 2 câu chạy và 6 câu chờ. Ai mở nhiều câu cùng lúc thì chỉ chiếm chỗ của chính mình, không chiếm chỗ của người khác.
2. **Hub bận thì nói rõ là bận.** Câu chờ quá 3 giây hoặc chạy quá 10 giây nhận mã lỗi riêng, không bao giờ là “không có tài liệu”. Client rời đi thì Hub dừng việc đang làm cho câu đó.
3. **Chỉ xếp hạng lại khi còn kịp.** Hub ước tính trước thời gian xếp hạng lại. Câu không kịp được trả ngay theo thứ tự RRF, kèm cảnh báo.
4. **Quản trị thấy thời gian đi vào đâu.** Trang **Đo lường** cho biết mỗi bước mất bao lâu, lượt nào lùi về từ khóa và lượt nào lỗi. Số liệu không chứa câu hỏi hay tên người.

[Hướng dẫn](docs/user/measurements.md) · [Thiết kế](docs/adr/0015-load-and-limits.md)

### Khi mất máy H

![Trong lúc mọi người vẫn làm việc, Hub chép kho của một thời điểm, kiểm từng trang và từng nội dung, rồi niêm phong bằng một khóa không mở lại được. Bản sao lưu và file quyền được cất ở nơi thứ hai. Khi mất máy H, máy thay thế mở bản sao lưu bằng khóa khôi phục và so quyền với một trong ba nguồn: ổ đĩa của H cũ, file quyền hoặc không còn gì. Quyền chỉ hẹp đi. Trừ khi còn ổ đĩa cũ, một người phải duyệt trước khi Hub mở lại.](docs/assets/diagrams/recovery.vi.png)

1. **Sao lưu không làm gián đoạn ai.** Hub chép kho của một thời điểm trong lúc mọi người vẫn đọc và công bố. Hub kiểm từng trang và từng nội dung trước khi niêm phong. Nếu có một nội dung hỏng thì không tạo bản mới và các bản cũ được giữ nguyên.
2. **Máy H không mở được bản sao lưu của chính nó.** Khóa trên H chỉ niêm phong. Khóa khôi phục phải cất ở nơi khác, và thiếu khóa đó thì không đọc được bản sao lưu nào.
3. **Khôi phục thì đối chiếu quyền trước.** Bản sao lưu luôn cũ hơn hiện tại, nên bước khôi phục cần ổ đĩa của H cũ hoặc file quyền mà H cần xuất vài phút một lần. Quyền đã thu hồi tới thời điểm đó vẫn bị thu hồi. Thiếu cả hai thì Hub không biết điều gì đã đổi: mọi quyền chờ người duyệt và mọi mật khẩu phải đặt lại.
4. **Người phụ trách máy H tự đặt lịch.** Sao lưu, khôi phục và duyệt quyền là lệnh chạy trên chính máy đó, không có trang Web hay API nào. RAG Studio không tự đặt lịch thay bạn.

[Hướng dẫn vận hành](docs/operations/recovery.md) · [Thiết kế](docs/adr/0016-backup-and-restore.md)

<details>
<summary><b>Sơ đồ chi tiết: ghép thiết bị, crate Rust, mô hình dữ liệu</b></summary>

**Ghép thiết bị và thu hồi.** Mã ghép không đủ để lấy quyền: máy B còn phải giữ bí mật riêng và người dùng phải xác nhận trên Web. Trên máy B, việc này chạy bằng lệnh `rag-bridge` hoặc trong ứng dụng Windows. Gửi nháp từ thư mục cần một mã riêng và chỉ Editor tạo được mã đó.

![Người dùng xin mã, máy B nhận mã, người dùng xác nhận, máy B đổi lấy token chỉ đọc. Sau khi thu hồi, lượt gọi kế tiếp bị từ chối.](docs/assets/diagrams/pairing.vi.png)

**Các crate Rust.** Máy khách không chứa code Hub, cơ sở dữ liệu hay model. Ứng dụng Windows dùng lại mã của `rag-bridge`. Hai bên dùng chung máy chủ công cụ (`rag-mcp-tools`), bộ phân tích mã nguồn (`rag-parser`) và quy tắc về đường dẫn, khóa (`rag-core`).

![Hub gồm rag-hub, mcp-http, models, documents, search, auth, index, backup và store. Client gồm rag-mcp, rag-bridge và ứng dụng tùy chọn (rag-desktop, rag-desktop-core, rag-sync), chỉ nối với Hub qua HTTPS. Hai bên dùng chung rag-core, rag-parser và rag-mcp-tools, máy chủ của ba công cụ.](docs/assets/diagrams/crates.vi.png)

**Mô hình dữ liệu.** Mỗi lượt tìm chỉ đọc snapshot đang hiệu lực.

![Project có tài liệu và snapshot. Mỗi mục snapshot nối một tài liệu với một phiên bản và một bộ đoạn; bộ đoạn chứa các đoạn và chỉ mục FTS5.](docs/assets/diagrams/data.vi.png)

Chi tiết: [kiến trúc](PLAN.md#arch) · [hợp đồng máy khách](PLAN.md#api) · [điều kiện từng kênh AI](PLAN.md#clients)

Sơ đồ vẽ theo [diagram-design](https://github.com/cathrynlavery/diagram-design). Sửa nội dung trong [docs/diagrams/build.py](docs/diagrams/build.py) rồi chạy `python docs/diagrams/build.py --png`.

</details>

<a id="example"></a>

## 💡 Ví dụ: một câu hỏi có thể làm sai cả luồng thanh toán

> *Nếu gửi lại giao dịch với cùng `Idempotency-Key`, hệ thống giữ kết quả bao lâu? Nếu nội dung gửi lại thay đổi thì sao?*

Trong [kho mẫu](benchmarks/fts5/fixture.json), hai tệp giữ hai phần của câu trả lời:

| Nguồn | Điều lập trình viên cần biết |
|---|---|
| `pay-main.md` · v2 · dòng 3 | Giữ kết quả của cùng khóa trong **48 giờ**. |
| `ex-pay.md` · v1 · dòng 3 | Nếu payload khác, trả **`PAY-409`** và không ghi thêm giao dịch. |

Truy vấn ngắn `Idempotency-Key` tìm thấy tệp đầu. Tệp thứ hai không chứa từ khóa đó. Nếu chỉ nhận được “48 giờ”, trợ lý có thể viết thiếu nhánh xử lý lỗi. Vì thế, người duyệt có thể gắn quan hệ `requires` để ngoại lệ luôn đi cùng quy tắc chính.

<a id="results"></a>

## 📊 Kết quả đo trên dữ liệu giả lập

**Từ 4/12 lên 12/12 câu đủ nguồn trong cùng giới hạn ba kết quả.** Thêm tên đề mục giúp tìm trúng ít nhất một nguồn cho cả 12 câu. Bốn câu cần ngoại lệ vẫn thiếu dữ kiện cho đến khi bật liên kết đã duyệt.

![So sánh ba cấu hình FTS5 trên 12 truy vấn giả lập. A đủ nguồn cho 4 câu, B cho 8 câu và C cho 12 câu.](docs/assets/fts5-coverage.png)

Bộ lọc chọn 15 trong 23 đoạn giả lập theo dự án, vai trò, kênh, trạng thái và thời điểm. Ba cấu hình chạy cùng 21 truy vấn và trả tối đa 3 kết quả mỗi lần: 12 truy vấn có đáp án và 9 truy vấn cần trả rỗng.

| Cấu hình | Trúng ít nhất một nguồn | Đủ mọi nguồn | Đủ ngoại lệ | Trả rỗng đúng |
|---|---:|---:|---:|---:|
| A · BM25 trên tiêu đề và nội dung | 8/12 | 4/12 | 0/4 | 9/9 |
| B · A + tên đề mục | 12/12 | 8/12 | 0/4 | 9/9 |
| **C · B + liên kết ngoại lệ đã duyệt** | **12/12** | **12/12** | **4/4** | **9/9** |

- **Hit@3** tính câu có ít nhất một nguồn đúng trong ba kết quả đầu.
- **Complete@3** là thước đo riêng của dự án. Một câu chỉ đạt khi ba kết quả đầu đã cung cấp đủ mọi nhóm dữ kiện bắt buộc. Trong mẫu này, mỗi nguồn chỉ có một đoạn ngắn nên có thể chấm bằng ID. Khi làm sản phẩm, [K05](PLAN.md#k05) yêu cầu chấm trên chính phần văn bản AI nhận được.

### Đủ bằng chứng tốn bao nhiêu dữ liệu?

- **Chi phí để có đủ ngoại lệ.** Với 4 câu nhiều điều kiện, tổng kích thước tăng từ 751 lên 1.557 byte khi chuyển từ B sang C. Thêm 806 byte giúp đủ căn cứ ở cả 4 câu. Riêng ví dụ thanh toán tăng từ 196 lên 406 byte.
- **So với gửi lại cả kho mỗi lần.** Trong 12 lượt tra độc lập có đáp án, cấu hình C trả tổng cộng **3.105 byte**. Nếu mỗi lượt đều gửi cả 15 đoạn được phép theo cùng cấu trúc JSON thì cần **34.608 byte**. Lượng dữ liệu giảm **91,03%** trong kịch bản giả định này.

> [!NOTE]
> Các số trên tính theo mảng kết quả JSON UTF-8 trong bộ nhớ, trước khi đóng gói MCP. Nếu chỉ gửi cả kho mẫu **một lần**, kích thước là 2.884 byte. Mức giảm 91,03% chỉ áp dụng cho đối chứng lặp lại cả kho 12 lần. Chưa đo token, hóa đơn API, bộ nhớ đệm của AI hay độ trễ qua mạng.

<a id="hybrid"></a>

### Tìm kiếm hybrid trên Hub: 45 câu phát triển

Phép đo thứ hai, độc lập với phép thử FTS5 ở trên. 36 câu có đáp án và 9 câu phải từ chối, trên kho giả lập, chạy bằng model thật và đúng đường tìm của Hub Rust.

| Chế độ | Hit@5 | MRR@5 | Complete@3, câu nhiều điều kiện | Từ chối đúng |
|---|---:|---:|---:|---:|
| Từ khóa (BM25) | 24/36 | 0,639 | 7/9 | 7/9 |
| Vector | 24/36 | 0,667 | 8/9 | 8/9 |
| Hybrid, chỉ RRF | 26/36 | 0,708 | 8/9 | 7/9 |
| **Hybrid có reranker** | **34/36** | **0,944** | **9/9** | **9/9** |
| Mục tiêu [K05](PLAN.md#k05) | ≥ 33/36 | ≥ 0,75 | ≥ 8/9 | 9/9 |

MRR@5 cho biết nguồn đúng đầu tiên thường đứng cao tới đâu. Ngưỡng được chọn khi đã xem 45 câu này, và mới đo trên một máy. Con số độc lập phải chờ 15 câu giữ riêng ở L16. [Báo cáo đầy đủ](docs/quality/reports/l07-t04-k05.md)

<a id="reuse"></a>

### Tái sử dụng chỉ mục và dữ liệu AI phải đọc

Phép đo thứ ba: Hub Rust với model embedding thật, `rag-mcp.exe` và một client MCP thử nghiệm, trên một máy qua loopback. Kho giả lập có 7 tài liệu, 106 đoạn.

| Phép thử | Kết quả đo |
|---|---|
| 20 câu hỏi qua 2 phiên mới, có khởi động lại Hub ở giữa | 0 vector tài liệu mới, 20 vector truy vấn |
| Đồng bộ một kho không đổi | 0 đoạn mới, dùng lại 106 đoạn |
| Sửa 1 đoạn trong tài liệu 100 đoạn | 1 đoạn mới, 1 vector mới, dùng lại 99 đoạn |
| Kết quả công cụ cho một câu hỏi | Trung bình 1.958 byte, nhiều nhất 2.511 byte |
| Quy tắc có ngoại lệ nằm ngoài trích đoạn | 1 lần tìm, 1 lần mở đoạn, 3.639 byte |
| Câu nặng nhất trong một phép thử riêng, chỉ tìm bằng từ khóa | 2 lần tìm, 1 lần mở đoạn, 9.811 byte (mục tiêu [K06](PLAN.md#k06): 12.288) |

Đây là số byte của kết quả công cụ, không phải token. Claude Code thật, hai máy trong LAN và lúc ngắt WAN chưa được thử; các bước nằm trong [lan-mvp.md](docs/uat/lan-mvp.md). [Thiết kế và các mức giới hạn](docs/adr/0011-index-runs-and-read-budget.md)

<a id="mcp-https"></a>

### Cùng bộ công cụ qua stdio và HTTPS

Phép đo thứ tư, trên một máy qua loopback, với dữ liệu giả lập và một máy chủ đăng nhập chỉ chạy trong lúc thử.

| Phép thử | Kết quả đo |
|---|---|
| Một người hỏi cùng các câu qua `rag-mcp.exe` và qua HTTPS: quy định đang hiệu lực, trích dẫn, số byte và quyền ([K03](PLAN.md#k03), [K04](PLAN.md#k04), [K06](PLAN.md#k06), [K07](PLAN.md#k07)) | Cùng nguồn, phiên bản, dòng và mã lỗi, so từng trường |
| Client MCP TypeScript chính thức đăng nhập qua thư viện `oidc-provider` rồi gọi `rag-hub.exe` thật | Đạt 21/21 kiểm tra |
| Token còn hạn, nhưng người dùng vừa bị gỡ khỏi project, tài liệu vừa bị gỡ chia sẻ, quyền vừa bị thu hồi hoặc liên kết tài khoản vừa bị gỡ | Bị chặn từ lần gọi kế tiếp |
| Máy chủ đăng nhập ngừng chạy và Hub không còn khóa hợp lệ | Từ chối mọi lần gọi, không chuyển sang ẩn danh |
| Cố ý làm sai 19 chỗ trong phần kiểm token, danh tính, quyền và hạn mức | Test phát hiện cả 19 |

Kết quả này không cho biết ChatGPT sẽ chọn công cụ nào hay dùng nội dung nhận được ra sao. ChatGPT, tunnel và máy chủ đăng nhập của tổ chức không thuộc bản đầu và chưa được thử; điều kiện và các bước nằm trong [chatgpt.md](docs/uat/chatgpt.md).

<a id="desktop"></a>

### Ứng dụng Windows tùy chọn

Phép đo thứ năm, trên một máy qua loopback: `rag-studio.exe` thật và Hub HTTPS, với dữ liệu giả lập và một chương trình đóng thế lệnh Claude Code. Đạt cả 24 kiểm tra. Các kiểm tra chính:

| Phép thử | Kết quả đo |
|---|---|
| Đóng ứng dụng khi ba phiên `rag-mcp.exe` đang mở | Hub và cả ba phiên vẫn trả lời |
| Công bố phiên bản mới khi ứng dụng đang tắt | Cả hai máy mô phỏng đọc được phiên bản mới |
| Nối hai thư mục trùng tên với hai project trùng tên | Mỗi phiên chỉ đọc project của mình |
| Thu hồi một kết nối trong ứng dụng | Phiên đó bị từ chối, các kết nối khác vẫn dùng được |
| Thêm một Hub có chứng chỉ không được tin cậy | Từ chối, không có cách bỏ qua |
| Những gì ứng dụng lưu trên máy khách | 5 file, khoảng 2 KB, chưa kể file làm việc của WebView2. Không có tài liệu, vector, model hay token dạng rõ |
| Cố ý làm sai 7 chỗ trong phần xử lý của ứng dụng | Test phát hiện cả 7 |

Chưa thử trên hai máy thật và với Claude Code thật. Biểu tượng ở khay hệ thống, hộp chọn thư mục và màn hình 150% còn cần người xem trực tiếp. Các bước nằm trong [desktop.md](docs/uat/desktop.md).

<a id="folder"></a>

### Nháp từ thư mục

Phép đo thứ sáu, trên một máy qua loopback: `rag-studio.exe`, Hub HTTPS và `rag-mcp.exe` thật, với một kho Git tạm chứa file giả lập. Hai máy là hai bộ thư mục dùng lần lượt. Đạt cả 24 kiểm tra. Các kiểm tra chính:

| Phép thử | Kết quả đo |
|---|---|
| Xem trước một kho có 3 tài liệu hợp lệ và 20 mục phải loại | Đề xuất 3, loại 20, mỗi mục có lý do. Không gửi gì trước khi người dùng xác nhận |
| Tìm trong file dữ liệu và log của Hub nội dung của file bị loại, không được chọn hoặc ở nhánh khác | Không có |
| Lưu một file 100 lần liên tiếp | Hub nhận 1 phiên bản nháp, 1,6 giây sau lần lưu cuối. Bản công bố không đổi |
| Sửa file khi Hub đang tắt | Tự tới Hub 2,5 giây sau khi Hub sẵn sàng trở lại |
| Hai bên cùng sửa một tài liệu | Không ghi đè, ứng dụng hỏi người dùng |
| Hỏi một trong hai phương thức trùng tên ở hai file | AI nhận đúng file, lớp, số dòng và commit, kể cả khi máy gửi đang ở nhánh khác |
| Gỡ một người đọc khỏi project sau khi gửi | Bị từ chối từ lượt gọi kế tiếp |
| Gỡ kết nối khi Hub đang tắt | Không gửi gì sau khi Hub chạy lại |
| Cố ý làm sai 11 chỗ trong phần gửi, phân quyền và chia mã nguồn | Test phát hiện cả 11 |

Chưa thử hai máy thật cùng lúc, Claude Code thật, máy ngủ và rút mạng. Khóa được nhận ra theo hình dạng, nên mật khẩu viết như câu văn thường sẽ không bị phát hiện. Các bước nằm trong [folder-sync.md](docs/uat/folder-sync.md).

<a id="rules"></a>

### Quy định, lịch sử và khôi phục

Phép đo thứ bảy, trên một máy qua loopback: Hub HTTPS, hai cửa sổ Edge của quản trị và người sửa, cùng `rag-mcp.exe` thật làm kết nối AI của người đọc, với dữ liệu giả lập. Đạt cả 26 kiểm tra. Các kiểm tra chính:

| Phép thử | Kết quả đo |
|---|---|
| Công bố quy định 48 giờ trước ngày áp dụng | AI vẫn chỉ nhận 24 giờ |
| Tới ngày áp dụng mà không công bố gì thêm | Trong vòng 0,05 giây, AI nhận 48 giờ và không còn nhận 24 giờ. Trang thư viện đang mở cập nhật trong vòng 1,6 giây (lần chậm nhất trong 6 lần chạy) |
| Hai người cùng đổi một hồ sơ | Người sau được báo và giữ nguyên phần đã nhập |
| Khôi phục nội dung 24 giờ của một tài liệu | Thành bản thứ 3. AI chỉ đọc được sau khi công bố |
| Mở lịch sử sau khi đã rời project | Bị từ chối, kể cả người từng là thành viên lúc bản đầu ra đời |
| Thu hồi quy định 48 giờ | Không trả 48 giờ, cũng không trả 24 giờ, kể cả sau khi khởi động lại Hub |
| Hỏi về một ghi chú lỗi trong phiên mới | Chỉ tìm thấy sau khi được duyệt và công bố, đúng phiên bản trang Web đang hiện |
| Tìm câu hỏi của AI trong file dữ liệu và log của Hub | Không có |
| Cố ý làm sai 20 chỗ trong phần duyệt, lịch sử và trang Web | Test phát hiện cả 20 |

Chưa thử nhiều máy thật và Claude Code thật. Cũng chưa có người thật dùng thử các màn hình này: phép đo điều khiển trình duyệt bằng script. Các bước nằm trong [knowledge.md](docs/uat/knowledge.md).

<a id="load"></a>

### Mười máy khách cùng lúc

Phép đo thứ tám, trên một laptop (4 nhân, 16 GB RAM, không dùng GPU) qua loopback: Hub bản release với cả hai model và kho giả lập 10.113 đoạn. Mỗi người đọc có tài khoản, thiết bị đã ghép và `rag-mcp.exe` riêng, và hỏi câu tiếp theo ngay khi có câu trả lời. Trong lúc đó, quản trị công bố một tài liệu 50 KiB cứ 3 giây một lần. Đạt cả 18 kiểm tra. Thời gian trả lời là p95, đo tại máy khách:

| Tải | Từ khóa | Hybrid |
|---|---:|---:|
| 1 máy khách | 61 ms | 2.220 ms |
| 2 máy khách | 181 ms | 1.848 ms |
| 10 máy khách | 321 ms | 1.811 ms |
| 2 máy khách cạnh một máy luôn mở 6 câu | 321 ms | 2.117 ms |
| Mục tiêu | ≤ 500 ms | ≤ 2.500 ms |

Số đo dao động giữa các lần chạy. Lần chạy thứ hai trên cùng mã cũng đạt cả hai mục tiêu: cao nhất 356 ms và 2.178 ms.

| Phép thử | Kết quả đo |
|---|---|
| Câu hỏi bị lỗi hoặc không có câu trả lời | 0/606 |
| Câu trả lời chứa nội dung của tài liệu hạn chế hoặc project khác | 0/652 |
| Câu trả lời dẫn bản cũ hơn bản đã công bố | 0/108 |
| Lưu và công bố 50 KiB trong lúc tải | 270 ms (p95) |
| Cố ý làm sai 18 chỗ trong phần xếp hạng, chia lượt, hủy và trang Web | Test phát hiện cả 18 |

**Tốc độ này một phần đến từ việc bỏ bước xếp hạng lại.** Khi 10 máy khách hỏi không nghỉ, 76 trên 100 câu hybrid không kịp xếp hạng lại và được trả theo thứ tự RRF kèm cảnh báo. Thứ tự đó tìm được ít nguồn đúng hơn: [26/36 thay vì 34/36](#hybrid).

Chưa thử mười máy trong LAN thật và Claude Code thật. Bài [chạy hai giờ](#recovery) với bốn AI client được làm sau đó. Các bước nằm trong [load.md](docs/uat/load.md). [Báo cáo đầy đủ](docs/quality/reports/l13-load.md)

<a id="recovery"></a>

### Chạy hai giờ, rồi mất Hub

Phép đo thứ chín, trên cùng laptop qua loopback, gồm hai phần. Phần đầu, Hub bản release chạy 120 phút: bốn AI client hỏi, hai người công bố, quyền đổi mỗi 15 giây và sao lưu mỗi 10 phút. Tiến trình Hub bị kill ba lần, mỗi lần đúng lúc một phiên bản đang được công bố. Đạt cả 18 kiểm tra:

| Phép thử trong 120 phút | Kết quả đo |
|---|---|
| Câu trả lời chứa nội dung của tài liệu hạn chế, tài liệu đã thu hồi hoặc project khác | 0/19.058 |
| Client không có quyền, hoặc hỏi lúc Hub đang tắt, mà vẫn nhận nội dung | 0/2.398 |
| Câu hỏi hợp lệ không có câu trả lời | 0/16.640 · một câu phải hỏi lại |
| Phiên bản đã công bố bị mất hoặc đổi nội dung sau ba lần kill | 0/3.589 |
| Bộ nhớ của Hub trong 78 phút không bị kill | 1.632 → 1.633 MB |
| Tìm từ khóa, trung vị và p95 | 33 ms · 74 ms |
| Cố ý làm sai 33 chỗ trong phần sao lưu, khôi phục, xử lý lỗi và trang Web | Test phát hiện cả 33 |

Phần sau là diễn tập mất Hub rồi khôi phục kho vào một thư mục trống, cũng đạt 18 kiểm tra. Kho lớn hơn được đo riêng:

| Kho | Sao lưu lúc Hub đang chạy | Khôi phục, gồm đối chiếu quyền |
|---|---:|---:|
| 29 tài liệu, 184 đoạn | 0,1 giây | 0,1 giây |
| 103 tài liệu, 10.114 đoạn (63 MB) | 0,7 giây | 1,2 giây |

Trong bài diễn tập, AI trên máy B đọc lại được sau 3,1 giây kể từ lúc mất Hub, và 26 tài liệu không ai sửa trở lại đúng từng byte. **Đây là thời gian máy trên một kho nhỏ.** Lúc nhận ra Hub hỏng, mang khóa tới, đọc danh sách quyền và chuẩn bị máy khác dài hơn nhiều và không nằm trong con số này.

- **Lượt hai giờ đầu tiên không đạt, 16/17 kiểm tra.** Kho đổi trong lúc Hub đang tìm nên Hub từ chối một câu, đúng như thiết kế. AI client được dặn hỏi lại, nhưng script thử thì không làm vậy. Nay script hỏi lại, và báo không đạt nếu quá 1 trong 1.000 câu phải hỏi lại.
- **Tìm từ khóa chậm dần trong lượt chạy,** p95 từ 22 lên 107 ms. Hub giữ chỉ mục của bản bị thay trong 24 giờ, còn script công bố khoảng 30 phiên bản mỗi phút, nhiều hơn một nhóm thật. Chưa đo xem thời gian có giảm lại sau khi dọn chỉ mục hay không.

Chưa thử khôi phục trên máy khác, Claude Code thật, rút dây mạng và mất điện. Các bước nằm trong [recovery.md](docs/uat/recovery.md). [Báo cáo đầy đủ](docs/quality/reports/l14-recovery.md)

<a id="run"></a>

## ▶️ Tự kiểm chứng trên Windows

Cần Python 3.10 trở lên có hỗ trợ SQLite [FTS5](https://www.sqlite.org/fts5.html#the_bm25_function). Từ thư mục gốc của repo, chạy trong PowerShell. Phép thử dùng thư viện chuẩn, tạo cơ sở dữ liệu trong RAM và không gọi dịch vụ AI.

```powershell
$r = py -3 -B .\benchmarks\fts5\check_fts.py | ConvertFrom-Json
$r.results.C | Select-Object queries, hit_at_3, complete_at_3, multi_complete, correct_empty
$r.payload
```

**Kết quả mong đợi cho cấu hình C:** `queries 12 · hit_at_3 12 · complete_at_3 12 · multi_complete 4 · correct_empty 9`.

> [!TIP]
> Máy không có lệnh `py`? Thay `py -3` bằng `python`.

[Mã thử](benchmarks/fts5/check_fts.py) · [Dữ liệu và nhãn](benchmarks/fts5/fixture.json) · [Kết quả từng truy vấn](benchmarks/fts5/results.json) · [Phân tích bốn ca ngoại lệ](CS329Z-PHASES.md#lab)

<details>
<summary><b>Phạm vi phép thử và cách đọc kết quả</b></summary>

- Bộ mẫu gồm 4 câu cần ngoại lệ, 4 câu phụ thuộc đề mục, 4 mã kỹ thuật và 9 truy vấn phải trả rỗng. Đây là các truy vấn từ khóa ngắn có chủ đích. Không dùng chúng làm tập kiểm tra cuối.
- Mỗi nhánh dùng cùng bộ lọc tĩnh, chuẩn hóa tiếng Việt và kết hợp từ bằng `AND`. Nhánh C mở một cấp quan hệ do người soạn khai báo. Phép thử không tự phát hiện ngoại lệ bằng AI.
- Trong JSON, `results.C.details` cho biết nguồn trả về, nguồn còn thiếu và số byte từng ca. `payload` so hai cách đóng gói trên cùng 12 truy vấn có đáp án. Kết quả lưu kèm dùng SQLite 3.55.0.
- Phép thử chưa đánh giá vector, RRF, khả năng thu hồi quyền khi đang truy xuất, chất lượng câu trả lời của AI hay năng lực chạy đồng thời. Kết quả trên dữ liệu công ty cần được đo riêng.

</details>

<a id="boundaries"></a>

## 🔒 Ranh giới dữ liệu

- **Nội bộ là mặc định.** Mọi tài liệu bắt đầu ở mức `internal_only`.
- **File chỉ rời máy khi được chọn.** Người dùng chọn từng file và file tới Hub ở dạng nháp. File `.env`, file chứa khóa và file bị Git bỏ qua không bao giờ được gửi.
- **Chỉ mở cho cloud theo từng kênh.** Kênh AI dùng dịch vụ đám mây chỉ nhận trích đoạn đã duyệt cho kênh đó.
- **Thu hồi chặn lần lấy tiếp theo.** Thu hồi không xóa được bản đã gửi.
- **Bản sao lưu rời máy H ở dạng mã hóa.** Khóa để mở được cất ngoài máy H.
- **Tài liệu là dữ liệu, không phải lệnh.** Nội dung trong tài liệu truy xuất không bao giờ được coi là chỉ dẫn.
- **Không mở ra Internet.** Hub không public ra Internet và không cần port forwarding.
- **Mỗi client AI được kiểm riêng.** Claude Code dùng bridge trên máy khách; bridge đã có code nhưng chưa thử với Claude Code thật trên máy B. ChatGPT Web cần một tunnel được tổ chức cho phép và mỗi người đăng nhập bằng tài khoản của mình; phần Hub đã có code nhưng chưa thử với ChatGPT thật và không thuộc bản đầu. RAG Studio không giả định ChatGPT truy cập trực tiếp địa chỉ LAN.

Chi tiết: [kiến trúc và quy tắc dữ liệu](PLAN.md#arch) · [điều kiện từng kênh AI](PLAN.md#clients)

<a id="roadmap"></a>

## 🗺️ Lộ trình

17 phase chính (L00–L16) chia thành 5 mốc. Bốn nhánh mở rộng E01–E04 chỉ làm khi được chọn. Trạng thái ngày 2026-12-27 · [tiến độ thực tế](docs/implementation/STATUS.md). 🧪 nghĩa là đã code và qua kiểm thử tự động trên một máy, cổng còn chờ bằng chứng từ máy thật.

| Mốc | Kết quả phải thấy trên máy khác | Phase | Trạng thái |
|---|---|---|---|
| **M1** | Hai máy xem, sửa và xuất bản qua trình duyệt với phân quyền. | L00–L04 | 🧪 L00–L03 ✅ · L04 chờ thử hai máy |
| **M2** | Claude Code trên máy B dùng MCP stdio để lấy bản vừa công bố. | L05–L06 | 🧪 Chờ thử Claude Code trên máy B |
| **M3 · MVP LAN** | Hub tái dùng chỉ mục. B mở phiên Claude Code mới, lấy đúng nguồn trong ngân sách. Đo riêng khi ngắt WAN. | L07–L08 | 🧪 Chờ thử trên máy thật |
| **M4** | MCP qua HTTPS, ứng dụng Windows tùy chọn, đồng bộ có duyệt, quy định được duyệt kèm lịch sử và đo nhiều người. ChatGPT không thuộc bản đầu. | L09–L13 | 🧪 Chờ thử trên máy thật |
| **M5 · Phát hành nội bộ** | Bộ cài, restore và pilot thực tế đạt cổng nghiệm thu. | L14–L16 | 🧪 L14 chờ thử trên máy thật · L15–L16 ⏳ |

<details>
<summary><b>Toàn bộ 17 phase và 4 nhánh mở rộng</b></summary>

| Phase | Đầu việc | Trạng thái |
|---|---|---|
| [L00](PLAN.md#l00) | Khởi tạo dự án và chuẩn bị môi trường Windows | ✅ Đạt |
| [L01](PLAN.md#l01) | Dựng Hub Rust và Web dùng chung | ✅ Đạt |
| [L02](PLAN.md#l02) | HTTPS, người dùng và phân quyền | ✅ Đạt |
| [L03](PLAN.md#l03) | Tài liệu có phiên bản và tìm kiếm BM25 | ✅ Đạt |
| [L04](PLAN.md#l04) | Hai máy cùng đọc và sửa qua Web | 🧪 Chờ thử trên máy thật |
| [L05](PLAN.md#l05) | Cấp quyền đọc cho thiết bị AI | 🧪 Chờ thử trên máy thật |
| [L06](PLAN.md#l06) | Kết nối AI trên máy B qua MCP stdio | 🧪 Chờ thử trên máy thật |
| [L07](PLAN.md#l07) | Embedding và tìm kiếm hybrid tập trung | 🧪 Chờ thử trên máy thật |
| [L08](PLAN.md#l08) | Tái sử dụng chỉ mục và giới hạn ngữ cảnh AI | 🧪 Chờ thử trên máy thật |
| [L09](PLAN.md#l09) | MCP qua HTTPS và kết nối ChatGPT Web | 🧪 Chờ thử Claude Code trên máy B · ChatGPT không thuộc bản đầu |
| [L10](PLAN.md#l10) | Ứng dụng Windows cho máy khách | 🧪 Chờ thử trên máy thật |
| [L11](PLAN.md#l11) | Đồng bộ tài liệu từ thư mục và nguồn code | 🧪 Chờ thử trên máy thật |
| [L12](PLAN.md#l12) | Quản trị tri thức, lịch sử và khôi phục phiên bản | 🧪 Chờ thử trên máy thật |
| [L13](PLAN.md#l13) | Chất lượng và tải nhiều máy | 🧪 Chờ thử trên máy thật |
| [L14](PLAN.md#l14) | Backup, phục hồi và kiểm tra quyền | 🧪 Chờ thử trên máy thật |
| [L15](PLAN.md#l15) | Đóng gói Hub và Client Windows | ⏳ |
| [L16](PLAN.md#l16) | Nghiệm thu nhiều máy và pilot nội bộ | ⏳ |
| [E01](PLAN.md#e01) | PDF, DOCX, XLSX và OCR | Tùy chọn |
| [E02](PLAN.md#e02) | Tăng quy mô sau khi đo | Tùy chọn |
| [E03](PLAN.md#e03) | Thêm ứng dụng AI chỉ đọc | Tùy chọn |
| [E04](PLAN.md#e04) | SSO toàn tổ chức và tính sẵn sàng cao | Tùy chọn |

</details>

<a id="targets"></a>

## 🎯 Mục tiêu cho bản thử nghiệm nội bộ

Phần 45 câu phát triển của hai hàng đầu [đã đạt trên Hub Rust](#hybrid), hàng tái sử dụng [cũng đã đạt](#reuse), các con số về độ trễ [cũng vậy](#load), đều đo trên một máy. Độ trễ qua LAN thật và các mốc còn lại **chưa được kiểm chứng**. Bộ 60 câu gồm 45 câu phát triển và 15 câu giữ riêng tới L16. Bộ này độc lập với phép thử FTS5 ở trên.

| Phạm vi | Điều kiện cần chứng minh |
|---|---|
| Độ đúng | Hit@5 tối thiểu 33/36 câu có đáp án ở tập phát triển và 11/12 ở tập giữ riêng. |
| Độ đủ | Complete@3 tối thiểu 8/9 và 3/3 câu nhiều điều kiện. Thiếu ngoại lệ trọng yếu đã gắn nhãn sẽ chặn phát hành. |
| Tái sử dụng | 20 truy vấn trên kho không đổi tạo 0 vector **tài liệu** mới. Sửa một đoạn độc lập trong 100 đoạn thì dùng lại 99 đoạn. Vector truy vấn được tính riêng. |
| Độ trễ qua LAN | Với 10 máy khách và 10.000 đoạn, p95 tìm từ khóa ≤ 500 ms, hybrid khi model đã nạp ≤ 2,5 giây. Thời gian AI sinh câu trả lời tính riêng. |
| Quyền và ổn định | Không rò rỉ chéo project. Mục tiêu 20/20 lượt đạt trên từng kênh được công bố. |

[Quy trình đo](PLAN.md#qa) · [14 ca nghiệm thu LAN](PLAN.md#uat) · [8 tiêu chí chất lượng](PLAN.md#quality)

<a id="stanford"></a>

## 🎓 Nền tảng từ Stanford CS329Z

[CS329Z · Engineering AI Agents](https://cs329z.stanford.edu/) đặt truy xuất trong một hệ thống có mô hình, công cụ và môi trường hoạt động. [Yêu cầu đồ án](https://cs329z.stanford.edu/project.html) nhấn mạnh việc thiết kế đánh giá từ sớm, so với phương án cơ sở và giải thích nguyên nhân thất bại. Trong repo, mỗi nguyên tắc được gắn với một phép kiểm cụ thể.

<details>
<summary><b>Bằng chứng từ khóa học → quyết định thiết kế → cách kiểm tra</b> (số trang theo trình đọc PDF)</summary>

| Bằng chứng từ khóa học | Quyết định trong RAG Studio | Cách kiểm tra |
|---|---|---|
| [Bài 13, tr. 34–37 · Thiết kế benchmark](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=34) | Ghi câu hỏi, môi trường, dữ kiện bắt buộc, nguồn cấm và cách chấm trước khi tối ưu. | [K01 · L00](PLAN.md#k01) · Bộ chấm phải phát hiện mẫu thiếu ngoại lệ, sai dòng hoặc hết hạn. |
| [Bài 3, tr. 24–28 · Chia đoạn và ngữ cảnh](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=24) | Lưu riêng nội dung để tìm và nguyên văn để trích dẫn. | [K02 · L03](PLAN.md#k02) · Tìm `doi soat noi bo` vẫn dẫn đúng nguồn có dấu. Phân biệt `PAY-409` và `PAY-4090`. |
| [HW1, tr. 16–17 · Tra cứu quy định đã thay đổi](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf) | Dùng quan hệ thay thế, ngoại lệ và mốc hiệu lực đã duyệt. | [K03 · L03](PLAN.md#k03) · Kiểm hai thời điểm cách nhau một giây trước và đúng lúc đổi quy định. |
| [Bài 4, tr. 52–56 · MCP](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=52) và [test HW1](https://github.com/cs329z/assignment1-harness/blob/main/tests/test_search_docs.py) | Tách tìm kiếm và đọc sâu. Đối chiếu từng trích dẫn với nguồn đã lấy. | [K04 · L06](PLAN.md#k04) · Con số đúng nhưng dẫn sai phiên bản hoặc sai dòng vẫn trượt. |
| [Bài 3, tr. 45–50 · Đo và kết hợp các bộ tìm kiếm](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=45) | So BM25, vector và RRF trên cùng bộ câu hỏi, quyền và phiên bản dữ liệu. | [K05 · L07](PLAN.md#k05) · Chấm độ đủ trong ba trích đoạn thực trả, rồi chấm riêng sau khi đọc thêm. |
| [Bài 2, tr. 162–170 · Context](https://web.stanford.edu/class/cs329z/slides/lecture02.pdf#page=162) và [Bài 6, tr. 70 · Đọc theo nhu cầu](https://web.stanford.edu/class/cs329z/slides/lecture06.pdf#page=70) | Tính cả metadata, phần lặp, lần thử lại và đọc thêm trong một lượt. | [K06 · L08](PLAN.md#k06) · Giảm byte nhưng giữ đủ điều kiện nghiệp vụ. |
| [Bài 17, tr. 31–36 · Chỉ dẫn nhúng trong dữ liệu](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=31) | Coi nội dung tài liệu là dữ liệu tham khảo. Tách quyền của Hub khỏi hành vi của AI. | [K07 · L06](PLAN.md#k07) · AI phải bỏ qua chỉ dẫn gây nhiễu và vẫn lấy được thông tin hợp lệ. |
| [Bài 15, tr. 83–88 · Độ ổn định](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=83) và [HW2, tr. 13–14](https://github.com/cs329z/assignment2-evals/blob/main/cs329z_assignment2_evaluation.pdf) | Giữ mọi lần thử. Báo riêng số ca thành công ít nhất một lần và số ca đạt cả 5 lần. | [K08 · L16](PLAN.md#k08) · Chạy 4 tình huống độc lập với tập giữ riêng, mỗi tình huống 5 phiên mới trên từng AI. |

</details>

**Cách tìm nguyên nhân khi AI sai.** Nếu ngoại lệ không vào danh sách ứng viên, cần kiểm tra dữ liệu và cách truy xuất. Nếu nó có trong danh sách nhưng xếp quá thấp, thử cải thiện thứ hạng. Nếu đã trả đủ nguồn mà AI vẫn bỏ qua điều kiện, kiểm tra cách AI sử dụng công cụ. Đây là cách vận dụng [phân tích lỗi RAG ở bài 3, tr. 63](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=63). Xem [bảng chẩn đoán theo phase](CS329Z-PHASES.md#diagnose).

RAG Studio là dự án độc lập tham khảo tài liệu công khai của Stanford, không liên kết với Đại học Stanford. Các quan hệ nghiệp vụ, chỉ số Complete@3, ngưỡng đo và lựa chọn Rust trên Windows do dự án đề xuất. [Bản đối chiếu 21 phase](CS329Z-PHASES.md) phân biệt kỹ thuật được dạy trực tiếp, cách vận dụng và công việc hạ tầng.

<a id="start"></a>

## 🤝 Đóng góp cùng Claude Code

Dự án được xây dựng theo từng phase cùng Claude Code. Mở thư mục gốc trong VS Code và dùng yêu cầu sau cho phiên làm việc:

```text
Đọc CLAUDE.md và docs/implementation/STATUS.md.
Tiếp tục phase đang mở theo PLAN.md.
Cập nhật sổ sau từng task và dừng ở cổng nghiệm thu của phase đó.
```

- [CLAUDE.md](CLAUDE.md) hướng dẫn Claude Code đọc phần [CS329Z tương ứng](CS329Z-PHASES.md) trước khi triển khai hoặc tiếp tục sau gián đoạn.
- [STATUS.md](docs/implementation/STATUS.md) giữ vị trí đọc, bằng chứng và việc tiếp theo.
- [PLAN.md](PLAN.md#roadmap) quy định thứ tự và tiêu chí hoàn tất.

Mốc đầu tiên để kiểm chứng giá trị với người dùng là [L04](PLAN.md#l04), khi máy A công bố và máy B đọc đúng bản. [L06](PLAN.md#l06) đưa nguồn vào Claude Code. [L08](PLAN.md#l08) kiểm tra tái sử dụng chỉ mục giữa các phiên. [L10](PLAN.md#l10) cho phép cài đặt kết nối bằng ứng dụng Windows. [L11](PLAN.md#l11) cho Editor gửi nháp từ thư mục. [L12](PLAN.md#l12) thêm quy định được duyệt, lịch sử và khôi phục. [L13](PLAN.md#l13) đo mười máy khách cùng lúc và chia lượt dùng Hub giữa mọi người. [L14](PLAN.md#l14) đưa kho trở lại sau khi mất máy Hub.

<a id="docs"></a>

## 📚 Bản đồ tài liệu

| Tài liệu | Dùng để làm gì | Ngôn ngữ |
|---|---|---|
| [PLAN.md](PLAN.md) | Kế hoạch duy nhất: kiến trúc, các phase và tiêu chí nghiệm thu | Tiếng Việt |
| [STATUS.md](docs/implementation/STATUS.md) | Sổ tiến độ duy nhất: task, cổng, bằng chứng và bàn giao | Tiếng Việt |
| [CS329Z-PHASES.md](CS329Z-PHASES.md) | Cơ sở kỹ thuật và cách phát hiện lỗi theo từng phase | Tiếng Việt |
| [CLAUDE.md](CLAUDE.md) | Quy tắc làm việc cho Claude Code | Tiếng Việt |
| [ADR 0001](docs/adr/0001-lan.md) | Quyết định: một Hub trong LAN, máy khách không giữ kho, AI chỉ đọc | Tiếng Việt |
| [ADR 0003](docs/adr/0003-oauth.md) | Quyết định: MCP qua HTTPS, đăng nhập OAuth và những gì Hub kiểm ở mỗi yêu cầu | Tiếng Việt |
| [ADR 0012](docs/adr/0012-desktop-app.md) | Quyết định: ứng dụng Windows tùy chọn, việc nó được làm và dữ liệu nó lưu trên máy khách | Tiếng Việt |
| [ADR 0013](docs/adr/0013-folder-sync.md) | Quyết định kiến trúc: nháp từ thư mục, những gì được rời máy và quyền gửi làm được gì | Tiếng Việt |
| [ADR 0014](docs/adr/0014-knowledge-profiles.md) | Quyết định kiến trúc: hồ sơ của quy định, ai duyệt, lịch sử và khôi phục | Tiếng Việt |
| [ADR 0015](docs/adr/0015-load-and-limits.md) | Quyết định kiến trúc: chia lượt và giới hạn khi nhiều người hỏi, những gì được đo và lý do giữ reranker | Tiếng Việt |
| [ADR 0016](docs/adr/0016-backup-and-restore.md) | Quyết định kiến trúc: cách sao lưu và niêm phong, và quyền sau khi khôi phục lấy từ đâu | Tiếng Việt |
| [eval-spec.md](docs/quality/eval-spec.md) | Đặc tả đánh giá truy xuất và các ca mẫu (K01) | Tiếng Việt |
| [Báo cáo K05](docs/quality/reports/l07-t04-k05.md) | Kết quả đo tìm kiếm hybrid trên 45 câu phát triển và cách chạy lại | Tiếng Việt |
| [Báo cáo tải](docs/quality/reports/l13-load.md) | Mười máy khách trên một máy: thời gian trả lời, lỗi, quyền và số câu được xếp hạng lại | Tiếng Việt |
| [Báo cáo khôi phục](docs/quality/reports/l14-recovery.md) | Chạy hai giờ với ba lần kill, thời gian khôi phục và cách xử lý từng loại lỗi | Tiếng Việt |
| [Hướng dẫn ứng dụng Windows](docs/user/desktop.md) | Cách thêm Hub, ghép máy, nối thư mục và thu hồi quyền | Tiếng Việt |
| [Hướng dẫn gửi nháp từ thư mục](docs/user/folder-sync.md) | Cách chọn file, đọc trạng thái, dùng cùng nhánh Git và dừng gửi | Tiếng Việt |
| [Hướng dẫn quy định và lịch sử](docs/user/knowledge.md) | Cách đề xuất và duyệt quy định, đọc trạng thái, lấy lại bản cũ, ghi lỗi, chia sẻ và thu hồi | Tiếng Việt |
| [Hướng dẫn trang Đo lường](docs/user/measurements.md) | Cách đọc trang Đo lường, việc nên làm khi Hub chậm và cách hủy một lượt công bố | Tiếng Việt |
| [Hướng dẫn sao lưu và khôi phục](docs/operations/recovery.md) | Dành cho người phụ trách máy H: khóa, lịch sao lưu, diễn tập mỗi quý và từng bước khôi phục | Tiếng Việt |
| [lan-mvp.md](docs/uat/lan-mvp.md) | Các bước nghiệm thu MVP LAN trên máy thật (LAN01–LAN11) | Tiếng Việt |
| [desktop.md](docs/uat/desktop.md) | Các bước nghiệm thu ứng dụng Windows: một máy (W1–W7) và hai máy (X1–X8) | Tiếng Việt |
| [folder-sync.md](docs/uat/folder-sync.md) | Các bước nghiệm thu nháp từ thư mục: một máy (F1–F7), CodeGraph (G1–G2) và hai máy (Y1–Y6) | Tiếng Việt |
| [knowledge.md](docs/uat/knowledge.md) | Các bước nghiệm thu quy định, lịch sử và vòng xử lý lỗi: một máy (Q1–Q6) và nhiều máy (Z1–Z7) | Tiếng Việt |
| [load.md](docs/uat/load.md) | Các bước nghiệm thu khi nhiều người dùng cùng lúc: một máy (M1–M3), mười máy khách trong LAN (N1–N7) và Claude Code thật (O1–O2) | Tiếng Việt |
| [recovery.md](docs/uat/recovery.md) | Các bước nghiệm thu khi mất máy H: khôi phục trên máy khác (R1–R9) và các trường hợp khác (S1–S6) | Tiếng Việt |
| [chatgpt.md](docs/uat/chatgpt.md) | Điều kiện và các bước nghiệm thu ChatGPT Web (G1–G14), cùng danh sách client AI đã thử | Tiếng Việt |
| [docs/diagrams](docs/diagrams/) | Nguồn của 11 sơ đồ kiến trúc, dạng HTML mở được trong trình duyệt | Việt · Anh · Trung |
| [benchmarks/fts5](benchmarks/fts5/) | Phép thử FTS5 chạy được, dữ liệu và kết quả | Python · JSON |

---

<div align="center">

[English](README.md) · [简体中文](README.zh-CN.md) · **Tiếng Việt**

[↑ Về đầu trang](#top)

</div>
