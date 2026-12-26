// What the window says about a failure, and how it names a project.

import type { FileState, Problem, Side, Source } from './client.ts';

const PROBLEMS: Readonly<Record<string, string>> = {
  // Reaching the Hub.
  hub_unreachable: 'Không kết nối được Hub. Kiểm tra mạng LAN và địa chỉ.',
  connection_lost: 'Kết nối tới Hub bị ngắt giữa chừng. Hãy thử lại.',
  hub_unavailable: 'Hub đang tạm ngừng phục vụ. Hãy thử lại sau.',
  tls_failed:
    'Máy này không tin chứng chỉ của Hub. Hãy chọn đúng file CA do quản trị viên cung cấp. Ứng dụng không bỏ qua bước kiểm tra này.',
  bad_reply: 'Địa chỉ này trả về nội dung không đọc được.',
  not_a_hub: 'Địa chỉ này có phản hồi nhưng không phải Hub RAG Studio.',
  bad_hub_address: 'Địa chỉ Hub phải có dạng https://tên-máy hoặc https://tên-máy:cổng.',
  bad_ca_file: 'File CA không dùng được. Hãy chọn file .pem chỉ chứa chứng chỉ CA.',
  hub_not_trusted: 'Hub này chưa có trong danh sách tin cậy của máy. Thêm Hub ở mục Cài đặt.',
  hub_in_use: 'Máy này còn kết nối tới Hub đó. Hãy thu hồi các kết nối trước.',
  browser_failed: 'Không mở được trình duyệt.',
  // Pairing.
  bad_code: 'Hãy nhập mã ghép hiện trên trang Web.',
  bad_project_id: 'Mã project không đúng dạng. Hãy chép mã hiện trên trang Web.',
  bad_device_name: 'Hãy đặt tên cho thiết bị này.',
  pairing_in_progress: 'Đang có một lần ghép chờ xác nhận. Hãy hủy lần đó trước.',
  channel_mismatch: 'Mã này dành cho kênh khác. Hãy tạo mã mới trên kênh Claude cloud. Máy chưa nhận quyền nào.',
  pairing_timeout: 'Chưa ai xác nhận thiết bị trên trang Web. Hãy tạo mã mới.',
  invalid_code: 'Hub không nhận mã này. Mã có thể sai, đã dùng hoặc đã hết hạn.',
  project_mismatch: 'Mã này dành cho một project khác. Hãy tạo mã mới đúng project.',
  pairing_closed: 'Lần ghép đã hết hạn hoặc bị hủy trên trang Web. Hãy tạo mã mới.',
  rate_limited: 'Đã thử quá nhiều lần. Hãy đợi ít phút.',
  // Folders and Claude Code.
  folder_missing: 'Không mở được thư mục này. Kiểm tra lại đường dẫn.',
  folder_not_approved: 'Thư mục này không thuộc kết nối đó.',
  folder_connected: 'Thư mục này đã được kết nối dưới tên khác.',
  folder_already_routed: 'Thư mục này đã nối tới cùng project qua một kết nối khác. Hãy ngắt kết nối cũ trước.',
  name_taken: 'Claude Code đã có một server cùng tên trong thư mục này. Không có gì bị thay đổi; hãy đặt tên khác.',
  bad_name: 'Tên chỉ gồm chữ không dấu, số, "-" và "_".',
  channel_not_claude: 'Kết nối này không thuộc kênh Claude cloud nên không dùng cho Claude Code được.',
  mcp_exe_missing: 'Thiếu rag-mcp.exe cạnh ứng dụng. Hãy cài lại RAG Studio.',
  mcp_check_failed: 'rag-mcp.exe chạy nhưng kiểm tra không đạt.',
  mcp_check_timeout: 'rag-mcp.exe không trả lời kịp.',
  wrong_project: 'Kết nối trả lời cho một project khác. Hãy thu hồi và ghép lại.',
  // Credential.
  pair_again: 'Kết nối này không còn trên máy. Hãy ghép lại.',
  credential_revoked: 'Quyền của kết nối đã bị thu hồi. Hãy ghép lại nếu vẫn cần.',
  credential_expired: 'Quyền của kết nối đã hết hạn. Hãy ghép lại.',
  invalid_credential: 'Hub không nhận quyền của kết nối này. Hãy ghép lại.',
  channel_not_enabled: 'Project đã đóng kênh Claude cloud. Hãy hỏi quản trị project.',
  not_found: 'Không tìm thấy project, hoặc bạn không còn quyền.',
  // Folders that send drafts.
  purpose_mismatch:
    'Mã này được tạo cho việc khác. Trên trang Web, hãy chọn đúng "Gửi nháp từ thư mục" hoặc "Cho AI đọc" rồi tạo mã mới.',
  folder_too_broad: 'Hãy chọn thư mục của một dự án, không chọn cả ổ đĩa hay cả thư mục người dùng.',
  no_docs_folder: 'Thư mục này không có docs/rag. Nguồn tài liệu chỉ đọc file Markdown trong docs/rag.',
  bad_prefix: 'Hub không đặt tên tài liệu dưới thư mục này được. Hãy đổi nơi đặt trên Hub.',
  folder_moved: 'Thư mục đã đổi chỗ hoặc bị thay bằng liên kết. Không gửi gì.',
  folder_too_large: 'Thư mục có quá nhiều file. Hãy chọn thư mục nhỏ hơn.',
  too_many_files: 'Có hơn 2.000 file gửi được. Hãy chọn thư mục nhỏ hơn.',
  ignore_unreadable: 'Không đọc được .gitignore nên không biết phải loại file nào. Không gửi gì.',
  git_busy: 'Git đang làm việc trong thư mục này. Hãy thử lại sau vài giây.',
  git_unreadable: 'Không đọc được nhánh Git đang mở. Không gửi gì.',
  detached_head: 'Thư mục không ở trên nhánh Git nào. Hãy mở một nhánh rồi thử lại.',
  other_branch: 'Nhánh Git đã đổi sau khi xem trước. Hãy xem trước lại.',
  repository_changed: 'Kho Git của thư mục đã thay đổi. Không gửi gì.',
  instructions_unread: 'Hãy đọc hướng dẫn trong kho và xác nhận trước khi gửi.',
  nothing_chosen: 'Hãy chọn ít nhất một file.',
  file_not_offered: 'Có file vừa thay đổi và không còn gửi được. Hãy xem trước lại.',
  already_a_source: 'Thư mục này đã được gửi tới project đó.',
  no_such_source: 'Thư mục này không còn trong danh sách.',
  no_conflict: 'File này không còn cần quyết định.',
  already_running: 'Một cửa sổ RAG Studio khác của tài khoản này đang gửi file.',
  state_damaged: 'File ghi nhớ các nguồn bị hỏng nên không được ghi đè. Không gửi gì. Xem chi tiết để tìm file.',
  state_not_saved: 'Không ghi được trạng thái lên máy này. Không gửi gì. Kiểm tra dung lượng ổ đĩa.',
  role_required: 'Bạn không còn quyền biên tập ở project này.',
  no_codegraph: 'Kho có chỉ mục CodeGraph nhưng máy này chưa cài lệnh codegraph.',
  no_codegraph_index: 'Kho không có chỉ mục CodeGraph. Ứng dụng không tự tạo chỉ mục.',
  codegraph_failed: 'CodeGraph không trả lời được. Bạn vẫn chọn file bằng tay như bình thường.',
  // This machine.
  settings_damaged: 'File cài đặt của ứng dụng bị hỏng nên không được ghi đè. Xem chi tiết để tìm file.',
};

