# ADR 0003 · MCP qua HTTPS và OAuth

| Trường | Giá trị |
|---|---|
| Trạng thái | **Đã duyệt** bởi người dùng 2026-12-26T08:34+07:00 ([STATUS D28](../implementation/STATUS.md#blockers)). Soạn bởi Claude Code (S005, L09). Muốn đổi quyết định thì viết ADR mới. |
| Ngày | 2026-12-26 (S005) |
| Nguồn | [PLAN.md L09](../../PLAN.md#l09), 4.1–4.3, 4.5, [K03](../../PLAN.md#k03), [K04](../../PLAN.md#k04), [K06](../../PLAN.md#k06), [K07](../../PLAN.md#k07), [CS329Z L09](../../CS329Z-PHASES.md#l09) · [MCP Authorization 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization) · [Secure MCP Tunnel](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels) · [Apps SDK, xác thực](https://developers.openai.com/apps-sdk/build/auth) · RFC 6750, 8414, 8707, 9068, 9728 |
| Liên quan | [ADR 0001](0001-lan.md) mục 4 (kênh, `internal_only`) · [ADR 0002](0002-access.md) (tài khoản, quyền) · [ADR 0007](0007-device-pairing-and-ai-read.md) (binding) · [ADR 0008](0008-claude-code-mcp-stdio.md) (ba tool, stdio) · [ADR 0011](0011-index-runs-and-read-budget.md) (hạn mức) · [UAT ChatGPT](../uat/chatgpt.md) · [STATUS L09](../implementation/STATUS.md#tasks-l09) |

## Bối cảnh

ChatGPT Web không chạy được bridge trên máy B. Nó chỉ gọi MCP qua HTTP và đăng nhập bằng OAuth. PLAN 4.5 chọn đường ChatGPT → tunnel → MCP HTTP của H, danh tính lấy từ OAuth theo từng người. Hub cần một đường MCP thứ hai có cùng ba tool, cùng quyền và cùng revision như stdio, mà không mở Hub ra Internet và không tự làm máy chủ đăng nhập.

CS329Z L09 nhắc rằng một hợp đồng công cụ có thể dùng qua nhiều client, nhưng kết quả còn phụ thuộc host. Vì vậy ADR này chỉ quyết định phần Hub. Một bài thử HTTP đạt trong lab không cho phép kết luận ChatGPT dùng được.

## Quyết định

### 1. Một máy chủ tool, hai transport

- `crates/mcp-tools/src/server.rs` định nghĩa ba tool, mô tả, schema, deadline 40 giây, hủy và lỗi có kiểu. `rag-mcp` (stdio) và Hub (HTTPS) dùng chung, mỗi bên chỉ cung cấp cách đọc Hub.
- Qua HTTPS, mỗi lượt gọi tool đi lại đúng ba route REST chỉ đọc trong tiến trình Hub. Quyền, hạn mức, kiểm toán, đếm byte và lọc kênh vì thế là cùng một đoạn mã với bridge.
- `crates/mcp-http` giữ phần giao thức: transport, metadata, khóa của IdP, kiểm token. Tài khoản, project và kênh vẫn ở Hub.

### 2. Transport không giữ phiên

- `POST /mcp/projects/{project_id}`, trả một JSON cho mỗi yêu cầu. GET và DELETE trả 405. Không phát `Mcp-Session-Id`; có gửi lên thì bỏ qua, nên session ID không bao giờ là chứng thực. Bản đặc tả 2026-07-28 cũng đã bỏ phiên.
- Mỗi yêu cầu tự mang access token và được kiểm lại từ đầu. Đóng kết nối là hủy lượt gọi.
- **Điểm lệch:** PLAN ghi “giới hạn phiên”. Không có phiên để đếm, nên thay bằng tối đa 8 yêu cầu đang chạy và 600 message mỗi phút cho mỗi quyền đã cấp. Lượt đọc vẫn tính vào hạn mức 120 mỗi phút như một thiết bị. Thân yêu cầu tối đa 64 KiB.
- `Host` phải là tên của Hub. Có `Origin` thì phải là origin của Hub, nếu không trả 403. Không có header CORS.

### 3. Hub là resource server, không phải máy chủ đăng nhập

- Cấu hình bằng ba tùy chọn của profile `lan`, phải có đủ cả ba: `--oauth-issuer` (đúng nguyên văn issuer), `--oauth-ca` (CA để tin chứng thư của IdP), `--oauth-client KÊNH=CLIENT_ID` (`chatgpt` hoặc `claude_cloud`, lặp lại được). Thiếu một thứ thì Hub không khởi động. Không cấu hình thì route trả `501 mcp_off`.
- Mỗi project là một resource riêng. Audience phải bằng đúng địa chỉ `https://<hub>/mcp/projects/<id>`. Token của project này không dùng được ở project khác.
- Metadata RFC 9728 công khai ở `/.well-known/oauth-protected-resource/mcp/projects/<id>`, giống nhau với mọi ID đúng dạng để không lộ project nào tồn tại. 401 và 403 kèm `WWW-Authenticate` trỏ tới đó.
- Token hợp lệ khi: chữ ký bằng khóa công khai của IdP (RS256, PS256, ES256, ES384, EdDSA; không nhận `none` hay khóa chung), đúng `iss` và `aud`, còn hạn, có `sub`, có một `client_id` (hoặc `azp`), có scope `rag:read`. Lệch đồng hồ cho phép 60 giây.
- Token chỉ dùng được tối đa một giờ kể từ `iat`, dù IdP cho sống lâu hơn. Đây là giới hạn trên cho khoảng thời gian token còn chạy sau khi người dùng đăng xuất ở IdP.
- Token dừng ở bước kiểm. Hub gỡ nó khỏi yêu cầu trước khi gọi tool, không ghi log, không lưu, không gửi tiếp tới đâu.

### 4. IdP lỗi thì từ chối

- Hub đọc metadata và khóa qua HTTPS, chỉ tin CA đã chỉ định. Issuer trong metadata khác cấu hình thì bỏ.
- Khóa được coi là mới trong 10 phút, dùng được tối đa 60 phút khi IdP không trả lời. Quá hạn hoặc chưa đọc được lần nào thì trả `503 identity_provider_unavailable` kèm `Retry-After`. Không có nhánh nào cho phép ẩn danh.
- Hai lần hỏi IdP cách nhau ít nhất 30 giây, nên token mang tên khóa lạ không khiến Hub dội yêu cầu vào IdP.

### 5. Ba điều kiện trong Hub ở mỗi yêu cầu

Token đúng vẫn chưa đủ. Mỗi yêu cầu phải có đủ:

1. **Liên kết danh tính.** Người vận hành Hub gắn `(issuer, sub)` với một tài khoản. Không đoán theo email hay tên. Đổi hoặc gỡ liên kết thì mọi quyền OAuth người đó đã cấp bị thu hồi.
2. **Người dùng cho phép.** Từng người cho từng client đọc từng project trên trang **Kết nối AI**. Quyền này là một `binding` có `oauth_client`, hạn 30 ngày, nằm chung danh sách với thiết bị và thu hồi cùng một chỗ. Refresh token ở IdP không vượt qua được việc thu hồi.
3. **Quyền hiện tại.** Tài khoản còn hoạt động, còn là thành viên, project mở kênh của client, tài liệu được chia sẻ cho kênh đó. Kiểm lại trước khi tìm và trước khi trả.

Kênh do cấu hình client quyết định, không lấy từ token hay tham số. Client OAuth không bao giờ ở kênh `internal`, vì nội dung nó đọc rời LAN.

### 6. Không trộn chứng thực

| Gửi tới | Cookie Web | Token thiết bị | Access token của IdP |
|---|---|---|---|
| `/mcp/projects/{id}` | 401 | 401 | Nhận |
| REST chỉ đọc | Nhận | Nhận | 401 |
| REST quản trị, soạn thảo | Nhận theo quyền | 401 | 401 |

Token kèm cookie, hoặc hai header `Authorization`, trả `400 ambiguous_credentials`. Token trong URL không được đọc.

### 7. API đi kèm

| Đường dẫn | Ai dùng | Việc |
|---|---|---|
| `POST /mcp/projects/{id}` | Client MCP, access token | Ba tool |
| `GET /.well-known/oauth-protected-resource/mcp/projects/{id}` | Công khai | Metadata của resource |
| `GET`, `POST /api/v1/projects/{id}/mcp-clients` | Người dùng Web, thành viên project | Xem client đã đăng ký và quyền đã cấp; cho phép hoặc gia hạn một client |
| `GET`, `PUT /api/v1/users/{id}/identity` | Người vận hành Hub | Xem, đặt hoặc gỡ liên kết danh tính. Chưa có màn hình, như phần quản lý tài khoản |
| `GET /api/v1/bindings`, `POST /api/v1/bindings/{id}/revoke` | Người đã cấp | Liệt kê và thu hồi, chung với thiết bị |

Trang **Kết nối AI** chỉ nói điều Hub biết: đã cho phép hay chưa, và lần gần nhất nhận yêu cầu. Trang không ghi “đã kết nối”, vì Hub không biết AI có trả lời đúng nguồn hay không.

## Phương án đã xem xét

| Phương án | Vì sao không chọn |
|---|---|
| Hub tự làm máy chủ OAuth | PLAN yêu cầu IdP có bảo trì. Tự viết thêm trang đồng ý, đăng ký client, xoay khóa là phần dễ sai nhất và phải bảo trì lâu dài. |
| Dùng token thiết bị của L05 cho HTTP | ChatGPT không ghép thiết bị được. Một token tĩnh dán vào cấu hình không xác định được người dùng thật. |
| Chứng thực của tunnel thay cho người dùng | PLAN 4.5 cấm. Tunnel chỉ chứng minh đường truyền, mọi người dùng sẽ là một. |
| Liên kết tài khoản theo email | Email ở IdP có thể đổi hoặc được cấp lại. `sub` là định danh ổn định. |
| Một audience cho cả Hub | Một token sẽ mở mọi project của người đó, trái với “một kết nối, một project”. |
| Introspection cho mọi yêu cầu | Thu hồi ở IdP có hiệu lực ngay, nhưng mỗi lượt gọi phụ thuộc IdP và IdP phải hỗ trợ. Giới hạn một giờ cùng thu hồi trong Hub đủ cho pilot. |

## Đã kiểm trong lab

- `apps/hub/tests/mcp_http.rs`, `mcp_oauth.rs`: IdP viết riêng cho test, client SDK `rmcp`, có cả `initialize` và `server/discover`.
- `scripts/smoke-http-mcp.ps1 -Profile lab`: `rag-hub.exe` thật, IdP là thư viện `oidc-provider` đang được bảo trì, client là MCP SDK TypeScript chính thức. Hai transport trả lời giống nhau từng byte ở v1 và v2.
- `apps/mcp/tests/two_transports.rs`: cùng một người qua `rag-mcp.exe` và qua HTTPS, cùng bộ ca K03, K04, K06, K07, so cả câu trả lời lẫn mã lỗi.
- Cố ý phá 19 chỗ trong phần kiểm token, liên kết, quyền và giới hạn: test bắt được cả 19.

## Giới hạn và việc còn lại

- **ChatGPT, tunnel, Claude trên cloud, IdP của tổ chức: `NOT_RUN`.** Điều kiện và các bước ở [UAT ChatGPT](../uat/chatgpt.md).
- Tunnel của OpenAI chỉ mang đường MCP. Máy chủ đăng nhập phải tự truy cập được từ trình duyệt người dùng và từ phía ChatGPT. IdP chỉ có trong LAN sẽ không dùng được cho ChatGPT.
- IdP phải đưa tham số `resource` vào `aud` (RFC 8707) và phát access token dạng JWT. IdP không làm được thì cần cấu hình audience riêng ở phía IdP. Hub chưa có tùy chọn nới điều kiện này.
- Hub gọi thẳng tới IdP, chưa hỗ trợ proxy.
- Đăng xuất ở IdP không dừng ngay access token đang có. Muốn dừng ngay thì thu hồi trên trang Kết nối AI.
- Chưa hỗ trợ back-channel logout, introspection, DPoP và mTLS.
