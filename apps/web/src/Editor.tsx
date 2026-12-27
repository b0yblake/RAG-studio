// Edit, preview, compare and publish one document (L04-T02, PLAN 4.6).
// Saving a draft changes nothing for readers; only a published job does.
// Unsent text stays in this component while the page is open, through
// network errors, and goes away when the editor closes, the user signs
// out or loses the document. It is never written to browser storage.

import { useCallback, useEffect, useRef, useState } from 'react';

import { NETWORK, type Outcome } from './api.ts';
import { diffLines } from './diff.ts';
import { DiffView } from './DiffView.tsx';
import { TEMPLATES } from './knowledge/templates.ts';
import { KNOWLEDGE_ERRORS } from './knowledge/wording.ts';
import {
  type DraftInfo,
  type JobInfo,
  type LibraryClient,
  type ListedDocument,
  PENDING_JOB_STATES,
  newPublishKey,
} from './libraryApi.ts';
import { originText } from './labels.ts';
import { MarkdownPreview } from './markdown.tsx';

export type EditorTarget =
  | { kind: 'new' }
  /** `view`: what to show first; a restored draft opens on its comparison. */
  | { kind: 'existing'; document: ListedDocument; view?: 'diff' };

export interface EditorProps {
  client: LibraryClient;
  projectId: string;
  target: EditorTarget;
  /** The document's current row from the library; `null` when not known. */
  row: ListedDocument | null;
  /** The library could not reach the Hub on its last poll. */
  offline: boolean;
  jobPollMs?: number;
  newKey?: () => string;
  onClose: () => void;
  /** Something the library shows changed (draft, job, publication). */
  onChanged: () => void;
  onSessionLost: () => void;
}

type Phase =
  | { kind: 'loading' }
  | { kind: 'idle'; note?: string }
  | { kind: 'saving' }
  | { kind: 'publishing' }
  | { kind: 'indexing'; job: JobInfo }
  | { kind: 'published'; revision: string | null }
  | { kind: 'conflict'; reason: ConflictReason; other: string; otherEtag?: string }
  | { kind: 'error'; code: string };

/**
 * base_changed: someone published first (409 at request or job conflict);
 * draft_etag: the draft was saved elsewhere (412); draft_closed: the draft
 * was published or discarded meanwhile.
 */
type ConflictReason = 'base_changed' | 'draft_etag' | 'draft_closed';

const ERRORS: Readonly<Record<string, string>> = {
  ...KNOWLEDGE_ERRORS,
  [NETWORK]: 'Mất kết nối tới Hub. Nội dung chưa gửi vẫn còn trong trang này; hãy thử lại khi có kết nối.',
  storage_full: 'Máy chủ Hub đã hết chỗ trống nên chưa lưu được. Nội dung vẫn còn trong trang này; đừng đóng trang và hãy báo người phụ trách Hub.',
  unavailable: 'Hub đang gặp sự cố với kho nên chưa lưu được. Nội dung vẫn còn trong trang này; hãy thử lại sau ít phút hoặc báo người phụ trách Hub.',
  invalid_path: 'Đường dẫn không hợp lệ. Dùng dạng thu-muc/ten-file.md.',
  path_exists: 'Đường dẫn này đã có trong project.',
  document_too_large: 'Tài liệu vượt quá 512 KiB.',
  unsupported_media_type: 'Chỉ nhận Markdown (.md) hoặc văn bản (.txt).',
  publish_in_progress: 'Đang có một lượt công bố khác cho tài liệu này. Hãy chờ rồi thử lại.',
  idempotency_key_reused: 'Nội dung đã đổi sau lần gửi trước. Hãy bấm công bố lại.',
  forbidden: 'Bạn không có quyền sửa tài liệu này.',
  not_found: 'Tài liệu không còn hiển thị với bạn.',
  document_withdrawn: 'Tài liệu đã bị thu hồi.',
  failed: 'Lập chỉ mục thất bại. Nội dung của bạn vẫn còn; hãy thử công bố lại.',
  cancelled: 'Lượt công bố đã bị hủy.',
  cancelled_on_request: 'Đã hủy lượt công bố. Bản đang công bố không đổi, nháp vẫn còn để sửa và công bố lại.',
};

const errorText = (code: string) => ERRORS[code] ?? `Hub từ chối yêu cầu (${code}).`;

const JOB_LABELS: Readonly<Record<string, string>> = {
  queued: 'Đang chờ lập chỉ mục',
  indexing: 'Đang lập chỉ mục',
  validating: 'Đang kiểm tra',
};

