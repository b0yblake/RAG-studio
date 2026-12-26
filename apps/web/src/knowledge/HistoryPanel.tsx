// Who changed what, two revisions compared, and an earlier text brought
// back as a draft (L12-T02). Bringing back publishes nothing: the editor
// opens on the comparison, and publishing makes the next revision.

import { useEffect, useState } from 'react';

import type { Outcome } from '../api.ts';
import { diffLines } from '../diff.ts';
import { DiffView } from '../DiffView.tsx';
import { originText, when } from '../labels.ts';
import type { DraftInfo, ListedDocument } from '../libraryApi.ts';
import type { History, KnowledgeClient, Revision } from './knowledgeApi.ts';
import { knowledgeError } from './wording.ts';

export interface HistoryPanelProps {
  client: KnowledgeClient;
  projectId: string;
  document: ListedDocument;
  /** Another editor is open: nothing may be brought back into it. */
  editing: boolean;
  onRestored: (draft: DraftInfo) => void;
  onSessionLost: () => void;
}

const STATES: Readonly<Record<string, string>> = {
  published: 'Đang công bố',
  superseded: 'Đã thay',
  withdrawn: 'Đã thu hồi',
};

/** The older and the newer of the two being compared. */
interface Pair {
  older: string;
  newer: string;
}

