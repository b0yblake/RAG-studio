// What the window says about a failure, and how it names a project.

import type { Binding, Problem } from './client.ts';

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
  // This machine.
  settings_damaged: 'File cài đặt của ứng dụng bị hỏng nên không được ghi đè. Xem chi tiết để tìm file.',
};

/** Codes whose technical message helps the person who supports this one. */
const WITH_DETAIL = new Set(['local', 'settings_damaged', 'mcp_check_failed', 'bad_ca_file', 'browser_failed']);

export function problemText({ code, message }: Problem): string {
  // Written by the window itself, already in the person's words.
  if (code === 'other_hub') return message;
  const known = PROBLEMS[code];
  if (known === undefined) return `Không thực hiện được (${code}). ${message}`.trim();
  return WITH_DETAIL.has(code) && message !== '' ? `${known} (${message})` : known;
}

/** Two projects may have the same name; the start of the id tells them apart. */
export function projectText(binding: Pick<Binding, 'project_id' | 'project_name'>): string {
  return `${binding.project_name ?? 'Project'} · ${binding.project_id.slice(0, 8)}`;
}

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
