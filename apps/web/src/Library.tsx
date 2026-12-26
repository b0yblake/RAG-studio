// Projects and library (L04-T01) kept in step across machines (L04-T03).
//
// The library of the chosen project is polled every 3 s while the tab is
// visible. The poll only asks "anything new?" (ETag, 304); when something
// changed, the client takes the list, the open document and the last
// search again from the Hub, with permissions decided there. Nothing is
// cached in the browser. Switching project remounts the project view, so a
// late reply for the previous project is dropped, never shown. Losing the
// connection hides library data until the Hub answers again; losing the
// project or the session clears it.
//
// Search here finds files and matching passages in the library. There is
// no question box, no chat and no generated answer (PLAN 4.6).

import { useCallback, useEffect, useState } from 'react';

import { Editor, type EditorTarget } from './Editor.tsx';
import type { Outcome } from './api.ts';
import { DocumentPanel, type DocumentTab } from './knowledge/DocumentPanel.tsx';
import { type KnowledgeClient, createKnowledgeClient } from './knowledge/knowledgeApi.ts';
import { effectText } from './knowledge/wording.ts';
import { originText, ROLE_LABELS, when } from './labels.ts';
import type { DraftInfo, LibraryClient, LibraryData, ListedDocument, Opened, SearchData } from './libraryApi.ts';
import { PENDING_JOB_STATES } from './libraryApi.ts';
import type { ProjectSummary } from './session.ts';

export const POLL_MS = 3000;

/** Case- and accent-insensitive form for filtering by name. */
export function fold(text: string): string {
  return text
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .replace(/[đĐ]/g, 'd')
    .toLowerCase();
}

export function statusOf(row: ListedDocument): string {
  if (row.state === 'withdrawn') return 'Đã thu hồi';
  const job = row.my_draft?.job ?? null;
  if (job !== null && PENDING_JOB_STATES.includes(job.state)) return 'Đang lập chỉ mục';
  if (job?.state === 'conflict' && row.my_draft !== null) return 'Xung đột';
  if (job?.state === 'failed' && row.my_draft !== null) return 'Công bố lỗi';
  if (row.head === null) return 'Nháp, chưa công bố';
  if (row.my_draft !== null) return 'Đã công bố · có nháp của bạn';
  return 'Đã công bố';
}

/** Why a search ran with less than the Hub normally uses. */
const SEARCH_NOTES: Readonly<Record<string, string>> = {
  model_unavailable: 'Model embedding chưa sẵn sàng nên lượt này chỉ tìm bằng từ khóa.',
  query_embedding_failed: 'Model embedding gặp lỗi nên lượt này chỉ tìm bằng từ khóa.',
  embedding_pending: 'Một số tài liệu đang được tạo vector nên lượt này chỉ tìm bằng từ khóa.',
  reranker_unavailable: 'Model xếp hạng lại chưa sẵn sàng nên thứ tự kết quả có thể kém chính xác hơn.',
  rerank_busy: 'Hub đang bận nên kết quả chưa được xếp hạng lại. Có thể tìm lại sau ít giây.',
  rerank_partial: 'Hub chưa kịp đọc lại mọi đoạn nên có thể thiếu kết quả. Có thể tìm lại sau ít giây.',
  rerank_timeout: 'Xếp hạng lại quá lâu nên kết quả giữ thứ tự ban đầu. Có thể tìm lại sau ít giây.',
  rerank_failed: 'Model xếp hạng lại gặp lỗi nên kết quả giữ thứ tự ban đầu.',
};

/** Why a search got no answer. None of these says the library has nothing. */
const SEARCH_ERRORS: Readonly<Record<string, string>> = {
  search_busy: 'Hub đang bận trả lời nhiều người nên chưa tìm được. Hãy tìm lại sau ít giây.',
  search_timeout: 'Lượt tìm này quá lâu nên Hub đã dừng. Hãy tìm lại, hoặc dùng câu ngắn hơn.',
  rate_limited: 'Bạn tìm quá nhanh hoặc còn nhiều lượt tìm chưa xong. Hãy chờ ít giây rồi tìm lại.',
};

type ListState =
  | { kind: 'loading' }
  | { kind: 'ready'; library: LibraryData; etag: string | null }
  | { kind: 'offline' }
  | { kind: 'gone' };

