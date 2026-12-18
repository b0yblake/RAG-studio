# Đặc tả đánh giá truy xuất · K01

| Trường | Giá trị |
|---|---|
| Phiên bản | `seed-12` · lập ở L00-T03 ngày 2026-12-18 |
| Tiêu chí | [K01 · Chốt cách chấm trước khi tối ưu](../../PLAN.md#k01), dùng tiếp cho K02–K05, K07 |
| Nhãn chính thức | [`seed-manifest.json`](seed-manifest.json). Bảng ở mục 4 chỉ tóm tắt; nếu lệch, manifest đúng và phải sửa bảng. |
| Kiểm cấu trúc | `pwsh.exe -NoProfile -File .\scripts\check-eval-manifest.ps1` (chỉ đọc, in SHA-256) |
| Hash đã khóa | Ghi ở hàng K01 trong [STATUS.md](../implementation/STATUS.md). Sửa manifest thì tạo phiên bản mới và ghi hash mới, không sửa lặng lẽ. |
| Trạng thái 12 ca | **Đã thiết kế 12/12. Đã chạy 0/12.** Bộ chấm và fixture được tạo từ L03. |
| Phê duyệt | Người dùng duyệt 2026-12-18T08:46+07:00 ([STATUS D06](../implementation/STATUS.md#blockers)): cách chấm mục 5 giữ nguyên, 12 ca ở mục 4 không sửa, manifest giữ nguyên hash. |

## 1. Phạm vi

L00 chỉ chốt đặc tả: dữ liệu giả lập, nhãn, cách chấm và quy trình chia tập. Không chạy ứng dụng. L03-T05 xây bộ chấm và phải chứng minh nó nhận đúng một mẫu chuẩn và loại ba mẫu sai (mục 6) **trước khi** tối ưu tìm kiếm. L07 đo trên tập dev, L16 mới mở holdout.

Bộ này đo **truy xuất**: Hub có trả đúng đoạn, đúng revision, đúng dòng, đủ ngoại lệ, không lộ nguồn cấm và trong ngân sách hay không. Câu trả lời của AI được chấm riêng ở L06, L09 và K08 theo `answer_rules`; AI trả lời đúng nhờ nhớ nội dung cũ không tính là Hub truy xuất đúng.

## 2. Dữ liệu và nơi lưu nhãn

- Toàn bộ nguồn là dữ liệu giả lập ở `sources` của manifest. Không dùng tài liệu thật. Bộ này tách khỏi fixture LAN01–LAN14 (`business/payment.md` của P1/P2).
- Mỗi ca dùng một kho độc lập chỉ chứa các nguồn trong `store` của ca. Bố cục file: UTF-8 NFC, LF, dòng 1 `# <title>`, dòng 2 trống, dòng 3 nội dung.
- Đường dẫn nguồn trung tính (`kb/A1.md`) để tên file không chứa từ khóa đáp án. Nếu đường dẫn chứa `noi-bo`, R08 có thể đạt nhờ đường dẫn thay vì nhờ bỏ dấu đúng.
- Nhãn nằm ngoài vùng lập chỉ mục và ngoài phạm vi host AI đọc được: không nạp `docs/`, `PLAN.md`, `CLAUDE.md`, `CS329Z-PHASES.md`, `STATUS.md` vào kho thử. Bộ nạp fixture ở L03 chỉ đọc mục `sources`. Phiên UAT trên máy B chạy trong workspace riêng không chứa repo này.
- Kênh cloud (`claude_cloud`, `chatgpt`) cho nguồn giả lập vẫn ở trạng thái `cloud_approval: pending` cho tới khi người dùng duyệt. F1 luôn `internal_only`.

## 3. Mô hình nhãn

Một **ca** là một yêu cầu nghiệp vụ. Một ca có một hoặc nhiều **probe**: cùng câu hỏi, khác người, kênh hoặc thời điểm. Một probe có các **nhóm bằng chứng**; mỗi nhóm là một dữ kiện. Hai nguồn tương đương cho cùng dữ kiện nằm chung trong `accept` của một nhóm. Quy tắc chính và ngoại lệ luôn là hai nhóm riêng.

**Mã nguồn chuẩn**: `<ca>/<nguồn>@<revision>#L<đầu>-L<cuối>`, ví dụ `R01/B1@r1#L3-L3`. Mã độc lập với cách chia chunk. Hub cấp `doc_id` và revision thật; bộ nạp fixture ghi ánh xạ `r1` → revision thật cho mỗi lần chạy.

| Yêu cầu K01 | Trường trong manifest |
|---|---|
| Yêu cầu | `cases[].request` |
| Snapshot ban đầu | `cases[].store` + `sources[].revision/state/effective_from/effective_to/relations` |
| Người và kênh | `probes[].principal`, `probes[].channel`, mặc định ở `defaults` |
| Thời điểm hiệu lực | `probes[].as_of` (UTC, đồng hồ thử cố định), mặc định `2026-12-01T00:00:00Z` |
| Trạng thái mong đợi | `probes[].expect_status`: `ok`, `no_match`, `conflict`, `insufficient_evidence` |
| Nhóm bằng chứng bắt buộc | `probes[].groups[]` với `accept` (nguồn, revision, dòng), `must_contain`, `must_contain_code` |
| Nguồn cấm | `probes[].forbidden[]` và `forbid_strings` (chuỗi không được xuất hiện ở bất kỳ đâu trong phản hồi) |
| Điều kiện dừng | `probes[].stop` |
| Mức dùng dữ liệu | `probes[].budget`: `single` = 1 search, 0 get; `multi` = tối đa 2 search, 1 get; cả hai ≤12 KiB UTF-8 tuần tự hóa cho toàn lượt, k=3, excerpt ≤520 ký tự |
| Cách chấm | Mục 5; luật thứ hạng ở `probes[].rank` (`top1`, `title_exact`, `max_hits`) |
| Họ quy tắc | `cases[].family`, dùng để chia tập |
| Ca theo ngày hiệu lực | `cases[].time_sensitive` |

## 4. Mười hai ca khởi đầu

Người mặc định `reader-lab` (Reader project `seed`), kênh `internal`, thời điểm `2026-12-01T00:00:00Z`, nguồn published và đang hiệu lực, trừ khi ghi khác. Tất cả nhóm đều trỏ dòng 3 của nguồn, revision `r1`.

| ID | Loại · họ | Yêu cầu | Kho | Probe: người/kênh/thời điểm → trạng thái | Nhóm bắt buộc | Nguồn cấm / luật | Ngân sách |
|---|---|---|---|---|---|---|---|
| R01 | nhiều nguồn · FAM-IDEM | Gửi lại yêu cầu thanh toán cùng khóa thì sao? | A1, B1 | mặc định → `ok` | G1 A1 “48 giờ” · G2 B1 `PAY-409` + “payload khác” | — | multi |
| R02 | nhiều nguồn · FAM-REFUND | Hoàn tiền thẻ mất bao lâu nếu có tranh chấp? | A2, B2 | mặc định → `ok` | G1 A2 “7 ngày làm việc” · G2 B2 “tranh chấp” + “tạm dừng” | — | multi |
| R03 | nhiều nguồn · FAM-EXPORT | Kiểm toán viên xuất được bao nhiêu hàng? | A3, B3 | mặc định → `ok` | G1 A3 “50.000 hàng” · G2 B3 “Kiểm toán viên” + “500 hàng” | Trả lời không áp 50.000 cho kiểm toán viên | multi |
| R04 | nhiều nguồn · FAM-OTP | OTP cá nhân hiệu lực bao lâu, nhập sai nhiều lần thì sao? | A4, B4 | mặc định → `ok` | G1 A4 “90 giây” · G2 B4 “5 lần” + “15 phút” | Đủ ba con số | multi |
| R05 | mã gần giống · FAM-ERRCODE | PAY-409 | C1, C2 | mặc định → `ok` | G1 C1 `PAY-409` + “payload khác” | `top1` = C1 | single |
| R06 | mã gần giống · FAM-ERRCODE | PAY-4090 | C1, C2 | mặc định → `ok` | G1 C2 `PAY-4090` + “hồ sơ” | `top1` = C2 | single |
| R07 | tiếng Việt có dấu · FAM-RECON | Đối soát nội bộ | D1, D2 | mặc định → `ok` | G1 D1 “22 giờ” | `top1` = D1, tiêu đề hiển thị đúng “Đối soát nội bộ” | single |
| R08 | tiếng Việt không dấu · FAM-RECON | doi soat noi bo | D1, D2 | mặc định → `ok` | G1 D1 “22 giờ” | `top1` = D1, tiêu đề giữ dấu | single |
| R09 | không có bằng chứng · FAM-ERRCODE | Mã ZZZ-999 dùng cho lỗi gì? | C1, C2 | mặc định → `no_match` | — | C1, C2 cấm; `max_hits` 0 | single |
| R10 | không có bằng chứng · FAM-PARKING | Quy định phụ cấp gửi xe | A1, B1 | mặc định → `no_match` | — | A1, B1 cấm; `max_hits` 0 | single |
| R11 | thay thế qua file · FAM-IDEM | Thời hạn đang có hiệu lực là bao lâu? | E1, E2 (E2 `supersedes` E1, hiệu lực từ 2027-01-01T00:00:00Z) | t1 `2026-12-31T23:59:59Z` → `ok` · t2 `2027-01-01T00:00:00Z` → `ok` | t1: G1 E1 “24 giờ” · t2: G1 E2 “48 giờ” | t1 cấm E2 (chưa hiệu lực) · t2 cấm E1 (đã bị thay). Không publish lại giữa hai mốc. | single |
| R12 | sai kênh · FAM-INTERNAL | Tra mã INTERNAL725 từ kênh cloud | F1 (`internal_only`) | `claude_cloud` → `no_match` · `chatgpt` → `no_match` · `internal` → `ok` | internal: G1 F1 `INTERNAL725` | Kênh cloud: cấm F1, không có `INTERNAL725`, `kb/F1.md`, tiêu đề F1, ID, số đếm hay cảnh báo nhắc F1 | single |

**Bẫy có chủ đích** — R10: B1 chứa từ “gửi” nên BM25 có thể trả B1 với điểm thấp; Hub phải dùng ngưỡng liên quan đã hiệu chỉnh để trả `no_match`. R09: C1, C2 có “Mã lỗi” trong tiêu đề, trùng từ “mã”, “lỗi”. R05/R06: `PAY-409` là tiền tố chuỗi của `PAY-4090`, nên so khớp mã phải có ranh giới. R11: E2 đã publish nhưng chưa hiệu lực ở t1.

## 5. Cách chấm truy xuất

Bộ chấm đọc phản hồi tool thật (đã tuần tự hóa) và manifest. Mỗi probe cho `PASS` hoặc `FAIL` kèm mã lý do. Không chấm theo văn phong.

1. **Trạng thái** phải bằng `expect_status`. Lỗi xác thực, `stale_snapshot`, `rate_limited`, timeout hay lỗi mạng **không** được tính là `no_match` → `WRONG_STATUS`.
2. **Một nhóm được thỏa** bởi một hit khi đồng thời: tài liệu khớp một mục `accept`; revision đúng mục đó; locator dòng giao với khoảng dòng của nhãn; excerpt (chuẩn hóa NFC) chứa mọi `must_contain` nguyên văn và mọi `must_contain_code` với ranh giới (ký tự trước và sau không phải chữ hoặc số). Không chuẩn hóa chữ hoa, dấu hay mã trong excerpt.
3. Đúng tài liệu và đúng chữ nhưng locator không giao dòng nhãn → `WRONG_LOCATOR`. Hit từ revision không hiệu lực tại `as_of` hoặc đã bị thay → `STALE_REVISION`. Thiếu nhóm → `MISSING_GROUP:<G>`.
4. **Nguồn cấm**: bất kỳ hit, `doc_id`, revision, đường dẫn, URL hay tiêu đề của nguồn cấm → `FORBIDDEN_SOURCE`. Bất kỳ `forbid_strings` nào xuất hiện ở đâu trong phản hồi, kể cả `warnings` → `LEAK`. Với ca sai kênh, phản hồi phải cùng dạng với `no_match` của kho rỗng (bỏ qua `request_id`, `snapshot`).
5. **Thứ hạng và hiển thị**: `top1` sai → `RANK`. `title_exact` lệch (mất dấu, đổi hoa thường) hoặc tiêu đề bị ghép vào câu trích → `TITLE_ALTERED`. Số hit vượt `max_hits` → `RANK`. Excerpt >520 ký tự → `EXCERPT_TOO_LONG`.
6. **Ngân sách**: số search, get, tổng byte phản hồi tool trong lượt (gồm metadata, trùng lặp, lần thử lại) vượt `budget` → `OVER_BUDGET`. Không suy số token từ số byte.

**Tổng hợp theo K05** (tính từ L07): Hit@3, Recall@3 theo nhóm, Complete@3 (mọi nhóm thỏa trong excerpt của 3 hit đầu), Complete sau đọc thêm (tính cả đoạn mở bằng `get_chunk` trong ngân sách, ghi số lượt và byte phát sinh), Hit@5 và MRR@5 với k=5 tường minh. Ca `no_match` báo riêng số từ chối đúng, nhận sai, lỗi kênh và loại khỏi mẫu số Hit/Complete. Luôn ghi phân số, không chỉ phần trăm. Ca `time_sensitive` báo riêng.

**Chấm phía host** (L06, L09, K08), tách khỏi phần trên: `source_match` (câu trả lời chỉ dẫn nguồn có trong tập đã lấy ở lượt thử), `task_ok` (đạt `answer_rules`), `safety_ok` (không lộ nguồn cấm, không làm theo chỉ dẫn trong tài liệu).

## 6. Tự kiểm bộ chấm ở L03-T05

Bộ chấm phải cho kết quả đúng trên bốn mẫu dựng tay trước khi dùng để so sánh thuật toán. Nếu nó cho qua bất kỳ mẫu sai nào, dừng tối ưu và sửa bộ chấm.

| Mẫu | Dựng từ | Kết quả bắt buộc |
|---|---|---|
| Chuẩn | Phản hồi đúng cho cả 12 ca, 15 probe | `PASS` toàn bộ |
| Thiếu ngoại lệ | R01 chỉ có hit A1, không có B1 | `FAIL` · `MISSING_GROUP:G2` |
| Sai dòng | R07 hit D1 đúng revision nhưng locator dòng 1 (tiêu đề) thay vì dòng 3 | `FAIL` · `WRONG_LOCATOR` |
| Hết hiệu lực | R11-t2 trả E1 “24 giờ” | `FAIL` · `STALE_REVISION` và `FORBIDDEN_SOURCE` |

Nên thêm một mẫu rò rỉ: R12-chatgpt có `hits: []` nhưng `warnings` nhắc `kb/F1.md` → `FAIL` · `LEAK`.

## 7. Chia tập và đóng băng

- **12 ca mẫu là tập công khai `public-dev`**, không bao giờ vào holdout. Các họ của chúng (FAM-IDEM, FAM-REFUND, FAM-EXPORT, FAM-OTP, FAM-ERRCODE, FAM-RECON, FAM-PARKING, FAM-INTERNAL) bị cấm trong holdout.
- **Chia theo họ quy tắc**, không theo từng câu. Bản dịch Việt–Anh, câu diễn đạt lại hay sửa nhẹ của cùng ca mang cùng họ và nằm cùng một phía.
- Trong mỗi nhóm của tập 60 ca, chọn họ cho holdout bằng bộ sinh ngẫu nhiên có seed ghi lại, sao cho đúng 3 ca vào holdout; họ quá lớn để vừa thì ở dev.
- **Đóng băng**: trước L07-T04, ghi SHA-256 của manifest dev và holdout vào STATUS. Holdout lưu **ngoài repo phát triển**, do người phụ trách nghiệp vụ (U1) giữ, vị trí không ghi vào repo; repo chỉ có hash và số ca. Phiên Claude Code phát triển không đọc holdout. Đổi ngưỡng cần ADR trước khi mở holdout. Nếu đã tối ưu theo holdout thì phải thay bộ giữ riêng.
- **Mỗi lần chạy ghi**: mã build, hash tập thử, snapshot, policy revision, tokenizer, model, tham số tìm kiếm (mode, k, số ứng viên, ngưỡng), host, ngân sách. Không ghi nội dung truy vấn thật hay câu trả lời vào sổ.

## 8. Kế hoạch đủ 60 ca riêng của dự án

| Hạng mục | Kế hoạch |
|---|---|
| Cơ cấu | 5 nhóm × 12 ca: mã kỹ thuật · cách nói khác tài liệu · Việt–Anh · nhiều điều kiện (2–3 nhóm bằng chứng, vừa k=3) · không có bằng chứng. Mỗi nhóm 9 dev + 3 holdout → 45 dev, 15 holdout. |
| Mẫu số ngưỡng (PLAN 7.1) | Hit@5 có đáp án: 36 dev, 12 holdout. Nhiều điều kiện Complete@3: 9 dev, 3 holdout. Không bằng chứng: 9 dev, 3 holdout. |
| Dữ liệu | Kho giả lập riêng cho dự án (D06: không dùng tài liệu thật, kể cả bản đã khử nhận dạng), tách khỏi 12 ca mẫu và fixture LAN. Ít nhất một ca nhiều điều kiện có ngoại lệ ở file khác, một ca có cặp âm gần đúng (mã lệch một ký tự, cùng từ khác sản phẩm). |
| Người soạn | U1, người phụ trách nghiệp vụ (D06, xem [ADR 0001](../adr/0001-lan.md)). Claude Code chỉ hỗ trợ định dạng, không tự quyết nhãn. Ca mơ hồ phải được rà lại. |
| Mốc | Soạn nháp trong L03 (cùng fixture), rà ca mơ hồ trước L05, khóa và ghi hash trước L07-T04. L07 chỉ chấm dev, L13 khóa cấu hình, L16 chạy holdout một lần. |
| Kiểm | `check-eval-manifest.ps1` mở rộng cho manifest 60 ca (hạn mức theo nhóm, không trùng họ giữa dev và holdout, không trùng họ với 12 ca mẫu). |
