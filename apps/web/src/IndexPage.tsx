// The project's index (L08-T03, PLAN 4.6): what is served now, what each
// run did, what reading it cost, and a request to sync.
//
// Two scopes, kept apart on the page. The status covers what the signed-in
// person may read. The totals, the runs and the counters are for project
// admins: a run counts only the documents it covered, so its figures are
// not the project's. The Hub decides who may see or start what; hiding the
// button is only courtesy.
//
// Nothing is kept in the browser. Losing the connection hides the figures
// until the Hub answers again; switching project remounts the view, so a
// late reply for the previous project is dropped. There is no question box
// and no chat (PLAN 4.6).

import { useCallback, useEffect, useRef, useState } from 'react';

import type { IndexClient, IndexOverview, IndexRun, IndexStatus, RunKind } from './indexApi.ts';
import { ROLE_LABELS, when } from './labels.ts';
import { newPublishKey, PENDING_JOB_STATES, type JobState } from './libraryApi.ts';
import type { ProjectSummary } from './session.ts';

export const INDEX_POLL_MS = 3000;
/** Polls skipped after one that found nothing in progress. */
const IDLE_POLLS = 4;

const KIND_LABELS: Readonly<Record<RunKind, string>> = {
  publish: 'Công bố',
  rollback: 'Khôi phục bản cũ',
  withdraw: 'Thu hồi',
  sync: 'Đồng bộ',
  model: 'Đổi model embedding',
};

const STATE_LABELS: Readonly<Record<JobState, string>> = {
  queued: 'Đang chờ',
  indexing: 'Đang lập chỉ mục',
  validating: 'Đang kiểm tra',
  published: 'Xong',
  conflict: 'Xung đột',
  failed: 'Lỗi',
  cancelled: 'Đã hủy',
};

const READER_LABELS: Readonly<Record<string, string>> = {
  web: 'Web',
  internal: 'AI nội bộ',
  claude_cloud: 'Claude cloud',
  chatgpt: 'ChatGPT',
};

const TOOL_LABELS: Readonly<Record<string, string>> = {
  search: 'Tìm kiếm',
  get_chunk: 'Mở đoạn',
  status: 'Xem trạng thái',
};

const ERRORS: Readonly<Record<string, string>> = {
  rate_limited: 'Hub đang giới hạn số lượt gọi. Trang sẽ tự thử lại.',
  bad_reply: 'Hub trả dữ liệu không đúng dạng nên không hiển thị.',
  network: 'Không kết nối được Hub. Không hiển thị dữ liệu khi mất kết nối.',
};

function errorText(code: string): string {
  return ERRORS[code] ?? `Hub chưa trả lời được (${code}).`;
}

const SYNC_ERRORS: Readonly<Record<string, string>> = {
  sync_in_progress: 'Không bắt đầu đợt mới vì một đợt đồng bộ khác của project đang chạy.',
  role_required: 'Chỉ quản trị project được đồng bộ.',
  rate_limited: 'Hub đang giới hạn số lượt gọi nên chưa nhận yêu cầu đồng bộ. Hãy thử lại sau ít phút.',
};

/** Why a sync was not accepted; without an answer it may have been. */
function syncErrorText(status: number, code: string): string {
  if (status === 0 || status >= 500) {
    return 'Chưa rõ Hub đã nhận yêu cầu đồng bộ hay chưa. Bấm lại sẽ gửi lại đúng yêu cầu đó, không tạo đợt thứ hai.';
  }
  return SYNC_ERRORS[code] ?? `Hub chưa nhận yêu cầu đồng bộ (${code}).`;
}

const CANCEL_ERRORS: Readonly<Record<string, string>> = {
  job_finished: 'Đợt này đã kết thúc trước khi kịp hủy.',
  network: 'Chưa rõ Hub đã nhận yêu cầu hủy hay chưa. Xem trạng thái của đợt trong bảng.',
};

const cancelErrorText = (code: string) => CANCEL_ERRORS[code] ?? `Hub chưa hủy được đợt này (${code}).`;

const number = new Intl.NumberFormat('vi-VN');
const shown = (value: number) => number.format(value);