/** Codes whose technical message helps the person who supports this one. */
const WITH_DETAIL = new Set(['local', 'settings_damaged', 'state_damaged', 'state_not_saved', 'mcp_check_failed', 'bad_ca_file', 'browser_failed']);

export function problemText({ code, message }: Problem): string {
  // Written by the window itself, already in the person's words.
  if (code === 'other_hub') return message;
  const known = PROBLEMS[code];
  if (known === undefined) return `Không thực hiện được (${code}). ${message}`.trim();
  return WITH_DETAIL.has(code) && message !== '' ? `${known} (${message})` : known;
}

/** Two projects may have the same name; the start of the id tells them apart. */
export function projectText(binding: { project_id: string; project_name: string | null }): string {
  return `${binding.project_name ?? 'Project'} · ${binding.project_id.slice(0, 8)}`;
}

/** Why a file or a folder is never sent. */
export const LEFT_OUT: Readonly<Record<string, string>> = {
  link: 'Liên kết tới nơi khác',
  hard_link: 'File có nhiều tên',
  environment: 'File môi trường (.env)',
  key_file: 'File khóa hoặc chứng chỉ',
  secret: 'Có nội dung giống khóa hoặc token',
  hidden: 'File hoặc thư mục ẩn',
  ignored: 'Bị .gitignore loại',
  dependencies: 'Thư viện phụ thuộc',
  generated: 'File sinh tự động',
  other_repository: 'Kho Git khác nằm bên trong',
  agent_instructions: 'Hướng dẫn cho AI',
  too_large: 'Lớn hơn 512 KB',
  empty: 'Trống',
  not_text: 'Không phải văn bản UTF-8',
  unsafe_name: 'Tên Hub không nhận',
  other_type: 'Không phải loại file được gửi',
  unreadable: 'Không đọc được',
};

