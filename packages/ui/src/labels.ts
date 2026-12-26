// Wording both apps use.

/** The Hub's UTC time, to the minute. */
export function when(iso: string | null): string {
  return iso === null ? '—' : `${iso.replace('T', ' ').slice(0, 16)} UTC`;
}

export const CHANNEL_LABELS: Readonly<Record<string, string>> = {
  internal: 'Nội bộ (AI chạy trên máy trong LAN)',
  claude_cloud: 'Claude cloud',
  chatgpt: 'ChatGPT',
};
