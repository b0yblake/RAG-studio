// What the Hub's codes mean to the person reading the page (L12).

import { NETWORK } from '../api.ts';
import type { RowProfile, Standing } from '../libraryApi.ts';
import { bothClocks } from './times.ts';

export const KNOWLEDGE_ERRORS: Readonly<Record<string, string>> = {
  [NETWORK]: 'Mất kết nối tới Hub. Phần đang điền vẫn còn; hãy thử lại khi có kết nối.',
  storage_full: 'Máy chủ Hub đã hết chỗ trống nên chưa lưu được. Phần đang điền vẫn còn; hãy báo người phụ trách Hub.',
  unavailable: 'Hub đang gặp sự cố với kho nên chưa làm được. Phần đang điền vẫn còn; hãy thử lại sau ít phút hoặc báo người phụ trách Hub.',
  approval_pending: 'Có đề xuất hồ sơ đang chờ duyệt. Công bố được sau khi quản trị project duyệt hoặc từ chối.',
  approval_required: 'Tài liệu loại này cần hồ sơ được duyệt trước khi công bố. Mở mục “Hồ sơ” để đề xuất.',
  invalid_rule_key: 'Mã hoặc phạm vi không hợp lệ. Mã gồm 2–40 chữ cái không dấu, số, dấu chấm, gạch ngang; phạm vi không được trống.',
  invalid_code: 'Mã gồm 2–40 chữ cái không dấu, số, dấu chấm, gạch ngang hoặc gạch dưới.',
  invalid_scope: 'Hãy ghi phạm vi áp dụng.',
  invalid_text: 'Nguồn hoặc danh sách test quá dài hoặc có ký tự điều khiển.',
  source_required: 'Hãy ghi nguồn của tri thức này, ví dụ mã yêu cầu hoặc biên bản.',
  tests_required: 'Tài liệu lỗi phải ghi tên test liên quan.',
  checked_required: 'Tài liệu lỗi phải nêu ít nhất một nguồn đã đối chiếu.',
  checked_itself: 'Tài liệu không thể đối chiếu với chính nó.',
  checked_not_published: 'Nguồn đối chiếu phải là tài liệu đã công bố.',
  checked_source_changed: 'Nguồn đối chiếu đã có bản mới sau khi đề xuất. Hãy đối chiếu lại rồi đề xuất lại.',
  invalid_effective_time: 'Thời điểm hiệu lực không hợp lệ.',
  invalid_effective_range: 'Ngày hết hạn phải sau ngày bắt đầu hiệu lực.',
  owner_not_member: 'Người phụ trách không còn là thành viên của project.',
  owner_needs_admin: 'Chỉ quản trị project mới giao tài liệu cho người khác phụ trách.',
  rule_conflict: 'Mã này đã có một tài liệu khác hiệu lực trong cùng thời gian và phạm vi. Chọn tài liệu đó ở “Thay cho”, hoặc sửa mã, phạm vi hay thời gian.',
  rule_key_spelling: 'Mã hoặc phạm vi này đã dùng với cách viết khác (hoa, thường hoặc dấu). Hãy viết giống hệt tài liệu đã có.',
  rule_exists: 'Tài liệu này đã gắn với một mã khác.',
  rule_several: 'Tài liệu này có nhiều quy định từ trước. Hãy tách thành các file riêng.',
  rule_cycle: 'Các tài liệu thay thế hoặc ngoại lệ tạo thành vòng.',
  rule_ambiguous: 'Quan hệ thay thế không rõ: tài liệu đó đã có bản thay, hoặc tài liệu này đang bị thay nên không đổi được mã hay phạm vi.',
  rule_target_not_found: 'Một tài liệu đã chọn không còn hiển thị với bạn.',
  rule_dependency_unapproved: 'Ngoại lệ bắt buộc phải là tài liệu đã công bố.',
  replaced_has_other_code: 'Tài liệu được thay phải có hồ sơ đã duyệt với cùng mã và cùng phạm vi.',
  no_proposal: 'Không còn đề xuất nào đang chờ.',
  reason_required: 'Hãy ghi lý do.',
  etag_mismatch: 'Hồ sơ hoặc tài liệu đã được người khác đổi trong lúc bạn xem. Hãy xem lại bản mới rồi làm lại.',
  already_head: 'Đây đang là bản công bố.',
  draft_exists: 'Bạn đang có một nháp khác của tài liệu này.',
  publish_in_progress: 'Đang có một lượt công bố của tài liệu này. Hãy chờ rồi thử lại.',
  document_withdrawn: 'Tài liệu đã bị thu hồi.',
  channel_not_enabled: 'Project chưa mở kênh này.',
  role_required: 'Vai trò của bạn không cho phép việc này.',
  forbidden: 'Vai trò của bạn không cho phép việc này.',
  not_found: 'Tài liệu không còn hiển thị với bạn.',
};

export const knowledgeError = (code: string) => KNOWLEDGE_ERRORS[code] ?? `Hub từ chối yêu cầu (${code}).`;

export const PROFILE_STATES: Readonly<Record<string, string>> = {
  proposed: 'Chờ duyệt',
  approved: 'Đã duyệt',
  replaced: 'Đã thay bằng hồ sơ mới hơn',
  rejected: 'Bị từ chối',
  cancelled: 'Đã rút lại',
};

/** How a published document stands, in words. */
export function standingText(standing: Standing, from: string, to: string | null): string {
  switch (standing) {
    case 'in_effect':
      return to === null ? 'Còn hiệu lực' : `Còn hiệu lực tới ${bothClocks(to)}`;
    case 'scheduled':
      return `Có hiệu lực từ ${bothClocks(from)}`;
    case 'expired':
      return 'Đã hết hiệu lực';
    case 'replaced':
      return 'Đã được thay';
    case 'withheld':
      return 'Tạm ẩn khỏi tìm kiếm';
  }
}

/** The line under the state of a row; `null` when there is nothing to say. */
export function effectText(profile: RowProfile): string | null {
  const said = profile.standing === null ? null : standingText(profile.standing, profile.effective_from, profile.effective_to);
  const waits = profile.pending ? 'Hồ sơ chờ duyệt' : null;
  return said !== null && waits !== null ? `${said} · ${waits}` : (said ?? waits);
}