export const FILE_STATES: Readonly<Record<FileState, string>> = {
  waiting: 'Chờ gửi',
  drafted: 'Đã gửi nháp, chờ công bố',
  publishing: 'Đang công bố',
  published: 'Đã công bố',
  hub_newer: 'Hub có bản mới hơn',
  draft_dropped: 'Nháp không còn trên Hub',
  kept_hub: 'Giữ bản trên Hub',
  conflict: 'Cần bạn quyết định',
  refused: 'Hub không nhận',
  missing: 'Không còn trong thư mục',
  left_out: 'Đang bị loại',
};

/** What a person can do or should know, for the states that need it. */
const WHY: Readonly<Record<string, string>> = {
  base_changed: 'Có người đã công bố bản khác sau lần gửi cuối của bạn.',
  draft_changed: 'Nháp trên Hub đã được sửa trên Web hoặc từ máy khác.',
  draft_exists: 'Hub đang có một nháp khác của bạn cho tài liệu này.',
  other_text: 'Hub đã có tài liệu ở đường dẫn này với nội dung khác.',
  someone_elses_draft: 'Người khác đang soạn tài liệu này và chưa công bố.',
  document_withdrawn: 'Tài liệu đã bị thu hồi trên Hub nên không nhận bản mới.',
  document_gone: 'Hub không còn tài liệu này.',
  not_yours: 'Bạn không có quyền sửa tài liệu này trên Hub.',
};

export function whyText(why: string): string {
  return WHY[why] ?? LEFT_OUT[why] ?? problemText({ code: why, message: '' });
}

export const SIDES: Readonly<Record<Side, string>> = {
  absent: 'Chưa có',
  same: 'Giống bản trên máy',
  other: 'Khác bản trên máy',
};

/** What is going on with one folder, and whether anything needs doing. */
export function phaseText(source: Source): { text: string; bad: boolean } {
  switch (source.phase) {
    case 'starting':
    case 'checking':
      return { text: 'Đang so với Hub…', bad: false };
    case 'sending':
      return { text: `Đang gửi nháp ${String(source.done + 1)}/${String(source.total)}…`, bad: false };
    case 'watching':
      return { text: 'Đang theo dõi thay đổi.', bad: false };
    case 'paused':
      return { text: 'Đã tạm dừng. Không gửi gì cho tới khi bạn cho chạy tiếp.', bad: false };
    case 'stopped':
      return { text: 'Đã gỡ kết nối. Không gửi gì nữa.', bad: false };
    case 'held':
      return { text: HELD[source.reason]?.(source) ?? problemText({ code: source.reason, message: '' }), bad: true };
    case 'away':
      return {
        text: `${problemText({ code: source.code, message: '' })} Thay đổi được giữ trên máy và gửi khi có lại kết nối.`,
        bad: true,
      };
    case 'unpaired':
      return { text: `${problemText({ code: source.code, message: '' })} Không gửi gì nữa.`, bad: true };
    case 'denied':
      return { text: `Hub không cho gửi. ${problemText({ code: source.code, message: '' })}`, bad: true };
    case 'broken':
      return { text: problemText({ code: source.code, message: '' }), bad: true };
  }
}

const HELD: Readonly<Record<string, (source: Source) => string>> = {
  other_branch: (source) =>
    `Thư mục đang ở nhánh Git khác. Nguồn này chỉ gửi từ nhánh ${source.branch ?? ''}, nên đang dừng.`,
  detached_head: (source) =>
    `Thư mục không ở trên nhánh Git nào. Nguồn này chỉ gửi từ nhánh ${source.branch ?? ''}, nên đang dừng.`,
  git_busy: () => 'Git đang làm việc trong thư mục. Sẽ tự kiểm tra lại.',
  folder_missing: () => 'Không mở được thư mục. Không gửi gì và không đổi gì trên Hub.',
};

/** What `rag-bridge pair …` on the Web's pairing page says. */
export function readPairCommand(text: string): { hub?: string; project?: string; device?: string } {
  const value = (flag: string) => new RegExp(`--${flag}\\s+(?:"([^"]*)"|(\\S+))`).exec(text);
  const found: { hub?: string; project?: string; device?: string } = {};
  const hub = value('hub');
  const project = value('project');
  const device = value('device-name');
  if (hub !== null) found.hub = hub[1] ?? hub[2] ?? '';
  if (project !== null) found.project = project[1] ?? project[2] ?? '';
  if (device !== null) found.device = device[1] ?? device[2] ?? '';
  return found;
}