/** Why searches use keywords only, or `null` when vectors are used too. */
export function degradedReason(status: IndexStatus): string | null {
  if (status.modes.includes('hybrid')) return null;
  if (status.warnings.includes('model_unavailable')) return 'model embedding chưa sẵn sàng trên Hub.';
  if (status.warnings.includes('embedding_pending')) return 'một số đoạn chưa có vector.';
  return 'Hub chưa công bố model embedding.';
}

const inProgress = (state: JobState) => PENDING_JOB_STATES.includes(state);

function working(status: IndexStatus, overview: IndexOverview | null): boolean {
  if (!status.fresh || status.warnings.includes('embedding_pending')) return true;
  if (overview === null) return false;
  return overview.index.jobs_pending > 0 || (overview.index.vectors_pending ?? 0) > 0;
}

type View =
  | { kind: 'loading' }
  | { kind: 'ready'; status: IndexStatus; overview: IndexOverview | null }
  | { kind: 'failed'; code: string }
  | { kind: 'gone' };

// ---------------------------------------------------------------- parts ----

function StatusView({ status }: { status: IndexStatus }) {
  const degraded = degradedReason(status);
  return (
    <section data-testid="index-status" aria-labelledby="index-status-heading">
      <h3 id="index-status-heading">Phần bạn được đọc</h3>
      {status.snapshot === null ? (
        <p data-testid="index-empty">Project chưa công bố tài liệu nào nên chưa có chỉ mục.</p>
      ) : (
        <>
          {!status.fresh && (
            <p role="status" className="not-ready" data-testid="index-stale">
              Dữ liệu có thể cũ: có thay đổi đang được xử lý. Kết quả tìm vẫn theo bản đã công bố trước đó.
            </p>
          )}
          {degraded !== null && (
            <p role="status" className="not-ready" data-testid="index-degraded">
              Chỉ mục đang chạy ở mức giảm (degraded): chỉ tìm bằng từ khóa, vì {degraded}
            </p>
          )}
          <dl>
            <dt>Cập nhật lần cuối</dt>
            <dd data-testid="status-activated">{when(status.activated_at)}</dd>
            <dt>Snapshot</dt>
            <dd>
              <code data-testid="status-snapshot">{status.snapshot.slice(0, 8)}</code>
            </dd>
            <dt>Tài liệu</dt>
            <dd data-testid="status-documents">{shown(status.documents)}</dd>
            <dt>Đoạn</dt>
            <dd data-testid="status-chunks">{shown(status.chunks)}</dd>
            <dt>Cách tìm</dt>
            <dd data-testid="status-mode">{degraded === null ? 'Từ khóa và vector' : 'Chỉ từ khóa'}</dd>
          </dl>
        </>
      )}
    </section>
  );
}

function lastSync(runs: IndexRun[]): string {
  const run = runs.find((item) => item.kind === 'sync' && !inProgress(item.state));
  if (run === undefined) return 'Chưa có trong các đợt gần đây';
  return `${when(run.updated_at)} · ${STATE_LABELS[run.state]}`;
}

/** What became of the sync asked for from this page. */
function syncNote(jobId: string, runs: IndexRun[]): string {
  const run = runs.find((item) => item.id === jobId);
  if (run === undefined) return 'Hub đã nhận yêu cầu đồng bộ.';
  if (inProgress(run.state)) return 'Đang đồng bộ…';
  if (run.state !== 'published') return `Đồng bộ không xong (${run.error_code ?? run.state}).`;
  return `Đồng bộ xong: ${shown(run.chunks.new)} đoạn mới, ${shown(run.chunks.reused)} đoạn dùng lại.`;
}