interface OpenTarget {
  documentId: string;
  lineStart: number | null;
  lineEnd: number | null;
  /** Revision a search hit cited, to warn when the head moved since. */
  revision: string | null;
  tab: DocumentTab;
}

interface ProjectLibraryProps {
  client: LibraryClient;
  knowledge: KnowledgeClient;
  projectId: string;
  pollMs: number;
  onSessionLost: () => void;
  onProjectLost: () => void;
  onEditing: (editing: boolean) => void;
}

function Viewer({
  opened,
  target,
}: {
  opened: Opened;
  target: OpenTarget;
}) {
  const lines = (opened.content ?? '').replace(/\r\n?/g, '\n').split('\n');
  if (lines[lines.length - 1] === '') lines.pop();
  const marked = (n: number) =>
    target.lineStart !== null && target.lineEnd !== null && n >= target.lineStart && n <= target.lineEnd;
  const moved =
    target.revision !== null && opened.document.head !== null && opened.document.head.revision_id !== target.revision;
  const { head } = opened.document;
  const origin = head === null ? null : originText(head);
  return (
    <div className="viewer" data-testid="viewer">
      <p className="muted" data-testid="viewer-revision">
        Revision {head?.revision_id.slice(0, 8) ?? '—'} · cập nhật {when(opened.document.updated_at)}
        {origin !== null && ` · ${origin}`}
      </p>
      {moved && (
        <p role="status" className="offline" data-testid="viewer-moved">
          Tài liệu đã có bản mới sau lượt tìm. Dòng đánh dấu có thể đã đổi; hãy tìm lại.
        </p>
      )}
      {opened.content === null ? (
        <p>Tài liệu chưa có bản công bố.</p>
      ) : (
        <ol className="lines" data-testid="viewer-lines">
          {lines.map((line, index) => {
            const n = index + 1;
            const first = marked(n) && n === target.lineStart;
            return (
              <li
                key={n}
                value={n}
                className={marked(n) ? 'hit' : undefined}
                data-line={n}
                ref={
                  first
                    ? (element) => {
                        element?.scrollIntoView({ block: 'center' });
                      }
                    : undefined
                }
              >
                <code>{line === '' ? ' ' : line}</code>
              </li>
            );
          })}
        </ol>
      )}
    </div>
  );
}

