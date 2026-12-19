# RAG Studio LAN · Sổ tiến độ triển khai

[Kế hoạch](../../PLAN.md) · [Hướng dẫn Claude Code](../../CLAUDE.md) · [Kiến thức theo phase](../../CS329Z-PHASES.md) · [Các task](#tasks) · [Nghiệm thu](#acceptance) · [Bàn giao](#history)

## Bắt đầu lần sau

> Cập nhật mục này tại chỗ trong suốt phiên. Mục tiêu là giúp một phiên mới bắt đầu đúng việc mà không cần đọc lịch sử chat. Hàng của từng ID và bằng chứng là căn cứ kiểm tra nếu phần tóm tắt bị cũ.

| Trường | Trạng thái đã xác minh |
|---|---|
| Lần lưu | 2026-12-19T11:31+07:00 · S004 · phần L03 commit và push theo [D09](#blockers) · **cổng L03 `PASS`** lúc 11:18 (`smoke-revisions.ps1` 43/43; `verify.ps1 -Gate L03` `AUTO_PASS` 13/13, rust 187, web 24); L03-T01…T05 `DONE`; K02, K03 `PASS`. Tiếp: L04 (CS329Z L04 chưa đọc; UAT và cổng L04 chờ [V04](#blockers)) |
| Phạm vi | S004: người dùng giao “tiếp tục L01” rồi “tiếp tục L02” → hoàn tất L01 (T01–T05, cổng) và L02 (T01–T04, cổng). L01-T03 được cài/gỡ service thử trên DEV theo D05. L02 chỉ chạy trên loopback với CA lab tạm. Có compact giữa L02; đã đọc lại sổ, PLAN L02 và CS329Z L02 từ đĩa. Sau đó “tiếp tục L03” rồi “tiep tuc di” → hoàn tất L03 (T01–T05, cổng). L03 chỉ chạy trên DEV loopback, dữ liệu giả lập; có compact giữa phase (sau mỗi lần đều đọc lại sổ, PLAN L03 và CS329Z L03 từ đĩa). |
| Phase mở | [L04 · Hai máy cùng đọc và sửa qua Web](#tasks-l04) · sau L03 (`PASS` 2026-12-19T11:18+07:00) · **chưa bắt đầu**: chờ người dùng giao; T01–T03 làm được trên DEV, T04 và cổng L04 cần máy H và B ([V04](#blockers)) |
| Tiêu chí chính | A công bố bản 48 giờ. B mở chat Claude Code hoặc ChatGPT và lấy đúng nguồn mới. Không nạp lại kho. Không hỏi trong Studio. Thu hồi chặn lượt lấy tiếp theo. |
| Điểm xuất phát | Đã có Hub Rust (profile `dev`/`lan`, TLS rustls + aws-lc-rs, REST đăng nhập, người dùng, project, thành viên; từ L03 thêm REST tài liệu, nháp, publish + job, withdraw, search, status, get_chunk, nguồn theo revision), crate `auth`, `documents`, `index`, `search`, `eval`, store SQLite (migration 0001–0003), worker publish trong Hub, Web React (form đăng nhập, danh sách project), `verify.ps1 -Gate L01\|L02\|L03`, `smoke-auth.ps1`, `smoke-revisions.ps1`, script service và runbook, ADR 0001/0002/0004/0005. Chưa có trang Library, Editor hay đồng bộ nhiều máy trên Web (L04); chưa có rollback và duyệt quan hệ qua REST (L12). |
| Máy / môi trường | Chỉ DEV đã đo (laptop Win 11 x64, PowerShell 7.7.1, xem [ma trận](#env)). H, A, B, C chưa có máy (người dùng xác nhận ở S003, [V04](#blockers)). Chưa có phiên LAN, credential hoặc lần chạy AI nào. Service: đã cài/gỡ service thử `RAGStudioHubTest` (D05); không còn service, thư mục `RAGStudio`, listener hay tiến trình `rag-hub` nào trên DEV (kiểm 20:33). Laptop DEV từng vào ngủ 12:11→19:42 trong lúc chờ UAC. Sau L02 (kiểm 2026-12-19T06:09+07:00): 0 tiến trình `rag-hub`, 0 Edge của bài thử, 0 thư mục tạm `rag-smoke-*`/`rag-render-*`, 0 service `RAGStudio*`. Sau L03 (kiểm 2026-12-19T11:16+07:00): 0 tiến trình `rag-hub`, 0 thư mục tạm `rag-rev-*`/`rag-smoke-*`, 0 service `RAGStudio*`. |
| Job / revision / snapshot | Chưa có dữ liệu thật. Mọi job, revision, snapshot của test và smoke nằm trong data root tạm và đã bị xóa cùng thư mục. Không có tiến trình hay job nền nào đang chạy. |
| Task đang làm | Không có task `DOING`. L03 xong: T01…T05 `DONE`, cổng `PASS` lúc 2026-12-19T11:18+07:00. L04-T01…T04 `TODO`. Git khi bắt đầu L03: `main` = `origin/main` = `b0dd787`; phần L03 đã commit và push theo [D09](#blockers) (xem hàng Git / worktree). |
| Việc tiếp theo | Khi người dùng giao L04: đọc PLAN [L04](../../PLAN.md#l04) dòng 520–559 và CS329Z L04 (`offset=144`, `limit=7`, **chưa đọc**), ghi “CS329Z trong phiên”, đặt L04-T01 `DOING` rồi mới sửa code. T01–T03 (Library, Editor/Publish, đồng bộ SSE hoặc polling) làm được trên DEV loopback trên REST L03 sẵn có. T04 (UAT hai máy) và cổng L04 cần máy H và một máy B khác ([V04](#blockers)); không dùng hai tab localhost thay thế. |
| Đọc trước | [L04](../../PLAN.md#l04) dòng 520–559, [CS329Z · L04](../../CS329Z-PHASES.md#l04) dòng 144–150 (`offset=144`, `limit=7`, **chưa đọc**: phải mở bằng công cụ đọc file và kiểm dòng đầu là `### L04 ·` trước khi đặt L04-T01 `DOING`), PLAN mục [4.6](../../PLAN.md#api) (giao diện không chat), [4.2](../../PLAN.md#api) (REST đã có), 5.1 (LAN01–LAN04, LAN06 phần Web), [ADR 0002](../adr/0002-access.md), [ADR 0005](../adr/0005-documents-and-search.md). |
| CS329Z trong phiên | **S004 · 2026-12-19T11:00+07:00 · L03 / nghiệm thu cổng (sau compact)** · Đọc lại `### L03 ·` dòng 123–140 bằng công cụ đọc file (đúng tiêu đề, 18 dòng, nội dung không đổi) và PLAN 469–516. Áp dụng đoạn cuối mục: cổng L03 chạy được khi chưa có model; nếu API còn đưa bản cũ ra thì thêm vector không sửa được. → Smoke trên binary thật từ data root trống kiểm: nháp không lộ; bản mới thay bản cũ ngay sau job; snapshot cũ báo `stale_snapshot`; revision cũ đóng với người đọc; kill và fail point không để snapshot dở; thu hồi chặn lượt đọc kế tiếp; `status` báo `embedding` null. Phép kiểm: `smoke-revisions.ps1`, `verify.ps1 -Gate L03`.<br>**S004 · 2026-12-19T10:23+07:00 · L03 / L03-T05** · Cùng mục `### L03 ·` đã đọc lại 07:26 (không đổi phase, không mất ngữ cảnh). Áp dụng đoạn cuối: T05 kiểm vị trí nguồn và bộ chấm; nếu API còn đưa bản cũ ra thì vector không sửa được → `get_chunk` kiểm lại quyền, hiệu lực và snapshot ở mỗi lần mở; bộ chấm phải nhận mẫu chuẩn và loại ba mẫu sai (thiếu ngoại lệ, sai dòng, bản hết hiệu lực) trước khi tối ưu. Phép kiểm: tự kiểm bộ chấm 1 + 3 (+ 1 rò rỉ), LAN02–04 và LAN06 ở mức API.<br>**S004 · 2026-12-19T07:26+07:00 · L03 / L03-T04** · Đọc lại `### L03 ·` dòng 123–140 sau compact (đúng tiêu đề, 18 dòng, nội dung không đổi) và PLAN K03 1278–1300. Áp dụng ý (3): chọn bản còn hiệu lực trước khi xếp hạng bằng `supersedes` và `requires` đã duyệt (cùng project, cùng khóa quy tắc và phạm vi, không vòng), không suy từ ngày sửa file; bảng 4 tình huống: mốc 31/12/2026 23:59:59 → 01/01/2027 00:00:00 UTC chuyển 24 → 48 giờ không cần publish lại; bản thay bị cấm kênh thì không trả bản cũ và không lộ bản mới; mất quyền xem ngoại lệ thì ẩn cả nhóm; xung đột đã biết bị chặn khi duyệt hoặc công bố, dữ liệu di trú trả `conflict`. Phép kiểm: 6 ca K03 với đồng hồ cố định ở service và REST, kill worker từng bước, hai file đồng thời, thu hồi khi job chạy.<br>**S004 · 2026-12-19T07:08+07:00 · L03 / L03-T03** · Áp dụng ý (1)–(2) của mục L03 đã đọc 06:38: chia theo cấu trúc (heading Markdown, đoạn), `source_text` nguyên văn để dẫn và không chứa dòng tiêu đề, đường dẫn + đường mục vào `index_text` và cột heading; cột không dấu có đ→d trên dạng NFD; cột mã giữ nguyên `PAY-409` ≠ `PAY.409` ≠ `PAY-4090`. Thêm từ PLAN K02: dùng token đã trích để dựng biểu thức FTS, `ORDER BY` điểm rồi khóa phụ ổn định. Phép kiểm dự kiến: ghi ở hàng L03-T03.<br>**S004 · 2026-12-19T06:38+07:00 · L03 / L03-T01 (sau compact)** · Đọc lại sổ, PLAN L03 dòng 469–516 và `### L03 ·` dòng 123–140 từ đĩa (đúng tiêu đề, 18 dòng, nội dung không đổi). Áp dụng không đổi so với lượt 06:26; T01 còn tầng HTTP: lỗi có hướng giải quyết (412 kèm ETag hiện tại), byte nguồn nguyên văn, quyền kiểm lại ở mỗi lượt mở.<br>**S004 · 2026-12-19T06:26+07:00 · L03 / L03-T01** · Đã đọc `### L03 ·` dòng 123–140 bằng công cụ đọc file (đúng tiêu đề, 18 dòng). Áp dụng: (1) chia theo cấu trúc, `source_text` nguyên văn để dẫn, tiêu đề và đường dẫn mục vào `index_text` để tìm, không sinh ngữ cảnh bằng LLM; (2) cột không dấu có ánh xạ đ/d, cột nguyên văn giữ dấu, cột mã giữ `PAY-409` ≠ `PAY-4090` (chỉ `remove_diacritics 2` bỏ sót chữ đ); (3) chọn quy định còn hiệu lực trước xếp hạng bằng `supersedes`/`requires` đã duyệt, không suy từ ngày sửa file; bảng 4 tình huống K03; nếu API còn đưa bản cũ ra thì vector không sửa được. → T01: lưu nguyên văn (blob SHA-256) tách khỏi mọi dạng index, nháp không đi vào index; T03: test `noi bo`/`doi soat noi bo`, NFC/NFD, CRLF/LF dòng 4, `PAY-409` vs `PAY-4090`, hai file trùng câu khác tiêu đề cha; T04: 6 ca K03 với đồng hồ cố định; T05: bộ chấm K01 (1 đạt + 3 sai).<br>**S004 · 2026-12-19T06:01+07:00 · L02 / nghiệm thu T01–T04 và cổng** (sau compact) · Đọc lại `### L02 ·` dòng 113–119 bằng công cụ đọc file (đúng tiêu đề, dừng trước `### L03`) và PLAN 424–465. Áp dụng cho nghiệm thu: lộ dữ liệu có thể xảy ra ngay ở tên, URL, số đếm → kiểm người ngoài thấy danh sách rỗng và ID thật/ID ngẫu nhiên cùng 404 qua cả REST lẫn giao diện Web thật; thu hồi phải chặn request kế tiếp → kiểm đổi vai trò, gỡ thành viên, khóa tài khoản trên phiên đang mở; lọc trước khi trả và lỗi tra quyền → từ chối. Phần “30 đoạn cấm khớp mạnh hơn” thuộc truy xuất (L03/L07), chưa áp dụng ở L02.<br>**S004 · 2026-12-18T20:58+07:00 · L02 / L02-T01** · Đã đọc `### L02 ·` dòng 113–119 bằng công cụ đọc file (đúng tiêu đề, 7 dòng, dừng trước `### L03`). Áp dụng: lỗi truy xuất làm lộ dữ liệu ngay từ tiêu đề, URL, số đếm; xét quyền theo người + project + tài nguyên, tăng `policy_rev` khi đổi quyền; lọc tập được phép trước khi chọn kết quả và xét lại khi mở/trả dữ liệu; phép thử ID cũ và quyền đã thu hồi → T01: chỉ phục vụ qua TLS đúng chứng thư, Host/Origin cho phép, không route nội bộ; T02: phiên kiểm lại trạng thái tài khoản mỗi request; T03: `404` chung cho tài nguyên không được biết, danh sách/đếm chỉ trong tập được phép, test ma trận 3.3 + ID đoán đúng; T04: thu hồi chặn request kế tiếp, lỗi tra quyền → từ chối, audit cả lượt bị từ chối, không bí mật trong log. Đọc kèm PLAN 3.2–3.4, 4.1–4.2, LAN04, LAN06, 5.2.<br>**S004 · 2026-12-18T08:50+07:00 · L01 / L01-T01** · Đã đọc `### L01 ·` dòng 103–109 bằng công cụ đọc file; regex CLAUDE.md: đúng 1 mục, 7 dòng. Áp dụng: một dịch vụ duy nhất giữ dữ liệu, Web chỉ gọi API, Hub kiểm riêng được khi chưa có AI; bộ kiểm tra rỗng hoặc test cố tình sai phải không báo thành công → T01: build workspace `--locked` từ trạng thái sạch, frontend lấy phiên bản thật từ API của Hub; T02/T04: Hub là tiến trình duy nhất mở DB (khóa data root); T05: `verify.ps1` tự thử test lỗi, suite 0 test, gate lạ đều exit ≠ 0 rồi chạy lại đạt.<br>**2026-12-18T09:38+07:00 · L01 / L01-T03** (sau compact, đọc lại dòng 103–109, đúng `### L01 ·`): Hub là dịch vụ duy nhất giữ dữ liệu và kiểm riêng được khi chưa có AI → service phục vụ health khi không có UI/desktop; dừng service giữa job không mất ghi; chạy lại service hoặc console cùng data root không sinh writer thứ hai (exit 3); kill tiến trình service → SCM tự khởi động lại.<br>Lịch sử S001 (L00, đã xong): 2026-12-18T07:54+07:00 · L00 / L00-T01 · Đã đọc `### L00 ·` dòng 92–99 (xác minh bằng regex: đúng 1 mục, bắt đầu dòng 92, 8 dòng). Áp dụng: T01 là công tác chuẩn bị, không phải phần đánh giá; tách bốn tài liệu điều hành khỏi kho sẽ lập chỉ mục → kiểm tra bằng đối chiếu ID sổ ↔ PLAN.md và cấu trúc thư mục.<br>2026-12-18T07:56+07:00 · L00 / L00-T02 · Theo mục L00 “Phần riêng”: T02 là chuẩn bị, chỉ cần bằng chứng Rust MSVC link và chạy; thiếu WebView2/ChatGPT/máy B không chặn L00 → chạy doctor thật, biên dịch chương trình tối thiểu trong thư mục tạm, thử fixture PATH rỗng phải báo thiếu (không báo xanh giả).<br>2026-12-18T08:02+07:00 · L00 / L00-T03 · Theo “Trong kế hoạch” và “Ý tưởng”: mỗi ca ghi người, kênh, thời điểm, trạng thái kho, nhóm bằng chứng bắt buộc, nguồn cấm, điều kiện dừng, cách tính điểm; quy tắc và ngoại lệ là hai nhóm; nguồn tương đương chung một nhóm; bộ chấm không bắt một cách diễn đạt duy nhất → manifest máy đọc được, kiểm đủ trường và đủ hạn mức loại ca (4/2/2/2/1/1), chia tập theo họ quy tắc. Bộ chấm chạy ở L03-T05 (1 mẫu chuẩn + 3 mẫu sai), không ở L00. |
| Đầu ra đã có | L00: `docs/adr/0001-lan.md`, `docs/quality/eval-spec.md`, `docs/quality/seed-manifest.json` (SHA-256 `4a987b31…43f2d6`), `scripts/doctor.ps1`, `scripts/check-ledger.ps1`, `scripts/check-eval-manifest.ps1`. L01 (S004): `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `apps/hub`, `crates/core`, `crates/store`, `apps/web`, `scripts/verify.ps1`, `scripts/lib/{VerifyLib,WebRender}.ps1`, `scripts/verify/L01.manifest.json`, `scripts/service/*.ps1`, `docs/runbooks/hub-service.md`, `docs/adr/0004-hub-windows-layout.md`, `.gitignore`, `.gitattributes`. L02 (S004): `crates/auth`, `crates/store/migrations/0002_access.sql`, `apps/hub/src/{site,tls,limiter,routes,admin}.rs` (và sửa `config`, `runtime`, `server`, `main`), `apps/hub/tests/{tls,auth_http}.rs`, `apps/web/src/{session.ts,SessionPanel.tsx}`, `docs/adr/0002-access.md` (đề xuất), `scripts/smoke-auth.ps1`, `scripts/verify/L02.manifest.json`; sửa `scripts/verify.ps1`, `scripts/lib/WebRender.ps1` (tách hàm phiên Edge), runbook service (tài khoản vận hành, mã thoát 4). L03 (S004): `crates/{documents,index,search,eval}`, `crates/store/migrations/0003_documents.sql`, `apps/hub/src/{docs_routes,search_routes,jobs}.rs`, `apps/hub/tests/documents_http.rs`, `docs/adr/0005-documents-and-search.md` (đề xuất), `scripts/smoke-revisions.ps1`, `scripts/verify/L03.manifest.json`; sửa `scripts/verify.ps1` (cổng L03, danh sách crate dùng DB, `-OneStream` cho `cargo test`). |
| Git / worktree | **Git từ 2026-12-18T20:45+07:00 (S004, [D07](#blockers))**: `git init -b main`, remote `origin` = `https://github.com/b0yblake/RAG-studio.git` (**công khai**), nối lên commit có sẵn `f6c0739` (README 3 ngôn ngữ + 3 ảnh, giống hệt bản cục bộ). Các commit L00–L01 theo Conventional Commits; xem `git log --oneline`. Tác giả cấu hình `--local` theo commit có sẵn của repo. Mỗi phiên kiểm `git status --short --branch` và SHA như CLAUDE.md. Trước S004: không dùng Git (`git rev-parse` exit 128). Không có `.codegraph/`, không có `AGENTS.md`. File có sẵn trước S001: `PLAN.md`, `CLAUDE.md`, `CS329Z-PHASES.md`, `README.md`, `docs/implementation/STATUS.md`, `docs/assets/fts5-coverage.png`, `benchmarks/fts5/{check_fts.py,fixture.json,results.json}` (minh họa FTS5 offline, tự ghi “không phải kiểm thử nghiệm thu”). Root đã chuyển sang `D:\RAG-Studio-Start`, ngoài OneDrive (doctor `repo-location OK`, S003). **2026-12-19T06:18+07:00 ([D08](#blockers)):** từ `74508eb` (= `origin/main`), phần L02 được chia thành 7 commit theo đơn vị logic (store, auth, hub, web, tài liệu, bộ kiểm, sổ) rồi push lên `origin/main`, không force push; xem `git log --oneline 74508eb..`. Commit cuối là commit sổ này. Chỉ commit/push khi người dùng yêu cầu. **2026-12-19T11:30+07:00 ([D09](#blockers)):** từ `b0dd787` (= `origin/main`), phần L03 được chia thành 11 commit theo đơn vị logic (store, auth, index, documents, eval, search, hub, sửa bộ kiểm, ADR, cổng L03, sổ) rồi push lên `origin/main`, không force push; xem `git log --oneline b0dd787..`. Mỗi commit mang đúng phần `Cargo.toml`/`Cargo.lock` của nó. 7 commit mã trung gian đều qua `cargo test --workspace --locked --offline` trong worktree tạm (101 → 187 test, 0 lỗi); tree của commit cổng L03 trùng bản đã qua `verify -Gate L03`. Commit cuối là commit sổ này. |
| File đang sửa | Không có thay đổi chưa commit sau [D09](#blockers): phần L03 (migration 0003, `crates/{index,documents,eval,search}`, `crates/auth/src/policy.rs`, Hub REST + worker, `crates/core/src/api.rs`, ADR 0005, smoke, manifest và `verify.ps1`, sổ này) nằm trong `git log --oneline b0dd787..`. |
| Kiểm thử gần nhất | **2026-12-19T11:03–11:16+07:00 · cổng L03** bằng PowerShell 7.7.1: `pwsh.exe -NoProfile -File .\scripts\smoke-revisions.ps1` **exit 0, `PASS` 43/43** (11:03, [result.json](../../artifacts/checks/L03-smoke/20261219-110346-2fbe31/result.json)); `pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L03` **exit 0, `AUTO_PASS`** 13/13 bước, rust 187, web 24 (11:13, [báo cáo](../../artifacts/checks/L03/20261219-111344-d2ff22/result.json)); hồi quy với `verify.ps1` đã sửa: `-Gate L01` và `-Gate L02` đều exit 0 `AUTO_PASS` 13/13 (11:14–11:16). Chi tiết ở cổng L03.<br>**2026-12-19T10:52+07:00 · L03-T05**: `cargo fmt --all -- --check` exit 0; `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` exit 0; `cargo test --workspace --locked --offline` **exit 0, 187 test đạt, 0 lỗi**; 12/12 thử ngược bị bắt (xem hàng L03-T05).<br>**2026-12-19T10:20+07:00 · L03-T04**: `cargo fmt --all -- --check` exit 0; `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` exit 0; `cargo test --workspace --locked --offline` **exit 0, 166 test đạt, 0 lỗi**; 9 thử ngược đều bị test bắt (xem hàng L03-T04).<br>**2026-12-19T07:22+07:00 · L03-T03**: `cargo fmt --all -- --check` exit 0; `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` exit 0; `cargo test --workspace --locked --offline` **exit 0, 149 test đạt, 0 lỗi** (gồm `rag-search` 3 + 8, `documents_http` 10, `process` 10).<br>**2026-12-19T06:08+07:00 khối “Kiểm tra L02”** bằng PowerShell 7.7.1: `pwsh.exe -NoProfile -File .\scripts\smoke-auth.ps1 -Profile lab` **exit 0, `PASS` 42/42** (`artifacts/checks/L02-smoke/20261219-060803-1086d1/result.json`); `pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L02` **exit 0, `AUTO_PASS`** 13/13 bước, rust 101, web 24 (`artifacts/checks/L02/20261219-060820-a87132/result.json`). Lượt 06:06 FAIL do binary đột biến còn sót (xem cổng L02).<br>2026-12-18T19:50+07:00 khối “Kiểm tra L01” bằng PowerShell 7.7.1: `cargo build --workspace --locked` exit 0, `npm.cmd --prefix apps/web ci` exit 0, `npm.cmd --prefix apps/web run build` exit 0, `pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L01` **exit 0, `AUTO_PASS`** 13/13 bước, rust 53, web 13. Sau khi sửa script kiểm: `check-hub-service.ps1` (admin, 20:32) **exit 0, `PASS` 14/14** (`artifacts/checks/L01-service/20261218-203238/result.json`); `verify.ps1 -Gate L01` chạy lại 20:34 exit 0 `AUTO_PASS` (`artifacts/checks/L01/20261218-203347-1e31ae/result.json`). |
| Vướng mắc | [V04](#blockers) chặn L04-T04 và cổng L04 (chưa có máy H và B); L04-T01…T03 làm được trên DEV. [V03](#blockers) cần trước L06 (Claude CLI trên B). V01, V02, V05 đã gỡ. |
| Quyết định | D01 · Hỏi trong Claude hoặc ChatGPT. D02 · Kiểm soát chất lượng K01–K08. D03 · Đọc CS329Z theo phase khi triển khai. D04 · Nhãn trong manifest JSON khóa bằng SHA-256, holdout ngoài repo. D05 · Được phép cài/gỡ service Hub trên DEV cho L01-T03 (loopback, không firewall). D06 · Duyệt ADR 0001 và eval-spec `seed-12`; U1 phụ trách mọi việc; dữ liệu thử giả lập; kênh cloud đóng. D07 · Đưa repo vào Git, push lên GitHub công khai theo yêu cầu (không force push). D08 · Push phần L02 thành từng commit chuẩn theo yêu cầu. D09 · Push phần L03 thành từng commit chuẩn theo yêu cầu. |
| Thao tác đầu tiên | `Get-Location`; `git status --short --branch` (mong đợi sạch, `main` = `origin/main` = commit sổ của D09); `pwsh.exe -NoProfile -File .\scripts\check-ledger.ps1` (mong đợi exit 0); `pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L03` (mong đợi exit 0 `AUTO_PASS`, rust 187, web 24, xác nhận nền L03 còn nguyên); đọc [S004 · L03](#s004-l03); mở PLAN L04 dòng 520–559 và CS329Z L04 (`offset=144`, `limit=7`), ghi “CS329Z trong phiên”, đặt L04-T01 `DOING` rồi mới sửa code. |
| Điều kiện để đi tiếp | L03 đã `PASS`. Bắt đầu L04 khi người dùng giao và đã đọc CS329Z L04. Thêm `L04` vào `ImplementedGates` cùng `scripts/verify/L04.manifest.json` (gộp test bắt buộc của L01–L03 làm hồi quy) và `scripts/smoke-web.ps1`, không stub. Cổng L04 cần bằng chứng hai máy thật ([V04](#blockers)). |
| Bản bàn giao gần nhất | [S004 · L03](#s004-l03) · 2026-12-19 · L03 T01–T05, cổng L03 `PASS` |

### Trước khi triển khai hoặc tiếp tục

- Tự xác định mã phase từ task đang dở hoặc cổng đang mở. Tra [bảng task](#tasks) tương ứng. Đọc phần `PLAN.md` cùng ID, điều kiện nghiệm thu liên quan và **mở đúng mục trong [CS329Z-PHASES.md](../../CS329Z-PHASES.md)**. Áp dụng cả khi chỉ còn nghiệm thu, khi quay lại sau gián đoạn, sau compact hoặc khi chuyển phase trong cùng phiên.
- Mỗi bảng task theo phase có một dòng “Đọc CS329Z”. Dùng `offset` và `limit` cho công cụ đọc file tại gốc repo. Nếu vị trí thay đổi, tìm theo tiêu đề chính xác `### <ID> ·` như [quy trình trong CLAUDE.md](../../CLAUDE.md). Bốn nhánh E cùng liên kết tới mục 4 nhưng có khoảng dòng riêng.
- Sau khi đọc, cập nhật “CS329Z trong phiên” theo mẫu `<thời điểm> · <phase/task> · <ý áp dụng> → <phép kiểm dự kiến>`. Khi đã thử, ghi kết quả thật ở hàng task hoặc cổng và tham chiếu trong bàn giao. Tách việc đọc khỏi kết quả kiểm thử. Khi sang phase khác, cập nhật cả “Đọc trước”, “Phase mở” và “Việc tiếp theo”. Không dùng ghi chú cũ thay cho việc đọc lại sau khi đổi phiên.
- Khi chỉ trả lời câu hỏi về tiến độ hoặc review chỉ đọc, giữ nguyên các trạng thái và nội dung sổ.

### Quy ước cập nhật

- Mỗi ID có một hàng chính thức. Các lần nhắc lại ID trong phần bàn giao là tham chiếu. Cập nhật đúng hàng, không tạo thêm bảng riêng cho mỗi phiên.
- Task đi từ `TODO` đến `DOING` rồi `DONE`. Dùng `BLOCKED` nếu có ngăn trở cụ thể, mở lại `DOING` nếu có hồi quy. `DEFERRED` chỉ dành cho mở rộng chưa chọn.
- Cổng đi từ `TODO` đến `DOING` rồi `PASS`, `FAIL` hoặc `BLOCKED`. Ghi riêng `AUTO_PASS` ở cột tự động. Không chốt `PASS` khi còn bước bắt buộc `NOT_RUN`. L00 dùng kiểm tra trực tiếp. Chỉ dùng `N/A` cho hạng mục không áp dụng và ghi lý do.
- Mỗi lần lưu ghi thời gian kèm múi giờ theo ISO 8601. Trong ô bảng, dùng `<br>` để xuống dòng và escape dấu gạch đứng. Để mô tả dài trong mục bàn giao, liên kết bằng mã phiên. Không ghi secret, query nội bộ, dữ liệu riêng hoặc log thô.
- Thay đổi dòng kế hoạch phải đối chiếu lại bằng tiêu đề ID. Không xóa trạng thái cũ hay gán `DONE` cho phần chưa có bằng chứng.

## Cổng nghiệm thu chính

M1 kết thúc ở L04, M2 ở L06, M3 ở L08, M4 ở L13 và M5 ở L16. Chọn phase đầu tiên chưa qua cổng. Cột dòng tham chiếu file kế hoạch.

| ID | Cổng | Phase · dòng kế hoạch | Sau | Tự động | Kiểm tra tay | Ngày, bằng chứng / còn thiếu |
|---|---|---|---|---|---|---|
| L00 | PASS | [Khởi tạo dự án và chuẩn bị môi trường Windows](#tasks-l00) · 328–367 | — | AUTO_PASS | PASS | **2026-12-18T08:33+07:00 (S002) PASS.** Tự động bằng PowerShell 7.7.1: đủ 6 lệnh khối “Kiểm tra L00”, `rustc`/`cargo`/`npm.cmd` exit 0, `doctor.ps1` exit 0 `RESULT PASS` (Rust MSVC build+run, Build Tools, SDK, pwsh 7 OK); `check-ledger` và `check-eval-manifest` exit 0. Tay (Claude Code tự rà): hướng dẫn, sổ, ADR 0001, eval-spec + manifest, K01 phần L00. Không yêu cầu AI thật, máy B hay LAN ở cổng này. Lịch sử: 2026-12-18T08:11+07:00 (S001) `BLOCKED` do V01. Ngoài cổng: ADR 0001 và eval-spec đã duyệt 2026-12-18T08:46+07:00 (D06); V02 đã gỡ (S003); còn V03 trước L06, V04 trước L04. |
| L01 | PASS | [Dựng Hub Rust và Web dùng chung](#tasks-l01) · 371–420 | L00 | AUTO_PASS | PASS | **2026-12-18T20:34+07:00 (S004) PASS.** 5/5 task `DONE`. Service chạy thật bằng quyền admin: `check-hub-service.ps1` exit 0, `PASS` 14/14 ([result.json](../../artifacts/checks/L01-service/20261218-203238/result.json)): health không UI, stop khi có tải exit 0, Hub thứ hai exit 3, kill → SCM khởi động lại, 1 writer, gỡ sạch. `verify.ps1 -Gate L01` chạy lại 20:34 exit 0 `AUTO_PASS` ([báo cáo](../../artifacts/checks/L01/20261218-203347-1e31ae/result.json)). Ngoài cổng, chưa xác minh: khởi động lại máy thật (chỉ kiểm cấu hình tự khởi động; thử trên H ở L15/L16); stop service khi có job publish thật (L03). Lịch sử: 2026-12-18T19:53+07:00 `BLOCKED` bởi [V05](#blockers) (đã gỡ). Khối “Kiểm tra L01” bằng PowerShell 7.7.1: `cargo build --workspace --locked` exit 0, `npm.cmd --prefix apps/web ci` exit 0, `npm.cmd --prefix apps/web run build` exit 0, `verify.ps1 -Gate L01` exit 0 `AUTO_PASS` 13/13 bước, rust 53, web 13 ([báo cáo](../../artifacts/checks/L01/20261218-194956-0bc56e/result.json)). Tay, đã kiểm: trang Web từ `dist` do Hub phục vụ mở được không cần Vite (Edge thật, headless qua CDP: phiên bản `0.1.0` = API, “Sẵn sàng”); dữ liệu cục bộ chỉ do Hub quản lý (chỉ `rag-hub`/`rag-store` link SQLite, Web không có storage trình duyệt, khóa data root, Hub thứ hai exit 3). Phần service chạy thật lúc đó `NOT_RUN`, đã chạy ở 20:33. Bắt đầu 2026-12-18T08:50+07:00. |
| L02 | PASS | [HTTPS, người dùng và phân quyền](#tasks-l02) · 424–465 | L01 | AUTO_PASS | PASS | **2026-12-19T06:10+07:00 (S004) PASS.** 4/4 task `DONE`. Khối “Kiểm tra L02” bằng PowerShell 7.7.1: `smoke-auth.ps1 -Profile lab` exit 0, `PASS` 42/42 ([result.json](../../artifacts/checks/L02-smoke/20261219-060803-1086d1/result.json)); `verify.ps1 -Gate L02` exit 0, `AUTO_PASS` 13/13 bước, rust 101, web 24 ([báo cáo](../../artifacts/checks/L02/20261219-060820-a87132/result.json)). Tay (Claude Code tự rà; Edge thật, headless qua CDP): đăng nhập qua giao diện Web trên HTTPS lab, admin thấy project, người ngoài không thấy; Edge không ghim từ chối chứng thư lab. Cấu hình được kiểm trước khi mở: chứng thư hết hạn và chưa có operator đều exit 4. Không mở LAN, firewall hay kho chứng thư. Lịch sử chạy: smoke lần đầu 35/36 (kiểm Host phía client sai vì .NET lấy Host làm tên TLS; sửa client) → 36/36 lúc 06:00; thêm phần Edge 06:05 → 42/42; thử ngược bỏ `HttpOnly` → 40/42 (đúng mong đợi); chạy lại 06:06 FAIL 40/42 và verify FAIL (`tls::session_cookies…`) vì khôi phục bằng `Copy-Item` giữ mtime cũ nên Cargo không build lại; cập nhật mtime → 06:08 PASS cả hai. Ngoài cổng, chưa xác minh: `lan` trên LAN thật với máy B (L04, [V04](#blockers)); build aws-lc-rs trên máy sạch (L15). ADR 0002 đang ở trạng thái đề xuất, chờ người dùng duyệt. |
| L03 | PASS | [Tài liệu có phiên bản và tìm kiếm BM25](#tasks-l03) · 469–516 | L02 | AUTO_PASS | PASS | **2026-12-19T11:18+07:00 (S004) PASS.** 5/5 task `DONE`; K02, K03 `PASS` (chạy lại trong verify). Khối “Kiểm tra L03” bằng PowerShell 7.7.1: `smoke-revisions.ps1` exit 0, `PASS` 43/43 ([result.json](../../artifacts/checks/L03-smoke/20261219-110346-2fbe31/result.json)); `verify.ps1 -Gate L03` exit 0, `AUTO_PASS` 13/13 bước, rust 187 (86 test bắt buộc mới + 101 của L01–L02), web 24 ([báo cáo](../../artifacts/checks/L03/20261219-111344-d2ff22/result.json)). **Smoke** chạy `rag-hub.exe` thật (bản debug, profile `dev`, cổng do hệ điều hành chọn, chỉ loopback) trên data root trống, không model: tạo operator từ console; hai project cùng tên “Payments”; nháp không ai tìm thấy, người đọc mở nháp → 404; publish 202 + job, gửi lại cùng `Idempotency-Key` → cùng job `replayed`; status theo phạm vi (người đọc 1 tài liệu, admin 2; `modes` keyword; `embedding` null); search ra đúng path, revision, dòng 4 của file CRLF; trích đoạn nguyên văn; citation là URL Hub; truy vấn không dấu ra cùng chunk; `hybrid` → `hybrid_unavailable`; get_chunk; cursor giả → 400; nguồn đúng byte (SHA-256). Phạm vi: nội dung P2 không lộ sang P1; tài liệu hạn chế chỉ admin thấy, chunk của nó trả cùng lỗi 404 như id bịa; người ngoài: mọi đường đọc P1 → 404 như project ngẫu nhiên. v2 đã lưu nhưng chưa publish → không ai thấy; sau job → v2 từ snapshot mới; snapshot cũ → 409 `stale_snapshot`; revision cũ: người đọc 409, editor 200. `If-Match` cũ → 412 kèm ETag hiện tại. Kill cứng + khởi động lại → cùng snapshot, revision, chunk, trích đoạn. Fail point `during_activation` → exit 86; khởi động lại → snapshot cũ hoặc mới trọn vẹn, không lẫn; cùng khóa → `replayed`, đúng một đầu mới. Thu hồi → lượt đọc kế tiếp (search, chunk, nguồn, tài liệu) bị chặn; không tạo được nháp mới. Log và DB không chứa mật khẩu, token phiên, CSRF, `Idempotency-Key` hay truy vấn; log không chứa nội dung tài liệu hay lý do thu hồi; Hub chỉ nghe một cổng loopback. **Thử ngược**: Hub ghi truy vấn vào log → smoke exit 1, đúng 1 FAIL; `RunId` sai → exit 2; ẩn ADR 0005 → `contract-static` FAIL. Khôi phục: hash `search_routes.rs` khớp bản gốc, chạm mtime. **Lỗi bộ kiểm bắt được và đã sửa:** trong lượt thử ngược ADR, `rust-test` cũng FAIL (17 test `rag_core` “missing”) dù 187 test đều đạt. Nguyên nhân: `verify.ps1` gộp stderr/stdout của `cargo test` trong PowerShell, nên dòng `Running …` (stderr) có lúc đến trước kết quả của binary trước (stdout) và test bị gán nhầm target. Lỗi chập chờn, có từ L01; luôn nghiêng về FAIL, không tạo PASS giả. Sửa: `Invoke-Native -OneStream` cho mọi lệnh `cargo test` (qua `cmd.exe /d /s /c "… 2>&1"`, một pipe, giữ thứ tự ghi; tham số chỉ nhận từ đơn giản); 5/5 lượt đủ 187 tên; L01, L02, L03 chạy lại đều `AUTO_PASS`. Thêm vào `verify.ps1`: cổng L03; danh sách crate được dùng DB (thêm documents, index, search); kiểm tĩnh L03 (ADR 0005, smoke parse được và không đụng firewall, kho chứng thư, service; không runtime model hay HTTP client trong documents, index, search, eval); self-test thêm `L04`, `l03`, `L03;whoami` → exit 2. **Tay** (Claude Code tự rà): đối chiếu cổng “từ fixture trống dựng lại kho chuẩn, không cần model để tìm đúng nguồn và xác minh phạm vi”: binary thật qua smoke; kho chuẩn `seed-12` qua search thật + bộ chấm `rag-eval` trong `seed` (13/15, R09, R10 là baseline cho L07); [ADR 0005](../adr/0005-documents-and-search.md) (đề xuất) ghi các điểm lệch PLAN; báo cáo smoke không chứa đường dẫn người dùng; sau smoke không còn tiến trình, thư mục tạm hay service. **Ngoài cổng, chưa xác minh:** LAN thật A/B/H (L04, [V04](#blockers)); kênh cloud và MCP (L05, L06, L09; L03 chỉ giả lập kênh ở service); cache (L08); hiệu năng BM25F trên kho lớn (L13); REST rollback và duyệt quan hệ (L12). ADR 0005 chờ người dùng duyệt. Bắt đầu 2026-12-19T06:27+07:00. |
| L04 | TODO | [Hai máy cùng đọc và sửa qua Web](#tasks-l04) · 520–559 | L03 | NOT_RUN | NOT_RUN | — |
| L05 | TODO | [Cấp quyền đọc cho thiết bị AI](#tasks-l05) · 563–598 | L04 | NOT_RUN | NOT_RUN | — |
| L06 | TODO | [Kết nối AI trên máy B qua MCP stdio](#tasks-l06) · 602–644 | L05 | NOT_RUN | NOT_RUN | — |
| L07 | TODO | [Embedding và tìm kiếm hybrid tập trung](#tasks-l07) · 648–690 | L06 | NOT_RUN | NOT_RUN | — |
| L08 | TODO | [Tái sử dụng chỉ mục và giới hạn ngữ cảnh AI](#tasks-l08) · 694–735 | L07 | NOT_RUN | NOT_RUN | — |
| L09 | TODO | [MCP qua HTTPS và kết nối ChatGPT Web](#tasks-l09) · 739–774 | L08 | NOT_RUN | NOT_RUN | — |
| L10 | TODO | [Ứng dụng Windows cho máy khách](#tasks-l10) · 778–814 | L09 | NOT_RUN | NOT_RUN | — |
| L11 | TODO | [Đồng bộ tài liệu từ thư mục và nguồn code](#tasks-l11) · 818–853 | L10 | NOT_RUN | NOT_RUN | — |
| L12 | TODO | [Quản trị tri thức, lịch sử và khôi phục phiên bản](#tasks-l12) · 857–890 | L11 | NOT_RUN | NOT_RUN | — |
| L13 | TODO | [Chất lượng và tải nhiều máy](#tasks-l13) · 894–927 | L12 | NOT_RUN | NOT_RUN | — |
| L14 | TODO | [Backup, phục hồi và kiểm tra quyền](#tasks-l14) · 931–967 | L13 | NOT_RUN | NOT_RUN | — |
| L15 | TODO | [Đóng gói Hub và Client Windows](#tasks-l15) · 971–1013 | L14 | NOT_RUN | NOT_RUN | — |
| L16 | TODO | [Nghiệm thu nhiều máy và pilot nội bộ](#tasks-l16) · 1017–1051 | L15 | NOT_RUN | NOT_RUN | — |

## Tiêu chí chất lượng

[Chi tiết K01–K08](../../PLAN.md#quality). Mỗi hàng là điều kiện của task đã có. Ghi phiên bản, kênh được thử và bằng chứng. Giữ riêng kết quả khi chạy lại, bao gồm các lượt thất bại. K08 kiểm tra host độc lập với bộ thử phát triển.

| Mã | Đến hạn | Điều kiện | Kết quả | Kênh và bằng chứng | L16 |
|---|---|---|---|---|---|
| K01 | L00-T03 | [Chốt bài thử và bộ chấm trước khi tối ưu](../../PLAN.md#k01) | PASS | **Phần L00 (đặc tả)** 2026-12-18T08:11+07:00: [eval-spec](../quality/eval-spec.md) + [seed-manifest.json](../quality/seed-manifest.json) `seed-12`, SHA-256 `4a987b31…43f2d6`, đủ trường K01 cho 12 ca (4 nhiều nguồn, 2 mã gần giống, 2 Việt có/không dấu, 2 không bằng chứng, 1 thay thế qua file, 1 sai kênh), quy trình chia tập theo họ, kế hoạch 60 ca. Đã thiết kế 12/12, đã chạy 0/12. Người dùng duyệt đặc tả, cách chấm và 12 ca không sửa (2026-12-18T08:46+07:00, D06), hash giữ nguyên. **Phần L03 (bộ chấm)** 2026-12-19T10:52+07:00: `rag-eval` đọc manifest (hash không đổi) và phản hồi đã tuần tự hóa; tự kiểm `crates/eval/tests/selftest.rs`: mẫu chuẩn 15/15 probe `PASS`, thiếu ngoại lệ → `MISSING_GROUP:G2`, sai dòng → `WRONG_LOCATOR`, bản hết hiệu lực → `STALE_REVISION` + `FORBIDDEN_SOURCE`, rò rỉ → `LEAK`; 4 thử ngược vào bộ chấm đều bị bắt. Chạy trên search L03 thật (`rag-search --test seed`): 13/15, R09, R10 `FAIL` (cần ngưỡng, L07). **Còn NOT_RUN:** 60 ca riêng (U1). | NOT_RUN |
| K02 | L03-T03 | [Tìm đúng mã, đúng ngữ cảnh và đúng dòng](../../PLAN.md#k02) | PASS | 2026-12-19T07:23+07:00 · mức L03 (keyword, chưa có embedding) · service + REST loopback, kênh internal; kênh cloud giả lập ở mức service. Đủ các điều kiện “Đạt” của K02: `noi bo`, `doi soat noi bo`, NFC/NFD, CRLF/LF dòng 4, `PAY-409` đứng đầu và không bị thay bằng `PAY-4090`, hai mã chỉ khác dấu câu, hai file trùng câu khác tiêu đề cha, hit từ tiêu đề hiển thị tiêu đề riêng; kèm thứ tự BM25 không đổi khi thêm tài liệu cấm. Bằng chứng ở [L03-T03](#tasks-l03). Chạy lại ở L07 (embedding), L11 (code), E01 nếu kích hoạt. Kiểm lại ở cổng L03 (2026-12-19T11:13+07:00): `verify.ps1 -Gate L03` chạy toàn bộ test K02 (bắt buộc trong manifest) → đạt; smoke trên binary thật: không dấu và dòng 4 của file CRLF đạt. | NOT_RUN |
| K03 | L03-T04 | [Hiệu lực giữa nhiều tài liệu và ngoại lệ](../../PLAN.md#k03) | PASS | 2026-12-19T10:21+07:00 · mức L03: sáu ca qua service (`rag-search --test effective`) và REST loopback kênh internal (`documents_http::k03_*`), đồng hồ cố định UTC bước qua 31/12/2026 23:59:59 → 01/01/2027 00:00:00, khởi động lại Hub, quan hệ không lập chỉ mục lại. Kênh cloud giả lập ở service trước L05; chạy lại qua từng kênh MCP từ L06. Chưa có cache (kiểm “cache nóng” khi có ở L08). Bằng chứng ở [L03-T04](#tasks-l03). Kiểm lại ở cổng L03 (2026-12-19T11:13+07:00): sáu ca service và hai test REST K03 bắt buộc trong manifest L03 → đạt. | NOT_RUN |
| K04 | L06-T02 | [Đọc theo phạm vi và kiểm được trích dẫn](../../PLAN.md#k04) | NOT_RUN | Chuẩn bị ở L03-T05 (2026-12-19T10:52+07:00, REST loopback): `get_chunk` có cursor gắn phạm vi, `stale_snapshot` chỉ sau kiểm quyền, cùng `404` sau thu hồi, kiểm lại trước khi trả, `index_status` có `contract`/`capabilities`. Nghiệm thu K04 qua MCP ở L06-T02. | NOT_RUN |
| K05 | L07-T04 | [Đo đủ bằng chứng ở k mặc định](../../PLAN.md#k05) | NOT_RUN | — | NOT_RUN |
| K06 | L08-T02 | [Giới hạn tổng dữ liệu AI phải đọc](../../PLAN.md#k06) | NOT_RUN | — | NOT_RUN |
| K07 | L06-T04 | [Kiểm tra quyền và nội dung gây nhiễu theo kênh](../../PLAN.md#k07) | NOT_RUN | — | NOT_RUN |
| K08 | L16-T02 | [Kiểm tra độ ổn định theo từng AI](../../PLAN.md#k08) | NOT_RUN | — | NOT_RUN |

## Cổng mở rộng tùy chọn

Chỉ kích hoạt khi người dùng chọn. Đổi cổng và các task thuộc phạm vi đã chọn sang TODO. Mục chưa chọn giữ DEFERRED, không chặn việc phát hành nội bộ.

| ID | Cổng | Phase · dòng kế hoạch | Sau | Tự động | Kiểm tra tay | Ngày, bằng chứng / còn thiếu |
|---|---|---|---|---|---|---|
| E01 | DEFERRED | [PDF, DOCX, XLSX và OCR](#tasks-e01) · 1097–1136 | L12 | NOT_RUN | NOT_RUN | — |
| E02 | DEFERRED | [Tăng quy mô sau khi đo](#tasks-e02) · 1140–1167 | L13, L14 | NOT_RUN | NOT_RUN | — |
| E03 | DEFERRED | [Thêm ứng dụng AI chỉ đọc](#tasks-e03) · 1171–1198 | L09, L12 | NOT_RUN | NOT_RUN | — |
| E04 | DEFERRED | [SSO toàn tổ chức và tính sẵn sàng cao](#tasks-e04) · 1202–1229 | L16 | NOT_RUN | NOT_RUN | — |

<a id="tasks"></a>

## Sổ task theo phase

**61 task chính và 10 task mở rộng.** Tên phase dẫn đến `PLAN.md`. Khoảng dòng ở bảng task thuộc kế hoạch. Khoảng dòng trong “Đọc CS329Z” thuộc tài liệu kiến thức. Các gợi ý giúp định hướng đọc. Đối chiếu tiêu chí bắt buộc theo kế hoạch.

<a id="tasks-l00"></a>

### L00 · [Khởi tạo dự án và chuẩn bị môi trường Windows](../../PLAN.md#l00)

> **Đọc CS329Z** · [L00](../../CS329Z-PHASES.md#l00) · dòng 92–99 (`offset=92`, `limit=8`). Định nghĩa dữ liệu thử, nguồn cấm và cách chấm trước khi xây engine. Chốt K01 tại L00-T03.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L00-T01 | DONE | Khởi tạo thư mục dự án và sổ tiến độ · 338–342 | 2026-12-18T07:56+07:00 | `docs/adr/`, `docs/quality/`, `scripts/` (mới); `scripts/check-ledger.ps1` (mới, chỉ đọc); `docs/implementation/STATUS.md` | Kiểm root, Git, `.codegraph/`, AGENTS.md; tạo 3 thư mục; `powershell.exe -NoProfile -File .\scripts\check-ledger.ps1` | Root xác nhận, không Git (exit 128), không `.codegraph/`, không AGENTS.md. Chỉ có 1 `PLAN.md`, 1 `CLAUDE.md`, 1 `STATUS.md`. check-ledger exit 0, 40/40: 61+10 task, 21 cổng, 14 LAN, 8 K, dòng PLAN và 21 vị trí CS329Z khớp, D01–D03 giữ nguyên. Thử ngược trên bản sao tạm: bắt đủ 4 lỗi cố ý (exit 1), thiếu sổ (exit 2). | Không. Tạo Cargo workspace ở L01. |
| L00-T02 | DONE | Kiểm tra máy phát triển · 344–348 | 2026-12-18T08:02+07:00 | `scripts/doctor.ps1` (mới, chỉ đọc, ASCII, chạy trên PS 5.1 và 7; `-Phase`, `-Json`, `-SkipBuild`, `-VsWherePath`) | `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\doctor.ps1` (pwsh 7 chưa có) | Máy dev: Win 11 x64 build 26300, rustc/cargo 1.100.1 `x86_64-pc-windows-msvc`, rustfmt 1.11.0, clippy 0.1.100, VS Build Tools 17.14.45 + MSVC 14.44 x64 `link.exe`, SDK 10.0.26100, Node v26.14.0 LTS, npm 11.21.3, Git 2.56.1, WebView2 159. **Rust tối thiểu: `cargo build --offline` exit 0 (2,2 s), chương trình exit 0, đầu ra khớp nonce**, thư mục tạm đã xóa (0 còn lại). Exit 1 do `powershell-7 MISSING` ([V01](#blockers)). Fixture: PATH chỉ còn System32 → rustc, cargo, rustfmt, clippy, node, npm `MISSING`, build `NOT_RUN`, exit 1; vswhere giả → Build Tools `MISSING`; `-Phase L17` exit 2; JSON không chứa tên người dùng. Không cài, không đổi cấu hình. | V01 đã gỡ ở S002: `pwsh.exe` 7.7.1, doctor exit 0. Claude CLI chưa trên PATH (cần ở L06, [V03](#blockers)). |
| L00-T03 | DONE | Lập ma trận thử nghiệm · 350–354 | 2026-12-18T08:11+07:00 | `docs/adr/0001-lan.md` (mới), `docs/quality/eval-spec.md` (mới), `docs/quality/seed-manifest.json` (mới, nhãn chính thức), `scripts/check-eval-manifest.ps1` (mới, chỉ đọc) | `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-eval-manifest.ps1` | ADR: vai trò H/A/B/C/ADM/DEV, ma trận lab 16 hạng mục (DNS, TLS, LAN, dung lượng, tần suất sửa, model, cấu hình H, máy DEV đã đo, kênh ra ngoài, Claude Code, ChatGPT, OAuth, tunnel, mất WAN), bảng người phụ trách (chưa chỉ định), LAN01–14 → phase/máy/kênh đối chiếu PLAN, rủi ro A1–A6. Lab chỉ dữ liệu giả lập, chưa cần IdP. Manifest: 12 ca, 15 probe, 15 nguồn, 8 họ; check exit 0, 582/582; SHA-256 `4a987b313ecfb81bc2fb7f38ca74dab223a1458bd37745f1105b8c1fa643f2d6`. Thử ngược: 7 lỗi cố ý (hạn mức loại ca, nguồn chưa hiệu lực được chấp nhận, nguồn cấm trùng nguồn nhận, top1, chuỗi rò rỉ không có trong nguồn, mã `PAY-40` sai ranh giới) đều FAIL, exit 1; JSON hỏng exit 2. Đã sửa 1 lỗi bộ kiểm (dừng ngang khi ca multi thiếu nhóm) do thử ngược phát hiện. | 60 ca riêng: mới có kế hoạch (eval-spec mục 8), U1 soạn từ L03 trên dữ liệu giả lập (D06). |

<a id="tasks-l01"></a>

### L01 · [Dựng Hub Rust và Web dùng chung](../../PLAN.md#l01)

> **Đọc CS329Z** · [L01](../../CS329Z-PHASES.md#l01) · dòng 103–109 (`offset=103`, `limit=7`). Tách Hub khỏi giao diện và AI. Kiểm tra bộ test rỗng hoặc bị lỗi không báo thành công.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L01-T01 | DONE | Tạo Cargo workspace · 381–385 | 2026-12-18T09:26+07:00 | `Cargo.toml` (workspace, edition 2024, resolver 3), `Cargo.lock`, `rust-toolchain.toml` (1.100.1, rustfmt, clippy), `apps/hub`, `crates/core`, `crates/store`; `apps/web` (React 19.3 + TS 6.0 strict + Vite 8.4, `package-lock.json`, `.npmrc save-exact`); `.gitignore`, `.gitattributes`; `scripts/lib/WebRender.ps1` | Chép nguồn sang thư mục tạm, bỏ `target/`, `node_modules/`, `dist/`; chạy `cargo build --workspace --locked`, `npm.cmd --prefix apps/web ci`, `npm.cmd --prefix apps/web run build`; lặp lại với PATH bỏ Python và `CARGO_TARGET_DIR` mới. Mở trang do Hub phục vụ bằng Edge headless qua CDP. | Bản sao sạch: 3 lệnh exit 0 (52 s / 18 s / 6 s). Không Python, không Docker, target mới: 3 lệnh exit 0 (57 s). rustc 1.100.1 MSVC. Trang từ `dist` do `rag-hub` phục vụ, không Vite: phiên bản hiển thị `0.1.0` = `GET /api/v1/version`, trạng thái “Sẵn sàng”, script duy nhất `/assets/index-*.js`, 0 ô nhập. Cây chính: `cargo test --workspace --locked` exit 0, 51 đạt / 0 lỗi / 0 bỏ qua; web `typecheck`, `lint` (sau khi sửa 1 lỗi lint thật), `test` 12/12, `build` exit 0; `cargo fmt --check`, `clippy -D warnings` exit 0. Tác dụng phụ: `rustup toolchain install 1.100.1` cũng tự cập nhật rustup 1.29.3 → 1.29.4 (quên `--no-self-update`). | Không. `--dump-dom` của Edge 159 không trả DOM trên máy này (launcher thoát sớm) nên dùng CDP. |
| L01-T02 | DONE | Hub chạy ở loopback · 387–391 | 2026-12-18T09:31+07:00 | `apps/hub/src/{server,runtime,config,main,logging}.rs`, `crates/core/src/{api,net,version}.rs`, `apps/hub/tests/{http,process}.rs` | `cargo test -p rag-hub` (15 test router/runtime + 7 test trên `rag-hub.exe` thật) | Route: `/healthz`, `/readyz`, `/api/v1/version`, web tĩnh từ `--web-dir` (chỉ GET/HEAD, không SPA fallback); bind chỉ loopback, `0.0.0.0` → exit 4. **Health** đúng `{"status":"ok"}`, không chứa data root/sqlite/127.0.0.1/version. **Readiness** 503 `db_starting` khi DB đang mở, `db_unavailable` khi DB hỏng (file rác) hoặc store đã đóng, `shutting_down` khi dừng; health vẫn 200. **Chạy lần hai** cùng data root: in-process → `DataRootLocked`, tiến trình thật → exit 3, Hub đầu vẫn 200. **Dừng êm**: Ctrl+Break thật tới `rag-hub.exe` → exit 0 (không phải `0xC000013A`), data root được giải phóng; dừng giữa job ghi 40 dòng → job commit đủ 40, khởi động lại 1 writer, `integrity_check` ok. Bị kill → khởi động lại, ready. `/ask`, `/chat`, `/api/v1/{ask,chat}` GET/POST → 404, không trả app shell. Header CSP, nosniff, `x-request-id`, `no-store`. | Interface service dùng chung `Hub::start`/`shutdown`, thử thật ở T03. |
| L01-T03 | DONE | Windows Service độc lập · 393–397 | 2026-12-18T20:34+07:00 | `apps/hub/src/service.rs` (đã có), `scripts/service/{ServiceLib,install-hub-service,uninstall-hub-service,check-hub-service}.ps1` (mới), [runbook](../runbooks/hub-service.md) (mới, tách quyền cài/chạy), [ADR 0004](../adr/0004-hub-windows-layout.md) (mới, đề xuất); `scripts/verify.ps1` thêm 2 kiểm | `cargo build --release --locked -p rag-hub` exit 0 (84 s); thử không quyền admin; `check-hub-service.ps1` qua `Start-Process -Verb RunAs` (UAC) | **Đã có:** script cài (tài khoản ảo `NT SERVICE\<tên>`, delayed-auto, chỉ `SeChangeNotifyPrivilege`, SID unrestricted, restart 5/30/60 s kể cả exit ≠ 0, ACL: service chỉ RX thư mục cài và Modify data root, data root đóng với Users; rollback khi lỗi), script gỡ (đọc layout từ chính service, giữ dữ liệu trừ `-RemoveData` và chỉ xóa thư mục chỉ chứa `hub.lock`/`db`/`logs`), script kiểm. **Thử không admin:** 3 script dừng ở yêu cầu quyền admin (exit 1, không tạo gì); 19 ca đầu vào ServiceLib đúng; bản sao không yêu cầu admin: qua kiểm đầu vào, chép file, bị từ chối ở `New-Service`, rollback sạch (exit 1), 5 đầu vào sai exit 2, file lạ trong data root được giữ. **Lần chạy admin 1** (UAC bấm sau khi máy ngủ 12:11→19:42, [artifacts/checks/L01-service/20261218-121407](../../artifacts/checks/L01-service/20261218-121407/result.json)): `FAIL` thật ở bước cài — `--version \| Select-Object -First 1` để `$LASTEXITCODE` chưa đặt dưới StrictMode; dừng trước khi tạo gì, không còn service/thư mục. Đã sửa, cùng 1 lỗi ưu tiên `-f`/`-join` trong script kiểm. **Lần 2** 19:44: UAC bị hủy, không chạy. **Verify** (19:50): `contract-static` kiểm 4 script service parse 0 lỗi, 3 script yêu cầu quyền admin, cài phải chặn bind không loopback, không lệnh firewall (thử ngược: bỏ dòng yêu cầu admin và làm hỏng cú pháp đều bị phát hiện); `contract-runtime` kiểm `rag-hub service` ngoài SCM exit 2 và Hub đầu không bị ảnh hưởng. **Lần 3** (20:30, người dùng bấm UAC): 10 kiểm đầu `PASS`, rồi `FAIL` thật trong script kiểm ở bước stop — `(Get-HubProcesses).Count` khi mảng rỗng bị trải thành `$null` dưới StrictMode; script gỡ vẫn dọn sạch. Đã sửa (`@(...)`, chặn job tải không trả dữ liệu) và chạy nguyên văn 4 khối stop/start/kill/final-stop trên Hub console với lệnh service giả lập: 4/4 chạy trọn. **Lần 4 (20:32–20:33, người dùng bấm UAC): `PASS` 14/14, exit 0** ([result.json](../../artifacts/checks/L01-service/20261218-203238/result.json)): cài exit 0; `Auto` + delayed, `NT SERVICE\RAGStudioHubTest`, restart 5000/30000/60000 ms, reset 86400 s, áp dụng khi exit ≠ 0, SID unrestricted, chỉ `SeChangeNotifyPrivilege`; tiến trình chạy dưới tài khoản ảo ở session 0 (không UI); `/healthz` 200 đúng `{"status":"ok"}`, `/readyz` 200, version 0.1.0, trang Web 200 có CSP, `/ask` `/chat` 404; ACL data root chỉ SYSTEM/Administrators/service (Modify), thư mục cài chỉ RX cho service và Users; log `hub service running` trong data root; Hub console trên cùng data root exit 3, service vẫn ready cùng PID; **stop khi đang có 1570 request** → Stopped sau 263 ms, exit 0/0, listener đóng, khóa data root nhả, không còn tiến trình; start lại → ready, mở lại cùng DB, 1 tiến trình; **kill tiến trình service** → SCM khởi động lại, ready sau 5,8 s, 1 tiến trình, event System 7031; dừng cuối exit 0; gỡ `-RemoveData` exit 0, hết service/thư mục/listener. Kiểm độc lập sau đó: không còn service, thư mục `RAGStudio`, cổng 8641 hay `rag-hub`; báo cáo không chứa tên người dùng, tên máy, đường dẫn repo. `verify.ps1 -Gate L01` chạy lại 20:34 exit 0 `AUTO_PASS`. | Khởi động lại máy thật để thử tự khởi động: chưa làm (chỉ kiểm cấu hình; thử trên H ở L15/L16). Stop khi có job ghi: đã thử ở mức `Hub::shutdown` (job 40 dòng, cùng đường dừng của service); `check-hub-service.ps1` thử stop khi đang có request; thử lại ở mức service khi có job publish thật (L03). |
| L01-T04 | DONE | Kho dữ liệu · 399–403 | 2026-12-18T09:31+07:00 | `crates/store/migrations/0001_core_schema.sql`, `crates/store/src/{lib,lock,migrate}.rs`, `crates/store/tests/store.rs`, `crates/core/src/data_root.rs` | `cargo test -p rag-store -p rag-core`; quét `apps/web/src` tìm API lưu trữ trình duyệt; kiểm crate nào link `rusqlite` | Migration 0001 (STRICT) đủ nhóm 3.4: projects, users, groups, group_members, memberships, grants, sessions, bindings, tokens (chỉ hash), blobs, documents, revisions, drafts, snapshots, jobs (chỉ hash khóa chống lặp), outbox, chunks + `chunks_fts` (FTS5 external content, trigger), vectors (khóa model + input hash), audit (append-only), `schema_migrations` (SHA-256, chuẩn hóa LF). Test: tạo mới (WAL, FK bật, 21 bảng), chạy lại không áp lại và giữ dữ liệu, migration lỗi rollback cả DDL dở và giữ v1 rồi mở lại được, migration đã sửa bị từ chối, DB của bản mới hơn bị từ chối, khóa thứ hai bị từ chối, khóa sai data root không tạo DB, FK + revision/blob bất biến + audit không sửa, ghi lỗi rollback cả transaction, FTS5 bỏ dấu (`soat` khớp `soát`) và trigger xóa, 8 luồng × 25 ghi qua writer queue = 200, dừng giữa job. `integrity_check` ok sau restart. Data root: từ chối UNC, `\\?\UNC`, ổ mạng/removable (fake probe), `..`, đường dẫn tương đối, OneDrive; ổ D/C thật = Fixed. Chỉ `rag-hub` và `rag-store` link `rusqlite`; `apps/web/src` không có localStorage/sessionStorage/indexedDB (2 chỗ khớp trong `dist` là chuỗi nội bộ React DOM). | `đ` không gập thành `d` trong unicode61 (`doi` không khớp `đối`) — xử lý ở L03 theo K02. |
| L01-T05 | DONE | Bộ kiểm tra release · 405–409 | 2026-12-18T09:38+07:00 | `scripts/verify.ps1`, `scripts/lib/VerifyLib.ps1`, `scripts/lib/WebRender.ps1`, `scripts/verify/L01.manifest.json` (53 test Rust + 13 test Web bắt buộc theo tên), canary `crates/core/src/lib.rs` (`verify_canary`) và `apps/web/src/verify-canary.test.ts` | `pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L01`; lặp lại với `RAG_VERIFY_CANARY=fail` | 13 bước: preflight, `cargo fmt --check`, `clippy -D warnings`, build `--locked`, `cargo test --no-fail-fast` (đếm theo `target::test`), `npm ci`, typecheck, lint `--max-warnings 0`, vitest JSON, vite build, contract tĩnh, contract runtime (health đúng `{"status":"ok"}`, ready, version = workspace, CSP, `/ask` `/chat` 404 GET/POST, Hub thứ hai exit 3, Edge headless hiện phiên bản thật không Vite, kill rồi khởi động lại), tự thử bộ kiểm. Mã thoát: 0 `AUTO_PASS`, 1 `FAIL`, 2 sai cách dùng/môi trường. **Tự thử:** gate lạ, chữ thường, chuỗi chèn và gate chưa cài (L00, L02) → exit 2; Rust/Web canary lỗi → `FAIL`, sửa lại → `PASS`; suite lọc còn 0 test (exit gốc 0) → `FAIL`; thiếu test bắt buộc → `FAIL`. **Chạy thật:** canary=fail → exit 1, `FAIL` ở rust-test (52) và web-test (12); chạy lại bình thường → exit 0, `AUTO_PASS` 13/13 (rust 53, web 13), báo cáo `artifacts/checks/L01/20261218-093616-1196bc/result.json`. Báo cáo không chứa tên người dùng, tên máy hay đường dẫn tuyệt đối. Lỗi thật được bắt trong lúc làm: `rustfmt` ở lần chạy đầu (exit 1, đã `cargo fmt`), `cargo test` dừng sau binary lỗi đầu tiên → thêm `--no-fail-fast`. | Không. Mở rộng manifest/suite theo từng phase (L02 trở đi). |

<a id="tasks-l02"></a>

### L02 · [HTTPS, người dùng và phân quyền](../../PLAN.md#l02)

> **Đọc CS329Z** · [L02](../../CS329Z-PHASES.md#l02) · dòng 113–119 (`offset=113`, `limit=7`). Kiểm quyền theo người, project và tài nguyên. Thử truy cập bằng ID cũ và xác minh tên, số lượng tài liệu bị cấm đều được ẩn.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L02-T01 | DONE | Cấu hình HTTPS lab · 434–438 | 2026-12-19T06:10+07:00 | `apps/hub/src/{site,tls,config,runtime,server}.rs`, `apps/hub/tests/{tls,common/mod}.rs`, `scripts/smoke-auth.ps1`, `scripts/lib/WebRender.ps1`, [ADR 0002](../adr/0002-access.md) | `cargo test --workspace --locked --no-fail-fast`; `pwsh.exe -NoProfile -File .\scripts\smoke-auth.ps1 -Profile lab`; `pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L02`. Chỉ loopback, CA lab trong thư mục tạm, không firewall, không kho chứng thư máy. | 2026-12-18T21:13+07:00 · Đã viết nền dùng chung cho T01–T04: migration `0002_access` (mật khẩu, khóa đăng nhập, `csrf_hash`, `last_seen_at`, `documents.restricted`, `audit.reason`, chỉ mục), crate `crates/auth` (Argon2id m=19456 t=2 p=1; token 256 bit chỉ lưu SHA-256; phiên tuyệt đối 12 h, nhàn rỗi 30 min; đăng nhập hai pha, khóa sau 5 lần sai trong 15 min, trả lỗi chung; `authorize` theo người + project + tài nguyên; project/membership tăng `policy_rev`; audit cả lượt bị từ chối). `cargo test -p rag-auth` exit 0: 4 unit + 15 tích hợp (ma trận 3.3 cho admin/editor/reader/người ngoài/operator; ID đoán đúng và ID không tồn tại cùng trả 404; thu hồi áp dụng ở lần kiểm kế tiếp; lỗi tra quyền trả lỗi; audit không chứa mật khẩu/token/CSRF). Lỗi thật bắt được: tạo tài khoản không chuẩn hóa login → sửa `insert_user`. Clippy sạch. Store 14/14 với migration mới.<br>2026-12-19T05:36+07:00 · Phần Hub: `site.rs` (profile, origin công bố, Host/Origin, subnet, không nhận `/0`), `tls.rs` (rustls + aws-lc-rs, ưu tiên X25519MLKEM768; kiểm chuỗi CA, tên, hạn, khóa khớp → exit 4), `runtime.rs` (vòng accept hyper-util: lọc subnet trước TLS, bắt tay 10 s, header 10 s/16 KiB, 256 kết nối; `lan` mở store trước và từ chối khi chưa có operator), `server.rs` (Host sai → 421, HSTS ở `lan`, body 64 KiB, không CORS), `routes.rs` (REST đăng nhập/phiên/người dùng/project/thành viên, Origin + CSRF, audit lượt bị từ chối), `admin.rs` + `rag-hub admin create-operator`. Đổi provider TLS từ `ring` (rustls 0.23.48 đánh dấu deprecated vì thiếu PQ) sang `aws-lc-rs`, build được không cần cmake/nasm. `cargo test --workspace --locked --no-fail-fast` exit 0: 101 test (auth 4+16, core 17, hub lib 6, `auth_http` 11, `http` 15, `process` 9, `tls` 9, store 14). Clippy `-D warnings` exit 0. Đột biến: tắt kiểm Origin → 2 test đỏ; lọc subnet cho mọi địa chỉ → 1 đỏ; bỏ kiểm chuỗi chứng thư → 1 đỏ; bỏ kiểm trạng thái tài khoản khi xác thực phiên → ban đầu không test nào đỏ, đã thêm ca `a_disabled_account_is_refused_even_if_a_session_was_not_revoked` và xác nhận nó đỏ khi đột biến.<br>**2026-12-19T06:10+07:00 · Nghiệm thu, `DONE`.** Hai profile có kiểm: `dev` chỉ HTTP loopback, Host không phải loopback → 421 (`dev_profile_refuses_rebinding_hosts_on_loopback`); `lan` bắt buộc TLS, origin công bố, subnet cho phép (`/0` bị từ chối). Sai chứng thư bị từ chối ở cả hai phía: Hub thoát mã 4 khi chứng thư hết hạn, sai tên, không nối tới CA hoặc khóa không khớp (`lan_profile_refuses_wrong_certificates_and_settings`, smoke); client tin CA khác hoặc gọi tên khác không kết nối được; Edge không ghim báo `net::ERR_CERT_AUTHORITY_INVALID`. TLS hợp lệ nhưng Host khác → 421; preflight từ origin lạ không có header CORS; `/internal`, `/debug/vars`, `/metrics`, `/api/v1/admin` → 404; body > 64 KiB → 413, header > 16 KiB → 431; kết nối ngoài subnet bị đóng trước TLS. Tiến trình Hub nghe đúng 1 cổng, chỉ trên loopback (SQLite chạy trong tiến trình; chưa có model hay worker). Smoke `PASS` [42/42](../../artifacts/checks/L02-smoke/20261219-060803-1086d1/result.json), verify L02 `AUTO_PASS` ([báo cáo](../../artifacts/checks/L02/20261219-060820-a87132/result.json)). | Kiểm lại “client không mở được cổng model/worker” khi có embedding (L07). `lan` trên địa chỉ LAN thật với chứng thư tổ chức (L04, cần người dùng cho phép). |
| L02-T02 | DONE | Tài khoản và phiên Web · 440–444 | 2026-12-19T06:10+07:00 | `crates/auth/src/{accounts,sessions,password,token}.rs`, `crates/store/migrations/0002_access.sql`, `apps/hub/src/{routes,limiter,admin,main}.rs`, `apps/web/src/{session.ts,SessionPanel.tsx}` | `cargo test -p rag-auth`; `cargo test -p rag-hub` (`auth_http`, `process`, `tls`); `npm.cmd --prefix apps/web test`; smoke lab (REST và Edge thật) | Thư viện RustCrypto `argon2`: Argon2id m=19456 t=2 p=1 theo OWASP; mật khẩu 15–128 ký tự, không chứa tên đăng nhập. Không có mật khẩu mặc định: operator đầu tiên chỉ tạo bằng `rag-hub admin create-operator` trên console cục bộ khi Hub dừng (mật khẩu yếu exit 2, Hub đang chạy exit 3); `lan` không khởi động khi chưa có operator (exit 4). Phiên: token 256 bit, chỉ lưu SHA-256; hết hạn tuyệt đối 12 h, nhàn rỗi 30 min; cookie `__Host-rag_session` Secure, HttpOnly, SameSite=Strict, Path=/; CSRF bằng header `X-CSRF-Token` khớp hash lưu trong phiên. Thử sai: khóa sau 5 lần trong 15 min, 20 lượt/60 s theo IP (429); sai mật khẩu và login không tồn tại cùng trả 401 `invalid_credentials`. **Nghiệm thu:** A, B đăng nhập và đăng xuất độc lập (`two_users_log_in_and_out_independently`, `users_log_in_and_out_independently`, smoke); đổi vai trò, gỡ thành viên hoặc vô hiệu tài khoản chặn phiên đang có ngay ở request kế tiếp (`role_changes_and_removal_apply_to_existing_sessions_on_the_next_request`, `disabling_an_account_ends_its_existing_session`, `a_disabled_account_is_refused_even_if_a_session_was_not_revoked`, smoke); request đổi trạng thái từ origin lạ → 403 `origin_rejected`, thiếu CSRF → 403 `csrf_rejected` (`state_changing_requests_from_another_origin_or_without_csrf_fail`, smoke). Đổi mật khẩu cần mật khẩu hiện tại và kết thúc các phiên khác. UI chỉ có form đăng nhập, 11 test Web. Edge thật qua HTTPS lab: admin đăng nhập thấy project; Edge giữ cookie phiên `__Host-`, HttpOnly, script trang không đọc được; đăng xuất xóa cookie và cookie cũ trả 401. Đột biến bỏ `HttpOnly` → smoke FAIL 2 kiểm (REST và Edge), test `tls::session_cookies…` đỏ. | Đăng nhập thiết bị/OAuth cho kênh AI (L05, L09). |
| L02-T03 | DONE | Project và membership · 446–450 | 2026-12-19T06:10+07:00 | `crates/auth/src/{projects,policy,lib}.rs`, `apps/hub/src/routes.rs` | `cargo test -p rag-auth --test access`; `cargo test -p rag-hub --test auth_http`; smoke lab | ID project là UUID v4 do Hub cấp; đổi tên giữ nguyên ID (`rename_keeps_the_project_id`, `rename_over_http_keeps_the_project_id`). Dịch vụ `authorize` xét người + project + tài nguyên, mặc định từ chối. **Ma trận mục 3.3:** `permission_matrix_of_plan_3_3_for_every_role` kiểm 14 hành động × 5 người (admin, editor, reader, người ngoài, operator); tài liệu hạn chế chỉ mở qua grant trực tiếp hoặc qua nhóm (`grants_open_restricted_documents_directly_or_through_a_group`). Không tự nâng quyền: không tự cấp, không đổi membership của chính mình, luôn còn ít nhất một admin (`nobody_raises_their_own_rights`); operator quản lý tài khoản nhưng không thấy nội dung project (404). **Không lộ:** danh sách và số đếm chỉ trong tập được phép; ID thật và ID ngẫu nhiên cùng 404, thân lỗi không chứa tên project (`lists_counts_and_guessed_ids_reveal_nothing_of_other_projects`, `guessed_ids_lists_and_counts_reveal_nothing`, smoke); reader xem thành viên → 403; người ngoài đăng nhập qua giao diện Edge thấy “Chưa có project nào”, trang không chứa tên project. | REST và UI cho nhóm, grant tài liệu khi đã có tài liệu (L03–L04). LAN04 trên máy thật (L04). |
| L02-T04 | DONE | Thu hồi và audit · 452–456 | 2026-12-19T06:10+07:00 | `crates/auth/src/{audit,policy,projects,accounts,sessions}.rs`, `apps/hub/src/routes.rs` | `cargo test -p rag-auth --test access`; `cargo test -p rag-hub --test auth_http --test process`; smoke lab (quét log `debug` và file DB) | `policy_rev` tăng khi thêm, đổi hoặc gỡ thành viên và khi đổi trạng thái tài khoản (`membership_changes_raise_policy_rev_and_apply_to_the_next_check`, smoke). Mỗi request xác thực phiên và xét quyền lại từ DB ở Hub; MVP không có cache quyền hay cache dùng chung nào để tắt. **Nghiệm thu:** sau khi commit thu hồi, request kế tiếp bị chặn (gỡ thành viên → 404, vô hiệu tài khoản → 401, đổi vai trò áp dụng ngay). Lỗi tra quyền cũng bị chặn: đổi tên bảng membership khi Hub đang chạy → 503 `unavailable`, không trả dữ liệu (`permission_lookup_errors_deny_instead_of_allowing`, `permission_lookup_failure_denies_the_request`). Audit ghi cả lượt bị từ chối, kèm hành động và lý do (`request.origin`, `request.csrf`, `project.view`, `member.list`, `user.list`, `auth.login`) (`denials_are_audited_and_no_secret_reaches_the_audit`, `audit_records_denials_and_holds_no_secret`). Log `trace`/`debug` và file DB không chứa mật khẩu, token phiên, CSRF hay header Cookie (`logs_never_contain_passwords_cookies_or_csrf_tokens`; smoke quét cả cookie Edge nhận được). | Chưa có truy vấn tìm kiếm nên “không ghi truy vấn gốc vào log” phải kiểm lại ở L03 và L06. Kênh MCP/thiết bị phải đi qua cùng lớp quyền (L05–L06). LAN06 trên máy thật (L04 trở đi). |

<a id="tasks-l03"></a>

### L03 · [Tài liệu có phiên bản và tìm kiếm BM25](../../PLAN.md#l03)

> **Đọc CS329Z** · [L03](../../CS329Z-PHASES.md#l03) · dòng 123–140 (`offset=123`, `limit=18`). Phân biệt nguyên văn với nội dung tìm kiếm. Kiểm mã, tiếng Việt, bản thay thế và ngoại lệ theo K02–K03. Kiểm lại bộ chấm K01.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L03-T01 | DONE | Tạo và cập nhật qua API · 479–483 | 2026-12-19T07:23+07:00 | `crates/store/migrations/0003_documents.sql` (mới), `crates/store/src/migrate.rs`, `crates/documents/{Cargo.toml,src/{lib,content,service}.rs,tests/{documents.rs,common/mod.rs}}` (mới), `apps/hub/src/docs_routes.rs` (mới), `apps/hub/src/{routes,lib}.rs`, `apps/hub/Cargo.toml`, `crates/core/src/api.rs`, `apps/hub/tests/{documents_http.rs (mới),common/mod.rs,tls.rs}` | REST mục 4.2: `POST P/documents` (201 + ETag nháp), `POST P/documents/{id}/drafts`, `GET\|PUT P/drafts/{id}` (`If-Match` bắt buộc: thiếu hoặc `*` → 428, tag cũ/yếu → 412 kèm ETag hiện tại), `GET P/documents/{id}`, `GET P/documents/{id}/source` (byte gốc, `attachment`, `x-rag-revision`, `x-rag-sha256`, ETag). Route tài liệu nhận body ≤ 2 MiB, nội dung ≤ 512 KiB. `cargo fmt --check` exit 0; `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` exit 0; `cargo test --workspace --locked --offline` exit 0 (125 test). | **Đạt** (06:46 mọi phần trừ search trên nháp; gỡ 07:23 ở T03): `rag-documents` 7 unit + 8 integration; `documents_http` 8/8 qua HTTP loopback (lặp 5 lần đều 8/8): hai project cùng tên “Payments” cùng `business/payment.md` tách id, chéo project → 404; trùng path (kể cả khác hoa thường) → 409 `path_exists`; nháp chỉ tác giả + admin thấy, người đọc/operator → 404, 0 revision và 0 chunk; 16 ca nội dung bị từ chối trước khi lưu (415 đuôi/MIME, 400 thoát vùng `..`, `/`, `C:`, `\`, tên thiết bị, ký tự bidi, sai SHA-256; 422 `<script>`, `javascript:`, `onerror=`, khóa riêng giả; 413 > 512 KiB và body > 2 MiB), 0 document/draft/blob; tài liệu 320 KiB nhận được; gỡ thành viên → lượt mở kế tiếp 404 và 2 dòng audit `denied`; tài liệu hạn chế cần grant; khóa tài khoản → 401; nguồn tải về đúng byte CRLF, dòng 4 đúng, `nosniff`, `no-store`; Origin/CSRF giữ như L02. Thử ngược: hạ giới hạn body → test 413 FAIL; bỏ audit lượt đọc bị từ chối → test audit FAIL; khôi phục → 125 đạt. Test L02 `only_approved_endpoints_are_exposed` đổi đường `/api/v1/projects/x/documents` (nay là route hợp lệ) thành `blobs`, `chunks`, `documents/y/revisions` vẫn phải 404. | — (gỡ chặn 2026-12-19T07:23+07:00: nháp không xuất hiện trong search ở mức service `rag-search::drafts_are_not_searchable_until_published` và REST `documents_http::drafts_stay_private_until_published`, cả tài liệu chưa publish lẫn nháp mới của tài liệu đã publish, cho tác giả, admin, editor khác, người đọc; publish trong test dùng pipeline thật từ T02.) |
| L03-T02 | DONE | Chống ghi đè · 485–489 | 2026-12-19T07:06+07:00 | `crates/store/migrations/0003_documents.sql` (mở rộng: cột job, nháp `publishing`, chunk set, FTS 3 cột, snapshot entries, quan hệ quy định), `crates/documents/src/{publish,worker}.rs` (mới), `crates/documents/src/{lib,service}.rs`, `crates/documents/tests/{publish.rs (mới),common/mod.rs}`, `apps/hub/src/{jobs.rs (mới),docs_routes,routes,runtime,server,lib}.rs`, `crates/core/src/api.rs`, `apps/hub/tests/documents_http.rs`, `crates/store/tests/store.rs` | `POST P/documents/{id}/publish` (`If-Match` ETag đầu tài liệu, `Idempotency-Key` 8–128 ký tự ASCII, body `draft_id` + `base_revision_id`) → 202 + `Location` + job; `GET P/jobs/{id}` (người yêu cầu hoặc admin). Khóa chỉ lưu hash; payload hash gồm thao tác, tài liệu, nháp, gốc, `If-Match`. Worker nền trong Hub (đánh thức khi nhận job, poll 2 s, dừng trước store). `cargo fmt --check` 0, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` 0, `cargo test --workspace --locked --offline` 0 (136 test). | `publish` 4/4: hai nháp cùng gốc r1 → A thành đầu, E bị 409 `publish_in_progress` khi A chờ, rồi 412 kèm ETag mới, rồi 409 `base_changed` kèm đầu mới; nháp của E giữ nguyên; E làm lại trên đầu mới → lịch sử thẳng r1→rA→rE; worker từ chối job có gốc bị đổi sau khi nhận (`conflict`/`base_changed`, đầu giữ nguyên, nháp mở lại); retry cùng khóa trước và sau publish → cùng job, đúng 1 job, 1 revision, 1 outbox đã giao; cùng khóa khác payload → 409 `idempotency_key_reused`; khóa của người khác độc lập; khóa không xuất hiện trong jobs/outbox/audit; retry sau khi bị gỡ khỏi project → 404; thiếu khóa/khóa sai → 400, thiếu `If-Match` hoặc `*` → 428, tag cũ → 412; nháp bị khóa khi chờ publish. HTTP `publishing_over_http_is_conditional_and_safe_to_retry` đạt (202 lặp lại cùng job, `replayed`, 409 `base_changed` có `head_revision_id` và ETag). Test T01 nay publish qua pipeline thật (service và REST), không còn fixture ghi thẳng store. Thử ngược: bỏ tra khóa chống lặp → test retry FAIL; bỏ kiểm gốc ở worker → test worker FAIL; khôi phục (chạm mtime) → 136 đạt. Test L01 `store::fts5_index_follows_chunks_and_folds_diacritics` giữ tên, chuyển sang schema chunk mới của 0003. | Kill từng bước, outbox, rollback, thu hồi khi job chạy, hai file đồng thời và K03 thuộc T04. |
| L03-T03 | DONE | Lập chỉ mục có locator · 491–495 | 2026-12-19T07:23+07:00 | `crates/index/` (mới: `fold.rs`, `chunk.rs`, `lib.rs`), `crates/search/` (mới: `scope.rs`, `query.rs`, `rank.rs`, `service.rs`, `tests/search.rs`), `crates/auth/src/policy.rs` (`granted_documents`), `crates/documents/src/service.rs` (`get_revision_source`), `crates/core/src/api.rs` (`SEARCH_PATH`, `DOCUMENT_REVISION_SOURCE_PATH`), `apps/hub/src/{search_routes.rs (mới),docs_routes,routes,site,lib}.rs`, `apps/hub/Cargo.toml`, `apps/hub/tests/{documents_http,process}.rs` | `POST P/search` (body `query`, `k`, `mode`, `kind`; trường lạ → 400; kênh internal; giới hạn body mặc định 64 KiB) trả `project_id`, `snapshot`, `mode_used` `keyword`, `status` `ok`/`no_match`, `warnings`, `hits[]` gồm `doc_id`, `revision`, `chunk_id`, `path`, `heading`, `section_path`, `heading_match`, `locator` dòng, `excerpt` ≤ 520 ký tự (chuỗi con nguyên văn), `source_url` dựng từ origin cấu hình của Hub. `GET P/documents/{id}/revisions/{rev}/source`: byte đúng revision; đầu hiện hành mở cho người đọc, bản cũ chỉ cho người ghi (người đọc nhận 409 `revision_superseded`), tài liệu thu hồi → 404. Phạm vi đọc tính trước khi lấy ứng viên (thành viên, grant của tài liệu hạn chế, kênh, tài liệu active, đầu khớp snapshot active). FTS5 chỉ lấy ứng viên trong các chunk set được phép. BM25F tự tính trên chính phạm vi (heading 5, body 1, mã 10; k1 1.2; b 0.75), khóa phụ path + ordinal. Truy vấn thô không thành cú pháp FTS. `cargo fmt --all -- --check` 0; `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` 0; `cargo test --workspace --locked --offline` 0 (149 test, 0 lỗi). | **Service** (`rag-search` 3 unit + 8 tích hợp, publish qua pipeline thật): `noi bo`, `doi soat noi bo`, có dấu, chữ hoa, chỉ từ có đ (`doi`) đều ra mục “Đối soát nội bộ”; NFC/NFD/không dấu ra file NFD dòng 4, trích nguyên văn NFD; CRLF và LF đều dòng 4; `PAY-409`, `PAY.409`, `PAY-4090` mỗi mã đứng đầu đúng dòng của mình, `PAY-409` không bị thay bằng `PAY-4090`; `Idempotency-Key`; hai file trùng câu trả đúng tiêu đề cha; hit từ tiêu đề có `heading_match`, tiêu đề tách khỏi trích đoạn; cú pháp FTS trong truy vấn vô hại; k mặc định 3, k 0/11 → `invalid_k`; nháp không ra cho người đọc, editor, admin; 30 đoạn hạn chế khớp mạnh hơn: người đọc nhận đúng kết quả và thứ tự như trước (k=3 và 10), editor không grant và người ngoài không thấy; kênh cloud chỉ thấy tài liệu chia sẻ tường minh; ca đối chứng thống kê (tài liệu cấm làm admin đảo thứ tự, người đọc giữ nguyên). **REST** `documents_http` 10/10: `search_over_http_cites_the_revision_and_opens_its_source` (hit r1 dòng 4 của file CRLF, `section_path` “Đối soát > Nội bộ”, `source_url` mở đúng byte và `x-rag-revision`; người ngoài, chéo project, revision bịa → 404; nội dung P2 không lộ sang P1; 7 lỗi đầu vào → 400 có mã ổn định; `hybrid` → cảnh báo `hybrid_unavailable`; publish v2 → search trả r2 “48 giờ”, link r1: người đọc 409 `revision_superseded`, editor 200 byte cũ; truy vấn không có trong audit, outbox, jobs; lượt search bị từ chối có audit); `drafts_stay_private_until_published` (tài liệu chưa publish và nháp mới của tài liệu đã publish → `no_match` qua REST cho tác giả, admin, editor khác, người đọc). **Log** `process::logs_never_contain_search_queries_document_text_or_retry_keys` (Hub thật, log trace): không có truy vấn, nội dung tài liệu, `Idempotency-Key`. **Thử ngược** (khôi phục bằng bản sao + chạm mtime): thống kê toàn bảng → 2 FAIL; ứng viên không lọc phạm vi → 2 FAIL; bỏ kiểm tài liệu hạn chế → 2 FAIL; bỏ ánh xạ đ→d → 1 FAIL; gộp dấu câu trong mã → 1 FAIL; ghi truy vấn vào log → FAIL; người đọc mở được revision cũ → FAIL; bỏ audit search bị từ chối → FAIL; sau khôi phục 149 đạt. | Điểm lệch so với PLAN K02 (`ORDER BY bm25(ft)`): dùng BM25F trên phạm vi để không rò thống kê, giữ thứ tự điểm rồi khóa phụ ổn định; đã ghi ở [ADR 0005](../adr/0005-documents-and-search.md) mục 6 (2026-12-19T11:10+07:00). Chạy lại K02 ở L07 (embedding) và L11 (code). `get_chunk`, `stale_snapshot`, status thuộc T05; quy tắc K03 thuộc T04. |
| L03-T04 | DONE | Xuất bản và rollback · 497–501 | 2026-12-19T10:21+07:00 | `crates/documents/src/rules.rs` (mới), `crates/documents/src/{worker,lib}.rs`, `crates/documents/tests/{rules.rs (mới),publish.rs}`, `crates/auth/src/policy.rs` (`ApproveRule`, chỉ admin), `crates/search/src/{effect.rs (mới),scope,service,lib}.rs`, `crates/search/tests/{effective.rs (mới),search.rs}`, `crates/core/src/api.rs` (`DOCUMENT_WITHDRAW_PATH`), `apps/hub/src/{docs_routes,search_routes,server,routes}.rs`, `apps/hub/tests/{documents_http,process}.rs` | Outbox bền vững + job từng bước một giao dịch (queued → indexing → validating → published\|conflict\|cancelled), chunk set tạo ở bước riêng, kích hoạt nguyên tử theo project (revision, đầu, snapshot mới chép từ snapshot active, outbox, audit trong một giao dịch); rollback = revision mới (`source` `rollback`) dùng lại chunk set; withdraw chặn đọc ngay, huỷ job chờ, job dọn snapshot, không hồi sinh. Quan hệ quy định qua fixture quản trị `rules::approve` (giờ UTC `YYYY-MM-DDTHH:MM:SSZ`, `[from, to)`); search chọn bản còn hiệu lực trước xếp hạng (`effect.rs`), nhóm `requires` cả nhóm hoặc không, `conflict`, nhóm vượt k → `insufficient_evidence` + `truncated` + `group_truncated`; hit có `relation`/`related_doc_id`. REST `POST P/documents/{id}/withdraw` (admin, `If-Match`, lý do). Hub debug có đồng hồ thử (`AppState::set_test_clock`, không route nào chạm tới, bản release luôn dùng đồng hồ hệ thống). `cargo fmt --all -- --check` 0; `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` 0; `cargo test --workspace --locked --offline` 0 (**166 test**, 0 lỗi). | **Kill worker**: service `a_worker_stopped_at_any_step_resumes_and_never_serves_a_partial_snapshot` (3 điểm dừng: snapshot active và đầu giữ nguyên, 0 revision mới, job chờ đúng bước; chạy lại → đúng 1 revision, outbox giao hết); Hub thật `process::a_hub_killed_at_each_worker_step_finishes_the_publish_after_restart` (`RAG_HUB_FAILPOINT` = `after_claim`/`after_index`/`during_activation` → exit 86; khởi động lại, gửi lại cùng `Idempotency-Key` → 202 `replayed`, job `published`, đầu = revision của job, search trả 1 hit “48 giờ”). **Hai file đồng thời**: X đã index, Y vượt lên kích hoạt trước, X kích hoạt sau → snapshot cuối có cả hai đầu mới. **Thu hồi khi job chạy**: job → `cancelled`/`document_withdrawn`, 0 revision mới, snapshot không còn tài liệu, không mở nguồn, không tạo nháp, rollback → 409 `document_withdrawn`. **Rollback**: revision mới, cha = đầu cũ, byte = bản cũ, không tạo chunk set mới; về đầu hiện tại → `already_head`; ETag cũ → 412. **Duyệt quan hệ** (`rules` 2 + 2 unit): editor → 403; giờ sai định dạng, khoảng ngược, khóa rỗng → 400; trùng → `rule_exists`; chồng khoảng không có `supersedes` → `rule_conflict`; khác khóa hoặc đích đã bị thay → `rule_ambiguous`; đích ở project khác → `rule_target_not_found`/404; ngoại lệ chưa công bố → `rule_dependency_unapproved`; vòng `requires` → `rule_cycle`; `migrated` được ghi; duyệt quan hệ không tạo chunk mới; kích hoạt gặp xung đột đã duyệt → job `conflict`/`rule_conflict`, nháp giữ `open`. **6 ca K03** service `effective` 6/6 (đồng hồ cố định; kênh cloud giả lập) và REST 2 test: 23:59:59 → A, 00:00:00 → B không cần publish; giữ nguyên sau khởi động lại Hub; đồng hồ hệ thống quyết định khi bỏ đồng hồ thử; B nháp hoặc chưa tới ngày → A; B bị cấm kênh cloud → cloud `no_match`, không lộ B; internal → B; B thu hồi → không về A; `migrated` xung đột → `conflict` cả hai, k=1 → `insufficient_evidence`; B cần D → B rồi D (`required_by`), k=1 → `insufficient_evidence`, mất quyền D hoặc D thu hồi → không B không D, người đọc nhận `no_match` không cảnh báo. **Thử ngược** (khôi phục + chạm mtime): bản thay chỉ là nháp vẫn tính → FAIL; chỉ tính bản thay người gọi thấy → 2 FAIL; không ẩn nhóm thiếu ngoại lệ → FAIL; nhóm lọt một phần → 3 FAIL; mốc `<` → 3 FAIL; snapshot không chép mục cũ → test hai file FAIL; kích hoạt dở được commit → test kill FAIL; Hub bỏ qua `RAG_HUB_FAILPOINT` → test Hub thật FAIL; sau khôi phục 166 đạt. | Kênh cloud thật chạy lại từ L06 (giả lập ở service trước L05). Chưa có cache nên “cache nóng” của K03 chưa áp dụng; kiểm lại khi thêm cache (L08). Quan hệ gắn mức tài liệu (đầu đang công bố), chưa gắn vùng dòng/revision: đã ghi ở [ADR 0005](../adr/0005-documents-and-search.md) mục 7; giao diện duyệt ở L12-T01. `get_chunk` và “thu hồi D giữa search và get” thuộc T05. |
| L03-T05 | DONE | Đọc bằng chứng có scope · 503–507 | 2026-12-19T10:52+07:00 | `crates/search/src/{cursor,evidence,wire}.rs` (mới), `crates/search/src/{service,lib}.rs`, `crates/search/Cargo.toml`, `crates/eval` (mới, `rag-eval`: `manifest.rs`, `grade.rs`, `tests/selftest.rs`), `crates/search/tests/{evidence,seed}.rs` (mới), `crates/core/src/api.rs` (`STATUS_PATH`, `CHUNK_PATH`), `apps/hub/src/{search_routes,server,routes}.rs`, `apps/hub/tests/{documents_http,process}.rs`, `Cargo.toml` (thành viên `crates/eval`), `Cargo.lock` | Service chung: `rag_search::{service::search, evidence::{get_chunk,status}}` + `rag_documents::{service::get_revision_source, publish::withdraw}`; Hub chỉ dịch HTTP; JSON chung `rag_search::wire` (REST nay, MCP từ L06). REST `GET P/status`, `GET P/snapshots/{snapshot}/chunks/{id}[?cursor=]`. `get_chunk`: quyền trước; chunk không đọc được (cấm, đã thu hồi, hết hiệu lực, project khác, chưa từng có) cùng một `404`; `stale_snapshot` (409) chỉ khi người gọi còn đọc được tài liệu; cửa sổ ≤16 KiB, không cắt giữa UTF-8; cursor HMAC-SHA256 gắn project/người/kênh/snapshot/revision/chunk, hạn 600 s, khóa trong bộ nhớ Hub (khởi động lại = tìm lại); chỉ nhận tham số `cursor`. Kiểm lại phạm vi ngay trước khi trả (search chạy lại, get `404`). Status: số đếm theo phạm vi, `fresh` theo tài liệu trong phạm vi, `contract` + `capabilities`, không số liệu vận hành. Citation là URL Hub + đường dẫn logic; đường dẫn máy A bị từ chối (`path_outside_project`). **Kiểm 10:52**: `cargo fmt --all -- --check` exit 0; `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` exit 0; `cargo test --workspace --locked --offline` **exit 0, 187 đạt, 0 lỗi** (mới: `rag-eval` 1 + `selftest` 6, `rag-search` lib +3, `evidence` 6, `seed` 1, `documents_http::lan02/03/04/06` 4; `process` log thêm get/status/cursor). | Bộ chấm K01: mẫu chuẩn 15/15 `PASS`; thiếu ngoại lệ → `MISSING_GROUP:G2`; sai dòng → `WRONG_LOCATOR`; hết hiệu lực → `STALE_REVISION` + `FORBIDDEN_SOURCE`; rò rỉ → `LEAK` (cả khi chỉ `forbid_strings` bắt). Search thật + bộ chấm (`seed`): 13/15 `PASS`, R09, R10 `FAIL` · `WRONG_STATUS,FORBIDDEN_SOURCE,RANK` (bẫy ngưỡng, L07). LAN02, LAN03 (cùng `publishing_over_http_*` và `process::a_hub_killed_*`), LAN04, LAN06 đạt ở REST loopback. **12/12 thử ngược bị test bắt** (assert, không lỗi biên dịch): bỏ kiểm lại ở get/search, `stale` trước quyền, cursor không gắn người, cửa sổ mất ký tự, status đếm cả kho, bộ chấm bỏ dòng/thay thế/chuỗi cấm/tiêu đề, Hub nhận tham số lạ, get phục vụ chunk cũ ở snapshot mới. | Chỉ loopback một máy. LAN06 phần thiết bị → L05; kiểm lại khi đang rerank → L07; MCP → L06 (K04). Ngưỡng R09/R10 → L07. |

<a id="tasks-l04"></a>

### L04 · [Hai máy cùng đọc và sửa qua Web](../../PLAN.md#l04)

> **Đọc CS329Z** · [L04](../../CS329Z-PHASES.md#l04) · dòng 144–150 (`offset=144`, `limit=7`). Thử trên hai máy, phân biệt lúc lưu nháp, lúc công bố và lúc giao diện nhận thay đổi.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L04-T01 | TODO | Trang Projects và Library · 528–532 | — | — | — | — | — |
| L04-T02 | TODO | Editor và Publish · 534–538 | — | — | — | — | — |
| L04-T03 | TODO | Đồng bộ các máy · 540–544 | — | — | — | — | — |
| L04-T04 | TODO | UAT hai máy · 546–550 | — | — | — | — | — |

<a id="tasks-l05"></a>

### L05 · [Cấp quyền đọc cho thiết bị AI](../../PLAN.md#l05)

> **Đọc CS329Z** · [L05](../../CS329Z-PHASES.md#l05) · dòng 154–160 (`offset=154`, `limit=7`). Tách quyền của người biên tập khỏi thông tin xác thực AI. Kiểm tra phạm vi và thu hồi từng thiết bị.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L05-T01 | TODO | Ghép thiết bị · 573–577 | — | — | — | — | — |
| L05-T02 | TODO | Credential cục bộ · 579–583 | — | — | — | — | — |
| L05-T03 | TODO | REST dành cho AI · 585–589 | — | — | — | — | — |

<a id="tasks-l06"></a>

### L06 · [Kết nối AI trên máy B qua MCP stdio](../../PLAN.md#l06)

> **Đọc CS329Z** · [L06](../../CS329Z-PHASES.md#l06) · dòng 164–178 (`offset=164`, `limit=15`). Tìm trước, đọc thêm khi cần, đối chiếu trích dẫn và quyền. Chấm riêng hành vi của Claude Code theo K04, K07.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L06-T01 | TODO | Viết bridge Rust · 612–616 | — | — | — | — | — |
| L06-T02 | TODO | Ba tool chỉ đọc · 618–622 | — | — | — | — | — |
| L06-T03 | TODO | Connect và Disconnect · 624–628 | — | — | — | — | — |
| L06-T04 | TODO | UAT host thật · 630–634 | — | — | — | — | — |

<a id="tasks-l07"></a>

### L07 · [Embedding và tìm kiếm hybrid tập trung](../../PLAN.md#l07)

> **Đọc CS329Z** · [L07](../../CS329Z-PHASES.md#l07) · dòng 182–202 (`offset=182`, `limit=21`). So BM25, vector và RRF trên cùng tập dev. Đo độ đủ của trích đoạn thật theo K05, giữ kín holdout.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L07-T01 | TODO | Quản lý model · 658–662 | — | — | — | — | — |
| L07-T02 | TODO | Job embedding · 664–668 | — | — | — | — | — |
| L07-T03 | TODO | Hybrid và fallback · 670–674 | — | — | — | — | — |
| L07-T04 | TODO | Đánh giá baseline · 676–680 | — | — | — | — | — |

<a id="tasks-l08"></a>

### L08 · [Tái sử dụng chỉ mục và giới hạn ngữ cảnh AI](../../PLAN.md#l08)

> **Đọc CS329Z** · [L08](../../CS329Z-PHASES.md#l08) · dòng 206–221 (`offset=206`, `limit=16`). Tách chi phí tạo vector tài liệu khỏi dữ liệu AI đọc. Kiểm tra K06 trên cả lượt và so lại K05.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L08-T01 | TODO | Đồng bộ tăng dần qua nhiều phiên · 704–708 | — | — | — | — | — |
| L08-T02 | TODO | Trả trích đoạn ngắn theo nhu cầu · 710–714 | — | — | — | — | — |
| L08-T03 | TODO | Màn hình Chỉ mục và kiểm tra phạm vi · 716–720 | — | — | — | — | — |
| L08-T04 | TODO | Nghiệm thu truy xuất từ phiên AI mới · 722–726 | — | — | — | — | — |

<a id="tasks-l09"></a>

### L09 · [MCP qua HTTPS và kết nối ChatGPT Web](../../PLAN.md#l09)

> **Đọc CS329Z** · [L09](../../CS329Z-PHASES.md#l09) · dòng 225–231 (`offset=225`, `limit=7`). Xác minh ChatGPT độc lập với Claude Code. Kiểm lại K03, K04, K06, K07 theo kênh được phép.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L09-T01 | TODO | Streamable HTTP · 749–753 | — | — | — | — | — |
| L09-T02 | TODO | OAuth cho MCP · 755–759 | — | — | — | — | — |
| L09-T03 | TODO | Kiểm tra ChatGPT và hai đường MCP · 761–765 | — | — | — | — | — |

<a id="tasks-l10"></a>

### L10 · [Ứng dụng Windows cho máy khách](../../PLAN.md#l10)

> **Đọc CS329Z** · [L10](../../CS329Z-PHASES.md#l10) · dòng 235–241 (`offset=235`, `limit=7`). Tách vòng đời Desktop, bridge và Hub. Kiểm tra máy khác vẫn lấy được nguồn khi đóng Desktop.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L10-T01 | TODO | Shell Tauri 2 · 788–792 | — | — | — | — | — |
| L10-T02 | TODO | Quản lý binding · 794–798 | — | — | — | — | — |
| L10-T03 | TODO | Tray và tách vòng đời · 800–804 | — | — | — | — | — |

<a id="tasks-l11"></a>

### L11 · [Đồng bộ tài liệu từ thư mục và nguồn code](../../PLAN.md#l11)

> **Đọc CS329Z** · [L11](../../CS329Z-PHASES.md#l11) · dòng 245–251 (`offset=245`, `limit=7`). Chỉ đồng bộ nguồn được chọn. Giữ định danh symbol, phiên bản Git và vị trí gốc theo K02.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L11-T01 | TODO | Preview nguồn · 828–832 | — | — | — | — | — |
| L11-T02 | TODO | Watcher có kiểm soát · 834–838 | — | — | — | — | — |
| L11-T03 | TODO | Tree-sitter và CodeGraph · 840–844 | — | — | — | — | — |

<a id="tasks-l12"></a>

### L12 · [Quản trị tri thức, lịch sử và khôi phục phiên bản](../../PLAN.md#l12)

> **Đọc CS329Z** · [L12](../../CS329Z-PHASES.md#l12) · dòng 255–261 (`offset=255`, `limit=7`). Kiểm soát hiệu lực và ngoại lệ theo K03. Khi khôi phục nội dung, giữ quyền hiện hành.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L12-T01 | TODO | Biểu mẫu và hiệu lực · 865–869 | — | — | — | — | — |
| L12-T02 | TODO | So sánh và khôi phục · 871–875 | — | — | — | — | — |
| L12-T03 | TODO | Vòng lặp QA · 877–881 | — | — | — | — | — |

<a id="tasks-l13"></a>

### L13 · [Chất lượng và tải nhiều máy](../../PLAN.md#l13)

> **Đọc CS329Z** · [L13](../../CS329Z-PHASES.md#l13) · dòng 265–271 (`offset=265`, `limit=7`). Phân biệt thiếu ứng viên với xếp hạng thấp. So độ đủ, độ trễ và lượng dữ liệu trước khi bật reranker theo K05–K06.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L13-T01 | TODO | Đo xuyên tuyến · 902–906 | — | — | — | — | — |
| L13-T02 | TODO | Ưu tiên và giới hạn · 908–912 | — | — | — | — | — |
| L13-T03 | TODO | Thử reranking · 914–918 | — | — | — | — | — |

<a id="tasks-l14"></a>

### L14 · [Backup, phục hồi và kiểm tra quyền](../../PLAN.md#l14)

> **Đọc CS329Z** · [L14](../../CS329Z-PHASES.md#l14) · dòng 275–281 (`offset=275`, `limit=7`). Thử khôi phục trên máy cô lập. Kiểm tra các lệnh thu hồi sau backup và chạy lại K07.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L14-T01 | TODO | Backup nhất quán · 941–945 | — | — | — | — | — |
| L14-T02 | TODO | Diễn tập restore · 947–951 | — | — | — | — | — |
| L14-T03 | TODO | Kiểm thử lỗi và bảo mật · 953–957 | — | — | — | — | — |

<a id="tasks-l15"></a>

### L15 · [Đóng gói Hub và Client Windows](../../PLAN.md#l15)

> **Đọc CS329Z** · [L15](../../CS329Z-PHASES.md#l15) · dòng 285–291 (`offset=285`, `limit=7`). Tái hiện bộ cài trên máy sạch. Ghi rõ hệ điều hành, phiên bản và kết quả LAN09, LAN14.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L15-T01 | TODO | Bộ cài Hub · 981–985 | — | — | — | — | — |
| L15-T02 | TODO | Bộ cài Client · 987–991 | — | — | — | — | — |
| L15-T03 | TODO | Nâng cấp và quay lui · 993–997 | — | — | — | — | — |
| L15-T04 | TODO | Kiểm tra máy sạch · 999–1003 | — | — | — | — | — |

<a id="tasks-l16"></a>

### L16 · [Nghiệm thu nhiều máy và pilot nội bộ](../../PLAN.md#l16)

> **Đọc CS329Z** · [L16](../../CS329Z-PHASES.md#l16) · dòng 295–312 (`offset=295`, `limit=18`). Tách tập giữ riêng khỏi 4 ca thử lặp 5 lần trên từng host. Giữ cả lần sai, xác nhận K01–K08.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| L16-T01 | TODO | Khóa ứng viên · 1025–1029 | — | — | — | — | — |
| L16-T02 | TODO | Pilot hai project · 1031–1035 | — | — | — | — | — |
| L16-T03 | TODO | Quyết định phát hành · 1037–1041 | — | — | — | — | — |

<a id="tasks-e01"></a>

### E01 · [PDF, DOCX, XLSX và OCR](../../PLAN.md#e01)

> **Đọc CS329Z** · [E01](../../CS329Z-PHASES.md#extras) · dòng 318–322 (`offset=318`, `limit=5`). Giữ vị trí gốc trang, đoạn, bảng, ô và ngữ cảnh tiêu đề. Kiểm K02 từng định dạng được chọn.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| E01-T01 | DEFERRED | Sandbox nhập tài liệu · 1105–1109 | — | — | — | — | — |
| E01-T02 | DEFERRED | PDF và OCR · 1111–1115 | — | — | — | — | — |
| E01-T03 | DEFERRED | Word và Excel · 1117–1121 | — | — | — | — | — |
| E01-T04 | DEFERRED | Luồng nhập có kiểm duyệt · 1123–1127 | — | — | — | — | — |

<a id="tasks-e02"></a>

### E02 · [Tăng quy mô sau khi đo](../../PLAN.md#e02)

> **Đọc CS329Z** · [E02](../../CS329Z-PHASES.md#extras) · dòng 324–330 (`offset=324`, `limit=7`). Đo ANN so với quét chính xác trong cùng phạm vi quyền. Tách độ phủ tìm vector khỏi độ đủ bằng chứng nghiệp vụ.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| E02-T01 | DEFERRED | Thử backend · 1148–1152 | — | — | — | — | — |
| E02-T02 | DEFERRED | Thử chuyển đổi · 1154–1158 | — | — | — | — | — |

<a id="tasks-e03"></a>

### E03 · [Thêm ứng dụng AI chỉ đọc](../../PLAN.md#e03)

> **Đọc CS329Z** · [E03](../../CS329Z-PHASES.md#extras) · dòng 332–336 (`offset=332`, `limit=5`). Kiểm riêng từng host, quyền theo kênh và thu hồi từng kết nối khi dùng chung máy.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| E03-T01 | DEFERRED | Thêm host · 1179–1183 | — | — | — | — | — |
| E03-T02 | DEFERRED | Kiểm tra tách biệt giữa các kênh · 1185–1189 | — | — | — | — | — |

<a id="tasks-e04"></a>

### E04 · [SSO toàn tổ chức và tính sẵn sàng cao](../../PLAN.md#e04)

> **Đọc CS329Z** · [E04](../../CS329Z-PHASES.md#extras) · dòng 338–342 (`offset=338`, `limit=5`). Kiểm tra hủy quyền và chuyển dịch vụ dự phòng. Không phục hồi quyền cũ hoặc tạo hai tiến trình cùng ghi.

| ID | Trạng thái | Task · dòng | Ngày | File chính | Lệnh / thao tác | Kết quả và bằng chứng | Còn thiếu |
|---|---|---|---|---|---|---|---|
| E04-T01 | DEFERRED | Quản lý danh tính · 1210–1214 | — | — | — | — | — |
| E04-T02 | DEFERRED | Dự phòng dịch vụ · 1216–1220 | — | — | — | — | — |

<a id="acceptance"></a>

## Nghiệm thu LAN01–LAN14

Xem kết quả mong đợi ở mục 5.1 của kế hoạch. Ghi rõ lần chạy gần nhất, chỉ dùng PASS khi có bằng chứng của đúng môi trường cần kiểm tra. Lưu riêng kết quả chạy lại trên bản đã cài ở L16.

| ID | Tình huống | Kết quả gần nhất | Môi trường, ngày, bằng chứng | L16 trên bản cài |
|---|---|---|---|---|
| LAN01 | A tạo và công bố v1. B đăng nhập từ máy khác | NOT_RUN | — | NOT_RUN |
| LAN02 | A lưu v2 nhưng chưa công bố, sau đó Publish | NOT_RUN | — | NOT_RUN |
| LAN03 | Hai editor sửa cùng revision, hoặc mất phản hồi khi Publish | NOT_RUN | — | NOT_RUN |
| LAN04 | C thử project P1. B thử doc bị hạn chế và ID chéo | NOT_RUN | — | NOT_RUN |
| LAN05 | AI ở B đọc trước và sau cập nhật tại A | NOT_RUN | — | NOT_RUN |
| LAN06 | Thu hồi B, thu hồi một thiết bị hoặc withdraw tài liệu khi đã có cache | NOT_RUN | — | NOT_RUN |
| LAN07 | Ngắt WAN, giữ LAN, gọi từ máy B bằng client MCP thử nghiệm nội bộ | NOT_RUN | — | NOT_RUN |
| LAN08 | Lỗi embedding, hỏng checksum, vector đang cập nhật | NOT_RUN | — | NOT_RUN |
| LAN09 | Ngắt mạng B, khởi động lại H, đăng xuất Windows trên H | NOT_RUN | — | NOT_RUN |
| LAN10 | AI cloud thử đọc tài liệu internal_only, tài liệu chỉ duyệt kênh khác và chỉ dẫn nhúng | NOT_RUN | — | NOT_RUN |
| LAN11 | B đổi tên và đổi nhánh repo đang gắn, H không có repo đó | NOT_RUN | — | NOT_RUN |
| LAN12 | 10 người dùng đồng thời, có index nền và cập nhật | NOT_RUN | — | NOT_RUN |
| LAN13 | Backup rồi khôi phục ở máy cô lập, thử hạ phiên bản | NOT_RUN | — | NOT_RUN |
| LAN14 | Cài mới, nâng cấp và gỡ riêng client và Hub | NOT_RUN | — | NOT_RUN |

<a id="env"></a>

## Ma trận môi trường

Dùng mã thử nghiệm thay tên máy, IP, tên người hay đường dẫn thật. Không ghi token, raw prompt, chứng thư riêng, thông tin nhạy cảm. Không đồng nhất hai tab localhost với hai máy.

| Mã | Vai trò | Môi trường / phiên bản | Đã kiểm tra | Bằng chứng |
|---|---|---|---|---|
| H | Windows Service, kho, ACL, chỉ mục và embedding | Chưa có máy. Dự kiến theo [ADR 0001](../adr/0001-lan.md): Win 11 Pro/Server x64, ≥4C/8T, ≥16 GB, SSD ≥100 GB trống, Ethernet, không ngủ | NOT_RUN | — |
| A | Editor P1 | Chưa chốt. DEV có thể đóng vai A ở L01–L03 | NOT_RUN | — |
| B | Reader P1, thư viện và AI có quyền đọc | Chưa có máy. Phải khác H, có VS Code + Claude Code CLI | NOT_RUN | — |
| C | Chỉ đọc P2, không có quyền P1 | Chưa chốt. Có thể là phiên cô lập trên A hoặc B | NOT_RUN | — |
| DEV | Máy phát triển, H loopback ở L01–L03 | Laptop Win 11 x64 build 26300, 4C/8T, 16 GB, NVMe; Rust 1.100.1 MSVC, VS BT 17.14, SDK 10.0.26100, Node 26 LTS, Git 2.56, PowerShell 7.7.1 | PASS (mục L00); Claude CLI chưa trên PATH (L06); repo ở `D:\` ngoài OneDrive (V02 đã gỡ, S003). L01: rustup 1.29.4 (tự cập nhật ở S004), Edge 159 dùng cho kiểm trang qua CDP (`--dump-dom` không trả DOM), phiên Claude Code không có quyền admin ([V05](#blockers)), laptop có thể vào ngủ khi để lâu. L02: rustls với provider aws-lc-rs build được không cần cmake/nasm; Edge headless mở HTTPS lab bằng hồ sơ tạm chỉ tin khóa máy chủ lab, không đổi kho chứng thư hay firewall | doctor `pwsh` exit 0, 2026-12-18T08:33+07:00 (S002); `verify.ps1 -Gate L01` exit 0, 2026-12-18T19:50+07:00 (S004); `smoke-auth.ps1 -Profile lab` và `verify.ps1 -Gate L02` 2026-12-19 (S004, xem [L02](#tasks-l02)) |

### Kiểm tra theo kênh và phiên

Ghi riêng từng kết quả. Không dùng tình trạng kết nối giữa Windows và Hub để xác nhận phiên AI. Khi không được phép thử kênh cloud, ghi quyết định và giới hạn phạm vi theo L09.

| Phạm vi | Điều kiện nghiệm thu | Trạng thái | Bằng chứng |
|---|---|---|---|
| Claude Code | MCP stdio thật, phiên mới ở B, đúng nguồn và phiên bản, thu hồi | NOT_RUN | — |
| ChatGPT Web | Custom MCP, OAuth, kênh đã duyệt, phiên mới, tách quyền và ngắt tunnel | NOT_RUN | — |
| Nội bộ khi mất WAN | Client MCP trong LAN vẫn đọc đúng bản, không gửi dữ liệu ra ngoài | NOT_RUN | — |
| Tái sử dụng | 20 truy vấn, 0 embedding tài liệu mới. Sửa 1 trong 100 đoạn độc lập, tái dùng 99 | NOT_RUN | — |
| Kích thước | k mặc định 3, ≤520 ký tự mỗi excerpt. Đo số lần gọi, số byte, chế độ và nguồn | NOT_RUN | — |
| Ranh giới sản phẩm | Web và Tauri không có chat, không có API sinh văn bản. AI chỉ đọc | NOT_RUN | — |

## Mốc cần kiểm tra xuyên máy

| Mốc | Phép thử | Kết quả | Bằng chứng / run ID |
|---|---|---|---|
| M1 | A công bố, B đọc và thử xung đột ghi | NOT_RUN | — |
| M2 | AI ở B gọi mới qua MCP trước và sau publish | NOT_RUN | — |
| M3 | Phiên Claude mới, đúng revision và quyền, không lập chỉ mục lại, lượng gửi có giới hạn, LAN07 riêng | NOT_RUN | — |
| M4 | MCP HTTP, trạng thái ChatGPT, Tauri, 10 client và p95 | NOT_RUN | — |
| M5 | Máy sạch, restore, holdout và pilot bằng bộ cài | NOT_RUN | — |

## Vướng mắc và quyết định

Ghi từng sự kiện có ID riêng và tham chiếu từ hàng task. Sau khi gỡ, cập nhật thêm thời gian và bằng chứng, giữ lại nguyên nhân để phiên sau tránh lặp lại. Nếu không có vướng mắc thì để trống bảng.

<a id="blockers"></a>

| Mã | Task / phase | Thời điểm | Vấn đề và cách tái hiện | Đã thử / kết quả | Điều kiện gỡ / bước kế | Trạng thái |
|---|---|---|---|---|---|---|
| V01 | L00-T02 · cổng L00 | 2026-12-18T08:02+07:00 | Máy dev không có PowerShell 7. `where.exe pwsh` không thấy; không có `%ProgramFiles%\PowerShell\7\pwsh.exe`. Lệnh kiểm tra L00 `pwsh.exe -NoProfile -File .\scripts\doctor.ps1` không chạy được; CLAUDE.md yêu cầu PowerShell 7 và `verify.ps1` từ L01 chạy bằng `pwsh.exe`. | doctor chạy bằng Windows PowerShell 5.1: mọi mục L00 khác `OK`, `powershell-7 MISSING`, exit 1. Không tự cài vì là thay đổi toàn máy. | Người dùng cài PowerShell 7, ví dụ `winget install --id Microsoft.PowerShell --source winget`, mở terminal mới, chạy `pwsh.exe -NoProfile -File .\scripts\doctor.ps1` → mong đợi `RESULT PASS`, exit 0. Sau đó chốt cổng L00.<br>**Gỡ 2026-12-18T08:33+07:00 (S002):** người dùng cài PowerShell 7.7.1 (alias `WindowsApps\pwsh.exe` trên PATH); doctor bằng `pwsh.exe` exit 0. | CLOSED |
| V02 | L01 (rủi ro, không chặn L00) | 2026-12-18T08:02+07:00 | Repo nằm trong thư mục OneDrive. PLAN 3.2 cấm mở SQLite qua OneDrive; `target/` của Cargo trong thư mục đồng bộ gây khóa file và đồng bộ hàng nghìn file. | doctor báo `repo-location WARN`. Chưa đổi gì. | Trước L01-T01: người dùng chọn chuyển repo ra ngoài OneDrive hoặc dùng `--target-dir`/`CARGO_TARGET_DIR` cục bộ ngoài OneDrive; dữ liệu Hub luôn ở `%ProgramData%\RAGStudio\Hub\` hoặc thư mục tạm của test. Ghi quyết định vào ADR ở L01.<br>**Gỡ 2026-12-18T08:46+07:00 (S003):** repo đã chuyển sang `D:\RAG-Studio-Start`, ngoài OneDrive (không do Claude chuyển); `doctor.ps1 -SkipBuild` báo `repo-location OK`. Còn ghi vị trí `target/` và dữ liệu test vào ADR của L01.<br>**Bổ sung 2026-12-18T19:53+07:00 (S004):** [ADR 0004](../adr/0004-hub-windows-layout.md) quyết định 1–3 ghi `target/` mặc định trong repo, dữ liệu test trong `%TEMP%`, data root `%ProgramData%\RAGStudio\Hub` và luật từ chối UNC/ổ mạng/OneDrive. | CLOSED |
| V03 | L06 (không chặn L00) | 2026-12-18T08:02+07:00 | Claude CLI không có trên PATH máy dev; chỉ có extension VS Code. L06 cần `claude mcp add` trên máy B. | doctor `claude-cli LATER`. | Trước L06: xác minh Claude CLI trên máy B (không phải máy dev) bằng `claude --version`. | OPEN |
| V04 | L04 (không chặn L01–L03) | 2026-12-18T08:46+07:00 | Chưa có máy H chạy liên tục và máy B khác H (người dùng xác nhận ở S003). L04 cần A sửa, B đọc ở máy khác; laptop DEV có thể ngủ nên không làm H cho nghiệm thu LAN. | Không thử được. | Trước L04: có một máy H theo cấu hình ADR 0001 và một máy B trong cùng subnet; ghi mã máy vào [ma trận môi trường](#env). L01–L03 vẫn làm trên DEV loopback. | OPEN |
| V05 | L01-T03 · cổng L01 | 2026-12-18T19:46+07:00 | Phần nghiệm thu service cần chạy `scripts/service/check-hub-service.ps1` bằng quyền admin (cài service thử, kill, gỡ). Phiên Claude Code không có quyền admin; mỗi lần cần người dùng bấm UAC. | Lần 1 (UAC bấm lúc 19:42, sau khi máy ngủ 12:11→19:42): script chạy, `FAIL` thật ở bước cài do lỗi script (đã sửa), không để lại gì. Lần 2 (19:44): UAC bị hủy, không chạy. Không tự xin UAC lần nữa. | Người dùng chọn một trong hai: (1) mở PowerShell 7 **Run as administrator** tại gốc repo, chạy `pwsh.exe -NoProfile -File .\scripts\service\check-hub-service.ps1 -OutDir .\artifacts\checks\L01-service\<giờ>` (mong đợi exit 0, `result.json` `PASS`, script tự gỡ service); hoặc (2) bảo Claude Code chạy lại và bấm **Yes** trên UAC. Sau đó ghi kết quả vào L01-T03 và chốt cổng L01.<br>**Gỡ 2026-12-18T20:33+07:00 (S004):** người dùng bấm UAC; lần 3 lộ thêm 1 lỗi script kiểm (đã sửa), lần 4 `check-hub-service.ps1` exit 0, `PASS` 14/14, service thử đã gỡ sạch. | CLOSED |

| Mã | Ngày | Yêu cầu hoặc quyết định | Lý do và ảnh hưởng | ID bị tác động | ADR / bằng chứng |
|---|---|---|---|---|---|
| D01 | 2026-12-17 | Người dùng chỉ hỏi trong Claude hoặc ChatGPT. Studio quản lý kho và cấp nguồn theo nhu cầu. | Chỉ quản lý kho, dùng lại chỉ mục qua các phiên, trả đoạn ngắn. | L04, L06–L10, L12–L13, L16, E03 và LAN07 | PLAN.md mục 3–5 và 7 |
| D02 | 2026-12-18 | Kiểm tra chất lượng truy xuất từ đầu. | Xác minh đủ quy tắc và ngoại lệ, quyền theo kênh, giới hạn văn bản và sự ổn định. | K01–K08 | [Tiêu chí nghiệm thu](../../PLAN.md#quality) |
| D03 | 2026-12-18 | Claude Code tự đọc phần CS329Z đúng phase trước khi triển khai hoặc tiếp tục. | Giữ cách áp dụng và phép kiểm trong bàn giao, đọc lại nguồn ở phiên mới. | L00–L16, E01–E04 khi chọn | [Hướng dẫn](../../CLAUDE.md) · [Sổ task](#tasks) |
| D04 | 2026-12-18 | Nhãn đánh giá chính thức nằm trong manifest JSON (`docs/quality/*-manifest.json`), khóa bằng SHA-256 ghi ở sổ. Đường dẫn nguồn fixture trung tính. Holdout 60 ca lưu ngoài repo phát triển, repo chỉ giữ hash và số ca. | Bộ chấm L03 đọc được trực tiếp; tránh đạt giả nhờ tên file chứa từ khóa; phiên Claude Code phát triển không thấy holdout. Đổi manifest = phiên bản mới + hash mới. | K01, K05, L03-T05, L07-T04, L16 | [eval-spec](../quality/eval-spec.md) · [ADR 0001](../adr/0001-lan.md) |
| D05 | 2026-12-18T08:42+07:00 | Người dùng cho phép L01-T03 cài Windows Service trên máy thật. Phạm vi Claude hiểu: cài, chạy, dừng, gỡ service Hub trên máy DEV để thử L01-T03; chỉ loopback; tài khoản service tối thiểu; dữ liệu thử tách khỏi dữ liệu thật. **Không** gồm mở firewall, đổi chứng thư, cấu hình LAN. Bước cần quyền admin (UAC) do người dùng xác nhận. Mặc định gỡ service sau khi thử, trừ khi người dùng muốn giữ. | Gỡ điều kiện “cài service trên máy thật khi chưa được phép” cho L01-T03. Không áp dụng cho máy khác hoặc phase khác. | L01-T03 | Chat S003 |
| D06 | 2026-12-18T08:46+07:00 | Người dùng duyệt [ADR 0001](../adr/0001-lan.md) và [eval-spec](../quality/eval-spec.md) `seed-12`: (a) chỉ dữ liệu giả lập; (b) chưa có máy H, B ([V04](#blockers)); (c) U1 phụ trách cả năm việc; (d) kênh cloud đóng tới khi duyệt từng kênh ở L06/L09; (e) giữ cách chấm mục 5; (f) 12 ca không sửa, manifest giữ hash `4a987b31…43f2d6`; (g) U1 soạn 60 ca trên dữ liệu giả lập, 15 ca giữ kín lưu ngoài repo (không ghi vị trí vào repo). | ADR 0001 và eval-spec chuyển từ bản Claude đề xuất sang bản đã duyệt. Giả định “chưa xác minh” vẫn phải kiểm ở phase ghi trong ADR. | K01, L02–L04, L06, L09, L03-T05, L07-T04, L16 | [ADR 0001 · Phê duyệt](../adr/0001-lan.md) · [eval-spec](../quality/eval-spec.md) |
| D07 | 2026-12-18T20:45+07:00 | Người dùng yêu cầu đưa repo vào Git và push từng commit chuẩn lên `https://github.com/b0yblake/RAG-studio` (repo công khai, đã có 1 commit README). Chia commit theo đơn vị logic, Conventional Commits, có dòng Co-Authored-By của Claude. | Gỡ “không tự commit/push” cho lần này. Không force push: nối lên lịch sử có sẵn. Kho công khai nên không đưa bí mật, dữ liệu thật hay holdout vào repo (đã quét: không có). Lần commit/push sau vẫn chỉ làm khi người dùng yêu cầu. | Toàn repo | Chat S004 |
| D08 | 2026-12-19T06:18+07:00 | Người dùng yêu cầu push phần L02 thành từng commit chuẩn lên cùng repo. | Áp dụng cách làm của D07 cho phần L02: chia commit theo đơn vị logic, Conventional Commits, có Co-Authored-By, không force push. Đã quét file trước khi commit: không có bí mật, email hay đường dẫn cá nhân (mật khẩu trong test và smoke là giá trị lab giả). Lần commit/push sau vẫn chỉ làm khi người dùng yêu cầu. | L02, toàn repo | Chat S004 |
| D09 | 2026-12-19T11:30+07:00 | Người dùng yêu cầu push phần L03 thành từng commit chuẩn lên cùng repo (“push từng commit chuẩn lên repo”). | Áp dụng cách làm của D07/D08: 11 commit theo đơn vị logic, Conventional Commits, có Co-Authored-By, không force push; mỗi commit mã tự build và qua test riêng. Đã quét trước khi commit: không có bí mật, email hay đường dẫn người dùng (khóa riêng trong test là chuỗi giả; `C:/Users/editora/…` là đường dẫn giả của tài khoản test). Message commit đầu được viết lại bằng `commit-tree` trước khi push để mô tả đúng migration (không reset, không đụng working tree). Lần commit/push sau vẫn chỉ làm khi người dùng yêu cầu. | L03, toàn repo | Chat S004 |

<a id="history"></a>

## Bàn giao giữa các phiên

Ghi phiên mới nhất ngay dưới mục này, trước các phiên cũ. Giữ ngắn để khi tiếp tục chỉ cần đọc bản mới nhất và các bản được tham chiếu. Nếu phiên bị gián đoạn trước khi ghi bàn giao, dựa vào task `DOING`, phần đầu sổ và thay đổi thực tế.

<!-- MỐC CHÈN BÀN GIAO MỚI NHẤT -->

<a id="s004-l03"></a>

### S004 · L03 · 2026-12-19T06:26+07:00 → 11:24+07:00 · T01–T05, cổng L03 `PASS`

- **Phạm vi**: người dùng giao “tiếp tục L03”, sau đó “tiep tuc di” (hoàn tất phase L03). Có compact giữa phase. Sau mỗi lần compact đều đọc lại sổ, PLAN L03 (469–516) và CS329Z L03 từ đĩa.
- **CS329Z**: đọc `### L03 ·` dòng 123–140 lúc 06:26, đọc lại lúc 06:38, 07:26 và 11:00 (sau compact). Áp dụng:
  - Lưu nguyên văn để dẫn, tách khỏi nội dung để tìm. Tiêu đề và đường mục vào `index_text`; không sinh ngữ cảnh bằng LLM.
  - Cột không dấu có ánh xạ đ→d; cột mã giữ `PAY-409` ≠ `PAY-4090`.
  - Chọn quy định còn hiệu lực trước khi xếp hạng bằng `supersedes` và `requires` đã duyệt.
  - Nếu API còn đưa bản cũ ra thì vector không sửa được → kiểm lại quyền, hiệu lực và snapshot ở mỗi lần mở; cổng chạy không cần model.
- **Máy / repo**: DEV (`D:\RAG-Studio-Start`), từ `main` = `origin/main` = `b0dd787`. Chỉ loopback, dữ liệu giả lập, data root tạm. Không firewall, không kho chứng thư, không service.
- **Task**: T01 (07:23), T02 (07:06), T03 (07:23), T04 (10:21), T05 (10:52) đều `DONE`; bằng chứng ở từng hàng [L03](#tasks-l03). K02 `PASS` (07:23), K03 `PASS` (10:21); K01 thêm phần bộ chấm; K04 đã chuẩn bị cho L06.
- **Kiểm** (PowerShell 7.7.1):
  - `cargo fmt --check` và `clippy -D warnings` exit 0.
  - `cargo test --workspace --locked` 187 test (86 mới), 0 lỗi.
  - `smoke-revisions.ps1` exit 0, `PASS` 43/43 (11:03).
  - `verify.ps1 -Gate L03` exit 0, `AUTO_PASS` 13/13 (11:13). L01, L02 chạy lại với `verify.ps1` mới đều `AUTO_PASS`.
  - Thử ngược: xem từng hàng T01–T05 (T05: 12/12 bị bắt); ở cổng thêm 3 (log truy vấn, RunId sai, thiếu ADR), đều bị bắt. Khôi phục bằng bản sao rồi chạm mtime.
- **Lỗi thật bắt được**:
  - Bộ kiểm: `verify.ps1` gộp stderr/stdout của `cargo test` trong PowerShell nên có lúc gán test cho nhầm binary (FAIL giả, chập chờn, có từ L01) → `-OneStream`.
  - Bộ chấm: mẫu rò rỉ cũ đều bị luật “cùng dạng” bắt trước, nên nhánh `forbid_strings` chưa được thử → thêm mẫu chỉ chứa chuỗi cấm.
  - Smoke: thân lỗi có `request_id` riêng từng lượt → so phần `error`; StrictMode với mảng rỗng và một phần tử → bọc `@()`.
  - Sổ: dùng awk/perl qua Git Bash làm mất `\` trong ô bảng → dùng Edit cho văn bản có `\` hoặc tiếng Việt. Hàng T05 bị lệch cột → đã sửa.
- **Quyết định / tài liệu**: [ADR 0005](../adr/0005-documents-and-search.md) (đề xuất, chờ người dùng duyệt). Nội dung chính:
  - BM25F trên phạm vi thay `bm25()`.
  - HTML thực thi bị chặn cả trong code fence.
  - `path_exists` cho editor là rò rỉ tên đường dẫn đã chấp nhận ở pilot.
  - Quan hệ quy định ở mức tài liệu.
  - Fail point và đồng hồ thử chỉ có ở bản debug.
  - Cursor HMAC với khóa trong bộ nhớ.
  - JSON `wire` dùng chung; `rag-eval`.
- **Cổng L03**: **`PASS`** lúc 11:18. Tự động: smoke và verify như trên. Tay: Claude Code đối chiếu tiêu chí cổng với bằng chứng (binary thật qua smoke; kho chuẩn `seed-12` qua search thật và bộ chấm), rà ADR 0005, báo cáo smoke và dọn dẹp.
- **Chưa xác minh**:
  - LAN thật A/B/H (L04, [V04](#blockers)).
  - Kênh cloud và MCP (L05, L06, L09).
  - Cache (L08); hiệu năng BM25F (L13); REST rollback và duyệt quan hệ (L12).
  - R09, R10 của `seed-12` (ngưỡng, L07).
- **Git ([D09](#blockers))**: sau khi chốt L03, người dùng yêu cầu push. Phần L03 được chia thành 11 commit theo đơn vị logic trên `b0dd787`. Mỗi commit mang đúng phần `Cargo.lock` của nó; 7 commit mã trung gian đều qua `cargo test --locked` trong worktree tạm (101 → 187). Sau đó push lên `origin/main`, không force push. Đã quét: không có bí mật, email hay đường dẫn người dùng.
- **Bước đầu phiên mới**: theo “Thao tác đầu tiên”. Phase tiếp theo là L04 (PLAN 520–559). **CS329Z L04 chưa đọc**: phải mở `offset=144`, `limit=7` và kiểm dòng đầu `### L04 ·` trước khi đặt L04-T01 `DOING`. T04 và cổng L04 cần máy H và B ([V04](#blockers)).

<a id="s004-l02"></a>

### S004 · L02 · 2026-12-18T20:58+07:00 → 2026-12-19T06:12+07:00 · T01–T04, cổng L02 `PASS`

- **Phạm vi**: người dùng giao “tiếp tục L02” (hoàn tất phase L02). Có một lần compact giữa phase; sau compact đã đọc lại sổ, PLAN L02 (424–465) và CS329Z L02 từ đĩa.
- **CS329Z**: đọc `### L02 ·` dòng 113–119 lúc 20:58 và đọc lại lúc 06:01 (sau compact). Áp dụng:
  - lộ dữ liệu có thể xảy ra ngay ở tên, URL, số đếm → `404` chung cho tài nguyên không được biết; danh sách và số đếm chỉ trong tập được phép; thử ID thật và ID đoán;
  - xét quyền theo người + project + tài nguyên, tăng `policy_rev` khi đổi quyền, thu hồi chặn request kế tiếp;
  - lỗi tra quyền → từ chối; audit cả lượt bị từ chối, không bí mật trong log.
  - Phép thử “30 đoạn cấm khớp mạnh hơn” thuộc truy xuất, áp dụng từ L03/L07.
- **Máy / repo**: DEV (`D:\RAG-Studio-Start`), bắt đầu từ `main` = `origin/main` = `74508eb`. Chỉ loopback; CA lab sinh tạm; không firewall, không kho chứng thư máy, không service.
- **Task**: T01–T04 `DONE` lúc 06:10, bằng chứng ở từng hàng. Mã T02–T04 viết cùng lúc với T01 (nền `crates/auth` dùng chung) nhưng nghiệm thu ghi riêng theo tiêu chí từng task.
- **Kiểm** (PowerShell 7.7.1):
  - `cargo test --workspace --locked --no-fail-fast` 101 test, clippy `-D warnings` exit 0.
  - Web: typecheck, lint, 24 test, build đều exit 0.
  - `smoke-auth.ps1 -Profile lab` exit 0, `PASS` 42/42 (06:08), có phần Edge thật qua HTTPS lab.
  - `verify.ps1 -Gate L02` exit 0, `AUTO_PASS` 13/13 (06:08).
  - Đột biến: tắt kiểm Origin, lọc subnet cho mọi địa chỉ, bỏ kiểm chuỗi chứng thư, bỏ kiểm trạng thái tài khoản, bỏ `HttpOnly` → đều có test hoặc kiểm smoke đỏ (ca trạng thái tài khoản cần thêm test mới).
- **Lỗi thật bắt được**:
  - Tạo tài khoản không chuẩn hóa login (sửa `insert_user`).
  - Provider `ring` bị rustls 0.23.48 đánh dấu deprecated → chuyển aws-lc-rs.
  - Test log nhận 503 vì store `dev` mở nền → chờ ready trước.
  - Smoke: leaf có `notBefore` sớm hơn CA (lùi ngày bắt đầu của CA lab); mật khẩu thử chứa login (chính sách đúng); kiểm Host phía client sai vì .NET lấy Host làm tên TLS → client tự bắt tay TLS với SNI.
  - Khôi phục file sau đột biến bằng `Copy-Item` giữ mtime cũ, Cargo không build lại → lượt 06:06 FAIL thật, cập nhật mtime rồi chạy lại PASS.
- **Quyết định / tài liệu**: [ADR 0002](../adr/0002-access.md) (đề xuất, chờ người dùng duyệt); runbook service thêm tài khoản vận hành và mã thoát 4; ma trận môi trường thêm ghi chú L02.
- **Cổng L02**: **`PASS`** lúc 06:10. Tự động: smoke và verify như trên. Tay: Edge thật đăng nhập qua giao diện trên HTTPS lab, phân tách admin/người ngoài; Edge không ghim từ chối chứng thư lab.
- **Chưa xác minh**: `lan` trên LAN thật với máy B và chứng thư tổ chức (L04, [V04](#blockers)); build aws-lc-rs trên máy sạch (L15); “không ghi truy vấn gốc” khi đã có tìm kiếm (L03, L06); cổng model/worker khi có embedding (L07).
- **Git (D08)**: sau khi chốt L02, người dùng yêu cầu push. Phần L02 được chia thành 7 commit theo đơn vị logic trên `74508eb` rồi push lên `origin/main`, không force push. Đã quét: không có bí mật, email hay đường dẫn cá nhân.
- **Bước đầu phiên mới**: theo “Thao tác đầu tiên”. Phase tiếp theo là L03 (PLAN 469–516). **CS329Z L03 chưa đọc**: phải mở `offset=123`, `limit=18` trước khi đặt L03-T01 `DOING`.

<a id="s004"></a>

### S004 · 2026-12-18T08:50+07:00 → 20:37+07:00 · L01 / T01–T05, cổng L01 `PASS`

- **Phạm vi**: người dùng giao “tiếp tục L01” (hoàn tất phase L01). Có một lần compact giữa phiên; sau compact đã đọc lại sổ, PLAN L01 và CS329Z L01 từ đĩa.
- **CS329Z**: đọc `### L01 ·` dòng 103–109 lúc 08:50 và đọc lại lúc 09:38 (sau compact). Áp dụng:
  - Hub là dịch vụ duy nhất giữ dữ liệu, kiểm riêng được khi chưa có AI. Web chỉ gọi API.
  - Một data root chỉ có một writer.
  - Bộ kiểm tra không được báo thành công khi suite rỗng, test cố tình sai hoặc gate lạ.
- **Máy / repo**: DEV (`D:\RAG-Studio-Start`). Không Git, không `.codegraph/`, không `AGENTS.md`. Laptop vào ngủ 12:11→19:42 trong lúc chờ UAC.
- **Task**:
  - T01, T02, T04, T05: `DONE`, bằng chứng ở từng hàng.
  - T03: `BLOCKED` lúc 19:53 ([V05](#blockers)), rồi `DONE` lúc 20:34. Người dùng bấm UAC hai lần. Lần 3 lộ thêm một lỗi script kiểm (`.Count` trên kết quả rỗng dưới StrictMode); đã sửa và chạy nguyên văn các khối đó trên Hub console. Lần 4: `check-hub-service.ps1` exit 0, `PASS` 14/14, service thử đã gỡ sạch.
- **Kiểm** (PowerShell 7.7.1, 19:50):
  - `cargo build --workspace --locked`, `npm.cmd --prefix apps/web ci`, `npm.cmd --prefix apps/web run build`: đều exit 0.
  - `verify.ps1 -Gate L01`: exit 0, `AUTO_PASS` 13/13 bước, rust 53, web 13.
  - Verify chạy với canary=fail: exit 1 (09:35).
  - Release build exit 0.
  - Script cài chạy dạng bản sao không yêu cầu admin: rollback sạch.
- **Lỗi thật bắt được**:
  - `rustfmt` ở lần verify đầu.
  - `cargo test` dừng sau binary lỗi đầu (thêm `--no-fail-fast`).
  - `$LASTEXITCODE` chưa đặt trong script cài, do lần chạy admin đầu tiên phát hiện.
  - Thứ tự ưu tiên `-f`/`-join` trong script kiểm.
  - `(Get-HubProcesses).Count` khi rỗng, do lần chạy admin thứ 3 phát hiện.
  - Cả năm đã sửa.
- **Tác dụng phụ**:
  - rustup tự cập nhật 1.29.3 → 1.29.4.
  - Không còn service, thư mục `RAGStudio` hay listener nào sau các lần thử.
- **Quyết định / tài liệu**:
  - [ADR 0004](../adr/0004-hub-windows-layout.md): đề xuất, chưa duyệt.
  - [Runbook service](../runbooks/hub-service.md).
  - V02 bổ sung bằng ADR 0004. V05 mở lúc 19:46, đóng lúc 20:33.
- **Cổng L01**: **`PASS`** lúc 20:34. Tự động: `verify.ps1 -Gate L01` chạy lại sau khi sửa script, exit 0 `AUTO_PASS`. Tay: trang Web từ build không cần Vite; dữ liệu cục bộ chỉ do Hub quản lý; service chạy thật `PASS` 14/14.
- **Chưa xác minh**:
  - Khởi động lại máy thật để thử tự khởi động. Chỉ kiểm cấu hình; thử trên H ở L15/L16.
  - Stop khi có job ghi ở mức service. Mức `Hub::shutdown` đã thử với job 40 dòng; service dùng cùng đường dừng. Khi có job publish thật ở L03, thử lại ở mức service.
- **Git (D07)**: sau khi chốt L01, người dùng yêu cầu push. `git init -b main`, nối lên `origin/main` (`f6c0739`), tạo các commit L00–L01 theo đơn vị logic rồi push lên `b0yblake/RAG-studio` (công khai). Đã quét: không có bí mật, email hay đường dẫn cá nhân trong file commit.
- **Bước đầu phiên mới**: theo “Thao tác đầu tiên”. Phase tiếp theo là L02 (PLAN 424–465). **CS329Z L02 chưa đọc**: phải mở `offset=113`, `limit=7` trước khi đặt L02-T01 `DOING`.

<a id="s003"></a>

### S003 · 2026-12-18 (kết thúc 2026-12-18T08:46+07:00) · duyệt ADR 0001, eval-spec; quyền L01-T03

- **Phạm vi**: người dùng hỏi việc tiếp theo, cấp quyền L01-T03, duyệt ADR 0001 và eval-spec. Không triển khai L01, không đổi trạng thái task hay cổng.
- **CS329Z**: không đọc (không triển khai). **L01 vẫn chưa đọc.**
- **Máy / repo**: DEV. Repo đã ở `D:\RAG-Studio-Start` khi phiên bắt đầu (không do Claude chuyển). Không Git, không `.codegraph/`, không `AGENTS.md`.
- **Kiểm**: `check-ledger` exit 0 (39/39); SHA-256 manifest không đổi; `doctor.ps1 -SkipBuild` → `repo-location OK`, exit 1 chỉ vì bỏ build (`rust-build-run NOT_RUN`), không phải lỗi môi trường.
- **Sửa file**: `docs/implementation/STATUS.md` (D05, D06, V02 `CLOSED`, V04 mới, đầu sổ, L00, L00-T03, K01, DEV); `docs/adr/0001-lan.md` (trạng thái đã duyệt, người phụ trách U1, A1, A2, mục Phê duyệt); `docs/quality/eval-spec.md` (dòng phê duyệt, U1 soạn và giữ holdout, dữ liệu giả lập). Không sửa `seed-manifest.json`.
- **Quyết định**: D05 (cài/gỡ service Hub trên DEV cho L01-T03, loopback, không firewall, gỡ sau thử), D06 (duyệt a–g).
- **Bước đầu phiên mới**: theo “Thao tác đầu tiên”: đọc PLAN L01 dòng 371–420 và CS329Z L01 (`offset=103`, `limit=7`), ghi “CS329Z trong phiên”, đặt L01-T01 `DOING`, tạo Cargo workspace.

<a id="s002"></a>

### S002 · 2026-12-18T08:32+07:00 → 08:34+07:00 · chốt cổng L00

- **Phạm vi**: người dùng đã cài PowerShell 7 và yêu cầu chốt cổng L00. Không làm L01.
- **CS329Z**: vẫn phase L00, cùng ngữ cảnh S001, mục L00 không đổi nên không đọc lại. **L01 chưa đọc.**
- **Máy**: DEV. Không có H/A/B/C, không có kênh AI hay service.
- **Repo**: không Git; không thay đổi file nào ngoài `docs/implementation/STATUS.md`.
- **Lệnh** 2026-12-18T08:32:59+07:00: khối “Kiểm tra L00”, đủ 6 lệnh. `pwsh.exe -NoProfile -File .\scripts\doctor.ps1` exit 0 với PowerShell 7.7.1, `rust-build-run` OK. `check-ledger` 39/39 và `check-eval-manifest` 582/582 (SHA-256 không đổi) exit 0 dưới PS 7. Thử ngược dưới PS 7 cho kết quả giống PS 5.1: manifest 7/7, mã `PAY-40`, JSON hỏng exit 2, sổ 4/4.
- **Cổng**: L00 `PASS`, `AUTO_PASS`; V01 `CLOSED`.
- **Còn mở ngoài cổng**: người dùng chưa duyệt ADR 0001 / eval-spec; người phụ trách chưa chỉ định; V02 trước L01-T01; V03 trước L06; tự kiểm bộ chấm K01 ở L03-T05; 60 ca soạn từ L03.
- **Bước đầu phiên mới**: quyết định V02 → đọc PLAN L01 (dòng 371–420) và CS329Z L01 (`offset=103`, `limit=7`) → ghi “CS329Z trong phiên” → L01-T01 `DOING` → tạo Cargo workspace. Không tạo `verify.ps1` dạng stub.

<a id="s001"></a>

### S001 · 2026-12-18T07:54+07:00 → 08:13+07:00 · L00 / L00-T01..T03, cổng L00

- **Phạm vi**: người dùng giao triển khai L00 từ L00-T01, dừng tại cổng L00, cập nhật sổ sau mỗi task. Đã dừng đúng tại cổng; chưa động vào L01.
- **CS329Z đã đọc**: `### L00 ·` dòng 92–99, xác minh bằng regex của CLAUDE.md (1 mục, 8 dòng). Áp dụng: T01/T02 là chuẩn bị, chỉ cần bằng chứng Rust MSVC; T03 đặc tả ca có người, kênh, thời điểm, trạng thái kho, nhóm bằng chứng (quy tắc và ngoại lệ tách nhóm), nguồn cấm, điều kiện dừng, cách chấm; bộ chấm chạy ở L03-T05 với 1 mẫu chuẩn + 3 mẫu sai. Chưa đọc CS329Z L01.
- **Phiên sau đọc lại**: hàng “Bắt đầu lần sau”, [V01–V03](#blockers), PLAN [L00](../../PLAN.md#l00) nếu còn chốt cổng; khi sang L01 thì PLAN [L01](../../PLAN.md#l01) và CS329Z L01 dòng 103–109, [K01](../../PLAN.md#k01) cho phần bộ chấm sẽ làm ở L03.
- **Máy**: chỉ DEV (laptop Win 11 x64, chạy trực tiếp, không LAN). Không có H/A/B/C, không localhost service, không kênh AI nào được thử.
- **Project / revision / job**: không có. Không tiến trình nền.
- **Repo**: không Git (`git rev-parse` exit 128), không `.codegraph/`, không `AGENTS.md`. File có sẵn trước phiên giữ nguyên: `PLAN.md`, `CLAUDE.md`, `CS329Z-PHASES.md`, `README.md`, `docs/assets/fts5-coverage.png`, `benchmarks/fts5/*`. Mới: `docs/adr/0001-lan.md`, `docs/quality/eval-spec.md`, `docs/quality/seed-manifest.json`, `scripts/doctor.ps1`, `scripts/check-ledger.ps1`, `scripts/check-eval-manifest.ps1`; sửa `docs/implementation/STATUS.md`.
- **Đã xác minh**: check-ledger 61+10 task, 21 cổng, 14 LAN, 8 K, dòng PLAN và 21 vị trí CS329Z khớp (thử ngược bắt 4/4 lỗi). doctor: Rust 1.100.1 MSVC `cargo build --offline` + chạy chương trình exit 0; fixture PATH rỗng báo `MISSING`, vswhere giả báo `MISSING`, không đổi cấu hình máy. Manifest `seed-12`: 12 ca, 15 probe, 582/582 kiểm; mọi nhãn thỏa được bằng chính nguồn chuẩn; thử ngược bắt 7/7 lỗi và JSON hỏng. Ba script ASCII để chạy giống nhau trên PS 5.1 và 7.
- **Lựa chọn**: D04 (nhãn trong manifest JSON khóa SHA-256, đường dẫn fixture trung tính, holdout ngoài repo). PowerShell 7 được tính là yêu cầu L00 vì khối kiểm tra L00 gọi `pwsh.exe`.
- **Lệnh cuối** 2026-12-18T08:11+07:00: `rustc -vV`, `cargo --version`, `npm.cmd --version` exit 0; `pwsh.exe -NoProfile -File .\scripts\doctor.ps1` CommandNotFound; doctor qua `powershell.exe` exit 1 chỉ vì `powershell-7`; `check-ledger` exit 0; `check-eval-manifest` exit 0.
- **Sai sót đã sửa trong phiên**: các mốc thời gian 08:12/08:20/08:45 ghi trước khi đối chiếu đồng hồ là ước lượng; đã thay bằng mốc dựng lại từ thời gian ghi file (07:56, 08:02, 08:11). Mốc trung gian có sai số vài phút.
- **Chưa chạy**: doctor dưới PowerShell 7; tự kiểm bộ chấm K01 (L03-T05); 60 ca riêng (mới có kế hoạch). Người phụ trách ở ADR 0001 chưa chỉ định.
- **Cổng**: L00 `BLOCKED` chỉ bởi V01. Không ảnh hưởng task khác.
- **Bước đầu phiên mới**: người dùng cài PowerShell 7 (ví dụ `winget install --id Microsoft.PowerShell --source winget`), mở terminal mới, chạy `pwsh.exe -NoProfile -File .\scripts\doctor.ps1` → mong đợi `RESULT PASS`, exit 0; chạy lại khối Kiểm tra L00 và `pwsh.exe -NoProfile -File .\scripts\check-ledger.ps1`; ghi cổng L00 `PASS`, đóng V01. Sau đó quyết định V02 rồi mới bắt đầu L01-T01.

### Mẫu cho một lần bàn giao

Sao chép phần trong khối dưới, thay chỗ trống bằng dữ liệu thực rồi cập nhật “Bắt đầu lần sau”. Đây là mẫu, chưa phải một phiên đã chạy.

```markdown
### Sxxx · ngày giờ kèm múi giờ · phase / task

- Phạm vi và điểm dừng người dùng yêu cầu
- Mục CS329Z đã đọc trong phiên, mã task hoặc cổng, nguyên tắc đã áp dụng và phép kiểm tương ứng. Ghi rõ nếu chưa đọc được
- Phase sẽ tiếp tục và tiêu đề cần mở lại trong PLAN.md, CS329Z-PHASES.md cùng tiêu chí K cần xem
- Máy H/A/B, vai trò, build và kênh đã thử. Phân biệt localhost với LAN thật
- Project giả, revision, snapshot, job còn chạy, thời gian cập nhật, kiểm tra sau thu hồi
- Repo, branch, HEAD, file có sẵn trước phiên và thay đổi chưa commit
- Việc đã xác minh, file hoặc symbol quan trọng, lựa chọn và lý do
- Lệnh hoặc thao tác vừa chạy, mã thoát, số test đạt / lỗi / bỏ qua, môi trường, run ID
- Bước chưa chạy, lỗi gần nhất, kết quả mong đợi và thực tế, mã vướng mắc
- Cổng phase, kiểm thử tay còn thiếu, tác động đến task khác
- Tiến trình hoặc job còn chạy, cách xác minh trước khi thử lại
- Bước đầu phiên mới, ID, file cần đọc, lệnh tái hiện và tiêu chí hoàn tất
```
