// Wording shared by the pages.

export { CHANNEL_LABELS, when } from '@rag-studio/ui';

import type { ProjectRole } from './session.ts';

export const ROLE_LABELS: Readonly<Record<ProjectRole, string>> = {
  project_admin: 'Quản trị project',
  editor: 'Biên tập',
  reader: 'Đọc',
};
