// One document of the library, opened: its text, its profile, its history
// and, for project admins, sharing and withdrawal. Each tab asks the Hub
// when it opens; the tabs a person sees follow what the Hub allows them.

import { type ReactNode, useState } from 'react';

import type { DraftInfo, ListedDocument, Standing } from '../libraryApi.ts';
import { HistoryPanel } from './HistoryPanel.tsx';
import type { KnowledgeClient } from './knowledgeApi.ts';
import { ManagePanel } from './ManagePanel.tsx';
import { ProfilePanel } from './ProfilePanel.tsx';

export type DocumentTab = 'content' | 'profile' | 'history' | 'manage';

const LABELS: Readonly<Record<DocumentTab, string>> = {
  content: 'Nội dung',
  profile: 'Hồ sơ',
  history: 'Lịch sử',
  manage: 'Quản trị',
};

export interface DocumentPanelProps {
  client: KnowledgeClient;
  projectId: string;
  document: ListedDocument;
  documents: readonly ListedDocument[];
  tab: DocumentTab;
  version: string | null;
  editing: boolean;
  /** The published text, shown by the library. */
  content: ReactNode;
  onTab: (tab: DocumentTab) => void;
  onOpen: (documentId: string) => void;
  onRestored: (draft: DraftInfo) => void;
  onChanged: () => void;
  onClose: () => void;
  onSessionLost: () => void;
}

/** The tabs this person has for this document. */
export function tabsOf(document: ListedDocument): DocumentTab[] {
  const active = document.state === 'active';
  const admin = document.channels !== null;
  const tabs: DocumentTab[] = active && document.head !== null ? ['content'] : [];
  tabs.push('profile');
  if (document.can_write || admin) tabs.push('history');
  if (active && (admin || document.can_withdraw)) tabs.push('manage');
  return tabs;
}

/** Standings that a search answers with. */
const FOUND: readonly (Standing | null)[] = [null, 'in_effect'];

/** How to see that an AI reads this revision and no other (L12-T03). */
function Check({ document }: { document: ListedDocument }) {
  const [copied, setCopied] = useState(false);
  const revision = document.head?.revision_id ?? '';
  const ask = `Dùng RAG Studio tra “${document.profile?.code ?? document.path}”, dẫn nguồn và ghi revision của từng nguồn.`;
  return (
    <details data-testid="ai-check">
      <summary>Kiểm tra bản mà AI đọc</summary>
      <p>
        Revision đang công bố: <code data-testid="ai-check-revision">{revision}</code>
      </p>
      {!FOUND.includes(document.profile?.standing ?? null) && (
        <p className="offline">Theo hồ sơ, bản này hiện không nằm trong kết quả tra cứu.</p>
      )}
      {document.channels?.length === 0 && (
        <p className="muted">Tài liệu chưa chia sẻ cho kênh cloud nào, nên Claude cloud và ChatGPT không tìm thấy nó.</p>
      )}
      <p>
        Mở một phiên mới trong Claude Code đã kết nối project này rồi gửi: <q>{ask}</q>{' '}
        <button
          type="button"
          onClick={() => {
            void navigator.clipboard.writeText(ask).then(
              () => {
                setCopied(true);
              },
              () => {
                setCopied(false);
              },
            );
          }}
        >
          {copied ? 'Đã chép' : 'Chép câu này'}
        </button>
      </p>
      <p className="muted">Nguồn AI dẫn phải có đúng revision trên. Nếu khác, hãy yêu cầu AI tra lại trong phiên mới.</p>
    </details>
  );
}

export function DocumentPanel({
  client,
  projectId,
  document,
  documents,
  tab,
  version,
  editing,
  content,
  onTab,
  onOpen,
  onRestored,
  onChanged,
  onClose,
  onSessionLost,
}: DocumentPanelProps) {
  const tabs = tabsOf(document);
  const shown = tabs.includes(tab) ? tab : (tabs[0] ?? 'profile');
  const common = { client, projectId, document, onSessionLost };
  return (
    <section className="document-panel" aria-label={document.path} data-testid="document-panel">
      <h3>{document.path}</h3>
      <div className="tabs" role="tablist" aria-label="Phần của tài liệu">
        {tabs.map((one) => (
          <button
            key={one}
            type="button"
            role="tab"
            aria-selected={shown === one}
            data-testid={`tab-${one}`}
            onClick={() => {
              onTab(one);
            }}
          >
            {LABELS[one]}
          </button>
        ))}
        <button type="button" data-testid="document-close" onClick={onClose}>
          Đóng
        </button>
      </div>
      {shown === 'content' && (
        <>
          {content}
          <Check key={document.head?.revision_id} document={document} />
        </>
      )}
      {shown === 'profile' && (
        <ProfilePanel key={document.id} {...common} documents={documents} version={version} onOpen={onOpen} onChanged={onChanged} />
      )}
      {shown === 'history' && <HistoryPanel key={document.id} {...common} editing={editing} onRestored={onRestored} />}
      {shown === 'manage' && <ManagePanel key={document.id} {...common} onChanged={onChanged} />}
    </section>
  );
}