function TotalsView({ overview }: { overview: IndexOverview }) {
  const { index, runs } = overview;
  return (
    <dl>
      <dt>Tài liệu</dt>
      <dd data-testid="total-documents">{shown(index.documents)}</dd>
      <dt>Đoạn</dt>
      <dd data-testid="total-chunks">{shown(index.chunks)}</dd>
      <dt>Đoạn chưa có vector</dt>
      <dd data-testid="total-vectors-pending">
        {index.vectors_pending === null ? 'Chưa có model embedding' : shown(index.vectors_pending)}
      </dd>
      <dt>Việc đang chờ</dt>
      <dd data-testid="total-jobs">{shown(index.jobs_pending)}</dd>
      <dt>Đồng bộ gần nhất</dt>
      <dd data-testid="last-sync">{lastSync(runs)}</dd>
    </dl>
  );
}

/** Runs that can be cancelled: a withdrawal only tidies up, a model's vectors are not a job. */
const CANCELLABLE: readonly RunKind[] = ['publish', 'rollback', 'sync'];

function RunsTable({ runs, stopping, onCancel }: { runs: IndexRun[]; stopping: string | null; onCancel: (id: string) => void }) {
  if (runs.length === 0) return <p data-testid="runs-empty">Chưa có đợt lập chỉ mục nào.</p>;
  return (
    <table className="documents" data-testid="runs">
      <thead>
        <tr>
          <th scope="col">Đợt</th>
          <th scope="col">Phạm vi</th>
          <th scope="col">Trạng thái</th>
          <th scope="col">Đoạn mới</th>
          <th scope="col">Đoạn dùng lại</th>
          <th scope="col">Đoạn bỏ</th>
          <th scope="col">Vector tạo mới</th>
          <th scope="col">Vector dùng lại</th>
          <th scope="col">Lỗi</th>
        </tr>
      </thead>
      <tbody>
        {runs.map((run) => (
          <tr key={run.id} data-testid="run" data-run={run.id}>
            <td>
              {KIND_LABELS[run.kind]}
              <br />
              <span className="muted">{when(run.created_at)}</span>
            </td>
            <td data-cell="scope">{run.path ?? (run.kind === 'sync' || run.kind === 'model' ? 'Cả project' : '—')}</td>
            <td data-cell="state">
              {STATE_LABELS[run.state]}
              {inProgress(run.state) && CANCELLABLE.includes(run.kind) && (
                <>
                  {' '}
                  <button
                    type="button"
                    data-testid="run-cancel"
                    disabled={stopping !== null}
                    onClick={() => {
                      onCancel(run.id);
                    }}
                  >
                    {stopping === run.id ? 'Đang hủy…' : 'Hủy'}
                  </button>
                </>
              )}
            </td>
            <td data-cell="chunks-new">{shown(run.chunks.new)}</td>
            <td data-cell="chunks-reused">{shown(run.chunks.reused)}</td>
            <td data-cell="chunks-removed">{shown(run.chunks.removed)}</td>
            <td data-cell="vectors-created">{shown(run.vectors.created)}</td>
            <td data-cell="vectors-reused">{shown(run.vectors.reused)}</td>
            <td data-cell="errors">
              {run.error_code !== null && <code>{run.error_code}</code>}
              {run.vectors.failures > 0 && (
                <span>
                  {' '}
                  Tạo vector lỗi {shown(run.vectors.failures)} lần
                  {run.vectors.error_code !== null && ` (${run.vectors.error_code})`}
                </span>
              )}
              {run.error_code === null && run.vectors.failures === 0 && '0'}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function UsageView({ usage }: { usage: IndexOverview['usage'] }) {
  const minutes = Math.floor(usage.counted_seconds / 60);
  return (
    <section aria-labelledby="index-usage-heading">
      <h3 id="index-usage-heading">Lượt đọc</h3>
      <p className="muted">
        Đếm từ khi Hub khởi động ({shown(minutes)} phút). Vector truy vấn tính cho câu tìm, không phải cho tài liệu.
        Lượt xem trạng thái gồm cả các lần trang này tự cập nhật.
      </p>
      {usage.tools.length === 0 ? (
        <p data-testid="usage-empty">Chưa có lượt đọc nào.</p>
      ) : (
        <table className="documents" data-testid="usage">
          <thead>
            <tr>
              <th scope="col">Kênh</th>
              <th scope="col">Thao tác</th>
              <th scope="col">Lượt</th>
              <th scope="col">Lỗi</th>
              <th scope="col">Byte đã gửi</th>
              <th scope="col">Vector truy vấn</th>
            </tr>
          </thead>
          <tbody>
            {usage.tools.map((row) => (
              <tr key={`${row.channel}:${row.tool}`} data-testid="usage-row" data-reads={`${row.channel}:${row.tool}`}>
                <td>{READER_LABELS[row.channel] ?? row.channel}</td>
                <td>{TOOL_LABELS[row.tool] ?? row.tool}</td>
                <td data-cell="calls">{shown(row.calls)}</td>
                <td data-cell="errors">{shown(row.errors)}</td>
                <td data-cell="bytes">{shown(row.response_bytes)}</td>
                <td data-cell="queries">{shown(row.query_embeddings)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

// -------------------------------------------------------------- project ----

interface ProjectIndexProps {
  client: IndexClient;
  projectId: string;
  admin: boolean;
  pollMs: number;
  newKey: () => string;
  onSessionLost: () => void;
  onProjectLost: () => void;
}

function ProjectIndex({ client, projectId, admin, pollMs, newKey, onSessionLost, onProjectLost }: ProjectIndexProps) {
  const [view, setView] = useState<View>({ kind: 'loading' });
  const [sending, setSending] = useState(false);
  const [note, setNote] = useState<{ jobId: string } | { error: string } | null>(null);
  /** The run being cancelled, and what to say when it could not be. */
  const [stopping, setStopping] = useState<string | null>(null);
  const [cancelNote, setCancelNote] = useState<string | null>(null);
  /** The latest read asked for; replies to earlier ones are dropped. */
  const latest = useRef(0);
  const reading = useRef(false);
  /** Polls to skip while nothing is in progress. */
  const skip = useRef(0);
  /** Set at the click: a second click before the next render sends nothing. */
  const sent = useRef(false);
  /** Kept until the Hub answers, so a retry after a lost reply is the same request. */
  const key = useRef<string | null>(null);

  /** Asks the Hub; `null` when a later read took over or the view is gone. */
  const read = useCallback(async () => {
    latest.current += 1;
    const mine = latest.current;
    reading.current = true;
    const [status, overview] = await Promise.all([
      client.status(projectId),
      admin ? client.overview(projectId) : Promise.resolve(null),
    ]);
    if (mine !== latest.current) return null;
    reading.current = false;
    return { status, overview };
  }, [client, projectId, admin]);

  const show = useCallback((replies: Awaited<ReturnType<typeof read>>) => {
    if (replies === null) return;
    const { status, overview } = replies;
    skip.current = 0;
    const refused = !status.ok ? status : overview !== null && !overview.ok ? overview : null;
    if (refused === null) {
      if (!status.ok) return;
      const totals = overview?.ok === true ? overview.value : null;
      if (!working(status.value, totals)) skip.current = IDLE_POLLS;
      setView({ kind: 'ready', status: status.value, overview: totals });
      return;
    }
    if (refused.status === 401 || refused.status === 403 || refused.status === 404) {
      // Signed out, no longer an admin, or no longer in the project: drop
      // what is shown and take the session and the projects again.
      setView({ kind: 'gone' });
      if (refused.status === 401) onSessionLost();
      else onProjectLost();
      return;
    }
    setView({ kind: 'failed', code: refused.code });
  }, [onSessionLost, onProjectLost]);

  useEffect(() => {
    const load = async () => {
      show(await read());
    };
    void load();
    const timer = setInterval(() => {
      if (reading.current || document.visibilityState !== 'visible') return;
      if (skip.current > 0) {
        skip.current -= 1;
        return;
      }
      void load();
    }, pollMs);
    const onVisible = () => {
      if (document.visibilityState === 'visible') void load();
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      latest.current += 1;
      clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [read, show, pollMs]);

  const onSync = async () => {
    if (sent.current) return;
    sent.current = true;
    setSending(true);
    setNote(null);
    key.current ??= newKey();
    const outcome = await client.sync(projectId, key.current);
    if (outcome.ok || (outcome.status > 0 && outcome.status < 500)) key.current = null;
    if (outcome.ok) setNote({ jobId: outcome.value.jobId });
    else setNote({ error: syncErrorText(outcome.status, outcome.code) });
    // Take the Hub's view before the button can be used again.
    show(await read());
    sent.current = false;
    setSending(false);
  };

  const onCancel = async (runId: string) => {
    setStopping(runId);
    setCancelNote(null);
    const outcome = await client.cancel(projectId, runId);
    if (!outcome.ok) setCancelNote(cancelErrorText(outcome.code));
    show(await read());
    setStopping(null);
  };

  if (view.kind === 'loading') return <p role="status">Đang tải chỉ mục…</p>;
  if (view.kind === 'gone') return <p data-testid="index-gone">Không còn quyền xem phần này.</p>;
  if (view.kind === 'failed') {
    return (
      <p role="alert" className="offline" data-testid="index-failed">
        {errorText(view.code)}
      </p>
    );
  }

  const { status, overview } = view;
  return (
    <>
      <StatusView status={status} />
      {overview !== null && (
        <>
          <section data-testid="index-totals" aria-labelledby="index-totals-heading">
            <h3 id="index-totals-heading">Cả kho đang phục vụ</h3>
            <TotalsView overview={overview} />
            <p className="muted">
              Đồng bộ kiểm tra lại các bản đã công bố và chỉ lập phần còn thiếu. Bản nháp không được công bố.
            </p>
            <button
              type="button"
              data-testid="index-sync"
              disabled={sending || overview.index.sync_job_id !== null}
              onClick={() => void onSync()}
            >
              {sending || overview.index.sync_job_id !== null ? 'Đang đồng bộ…' : 'Đồng bộ ngay'}
            </button>
            {note !== null && (
              <p role="status" data-testid="sync-note">
                {'error' in note ? note.error : syncNote(note.jobId, overview.runs)}
              </p>
            )}
          </section>
          <section aria-labelledby="index-runs-heading">
            <h3 id="index-runs-heading">Từng đợt lập chỉ mục</h3>
            <p className="muted">
              Mỗi hàng chỉ đếm phần tài liệu của đợt đó, không phải tổng của kho. Tối đa 50 đợt gần nhất.
            </p>
            <RunsTable runs={overview.runs} stopping={stopping} onCancel={(id) => void onCancel(id)} />
            {cancelNote !== null && (
              <p role="status" data-testid="cancel-note">
                {cancelNote}
              </p>
            )}
          </section>
          <UsageView usage={overview.usage} />
        </>
      )}
    </>
  );
}

// ---------------------------------------------------------------- page ----

export interface IndexPageProps {
  client: IndexClient;
  projects: ProjectSummary[];
  pollMs?: number;
  newKey?: () => string;
  /** The Hub answered 401: the session ended. */
  onSessionLost: () => void;
  /** The project, or the role in it, is no longer what the page was given. */
  onProjectLost: () => void;
}

export function IndexPage({
  client,
  projects,
  pollMs = INDEX_POLL_MS,
  newKey = newPublishKey,
  onSessionLost,
  onProjectLost,
}: IndexPageProps) {
  const [chosen, setChosen] = useState<string | null>(null);
  const project = projects.find((p) => p.id === chosen) ?? projects[0] ?? null;
  return (
    <section className="card" aria-labelledby="index-heading">
      <h2 id="index-heading">Chỉ mục</h2>
      {project === null ? (
        <p data-testid="index-no-project">Chưa có project nào được cấp quyền.</p>
      ) : (
        <>
          <label>
            Project
            <select
              data-testid="index-project"
              value={project.id}
              onChange={(event) => {
                setChosen(event.target.value);
              }}
            >
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name} · {ROLE_LABELS[p.role]}
                </option>
              ))}
            </select>
          </label>
          <ProjectIndex
            key={`${project.id}:${project.role}`}
            client={client}
            projectId={project.id}
            admin={project.role === 'project_admin'}
            pollMs={pollMs}
            newKey={newKey}
            onSessionLost={onSessionLost}
            onProjectLost={onProjectLost}
          />
        </>
      )}
    </section>
  );
}