function ProjectLibrary({ client, knowledge, projectId, pollMs, onSessionLost, onProjectLost, onEditing }: ProjectLibraryProps) {
  const [list, setList] = useState<ListState>({ kind: 'loading' });
  const [refresh, setRefresh] = useState(0);
  const [filter, setFilter] = useState('');
  const [query, setQuery] = useState('');
  const [searched, setSearched] = useState<string | null>(null);
  const [results, setResults] = useState<{ query: string; outcome: Outcome<SearchData> } | null>(null);
  const [open, setOpen] = useState<OpenTarget | null>(null);
  const [viewer, setViewer] = useState<{ documentId: string; etag: string; outcome: Outcome<Opened> } | null>(null);
  const [editor, setEditor] = useState<EditorTarget | null>(null);

  // Poll the library: at once, every `pollMs` while visible, and when the
  // tab becomes visible again.
  useEffect(() => {
    let active = true;
    let etag: string | null = null;
    let busy = false;
    const tick = async (force: boolean) => {
      if (busy || (!force && document.visibilityState !== 'visible')) return;
      busy = true;
      const result = await client.list(projectId, etag);
      busy = false;
      if (!active) return;
      switch (result.kind) {
        case 'ok':
          etag = result.etag;
          setList({ kind: 'ready', library: result.library, etag: result.etag });
          break;
        case 'unchanged':
          break;
        case 'offline':
          // After a gap, take everything again: the snapshot may have moved.
          etag = null;
          setList({ kind: 'offline' });
          break;
        case 'gone':
          setList({ kind: 'gone' });
          setEditor(null);
          setOpen(null);
          onEditing(false);
          onProjectLost();
          break;
        case 'signed_out':
          onSessionLost();
          break;
      }
    };
    void tick(true);
    const timer = setInterval(() => void tick(false), pollMs);
    const onVisible = () => {
      if (document.visibilityState === 'visible') void tick(false);
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      active = false;
      clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [client, projectId, pollMs, refresh, onSessionLost, onProjectLost, onEditing]);

  // Leaving the project (switch, loss, sign-out) ends any editing.
  useEffect(
    () => () => {
      onEditing(false);
    },
    [onEditing],
  );

  const library = list.kind === 'ready' ? list.library : null;
  const listEtag = list.kind === 'ready' ? list.etag : null;
  const openRow = open !== null && library !== null ? (library.documents.find((row) => row.id === open.documentId) ?? null) : null;
  // Only a published text has something to open; the other tabs ask for
  // themselves.
  const openEtag = openRow !== null && openRow.state === 'active' && openRow.head !== null ? openRow.etag : null;

  // The open document follows its row: a new ETag means a new head.
  const openId = open?.documentId ?? null;
  useEffect(() => {
    if (openId === null || openEtag === null) return;
    let active = true;
    const documentId = openId;
    void client.open(projectId, documentId).then((outcome) => {
      if (!active) return;
      if (!outcome.ok && outcome.code === 'unauthenticated') onSessionLost();
      setViewer({ documentId, etag: openEtag, outcome });
    });
    return () => {
      active = false;
    };
  }, [client, projectId, openId, openEtag, onSessionLost]);

  // The last search runs again whenever the library changed.
  useEffect(() => {
    if (searched === null || listEtag === null) return;
    let active = true;
    void client.search(projectId, searched).then((outcome) => {
      if (!active) return;
      if (!outcome.ok && outcome.code === 'unauthenticated') onSessionLost();
      setResults({ query: searched, outcome });
    });
    return () => {
      active = false;
    };
  }, [client, projectId, searched, listEtag, onSessionLost]);

  const startEditing = (target: EditorTarget) => {
    setEditor(target);
    onEditing(true);
  };
  const stopEditing = useCallback(() => {
    setEditor(null);
    onEditing(false);
  }, [onEditing]);
  const changed = useCallback(() => {
    setRefresh((n) => n + 1);
  }, []);

  /** Opens the draft a restore made, on its comparison with the head. */
  const restored = (row: ListedDocument, draft: DraftInfo) => {
    startEditing({ kind: 'existing', document: { ...row, my_draft: { draft, job: null } }, view: 'diff' });
    changed();
  };

  const editorRow =
    editor?.kind === 'existing' && library !== null
      ? (library.documents.find((row) => row.id === editor.document.id) ?? null)
      : editor?.kind === 'existing'
        ? editor.document
        : null;
  // The document being edited left the caller's view (withdrawn, access
  // lost): the editor and its text go away; only a notice stays.
  const editorLost = editor?.kind === 'existing' && library !== null && editorRow === null;

  const needle = fold(filter.trim());
  const rows = library?.documents.filter((row) => needle === '' || fold(row.path).includes(needle)) ?? [];
  const searching = searched !== null && results?.query !== searched;

  return (
    <div data-testid="project-library" data-project={projectId}>
      {editorLost && (
        <p role="alert" className="offline" data-testid="editor-lost">
          Tài liệu đang sửa không còn hiển thị với bạn (bị thu hồi hoặc mất quyền). Trình sửa đã đóng.{' '}
          <button type="button" onClick={stopEditing}>
            Đã hiểu
          </button>
        </p>
      )}
      {editor !== null && !editorLost && (
        <Editor
          key={editor.kind === 'existing' ? `${editor.document.id}:${editor.view ?? 'edit'}` : 'new'}
          client={client}
          projectId={projectId}
          target={editor}
          row={editorRow}
          offline={list.kind === 'offline'}
          onClose={stopEditing}
          onChanged={changed}
          onSessionLost={onSessionLost}
        />
      )}
      {list.kind === 'loading' && <p role="status">Đang tải thư viện…</p>}
      {list.kind === 'offline' && (
        <p role="alert" className="offline" data-testid="library-offline">
          Mất kết nối tới Hub. Dữ liệu thư viện được ẩn cho tới khi kết nối lại; khi đó danh sách được lấy lại từ đầu.
        </p>
      )}
      {list.kind === 'gone' && (
        <p role="alert" className="offline" data-testid="library-gone">
          Bạn không còn quyền truy cập project này.
        </p>
      )}
      {library !== null && (
        <>
          <p className="muted" data-testid="library-role">
            Vai trò của bạn: {ROLE_LABELS[library.role]} · {String(library.documents.length)} tài liệu
          </p>
          <div className="toolbar">
            <label>
              Lọc theo tên
              <input
                value={filter}
                onChange={(event) => {
                  setFilter(event.target.value);
                }}
                placeholder="doi-soat"
              />
            </label>
            <form
              role="search"
              onSubmit={(event) => {
                event.preventDefault();
                const text = query.trim();
                setSearched(text === '' ? null : text);
                if (text === '') setResults(null);
              }}
            >
              <label>
                Tìm trong nội dung thư viện
                <input
                  type="search"
                  value={query}
                  onChange={(event) => {
                    setQuery(event.target.value);
                  }}
                  placeholder="mã lỗi, quy định…"
                  maxLength={512}
                />
              </label>
              <button type="submit">Tìm</button>
            </form>
            {library.can_create && editor === null && (
              <button
                type="button"
                data-testid="create-document"
                onClick={() => {
                  startEditing({ kind: 'new' });
                }}
              >
                Tạo tài liệu
              </button>
            )}
          </div>

          {searched !== null && (
            <div className="results" data-testid="search-results" aria-live="polite">
              <h3>Đoạn khớp cho “{searched}”</h3>
              {searching && <p role="status">Đang tìm…</p>}
              {!searching && results !== null && !results.outcome.ok && (
                <p role="alert" className="offline">
                  {Object.hasOwn(SEARCH_ERRORS, results.outcome.code)
                    ? SEARCH_ERRORS[results.outcome.code]
                    : `Không tìm được (${results.outcome.code}).`}
                </p>
              )}
              {!searching &&
                results?.outcome.ok === true &&
                results.outcome.value.warnings
                  .filter((code) => Object.hasOwn(SEARCH_NOTES, code))
                  .map((code) => (
                    <p key={code} className="muted" data-testid="search-note">
                      {SEARCH_NOTES[code]}
                    </p>
                  ))}
              {!searching && results?.outcome.ok === true && results.outcome.value.hits.length === 0 && (
                <p data-testid="search-empty">Không có đoạn nào khớp trong phạm vi bạn được xem.</p>
              )}
              {!searching && results?.outcome.ok === true && (
                <ul>
                  {results.outcome.value.hits.map((hit) => (
                    <li key={`${hit.doc_id}:${String(hit.line_start)}`}>
                      <button
                        type="button"
                        className="link"
                        onClick={() => {
                          setOpen({
                            documentId: hit.doc_id,
                            lineStart: hit.line_start,
                            lineEnd: hit.line_end,
                            revision: hit.revision,
                            tab: 'content',
                          });
                        }}
                      >
                        {hit.path}:{String(hit.line_start)}–{String(hit.line_end)}
                      </button>
                      {hit.heading !== '' && <span className="muted"> · {hit.heading}</span>}
                      <pre className="excerpt">{hit.excerpt}</pre>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}

          {library.documents.length === 0 ? (
            <p data-testid="library-empty">Project chưa có tài liệu nào bạn được xem.</p>
          ) : (
            <table className="documents" data-testid="document-table">
              <thead>
                <tr>
                  <th scope="col">Tài liệu</th>
                  <th scope="col">Revision</th>
                  <th scope="col">Tác giả</th>
                  <th scope="col">Công bố</th>
                  <th scope="col">Trạng thái</th>
                  <th scope="col">
                    <span className="sr-only">Thao tác</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => (
                  <tr key={row.id} data-testid="document-row" data-path={row.path}>
                    <td>
                      {row.path}
                      {row.restricted && <span className="badge">Hạn chế</span>}
                    </td>
                    <td data-testid="row-revision">
                      <code>{row.head?.revision_id.slice(0, 8) ?? '—'}</code>
                    </td>
                    <td>{row.head_author_name ?? '—'}</td>
                    <td>{when(row.head?.published_at ?? null)}</td>
                    <td data-testid="row-status">
                      {statusOf(row)}
                      {row.profile !== null && effectText(row.profile) !== null && (
                        <div className="muted" data-testid="row-effect">
                          {effectText(row.profile)}
                        </div>
                      )}
                      {row.my_draft !== null && row.my_draft.draft.source === 'sync' && (
                        <div className="muted" data-testid="row-draft-origin">
                          Nháp {originText(row.my_draft.draft)}
                        </div>
                      )}
                    </td>
                    <td className="row-actions">
                      {row.head !== null && row.state === 'active' && (
                        <button
                          type="button"
                          data-testid="row-view"
                          onClick={() => {
                            setOpen({ documentId: row.id, lineStart: null, lineEnd: null, revision: null, tab: 'content' });
                          }}
                        >
                          Xem
                        </button>
                      )}
                      {(row.head === null || row.state !== 'active') && (row.can_write || row.channels !== null) && (
                        <button
                          type="button"
                          data-testid="row-profile"
                          onClick={() => {
                            setOpen({ documentId: row.id, lineStart: null, lineEnd: null, revision: null, tab: 'profile' });
                          }}
                        >
                          Hồ sơ
                        </button>
                      )}
                      {row.can_write && editor === null && (
                        <button
                          type="button"
                          data-testid="row-edit"
                          onClick={() => {
                            startEditing({ kind: 'existing', document: row });
                          }}
                        >
                          Sửa
                        </button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {rows.length === 0 && library.documents.length > 0 && <p>Không có tài liệu nào khớp bộ lọc.</p>}

          {open !== null && openRow !== null && (
            <DocumentPanel
              client={knowledge}
              projectId={projectId}
              document={openRow}
              documents={library.documents}
              tab={open.tab}
              version={listEtag}
              editing={editor !== null}
              content={
                viewer?.documentId !== open.documentId ? (
                  <p role="status">Đang mở tài liệu…</p>
                ) : viewer.outcome.ok ? (
                  <Viewer opened={viewer.outcome.value} target={open} />
                ) : (
                  <p role="alert" className="offline">
                    Không mở được tài liệu ({viewer.outcome.code}).
                  </p>
                )
              }
              onTab={(tab) => {
                setOpen({ ...open, tab });
              }}
              onOpen={(documentId) => {
                setOpen({ documentId, lineStart: null, lineEnd: null, revision: null, tab: open.tab });
              }}
              onRestored={(draft) => {
                restored(openRow, draft);
              }}
              onChanged={changed}
              onClose={() => {
                setOpen(null);
              }}
              onSessionLost={onSessionLost}
            />
          )}
        </>
      )}
    </div>
  );
}

const defaultKnowledge = createKnowledgeClient();

export interface LibraryProps {
  client: LibraryClient;
  knowledge?: KnowledgeClient;
  projects: ProjectSummary[];
  pollMs?: number;
  /** The Hub answered 401: the session ended. */
  onSessionLost: () => void;
  /** The Hub answered 404 for the project: reload the project list. */
  onProjectLost: () => void;
}

export function Library({
  client,
  knowledge = defaultKnowledge,
  projects,
  pollMs = POLL_MS,
  onSessionLost,
  onProjectLost,
}: LibraryProps) {
  const [chosen, setChosen] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const stillThere = chosen !== null && projects.some((project) => project.id === chosen);
  const projectId = stillThere ? chosen : (projects[0]?.id ?? null);

  return (
    <section className="card" aria-labelledby="library-heading">
      <h2 id="library-heading">Thư viện tài liệu</h2>
      {projects.length === 0 || projectId === null ? (
        <p data-testid="library-no-project">Chưa có project nào được cấp quyền.</p>
      ) : (
        <>
          <label>
            Project
            <select
              data-testid="project-select"
              value={projectId}
              disabled={editing}
              onChange={(event) => {
                setChosen(event.target.value);
              }}
            >
              {projects.map((project) => (
                <option key={project.id} value={project.id}>
                  {project.name} · {ROLE_LABELS[project.role]}
                </option>
              ))}
            </select>
          </label>
          {editing && <p className="muted">Đóng trình sửa để đổi project.</p>}
          {chosen !== null && !stillThere && (
            <p role="alert" className="offline" data-testid="project-lost">
              Project đã chọn không còn trong danh sách được cấp quyền.
            </p>
          )}
          <ProjectLibrary
            key={projectId}
            client={client}
            knowledge={knowledge}
            projectId={projectId}
            pollMs={pollMs}
            onSessionLost={onSessionLost}
            onProjectLost={onProjectLost}
            onEditing={setEditing}
          />
        </>
      )}
    </section>
  );
}
