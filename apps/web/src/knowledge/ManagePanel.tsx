// Which cloud channels may read a document, and taking it out of the
// library for good (L12). Project admins only; the Hub decides again.

import { useEffect, useState } from 'react';

import { CHANNEL_LABELS } from '../labels.ts';
import type { ListedDocument } from '../libraryApi.ts';
import type { KnowledgeClient, ProfileReport } from './knowledgeApi.ts';
import { knowledgeError } from './wording.ts';

const CLOUD = ['claude_cloud', 'chatgpt'] as const;

export interface ManagePanelProps {
  client: KnowledgeClient;
  projectId: string;
  document: ListedDocument;
  onChanged: () => void;
  onSessionLost: () => void;
}

export function ManagePanel({ client, projectId, document, onChanged, onSessionLost }: ManagePanelProps) {
  const [report, setReport] = useState<ProfileReport | null>(null);
  const [reason, setReason] = useState('');
  const [sure, setSure] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { id: documentId, etag, channels } = document;

  // What else goes with the document, to say so before it is withdrawn.
  useEffect(() => {
    let active = true;
    void client.profile(projectId, documentId).then((outcome) => {
      if (active && outcome.ok) setReport(outcome.value);
    });
    return () => {
      active = false;
    };
  }, [client, projectId, documentId, etag]);

  const run = async (work: () => Promise<{ ok: true } | { ok: false; code: string }>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    const outcome = await work();
    setBusy(false);
    setSure(false);
    if (!outcome.ok) {
      if (outcome.code === 'unauthenticated') onSessionLost();
      setError(outcome.code);
    }
    onChanged();
  };

  const old = report?.approved?.supersedes ?? null;
  return (
    <div data-testid="manage-panel">
      {channels !== null && (
        <fieldset data-testid="manage-channels" disabled={busy}>
          <legend>Chia sẻ cho AI chạy ngoài LAN</legend>
          <p className="muted">
            Mặc định tài liệu chỉ dùng trong nội bộ. Khi mở một kênh, đoạn trích của tài liệu này được gửi tới nhà cung cấp của kênh đó. Project cũng
            phải mở kênh ở mục “Kết nối AI”.
          </p>
          {CLOUD.map((channel) => (
            <label key={channel} className="inline">
              <input
                type="checkbox"
                checked={channels.includes(channel)}
                onChange={(event) => {
                  const next = event.target.checked ? [...channels, channel] : channels.filter((one) => one !== channel);
                  void run(() => client.setChannels(projectId, documentId, next));
                }}
              />{' '}
              {CHANNEL_LABELS[channel] ?? channel}
            </label>
          ))}
        </fieldset>
      )}
      {document.can_withdraw && (
        <fieldset data-testid="manage-withdraw" disabled={busy}>
          <legend>Thu hồi tài liệu</legend>
          <p>Từ lượt đọc kế tiếp, không ai tìm thấy hay mở được tài liệu này trên Web và trong AI. Không thể hoàn tác.</p>
          {old !== null && (
            <p data-testid="withdraw-old">
              Tài liệu này đang thay cho <code>{old.path}</code>. Sau khi thu hồi, bản cũ không tự có hiệu lực lại.
            </p>
          )}
          {report !== null && report.required_by.length > 0 && (
            <p data-testid="withdraw-required">
              Các tài liệu sau cũng bị ẩn vì cần nó làm ngoại lệ: {report.required_by.map((one) => one.path).join(', ')}.
            </p>
          )}
          <label>
            Lý do
            <input
              value={reason}
              maxLength={500}
              onChange={(event) => {
                setReason(event.target.value);
              }}
            />
          </label>
          <div className="actions">
            {sure ? (
              <>
                <button
                  type="button"
                  data-testid="withdraw-confirm"
                  onClick={() => void run(() => client.withdraw(projectId, documentId, etag, reason.trim()))}
                >
                  Thu hồi {document.path}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setSure(false);
                  }}
                >
                  Không thu hồi
                </button>
              </>
            ) : (
              <button
                type="button"
                data-testid="withdraw"
                disabled={reason.trim() === ''}
                onClick={() => {
                  setSure(true);
                }}
              >
                Thu hồi…
              </button>
            )}
          </div>
        </fieldset>
      )}
      {error !== null && (
        <p role="alert" className="offline" data-testid="manage-error">
          {knowledgeError(error)}
        </p>
      )}
    </div>
  );
}
