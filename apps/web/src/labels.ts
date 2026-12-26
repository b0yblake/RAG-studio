// Wording shared by the pages.

export { CHANNEL_LABELS, when } from '@rag-studio/ui';

import type { Origin } from './libraryApi.ts';
import type { ProjectRole } from './session.ts';

export const ROLE_LABELS: Readonly<Record<ProjectRole, string>> = {
  project_admin: 'Quản trị project',
  editor: 'Biên tập',
  reader: 'Đọc',
};

/** Where a text came from, when that was not this page. */
export function originText({ source, git, restored_from: restored }: Origin): string | null {
  if (restored !== null) return `khôi phục từ revision ${restored.slice(0, 8)}`;
  if (source === 'rollback') return 'khôi phục từ một bản trước';
  if (source !== 'sync') return null;
  if (git === null) return 'gửi từ thư mục';
  const edited = git.modified === true ? ', có sửa chưa commit' : '';
  return `gửi từ thư mục, commit ${git.commit.slice(0, 8)}${edited}`;
}