export function HistoryPanel({ client, projectId, document, editing, onRestored, onSessionLost }: HistoryPanelProps) {
  const [loaded, setLoaded] = useState<Outcome<History> | null>(null);
  const [picked, setPicked] = useState<Pair | null>(null);
  const [texts, setTexts] = useState<{ pair: Pair; older: Outcome<string>; newer: Outcome<string> } | null>(null);
  const [asking, setAsking] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { id: documentId, etag, state } = document;

  useEffect(() => {
    let active = true;
    void client.history(projectId, documentId).then((outcome) => {
      if (!active) return;
      if (!outcome.ok && outcome.code === 'unauthenticated') onSessionLost();
      setLoaded(outcome);
    });
    return () => {
      active = false;
    };
  }, [client, projectId, documentId, etag, onSessionLost]);

  const revisions: Revision[] = loaded?.ok === true ? loaded.value.revisions : [];
  const newest = revisions[0]?.revision_id;
  const before = revisions[1]?.revision_id;
  // Until the person picks, what the last publication changed.
  const pair: Pair | null = picked ?? (newest === undefined || before === undefined ? null : { older: before, newer: newest });
  const older = pair?.older;
  const newer = pair?.newer;

  useEffect(() => {
    if (older === undefined || newer === undefined || state !== 'active') return;
    let active = true;
    void Promise.all([client.revisionText(projectId, documentId, older), client.revisionText(projectId, documentId, newer)]).then(
      ([one, two]) => {
        if (active) setTexts({ pair: { older, newer }, older: one, newer: two });
      },
    );
    return () => {
      active = false;
    };
  }, [client, projectId, documentId, older, newer, state]);

  if (loaded === null) return <p role="status">Đang tải lịch sử…</p>;
  if (!loaded.ok) {
    return (
      <p role="alert" className="offline">
        {knowledgeError(loaded.code)}
      </p>
    );
  }

  const label = (id: string) => {
    const found = revisions.find((revision) => revision.revision_id === id);
    return found === undefined ? id.slice(0, 8) : `bản ${String(found.number)} (${id.slice(0, 8)}, ${found.author_name})`;
  };
  const { head, total } = loaded.value;
  const mine = document.my_draft?.draft ?? null;

  const restore = async (revisionId: string, discard: string | null) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    const outcome = await client.restore(projectId, documentId, revisionId, discard);
    setBusy(false);
    if (outcome.ok) {
      setAsking(null);
      onRestored(outcome.value);
      return;
    }
    if (outcome.code === 'unauthenticated') onSessionLost();
    setError(outcome.code);
  };

  const shown = texts !== null && texts.pair.older === older && texts.pair.newer === newer ? texts : null;
  return (
    <div data-testid="history-panel">
      <table className="documents" data-testid="history-table">
        <thead>
          <tr>
            <th scope="col">Bản</th>
            <th scope="col">Người viết</th>
            <th scope="col">Người công bố</th>
            <th scope="col">Lúc</th>
            <th scope="col">Trạng thái</th>
            <th scope="col">So sánh</th>
            <th scope="col">
              <span className="sr-only">Thao tác</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {revisions.map((revision) => {
            const id = revision.revision_id;
            const origin = originText(revision);
            return (
              <tr key={id} data-testid="history-row" data-number={revision.number}>
                <td>
                  {String(revision.number)} · <code>{id.slice(0, 8)}</code>
                </td>
                <td>{revision.author_name}</td>
                <td>{revision.publisher_name ?? '—'}</td>
                <td>{when(revision.published_at)}</td>
                <td>
                  {STATES[revision.state] ?? revision.state}
                  {origin !== null && <div className="muted">{origin}</div>}
                </td>
                <td className="row-actions">
                  {pair !== null && state === 'active' && (
                    <>
                      <label>
                        <input
                          type="radio"
                          name="older"
                          aria-label={`Bản ${String(revision.number)} là bản cũ`}
                          checked={pair.older === id}
                          onChange={() => {
                            setPicked({ ...pair, older: id });
                          }}
                        />{' '}
                        cũ
                      </label>{' '}
                      <label>
                        <input
                          type="radio"
                          name="newer"
                          aria-label={`Bản ${String(revision.number)} là bản mới`}
                          checked={pair.newer === id}
                          onChange={() => {
                            setPicked({ ...pair, newer: id });
                          }}
                        />{' '}
                        mới
                      </label>
                    </>
                  )}
                </td>
                <td>
                  {state === 'active' && document.can_write && id !== head && (
                    <button
                      type="button"
                      data-testid="history-restore"
                      disabled={editing || busy}
                      onClick={() => {
                        if (mine === null) void restore(id, null);
                        else setAsking(id);
                      }}
                    >
                      Tạo nháp từ bản này
                    </button>
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {total > revisions.length && (
        <p className="muted">
          Đang hiện {String(revisions.length)} bản mới nhất trong {String(total)} bản.
        </p>
      )}
      {editing && <p className="muted">Đóng trình sửa để tạo nháp từ một bản trước.</p>}
      {asking !== null && mine !== null && (
        <div role="alertdialog" aria-label="Bỏ nháp đang có" className="proposal" data-testid="restore-ask">
          <p>
            Bạn đang có một nháp chưa công bố của tài liệu này. Tạo nháp từ {label(asking)} sẽ bỏ nháp đó và không lấy lại được.
          </p>
          <div className="actions">
            <button type="button" data-testid="restore-discard" disabled={busy} onClick={() => void restore(asking, mine.etag)}>
              Bỏ nháp đang có và tạo nháp mới
            </button>
            <button
              type="button"
              onClick={() => {
                setAsking(null);
              }}
            >
              Giữ nháp đang có
            </button>
          </div>
        </div>
      )}
      {error !== null && (
        <p role="alert" className="offline" data-testid="history-error">
          {knowledgeError(error)}
        </p>
      )}
      {state !== 'active' && <p className="muted">Tài liệu đã thu hồi: còn xem được ai đã công bố gì, không mở lại nội dung.</p>}
      {state === 'active' && pair === null && <p className="muted">Chưa có hai bản để so sánh.</p>}
      {state === 'active' && pair !== null && shown === null && <p role="status">Đang mở hai bản…</p>}
      {shown?.older.ok === true && shown.newer.ok && (
        <DiffView
          lines={diffLines(shown.older.value, shown.newer.value)}
          oldLabel={label(shown.pair.older)}
          newLabel={label(shown.pair.newer)}
        />
      )}
      {shown !== null && !(shown.older.ok && shown.newer.ok) && (
        <p role="alert" className="offline">
          Không mở được một trong hai bản.
        </p>
      )}
    </div>
  );
}
