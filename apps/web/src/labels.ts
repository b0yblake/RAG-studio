// Wording shared by the pages.

import type { ProjectRole } from './session.ts';

export const ROLE_LABELS: Readonly<Record<ProjectRole, string>> = {
  project_admin: 'Quản trị project',
  editor: 'Biên tập',
  reader: 'Đọc',
};

/** The Hub's UTC time, to the minute. */
export function when(iso: string | null): string {
  return iso === null ? '—' : `${iso.replace('T', ' ').slice(0, 16)} UTC`;
}