export function Editor({
  client,
  projectId,
  target,
  row,
  offline,
  jobPollMs = 500,
  newKey = newPublishKey,
  onClose,
  onChanged,
  onSessionLost,
}: EditorProps) {
  const initialId = target.kind === 'existing' ? target.document.id : null;
  const [documentId, setDocumentId] = useState<string | null>(initialId);
  const [path, setPath] = useState(target.kind === 'existing' ? target.document.path : '');
  const [draft, setDraft] = useState<DraftInfo | null>(null);
  const [text, setText] = useState('');
  const [saved, setSaved] = useState<string | null>(null);
  const [base, setBase] = useState('');
  const [baseRevision, setBaseRevision] = useState<string | null>(null);
  const [view, setView] = useState<'edit' | 'preview' | 'diff'>(target.kind === 'existing' ? (target.view ?? 'edit') : 'edit');
  /** The kind of knowledge a new document is started as; `''`: none. */
  const [kind, setKind] = useState('');
  const [phase, setPhase] = useState<Phase>(target.kind === 'new' ? { kind: 'idle' } : { kind: 'loading' });
  const [cancelling, setCancelling] = useState(false);
  const alive = useRef(true);
  const inFlight = useRef(false);
  const publishKey = useRef<string | null>(null);
  /** Whether the editor closed while a request was on its way. */
  const gone = () => !alive.current;

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  /** Shared handling of a refusal; returns the phase to show. */
  const refused = useCallback(
    (result: Outcome<unknown>): Phase => {
      if (!result.ok && result.code === 'unauthenticated') onSessionLost();
      return { kind: 'error', code: result.ok ? 'unavailable' : result.code };
    },
    [onSessionLost],
  );

  /** Loads the published head to compare with what the user wrote. */
  const showHead = useCallback(
    async (id: string | null, reason: ConflictReason) => {
      if (id === null) return;
      const opened = await client.open(projectId, id);
      if (gone()) return;
      if (!opened.ok) {
        setPhase(refused(opened));
        return;
      }
      setPhase({ kind: 'conflict', reason, other: opened.value.content ?? '' });
      setBaseRevision(opened.value.document.head?.revision_id ?? null);
      setBase(opened.value.content ?? '');
    },
    [client, projectId, refused],
  );

  /** Follows a publish job to its end; `content` is what it publishes. */
  const waitJob = useCallback(
    async (job: JobInfo, id: string, content: string): Promise<void> => {
      let current = job;
      setPhase({ kind: 'indexing', job: current });
      while (PENDING_JOB_STATES.includes(current.state)) {
        await new Promise((resolve) => setTimeout(resolve, jobPollMs));
        if (gone()) return;
        const next = await client.job(projectId, current.id);
        if (gone()) return;
        if (next.ok) {
          current = next.value;
          setPhase({ kind: 'indexing', job: current });
        } else if (next.code === 'unauthenticated') {
          onSessionLost();
          return;
        }
        // A network error while waiting: the job runs on the Hub anyway;
        // keep asking until it answers.
      }
      publishKey.current = null;
      onChanged();
      if (current.state === 'published') {
        setDraft(null);
        setSaved(null);
        setBase(content);
        setBaseRevision(current.revision_id);
        setPhase({ kind: 'published', revision: current.revision_id });
        return;
      }
      // Only a changed base is another person's text to compare with; the
      // other reasons are about the profile.
      if (current.state === 'conflict' && (current.error_code ?? 'base_changed') === 'base_changed') {
        await showHead(id, 'base_changed');
        return;
      }
      setPhase({ kind: 'error', code: current.error_code ?? current.state });
    },
    [client, projectId, jobPollMs, onChanged, onSessionLost, showHead],
  );

  // Opening an existing document: its head, then the user's own draft.
  useEffect(() => {
    if (target.kind !== 'existing') return;
    const { document } = target;
    let active = true;
    const stopped = () => !active;
    void (async () => {
      const opened = await client.open(projectId, document.id);
      if (stopped()) return;
      if (!opened.ok) {
        setPhase(refused(opened));
        return;
      }
      const head = opened.value.content ?? '';
      const headRevision = opened.value.document.head?.revision_id ?? null;
      setBase(head);
      setBaseRevision(headRevision);
      const mine = document.my_draft;
      if (mine === null) {
        setText(head);
        setPhase({ kind: 'idle' });
        return;
      }
      const loaded = await client.openDraft(projectId, mine.draft.id);
      if (stopped()) return;
      if (!loaded.ok) {
        setPhase(refused(loaded));
        return;
      }
      setDraft(loaded.value.draft);
      setText(loaded.value.content);
      setSaved(loaded.value.content);
      if (mine.job !== null && PENDING_JOB_STATES.includes(mine.job.state)) {
        void waitJob(mine.job, document.id, loaded.value.content);
        return;
      }
      const stale = loaded.value.draft.base_revision_id !== headRevision;
      setPhase(
        stale
          ? { kind: 'idle', note: 'Nháp này dựa trên một bản cũ hơn bản đang công bố. Xem “So sánh” trước khi công bố.' }
          : { kind: 'idle' },
      );
    })();
    return () => {
      active = false;
    };
    // Opened once per editor; later rows only change permissions shown.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const dirty = text !== (saved ?? base) || (target.kind === 'new' && draft === null);
  const canWrite = target.kind === 'new' || row?.can_write === true;
  const busy = phase.kind === 'loading' || phase.kind === 'saving' || phase.kind === 'publishing' || phase.kind === 'indexing';

  /** Saves the buffer into the draft; returns the draft or null. */
  const save = async (): Promise<{ draft: DraftInfo; documentId: string } | null> => {
    const content = text;
    if (documentId === null) {
      const created = await client.createDocument(projectId, path.trim(), content, kind === '' ? null : kind);
      if (gone()) return null;
      if (!created.ok) {
        setPhase(refused(created));
        return null;
      }
      setDocumentId(created.value.document.id);
      setDraft(created.value.draft);
      setSaved(content);
      onChanged();
      return { draft: created.value.draft, documentId: created.value.document.id };
    }
    if (draft === null) {
      const started = await client.startDraft(projectId, documentId, content);
      if (gone()) return null;
      if (!started.ok) {
        setPhase(refused(started));
        return null;
      }
      setDraft(started.value);
      setSaved(content);
      onChanged();
      return { draft: started.value, documentId };
    }
    const result = await client.saveDraft(projectId, draft.id, draft.etag, content);
    if (gone()) return null;
    if (result.ok) {
      setDraft(result.value);
      setSaved(content);
      return { draft: result.value, documentId };
    }
    if (result.code === 'etag_mismatch') {
      const latest = await client.openDraft(projectId, draft.id);
      if (gone()) return null;
      if (latest.ok) {
        setPhase({ kind: 'conflict', reason: 'draft_etag', other: latest.value.content, otherEtag: latest.value.draft.etag });
        return null;
      }
      setPhase(refused(latest));
      return null;
    }
    if (result.code === 'draft_closed') {
      await showHead(documentId, 'draft_closed');
      return null;
    }
    setPhase(refused(result));
    return null;
  };

  const onSave = async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    setPhase({ kind: 'saving' });
    const done = await save();
    inFlight.current = false;
    if (done === null || !alive.current) return;
    const note =
      kind === ''
        ? 'Đã lưu nháp. Người đọc vẫn thấy bản đang công bố cho tới khi bạn công bố.'
        : 'Đã lưu nháp. Tài liệu loại này cần hồ sơ được duyệt trước khi công bố: bấm “Hồ sơ” ở dòng của tài liệu trong thư viện.';
    setPhase({ kind: 'idle', note });
  };

  const onPublish = async () => {
    // A second click while the first is on its way does nothing; a retry
    // after an error reuses the same key, so the Hub never runs it twice.
    if (inFlight.current) return;
    inFlight.current = true;
    setPhase({ kind: 'publishing' });
    try {
      const content = text;
      let current = draft === null || documentId === null ? null : { draft, documentId };
      if (current === null || content !== saved) {
        current = await save();
        if (current === null) return;
      }
      const opened = await client.open(projectId, current.documentId);
      if (gone()) return;
      if (!opened.ok) {
        setPhase(refused(opened));
        return;
      }
      const key = publishKey.current ?? newKey();
      publishKey.current = key;
      const result = await client.publish(projectId, current.documentId, {
        documentEtag: opened.value.document.etag,
        draftId: current.draft.id,
        baseRevisionId: current.draft.base_revision_id,
        key,
      });
      if (gone()) return;
      if (result.ok) {
        onChanged();
        await waitJob(result.value.job, current.documentId, content);
        return;
      }
      if (result.code === 'base_changed' || result.code === 'etag_mismatch') {
        publishKey.current = null;
        await showHead(current.documentId, 'base_changed');
        return;
      }
      if (result.code !== NETWORK) publishKey.current = null;
      setPhase(refused(result));
    } finally {
      inFlight.current = false;
    }
  };

  /**
   * Asks the Hub to stop the job. What became of it is seen by following
   * the job as before: it may have finished a moment earlier.
   */
  const onCancel = async (job: JobInfo) => {
    if (cancelling) return;
    setCancelling(true);
    const result = await client.cancelJob(projectId, job.id);
    if (gone()) return;
    setCancelling(false);
    if (!result.ok && result.code === 'unauthenticated') onSessionLost();
  };

  /** Carries the user's text onto the newest head as a new draft. */
  const onRebase = async () => {
    if (documentId === null || inFlight.current) return;
    inFlight.current = true;
    setPhase({ kind: 'saving' });
    const started = await client.startDraft(projectId, documentId, text);
    inFlight.current = false;
    if (gone()) return;
    if (!started.ok) {
      setPhase(refused(started));
      return;
    }
    setDraft(started.value);
    setSaved(text);
    setBaseRevision(started.value.base_revision_id);
    onChanged();
    setView('diff');
    setPhase({ kind: 'idle', note: 'Đã tạo nháp mới trên bản mới nhất với nội dung của bạn. Kiểm tra phần so sánh rồi công bố.' });
  };

  /** After a 412 on the draft: keep mine (overwrite) or take the Hub's. */
  const onKeepMine = async (otherEtag: string) => {
    if (draft === null) return;
    setDraft({ ...draft, etag: otherEtag });
    const result = await client.saveDraft(projectId, draft.id, otherEtag, text);
    if (gone()) return;
    if (!result.ok) {
      setPhase(refused(result));
      return;
    }
    setDraft(result.value);
    setSaved(text);
    setPhase({ kind: 'idle', note: 'Đã lưu nội dung của bạn đè lên bản nháp trên Hub.' });
  };

  const onTakeTheirs = (other: string, otherEtag: string) => {
    if (draft !== null) setDraft({ ...draft, etag: otherEtag });
    setText(other);
    setSaved(other);
    setPhase({ kind: 'idle', note: 'Đã lấy bản nháp đang lưu trên Hub.' });
  };

  const title = target.kind === 'new' && documentId === null ? 'Tài liệu mới' : path;
  // Plain text and source code have no other look than their own.
  const plain = target.kind === 'existing' ? target.document.media_type !== 'text/markdown' : /\.txt$/i.test(path.trim());
  const origin = draft?.source === 'sync' ? originText(draft) : null;
  const restored = draft?.restored_from ?? null;
  const example = TEMPLATES.find((template) => template.kind === kind)?.example ?? 'nghiep-vu/doi-soat.md';
  /** Takes the template's text unless the person already wrote something. */
  const onKind = (next: string) => {
    const untouched = text === '' || TEMPLATES.some((template) => template.text === text);
    if (untouched) setText(TEMPLATES.find((template) => template.kind === next)?.text ?? '');
    setKind(next);
  };
  const lost = target.kind === 'existing' && row === null && !offline;

  return (
    <section className="card editor" aria-labelledby="editor-heading" data-testid="editor">
      <h2 id="editor-heading">Sửa: {title}</h2>
      {offline && (
        <p role="alert" className="offline" data-testid="editor-offline">
          Mất kết nối tới Hub. Nội dung chưa gửi vẫn nằm trong trang này (không lưu vào trình duyệt).
        </p>
      )}
      {!canWrite && !lost && (
        <p role="alert" className="offline" data-testid="editor-readonly">
          Bạn không còn quyền sửa tài liệu này.
        </p>
      )}
      {origin !== null && (
        <p className="muted" data-testid="editor-origin">
          Nháp này được {origin}. Nếu bạn sửa ở đây, máy gửi sẽ hỏi trước khi gửi đè.
        </p>
      )}
      {restored !== null && (
        <p className="muted" data-testid="editor-restored">
          Nháp này là nguyên văn revision {restored.slice(0, 8)}. Công bố sẽ tạo một revision mới; quyền xem, chia sẻ và hồ sơ giữ như hiện nay.
        </p>
      )}
      {target.kind === 'new' && documentId === null && (
        <label>
          Loại tài liệu
          <select
            data-testid="editor-kind"
            value={kind}
            onChange={(event) => {
              onKind(event.target.value);
            }}
          >
            <option value="">Tài liệu thường (không cần duyệt hồ sơ)</option>
            {TEMPLATES.map((template) => (
              <option key={template.kind} value={template.kind}>
                {template.label}
              </option>
            ))}
          </select>
        </label>
      )}
      {target.kind === 'new' && documentId === null && (
        <label>
          Đường dẫn trong project
          <input
            value={path}
            onChange={(event) => {
              setPath(event.target.value);
            }}
            placeholder={example}
            maxLength={255}
          />
        </label>
      )}
      <div className="tabs" role="tablist">
        {(['edit', 'preview', 'diff'] as const).map((tab) => (
          <button
            key={tab}
            type="button"
            role="tab"
            aria-selected={view === tab}
            onClick={() => {
              setView(tab);
            }}
          >
            {tab === 'edit' ? 'Soạn' : tab === 'preview' ? 'Xem trước' : 'So sánh với bản gốc'}
          </button>
        ))}
      </div>
      {view === 'edit' && (
        <textarea
          aria-label="Nội dung"
          data-testid="editor-text"
          value={text}
          readOnly={phase.kind === 'loading' || !canWrite}
          onChange={(event) => {
            setText(event.target.value);
            // New content is a new publish intent.
            if (!inFlight.current) publishKey.current = null;
          }}
          rows={18}
          spellCheck={false}
        />
      )}
      {view === 'preview' &&
        (plain ? (
          <pre className="excerpt" data-testid="plain-preview">
            {text}
          </pre>
        ) : (
          <MarkdownPreview source={text} />
        ))}
      {view === 'diff' && (
        <DiffView
          lines={diffLines(base, text)}
          oldLabel={baseRevision === null ? 'chưa có bản công bố' : `bản gốc ${baseRevision.slice(0, 8)}`}
          newLabel="nội dung đang soạn"
        />
      )}

      <p data-testid="editor-state" className={`state state-${phase.kind}`}>
        {phase.kind === 'loading' && 'Đang tải…'}
        {phase.kind === 'idle' && (phase.note ?? (dirty ? 'Có thay đổi chưa lưu.' : draft !== null ? 'Nháp đã lưu.' : 'Chưa có thay đổi.'))}
        {phase.kind === 'saving' && 'Đang lưu nháp…'}
        {phase.kind === 'publishing' && 'Đang gửi yêu cầu công bố…'}
        {phase.kind === 'indexing' && `${JOB_LABELS[phase.job.state] ?? phase.job.state}…`}
        {phase.kind === 'published' &&
          `Đã công bố${phase.revision === null ? '' : ` revision ${phase.revision.slice(0, 8)}`}. Người đọc thấy bản mới ở lượt tải kế tiếp.`}
        {phase.kind === 'conflict' &&
          (phase.reason === 'draft_etag'
            ? 'Bản nháp đã được lưu ở nơi khác. So sánh rồi chọn bản giữ lại.'
            : 'Xung đột: đã có người công bố trước. So sánh bản mới nhất với nội dung của bạn rồi tạo nháp mới.')}
        {phase.kind === 'error' && errorText(phase.code)}
      </p>

      {phase.kind === 'conflict' && (
        <div data-testid="conflict">
          <DiffView
            lines={diffLines(phase.other, text)}
            oldLabel={phase.reason === 'draft_etag' ? 'nháp đang lưu trên Hub' : 'bản mới nhất đã công bố'}
            newLabel="nội dung của bạn"
          />
          {phase.reason === 'draft_etag' ? (
            <>
              <button type="button" onClick={() => void onKeepMine(phase.otherEtag ?? '')}>
                Giữ nội dung của tôi
              </button>
              <button
                type="button"
                onClick={() => {
                  onTakeTheirs(phase.other, phase.otherEtag ?? '');
                }}
              >
                Dùng bản trên Hub
              </button>
            </>
          ) : (
            <button type="button" data-testid="editor-rebase" onClick={() => void onRebase()} disabled={!canWrite}>
              Tạo nháp mới từ bản mới nhất
            </button>
          )}
        </div>
      )}

      <div className="actions">
        <button type="button" data-testid="editor-save" onClick={() => void onSave()} disabled={busy || !canWrite || phase.kind === 'conflict'}>
          Lưu nháp
        </button>
        <button
          type="button"
          data-testid="editor-publish"
          onClick={() => void onPublish()}
          disabled={busy || !canWrite || phase.kind === 'conflict' || (target.kind === 'new' && path.trim() === '')}
        >
          Công bố
        </button>
        {phase.kind === 'indexing' && PENDING_JOB_STATES.includes(phase.job.state) && (
          <button type="button" data-testid="editor-cancel" onClick={() => void onCancel(phase.job)} disabled={cancelling}>
            Hủy công bố
          </button>
        )}
        <button type="button" data-testid="editor-close" onClick={onClose} disabled={phase.kind === 'publishing'}>
          {dirty ? 'Đóng và bỏ thay đổi chưa lưu' : 'Đóng'}
        </button>
      </div>
    </section>
  );
}
