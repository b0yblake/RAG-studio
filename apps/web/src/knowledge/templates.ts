// The starting texts in `templates/`, compiled into the page. Who answers
// for a document, its source, dates and relations are not in the text: they
// are its profile, which the Hub checks and an admin approves.

import adr from '../../../../templates/adr.md?raw';
import api from '../../../../templates/api.md?raw';
import bug from '../../../../templates/bug.md?raw';
import business from '../../../../templates/business.md?raw';
import uat from '../../../../templates/uat.md?raw';

export type Kind = 'business' | 'api' | 'adr' | 'bug' | 'uat';

export interface Template {
  kind: Kind;
  label: string;
  text: string;
  /** Where such documents usually live. */
  example: string;
}

const lf = (text: string) => text.replace(/\r\n?/g, '\n');

export const TEMPLATES: readonly Template[] = [
  { kind: 'business', label: 'Quy định nghiệp vụ', text: lf(business), example: 'business/luu-ket-qua.md' },
  { kind: 'api', label: 'API', text: lf(api), example: 'api/tao-giao-dich.md' },
  { kind: 'adr', label: 'Quyết định kỹ thuật (ADR)', text: lf(adr), example: 'adr/0001-ten-quyet-dinh.md' },
  { kind: 'bug', label: 'Lỗi', text: lf(bug), example: 'bug/tra-sai-thoi-han.md' },
  { kind: 'uat', label: 'UAT', text: lf(uat), example: 'uat/hoan-tien.md' },
];

export const KIND_LABELS: Readonly<Record<string, string>> = Object.fromEntries(
  TEMPLATES.map((template) => [template.kind, template.label]),
);
